use std::sync::{Arc, OnceLock};

#[allow(unused_imports)]
use bityzba::{ensures, invariant, new, requires};
use thiserror::Error;

use crate::{LineColumn, SourceId, SourceLocationError, SourceSpan};

/// A byte offset in the original UTF-8 source.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ByteOffset(pub usize);

/// A Unicode scalar offset in the original source.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScalarOffset(pub usize);

/// A UTF-16 code unit offset in the original source.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Utf16Offset(pub usize);

/// The three coordinates of one scalar boundary.
#[invariant(byte.0 >= scalar.0 && utf16.0 >= scalar.0)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceOffsets {
    pub byte: ByteOffset,
    pub scalar: ScalarOffset,
    pub utf16: Utf16Offset,
}

/// An offset or range that does not fit the source.
#[invariant(::CharOffsetOutOfBounds => true)]
#[invariant(::ByteOffsetOutOfBounds => true)]
#[invariant(::ByteOffsetNotCharBoundary => true)]
#[invariant(::SourceLocation(..) => true)]
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum SourceOffsetError {
    #[error("character offset {offset} exceeds source character length {source_len}")]
    CharOffsetOutOfBounds { offset: usize, source_len: usize },
    #[error("byte offset {offset} exceeds source byte length {source_len}")]
    ByteOffsetOutOfBounds { offset: usize, source_len: usize },
    #[error("byte offset {offset} is not a UTF-8 character boundary")]
    ByteOffsetNotCharBoundary { offset: usize },
    #[error("invalid source span: {0}")]
    SourceLocation(#[from] SourceLocationError),
}

/// The rules for recognizing source line breaks.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineConvention {
    /// LF ends a row. CR is part of the row, even before LF.
    Lf,
    /// LF, CRLF, and lone CR end a row.
    Editor,
    /// LF and CRLF end a row. EOF after LF belongs to the last physical row.
    Terminal,
}

#[invariant(::Borrowed(..) => true)]
#[invariant(::Owned(..) => true)]
#[derive(Debug)]
enum SourceText<'text> {
    Borrowed(&'text str),
    Owned(Arc<str>),
}

#[invariant(true)]
#[derive(Debug)]
struct IndexedDocument<'text> {
    text: SourceText<'text>,
    tables: OnceLock<SourceTables>,
}

/// Immutable text and its shared, lazily initialized coordinate and line tables.
#[invariant(true)]
#[derive(Debug, Clone)]
pub struct IndexedSource<'text>(Arc<IndexedDocument<'text>>);

#[invariant(byte.0 >= *lf_line && utf16.0 >= *lf_line)]
#[invariant(byte.0 >= *editor_line && utf16.0 >= *editor_line)]
#[derive(Debug)]
struct Boundary {
    byte: ByteOffset,
    utf16: Utf16Offset,
    lf_line: usize,
    editor_line: usize,
}

#[invariant(start <= content_end && content_end <= next)]
#[derive(Debug)]
struct LineRecord {
    start: ScalarOffset,
    content_end: ScalarOffset,
    next: ScalarOffset,
}

#[invariant(!boundaries.is_empty() && !byte_to_scalar.is_empty() && !utf16_to_scalar.is_empty())]
#[invariant(!lf_lines.is_empty() && !editor_lines.is_empty())]
#[invariant(boundaries[0].byte.0 == 0 && boundaries[0].utf16.0 == 0)]
#[invariant(boundaries.last().unwrap().byte.0 + 1 == byte_to_scalar.len())]
#[invariant(boundaries.last().unwrap().utf16.0 + 1 == utf16_to_scalar.len())]
#[invariant(byte_to_scalar.last().unwrap().0 + 1 == boundaries.len())]
#[invariant(utf16_to_scalar.last().unwrap().0 + 1 == boundaries.len())]
#[derive(Debug)]
struct SourceTables {
    boundaries: Vec<Boundary>,
    byte_to_scalar: Vec<ScalarOffset>,
    utf16_to_scalar: Vec<ScalarOffset>,
    lf_lines: Vec<LineRecord>,
    editor_lines: Vec<LineRecord>,
}

/// One source row with its original coordinates and line convention.
#[invariant(*number < tables.lines(*convention).len())]
#[derive(Debug, Clone, Copy)]
pub struct LineView<'source> {
    text: &'source str,
    tables: &'source SourceTables,
    number: usize,
    convention: LineConvention,
}

