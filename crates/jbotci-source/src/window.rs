use std::ops::{Range, RangeInclusive};

#[allow(unused_imports)]
use bityzba::{ensures, expensive_invariant, expensive_requires, invariant, new, requires};

use crate::{LineView, Utf16Offset};

/// An offset measured in terminal cells.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TerminalCellOffset(pub usize);

/// An offset in a row after its terminal replacements.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct NormalizedScalarOffset(pub usize);

/// A retained slice with its original UTF-16 boundaries.
#[invariant(units.start <= units.end)]
#[invariant(units.end.0 - units.start.0 <= text.len())]
#[expensive_invariant(text.encode_utf16().count() == units.end.0 - units.start.0)]
#[derive(Debug)]
pub struct WindowPiece<'source> {
    pub text: &'source str,
    pub units: Range<Utf16Offset>,
}

/// One row with up to two retained slices. Each omitted gap costs one ellipsis.
#[invariant(row.start <= first.units.start && first.units.end <= row.end)]
#[invariant(second.as_ref().is_none_or(|piece| first.units.end < piece.units.start && piece.units.end <= row.end))]
#[derive(Debug)]
pub struct WindowPlan<'source> {
    pub row: Range<Utf16Offset>,
    pub first: WindowPiece<'source>,
    pub second: Option<WindowPiece<'source>>,
}

impl WindowPlan<'_> {
    #[requires(true)]
    #[ensures(true)]
    pub fn pieces(&self) -> impl Iterator<Item = &WindowPiece<'_>> {
        std::iter::once(&self.first).chain(self.second.iter())
    }

    #[requires(true)]
    #[ensures(ret <= 3)]
    pub fn gap_count(&self) -> usize {
        usize::from(self.first.units.start > self.row.start)
            + usize::from(self.second.is_some())
            + usize::from(self.second.as_ref().unwrap_or(&self.first).units.end < self.row.end)
    }

    #[requires(true)]
    #[ensures(ret >= self.gap_count())]
    pub fn utf16_len(&self) -> usize {
        self.pieces()
            .map(|piece| piece.units.end.0 - piece.units.start.0)
            .sum::<usize>()
            + self.gap_count()
    }

    #[requires(self.row.start <= label.start && label.start <= label.end && label.end <= self.row.end)]
    #[ensures(true)]
    pub fn carets(&self, label: Range<Utf16Offset>) -> impl Iterator<Item = Range<usize>> {
        let mut cursor = self.row.start;
        let mut column = 0;
        self.pieces().filter_map(move |piece| {
            column += usize::from(cursor < piece.units.start);
            let start = piece.units.start;
            let end = piece.units.end;
            let intersection_start = label.start.max(start);
            let intersection_end = label.end.min(end);
            let result = if intersection_start < intersection_end
                || (label.is_empty() && start <= label.start && label.start <= end)
            {
                let from = column + intersection_start.0 - start.0;
                let to = column + intersection_end.0 - start.0;
                Some(from..to.max(from + 1))
            } else {
                None
            };
            column += end.0 - start.0;
            cursor = end;
            result
        })
    }
}

/// Keep the entire row or select context around a label in UTF-16 units.
/// A bounded row needs room for two two-unit scalars and three possible marks.
#[requires(line.start().utf16 <= label.start && label.start <= label.end && label.end <= line.content_end().utf16)]
#[requires(line.clamp_utf16(label.start).utf16 == label.start && line.clamp_utf16(label.end).utf16 == label.end)]
#[requires(max_units.is_none_or(|width| width >= 7))]
#[ensures(max_units.is_none_or(|width| ret.utf16_len() <= width))]
#[ensures(max_units.is_some() || ret.gap_count() == 0)]
pub fn window<'source>(
    line: LineView<'source>,
    label: Range<Utf16Offset>,
    max_units: Option<usize>,
) -> WindowPlan<'source> {
    let row = line.start().utf16..line.content_end().utf16;
    let Some(cap) = max_units.filter(|cap| row.end.0 - row.start.0 > *cap) else {
        return new!(WindowPlan {
            first: piece(line, row.clone()),
            second: None,
            row,
        });
    };

    if let Some(flanks) = full_label_flanks(line, &row, &label, cap) {
        return new!(WindowPlan {
            first: piece(
                line,
                Utf16Offset(label.start.0 - flanks.left)..Utf16Offset(label.end.0 + flanks.right)
            ),
            second: None,
            row,
        });
    }

    split_label_window(line, row, label, cap)
}

