//! Colored text as lines of styled segments.
//!
//! A renderer builds this value first. One serializer turns it into ANSI.
//! Line breaks separate lines. They never sit inside a segment.

use std::io::{self, Write};
use unicode_width::UnicodeWidthStr;

#[cfg(test)]
thread_local! {
    static LINE_BREAK_CHAR_VISITS: jbotci_budget::WorkCounter =
        const { jbotci_budget::WorkCounter::new("line-break scan") };
}

/// Run one test with a limit on line-break character visits.
/// Return the result and the number of visited characters.
#[cfg(test)]
#[requires(true)]
#[ensures(ret.1 <= limit)]
pub(crate) fn with_line_break_char_budget<R>(limit: u64, run: impl FnOnce() -> R) -> (R, u64) {
    jbotci_budget::WorkCounter::with_budget(&LINE_BREAK_CHAR_VISITS, Some(limit), run)
}

#[allow(unused_imports)]
use bityzba::{
    data, ensures, expensive_ensures, expensive_invariant, expensive_requires, invariant, new,
    requires,
};

/// Byte-counting `Write` sink with an optional upper bound.
///
/// Transforms write once against `impl Write` and measure their exact encoded
/// length by writing into this sink.
#[invariant(limit.is_none_or(|limit| *count <= limit))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CountingSink {
    count: usize,
    limit: Option<usize>,
}

impl CountingSink {
    #[requires(true)]
    #[ensures(ret.count == 0 && ret.limit.is_none())]
    pub(crate) fn unbounded() -> Self {
        new!(CountingSink {
            count: 0,
            limit: None,
        })
    }

    #[requires(true)]
    #[ensures(ret.count == 0 && ret.limit == Some(limit))]
    pub(crate) fn limited(limit: usize) -> Self {
        new!(CountingSink {
            count: 0,
            limit: Some(limit),
        })
    }

    #[requires(true)]
    #[ensures(ret == self.count)]
    pub(crate) fn count(&self) -> usize {
        self.count
    }
}

impl Write for CountingSink {
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|written| *written == buf.len()) || ret.is_err())]
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let next = self
            .count
            .checked_add(buf.len())
            .ok_or_else(output_too_large)?;
        if self.limit.is_some_and(|limit| next > limit) {
            return Err(output_too_large());
        }
        *self = (*self).with_data(data! { count: next });
        Ok(buf.len())
    }

    #[requires(true)]
    #[ensures(ret.is_ok())]
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Color and text attributes for one visible run.
///
/// `color` is the opening ANSI color sequence, such as `"\x1b[35m"`.
#[invariant(
    color.is_none_or(|code| code.starts_with("\x1b[") && code.ends_with('m')),
    "a style color must be an ANSI SGR sequence"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TextStyle {
    pub(crate) color: Option<&'static str>,
    pub(crate) italic: bool,
    pub(crate) strikethrough: bool,
}

impl Default for TextStyle {
    #[requires(true)]
    #[ensures(!ret.is_styled())]
    fn default() -> Self {
        new!(TextStyle {
            color: None,
            italic: false,
            strikethrough: false,
        })
    }
}

impl TextStyle {
    #[requires(true)]
    #[ensures(ret.color.is_some() && !ret.italic && !ret.strikethrough)]
    pub(crate) fn for_depth(depth: usize) -> Self {
        new!(TextStyle {
            color: Some(ansi_color_for_depth(depth)),
            italic: false,
            strikethrough: false,
        })
    }

    #[requires(true)]
    #[ensures(ret.color == Some("\x1b[91m") && !ret.italic && !ret.strikethrough)]
    pub(crate) fn error_marker() -> Self {
        new!(TextStyle {
            color: Some("\x1b[91m"),
            italic: false,
            strikethrough: false,
        })
    }

    #[requires(true)]
    #[ensures(ret == (self.color.is_some() || self.italic || self.strikethrough))]
    pub(crate) fn is_styled(self) -> bool {
        self.color.is_some() || self.italic || self.strikethrough
    }
}

#[requires(true)]
#[ensures(ret.starts_with("\x1b[") && ret.ends_with('m'))]
pub(crate) fn ansi_color_for_depth(depth: usize) -> &'static str {
    match depth % 6 {
        0 => "\x1b[35m",
        1 => "\x1b[94m",
        2 => "\x1b[32m",
        3 => "\x1b[31m",
        4 => "\x1b[33m",
        _ => "\x1b[96m",
    }
}

/// The break that ends one line and starts the next.
///
/// `Lf` is a newline, `CrLf` is a carriage return followed by a newline,
/// and `Cr` is a carriage return. The variants have no fields.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineBreak {
    Lf,
    CrLf,
    Cr,
}

impl LineBreak {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
            Self::Cr => "\r",
        }
    }
}

/// One visible run on a line.
///
/// The text is not empty and holds no line break. A run of only whitespace
/// has the default style. The serializer escapes other C0 controls when it
/// writes the run.
///
/// The builder checks the appended piece. Whole-text scans live in the
/// expensive invariants.
#[invariant(!text.is_empty(), "a segment contains text")]
#[expensive_invariant(
    !text.contains('\n') && !text.contains('\r'),
    "a line break separates lines"
)]
#[expensive_invariant(
    text.chars().any(|character| !character.is_whitespace())
        || (style.color.is_none() && !style.italic && !style.strikethrough),
    "whitespace-only text has no style"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StyledSegment {
    pub(crate) text: crate::budget::AccountedString,
    pub(crate) style: TextStyle,
}

