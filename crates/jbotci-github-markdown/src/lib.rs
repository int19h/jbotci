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
//! [`github_block_start_escape`] finds the one change that keeps the start
//! of a line of such text from opening a block, such as a heading or a list.
//! The caller applies it with [`GithubBlockStartEscape::write`] to text that
//! is its own literal text, never to markup that it wrote itself.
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
use bityzba::{ensures, expensive_ensures, expensive_requires, invariant, requires};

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

/// The change that keeps the start of a line of live Markdown from opening a
/// block, from [`github_block_start_escape`]. `at` is a byte offset in that
/// line.
#[invariant(::Backslash { .. } => true)]
#[invariant(::IndentEntity { .. } => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GithubBlockStartEscape {
    /// A backslash goes before the ASCII punctuation character at `at`.
    Backslash { at: usize },
    /// The space or tab at `at` becomes `&#32;` or `&#9;`, so the indent no
    /// longer reaches four columns.
    IndentEntity { at: usize },
}

impl GithubBlockStartEscape {
    /// The byte offset of the escape in its line.
    #[requires(true)]
    #[ensures(true)]
    pub fn at(self) -> usize {
        match self {
            Self::Backslash { at } | Self::IndentEntity { at } => at,
        }
    }

    /// Writes `text` with this escape. `text` is the part of the line that
    /// starts at byte `offset` and holds the byte of the escape.
    #[requires(offset <= self.at() && self.at() < offset + text.len())]
    #[requires(match self {
        Self::Backslash { at } => text.as_bytes()[at - offset].is_ascii_punctuation(),
        Self::IndentEntity { at } => matches!(text.as_bytes()[at - offset], b' ' | b'\t'),
    })]
    #[ensures(true)]
    pub fn write(self, output: &mut impl fmt::Write, text: &str, offset: usize) -> fmt::Result {
        let local = self.at() - offset;
        output.write_str(&text[..local])?;
        match self {
            Self::Backslash { .. } => {
                output.write_char('\\')?;
                output.write_str(&text[local..])
            }
            Self::IndentEntity { .. } => {
                output.write_str(if text.as_bytes()[local] == b' ' {
                    "&#32;"
                } else {
                    "&#9;"
                })?;
                output.write_str(&text[local + 1..])
            }
        }
    }
}

/// The escape that keeps the first line of `line`, live Markdown, from
/// opening a block.
///
/// The line starts a block, such as a paragraph or the content after a list
/// marker or a quote prefix. When `under_text` is set, the line instead
/// continues a paragraph, so only a block that can interrupt a paragraph
/// counts. The blocks are:
///
/// - an indented code block, which cannot interrupt a paragraph;
/// - an ATX heading, a block quote, a fenced code block and a thematic break;
/// - a bullet or ordered list item; under text, only one that is not empty,
///   and an ordered one only when it starts at 1;
/// - under text, a setext underline or a one-column table line;
/// - at a block start, a link reference or footnote definition. A line that
///   starts with `[label]:` gets the escape whether or not a destination
///   follows. The brackets are the caller's literal text, so `\[` shows the
///   same as `[`.
///
/// An HTML block starts with `<`. The text writers of this crate put a
/// backslash before every `<`, so this function does not look for one.
#[requires(true)]
#[ensures(ret.is_none_or(|escape| escape.at() < line.len()))]
pub fn github_block_start_escape(line: &str, under_text: bool) -> Option<GithubBlockStartEscape> {
    let first_line = line.find(['\n', '\r']).map_or(line, |end| &line[..end]);
    if indented_code_byte(first_line).is_some() {
        return (!under_text).then_some(GithubBlockStartEscape::IndentEntity { at: 0 });
    }
    let at = first_line
        .as_bytes()
        .iter()
        .take(3)
        .take_while(|byte| **byte == b' ')
        .count();
    let tail = &first_line[at..];
    let backslash = |offset: usize| Some(GithubBlockStartEscape::Backslash { at: at + offset });
    let tail_bytes = tail.as_bytes();
    let &first = tail_bytes.first()?;
    let has_content_after = |marker: usize| commonmark_line_has_text(&tail[marker..]);
    let hashes = tail_bytes.iter().take_while(|byte| **byte == b'#').count();
    if (1..=6).contains(&hashes) && ends_line_marker(tail_bytes, hashes) {
        return backslash(0);
    }
    if first == b'>' {
        return backslash(0);
    }
    let fence = tail_bytes.iter().take_while(|byte| **byte == first).count();
    if fence >= 3 && (first == b'~' || (first == b'`' && !tail[fence..].contains('`'))) {
        return backslash(0);
    }
    if thematic_break_bytes(tail).is_some() {
        return backslash(0);
    }
    if matches!(first, b'-' | b'+' | b'*')
        && ends_line_marker(tail_bytes, 1)
        && (!under_text || has_content_after(1))
    {
        return backslash(0);
    }
    let digits = tail_bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if (1..=9).contains(&digits)
        && matches!(tail_bytes.get(digits), Some(b'.' | b')'))
        && ends_line_marker(tail_bytes, digits + 1)
        // CommonMark compares the start number by value, so `01.` starts at
        // 1 and can interrupt a paragraph.
        && (!under_text
            || (tail[..digits].trim_start_matches('0') == "1" && has_content_after(digits + 1)))
    {
        return backslash(digits);
    }
    if under_text {
        return (setext_underline(tail) || one_column_delimiter(tail))
            .then_some(GithubBlockStartEscape::Backslash { at });
    }
    starts_definition(tail).then_some(GithubBlockStartEscape::Backslash { at })
}