impl PartialEq for IndexedSource<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.text() == other.text()
    }
}

impl Eq for IndexedSource<'_> {}

impl<'text> IndexedSource<'text> {
    #[requires(true)]
    #[ensures(ret.text().len() == text.len())]
    pub fn borrowed(text: &'text str) -> Self {
        Self(Arc::new(IndexedDocument {
            text: SourceText::Borrowed(text),
            tables: OnceLock::new(),
        }))
    }

    #[requires(true)]
    #[ensures(ret.text().len() == old(text.len()))]
    pub fn owned(text: Arc<str>) -> IndexedSource<'static> {
        IndexedSource(Arc::new(IndexedDocument {
            text: SourceText::Owned(text),
            tables: OnceLock::new(),
        }))
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn text(&self) -> &str {
        match &self.0.text {
            SourceText::Borrowed(text) => text,
            SourceText::Owned(text) => text,
        }
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|text| std::ptr::eq(text.as_ref(), self.text())))]
    pub fn shared_text(&self) -> Option<Arc<str>> {
        match &self.0.text {
            SourceText::Borrowed(_) => None,
            SourceText::Owned(text) => Some(Arc::clone(text)),
        }
    }

    #[requires(true)]
    #[ensures(ret <= self.text().len())]
    pub fn scalar_count(&self) -> usize {
        self.tables().boundaries.len() - 1
    }

    #[requires(true)]
    #[ensures(ret <= self.text().len())]
    pub fn utf16_count(&self) -> usize {
        self.tables().utf16_to_scalar.len() - 1
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|offsets| offsets.byte == byte) || ret.is_err())]
    pub fn at_byte(&self, byte: ByteOffset) -> Result<SourceOffsets, SourceOffsetError> {
        validate_byte_offset(self.text(), byte)?;
        Ok(self.clamp_byte(byte))
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|offsets| offsets.scalar == scalar) || ret.is_err())]
    pub fn at_scalar(&self, scalar: ScalarOffset) -> Result<SourceOffsets, SourceOffsetError> {
        let tables = self.tables();
        if scalar.0 >= tables.boundaries.len() {
            return Err(SourceOffsetError::CharOffsetOutOfBounds {
                offset: scalar.0,
                source_len: tables.boundaries.len() - 1,
            });
        }
        Ok(tables.offsets(scalar))
    }

    #[requires(true)]
    #[ensures(ret.byte <= byte && self.text().is_char_boundary(ret.byte.0))]
    pub fn clamp_byte(&self, byte: ByteOffset) -> SourceOffsets {
        let tables = self.tables();
        tables.offsets(tables.byte_to_scalar[byte.0.min(self.text().len())])
    }

    #[requires(true)]
    #[ensures(ret.scalar.0 == scalar.0.min(self.scalar_count()))]
    pub fn clamp_scalar(&self, scalar: ScalarOffset) -> SourceOffsets {
        let tables = self.tables();
        tables.offsets(ScalarOffset(scalar.0.min(tables.boundaries.len() - 1)))
    }

    #[requires(true)]
    #[ensures(ret.utf16 <= utf16)]
    pub fn clamp_utf16(&self, utf16: Utf16Offset) -> SourceOffsets {
        let tables = self.tables();
        tables.offsets(tables.utf16_to_scalar[utf16.0.min(tables.utf16_to_scalar.len() - 1)])
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|span| span.byte_start == start.0 && span.byte_end == end.0) || ret.is_err())]
    pub fn span_from_bytes(
        &self,
        source_id: Option<SourceId>,
        start: ByteOffset,
        end: ByteOffset,
    ) -> Result<SourceSpan, SourceOffsetError> {
        validate_byte_offset(self.text(), start)?;
        validate_byte_offset(self.text(), end)?;
        let tables = self.tables();
        SourceSpan::new(
            source_id,
            start.0,
            end.0,
            tables.offsets(tables.byte_to_scalar[start.0]).scalar.0,
            tables.offsets(tables.byte_to_scalar[end.0]).scalar.0,
        )
        .map_err(Into::into)
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|span| span.char_start == start.0 && span.char_end == end.0) || ret.is_err())]
    pub fn span_from_scalars(
        &self,
        source_id: Option<SourceId>,
        start: ScalarOffset,
        end: ScalarOffset,
    ) -> Result<SourceSpan, SourceOffsetError> {
        let start = self.at_scalar(start)?;
        let end = self.at_scalar(end)?;
        SourceSpan::new(
            source_id,
            start.byte.0,
            end.byte.0,
            start.scalar.0,
            end.scalar.0,
        )
        .map_err(Into::into)
    }

    #[requires(true)]
    #[ensures(ret > 0)]
    pub fn line_count(&self, convention: LineConvention) -> usize {
        self.tables().line_count(self.text(), convention)
    }

    #[requires(true)]
    #[ensures(ret.is_some() == (number < self.line_count(convention)))]
    pub fn line(&self, number: usize, convention: LineConvention) -> Option<LineView<'_>> {
        (number < self.line_count(convention)).then(|| {
            new!(LineView {
                number,
                convention,
                text: self.text(),
                tables: self.tables(),
            })
        })
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|line| line.start().byte <= byte) || ret.is_err())]
    pub fn line_at(
        &self,
        byte: ByteOffset,
        convention: LineConvention,
    ) -> Result<LineView<'_>, SourceOffsetError> {
        let offsets = self.at_byte(byte)?;
        Ok(self.line_at_offsets(offsets, convention))
    }

    #[requires(true)]
    #[ensures(ret.start().byte <= byte)]
    pub fn line_at_clamped_byte(
        &self,
        byte: ByteOffset,
        convention: LineConvention,
    ) -> LineView<'_> {
        self.line_at_offsets(self.clamp_byte(byte), convention)
    }

    #[requires(true)]
    #[ensures(ret.line > 0 && ret.column > 0)]
    pub fn lf_location(&self, scalar: ScalarOffset) -> LineColumn {
        let offsets = self.clamp_scalar(scalar);
        let line = self.line_at_offsets(offsets, LineConvention::Lf);
        new!(LineColumn {
            line: line.number + 1,
            column: offsets.scalar.0 - line.start().scalar.0 + 1,
        })
    }

    #[requires(offsets.scalar.0 <= self.scalar_count())]
    #[ensures(ret.start().scalar <= offsets.scalar)]
    fn line_at_offsets(&self, offsets: SourceOffsets, convention: LineConvention) -> LineView<'_> {
        let tables = self.tables();
        let boundary = &tables.boundaries[offsets.scalar.0];
        let line = match convention {
            LineConvention::Editor => boundary.editor_line,
            LineConvention::Lf | LineConvention::Terminal => boundary.lf_line,
        };
        let number = line.min(tables.line_count(self.text(), convention) - 1);
        new!(LineView {
            number,
            convention,
            text: self.text(),
            tables,
        })
    }

    #[requires(true)]
    #[ensures(ret.byte_to_scalar.len() == self.text().len() + 1)]
    fn tables(&self) -> &SourceTables {
        self.0
            .tables
            .get_or_init(|| SourceTables::build(self.text()))
    }
}

