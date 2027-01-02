//! Reference model for *The Contemporary Lojban Language*, the unofficial
//! community edition of the Lojban reference grammar that jbotci vendors and
//! that the `cukta` tool answers from. [`cll_edition`] reports which edition a
//! given build carries.

// Tests inspect generated syntax with shared containment at each node boundary.
#![recursion_limit = "512"]

#[allow(unused_imports)]
use bityzba::{
    contract_trait, data, ensures, expensive_ensures, expensive_invariant, invariant, new, requires,
};
#[cfg(test)]
use roxmltree::Document;

pub const DEFAULT_CUKTA_CLI_RESULT_COUNT: usize = 10;
pub const DEFAULT_CUKTA_WEB_RESULT_COUNT: usize = 20;
pub const MAX_CUKTA_RESULT_COUNT: usize = 500;
pub const DEFAULT_CUKTA_SECTION_ID: &str = "section-what-is-lojban";
const PARAGRAPH_SEARCH_MIN_CHARS: usize = 200;

// The build script turns the vendored identity records into constants using
// this module; the crate compiles it only for tests, so a test can check the
// same parse the build performed instead of approximating it.
#[cfg(test)]
mod vendor_metadata;

mod quote;
use quote::QuoteDepth;

mod xml_space;
use xml_space::{is_all_xml_space, plain_text_projection, split_plain_space};

mod import;
#[allow(dead_code)]
mod reading;
#[cfg(test)]
mod reading_tests;
mod word_links;
#[cfg(feature = "site_access_probe")]
pub use import::embedded_site_access_count;
#[cfg(test)]
use import::{
    BlockParseState, EMBEDDED_CLL_CHAPTERS, chrestomathy_area_no_parse_rows, decode_chapter_xml,
    normalize_valsis_query, parse_paragraph_blocks, sanitize_xml_entities,
};
pub(crate) use import::{
    PendingIndexEntry, SectionParseContext, attr_string, attr_value, block_anchor_id_for,
    child_element, line_text_without_continuation_mark, lojban_line_text, raw_text, visible_text,
    visible_text_raw, xml_id,
};
use import::{
    chrestomathy_area_groups, chrestomathy_area_label, chrestomathy_group_id,
    chrestomathy_metadata, chrestomathy_section_metadata, cll_import_metadata,
    normalized_plain_text,
};
pub use import::{cll_edition, embedded_cll_site, load_embedded_cll_site};

mod explains;
mod explanation_index;
pub use explanation_index::{CllExplanationSection, cll_explanations};

mod ebnf_index;

mod ebnf;
#[cfg(test)]
use ebnf::ebnf_symbol_href;
use ebnf::parse_ebnf_block;
pub use ebnf::{
    CllEbnfEntry, CllEbnfRuleLocation, CllEbnfToken, ebnf_rule_anchor_id, ebnf_rule_location,
    wrap_ebnf_choice_lines,
};

mod status;
pub use status::{CllRuleStatus, CllStatusBody, CllStatusCondition, CllStatusDate};

mod model;
pub use model::*;

mod math;
use math::{
    CllMathDisplay, MoAttributes, is_text_mode_character, render_math_node, render_math_text,
};

mod cmavo_table;
pub use cmavo_table::{CllCmavoWordCell, CllCmavoWordPart};
mod links;
use links::{
    AnchorMode, build_example_reference_index, build_index_entries, build_section_reference_index,
    collect_child_anchors, collect_jbo_snippet, first_anchor, jbo_parse_href, resolve_site_links,
    top_level_jbo_parse_href,
};
pub use links::{
    cll_link_href, cll_resolve_example_reference, cll_resolve_section_reference,
    cll_search_chunk_href, section_href,
};

mod page_references;
pub use page_references::{CllPageReferenceCollector, CllPageReferences};

mod search;
#[cfg(test)]
use search::block_tagged_words;
pub use search::search_chunk_kind_label;
pub use search::{
    CllSearchChunk, CllSearchChunkKind, CllSearchMatch, CllWordQuery, CllWordTags, CuktaRequest,
    CuktaSearchMode, CuktaSearchOutput, CuktaSearchWindow, CuktaTargetFilter,
    clamp_cukta_result_count, cll_search_all_chunks, cll_search_section_chunks,
    collect_tagged_words, cukta_search, cukta_word_search_matches, parse_word_search_terms,
    truncate_preview,
};
use search::{build_search_chunks, example_plain_text};

mod orthography;
use jbotci_orthography::LojbanOrthography;
use orthography::CllTextContext;
pub use orthography::{CllLanguageScope, cll_link_text_is_lojban, display_cmavo_word};

mod render;
use render::render_status_note_html;
pub use render::{
    DISCORD_MARKDOWN_ESCAPED, cll_language_span_classes, discord_code_block,
    discord_code_block_in_scope, discord_inline_code, discord_inline_code_in_scope,
    escape_discord_markdown, escape_discord_markdown_in_scope, escape_discord_markdown_line,
    escape_discord_markdown_line_in_scope, status_note_markdown, status_note_markdown_in_scope,
};
#[cfg(test)]
use render::{render_block_html, render_block_markdown};

mod visitor;
use visitor::{CllBlockVisitor, walk_block};

#[requires(true)]
#[ensures(true)]
pub fn cll_chapters(site: &CllSite) -> &[CllChapter] {
    &site.chapters
}

#[requires(true)]
#[ensures(true)]
pub fn cll_index_entries(site: &CllSite) -> &[CllIndexEntry] {
    &site.index_entries
}

/// The position in `cll_index_entries` of the entry that a `see` reference
/// to `target` links to: the first located entry with the target's primary.
/// The site guarantees one for every `see` entry it holds.
#[requires(!target.terms.is_empty())]
#[ensures(ret.is_none_or(|position| position < site.index_entries.len() && !site.index_entries[position].section_ids().is_empty()))]
pub fn cll_index_see_position(site: &CllSite, target: &CllIndexPath) -> Option<usize> {
    site.index_entries.iter().position(|entry| {
        !entry.section_ids().is_empty()
            && entry.path().terms[0].sort_text == target.terms[0].sort_text
    })
}

/// The HTML id of the index entry at `position`, which a `see` reference
/// links to.
#[requires(true)]
#[ensures(ret.starts_with("cll-index-entry-"))]
pub fn cll_index_entry_id(position: usize) -> String {
    format!("cll-index-entry-{position}")
}

#[requires(true)]
#[ensures(true)]
pub fn cll_lookup_section<'a>(site: &'a CllSite, section_id: &str) -> Option<&'a CllSection> {
    site.sections_by_id.get(section_id)
}

#[requires(true)]
#[ensures(ret.iter().all(|section| !is_all_xml_space(&section.text)))]
pub fn chrestomathy_section_texts(site: &CllSite) -> Vec<CllChrestomathySectionText> {
    chrestomathy_metadata()
        .section
        .iter()
        .filter_map(|metadata| {
            let section = cll_lookup_section(site, &metadata.id)?;
            let text = chrestomathy_section_group_texts(site, section)
                .into_iter()
                .map(|group| group.into_data().text)
                .collect::<Vec<_>>()
                .join("\n");
            (!is_all_xml_space(&text)).then(|| {
                new!(CllChrestomathySectionText {
                    section_id: section.section_id.clone(),
                    section_title: section.title.clone(),
                    source_path: section.source_path.clone(),
                    text,
                })
            })
        })
        .collect()
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|href| href.starts_with("../gentufa?text=")))]
pub fn chrestomathy_section_parse_href(site: &CllSite, section: &CllSection) -> Option<String> {
    if section.chapter_id != cll_import_metadata().chrestomathy_chapter_id
        || chrestomathy_section_metadata(&section.section_id).is_none()
    {
        return None;
    }
    let text = chrestomathy_section_group_texts(site, section)
        .into_iter()
        .map(|group| group.into_data().text)
        .collect::<Vec<_>>()
        .join("\n");
    jbo_parse_href(&text)
}

#[requires(true)]
#[ensures(true)]
fn chrestomathy_section_group_texts(
    site: &CllSite,
    section: &CllSection,
) -> Vec<CllChrestomathyGroupText> {
    let mut groups = Vec::new();
    if section.chapter_id != cll_import_metadata().chrestomathy_chapter_id
        || chrestomathy_section_metadata(&section.section_id).is_none()
    {
        return groups;
    }
    for block in &section.blocks {
        chrestomathy_block_group_texts(site, &section.section_id, block, &mut groups);
    }
    groups
}

#[requires(!section_id.is_empty())]
#[ensures(true)]
fn chrestomathy_block_group_texts(
    site: &CllSite,
    section_id: &str,
    block: &CllBlock,
    groups: &mut Vec<CllChrestomathyGroupText>,
) {
    let mut visitor = ChrestomathyGroupVisitor {
        site,
        section_id,
        groups,
    };
    visitor.visit_block(block);
}

#[invariant(true)]
struct ChrestomathyGroupVisitor<'site, 'section, 'groups> {
    site: &'site CllSite,
    section_id: &'section str,
    groups: &'groups mut Vec<CllChrestomathyGroupText>,
}

#[contract_trait]
impl CllBlockVisitor for ChrestomathyGroupVisitor<'_, '_, '_> {
    #[requires(true)]
    #[ensures(true)]
    fn visit_block(&mut self, block: &CllBlock) {
        match block {
            CllBlock::Table {
                header_rows,
                body_rows,
                ..
            } => {
                chrestomathy_table_group_texts(
                    self.site,
                    self.section_id,
                    CllTableRowArea::Header,
                    header_rows,
                    self.groups,
                );
                chrestomathy_table_group_texts(
                    self.site,
                    self.section_id,
                    CllTableRowArea::Body,
                    body_rows,
                    self.groups,
                );
            }
            CllBlock::Example { example_id } => {
                if let Some(example) = cll_lookup_example(self.site, example_id) {
                    self.visit_blocks(&example.blocks);
                }
            }
            _ => walk_block(self, block),
        }
    }
}

#[requires(!section_id.is_empty())]
#[ensures(true)]
fn chrestomathy_table_group_texts(
    site: &CllSite,
    section_id: &str,
    area: CllTableRowArea,
    rows: &[Vec<CllTableCell>],
    groups: &mut Vec<CllChrestomathyGroupText>,
) {
    let Some(metadata) = chrestomathy_section_metadata(section_id) else {
        return;
    };
    for (group_index, group_rows) in chrestomathy_area_groups(metadata, area).iter().enumerate() {
        let mut lines = Vec::new();
        for row_index in group_rows {
            let Some(row) = row_index.checked_sub(1).and_then(|index| rows.get(index)) else {
                continue;
            };
            if let Some(text) = chrestomathy_table_source_cell_text(site, row) {
                lines.push(text);
            }
        }
        if lines.is_empty() {
            continue;
        }
        groups.push(new!(CllChrestomathyGroupText {
            section: section_id.to_owned(),
            area: chrestomathy_area_label(area).to_owned(),
            group_id: chrestomathy_group_id(section_id, area, group_index, group_rows),
            text: lines.join("\n"),
        }));
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|text| !is_all_xml_space(text)))]
fn chrestomathy_table_source_cell_text(site: &CllSite, row: &[CllTableCell]) -> Option<String> {
    row.first()
        .map(|cell| blocks_plain_text(site, &cell.blocks))
        .filter(|text| !is_all_xml_space(text))
}

#[requires(true)]
#[ensures(true)]
pub fn cll_lookup_example<'a>(site: &'a CllSite, example_id: &str) -> Option<&'a CllExample> {
    site.examples_by_id.get(example_id)
}

#[requires(true)]
#[ensures(true)]
pub fn cll_first_section_id(site: &CllSite) -> Option<&str> {
    site.section_order.first().map(String::as_str)
}

/// The chapter-level blocks displayed above `section`: the chapter's front
/// matter belongs to no section of its own, so it is shown - and searched, and
/// indexed - with the chapter's first section, and is empty for every other
/// section.
#[requires(true)]
#[ensures(
    ret.is_empty()
        || site.chapters.iter().any(|chapter| {
            chapter.root_section_ids.first() == Some(&section.section_id)
        }),
    "only a chapter's first section carries that chapter's prelude"
)]
pub fn cll_section_prelude_blocks<'a>(site: &'a CllSite, section: &CllSection) -> &'a [CllBlock] {
    site.chapters
        .iter()
        .find(|chapter| chapter.chapter_id == section.chapter_id)
        .filter(|chapter| chapter.root_section_ids.first() == Some(&section.section_id))
        .map(|chapter| chapter.prelude_blocks.as_slice())
        .unwrap_or_default()
}

#[requires(true)]
#[ensures(true)]
pub fn cll_previous_section_id<'a>(site: &'a CllSite, section_id: &str) -> Option<&'a str> {
    let index = site
        .section_order
        .iter()
        .position(|candidate| candidate == section_id)?;
    index
        .checked_sub(1)
        .and_then(|previous| site.section_order.get(previous))
        .map(String::as_str)
}

#[requires(true)]
#[ensures(true)]
pub fn cll_next_section_id<'a>(site: &'a CllSite, section_id: &str) -> Option<&'a str> {
    let index = site
        .section_order
        .iter()
        .position(|candidate| candidate == section_id)?;
    site.section_order.get(index + 1).map(String::as_str)
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn render_cukta_request_in_scope(
    site: &CllSite,
    request: &CuktaRequest,
    target: CllRenderTarget,
    orthography: LojbanOrthography,
    scope: &jbotci_budget::TextScope,
) -> Result<String, CllError> {
    // The table of contents and search cards keep the book's letters: they
    // list titles and previews, which the web reader also shows in Latin.
    match request {
        CuktaRequest::Toc => Ok(render_toc_in_scope(site, target, scope)),
        CuktaRequest::Index => Ok(render_index_in_scope(site, target, orthography, scope)),
        CuktaRequest::Section { reference } => {
            let section_id = cll_resolve_section_reference(site, reference).ok_or_else(|| {
                CllError::NotFound(scope.format(format_args!("CLL section not found: {reference}")))
            })?;
            let section = cll_lookup_section(site, &section_id).ok_or_else(|| {
                CllError::NotFound(scope.format(format_args!("CLL section not found: {reference}")))
            })?;
            Ok(render_section_in_scope(
                site,
                section,
                target,
                orthography,
                scope,
            ))
        }
        CuktaRequest::Example { reference } => {
            let example_id = cll_resolve_example_reference(site, reference).ok_or_else(|| {
                CllError::NotFound(scope.format(format_args!("CLL example not found: {reference}")))
            })?;
            let example = cll_lookup_example(site, &example_id).ok_or_else(|| {
                CllError::NotFound(scope.format(format_args!("CLL example not found: {reference}")))
            })?;
            Ok(render_example_in_scope(
                site,
                example,
                target,
                orthography,
                scope,
            ))
        }
        CuktaRequest::Search {
            mode,
            query,
            count,
            targets,
        } => {
            if *mode == CuktaSearchMode::Meaning {
                return Err(CllError::SemanticSearchDisabled);
            }
            Ok(render_search_output_in_scope(
                &cukta_search(
                    site,
                    *mode,
                    query,
                    CuktaSearchWindow::first(*count),
                    *targets,
                ),
                target,
                scope,
            ))
        }
    }
}

/// The heading level a document title takes: Discord's first level is
/// oversized for a message, so its titles start one level down.
#[requires(true)]
#[ensures(true)]
fn top_heading(dialect: CllMarkdownDialect) -> &'static str {
    match dialect {
        CllMarkdownDialect::GitHub => "#",
        CllMarkdownDialect::Discord => "##",
    }
}

/// Append an HTML list of `section_ids`, nesting each section's subsections
/// under it, so the table of contents shows the book's full section tree.
#[requires(true)]
#[ensures(true)]
fn push_html_toc_sections(
    site: &CllSite,
    section_ids: &[String],
    link_mode: CllLinkRenderMode,
    output: &mut jbotci_budget::TextBuffer,
) {
    let scope = output.scope();
    output.push_str("<ol>");
    for section_id in section_ids {
        let section = site
            .sections_by_id
            .get(section_id)
            .expect("CllSite invariant guarantees section ids resolve");
        output.push_str("<li>");
        if link_mode == CllLinkRenderMode::Web {
            output.push_str("<a href=\"");
            output.push_str(&escape_html_in_scope(
                &section_href(&section.section_id),
                &scope,
            ));
            output.push_str("\">");
        }
        output.push_str(&escape_html_in_scope(
            &format_section_display_title(section),
            &scope,
        ));
        if link_mode == CllLinkRenderMode::Web {
            output.push_str("</a>");
        }
        if !section.child_section_ids.is_empty() {
            push_html_toc_sections(site, &section.child_section_ids, link_mode, output);
        }
        output.push_str("</li>");
    }
    output.push_str("</ol>");
}

