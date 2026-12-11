#[cfg(test)]
use std::cell::Cell;
use std::ops::Range;
use std::sync::OnceLock;

use annotate_snippets::renderer::indexed::{
    IndexedCause, IndexedLine, IndexedLocation, IndexedWindow, scalar_replacement, scalar_width,
};
#[allow(unused_imports)]
use bityzba::{ensures, invariant, new, requires};
use jbotci_source::{
    ByteOffset, IndexedSource, LineConvention, LineView, NormalizedScalarOffset,
    TerminalCellOffset, WindowPlan,
};

#[cfg(test)]
#[invariant(true)]
#[derive(Debug, Default)]
pub(super) struct TerminalWork {
    pub source_bytes: Cell<usize>,
    pub rows: Cell<usize>,
    pub source_rows: Cell<usize>,
    pub run_writes: Cell<usize>,
    pub emitted_cells: Cell<usize>,
    pub copied_bytes: Cell<usize>,
}

/// A terminal projection of the immutable source used for diagnostic conversion.
#[invariant(true)]
#[derive(Debug)]
pub(super) struct TerminalSource<'source, 'text> {
    source: &'source IndexedSource<'text>,
    rows: OnceLock<Vec<ProjectedRow>>,
    #[cfg(test)]
    pub(super) work: TerminalWork,
}

impl<'source, 'text> TerminalSource<'source, 'text> {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn new(source: &'source IndexedSource<'text>) -> Self {
        Self {
            source,
            rows: OnceLock::new(),
            #[cfg(test)]
            work: TerminalWork::default(),
        }
    }

    #[requires(number < self.source.line_count(LineConvention::Terminal))]
    #[ensures(!ret.normalized.is_empty())]
    fn row(&self, number: usize) -> &ProjectedRow {
        let rows = self.rows.get_or_init(|| {
            (0..self.source.line_count(LineConvention::Terminal))
                .map(|number| {
                    let row = self.source.line(number, LineConvention::Terminal).unwrap();
                    #[cfg(test)]
                    self.work
                        .source_bytes
                        .set(self.work.source_bytes.get() + row.text().len());
                    ProjectedRow::build(row)
                })
                .collect()
        });
        &rows[number]
    }
}

impl IndexedCause for TerminalSource<'_, '_> {
    #[requires(true)]
    #[ensures(ret.len() == self.source.text().len())]
    fn text(&self) -> &str {
        self.source.text()
    }

    #[requires(true)]
    #[ensures(ret.is_some() == (line < self.source.line_count(LineConvention::Terminal)))]
    fn line_text(&self, line: usize) -> Option<&str> {
        let view = self.source.line(line, LineConvention::Terminal)?;
        #[cfg(test)]
        self.work.source_rows.set(self.work.source_rows.get() + 1);
        Some(&self.text()[view.start().byte.0..view.content_end().byte.0])
    }

    #[requires(line < self.source.line_count(LineConvention::Terminal))]
    #[ensures(ret.raw_width == *self.row(line).raw_columns.last().unwrap())]
    fn line(&self, line: usize) -> IndexedLine {
        self.row(line).summary
    }

    #[requires(byte <= self.text().len().saturating_add(1))]
    #[ensures(ret.line < self.source.line_count(LineConvention::Terminal))]
    fn location(&self, byte: usize, is_start: bool) -> IndexedLocation {
        let line = self
            .source
            .line_at_clamped_byte(ByteOffset(byte), LineConvention::Terminal);
        let last = line.content_end();
        let offset = self
            .source
            .at_byte(ByteOffset(byte.min(last.byte.0)))
            .unwrap();
        let scalar = offset.scalar.0 - line.start().scalar.0;
        IndexedLocation {
            line: line.number(),
            scalar: scalar + usize::from(is_start && byte > last.byte.0),
            display: self.row(line.number()).raw_columns[scalar],
        }
    }

