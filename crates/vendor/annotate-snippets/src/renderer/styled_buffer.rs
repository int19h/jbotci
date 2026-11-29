//! Adapted from [styled_buffer]
//!
//! [styled_buffer]: https://github.com/rust-lang/rust/blob/894f7a4ba6554d3797404bbf550d9919df060b97/compiler/rustc_errors/src/styled_buffer.rs

use alloc::{vec, vec::Vec};
use core::fmt::{self, Write};

use crate::Level;
use crate::renderer::ElementStyle;
use crate::renderer::stylesheet::Stylesheet;

#[derive(Debug)]
pub(crate) struct StyledBuffer {
    lines: Vec<Vec<StyledChar>>,
    limit: usize,
    bytes: usize,
    exceeded: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StyledChar {
    ch: char,
    style: ElementStyle,
}

impl StyledChar {
    pub(crate) const SPACE: Self = Self::new(' ', ElementStyle::NoStyle);

    pub(crate) const fn new(ch: char, style: ElementStyle) -> Self {
        Self { ch, style }
    }
}

impl StyledBuffer {
    /// `limit` is the maximum UTF-8 size of the layout text, including padding and newlines.
    /// Style codes are not counted here. The caller bounds those on the output writer.
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            lines: vec![],
            limit,
            bytes: 0,
            exceeded: false,
        }
    }

    fn set_bytes(&mut self, bytes: Option<usize>) -> bool {
        match bytes {
            Some(bytes) if bytes <= self.limit && !self.exceeded => {
                self.bytes = bytes;
                true
            }
            _ => {
                self.exceeded = true;
                false
            }
        }
    }

    fn ensure_lines(&mut self, line: usize) -> bool {
        if self.exceeded {
            return false;
        }
        if line >= self.lines.len() {
            let Some(count) = line.checked_add(1) else {
                self.exceeded = true;
                return false;
            };
            let extra_newlines = line.saturating_sub(self.lines.len().saturating_sub(1));
            if !self.set_bytes(self.bytes.checked_add(extra_newlines)) {
                return false;
            }
            if self.limit != usize::MAX && count > self.lines.capacity() {
                self.lines.reserve_exact(count - self.lines.len());
            }
            self.lines.resize(count, Vec::new());
        }
        true
    }

    pub(crate) fn render(
        &self,
        level: &Level<'_>,
        stylesheet: &Stylesheet,
        output: &mut impl Write,
    ) -> fmt::Result {
        if self.exceeded {
            return Err(fmt::Error);
        }
        for (i, line) in self.lines.iter().enumerate() {
            let mut current_style = stylesheet.none;
            for StyledChar { ch, style } in line {
                let ch_style = style.color_spec(level, stylesheet);
                if ch_style != current_style {
                    if !line.is_empty() {
                        write!(output, "{current_style:#}")?;
                    }
                    current_style = ch_style;
                    write!(output, "{current_style}")?;
                }
                output.write_char(*ch)?;
            }
            write!(output, "{current_style:#}")?;
            if i != self.lines.len() - 1 {
                output.write_char('\n')?;
            }
        }
        Ok(())
    }

    /// Sets `chr` with `style` for given `line`, `col`.
    /// If `line` does not exist in our buffer, adds empty lines up to the given
    /// and fills the last line with unstyled whitespace.
    pub(crate) fn putc(&mut self, line: usize, col: usize, chr: char, style: ElementStyle) {
        if !self.ensure_lines(line) {
            return;
        }
        let Some(count) = col.checked_add(1) else {
            self.exceeded = true;
            return;
        };
        let padding = count.saturating_sub(self.lines[line].len());
        let replaced = self.lines[line].get(col).map_or(1, |old| old.ch.len_utf8());
        let bytes = self
            .bytes
            .checked_add(padding)
            .and_then(|bytes| bytes.checked_sub(replaced))
            .and_then(|bytes| bytes.checked_add(chr.len_utf8()));
        if !self.set_bytes(bytes) {
            return;
        }
        if padding > 0 {
            let row = &mut self.lines[line];
            if self.limit != usize::MAX && count > row.capacity() {
                row.reserve_exact(count - row.len());
            }
            row.resize(count, StyledChar::SPACE);
        }
        self.lines[line][col] = StyledChar::new(chr, style);
    }

    /// Writes `chr` across `col_from..col_to` with one budget check and at most one resize.
    pub(crate) fn put_repeat(
        &mut self,
        line: usize,
        col_from: usize,
        col_to: usize,
        chr: char,
        style: ElementStyle,
    ) {
        if col_from >= col_to {
            return;
        }
        if !self.ensure_lines(line) {
            return;
        }
        let line_len = self.lines[line].len();
        let gap = col_from.saturating_sub(line_len);
        let overlap_end = col_to.min(line_len);
        let removed = if col_from < overlap_end {
            self.lines[line][col_from..overlap_end]
                .iter()
                .map(|cell| cell.ch.len_utf8())
                .sum::<usize>()
        } else {
            0
        };
        let added = (col_to - col_from).checked_mul(chr.len_utf8());
        let bytes = added.and_then(|added| {
            self.bytes
                .checked_add(gap)
                .and_then(|bytes| bytes.checked_add(added))
                .and_then(|bytes| bytes.checked_sub(removed))
        });
        if !self.set_bytes(bytes) {
            return;
        }
        let row = &mut self.lines[line];
        if col_to > row.len() {
            if self.limit != usize::MAX && col_to > row.capacity() {
                row.reserve_exact(col_to - row.len());
            }
            row.resize(col_to, StyledChar::SPACE);
        }
        let cell = StyledChar::new(chr, style);
        for slot in &mut row[col_from..col_to] {
            *slot = cell;
        }
    }

    /// Sets `string` with `style` for given `line`, starting from `col`.
    /// If `line` does not exist in our buffer, adds empty lines up to the given
    /// and fills the last line with unstyled whitespace.
    pub(crate) fn puts(&mut self, line: usize, col: usize, string: &str, style: ElementStyle) {
        if string.is_empty() {
            // don't add trailing whitespace (from column offset) for blank strings
            return;
        }
        if !self.ensure_lines(line) {
            return;
        }
        let char_count = string.chars().count();
        let Some(new_len) = col.checked_add(char_count) else {
            self.exceeded = true;
            return;
        };
        let line_len = self.lines[line].len();
        let gap = col.saturating_sub(line_len);
        let overlap_end = new_len.min(line_len);
        let removed = if col < overlap_end {
            self.lines[line][col..overlap_end]
                .iter()
                .map(|cell| cell.ch.len_utf8())
                .sum::<usize>()
        } else {
            0
        };
        let bytes = self
            .bytes
            .checked_add(gap)
            .and_then(|bytes| bytes.checked_add(string.len()))
            .and_then(|bytes| bytes.checked_sub(removed));
        if !self.set_bytes(bytes) {
            return;
        }
        let row = &mut self.lines[line];
        if new_len > row.len() {
            if self.limit != usize::MAX && new_len > row.capacity() {
                row.reserve_exact(new_len - row.len());
            }
            row.resize(new_len, StyledChar::SPACE);
        }
        for (offset, chr) in string.chars().enumerate() {
            row[col + offset] = StyledChar::new(chr, style);
        }
    }

    /// For given `line` inserts `string` with `style` after old content of that line,
    /// adding lines if needed
    pub(crate) fn append(&mut self, line: usize, string: &str, style: ElementStyle) {
        if line >= self.lines.len() {
            self.puts(line, 0, string, style);
        } else {
            let col = self.lines[line].len();
            self.puts(line, col, string, style);
        }
    }

    pub(crate) fn replace(&mut self, line: usize, start: usize, end: usize, string: &str) {
        if self.exceeded || line >= self.lines.len() || start == end {
            return;
        }
        // If the replacement range would be out of bounds, do nothing, as we
        // can't replace things that don't exist.
        if start > self.lines[line].len() || end > self.lines[line].len() {
            return;
        };
        let removed = self.lines[line][start..end]
            .iter()
            .map(|cell| cell.ch.len_utf8())
            .sum::<usize>();
        let bytes = self
            .bytes
            .checked_sub(removed)
            .and_then(|bytes| bytes.checked_add(string.len()));
        if !self.set_bytes(bytes) {
            return;
        }
        self.lines[line].splice(
            start..end,
            string
                .chars()
                .map(|c| StyledChar::new(c, ElementStyle::LineNumber)),
        );
    }

    pub(crate) fn num_lines(&self) -> usize {
        self.lines.len()
    }

    /// Set `style` for `line`, `col_start..col_end` range if:
    /// 1. That line and column range exist in `StyledBuffer`
    /// 2. `overwrite` is `true` or existing style is `Style::NoStyle` or `Style::Quotation`
    pub(crate) fn set_style_range(
        &mut self,
        line: usize,
        col_start: usize,
        col_end: usize,
        style: ElementStyle,
        overwrite: bool,
    ) {
        for col in col_start..col_end {
            self.set_style(line, col, style, overwrite);
        }
    }

    /// Set `style` for `line`, `col` if:
    /// 1. That line and column exist in `StyledBuffer`
    /// 2. `overwrite` is `true` or existing style is `Style::NoStyle` or `Style::Quotation`
    pub(crate) fn set_style(
        &mut self,
        line: usize,
        col: usize,
        style: ElementStyle,
        overwrite: bool,
    ) {
        if let Some(ref mut line) = self.lines.get_mut(line)
            && let Some(StyledChar { style: s, .. }) = line.get_mut(col)
            && (overwrite || matches!(s, ElementStyle::NoStyle | ElementStyle::Quotation))
        {
            *s = style;
        }
    }
}