/// One line. Adjacent segments do not share a style.
///
/// The builder checks the new pair when it appends a segment. The full
/// window scan is expensive.
#[invariant(true)]
#[expensive_invariant(
    segments.windows(2).all(|pair| pair[0].style != pair[1].style),
    "adjacent segments on one line have different styles"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StyledLine {
    pub(crate) segments: Vec<StyledSegment>,
    pub(crate) ending: Option<LineBreak>,
}

/// A complete colored document.
///
/// Every line except the last ends with a line break. The last line does not.
///
/// Closing a line checks that line and the line before it. The scan of every
/// earlier line is expensive.
#[invariant(
    lines.last().is_none_or(|line| line.ending.is_none()),
    "the last line has no break after it"
)]
#[expensive_invariant(
    lines.iter().rev().skip(1).all(|line| line.ending.is_some()),
    "every earlier line ends with a break"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StyledText {
    pub(crate) lines: Vec<StyledLine>,
}

const RESET_BYTES: &[u8] = b"\x1b[0m";

/// Serialize styled fragments into one bounded destination without retaining the document.
#[invariant(true)]
pub(crate) struct StyledSerializer<'a, W> {
    writer: &'a mut W,
    color: bool,
    cancellation: &'a jbotci_interrupt::CancellationToken,
    current: TextStyle,
}

impl<'a, W: Write> StyledSerializer<'a, W> {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn new(
        writer: &'a mut W,
        color: bool,
        cancellation: &'a jbotci_interrupt::CancellationToken,
    ) -> Self {
        Self {
            writer,
            color,
            cancellation,
            current: TextStyle::default(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn write_document(&mut self, document: &StyledText) -> io::Result<()> {
        for line in &document.lines {
            if line.segments.is_empty() {
                poll(Some(self.cancellation))?;
            }
            for segment in &line.segments {
                poll(Some(self.cancellation))?;
                if self.color {
                    self.write_transition(segment.style)?;
                }
                write_escaped(self.writer, &segment.text, Some(self.cancellation))?;
                if !self.color {
                    self.current = TextStyle::default();
                }
            }
            if self.color && line.ending.is_some() && self.current.is_styled() {
                self.writer.write_all(RESET_BYTES)?;
                self.current = TextStyle::default();
            }
            if let Some(ending) = line.ending {
                self.writer.write_all(ending.as_str().as_bytes())?;
            }
        }
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn write_text(&mut self, text: &str, style: TextStyle) -> io::Result<()> {
        poll(Some(self.cancellation))?;
        if self.color {
            self.write_transition(style)?;
        }
        write_escaped(self.writer, text, Some(self.cancellation))
    }

    #[requires(true)]
    #[ensures(true)]
    fn write_transition(&mut self, next: TextStyle) -> io::Result<()> {
        if next != self.current {
            write_style_transition(self.writer, self.current, next)?;
            self.current = next;
        }
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn finish(&mut self) -> io::Result<()> {
        if self.color && self.current.is_styled() {
            self.writer.write_all(RESET_BYTES)?;
            self.current = TextStyle::default();
        }
        self.cancellation
            .check_exit()
            .map_err(|error| io::Error::new(io::ErrorKind::Interrupted, error))
    }
}

impl StyledSerializer<'_, crate::budget::BudgetedWriter> {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn remaining(&self) -> usize {
        self.writer.remaining()
    }
}

impl StyledText {
    /// Write the document.
    ///
    /// CR, LF, and horizontal tab stay raw. Every other C0 control is written
    /// as a visible `\u{...}` escape, in color mode and in plain mode. Color
    /// mode may also write its own ANSI sequences. Those sequences are the
    /// only raw ESC bytes.
    #[requires(true)]
    #[ensures(self.lines.is_empty() -> ret.is_empty())]
    #[expensive_ensures(
        serialization_obeys_control_rule(&ret, color)
            && (color
                || (ret
                    == {
                        let mut output = String::new();
                        for line in &self.lines {
                            for segment in &line.segments {
                                output.push_str(&escape_terminal_controls(&segment.text));
                            }
                            if let Some(ending) = line.ending {
                                output.push_str(ending.as_str());
                            }
                        }
                        output
                    }))
    )]
    pub(crate) fn serialize(&self, color: bool) -> String {
        let mut output = Vec::new();
        self.write_to(&mut output, color, None)
            .expect("vector write");
        String::from_utf8(output).expect("styled output is UTF-8")
    }

    /// Write the document into a byte budget and stop when the caller cancels.
    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
    pub(crate) fn write_limited(
        &self,
        color: bool,
        limit: crate::budget::ByteLimit,
        cancellation: &jbotci_interrupt::CancellationToken,
    ) -> io::Result<String> {
        let request = crate::budget::RequestOutput::for_text(limit);
        self.write_with_budget(color, request.response(), cancellation)
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|text| text.len() <= old(budget.limit()).get()) || ret.is_err())]
    pub(crate) fn write_with_budget(
        &self,
        color: bool,
        budget: crate::budget::OutputBudget,
        cancellation: &jbotci_interrupt::CancellationToken,
    ) -> io::Result<String> {
        let mut writer = budget.writer();
        self.write_to(&mut writer, color, Some(cancellation))?;
        writer
            .into_string()
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    #[requires(true)]
    #[ensures(true)]
    fn write_to(
        &self,
        writer: &mut impl Write,
        color: bool,
        cancellation: Option<&jbotci_interrupt::CancellationToken>,
    ) -> io::Result<()> {
        for line in &self.lines {
            if line.segments.is_empty() {
                poll(cancellation)?;
            } else if color {
                let mut current = TextStyle::default();
                for segment in &line.segments {
                    poll(cancellation)?;
                    write_style_transition(writer, current, segment.style)?;
                    write_escaped(writer, &segment.text, cancellation)?;
                    current = segment.style;
                }
                if current.is_styled() {
                    writer.write_all(RESET_BYTES)?;
                }
            } else {
                for segment in &line.segments {
                    poll(cancellation)?;
                    write_escaped(writer, &segment.text, cancellation)?;
                }
            }
            if let Some(ending) = line.ending {
                writer.write_all(ending.as_str().as_bytes())?;
            }
        }
        Ok(())
    }
}

