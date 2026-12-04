use bityzba::{invariant, new, requires};

use super::{accepted_diphthong_pair, is_y, single_vowel};

#[cfg(all(test, feature = "morphology_work_test_hook"))]
thread_local! {
    pub(super) static NUCLEUS_WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

macro_rules! count_work {
    () => {
        #[cfg(all(test, feature = "morphology_work_test_hook"))]
        $crate::segment::nucleus::NUCLEUS_WORK.with(|work| work.set(work.get() + 1));
    };
}

pub(super) use count_work;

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

/// Nucleus choices before `end`. The lookahead still reads the full slice.
#[requires(start <= end && end <= chars.len())]
#[ensures(ret.len() == end - start)]
pub(super) fn nucleus_choices(chars: &[char], start: usize, end: usize) -> Vec<Nucleus> {
    let mut choices = vec![Nucleus::None; end - start];
    let mut suffix = (end..chars.len()).filter(|&index| chars[index] != ',');
    let next = suffix.next();
    let mut second = next.map(|index| chars[index]);
    let after_next = suffix.next();
    let mut third = after_next.map(|index| chars[index]);
    let mut next_is_nucleus = next.is_some_and(|index| super::starts_with_nucleus(chars, index));
    let mut after_next_is_nucleus =
        after_next.is_some_and(|index| super::starts_with_nucleus(chars, index));
    for index in (start..end).rev() {
        let first = chars[index];
        if first == ',' {
            continue;
        }
        count_work!();
        let nucleus = Nucleus::at(first, second, third, next_is_nucleus, after_next_is_nucleus);
        choices[index - start] = nucleus;
        third = second;
        second = Some(first);
        after_next_is_nucleus = next_is_nucleus;
        next_is_nucleus = nucleus.exists();
    }
    choices
}

#[invariant(true)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExplicitStress {
    Unmarked,
    Misplaced,
    Penultimate,
}

/// Stress at every possible prefix end, with lookahead stopped at that end.
#[invariant(statuses.first().is_none_or(|status| *status == ExplicitStress::Unmarked))]
pub(crate) struct ExplicitStressPrefixes {
    // Empty when the entire slice has no acute marks.
    statuses: Vec<ExplicitStress>,
}

impl ExplicitStressPrefixes {
    #[requires(true)]
    #[ensures(ret.statuses.is_empty() || ret.statuses.len() == chars.len() + 1)]
    pub(crate) fn new(chars: &[char]) -> Self {
        let Some(first_mark) = chars.iter().position(|&value| {
            count_work!();
            acute_vowel(value)
        }) else {
            return new!(ExplicitStressPrefixes {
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
        new!(ExplicitStressPrefixes { statuses })
    }

    #[requires(true)]
    #[ensures(ret == !self.statuses.is_empty())]
    pub(super) fn has_marks(&self) -> bool {
        !self.statuses.is_empty()
    }

    #[requires(self.statuses.is_empty() || end < self.statuses.len())]
    #[ensures(true)]
    pub(crate) fn at(&self, end: usize) -> ExplicitStress {
        count_work!();
        self.statuses
            .get(end)
            .copied()
            .unwrap_or(ExplicitStress::Unmarked)
    }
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
            let choices = nucleus_choices(&letters, 0, letters.len() - 1);
            for (index, &choice) in choices.iter().enumerate() {
                if letters[index] != ',' {
                    assert_eq!(choice, recursive_nucleus(&letters, index));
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
    }
}