#[cfg(test)]
mod bounded_tests {
    use super::*;

    #[test]
    fn layout_counts_utf8_and_refuses_growth_at_the_boundary() {
        let mut buffer = StyledBuffer::new(5);
        buffer.putc(0, 0, '😀', ElementStyle::NoStyle);
        buffer.putc(0, 1, 'a', ElementStyle::NoStyle);
        assert_eq!(buffer.bytes, 5);
        assert!(!buffer.exceeded);
        let capacity = buffer.lines[0].capacity();
        buffer.putc(0, 2, 'b', ElementStyle::NoStyle);
        assert!(buffer.exceeded);
        assert_eq!(buffer.lines[0].len(), 2);
        assert_eq!(buffer.lines[0].capacity(), capacity);
    }

    #[test]
    fn layout_refuses_padding_before_it_resizes_a_line() {
        let mut buffer = StyledBuffer::new(1);
        buffer.putc(0, 1000, 'x', ElementStyle::NoStyle);
        assert!(buffer.exceeded);
        assert_eq!(buffer.lines[0].capacity(), 0);
        let mut buffer = StyledBuffer::new(1);
        buffer.putc(1000, 0, 'x', ElementStyle::NoStyle);
        assert!(buffer.exceeded);
        assert!(buffer.lines.is_empty());
    }