/// Bytes already promised to the serializer for this document.
#[invariant(budget.used() <= budget.limit().get())]
struct ByteAccount {
    budget: crate::budget::OutputBudget,
    color: bool,
    open: TextStyle,
}

#[invariant(
    error.is_none() || account.is_some(),
    "only a budgeted builder can record a budget error"
)]
#[invariant(
    error.is_none() || current.is_empty(),
    "a failed builder keeps no open line"
)]
#[invariant(
    finished.last().is_none_or(|line| line.ending.is_some()),
    "every closed line ends with a break"
)]
#[invariant(
    current.len() < 2 || current[current.len() - 2].style != current[current.len() - 1].style,
    "adjacent segments on the current line differ in style"
)]
pub(crate) struct StyledBuilder {
    finished: Vec<StyledLine>,
    current: Vec<StyledSegment>,
    account: Option<ByteAccount>,
    error: Option<io::Error>,
}

impl StyledBuilder {
    #[requires(true)]
    #[ensures(ret.finished.is_empty() && ret.current.is_empty() && ret.error.is_none())]
    pub(crate) fn new() -> Self {
        new!(StyledBuilder {
            finished: Vec::new(),
            current: Vec::new(),
            account: None,
            error: None,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn mutate<R>(&mut self, update: impl FnOnce(&mut StyledBuilderData) -> R) -> R {
        let mut data = std::mem::replace(self, Self::new()).into_data();
        let result = update(&mut data);
        *self = Self::from_data(data);
        result
    }

    /// Reject text once the serialized form would pass `limit`.
    ///
    /// `color` selects the same ANSI bytes the serializer writes.
    #[requires(self.finished.is_empty() && self.current.is_empty() && self.error.is_none())]
    #[ensures(self.account.is_some())]
    pub(crate) fn set_byte_budget(&mut self, budget: crate::budget::OutputBudget, color: bool) {
        self.mutate(|data| {
            data.account = Some(new!(ByteAccount {
                budget,
                color,
                open: TextStyle::default(),
            }));
        });
    }

    #[requires(true)]
    #[ensures(ret.is_ok() == self.error.is_none())]
    pub(crate) fn check_budget(&self) -> io::Result<()> {
        if self.error.is_some() {
            Err(output_too_large())
        } else {
            Ok(())
        }
    }

    /// Append text. Line breaks become line endings. Whitespace-only pieces
    /// lose their style. An adjacent CR and LF with no text between them
    /// become one CR LF break.
    #[requires(true)]
    #[ensures(
        old(self.error.is_some())
            -> (self.error.is_some()
                && self.finished.len() == old(self.finished.len())
                && self.current.is_empty())
    )]
    pub(crate) fn push_text(&mut self, text: &str, style: TextStyle) {
        if self.error.is_some() {
            return;
        }
        let mut rest = text;
        while let Some((content, kind, after)) = split_first_line_break(rest) {
            self.push_segment(content, style);
            self.end_line(kind);
            if self.error.is_some() {
                return;
            }
            rest = after;
        }
        self.push_segment(rest, style);
    }

    /// Put one inter-child space on the current line.
    ///
    /// A space that would start a line, or sit immediately before a line
    /// break, is not a separator. The caller passes that fact.
    #[requires(true)]
    #[ensures(
        old(self.error.is_some())
            -> (self.error.is_some()
                && self.finished.len() == old(self.finished.len())
                && self.current.is_empty())
    )]
    pub(crate) fn push_separator(&mut self, next_starts_with_break: bool) {
        if next_starts_with_break || self.current.is_empty() {
            return;
        }
        self.push_text(" ", TextStyle::default());
    }

    #[requires(true)]
    #[ensures(self.current.is_empty())]
    #[ensures(self.finished.last().is_none_or(|line| line.ending.is_some()))]
    #[ensures(self.finished.len() < 2 || self.finished[self.finished.len() - 2].ending.is_some())]
    #[ensures(
        old(self.error.is_some())
            -> (self.error.is_some()
                && self.finished.len() == old(self.finished.len())
                && self.current.is_empty())
    )]
    fn end_line(&mut self, ending: LineBreak) {
        if self.error.is_some() {
            return;
        }
        self.mutate(|data| {
            if data.current.is_empty()
                && ending == LineBreak::Lf
                && data
                    .finished
                    .last()
                    .is_some_and(|line| line.ending == Some(LineBreak::Cr))
            {
                if !try_charge_account(&mut data.account, 1) {
                    data.error = Some(output_too_large());
                    return;
                }
                let line = data.finished.pop().expect("previous line");
                data.finished
                    .push(line.with_data(data! { ending: Some(LineBreak::CrLf) }));
                return;
            }
            let reset = data
                .account
                .as_ref()
                .map(|account| {
                    if account.color && account.open.is_styled() {
                        RESET_BYTES.len()
                    } else {
                        0
                    }
                })
                .unwrap_or(0);
            if !try_charge_account(&mut data.account, reset + ending.as_str().len()) {
                data.current.clear();
                data.error = Some(output_too_large());
                return;
            }
            if let Some(account) = data.account.take() {
                data.account = Some(account.with_data(data! { open: TextStyle::default() }));
            }
            let segments = std::mem::take(&mut data.current);
            data.finished.push(new!(StyledLine {
                segments,
                ending: Some(ending),
            }));
        });
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(!ret.lines.is_empty())]
    #[ensures(ret.lines.last().is_some_and(|line| line.ending.is_none()))]
    pub(crate) fn finish(self) -> StyledText {
        self.try_finish()
            .expect("an unlimited document has no byte budget")
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|text| !text.lines.is_empty()) || ret.is_err())]
    #[ensures(ret.as_ref().is_ok_and(|text| text.lines.len() < 2 || text.lines[text.lines.len() - 2].ending.is_some()) || ret.is_err())]
    pub(crate) fn try_finish(self) -> io::Result<StyledText> {
        let mut data = self.into_data();
        if let Some(error) = data.error.take() {
            return Err(error);
        }
        let reset = data
            .account
            .as_ref()
            .map(|account| {
                if account.color && account.open.is_styled() {
                    RESET_BYTES.len()
                } else {
                    0
                }
            })
            .unwrap_or(0);
        if !try_charge_account(&mut data.account, reset) {
            return Err(output_too_large());
        }
        let segments = std::mem::take(&mut data.current);
        data.finished.push(new!(StyledLine {
            segments,
            ending: None,
        }));
        Ok(new!(StyledText {
            lines: data.finished,
        }))
    }

    #[expensive_requires(!text.contains('\n') && !text.contains('\r'))]
    #[ensures(self.current.len() < 2 || self.current[self.current.len() - 2].style != self.current[self.current.len() - 1].style)]
    #[ensures(
        old(self.error.is_some())
            -> (self.error.is_some()
                && self.finished.len() == old(self.finished.len())
                && self.current.is_empty())
    )]
    fn push_segment(&mut self, text: &str, style: TextStyle) {
        if text.is_empty() || self.error.is_some() {
            return;
        }
        let style = if text.chars().all(char::is_whitespace) {
            TextStyle::default()
        } else {
            style
        };
        self.mutate(|data| {
            let merging = data
                .current
                .last()
                .is_some_and(|segment| segment.style == style);
            if let Some(account) = data.account.as_ref() {
                let transition = if account.color && !merging {
                    style_transition_len(account.open, style)
                } else {
                    0
                };
                let room = account.budget.remaining().saturating_sub(transition);
                let Some(text_bytes) = escaped_byte_len_within(text, room) else {
                    data.current.clear();
                    data.error = Some(output_too_large());
                    return;
                };
                let open = if merging { account.open } else { style };
                if !try_charge_account(&mut data.account, transition + text_bytes) {
                    data.current.clear();
                    data.error = Some(output_too_large());
                    return;
                }
                if let Some(account) = data.account.take() {
                    data.account = Some(account.with_data(data! { open: open }));
                }
            }
            if merging {
                let segment = data.current.pop().expect("segment");
                let mut segment_data = segment.into_data();
                if segment_data.text.try_push_str(text).is_err() {
                    data.current.clear();
                    data.error = Some(output_too_large());
                    return;
                }
                data.current.push(StyledSegment::from_data(segment_data));
                return;
            }
            let text = if let Some(account) = data.account.as_ref() {
                match account.budget.copy_capacity(text) {
                    Ok(text) => text,
                    Err(_) => {
                        data.current.clear();
                        data.error = Some(output_too_large());
                        return;
                    }
                }
            } else {
                crate::budget::AccountedString::from(text.to_owned())
            };
            data.current.push(new!(StyledSegment { text, style }));
        });
    }
}