#[requires(line.start().utf16 <= units.start && units.end <= line.content_end().utf16)]
#[requires(units.start <= units.end)]
#[requires(line.clamp_utf16(units.start).utf16 == units.start && line.clamp_utf16(units.end).utf16 == units.end)]
#[ensures(ret.units == old(units.clone()))]
fn piece<'source>(line: LineView<'source>, units: Range<Utf16Offset>) -> WindowPiece<'source> {
    let first = line.start().byte.0;
    let start = line.clamp_utf16(units.start).byte.0 - first;
    let end = line.clamp_utf16(units.end).byte.0 - first;
    new!(WindowPiece {
        text: &line.text()[start..end],
        units
    })
}

#[requires(line.start().utf16 <= offset && offset <= line.content_end().utf16)]
#[ensures(ret >= offset && ret.0 - offset.0 <= 1)]
fn ceil_boundary(line: LineView<'_>, offset: Utf16Offset) -> Utf16Offset {
    let floor = line.clamp_utf16(offset).utf16;
    if floor < offset {
        Utf16Offset(offset.0 + 1)
    } else {
        floor
    }
}

/// Retained units on the two sides of the label or middle gap.
#[invariant(left.checked_add(*right).is_some())]
#[derive(Debug, Clone, Copy)]
struct Flanks {
    left: usize,
    right: usize,
}

impl Flanks {
    #[requires(true)]
    #[ensures(ret.0 <= ret.1 && ret.2 == self.right)]
    fn rank(self) -> (usize, usize, usize) {
        (
            self.left.min(self.right),
            self.left + self.right,
            self.right,
        )
    }
}

#[requires(line.start().utf16 == row.start && line.content_end().utf16 == row.end)]
#[requires(row.start < row.end && row.start <= label.start && label.start <= label.end && label.end <= row.end)]
#[requires(line.clamp_utf16(label.start).utf16 == label.start && line.clamp_utf16(label.end).utf16 == label.end, "label endpoints must be scalar boundaries")]
#[ensures(ret.is_none_or(|flanks| flanks.left + flanks.right <= cap))]
fn full_label_flanks(
    line: LineView<'_>,
    row: &Range<Utf16Offset>,
    label: &Range<Utf16Offset>,
    cap: usize,
) -> Option<Flanks> {
    let room = cap.checked_sub(label.end.0 - label.start.0)?;
    let left = label.start.0 - row.start.0;
    let right = row.end.0 - label.end.0;
    let first = ceil_boundary(line, Utf16Offset(row.start.0 + 1)).0 - row.start.0;
    let last = row.end.0 - line.clamp_utf16(Utf16Offset(row.end.0 - 1)).utf16.0;
    let left_choices = [
        (false, Some(left..=left)),
        (true, left.checked_sub(first).map(|n| 0..=n)),
    ];
    let right_choices = [
        (false, Some(right..=right)),
        (true, right.checked_sub(last).map(|n| 0..=n)),
    ];
    let mut best: Option<Flanks> = None;
    for (cut_left, left) in left_choices {
        for (cut_right, right) in &right_choices {
            let Some((left, right)) = left.as_ref().zip(right.as_ref()) else {
                continue;
            };
            let Some(available) = room.checked_sub(usize::from(cut_left) + usize::from(*cut_right))
            else {
                continue;
            };
            let candidate = split_units(
                available,
                left,
                right,
                |units| label.start.0 - ceil_boundary(line, Utf16Offset(label.start.0 - units)).0,
                |units| line.clamp_utf16(Utf16Offset(label.end.0 + units)).utf16.0 - label.end.0,
            );
            if let Some(candidate) = candidate
                && best.is_none_or(|best| candidate.rank() > best.rank())
            {
                best = Some(candidate);
            }
        }
    }
    best
}

