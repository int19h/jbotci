//! Rules for writing GitHub Markdown.
//!
//! cukta's GitHub Markdown and gentufa's mekso Markdown both write through
//! this crate, so the two tools cannot drift apart. The crate depends on
//! nothing else in the workspace, so both renderers can use it without a
//! dependency cycle.
//!
//! The crate has three writers:
//!
//! - [`write_github_inline_math`] and [`write_github_display_math`] write TeX
//!   math.
//! - [`write_github_text`] writes text that must show exactly as it is. No
//!   character in it starts Markdown markup or HTML.
//! - [`write_github_markup_text`] writes text whose Markdown markup stays
//!   live, but which cannot start HTML.
//!
//! Both text writers use one rule for `<` and `&`: each one gets a
//! backslash. CommonMark lets a backslash escape any ASCII punctuation, so
//! `\<` always shows `<` and `\&` always shows `&`. The rule looks at no
//! other character. So it also holds when a caller joins the output of
//! several calls, for example a `<` at the end of one text and a letter at
//! the start of the next one.

use std::fmt;
use std::ops::Deref;

#[allow(unused_imports)]
use bityzba::{ensures, expensive_ensures, invariant, requires};

/// Writes `tex` as inline math: `` $`tex`$ ``.
///
/// GitHub parses `$…$` as Markdown before it reads the math, so `_`, `*`,
/// `\{` and `\,` in the TeX can break the formula. The backticks protect the
/// TeX from Markdown. A backtick in `tex` would end the protected span
/// early, and no other inline form is safe on GitHub. So a caller must never
/// pass one. cukta's import rejects a formula whose TeX has a backtick, and
/// gentufa's TeX writer reports an error for one.
#[requires(!tex.contains('`'), "GitHub inline math cannot hold a backtick")]
#[ensures(true)]
pub fn write_github_inline_math(output: &mut impl fmt::Write, tex: &str) -> fmt::Result {
    output.write_str("$`")?;
    output.write_str(tex)?;
    output.write_str("`$")
}

/// Writes `tex` as display math: `$$` on its own line before and after it.
///
/// GitHub already protects display math that has `$$` on its own lines. The
/// output ends after the closing `$$` with no line ending. The caller ends
/// the block.
#[requires(!tex.lines().any(|line| line.trim() == "$$"), "a line of the TeX cannot close the block")]
#[ensures(true)]
pub fn write_github_display_math(output: &mut impl fmt::Write, tex: &str) -> fmt::Result {
    output.write_str("$$\n")?;
    output.write_str(tex)?;
    output.write_str("\n$$")
}

/// True when `character` can start HTML or a character reference: `<` can
/// start a tag, a comment or an autolink, and `&` can start an entity or a
/// numeric reference. Both text writers put a backslash before each one.
#[requires(true)]
#[ensures(ret == matches!(character, '<' | '&'))]
fn starts_html(character: char) -> bool {
    matches!(character, '<' | '&')
}

/// True when `character` can start GitHub inline markup or HTML at any
/// position, so [`write_github_text`] puts a backslash before it.
///
/// A dot is not in this set, so a pause dot such as the one in `.ui` stays
/// as it is. A dot gets a backslash only when it completes an ordered-list
/// marker at the start of a line. `!` is not in this set either: `[` always
/// gets a backslash, so a `!` before it cannot start an image.
#[requires(true)]
#[ensures(starts_html(character) -> ret)]
fn starts_inline_markup(character: char) -> bool {
    starts_html(character)
        || matches!(
            character,
            '\\' | '`' | '*' | '_' | '[' | ']' | '(' | ')' | '>' | '~' | '$' | '^' | '|'
        )
}

/// Writes `text` with a backslash before each `<` and `&`, so the text cannot
/// start HTML or a character reference. Nothing else changes, so Markdown
/// markup in the text stays live.
#[requires(true)]
#[ensures(true)]
#[expensive_ensures(
    ret.is_err()
        || output[old(output.len())..].replace("\\<", "<").replace("\\&", "&") == text,
    "only a backslash before each `<` and `&` is added"
)]
#[expensive_ensures(
    ret.is_err() || {
        let written = &output[old(output.len())..];
        written
            .char_indices()
            .all(|(index, character)| !starts_html(character) || written[..index].ends_with('\\'))
    },
    "each `<` and `&` has a backslash"
)]
pub fn write_github_markup_text<W>(output: &mut W, text: &str) -> fmt::Result
where
    W: fmt::Write + Deref<Target = str>,
{
    let mut start = 0;
    for (index, character) in text.char_indices() {
        if starts_html(character) {
            output.write_str(&text[start..index])?;
            output.write_char('\\')?;
            start = index;
        }
    }
    output.write_str(&text[start..])
}

