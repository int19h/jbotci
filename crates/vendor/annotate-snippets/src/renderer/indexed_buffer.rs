use alloc::rc::Rc;
use alloc::vec::Vec;
use core::fmt::{self, Write};
use core::ops::Range;

use super::indexed::IndexedCause;
use super::styled_buffer::StyledBuffer;
use super::{ElementStyle, Stylesheet};
use crate::Level;

#[cfg_attr(feature = "jbotci-indexed", bityzba::invariant(::Dense(..) => true))]
#[cfg_attr(feature = "jbotci-indexed", bityzba::invariant(::Indexed(..) => true))]
pub(crate) enum LayoutBuffer<'a> {
    Dense(StyledBuffer),
    Indexed(IndexedBuffer<'a>),
}

impl<'a> LayoutBuffer<'a> {
    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    pub(crate) fn new(limit: usize, index: Option<&'a dyn IndexedCause>) -> Self {
        if let Some(_index) = index {
            Self::Indexed(IndexedBuffer {
                rows: Vec::new(),
                bytes: 0,
                limit,
                exceeded: false,
                #[cfg(feature = "indexed-work")]
                index: _index,
            })
        } else {
            Self::Dense(StyledBuffer::new(limit))
        }
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    pub(crate) fn render(
        &self,
        level: &Level<'_>,
        stylesheet: &Stylesheet,
        output: &mut impl Write,
    ) -> fmt::Result {
        match self {
            Self::Dense(buffer) => buffer.render(level, stylesheet, output),
            Self::Indexed(buffer) => buffer.render(level, stylesheet, output),
        }
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    pub(crate) fn num_lines(&self) -> usize {
        match self {
            Self::Dense(buffer) => buffer.num_lines(),
            Self::Indexed(buffer) => buffer.rows.len(),
        }
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    pub(crate) fn putc(&mut self, line: usize, col: usize, ch: char, style: ElementStyle) {
        match self {
            Self::Dense(buffer) => buffer.putc(line, col, ch, style),
            Self::Indexed(buffer) => match col.checked_add(1) {
                Some(end) => buffer.repeat(line, col..end, ch, style),
                None => {
                    buffer.ensure_row(line);
                    buffer.update_bytes(None);
                }
            },
        }
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    pub(crate) fn repeat(
        &mut self,
        line: usize,
        cols: Range<usize>,
        ch: char,
        style: ElementStyle,
    ) {
        match self {
            Self::Dense(buffer) => {
                for col in cols {
                    buffer.putc(line, col, ch, style);
                }
            }
            Self::Indexed(buffer) => buffer.repeat(line, cols, ch, style),
        }
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    pub(crate) fn puts(&mut self, line: usize, col: usize, text: &str, style: ElementStyle) {
        match self {
            Self::Dense(buffer) => buffer.puts(line, col, text, style),
            Self::Indexed(buffer) => {
                buffer.write(line, col, text.chars().count(), text.len(), style, || {
                    Content::Text(Rc::new(Text::new(text)))
                })
            }
        }
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(matches!(self, Self::Indexed(_))))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    pub(crate) fn put_source(
        &mut self,
        line: usize,
        col: usize,
        source: &'a dyn IndexedCause,
        source_row: usize,
        range: Range<usize>,
    ) {
        let Self::Indexed(buffer) = self else {
            unreachable!()
        };
        let len = range.len();
        let bytes = source.normalized_bytes(source_row, range.clone());
        buffer.write(line, col, len, bytes, ElementStyle::Quotation, || {
            Content::Source {
                source,
                row: source_row,
                start: range.start,
            }
        });
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    pub(crate) fn append(&mut self, line: usize, text: &str, style: ElementStyle) {
        match self {
            Self::Dense(buffer) => buffer.append(line, text, style),
            Self::Indexed(buffer) => {
                let col = buffer.rows.get(line).map_or(0, |row| row.len);
                buffer.write(line, col, text.chars().count(), text.len(), style, || {
                    Content::Text(Rc::new(Text::new(text)))
                });
            }
        }
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    pub(crate) fn replace(&mut self, line: usize, start: usize, end: usize, text: &str) {
        match self {
            Self::Dense(buffer) => buffer.replace(line, start, end, text),
            Self::Indexed(buffer) => buffer.replace(line, start..end, text),
        }
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    pub(crate) fn set_style_range(
        &mut self,
        line: usize,
        start: usize,
        end: usize,
        style: ElementStyle,
        overwrite: bool,
    ) {
        match self {
            Self::Dense(buffer) => buffer.set_style_range(line, start, end, style, overwrite),
            Self::Indexed(buffer) => {
                if let Some(row) = buffer.rows.get_mut(line) {
                    let cols = start.min(row.len)..end.min(row.len);
                    let runs = row.split(cols);
                    for run in &mut row.runs[runs] {
                        if overwrite
                            || matches!(run.style, ElementStyle::NoStyle | ElementStyle::Quotation)
                        {
                            run.style = style;
                        }
                    }
                }
            }
        }
    }
}

#[cfg_attr(feature = "jbotci-indexed", bityzba::invariant(true))]
pub(crate) struct IndexedBuffer<'a> {
    rows: Vec<Row<'a>>,
    limit: usize,
    #[cfg(feature = "indexed-work")]
    index: &'a dyn IndexedCause,
    bytes: usize,
    exceeded: bool,
}

impl<'a> IndexedBuffer<'a> {
    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    fn update_bytes(&mut self, next: Option<usize>) -> bool {
        if self.exceeded {
            return false;
        }
        match next {
            Some(bytes) if bytes <= self.limit => {
                self.bytes = bytes;
                true
            }
            _ => {
                self.exceeded = true;
                false
            }
        }
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    fn ensure_row(&mut self, line: usize) -> bool {
        if self.exceeded {
            return false;
        }
        if line >= self.rows.len() {
            let Some(count) = line.checked_add(1) else {
                return self.update_bytes(None);
            };
            let newlines = line.saturating_sub(self.rows.len().saturating_sub(1));
            if !self.update_bytes(self.bytes.checked_add(newlines)) {
                return false;
            }
            #[cfg(feature = "indexed-work")]
            self.index.record_layout_work(count - self.rows.len(), 0, 0);
            self.rows.resize_with(count, Row::default);
        }
        true
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    fn write(
        &mut self,
        line: usize,
        col: usize,
        len: usize,
        bytes: usize,
        style: ElementStyle,
        content: impl FnOnce() -> Content<'a>,
    ) {
        if len == 0 || !self.ensure_row(line) {
            return;
        }
        let Some(end) = col.checked_add(len) else {
            self.update_bytes(None);
            return;
        };
        let row = &self.rows[line];
        let gap = col.saturating_sub(row.len);
        let replaced = row.bytes(col..end.min(row.len));
        let next = self
            .bytes
            .checked_add(gap)
            .and_then(|size| size.checked_add(bytes))
            .and_then(|size| size.checked_sub(replaced));
        if self.update_bytes(next) {
            #[cfg(feature = "indexed-work")]
            self.index.record_layout_work(0, 1, 0);
            self.rows[line].write(
                col..end,
                Run {
                    content: content(),
                    offset: 0,
                    len,
                    style,
                },
            );
        }
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    fn repeat(&mut self, line: usize, cols: Range<usize>, ch: char, style: ElementStyle) {
        if cols.is_empty() || !self.ensure_row(line) {
            return;
        }
        let row = &self.rows[line];
        let mut pending = Some(self.bytes);
        let mut peak = self.bytes;
        let bytes_per_cell = ch.len_utf8();
        for (run, part) in row.parts(cols.start..cols.end.min(row.len)) {
            if let Content::Fill(old) = run.content {
                pending = pending.and_then(|bytes| {
                    bytes
                        .checked_sub(old.len_utf8().checked_mul(part.len())?)?
                        .checked_add(bytes_per_cell.checked_mul(part.len())?)
                });
                peak = peak.max(pending.unwrap_or(usize::MAX));
            } else {
                // Underline rows can contain label text. Apply each byte delta
                // in order because a later wider label scalar can reduce the size.
                for offset in part {
                    pending = pending.and_then(|bytes| {
                        bytes
                            .checked_sub(run.character(offset).len_utf8())?
                            .checked_add(bytes_per_cell)
                    });
                    peak = peak.max(pending.unwrap_or(usize::MAX));
                }
            }
        }
        let gap = cols.start.saturating_sub(row.len);
        let added = cols.end.saturating_sub(row.len.max(cols.start));
        let next = pending.and_then(|bytes| {
            bytes
                .checked_add(gap)?
                .checked_add(added.checked_mul(bytes_per_cell)?)
        });
        if peak > self.limit || !self.update_bytes(next) {
            self.update_bytes(None);
            return;
        }
        let len = cols.len();
        #[cfg(feature = "indexed-work")]
        self.index.record_layout_work(0, 1, 0);
        self.rows[line].write(
            cols,
            Run {
                content: Content::Fill(ch),
                offset: 0,
                len,
                style,
            },
        );
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    fn replace(&mut self, line: usize, cols: Range<usize>, text: &str) {
        let Some(row) = self.rows.get(line) else {
            return;
        };
        if cols.is_empty() || cols.end > row.len {
            return;
        }
        let removed = row.bytes(cols.clone());
        if !self.update_bytes(
            self.bytes
                .checked_sub(removed)
                .and_then(|bytes| bytes.checked_add(text.len())),
        ) {
            return;
        }
        #[cfg(feature = "indexed-work")]
        self.index.record_layout_work(0, 1, 0);
        let replacement = Run {
            content: Content::Text(Rc::new(Text::new(text))),
            offset: 0,
            len: text.chars().count(),
            style: ElementStyle::LineNumber,
        };
        let row = &mut self.rows[line];
        let removed_len = cols.len();
        let indices = row.split(cols);
        row.len = row.len - removed_len + replacement.len;
        row.runs
            .splice(indices, (replacement.len > 0).then_some(replacement));
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    fn render(
        &self,
        level: &Level<'_>,
        stylesheet: &Stylesheet,
        output: &mut impl Write,
    ) -> fmt::Result {
        if self.exceeded {
            return Err(fmt::Error);
        }
        for (line, row) in self.rows.iter().enumerate() {
            #[cfg(feature = "indexed-work")]
            self.index.record_layout_work(0, 0, row.len);
            let mut style = stylesheet.none;
            for run in &row.runs {
                let next = run.style.color_spec(level, stylesheet);
                if style != next {
                    write!(output, "{style:#}{next}")?;
                    style = next;
                }
                for offset in 0..run.len {
                    output.write_char(run.character(offset))?;
                }
            }
            write!(output, "{style:#}")?;
            if line + 1 < self.rows.len() {
                output.write_char('\n')?;
            }
        }
        Ok(())
    }
}

#[cfg_attr(feature = "jbotci-indexed", bityzba::invariant(::Fill(..) => true))]
#[cfg_attr(feature = "jbotci-indexed", bityzba::invariant(::Text(..) => true))]
#[cfg_attr(feature = "jbotci-indexed", bityzba::invariant(::Source { .. } => true))]
#[derive(Clone)]
enum Content<'a> {
    Fill(char),
    Text(Rc<Text>),
    Source {
        source: &'a dyn IndexedCause,
        row: usize,
        start: usize,
    },
}

#[cfg_attr(feature = "jbotci-indexed", bityzba::invariant(true))]
struct Text {
    chars: Vec<char>,
    bytes: Vec<usize>,
}

impl Text {
    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    fn new(text: &str) -> Self {
        let mut chars = Vec::new();
        let mut bytes = Vec::new();
        for (byte, character) in text.char_indices() {
            chars.push(character);
            bytes.push(byte);
        }
        bytes.push(text.len());
        Self { chars, bytes }
    }
}

#[cfg_attr(feature = "jbotci-indexed", bityzba::invariant(true))]
struct Run<'a> {
    content: Content<'a>,
    offset: usize,
    len: usize,
    style: ElementStyle,
}

impl Run<'_> {
    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(offset < self.len))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    fn character(&self, offset: usize) -> char {
        let offset = self.offset + offset;
        match &self.content {
            Content::Fill(ch) => *ch,
            Content::Text(text) => text.chars[offset],
            Content::Source { source, row, start } => source.normalized_char(*row, start + offset),
        }
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(part.start <= part.end && part.end <= self.len))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    fn bytes(&self, part: Range<usize>) -> usize {
        let first = self.offset + part.start;
        let last = self.offset + part.end;
        match &self.content {
            Content::Fill(ch) => ch.len_utf8() * part.len(),
            Content::Text(text) => text.bytes[last] - text.bytes[first],
            Content::Source { source, row, start } => {
                source.normalized_bytes(*row, start + first..start + last)
            }
        }
    }
}

#[cfg_attr(feature = "jbotci-indexed", bityzba::invariant(true))]
#[derive(Default)]
struct Row<'a> {
    len: usize,
    runs: Vec<Run<'a>>,
}

impl<'a> Row<'a> {
    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    fn parts(&self, columns: Range<usize>) -> impl Iterator<Item = (&Run<'a>, Range<usize>)> {
        self.runs
            .iter()
            .scan(0, move |start, run| {
                let first = *start;
                *start += run.len;
                let lo = columns.start.max(first);
                let hi = columns.end.min(*start);
                Some((lo < hi).then(|| (run, lo - first..hi - first)))
            })
            .flatten()
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    fn bytes(&self, columns: Range<usize>) -> usize {
        self.parts(columns).map(|(run, part)| run.bytes(part)).sum()
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    fn split_boundary(&mut self, column: usize) -> usize {
        let mut start = 0;
        for (index, run) in self.runs.iter_mut().enumerate() {
            let inner = column - start;
            if inner == 0 {
                return index;
            }
            if inner < run.len {
                let right = Run {
                    content: run.content.clone(),
                    offset: run.offset + inner,
                    len: run.len - inner,
                    style: run.style,
                };
                run.len = inner;
                self.runs.insert(index + 1, right);
                return index + 1;
            }
            start += run.len;
        }
        self.runs.len()
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    fn split(&mut self, columns: Range<usize>) -> Range<usize> {
        let first = self.split_boundary(columns.start);
        let last = self.split_boundary(columns.end.max(columns.start));
        first..last
    }

    #[cfg_attr(feature = "jbotci-indexed", bityzba::requires(true))]
    #[cfg_attr(feature = "jbotci-indexed", bityzba::ensures(true))]
    fn write(&mut self, columns: Range<usize>, replacement: Run<'a>) {
        if columns.start > self.len {
            self.runs.push(Run {
                content: Content::Fill(' '),
                offset: 0,
                len: columns.start - self.len,
                style: ElementStyle::NoStyle,
            });
        }
        let new_len = self.len.max(columns.end);
        let replaced = self.split(columns.start..columns.end.min(self.len));
        self.runs.splice(replaced, Some(replacement));
        self.len = new_len;
    }
}
