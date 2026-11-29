//! Upper bound on the heap the graphics renderer uses for one snippet.
//!
//! The layout limit does not cover these allocations. Each term is a provable
//! upper bound on the bytes the renderer requests. `Vec` capacity is exact
//! because the renderer reserves the final length before it pushes, and every
//! `slice::sort_by_key` call charges its full auxiliary sort buffer.
//! A larger bound is allowed. A smaller bound is not.

use alloc::vec;
use alloc::vec::Vec;
use core::cmp::max;
use core::fmt::Write as _;
use core::mem::size_of;
use core::ops::Range;

use anstyle::Style;

use super::graphics::{
    ANONYMIZED_LINE_NUM, ElementStyle, LineAnnotation, char_width, normalized_line_stats,
    num_decimal_digits,
};
use super::preprocess::{PreprocessedElement, PreprocessedGroup};
use super::source_map::{
    AnnotatedLineInfo, LineInfo, Loc, MultilineAnnotation, for_each_multiline_place,
    for_each_source_line,
};
use super::{
    DEFAULT_ADDITION_STYLE, DEFAULT_CONTEXT_STYLE, DEFAULT_EMPHASIS_STYLE, DEFAULT_ERROR_STYLE,
    DEFAULT_HELP_STYLE, DEFAULT_INFO_STYLE, DEFAULT_LINE_NUM_STYLE, DEFAULT_NONE_STYLE,
    DEFAULT_NOTE_STYLE, DEFAULT_REMOVAL_STYLE, DEFAULT_WARNING_STYLE,
};
use crate::{Annotation, Element};

/// Text the server already escaped, plus the source and the spans.
///
/// `label_bytes` is the escaped byte length of each label. It is an upper bound
/// on the label's character count.
/// `title_normalized_bytes` is the owned string from normalizing the escaped
/// title. Zero means the renderer borrows the title.
/// `title_cell_bytes` is an upper bound on the title cells in the layout buffer.
/// `code_width` is the display width of the escaped diagnostic code as computed
/// by [`char_width`], used to bound `render_title`'s continuation padding.
#[derive(Clone, Copy, Debug)]
pub struct SnippetHeapInput<'a> {
    pub source: &'a str,
    pub line_start: usize,
    pub spans: &'a [Range<usize>],
    pub label_bytes: &'a [usize],
    pub title_normalized_bytes: usize,
    pub title_cell_bytes: usize,
    pub code_bytes: usize,
    pub code_width: usize,
    pub path_bytes: usize,
    pub note_bytes: &'a [usize],
    /// Newline bytes in each note. `note_bytes[i]` is that note's byte length.
    pub note_newlines: &'a [usize],
    pub color: bool,
}

/// One term is one allocation, or one group of allocations of the same kind.
///
/// `output_text_bytes` is an upper bound on the rendered text written to the
/// caller's output sink. The caller reserves the output buffer growth separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnippetHeapBound {
    pub source_map_bytes: usize,
    pub annotated_line_bytes: usize,
    pub placement_scratch_bytes: usize,
    pub line_annotation_bytes: usize,
    pub draw_clone_bytes: usize,
    pub draw_scratch_bytes: usize,
    pub multiline_scratch_bytes: usize,
    pub marker_clone_bytes: usize,
    pub annotation_vec_bytes: usize,
    pub normalized_line_bytes: usize,
    pub code_window_bytes: usize,
    pub title_bytes: usize,
    pub origin_bytes: usize,
    pub padding_bytes: usize,
    pub line_number_bytes: usize,
    pub styled_buffer_bytes: usize,
    pub label_draw_bytes: usize,
    pub output_text_bytes: usize,
    pub preprocess_bytes: usize,
    pub group_bytes: usize,
    pub line_meta_scratch_bytes: usize,
}

impl SnippetHeapBound {
    /// Heap that is live while the snippet is drawn, plus the preflight scratch.
    pub fn renderer_heap(&self) -> Option<usize> {
        let mut total = 0usize;
        for term in [
            self.source_map_bytes,
            self.annotated_line_bytes,
            self.placement_scratch_bytes,
            self.line_annotation_bytes,
            self.draw_clone_bytes,
            self.draw_scratch_bytes,
            self.multiline_scratch_bytes,
            self.marker_clone_bytes,
            self.annotation_vec_bytes,
            self.normalized_line_bytes,
            self.code_window_bytes,
            self.title_bytes,
            self.origin_bytes,
            self.padding_bytes,
            self.line_number_bytes,
            self.styled_buffer_bytes,
            self.label_draw_bytes,
            self.preprocess_bytes,
            self.group_bytes,
            self.line_meta_scratch_bytes,
        ] {
            total = total.checked_add(term)?;
        }
        Some(total)
    }