#[requires(true)]
#[ensures(account.is_none() -> ret)]
fn try_charge_account(account: &mut Option<ByteAccount>, bytes: usize) -> bool {
    let Some(existing) = account.take() else {
        return true;
    };
    let data = existing.into_data();
    let charged = data.budget.charge(bytes).is_ok();
    *account = Some(ByteAccount::from_data(data));
    charged
}

/// Write UTF-8 text into a `String` of the exact byte length counted beforehand.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() == expected_len) || ret.is_err())]
fn write_exact_utf8(
    expected_len: usize,
    write: impl FnOnce(&mut Vec<u8>) -> io::Result<()>,
) -> io::Result<String> {
    let mut bytes = Vec::with_capacity(expected_len);
    write(&mut bytes)?;
    String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Count bytes into a [`CountingSink`], then write the same bytes into an exact-capacity `String`.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| limit.is_none_or(|limit| text.len() <= limit)) || ret.is_err())]
pub(crate) fn write_twice_into_string(
    limit: Option<usize>,
    mut write: impl FnMut(&mut dyn Write) -> io::Result<()>,
) -> io::Result<String> {
    let mut sink = match limit {
        Some(limit) => CountingSink::limited(limit),
        None => CountingSink::unbounded(),
    };
    write(&mut sink)?;
    write_exact_utf8(sink.count(), |bytes| write(bytes))
}

