use std::borrow::Cow;

#[allow(unused_imports)]
use bityzba::{contract_trait, data, ensures, invariant, new, requires};

use super::*;

#[contract_trait]
pub(crate) trait CllBlockVisitor {
    #[requires(true)]
    #[ensures(true)]
    fn visit_blocks(&mut self, blocks: &[CllBlock]) {
        walk_blocks(self, blocks);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_block(&mut self, block: &CllBlock) {
        walk_block(self, block);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_inline_run(&mut self, inlines: &[CllInline]) {
        walk_inline_run(self, inlines);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_inline(&mut self, inline: &CllInline) {
        walk_inline(self, inline);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_blocks_mut(&mut self, blocks: &mut [CllBlock]) {
        walk_blocks_mut(self, blocks);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_block_mut(&mut self, block: &mut CllBlock) {
        walk_block_mut(self, block);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_lojbanization_mut(
        &mut self,
        body: &mut Vec<CllInline>,
        _kind: CllLojbanizationLineKind,
    ) {
        self.visit_inline_run_mut(body);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_lujvo_part_mut(&mut self, body: &mut Vec<CllInline>, _kind: CllLujvoPartKind) {
        self.visit_inline_run_mut(body);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_word_cell_mut(
        &mut self,
        inlines: &mut Vec<CllInline>,
        _terms: &[String],
        _adjacent: bool,
    ) {
        self.visit_inline_run_mut(inlines);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_inline_run_mut(&mut self, inlines: &mut Vec<CllInline>) {
        walk_inline_run_mut(self, inlines);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_inline_mut(&mut self, inline: &mut CllInline) {
        walk_inline_mut(self, inline);
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn walk_blocks<V: CllBlockVisitor + ?Sized>(visitor: &mut V, blocks: &[CllBlock]) {
    for block in blocks {
        visitor.visit_block(block);
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn walk_block<V: CllBlockVisitor + ?Sized>(visitor: &mut V, block: &CllBlock) {
    match block {
        CllBlock::Paragraph { inlines, .. } => visitor.visit_inline_run(inlines),
        CllBlock::List { items, .. } => {
            for item in items {
                visitor.visit_blocks(item);
            }
        }
        CllBlock::Example { .. } => {}
        CllBlock::Table {
            caption,
            header_rows,
            body_rows,
            ..
        } => {
            if let Some(caption) = caption {
                visitor.visit_inline_run(caption);
            }
            for row in header_rows.iter().chain(body_rows.iter()) {
                for cell in row {
                    visitor.visit_blocks(&cell.blocks);
                }
            }
        }
        CllBlock::SimpleListTable { rows, .. } => {
            for cell in rows.iter().flatten().flatten() {
                visitor.visit_inline_run(cell);
            }
        }
        CllBlock::VariableList { entries, .. } => {
            for entry in entries {
                visitor.visit_inline_run(&entry.term);
                visitor.visit_blocks(&entry.blocks);
            }
        }
        CllBlock::Media { title, .. } => {
            if let Some(title) = title {
                visitor.visit_inline_run(title);
            }
        }
        CllBlock::Rule { body, .. } => visitor.visit_blocks(body),
        CllBlock::Code { .. } => {}
        CllBlock::Heading { inlines, .. } => visitor.visit_inline_run(inlines),
        CllBlock::BlockQuote { blocks, .. } => visitor.visit_blocks(blocks),
        CllBlock::Definition { body, .. } | CllBlock::GrammarTemplate { body, .. } => {
            visitor.visit_inline_run(body);
        }
        CllBlock::InterlinearGloss { lines, .. } => {
            for line in lines {
                match line {
                    CllInterlinearLine::Row { row } => {
                        for cell in &row.cells {
                            visitor.visit_inline_run(cell);
                        }
                    }
                    CllInterlinearLine::Note { note } => visitor.visit_inline_run(&note.inlines),
                }
            }
        }
        CllBlock::CmavoList {
            titles,
            headers,
            rows,
            ..
        } => {
            for line in titles.iter().chain(headers.iter()) {
                visitor.visit_inline_run(line);
            }
            for cell in rows.iter().flatten() {
                visitor.visit_inline_run(cell.inlines());
            }
        }
        CllBlock::Lojbanization { lines, .. } => {
            for line in lines {
                visitor.visit_inline_run(&line.body);
                if let Some(comment) = &line.comment {
                    visitor.visit_inline_run(&comment.inlines);
                }
            }
        }
        CllBlock::LujvoMaking { parts, .. } => {
            for part in parts {
                visitor.visit_inline_run(&part.body);
                if let Some(comment) = &part.comment {
                    visitor.visit_inline_run(&comment.inlines);
                }
            }
        }
        CllBlock::Ebnf { .. } | CllBlock::DisplayMath { .. } => {}
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn walk_inline_run<V: CllBlockVisitor + ?Sized>(visitor: &mut V, inlines: &[CllInline]) {
    for inline in inlines {
        visitor.visit_inline(inline);
    }
}

/// One item of an inline run that a renderer writes in one orthography.
#[invariant(::Text(_) => true)]
#[invariant(::Inline { inline, .. } => !matches!(inline, CllInline::Text(_)), "text goes in a text item")]
pub(crate) enum ShownRunItem<'a> {
    /// Text in the reader's orthography. The text on both sides of a span
    /// that the run looks through is one item.
    Text(Cow<'a, str>),
    /// Any inline that is not text, with the text context of its place in
    /// the run.
    Inline {
        inline: &'a CllInline,
        context: CllTextContext,
    },
}

/// Visits `inlines` as one run, looking through each span that `see_through`
/// accepts, and joining the text on both sides of such a span into one text
/// item. `see_through` gets the span's kind and language.
///
/// Each text piece is written in its own context before the pieces join. A
/// span that the run looks through can still change the language of its
/// text, such as a cited Lojban form inside English prose, and the web reader
/// writes each text node in its own context. In the Latin orthography every
/// piece is its written text, so the joined text is the text of the book.
#[requires(true)]
#[ensures(true)]
pub(crate) fn visit_shown_inline_run_through_spans<'a>(
    inlines: &'a [CllInline],
    context: CllTextContext,
    see_through: &impl Fn(&CllLanguageSpanKind, Option<&CllLanguage>) -> bool,
    mut visit: impl FnMut(ShownRunItem<'a>),
) {
    let is_seen_through = |inline: &CllInline| matches!(inline, CllInline::LanguageSpan { kind, language, .. } if see_through(kind, language.as_ref()));
    if !inlines.iter().any(is_seen_through) {
        for inline in inlines {
            match inline {
                CllInline::Text(text) => visit(new!(ShownRunItem::Text(context.display(text)))),
                _ => visit(new!(ShownRunItem::Inline { inline, context })),
            }
        }
        return;
    }

    let mut text = String::new();
    walk_shown_through_spans(inlines, context, see_through, &mut |inline, context| {
        if let CllInline::Text(piece) = inline {
            text.push_str(&context.display(piece));
        } else {
            if !text.is_empty() {
                visit(new!(ShownRunItem::Text(Cow::Owned(std::mem::take(
                    &mut text
                )))));
            }
            visit(new!(ShownRunItem::Inline { inline, context }));
        }
    });
    if !text.is_empty() {
        visit(new!(ShownRunItem::Text(Cow::Owned(text))));
    }
}

#[requires(true)]
#[ensures(true)]
fn walk_shown_through_spans<'a>(
    inlines: &'a [CllInline],
    context: CllTextContext,
    see_through: &impl Fn(&CllLanguageSpanKind, Option<&CllLanguage>) -> bool,
    visit: &mut impl FnMut(&'a CllInline, CllTextContext),
) {
    for inline in inlines {
        match inline {
            CllInline::LanguageSpan {
                kind,
                language,
                inlines,
            } if see_through(kind, language.as_ref()) => {
                walk_shown_through_spans(
                    inlines,
                    context.in_span(kind, language.as_ref()),
                    see_through,
                    visit,
                );
            }
            _ => visit(inline, context),
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn walk_through_phrase_spans<'a>(
    inlines: &'a [CllInline],
    visit: &mut impl FnMut(&'a CllInline),
) {
    walk_through_spans(inlines, &|kind, _| kind.is_ordinary_role_span(), visit);
}

#[requires(true)]
#[ensures(true)]
fn walk_through_spans<'a>(
    inlines: &'a [CllInline],
    see_through: &impl Fn(&CllLanguageSpanKind, Option<&CllLanguage>) -> bool,
    visit: &mut impl FnMut(&'a CllInline),
) {
    for inline in inlines {
        match inline {
            CllInline::LanguageSpan {
                kind,
                language,
                inlines,
            } if see_through(kind, language.as_ref()) => {
                walk_through_spans(inlines, see_through, visit);
            }
            _ => visit(inline),
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn walk_inline<V: CllBlockVisitor + ?Sized>(visitor: &mut V, inline: &CllInline) {
    match inline {
        CllInline::Emphasis { inlines, .. }
        | CllInline::Quote { inlines, .. }
        | CllInline::LanguageSpan { inlines, .. }
        | CllInline::CiteTitle { inlines }
        | CllInline::Subscript { inlines }
        | CllInline::Superscript { inlines }
        | CllInline::Link { inlines, .. }
        | CllInline::Elidable { inlines, .. } => visitor.visit_inline_run(inlines),
        CllInline::Text(_)
        | CllInline::Code(_)
        | CllInline::InlineMath { .. }
        | CllInline::Anchor { .. }
        | CllInline::Place { .. } => {}
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn walk_blocks_mut<V: CllBlockVisitor + ?Sized>(
    visitor: &mut V,
    blocks: &mut [CllBlock],
) {
    for block in blocks {
        visitor.visit_block_mut(block);
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn walk_block_mut<V: CllBlockVisitor + ?Sized>(visitor: &mut V, block: &mut CllBlock) {
    match block {
        CllBlock::Paragraph { inlines, .. } => visitor.visit_inline_run_mut(inlines),
        CllBlock::List { items, .. } => {
            for item in items {
                visitor.visit_blocks_mut(item);
            }
        }
        CllBlock::Example { .. } => {}
        CllBlock::Table {
            caption,
            header_rows,
            body_rows,
            ..
        } => {
            if let Some(caption) = caption {
                visitor.visit_inline_run_mut(caption);
            }
            for row in header_rows.iter_mut().chain(body_rows.iter_mut()) {
                *row = std::mem::take(row)
                    .into_iter()
                    .map(|cell| {
                        let data = cell.into_data();
                        let mut blocks = data.blocks;
                        visitor.visit_blocks_mut(&mut blocks);
                        CllTableCell::from_data(data!(CllTableCell { blocks, ..data }))
                    })
                    .collect();
            }
        }
        CllBlock::SimpleListTable { rows, .. } => {
            for cell in rows.iter_mut().flatten().flatten() {
                visitor.visit_inline_run_mut(cell);
            }
        }
        CllBlock::VariableList { entries, .. } => {
            *entries = std::mem::take(entries)
                .into_iter()
                .map(|entry| {
                    let data = entry.into_data();
                    let mut term = data.term;
                    let mut blocks = data.blocks;
                    visitor.visit_inline_run_mut(&mut term);
                    visitor.visit_blocks_mut(&mut blocks);
                    CllVariableEntry::from_data(data!(CllVariableEntry { term, blocks }))
                })
                .collect();
        }
        CllBlock::Media { title, .. } => {
            if let Some(title) = title {
                visitor.visit_inline_run_mut(title);
            }
        }
        CllBlock::Rule { body, .. } => visitor.visit_blocks_mut(body),
        CllBlock::Code { .. } => {}
        CllBlock::Heading { inlines, .. } => visitor.visit_inline_run_mut(inlines),
        CllBlock::BlockQuote { blocks, .. } => visitor.visit_blocks_mut(blocks),
        CllBlock::Definition { body, .. } | CllBlock::GrammarTemplate { body, .. } => {
            visitor.visit_inline_run_mut(body);
        }
        CllBlock::InterlinearGloss { lines, .. } => {
            *lines = std::mem::take(lines)
                .into_iter()
                .map(|line| match line {
                    CllInterlinearLine::Row { row } => {
                        let data = row.into_data();
                        let mut cells = data.cells;
                        for cell in &mut cells {
                            visitor.visit_inline_run_mut(cell);
                        }
                        CllInterlinearLine::Row {
                            row: CllInterlinearRow::from_data(data!(CllInterlinearRow {
                                cells,
                                ..data
                            })),
                        }
                    }
                    CllInterlinearLine::Note { note } => {
                        let data = note.into_data();
                        let mut inlines = data.inlines;
                        visitor.visit_inline_run_mut(&mut inlines);
                        CllInterlinearLine::Note {
                            note: CllInterlinearNote::from_data(data!(CllInterlinearNote {
                                inlines,
                                ..data
                            })),
                        }
                    }
                })
                .collect();
        }
        CllBlock::CmavoList {
            titles,
            headers,
            rows,
            ..
        } => {
            for title in titles.iter_mut().chain(headers.iter_mut()) {
                visitor.visit_inline_run_mut(title);
            }
            // Take each cell apart and build it again. A mutable slice of the
            // inlines would skip the adjacent-part rule.
            *rows = std::mem::take(rows)
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|cell| {
                            let mut data = cell.into_data();
                            match &mut data {
                                data!(CllCmavoListCell::Word {
                                    inlines,
                                    valsi_words
                                }) => visitor.visit_word_cell_mut(inlines, valsi_words, false),
                                data!(CllCmavoListCell::Adjacent {
                                    inlines,
                                    valsi_words
                                }) => visitor.visit_word_cell_mut(inlines, valsi_words, true),
                                data!(CllCmavoListCell::Other { inlines, .. }) => {
                                    visitor.visit_inline_run_mut(inlines);
                                }
                            }
                            CllCmavoListCell::from_data(data)
                        })
                        .collect()
                })
                .collect();
        }
        CllBlock::Lojbanization { lines, .. } => {
            *lines = std::mem::take(lines)
                .into_iter()
                .map(|line| {
                    let data = line.into_data();
                    let mut body = data.body;
                    visitor.visit_lojbanization_mut(&mut body, data.kind);
                    CllLojbanizationLine::from_data(data!(CllLojbanizationLine {
                        kind: data.kind,
                        body,
                        comment: data
                            .comment
                            .map(|comment| visit_line_comment_mut(visitor, comment)),
                    }))
                })
                .collect();
        }
        CllBlock::LujvoMaking { parts, .. } => {
            *parts = std::mem::take(parts)
                .into_iter()
                .map(|part| {
                    let data = part.into_data();
                    let mut body = data.body;
                    visitor.visit_lujvo_part_mut(&mut body, data.kind);
                    CllLujvoPart::from_data(data!(CllLujvoPart {
                        kind: data.kind,
                        body,
                        comment: data
                            .comment
                            .map(|comment| visit_line_comment_mut(visitor, comment)),
                    }))
                })
                .collect();
        }
        CllBlock::Ebnf { .. } | CllBlock::DisplayMath { .. } => {}
    }
}

/// Let the visitor change the inlines of a line comment, and keep its
/// language.
#[requires(true)]
#[ensures(ret.language == old(comment.language.clone()))]
fn visit_line_comment_mut<V: CllBlockVisitor + ?Sized>(
    visitor: &mut V,
    comment: CllLineComment,
) -> CllLineComment {
    let mut data = comment.into_data();
    visitor.visit_inline_run_mut(&mut data.inlines);
    CllLineComment::from_data(data)
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn walk_inline_run_mut<V: CllBlockVisitor + ?Sized>(
    visitor: &mut V,
    inlines: &mut [CllInline],
) {
    for inline in inlines {
        visitor.visit_inline_mut(inline);
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn walk_inline_mut<V: CllBlockVisitor + ?Sized>(
    visitor: &mut V,
    inline: &mut CllInline,
) {
    match inline {
        CllInline::Emphasis { inlines, .. }
        | CllInline::Quote { inlines, .. }
        | CllInline::LanguageSpan { inlines, .. }
        | CllInline::CiteTitle { inlines }
        | CllInline::Subscript { inlines }
        | CllInline::Superscript { inlines }
        | CllInline::Link { inlines, .. }
        | CllInline::Elidable { inlines, .. } => visitor.visit_inline_run_mut(inlines),
        CllInline::Text(_)
        | CllInline::Code(_)
        | CllInline::InlineMath { .. }
        | CllInline::Anchor { .. }
        | CllInline::Place { .. } => {}
    }
}