    #[requires(byte <= self.text().len().saturating_add(1))]
    #[ensures(true)]
    fn past_line_content(&self, byte: usize) -> bool {
        let line = self
            .source
            .line_at_clamped_byte(ByteOffset(byte), LineConvention::Terminal);
        byte > line.content_end().byte.0
    }

    #[requires(self.text().is_char_boundary(end))]
    #[ensures(ret <= end)]
    fn newline_count(&self, end: usize) -> usize {
        let lf_prefix = self
            .source
            .line_at(ByteOffset(end), LineConvention::Lf)
            .unwrap()
            .number();
        lf_prefix - usize::from(end > 0 && self.text().as_bytes()[end - 1] == b'\n')
    }

    #[requires(line < self.source.line_count(LineConvention::Terminal))]
    #[requires(left <= right && right <= self.row(line).summary.normalized_width)]
    #[ensures(ret.legacy_source.start <= ret.legacy_source.end)]
    fn window(
        &self,
        line: usize,
        left: usize,
        right: usize,
        left_marker: bool,
        right_marker: bool,
        marker_width: usize,
    ) -> IndexedWindow {
        let row = self.row(line);
        let left = TerminalCellOffset(left);
        let right = TerminalCellOffset(right);
        let start = row.cells[left.0].first;
        let display_left = row.normalized[start.0].cell;
        let end_limit = TerminalCellOffset(
            display_left
                .0
                .saturating_add(right.0 - left.0)
                .min(row.summary.normalized_width),
        );
        let end = row.cells[end_limit.0].last;
        let end_cell = row.normalized[end.0].cell;
        let content_start = if left_marker {
            let boundary = display_left.0.saturating_add(marker_width);
            row.cells
                .get(boundary)
                .map_or(end, |cell| cell.first.min(end))
        } else {
            start
        };
        let left_marker_width = row.normalized[content_start.0].cell.0 - display_left.0;
        let right_marker_replaced_scalars = right_marker.then(|| {
            let right_marker_start = if end_cell.0 >= marker_width {
                row.cells[end_cell.0 - marker_width]
                    .last
                    .max(start)
                    .min(end)
            } else {
                start
            };
            end.0 - right_marker_start.0
        });
        let plan = WindowPlan::new(
            NormalizedScalarOffset(0)..NormalizedScalarOffset(row.normalized.len() - 1),
            &[content_start..end],
        );
        let legacy_source = plan
            .pieces()
            .iter()
            .find(|piece| piece.is_retained())
            .map_or(content_start.0..content_start.0, |piece| {
                let range = piece.range();
                range.start.0..range.end.0
            });
        IndexedWindow {
            display_left: display_left.0,
            left_marker_width,
            right_marker_replaced_scalars,
            legacy_source,
        }
    }

    #[requires(line < self.source.line_count(LineConvention::Terminal))]
    #[requires(scalar + 1 < self.row(line).normalized.len())]
    #[ensures(true)]
    fn normalized_char(&self, line: usize, scalar: usize) -> char {
        let boundary = &self.row(line).normalized[scalar];
        let character = boundary.replacement.unwrap_or_else(|| {
            self.text()[boundary.source_byte..]
                .chars()
                .next()
                .expect("retained scalar")
        });
        #[cfg(test)]
        self.work
            .copied_bytes
            .set(self.work.copied_bytes.get() + character.len_utf8());
        character
    }