/// Count and test whether `write` modifies `text`; borrow `text` if unchanged,
/// otherwise write once more into an exact-capacity `String`.
#[requires(true)]
#[ensures(
    matches!(&ret, std::borrow::Cow::Borrowed(borrowed) if std::ptr::eq(*borrowed, text))
        || matches!(&ret, std::borrow::Cow::Owned(_))
)]
fn write_twice_into_cow<'a>(
    text: &'a str,
    mut write: impl FnMut(&mut dyn Write) -> io::Result<bool>,
) -> std::borrow::Cow<'a, str> {
    let mut sink = CountingSink::unbounded();
    let changed = write(&mut sink).expect("unbounded count");
    if !changed {
        return std::borrow::Cow::Borrowed(text);
    }
    let owned = write_exact_utf8(sink.count(), |bytes| write(bytes).map(|_| ()))
        .expect("written text is UTF-8");
    std::borrow::Cow::Owned(owned)
}

/// C0 controls other than CR, LF, and horizontal tab.
///
/// A horizontal tab is whitespace. It does not change terminal state.
/// A single-line field keeps the tab byte. DEL and C1 controls pass through.
#[requires(true)]
#[ensures(ret == (character != '\n' && character != '\r' && character != '\t' && (character as u32) <= 0x1F))]
fn is_raw_terminal_control(character: char) -> bool {
    character != '\n' && character != '\r' && character != '\t' && (character as u32) <= 0x1F
}

/// Replace C0 controls other than CR, LF, and horizontal tab with `\u{hex}`.
#[requires(true)]
#[expensive_ensures(!ret.chars().any(is_raw_terminal_control))]
pub(crate) fn escape_terminal_controls(text: &str) -> std::borrow::Cow<'_, str> {
    escape_to_cow(text, is_raw_terminal_control)
}

/// Escape one terminal field. CR and LF become `\u{hex}` too.
///
/// Styled text keeps those bytes as line breaks. A single-line field does not.
#[requires(true)]
#[expensive_ensures(!ret.chars().any(is_single_line_control))]
pub(crate) fn escape_terminal_field(text: &str) -> std::borrow::Cow<'_, str> {
    escape_to_cow(text, is_single_line_control)
}

/// Turn CR LF and a lone CR into LF. Escape every other C0 control.
///
/// Use this for a plain note. A styled note already has color bytes.
#[requires(true)]
#[expensive_ensures(!ret.contains('\r') && !ret.chars().any(is_raw_terminal_control))]
#[expensive_ensures(match &ret {
    std::borrow::Cow::Borrowed(borrowed) => {
        *borrowed == text && !text.contains('\r') && !text.chars().any(is_raw_terminal_control)
    }
    std::borrow::Cow::Owned(_) => {
        text.contains('\r') || text.chars().any(is_raw_terminal_control)
    }
})]
pub(crate) fn escape_terminal_note(text: &str) -> std::borrow::Cow<'_, str> {
    write_twice_into_cow(text, |writer| write_escaped_note(writer, text))
}

/// Turn CR LF and a lone CR into LF. Keep every other byte.
///
/// A styled note already escaped its controls. This pass keeps the color bytes.
#[requires(true)]
#[expensive_ensures(!ret.contains('\r'))]
#[expensive_ensures(match &ret {
    std::borrow::Cow::Borrowed(borrowed) => *borrowed == text && !text.contains('\r'),
    std::borrow::Cow::Owned(_) => text.contains('\r'),
})]
pub(crate) fn normalize_terminal_breaks(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('\r') {
        return std::borrow::Cow::Borrowed(text);
    }
    std::borrow::Cow::Owned(
        write_twice_into_string(None, |writer| write_normalized_breaks(writer, text))
            .expect("normalized text is UTF-8"),
    )
}

#[requires(true)]
#[ensures(ret == (is_raw_terminal_control(character) || character == '\n' || character == '\r'))]
fn is_single_line_control(character: char) -> bool {
    character == '\n' || character == '\r' || is_raw_terminal_control(character)
}

#[requires(true)]
#[expensive_ensures(match &ret {
    std::borrow::Cow::Borrowed(borrowed) => *borrowed == text && !text.chars().any(&should_escape),
    std::borrow::Cow::Owned(_) => text.chars().any(&should_escape),
})]
fn escape_to_cow(text: &str, should_escape: impl Fn(char) -> bool) -> std::borrow::Cow<'_, str> {
    write_twice_into_cow(text, |writer| {
        write_escaped_with(writer, text, &should_escape, None)
    })
}