impl<'source> LineView<'source> {
    /// A zero-based row number in this view's line convention.
    #[requires(true)]
    #[ensures(ret == self.number)]
    pub fn number(&self) -> usize {
        self.number
    }

    #[requires(true)]
    #[ensures(ret.scalar == self.record().start)]
    pub fn start(&self) -> SourceOffsets {
        self.tables.offsets(self.record().start)
    }

    #[requires(true)]
    #[ensures(self.start().scalar <= ret.scalar && ret.scalar <= self.next().scalar)]
    pub fn content_end(&self) -> SourceOffsets {
        let record = self.record();
        let end = self.tables.offsets(record.content_end);
        let terminated = record.content_end < record.next;
        if self.convention == LineConvention::Terminal
            && terminated
            && end.byte.0 > 0
            && self.text.as_bytes()[end.byte.0 - 1] == b'\r'
        {
            self.tables.offsets(ScalarOffset(record.content_end.0 - 1))
        } else {
            end
        }
    }

    #[requires(true)]
    #[ensures(ret.scalar == self.record().next)]
    pub fn next(&self) -> SourceOffsets {
        self.tables.offsets(self.record().next)
    }

    #[requires(true)]
    #[ensures(ret.len() == self.content_end().byte.0 - self.start().byte.0)]
    pub fn text(&self) -> &'source str {
        &self.text[self.start().byte.0..self.content_end().byte.0]
    }

    /// Clamp a UTF-16 offset to a scalar boundary within this row.
    #[requires(true)]
    #[ensures(self.start().utf16 <= ret.utf16 && ret.utf16 <= self.content_end().utf16)]
    pub(crate) fn clamp_utf16(&self, offset: Utf16Offset) -> SourceOffsets {
        let end = self.content_end();
        let start = self.start();
        let unit = offset.clamp(start.utf16, end.utf16);
        self.tables.offsets(self.tables.utf16_to_scalar[unit.0])
    }

    #[requires(true)]
    #[ensures(ret.start <= ret.content_end && ret.content_end <= ret.next)]
    fn record(&self) -> &LineRecord {
        &self.tables.lines(self.convention)[self.number]
    }
}

