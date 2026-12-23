//! Whitespace in the book's XML.
//!
//! XML defines four whitespace characters: U+0020, U+0009, U+000A and U+000D.
//! Only these separate words in the book. Every other character is content.
//! In particular, U+00A0 (no-break space) is content: the book uses it where
//! the printed edition must keep two pieces on one line, or to pad a phrase.
//! Rust's `char::is_whitespace` and `str::trim` treat U+00A0 as whitespace, so
//! code that reads book text uses the functions here instead.
//! `xml_space_tests::book_text_uses_only_xml_space` checks the source of the
//! crate for this.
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

/// The words of `text`: the pieces between runs of XML whitespace. No piece
/// is empty.
#[requires(true)]
#[ensures(true)]
pub(crate) fn split_xml_space(text: &str) -> impl Iterator<Item = &str> {
    text.split(is_xml_space).filter(|word| !word.is_empty())
}

/// The words of `text` as a text output sees them: the pieces between runs
/// of XML whitespace and U+00A0. No piece is empty.
#[requires(true)]
#[ensures(true)]
pub(crate) fn split_plain_space(text: &str) -> impl Iterator<Item = &str> {
    text.split(is_plain_space).filter(|word| !word.is_empty())
}

/// Appends `text` to `out` with each run of XML whitespace written as one
/// U+0020. The ends are not trimmed.
#[requires(true)]
#[ensures(out.len() <= old(out.len()) + text.len())]
#[ensures(!out[old(out.len())..].contains(['\t', '\n', '\r']))]
pub(crate) fn collapse_xml_space(text: &str, out: &mut String) {
    let mut previous_was_space = false;
    for character in text.chars() {
        if is_xml_space(character) {
            if !previous_was_space {
                out.push(' ');
                previous_was_space = true;
            }
        } else {
            out.push(character);
            previous_was_space = false;
        }
    }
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
            split_xml_space(" a\u{a0}b \n c ").collect::<Vec<_>>(),
            ["a\u{a0}b", "c"]
        );
        assert_eq!(
            split_plain_space(" a\u{a0}b \n c ").collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        let mut collapsed = String::new();
        collapse_xml_space(" a \t\n\u{a0} b\u{2003}", &mut collapsed);
        assert_eq!(collapsed, " a \u{a0} b\u{2003}");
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

    /// Book text must not use Rust's Unicode whitespace functions, which
    /// treat U+00A0 as whitespace. Each allowed use is listed here with the
    /// reason: it reads input that is not book text, or it states a rule of
    /// another format.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn book_text_uses_only_xml_space() {
        const FORBIDDEN: [&str; 10] = [
            "char::is_whitespace",
            ".is_whitespace()",
            "is_ascii_whitespace",
            ".trim()",
            ".trim_start()",
            ".trim_end()",
            ".trim_left()",
            ".trim_right()",
            "trim_ascii",
            "split_whitespace",
        ];
        // (file, exact line content after indentation, reason)
        const ALLOWED: &[(&str, &str, &str)] = &[
            (
                "vendor_metadata.rs",
                ".all(|(key, value)| !key.is_empty() && !value.is_empty() && value.trim() == value.as_str()))",
                "the .env file of the edition is not book text",
            ),
            (
                "vendor_metadata.rs",
                "if line.trim().is_empty() || line.starts_with('#') {",
                "the .env file of the edition is not book text",
            ),
            (
                "vendor_metadata.rs",
                "#[ensures(ret.as_ref().is_ok_and(|value| !value.is_empty() && value.trim() == value.as_str())",
                "the .env file of the edition is not book text",
            ),
            (
                "vendor_metadata.rs",
                "if value.trim() != value {",
                "the .env file of the edition is not book text",
            ),
            (
                "render/discord.rs",
                "#[ensures(ret == (character == '\\u{feff}' || (character.is_whitespace() && character != '\\u{0085}')))]",
                "Discord's parser uses JavaScript whitespace",
            ),
            (
                "render/discord.rs",
                "character == '\\u{feff}' || (character.is_whitespace() && character != '\\u{0085}')",
                "Discord's parser uses JavaScript whitespace",
            ),
            (
                "render/discord.rs",
                "character == '\\u{feff}' || (character.is_whitespace() && character != '\\u{0085}');",
                "Discord's parser uses JavaScript whitespace",
            ),
            (
                "search.rs",
                "let query = query.trim().to_owned();",
                "a search query is user input, not book text",
            ),
            (
                "links.rs",
                ".trim()",
                "a reference is user input, and book ids, numbers and labels have no edge whitespace",
            ),
        ];
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        let mut directories = vec![root.clone()];
        while let Some(directory) = directories.pop() {
            for entry in std::fs::read_dir(&directory).expect("source directory") {
                let path = entry.expect("source entry").path();
                if path.is_dir() {
                    directories.push(path);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    files.push(path);
                }
            }
        }
        let mut used = vec![false; ALLOWED.len()];
        let mut offenders = Vec::new();
        for path in files {
            let relative = path
                .strip_prefix(&root)
                .expect("under src")
                .to_string_lossy()
                .replace('\\', "/");
            if relative == "xml_space.rs" {
                continue;
            }
            let source = std::fs::read_to_string(&path).expect("source file");
            for (number, line) in source.lines().enumerate() {
                if !FORBIDDEN.iter().any(|name| line.contains(name)) {
                    continue;
                }
                let content = line.trim_matches(|character| character == ' ');
                match ALLOWED
                    .iter()
                    .position(|(file, allowed, _)| *file == relative && *allowed == content)
                {
                    Some(index) => used[index] = true,
                    None => offenders.push(format!("{relative}:{}: {content}", number + 1)),
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "book text must use the xml_space functions:\n{}",
            offenders.join("\n")
        );
        let stale = ALLOWED
            .iter()
            .zip(&used)
            .filter(|(_, used)| !**used)
            .map(|((file, line, _), _)| format!("{file}: {line}"))
            .collect::<Vec<_>>();
        assert!(
            stale.is_empty(),
            "stale allow-list entries:\n{}",
            stale.join("\n")
        );
    }
}
