use bityzba::{invariant, requires};

use super::{
    count_recognition_work, is_consonant, is_explicit_stress_mark, is_lujvo_char,
    is_rafsi_hyphen_start, is_y,
};

#[invariant(true)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Counts {
    y: usize,
    stress: usize,
    consonant: usize,
    consonant_pair: usize,
    disallowed_lujvo: usize,
}

#[invariant(!prefix.is_empty() && prefix.len() == hyphen.len() && prefix.len() == y_run_end.len())]
#[derive(Debug)]
pub(crate) struct RangeFacts {
    prefix: Box<[Counts]>,
    hyphen: Box<[Option<usize>]>,
    // The first position at or after each position that is not a `y` letter.
    y_run_end: Box<[usize]>,
}

impl RangeFacts {
    #[requires(chars.len() < usize::MAX)]
    #[ensures(ret.len() == chars.len())]
    #[bityzba::expensive_ensures(ret.prefix[0] == Counts::default()
        && ret.hyphen[chars.len()].is_none()
        && chars.iter().enumerate().all(|(at, &value)| {
            let before = ret.prefix[at];
            let after = ret.prefix[at + 1];
            let pair = at != 0 && is_consonant(chars[at - 1]) && is_consonant(value);
            after.y == before.y + usize::from(is_y(value))
                && after.stress == before.stress + usize::from(is_explicit_stress_mark(value))
                && after.consonant == before.consonant + usize::from(is_consonant(value))
                && after.consonant_pair == before.consonant_pair + usize::from(pair)
                && after.disallowed_lujvo == before.disallowed_lujvo + usize::from(!is_lujvo_char(value))
                && ret.hyphen[at] == if is_rafsi_hyphen_start(chars, at) {
                    Some(at)
                } else {
                    ret.hyphen[at + 1]
                }
                && ret.y_run_end[at] == if is_y(value) { ret.y_run_end[at + 1] } else { at }
        })
        && ret.y_run_end[chars.len()] == chars.len())]
    pub(super) fn new(chars: &[char]) -> Self {
        let mut prefix = Vec::with_capacity(chars.len() + 1);
        let mut counts = Counts::default();
        let mut previous_consonant = false;
        prefix.push(counts);
        for &value in chars {
            count_recognition_work!(RangeFacts, Read);
            let consonant = is_consonant(value);
            counts.y += usize::from(is_y(value));
            counts.stress += usize::from(is_explicit_stress_mark(value));
            counts.consonant += usize::from(consonant);
            counts.consonant_pair += usize::from(previous_consonant && consonant);
            counts.disallowed_lujvo += usize::from(!is_lujvo_char(value));
            previous_consonant = consonant;
            prefix.push(counts);
        }
        let mut hyphen = vec![None; chars.len() + 1];
        let mut y_run_end = vec![chars.len(); chars.len() + 1];
        for at in (0..chars.len()).rev() {
            count_recognition_work!(RangeFacts, Read);
            hyphen[at] = if is_rafsi_hyphen_start(chars, at) {
                Some(at)
            } else {
                hyphen[at + 1]
            };
            y_run_end[at] = if is_y(chars[at]) {
                y_run_end[at + 1]
            } else {
                at
            };
        }
        bityzba::new!(RangeFacts {
            prefix: prefix.into_boxed_slice(),
            hyphen: hyphen.into_boxed_slice(),
            y_run_end: y_run_end.into_boxed_slice()
        })
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn capacity(&self) -> usize {
        self.prefix.len() + self.hyphen.len() + self.y_run_end.len()
    }

    #[requires(true)]
    #[ensures(ret + 1 == self.prefix.len())]
    pub(super) fn len(&self) -> usize {
        self.prefix.len() - 1
    }

    #[requires(start <= end && end <= self.len())]
    #[ensures(ret <= end - start)]
    pub(crate) fn y_count(&self, start: usize, end: usize) -> usize {
        self.prefix[end].y - self.prefix[start].y
    }

    /// The end of the run of `y` letters that starts at `start`.
    #[requires(start <= self.len())]
    #[ensures(ret >= start && ret <= self.len())]
    #[ensures(self.y_count(start, ret) == ret - start)]
    pub(super) fn y_run_end(&self, start: usize) -> usize {
        self.y_run_end[start]
    }

    #[requires(start <= end && end <= self.len())]
    #[ensures(ret -> start < end)]
    pub(crate) fn has_stress(&self, start: usize, end: usize) -> bool {
        self.prefix[start].stress != self.prefix[end].stress
    }

    #[requires(start <= end && end <= self.len())]
    #[ensures(ret -> start < end)]
    pub(super) fn has_consonant(&self, start: usize, end: usize) -> bool {
        self.prefix[start].consonant != self.prefix[end].consonant
    }

    #[requires(start <= end && end <= self.len())]
    #[ensures(ret -> end - start >= 2)]
    pub(super) fn has_consonant_pair(&self, start: usize, end: usize) -> bool {
        end - start >= 2 && self.prefix[start + 1].consonant_pair != self.prefix[end].consonant_pair
    }

    #[requires(start <= end && end <= self.len())]
    #[ensures(true)]
    pub(super) fn allows_lujvo(&self, start: usize, end: usize) -> bool {
        self.prefix[start].disallowed_lujvo == self.prefix[end].disallowed_lujvo
    }

    #[requires(start <= end && end <= self.len())]
    #[ensures(ret.is_none_or(|at| start <= at && at < end))]
    pub(super) fn first_hyphen(&self, start: usize, end: usize) -> Option<usize> {
        self.hyphen[start].filter(|&at| at < end)
    }

    /// The hyphen starts in `[start, end)` that `scan` reads, in order.
    ///
    /// A hyphen start is a `y` letter, or an apostrophe before one. With
    /// `HyphenScan::FirstY` the scan stops at the first `y` letter at or after
    /// `start`, so it reads at most that letter and the apostrophe before it.
    /// Claim Y of #1253 shows that an extended rafsi from `start` uses that
    /// letter: a head holds no `y` letter, so a later hyphen ends no rafsi.
    #[requires(start <= end && end <= self.len() && self.len() == chars.len())]
    #[ensures(true)]
    pub(super) fn hyphens<'facts>(
        &'facts self,
        chars: &'facts [char],
        start: usize,
        end: usize,
        scan: HyphenScan,
    ) -> impl Iterator<Item = usize> + 'facts {
        let mut done = false;
        std::iter::successors(self.first_hyphen(start, end), move |&at| {
            self.first_hyphen(at + 1, end)
        })
        .take_while(move |&at| {
            if done {
                return false;
            }
            done = scan == HyphenScan::FirstY && is_y(chars[at]);
            true
        })
    }
}

/// Which hyphen starts a rafsi search reads.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HyphenScan {
    /// The hyphen starts up to the first `y` letter.
    FirstY,
    /// Every hyphen start. The contracts compare with this scan.
    Every,
}