    #[test]
    fn replacing_a_character_accounts_for_its_utf8_size() {
        let mut buffer = StyledBuffer::new(4);
        buffer.puts(0, 0, "aa", ElementStyle::NoStyle);
        buffer.putc(0, 0, '😀', ElementStyle::NoStyle);
        assert!(buffer.exceeded);
        assert_eq!(buffer.bytes, 2);
        assert_eq!(buffer.lines[0][0].ch, 'a');
    }

    #[test]
    fn puts_counts_a_gap_and_refuses_before_resize() {
        let mut buffer = StyledBuffer::new(3);
        buffer.puts(0, 2, "ab", ElementStyle::NoStyle);
        assert!(buffer.exceeded);
        assert_eq!(buffer.lines[0].capacity(), 0);
        assert_eq!(buffer.bytes, 0);
    }

    #[test]
    fn put_repeat_accounts_for_gap_overlap_and_refuses_before_resize() {
        let mut buffer = StyledBuffer::new(4);
        buffer.put_repeat(0, 2, 5, '^', ElementStyle::UnderlinePrimary);
        assert!(buffer.exceeded);
        assert_eq!(buffer.lines[0].capacity(), 0);
        assert_eq!(buffer.bytes, 0);

        let mut buffer = StyledBuffer::new(6);
        buffer.put_repeat(0, 2, 5, '^', ElementStyle::UnderlinePrimary);
        assert!(!buffer.exceeded);
        assert_eq!(buffer.bytes, 5);
        assert_eq!(buffer.lines[0].len(), 5);
        assert_eq!(buffer.lines[0].capacity(), 5);
        // Overwriting an existing range does not double-count.
        buffer.put_repeat(0, 2, 5, '-', ElementStyle::UnderlineSecondary);
        assert!(!buffer.exceeded);
        assert_eq!(buffer.bytes, 5);
    }
}