/// Where the next text starts, for [`write_github_text`].
///
/// A line marker, such as `#` or `-`, is markup only at the start of a line,
/// and a setext underline or a one-column table line only under a line that
/// has text. So the writer needs to know both facts about the text that the
/// caller wrote before. Each combination is valid: for example, a text can
/// start a line under a line that has text, or continue a line that has no
/// text yet.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GithubLinePosition {
    /// The next text starts a line.
    pub at_line_start: bool,
    /// The last line written so far has text, so a setext underline or a
    /// one-column table line on the next line would apply to it.
    pub previous_line_has_text: bool,
}

impl GithubLinePosition {
    /// The start of a document, or of a block that stands alone.
    pub const DOCUMENT_START: Self = Self {
        at_line_start: true,
        previous_line_has_text: false,
    };

    /// The middle of a line that already has text.
    pub const AFTER_TEXT: Self = Self {
        at_line_start: false,
        previous_line_has_text: true,
    };
}

/// Writes `text` so that GitHub shows it exactly as it is.
///
/// Each character that can start inline markup or HTML gets a backslash. A
/// line marker at the start of a line also stays text: a heading, a bullet,
/// an ordered list, a thematic break, and, under a line with text, a setext
/// underline or a one-column table line. An indented code block stays text
/// too. A line ends at LF, CRLF or a lone CR, and the ending stays in the
/// output.
///
/// `position` says where `text` starts, and the writer moves it to where the
/// text ends. An empty text leaves it as it is. GitHub can still turn a bare
/// address into a link. This writer does not stop that.
#[requires(true)]
#[ensures(ret.is_err() || !text.is_empty() || *position == old(*position))]
#[ensures(ret.is_err() || text.is_empty() || position.at_line_start == text.ends_with(['\n', '\r']))]
#[ensures(ret.is_err() || text.is_empty() == (output.len() == old(output.len())))]
#[expensive_ensures(
    ret.is_err() || escaped_lines_stay_text(&output[old(output.len())..], old(*position)),
    "no line of the output starts a line marker"
)]
#[expensive_ensures(
    ret.is_err() || !output[old(output.len())..].contains("]("),
    "the output holds no link destination"
)]
pub fn write_github_text<W>(
    output: &mut W,
    text: &str,
    position: &mut GithubLinePosition,
) -> fmt::Result
where
    W: fmt::Write + Deref<Target = str>,
{
    if text.is_empty() {
        return Ok(());
    }
    for (index, (line, ending)) in commonmark_lines(text).into_iter().enumerate() {
        let starts_line = position.at_line_start || index > 0;
        write_github_line(output, line, starts_line, position.previous_line_has_text)?;
        output.write_str(ending)?;
        // Line zero of a text that continues a line already has text before
        // it, so a blank line zero still counts as text. Every later line
        // uses the CommonMark blank-line rule: only a space or a tab is
        // blank. A no-break space is text.
        position.previous_line_has_text =
            (index == 0 && !position.at_line_start) || commonmark_line_has_text(line);
    }
    position.at_line_start = text.ends_with(['\n', '\r']);
    Ok(())
}

/// The lines of `text`, each with its ending: LF, CRLF or a lone CR. The
/// last piece has no ending. When `text` ends with a line ending, that last
/// piece is empty and is not a line.
#[requires(true)]
#[ensures(!ret.is_empty())]
#[ensures(ret.last().is_some_and(|(_, ending)| ending.is_empty()))]
#[ensures(ret.iter().all(|(line, ending)| {
    !line.contains(['\n', '\r']) && matches!(*ending, "" | "\n" | "\r" | "\r\n")
}))]
#[ensures(ret.iter().map(|(line, ending)| line.len() + ending.len()).sum::<usize>() == text.len())]
pub fn commonmark_lines(text: &str) -> Vec<(&str, &str)> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\n' => {
                lines.push((&text[start..index], "\n"));
                index += 1;
                start = index;
            }
            b'\r' => {
                let ending = if bytes.get(index + 1) == Some(&b'\n') {
                    "\r\n"
                } else {
                    "\r"
                };
                lines.push((&text[start..index], ending));
                index += ending.len();
                start = index;
            }
            _ => index += 1,
        }
    }
    lines.push((&text[start..], ""));
    lines
}

