use crate::reading::{self, Key, Mode, Piece, Reading, Table, WordKey};
use std::{collections::HashMap, sync::Arc};

#[allow(unused_imports)]
use bityzba::{contract_trait, ensures, expensive_invariant, invariant, new, requires};
use jbotci_morphology::normalize_latin_apostrophe;
use serde::{Deserialize, Serialize};

use crate::visitor::CllBlockVisitor;
use crate::xml_space::{NO_BREAK_SPACE, is_all_xml_space, plain_text_projection};

use super::*;

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CllSearchChunkKind {
    Section,
    Paragraph,
    Example,
}

/// One indexed unit of the book. `role` carries the designation of the
/// paragraph a `Paragraph` chunk was projected from, so search results — the
/// default way readers reach the book — can set a rule-status note off exactly
/// as reading its section does. It is deliberately not folded into `label` or
/// `text`: those two are the embedding input, and changing them would change
/// the published packs' fingerprint.
#[invariant(
    role.is_none() || *kind == CllSearchChunkKind::Paragraph,
    "only a paragraph chunk projects a paragraph's designation"
)]
#[expensive_invariant(
    !label.contains(NO_BREAK_SPACE) && !text.contains(NO_BREAK_SPACE),
    "plain text writes U+00A0 as an ordinary space"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllSearchChunk {
    pub kind: CllSearchChunkKind,
    pub role: Option<CllParagraphRole>,
    pub section_id: String,
    pub anchor_id: String,
    pub section_number: Option<String>,
    pub section_title: String,
    pub label: String,
    pub text: String,
    pub tagged_words: CllWordTags,
}