/// True when a line marker of `length` bytes at the start of `bytes` ends
/// there: a space, a tab or the end of the line follows it.
#[requires(length <= bytes.len())]
#[ensures(true)]
fn ends_line_marker(bytes: &[u8], length: usize) -> bool {
    bytes
        .get(length)
        .is_none_or(|byte| matches!(byte, b' ' | b'\t'))
}

/// True when `tail` starts like a link reference or footnote definition: a
/// `[`, a label of at most 999 characters, then `]:`. The label holds no
/// unescaped bracket and a character that is not a space, a tab or a line
/// ending.
#[requires(true)]
#[ensures(ret -> tail.starts_with('['))]
fn starts_definition(tail: &str) -> bool {
    let Some(rest) = tail.strip_prefix('[') else {
        return false;
    };
    let mut escaped = false;
    for (count, (index, character)) in rest.char_indices().enumerate() {
        if count > 999 {
            return false;
        }
        match character {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '[' => return false,
            ']' => {
                return rest[index + 1..].starts_with(':')
                    && commonmark_line_has_text(&rest[..index]);
            }
            _ => {}
        }
    }
    false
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

/// Adjacent literal writes held until their next markup boundary.
#[invariant(true)]
#[derive(Debug, Default)]
pub struct GithubTextBuffer {
    text: String,
}

impl GithubTextBuffer {
    /// Add a literal fragment.
    #[requires(true)]
    #[ensures(true)]
    pub fn push(&mut self, text: &str) {
        self.text.push_str(text);
    }

    /// Write all pending literal text before markup or at the end.
    #[requires(true)]
    #[ensures(true)]
    pub fn flush<W: fmt::Write + Deref<Target = str>>(
        &mut self,
        output: &mut W,
        position: &mut GithubLinePosition,
    ) -> fmt::Result {
        write_github_text(output, &self.text, position)?;
        self.text.clear();
        Ok(())
    }
}

/// The lines of `text`, each with its ending: LF, CRLF or a lone CR. The
/// last piece has no ending. When `text` ends with a line ending, that last
/// piece is empty and is not a line.
#[requires(true)]
#[ensures(!ret.is_empty())]
#[ensures(ret.last().is_some_and(|(_, ending)| ending.is_empty()))]
#[expensive_ensures(ret.iter().all(|(line, ending)| {
    !line.contains(['\n', '\r']) && matches!(*ending, "" | "\n" | "\r" | "\r\n")
}))]
#[expensive_ensures(ret.iter().map(|(line, ending)| line.len() + ending.len()).sum::<usize>() == text.len())]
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
#[expensive_requires(!line.contains(['\n', '\r']))]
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
    let mut rest = text;
    while let Some((start, end)) = next_http_address(rest) {
        write_github_inline_plain(output, &rest[..start])?;
        output.write_char('<')?;
        for character in rest[start..end].chars() {
            match character {
                '&' => output.write_str("&amp;")?,
                '>' => output.write_str("&gt;")?,
                '|' => output.write_str("&#124;")?,
                _ => output.write_char(character)?,
            }
        }
        output.write_char('>')?;
        rest = &rest[end..];
    }
    write_github_inline_plain(output, rest)
}