impl SourceTables {
    #[requires(true)]
    #[ensures(ret.byte_to_scalar.len() == text.len() + 1)]
    fn build(text: &str) -> Self {
        let mut boundaries = Vec::new();
        let mut byte_to_scalar = Vec::with_capacity(text.len() + 1);
        let mut utf16_to_scalar = Vec::new();
        let mut lf_lines = Vec::new();
        let mut editor_lines = Vec::new();
        let mut lf_start = ScalarOffset(0);
        let mut editor_start = ScalarOffset(0);
        let mut previous_cr = false;

        for (byte, character) in text.char_indices() {
            let scalar = ScalarOffset(boundaries.len());
            let next = ScalarOffset(scalar.0 + 1);
            let utf16 = Utf16Offset(utf16_to_scalar.len());
            boundaries.push(new!(Boundary {
                byte: ByteOffset(byte),
                utf16,
                lf_line: lf_lines.len(),
                editor_line: editor_lines.len(),
            }));
            byte_to_scalar.extend(std::iter::repeat_n(scalar, character.len_utf8()));
            utf16_to_scalar.extend(std::iter::repeat_n(scalar, character.len_utf16()));

            if character == '\n' {
                lf_lines.push(new!(LineRecord {
                    start: lf_start,
                    content_end: scalar,
                    next,
                }));
                lf_start = next;
            }
            let starts_crlf = character == '\r' && text.as_bytes().get(byte + 1) == Some(&b'\n');
            if character == '\n' || (character == '\r' && !starts_crlf) {
                let content_end = ScalarOffset(scalar.0 - usize::from(previous_cr));
                editor_lines.push(new!(LineRecord {
                    start: editor_start,
                    content_end,
                    next,
                }));
                editor_start = next;
            }
            previous_cr = starts_crlf;
        }

        let eof = ScalarOffset(boundaries.len());
        boundaries.push(new!(Boundary {
            byte: ByteOffset(text.len()),
            utf16: Utf16Offset(utf16_to_scalar.len()),
            lf_line: lf_lines.len(),
            editor_line: editor_lines.len(),
        }));
        byte_to_scalar.push(eof);
        utf16_to_scalar.push(eof);
        lf_lines.push(new!(LineRecord {
            start: lf_start,
            content_end: eof,
            next: eof
        }));
        editor_lines.push(new!(LineRecord {
            start: editor_start,
            content_end: eof,
            next: eof
        }));
        #[cfg(feature = "source_work_test_hook")]
        crate::indexed_work::record_table_build(eof.0);
        new!(SourceTables {
            boundaries,
            byte_to_scalar,
            utf16_to_scalar,
            lf_lines,
            editor_lines
        })
    }