/// True when `line` is not blank by the CommonMark rule: it holds a
/// character other than a space or a tab.
#[requires(true)]
#[ensures(ret -> !line.is_empty())]
pub fn commonmark_line_has_text(line: &str) -> bool {
    line.bytes().any(|byte| byte != b' ' && byte != b'\t')
}

/// Writes one line for [`write_github_text`].
///
/// If `starts_line` is set, a heading, a list or a thematic break on this
/// line stays text. If `under_text` is also set, a setext underline stays
/// text, and so does a one-column table line. An indented code block stays
/// text when the line starts the text or follows a blank line.
#[requires(!line.contains(['\n', '\r']))]
#[ensures(true)]
fn write_github_line(
    output: &mut impl fmt::Write,
    line: &str,
    starts_line: bool,
    under_text: bool,
) -> fmt::Result {
    // An indented code block is a non-blank line whose indent reaches four
    // columns. It opens when the line starts the text or follows a blank line.
    // A backslash before a space is not an escape. `&#32;` or `&#9;` is
    // ordinary text, so the indent is gone. The other characters stay in
    // place. Marker rules do not run on this line, so `    ---` does not
    // become a thematic break.
    if starts_line
        && !under_text
        && let Some(indent) = indented_code_byte(line)
    {
        output.write_str(if indent == b' ' { "&#32;" } else { "&#9;" })?;
        return write_github_inline(output, &line[1..]);
    }
    let mut rest = line;
    if starts_line {
        let bytes = line.as_bytes();
        let indent = bytes
            .iter()
            .take(3)
            .take_while(|byte| **byte == b' ')
            .count();
        // A fourth space starts an indented code line, which has no marker.
        if bytes.get(indent) != Some(&b' ') {
            let tail = &line[indent..];
            let skip = line_marker_bytes(tail).or_else(|| {
                (under_text && (setext_underline(tail) || one_column_delimiter(tail))).then_some(1)
            });
            if let Some(skip) = skip {
                output.write_str(&line[..indent])?;
                write_github_marker(output, &tail[..skip])?;
                rest = &tail[skip..];
            }
        }
    }
    write_github_inline(output, rest)
}

/// Writes inline text with a backslash before each markup character.
#[requires(true)]
#[ensures(true)]
fn write_github_inline(output: &mut impl fmt::Write, text: &str) -> fmt::Result {
    for character in text.chars() {
        if starts_inline_markup(character) {
            output.write_char('\\')?;
        }
        output.write_char(character)?;
    }
    Ok(())
}

/// Writes `marker` so GitHub does not read it as a heading, a list or a
/// break.
///
/// `marker` is one of `#`, `-`, `+`, `*`, `_`, `=` and `:`, or one or more
/// ASCII digits and then `.`.
#[requires({
    let bytes = marker.as_bytes();
    matches!(bytes, [b'#' | b'-' | b'+' | b'*' | b'_' | b'=' | b':'])
        || (bytes.len() >= 2
            && bytes[..bytes.len() - 1].iter().all(u8::is_ascii_digit)
            && bytes.last() == Some(&b'.'))
})]
#[ensures(true)]
fn write_github_marker(output: &mut impl fmt::Write, marker: &str) -> fmt::Result {
    if let Some(digits) = marker.strip_suffix('.') {
        output.write_str(digits)?;
        return output.write_str("\\.");
    }
    output.write_char('\\')?;
    output.write_str(marker)
}

/// The bytes of a heading, bullet, ordered-list or thematic-break marker at
/// the start of `tail`.
///
/// The caller has already skipped up to three leading spaces. A heading is
/// one to six `#` and then a space, a tab or the end of the line. A bullet is
/// `-` or `+` and then a space, a tab or the end of the line. An ordered list
/// is one to nine digits, a `.`, and then a space, a tab or the end of the
/// line.
#[requires(true)]
#[ensures(ret.is_none_or(|skip| skip > 0 && skip <= tail.len()))]
fn line_marker_bytes(tail: &str) -> Option<usize> {
    let bytes = tail.as_bytes();
    let ends_marker = |at: usize| {
        bytes
            .get(at)
            .is_none_or(|byte| matches!(byte, b' ' | b'\t'))
    };
    let &first = bytes.first()?;
    let hashes = bytes.iter().take_while(|byte| **byte == b'#').count();
    if (1..=6).contains(&hashes) && ends_marker(hashes) {
        return Some(1);
    }
    if matches!(first, b'-' | b'+') && ends_marker(1) {
        return Some(1);
    }
    let digits = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if (1..=9).contains(&digits) && bytes.get(digits) == Some(&b'.') && ends_marker(digits + 1) {
        return Some(digits + 1);
    }
    thematic_break_bytes(tail)
}

