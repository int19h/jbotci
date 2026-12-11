use std::ops::Range;

#[allow(unused_imports)]
use bityzba::{ensures, invariant, new, requires};

/// An offset measured in terminal cells.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TerminalCellOffset(pub usize);

/// An offset in a row after its terminal replacements.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct NormalizedScalarOffset(pub usize);

/// A retained run or a gap in one row.
#[invariant(start < end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowPiece<Unit: Ord> {
    start: Unit,
    end: Unit,
    retained: bool,
}

impl<Unit: Copy + Ord> WindowPiece<Unit> {
    #[requires(true)]
    #[ensures(ret.start < ret.end)]
    pub fn range(&self) -> Range<Unit> {
        self.start..self.end
    }

    #[requires(true)]
    #[ensures(ret == self.retained)]
    pub fn is_retained(&self) -> bool {
        self.retained
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|intersection| intersection.start < intersection.end))]
    pub fn label_intersection(&self, label: Range<Unit>) -> Option<Range<Unit>> {
        let start = self.start.max(label.start);
        let end = self.end.min(label.end);
        (self.retained && start < end).then_some(start..end)
    }
}

/// A partition of a row into retained runs and omissions in the caller's unit.
#[invariant(start <= end)]
#[invariant(pieces.first().is_none_or(|piece| piece.start == *start))]
#[invariant(pieces.last().is_none_or(|piece| piece.end == *end))]
#[invariant(pieces.is_empty() == (start == end))]
#[derive(Debug)]
pub struct WindowPlan<Unit: Ord> {
    start: Unit,
    end: Unit,
    pieces: Vec<WindowPiece<Unit>>,
}

impl<Unit: Copy + Ord> WindowPlan<Unit> {
    /// Retain the ordered ranges within the whole row.
    #[requires(row.start <= row.end)]
    #[requires(retained.iter().all(|range| row.start <= range.start && range.start <= range.end && range.end <= row.end))]
    #[requires(retained.windows(2).all(|ranges| ranges[0].end <= ranges[1].start))]
    #[ensures(true)]
    #[bityzba::expensive_ensures(ret.pieces.windows(2).all(|pieces| pieces[0].end == pieces[1].start))]
    pub fn new(row: Range<Unit>, retained: &[Range<Unit>]) -> Self {
        let mut pieces = Vec::new();
        let mut cursor = row.start;
        for range in retained.iter().filter(|range| range.start < range.end) {
            if cursor < range.start {
                pieces.push(new!(WindowPiece {
                    start: cursor,
                    end: range.start,
                    retained: false
                }));
            }
            pieces.push(new!(WindowPiece {
                start: range.start,
                end: range.end,
                retained: true
            }));
            cursor = range.end;
        }
        if cursor < row.end {
            pieces.push(new!(WindowPiece {
                start: cursor,
                end: row.end,
                retained: false
            }));
        }
        new!(WindowPlan {
            start: row.start,
            end: row.end,
            pieces
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn pieces(&self) -> &[WindowPiece<Unit>] {
        &self.pieces
    }
}