    #[requires(scalar.0 < self.boundaries.len())]
    #[ensures(ret.scalar == scalar)]
    fn offsets(&self, scalar: ScalarOffset) -> SourceOffsets {
        #[cfg(feature = "source_work_test_hook")]
        crate::indexed_work::record_coordinate();
        let boundary = &self.boundaries[scalar.0];
        new!(SourceOffsets {
            byte: boundary.byte,
            utf16: boundary.utf16,
            scalar,
        })
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn lines(&self, convention: LineConvention) -> &[LineRecord] {
        match convention {
            LineConvention::Editor => &self.editor_lines,
            LineConvention::Lf | LineConvention::Terminal => &self.lf_lines,
        }
    }

    #[requires(true)]
    #[ensures(ret > 0 && ret <= self.lines(convention).len())]
    fn line_count(&self, text: &str, convention: LineConvention) -> usize {
        let count = self.lines(convention).len();
        count
            - usize::from(
                count > 1 && convention == LineConvention::Terminal && text.ends_with('\n'),
            )
    }
}

#[requires(true)]
#[ensures(ret.is_ok() == source.is_char_boundary(byte.0))]
pub fn validate_byte_offset(source: &str, byte: ByteOffset) -> Result<(), SourceOffsetError> {
    if byte.0 > source.len() {
        return Err(SourceOffsetError::ByteOffsetOutOfBounds {
            offset: byte.0,
            source_len: source.len(),
        });
    }
    if !source.is_char_boundary(byte.0) {
        return Err(SourceOffsetError::ByteOffsetNotCharBoundary { offset: byte.0 });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SourceOffsetError::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn indexed_boundaries_round_trip_in_reverse_order() {
        let text = "a😀é\r\nb\rc\n";
        let source = IndexedSource::borrowed(text);
        let bytes = [0, 1, 5, 7, 8, 9, 10, 11, 12, 13];
        let units = [0, 1, 3, 4, 5, 6, 7, 8, 9, 10];
        for scalar in (0..bytes.len()).rev() {
            let scalar_offset = ScalarOffset(scalar);
            let byte = ByteOffset(bytes[scalar]);
            let utf16 = Utf16Offset(units[scalar]);
            let offsets = source.at_scalar(scalar_offset).unwrap();
            assert_eq!(offsets.byte, byte);
            assert_eq!(offsets.utf16, utf16);
            assert_eq!(source.at_byte(byte).unwrap(), offsets);
            assert_eq!(source.clamp_utf16(utf16), offsets);
        }
        assert_eq!(source.clamp_utf16(Utf16Offset(2)).byte, ByteOffset(1));
        assert_eq!(source.clamp_byte(ByteOffset(2)).byte, ByteOffset(1));

        let lf = source.lf_location(ScalarOffset(7));
        assert_eq!((lf.line, lf.column), (2, 3));
        let editor = source
            .line_at(ByteOffset(11), LineConvention::Editor)
            .unwrap();
        assert_eq!((editor.number(), editor.start().byte), (2, ByteOffset(11)));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn strict_span_errors_keep_endpoint_order() {
        let source = IndexedSource::borrowed("é");
        assert_eq!(
            source.span_from_bytes(None, ByteOffset(1), ByteOffset(3)),
            Err(ByteOffsetNotCharBoundary { offset: 1 }),
        );
        assert_eq!(
            source.span_from_bytes(None, ByteOffset(3), ByteOffset(1)),
            Err(ByteOffsetOutOfBounds {
                offset: 3,
                source_len: 2
            }),
        );
        assert_eq!(
            source.span_from_scalars(None, ScalarOffset(2), ScalarOffset(0)),
            Err(CharOffsetOutOfBounds {
                offset: 2,
                source_len: 1
            }),
        );
        assert_eq!(
            source.span_from_scalars(None, ScalarOffset(1), ScalarOffset(0)),
            Err(SourceLocation(SourceLocationError::ByteRangeInverted {
                start: 2,
                end: 0
            })),
        );
        let span = IndexedSource::borrowed("a😀b")
            .span_from_scalars(None, ScalarOffset(1), ScalarOffset(2))
            .unwrap();
        assert_eq!((span.byte_start, span.byte_end), (1, 5));
        assert_eq!(serde_json::to_string(&span).unwrap(), "[1,2]");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn line_views_preserve_their_break_rules() {
        for (text, lf, terminal, editor) in [
            ("", &[""][..], &[""][..], &[""][..]),
            ("\n", &["", ""], &[""], &["", ""]),
            ("a\r\nb", &["a\r", "b"], &["a", "b"], &["a", "b"]),
            ("a\r", &["a\r"], &["a\r"], &["a", ""]),
            ("\r\r\n", &["\r\r", ""], &["\r"], &["", "", ""]),
        ] {
            let source = IndexedSource::borrowed(text);
            for (convention, expected) in [
                (LineConvention::Lf, lf),
                (LineConvention::Terminal, terminal),
                (LineConvention::Editor, editor),
            ] {
                assert_eq!(source.line_count(convention), expected.len());
                for (number, expected_row) in expected.iter().enumerate().rev() {
                    let line = source.line(number, convention).unwrap();
                    assert_eq!(line.text(), *expected_row);
                    assert_eq!(
                        source
                            .line_at(line.start().byte, convention)
                            .unwrap()
                            .number(),
                        number
                    );
                }
            }
        }
    }
}