/// One when `tail` is a thematic break, so the caller escapes its first
/// byte: three or more of the same `-`, `*` or `_`, with spaces or tabs
/// between them and nothing else on the line.
#[requires(true)]
#[ensures(ret.is_none_or(|skip| skip == 1 && skip <= tail.len()))]
fn thematic_break_bytes(tail: &str) -> Option<usize> {
    let bytes = tail.as_bytes();
    let &marker = bytes.first()?;
    if !matches!(marker, b'-' | b'*' | b'_') {
        return None;
    }
    let count = bytes.iter().filter(|byte| **byte == marker).count();
    let only_marker_and_blank = bytes
        .iter()
        .all(|byte| *byte == marker || matches!(*byte, b' ' | b'\t'));
    (only_marker_and_blank && count >= 3).then_some(1)
}

/// True when `tail` is a setext heading underline: one or more `=`, or one
/// or more `-`, and then only spaces or tabs.
///
/// The caller has skipped up to three leading spaces. A vertical tab and a
/// form feed do not count: GitHub accepts only a space or a tab after the
/// underline.
#[requires(true)]
#[ensures(ret -> tail.starts_with(['=', '-']))]
fn setext_underline(tail: &str) -> bool {
    let bytes = tail.as_bytes();
    let Some(&marker) = bytes.first() else {
        return false;
    };
    if !matches!(marker, b'=' | b'-') {
        return false;
    }
    let count = bytes.iter().take_while(|byte| **byte == marker).count();
    bytes[count..]
        .iter()
        .all(|byte| matches!(*byte, b' ' | b'\t'))
}

/// True when `tail` is a one-column table delimiter line.
///
/// The caller has skipped up to three leading spaces. The line starts with
/// `:` or `-`, holds at least one `-`, and holds nothing but `:`, `-`,
/// spaces, tabs, vertical tabs and form feeds. GitHub accepts a vertical tab
/// and a form feed as a space in a delimiter line. A line of only `-` is
/// also a setext underline, and both rules escape the first character.
#[requires(true)]
#[ensures(ret -> tail.starts_with([':', '-']) && tail.contains('-'))]
fn one_column_delimiter(tail: &str) -> bool {
    let bytes = tail.as_bytes();
    matches!(bytes.first(), Some(b':' | b'-'))
        && bytes.contains(&b'-')
        && bytes
            .iter()
            .all(|byte| matches!(*byte, b':' | b'-' | b' ' | b'\t' | b'\x0b' | b'\x0c'))
}

/// The first indent byte when `line` is an indented code line.
///
/// A space counts as one column. A tab moves to the next column that is a
/// multiple of four. The result is that first byte when the indent reaches
/// four columns and a later character is not a space or a tab. A blank line
/// gives nothing. This function does not look at the previous line.
#[requires(true)]
#[ensures(ret.is_none_or(|byte| matches!(byte, b' ' | b'\t') && line.as_bytes().first() == Some(&byte)))]
fn indented_code_byte(line: &str) -> Option<u8> {
    let bytes = line.as_bytes();
    let mut column = 0usize;
    for (index, byte) in bytes.iter().enumerate() {
        column = match *byte {
            b' ' => column + 1,
            b'\t' => column + 4 - (column % 4),
            _ => return None,
        };
        if column >= 4 {
            let rest_is_blank = bytes[index + 1..]
                .iter()
                .all(|later| matches!(*later, b' ' | b'\t'));
            return (!rest_is_blank).then_some(bytes[0]);
        }
    }
    None
}

