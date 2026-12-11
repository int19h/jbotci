use std::sync::Arc;

#[allow(unused_imports)]
use bityzba::{ensures, invariant, new, requires};
use jbotci_source::{
    ByteOffset, IndexedSource, LineConvention, ScalarOffset, SourceId, SourceOffsets, SourceSpan,
    Utf16Offset,
};

/// Largest line or column value representable by the LSP `uinteger` domain.
pub const MAX_POSITION_VALUE: usize = 2_147_483_647;

/// Column-unit encoding for zero-based editor positions.
#[invariant(true, "all position encodings are valid")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PositionEncoding {
    /// UTF-8 code units (bytes).
    Utf8,
    /// UTF-16 code units, the default encoding in LSP clients.
    Utf16,
    /// UTF-32 code units (Unicode scalar values).
    Utf32,
}

/// A zero-based line and column position in a caller-selected encoding.
#[invariant(*line <= MAX_POSITION_VALUE, "line must fit the LSP uinteger domain")]
#[invariant(*column <= MAX_POSITION_VALUE, "column must fit the LSP uinteger domain")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

impl Position {
    #[requires(true)]
    #[ensures(ret.line == line.min(MAX_POSITION_VALUE))]
    #[ensures(ret.column == column.min(MAX_POSITION_VALUE))]
    pub fn new(line: usize, column: usize) -> Self {
        new!(Position {
            line: line.min(MAX_POSITION_VALUE),
            column: column.min(MAX_POSITION_VALUE),
        })
    }
}

/// An ordered, half-open pair of editor positions.
#[invariant(start <= end, "position ranges must be ordered")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PositionRange {
    pub start: Position,
    pub end: Position,
}

impl PositionRange {
    #[requires(start <= end)]
    #[ensures(ret.start == start && ret.end == end)]
    pub fn new(start: Position, end: Position) -> Self {
        new!(PositionRange { start, end })
    }
}

/// Equivalent offsets at a Unicode scalar boundary in one document.
#[invariant(byte >= char, "a UTF-8 byte offset cannot precede its scalar offset")]
#[invariant(utf16 >= char, "a UTF-16 offset cannot precede its scalar offset")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextOffsets {
    pub byte: usize,
    pub char: usize,
    pub utf16: usize,
}

impl TextOffsets {
    #[requires(byte >= char)]
    #[requires(utf16 >= char)]
    #[ensures(ret.byte == byte && ret.char == char && ret.utf16 == utf16)]
    pub fn new(byte: usize, char: usize, utf16: usize) -> Self {
        new!(TextOffsets { byte, char, utf16 })
    }
}

/// Immutable cross-encoding index for one editor document.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineIndex {
    source: IndexedSource<'static>,
}