#[requires(true)]
#[ensures(true)]
fn write_github_inline_plain(output: &mut impl fmt::Write, text: &str) -> fmt::Result {
    for character in text.chars() {
        if starts_inline_markup(character) {
            output.write_char('\\')?;
        }
        output.write_char(character)?;
    }
    Ok(())
}

/// Find a bare HTTP address and the end that GFM gives its autolink.
#[requires(true)]
#[ensures(ret.is_none_or(|(start, end)| start < end && end <= text.len() && text.is_char_boundary(start) && text.is_char_boundary(end)))]
fn next_http_address(text: &str) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    for start in 0..bytes.len() {
        if !matches!(bytes[start], b'h' | b'H')
            || (start > 0 && bytes[start - 1].is_ascii_alphabetic())
        {
            continue;
        }
        let url = &text[start..];
        let prefix = [b"http://".as_slice(), b"https://".as_slice()]
            .iter()
            .find(|scheme| {
                bytes[start..]
                    .get(..scheme.len())
                    .is_some_and(|v| v.eq_ignore_ascii_case(scheme))
            })
            .map(|scheme| scheme.len());
        if start > 0
            && bytes[start - 1] == b'<'
            && let Some(n) = prefix
            && let Some(end) = url[n..]
                .find(|c: char| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>'))
            && url.as_bytes()[n + end] == b'>'
        {
            return Some((start, start + n + end));
        }
        let Some(prefix) =
            prefix.filter(|n| url[*n..].chars().next().is_some_and(char::is_alphanumeric))
        else {
            continue;
        };
        let host = url[prefix..]
            .split(|c: char| !(c.is_alphanumeric() || matches!(c, '.' | '_' | '-')))
            .next()
            .unwrap_or_default();
        if host.rsplit('.').take(2).any(|part| part.contains('_'))
            && host.bytes().filter(|b| *b == b'.').count() <= 10
        {
            continue;
        }
        let paired = start > 0 && bytes[start - 1] == b'<';
        let mut end = url
            .find(|c: char| c.is_whitespace() || c == '<' || (paired && c == '>'))
            .unwrap_or(url.len());
        let (opening, mut closing) = url[..end].bytes().fold((0, 0), |(a, b), c| {
            (a + usize::from(c == b'('), b + usize::from(c == b')'))
        });
        if start > 0 && bytes[start - 1] == b'"' && url[..end].ends_with("\">") {
            end -= 1;
        }
        while end > prefix {
            match url.as_bytes()[end - 1] {
                b')' if closing > opening => {
                    end -= 1;
                    closing -= 1;
                }
                b'?' | b'!' | b'.' | b',' | b':' | b'*' | b'_' | b'~' | b'\'' | b'"' => end -= 1,
                b';' => {
                    let base = &url[..end - 1];
                    let head = base.trim_end_matches(|c: char| c.is_ascii_alphabetic());
                    end = if head.len() < base.len() && head.ends_with('&') {
                        head.len() - 1
                    } else {
                        end - 1
                    };
                }
                _ => break,
            }
        }
        return (end > prefix).then_some((start, start + end));
    }
    None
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
    let ends_marker = |at: usize| ends_line_marker(bytes, at);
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
#[ensures(ret -> tail.starts_with([':', '-']))]
#[expensive_ensures(ret -> tail.contains('-'))]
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

    /// Rendering constants are from `gh api markdown` on the generated Markdown.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn github_reference_cases() {
        const CASES: &[(&str, &str)] = &[
            // <p>see <a href="https://x.org/?a=1&amp;b=2" rel="nofollow">https://x.org/?a=1&amp;b=2</a></p>
            (
                "see https://x.org/?a=1&b=2",
                "see <https://x.org/?a=1&amp;b=2>",
            ),
            // <p>see <a href="https://x.org/a" rel="nofollow">https://x.org/a</a>).</p>
            ("see https://x.org/a).", "see <https://x.org/a>\\)."),
            // <p>see <a href="https://x.org/path" rel="nofollow">https://x.org/path</a>&amp;amp;</p>
            (
                "see https://x.org/path&amp;",
                "see <https://x.org/path>\\&amp;",
            ),
            // <p>see <a href="https://x.org" rel="nofollow">https://x.org</a>'</p>
            ("see https://x.org'", "see <https://x.org>'"),
        ];
        for (input, expected) in CASES {
            assert_eq!(text(input, GithubLinePosition::DOCUMENT_START).0, *expected);
        }
    }

    /// HTML was captured once with `gh api markdown` on each expected Markdown.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn github_address_boundaries_across_splits() {
        const CASES: &[(&str, &str)] = &[
            // <p>see "<a href="https://example.org/a_b" rel="nofollow">https://example.org/a_b</a>"</p>
            (
                "see \"https://example.org/a_b\"",
                "see \"<https://example.org/a_b>\"",
            ),
            // <p>see &lt;<a href="https://example.org/a_b" rel="nofollow">https://example.org/a_b</a>&gt;</p>
            (
                "see <https://example.org/a_b>",
                "see \\<<https://example.org/a_b>\\>",
            ),
            // <p><a href="HTTPS://example.org/a_(b)" rel="nofollow">HTTPS://example.org/a_(b)</a>.</p>
            ("HTTPS://example.org/a_(b).", "<HTTPS://example.org/a_(b)>."),
            // <p><a href="https://example.org/a" rel="nofollow">https://example.org/a</a>&amp;amp;&amp;quot;</p>
            (
                "https://example.org/a&amp;&quot;",
                "<https://example.org/a>\\&amp;\\&quot;",
            ),
            // <p>https://a_b.com/test</p>
            ("https://a_b.com/test", "https://a\\_b.com/test"),
            // <p>&lt;<a href="https://x.com/alice_" rel="nofollow">https://x.com/alice_</a>&gt;</p>
            ("<https://x.com/alice_>", "\\<<https://x.com/alice_>\\>"),
            // <p><a href="https://x.com/alice" rel="nofollow">https://x.com/alice</a>_</p>
            ("https://x.com/alice_", "<https://x.com/alice>\\_"),
            // <p>&lt;<a href="https://example.org/?q=what?" rel="nofollow">https://example.org/?q=what?</a>&gt;</p>
            (
                "<https://example.org/?q=what?>",
                "\\<<https://example.org/?q=what?>\\>",
            ),
            // <p>&lt;<a href="http://%5B::1%5D:8080/a_b" rel="nofollow">http://[::1]:8080/a_b</a>&gt;</p>
            ("<http://[::1]:8080/a_b>", "\\<<http://[::1]:8080/a_b>\\>"),
            // <p>&lt;<a href="https://x.com/alice" rel="nofollow">https://x.com/alice</a>_</p>
            ("<https://x.com/alice_", "\\<<https://x.com/alice>\\_"),
        ];
        for (input, expected) in CASES {
            for split in 0..=input.len() {
                let mut pending = GithubTextBuffer::default();
                pending.push(&input[..split]);
                pending.push(&input[split..]);
                let mut output = String::new();
                let mut position = GithubLinePosition::DOCUMENT_START;
                pending.flush(&mut output, &mut position).unwrap();
                assert_eq!(output, *expected, "{input}, split {split}");
            }
        }
    }

    // GitHub renders the URL without the trailing unmatched parenthesis or dot.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn address_survives_each_split() {
        let text = "see https://x.org/a_(b)?a=1&b=2).";
        for split in 0..=text.len() {
            let mut pending = GithubTextBuffer::default();
            pending.push(&text[..split]);
            pending.push(&text[split..]);
            let mut result = String::new();
            let mut position = GithubLinePosition::DOCUMENT_START;
            pending.flush(&mut result, &mut position).unwrap();
            assert_eq!(
                result, "see <https://x.org/a_(b)?a=1&amp;b=2>\\).",
                "split {split}"
            );
        }
    }

    // Expected links and suffixes were checked with GitHub's Markdown API.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn addresses_keep_entities_literal_and_drop_terminal_punctuation() {
        for (input, expected) in [
            ("https://foo.com/a&amp;z", "<https://foo.com/a&amp;amp;z>"),
            ("https://foo.com/path&amp;", "<https://foo.com/path>\\&amp;"),
            (
                "window.location.replace('https://mw.lojban.org');",
                "window.location.replace\\('<https://mw.lojban.org>'\\);",
            ),
            ("https://foo.com/a|b", "<https://foo.com/a&#124;b>"),
            (
                "roi<a href=\"https://example.invalid\">",
                "roi\\<a href=\"<https://example.invalid>\"\\>",
            ),
            ("https://foo.com.", "<https://foo.com>."),
            ("https://例え.テスト/a_b", "<https://例え.テスト/a_b>"),
            ("https://foo.com/path;", "<https://foo.com/path>;"),
            ("https://foo.com/a>b", "<https://foo.com/a&gt;b>"),
            ("https://foo.com/a&#x20;", "<https://foo.com/a&amp;#x20>;"),
            ("https://foo.com/a(b)c)", "<https://foo.com/a(b)c>\\)"),
            ("https://foo.com/a'", "<https://foo.com/a>'"),
        ] {
            assert_eq!(
                text(input, GithubLinePosition::DOCUMENT_START).0,
                expected,
                "{input}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bare_url_keeps_punctuation_in_the_link() {
        let (output, _) = text(
            "see https://x.org/a_(b)?a=1&b=2).",
            GithubLinePosition::DOCUMENT_START,
        );
        assert_eq!(output, "see <https://x.org/a_(b)?a=1&amp;b=2>\\).");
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

    /// `line` with the escape that `github_block_start_escape` finds.
    #[requires(true)]
    #[ensures(true)]
    fn block_start(line: &str, under_text: bool) -> String {
        match github_block_start_escape(line, under_text) {
            Some(escape) => {
                let mut output = String::new();
                escape.write(&mut output, line, 0).unwrap();
                output
            }
            None => line.to_owned(),
        }
    }

    /// Each block that live text could open at the start of a block gets
    /// one escape, and text that opens no block stays as it is.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_block_start_escapes_the_marker_of_each_block() {
        for (line, expected) in [
            ("# word", "\\# word"),
            ("## word", "\\## word"),
            ("###### x", "\\###### x"),
            ("#", "\\#"),
            ("  # word", "  \\# word"),
            ("> word", "\\> word"),
            ("- word", "\\- word"),
            ("+ word", "\\+ word"),
            ("* word", "\\* word"),
            ("-", "\\-"),
            ("1. word", "1\\. word"),
            ("123456789) word", "123456789\\) word"),
            ("---", "\\---"),
            ("_ _ _", "\\_ _ _"),
            ("```rust", "\\```rust"),
            ("~~~ a ` b", "\\~~~ a ` b"),
            ("[label]: /url", "\\[label]: /url"),
            ("[^note]: text", "\\[^note]: text"),
            ("    code", "&#32;   code"),
            ("\tcode", "&#9;code"),
            // None of these opens a block.
            ("a # b", "a # b"),
            ("#word", "#word"),
            ("####### seven", "####### seven"),
            ("1234567890. ten digits", "1234567890. ten digits"),
            ("-word", "-word"),
            ("``` a ` b", "``` a ` b"),
            ("``code``", "``code``"),
            ("===", "==="),
            ("[a]", "[a]"),
            ("[ ]: x", "[ ]: x"),
            ("[a[b]]: x", "[a[b]]: x"),
            ("*a*", "*a*"),
            ("    ", "    "),
        ] {
            assert_eq!(block_start(line, false), expected, "{line:?}");
        }
    }

    /// A line that continues a paragraph opens only a block that can
    /// interrupt the paragraph.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_line_under_text_escapes_only_what_interrupts_a_paragraph() {
        for (line, expected) in [
            ("# word", "\\# word"),
            ("> word", "\\> word"),
            ("- word", "\\- word"),
            ("1. word", "1\\. word"),
            ("01. word", "01\\. word"),
            ("001) word", "001\\) word"),
            ("===", "\\==="),
            (":-", "\\:-"),
            ("---", "\\---"),
            ("```", "\\```"),
            // A lone hyphen is a setext underline, which turns the line
            // above into a heading.
            ("-", "\\-"),
            // An empty item, an ordered item that does not start at 1, an
            // indented line and a definition cannot interrupt a paragraph.
            ("*", "*"),
            ("1.", "1."),
            ("0. word", "0. word"),
            ("02. word", "02. word"),
            ("2. word", "2. word"),
            ("    code", "    code"),
            ("[label]: /url", "[label]: /url"),
        ] {
            assert_eq!(block_start(line, true), expected, "{line:?}");
        }
    }

    /// The escape applies to the part of the line that holds it, so a
    /// caller can write a line in pieces.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_escape_applies_to_the_piece_that_holds_it() {
        let escape = github_block_start_escape("12. word", false).unwrap();
        assert_eq!(escape, GithubBlockStartEscape::Backslash { at: 2 });
        let mut output = String::from("12");
        escape.write(&mut output, ". word", 2).unwrap();
        assert_eq!(output, "12\\. word");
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