/// True when no line of `escaped` starts a live line marker.
///
/// `start` says where `escaped` starts. Up to three leading spaces are
/// indent. A fourth space is an indented code line, so it has no marker. A
/// setext underline and a one-column delimiter count only under a line with
/// text.
#[requires(true)]
#[ensures(true)]
fn escaped_lines_stay_text(escaped: &str, start: GithubLinePosition) -> bool {
    let mut previous_has_text = start.previous_line_has_text;
    for (index, (line, _)) in commonmark_lines(escaped).into_iter().enumerate() {
        if start.at_line_start || index > 0 {
            let bytes = line.as_bytes();
            let indent = bytes
                .iter()
                .take(3)
                .take_while(|byte| **byte == b' ')
                .count();
            if bytes.get(indent) != Some(&b' ') {
                let tail = &line[indent..];
                if line_marker_bytes(tail).is_some()
                    || (previous_has_text && (setext_underline(tail) || one_column_delimiter(tail)))
                {
                    return false;
                }
            }
        }
        previous_has_text = (index == 0 && !start.at_line_start) || commonmark_line_has_text(line);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[requires(true)]
    #[ensures(true)]
    fn text(text: &str, mut position: GithubLinePosition) -> (String, GithubLinePosition) {
        let mut output = String::new();
        write_github_text(&mut output, text, &mut position).unwrap();
        (output, position)
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn inline_math_takes_the_backtick_form() {
        let mut output = String::new();
        write_github_inline_math(&mut output, "x_{1}^{2}").unwrap();
        assert_eq!(output, "$`x_{1}^{2}`$");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn display_math_has_its_delimiters_on_their_own_lines() {
        let mut output = String::new();
        write_github_display_math(&mut output, "\\frac{2}{7}").unwrap();
        assert_eq!(output, "$$\n\\frac{2}{7}\n$$");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    #[should_panic(expected = "GitHub inline math cannot hold a backtick")]
    fn inline_math_refuses_a_backtick() {
        let mut output = String::new();
        let _ = write_github_inline_math(&mut output, "\\text{`}");
    }

    /// Markup text keeps its Markdown, and every `<` and `&` gets a
    /// backslash, also one that could not start HTML on its own: the next
    /// text that a caller writes could complete it.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn markup_text_escapes_every_angle_bracket_and_ampersand() {
        let mut output = String::new();
        write_github_markup_text(&mut output, "*a* <sub>1</sub> &amp; b < c & d <").unwrap();
        assert_eq!(output, "*a* \\<sub>1\\</sub> \\&amp; b \\< c \\& d \\<");
        output.push_str("b>");
        assert!(output.ends_with("\\<b>"));
    }

    /// Literal text escapes inline markup, and a line marker at the start
    /// of a line stays text.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn literal_text_escapes_markup_and_line_markers() {
        let (output, end) = text(
            "# a*b*\n- c_d\n12. [e](f)\n---\n\n    code\n<x> & .ui",
            GithubLinePosition::DOCUMENT_START,
        );
        assert_eq!(
            output,
            "\\# a\\*b\\*\n\\- c\\_d\n12\\. \\[e\\]\\(f\\)\n\\---\n\n&#32;   code\n\\<x\\> \\& .ui"
        );
        assert_eq!(end, GithubLinePosition::AFTER_TEXT);
    }

    /// A setext underline and a one-column table line are markup only under
    /// a line with text, so the writer escapes them only there.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_underline_is_escaped_only_under_text() {
        let start_under_text = GithubLinePosition {
            at_line_start: true,
            previous_line_has_text: true,
        };
        assert_eq!(text("===", start_under_text).0, "\\===");
        assert_eq!(text(":-", start_under_text).0, "\\:-");
        assert_eq!(text("===", GithubLinePosition::DOCUMENT_START).0, "===");
        assert_eq!(
            text("a\n===\n\n===", GithubLinePosition::DOCUMENT_START).0,
            "a\n\\===\n\n==="
        );
    }

    /// The line check behind the contract of `write_github_text` finds a
    /// live marker, and finds none in the escaped output.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_line_check_finds_live_markers() {
        let start = GithubLinePosition::DOCUMENT_START;
        for raw in ["Title\n:-", "Title\n:-\u{000c}", ":-", "Title\n\n=", "# a"] {
            assert!(
                escaped_lines_stay_text(&text(raw, start).0, start),
                "{raw:?}"
            );
        }
        assert!(escaped_lines_stay_text(
            "# a",
            GithubLinePosition::AFTER_TEXT
        ));
        assert!(!escaped_lines_stay_text("Title\n:-", start));
        assert!(!escaped_lines_stay_text("# a", start));
        assert!(escaped_lines_stay_text(":-", start));
    }

    /// The position carries from one call to the next, and an empty text
    /// leaves it as it is.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_position_carries_across_calls() {
        let mut output = String::new();
        let mut position = GithubLinePosition::DOCUMENT_START;
        write_github_text(&mut output, "", &mut position).unwrap();
        assert_eq!(position, GithubLinePosition::DOCUMENT_START);
        write_github_text(&mut output, "a", &mut position).unwrap();
        write_github_text(&mut output, "", &mut position).unwrap();
        assert_eq!(position, GithubLinePosition::AFTER_TEXT);
        write_github_text(&mut output, " # b\n", &mut position).unwrap();
        assert!(position.at_line_start);
        write_github_text(&mut output, "# c", &mut position).unwrap();
        assert_eq!(output, "a # b\n\\# c");
    }
}