#[requires(line.start().utf16 == row.start && line.content_end().utf16 == row.end)]
#[requires(row.start <= label.start && label.start < label.end && label.end <= row.end)]
#[requires(line.clamp_utf16(label.start).utf16 == label.start && line.clamp_utf16(label.end).utf16 == label.end, "label endpoints must be scalar boundaries")]
#[requires(cap >= 7 && cap < row.end.0 - row.start.0)]
#[expensive_requires(full_label_flanks(line, &row, &label, cap).is_none())]
#[ensures(ret.second.is_some() && ret.utf16_len() <= cap)]
fn split_label_window<'source>(
    line: LineView<'source>,
    row: Range<Utf16Offset>,
    label: Range<Utf16Offset>,
    cap: usize,
) -> WindowPlan<'source> {
    let first_units = ceil_boundary(line, Utf16Offset(label.start.0 + 1)).0 - label.start.0;
    let last_units = label.end.0 - line.clamp_utf16(Utf16Offset(label.end.0 - 1)).utf16.0;
    let before = line
        .clamp_utf16(Utf16Offset(label.start.0.saturating_sub(1)))
        .utf16;
    let after = ceil_boundary(line, Utf16Offset((label.end.0 + 1).min(row.end.0)));
    let label_units = label.end.0 - label.start.0;
    let mut best = None;
    for start in [label.start, before] {
        for end in [label.end, after] {
            let neighbors = usize::from(start < label.start) + usize::from(end > label.end);
            let fixed = 1
                + usize::from(start > row.start)
                + usize::from(end < row.end)
                + (label.start.0 - start.0)
                + (end.0 - label.end.0);
            let Some(room) = cap.checked_sub(fixed) else {
                continue;
            };
            let Some(flanks) = split_units(
                room,
                &(first_units..=label_units - last_units),
                &(last_units..=label_units - first_units),
                |units| {
                    line.clamp_utf16(Utf16Offset(label.start.0 + units)).utf16.0 - label.start.0
                },
                |units| label.end.0 - ceil_boundary(line, Utf16Offset(label.end.0 - units)).0,
            ) else {
                continue;
            };
            let rank = (neighbors, flanks.rank(), end > label.end);
            if best.as_ref().is_none_or(|(previous, _)| rank > *previous) {
                best = Some((
                    rank,
                    new!(WindowPlan {
                        first: piece(line, start..Utf16Offset(label.start.0 + flanks.left)),
                        second: Some(piece(line, Utf16Offset(label.end.0 - flanks.right)..end)),
                        row: row.clone(),
                    }),
                ));
            }
        }
    }
    best.expect("the width fits the two labeled endpoints and three marks")
        .1
}

/// Choose the most balanced pair. Each floor function moves by at most one unit.
#[requires(left.start() <= left.end() && right.start() <= right.end())]
#[ensures(ret.is_none_or(|flanks| left.contains(&flanks.left) && right.contains(&flanks.right) && flanks.left + flanks.right <= cap))]
fn split_units(
    cap: usize,
    left: &RangeInclusive<usize>,
    right: &RangeInclusive<usize>,
    floor_left: impl Fn(usize) -> usize,
    floor_right: impl Fn(usize) -> usize,
) -> Option<Flanks> {
    let total = cap.min(left.end().saturating_add(*right.end()));
    let low = (*left.start()).max(total.saturating_sub(*right.end()));
    let high = (*left.end()).min(total.checked_sub(*right.start())?);
    if low > high {
        return None;
    }
    let ideal = (total / 2).clamp(low, high);
    // A scalar can take one extra unit on either side. Check the adjacent
    // budgets on both sides to preserve balance and use that spare unit.
    (ideal.saturating_sub(2)..=ideal.saturating_add(2).min(high))
        .filter(|units| left.contains(units))
        .filter_map(|units| {
            let left_units = floor_left(units);
            if left_units > units || !left.contains(&left_units) {
                return None;
            }
            let right_budget = (total - left_units).min(*right.end());
            let right_units = floor_right(right_budget);
            (right_units <= right_budget && right.contains(&right_units)).then(|| {
                new!(Flanks {
                    left: left_units,
                    right: right_units
                })
            })
        })
        .max_by_key(|flanks| flanks.rank())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{IndexedSource, LineConvention};

    #[test]
    #[should_panic(expected = "label endpoints must be scalar boundaries")]
    #[requires(true)]
    #[ensures(true)]
    fn full_label_rejects_start_inside_a_scalar() {
        let source = IndexedSource::borrowed("a😀bbbbbbb");
        let line = source.line(0, LineConvention::Lf).unwrap();
        let row = line.start().utf16..line.content_end().utf16;
        full_label_flanks(line, &row, &(Utf16Offset(2)..Utf16Offset(7)), 7);
    }

    #[test]
    #[should_panic(expected = "label endpoints must be scalar boundaries")]
    #[requires(true)]
    #[ensures(true)]
    fn split_label_rejects_end_inside_a_scalar() {
        let source = IndexedSource::borrowed("a😀bbbbbbb");
        let line = source.line(0, LineConvention::Lf).unwrap();
        let row = line.start().utf16..line.content_end().utf16;
        split_label_window(line, row, Utf16Offset(0)..Utf16Offset(2), 7);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn split_rejects_floor_results_above_their_budgets() {
        // The left range reaches above the budgets that the callback sees. Without the
        // `left_units > units` guard, `(3, 1)` and `(4, 0)` would qualify.
        let left = 2..=4;
        let right = 0..=4;
        assert!(split_units(4, &left, &right, |n| n + 1, std::convert::identity).is_none());
        assert!(split_units(4, &left, &right, std::convert::identity, |n| n + 1).is_none());
    }

    #[cfg(feature = "expensive_contracts")]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn piece_rejects_incorrect_utf16_length() {
        assert!(
            bityzba::try_new!(WindowPiece {
                text: "😀",
                units: Utf16Offset(0)..Utf16Offset(1),
            })
            .is_err()
        );
    }
}
