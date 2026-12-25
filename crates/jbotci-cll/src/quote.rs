//! Quotation marks in plain text.
//!
//! The book marks a quotation with `<quote>`. The HTML renderer writes it
//! as `<q>`, and a browser shows `<q>` with the quotation marks of English:
//! “…” for a quotation, ‘…’ for a quotation inside it, then “…” again, and
//! so on. The book's own Markdown build (`docbook_to_gfm.rb`, tag v1.5.0)
//! uses the same marks. Plain text has no `<q>`, so it writes the marks
//! itself, by this one rule, on every path that reads a `<quote>`. Without
//! the marks, a mentioned word reads as a used word: «“Small” is an English
//! word» would read `Small is an English word`.

use roxmltree::Node;

#[allow(unused_imports)]
use bityzba::{ensures, invariant, new, requires};

/// The number of quotations around a point of the text.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QuoteDepth {
    enclosing: usize,
}

/// The opening and closing marks of one quotation: a matched pair of double
/// or of single marks.
#[invariant(
    (*open, *close) == ('\u{201c}', '\u{201d}') || (*open, *close) == ('\u{2018}', '\u{2019}'),
    "the marks are a matched pair of English quotation marks"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QuoteMarks {
    pub(crate) open: char,
    pub(crate) close: char,
}

impl QuoteDepth {
    /// The depth of text that no quotation encloses.
    pub(crate) const OUTSIDE: Self = Self { enclosing: 0 };

    /// The depth of `node` in the book: the number of `<quote>` elements
    /// that enclose it. The marks of a `<quote>` depend on this depth in the
    /// whole document, as a browser counts them, and not on where a reader
    /// of the text starts.
    #[requires(true)]
    #[ensures(ret.enclosing <= node.ancestors().count())]
    pub(crate) fn of_node(node: Node<'_, '_>) -> Self {
        Self {
            enclosing: node
                .ancestors()
                .skip(1)
                .filter(|ancestor| ancestor.has_tag_name("quote"))
                .count(),
        }
    }

    /// The depth of the text inside a quotation at this depth.
    #[requires(self.enclosing < usize::MAX)]
    #[ensures(ret.enclosing == self.enclosing + 1)]
    pub(crate) fn inside(self) -> Self {
        Self {
            enclosing: self.enclosing + 1,
        }
    }

    /// The marks of a quotation at this depth: double marks outside any
    /// quotation and at every even depth, single marks at every odd depth.
    #[requires(true)]
    #[ensures(self.enclosing.is_multiple_of(2) == (ret.open == '\u{201c}'))]
    pub(crate) fn marks(self) -> QuoteMarks {
        if self.enclosing.is_multiple_of(2) {
            new!(QuoteMarks {
                open: '\u{201c}',
                close: '\u{201d}',
            })
        } else {
            new!(QuoteMarks {
                open: '\u{2018}',
                close: '\u{2019}',
            })
        }
    }
}

/// Whether a reader of the book's XML writes the marks of quotations.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuotationMarks {
    /// Every text that people read, search or embed has the marks.
    Written,
    /// Only the hash behind a synthetic block id reads the text without the
    /// marks, so that the published ids stay the same.
    Omitted,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The marks alternate with depth, and a `<quote>` counts only the
    /// quotations around it, not itself.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn marks_alternate_with_the_depth_in_the_document() {
        let document = roxmltree::Document::parse(
            "<para><quote>a <quote>b <quote>c</quote></quote></quote></para>",
        )
        .expect("the probe parses");
        let marks = document
            .descendants()
            .filter(|node| node.has_tag_name("quote"))
            .map(|node| {
                let marks = QuoteDepth::of_node(node).marks();
                (marks.open, marks.close)
            })
            .collect::<Vec<_>>();
        assert_eq!(
            marks,
            [
                ('\u{201c}', '\u{201d}'),
                ('\u{2018}', '\u{2019}'),
                ('\u{201c}', '\u{201d}'),
            ]
        );
        assert_eq!(
            QuoteDepth::OUTSIDE.inside().inside(),
            QuoteDepth { enclosing: 2 }
        );
    }
}
