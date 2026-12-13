#[allow(unused_imports)]
use bityzba::invariant;

/// An offset measured in terminal cells.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TerminalCellOffset(pub usize);

/// An offset in a row after its terminal replacements.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct NormalizedScalarOffset(pub usize);
