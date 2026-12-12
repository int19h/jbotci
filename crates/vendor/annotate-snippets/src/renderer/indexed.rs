//! An optional source index for folded, graphical causes.

use core::fmt::Debug;
use core::ops::Range;

/// Width and whitespace information for one physical line.
#[cfg_attr(feature = "jbotci-indexed", bityzba::invariant(true))]
#[derive(Debug, Clone, Copy)]
pub struct IndexedLine {
    pub raw_width: usize,
    pub normalized_width: usize,
    pub leading_whitespace: usize,
    pub first_normalized_non_space: Option<usize>,
    pub has_non_space: bool,
    pub shows_in_multiline_tail: bool,
}

/// Coordinates before whitespace replacement.
#[cfg_attr(feature = "jbotci-indexed", bityzba::invariant(true))]
#[derive(Debug, Clone, Copy)]
pub struct IndexedLocation {
    pub line: usize,
    pub scalar: usize,
    pub display: usize,
}

/// The legacy drawing offsets and retained portions of a normalized line.
#[cfg_attr(feature = "jbotci-indexed", bityzba::invariant(true))]
#[derive(Debug)]
pub struct IndexedWindow {
    pub display_left: usize,
    pub left_marker_width: usize,
    pub right_marker_replaced_scalars: Option<usize>,
    pub legacy_source: Range<usize>,
}

/// Indexed access to the same text the caller supplied to `Snippet::source`.
///
/// Lines and offsets are zero-based. A line range excludes its terminator.
/// Normalized ranges use scalar coordinates after tab and control replacement.
pub trait IndexedCause: Debug {
    fn text(&self) -> &str;
    fn line_text(&self, line: usize) -> Option<&str>;
    fn line(&self, line: usize) -> IndexedLine;
    fn location(&self, byte: usize, is_start: bool) -> IndexedLocation;
    fn past_line_content(&self, byte: usize) -> bool;
    fn newline_count(&self, end: usize) -> usize;
    fn window(
        &self,
        line: usize,
        left: usize,
        right: usize,
        left_marker: bool,
        right_marker: bool,
        marker_width: usize,
    ) -> IndexedWindow;
    fn normalized_char(&self, line: usize, scalar: usize) -> char;
    fn normalized_bytes(&self, line: usize, range: Range<usize>) -> usize;

    /// Count indexed layout operations without expanding runs.
    #[cfg(feature = "indexed-work")]
    fn record_layout_work(&self, _rows: usize, _writes: usize, _emitted_scalars: usize) {}
}

/// The renderer's width for one original or replacement scalar.
#[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
#[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(ret <= 4))]
pub fn scalar_width(character: char) -> usize {
    super::char_width(character)
}

/// The renderer's replacement for a scalar, if one exists.
#[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
#[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(ret.is_none_or(|replacement| replacement.len() <= 4)))]
pub fn scalar_replacement(character: char) -> Option<&'static str> {
    super::graphics::OUTPUT_REPLACEMENTS
        .binary_search_by_key(&character, |(key, _)| *key)
        .ok()
        .map(|index| super::graphics::OUTPUT_REPLACEMENTS[index].1)
}
