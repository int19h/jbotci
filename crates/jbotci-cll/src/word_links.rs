//! Search and decorate each occurrence before discarding its source ranges.
use super::*;
use crate::reading::{Mode, Reading, Table, lookup};
use crate::search::{Literal, LiteralData, book_spelling};
use crate::visitor::{CllBlockVisitor, walk_block_mut, walk_inline_mut};

#[invariant(true)]
pub(super) struct WordLinks<'a> {
    table: &'a Table,
    words: Option<&'a mut CllWordTags>,
    example: bool,
}

impl<'a> WordLinks<'a> {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn new(table: &'a Table, words: Option<&'a mut CllWordTags>) -> Self {
        Self {
            table,
            words,
            example: false,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn example(table: &Table, blocks: &mut [CllBlock], words: &mut CllWordTags) {
        WordLinks {
            table,
            words: Some(words),
            example: true,
        }
        .visit_blocks_mut(blocks);
    }

    #[requires(true)]
    #[ensures(ret.len()==old(entries.len()))]
    pub(super) fn index_entries(&mut self, entries: Vec<CllIndexEntry>) -> Vec<CllIndexEntry> {
        entries
            .into_iter()
            .map(|entry| match entry.into_data() {
                data!(CllIndexEntry::Located { path, section_ids }) => {
                    new!(CllIndexEntry::Located {
                        path: self.index(path),
                        section_ids
                    })
                }
                data!(CllIndexEntry::See { path, target }) => new!(CllIndexEntry::See {
                    path: self.index(path),
                    target: self.index(target)
                }),
            })
            .collect()
    }
    #[requires(true)]
    #[ensures(ret.terms.len()==old(path.terms.len()))]
    fn index(&mut self, path: CllIndexPath) -> CllIndexPath {
        let terms = path
            .into_data()
            .terms
            .into_iter()
            .map(|term| {
                let mut data = term.into_data();
                self.visit_inline_run_mut(&mut data.inlines);
                CllIndexTerm::from_data(data)
            })
            .collect();
        new!(CllIndexPath { terms })
    }
}

#[contract_trait]
impl CllBlockVisitor for WordLinks<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn visit_lojbanization_mut(
        &mut self,
        body: &mut Vec<CllInline>,
        kind: CllLojbanizationLineKind,
    ) {
        if kind.is_lojban() {
            self.row(std::slice::from_mut(body));
        } else {
            self.visit_inline_run_mut(body);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_lujvo_part_mut(&mut self, body: &mut Vec<CllInline>, kind: CllLujvoPartKind) {
        match kind {
            CllLujvoPartKind::Jbo => self.row(std::slice::from_mut(body)),
            // The dictionary chose these targets as rafsi, outside word search.
            CllLujvoPartKind::Rafsi => {}
            _ => self.visit_inline_run_mut(body),
        }
    }

    #[requires(true)]
    #[ensures(inlines.len()>=old(inlines.len()))]
    fn visit_word_cell_mut(
        &mut self,
        inlines: &mut Vec<CllInline>,
        terms: &[String],
        adjacent: bool,
    ) {
        if adjacent {
            let source = terms.join(" ");
            let reading = lookup(self.table, &source, Mode::Fragment);
            if !self.example
                && let Some(words) = self.words.as_deref_mut()
            {
                for term in terms {
                    words.literal(book_spelling(term), |key| new!(Literal::Book(key)));
                }
                if let Some(r) = reading.as_deref() {
                    words.add(&source, r);
                }
            }
            return;
        }
        for term in terms {
            let visible = inlines.iter().any(|inline| match inline {
                CllInline::Link { inlines, .. }
                | CllInline::LanguageSpan {
                    kind: CllLanguageSpanKind::MarkedValsi,
                    inlines,
                    ..
                } => matches!(inlines.as_slice(),[CllInline::Text(text)] if text==term),
                _ => false,
            });
            if !visible {
                let reading = lookup(self.table, term, Mode::Fragment);
                self.citation(term, reading.as_deref());
            }
        }
        for inline in inlines.iter() {
            if let CllInline::LanguageSpan {
                kind: CllLanguageSpanKind::MarkedValsi,
                inlines,
                ..
            } = inline
            {
                let text = inline_plain_text(inlines);
                let reading = lookup(self.table, &text, Mode::Fragment);
                self.citation(&text, reading.as_deref());
            }
        }
        // Only a dictionary hit can split. The first and last parts keep
        // outer pause marks, just as the original single link did.
        for i in (0..inlines.len()).rev() {
            let CllInline::Link {
                kind: CllLinkKind::Dictionary,
                inlines: body,
                ..
            } = &inlines[i]
            else {
                continue;
            };
            let [CllInline::Text(text)] = body.as_slice() else {
                continue;
            };
            let reading = lookup(self.table, text, Mode::Fragment);
            self.citation(text, reading.as_deref());
            let Some(reading) = reading else {
                continue;
            };
            if reading.pieces.len() < 2 {
                continue;
            }
            let mut start = 0;
            let mut parts = Vec::new();
            for (index, piece) in reading.pieces.iter().enumerate() {
                let end = if index + 1 == reading.pieces.len() {
                    text.len()
                } else {
                    piece.end
                };
                parts.push(crate::cmavo_table::cmavo_valsi_part_inline(
                    &text[start..end],
                ));
                start = end;
            }
            inlines.splice(i..=i, parts);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_inline_run_mut(&mut self, inlines: &mut Vec<CllInline>) {
        let mut i = 0;
        while i < inlines.len() {
            let inline = &mut inlines[i];
            // Layout links inside one citation are destinations, not new sources.
            if let CllInline::LanguageSpan {
                kind: CllLanguageSpanKind::Phrase { role },
                language,
                inlines: body,
            } = inline
                && (*role == Some(CllPhraseRole::CitedForm)
                    || (role.is_none() && language.as_ref().is_some_and(CllLanguage::is_lojban)))
            {
                let text = inline_plain_text(body);
                let reading = lookup(self.table, &text, Mode::Fragment);
                self.citation(&text, reading.as_deref());
                if !self.example || reading.is_some() {
                    RowLinks {
                        reading: reading.as_deref(),
                        offset: 0,
                    }
                    .decorate(body);
                }
            } else if let CllInline::Link {
                kind: CllLinkKind::Dictionary,
                inlines: body,
                ..
            } = inline
            {
                if let [CllInline::Text(text)] = body.as_slice() {
                    let reading = lookup(self.table, text, Mode::Fragment);
                    self.citation(text, reading.as_deref());
                    if (!self.example || reading.is_some())
                        && let Some(parts) = parts(text, reading.as_deref(), 0)
                    {
                        *inline = parts;
                        i += 1;
                        continue;
                    }
                }
            } else if let CllInline::LanguageSpan {
                kind: CllLanguageSpanKind::MarkedValsi,
                inlines,
                ..
            } = inline
            {
                let text = inline_plain_text(inlines);
                let reading = lookup(self.table, &text, Mode::Fragment);
                self.citation(&text, reading.as_deref());
            } else if let CllInline::Link {
                kind: CllLinkKind::Rafsi,
                inlines,
                ..
            } = inline
            {
                if !self.example
                    && let Some(words) = self.words.as_deref_mut()
                {
                    words.literal(
                        book_spelling(&inline_plain_text(inlines))
                            .trim_matches('-')
                            .to_owned(),
                        |key| new!(Literal::Rafsi(key)),
                    );
                }
            } else if !matches!(inline, CllInline::Link { .. }) {
                walk_inline_mut(self, inline);
            }
            i += 1;
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_block_mut(&mut self, block: &mut CllBlock) {
        if !self.example
            && let Some(words) = self.words.as_deref_mut()
        {
            match block {
                CllBlock::Ebnf { entries, .. } => {
                    for entry in entries {
                        words.literal(entry.rule_name.clone(), |key| new!(Literal::Rule(key)));
                        for token in &entry.rhs {
                            let symbol = match token {
                                CllEbnfToken::Terminal { body, .. }
                                | CllEbnfToken::Nonterminal { body, .. } => body.as_str(),
                                CllEbnfToken::ElidableTerminator { body, .. } => {
                                    body.trim_matches('/').trim_end_matches('#')
                                }
                                _ => continue,
                            };
                            words.literal(symbol.to_owned(), |key| new!(Literal::Rule(key)));
                        }
                    }
                }

                CllBlock::Media { .. } => return,
                _ => {}
            }
        }
        if let CllBlock::InterlinearGloss { lines, .. } = block {
            for line in std::mem::take(lines) {
                match line {
                    CllInterlinearLine::Row { row } if row.kind.is_lojban() => {
                        let mut data = row.into_data();
                        self.row(&mut data.cells);
                        lines.push(CllInterlinearLine::Row {
                            row: CllInterlinearRow::from_data(data),
                        });
                    }
                    CllInterlinearLine::Row { row } => {
                        let mut data = row.into_data();
                        for cell in &mut data.cells {
                            self.visit_inline_run_mut(cell);
                        }
                        lines.push(CllInterlinearLine::Row {
                            row: CllInterlinearRow::from_data(data),
                        });
                    }
                    CllInterlinearLine::Note { note } => {
                        let mut data = note.into_data();
                        self.visit_inline_run_mut(&mut data.inlines);
                        lines.push(CllInterlinearLine::Note {
                            note: CllInterlinearNote::from_data(data),
                        });
                    }
                }
            }
        } else {
            walk_block_mut(self, block);
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn parts(text: &str, reading: Option<&Reading>, offset: usize) -> Option<CllInline> {
    let plain = || Some(CllInline::Text(text.to_owned()));
    let Some(reading) = reading else {
        return plain();
    };
    let end = offset + text.len();
    let start = reading.pieces.partition_point(|piece| piece.end <= offset);
    let pieces = &reading.pieces[start..];
    let pieces = &pieces[..pieces.partition_point(|piece| piece.start < end)];
    if pieces.is_empty()
        || pieces.iter().any(|piece| {
            piece.start < offset || piece.end > end || matches!(piece.key, reading::Key::Opaque)
        })
    {
        return plain();
    }
    if pieces.len() == 1 {
        return None;
    }
    let mut result = Vec::new();
    let mut cursor = 0;
    for piece in pieces {
        let start = piece.start - offset;
        if start > cursor {
            result.push(CllInline::Text(text[cursor..start].to_owned()));
        }
        cursor = piece.end - offset;
        let shown = &text[start..cursor];
        let target = match &piece.key {
            reading::Key::Source => shown,
            reading::Key::Other(key) => &key.text,
            reading::Key::Opaque => unreachable!(),
        };
        result.push(CllInline::Link {
            target: target.to_owned(),
            inlines: vec![CllInline::Text(shown.to_owned())],
            kind: CllLinkKind::Dictionary,
        });
    }
    if cursor < text.len() {
        result.push(CllInline::Text(text[cursor..].to_owned()));
    }
    Some(CllInline::LanguageSpan {
        kind: CllLanguageSpanKind::WordGroup,
        language: None,
        inlines: result,
    })
}

impl WordLinks<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn citation(&mut self, text: &str, reading: Option<&Reading>) {
        if !self.example
            && let Some(words) = self.words.as_deref_mut()
        {
            words.literal(book_spelling(text), |key| new!(Literal::Book(key)));
            if let Some(r) = reading {
                words.add(text, r);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn row(&mut self, cells: &mut [Vec<CllInline>]) {
        let mut source = String::new();
        let mut offsets = Vec::with_capacity(cells.len());

        for cell in cells.iter_mut() {
            let text = cell_text(cell);
            let place = CllPlace::parse(&text).is_some();
            if place {
                self.project(&source, &mut offsets);
                source.clear();
                if matches!(
                    cell.as_slice(),
                    [CllInline::Link {
                        kind: CllLinkKind::Dictionary,
                        ..
                    }]
                ) {
                    *cell = vec![CllInline::Text(text.into_owned())];
                }
                continue;
            }
            if text.is_empty() || text == "-" {
                continue;
            }
            // A single jbophrase cell can contain both words and labels (17.26).
            let boundary = |inline: &CllInline| {
                matches!(
                    inline,
                    CllInline::Place { .. }
                        | CllInline::LanguageSpan {
                            kind: CllLanguageSpanKind::Phrase {
                                role: Some(CllPhraseRole::ExampleLabel)
                            },
                            ..
                        }
                )
            };
            if !cell.iter().any(boundary) {
                if !source.is_empty() {
                    source.push(' ');
                }
                let offset = source.len();
                source.push_str(&text);
                offsets.push((cell.as_mut_slice(), offset));
                continue;
            }
            for inline in cell {
                if boundary(inline) {
                    if !crate::import::bracket_label(&cell_text(std::slice::from_ref(inline))) {
                        self.project(&source, &mut offsets);
                        source.clear();
                    }
                    continue;
                }
                let text = cell_text(std::slice::from_ref(inline));
                if text.is_empty() {
                    continue;
                }
                if !source.is_empty() && !source.ends_with(' ') && !text.starts_with(' ') {
                    source.push(' ');
                }
                let offset = source.len();
                source.push_str(&text);
                offsets.push((std::slice::from_mut(inline), offset));
            }
        }
        self.project(&source, &mut offsets);
    }

    #[requires(true)]
    #[ensures(cells.is_empty())]
    fn project(&mut self, source: &str, cells: &mut Vec<(&mut [CllInline], usize)>) {
        if source.is_empty() {
            return;
        }
        let reading = lookup(self.table, source, Mode::Line);
        if let Some(words) = self.words.as_deref_mut() {
            if let Some(r) = reading.as_deref() {
                words.add(source, r);
            } else {
                words.literal(book_spelling(source), |key| new!(Literal::Book(key)));
            }
        }
        for (cell, offset) in cells.drain(..) {
            RowLinks {
                reading: reading.as_deref(),
                offset,
            }
            .decorate(cell);
        }
    }
}

#[invariant(true)]
struct RowLinks<'a> {
    reading: Option<&'a Reading>,
    offset: usize,
}

#[contract_trait]
impl CllBlockVisitor for RowLinks<'_> {
    #[requires(true)]
    #[ensures(self.offset>=old(self.offset))]
    fn visit_inline_run_mut(&mut self, inlines: &mut Vec<CllInline>) {
        self.decorate(inlines);
    }
}

impl RowLinks<'_> {
    #[requires(true)]
    #[ensures(self.offset >= old(self.offset))]
    fn decorate(&mut self, inlines: &mut [CllInline]) {
        for inline in inlines {
            match inline {
                CllInline::Link {
                    kind: CllLinkKind::Dictionary,
                    inlines: body,
                    ..
                } => {
                    let text = cell_text(body);
                    let replacement = parts(&text, self.reading, self.offset);
                    self.offset += text.len();
                    if let Some(parts) = replacement {
                        *inline = parts;
                    }
                }
                // The row source has one ASCII space at every layout join.
                CllInline::Text(text) => self.offset += text.len() - text.matches('\u{a0}').count(),
                other => walk_inline_mut(self, other),
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn cell_text(cell: &[CllInline]) -> std::borrow::Cow<'_, str> {
    let body = match cell {
        [CllInline::Link { inlines, .. }] => inlines.as_slice(),
        _ => cell,
    };
    if let [CllInline::Text(text)] = body
        && !text.contains('\u{a0}')
    {
        return std::borrow::Cow::Borrowed(text);
    }
    std::borrow::Cow::Owned(inline_plain_text(cell))
}