    /// `renderer_heap` plus two copies of the output text.
    pub fn total_with_writer(&self) -> Option<usize> {
        self.renderer_heap()?
            .checked_add(self.output_text_bytes.checked_mul(2)?)
    }
}

#[derive(Clone, Copy)]
struct LineMeta {
    start: usize,
    body: usize,
    ending: usize,
}

/// Bound the graphics renderer for one snippet.
///
/// Returns `None` when the preflight line scratch alone would pass `remaining`,
/// when a span is outside the source or off a UTF-8 character boundary, or when
/// a size overflows.
/// The line scratch vectors are dropped before the function returns.
pub fn diagnostic_snippet_heap(
    input: &SnippetHeapInput<'_>,
    remaining: usize,
) -> Option<SnippetHeapBound> {
    if input.label_bytes.len() != input.spans.len()
        || input.note_bytes.len() != input.note_newlines.len()
    {
        return None;
    }
    let mut line_count = 0usize;
    for_each_source_line(input.source, |_| line_count = line_count.saturating_add(1));
    if line_count == 0 {
        return None;
    }
    // The preflight builds these five vectors before it returns the bound.
    // Refuse without allocating them when they alone pass the remaining room.
    // `counts`, `sum_label_chars_on_line`, and `max_span_end_on_line` are `usize` vectors.
    // `context` is one `bool` per line. `lines` is one `LineMeta` per line.
    let count_bytes = line_count.checked_mul(size_of::<usize>())?;
    let scratch = line_count
        .checked_mul(size_of::<LineMeta>())?
        .checked_add(count_bytes.checked_mul(3)?)?
        .checked_add(line_count.checked_mul(size_of::<bool>())?)?;
    if scratch > remaining {
        return None;
    }

    let mut lines = Vec::with_capacity(line_count);
    for_each_source_line(input.source, |line| {
        lines.push(LineMeta {
            start: line.start,
            body: line.body.len(),
            ending: line.ending,
        });
    });
    let mut counts = vec![0usize; line_count];
    let mut single_count = 0usize;
    let mut multi_count = 0usize;
    let mut sum_label_chars_on_line = vec![0usize; line_count];
    let mut max_span_end_on_line = vec![0usize; line_count];
    let mut place_overflow = false;

    for (span, label_len) in input.spans.iter().zip(input.label_bytes.iter().copied()) {
        if span.end < span.start || span.end > input.source.len().saturating_add(1) {
            return None;
        }
        let (lo, hi, lo_display, hi_display) = span_displays(input.source, &lines, span)?;
        if lo == hi {
            single_count = single_count.checked_add(1)?;
            counts[lo] = counts[lo].checked_add(1)?;
        } else {
            multi_count = multi_count.checked_add(1)?;
            let start_line = input.line_start.checked_add(lo)?;
            let end_line = input.line_start.checked_add(hi)?;
            for_each_multiline_place(
                start_line,
                end_line,
                false,
                |line| {
                    let index = line.checked_sub(input.line_start)?;
                    let meta = lines.get(index)?;
                    Some(&input.source[meta.start..meta.start + meta.body])
                },
                |line, _place| {
                    let Some(index) = line.checked_sub(input.line_start) else {
                        place_overflow = true;
                        return;
                    };
                    let Some(slot) = counts.get_mut(index) else {
                        place_overflow = true;
                        return;
                    };
                    match slot.checked_add(1) {
                        Some(next) => *slot = next,
                        None => place_overflow = true,
                    }
                },
            );
        }
        sum_label_chars_on_line[hi] = sum_label_chars_on_line[hi].checked_add(label_len)?;
        max_span_end_on_line[hi] = max(max_span_end_on_line[hi], hi_display);
        if lo != hi {
            max_span_end_on_line[lo] = max(max_span_end_on_line[lo], lo_display.checked_add(1)?);
        }
    }
    if place_overflow {
        return None;
    }

    let mut context = vec![false; line_count];
    let mut previous: Option<usize> = None;
    for index in 0..line_count {
        if counts[index] > 0 {
            if let Some(prev) = previous
                && index == prev + 2
            {
                context[prev + 1] = true;
            }
            previous = Some(index);
        }
    }

    let line_end_number = input
        .line_start
        .saturating_add(line_count.saturating_sub(1));
    let digits = num_decimal_digits(Some(line_end_number)).max(1);
    let col_digits = num_decimal_digits(Some(input.source.len().saturating_add(1))).max(1);
    let code_offset = digits.checked_add(4)?.checked_add(multi_count)?;

    let mut normalized_line_bytes = 0usize;
    let mut code_window_bytes = 0usize;
    let mut buffer_cells = 0usize;
    let mut label_cells = 0usize;
    let mut text_utf8_bytes = 0usize;
    let mut decor_cells = 0usize;
    let mut buffer_rows = 0usize;
    let mut max_on_line = 0usize;
    let mut kept_lines = 0usize;

    for (index, meta) in lines.iter().enumerate() {
        let annotations_here = counts[index];
        let drawn = annotations_here > 0 || context[index];
        if !drawn {
            continue;
        }
        let body = &input.source[meta.start..meta.start + meta.body];
        let (owned_opt, normalized_chars) = normalized_line_stats(body);
        let owned = owned_opt.unwrap_or(0);
        let expanded = owned_opt.unwrap_or(body.len());

        // `source_string` (owned if normalized) and `code` (a substring of `source_string`,
        // therefore at most `expanded` bytes) are live together inside `draw_line`.
        // We never shrink this by an approximate `Margin`, because `Margin::compute` is
        // non-monotonic in its inputs and zero-width characters can exceed display width.
        if owned.checked_add(expanded)? > normalized_line_bytes.checked_add(code_window_bytes)? {
            normalized_line_bytes = owned;
            code_window_bytes = expanded;
        }

        // Code row (1 row): `code_offset` + at most 4 columns for left ellipsis replacement
        // (`width_taken`) + `normalized_chars` + at most 3 columns for right ellipsis.
        let code_row_decor = code_offset.checked_add(7)?;
        let code_row_cells = code_row_decor.checked_add(normalized_chars)?;
        decor_cells = decor_cells.checked_add(code_row_decor)?;
        text_utf8_bytes = text_utf8_bytes.checked_add(expanded)?;
        buffer_cells = buffer_cells.checked_add(code_row_cells)?;
        buffer_rows = buffer_rows.checked_add(1)?;

        if annotations_here > 0 {
            kept_lines = kept_lines.checked_add(1)?;
            max_on_line = max(max_on_line, annotations_here);
            // `render_source_line` adds at most `annotations_here + 2` rows below the code row:
            // `p` increments once on `p == 0` overlap and at most once per non-final annotation
            // (`p <= annotations_here`), `line_len <= p + 1`, and rows run up to
            // `line_offset + line_len + 1 <= line_offset + annotations_here + 2`.
            let ann_rows = annotations_here.checked_add(2)?;
            // Every underline, vertical bar, and horizontal bar lands strictly before
            // `code_offset + max_span_end_on_line[index] + 2` (since `left >= 0`).
            let ann_row_base = code_offset
                .checked_add(max_span_end_on_line[index])?
                .checked_add(2)?;
            let ann_decor = ann_rows.checked_mul(ann_row_base)?;
            decor_cells = decor_cells.checked_add(ann_decor)?;
            buffer_cells = buffer_cells.checked_add(ann_decor)?;
            // Each label on this line is placed on at most one row starting at or before
            // `ann_row_base`, so the sum of label lengths bounds the extra cells across all rows
            // and their UTF-8 byte lengths bound the bytes written to the output sink.
            label_cells = label_cells.checked_add(sum_label_chars_on_line[index])?;
            text_utf8_bytes = text_utf8_bytes.checked_add(sum_label_chars_on_line[index])?;
            buffer_rows = buffer_rows.checked_add(ann_rows)?;
        }
    }

    // At most `kept_lines - 1` elided separator rows (`...` / `┆`) between annotated lines.
    let separator_rows = kept_lines.saturating_sub(1);
    let separator_decor = separator_rows.checked_mul(code_offset)?;
    buffer_rows = buffer_rows.checked_add(separator_rows)?;
    decor_cells = decor_cells.checked_add(separator_decor)?;
    buffer_cells = buffer_cells.checked_add(separator_decor)?;

    let origin_bytes = input
        .path_bytes
        .checked_add(digits)?
        .checked_add(col_digits)?
        .checked_add(2)?;
    let padding_bytes = max(digits.checked_add(9)?, input.code_width.checked_add(11)?);
    let line_number_bytes = digits.max(ANONYMIZED_LINE_NUM.len());

    let title_owned = input.title_normalized_bytes;
    let title_chars = input.title_cell_bytes;
    let mut note_text_bytes = 0usize;
    let mut note_decor_cells = 0usize;
    let mut note_rows = 0usize;
    // Each note row has `max_line_num_len + 3 + str_width("note") + 2 = digits + 9` prefix cells.
    let note_padding = digits.checked_add(9)?;
    for (&bytes, &newlines) in input.note_bytes.iter().zip(input.note_newlines.iter()) {
        let lines_in_note = newlines.checked_add(1)?;
        note_text_bytes = note_text_bytes.checked_add(bytes)?;
        note_decor_cells =
            note_decor_cells.checked_add(lines_in_note.checked_mul(note_padding)?)?;
        note_rows = note_rows.checked_add(lines_in_note)?;
    }
    // Primary title (`11 + code_bytes + title_chars`), origin row (`digits + 4 + origin_bytes`),
    // origin spacer (`digits + 2`), and optional note spacer (`digits + 2`).
    let header_decor = digits
        .checked_mul(4)?
        .checked_add(19)?
        .checked_add(note_decor_cells)?;
    let header_text = title_chars
        .checked_add(input.code_bytes)?
        .checked_add(origin_bytes)?
        .checked_add(note_text_bytes)?;
    let header_cells = header_decor.checked_add(header_text)?;
    let header_rows = 4usize.checked_add(note_rows)?;
    decor_cells = decor_cells.checked_add(header_decor)?;
    text_utf8_bytes = text_utf8_bytes.checked_add(header_text)?;
    buffer_cells = buffer_cells.checked_add(header_cells)?;
    buffer_rows = buffer_rows.checked_add(header_rows)?;

    let cell_bytes = size_of::<super::styled_buffer::StyledChar>();
    let row_header = size_of::<Vec<super::styled_buffer::StyledChar>>();
    let styled_buffer_bytes = buffer_cells
        .checked_mul(cell_bytes)?
        .checked_add(buffer_rows.checked_mul(row_header)?)?;
    let label_draw_bytes = label_cells.checked_mul(cell_bytes)?;

    let style_bytes = if input.color { max_style_bytes() } else { 0 };
    // Every caller string contributes at most its UTF-8 byte length; every renderer-emitted
    // decor/padding character in `DecorStyle` is a BMP character (at most 3 UTF-8 bytes).
    let total_cells = buffer_cells.checked_add(label_cells)?;
    let output_text_bytes = text_utf8_bytes
        .checked_add(decor_cells.checked_mul(3)?)?
        .checked_add(total_cells.checked_mul(style_bytes)?)?
        .checked_add(buffer_rows)?
        .checked_add(1)?;

    let annotation_count = input.spans.len();
    let annotation_vec_bytes = annotation_count.checked_mul(size_of::<Annotation<'_>>())?;
    let element_count = 1usize.checked_add(input.note_bytes.len())?;
    let preprocess_bytes = size_of::<PreprocessedGroup<'_>>()
        .checked_add(element_count.checked_mul(size_of::<PreprocessedElement<'_>>())?)?;
    let group_bytes = element_count.checked_mul(size_of::<Element<'_>>())?;

    let line_annotation_bytes = counts.iter().try_fold(0usize, |total, count| {
        total.checked_add(count.checked_mul(size_of::<LineAnnotation<'_>>())?)
    })?;
    // `render_source_line` short-start scratch is dropped before the full draw runs.
    // The full draw holds `annotations` (`draw_clone_bytes`) plus its merge-sort scratch,
    // `overlap`, `annotations_position` plus its merge-sort scratch, `depths`, and `to_add`
    // (which uses `sort_unstable_by_key` and allocates no sort scratch).
    // `multilines` in the caller stays live across every line draw.
    let draw_clone_bytes = max_on_line.checked_mul(size_of::<LineAnnotation<'_>>())?;
    let position_bytes = size_of::<(usize, &LineAnnotation<'_>)>();
    let depth_bytes = size_of::<(usize, ElementStyle)>();
    let short_start_per_ann =
        depth_bytes.checked_add(size_of::<(usize, usize, char, ElementStyle)>())?;
    let full_draw_per_ann = size_of::<LineAnnotation<'_>>()
        .checked_add(size_of::<bool>())?
        .checked_add(position_bytes.checked_mul(2)?)?
        .checked_add(depth_bytes.checked_mul(2)?)?;
    let draw_scratch_bytes = max_on_line
        .checked_mul(max(short_start_per_ann, full_draw_per_ann))?
        .checked_add(multi_count.checked_mul(depth_bytes)?)?;
    // `annotated_lines` holds `multiline_annotations` plus its merge-sort scratch,
    // `original_kinds`, `primary_spans`, and `singles`.
    let multiline_scratch_bytes = multi_count
        .checked_mul(
            size_of::<MultilineAnnotation<'_>>()
                .checked_mul(2)?
                .checked_add(size_of::<crate::AnnotationKind>())?
                .checked_add(size_of::<(Loc, Loc)>())?,
        )?
        .checked_add(single_count.checked_mul(size_of::<(usize, LineAnnotation<'_>)>())?)?;

    Some(SnippetHeapBound {
        source_map_bytes: line_count.checked_mul(size_of::<LineInfo<'_>>())?,
        annotated_line_bytes: line_count.checked_mul(size_of::<AnnotatedLineInfo<'_>>())?,
        placement_scratch_bytes: count_bytes,
        line_annotation_bytes,
        draw_clone_bytes,
        draw_scratch_bytes,
        multiline_scratch_bytes,
        marker_clone_bytes: annotation_vec_bytes,
        annotation_vec_bytes,
        normalized_line_bytes,
        code_window_bytes,
        title_bytes: title_owned,
        origin_bytes,
        padding_bytes,
        line_number_bytes,
        styled_buffer_bytes,
        label_draw_bytes,
        output_text_bytes,
        preprocess_bytes,
        group_bytes,
        line_meta_scratch_bytes: scratch,
    })
}

fn span_displays(
    source: &str,
    lines: &[LineMeta],
    span: &Range<usize>,
) -> Option<(usize, usize, usize, usize)> {
    let lo = line_for_byte(lines, span.start)?;
    let hi = line_for_byte(lines, span.end)?;
    let lo_display = display_at(source, &lines[lo], span.start)?;
    let mut hi_display = display_at(source, &lines[hi], span.end)?;
    let hi_end = lines[hi].start + lines[hi].body + lines[hi].ending;
    let hi_body_end = hi_end - lines[hi].ending;
    if lo != hi && span.end > hi_body_end {
        hi_display = hi_display.checked_add(1)?;
    }
    if lo == hi && lo_display == hi_display {
        hi_display = hi_display.checked_add(1)?;
    }
    Some((lo, hi, lo_display, hi_display))
}

fn line_for_byte(lines: &[LineMeta], byte: usize) -> Option<usize> {
    if lines.is_empty() {
        return None;
    }
    let idx = lines.partition_point(|line| line.start + line.body + line.ending <= byte);
    Some(idx.min(lines.len() - 1))
}

fn display_at(source: &str, line: &LineMeta, byte: usize) -> Option<usize> {
    let offset = byte.saturating_sub(line.start).min(line.body);
    let end = line.start.checked_add(offset)?;
    if !source.is_char_boundary(line.start) || !source.is_char_boundary(end) {
        return None;
    }
    Some(line_display(&source[line.start..end]))
}

fn line_display(body: &str) -> usize {
    body.chars().map(char_width).sum()
}

fn max_style_bytes() -> usize {
    [
        DEFAULT_ERROR_STYLE,
        DEFAULT_WARNING_STYLE,
        DEFAULT_INFO_STYLE,
        DEFAULT_NOTE_STYLE,
        DEFAULT_HELP_STYLE,
        DEFAULT_LINE_NUM_STYLE,
        DEFAULT_EMPHASIS_STYLE,
        DEFAULT_NONE_STYLE,
        DEFAULT_CONTEXT_STYLE,
        DEFAULT_ADDITION_STYLE,
        DEFAULT_REMOVAL_STYLE,
    ]
    .into_iter()
    .map(style_pair_len)
    .max()
    .unwrap_or(0)
}

fn style_pair_len(style: Style) -> usize {
    struct Count(usize);
    impl core::fmt::Write for Count {
        fn write_str(&mut self, text: &str) -> core::fmt::Result {
            self.0 = self.0.saturating_add(text.len());
            Ok(())
        }
    }
    let mut body = Count(0);
    let _ = write!(&mut body, "{style}");
    let mut reset = Count(0);
    let _ = write!(&mut reset, "{style:#}");
    body.0.saturating_add(reset.0)
}

#[cfg(test)]
mod tests {
    use super::{SnippetHeapInput, diagnostic_snippet_heap};
    use alloc::string::String;

    #[test]
    fn a_tab_line_charges_the_expanded_line() {
        let source = "\t".repeat(100);
        let input = SnippetHeapInput {
            source: &source,
            line_start: 1,
            spans: &[0..1],
            label_bytes: &[4],
            title_normalized_bytes: 0,
            title_cell_bytes: 1,
            code_bytes: 1,
            code_width: 1,
            path_bytes: 5,
            note_bytes: &[],
            note_newlines: &[],
            color: false,
        };
        let bound = diagnostic_snippet_heap(&input, usize::MAX).expect("bound");
        assert!(
            bound.normalized_line_bytes >= 400,
            "{}",
            bound.normalized_line_bytes
        );
        let total = bound.total_with_writer().expect("total");
        assert!(total >= bound.normalized_line_bytes);
    }

    #[test]
    fn zero_width_combining_marks_charge_styled_buffer_cells() {
        let mut source = String::from("a");
        for _ in 0..1_000 {
            source.push('\u{0301}');
        }
        let input = SnippetHeapInput {
            source: &source,
            line_start: 1,
            spans: &[0..1],
            label_bytes: &[1],
            title_normalized_bytes: 0,
            title_cell_bytes: 1,
            code_bytes: 1,
            code_width: 1,
            path_bytes: 5,
            note_bytes: &[],
            note_newlines: &[],
            color: false,
        };
        let bound = diagnostic_snippet_heap(&input, usize::MAX).expect("bound");
        // 1_001 chars * 8 bytes per StyledChar = 8_008 bytes on the code row alone.
        assert!(
            bound.styled_buffer_bytes
                >= 1_001 * size_of::<super::super::styled_buffer::StyledChar>(),
            "{bound:?}"
        );
    }

    #[test]
    fn tabbed_code_charges_expanded_padding_width() {
        let input = SnippetHeapInput {
            source: "a",
            line_start: 1,
            spans: &[0..1],
            label_bytes: &[1],
            title_normalized_bytes: 0,
            title_cell_bytes: 1,
            code_bytes: 100,
            code_width: 400,
            path_bytes: 5,
            note_bytes: &[],
            note_newlines: &[],
            color: false,
        };
        let bound = diagnostic_snippet_heap(&input, usize::MAX).expect("bound");
        assert!(bound.padding_bytes >= 411, "{bound:?}");
    }

    #[test]
    fn every_decor_glyph_fits_within_three_utf8_bytes() {
        use super::super::DecorStyle;
        for style in [DecorStyle::Ascii, DecorStyle::Unicode] {
            for glyph in [
                style.col_separator(),
                style.diff(),
                '╭',
                '╰',
                '╴',
                '┆',
                '┇',
                '┃',
                '│',
            ] {
                assert!(glyph.len_utf8() <= 3, "{glyph:?}");
            }
            for primary in [true, false] {
                let u = style.underline(primary);
                for glyph in [
                    u.underline,
                    u.label_start,
                    u.vertical_text_line,
                    u.multiline_vertical,
                    u.multiline_horizontal,
                    u.multiline_whole_line,
                    u.multiline_start_down,
                    u.bottom_right,
                    u.top_left,
                    u.top_right_flat,
                    u.bottom_left,
                    u.multiline_end_up,
                    u.multiline_end_same_line,
                    u.multiline_bottom_right_with_text,
                ] {
                    assert!(glyph.len_utf8() <= 3, "{glyph:?}");
                }
            }
        }
    }
}