impl CllSearchChunk {
    /// Whether this hit is one of the edition's rule-status notes.
    #[requires(true)]
    #[ensures(ret -> self.kind == CllSearchChunkKind::Paragraph)]
    pub fn is_status_note(&self) -> bool {
        self.role
            .as_ref()
            .is_some_and(CllParagraphRole::is_status_note)
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CllSearchMatch {
    pub chunk_index: usize,
    pub rank: usize,
    pub similarity: Option<f32>,
    pub chunk: CllSearchChunk,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuktaTargetFilter {
    pub sections: bool,
    pub paragraphs: bool,
    pub examples: bool,
}

impl Default for CuktaTargetFilter {
    #[requires(true)]
    #[ensures(ret.sections)]
    #[ensures(ret.paragraphs)]
    #[ensures(ret.examples)]
    fn default() -> Self {
        Self {
            sections: true,
            paragraphs: true,
            examples: true,
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CuktaSearchMode {
    Meaning,
    Word,
}

#[invariant(::Section { .. } => true)]
#[invariant(::Example { .. } => true)]
#[invariant(::Search { .. } => true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CuktaRequest {
    Toc,
    Index,
    Section {
        reference: String,
    },
    Example {
        reference: String,
    },
    Search {
        mode: CuktaSearchMode,
        query: String,
        count: usize,
        targets: CuktaTargetFilter,
    },
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CuktaSearchOutput {
    pub mode: CuktaSearchMode,
    pub query: String,
    pub count: usize,
    pub matches: Vec<CllSearchMatch>,
    pub message: Option<String>,
    pub has_more: bool,
}

#[requires(true)]
#[ensures(true)]
pub(super) fn build_search_chunks(site: CllSite, readings: &ImportReadings) -> CllSite {
    let mut site = site.into_data();
    let mut chapters = site
        .chapters
        .into_iter()
        .map(CllChapter::into_data)
        .collect::<Vec<_>>();
    let mut chunks = Vec::new();
    let mut plain = WordLinks::new(&readings.table, None);
    site.index_entries = plain.index_entries(site.index_entries);
    for section_id in &site.section_order {
        let mut data = site
            .sections_by_id
            .remove(section_id)
            .expect("ordered section")
            .into_data();
        let mut blocks = std::mem::take(&mut data.blocks);
        plain.visit_inline_run_mut(&mut data.title_inlines);
        let header = CllSection::from_data(data);
        let section = &header;
        let position = chunks.len();
        let mut visitor = SearchChunkVisitor {
            readings,
            examples: &site.examples_by_id,
            section,
            chunks: &mut chunks,
            words: CllWordTags::default(),
        };
        if let Some(chapter) = chapters
            .iter_mut()
            .find(|c| c.root_section_ids.first() == Some(section_id))
        {
            visitor.visit_blocks_mut(&mut chapter.prelude_blocks);
            visitor.words = CllWordTags::default();
        }
        visitor.visit_blocks_mut(&mut blocks);
        let words = visitor.words;
        let section_label = format_section_display_title(section);
        let section_text =
            plain_text_projection(&format!("{}\n{}", section.title, section.plain_text));
        if !section_text.is_empty() {
            chunks.insert(
                position,
                new!(CllSearchChunk {
                    kind: CllSearchChunkKind::Section,
                    role: None,
                    section_id: section.section_id.clone(),
                    anchor_id: section.section_id.clone(),
                    section_number: section.number.map(|number| number.to_string()),
                    section_title: section.title.clone(),
                    label: section_label.clone(),
                    text: section_text,
                    tagged_words: words,
                }),
            );
        }
        site.sections_by_id
            .insert(section_id.clone(), header.with_data(data! {blocks:blocks}));
    }
    site.chapters = chapters.into_iter().map(CllChapter::from_data).collect();
    site.search_chunks = chunks;
    CllSite::from_data(site)
}

use crate::word_links::WordLinks;
#[invariant(true)]
struct SearchChunkVisitor<'site, 'section, 'chunks> {
    examples: &'site std::collections::BTreeMap<String, CllExample>,
    words: CllWordTags,
    readings: &'site ImportReadings,
    section: &'section CllSection,
    chunks: &'chunks mut Vec<CllSearchChunk>,
}

impl SearchChunkVisitor<'_, '_, '_> {
    #[requires(matches!(block,CllBlock::Paragraph{..}))]
    #[ensures(self.chunks.len()==old(self.chunks.len())+1)]
    fn paragraph(&mut self, block: &CllBlock, tags: CllWordTags) {
        let CllBlock::Paragraph {
            anchor_id,
            role,
            text,
            ..
        } = block
        else {
            unreachable!()
        };
        self.chunks.push(new!(CllSearchChunk {
            kind: CllSearchChunkKind::Paragraph,
            role: role.clone(),
            section_id: self.section.section_id.clone(),
            anchor_id: anchor_id
                .clone()
                .unwrap_or_else(|| self.section.section_id.clone()),
            section_number: self.section.number.map(|number| number.to_string()),
            section_title: self.section.title.clone(),
            label: format!(
                "Paragraph in {}",
                format_section_display_title(self.section)
            ),
            text: text.clone(),
            tagged_words: tags,
        }));
    }
}

#[contract_trait]
impl CllBlockVisitor for SearchChunkVisitor<'_, '_, '_> {
    // Examples already have their links. Keep their paragraph details in
    // book order without adding translation text to the section's word runs.
    #[requires(true)]
    #[ensures(true)]
    fn visit_block(&mut self, block: &CllBlock) {
        match block {
            CllBlock::Paragraph { text, .. }
                if text.chars().count() > PARAGRAPH_SEARCH_MIN_CHARS =>
            {
                self.paragraph(block, CllWordTags::default())
            }
            _ => crate::visitor::walk_block(self, block),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_block_mut(&mut self, block: &mut CllBlock) {
        match block {
            CllBlock::Paragraph { inlines, text, .. } => {
                let mut tags = CllWordTags::default();
                WordLinks::new(&self.readings.table, Some(&mut tags)).visit_inline_run_mut(inlines);
                if text.chars().count() > PARAGRAPH_SEARCH_MIN_CHARS {
                    self.words.runs.extend(tags.runs.iter().map(Arc::clone));
                    self.words
                        .literals
                        .extend(tags.literals.iter().map(Arc::clone));
                    self.paragraph(block, tags);
                } else {
                    self.words.extend(tags);
                }
            }
            CllBlock::Example { example_id } => {
                if let Some(tags) = self.readings.examples.get(example_id) {
                    self.words.runs.extend(tags.runs.iter().map(Arc::clone));
                    self.words
                        .literals
                        .extend(tags.literals.iter().map(Arc::clone));
                }
                if let Some(example) = self.examples.get(example_id) {
                    if !is_all_xml_space(&example.plain_text) {
                        self.chunks.push(new!(CllSearchChunk {
                            kind: CllSearchChunkKind::Example,
                            role: None,
                            section_id: self.section.section_id.clone(),
                            anchor_id: example.anchor_id.clone(),
                            section_number: self.section.number.map(|number| number.to_string()),
                            section_title: self.section.title.clone(),
                            label: example.label.clone(),
                            text: example.plain_text.clone(),
                            tagged_words: self
                                .readings
                                .examples
                                .get(example_id)
                                .cloned()
                                .unwrap_or_default(),
                        }));
                    }
                    self.visit_blocks(&example.blocks);
                }
            }
            CllBlock::CmavoList { .. }
            | CllBlock::Ebnf { .. }
            | CllBlock::InterlinearGloss { .. }
            | CllBlock::Media { .. } => {
                WordLinks::new(&self.readings.table, Some(&mut self.words)).visit_block_mut(block)
            }
            _ => crate::visitor::walk_block_mut(self, block),
        }
    }
    #[requires(true)]
    #[ensures(true)]
    fn visit_inline_run_mut(&mut self, inlines: &mut Vec<CllInline>) {
        WordLinks::new(&self.readings.table, Some(&mut self.words)).visit_inline_run_mut(inlines);
    }
}

#[requires(true)]
#[ensures(true)]
pub fn cll_search_all_chunks(site: &CllSite) -> &[CllSearchChunk] {
    &site.search_chunks
}

#[requires(true)]
#[ensures(true)]
pub fn cll_search_section_chunks(site: &CllSite) -> Vec<&CllSearchChunk> {
    site.search_chunks
        .iter()
        .filter(|chunk| chunk.kind == CllSearchChunkKind::Section)
        .collect()
}

#[requires(true)]
#[ensures(ret >= 1)]
pub fn clamp_cukta_result_count(count: usize) -> usize {
    count.clamp(1, MAX_CUKTA_RESULT_COUNT)
}

/// The stretch of a result list a caller wants: how many matches to pass over
/// and how many to take. A caller showing a later page asks for its own
/// stretch rather than for everything up to it, so the book's text is copied
/// for the matches that are shown and not for the ones that were skipped.
/// `skip` is unbounded; only `count`, the size of one answer, is bounded.
#[invariant(*count >= 1 && *count <= MAX_CUKTA_RESULT_COUNT)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CuktaSearchWindow {
    pub skip: usize,
    pub count: usize,
}

impl CuktaSearchWindow {
    /// The first `count` matches.
    #[requires(true)]
    #[ensures(ret.skip == 0 && ret.count == clamp_cukta_result_count(count))]
    pub fn first(count: usize) -> Self {
        Self::after(0, count)
    }

    /// The `count` matches that follow the first `skip` of them.
    #[requires(true)]
    #[ensures(ret.skip == skip && ret.count == clamp_cukta_result_count(count))]
    pub fn after(skip: usize, count: usize) -> Self {
        new!(CuktaSearchWindow {
            skip,
            count: clamp_cukta_result_count(count),
        })
    }
}

#[requires(true)]
#[ensures(ret.len() <= window.count)]
pub fn cukta_word_search_matches(
    site: &CllSite,
    query: &str,
    window: CuktaSearchWindow,
    targets: CuktaTargetFilter,
) -> Vec<CllSearchMatch> {
    let terms = parse_word_search_terms(query);
    if terms.original.is_empty() || !target_filter_has_any(targets) {
        return Vec::new();
    }
    // Deciding whether a chunk matches reads an index it already holds;
    // copying its text is the expensive half, so the window is applied first
    // and only what it holds is cloned. Ranks keep counting from the start of
    // the whole list, so a match names its place in the results rather than
    // its place on the page.
    site.search_chunks
        .iter()
        .enumerate()
        .filter(|(_, chunk)| chunk_kind_allowed(chunk.kind, targets))
        .filter(|(_, chunk)| chunk.tagged_words.matches(&terms))
        .enumerate()
        .skip(window.skip)
        .take(window.count)
        .map(|(index, (chunk_index, chunk))| CllSearchMatch {
            chunk_index,
            rank: index + 1,
            similarity: None,
            chunk: chunk.clone(),
        })
        .collect()
}

#[requires(true)]
#[ensures(ret.count == window.count)]
pub fn cukta_search(
    site: &CllSite,
    mode: CuktaSearchMode,
    query: &str,
    window: CuktaSearchWindow,
    targets: CuktaTargetFilter,
) -> CuktaSearchOutput {
    let count = window.count;
    let query = query.trim().to_owned();
    if query.is_empty() {
        return CuktaSearchOutput {
            mode,
            query,
            count,
            matches: Vec::new(),
            message: None,
            has_more: false,
        };
    }
    if mode == CuktaSearchMode::Meaning {
        return CuktaSearchOutput {
            mode,
            query,
            count,
            matches: Vec::new(),
            message: Some("Meaning search is not available yet.".to_owned()),
            has_more: false,
        };
    }
    if !target_filter_has_any(targets) {
        return CuktaSearchOutput {
            mode,
            query,
            count,
            matches: Vec::new(),
            message: Some("Select at least one search target.".to_owned()),
            has_more: false,
        };
    }
    // One more than the window is what says whether anything follows it.
    let probing = CuktaSearchWindow::after(window.skip, count.saturating_add(1));
    let mut matches = cukta_word_search_matches(site, &query, probing, targets);
    let has_more = matches.len() > count;
    matches.truncate(count);
    let message = if matches.is_empty() {
        Some("No matches found.".to_owned())
    } else {
        None
    };
    CuktaSearchOutput {
        mode,
        query,
        count,
        matches,
        message,
        has_more,
    }
}

#[requires(true)]
#[ensures(ret.chars().count() <= max_chars + 1)]
pub fn truncate_preview(text: &str, max_chars: usize) -> String {
    let compact = plain_text_projection(text);
    if compact.chars().count() <= max_chars {
        return compact;
    }
    let mut truncated = compact.chars().take(max_chars).collect::<String>();
    truncated.push('\u{2026}');
    truncated
}

#[invariant(!words.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct WordRun {
    words: Vec<WordKey>,
}

#[invariant(::Book(key) => key.text.trim_matches(|ch|crate::xml_space::is_plain_space(ch)) == key.text)]
#[invariant(::Rule(key) => key.text.trim_matches(|ch|crate::xml_space::is_plain_space(ch) || matches!(ch,'/'|'#')) == key.text)]
#[invariant(::Rafsi(key) => key.text.trim_matches(|ch|crate::xml_space::is_plain_space(ch) || ch=='-') == key.text)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Literal {
    Book(WordKey),
    Rule(WordKey),
    Rafsi(WordKey),
}

#[invariant(true)]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllWordTags {
    runs: Vec<Arc<WordRun>>,
    literals: Vec<Arc<Literal>>,
}

#[requires(true)]
#[ensures(true)]
pub(super) fn book_spelling(text: &str) -> String {
    text.trim_matches(crate::xml_space::is_plain_space)
        .chars()
        .map(normalize_latin_apostrophe)
        .flat_map(char::to_lowercase)
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn word_run(text: &str, pieces: &[Piece]) -> Option<WordRun> {
    if pieces.is_empty() {
        return None;
    }
    let words = pieces
        .iter()
        .map(|piece| {
            let spelling = piece.spelling(text)?;
            Some(new!(WordKey {
                text: spelling.to_owned()
            }))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(new!(WordRun { words }))
}

impl CllWordTags {
    #[requires(true)]
    #[ensures(self.runs.len()>=old(self.runs.len()))]
    pub(super) fn add(&mut self, text: &str, reading: &Reading) {
        for group in reading
            .pieces
            .split(|piece| matches!(piece.key, Key::Opaque))
        {
            if let Some(run) = word_run(text, group) {
                self.runs.push(Arc::new(run));
            }
        }
    }

    #[requires(true)]
    #[ensures(self.literals.len()>=old(self.literals.len()))]
    pub(super) fn literal(&mut self, text: String, kind: fn(WordKey) -> Literal) {
        if !text.is_empty() {
            self.literals.push(Arc::new(kind(new!(WordKey { text }))));
        }
    }

    #[requires(true)]
    #[ensures(self.runs.len()==old(self.runs.len())+old(other.runs.len()))]
    pub(crate) fn extend(&mut self, other: Self) {
        self.runs.extend(other.runs);
        self.literals.extend(other.literals);
    }

    #[requires(true)]
    #[ensures(true)]
    fn matches(&self, query: &CllWordQuery) -> bool {
        self.literals.iter().any(|literal| match literal.as_data() {
            data!(Literal::Book(key)) => key.text == query.book,
            data!(Literal::Rule(key)) => key.text.eq_ignore_ascii_case(&query.original),
            data!(Literal::Rafsi(key)) => {
                key.text == query.book.trim_matches('-') || query.rafsi.as_ref() == Some(&key.text)
            }
        }) || query.run.as_ref().is_some_and(|needle| {
            self.runs.iter().any(|run| {
                run.words
                    .windows(needle.words.len())
                    .any(|window| window == needle.words)
            })
        })
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn contains(&self, text: &str) -> bool {
        self.matches(&parse_word_search_terms(text))
    }
}

#[invariant(!original.starts_with(crate::xml_space::is_plain_space) && !original.ends_with(crate::xml_space::is_plain_space))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CllWordQuery {
    original: String,
    book: String,
    rafsi: Option<String>,
    run: Option<WordRun>,
}

#[requires(true)]
#[ensures(true)]
pub fn parse_word_search_terms(query: &str) -> CllWordQuery {
    let text = query.trim_matches(crate::xml_space::is_plain_space);
    let run = reading::read(text, Mode::Fragment).and_then(|r| word_run(text, &r.pieces));
    new!(CllWordQuery {
        original: text.to_owned(),
        book: book_spelling(text),
        rafsi: (!text.is_ascii())
            .then(|| jbotci_morphology::normalize_lojban_input_text(text.trim_matches('-')))
            .flatten()
            .map(|form| book_spelling(&form)),
        run
    })
}

#[requires(true)]
#[ensures(true)]
pub fn collect_tagged_words(text: &str) -> CllWordTags {
    let mut tags = CllWordTags::default();
    tags.literal(book_spelling(text), |key| new!(Literal::Book(key)));
    if let Some(reading) = reading::read(text, Mode::Fragment) {
        tags.add(text, &reading);
    }
    tags
}

#[invariant(true)]
#[derive(Debug, Default)]
pub(crate) struct ImportReadings {
    pub table: Table,
    pub examples: HashMap<String, CllWordTags>,
}

impl ImportReadings {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn line(&self, tags: &mut CllWordTags, text: &str) {
        if let Some(reading) = reading::lookup(&self.table, text, Mode::Line) {
            tags.add(text, &reading);
        } else {
            tags.literal(book_spelling(text), |key| new!(Literal::Book(key)));
        }
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(super) fn block_tagged_words(_site: &CllSite, block: &CllBlock) -> CllWordTags {
    let mut tags = CllWordTags::default();
    WordLinks::new(&Table::default(), Some(&mut tags)).visit_block_mut(&mut block.clone());
    tags
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn example_plain_text(example: &CllExample) -> String {
    if example.lines.is_empty() {
        plain_text_projection(&example.plain_text)
    } else {
        example_lines_plain_text(&example.lines)
    }
}

/// The lines of an example as plain text, one line each. Plain text writes
/// U+00A0 as an ordinary space.
#[requires(true)]
#[ensures(!ret.contains(NO_BREAK_SPACE))]
fn example_lines_plain_text(lines: &[CllExampleLine]) -> String {
    let mut output = String::new();
    for line in lines {
        if !output.is_empty() {
            output.push('\n');
        }
        output.push_str(&plain_text_projection(&line.display_text()));
    }
    output
}

#[requires(true)]
#[ensures(true)]
fn target_filter_has_any(filter: CuktaTargetFilter) -> bool {
    filter.sections || filter.paragraphs || filter.examples
}

#[requires(true)]
#[ensures(true)]
fn chunk_kind_allowed(kind: CllSearchChunkKind, filter: CuktaTargetFilter) -> bool {
    match kind {
        CllSearchChunkKind::Section => filter.sections,
        CllSearchChunkKind::Paragraph => filter.paragraphs,
        CllSearchChunkKind::Example => filter.examples,
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn search_chunk_kind_label(kind: CllSearchChunkKind) -> &'static str {
    match kind {
        CllSearchChunkKind::Section => "section",
        CllSearchChunkKind::Paragraph => "paragraph",
        CllSearchChunkKind::Example => "example",
    }
}