#[requires(true)]
#[ensures(true)]
fn write_normalized_breaks(writer: &mut (impl Write + ?Sized), text: &str) -> io::Result<()> {
    let mut characters = text.chars().peekable();
    let mut utf8 = [0u8; 4];
    while let Some(character) = characters.next() {
        if character == '\r' {
            if characters.peek() == Some(&'\n') {
                characters.next();
            }
            writer.write_all(b"\n")?;
        } else {
            writer.write_all(character.encode_utf8(&mut utf8).as_bytes())?;
        }
    }
    Ok(())
}

#[requires(true)]
#[expensive_ensures(
    ret.as_ref().is_ok_and(|changed| {
        *changed == (text.contains('\r') || text.chars().any(is_raw_terminal_control))
    }) || ret.is_err()
)]
fn write_escaped_note(writer: &mut (impl Write + ?Sized), text: &str) -> io::Result<bool> {
    let mut changed = false;
    let mut characters = text.chars().peekable();
    let mut utf8 = [0u8; 4];
    while let Some(character) = characters.next() {
        if character == '\r' {
            changed = true;
            if characters.peek() == Some(&'\n') {
                characters.next();
            }
            writer.write_all(b"\n")?;
        } else if is_raw_terminal_control(character) {
            changed = true;
            write_control_escape(writer, character)?;
        } else {
            writer.write_all(character.encode_utf8(&mut utf8).as_bytes())?;
        }
    }
    Ok(changed)
}

#[requires((character as u32) <= 0x1F)]
#[ensures(ret == 5 || ret == 6)]
fn control_escape_bytes(character: char, bytes: &mut [u8; 6]) -> usize {
    let code = character as u32;
    let hex = b"0123456789abcdef";
    bytes[0] = b'\\';
    bytes[1] = b'u';
    bytes[2] = b'{';
    if code < 16 {
        bytes[3] = hex[code as usize];
        bytes[4] = b'}';
        5
    } else {
        bytes[3] = hex[((code >> 4) & 0xF) as usize];
        bytes[4] = hex[(code & 0xF) as usize];
        bytes[5] = b'}';
        6
    }
}

#[requires((character as u32) <= 0x1F)]
#[ensures(true)]
fn write_control_escape(output: &mut (impl Write + ?Sized), character: char) -> io::Result<()> {
    let mut bytes = [0u8; 6];
    let len = control_escape_bytes(character, &mut bytes);
    output.write_all(&bytes[..len])
}

#[invariant(true)]
#[derive(Default)]
pub(crate) struct EscapedWidth {
    width: usize,
}

impl Write for EscapedWidth {
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|written| *written == buf.len()) || ret.is_err())]
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let text = std::str::from_utf8(buf).expect("escaped text chunks are UTF-8");
        self.width += UnicodeWidthStr::width(text);
        Ok(buf.len())
    }

    #[requires(true)]
    #[ensures(ret.is_ok())]
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Measure the escaped terminal width without retaining the text.
#[requires(true)]
#[ensures(true)]
pub(crate) fn escaped_display_width(text: &str) -> usize {
    let mut measurement = EscapedWidth::default();
    write_escaped_with(&mut measurement, text, is_raw_terminal_control, None)
        .expect("width measurement cannot fail");
    measurement.width
}

/// Count escaped bytes until `room` is passed. `None` means the text is larger.
#[requires(true)]
#[ensures(ret.is_none_or(|len| len <= room))]
pub(crate) fn escaped_byte_len_within(text: &str, room: usize) -> Option<usize> {
    let mut sink = CountingSink::limited(room);
    write_escaped_with(&mut sink, text, is_raw_terminal_control, None).ok()?;
    Some(sink.count())
}

#[requires(true)]
#[ensures(ret.is_none_or(|bytes| bytes <= room))]
pub(crate) fn escaped_field_len_within(text: &str, room: usize) -> Option<usize> {
    let mut sink = CountingSink::limited(room);
    write_escaped_with(&mut sink, text, is_single_line_control, None).ok()?;
    Some(sink.count())
}

#[requires(true)]
#[ensures(ret.is_none_or(|bytes| bytes <= room))]
pub(crate) fn escaped_note_len_within(text: &str, room: usize) -> Option<usize> {
    let mut sink = CountingSink::limited(room);
    write_escaped_note(&mut sink, text).ok()?;
    Some(sink.count())
}

#[requires(true)]
#[ensures(ret.is_none_or(|(before, kind, after)| {
    before.len() + kind.as_str().len() + after.len() == text.len()
        && text.as_bytes()[before.len()..].starts_with(kind.as_str().as_bytes())
}))]
#[expensive_ensures(ret.is_none_or(|(before, kind, after)| {
    !before.contains('\n') && !before.contains('\r')
}))]
#[expensive_ensures(ret.is_some() || (!text.contains('\n') && !text.contains('\r')))]
fn split_first_line_break(text: &str) -> Option<(&str, LineBreak, &str)> {
    for (index, character) in text.char_indices() {
        #[cfg(test)]
        LINE_BREAK_CHAR_VISITS.with(jbotci_budget::WorkCounter::charge);
        match character {
            '\n' => return Some((&text[..index], LineBreak::Lf, &text[index + 1..])),
            '\r' => {
                if text.as_bytes().get(index + 1) == Some(&b'\n') {
                    return Some((&text[..index], LineBreak::CrLf, &text[index + 2..]));
                }
                return Some((&text[..index], LineBreak::Cr, &text[index + 1..]));
            }
            _ => {}
        }
    }
    None
}

