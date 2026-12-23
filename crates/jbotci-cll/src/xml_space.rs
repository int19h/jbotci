//! Whitespace in the book's XML.
//!
//! XML defines four whitespace characters: U+0020, U+0009, U+000A and U+000D.
//! Only these separate words in the book. Every other character is content.
//! In particular, U+00A0 (no-break space) is content: the book uses it where
//! the printed edition must keep two pieces on one line, or to pad a phrase.
//! Rust's `char::is_whitespace` and `str::trim` treat U+00A0 as whitespace, so
//! code that reads book text uses the functions here instead.
//!
//! The plain-text projection (search text and embedding input) and both
//! Markdown dialects are text outputs. They write U+00A0 as an ordinary
//! space, so they use the `plain_space` functions here.

use std::borrow::Cow;

#[allow(unused_imports)]
use bityzba::{ensures, requires};

/// U+00A0, the one non-XML space that the book uses as content.
pub(crate) const NO_BREAK_SPACE: char = '\u{a0}';

/// Whether `character` is XML whitespace.
#[requires(true)]
#[ensures(ret == matches!(character, ' ' | '\t' | '\n' | '\r'))]
pub(crate) const fn is_xml_space(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\n' | '\r')
}

/// Whether a text output writes `character` as a space: XML whitespace or
/// U+00A0.
#[requires(true)]
#[ensures(ret == (is_xml_space(character) || character == NO_BREAK_SPACE))]
pub(crate) const fn is_plain_space(character: char) -> bool {
    is_xml_space(character) || character == NO_BREAK_SPACE
}

/// Whether `text` has no character other than XML whitespace. The empty
/// text counts.
#[requires(true)]
#[ensures(ret == text.chars().all(is_xml_space))]
pub(crate) fn is_all_xml_space(text: &str) -> bool {
    text.chars().all(is_xml_space)
}

/// `text` without XML whitespace at either end.
#[requires(true)]
#[ensures(!ret.starts_with(is_xml_space) && !ret.ends_with(is_xml_space))]
#[ensures(text.contains(ret))]
pub(crate) fn trim_xml_space(text: &str) -> &str {
    text.trim_matches(is_xml_space)
}

/// `text` without XML whitespace at its start.
#[requires(true)]
#[ensures(!ret.starts_with(is_xml_space) && text.ends_with(ret))]
pub(crate) fn trim_xml_space_start(text: &str) -> &str {
    text.trim_start_matches(is_xml_space)
}

/// `text` without XML whitespace at its end.
#[requires(true)]
#[ensures(!ret.ends_with(is_xml_space) && text.starts_with(ret))]
pub(crate) fn trim_xml_space_end(text: &str) -> &str {
    text.trim_end_matches(is_xml_space)
}

/// The words of `text` as a text output sees them: the pieces between runs
/// of XML whitespace and U+00A0. No piece is empty.
#[requires(true)]
#[ensures(true)]
pub(crate) fn split_plain_space(text: &str) -> impl Iterator<Item = &str> {
    text.split(is_plain_space).filter(|word| !word.is_empty())
}

/// `text` as plain text: search text and embedding input. Each run of XML
/// whitespace and U+00A0 becomes one U+0020, and neither end has a space.
#[requires(true)]
#[ensures(!ret.contains(is_plain_space_other_than_space) && !ret.contains("  "))]
#[ensures(!ret.starts_with(' ') && !ret.ends_with(' '))]
pub(crate) fn plain_text_projection(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for word in split_plain_space(text) {
        if !output.is_empty() {
            output.push(' ');
        }
        output.push_str(word);
    }
    output
}

/// Whether `character` is a space of a text output other than U+0020.
#[requires(true)]
#[ensures(ret == (is_plain_space(character) && character != ' '))]
fn is_plain_space_other_than_space(character: char) -> bool {
    is_plain_space(character) && character != ' '
}

/// `text` as prose in a text output (Markdown). Each U+00A0 becomes an
/// ordinary space. Prose joins a run of ordinary spaces into one, so a run
/// of whitespace that holds a U+00A0 becomes one U+0020. Text without U+00A0
/// comes back unchanged.
#[requires(true)]
#[ensures(!ret.contains(NO_BREAK_SPACE))]
#[ensures(!text.contains(NO_BREAK_SPACE) -> matches!(ret, Cow::Borrowed(_)))]
pub(crate) fn plain_prose_text(text: &str) -> Cow<'_, str> {
    if !text.contains(NO_BREAK_SPACE) {
        return Cow::Borrowed(text);
    }
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(is_plain_space) {
        output.push_str(&rest[..start]);
        let run = &rest[start..];
        let length = run
            .find(|character| !is_plain_space(character))
            .unwrap_or(run.len());
        let (space, after) = run.split_at(length);
        if space.contains(NO_BREAK_SPACE) {
            output.push(' ');
        } else {
            output.push_str(space);
        }
        rest = after;
    }
    output.push_str(rest);
    Cow::Owned(output)
}

/// `text` as preformatted text in a text output (a Markdown code block).
/// Preformatted text keeps each space, so each U+00A0 becomes one U+0020.
#[requires(true)]
#[ensures(!ret.contains(NO_BREAK_SPACE))]
#[ensures(ret.chars().count() == text.chars().count())]
pub(crate) fn plain_preformatted_text(text: &str) -> Cow<'_, str> {
    if text.contains(NO_BREAK_SPACE) {
        Cow::Owned(text.replace(NO_BREAK_SPACE, " "))
    } else {
        Cow::Borrowed(text)
    }
}

#[cfg(test)]
mod xml_space_tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn only_the_four_xml_characters_are_xml_space() {
        for code in 0..=0x10FFFF {
            let Some(character) = char::from_u32(code) else {
                continue;
            };
            assert_eq!(
                is_xml_space(character),
                matches!(code, 0x20 | 0x09 | 0x0A | 0x0D),
                "U+{code:04X}"
            );
        }
        assert_eq!(trim_xml_space("\u{a0} a \u{a0}\n"), "\u{a0} a \u{a0}");
        assert_eq!(trim_xml_space_start(" \t\u{a0}a "), "\u{a0}a ");
        assert_eq!(trim_xml_space_end(" a\u{a0}\r\n"), " a\u{a0}");
        assert_eq!(
            split_plain_space(" a\u{a0}b \n c ").collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        assert!(is_all_xml_space(""));
        assert!(!is_all_xml_space(" \u{a0} "));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn text_outputs_write_a_no_break_space_as_a_space() {
        assert_eq!(
            plain_prose_text("using\u{a0} means\u{a0} x"),
            "using means x"
        );
        assert_eq!(plain_prose_text("lo\u{a0}broda"), "lo broda");
        assert_eq!(plain_prose_text("\u{a0}\u{a0}a"), " a");
        assert_eq!(plain_prose_text("a  b\nc"), "a  b\nc");
        assert!(matches!(plain_prose_text("a  b"), Cow::Borrowed(_)));
        assert_eq!(plain_preformatted_text("a\u{a0}\u{a0} b"), "a   b");
    }
}