    #[requires(line < self.source.line_count(LineConvention::Terminal))]
    #[requires(range.start <= range.end && range.end < self.row(line).normalized.len())]
    #[ensures(ret >= range.len())]
    fn normalized_bytes(&self, line: usize, range: Range<usize>) -> usize {
        let row = self.row(line);
        row.normalized[range.end].byte - row.normalized[range.start].byte
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    fn record_layout_work(&self, rows: usize, writes: usize, emitted_scalars: usize) {
        self.work.rows.set(self.work.rows.get() + rows);
        self.work
            .run_writes
            .set(self.work.run_writes.get() + writes);
        self.work
            .emitted_cells
            .set(self.work.emitted_cells.get() + emitted_scalars);
    }
}

#[invariant(true)]
#[derive(Debug)]
struct NormalizedBoundary {
    cell: TerminalCellOffset,
    byte: usize,
    source_byte: usize,
    replacement: Option<char>,
}

#[invariant(true)]
#[derive(Debug)]
struct CellBoundaries {
    first: NormalizedScalarOffset,
    last: NormalizedScalarOffset,
}

#[invariant(!raw_columns.is_empty() && raw_columns[0] == 0)]
#[invariant(!normalized.is_empty() && normalized[0].byte == 0 && normalized[0].cell.0 == 0)]
#[invariant(cells.len() == summary.normalized_width + 1)]
#[derive(Debug)]
struct ProjectedRow {
    summary: IndexedLine,
    raw_columns: Vec<usize>,
    normalized: Vec<NormalizedBoundary>,
    cells: Vec<CellBoundaries>,
}

impl ProjectedRow {
    #[requires(true)]
    #[ensures(ret.summary.normalized_width == ret.normalized.last().unwrap().cell.0)]
    fn build(line: LineView<'_>) -> Self {
        let text = line.text();
        let source_start = line.start().byte.0;
        let mut raw_columns = vec![0];
        let mut normalized = Vec::new();
        let mut raw_width = 0;
        let mut normalized_width = 0;
        let mut normalized_bytes = 0;
        let mut leading_whitespace = 0;
        let mut text_start = None;
        let mut text_end = 0;
        let mut first_normalized_non_space = None;
        for (byte, character) in text.char_indices() {
            let width = scalar_width(character);
            raw_width += width;
            raw_columns.push(raw_width);
            if character.is_whitespace() {
                if text_start.is_none() {
                    leading_whitespace += if character == '\t' { width } else { 1 };
                }
            } else {
                text_start.get_or_insert(byte);
                text_end = byte + character.len_utf8();
            }
            let mut encoded = [0; 4];
            let original = character.encode_utf8(&mut encoded);
            let replacement = scalar_replacement(character);
            for character in replacement.unwrap_or(original).chars() {
                if first_normalized_non_space.is_none() && !character.is_whitespace() {
                    first_normalized_non_space = Some(normalized.len());
                }
                normalized.push(NormalizedBoundary {
                    cell: TerminalCellOffset(normalized_width),
                    byte: normalized_bytes,
                    source_byte: source_start + byte,
                    replacement: replacement.map(|_| character),
                });
                normalized_width += scalar_width(character);
                normalized_bytes += character.len_utf8();
            }
        }
        normalized.push(NormalizedBoundary {
            cell: TerminalCellOffset(normalized_width),
            byte: normalized_bytes,
            source_byte: source_start + text.len(),
            replacement: None,
        });
        let shows_in_multiline_tail = text_start.is_some_and(|start| {
            let trimmed = &text[start..text_end];
            !matches!(trimmed, "{" | "}" | "(" | ")" | "[" | "]")
                && (!trimmed.starts_with("//")
                    || trimmed.starts_with("///")
                    || trimmed.starts_with("//!"))
        });
        let summary = IndexedLine {
            raw_width,
            normalized_width,
            leading_whitespace,
            first_normalized_non_space,
            has_non_space: text_start.is_some(),
            shows_in_multiline_tail,
        };
        let mut first = 0;
        let mut last = 0;
        let cells = (0..=normalized_width)
            .map(|cell| {
                while normalized[first].cell.0 < cell {
                    first += 1;
                }
                while normalized
                    .get(last + 1)
                    .is_some_and(|boundary| boundary.cell.0 <= cell)
                {
                    last += 1;
                }
                CellBoundaries {
                    first: NormalizedScalarOffset(first),
                    last: NormalizedScalarOffset(last),
                }
            })
            .collect();
        new!(ProjectedRow {
            summary,
            raw_columns,
            normalized,
            cells
        })
    }
}