#[requires(true)]
#[ensures(true)]
fn write_style_transition(
    output: &mut impl Write,
    from: TextStyle,
    to: TextStyle,
) -> io::Result<()> {
    if from == to {
        return Ok(());
    }
    if !to.is_styled() {
        output.write_all(RESET_BYTES)?;
        return Ok(());
    }
    // Close attributes before opening the next color. A following bracket can
    // then keep the attribute close next to the text, as in `\x1b[3mtoi\x1b[23m`.
    if from.is_styled() && from.italic && !to.italic {
        output.write_all(b"\x1b[23m")?;
    }
    if from.is_styled() && from.strikethrough && !to.strikethrough {
        output.write_all(b"\x1b[29m")?;
    }
    if !from.is_styled() || to.color != from.color {
        if let Some(color) = to.color {
            output.write_all(color.as_bytes())?;
        } else if from.color.is_some() {
            output.write_all(b"\x1b[39m")?;
        }
    }
    if to.italic && !from.italic {
        output.write_all(b"\x1b[3m")?;
    }
    if to.strikethrough && !from.strikethrough {
        output.write_all(b"\x1b[9m")?;
    }
    Ok(())
}

#[requires(true)]
#[ensures(from == to -> ret == 0)]
#[ensures(from != to && !to.is_styled() -> ret == RESET_BYTES.len())]
#[ensures(from != to -> ret > 0)]
fn style_transition_len(from: TextStyle, to: TextStyle) -> usize {
    let mut sink = CountingSink::unbounded();
    write_style_transition(&mut sink, from, to).expect("unbounded count");
    sink.count()
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn write_escaped(
    writer: &mut (impl Write + ?Sized),
    text: &str,
    cancellation: Option<&jbotci_interrupt::CancellationToken>,
) -> io::Result<()> {
    write_escaped_with(writer, text, is_raw_terminal_control, cancellation).map(|_| ())
}

#[requires(true)]
#[expensive_ensures(ret.as_ref().is_ok_and(|escaped| *escaped == text.chars().any(&should_escape)) || ret.is_err())]
fn write_escaped_with(
    writer: &mut (impl Write + ?Sized),
    text: &str,
    should_escape: impl Fn(char) -> bool,
    cancellation: Option<&jbotci_interrupt::CancellationToken>,
) -> io::Result<bool> {
    let mut start = 0usize;
    let mut since_poll = 0usize;
    let mut escaped = false;
    for (index, character) in text.char_indices() {
        if since_poll == 1024 {
            poll(cancellation)?;
            since_poll = 0;
        }
        since_poll += 1;
        if !should_escape(character) {
            continue;
        }
        escaped = true;
        if index > start {
            writer.write_all(text[start..index].as_bytes())?;
        }
        write_control_escape(writer, character)?;
        start = index + character.len_utf8();
    }
    if start < text.len() {
        writer.write_all(text[start..].as_bytes())?;
    }
    Ok(escaped)
}

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_some_and(|token| token.is_cancelled_uninstrumented()))]
#[ensures(ret.as_ref().err().is_none_or(|error| error.kind() == io::ErrorKind::Interrupted))]
fn poll(cancellation: Option<&jbotci_interrupt::CancellationToken>) -> io::Result<()> {
    if let Some(token) = cancellation {
        token
            .check()
            .map_err(|error| io::Error::new(io::ErrorKind::Interrupted, error))?;
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.kind() == io::ErrorKind::FileTooLarge)]
fn output_too_large() -> io::Error {
    io::Error::new(io::ErrorKind::FileTooLarge, "output byte limit")
}

/// The output has no raw C0 control except CR, LF, horizontal tab, and color sequences.
#[requires(true)]
#[ensures(true)]
fn serialization_obeys_control_rule(text: &str, color: bool) -> bool {
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\u{1b}' {
            if !color || !skip_style_sequence(&mut characters) {
                return false;
            }
            continue;
        }
        if is_raw_terminal_control(character) {
            return false;
        }
    }
    true
}

#[requires(true)]
#[ensures(true)]
fn skip_style_sequence(characters: &mut std::iter::Peekable<std::str::Chars<'_>>) -> bool {
    if characters.next() != Some('[') {
        return false;
    }
    let mut first = 0u8;
    let mut second = 0u8;
    let mut count = 0u8;
    loop {
        match characters.next() {
            Some(character) if character.is_ascii_digit() && count < 2 => {
                if count == 0 {
                    first = character as u8;
                } else {
                    second = character as u8;
                }
                count += 1;
            }
            Some('m') if count > 0 => {
                return emitted_style_parameter(first, second, count);
            }
            _ => return false,
        }
    }
}