impl LineIndex {
    /// Share the text and build coordinate tables on the first query.
    #[requires(true)]
    #[ensures(ret.byte_len() == old(text.len()))]
    pub fn new(text: Arc<str>) -> Self {
        Self {
            source: IndexedSource::owned(text),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn indexed_source(&self) -> &IndexedSource<'static> {
        &self.source
    }

    #[requires(true)]
    #[ensures(std::ptr::eq(ret.as_ref(), self.text()))]
    pub(crate) fn shared_text(&self) -> Arc<str> {
        self.source
            .shared_text()
            .expect("an editor index owns its text")
    }

    #[requires(true)]
    #[ensures(ret.len() == self.byte_len())]
    pub fn text(&self) -> &str {
        self.source.text()
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn byte_len(&self) -> usize {
        self.source.text().len()
    }

    #[requires(true)]
    #[ensures(ret <= self.byte_len())]
    pub fn char_len(&self) -> usize {
        self.source.scalar_count()
    }

    #[requires(true)]
    #[ensures(ret <= self.byte_len())]
    pub fn utf16_len(&self) -> usize {
        self.source.utf16_count()
    }

    #[requires(true)]
    #[ensures(ret > 0)]
    pub fn line_count(&self) -> usize {
        self.source.line_count(LineConvention::Editor)
    }

    /// Resolve a byte offset. Clamp overflow and partial scalars backward.
    #[requires(true)]
    #[ensures(ret.byte <= byte_offset && ret.byte <= self.byte_len())]
    pub fn offsets_for_byte(&self, byte_offset: usize) -> TextOffsets {
        self.source.clamp_byte(ByteOffset(byte_offset)).into()
    }

    /// Resolve a scalar offset. Clamp overflow to the end of the document.
    #[requires(true)]
    #[ensures(ret.char == char_offset.min(self.char_len()))]
    pub fn offsets_for_char(&self, char_offset: usize) -> TextOffsets {
        self.source.clamp_scalar(ScalarOffset(char_offset)).into()
    }

    /// Resolve a UTF-16 offset. Clamp overflow and split surrogate pairs backward.
    #[requires(true)]
    #[ensures(ret.utf16 <= utf16_offset && ret.utf16 <= self.utf16_len())]
    pub fn offsets_for_utf16(&self, utf16_offset: usize) -> TextOffsets {
        self.source.clamp_utf16(Utf16Offset(utf16_offset)).into()
    }

    #[requires(true)]
    #[ensures(ret.line < self.line_count())]
    pub fn position_for_byte(&self, byte_offset: usize, encoding: PositionEncoding) -> Position {
        self.position_for_offsets(self.offsets_for_byte(byte_offset), encoding)
    }

    #[requires(true)]
    #[ensures(ret.line < self.line_count())]
    pub fn position_for_char(&self, char_offset: usize, encoding: PositionEncoding) -> Position {
        self.position_for_offsets(self.offsets_for_char(char_offset), encoding)
    }

    /// Resolve a position to all three offsets with the documented clamping rules.
    #[requires(true)]
    #[ensures(ret.byte <= self.byte_len() && ret.char <= self.char_len() && ret.utf16 <= self.utf16_len())]
    pub fn offsets_for_position(
        &self,
        position: Position,
        encoding: PositionEncoding,
    ) -> TextOffsets {
        let Some(line) = self.source.line(position.line, LineConvention::Editor) else {
            return self.offsets_for_byte(self.byte_len());
        };
        let start = line.start();
        let end = line.content_end();
        match encoding {
            PositionEncoding::Utf8 => {
                self.offsets_for_byte(start.byte.0.saturating_add(position.column).min(end.byte.0))
            }
            PositionEncoding::Utf16 => self.offsets_for_utf16(
                start
                    .utf16
                    .0
                    .saturating_add(position.column)
                    .min(end.utf16.0),
            ),
            PositionEncoding::Utf32 => self.offsets_for_char(
                start
                    .scalar
                    .0
                    .saturating_add(position.column)
                    .min(end.scalar.0),
            ),
        }
    }

    #[requires(true)]
    #[ensures(ret <= self.byte_len())]
    pub fn byte_offset_for_position(
        &self,
        position: Position,
        encoding: PositionEncoding,
    ) -> usize {
        self.offsets_for_position(position, encoding).byte
    }

    #[requires(true)]
    #[ensures(ret <= self.char_len())]
    pub fn char_offset_for_position(
        &self,
        position: Position,
        encoding: PositionEncoding,
    ) -> usize {
        self.offsets_for_position(position, encoding).char
    }

    /// Resolve a pipeline span without consulting its unpopulated line/column fields.
    /// UTF-8 positions use the span's byte offsets; UTF-16 and UTF-32 positions use
    /// its character offsets.
    #[requires(true)]
    #[ensures(ret.start <= ret.end)]
    pub fn positions_for_span(
        &self,
        span: &SourceSpan,
        encoding: PositionEncoding,
    ) -> PositionRange {
        let (start, end) = match encoding {
            PositionEncoding::Utf8 => (
                self.position_for_byte(span.byte_start, encoding),
                self.position_for_byte(span.byte_end, encoding),
            ),
            PositionEncoding::Utf16 | PositionEncoding::Utf32 => (
                self.position_for_char(span.char_start, encoding),
                self.position_for_char(span.char_end, encoding),
            ),
        };
        new!(PositionRange { start, end })
    }

    /// Convert an ordered position pair back to a span carrying byte and char offsets.
    #[requires(positions.start <= positions.end)]
    #[ensures(ret.byte_start <= ret.byte_end && ret.char_start <= ret.char_end)]
    pub fn span_for_positions(
        &self,
        positions: &PositionRange,
        encoding: PositionEncoding,
        source_id: Option<SourceId>,
    ) -> SourceSpan {
        let start = self.offsets_for_position(positions.start, encoding);
        let end = self.offsets_for_position(positions.end, encoding);
        SourceSpan::new(source_id, start.byte, end.byte, start.char, end.char)
            .expect("ordered clamped positions must produce ordered offsets")
    }

    #[requires(offsets.byte <= self.byte_len() && offsets.char <= self.char_len() && offsets.utf16 <= self.utf16_len())]
    #[ensures(ret.line < self.line_count())]
    fn position_for_offsets(&self, offsets: TextOffsets, encoding: PositionEncoding) -> Position {
        let line = self
            .source
            .line_at_clamped_byte(ByteOffset(offsets.byte), LineConvention::Editor);
        let start = line.start();
        let end = line.content_end();
        let column = match encoding {
            PositionEncoding::Utf8 => offsets.byte.min(end.byte.0) - start.byte.0,
            PositionEncoding::Utf16 => offsets.utf16.min(end.utf16.0) - start.utf16.0,
            PositionEncoding::Utf32 => offsets.char.min(end.scalar.0) - start.scalar.0,
        };
        Position::new(line.number(), column)
    }
}

impl From<SourceOffsets> for TextOffsets {
    #[requires(true)]
    #[ensures(ret.byte == offsets.byte.0 && ret.char == offsets.scalar.0 && ret.utf16 == offsets.utf16.0)]
    fn from(offsets: SourceOffsets) -> Self {
        Self::new(offsets.byte.0, offsets.scalar.0, offsets.utf16.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};

    #[requires(true)]
    #[ensures(ret.first() == Some(&(0, 0, 0)))]
    fn scalar_boundaries(source: &str) -> Vec<(usize, usize, usize)> {
        let mut boundaries = vec![(0, 0, 0)];
        let mut chars = 0;
        let mut utf16 = 0;
        for (byte, character) in source.char_indices() {
            chars += 1;
            utf16 += character.len_utf16();
            boundaries.push((byte + character.len_utf8(), chars, utf16));
        }
        boundaries
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_round_trip_properties(source: &str) {
        let index = LineIndex::new(Arc::from(source));
        for (byte, char, utf16) in scalar_boundaries(source) {
            let expected = TextOffsets::new(byte, char, utf16);
            assert_eq!(
                index.offsets_for_byte(byte),
                expected,
                "byte boundary in {source:?}"
            );
            assert_eq!(
                index.offsets_for_char(char),
                expected,
                "char boundary in {source:?}"
            );
            assert_eq!(
                index.offsets_for_utf16(utf16),
                expected,
                "UTF-16 boundary in {source:?}"
            );
            assert_eq!(index.offsets_for_byte(byte).char, char);
            assert_eq!(index.offsets_for_byte(byte).utf16, utf16);
            assert_eq!(index.offsets_for_char(char).byte, byte);
            assert_eq!(index.offsets_for_char(char).utf16, utf16);
            assert_eq!(index.offsets_for_utf16(utf16).byte, byte);
            assert_eq!(index.offsets_for_utf16(utf16).char, char);

            let crlf_interior = byte > 0
                && byte < source.len()
                && source.as_bytes()[byte - 1] == b'\r'
                && source.as_bytes()[byte] == b'\n';
            for encoding in [
                PositionEncoding::Utf8,
                PositionEncoding::Utf16,
                PositionEncoding::Utf32,
            ] {
                let position = index.position_for_byte(byte, encoding);
                assert_eq!(index.position_for_char(char, encoding), position);
                assert_eq!(
                    index.position_for_offsets(index.offsets_for_utf16(utf16), encoding),
                    position
                );
                let resolved = index.offsets_for_position(position, encoding);
                assert_eq!(index.position_for_byte(resolved.byte, encoding), position);
                if !crlf_interior {
                    assert_eq!(resolved, expected, "position round trip in {source:?}");
                }
            }
        }

        for (byte, character) in source.char_indices() {
            if character.len_utf8() > 1 {
                assert_eq!(index.offsets_for_byte(byte + 1).byte, byte);
            }
            if character.len_utf16() == 2 {
                let utf16 = source[..byte].encode_utf16().count();
                assert_eq!(index.offsets_for_utf16(utf16 + 1).byte, byte);
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_mixed_unicode_documents_round_trip_in_all_encodings() {
        let atoms = ["a", "«", "·", "𝙰", "🙂", "\n", "\r", "\r\n"];
        for seed in 0..96usize {
            let mut source = String::from("a«·𝙰🙂\r\n");
            let mut state = seed.wrapping_add(1);
            for _ in 0..24 {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                source.push_str(atoms[state % atoms.len()]);
            }
            source.push_str("\ra\n«·𝙰🙂");
            assert_round_trip_properties(&source);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn positions_clamp_to_line_and_document_ends() {
        let index = LineIndex::new(Arc::from("a\r\nb\rc\n"));
        assert_eq!(index.line_count(), 4);
        assert_eq!(
            index.offsets_for_position(Position::new(0, usize::MAX), PositionEncoding::Utf16),
            TextOffsets::new(1, 1, 1)
        );
        assert_eq!(
            index.offsets_for_position(Position::new(99, 7), PositionEncoding::Utf8),
            TextOffsets::new(7, 7, 7)
        );
        assert_eq!(
            index.position_for_byte(2, PositionEncoding::Utf16),
            Position::new(0, 1),
            "the CRLF interior maps to the preceding line end"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_encoded_columns_clamp_to_scalar_boundaries() {
        let index = LineIndex::new(Arc::from("«𝙰"));
        assert_eq!(
            index.offsets_for_position(Position::new(0, 1), PositionEncoding::Utf8),
            TextOffsets::new(0, 0, 0)
        );
        assert_eq!(
            index.offsets_for_position(Position::new(0, 2), PositionEncoding::Utf16),
            TextOffsets::new(2, 1, 1)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn source_spans_round_trip_without_line_column_metadata() {
        let index = LineIndex::new(Arc::from("a𝙰\r\n🙂"));
        let span = SourceSpan::new(None, 1, 5, 1, 2).expect("ordered test span");
        assert!(span.start.is_none() && span.end.is_none());
        for encoding in [
            PositionEncoding::Utf8,
            PositionEncoding::Utf16,
            PositionEncoding::Utf32,
        ] {
            let positions = index.positions_for_span(&span, encoding);
            assert_eq!(index.span_for_positions(&positions, encoding, None), span);
        }
    }
}