/// Append Markdown list items for `section_ids` at `depth`, with each
/// section's subsections indented one level under it.
#[requires(depth > 0)]
#[ensures(true)]
fn push_markdown_toc_sections(
    site: &CllSite,
    section_ids: &[String],
    dialect: CllMarkdownDialect,
    depth: usize,
    output: &mut jbotci_budget::TextBuffer,
) {
    let scope = output.scope();
    for section_id in section_ids {
        let section = site
            .sections_by_id
            .get(section_id)
            .expect("CllSite invariant guarantees section ids resolve");
        output.push_str(&scope.format(format_args!(
            "{}- {}\n",
            scope.repeat("  ", depth),
            // The title starts the content of a list item.
            render::dialect_block_text_in_scope(
                &format_section_display_title(section),
                dialect,
                false,
                &scope
            )
        )));
        push_markdown_toc_sections(site, &section.child_section_ids, dialect, depth + 1, output);
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn render_toc_in_scope(
    site: &CllSite,
    target: CllRenderTarget,
    scope: &jbotci_budget::TextScope,
) -> String {
    match target {
        CllRenderTarget::Html(link_mode) => {
            let edition = &site.metadata.edition;
            let mut output = scope.buffer_with(&(scope.format(format_args!(
                "<nav class=\"cll-toc-rendered\"><h1>{}</h1><p class=\"cll-edition\">{}</p><p class=\"cll-edition-lineage\">{}</p><h2>Table of Contents</h2><ol>",
                escape_html_in_scope(&edition.title, &scope),
                escape_html_in_scope(&scope.format(format_args!("{} — {}", edition.version, edition.publisher)), &scope),
                escape_html_in_scope(&scope.format(format_args!("Lineage: {}", edition.lineage())), &scope),
            ))));
            for chapter in &site.chapters {
                output.push_str("<li>");
                output.push_str(&escape_html_in_scope(
                    &cll_numbered_title(chapter.division.chapter_number(), &chapter.chapter_title),
                    &scope,
                ));
                push_html_toc_sections(site, &chapter.root_section_ids, link_mode, &mut output);
                output.push_str("</li>");
            }
            output.push_str("</ol></nav>\n");
            output.into_piece()
        }
        CllRenderTarget::Markdown(dialect) => {
            let edition = &site.metadata.edition;
            let heading = top_heading(dialect);
            let mut output = scope.buffer_with(
                &(scope.format(format_args!(
                    "{heading} {}\n\n{} — {}\n\nLineage: {}\n\n{heading}# Table of Contents\n\n",
                    render::dialect_text_in_scope(&edition.title, dialect, &scope),
                    render::dialect_block_text_in_scope(&edition.version, dialect, false, &scope),
                    render::dialect_text_in_scope(&edition.publisher, dialect, &scope),
                    render::dialect_text_in_scope(&edition.lineage(), dialect, &scope),
                ))),
            );
            for chapter in &site.chapters {
                let number = chapter.division.chapter_number();
                match dialect {
                    // On GitHub the chapter number is the renderer's own list
                    // marker, and the title after it, or alone, starts the
                    // content of a block.
                    CllMarkdownDialect::GitHub => {
                        if let Some(number) = number {
                            output.push_str(&scope.format(format_args!("{number}. ")));
                        }
                        output.push_str(&render::dialect_block_text_in_scope(
                            &chapter.chapter_title,
                            dialect,
                            false,
                            scope,
                        ));
                    }
                    // Discord escapes the whole line as text.
                    CllMarkdownDialect::Discord => {
                        output.push_str(&render::dialect_text_in_scope(
                            &cll_numbered_title(number, &chapter.chapter_title),
                            dialect,
                            scope,
                        ));
                    }
                }
                output.push('\n');
                push_markdown_toc_sections(
                    site,
                    &chapter.root_section_ids,
                    dialect,
                    1,
                    &mut output,
                );
                output.push('\n');
            }
            output.into_piece()
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn render_index_in_scope(
    site: &CllSite,
    target: CllRenderTarget,
    orthography: LojbanOrthography,
    scope: &jbotci_budget::TextScope,
) -> String {
    let context = CllTextContext::new(orthography);
    match target {
        CllRenderTarget::Html(link_mode) => {
            let mut output = scope.buffer_with(&("<section class=\"cll-index\"><h1>Index</h1>"));
            // An entry that a `see` entry links to gets an id for that link.
            let see_targets = site
                .index_entries
                .iter()
                .filter_map(|entry| match entry.as_data() {
                    data!(CllIndexEntry::See { target, .. }) => {
                        cll_index_see_position(site, target)
                    }
                    data!(CllIndexEntry::Located { .. }) => None,
                })
                .collect::<std::collections::BTreeSet<_>>();
            for (position, entry) in site.index_entries.iter().enumerate() {
                output.push_str("<p");
                if see_targets.contains(&position) {
                    output.push_str(" id=\"");
                    output.push_str(&cll_index_entry_id(position));
                    output.push('"');
                }
                output.push_str("><strong>");
                output.push_str(&render_index_path_html(
                    site,
                    entry.path(),
                    link_mode,
                    context,
                    scope,
                ));
                output.push_str("</strong>: ");
                match entry.as_data() {
                    data!(CllIndexEntry::Located { section_ids, .. }) => output.push_str(
                        &scope.join(
                            section_ids
                                .iter()
                                .map(|section_id| {
                                    site.sections_by_id.get(section_id).expect(
                                        "CllSite invariant guarantees index entry section ids resolve",
                                    )
                                })
                                .map(|section| match link_mode {
                                    CllLinkRenderMode::Web => scope.format(format_args!(
                                        "<a href=\"{}\">{}</a>",
                                        escape_html_in_scope(
                                            &section_href(&section.section_id),
                                            scope
                                        ),
                                        escape_html_in_scope(
                                            &cll_section_index_label(section),
                                            scope
                                        )
                                    )),
                                    CllLinkRenderMode::Plain => escape_html_in_scope(
                                        &cll_section_index_label(section),
                                        scope,
                                    ),
                                }),
                            ", ",
                        ),
                    ),
                    data!(CllIndexEntry::See { target, .. }) => {
                        output.push_str("see ");
                        let target_html =
                            render_index_path_html(site, target, link_mode, context, scope);
                        match (link_mode, cll_index_see_position(site, target)) {
                            (CllLinkRenderMode::Web, Some(position)) => {
                                output.push_str("<a href=\"#");
                                output.push_str(&cll_index_entry_id(position));
                                output.push_str("\">");
                                output.push_str(&target_html);
                                output.push_str("</a>");
                            }
                            _ => output.push_str(&target_html),
                        }
                    }
                }
                output.push_str("</p>");
            }
            output.push_str("</section>\n");
            output.into_piece()
        }
        CllRenderTarget::Markdown(dialect) => {
            let mut output = scope
                .buffer_with(&(scope.format(format_args!("{} Index\n\n", top_heading(dialect)))));
            for entry in &site.index_entries {
                let path = render_index_path_markdown(entry.path(), dialect, context, scope);
                let rest = match entry.as_data() {
                    data!(CllIndexEntry::Located { section_ids, .. }) => {
                        let refs = scope.join(
                            section_ids
                                .iter()
                                .map(|section_id| {
                                    site.sections_by_id.get(section_id).expect(
                                        "CllSite invariant guarantees index entry section ids resolve",
                                    )
                                })
                                .map(cll_section_index_label),
                            ", ",
                        );
                        render::dialect_text_in_scope(&refs, dialect, scope).into_owned()
                    }
                    data!(CllIndexEntry::See { target, .. }) => scope.format(format_args!(
                        "see {}",
                        render_index_path_markdown(target, dialect, context, scope)
                    )),
                };
                output.push_str(&scope.format(format_args!("- **{path}**: {rest}\n")));
            }
            output.into_piece()
        }
    }
}

/// The terms of an index path in HTML, joined by `; `, each with its own
/// language. A term is Lojban only by its own language, as on the web.
#[requires(true)]
#[ensures(true)]
fn render_index_path_html(
    site: &CllSite,
    path: &CllIndexPath,
    link_mode: CllLinkRenderMode,
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
) -> String {
    scope.join(
        path.terms.iter().map(|term| {
            let body = render::render_inlines_html(
                site,
                &term.inlines,
                link_mode,
                context.with_scope(CllLanguageScope::OUTSIDE.within(term.language.as_ref())),
                scope,
            );
            match &term.language {
                Some(language) => scope.format(format_args!(
                    "<span{}>{body}</span>",
                    render::render_optional_lang(Some(language), scope)
                )),
                None => body,
            }
        }),
        "; ",
    )
}

/// The terms of an index path in Markdown, joined by `; `.
#[requires(true)]
#[ensures(true)]
fn render_index_path_markdown(
    path: &CllIndexPath,
    dialect: CllMarkdownDialect,
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
) -> String {
    scope.join(
        path.terms.iter().map(|term| {
            render::render_inlines_markdown(
                &term.inlines,
                dialect,
                render::InlinePosition::MidLine,
                context.with_scope(CllLanguageScope::OUTSIDE.within(term.language.as_ref())),
                scope,
            )
        }),
        "; ",
    )
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn render_section_in_scope(
    site: &CllSite,
    section: &CllSection,
    target: CllRenderTarget,
    orthography: LojbanOrthography,
    scope: &jbotci_budget::TextScope,
) -> String {
    let context = CllTextContext::new(orthography);
    match target {
        CllRenderTarget::Html(link_mode) => {
            let mut output = scope.buffer();
            output.push_str(
                "<article class=\"cll-section-content\"><div class=\"cll-section-heading\"><h1>",
            );
            if let Some(number) = section.number {
                output.push_str(&escape_html_in_scope(
                    &scope.format(format_args!("{number}. ")),
                    &scope,
                ));
            }
            output.push_str(&render::render_inlines_html(
                site,
                &section.title_inlines,
                link_mode,
                context,
                scope,
            ));
            output.push_str("</h1>");
            if link_mode == CllLinkRenderMode::Web
                && let Some(parse_href) = chrestomathy_section_parse_href(site, section)
            {
                output.push_str(
                    "<a class=\"cll-parse-example cll-parse-section spa-cll-link spa-cll-link-parse\" href=\"",
                );
                output.push_str(&escape_html_in_scope(&parse_href, &scope));
                output.push_str("\">Parse</a>");
            }
            output.push_str("</div>");
            let prelude_blocks = cll_section_prelude_blocks(site, section);
            if !prelude_blocks.is_empty() {
                output.push_str("<div class=\"cll-chapter-prelude\">");
                for block in prelude_blocks {
                    output.push_str(&render::render_block_html_in_scope(
                        site, block, link_mode, context, scope,
                    ));
                }
                output.push_str("</div>");
            }
            for block in &section.blocks {
                output.push_str(&render::render_block_html_in_scope(
                    site, block, link_mode, context, scope,
                ));
            }
            output.push_str("</article>\n");
            output.into_piece()
        }
        CllRenderTarget::Markdown(dialect) => {
            let number = match section.number {
                Some(number) => scope.format(format_args!("{number}. ")),
                None => String::new(),
            };
            let mut output = scope.buffer_with(
                &(scope.format(format_args!(
                    "{} {}{}\n\n",
                    top_heading(dialect),
                    render::dialect_text_in_scope(&number, dialect, &scope),
                    render::render_inlines_markdown(
                        &section.title_inlines,
                        dialect,
                        render::InlinePosition::MidLine,
                        context,
                        scope
                    )
                ))),
            );
            for block in cll_section_prelude_blocks(site, section) {
                render::render_block_markdown_to(site, block, &mut output, 0, dialect, context);
            }
            for block in &section.blocks {
                render::render_block_markdown_to(site, block, &mut output, 0, dialect, context);
            }
            output.into_piece()
        }
    }
}

#[requires(true)]
#[ensures(scope.is_exceeded() || !ret.is_empty())]
pub(crate) fn render_example_in_scope(
    site: &CllSite,
    example: &CllExample,
    target: CllRenderTarget,
    orthography: LojbanOrthography,
    scope: &jbotci_budget::TextScope,
) -> String {
    render_example_in_context(
        site,
        example,
        target,
        CllTextContext::new(orthography),
        scope,
    )
}

/// An example in `context`, the context of the place that shows it. An
/// example inside a Lojban table cell is in that cell's language, as on the
/// web.
#[requires(true)]
#[ensures(scope.is_exceeded() || !ret.is_empty())]
pub(crate) fn render_example_in_context(
    site: &CllSite,
    example: &CllExample,
    target: CllRenderTarget,
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
) -> String {
    match target {
        CllRenderTarget::Html(link_mode) => {
            let mut output = scope.buffer_with(&(scope.format(format_args!(
                "<figure id=\"{}\" class=\"cll-example\"><figcaption class=\"cll-example-head\"><span class=\"cll-example-title\">{}</span>",
                escape_html_in_scope(&example.anchor_id, &scope),
                escape_html_in_scope(&example.label, &scope)
            ))));
            if link_mode == CllLinkRenderMode::Web
                && let Some(parse_href) = &example.parse_href
            {
                output.push_str(
                    "<a class=\"cll-parse-example spa-cll-link spa-cll-link-parse\" href=\"",
                );
                output.push_str(&escape_html_in_scope(parse_href, &scope));
                output.push_str("\">Parse</a>");
            }
            output.push_str("</figcaption>");
            for block in &example.blocks {
                output.push_str(&render::render_block_html_in_scope(
                    site, block, link_mode, context, scope,
                ));
            }
            output.push_str("</figure>\n");
            output.into_piece()
        }
        CllRenderTarget::Markdown(dialect) => {
            let mut output = scope.buffer();
            render::render_example_markdown_to(site, example, &mut output, dialect, context);
            output.into_piece()
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn render_search_output_in_scope(
    output: &CuktaSearchOutput,
    target: CllRenderTarget,
    scope: &jbotci_budget::TextScope,
) -> String {
    match target {
        CllRenderTarget::Html(_) => {
            let mut rendered = scope.buffer_with(&("<section class=\"cll-search-results\">"));
            if let Some(message) = &output.message {
                rendered.push_str("<p>");
                rendered.push_str(&escape_html_in_scope(message, &scope));
                rendered.push_str("</p>");
            }
            for item in &output.matches {
                rendered.push_str("<article class=\"cll-search-result\"><h2>");
                rendered.push_str(&escape_html_in_scope(
                    &scope.format(format_args!("{}. {}", item.rank, item.chunk.label)),
                    &scope,
                ));
                rendered.push_str("</h2><p class=\"cll-search-result-meta\">");
                rendered.push_str(&escape_html_in_scope(
                    search_chunk_kind_label(item.chunk.kind),
                    &scope,
                ));
                rendered.push_str(" in ");
                rendered.push_str(&escape_html_in_scope(
                    &cll_numbered_title(
                        item.chunk.section_number.as_deref(),
                        &item.chunk.section_title,
                    ),
                    &scope,
                ));
                rendered.push_str("</p>");
                let preview =
                    escape_html_in_scope(&truncate_preview(&item.chunk.text, 420), &scope);
                if item.chunk.is_status_note() {
                    rendered.push_str(&render_status_note_html(
                        "",
                        CLL_STATUS_NOTE_PREVIEW_CLASSES,
                        &preview,
                        &scope,
                    ));
                } else {
                    rendered.push_str("<p class=\"cll-search-preview\">");
                    rendered.push_str(&preview);
                    rendered.push_str("</p>");
                }
                rendered.push_str("</article>");
            }
            rendered.push_str("</section>\n");
            rendered.into_piece()
        }
        CllRenderTarget::Markdown(dialect) => {
            let mut rendered = scope.buffer();
            if let Some(message) = &output.message {
                rendered.push_str(&render::dialect_block_text_in_scope(
                    message, dialect, false, &scope,
                ));
                rendered.push_str("\n\n");
            }
            for item in &output.matches {
                let title = scope.format(format_args!("{}. {}", item.rank, item.chunk.label));
                let place = scope.format(format_args!(
                    "{} in {}",
                    search_chunk_kind_label(item.chunk.kind),
                    cll_numbered_title(
                        item.chunk.section_number.as_deref(),
                        &item.chunk.section_title,
                    ),
                ));
                match dialect {
                    CllMarkdownDialect::GitHub => {
                        rendered.push_str(&scope.format(format_args!(
                            "### {}\n\n{}\n\n",
                            render::dialect_text_in_scope(&title, dialect, scope),
                            render::dialect_text_in_scope(&place, dialect, scope)
                        )));
                    }
                    CllMarkdownDialect::Discord => {
                        rendered.push_str(&scope.format(format_args!(
                            "**{}**\n-# {}\n",
                            render::dialect_text_in_scope(&title, dialect, &scope),
                            render::dialect_text_in_scope(&place, dialect, &scope)
                        )));
                    }
                }
                let preview = truncate_preview(&item.chunk.text, 420);
                // A status note writes the preview after its label, in the
                // middle of a line. Any other preview starts a block.
                if item.chunk.is_status_note() {
                    render::push_status_note_markdown(
                        &mut rendered,
                        &render::dialect_text_in_scope(&preview, dialect, &scope),
                    );
                } else {
                    rendered.push_str(&render::dialect_block_text_in_scope(
                        &preview, dialect, false, &scope,
                    ));
                }
                rendered.push_str("\n\n");
            }
            if rendered.is_empty() {
                "No matches found.\n".to_owned()
            } else {
                rendered.into_piece()
            }
        }
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn format_section_display_title(section: &CllSection) -> String {
    cll_numbered_title(section.number, &section.title)
}

/// The compact designation an index or breadcrumb shows for a section: the
/// book's section number where it has one, and the section title where the
/// book designates the whole division by title alone.
#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn cll_section_index_label(section: &CllSection) -> String {
    match section.number {
        Some(number) => number.to_string(),
        None => section.title.clone(),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|title| !title.is_empty()))]
pub fn cll_section_chapter_title(site: &CllSite, section_id: &str) -> Option<String> {
    let section = site.sections_by_id.get(section_id)?;
    site.chapters
        .iter()
        .find(|chapter| chapter.chapter_id == section.chapter_id)
        .map(|chapter| chapter.chapter_title.clone())
}

/// The text of `inlines` in `context`: the plain text, with each text node
/// in the letters that `context` gives it. Table cells in Markdown use it.
#[requires(true)]
#[ensures(true)]
fn inline_text_in_scope(
    inlines: &[CllInline],
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
) -> String {
    inline_text_at_depth(inlines, context, QuoteDepth::OUTSIDE, scope)
}

/// The text of `inlines` in `context` at `quote_depth`, the number of
/// quotations around them.
#[requires(true)]
#[ensures(true)]
fn inline_text_at_depth(
    inlines: &[CllInline],
    context: CllTextContext,
    quote_depth: QuoteDepth,
    scope: &jbotci_budget::TextScope,
) -> String {
    let output = unjoined_inline_text(inlines, context, quote_depth, scope);
    scope.join(split_plain_space(&output), " ")
}

/// The text of `inlines` in `context` with the whitespace of the source. The
/// caller joins the words.
#[requires(true)]
#[ensures(true)]
fn unjoined_inline_text(
    inlines: &[CllInline],
    context: CllTextContext,
    quote_depth: QuoteDepth,
    scope: &jbotci_budget::TextScope,
) -> jbotci_budget::TextBuffer {
    let mut visitor = InlineTextVisitor {
        output: scope.buffer(),
        quote_depth,
        context,
    };
    visitor.visit_inline_run(inlines);
    visitor.output
}

/// The letters of adjacent valsi parts in `context`, with no space added
/// between parts.
#[requires(!parts.is_empty())]
#[ensures(scope.is_exceeded() || !ret.is_empty())]
fn cmavo_parts_text(
    parts: &[CllCmavoWordPart<'_>],
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
) -> String {
    let mut output = scope.buffer();
    for part in parts {
        output.push_str(&context.cmavo_word(part.text));
    }
    output.into_piece()
}

/// The text of one cmavo-list body cell in `context`, a context of the list.
///
/// A word cell keeps a bracketed word as `[word]`. Adjacent valsi parts stay
/// side by side, so `roi` and `nai` read as `roinai`. An ordinary cell uses
/// the same walk as a paragraph, so it keeps the spaces of the source, as in
/// `[ klama ]`.
#[requires(true)]
#[ensures(true)]
fn cmavo_list_cell_text_in_scope(
    cell: &CllCmavoListCell,
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
) -> String {
    if let Some((word, _)) = cell.word_cell().and_then(CllCmavoWordCell::bracket) {
        return scope.format(format_args!("[{}]", context.cmavo_word(word)));
    }
    if let Some(parts) = cell.word_parts() {
        if parts.is_empty() {
            return String::new();
        }
        return cmavo_parts_text(&parts, context, scope);
    }
    inline_text_in_scope(cell.inlines(), context.cmavo_cell(cell), scope)
}

/// Writes the plain text of an inline run. A space stands only where the
/// book has XML whitespace: the import keeps that whitespace in the text
/// inlines and places each separator outside the wrappers (#1401), so the
/// visitor adds no space at an inline boundary. A formula or an emphasis
/// before a comma reads `φ, phi`, as the book prints it.
#[invariant(true)]
struct InlineTextVisitor {
    output: jbotci_budget::TextBuffer,
    quote_depth: QuoteDepth,
    /// The text context of the inline that the visitor reads now.
    context: CllTextContext,
}

impl InlineTextVisitor {
    /// Visits `inlines` in `context`, then returns to the context before.
    #[requires(true)]
    #[ensures(self.context == old(self.context))]
    fn visit_inline_run_in(&mut self, inlines: &[CllInline], context: CllTextContext) {
        let outer = std::mem::replace(&mut self.context, context);
        self.visit_inline_run(inlines);
        self.context = outer;
    }
}

#[contract_trait]
impl CllBlockVisitor for InlineTextVisitor {
    /// An ordinary phrase keeps the surrounding text together, and each
    /// text piece has the letters of its own context.
    #[requires(true)]
    #[ensures(true)]
    fn visit_inline_run(&mut self, inlines: &[CllInline]) {
        let outer = self.context;
        visitor::visit_shown_inline_run_through_spans(
            inlines,
            outer,
            &|kind, _| kind.is_ordinary_role_span(),
            |item| match item.into_data() {
                data!(visitor::ShownRunItem::Text(text)) => self.output.push_str(&text),
                data!(visitor::ShownRunItem::Inline { inline, context }) => {
                    self.context = context;
                    self.visit_inline(inline);
                    self.context = outer;
                }
            },
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_inline(&mut self, inline: &CllInline) {
        match inline {
            CllInline::Text(text) => {
                self.output.push_str(&self.context.display(text));
            }
            CllInline::Code(text) | CllInline::InlineMath { text, .. } => {
                self.output.push_str(text);
            }
            CllInline::Quote { inlines } => {
                // A quotation reads with its marks, the way the book shows
                // it (`crate::quote`). The marks hold the quoted text tight,
                // so the body is built apart, with its spaces already
                // joined, and goes between the marks.
                let body = inline_text_at_depth(
                    inlines,
                    self.context,
                    self.quote_depth.inside(),
                    &self.output.scope(),
                );
                let marks = self.quote_depth.marks();
                self.output.push(marks.open);
                self.output.push_str(&body);
                self.output.push(marks.close);
            }
            CllInline::LanguageSpan {
                kind,
                language,
                inlines,
            } => {
                self.visit_inline_run_in(inlines, self.context.in_span(kind, language.as_ref()));
            }
            CllInline::Link { inlines, kind, .. } => {
                self.visit_inline_run_in(inlines, self.context.in_link(*kind));
            }
            CllInline::Emphasis { inlines, .. }
            | CllInline::CiteTitle { inlines }
            | CllInline::Subscript { inlines }
            | CllInline::Superscript { inlines } => {
                self.visit_inline_run(inlines);
            }
            CllInline::Elidable { shown, inlines, .. } => {
                if inlines.is_empty() {
                    self.output.push_str(&self.context.display(shown));
                } else {
                    self.visit_inline_run(inlines);
                }
            }
            CllInline::Anchor { .. } => {}
            CllInline::Place { place } => {
                // People type `x1` when they search, so the plain form is
                // what search text and embedding input hold.
                self.output.push_str(&place.plain_text());
            }
        }
    }
}

/// The text of `blocks` in `context`, with the spaces of
/// `inline_text_in_scope`. Table cells in Markdown use it.
#[requires(true)]
#[ensures(true)]
fn blocks_text_in_scope(
    site: &CllSite,
    blocks: &[CllBlock],
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
) -> String {
    let output = unjoined_blocks_text(site, blocks, context, scope);
    scope.join(split_plain_space(&output), " ")
}

/// The text of `blocks` in `context`, with a line break after each piece. The
/// caller joins the words.
#[requires(true)]
#[ensures(true)]
fn unjoined_blocks_text(
    site: &CllSite,
    blocks: &[CllBlock],
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
) -> jbotci_budget::TextBuffer {
    let mut visitor = BlockTextVisitor {
        site,
        output: scope.buffer(),
        context,
    };
    visitor.visit_blocks(blocks);
    visitor.output
}

#[invariant(true)]
struct BlockTextVisitor<'site> {
    site: &'site CllSite,
    output: jbotci_budget::TextBuffer,
    /// The text context of the blocks that the visitor reads.
    context: CllTextContext,
}

impl BlockTextVisitor<'_> {
    /// The text of `inlines` in `context`.
    #[requires(true)]
    #[ensures(true)]
    fn push_inlines(&mut self, inlines: &[CllInline], context: CllTextContext) {
        let scope = self.output.scope();
        self.output
            .push_str(&inline_text_in_scope(inlines, context, &scope));
        self.output.push('\n');
    }

    /// A block whose plain text the book already holds, as `text`, and whose
    /// marked-up content is `inlines`. In the Latin orthography the text is
    /// that plain text. Any other orthography writes each text node in its
    /// own context, so it reads the inlines.
    #[requires(true)]
    #[ensures(true)]
    fn push_marked_text(&mut self, text: &str, inlines: &[CllInline], context: CllTextContext) {
        if context.orthography() == LojbanOrthography::Latin {
            self.output.push_str(text);
            self.output.push('\n');
        } else if inlines.is_empty() {
            self.output.push_str(&context.display(text));
            self.output.push('\n');
        } else {
            self.push_inlines(inlines, context);
        }
    }

    /// Visits `blocks` in `context`, then returns to the context before.
    #[requires(true)]
    #[ensures(self.context == old(self.context))]
    fn visit_blocks_in(&mut self, blocks: &[CllBlock], context: CllTextContext) {
        let outer = std::mem::replace(&mut self.context, context);
        self.visit_blocks(blocks);
        self.context = outer;
    }
}

#[contract_trait]
impl CllBlockVisitor for BlockTextVisitor<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn visit_block(&mut self, block: &CllBlock) {
        let context = self.context;
        match block {
            CllBlock::Paragraph {
                language,
                inlines,
                text,
                ..
            } => self.push_marked_text(text, inlines, context.within(language.as_ref())),
            CllBlock::Heading { title, inlines, .. } => {
                self.push_marked_text(title, inlines, context);
            }
            CllBlock::Code { text, .. } | CllBlock::DisplayMath { text, .. } => {
                self.output.push_str(text);
                self.output.push('\n');
            }
            CllBlock::List { items, .. } => {
                for item in items {
                    self.visit_blocks(item);
                    self.output.push('\n');
                }
            }
            CllBlock::Example { example_id } => {
                // Outside Latin, only a GitHub table cell that holds an
                // example reaches this arm. Then it writes the example's
                // lines, the same source as the Latin plain text. The web
                // reader and the HTML and Markdown renderers draw an example
                // from its blocks. The two can differ, but the book has no
                // example in a table cell, so no output shows it. If the book
                // gains one, this arm must follow the blocks, as the web does.
                if let Some(example) = cll_lookup_example(self.site, example_id) {
                    if context.orthography() == LojbanOrthography::Latin {
                        self.output.push_str(&example.plain_text);
                        self.output.push('\n');
                    } else if example.lines.is_empty() {
                        self.visit_blocks(&example.blocks);
                    } else {
                        // The plain text of an example is its lines, as the
                        // book prints them.
                        for line in &example.lines {
                            self.output
                                .push_str(&line.display_text_in(context.orthography()));
                            self.output.push('\n');
                        }
                    }
                }
            }
            CllBlock::Table {
                caption,
                header_rows,
                body_rows,
                ..
            } => {
                if let Some(caption) = caption {
                    self.push_inlines(caption, context);
                }
                for row in header_rows.iter().chain(body_rows.iter()) {
                    for cell in row {
                        self.visit_blocks_in(&cell.blocks, context.within(cell.language.as_ref()));
                        self.output.push('\n');
                    }
                }
            }
            CllBlock::SimpleListTable { rows, .. } => {
                for row in rows {
                    for cell in row.iter().flatten() {
                        self.push_inlines(cell, context);
                    }
                }
            }
            CllBlock::VariableList { entries, .. } => {
                for entry in entries {
                    self.push_inlines(&entry.term, context);
                    self.visit_blocks(&entry.blocks);
                    self.output.push('\n');
                }
            }
            CllBlock::Media { alt, .. } => {
                self.output.push_str(alt);
                self.output.push('\n');
            }
            CllBlock::Rule { term, body, .. } => {
                self.output.push_str(term);
                self.output.push('\n');
                self.visit_blocks(body);
            }
            CllBlock::BlockQuote { blocks, .. } => {
                self.visit_blocks(blocks);
                self.output.push('\n');
            }
            CllBlock::Definition { body, .. } | CllBlock::GrammarTemplate { body, .. } => {
                self.push_inlines(body, context);
            }
            CllBlock::InterlinearGloss { lines, .. } => {
                for line in lines {
                    match line {
                        CllInterlinearLine::Row { row } => {
                            let (row, row_context) = row.for_render(context);
                            for cell in &row.cells {
                                self.push_inlines(cell, row_context);
                            }
                        }
                        CllInterlinearLine::Note { note } => {
                            self.push_inlines(
                                &note.inlines,
                                context.with_scope(CllLanguageScope::OUTSIDE),
                            );
                        }
                    }
                }
            }
            CllBlock::CmavoList {
                titles,
                headers,
                rows,
                ..
            } => {
                for line in titles {
                    self.push_inlines(line, context);
                }
                let column_count = headers
                    .len()
                    .max(rows.iter().map(Vec::len).max().unwrap_or(0));
                for index in 0..column_count {
                    if let Some(header) = headers.get(index) {
                        self.push_inlines(header, context);
                    } else {
                        self.output
                            .push_str(cmavo_list_plain_text_column_label(index));
                        self.output.push('\n');
                    }
                }
                let scope = self.output.scope();
                for row in rows {
                    for cell in row {
                        self.output
                            .push_str(&cmavo_list_cell_text_in_scope(cell, context, &scope));
                        self.output.push('\n');
                    }
                }
            }
            CllBlock::Lojbanization { lines, .. } => {
                for line in lines {
                    self.push_inlines(
                        &line.body,
                        context.with_scope(CllLanguageScope::lojban_if(line.kind.is_lojban())),
                    );
                    if let Some(comment) = &line.comment {
                        self.push_inlines(
                            &comment.inlines,
                            context.with_scope(CllLanguageScope::of_line_comment(comment)),
                        );
                    }
                }
            }
            CllBlock::LujvoMaking { parts, .. } => {
                for part in parts {
                    self.push_inlines(
                        &part.body,
                        context.with_scope(CllLanguageScope::lojban_if(part.kind.is_lojban())),
                    );
                    if let Some(comment) = &part.comment {
                        self.push_inlines(
                            &comment.inlines,
                            context.with_scope(CllLanguageScope::of_line_comment(comment)),
                        );
                    }
                }
            }
            CllBlock::Ebnf { entries, .. } => {
                for entry in entries {
                    self.output.push_str(&entry.rule_name);
                    self.output.push('\n');
                    for token in &entry.rhs {
                        self.output.push_str(&ebnf_token_plain_text(token));
                    }
                    self.output.push('\n');
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn cmavo_list_plain_text_column_label(index: usize) -> &'static str {
    match index {
        0 => "cmavo",
        1 => "selma'o",
        2 => "description",
        _ => "",
    }
}

#[requires(true)]
#[ensures(true)]
fn ebnf_token_plain_text(token: &CllEbnfToken) -> String {
    match token {
        CllEbnfToken::Text { body }
        | CllEbnfToken::Operator { body }
        | CllEbnfToken::Hash { body }
        | CllEbnfToken::Terminal { body, .. }
        | CllEbnfToken::ElidableTerminator { body, .. }
        | CllEbnfToken::Nonterminal { body, .. } => body.clone(),
    }
}

#[requires(true)]
#[ensures(true)]
fn escape_html(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    escape_html_into(&mut output, input);
    output
}

#[requires(true)]
#[ensures(true)]
fn escape_html_into(output: &mut String, input: &str) {
    for ch in input.chars() {
        match ch {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            _ => output.push(ch),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::num::{NonZeroU16, NonZeroUsize};

    use super::*;
    #[allow(unused_imports)]
    use bityzba::{contract_trait, ensures, invariant, new, requires};
    use jbotci_morphology::segment_words_with_modifiers;
    use jbotci_syntax::{ParseOptions, parse_syntax_tree_with_options};
    use sha2::{Digest, Sha256};

    /// The vendored records are the authority for the book's identity, so the
    /// reported edition has to be exactly what they parse to — checked through
    /// the same parser the build used, not through substring matches that would
    /// bake in the current quoting style.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn edition_is_taken_from_the_vendored_sources() {
        const ENV_NAME: &str = "vendor/cll/.env";
        const PIN_NAME: &str = "vendor/cll.VENDORED_FROM";
        let vendored_env = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../vendor/cll/.env"
        ));
        let vendored_pin = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../vendor/cll.VENDORED_FROM"
        ));
        // The separators are literal tokens: `.env` records are written
        // `KEY=VALUE` and the pin record `key: value`, and the space after the
        // colon is part of the separator rather than padding to discard.
        let env = vendor_metadata::parse_key_value_file(vendored_env, "=", ENV_NAME)
            .expect("the vendored .env should parse");
        let pin = vendor_metadata::parse_key_value_file(vendored_pin, ": ", PIN_NAME)
            .expect("the vendored pin record should parse");
        let field = |fields: &[(String, String)], key: &str, source: &str| {
            vendor_metadata::required_field(fields, key, source)
                .expect("required vendored field")
                .to_owned()
        };
        let edition = cll_edition();

        assert_eq!(edition.title, field(&env, "TITLE", ENV_NAME));
        assert_eq!(edition.version, field(&env, "VERSION", ENV_NAME));
        assert_eq!(edition.publisher, field(&env, "PUBLISHER", ENV_NAME));
        assert_eq!(edition.upstream_url, field(&pin, "upstream-url", PIN_NAME));
        assert_eq!(edition.release_tag, field(&pin, "release-tag", PIN_NAME));
        assert_eq!(edition.commit, field(&pin, "commit", PIN_NAME));
        assert!(
            vendor_metadata::check_version_matches_release_tag(
                &edition.version,
                &edition.release_tag,
            )
            .is_ok()
        );
        assert_eq!(
            embedded_cll_site()
                .expect("embedded CLL should load")
                .metadata
                .edition,
            *edition,
        );
    }

    /// The vendored records fix the reported edition, so the parser must refuse
    /// every shape it does not actually interpret rather than guess.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vendored_metadata_parser_rejects_uninterpreted_shapes() {
        let parse = |text: &str| vendor_metadata::parse_key_value_file(text, "=", "test");

        assert!(parse("A=one\n# comment\n\nB=two\r\n").is_ok());
        assert!(parse("A=one\nA=two\n").is_err(), "duplicate key");
        assert!(parse("A='one'\n").is_err(), "single-quoted value");
        assert!(parse("A=\"one\n").is_err(), "unterminated quote");
        assert!(parse("A=one # trailing\n").is_err(), "inline comment");
        assert!(parse("A=one\\ntwo\n").is_err(), "backslash escape");
        assert!(parse("A=\n").is_err(), "empty value");
        assert!(parse("A=\"   \"\n").is_err(), "quoted whitespace value");
        assert!(parse("export A=one\n").is_err(), "unsupported key syntax");
        assert!(parse("no separator here\n").is_err(), "missing separator");
        // Whitespace adjoining the separator is not padding to be discarded: a
        // record spelled any way but exactly `KEY=VALUE` is one this module
        // does not interpret, so it is an error rather than a normalization.
        assert!(parse("A =one\n").is_err(), "padded key");
        assert!(parse("A= one\n").is_err(), "value padded before");
        assert!(parse("A=one \n").is_err(), "value padded after");
        assert!(parse("A= \"one\"\n").is_err(), "padded quoted value");
        assert!(parse("  A=one\n").is_err(), "indented record");
        assert_eq!(
            parse("A=\"one\"\nB=two\n")
                .expect("canonical values")
                .into_iter()
                .map(|(_, value)| value)
                .collect::<Vec<_>>(),
            vec!["one".to_owned(), "two".to_owned()],
        );

        // The pin record's separator carries its own space, so the same rules
        // apply to the spelling that file actually uses.
        let parse_pin = |text: &str| vendor_metadata::parse_key_value_file(text, ": ", "test");
        assert_eq!(
            parse_pin("upstream-url: https://example.invalid/cll\n")
                .expect("the pin spelling should parse")
                .into_iter()
                .map(|(key, value)| (key, value))
                .collect::<Vec<_>>(),
            vec![(
                "upstream-url".to_owned(),
                "https://example.invalid/cll".to_owned(),
            )],
        );
        assert!(
            parse_pin("commit:abc\n").is_err(),
            "separator space missing"
        );
        assert!(parse_pin("commit:  abc\n").is_err(), "value padded before");
    }

    /// The pin record and the book's own version must name the same release in
    /// the exact documented shape.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn edition_version_must_match_the_pinned_release_tag_exactly() {
        let check = vendor_metadata::check_version_matches_release_tag;

        assert!(check("cabjbo-1.5.0", "v1.5.0").is_ok());
        assert!(check("cabjbo-1.5.0+dev", "v1.5.0").is_ok());
        assert!(check("cabjbo-1.5.1+dev", "v1.5.0").is_err());
        assert!(check("cabjbo-1.5.1", "v1.5.1").is_ok());
        // The check does not name the edition. Releases before 1.5.0 used the
        // prefix `colojban`, and they still match their own tags.
        assert!(check("colojban-1.3.7", "v1.3.7").is_ok());
        assert!(check("1.5.0", "v1.5.0").is_err(), "no edition prefix");
        assert!(check("cabjbo-1.5.0", "1.5.0").is_err(), "tag without v");
        assert!(check("-1.5.0", "v1.5.0").is_err(), "empty edition prefix");
        assert!(check("cabjbo1.5.0", "v1.5.0").is_err(), "missing hyphen");
        assert!(check("cabjbo-1.5.0", "v1.5.1").is_err(), "version drift");
        assert!(check("cabjbo-1.5.0", "v").is_err(), "empty tag version");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn edition_lineage_ends_at_the_vendored_edition() {
        let edition = cll_edition();
        let lineage = edition.lineage();

        for ancestor in &edition.ancestry {
            assert!(lineage.contains(&ancestor.title));
            assert!(lineage.contains(&ancestor.version));
        }
        assert!(lineage.ends_with(&edition.version));
        assert!(!edition.display_title().is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn paragraph_roles_separate_status_notes_from_presentation() {
        let status_note = CllParagraphRole::parse("status-note", Some("status:de-facto"))
            .expect("role should parse")
            .expect("a status note");
        let indent = CllParagraphRole::parse("indent", None)
            .expect("role should parse")
            .expect("a presentation role");

        assert!(status_note.is_status_note());
        assert_eq!(status_note.presentation_name(), None);
        assert_eq!(
            status_note
                .status_condition()
                .map(|condition| condition.status),
            Some(CllRuleStatus::DeFacto)
        );
        assert!(!indent.is_status_note());
        assert_eq!(indent.presentation_name(), Some("indent"));
        assert_eq!(CllParagraphRole::parse("   ", None), Ok(None));
        // A status note must say what it records.
        assert!(CllParagraphRole::parse("status-note", None).is_err());
        assert!(CllParagraphRole::parse("status-note", Some("status:bogus")).is_err());
    }

    /// Counts `<para role="status-note">` elements in the embedded chapter XML.
    /// This is the source-side oracle for the import: it is derived from the
    /// vendored text itself, so a newer vendored edition moves it automatically
    /// instead of leaving a hardcoded release count behind.
    #[requires(true)]
    #[ensures(true)]
    fn source_status_note_count() -> usize {
        let mut total = 0;
        for (source_path, _chapter_number, compressed) in EMBEDDED_CLL_CHAPTERS {
            let xml = decode_chapter_xml(compressed).expect("embedded chapter should decode");
            let xml = sanitize_xml_entities(&xml);
            let document = Document::parse(&xml)
                .unwrap_or_else(|error| panic!("{source_path} should parse: {error}"));
            total += document
                .descendants()
                .filter(|node| {
                    node.is_element()
                        && node.has_tag_name("para")
                        && node.attribute("role").is_some_and(|role| {
                            crate::xml_space::trim_xml_space(role)
                                .eq_ignore_ascii_case("status-note")
                        })
                })
                .count();
        }
        total
    }

    /// Counts typed status-note designations anywhere in a block tree, so
    /// notes nested in lists, tables, block quotes, or admonitions are counted
    /// the same as top-level ones.
    #[invariant(true)]
    struct StatusNoteCountVisitor {
        count: usize,
    }

    #[contract_trait]
    impl CllBlockVisitor for StatusNoteCountVisitor {
        #[requires(true)]
        #[ensures(true)]
        fn visit_block(&mut self, block: &CllBlock) {
            if let CllBlock::Paragraph {
                role: Some(role), ..
            } = block
                && role.is_status_note()
            {
                self.count += 1;
            }
            walk_block(self, block);
        }
    }

    /// The status notes are the vendored edition's headline feature, so every
    /// one of them has to survive import as a typed designation rather than as
    /// prose — not merely one of them.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_source_status_note_is_imported_as_a_typed_designation() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let mut visitor = StatusNoteCountVisitor { count: 0 };
        for chapter in &site.chapters {
            visitor.visit_blocks(&chapter.prelude_blocks);
        }
        for section in site.sections_by_id.values() {
            visitor.visit_blocks(&section.blocks);
        }
        // Example bodies are reached by id from the blocks above rather than by
        // descent, so they are walked separately.
        for example in site.examples_by_id.values() {
            visitor.visit_blocks(&example.blocks);
        }

        let source_count = source_status_note_count();
        assert!(source_count > 0, "the vendored edition marks moved rules");
        // Exact equality, not a floor: a `<para role="status-note">` that wraps
        // a block child would import as several paragraphs sharing the role,
        // which is worth noticing rather than silently accepting.
        assert_eq!(
            visitor.count, source_count,
            "every source status note should import as exactly one typed designation"
        );
    }

    /// Records each link that holds another link, and the target of each
    /// link into the book.
    #[invariant(true)]
    struct LinkShapeVisitor {
        nested: Vec<String>,
        book_targets: Vec<String>,
    }

    #[contract_trait]
    impl CllBlockVisitor for LinkShapeVisitor {
        #[requires(true)]
        #[ensures(true)]
        fn visit_inline(&mut self, inline: &CllInline) {
            if crate::import::inline_nests_link(inline) {
                self.nested.push(format!("{inline:?}"));
            }
            if let CllInline::Link {
                target,
                kind: CllLinkKind::Section | CllLinkKind::Example,
                ..
            } = inline
            {
                self.book_targets.push(target.clone());
            }
            visitor::walk_inline(self, inline);
        }
    }

    /// Every inline of the book: the chapter preludes, the section titles
    /// and blocks, the example bodies and the index terms.
    #[requires(true)]
    #[ensures(true)]
    fn visit_every_inline(site: &CllSite, visitor: &mut impl CllBlockVisitor) {
        for chapter in &site.chapters {
            visitor.visit_blocks(&chapter.prelude_blocks);
        }
        for section in site.sections_by_id.values() {
            visitor.visit_inline_run(&section.title_inlines);
            visitor.visit_blocks(&section.blocks);
        }
        for example in site.examples_by_id.values() {
            visitor.visit_blocks(&example.blocks);
        }
        for entry in &site.index_entries {
            for term in &entry.path().terms {
                visitor.visit_inline_run(&term.inlines);
            }
        }
    }

    /// No link in the book holds another link. HTML cannot nest links, so a
    /// reader could not reach one of the two destinations.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn no_link_in_the_book_holds_another_link() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let mut visitor = LinkShapeVisitor {
            nested: Vec::new(),
            book_targets: Vec::new(),
        };
        visit_every_inline(site, &mut visitor);
        assert_eq!(visitor.nested, Vec::<String>::new());
        // Both renderers draw a `see` target inside a link to its entry, so a
        // target term must hold no link of its own.
        let linked_see_targets = site
            .index_entries
            .iter()
            .filter_map(|entry| match entry.as_data() {
                data!(CllIndexEntry::See { target, .. }) => Some(target),
                _ => None,
            })
            .filter(|target| {
                target
                    .terms
                    .iter()
                    .any(|term| term.inlines.iter().any(crate::import::inline_holds_link))
            })
            .collect::<Vec<_>>();
        assert_eq!(linked_see_targets, Vec::<&CllIndexPath>::new());
        // Each link into the book reaches a section, not a bare fragment.
        let unresolved = visitor
            .book_targets
            .iter()
            .filter(|target| {
                !cll_link_href(site, CllLinkKind::Section, target).starts_with("section/")
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(unresolved, BTreeSet::new());
    }

    /// The `<td>` of a rendered page that holds `needle`.
    #[requires(!needle.is_empty())]
    #[ensures(ret.starts_with("<td") && ret.ends_with("</td>"))]
    fn table_cell_with<'a>(html: &'a str, needle: &str) -> &'a str {
        let at = html.find(needle).expect("the page holds the cell text");
        let start = html[..at].rfind("<td").expect("the text sits in a cell");
        let end = at + html[at..].find("</td>").expect("the cell closes") + "</td>".len();
        &html[start..end]
    }

    /// The text of `html` without its tags.
    #[requires(true)]
    #[ensures(!ret.contains('<'))]
    fn html_text(html: &str) -> String {
        let mut text = String::new();
        let mut in_tag = false;
        for character in html.chars() {
            match character {
                '<' => in_tag = true,
                '>' => in_tag = false,
                character if !in_tag => text.push(character),
                _ => {}
            }
        }
        text
    }

    /// The deepest nesting of `<a>` elements in `html`.
    #[requires(true)]
    #[ensures(true)]
    fn link_depth(html: &str) -> usize {
        let (mut depth, mut deepest) = (0usize, 0usize);
        let mut rest = html;
        while let Some(at) = rest.find("<a ").into_iter().chain(rest.find("</a>")).min() {
            if rest[at..].starts_with("</a>") {
                depth -= 1;
            } else {
                depth += 1;
                deepest = deepest.max(depth);
            }
            rest = &rest[at + 3..];
        }
        deepest
    }

    /// In the summary of constructs, `pe'e + jek` and `pe'e + joik` link to
    /// their sections, and the cited `pe'e` in each links to the dictionary.
    /// The two links sit side by side, so a reader can follow either one.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_cited_form_inside_a_section_link_keeps_both_links() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let section = cll_lookup_section(site, "section-constructs-summary")
            .expect("the summary of constructs exists");
        let web = render_section(
            site,
            section,
            CllRenderTarget::Html(CllLinkRenderMode::Web),
            LojbanOrthography::Latin,
        );
        for (label, section_id) in [
            ("+ jek", "section-termsets"),
            ("+ joik", "section-non-logical-continued"),
        ] {
            let cell = table_cell_with(&web, &format!(">{label}</a>"));
            assert_eq!(
                cell,
                format!(
                    "<td><p class=\"cll-para\"><span class=\"cll-phrase cited-form\" lang=\"jbo\">\
                     <a href=\"../vlacku/pe'e\" class=\"spa-cll-link spa-cll-link-dictionary\">pe'e</a>\
                     </span> <a href=\"section/{section_id}\" class=\"spa-cll-link spa-cll-link-section\">\
                     {label}</a></p></td>"
                )
            );
            assert_eq!(html_text(cell), format!("pe'e {label}"));
            assert_eq!(link_depth(cell), 1);
        }
        // The neighbouring `gek` cell of the same row stays one section link.
        let row = &web[web.find(">+ jek</a>").expect("the termsets row")..];
        assert_eq!(
            table_cell_with(row, ">gek</a>"),
            "<td><p class=\"cll-para\"><a href=\"section/section-termsets\" \
             class=\"spa-cll-link spa-cll-link-section\">gek</a></p></td>"
        );
        assert_eq!(link_depth(&web), 1);
    }

    /// An ordinary cmavo-list cell keeps its own language, such as `en` on a
    /// `pseudo-cmavo` cell, in both HTML paths.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ordinary_cmavo_cells_keep_their_own_language() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        for (section_id, cited) in [
            ("section-tense-selmaho-summary", "roi"),
            ("section-tense-selmaho-summary", "re'u"),
            ("section-vocative-scales", "mi"),
        ] {
            let section = cll_lookup_section(site, section_id).expect("the section exists");
            for mode in [CllLinkRenderMode::Web, CllLinkRenderMode::Plain] {
                let html = render_section(
                    site,
                    section,
                    CllRenderTarget::Html(mode),
                    LojbanOrthography::Latin,
                );
                let found = html.match_indices("<td lang=\"en\">").any(|(start, _)| {
                    let cell = &html[start..];
                    cell[..cell.find("</td>").expect("the cell closes")]
                        .contains(&format!(">{cited}<"))
                });
                assert!(found, "{section_id} {cited} {mode:?}");
            }
        }
    }

    /// A section heading shows the title as the book marks it up: a cited form
    /// keeps its role, its language and its dictionary link, and Discord sets
    /// it in italics. The plain title stays a plain label.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn section_headings_keep_cited_forms() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let cited = |word: &str, web: bool| {
            let body = if web {
                format!(
                    "<a href=\"../vlacku/{word}\" class=\"spa-cll-link spa-cll-link-dictionary\">{word}</a>"
                )
            } else {
                word.to_owned()
            };
            format!("<span class=\"cll-phrase cited-form\" lang=\"jbo\">{body}</span>")
        };
        let heading = |anchor: &str, target: CllRenderTarget| {
            let section_id = &site.anchors_by_id[anchor].section_id;
            let rendered = render_section(
                site,
                &site.sections_by_id[section_id],
                target,
                LojbanOrthography::Latin,
            );
            match target {
                CllRenderTarget::Html(_) => {
                    let start = rendered.find("<h1>").expect("a heading") + "<h1>".len();
                    let end = rendered.find("</h1>").expect("a closed heading");
                    rendered[start..end].to_owned()
                }
                CllRenderTarget::Markdown(_) => {
                    rendered.lines().next().expect("a heading line").to_owned()
                }
            }
        };
        let web = CllRenderTarget::Html(CllLinkRenderMode::Web);
        let plain = CllRenderTarget::Html(CllLinkRenderMode::Plain);
        let github = CllRenderTarget::Markdown(CllMarkdownDialect::GitHub);
        let discord = CllRenderTarget::Markdown(CllMarkdownDialect::Discord);

        // One citation in 7.2.
        for (target, web_links) in [(web, true), (plain, false)] {
            assert_eq!(
                heading("c7s2", target),
                format!(
                    "7.2. Personal pro-sumti: the {}-series",
                    cited("mi", web_links)
                )
            );
        }
        assert_eq!(
            heading("c7s2", github),
            "# 7.2. Personal pro-sumti: the mi-series"
        );
        assert_eq!(
            heading("c7s2", discord),
            "## 7.2. Personal pro-sumti\\: the *mi*-series"
        );

        // Two citations in one title.
        let section_id = &site.anchors_by_id["c22s6"].section_id;
        let number = site.sections_by_id[section_id]
            .number
            .expect("a numbered section")
            .to_string();
        for (target, web_links) in [(web, true), (plain, false)] {
            assert_eq!(
                heading("c22s6", target),
                format!(
                    "{number}. Short words for common meanings: {} and {}",
                    cited("tcekitau", web_links),
                    cited("jboponei", web_links)
                )
            );
        }
        assert_eq!(
            heading("c22s6", github),
            format!("# {number}. Short words for common meanings: tcekitau and jboponei")
        );

        // An appendix title has no number.
        for (target, web_links) in [(web, true), (plain, false)] {
            assert_eq!(
                heading("a03-gadri", target),
                format!("The article system ({})", cited("xorlo", web_links))
            );
        }
        assert_eq!(heading("a03-gadri", github), "# The article system (xorlo)");
        assert_eq!(
            heading("a03-gadri", discord),
            "## The article system \\(*xorlo*\\)"
        );

        // Navigation keeps the plain label.
        let section_id = &site.anchors_by_id["c7s2"].section_id;
        let section = &site.sections_by_id[section_id];
        assert!(!section.title.contains('<'));
        assert_eq!(
            site.anchors_by_id["c7s2"].label,
            format_section_display_title(section)
        );
    }

    /// A status note must be visually set off wherever it is rendered, in every
    /// transport, including the ones that carry no stylesheet.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn status_notes_render_distinctly_in_sections() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let section = site
            .sections_by_id
            .values()
            .find(|section| {
                section.blocks.iter().any(|block| {
                    matches!(
                        block,
                        CllBlock::Paragraph { role: Some(role), .. } if role.is_status_note()
                    )
                })
            })
            .expect("some section teaches a rule that carries a status note");

        let markdown = render_section(
            site,
            section,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
            LojbanOrthography::Latin,
        );
        let html = render_section(
            site,
            section,
            CllRenderTarget::Html(CllLinkRenderMode::Web),
            LojbanOrthography::Latin,
        );

        assert!(markdown.contains(&format!("> **{CLL_STATUS_NOTE_LABEL}.** ")));
        assert!(html.contains("<aside"));
        assert!(html.contains("class=\"cll-para cll-status-note\""));
        assert!(html.contains(&format!(
            "<span class=\"cll-status-note-label\">{CLL_STATUS_NOTE_LABEL}</span>"
        )));
        assert!(!html.contains("cll-para-status-note"));
    }

    /// Search is `cukta`'s default query path, so a status-note hit has to keep
    /// its designation through the search projection and be set off in the
    /// rendered results exactly as it is when its section is read.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn status_note_search_hits_keep_and_render_their_designation() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let status_note_chunks = cll_search_all_chunks(site)
            .iter()
            .filter(|chunk| {
                chunk
                    .role
                    .as_ref()
                    .is_some_and(CllParagraphRole::is_status_note)
            })
            .collect::<Vec<_>>();
        assert!(
            !status_note_chunks.is_empty(),
            "long status notes should be searchable paragraph chunks"
        );
        assert!(
            status_note_chunks
                .iter()
                .all(|chunk| chunk.kind == CllSearchChunkKind::Paragraph),
            "only paragraph chunks can carry a paragraph designation"
        );

        let output = CuktaSearchOutput {
            mode: CuktaSearchMode::Word,
            query: "test".to_owned(),
            count: 1,
            matches: vec![CllSearchMatch {
                chunk_index: 0,
                rank: 1,
                similarity: Some(0.5),
                chunk: (*status_note_chunks[0]).clone(),
            }],
            message: None,
            has_more: false,
        };

        let markdown = render_search_output(
            &output,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
        );
        let html = render_search_output(&output, CllRenderTarget::Html(CllLinkRenderMode::Plain));

        assert!(markdown.contains(&format!("> **{CLL_STATUS_NOTE_LABEL}.** ")));
        for (target, expected) in [
            (
                CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
                &markdown,
            ),
            (CllRenderTarget::Html(CllLinkRenderMode::Plain), &html),
        ] {
            let exact = jbotci_budget::ByteLimit::new(expected.len()).unwrap();
            assert_eq!(
                render_search_output_with_limit(&output, target, exact).unwrap(),
                *expected,
            );
            let small = jbotci_budget::ByteLimit::new(16).unwrap();
            assert!(matches!(
                render_search_output_with_limit(&output, target, small),
                Err(CllError::OutputLimit { .. }),
            ));
        }

        assert!(html.contains("class=\"cll-search-preview cll-status-note\""));
        assert!(html.contains(&format!(
            "<span class=\"cll-status-note-label\">{CLL_STATUS_NOTE_LABEL}</span>"
        )));
    }

    /// Every section of the book in both Markdown dialects reports a limit
    /// that cuts the output at its start, in its middle or before its last
    /// byte. The cut can fall inside the literal text at a block start. The
    /// budget also counts nested buffers and their capacity, so a limit of
    /// exactly the output length does not always fit, and this test does not
    /// ask for it.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_book_section_reports_a_markdown_output_limit() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        for section in site.sections_by_id.values() {
            for dialect in [CllMarkdownDialect::GitHub, CllMarkdownDialect::Discord] {
                let target = CllRenderTarget::Markdown(dialect);
                let full = render_section(site, section, target, LojbanOrthography::Latin);
                for limit in [1, full.len() / 2, full.len() - 1] {
                    let limit = jbotci_budget::ByteLimit::new(limit).unwrap();
                    assert!(
                        matches!(
                            render_section_with_limit(
                                site,
                                section,
                                target,
                                LojbanOrthography::Latin,
                                limit
                            ),
                            Err(CllError::OutputLimit { .. })
                        ),
                        "{} at {limit:?}",
                        section.section_id
                    );
                }
            }
        }
    }

    /// An ordinary paragraph hit must not pick up the rule-status treatment.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ordinary_search_hits_are_not_labelled_as_status_notes() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let plain_chunk = cll_search_all_chunks(site)
            .iter()
            .find(|chunk| {
                chunk.kind == CllSearchChunkKind::Paragraph
                    && !chunk
                        .role
                        .as_ref()
                        .is_some_and(CllParagraphRole::is_status_note)
            })
            .expect("the corpus has ordinary paragraph chunks");

        let output = CuktaSearchOutput {
            mode: CuktaSearchMode::Word,
            query: "test".to_owned(),
            count: 1,
            matches: vec![CllSearchMatch {
                chunk_index: 0,
                rank: 1,
                similarity: None,
                chunk: plain_chunk.clone(),
            }],
            message: None,
            has_more: false,
        };

        let markdown = render_search_output(
            &output,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
        );
        let html = render_search_output(&output, CllRenderTarget::Html(CllLinkRenderMode::Plain));

        assert!(!markdown.contains(CLL_STATUS_NOTE_LABEL));
        assert!(!html.contains(CLL_STATUS_NOTE_LABEL));
        assert!(html.contains("class=\"cll-search-preview\""));
    }

    /// The title and the place of a GitHub search hit follow the rule for book
    /// text: each `<` and `&` gets a backslash, so a tag or an entity written
    /// as text in the book stays text. The preview starts a block, so its
    /// text cannot open one.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn github_search_hits_escape_angle_brackets_and_ampersands() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let chunk = cll_search_all_chunks(site)
            .iter()
            .find(|chunk| chunk.kind == CllSearchChunkKind::Section)
            .expect("the corpus has section chunks")
            .clone()
            .with_data(bityzba::data! {
                label: "a <b> & c".to_owned(),
                section_title: "x <y> &amp;".to_owned(),
                text: "# word".to_owned(),
            });
        let output = CuktaSearchOutput {
            mode: CuktaSearchMode::Word,
            query: "test".to_owned(),
            count: 1,
            matches: vec![CllSearchMatch {
                chunk_index: 0,
                rank: 1,
                similarity: None,
                chunk,
            }],
            message: None,
            has_more: false,
        };

        let markdown = render_search_output(
            &output,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
        );

        assert!(
            markdown.starts_with("### 1. a \\<b> \\& c\n\n"),
            "{markdown}"
        );
        assert!(markdown.contains(" x \\<y> \\&amp;\n\n"), "{markdown}");
        // The preview starts a block, so its text opens none.
        assert!(markdown.ends_with("\n\n\\# word\n\n"), "{markdown}");
    }

    /// The presentational role is a canonical name by construction, so serde
    /// cannot smuggle in a value that shadows the status-note designation.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn presentational_roles_reject_non_canonical_names_through_serde() {
        let accepted =
            serde_json::from_str::<CllParagraphRole>(r#"{"presentation":{"name":"indent"}}"#)
                .expect("a canonical presentational role should deserialize");
        assert_eq!(accepted.presentation_name(), Some("indent"));
        let status_note = CllParagraphRole::parse("status-note", Some("status:de-facto"))
            .expect("a status note parses")
            .expect("a status note");
        let json = serde_json::to_string(&status_note).expect("a status note serializes");
        assert_eq!(
            serde_json::from_str::<CllParagraphRole>(&json)
                .expect("a serialized status note should deserialize"),
            status_note
        );
        // A status note without its condition no longer exists.
        assert!(serde_json::from_str::<CllParagraphRole>("\"status-note\"").is_err());

        for rejected in [
            r#"{"presentation":{"name":" status-note "}}"#,
            r#"{"presentation":{"name":"status-note"}}"#,
            r#"{"presentation":{"name":"STATUS-NOTE"}}"#,
            r#"{"presentation":{"name":"   "}}"#,
            r#"{"presentation":{"name":""}}"#,
            r#"{"presentation":{"name":" indent"}}"#,
        ] {
            assert!(
                serde_json::from_str::<CllParagraphRole>(rejected).is_err(),
                "{rejected} should not deserialize into a presentational role"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn toc_names_the_edition_it_renders() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let edition = &site.metadata.edition;

        let markdown = render_toc(site, CllRenderTarget::Markdown(CllMarkdownDialect::GitHub));
        assert!(markdown.starts_with(&format!("# {}\n", edition.title)));
        assert!(markdown.contains(&edition.version));
        assert!(markdown.contains(&edition.publisher));
        assert!(markdown.contains(&format!("Lineage: {}", edition.lineage())));

        let html = render_toc(site, CllRenderTarget::Html(CllLinkRenderMode::Web));
        assert!(html.contains(&escape_html(&edition.title)));
        assert!(html.contains(&escape_html(&edition.publisher)));
        assert!(html.contains("<h2>Table of Contents</h2>"));

        // Subsections are listed under their section in both renderings.
        assert!(
            markdown.contains("  - 21.2. PEG word-form grammar\n    - 21.2.1. "),
            "{markdown}"
        );
        assert!(html.contains("PEG word-form grammar</a><ol><li><a href=\""));
        assert!(html.contains("21.2.3. cmevla</a></li>"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedded_site_loads_default_section() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let section = cll_lookup_section(site, DEFAULT_CUKTA_SECTION_ID)
            .expect("default section should exist");
        assert_eq!(
            section.number.map(|number| number.to_string()).as_deref(),
            Some("1.1")
        );
        assert_eq!(section.title, "What is Lojban?");
        assert!(!site.index_entries.is_empty());
    }

    /// Sections are numbered by position, so an old `cNsM` anchor names the
    /// section that holds it, not the section with that number. In chapter
    /// 22, `c22s3` sits in section 22.9, and `section-dialects-grabbag` is an
    /// anchor in section 22.3 (it was a section id in older editions).
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chapter_22_anchors_resolve_to_the_sections_that_hold_them() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        for (reference, section_id, number) in [
            ("c22s3", "section-dialects-plural", "22.9"),
            (
                "section-dialects-grabbag",
                "section-dialects-repairs",
                "22.3",
            ),
            ("c22s4", "section-dialects-repairs", "22.3"),
        ] {
            assert_eq!(
                cll_resolve_section_reference(site, reference).as_deref(),
                Some(section_id),
                "{reference}"
            );
            let section = cll_lookup_section(site, section_id).expect("section exists");
            assert_eq!(
                section.number.map(|number| number.to_string()).as_deref(),
                Some(number),
                "{reference}"
            );
        }
    }

    /// The book's `see` entry renders on every surface, and the web page
    /// links it to the entry it names.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn index_see_entries_render_on_every_surface() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let groups = cll_index_entries(site)
            .iter()
            .position(|entry| entry.key() == "groups")
            .expect("the book indexes groups");
        let id = cll_index_entry_id(groups);

        let web = render_index(
            site,
            CllRenderTarget::Html(CllLinkRenderMode::Web),
            LojbanOrthography::Latin,
        );
        assert!(
            web.contains(&format!(
                "<p><strong>masses</strong>: see <a href=\"#{id}\">groups</a></p>"
            )),
            "{web}"
        );
        assert!(
            web.contains(&format!("<p id=\"{id}\"><strong>groups</strong>: ")),
            "{web}"
        );
        assert_eq!(web.matches(" id=\"cll-index-entry-").count(), 1);

        let plain = render_index(
            site,
            CllRenderTarget::Html(CllLinkRenderMode::Plain),
            LojbanOrthography::Latin,
        );
        assert!(
            plain.contains("<strong>masses</strong>: see groups</p>"),
            "{plain}"
        );
        for dialect in [CllMarkdownDialect::GitHub, CllMarkdownDialect::Discord] {
            let markdown = render_index(
                site,
                CllRenderTarget::Markdown(dialect),
                LojbanOrthography::Latin,
            );
            assert!(
                markdown.contains("- **masses**: see groups\n"),
                "{dialect:?}: {markdown}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn references_resolve_sections_and_examples() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        assert_eq!(
            cll_resolve_section_reference(site, "1.1").as_deref(),
            Some(DEFAULT_CUKTA_SECTION_ID)
        );
        assert_eq!(
            cll_resolve_section_reference(site, "c2").as_deref(),
            Some("section-bridi")
        );
        assert!(
            cll_resolve_example_reference(site, "2.1")
                .as_deref()
                .is_some_and(|value| !value.is_empty())
        );
        assert!(
            cll_resolve_example_reference(site, "example-random-id-qIuj")
                .as_deref()
                .is_some_and(|value| !value.is_empty())
        );
        assert_eq!(
            cll_link_href(site, CllLinkKind::Section, "example-random-id-qIuj"),
            "section/section-bridi#c2e1d1"
        );
        assert_eq!(
            cll_link_href(site, CllLinkKind::Section, "chapter-tour"),
            "section/section-bridi#chapter-tour"
        );
        assert_eq!(
            cll_link_href(site, CllLinkKind::Section, "chapter-grammars"),
            "section/section-grammars-introduction#chapter-grammars"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn section_example_blocks_render_from_canonical_examples() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let (block, example_id) = site
            .section_order
            .iter()
            .filter_map(|section_id| cll_lookup_section(site, section_id))
            .find_map(|section| first_example_block(&section.blocks))
            .expect("embedded CLL should contain examples");
        let example = cll_lookup_example(site, example_id).expect("example id should resolve");
        let mut block_markdown = String::new();
        render_block_markdown(
            site,
            block,
            &mut block_markdown,
            0,
            CllMarkdownDialect::GitHub,
        );

        assert_eq!(
            block_markdown,
            render_example(
                site,
                example,
                CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
                LojbanOrthography::Latin,
            )
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn plain_markdown_removes_routes_and_parse_actions_but_keeps_content() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let cases = [
            ("9.6", "mi", "| mi | viska | do | sepi'o |"),
            ("ebnf-selbri", "BRIVLA", "**tanru-unit** ⩴"),
            ("2.1", "bridi", " John     is the father of       Sam\n"),
            ("1.8", "llg-board@lojban.org", "http://www.lojban.org"),
        ];

        for (reference, preserved_word, preserved_structure) in cases {
            let section_id = cll_resolve_section_reference(site, reference)
                .unwrap_or_else(|| panic!("section {reference} should resolve"));
            let section =
                cll_lookup_section(site, &section_id).expect("resolved section should exist");
            let rendered = render_section(
                site,
                section,
                CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
                LojbanOrthography::Latin,
            );

            assert!(
                !rendered.contains("]("),
                "{reference} retained Markdown link syntax:\n{rendered}"
            );
            assert!(
                !rendered.contains("Parse"),
                "{reference} retained a Parse artifact:\n{rendered}"
            );
            assert!(
                rendered.contains(preserved_word),
                "{reference} lost linked content `{preserved_word}`:\n{rendered}"
            );
            assert!(
                rendered.contains(preserved_structure),
                "{reference} lost representative structure `{preserved_structure}`:\n{rendered}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn plain_html_removes_links_and_parse_actions_but_keeps_markup() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let section_id =
            cll_resolve_section_reference(site, "9.6").expect("section 9.6 should resolve");
        let section = cll_lookup_section(site, &section_id).expect("resolved section should exist");
        let html = render_section(
            site,
            section,
            CllRenderTarget::Html(CllLinkRenderMode::Plain),
            LojbanOrthography::Latin,
        );

        assert!(!html.contains("<a "), "{html}");
        assert!(!html.contains("Parse"), "{html}");
        assert!(html.contains("<table"), "{html}");
        assert!(html.contains(">mi<"), "{html}");

        let toc = render_toc(site, CllRenderTarget::Html(CllLinkRenderMode::Plain));
        let index = render_index(
            site,
            CllRenderTarget::Html(CllLinkRenderMode::Plain),
            LojbanOrthography::Latin,
        );
        assert!(!toc.contains("<a "), "{toc}");
        assert!(!index.contains("<a "), "{index}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn plain_html_media_keeps_descriptions_and_markup_without_asset_routes() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let block = CllBlock::Media {
            id: Some("diagram".to_owned()),
            title: Some(vec![CllInline::Emphasis {
                inlines: vec![CllInline::Text("Diagram title".to_owned())],
            }]),
            src: "assets/media/dead-spa-route.svg".to_owned(),
            alt: "Meaningful diagram description".to_owned(),
            text_diagram: Some("a <-> b".to_owned()),
        };
        let html = render_block_html(site, &block, CllLinkRenderMode::Plain);

        assert_eq!(
            html,
            "<figure id=\"diagram\" class=\"cll-media\"><p class=\"cll-media-alt\">Meaningful diagram description</p><pre class=\"cll-media-text-diagram\">a &lt;-&gt; b</pre><figcaption><em>Diagram title</em></figcaption></figure>"
        );
        // The web page shows the image, whose alternative text describes it.
        let web = render_block_html(site, &block, CllLinkRenderMode::Web);
        assert!(!web.contains("a &lt;-&gt; b"), "{web}");
        assert!(!html.contains("<img"), "{html}");
        assert!(!html.contains("src="), "{html}");
        assert!(!html.contains("dead-spa-route.svg"), "{html}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn plain_link_disposition_is_exhaustive_for_inline_link_kinds() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let cases = [
            (CllLinkKind::Section, true),
            (CllLinkKind::Example, true),
            (CllLinkKind::Dictionary, true),
            (CllLinkKind::Rafsi, true),
            (CllLinkKind::Parse, false),
            (CllLinkKind::Asset, true),
            (CllLinkKind::External, true),
        ];

        for (kind, keeps_content) in cases {
            let block = CllBlock::Paragraph {
                anchor_id: None,
                role: None,
                language: None,
                inlines: vec![CllInline::Link {
                    target: "target".to_owned(),
                    inlines: vec![CllInline::Emphasis {
                        inlines: vec![CllInline::Text("linked content".to_owned())],
                    }],
                    kind,
                }],
                text: "linked content".to_owned(),
            };
            let mut markdown = String::new();
            render_block_markdown(site, &block, &mut markdown, 0, CllMarkdownDialect::GitHub);
            let html = render_block_html(site, &block, CllLinkRenderMode::Plain);

            assert_eq!(markdown.contains("*linked content*"), keeps_content);
            assert_eq!(html.contains("<em>linked content</em>"), keeps_content);
            assert!(!markdown.contains("]("), "{kind:?}: {markdown}");
            assert!(!html.contains("<a "), "{kind:?}: {html}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reviewed_sections_keep_pack_chunk_inputs() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        // The published packs hash each search chunk's label and the document
        // built from its text. These hashes pin that label and that text for
        // the reviewed sections. They do not pin Markdown.
        let cases = [
            (
                "1.8",
                "bbbc08e0d22cfa21f28db90f2d57e3222f66181d5fb4dcb845c36fc82cb69be0",
            ),
            (
                "2.1",
                "6beb0580db33b6685fd4277d7e58ac8c53c66f8027ec59fbf363476771bf520f",
            ),
            (
                "9.6",
                "073effe74ad577831ba70421fe5bbf8d226c5acbf7fb664a6f07e6ce281aa489",
            ),
            (
                "section-EBNF",
                "c667ade1bce0613ab4101fd578bb4443e33e939f5cd79de19198952136706064",
            ),
            (
                "ebnf-text",
                "a1e7ac10f8bed063b3d419048649aa3643c0fcddbe42ce79a1053681de4ac69e",
            ),
        ];

        for (reference, expected_sha256) in cases {
            let section_id = cll_resolve_section_reference(site, reference)
                .unwrap_or_else(|| panic!("section {reference} should resolve"));
            let mut hasher = Sha256::new();
            let mut saw_chunk = false;
            for chunk in site
                .search_chunks
                .iter()
                .filter(|chunk| chunk.section_id == section_id)
            {
                saw_chunk = true;
                hasher.update(chunk.label.as_bytes());
                hasher.update([0]);
                hasher.update(chunk.text.as_bytes());
                hasher.update([0]);
            }
            assert!(saw_chunk, "{reference}");
            assert_eq!(
                base16ct::lower::encode_string(&hasher.finalize()),
                expected_sha256,
                "{reference}"
            );
        }
    }

    /// Whole-section GitHub Markdown for the five reviewed sections.
    ///
    /// These hashes pin `render_section` in the GitHub dialect. They match the
    /// Markdown the CLI writes for the same sections on main.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn github_markdown_matches_reviewed_section_hashes() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let cases = [
            (
                "1.8",
                "ed1291605fb0ebc75da87c92ef66fced4b75577cc8e21373ab2fc895654e144d",
            ),
            (
                "2.1",
                "62e0715f0f49d40b4ea70001159a0eef80c3a4ac5274bc4385eac51b52f97579",
            ),
            (
                "9.6",
                "698e4f4e6bc5d921fdc74c5e81313a6a0cb742f5687e04325cd957767fc42b50",
            ),
            (
                "section-EBNF",
                "8be62e2e13a915ecb445091193aebc71c41b48370b74a6739655080889994d51",
            ),
            (
                "ebnf-text",
                "e9637fd1b342c708d9f59f73c9eb704451487b91d1e957fdb4d489ad3deacf1f",
            ),
        ];

        for (reference, expected_sha256) in cases {
            let section_id = cll_resolve_section_reference(site, reference)
                .unwrap_or_else(|| panic!("section {reference} should resolve"));
            let section =
                cll_lookup_section(site, &section_id).expect("resolved section should exist");
            let rendered = render_section(
                site,
                section,
                CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
                LojbanOrthography::Latin,
            );
            assert_eq!(sha256_hex(&rendered), expected_sha256, "{reference}");
        }
    }

    /// Item 9 of the EBNF notation list defines `#`. On GitHub the item
    /// starts with that literal `#`, so it gets a backslash and stays an
    /// ordinary item instead of a heading. Item 6 keeps its `&` escape.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn github_ebnf_notation_items_keep_their_symbols() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let section = cll_lookup_section(site, "ebnf-about").expect("the section exists");
        let rendered = render_section(
            site,
            section,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
            LojbanOrthography::Latin,
        );
        for item in [
            "\n6. \\& represents and/or.",
            "\n9. \\# is shorthand for \u{201c}[free ...]\u{201d}, a construct which appears in many places.\n",
        ] {
            assert!(rendered.contains(item), "{item:?}\n{rendered}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn web_html_matches_reviewed_section_hashes() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        // These hashes pin the reviewed CLL 1.5.0 source. The grammar rules keep
        // their subsection pages. Section 9.6 now uses the xorlo descriptors.
        let cases = [
            (
                "1.8",
                "119e81356aedd9c0cf76c3634ea94876d20efbd9a3da2cb22bda2bc072d6d88b",
            ),
            (
                "2.1",
                "8641f4d975074c81dd92c7778b652f2d78ebf50fd4710b79146c539608d12372",
            ),
            (
                "9.6",
                "34315b6bf6b1e10931d73a10ba444d84cf903338512cede9373dd62b9877a100",
            ),
            (
                "section-EBNF",
                "caca05fd31563de630e773315c010e50b73d7d2ce2cb1d27f0c6ca2be198c5bc",
            ),
            (
                "ebnf-text",
                "700ce701130a2454c2ce85fada4cf2317fa41437c1678e00a7b5d22a7e47d451",
            ),
        ];

        for (reference, expected_sha256) in cases {
            let section_id = cll_resolve_section_reference(site, reference)
                .unwrap_or_else(|| panic!("section {reference} should resolve"));
            let section =
                cll_lookup_section(site, &section_id).expect("resolved section should exist");
            let rendered = render_section(
                site,
                section,
                CllRenderTarget::Html(CllLinkRenderMode::Web),
                LojbanOrthography::Latin,
            );

            assert_eq!(sha256_hex(&rendered), expected_sha256, "{reference}");
        }
    }

    #[requires(true)]
    #[ensures(ret.len() == 64)]
    fn sha256_hex(text: &str) -> String {
        base16ct::lower::encode_string(&Sha256::digest(text.as_bytes()))
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn example_search_chunks_preserve_line_breaks() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let chunk = site
            .search_chunks
            .iter()
            .find(|chunk| {
                chunk.kind == CllSearchChunkKind::Example
                    && chunk.section_number.as_deref() == Some("1.3")
                    && chunk.label == "Example 1.1"
            })
            .expect("example 1.1 search chunk should exist");

        assert_eq!(
            chunk.text,
            "mi klama lo zarci\nI go-to the store.\nI go to the store."
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn specialized_blocks_contribute_tagged_words() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let coi = vec![CllInline::Link {
            target: "coi".to_owned(),
            inlines: vec![CllInline::Text("coi".to_owned())],
            kind: CllLinkKind::Dictionary,
        }];
        let cmavo_list = CllBlock::CmavoList {
            id: None,
            titles: Vec::new(),
            headers: Vec::new(),
            rows: vec![vec![new!(CllCmavoListCell::Word {
                inlines: coi.clone(),
                valsi_words: Vec::new(),
            })]],
        };
        let interlinear = CllBlock::InterlinearGloss {
            id: None,
            aligned: false,
            itemized: false,
            parse_href: None,
            lines: vec![CllInterlinearLine::Row {
                row: new!(CllInterlinearRow {
                    kind: CllInterlinearRowKind::Jbo,
                    cells: vec![coi],
                }),
            }],
        };
        let mut words = block_tagged_words(site, &cmavo_list);
        words.extend(block_tagged_words(site, &interlinear));

        assert!(words.contains("coi"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn split_paragraph_keeps_anchor_on_one_segment_only() {
        let document = Document::parse(
            r#"<para id="split-para">before <example id="ex"><para>coi</para></example> after</para>"#,
        )
        .expect("test XML should parse");
        let context = test_section_context();
        let mut parse_state = BlockParseState {
            readings: &mut Default::default(),
            chapter_example_counter: 0,
            section_ids: std::collections::HashMap::new(),
        };
        let mut examples = Vec::new();
        let mut anchors = Vec::new();
        let blocks = parse_paragraph_blocks(
            document.root_element(),
            &context,
            AnchorMode::TopLevel,
            &mut parse_state,
            &mut examples,
            &mut anchors,
        );

        assert_eq!(
            count_paragraph_anchor(&blocks, "split-para"),
            1,
            "{blocks:#?}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn ebnf_sections(site: &CllSite) -> impl Iterator<Item = &CllSection> {
        let parent = &site.sections_by_id[&cll_import_metadata().ebnf_section_id];
        std::iter::once(parent).chain(
            parent
                .child_section_ids
                .iter()
                .map(|id| &site.sections_by_id[id]),
        )
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ebnf_subsection_links_resolve_to_the_pages_that_define_the_rules() {
        let site = embedded_cll_site().expect("embedded CLL");
        let text = &site.sections_by_id["ebnf-text"];
        let html = render_section(
            site,
            text,
            CllRenderTarget::Html(CllLinkRenderMode::Web),
            LojbanOrthography::Latin,
        );
        assert!(
            html.contains("section/ebnf-statements#ebnf-rule-statement"),
            "{html}"
        );
        assert!(html.contains("#ebnf-rule-text-1"), "{html}");
        let all_html = ebnf_sections(site)
            .map(|section| {
                render_section(
                    site,
                    section,
                    CllRenderTarget::Html(CllLinkRenderMode::Web),
                    LojbanOrthography::Latin,
                )
            })
            .collect::<String>();
        for section in ebnf_sections(site) {
            for block in &section.blocks {
                if let CllBlock::Ebnf { entries, .. } = block {
                    for entry in entries {
                        for token in &entry.rhs {
                            if let CllEbnfToken::Nonterminal { body, href } = token {
                                // The non-formal null rule names an undefined utterance.
                                if body == "utterance" {
                                    assert!(href.is_none());
                                    continue;
                                }
                                let href = href
                                    .as_ref()
                                    .unwrap_or_else(|| panic!("missing rule target: {body}"));
                                let (page, anchor) = href.split_once('#').expect("rule fragment");
                                let target = if page.is_empty() {
                                    section
                                } else {
                                    &site.sections_by_id
                                        [page.strip_prefix("section/").expect("section route")]
                                };
                                let rendered = render_section(
                                    site,
                                    target,
                                    CllRenderTarget::Html(CllLinkRenderMode::Web),
                                    LojbanOrthography::Latin,
                                );
                                assert!(
                                    rendered.contains(&format!("id=\"{anchor}\"")),
                                    "{body}: {href}"
                                );
                                assert!(all_html.contains(&format!("id=\"{anchor}\"")));
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn corrected_sumti_connection_example_imports_as_a_complete_text() {
        let site = embedded_cll_site().expect("embedded CLL");
        let example = cll_lookup_example(site, "c14e6d3").expect("Example 14.27");
        assert_eq!(
            example.lojban,
            "la .djan. cu co'e .ije\nla .alis. klama lo zarci"
        );
        let words = segment_words_with_modifiers(&example.lojban).expect("example word forms");
        parse_syntax_tree_with_options(&words, &ParseOptions::default())
            .expect("complete example text");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn structured_rule_authority_survives_import_and_search_projection() {
        let site = embedded_cll_site().expect("embedded CLL");
        let chunks = cll_search_all_chunks(site);
        let notes = chunks
            .iter()
            .filter_map(|chunk| match chunk.role.as_ref()?.as_data() {
                data!(CllParagraphRole::StatusNote { condition }) => Some(condition),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(
            notes
                .iter()
                .any(|note| note.status == CllRuleStatus::Editorial)
        );
        assert!(
            notes
                .iter()
                .any(|note| note.status == CllRuleStatus::Historical)
        );
        let adopted = notes
            .iter()
            .find(|note| note.status == CllRuleStatus::BpfkApproved)
            .expect("committee decision");
        assert_eq!(adopted.governing_body(), Some(CllStatusBody::Bpfk));
        let date = adopted.date.as_ref().expect("decision date");
        assert_eq!(
            (date.year, date.month, date.day),
            (2014, Some(12), Some(27))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn import_metadata_drives_special_cll_ids() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let metadata = cll_import_metadata();
        let chrestomathy = site
            .chapters
            .iter()
            .find(|chapter| chapter.chapter_id == metadata.chrestomathy_chapter_id)
            .expect("metadata chrestomathy chapter should exist");

        // The chrestomathy is an appendix: the book gives it a title, not a
        // chapter number, and this edition's real chapter 22 no longer collides
        // with the number the old scheme would have synthesized for it.
        assert_eq!(chrestomathy.division, CllDivision::Appendix);
        assert_eq!(chrestomathy.chapter_title, "Chrestomathy");
        let ebnf = cll_lookup_section(site, &metadata.ebnf_section_id)
            .expect("metadata EBNF section should exist");
        assert_eq!(
            ebnf.number.map(|number| number.to_string()).as_deref(),
            Some("21.3")
        );
        assert_eq!(
            ebnf_sections(site)
                .flat_map(|section| &section.blocks)
                .filter_map(|block| match block {
                    CllBlock::Ebnf { entries, .. } => Some(entries.len()),
                    _ => None,
                })
                .sum::<usize>(),
            92
        );
        let expected_symbols = [
            ("BRIVLA", "section-morphology-brivla"),
            ("CMEVLA", "section-cmevla"),
            ("any-word", "section-more-quotations"),
            ("anything", "section-more-quotations"),
            ("null", "section-erasure"),
        ];
        assert_eq!(metadata.ebnf_symbols.len(), expected_symbols.len());
        for (symbol, section_id) in expected_symbols {
            assert_eq!(
                metadata.ebnf_symbols.get(symbol).map(String::as_str),
                Some(section_id)
            );
            assert!(cll_lookup_section(site, section_id).is_some());
            assert_eq!(ebnf_symbol_href(symbol), Some(section_href(section_id)));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn peg_word_form_grammar_imports_as_numbered_subsections_of_section_21_2() {
        // colojban 1.3.5 moves the PEG word-form grammar from its own appendix
        // into chapter 21 as section 21.2, whose thirteen parts become nested
        // sections. The book's stylesheet numbers them 21.2.1 to 21.2.13, so
        // each is imported as a real section with that number, linked to its
        // parent, rather than flattened into 21.2's text.
        let site = embedded_cll_site().expect("embedded CLL should load");
        let peg = cll_lookup_section(site, "section-peg-grammar")
            .expect("the PEG word-form grammar section should exist");
        assert_eq!(
            peg.number.map(|number| number.to_string()).as_deref(),
            Some("21.2")
        );
        assert_eq!(peg.parent_section_id, None);
        let expected_children = [
            "peg-classes",
            "peg-words",
            "peg-cmevla",
            "peg-cmavo",
            "peg-brivla",
            "peg-fuhivla",
            "peg-gismu",
            "peg-syllables",
            "peg-vowels",
            "peg-consonants",
            "peg-boundaries",
            "peg-spaces",
            "peg-selmaho",
        ];
        assert_eq!(peg.child_section_ids, expected_children);

        // Subsections follow their parent in reading order, before 21.3.
        let position = |section_id: &str| {
            site.section_order
                .iter()
                .position(|id| id == section_id)
                .unwrap_or_else(|| panic!("{section_id} should be in reading order"))
        };
        let peg_position = position("section-peg-grammar");
        for (offset, child_id) in expected_children.iter().enumerate() {
            assert_eq!(position(child_id), peg_position + offset + 1, "{child_id}");
        }
        assert_eq!(
            position(&cll_import_metadata().ebnf_section_id),
            peg_position + expected_children.len() + 1
        );

        // Every grammar rule survives import, each a `varlistentry` in one of
        // the subsections' variable lists, and none is tokenized as EBNF.
        let mut entries = 0usize;
        for (offset, child_id) in expected_children.iter().enumerate() {
            let section = cll_lookup_section(site, child_id).expect("PEG subsection should exist");
            assert_eq!(
                section.number.map(|number| number.to_string()),
                Some(format!("21.2.{}", offset + 1))
            );
            assert_eq!(
                section.parent_section_id.as_deref(),
                Some("section-peg-grammar")
            );
            assert!(section.child_section_ids.is_empty());
            assert_eq!(section.source_path, "21.xml");
            entries += section
                .blocks
                .iter()
                .filter_map(|block| match block {
                    CllBlock::VariableList { entries, .. } => Some(entries.len()),
                    _ => None,
                })
                .sum::<usize>();
            assert!(
                !section
                    .blocks
                    .iter()
                    .any(|block| matches!(block, CllBlock::Ebnf { .. })),
                "{child_id} is PEG, not the EBNF, so it must not be tokenized as EBNF"
            );
        }
        assert_eq!(entries, 236);

        // 21.2's own text opens with prose that links into the numbered
        // chapters and ends with a bulleted key to the PEG notation; none of
        // its subsections' rules are flattened into it.
        let (paragraphs, others): (Vec<_>, Vec<_>) = peg
            .blocks
            .iter()
            .partition(|block| matches!(block, CllBlock::Paragraph { .. }));
        assert!(matches!(others.as_slice(), [CllBlock::List { .. }]));
        let CllBlock::Paragraph { inlines, .. } = paragraphs[0] else {
            unreachable!("partitioned on Paragraph")
        };
        assert_eq!(
            inlines
                .iter()
                .filter_map(|inline| match inline {
                    CllInline::Link { target, .. } => Some(target.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            ["chapter-morphology", "chapter-phonology"]
        );

        // EBNF lists retain grammar tokens across subsection pages. Other
        // variable lists, including the PEG rules, remain definition lists.
        assert!(
            ebnf_sections(site)
                .flat_map(|section| &section.blocks)
                .any(|block| matches!(block, CllBlock::Ebnf { .. }))
        );
        assert!(
            !ebnf_sections(site)
                .flat_map(|section| &section.blocks)
                .any(|block| matches!(block, CllBlock::VariableList { .. }))
        );

        // A subsection is addressable through cukta by its id and by its
        // number, and renders under its full number.
        for reference in ["peg-cmevla", "21.2.3"] {
            let rendered = render_cukta_request(
                site,
                &CuktaRequest::Section {
                    reference: reference.to_owned(),
                },
                CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
                LojbanOrthography::Latin,
            )
            .unwrap_or_else(|error| panic!("{reference} should render through cukta: {error}"));
            assert!(
                rendered.starts_with("# 21.2.3. cmevla\n"),
                "{reference}: {rendered}"
            );
            assert!(
                rendered.contains("**zifcme ←**\n\n!h (nucleus / glide / h / consonant !pause")
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn subsections_are_searched_as_sections_of_their_own() {
        // Search — and the semantic corpus built from the same chunks — must
        // reach a subsection's text through the subsection itself: its own
        // section chunk, labelled and linked with its own number and id, and
        // never through text copied into its parent's chunk.
        let site = embedded_cll_site().expect("embedded CLL should load");
        let peg = cll_lookup_section(site, "section-peg-grammar")
            .expect("the PEG word-form grammar section should exist");
        let parent_chunk = site
            .search_chunks
            .iter()
            .find(|chunk| {
                chunk.kind == CllSearchChunkKind::Section && chunk.section_id == peg.section_id
            })
            .expect("21.2 should have a section chunk");
        // The ids and numbers are spelled out rather than read back from the
        // import, so the test fails if the subsections vanish or renumber.
        let expected_children = [
            "peg-classes",
            "peg-words",
            "peg-cmevla",
            "peg-cmavo",
            "peg-brivla",
            "peg-fuhivla",
            "peg-gismu",
            "peg-syllables",
            "peg-vowels",
            "peg-consonants",
            "peg-boundaries",
            "peg-spaces",
            "peg-selmaho",
        ];
        assert_eq!(peg.child_section_ids, expected_children);
        for (offset, child_id) in expected_children.iter().enumerate() {
            let child = cll_lookup_section(site, child_id).expect("subsection should exist");
            let number = Some(format!("21.2.{}", offset + 1));
            let section_chunks = site
                .search_chunks
                .iter()
                .filter(|chunk| {
                    chunk.kind == CllSearchChunkKind::Section && chunk.section_id == *child_id
                })
                .collect::<Vec<_>>();
            let [chunk] = section_chunks.as_slice() else {
                panic!("{child_id} should have exactly one section chunk");
            };
            assert_eq!(chunk.section_number, number);
            assert_eq!(chunk.label, format_section_display_title(child));
            assert_eq!(cll_search_chunk_href(chunk), section_href(child_id));
            assert!(
                chunk
                    .text
                    .contains(&normalized_plain_text(&child.plain_text))
            );

            // Every other chunk of the subsection's text carries the
            // subsection's own number and title, never its parent's.
            for chunk in site
                .search_chunks
                .iter()
                .filter(|chunk| chunk.section_id == *child_id)
            {
                assert_eq!(chunk.section_number, number, "{}", chunk.anchor_id);
                assert_eq!(chunk.section_title, child.title, "{}", chunk.anchor_id);
                if chunk.kind == CllSearchChunkKind::Paragraph {
                    assert_eq!(
                        chunk.label,
                        format!("Paragraph in {}", format_section_display_title(child))
                    );
                }
            }
            assert!(
                !parent_chunk
                    .text
                    .contains(&normalized_plain_text(&child.plain_text)),
                "{child_id}'s text must not be duplicated into 21.2's chunk"
            );
        }

        // Reading-order search lists a subsection between its parent and the
        // next top-level section, as the table of contents does.
        let position = |section_id: &str| {
            site.search_chunks
                .iter()
                .position(|chunk| {
                    chunk.kind == CllSearchChunkKind::Section && chunk.section_id == section_id
                })
                .unwrap_or_else(|| panic!("{section_id} should have a section chunk"))
        };
        let mut previous = position(&peg.section_id);
        for child_id in expected_children {
            let current = position(child_id);
            assert!(previous < current, "{child_id} is out of reading order");
            previous = current;
        }
        assert!(previous < position(&cll_import_metadata().ebnf_section_id));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chapter_front_matter_is_parsed_and_addressed_as_first_section_content() {
        // Content that sits outside every section belongs to the chapter, but
        // the reader only ever meets it above the chapter's first section. It
        // goes through the ordinary block pipeline, so its cross-references
        // and inline markup survive, and everything it contributes - search
        // chunks and index entries alike - names that first section. The
        // chrestomathy is the division that opens with front matter.
        let site = embedded_cll_site().expect("embedded CLL should load");
        let metadata = cll_import_metadata();
        let appendix = site
            .chapters
            .iter()
            .find(|chapter| chapter.chapter_id == metadata.chrestomathy_chapter_id)
            .expect("the chrestomathy should be imported");
        let first_id = appendix
            .root_section_ids
            .first()
            .expect("the chrestomathy has sections");
        assert_eq!(first_id, "section-north-wind");
        let first_section = cll_lookup_section(site, first_id).expect("first section exists");
        assert_eq!(
            cll_section_prelude_blocks(site, first_section),
            appendix.prelude_blocks
        );
        let last_id = appendix.root_section_ids.last().expect("has sections");
        assert!(
            cll_lookup_section(site, last_id)
                .is_some_and(|section| cll_section_prelude_blocks(site, section).is_empty()),
            "only the first section of a chapter shows that chapter's front matter"
        );

        // The front matter is two paragraphs, and the second one's
        // cross-reference to the changes appendix survives as a link.
        let paragraphs = appendix
            .prelude_blocks
            .iter()
            .filter(|block| matches!(block, CllBlock::Paragraph { .. }))
            .collect::<Vec<_>>();
        assert_eq!(paragraphs.len(), appendix.prelude_blocks.len());
        assert_eq!(paragraphs.len(), 2);
        let CllBlock::Paragraph { inlines, .. } = paragraphs[1] else {
            unreachable!("filtered on Paragraph")
        };
        assert!(inlines.iter().any(|inline| matches!(
            inline,
            CllInline::Link { target, .. } if target == "appendix-changes"
        )));

        // cukta renders the front matter above the first section, exactly where
        // the web shows it, and searching finds it under that section.
        let rendered = render_section(
            site,
            first_section,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
            LojbanOrthography::Latin,
        );
        assert!(
            rendered.starts_with("# The North Wind and the Sun\n\nThis chrestomathy reprints"),
            "{rendered}"
        );
        assert!(site.search_chunks.iter().any(|chunk| {
            chunk.section_id == "section-north-wind"
                && chunk.kind == CllSearchChunkKind::Paragraph
                && chunk.text.starts_with("The texts range")
        }));
        assert!(
            cll_index_entries(site)
                .iter()
                .find(|entry| entry.key() == "chrestomathy; editorial principles of")
                .is_some_and(|entry| entry.section_ids() == ["section-north-wind"]),
            "an index term in a chapter's front matter is indexed at its first section"
        );

        // A numbered chapter's front matter is its illustration, and it keeps
        // being modelled as media rather than as flattened alt text.
        let tour = site
            .chapters
            .iter()
            .find(|chapter| chapter.chapter_id == "chapter-tour")
            .expect("chapter 2 should be imported");
        assert!(matches!(
            tour.prelude_blocks.as_slice(),
            [CllBlock::Media { .. }]
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn appendices_are_designated_by_title_rather_than_by_a_chapter_number() {
        let site = embedded_cll_site().expect("embedded CLL should load");

        // Every division after the last numbered chapter is an appendix, and no
        // numbered chapter is misclassified as one.
        let numbered = site
            .chapters
            .iter()
            .filter(|chapter| chapter.division.chapter_number().is_some())
            .count();
        assert_eq!(numbered, 22);
        assert!(
            site.chapters[numbered..]
                .iter()
                .all(|chapter| chapter.division == CllDivision::Appendix)
        );
        assert_eq!(
            site.chapters[numbered..]
                .iter()
                .map(|chapter| chapter.chapter_title.as_str())
                .collect::<Vec<_>>(),
            ["Chrestomathy", "Changes from the first edition"]
        );

        // A cross-reference to an appendix renders the appendix title, the only
        // designation the book gives it, rather than a synthesized chapter
        // number that would have collided with the real chapter 22. The PEG
        // grammar it also cites is a numbered section of chapter 21 since
        // colojban 1.3.5, so that reference carries its number.
        let rafsi_for_fuivla = cll_lookup_section(site, "section-rafsi-fuhivla")
            .expect("chapter 4's fu'ivla rafsi section should exist");
        let rendered = render_section(
            site,
            rafsi_for_fuivla,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
            LojbanOrthography::Latin,
        );
        assert!(
            rendered.contains("PEG word-form grammar in 21.2. PEG word-form grammar"),
            "{rendered}"
        );
        assert!(rendered.contains("see Changes from the first edition"));
        assert!(!rendered.contains("Chapter 24"));
        assert!(!rendered.contains("Chapter 25"));

        // Appendix sections are addressed by their stable id, and no positional
        // number is registered for them.
        assert_eq!(
            cll_resolve_section_reference(site, "section-north-wind").as_deref(),
            Some("section-north-wind")
        );
        assert_eq!(cll_resolve_section_reference(site, "23.1"), None);
        assert_eq!(cll_resolve_section_reference(site, "24"), None);
        assert_eq!(cll_resolve_section_reference(site, "25.1"), None);
        assert_eq!(
            cll_resolve_section_reference(site, "22.1").as_deref(),
            Some("section-dialects-introduction"),
            "the real chapter 22 keeps the numbers the old scheme handed to the chrestomathy"
        );

        // Display and index labels drop the number rather than inventing one.
        let north_wind =
            cll_lookup_section(site, "section-north-wind").expect("chrestomathy section exists");
        assert_eq!(
            format_section_display_title(north_wind),
            "The North Wind and the Sun"
        );
        assert_eq!(
            cll_section_index_label(north_wind),
            "The North Wind and the Sun"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn section_numbers_must_name_their_own_chapter() {
        // A section number is parsed from - and printed as - the string the
        // book prints, and it carries its own chapter.
        let six_three: CllSectionNumber = "6.3".parse().expect("6.3 is a section number");
        assert_eq!(six_three.to_string(), "6.3");
        assert_eq!(six_three.chapter().get(), 6);
        let twenty: CllSectionNumber = "20".parse().expect("20 is a whole-chapter number");
        assert_eq!(twenty.to_string(), "20");
        assert_eq!(twenty.chapter().get(), 20);
        let subsection: CllSectionNumber = "21.2.4".parse().expect("21.2.4 is a subsection number");
        assert_eq!(subsection.to_string(), "21.2.4");
        assert_eq!(subsection.chapter().get(), 21);
        assert_eq!(
            "21.2"
                .parse::<CllSectionNumber>()
                .ok()
                .and_then(|number| { number.subsection(NonZeroUsize::new(4).expect("non-zero")) }),
            Some(subsection)
        );
        // The book nests one level deep, so a subsection has no subsections
        // and a whole chapter has no sections to nest under.
        assert_eq!(subsection.subsection(NonZeroUsize::MIN), None);
        assert_eq!(twenty.subsection(NonZeroUsize::MIN), None);
        for text in [
            "", "6.", ".3", "6.0", "0.3", "6.3.0", "6.3.1.1", "6..3", "6.x", "a01",
        ] {
            assert!(
                text.parse::<CllSectionNumber>().is_err(),
                "`{text}` is not a section number"
            );
        }

        // Rust's integer parsers accept a leading `+` and leading zeroes, so
        // these all parse to numbers that print as `6.3` or `20`. A section
        // number is the exact string the book prints, so a spelling that does
        // not round-trip is rejected rather than silently canonicalized - and
        // rejected through serde too, which is where untrusted text arrives.
        for text in ["06.3", "+6.3", "6.+3", "6.03", "020", "+20", "6.3 "] {
            assert!(
                text.parse::<CllSectionNumber>().is_err(),
                "`{text}` does not print back as itself and is not a section number"
            );
            assert!(
                serde_json::from_str::<CllSectionNumber>(&format!("{text:?}")).is_err(),
                "serde should reject `{text}`"
            );
        }

        // The canonical spellings round-trip through serde unchanged.
        for text in ["6.3", "20", "21.17"] {
            let number = serde_json::from_str::<CllSectionNumber>(&format!("{text:?}"))
                .unwrap_or_else(|error| panic!("`{text}` should deserialize: {error}"));
            assert_eq!(number.to_string(), text);
            assert_eq!(
                serde_json::to_string(&number).expect("section numbers serialize"),
                format!("{text:?}")
            );
        }

        // A section of chapter 6 cannot claim chapter 22's number, and an
        // appendix section cannot claim any number - through serde either.
        let section = |division: &str, number: &str| {
            serde_json::from_str::<CllSection>(&format!(
                r#"{{"section_id":"s","chapter_id":"c","division":{division},"number":{number},
                    "title":"t","title_inlines":[{{"text":"t"}}],"parent_section_id":null,
                    "child_section_ids":[],"blocks":[],
                    "source_path":"06.xml","plain_text":""}}"#
            ))
        };
        let chapter_six = r#"{"chapter":{"number":6}}"#;
        assert!(section(chapter_six, r#""6.3""#).is_ok());
        assert!(section(chapter_six, r#""6""#).is_ok());
        assert!(section(r#""appendix""#, "null").is_ok());
        assert!(
            section(chapter_six, r#""22.1""#).is_err(),
            "a chapter 6 section must not carry chapter 22's number"
        );
        assert!(
            section(chapter_six, "null").is_err(),
            "a numbered chapter's section always carries a number"
        );
        assert!(
            section(r#""appendix""#, r#""23.1""#).is_err(),
            "an appendix section carries no number at all"
        );
        assert!(
            section(chapter_six, r#""6.3.1""#).is_err(),
            "a subsection number belongs only to a section nested under a parent"
        );
        assert!(
            section(chapter_six, r#""22.3.1""#).is_err(),
            "a chapter 6 subsection must not carry chapter 22's number"
        );
        assert!(
            section(chapter_six, r#""6.3.1.1""#).is_err(),
            "a malformed section number is rejected while parsing"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn restored_ebnf_cross_reference_links_to_rendered_rules() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let cross_reference = cll_lookup_section(site, "section-cross-reference")
            .expect("restored EBNF cross-reference section should exist");
        assert_eq!(
            cross_reference
                .number
                .map(|number| number.to_string())
                .as_deref(),
            Some("21.4")
        );
        assert_eq!(
            cross_reference
                .blocks
                .iter()
                .filter_map(|block| match block {
                    CllBlock::VariableList { entries, .. } => Some(entries.len()),
                    _ => None,
                })
                .sum::<usize>(),
            214
        );

        let ebnf = cll_lookup_section(site, "section-EBNF").expect("EBNF section should exist");
        let mut source_anchor_count = 0;
        let mut source_anchor_ids = BTreeSet::new();
        for anchor_id in ebnf_sections(site)
            .flat_map(|section| &section.blocks)
            .filter_map(|block| match block {
                CllBlock::Ebnf { entries, .. } => Some(entries),
                _ => None,
            })
            .flatten()
            .flat_map(|entry| &entry.source_anchor_ids)
            .filter(|anchor_id| anchor_id.starts_with("cll_bnf-"))
        {
            source_anchor_count += 1;
            source_anchor_ids.insert(anchor_id.as_str());
        }
        assert_eq!(source_anchor_count, 90);
        assert_eq!(source_anchor_ids.len(), 90);

        let mut link_targets = CllLinkTargetCounts {
            counts: BTreeMap::new(),
        };
        link_targets.visit_blocks(&cross_reference.blocks);
        let reference_count = link_targets
            .counts
            .iter()
            .filter(|(target, _)| target.starts_with("cll_bnf-"))
            .map(|(_, count)| count)
            .sum::<usize>();
        assert_eq!(reference_count, 456);
        let referenced_anchor_ids = link_targets
            .counts
            .keys()
            .filter(|target| target.starts_with("cll_bnf-"))
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        assert_eq!(referenced_anchor_ids.len(), 90);
        assert_eq!(referenced_anchor_ids, source_anchor_ids);

        let emitted_anchor_ids = site
            .anchors_by_id
            .iter()
            .filter(|(anchor_id, anchor)| {
                anchor_id.starts_with("cll_bnf-")
                    && ebnf.child_section_ids.contains(&anchor.section_id)
            })
            .map(|(anchor_id, _)| anchor_id.as_str())
            .collect::<BTreeSet<_>>();
        assert_eq!(emitted_anchor_ids, source_anchor_ids);

        let rendered_cross_reference = render_section(
            site,
            cross_reference,
            CllRenderTarget::Html(CllLinkRenderMode::Web),
            LojbanOrthography::Latin,
        );
        let rendered_ebnf = ebnf_sections(site)
            .map(|section| {
                render_section(
                    site,
                    section,
                    CllRenderTarget::Html(CllLinkRenderMode::Web),
                    LojbanOrthography::Latin,
                )
            })
            .collect::<String>();
        for anchor_id in referenced_anchor_ids {
            let href = cll_link_href(site, CllLinkKind::Section, anchor_id);
            let target = &site.anchors_by_id[anchor_id].section_id;
            assert_eq!(href, format!("{}#{anchor_id}", section_href(target)));
            assert!(
                rendered_cross_reference.contains(&format!("href=\"{href}\"")),
                "cross-reference output should link to {anchor_id}"
            );
            assert!(
                rendered_ebnf.contains(&format!("id=\"{anchor_id}\"")),
                "EBNF output should emit {anchor_id}"
            );
        }
        assert!(rendered_ebnf.contains("id=\"ebnf-rule-ek\""));
    }

    #[invariant(
        true,
        "all combinations of link targets and occurrence counts are valid collector state"
    )]
    struct CllLinkTargetCounts {
        counts: BTreeMap<String, usize>,
    }

    #[contract_trait]
    impl CllBlockVisitor for CllLinkTargetCounts {
        #[requires(true)]
        #[ensures(true)]
        fn visit_inline(&mut self, inline: &CllInline) {
            if let CllInline::Link { target, .. } = inline {
                if let Some(count) = self.counts.get_mut(target) {
                    *count += 1;
                } else {
                    self.counts.insert(target.clone(), 1);
                }
            }
            super::visitor::walk_inline(self, inline);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn import_covers_all_source_sections_and_anchored_examples() {
        let site = load_embedded_cll_site().expect("all embedded chapters should import");
        assert_eq!(site.chapters.len(), 24);
        // Every division of the vendored edition has sections of its own, so
        // the site holds exactly the 374 `section` elements the sources
        // contain, subsections included, and synthesizes none.
        assert_eq!(site.sections_by_id.len(), 374);
        assert_eq!(site.section_order.len(), 374);
        assert_eq!(site.examples_by_id.len(), 1886);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn xrefs_render_as_reference_labels_not_xml_ids() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let section = cll_lookup_section(site, "section-bridi").expect("section should exist");
        let rendered = render_section(
            site,
            section,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
            LojbanOrthography::Latin,
        );
        assert!(rendered.contains("Example 2.1"));
        assert!(rendered.contains("John is the father of Sam."));
        assert!(!rendered.contains("[example-random-id-qIuj]"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chapter_xrefs_render_as_chapter_labels_not_xml_ids() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let section =
            cll_lookup_section(site, "section-what-is-cll").expect("section should exist");
        let rendered = render_section(
            site,
            section,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
            LojbanOrthography::Latin,
        );

        assert!(rendered.contains("Chapter 21"));
        assert!(rendered.contains("Chapter 2"));
        assert!(!rendered.contains("]("));
        assert!(!rendered.contains("[chapter-grammars]"));
        assert!(!rendered.contains("[chapter-tour]"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn headerless_cmavo_lists_do_not_synthesize_headers() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let section = cll_lookup_section(site, "section-vocative-scales")
            .expect("vocative scales section should exist");
        let cmavo_lists = section
            .blocks
            .iter()
            .filter_map(|block| match block {
                CllBlock::CmavoList { headers, rows, .. } => Some((headers, rows)),
                _ => None,
            })
            .collect::<Vec<_>>();

        assert!(cmavo_lists.len() > 5);
        assert!(
            cmavo_lists
                .iter()
                .take(6)
                .all(|(headers, _)| headers.is_empty())
        );
        assert_eq!(
            cmavo_list_row_texts(&cmavo_lists[0].1[0]),
            vec!["coi".to_owned(), "greetings".to_owned()]
        );
        assert_eq!(
            cmavo_list_row_texts(&cmavo_lists[2].1[0]),
            vec!["co'o".to_owned(), "partings".to_owned()]
        );
        assert_eq!(
            cmavo_list_row_texts(&cmavo_lists[4].1[0]),
            vec![
                "ju'i".to_owned(),
                "[jundi]".to_owned(),
                "attention".to_owned(),
                "at ease".to_owned(),
                "ignore me/us".to_owned(),
            ]
        );

        let html = render_section(
            site,
            section,
            CllRenderTarget::Html(CllLinkRenderMode::Web),
            LojbanOrthography::Latin,
        );
        assert!(!html.contains("<th>cmavo</th>"));
        assert!(html.contains(
            "<tr><td><a href=\"../vlacku/coi\" class=\"spa-cll-link spa-cll-link-dictionary\">coi</a></td><td>greetings</td></tr>"
        ));
        assert!(html.contains(
            "<tr><td><a href=\"../vlacku/ju'i\" class=\"spa-cll-link spa-cll-link-dictionary\">ju'i</a></td><td>[<a href=\"../vlacku/jundi\" class=\"spa-cll-link spa-cll-link-dictionary\">jundi</a>]</td><td>attention</td><td>at ease</td><td>ignore me/us</td></tr>"
        ));

        let markdown = render_section(
            site,
            section,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
            LojbanOrthography::Latin,
        );
        assert!(!markdown.contains("| cmavo |"));
        assert!(!markdown.contains("| --- |"));
        assert!(markdown.contains("coi | greetings\n\n"));
        assert!(markdown.contains("ju'i | [jundi] | attention | at ease | ignore me/us\n\n"));
        assert!(!markdown.contains("]("));

        let plain_text = blocks_plain_text(site, &section.blocks);
        assert!(plain_text.contains("cmavo selma'o coi greetings"));
        assert!(plain_text.contains("cmavo selma'o co'o partings"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn explicit_cmavo_list_headers_are_preserved() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let section = cll_lookup_section(site, "section-irregular-BAI")
            .expect("irregular BAI section should exist");
        let (headers, _rows) = section
            .blocks
            .iter()
            .find_map(|block| match block {
                CllBlock::CmavoList { headers, rows, .. } if !headers.is_empty() => {
                    Some((headers, rows))
                }
                _ => None,
            })
            .expect("section should contain an explicitly headed cmavo list");

        assert_eq!(
            inline_row_texts(headers),
            vec![
                "cmavo".to_owned(),
                "gismu".to_owned(),
                "comments".to_owned()
            ]
        );

        let html = render_section(
            site,
            section,
            CllRenderTarget::Html(CllLinkRenderMode::Web),
            LojbanOrthography::Latin,
        );
        assert!(html.contains("<th>cmavo</th><th>gismu</th><th>comments</th>"));

        let markdown = render_section(
            site,
            section,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
            LojbanOrthography::Latin,
        );
        assert!(markdown.contains("| cmavo | gismu | comments |"));
        assert!(markdown.contains("| --- | --- | --- |"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn plain_text_preserves_cmavo_headers_wider_than_rows() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let block = CllBlock::CmavoList {
            id: None,
            titles: Vec::new(),
            headers: vec![
                vec![CllInline::Text("cmavo".to_owned())],
                vec![CllInline::Text("selma'o".to_owned())],
                vec![CllInline::Text("notes".to_owned())],
            ],
            rows: vec![vec![new!(CllCmavoListCell::Other {
                inlines: vec![CllInline::Text("coi".to_owned())],
                language: None,
            })]],
        };

        let plain_text = blocks_plain_text(site, &[block]);

        assert_eq!(plain_text, "cmavo selma'o notes coi");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bridgehead_anchors_render_as_heading_ids() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let section = cll_lookup_section(site, "section-index").expect("section should exist");

        assert!(section.blocks.iter().any(|block| {
            matches!(
                block,
                CllBlock::Heading {
                    id: Some(id),
                    title,
                    ..
                } if id == "NAI" && title.contains("selma'o NAI")
            )
        }));
        let rendered = render_section(
            site,
            section,
            CllRenderTarget::Html(CllLinkRenderMode::Web),
            LojbanOrthography::Latin,
        );
        assert!(rendered.contains("id=\"NAI\""));
        assert!(rendered.contains("selma'o NAI"));
        assert!(section.blocks.iter().any(|block| {
            matches!(
                block,
                CllBlock::Heading { title, .. }
                    if title.contains("selma'o UI")
                        && !title.contains("section-attitudinals-introduction")
            )
        }));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn section_index_classes_match_morphology_and_the_official_dictionary() {
        use jbotci_dictionary::WordType;
        use jbotci_morphology::{Cmavo, Selmaho};

        let site = embedded_cll_site().expect("embedded CLL should load");
        let section = cll_lookup_section(site, "section-index").expect("section should exist");
        let mut headings = BTreeSet::new();
        for block in &section.blocks {
            if let CllBlock::Heading { id: Some(id), .. } = block {
                assert!(
                    headings.insert(id.clone()),
                    "duplicate section-index heading {id}"
                );
            }
        }
        assert_eq!(headings.len(), 122, "section-index headings: {headings:?}");

        for id in &headings {
            let selmaho = Selmaho::from_name(id).unwrap_or_else(|| panic!("no class named {id}"));
            let representative = id.to_ascii_lowercase().replace('h', "'");
            let cmavo = Cmavo::from_text(&representative)
                .unwrap_or_else(|| panic!("no cmavo {representative} for {id}"));
            assert!(
                selmaho.contains(cmavo),
                "{id} does not contain {representative}"
            );
            assert_eq!(
                cmavo.primary_selmaho(),
                Some(selmaho),
                "{representative} primary class"
            );
        }

        let mut class_names = BTreeSet::new();
        let mut words = BTreeSet::new();
        for entry in jbotci_dictionary_data::english().entries() {
            if entry.word_type != WordType::Cmavo || entry.user.username != "officialdata" {
                continue;
            }
            let raw = entry
                .selmaho
                .unwrap_or_else(|| panic!("official cmavo {} has no class", entry.word));
            let class = raw
                .0
                .split(|ch: char| ch.is_ascii_digit())
                .next()
                .unwrap_or_else(|| panic!("empty class for {}", entry.word));
            assert!(!class.is_empty(), "empty class for {}", entry.word);
            class_names.insert(class.to_owned());
            words.insert(entry.word.to_owned());
            let selmaho =
                Selmaho::from_name(class).unwrap_or_else(|| panic!("no class named {class}"));
            let cmavo = Cmavo::from_text(entry.word)
                .unwrap_or_else(|| panic!("no cmavo {} in class {class}", entry.word));
            assert!(selmaho.contains(cmavo), "{} is not in {class}", entry.word);
            assert_eq!(
                cmavo.primary_selmaho(),
                Some(selmaho),
                "{} primary class",
                entry.word
            );
        }
        assert_eq!(words.len(), 598, "distinct official cmavo");
        assert_eq!(class_names, headings);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn standalone_interlinear_glosses_have_parse_links() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let section = cll_lookup_section(site, "section-index").expect("section should exist");
        let parse_hrefs = collect_interlinear_parse_hrefs(site, &section.blocks);

        assert!(!parse_hrefs.is_empty());
        assert!(
            parse_hrefs
                .iter()
                .all(|href| href.starts_with("../gentufa?text=") && !href.contains("dialect="))
        );
        assert!(
            render_section(
                site,
                section,
                CllRenderTarget::Html(CllLinkRenderMode::Web),
                LojbanOrthography::Latin,
            )
            .contains("class=\"cll-parse-example spa-cll-link spa-cll-link-parse\"")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn jbophrase_examples_have_parse_links() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let example = cll_lookup_example(site, "c19e11d6").expect("example should exist");

        let parse_href = example
            .parse_href
            .as_deref()
            .expect("example should have parse link");
        assert!(parse_href.contains("ba%27e%20mi%20viska%20la%20.djordj."));
        assert!(!parse_href.contains("dialect="));
        assert!(
            render_example(
                site,
                example,
                CllRenderTarget::Html(CllLinkRenderMode::Web),
                LojbanOrthography::Latin,
            )
            .contains("class=\"cll-parse-example spa-cll-link spa-cll-link-parse\"")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn multiline_interlinear_examples_align_every_word_row() {
        // Example 16.45 has two `jbo` lines and one `gloss` line. Like the
        // book's own build, all three rows form one word-by-word table.
        let site = embedded_cll_site().expect("embedded CLL should load");
        let section = cll_lookup_section(site, "section-quantifier-grouping")
            .expect("quantifier grouping section should exist");

        let markdown = render_section(
            site,
            section,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
            LojbanOrthography::Latin,
        );
        assert!(markdown.contains("### Example 16.45"));
        let table = concat!(
            "|  | ci | gerku | ce'e | re | nanmu |  | cu | batci |\n",
            "| --- | --- | --- | --- | --- | --- | --- | --- | --- |\n",
            "| nu'i | ci | gerku |  | re | nanmu | [nu'u] | cu | batci |\n",
            "|  | Three | dogs | [plus] | two | men, |  |  | bite. |\n",
        );
        assert!(markdown.contains(table), "{markdown}");
        assert!(!markdown.contains("]("));

        let html = render_section(
            site,
            section,
            CllRenderTarget::Html(CllLinkRenderMode::Web),
            LojbanOrthography::Latin,
        );
        let example_start = html
            .find("Example 16.45")
            .expect("Example 16.45 should render in HTML");
        let example_end = html[example_start..]
            .find("</figure>")
            .map(|offset| example_start + offset)
            .expect("example figure should close");
        let example_html = &html[example_start..example_end];
        assert!(example_html.contains("cll-interlinear-table"));
        assert_eq!(
            example_html
                .matches("<tr class=\"cll-interlinear-row")
                .count(),
            3,
            "{example_html}"
        );
        assert!(!example_html.contains("cll-interlinear-itemized"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn literal_layout_blocks_preserve_lines_and_alignment() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let section =
            cll_lookup_section(site, "section-scalar-negation").expect("section should exist");
        let expected = concat!(
            "Affirmations (positive)      Negations (negative)\n",
            "|-----------|-----------|-----------|-----------|\n",
            "All       Most        Some         Few       None\n",
            "Excellent Good        Fair         Poor     Awful",
        );
        let code_text = section
            .blocks
            .iter()
            .find_map(|block| match block {
                CllBlock::Code { text, .. } if text.contains("Affirmations") => Some(text),
                _ => None,
            })
            .expect("scale literal layout should be a code block");

        assert_eq!(code_text, expected);

        let markdown = render_section(
            site,
            section,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
            LojbanOrthography::Latin,
        );
        assert!(markdown.contains(&format!("```\n{expected}\n```")));
        assert!(
            !markdown
                .contains("Affirmations (positive) Negations (negative) |-----------|-----------|")
        );

        let html = render_section(
            site,
            section,
            CllRenderTarget::Html(CllLinkRenderMode::Web),
            LojbanOrthography::Latin,
        );
        assert!(html.contains(&format!(
            "<pre class=\"cll-code\"><code>{expected}</code></pre>"
        )));
    }

    /// Example 15.112 continues its first gloss in a second one. No text
    /// that the import builds from its lines keeps the continuation mark:
    /// not its lines, its Lojban or plain text, nor the text of section
    /// 15.10 that holds it.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_texts_of_a_continued_example_hold_no_continuation_mark() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let example = cll_lookup_example(site, "c15e10d15").expect("example 15.112 exists");
        let texts = example
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            texts,
            [
                "xu do sisti lozu'o",
                "is-it-true-that: you cease the-activity-of",
                "do rapydarxi lodo fetspe",
                "you repeat-hitting your female-spouse?",
                "Have you stopped beating your wife?",
            ]
        );
        assert_eq!(
            example.lojban,
            "xu do sisti lozu'o\ndo rapydarxi lodo fetspe"
        );
        assert_eq!(example.plain_text, texts.join("\n"));
        let section =
            cll_lookup_section(site, "section-metalinguistic-negation").expect("15.10 exists");
        assert!(
            section
                .plain_text
                .contains("do rapydarxi lodo fetspe you repeat-hitting your"),
            "{}",
            section.plain_text
        );
        assert!(!section.plain_text.contains("… do rapydarxi"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn north_wind_section_omits_hidden_vocabulary_dump() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let section = cll_lookup_section(site, "section-north-wind").expect("section should exist");
        assert!(!section.plain_text.contains(".alf."));
        assert!(!blocks_plain_text(site, &section.blocks).contains(".alf."));
        assert!(
            !render_section(
                site,
                section,
                CllRenderTarget::Html(CllLinkRenderMode::Web),
                LojbanOrthography::Latin,
            )
            .contains(".alf.")
        );
        assert!(
            !render_section(
                site,
                section,
                CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
                LojbanOrthography::Latin,
            )
            .contains(".alf.")
        );
        assert!(
            site.search_chunks
                .iter()
                .filter(|chunk| chunk.section_id == "section-north-wind")
                .all(|chunk| !chunk.text.contains(".alf."))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chrestomathy_table_source_cells_have_baseline_parse_links() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let section = cll_lookup_section(site, "section-north-wind").expect("section should exist");
        let parse_hrefs = collect_table_parse_hrefs(site, &section.blocks);
        assert!(!parse_hrefs.is_empty());
        assert!(
            parse_hrefs
                .iter()
                .all(|href| href.starts_with("../gentufa?text=") && !href.contains("dialect="))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chrestomathy_metadata_has_no_overlaps_and_covers_source_rows() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        for metadata in &chrestomathy_metadata().section {
            let section =
                cll_lookup_section(site, &metadata.id).expect("metadata section should exist");
            assert_chrestomathy_area_metadata_is_disjoint(metadata, CllTableRowArea::Header);
            assert_chrestomathy_area_metadata_is_disjoint(metadata, CllTableRowArea::Body);
            let (header_rows, body_rows) = first_table_rows(section);
            assert_chrestomathy_rows_are_covered(
                site,
                metadata,
                CllTableRowArea::Header,
                header_rows,
            );
            assert_chrestomathy_rows_are_covered(site, metadata, CllTableRowArea::Body, body_rows);
            assert_chrestomathy_metadata_rows_exist(metadata, CllTableRowArea::Header, header_rows);
            assert_chrestomathy_metadata_rows_exist(metadata, CllTableRowArea::Body, body_rows);
        }
    }

    #[test]
    #[ignore = "corpus-wide chrestomathy parse target check is useful but too long for default test runs"]
    #[requires(true)]
    #[ensures(true)]
    fn chrestomathy_metadata_group_and_section_parse_targets_parse() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        for metadata in &chrestomathy_metadata().section {
            let section =
                cll_lookup_section(site, &metadata.id).expect("metadata section should exist");
            for group in chrestomathy_section_group_texts(site, section) {
                let data!(CllChrestomathyGroupText { group_id, text, .. }) = group.into_data();
                assert_parseable_chrestomathy_text(&group_id, &text);
            }
            let section_text = chrestomathy_section_group_texts(site, section)
                .into_iter()
                .map(|group| group.into_data().text)
                .collect::<Vec<_>>()
                .join("\n");
            assert_parseable_chrestomathy_text(&section.section_id, &section_text);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chrestomathy_grouped_rows_render_single_parse_button_and_group_classes() {
        // In the poem, line 9 opens with `fa` and continues line 8's bridi, so
        // the two are one parse target with a single button on the first row.
        let site = embedded_cll_site().expect("embedded CLL should load");
        let section = cll_lookup_section(site, "section-soft-rains").expect("section should exist");
        let (_header_rows, body_rows) = first_table_rows(section);
        let row_8_group = body_rows[7][0]
            .parse_group
            .as_ref()
            .expect("row 8 should have parse group");
        let row_9_group = body_rows[8][0]
            .parse_group
            .as_ref()
            .expect("row 9 should have parse group");
        assert_eq!(row_8_group.group_id, row_9_group.group_id);
        assert_eq!(row_8_group.row_count, 2);
        assert_eq!(row_8_group.row_index, 0);
        assert_eq!(row_9_group.row_index, 1);
        assert!(body_rows[7][0].parse_href.is_some());
        assert!(body_rows[8][0].parse_href.is_none());

        let html = render_section(
            site,
            section,
            CllRenderTarget::Html(CllLinkRenderMode::Web),
            LojbanOrthography::Latin,
        );
        assert!(html.contains("cll-parse-section"));
        assert!(html.contains("cll-parse-group-start"));
        assert!(html.contains("cll-parse-group-continuation"));
        assert!(html.contains("cll-parse-group-link"));
        assert!(html.contains("data-cll-parse-group=\"section-soft-rains-body-7-8-9\""));
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_chrestomathy_area_metadata_is_disjoint(
        metadata: &CllChrestomathySectionMetadata,
        area: CllTableRowArea,
    ) {
        let mut covered = BTreeSet::new();
        for group in chrestomathy_area_groups(metadata, area) {
            for row in group {
                assert!(
                    covered.insert(*row),
                    "{} {} row {} is listed more than once",
                    metadata.id,
                    chrestomathy_area_label(area),
                    row
                );
            }
        }
        for row in chrestomathy_area_no_parse_rows(metadata, area) {
            assert!(
                covered.insert(*row),
                "{} {} row {} is both parseable and no-parse",
                metadata.id,
                chrestomathy_area_label(area),
                row
            );
        }
    }

    #[requires(true)]
    #[ensures(ret.iter().all(|cell| !cell.is_empty()))]
    fn cmavo_list_row_texts(row: &[CllCmavoListCell]) -> Vec<String> {
        row.iter()
            .map(|cell| match cell.as_data() {
                data!(CllCmavoListCell::Word { inlines, .. })
                | data!(CllCmavoListCell::Adjacent { inlines, .. }) => {
                    cmavo_cell_plain_text(inlines)
                }
                data!(CllCmavoListCell::Other { inlines, .. }) => inline_plain_text(inlines),
            })
            .filter(|cell| !cell.is_empty())
            .collect()
    }

    #[requires(true)]
    #[ensures(ret.iter().all(|cell| !cell.is_empty()))]
    fn inline_row_texts(row: &[Vec<CllInline>]) -> Vec<String> {
        row.iter()
            .map(|cell| inline_plain_text(cell))
            .filter(|cell| !cell.is_empty())
            .collect()
    }

    /// The inverse check has to be provable on its own. In the corpus the
    /// stronger `parse_table_block` postcondition fires first when headers are
    /// dropped, so this exercises the metadata rule directly: a declared header
    /// group against an empty header area is a failure.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn metadata_naming_a_row_the_table_does_not_have_is_a_failure() {
        let metadata = new!(CllChrestomathySectionMetadata {
            id: "section-probe".to_owned(),
            header_groups: vec![vec![1]],
            body_groups: Vec::new(),
            header_no_parse: Vec::new(),
            body_no_parse: Vec::new(),
        });

        // One header row present: the declaration is satisfied.
        assert_chrestomathy_metadata_rows_exist(
            &metadata,
            CllTableRowArea::Header,
            &[vec![new!(CllTableCell {
                language: None,
                blocks: Vec::new(),
                col_span: None,
                row_span: None,
                parse_href: None,
                parse_group: None,
            })]],
        );

        // No header rows at all - the shape the dropped-`thead` bug produced.
        let empty = std::panic::catch_unwind(|| {
            assert_chrestomathy_metadata_rows_exist(&metadata, CllTableRowArea::Header, &[]);
        });
        assert!(
            empty.is_err(),
            "a declared header group with no imported header rows must fail"
        );
    }

    /// The inverse of `assert_chrestomathy_rows_are_covered`: every row the
    /// metadata names has to exist in the imported table.
    ///
    /// Coverage alone is one-directional. It walks the rows the importer
    /// produced, so when an area imports as empty it asserts nothing at all -
    /// which is precisely why `header_groups = [[1]]` sat in this file for a
    /// whole edition while the importer was dropping every `thead`. Naming a
    /// row that does not exist is now a failure in its own right.
    #[requires(true)]
    #[ensures(true)]
    fn assert_chrestomathy_metadata_rows_exist(
        metadata: &CllChrestomathySectionMetadata,
        area: CllTableRowArea,
        rows: &[Vec<CllTableCell>],
    ) {
        for row_index in chrestomathy_area_groups(metadata, area)
            .iter()
            .flatten()
            .chain(chrestomathy_area_no_parse_rows(metadata, area))
        {
            assert!(
                *row_index > 0 && *row_index <= rows.len(),
                "{} names {} row {}, but the imported table has {} such row(s)",
                metadata.id,
                chrestomathy_area_label(area),
                row_index,
                rows.len()
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_chrestomathy_rows_are_covered(
        site: &CllSite,
        metadata: &CllChrestomathySectionMetadata,
        area: CllTableRowArea,
        rows: &[Vec<CllTableCell>],
    ) {
        let covered = chrestomathy_area_groups(metadata, area)
            .iter()
            .flatten()
            .copied()
            .chain(
                chrestomathy_area_no_parse_rows(metadata, area)
                    .iter()
                    .copied(),
            )
            .collect::<BTreeSet<_>>();
        let no_parse = chrestomathy_area_no_parse_rows(metadata, area)
            .iter()
            .copied()
            .collect::<BTreeSet<_>>();
        for (index, row) in rows.iter().enumerate() {
            let row_index = index + 1;
            let Some(text) = chrestomathy_table_source_cell_text(site, row) else {
                continue;
            };
            assert!(
                covered.contains(&row_index),
                "{} {} row {} is missing metadata: {}",
                metadata.id,
                chrestomathy_area_label(area),
                row_index,
                text
            );
            let parse_group = row.first().and_then(|cell| cell.parse_group.as_ref());
            if no_parse.contains(&row_index) {
                assert!(
                    parse_group.is_none(),
                    "no-parse rows should not have groups"
                );
            } else {
                assert!(parse_group.is_some(), "parseable rows should have groups");
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_parseable_chrestomathy_text(label: &str, text: &str) {
        let words = segment_words_with_modifiers(text)
            .unwrap_or_else(|error| panic!("{label} morphology failed: {error:?}"));
        parse_syntax_tree_with_options(&words, &ParseOptions::default())
            .unwrap_or_else(|error| panic!("{label} syntax failed: {error:?}"));
    }

    #[requires(true)]
    #[ensures(!ret.0.is_empty() || !ret.1.is_empty())]
    fn first_table_rows(section: &CllSection) -> (&[Vec<CllTableCell>], &[Vec<CllTableCell>]) {
        section
            .blocks
            .iter()
            .find_map(|block| match block {
                CllBlock::Table {
                    header_rows,
                    body_rows,
                    ..
                } => Some((header_rows.as_slice(), body_rows.as_slice())),
                _ => None,
            })
            .expect("chrestomathy section should have a table")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_word_search_uses_normalized_terms_and_targets() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let matches = cukta_word_search_matches(
            site,
            ".lojban.",
            CuktaSearchWindow::first(5),
            CuktaTargetFilter {
                sections: true,
                paragraphs: false,
                examples: false,
            },
        );
        assert!(!matches.is_empty());
        assert!(
            matches
                .iter()
                .all(|item| item.chunk.kind == CllSearchChunkKind::Section)
        );
        assert!(collect_tagged_words("lojbanh").contains("lojban'"));
        assert!(collect_tagged_words("coi").contains("шой"));
        assert_eq!(normalize_valsis_query("\u{ed86}\u{eda8}"), "coi");

        let bapli = cukta_word_search_matches(
            site,
            "bapli",
            CuktaSearchWindow::first(MAX_CUKTA_RESULT_COUNT),
            CuktaTargetFilter::default(),
        );
        assert!(
            bapli.iter().any(|item| {
                item.chunk.kind == CllSearchChunkKind::Section
                    && item.chunk.section_id == "section-all-BAI"
            }),
            "bapli is the gismu linked from section 9.17"
        );

        let non_latin_matches = cukta_word_search_matches(
            site,
            "\u{ed86}\u{eda8}",
            CuktaSearchWindow::first(5),
            CuktaTargetFilter::default(),
        );
        assert!(!non_latin_matches.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_window_into_a_word_search_is_that_stretch_of_the_whole_result() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let whole = cukta_word_search_matches(
            site,
            "lojban",
            CuktaSearchWindow::first(MAX_CUKTA_RESULT_COUNT),
            CuktaTargetFilter::default(),
        );
        assert!(
            whole.len() > 20,
            "the fixture needs several pages: {}",
            whole.len()
        );

        // The fifth page of the same result list, asked for as itself.
        let window = cukta_word_search_matches(
            site,
            "lojban",
            CuktaSearchWindow::after(20, 6),
            CuktaTargetFilter::default(),
        );
        assert_eq!(
            window
                .iter()
                .map(|matched| (matched.rank, matched.chunk.anchor_id.as_str()))
                .collect::<Vec<_>>(),
            whole[20..26]
                .iter()
                .map(|matched| (matched.rank, matched.chunk.anchor_id.as_str()))
                .collect::<Vec<_>>(),
            "a windowed match keeps its place in the whole result list"
        );

        // A window past the end holds nothing rather than the last page over
        // again, and the count of results is not what was fetched.
        let past_the_end = cukta_search(
            site,
            CuktaSearchMode::Word,
            "lojban",
            CuktaSearchWindow::after(whole.len(), 6),
            CuktaTargetFilter::default(),
        );
        assert!(past_the_end.matches.is_empty() && !past_the_end.has_more);
    }

    #[requires(true)]
    #[ensures(!ret.section_id.is_empty())]
    fn test_section_context() -> SectionParseContext {
        SectionParseContext {
            chapter_id: "chapter-test".to_owned(),
            division: CllDivision::Chapter {
                number: NonZeroU16::new(1).expect("test chapter number is non-zero"),
            },
            section_id: "section-test".to_owned(),
            section_number: Some(CllSectionNumber::Section {
                chapter: NonZeroU16::new(1).expect("test chapter number is non-zero"),
                index: NonZeroUsize::new(1).expect("test section index is non-zero"),
            }),
            section_title: "Test".to_owned(),
            source_path: "test.xml".to_owned(),
        }
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|(_, id)| !id.is_empty()))]
    fn first_example_block(blocks: &[CllBlock]) -> Option<(&CllBlock, &str)> {
        for block in blocks {
            match block {
                CllBlock::Example { example_id } => return Some((block, example_id)),
                CllBlock::List { items, .. } => {
                    for item in items {
                        if let Some(found) = first_example_block(item) {
                            return Some(found);
                        }
                    }
                }
                CllBlock::Table {
                    header_rows,
                    body_rows,
                    ..
                } => {
                    for cell in header_rows.iter().chain(body_rows.iter()).flatten() {
                        if let Some(found) = first_example_block(&cell.blocks) {
                            return Some(found);
                        }
                    }
                }
                CllBlock::VariableList { entries, .. } => {
                    for entry in entries {
                        if let Some(found) = first_example_block(&entry.blocks) {
                            return Some(found);
                        }
                    }
                }
                CllBlock::Rule { body, .. } | CllBlock::BlockQuote { blocks: body, .. } => {
                    if let Some(found) = first_example_block(body) {
                        return Some(found);
                    }
                }
                _ => {}
            }
        }
        None
    }

    #[requires(!anchor_id.is_empty())]
    #[ensures(true)]
    fn count_paragraph_anchor(blocks: &[CllBlock], anchor_id: &str) -> usize {
        blocks
            .iter()
            .map(|block| match block {
                CllBlock::Paragraph {
                    anchor_id: Some(id),
                    ..
                } if id == anchor_id => 1,
                CllBlock::List { items, .. } => items
                    .iter()
                    .map(|item| count_paragraph_anchor(item, anchor_id))
                    .sum(),
                CllBlock::Table {
                    header_rows,
                    body_rows,
                    ..
                } => header_rows
                    .iter()
                    .chain(body_rows.iter())
                    .flatten()
                    .map(|cell| count_paragraph_anchor(&cell.blocks, anchor_id))
                    .sum(),
                CllBlock::VariableList { entries, .. } => entries
                    .iter()
                    .map(|entry| count_paragraph_anchor(&entry.blocks, anchor_id))
                    .sum(),
                CllBlock::Rule { body, .. } | CllBlock::BlockQuote { blocks: body, .. } => {
                    count_paragraph_anchor(body, anchor_id)
                }
                _ => 0,
            })
            .sum()
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_table_parse_hrefs(site: &CllSite, blocks: &[CllBlock]) -> Vec<String> {
        let mut hrefs = Vec::new();
        for block in blocks {
            match block {
                CllBlock::Table {
                    header_rows,
                    body_rows,
                    ..
                } => {
                    for row in header_rows.iter().chain(body_rows.iter()) {
                        for cell in row {
                            if let Some(parse_href) = &cell.parse_href {
                                hrefs.push(parse_href.clone());
                            }
                            hrefs.extend(collect_table_parse_hrefs(site, &cell.blocks));
                        }
                    }
                }
                CllBlock::List { items, .. } => {
                    for item in items {
                        hrefs.extend(collect_table_parse_hrefs(site, item));
                    }
                }
                CllBlock::Example { example_id } => {
                    if let Some(example) = cll_lookup_example(site, example_id) {
                        hrefs.extend(collect_table_parse_hrefs(site, &example.blocks));
                    }
                }
                CllBlock::BlockQuote { blocks, .. } | CllBlock::Rule { body: blocks, .. } => {
                    hrefs.extend(collect_table_parse_hrefs(site, blocks));
                }
                CllBlock::VariableList { entries, .. } => {
                    for entry in entries {
                        hrefs.extend(collect_table_parse_hrefs(site, &entry.blocks));
                    }
                }
                _ => {}
            }
        }
        hrefs
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_interlinear_parse_hrefs(site: &CllSite, blocks: &[CllBlock]) -> Vec<String> {
        let mut hrefs = Vec::new();
        for block in blocks {
            match block {
                CllBlock::InterlinearGloss { parse_href, .. } => {
                    if let Some(parse_href) = parse_href {
                        hrefs.push(parse_href.clone());
                    }
                }
                CllBlock::List { items, .. } => {
                    for item in items {
                        hrefs.extend(collect_interlinear_parse_hrefs(site, item));
                    }
                }
                CllBlock::Example { example_id } => {
                    if let Some(example) = cll_lookup_example(site, example_id) {
                        hrefs.extend(collect_interlinear_parse_hrefs(site, &example.blocks));
                    }
                }
                CllBlock::BlockQuote { blocks, .. } | CllBlock::Rule { body: blocks, .. } => {
                    hrefs.extend(collect_interlinear_parse_hrefs(site, blocks));
                }
                CllBlock::Table {
                    header_rows,
                    body_rows,
                    ..
                } => {
                    for row in header_rows.iter().chain(body_rows.iter()) {
                        for cell in row {
                            hrefs.extend(collect_interlinear_parse_hrefs(site, &cell.blocks));
                        }
                    }
                }
                CllBlock::VariableList { entries, .. } => {
                    for entry in entries {
                        hrefs.extend(collect_interlinear_parse_hrefs(site, &entry.blocks));
                    }
                }
                _ => {}
            }
        }
        hrefs
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn semantic_search_is_disabled() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let output = cukta_search(
            site,
            CuktaSearchMode::Meaning,
            "lojban",
            CuktaSearchWindow::first(10),
            CuktaTargetFilter::default(),
        );
        assert!(output.matches.is_empty());
        assert_eq!(
            output.message.as_deref(),
            Some("Meaning search is not available yet.")
        );
    }

    /// An unlinked bracket is one text node. Markdown leaves the brackets as text.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn unlinked_brackets_render_as_one_text_node() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let brackets = plain_paragraph(vec![CllInline::Text("[pino'o]".to_owned())], "[pino'o]");
        assert_eq!(inline_plain_text(paragraph_inlines(&brackets)), "[pino'o]");
        assert_eq!(
            render_block_html(site, &brackets, CllLinkRenderMode::Web),
            "<p class=\"cll-para\">[pino'o]</p>"
        );
        assert_eq!(github_markdown(site, &brackets), "[pino'o]\n\n");
        assert!(!github_markdown(site, &brackets).contains("]("));

        let linked = plain_paragraph(
            vec![
                CllInline::Text("[".to_owned()),
                CllInline::Link {
                    target: "jundi".to_owned(),
                    inlines: vec![CllInline::Text("jundi".to_owned())],
                    kind: CllLinkKind::Dictionary,
                },
                CllInline::Text("]".to_owned()),
            ],
            "[jundi]",
        );
        assert_eq!(inline_plain_text(paragraph_inlines(&linked)), "[jundi]");
        assert_eq!(cmavo_cell_plain_text(paragraph_inlines(&linked)), "[jundi]");
        let markdown = github_markdown(site, &linked);
        assert_eq!(markdown, "[jundi]\n\n");
        assert!(!markdown.contains("]("));
        assert!(!markdown.contains("\\["));
        assert!(!markdown.contains("\\]"));

        let phrase = plain_paragraph(
            vec![CllInline::Text("[cmavo: mi]".to_owned())],
            "[cmavo: mi]",
        );
        assert_eq!(github_markdown(site, &phrase), "[cmavo: mi]\n\n");
    }

    /// An ordinary cell keeps paragraph spacing, which is the spacing of the
    /// source. An unlinked bracket word cell keeps the Lojban span. An empty
    /// link target does not panic.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ordinary_cells_keep_spaces_and_unlinked_brackets_keep_lojban_style() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let klama = vec![
            CllInline::Text("[ ".to_owned()),
            CllInline::Link {
                target: "klama".to_owned(),
                inlines: vec![CllInline::Text("klama".to_owned())],
                kind: CllLinkKind::Dictionary,
            },
            CllInline::Text(" ]".to_owned()),
        ];
        let block = CllBlock::CmavoList {
            id: None,
            titles: Vec::new(),
            headers: Vec::new(),
            rows: vec![vec![
                new!(CllCmavoListCell::Word {
                    inlines: vec![
                        CllInline::Text("[".to_owned()),
                        CllInline::Link {
                            target: "jundi".to_owned(),
                            inlines: vec![CllInline::Text("jundi".to_owned())],
                            kind: CllLinkKind::Dictionary,
                        },
                        CllInline::Text("]".to_owned()),
                    ],
                    valsi_words: Vec::new(),
                }),
                new!(CllCmavoListCell::Other {
                    inlines: klama.clone(),
                    language: None,
                }),
                new!(CllCmavoListCell::Other {
                    inlines: vec![CllInline::Text("[idiom]".to_owned())],
                    language: None,
                }),
                new!(CllCmavoListCell::Word {
                    inlines: vec![CllInline::Text("[pino'o]".to_owned())],
                    valsi_words: Vec::new(),
                }),
                new!(CllCmavoListCell::Word {
                    inlines: vec![CllInline::Link {
                        target: String::new(),
                        inlines: vec![CllInline::Text(".".to_owned())],
                        kind: CllLinkKind::Dictionary,
                    }],
                    valsi_words: Vec::new(),
                }),
            ]],
        };
        let plain = blocks_plain_text(site, &[block]);
        assert!(plain.contains("[jundi]"));
        assert!(plain.contains("[ klama ]"));
        assert!(plain.contains("[idiom]"));
        assert!(plain.contains("[pino'o]"));
        assert!(!plain.contains("[klama]"));

        let unlinked = CllBlock::CmavoList {
            id: None,
            titles: Vec::new(),
            headers: Vec::new(),
            rows: vec![vec![new!(CllCmavoListCell::Word {
                inlines: vec![CllInline::Text("[pino'o]".to_owned())],
                valsi_words: Vec::new(),
            })]],
        };
        let html = render_block_html(site, &unlinked, CllLinkRenderMode::Web);
        assert!(
            html.contains(
                "<td>[<span class=\"spa-cll-jbophrase\" lang=\"jbo\">pino'o</span>]</td>"
            )
        );

        let idiom = CllBlock::CmavoList {
            id: None,
            titles: Vec::new(),
            headers: Vec::new(),
            rows: vec![vec![new!(CllCmavoListCell::Other {
                inlines: vec![CllInline::Text("[idiom]".to_owned())],
                language: None,
            })]],
        };
        let idiom_html = render_block_html(site, &idiom, CllLinkRenderMode::Web);
        assert!(idiom_html.contains("<td>[idiom]</td>"));
        assert!(!idiom_html.contains("spa-cll-jbophrase"));
    }

    /// Plain markdown keeps bracket characters in cmavo cells and in glosses.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn plain_markdown_keeps_brackets_in_cmavo_cells_and_glosses() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let vocative = cll_lookup_section(site, "section-vocative-scales")
            .expect("section 13.14 should exist");
        let vocative_plain = render_section(
            site,
            vocative,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
            LojbanOrthography::Latin,
        );
        assert!(vocative_plain.contains("[jundi]"));
        assert!(!vocative_plain.contains("\\[jundi\\]"));
        assert!(!vocative_plain.contains("](../vlacku/jundi)"));

        let content_words = cll_lookup_section(site, "section-content-words-brivla")
            .expect("section 5.1 should exist");
        let content_words_plain = render_section(
            site,
            content_words,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
            LojbanOrthography::Latin,
        );
        assert!(content_words_plain.contains("| You | are-a-mother-of | me |"));
        assert!(content_words_plain.contains("| That | is-a-(boat)-schooner. |"));
        assert!(!content_words_plain.contains("\\["));
        assert!(!content_words_plain.contains("\\]"));

        let place_conversion = cll_lookup_section(site, "section-place-conversion")
            .expect("section 5.11 should exist");
        let place_conversion_plain = render_section(
            site,
            place_conversion,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
            LojbanOrthography::Latin,
        );
        // Two gloss lines under one Lojban line form one table, the line that
        // starts with "…" joins the line before it, and a place joins the
        // word it is written against.
        assert!(
            place_conversion_plain.contains(concat!(
                "| lo | zarci | cu | se | ke | cadzu | klama | [ke'e] | la | .alis. |\n",
                "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n",
                "| The | market |  | is-a-[swap x₁/x₂] | ( | walker | type-of-goer-to | ) ",
                "| that-named | Alice. |\n",
                "| The | market |  |  |  | is-walkingly | gone-to-by |  | that-named | Alice. |\n",
            )),
            "{place_conversion_plain}"
        );
        assert!(place_conversion_plain.contains("| You | [swap x₁ and x₂] | love | me. |"));
        assert!(!place_conversion_plain.contains("\\["));
        assert!(!place_conversion_plain.contains("\\]"));

        let mekso = cll_lookup_section(site, "section-connectives-within-mekso")
            .expect("section 18.17 should exist");
        let mekso_plain = render_section(
            site,
            mekso,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
            LojbanOrthography::Latin,
        );
        assert!(mekso_plain.contains(
            "| then | the-number | x | equals | the-number | [ | the-negation-of( | b | ) |"
        ));
        assert!(!mekso_plain.contains("\\["));
        assert!(!mekso_plain.contains("\\]"));
    }

    /// CLL 9.17 is the BAI table. Every row links its cmavo and its gismu.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bai_table_links_every_cmavo_and_gismu() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let section =
            cll_lookup_section(site, "section-all-BAI").expect("section 9.17 should exist");
        let rows = section
            .blocks
            .iter()
            .find_map(|block| match block {
                CllBlock::CmavoList { rows, .. } => Some(rows),
                _ => None,
            })
            .expect("section 9.17 should contain the BAI table");

        assert!(!rows.is_empty());
        for (index, row) in rows.iter().enumerate() {
            assert!(
                row.len() >= 2,
                "row {index} has the cmavo and gismu columns"
            );
            assert!(
                whole_cell_dictionary_link(row[0].inlines()).is_some(),
                "row {index} cmavo {} links once",
                inline_plain_text(row[0].inlines())
            );
            let gismu = inline_plain_text(row[1].inlines());
            if gismu == "-----" {
                assert!(
                    !inlines_have_link_kind(row[1].inlines(), CllLinkKind::Dictionary),
                    "row {index} keeps the gismu placeholder as plain text"
                );
            } else {
                assert!(
                    whole_cell_dictionary_link(row[1].inlines()).is_some(),
                    "row {index} gismu {gismu} links once"
                );
            }
            for cell in row.iter().skip(2) {
                assert!(
                    !inlines_have_link_kind(cell.inlines(), CllLinkKind::Dictionary),
                    "row {index} modal place stays plain: {}",
                    inline_plain_text(cell.inlines())
                );
            }
        }

        let html = render_section(
            site,
            section,
            CllRenderTarget::Html(CllLinkRenderMode::Web),
            LojbanOrthography::Latin,
        );
        let markdown = render_section(
            site,
            section,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
            LojbanOrthography::Latin,
        );
        for word in [
            "ba'i", "basti", "bai", "bapli", "do'e", "ra'a", "srana", "ra'i", "krasi",
        ] {
            let anchor = format!(
                "<a href=\"../vlacku/{word}\" class=\"spa-cll-link spa-cll-link-dictionary\">{word}</a>"
            );
            assert!(html.contains(&anchor), "{word} html link");
            assert!(markdown.contains(word), "{word} markdown text");
            assert!(
                !markdown.contains(&format!("[{word}](")),
                "{word} markdown has no link"
            );
        }
        assert!(html.contains("<td><a href=\"../vlacku/do'e\" class=\"spa-cll-link spa-cll-link-dictionary\">do'e</a></td><td>-----</td>"));
        assert!(html.contains("<td><a href=\"../vlacku/ra'a\" class=\"spa-cll-link spa-cll-link-dictionary\">ra'a</a></td><td><a href=\"../vlacku/srana\" class=\"spa-cll-link spa-cll-link-dictionary\">srana</a></td>"));
        assert!(html.contains("<td><a href=\"../vlacku/ra'i\" class=\"spa-cll-link spa-cll-link-dictionary\">ra'i</a></td><td><a href=\"../vlacku/krasi\" class=\"spa-cll-link spa-cll-link-dictionary\">krasi</a></td>"));
        assert!(!html.contains("href=\"../vlacku/-----\""));
    }

    /// The vendored book has 997 cmavo-entry rows. This counts the links.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vendored_cmavo_table_cells_link_only_dictionary_spellings() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let mut row_count = 0usize;
        let mut cell_count = 0usize;
        let mut counts = CmavoCellCounts {
            linked: 0,
            bracketed: 0,
            plain: 0,
            adjacent: 0,
            unlinked: BTreeMap::new(),
        };
        let mut preserved_dictionary = 0usize;
        let mut preserved_rafsi = 0usize;
        let mut mixed_language_cells = 0usize;

        assert_eq!(site.chapters.len(), EMBEDDED_CLL_CHAPTERS.len());
        for ((source_path, _, compressed), chapter) in
            EMBEDDED_CLL_CHAPTERS.iter().zip(&site.chapters)
        {
            let xml = decode_chapter_xml(compressed).expect("embedded chapter should decode");
            let xml = sanitize_xml_entities(&xml);
            let document = Document::parse(&xml)
                .unwrap_or_else(|error| panic!("{source_path} should parse: {error}"));
            let xml_lists = xml_cmavo_lists(document.root_element());
            let mut model_lists = Vec::new();
            collect_model_cmavo_lists(site, &chapter.prelude_blocks, &mut model_lists);
            for section_id in &chapter.root_section_ids {
                collect_section_cmavo_lists(site, section_id, &mut model_lists);
            }
            assert_eq!(
                xml_lists.len(),
                model_lists.len(),
                "{source_path}: cmavo list count"
            );

            for (list_index, (xml_rows, model_list)) in
                xml_lists.iter().zip(&model_lists).enumerate()
            {
                for header in model_list.headers {
                    preserved_dictionary += link_kind_count(header, CllLinkKind::Dictionary);
                    preserved_rafsi += link_kind_count(header, CllLinkKind::Rafsi);
                }
                assert_eq!(
                    xml_rows.len(),
                    model_list.rows.len(),
                    "{source_path} list {list_index}: row count"
                );
                for (row_index, (xml_row, model_row)) in
                    xml_rows.iter().zip(model_list.rows).enumerate()
                {
                    row_count += 1;
                    assert!(
                        model_row.len() >= xml_row.len(),
                        "{source_path} list {list_index} row {row_index}: model row is shorter"
                    );
                    for cell in &model_row[xml_row.len()..] {
                        assert!(
                            cell.inlines().is_empty(),
                            "{source_path} list {list_index} row {row_index}: padding is not empty"
                        );
                    }
                    for (cell_index, (xml_cell, model_cell)) in
                        xml_row.iter().zip(model_row).enumerate()
                    {
                        cell_count += 1;
                        let label = format!(
                            "{source_path} list {list_index} row {row_index} cell {cell_index} <{}> {}",
                            xml_cell.tag, xml_cell.text
                        );
                        if (xml_cell.tag == "cmavo" || xml_cell.tag == "gismu")
                            && xml_cell.other_language
                        {
                            // A word column that holds another language is
                            // not one Lojban word, so it is an ordinary cell.
                            let data!(CllCmavoListCell::Other { inlines, .. }) =
                                model_cell.as_data()
                            else {
                                panic!("{label} mixes languages, so it is an ordinary cell");
                            };
                            assert!(
                                !inlines_have_link_kind(inlines, CllLinkKind::Rafsi),
                                "{label} links a rafsi"
                            );
                            mixed_language_cells += 1;
                        } else if xml_cell.tag == "cmavo" || xml_cell.tag == "gismu" {
                            let (inlines, adjacent) = match model_cell.as_data() {
                                data!(CllCmavoListCell::Word { inlines, .. }) => (inlines, false),
                                data!(CllCmavoListCell::Adjacent { inlines, .. }) => {
                                    (inlines, true)
                                }
                                data!(CllCmavoListCell::Other { .. }) => {
                                    panic!("{label} is a word cell")
                                }
                            };
                            assert!(
                                !inlines_have_link_kind(inlines, CllLinkKind::Rafsi),
                                "{label} links a rafsi"
                            );
                            assert_eq!(cmavo_cell_plain_text(inlines), xml_cell.text, "{label}");
                            if adjacent {
                                classify_adjacent_cell(inlines, &label, &mut counts);
                                continue;
                            }
                            classify_word_cell(
                                inlines,
                                &xml_cell.text,
                                xml_cell.opted_out,
                                &label,
                                &mut counts,
                            );
                        } else {
                            let data!(CllCmavoListCell::Other { inlines, .. }) =
                                model_cell.as_data()
                            else {
                                panic!("{label} stays an ordinary cell");
                            };
                            preserved_dictionary +=
                                link_kind_count(inlines, CllLinkKind::Dictionary);
                            preserved_rafsi += link_kind_count(inlines, CllLinkKind::Rafsi);
                            counts.plain += 1;
                        }
                    }
                }
            }
        }

        assert_eq!(
            counts.linked + counts.plain + counts.adjacent + mixed_language_cells,
            cell_count
        );
        assert!(counts.bracketed <= counts.linked);
        // The ordinary columns include five split compounds in the
        // vocative scales (coico'o, re'inai, two je'enai and mu'onai).
        // (rows, cells, linked, bracketed, plain, adjacent, mixed-language
        // word cells, preserved dictionary links, preserved rafsi links)
        assert_eq!(
            (
                row_count,
                cell_count,
                counts.linked,
                counts.bracketed,
                counts.plain,
                counts.adjacent,
                mixed_language_cells,
                preserved_dictionary,
                preserved_rafsi
            ),
            (997, 3282, 1130, 48, 2145, 3, 4, 135, 16)
        );
        // The edition writes `pino'o`, `pirau` and `roinai` as adjacent
        // `valsi` parts, and each part has a dictionary entry.
        assert_eq!(counts.unlinked, BTreeMap::from([("rere'u".to_owned(), 1)]));
    }

    /// A cell of adjacent `valsi` elements links each part to its own
    /// dictionary entry, and leaves a part without an entry as a Lojban span.
    #[requires(true)]
    #[ensures(true)]
    fn classify_adjacent_cell(cell: &[CllInline], label: &str, counts: &mut CmavoCellCounts) {
        counts.adjacent += 1;
        for part in cell {
            let (text, target) = match part {
                CllInline::Link {
                    target,
                    inlines,
                    kind: CllLinkKind::Dictionary,
                } => match inlines.as_slice() {
                    [CllInline::Text(text)] => (text, Some(target.as_str())),
                    _ => panic!("{label}: a linked part is one text, got {part:?}"),
                },
                CllInline::LanguageSpan {
                    kind: CllLanguageSpanKind::JboPhrase,
                    inlines,
                    ..
                } => match inlines.as_slice() {
                    [CllInline::Text(text)] => (text, None),
                    _ => panic!("{label}: an unlinked part is one text, got {part:?}"),
                },
                _ => panic!("{label}: a part is a link or a Lojban span, got {part:?}"),
            };
            let expected = cmavo_table::dictionary_link_target(
                text,
                jbotci_dictionary_data::english()
                    .lookup_words(&jbotci_dictionary::LookupKey::from_stored(text))
                    .map(|entry| entry.word),
            );
            assert_eq!(target, expected, "{label}: part {text}");
            if target.is_none() {
                *counts.unlinked.entry(text.to_owned()).or_default() += 1;
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn classify_word_cell(
        cell: &[CllInline],
        text: &str,
        opted_out: bool,
        label: &str,
        counts: &mut CmavoCellCounts,
    ) {
        let target_for = |candidate: &str| {
            cmavo_table::dictionary_link_target(
                candidate,
                jbotci_dictionary_data::english()
                    .lookup_words(&jbotci_dictionary::LookupKey::from_stored(candidate))
                    .map(|entry| entry.word),
            )
        };
        if let Some(word) = cmavo_table::bracketed_dictionary_word(text) {
            if opted_out {
                assert!(
                    matches!(
                        cell,
                        [CllInline::LanguageSpan {
                            kind: CllLanguageSpanKind::MarkedValsi,
                            inlines,
                            ..
                        }] if matches!(inlines.as_slice(), [CllInline::Text(body)] if body == text)
                    ),
                    "{label}"
                );
                counts.plain += 1;
                *counts.unlinked.entry(word.to_owned()).or_default() += 1;
                return;
            }
            match target_for(word) {
                Some(target) => {
                    assert_eq!(
                        bracket_dictionary_link(cell),
                        Some((target, word)),
                        "{label}"
                    );
                    counts.linked += 1;
                    counts.bracketed += 1;
                }
                None => {
                    assert!(
                        matches!(cell, [CllInline::Text(body)] if body == text),
                        "{label}"
                    );
                    counts.plain += 1;
                    *counts.unlinked.entry(word.to_owned()).or_default() += 1;
                }
            }
            return;
        }
        if cmavo_table::is_dictionary_token(text) {
            if opted_out {
                assert!(
                    matches!(
                        cell,
                        [CllInline::LanguageSpan {
                            kind: CllLanguageSpanKind::MarkedValsi,
                            inlines,
                            ..
                        }] if matches!(inlines.as_slice(), [CllInline::Text(body)] if body == text)
                    ),
                    "{label}"
                );
                counts.plain += 1;
                *counts.unlinked.entry(text.to_owned()).or_default() += 1;
                return;
            }
            match target_for(text) {
                Some(target) => {
                    let analysis = jbotci_morphology::analyze_valsi(text);
                    let words = &analysis.result.words;
                    if words.len() > 1 {
                        assert_eq!(cell.len(), words.len(), "{label}");
                        let mut start = 0;
                        for (index, (part, word)) in cell.iter().zip(words).enumerate() {
                            let end = if index + 1 == words.len() {
                                text.len()
                            } else {
                                word.span().byte_end
                            };
                            let shown = &text[start..end];
                            let expected = target_for(shown).expect("the part has a headword");
                            assert_eq!(
                                whole_cell_dictionary_link(std::slice::from_ref(part)),
                                Some((expected, shown)),
                                "{label}"
                            );
                            start = end;
                        }
                    } else {
                        assert_eq!(
                            whole_cell_dictionary_link(cell),
                            Some((target, text)),
                            "{label}"
                        );
                    }
                    counts.linked += 1;
                }
                None => {
                    assert!(
                        matches!(
                            cell,
                            [CllInline::LanguageSpan {
                                kind: CllLanguageSpanKind::JboPhrase,
                                inlines,
                                ..
                            }] if matches!(inlines.as_slice(), [CllInline::Text(body)] if body == text)
                        ),
                        "{label}"
                    );
                    counts.plain += 1;
                    *counts.unlinked.entry(text.to_owned()).or_default() += 1;
                }
            }
            return;
        }
        assert!(
            !inlines_have_link_kind(cell, CllLinkKind::Dictionary),
            "{label}"
        );
        counts.plain += 1;
    }

    #[requires(true)]
    #[ensures(true)]
    fn whole_cell_dictionary_link(cell: &[CllInline]) -> Option<(&str, &str)> {
        match cell {
            [
                CllInline::Link {
                    target,
                    inlines,
                    kind: CllLinkKind::Dictionary,
                },
            ] => match inlines.as_slice() {
                [CllInline::Text(display)] => Some((target.as_str(), display.as_str())),
                _ => None,
            },
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn bracket_dictionary_link(cell: &[CllInline]) -> Option<(&str, &str)> {
        match cell {
            [
                CllInline::Text(open),
                CllInline::Link {
                    target,
                    inlines,
                    kind: CllLinkKind::Dictionary,
                },
                CllInline::Text(close),
            ] if open == "[" && close == "]" => match inlines.as_slice() {
                [CllInline::Text(display)] => Some((target.as_str(), display.as_str())),
                _ => None,
            },
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn plain_paragraph(inlines: Vec<CllInline>, text: &str) -> CllBlock {
        CllBlock::Paragraph {
            anchor_id: None,
            role: None,
            language: None,
            inlines,
            text: text.to_owned(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn paragraph_inlines(block: &CllBlock) -> &[CllInline] {
        match block {
            CllBlock::Paragraph { inlines, .. } => inlines,
            _ => &[],
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn github_markdown(site: &CllSite, block: &CllBlock) -> String {
        let mut markdown = String::new();
        render_block_markdown(site, block, &mut markdown, 0, CllMarkdownDialect::GitHub);
        markdown
    }

    #[requires(true)]
    #[ensures(true)]
    fn inlines_have_link_kind(inlines: &[CllInline], kind: CllLinkKind) -> bool {
        link_kind_count(inlines, kind) > 0
    }

    #[requires(true)]
    #[ensures(true)]
    fn link_kind_count(inlines: &[CllInline], kind: CllLinkKind) -> usize {
        let mut counter = LinkKindCounter { kind, count: 0 };
        counter.visit_inline_run(inlines);
        counter.count
    }

    #[invariant(true)]
    struct CmavoCellCounts {
        linked: usize,
        bracketed: usize,
        plain: usize,
        /// Cells written as adjacent `valsi` elements, such as `roi` `nai`.
        adjacent: usize,
        unlinked: BTreeMap<String, usize>,
    }

    #[invariant(true)]
    struct LinkKindCounter {
        kind: CllLinkKind,
        count: usize,
    }

    #[contract_trait]
    impl CllBlockVisitor for LinkKindCounter {
        #[requires(true)]
        #[ensures(true)]
        fn visit_inline(&mut self, inline: &CllInline) {
            if let CllInline::Link { kind, .. } = inline
                && *kind == self.kind
            {
                self.count += 1;
            }
            super::visitor::walk_inline(self, inline);
        }
    }

    /// The text and TeX of each formula that a visit meets.
    #[invariant(true)]
    struct BookMathVisitor {
        formulas: Vec<(String, String)>,
    }

    #[contract_trait]
    impl CllBlockVisitor for BookMathVisitor {
        #[requires(true)]
        #[ensures(true)]
        fn visit_block(&mut self, block: &CllBlock) {
            if let CllBlock::DisplayMath { text, latex, .. } = block {
                self.formulas.push((text.clone(), latex.clone()));
            }
            super::visitor::walk_block(self, block);
        }

        #[requires(true)]
        #[ensures(true)]
        fn visit_inline(&mut self, inline: &CllInline) {
            if let CllInline::InlineMath { text, latex, .. } = inline {
                self.formulas.push((text.clone(), latex.clone()));
            }
            super::visitor::walk_inline(self, inline);
        }
    }

    /// No TeX form in the book holds U+00A0 or an invisible operator, U+2061
    /// to U+2064, which strict KaTeX rejects as raw characters, and no
    /// linear text holds an invisible operator.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn book_math_holds_no_raw_no_break_space_or_invisible_operator() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let mut visitor = BookMathVisitor {
            formulas: Vec::new(),
        };
        for chapter in &site.chapters {
            visitor.visit_blocks(&chapter.prelude_blocks);
        }
        // Each formula sits in exactly one chapter prelude, section or
        // example. A section holds an example only as a reference by id, so
        // the walk meets each formula once, and the count below must equal
        // the number of math roots in the source.
        for section in site.sections_by_id.values() {
            visitor.visit_blocks(&section.blocks);
        }
        for example in site.examples_by_id.values() {
            visitor.visit_blocks(&example.blocks);
        }
        let mut source_formulas = 0;
        for (source_path, _, compressed) in EMBEDDED_CLL_CHAPTERS {
            let xml = decode_chapter_xml(compressed).expect("embedded chapter should decode");
            let xml = sanitize_xml_entities(&xml);
            let document = Document::parse(&xml)
                .unwrap_or_else(|error| panic!("{source_path} should parse: {error}"));
            source_formulas += document
                .descendants()
                .filter(|node| node.has_tag_name("mmlmath") || node.has_tag_name("mmlinlinemath"))
                .count();
        }
        assert!(source_formulas > 0);
        assert_eq!(
            visitor.formulas.len(),
            source_formulas,
            "the visit met {} formulas, and the book has {source_formulas}",
            visitor.formulas.len()
        );
        let invisible = ['\u{2061}', '\u{2062}', '\u{2063}', '\u{2064}'];
        for (text, latex) in &visitor.formulas {
            assert!(
                !latex.contains(invisible) && !latex.contains('\u{a0}'),
                "TeX {latex:?} holds a raw U+00A0 or an invisible operator"
            );
            assert!(
                !text.contains(invisible),
                "text {text:?} holds an invisible operator"
            );
        }
    }

    /// The book example with the given label, such as `Example 18.8`.
    #[requires(!label.is_empty())]
    #[ensures(ret.label == label)]
    fn book_example<'site>(site: &'site CllSite, label: &str) -> &'site CllExample {
        site.examples_by_id
            .values()
            .find(|example| example.label == label)
            .unwrap_or_else(|| panic!("{label} should exist"))
    }

    /// `block` as HTML without link destinations, in `orthography`, outside
    /// every element.
    #[requires(true)]
    #[ensures(true)]
    fn block_html_in(site: &CllSite, block: &CllBlock, orthography: LojbanOrthography) -> String {
        let scope = jbotci_budget::TextScope::new(
            jbotci_budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
        );
        scope
            .finish(render::render_block_html_in_scope(
                site,
                block,
                CllLinkRenderMode::Plain,
                CllTextContext::new(orthography),
                &scope,
            ))
            .expect("unrestricted HTML rendering")
    }

    /// `block` as GitHub Markdown in `orthography`, outside every element.
    #[requires(true)]
    #[ensures(true)]
    fn block_github_in(site: &CllSite, block: &CllBlock, orthography: LojbanOrthography) -> String {
        let scope = jbotci_budget::TextScope::new(
            jbotci_budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
        );
        let mut output = scope.buffer();
        render::render_block_markdown_to(
            site,
            block,
            &mut output,
            0,
            CllMarkdownDialect::GitHub,
            CllTextContext::new(orthography),
        );
        scope
            .finish(output.into_piece())
            .expect("unrestricted Markdown rendering")
    }

    /// A section in Cyrillic, as plain HTML and as GitHub Markdown.
    #[requires(site.sections_by_id.contains_key(section_id))]
    #[ensures(true)]
    fn cyrillic_section(site: &CllSite, section_id: &str) -> (String, String) {
        let section = &site.sections_by_id[section_id];
        (
            render_section(
                site,
                section,
                CllRenderTarget::Html(CllLinkRenderMode::Plain),
                LojbanOrthography::Cyrillic,
            ),
            render_section(
                site,
                section,
                CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
                LojbanOrthography::Cyrillic,
            ),
        )
    }

    /// In 7.2 the heading and the prose are English, with the cited form
    /// `mi` inside. The cited form takes the orthography, and the English
    /// around it keeps its letters.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_cited_form_in_english_prose_takes_the_orthography() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let (html, markdown) = cyrillic_section(site, "section-mi-series");
        let cited = "<span class=\"cll-phrase cited-form\" lang=\"jbo\">ми</span>";
        for expected in [
            format!("Personal pro-sumti: the {cited}-series</h1>"),
            "<p id=\"cll-para-0764b88b0bed1573b6d5\" class=\"cll-para\">The following cmavo are discussed in this section:</p>".to_owned(),
            format!("<td>ми</td><td>KOhA</td><td>{cited}-series</td><td>I, me </td>"),
            format!("The {cited}-series of pro-sumti refer to the speaker"),
        ] {
            assert!(html.contains(&expected), "{expected}\n{html}");
        }
        for expected in [
            "Personal pro-sumti: the ми-series\n",
            "\nThe following cmavo are discussed in this section:\n",
            "\nми | KOhA | ми-series | I, me",
            "\nThe ми-series of pro-sumti refer to the speaker",
        ] {
            assert!(markdown.contains(expected), "{expected}\n{markdown}");
        }
    }

    /// In Example 6.85 an English phrase sits inside the Lojban row. The
    /// phrase keeps its letters, and the Lojban around it takes the
    /// orthography.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_english_phrase_in_a_lojban_row_keeps_its_letters() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let example = book_example(site, "Example 6.85");
        let html = render_example(
            site,
            example,
            CllRenderTarget::Html(CllLinkRenderMode::Plain),
            LojbanOrthography::Cyrillic,
        );
        for expected in [
            "<tr class=\"cll-interlinear-row cll-interlinear-row-jbo\"><td>ми</td><td>шуску</td>",
            "<td>.куот.</td><td><span class=\"cll-phrase\" lang=\"en\">I'm\u{a0}John</span></td><td>.куот.</td></tr>",
        ] {
            assert!(html.contains(expected), "{expected}\n{html}");
        }
        let markdown = render_example(
            site,
            example,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
            LojbanOrthography::Cyrillic,
        );
        for expected in ["| ми | шуску |", "| .куот. | I'm John | .куот. |"] {
            assert!(markdown.contains(expected), "{expected}\n{markdown}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn word_links_keep_the_printed_cell() {
        let site = embedded_cll_site().unwrap();
        for (label, columns, index, text, ranges, routes) in [
            (
                "Example 14.30",
                8,
                2,
                "na.a",
                [0..2, 3..4],
                ["/vlacku/na", "/vlacku/a"],
            ),
            (
                "Example 13.70",
                1,
                0,
                "pei.o'u",
                [0..3, 4..7],
                ["/vlacku/pei", "/vlacku/o'u"],
            ),
        ] {
            let example = book_example(site, label);
            let CllBlock::InterlinearGloss { lines, .. } = &example.blocks[0] else {
                panic!("{label}")
            };
            let row = lines[0].as_row().unwrap();
            assert_eq!(row.cells.len(), columns);
            let cell = &row.cells[index];
            assert_eq!(inline_plain_text(cell), text);
            let [
                CllInline::LanguageSpan {
                    kind: CllLanguageSpanKind::WordGroup,
                    inlines: cell,
                    ..
                },
            ] = cell.as_slice()
            else {
                panic!("{cell:?}")
            };
            assert_eq!(cell.len(), 3);
            assert!(matches!(&cell[1],CllInline::Text(gap) if gap=="."));
            let html = render_example(
                site,
                example,
                CllRenderTarget::Html(CllLinkRenderMode::Web),
                LojbanOrthography::Latin,
            );
            for (i, range) in ranges.into_iter().enumerate() {
                let CllInline::Link {
                    kind: CllLinkKind::Dictionary,
                    target,
                    inlines,
                } = &cell[2 * i]
                else {
                    panic!("{text}")
                };
                assert_eq!(inline_plain_text(inlines), &text[range]);
                assert_eq!(format!("/vlacku/{target}"), routes[i]);
                assert!(
                    html.contains(&format!("href=\"..{}\"", routes[i])),
                    "{html}"
                );
            }
            if index == 2 {
                assert_eq!(
                    whole_cell_dictionary_link(&row.cells[1]),
                    Some(("djan", ".djan."))
                );
            }
        }
        let section = &site.sections_by_id["section-quantified-descriptions"];
        let CllBlock::CmavoList { rows, .. } = &section.blocks[1] else {
            panic!("expected the quantifier table");
        };
        let data!(CllCmavoListCell::Word { inlines, .. }) = rows[0][0].as_data() else {
            panic!("piro must stay in one word cell");
        };
        assert_eq!(cmavo_cell_plain_text(inlines), "piro");
        assert_eq!(inlines.len(), 2);
        assert_eq!(
            whole_cell_dictionary_link(&inlines[..1]),
            Some(("pi", "pi"))
        );
        assert_eq!(
            whole_cell_dictionary_link(&inlines[1..]),
            Some(("ro", "ro"))
        );
        let plain = book_example(site, "Example 3.16");
        assert!(
            matches!(&plain.blocks[0], CllBlock::Paragraph{inlines,..} if matches!(inlines.as_slice(),[CllInline::Text(text)] if text.starts_with("pujenaicajeba")))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_quote_keeps_its_body_and_converts_both_openers() {
        let site = embedded_cll_site().unwrap();
        for (label, expected) in [
            (
                "Example 6.85",
                "| ми | шуску | зой | .куот. | I'm John | .куот. |",
            ),
            (
                "Example 19.79",
                "| ми | шуску | зой | фъ. | gy. | .фъ. | си | зо | .джан. |",
            ),
        ] {
            let example = book_example(site, label);
            let md = render_example(
                site,
                example,
                CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
                LojbanOrthography::Cyrillic,
            );
            assert!(md.contains(expected), "{md}");
            let html = render_example(
                site,
                example,
                CllRenderTarget::Html(CllLinkRenderMode::Plain),
                LojbanOrthography::Cyrillic,
            );
            assert!(html.contains("<td>зой</td>"), "{html}");
            if label == "Example 19.79" {
                assert!(
                    html.contains("<td>gy.</td><td>.фъ.</td><td>си</td><td>зо</td>"),
                    "{html}"
                );
            } else {
                assert!(html.contains("I'm\u{a0}John"), "{html}");
            }
            for target in [
                CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
                CllRenderTarget::Html(CllLinkRenderMode::Plain),
            ] {
                let shown = render_example(site, example, target, LojbanOrthography::Zbalermorna);
                assert!(shown.contains("\u{ed95}\u{eda8}"), "{shown}");
                if label == "Example 19.79" {
                    assert!(
                        shown.contains("gy.") && shown.contains("\u{ed95}\u{eda3}"),
                        "{shown}"
                    );
                }
            }
        }
    }

    /// Markdown joins the text on both sides of an ordinary phrase into one
    /// text. Each piece takes its own context before the join, so a cited
    /// Lojban form in English converts, and an English phrase in Lojban
    /// keeps its letters. HTML writes the pieces apart, with the same rule.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn each_piece_of_a_joined_phrase_run_takes_its_own_context() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let paragraph = |language: &str, inlines: Vec<CllInline>| CllBlock::Paragraph {
            anchor_id: None,
            role: None,
            language: CllLanguage::parse(language),
            inlines,
            text: String::new(),
        };
        let phrase = |language: &str, text: &str| CllInline::LanguageSpan {
            kind: CllLanguageSpanKind::Phrase { role: None },
            language: CllLanguage::parse(language),
            inlines: vec![CllInline::Text(text.to_owned())],
        };
        let english = paragraph(
            "en",
            vec![
                CllInline::Text("the ".to_owned()),
                phrase("jbo", "mi"),
                CllInline::Text("-series".to_owned()),
            ],
        );
        let lojban = paragraph(
            "jbo",
            vec![
                CllInline::Text("mi cusku ".to_owned()),
                phrase("en", "John"),
                CllInline::Text(" cu".to_owned()),
            ],
        );
        assert_eq!(
            block_github_in(site, &english, LojbanOrthography::Cyrillic),
            "the ми-series\n\n"
        );
        assert_eq!(
            block_github_in(site, &lojban, LojbanOrthography::Cyrillic),
            "ми шуску John шу\n\n"
        );
        assert_eq!(
            block_html_in(site, &english, LojbanOrthography::Cyrillic),
            "<p class=\"cll-para\" lang=\"en\">the <span class=\"cll-phrase\" lang=\"jbo\">ми</span>-series</p>"
        );
        assert_eq!(
            block_html_in(site, &lojban, LojbanOrthography::Cyrillic),
            "<p class=\"cll-para\" lang=\"jbo\">ми шуску <span class=\"cll-phrase\" lang=\"en\">John</span> шу</p>"
        );
        // Latin keeps the book's text.
        assert_eq!(
            block_github_in(site, &lojban, LojbanOrthography::Latin),
            "mi cusku John cu\n\n"
        );
        // `me` is a valid Lojban word, so only the English language of its
        // span keeps its letters. A rejection by the morphology would not
        // show here.
        assert_eq!(
            jbotci_orthography::display_lojban_text(LojbanOrthography::Cyrillic, "me"),
            "ме"
        );
        let english_word = paragraph(
            "jbo",
            vec![
                CllInline::Text("mi cusku ".to_owned()),
                phrase("en", "me"),
                CllInline::Text(" cu".to_owned()),
            ],
        );
        assert_eq!(
            block_github_in(site, &english_word, LojbanOrthography::Cyrillic),
            "ми шуску me шу\n\n"
        );
        assert_eq!(
            block_html_in(site, &english_word, LojbanOrthography::Cyrillic),
            "<p class=\"cll-para\" lang=\"jbo\">ми шуску <span class=\"cll-phrase\" lang=\"en\">me</span> шу</p>"
        );
    }

    /// A cmavo list writes a `[word]` cell, an unlinked token, a linked
    /// token and adjacent valsi parts in the orthography, as the web reader
    /// draws them. Its English cells keep their letters. The book has no
    /// unlinked token, so a built list covers it.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cmavo_list_words_take_the_orthography() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let (html, markdown) = cyrillic_section(site, "section-vocative-scales");
        assert!(html.contains("<td>[жунди]</td>"), "{html}");
        assert!(markdown.contains("жуи | [жунди] | attention"), "{markdown}");
        let (html, markdown) = cyrillic_section(site, "section-interval-properties");
        assert!(html.contains("<td>ройнай</td><td>ROI</td>"), "{html}");
        assert!(markdown.contains("\nройнай | ROI | "), "{markdown}");

        let link = |word: &str| CllInline::Link {
            target: word.to_owned(),
            inlines: vec![CllInline::Text(word.to_owned())],
            kind: CllLinkKind::Dictionary,
        };
        let bracket = new!(CllCmavoListCell::Word {
            inlines: vec![CllInline::Text("[jundi]".to_owned())],
            valsi_words: Vec::new(),
        });
        let token = new!(CllCmavoListCell::Word {
            inlines: vec![CllInline::LanguageSpan {
                kind: CllLanguageSpanKind::JboPhrase,
                language: None,
                inlines: vec![CllInline::Text("coi".to_owned())],
            }],
            valsi_words: Vec::new(),
        });
        let linked = new!(CllCmavoListCell::Word {
            inlines: vec![link("do")],
            valsi_words: Vec::new(),
        });
        let parts = new!(CllCmavoListCell::Adjacent {
            inlines: vec![link("roi"), link("nai")],
            valsi_words: Vec::new(),
        });
        // Premises: each cell has the shape that its name says.
        assert_eq!(
            bracket.word_cell().and_then(CllCmavoWordCell::bracket),
            Some(("jundi", None))
        );
        assert_eq!(
            token.word_cell().and_then(CllCmavoWordCell::unlinked_token),
            Some("coi")
        );
        assert!(
            linked
                .word_cell()
                .is_some_and(|cell| cell.bracket().is_none() && cell.unlinked_token().is_none())
        );
        assert!(parts.word_parts().is_some());
        let block = CllBlock::CmavoList {
            id: None,
            titles: Vec::new(),
            headers: Vec::new(),
            rows: vec![vec![
                bracket,
                token,
                linked,
                parts,
                new!(CllCmavoListCell::Other {
                    inlines: vec![CllInline::Text("greeting".to_owned())],
                    language: None,
                }),
            ]],
        };
        assert_eq!(
            block_github_in(site, &block, LojbanOrthography::Cyrillic),
            "[жунди] | шой | до | ройнай | greeting\n\n"
        );
        let html = block_html_in(site, &block, LojbanOrthography::Cyrillic);
        for expected in [
            "<td>[<span class=\"spa-cll-jbophrase\" lang=\"jbo\">жунди</span>]</td>",
            ">шой</span></td>",
            "<td>до</td>",
            "<td>ройнай</td>",
            "<td>greeting</td>",
        ] {
            assert!(html.contains(expected), "{expected}\n{html}");
        }

        // A token that the morphology rejects uses the loose map in the
        // cell, the same as `display_cmavo_word`.
        let rejected = new!(CllCmavoListCell::Word {
            inlines: vec![CllInline::LanguageSpan {
                kind: CllLanguageSpanKind::JboPhrase,
                language: None,
                inlines: vec![CllInline::Text("zzzz".to_owned())],
            }],
            valsi_words: Vec::new(),
        });
        assert_eq!(
            rejected
                .word_cell()
                .and_then(CllCmavoWordCell::unlinked_token),
            Some("zzzz")
        );
        assert!(
            jbotci_orthography::render_lojban_text_for_orthography(
                "zzzz",
                LojbanOrthography::Cyrillic,
                jbotci_orthography::display_lojban_phoneme_options(),
            )
            .is_err()
        );
        let loose = jbotci_orthography::render_loose_latin_text_for_orthography(
            LojbanOrthography::Cyrillic,
            "zzzz",
        );
        assert_ne!(loose, "zzzz");
        let block = CllBlock::CmavoList {
            id: None,
            titles: Vec::new(),
            headers: Vec::new(),
            rows: vec![vec![rejected]],
        };
        assert_eq!(
            block_github_in(site, &block, LojbanOrthography::Cyrillic),
            format!("{loose}\n\n")
        );
        let html = block_html_in(site, &block, LojbanOrthography::Cyrillic);
        assert!(html.contains(&format!(">{loose}</span></td>")), "{html}");
    }

    /// A Lojban table cell in GitHub Markdown goes through the text
    /// projection, and it takes the orthography there too. The English cell
    /// keeps its letters.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_lojban_table_cell_takes_the_orthography() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let (html, markdown) = cyrillic_section(site, "section-north-wind");
        assert!(
            markdown.contains("\n| ла берти брифе жоу ла солри | The North Wind and the Sun |\n"),
            "{markdown}"
        );
        assert!(
            html.contains(
                "<th lang=\"jbo\"><p class=\"cll-para\">ла берти брифе жоу ла солри</p></th><th><p class=\"cll-para\">The North Wind and the Sun</p></th>"
            ),
            "{html}"
        );
    }

    /// The search chunks of one example: its own chunk and the chunk of its
    /// section. Both must hold the whole text of the example.
    #[requires(true)]
    #[ensures(ret.len() == 2)]
    fn example_and_section_chunks<'site>(
        site: &'site CllSite,
        example: &CllExample,
    ) -> Vec<&'site CllSearchChunk> {
        let chunks = cll_search_all_chunks(site);
        let own = chunks
            .iter()
            .find(|chunk| {
                chunk.kind == CllSearchChunkKind::Example && chunk.anchor_id == example.anchor_id
            })
            .unwrap_or_else(|| panic!("{} should have its own chunk", example.label));
        let section = chunks
            .iter()
            .find(|chunk| {
                chunk.kind == CllSearchChunkKind::Section
                    && chunk.section_id == example.reference.section_id
            })
            .unwrap_or_else(|| panic!("{} should have a section chunk", example.label));
        vec![own, section]
    }

    /// Every formula that the book prints on a row of its own reaches the
    /// text of its example, the text of its section and both search chunks,
    /// in its place. The book's formula count tests cannot see a lost line,
    /// because the rendered block still holds the formula, so this checks
    /// the readings themselves.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn book_formula_rows_reach_every_text_of_their_example() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let cases = [
            ("Example 18.7", "2/7"),
            ("Example 18.8", "1/7"),
            (
                "Example 18.120",
                "Iff ax\u{b2}+bx+c=0, then x=(\u{2212}b\u{b1}\u{221a}(b\u{b2}\u{2212}4ac))/(2a)",
            ),
            (
                "Example 4.71",
                "(1000\u{2217}6)\u{2212}(500\u{2217}0)+(100\u{2217}0)\u{2212}(10\u{2217}15)\u{2212}3=5847",
            ),
            (
                "Example 4.72",
                "(1000\u{2217}7)\u{2212}(500\u{2217}0)+(100\u{2217}1)\u{2212}(10\u{2217}13)\u{2212}3=6967",
            ),
            (
                "Example 4.73",
                "(1000\u{2217}11)\u{2212}(500\u{2217}1)+(100\u{2217}1)\u{2212}(10\u{2217}21)\u{2212}5=10385",
            ),
            (
                "Example 4.74",
                "(1000\u{2217}13)\u{2212}(500\u{2217}0)+(100\u{2217}1)\u{2212}(10\u{2217}12)\u{2212}4=12976",
            ),
        ];
        for (label, reading) in cases {
            let example = book_example(site, label);
            assert_eq!(
                example
                    .lines
                    .last()
                    .map(|line| (line.kind, line.text.as_str())),
                Some((CllExampleLineKind::Text, reading)),
                "{label}"
            );
            assert_eq!(
                example.plain_text.rsplit('\n').next(),
                Some(reading),
                "{label}: {:?}",
                example.plain_text
            );
            assert_eq!(example.plain_text.matches(reading).count(), 1, "{label}");
            assert!(
                example
                    .lines
                    .iter()
                    .filter(|line| line.kind == CllExampleLineKind::Text)
                    .all(|line| !example.lojban.contains(&line.text)
                        && example.translation_en.as_deref() != Some(line.text.as_str())),
                "{label}: a formula row is neither Lojban nor a translation"
            );
            let section = cll_lookup_section(site, &example.reference.section_id)
                .expect("the example's section should exist");
            assert!(
                section.plain_text.contains(reading),
                "{label}: section text"
            );
            for chunk in example_and_section_chunks(site, example) {
                assert!(
                    chunk.text.contains(reading),
                    "{label}: {:?} chunk",
                    chunk.kind
                );
            }
        }
        // A formula that is the whole example reads once, as before.
        let alone = book_example(site, "Example 18.1");
        assert_eq!(alone.plain_text, "3x+2y");
        for chunk in example_and_section_chunks(site, alone) {
            assert_eq!(
                chunk.text.matches("3x+2y").count(),
                1,
                "{:?} chunk",
                chunk.kind
            );
        }
    }

    /// The unrestricted plain text and a bounded text have the same words. The
    /// unrestricted text joins them outside the byte account, and a bounded
    /// text charges its join.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn plain_text_joins_words_and_a_bounded_text_charges_the_join() {
        let inlines = [CllInline::Text("  mi\t\n\u{a0}do  ".to_owned())];
        assert_eq!(inline_plain_text(&inlines), "mi do");
        let paragraph = CllBlock::Paragraph {
            anchor_id: None,
            role: None,
            language: None,
            text: "  mi\t\n\u{a0}do  ".to_owned(),
            inlines: inlines.to_vec(),
        };
        let site = embedded_cll_site().expect("embedded CLL should load");
        assert_eq!(blocks_plain_text(site, &[paragraph]), "mi do");

        let scope_of = |bytes| {
            jbotci_budget::TextScope::new(
                jbotci_budget::ByteLimit::new(bytes).expect("a positive limit"),
            )
        };
        let scope = scope_of(4);
        let joined = scope.join(["mi", "do"], " ");
        assert!(scope.finish(joined).is_err(), "`mi do` has five bytes");

        // The source text and the joined text are both live at the join.
        let inlines = [CllInline::Text("mi do".to_owned())];
        for (bytes, expected) in [(9, None), (10, Some("mi do".to_owned()))] {
            let scope = scope_of(bytes);
            let text = inline_text_in_scope(&inlines, CllTextContext::latin(), &scope);
            assert_eq!(
                scope.finish_intermediate(text).ok(),
                expected,
                "{bytes} bytes"
            );
        }
    }

    /// The book's quotations read with their marks in every plain text: a
    /// nested quotation from the book takes single marks inside double
    /// ones, both in an example line and in a paragraph, and an index term
    /// keeps its marks too.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn book_quotations_keep_their_marks_in_plain_text() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let gloss = book_example(site, "Example 5.103")
            .gloss_en
            .as_deref()
            .expect("the example has a gloss");
        assert!(
            gloss.contains("are-the-referent-of \u{201c}that-named \u{2018}John\u{2019}.\u{201d}"),
            "{gloss}"
        );
        let translation = book_example(site, "Example 18.130")
            .translation_en
            .as_deref()
            .expect("the example has a translation");
        assert_eq!(translation, "\u{201c}2+2\u{201d} = \u{201c}4\u{201d}");
        let section = cll_search_all_chunks(site)
            .iter()
            .find(|chunk| chunk.text.contains("You-know-what"))
            .expect("chapter 16 quotes You-know-what");
        assert!(
            section
                .text
                .contains("\u{201c}\u{2018}You-know-what\u{2019} sees me.\u{201d}"),
            "{}",
            section.text
        );
        assert!(
            cll_index_entries(site).iter().any(|entry| entry.key()
                == "name equivalent for \u{201c}typical\u{201d}; rationale for lack of"),
            "the index term keeps its marks"
        );
    }

    /// The book's plain text has a space only where the source has XML
    /// whitespace (#1411). A translation that ends in a quotation or a
    /// foreign phrase keeps its period on it, in the example and in both
    /// chunks. In section text a formula before a comma reads `φ, phi`, a
    /// plural `s` stays on the word element before it, and the space that
    /// the book writes before an element stays.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn book_plain_text_spaces_only_where_the_source_has_whitespace() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        for (id, translation) in [
            ("c6e14d4", "I say \u{201c}I'm John\u{201d}."),
            ("c19e10d10", "Goethe is a Homo sapiens."),
        ] {
            let example = &site.examples_by_id[id];
            assert_eq!(example.translation_en.as_deref(), Some(translation), "{id}");
            assert!(
                example.plain_text.contains(translation),
                "{id}: {}",
                example.plain_text
            );
            for chunk in example_and_section_chunks(site, example) {
                assert!(
                    chunk.text.contains(translation),
                    "{id} {:?} chunk: {}",
                    chunk.kind,
                    chunk.text
                );
            }
        }
        let chunks = cll_search_all_chunks(site);
        for (section_id, text) in [
            (
                "section-constants",
                "golden ratio, \u{3c6}, phi, (1+\u{221a}(5))/2",
            ),
            ("section-rafsi", "by removing the zeis from it"),
            (
                "section-signs-punctuation",
                "between successive ki'os, in which",
            ),
        ] {
            let chunk = chunks
                .iter()
                .find(|chunk| {
                    chunk.kind == CllSearchChunkKind::Section && chunk.section_id == section_id
                })
                .unwrap_or_else(|| panic!("{section_id} should have a chunk"));
            assert!(chunk.text.contains(text), "{section_id}: {}", chunk.text);
        }
    }

    /// Only the MathML of a formula keeps the invisible operators, U+2061 to
    /// U+2064. Every text that the import builds, such as the lines and the
    /// translation of an example, the text of a section and the text of a
    /// formula, reads a formula as its linear text, which leaves them out.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn only_math_markup_keeps_invisible_operators() {
        #[requires(true)]
        #[ensures(true)]
        fn check(value: &serde_json::Value, key: &str, place: &str, markup_strings: &mut usize) {
            match value {
                serde_json::Value::String(_) if key == "markup" => {
                    *markup_strings += 1;
                }
                serde_json::Value::String(text) => assert!(
                    !text.contains(['\u{2061}', '\u{2062}', '\u{2063}', '\u{2064}']),
                    "{place} field {key} holds an invisible operator: {text:?}"
                ),
                serde_json::Value::Array(items) => {
                    for item in items {
                        check(item, key, place, markup_strings);
                    }
                }
                serde_json::Value::Object(fields) => {
                    for (name, field) in fields {
                        check(field, name, place, markup_strings);
                    }
                }
                _ => {}
            }
        }
        let site = embedded_cll_site().expect("embedded CLL should load");
        let mut markup_strings = 0;
        let value = serde_json::to_value(site).expect("the site should serialize");
        check(&value, "", "the site", &mut markup_strings);
        assert!(markup_strings > 0, "the walk met no formula markup");
    }

    #[invariant(true)]
    struct XmlCmavoCell {
        tag: String,
        text: String,
        opted_out: bool,
        /// The cell, or an element in it, is in a language other than Lojban.
        other_language: bool,
    }

    #[invariant(true)]
    struct ModelCmavoList<'site> {
        headers: &'site [Vec<CllInline>],
        rows: &'site [Vec<CllCmavoListCell>],
    }

    #[requires(true)]
    #[ensures(true)]
    fn xml_cmavo_lists(root: roxmltree::Node<'_, '_>) -> Vec<Vec<Vec<XmlCmavoCell>>> {
        let mut lists = Vec::new();
        let has_sections = root
            .children()
            .any(|child| child.is_element() && child.has_tag_name("section"));
        if has_sections {
            push_region_cmavo_lists(root, &mut lists);
            for child in root.children() {
                if child.is_element() && child.has_tag_name("section") {
                    push_section_cmavo_lists(child, &mut lists);
                }
            }
        } else {
            push_region_cmavo_lists(root, &mut lists);
        }
        lists
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_section_cmavo_lists(
        section: roxmltree::Node<'_, '_>,
        lists: &mut Vec<Vec<Vec<XmlCmavoCell>>>,
    ) {
        push_region_cmavo_lists(section, lists);
        for child in section.children() {
            if child.is_element() && child.has_tag_name("section") {
                push_section_cmavo_lists(child, lists);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_region_cmavo_lists(
        parent: roxmltree::Node<'_, '_>,
        lists: &mut Vec<Vec<Vec<XmlCmavoCell>>>,
    ) {
        for child in parent.children() {
            if !child.is_element()
                || child.has_tag_name("title")
                || child.has_tag_name("indexterm")
                || child.has_tag_name("section")
                || is_hidden_xml(child)
            {
                continue;
            }
            push_descendant_cmavo_lists(child, lists);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_descendant_cmavo_lists(
        node: roxmltree::Node<'_, '_>,
        lists: &mut Vec<Vec<Vec<XmlCmavoCell>>>,
    ) {
        if !node.is_element()
            || node.has_tag_name("title")
            || node.has_tag_name("indexterm")
            || is_hidden_xml(node)
        {
            return;
        }
        if node.has_tag_name("cmavo-list") {
            if let Some(rows) = xml_cmavo_rows(node) {
                lists.push(rows);
            }
            return;
        }
        for child in node.children() {
            push_descendant_cmavo_lists(child, lists);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn is_hidden_xml(node: roxmltree::Node<'_, '_>) -> bool {
        node.attribute("role").is_some_and(|role| {
            crate::xml_space::trim_xml_space(role).eq_ignore_ascii_case("display-none")
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn xml_cmavo_rows(list: roxmltree::Node<'_, '_>) -> Option<Vec<Vec<XmlCmavoCell>>> {
        let rows = list
            .children()
            .filter(|child| child.is_element() && child.has_tag_name("cmavo-entry"))
            .map(|entry| {
                entry
                    .children()
                    .filter(|child| child.is_element())
                    .map(|cell| XmlCmavoCell {
                        tag: cell.tag_name().name().to_owned(),
                        text: if cell.has_tag_name("cmavo") || cell.has_tag_name("gismu") {
                            crate::import::cmavo_or_gismu_cell_text(cell)
                        } else {
                            visible_text(cell)
                        },
                        opted_out: crate::import::cmavo_cell_opted_out(cell),
                        other_language: cell.descendants().any(|node| {
                            node.is_element()
                                && crate::import::element_language(node)
                                    .is_some_and(|language| !language.is_lojban())
                        }),
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let column_count = rows.iter().map(Vec::len).max().unwrap_or(0);
        (column_count > 0).then_some(rows)
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_section_cmavo_lists<'site>(
        site: &'site CllSite,
        section_id: &str,
        lists: &mut Vec<ModelCmavoList<'site>>,
    ) {
        let section = site
            .sections_by_id
            .get(section_id)
            .unwrap_or_else(|| panic!("section {section_id} should exist"));
        collect_model_cmavo_lists(site, &section.blocks, lists);
        for child_id in &section.child_section_ids {
            collect_section_cmavo_lists(site, child_id, lists);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_model_cmavo_lists<'site>(
        site: &'site CllSite,
        blocks: &'site [CllBlock],
        lists: &mut Vec<ModelCmavoList<'site>>,
    ) {
        for block in blocks {
            match block {
                CllBlock::CmavoList { headers, rows, .. } => {
                    lists.push(ModelCmavoList { headers, rows })
                }
                CllBlock::List { items, .. } => {
                    for item in items {
                        collect_model_cmavo_lists(site, item, lists);
                    }
                }
                CllBlock::Example { example_id } => {
                    let example = site.examples_by_id.get(example_id).unwrap_or_else(|| {
                        panic!("example {example_id} should exist");
                    });
                    collect_model_cmavo_lists(site, &example.blocks, lists);
                }
                CllBlock::Table {
                    header_rows,
                    body_rows,
                    ..
                } => {
                    for row in header_rows.iter().chain(body_rows.iter()) {
                        for cell in row {
                            collect_model_cmavo_lists(site, &cell.blocks, lists);
                        }
                    }
                }
                CllBlock::VariableList { entries, .. } => {
                    for entry in entries {
                        collect_model_cmavo_lists(site, &entry.blocks, lists);
                    }
                }
                CllBlock::Rule { body, .. } | CllBlock::BlockQuote { blocks: body, .. } => {
                    collect_model_cmavo_lists(site, body, lists);
                }
                CllBlock::Paragraph { .. }
                | CllBlock::SimpleListTable { .. }
                | CllBlock::Media { .. }
                | CllBlock::Code { .. }
                | CllBlock::Heading { .. }
                | CllBlock::Definition { .. }
                | CllBlock::InterlinearGloss { .. }
                | CllBlock::Lojbanization { .. }
                | CllBlock::LujvoMaking { .. }
                | CllBlock::GrammarTemplate { .. }
                | CllBlock::Ebnf { .. }
                | CllBlock::DisplayMath { .. } => {}
            }
        }
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn render_toc(site: &CllSite, target: CllRenderTarget) -> String {
    let scope = jbotci_budget::TextScope::new(
        jbotci_budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    );
    scope
        .finish(render_toc_in_scope(site, target, &scope))
        .expect("unrestricted CLL rendering")
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn render_toc_with_limit(
    site: &CllSite,
    target: CllRenderTarget,
    limit: jbotci_budget::ByteLimit,
) -> Result<String, CllError> {
    let scope = jbotci_budget::TextScope::new(limit);
    scope
        .finish(render_toc_in_scope(site, target, &scope))
        .map_err(|_| CllError::OutputLimit { limit })
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn render_index(
    site: &CllSite,
    target: CllRenderTarget,
    orthography: LojbanOrthography,
) -> String {
    let scope = jbotci_budget::TextScope::new(
        jbotci_budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    );
    scope
        .finish(render_index_in_scope(site, target, orthography, &scope))
        .expect("unrestricted CLL rendering")
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn render_index_with_limit(
    site: &CllSite,
    target: CllRenderTarget,
    orthography: LojbanOrthography,
    limit: jbotci_budget::ByteLimit,
) -> Result<String, CllError> {
    let scope = jbotci_budget::TextScope::new(limit);
    scope
        .finish(render_index_in_scope(site, target, orthography, &scope))
        .map_err(|_| CllError::OutputLimit { limit })
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn render_section(
    site: &CllSite,
    section: &CllSection,
    target: CllRenderTarget,
    orthography: LojbanOrthography,
) -> String {
    let scope = jbotci_budget::TextScope::new(
        jbotci_budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    );
    scope
        .finish(render_section_in_scope(
            site,
            section,
            target,
            orthography,
            &scope,
        ))
        .expect("unrestricted CLL rendering")
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn render_section_with_limit(
    site: &CllSite,
    section: &CllSection,
    target: CllRenderTarget,
    orthography: LojbanOrthography,
    limit: jbotci_budget::ByteLimit,
) -> Result<String, CllError> {
    let scope = jbotci_budget::TextScope::new(limit);
    scope
        .finish(render_section_in_scope(
            site,
            section,
            target,
            orthography,
            &scope,
        ))
        .map_err(|_| CllError::OutputLimit { limit })
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn render_example(
    site: &CllSite,
    example: &CllExample,
    target: CllRenderTarget,
    orthography: LojbanOrthography,
) -> String {
    let scope = jbotci_budget::TextScope::new(
        jbotci_budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    );
    scope
        .finish(render_example_in_scope(
            site,
            example,
            target,
            orthography,
            &scope,
        ))
        .expect("unrestricted CLL rendering")
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn render_example_with_limit(
    site: &CllSite,
    example: &CllExample,
    target: CllRenderTarget,
    orthography: LojbanOrthography,
    limit: jbotci_budget::ByteLimit,
) -> Result<String, CllError> {
    let scope = jbotci_budget::TextScope::new(limit);
    scope
        .finish(render_example_in_scope(
            site,
            example,
            target,
            orthography,
            &scope,
        ))
        .map_err(|_| CllError::OutputLimit { limit })
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn render_search_output(output: &CuktaSearchOutput, target: CllRenderTarget) -> String {
    let scope = jbotci_budget::TextScope::new(
        jbotci_budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    );
    scope
        .finish(render_search_output_in_scope(output, target, &scope))
        .expect("unrestricted CLL rendering")
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn render_search_output_with_limit(
    output: &CuktaSearchOutput,
    target: CllRenderTarget,
    limit: jbotci_budget::ByteLimit,
) -> Result<String, CllError> {
    let scope = jbotci_budget::TextScope::new(limit);
    scope
        .finish(render_search_output_in_scope(output, target, &scope))
        .map_err(|_| CllError::OutputLimit { limit })
}

#[requires(true)]
#[ensures(true)]
pub fn render_cukta_request(
    site: &CllSite,
    request: &CuktaRequest,
    target: CllRenderTarget,
    orthography: LojbanOrthography,
) -> Result<String, CllError> {
    render_cukta_request_with_limit(
        site,
        request,
        target,
        orthography,
        jbotci_budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    )
}
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn render_cukta_request_with_limit(
    site: &CllSite,
    request: &CuktaRequest,
    target: CllRenderTarget,
    orthography: LojbanOrthography,
    limit: jbotci_budget::ByteLimit,
) -> Result<String, CllError> {
    let scope = jbotci_budget::TextScope::new(limit);
    let output = render_cukta_request_in_scope(site, request, target, orthography, &scope)?;
    scope
        .finish(output)
        .map_err(|_| CllError::OutputLimit { limit })
}

/// A scope for plain text that no output limit bounds.
#[requires(true)]
#[ensures(ret.limit().get() == usize::MAX)]
fn unlimited_text_scope() -> jbotci_budget::TextScope {
    jbotci_budget::TextScope::new(
        jbotci_budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    )
}

/// The plain text of `inlines`: search text and embedding input. Each run
/// of XML whitespace and U+00A0 becomes one space, because plain text
/// writes U+00A0 as an ordinary space. Plain text keeps the book's letters.
///
/// The import calls this for every paragraph. No limit bounds this text, so
/// `plain_text_projection` joins the words in one pass, and only the pieces
/// that the visitor writes are charged to the scope.
#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret == inline_text_in_scope(inlines, CllTextContext::latin(), &unlimited_text_scope()))]
fn inline_plain_text(inlines: &[CllInline]) -> String {
    let scope = unlimited_text_scope();
    let output = unjoined_inline_text(
        inlines,
        CllTextContext::latin(),
        QuoteDepth::OUTSIDE,
        &scope,
    );
    scope
        .finish(plain_text_projection(&output))
        .expect("unrestricted plain text")
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn cmavo_cell_plain_text(inlines: &[CllInline]) -> String {
    let scope = unlimited_text_scope();
    let text = if let Some(parts) = cmavo_table::cmavo_word_parts(inlines) {
        if parts.is_empty() {
            String::new()
        } else {
            cmavo_parts_text(&parts, CllTextContext::latin(), &scope)
        }
    } else {
        let cell = new!(CllCmavoListCell::Word {
            inlines: inlines.to_vec(),
            valsi_words: Vec::new(),
        });
        cmavo_list_cell_text_in_scope(&cell, CllTextContext::latin(), &scope)
    };
    scope.finish(text).expect("unrestricted plain text")
}

/// The plain text of `blocks`, with the spaces of `inline_plain_text`.
#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret == blocks_text_in_scope(site, blocks, CllTextContext::latin(), &unlimited_text_scope()))]
fn blocks_plain_text(site: &CllSite, blocks: &[CllBlock]) -> String {
    let scope = unlimited_text_scope();
    let output = unjoined_blocks_text(site, blocks, CllTextContext::latin(), &scope);
    scope
        .finish(plain_text_projection(&output))
        .expect("unrestricted plain text")
}

#[requires(true)]
#[ensures(true)]
fn escape_html_in_scope(input: &str, scope: &jbotci_budget::TextScope) -> String {
    let mut output = scope.buffer();
    for character in input.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            character => output.push(character),
        }
    }
    output.into_piece()
}