/// `write_style_transition` emits only these SGR parameters.
#[requires(true)]
#[ensures(true)]
fn emitted_style_parameter(first: u8, second: u8, count: u8) -> bool {
    matches!(
        (count, first, second),
        (1, b'0', _)
            | (1, b'3', _)
            | (1, b'9', _)
            | (2, b'2', b'3')
            | (2, b'2', b'9')
            | (2, b'3', b'1')
            | (2, b'3', b'2')
            | (2, b'3', b'3')
            | (2, b'3', b'5')
            | (2, b'3', b'9')
            | (2, b'9', b'1')
            | (2, b'9', b'4')
            | (2, b'9', b'6')
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(unused_imports)]
    use bityzba::{ensures, requires};

    #[requires(true)]
    #[ensures(true)]
    fn document_from(text: &str) -> StyledText {
        let mut builder = StyledBuilder::new();
        builder.push_text(text, TextStyle::default());
        builder.finish()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn styled_copies_keep_capacity_until_the_document_drops() {
        let request =
            crate::budget::RequestOutput::for_text(crate::budget::ByteLimit::new(8).unwrap());
        let mut builder = StyledBuilder::new();
        builder.set_byte_budget(request.text(), false);
        builder.push_text("abc", TextStyle::default());
        assert_eq!(request.capacity().current, 3);
        assert_eq!(request.text().used(), 3);
        builder.push_text("d", TextStyle::default());
        assert_eq!(request.capacity().current, 6);
        assert_eq!(request.capacity().peak, 9);
        assert_eq!(request.text().used(), 4);
        builder.push_text("e", TextStyle::default());
        assert_eq!(request.capacity().current, 6);
        assert_eq!(request.text().used(), 5);
        let document = builder.try_finish().unwrap();
        assert_eq!(request.capacity().current, 6);
        let cloned = document.clone();
        assert_eq!(request.capacity().current, 12);
        drop(cloned);
        assert_eq!(request.capacity().current, 6);
        drop(document);
        assert_eq!(request.capacity().current, 0);
        assert_eq!(request.text().used(), 5);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn one_chunk_keeps_crlf_whole_at_the_cut() {
        let document = document_from("a\r\nbbbb");
        assert_eq!(document.serialize(false), "a\r\nbbbb");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn two_pushes_keep_crlf_whole_at_the_cut() {
        let mut builder = StyledBuilder::new();
        builder.push_text("a\r", TextStyle::default());
        builder.push_text("\nbbbb", TextStyle::default());
        let document = builder.finish();
        assert_eq!(document.serialize(false), "a\r\nbbbb");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_lone_cr_stays_when_the_next_character_differs() {
        let document = document_from("a\rb");
        assert_eq!(document.serialize(false), "a\rb");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn controls_use_the_same_visible_escape_in_both_modes() {
        let mut builder = StyledBuilder::new();
        builder.push_text("a\u{1b}b\u{07}\t\u{7f}\u{9f}", TextStyle::for_depth(0));
        let document = builder.finish();
        let plain = document.serialize(false);
        let colored = document.serialize(true);
        assert_eq!(plain, "a\\u{1b}b\\u{7}\t\u{7f}\u{9f}");
        assert!(colored.contains("a\\u{1b}b\\u{7}\t\u{7f}\u{9f}"));
        assert!(serialization_obeys_control_rule(&plain, false));
        assert!(serialization_obeys_control_rule(&colored, true));
        assert!(!plain.chars().any(is_raw_terminal_control));
        assert!(plain.contains('\t'));
        assert!(plain.contains('\u{7f}'));
        assert!(plain.contains('\u{9f}'));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_small_budget_does_not_copy_a_long_run() {
        let mut builder = StyledBuilder::new();
        builder.set_byte_budget(
            crate::budget::OutputBudget::new(crate::budget::ByteLimit::new(32).unwrap()),
            false,
        );
        builder.push_text(&"a".repeat(1_000_000), TextStyle::default());
        let error = builder
            .try_finish()
            .expect_err("32 bytes cannot hold the run");
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
        let mut colored = StyledBuilder::new();
        colored.set_byte_budget(
            crate::budget::OutputBudget::new(crate::budget::ByteLimit::new(32).unwrap()),
            true,
        );
        colored.push_text(&"a".repeat(1_000_000), TextStyle::for_depth(0));
        let colored_error = colored
            .try_finish()
            .expect_err("32 bytes cannot hold the colored run");
        assert_eq!(colored_error.kind(), io::ErrorKind::FileTooLarge);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_color_postcondition_accepts_only_emitted_styles() {
        assert!(serialization_obeys_control_rule("\u{1b}[0m", true));
        assert!(serialization_obeys_control_rule("\u{1b}[35m", true));
        assert!(serialization_obeys_control_rule("\u{1b}[94m", true));
        assert!(serialization_obeys_control_rule("\u{1b}[23m", true));
        assert!(serialization_obeys_control_rule("\u{1b}[39m", true));
        assert!(!serialization_obeys_control_rule("\u{1b}[2J", true));
        assert!(!serialization_obeys_control_rule("\u{1b}[35m", false));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_cancelled_serializer_returns_interrupted() {
        let source = jbotci_interrupt::CancellationSource::new();
        source.cancel();
        let document = document_from("hello");
        let error = document
            .write_limited(
                false,
                crate::budget::ByteLimit::new(100).expect("positive limit"),
                &source.token(),
            )
            .expect_err("a cancelled write stops");
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn streaming_finish_checks_cancellation_after_the_last_form() {
        let source = jbotci_interrupt::CancellationSource::new();
        let token = source.token();
        let document = document_from("last");
        let mut output = crate::budget::OutputBudget::new(
            crate::budget::ByteLimit::new(100).expect("positive limit"),
        )
        .writer();
        let mut serializer = StyledSerializer::new(&mut output, false, &token);
        serializer.write_document(&document).expect("last form");
        source.cancel();
        let error = serializer
            .finish()
            .expect_err("the exit check observes cancellation");
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    }
}
