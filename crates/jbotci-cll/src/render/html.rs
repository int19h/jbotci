use std::borrow::Cow;

use super::*;

#[requires(true)]
#[ensures(true)]
pub(crate) fn render_block_html_in_scope(
    site: &CllSite,
    block: &CllBlock,
    link_mode: CllLinkRenderMode,
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
) -> String {
    match block {
        CllBlock::Paragraph {
            anchor_id,
            role,
            language,
            inlines,
            text,
        } => {
            let id = anchor_id
                .as_ref()
                .map(|id| {
                    scope.format(format_args!(" id=\"{}\"", escape_html_in_scope(id, &scope)))
                })
                .unwrap_or_default();
            let context = context.within(language.as_ref());
            let body = if inlines.is_empty() {
                escape_html_in_scope(&context.display(text), &scope)
            } else {
                render_inlines_html(site, inlines, link_mode, context, scope)
            };
            if role.as_ref().is_some_and(CllParagraphRole::is_status_note) {
                return render_status_note_html(&id, CLL_STATUS_NOTE_BLOCK_CLASSES, &body, scope);
            }
            let class = role
                .as_ref()
                .and_then(CllParagraphRole::presentation_name)
                .map(|name| {
                    scope.format(format_args!(
                        " class=\"cll-para cll-para-{}\"",
                        escape_html_in_scope(name, &scope)
                    ))
                })
                .unwrap_or_else(|| " class=\"cll-para\"".to_owned());
            let lang = render_optional_lang(language.as_ref(), scope);
            scope.format(format_args!("<p{id}{class}{lang}>{body}</p>"))
        }
        CllBlock::List { ordered, items } => {
            let tag = if *ordered { "ol" } else { "ul" };
            let mut output =
                scope.buffer_with(&(scope.format(format_args!("<{tag} class=\"cll-list\">"))));
            for item in items {
                output.push_str("<li>");
                for block in item {
                    output.push_str(&render_block_html_in_scope(
                        site, block, link_mode, context, &scope,
                    ));
                }
                output.push_str("</li>");
            }
            output.push_str(&scope.format(format_args!("</{tag}>")));
            output.into_piece()
        }
        CllBlock::Example { example_id } => cll_lookup_example(site, example_id)
            .map(|example| {
                render_example_in_context(
                    site,
                    example,
                    CllRenderTarget::Html(link_mode),
                    context,
                    scope,
                )
            })
            .unwrap_or_default(),
        CllBlock::Table {
            id,
            caption,
            header_rows,
            body_rows,
            classes,
        } => {
            let mut output = scope.buffer_with(
                &(scope.format(format_args!(
                    "<table{} class=\"{}\">",
                    render_optional_id(id.as_deref(), scope),
                    table_classes(classes, scope)
                ))),
            );
            if let Some(caption) = caption {
                output.push_str("<caption>");
                output.push_str(&render_inlines_html(
                    site, caption, link_mode, context, scope,
                ));
                output.push_str("</caption>");
            }
            if !header_rows.is_empty() {
                output.push_str("<thead>");
                render_table_rows_html(site, "th", header_rows, &mut output, link_mode, context);
                output.push_str("</thead>");
            }
            output.push_str("<tbody>");
            render_table_rows_html(site, "td", body_rows, &mut output, link_mode, context);
            output.push_str("</tbody>");
            output.push_str("</table>");
            output.into_piece()
        }
        CllBlock::SimpleListTable {
            id,
            orientation,
            rows,
        } => render_simple_list_table_html(
            site,
            id.as_deref(),
            *orientation,
            rows,
            link_mode,
            context,
            scope,
        ),
        CllBlock::VariableList { id, entries } => {
            let mut output = scope.buffer_with(
                &(scope.format(format_args!(
                    "<dl{} class=\"cll-variable-list\">",
                    render_optional_id(id.as_deref(), scope)
                ))),
            );
            for entry in entries {
                output.push_str("<dt>");
                output.push_str(&render_inlines_html(
                    site,
                    &entry.term,
                    link_mode,
                    context,
                    scope,
                ));
                output.push_str("</dt><dd>");
                for block in &entry.blocks {
                    output.push_str(&render_block_html_in_scope(
                        site, block, link_mode, context, &scope,
                    ));
                }
                output.push_str("</dd>");
            }
            output.push_str("</dl>");
            output.into_piece()
        }
        CllBlock::Media {
            id,
            title,
            src,
            alt,
            text_diagram,
        } => {
            let mut output = scope.buffer_with(
                &(scope.format(format_args!(
                    "<figure{} class=\"cll-media\">",
                    render_optional_id(id.as_deref(), scope)
                ))),
            );
            match link_mode {
                CllLinkRenderMode::Web => output.push_str(&scope.format(format_args!(
                    "<img src=\"{}\" alt=\"{}\" />",
                    escape_html_in_scope(src, &scope),
                    escape_html_in_scope(alt, &scope)
                ))),
                // Plain HTML shows no image, so it gives the alternative
                // text and the text diagram, which is the only picture its
                // reader gets.
                CllLinkRenderMode::Plain => {
                    if !alt.is_empty() {
                        output.push_str("<p class=\"cll-media-alt\">");
                        output.push_str(&escape_html_in_scope(alt, scope));
                        output.push_str("</p>");
                    }
                    if let Some(diagram) = text_diagram {
                        output.push_str("<pre class=\"cll-media-text-diagram\">");
                        output.push_str(&escape_html_in_scope(diagram, scope));
                        output.push_str("</pre>");
                    }
                }
            }
            if let Some(title) = title {
                output.push_str("<figcaption>");
                output.push_str(&render_inlines_html(site, title, link_mode, context, scope));
                output.push_str("</figcaption>");
            }
            output.push_str("</figure>");
            output.into_piece()
        }
        CllBlock::Rule { id, term, body } => {
            let mut output = scope.buffer_with(
                &(scope.format(format_args!(
                    "<div{} class=\"cll-rule\"><dt>{}</dt><dd>",
                    render_optional_id(id.as_deref(), scope),
                    escape_html_in_scope(term, &scope)
                ))),
            );
            for block in body {
                output.push_str(&render_block_html_in_scope(
                    site, block, link_mode, context, &scope,
                ));
            }
            output.push_str("</dd></div>");
            output.into_piece()
        }
        CllBlock::Code { text, .. } => scope.format(format_args!(
            "<pre class=\"cll-code\"><code>{}</code></pre>",
            escape_html_in_scope(text, &scope)
        )),
        CllBlock::DisplayMath { id, markup, .. } => scope.format(format_args!(
            "<div{} class=\"cll-math-block\">{}</div>",
            render_optional_id(id.as_deref(), scope),
            markup
        )),
        CllBlock::Heading {
            id, level, inlines, ..
        } => {
            let level = (*level).clamp(2, 6);
            scope.format(format_args!(
                "<h{level}{}>{}</h{level}>",
                render_optional_id(id.as_deref(), scope),
                render_inlines_html(site, inlines, link_mode, context, scope)
            ))
        }
        CllBlock::BlockQuote { id, blocks } => {
            let mut output = scope.buffer_with(
                &(scope.format(format_args!(
                    "<blockquote{} class=\"cll-blockquote\">",
                    render_optional_id(id.as_deref(), scope)
                ))),
            );
            for block in blocks {
                output.push_str(&render_block_html_in_scope(
                    site, block, link_mode, context, &scope,
                ));
            }
            output.push_str("</blockquote>");
            output.into_piece()
        }
        CllBlock::Definition { id, body } => scope.format(format_args!(
            "<p{} class=\"cll-definition\">{}</p>",
            render_optional_id(id.as_deref(), scope),
            render_inlines_html(site, body, link_mode, context, scope)
        )),
        CllBlock::InterlinearGloss {
            id,
            aligned,
            itemized,
            parse_href,
            lines,
        } => render_interlinear_html(
            site,
            id.as_deref(),
            *aligned,
            *itemized,
            parse_href.as_deref(),
            lines,
            link_mode,
            context,
            scope,
        ),
        CllBlock::CmavoList {
            id,
            titles,
            headers,
            rows,
        } => render_cmavo_list_html(
            site,
            id.as_deref(),
            titles,
            headers,
            rows,
            link_mode,
            context,
            scope,
        ),
        CllBlock::Lojbanization { id, lines } => {
            render_lojbanization_html(site, id.as_deref(), lines, link_mode, context, scope)
        }
        CllBlock::LujvoMaking { id, parts } => {
            render_lujvo_making_html(site, id.as_deref(), parts, link_mode, context, scope)
        }
        CllBlock::GrammarTemplate { id, body } => scope.format(format_args!(
            "<p{} class=\"cll-grammar-template\">{}</p>",
            render_optional_id(id.as_deref(), scope),
            render_inlines_html(site, body, link_mode, context, scope)
        )),
        CllBlock::Ebnf { id, entries } => {
            render_ebnf_html(site, id.as_deref(), entries, link_mode, scope)
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn render_inlines_html(
    site: &CllSite,
    inlines: &[CllInline],
    link_mode: CllLinkRenderMode,
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
) -> String {
    let mut output = scope.buffer();
    for inline in inlines {
        match inline {
            CllInline::Text(text) => {
                output.push_str(&escape_html_in_scope(&context.display(text), &scope))
            }
            CllInline::Emphasis { inlines } => {
                output.push_str("<em>");
                output.push_str(&render_inlines_html(
                    site, inlines, link_mode, context, scope,
                ));
                output.push_str("</em>");
            }
            CllInline::Quote { inlines } => {
                output.push_str("<q>");
                output.push_str(&render_inlines_html(
                    site, inlines, link_mode, context, scope,
                ));
                output.push_str("</q>");
            }
            CllInline::LanguageSpan {
                kind: CllLanguageSpanKind::WordGroup,
                inlines,
                ..
            } => {
                output.push_str(&render_inlines_html(
                    site,
                    inlines,
                    link_mode,
                    context.in_link(CllLinkKind::Dictionary),
                    scope,
                ));
            }
            CllInline::LanguageSpan {
                kind,
                language,
                inlines,
            } => {
                output.push_str("<span class=\"");
                output.push_str(&cll_language_span_classes(kind));
                output.push('"');
                output.push_str(&render_optional_lang(language.as_ref(), scope));
                output.push('>');
                output.push_str(&render_inlines_html(
                    site,
                    inlines,
                    link_mode,
                    context.in_span(kind, language.as_ref()),
                    scope,
                ));
                output.push_str("</span>");
            }
            CllInline::CiteTitle { inlines } => {
                output.push_str("<cite>");
                output.push_str(&render_inlines_html(
                    site, inlines, link_mode, context, scope,
                ));
                output.push_str("</cite>");
            }
            CllInline::Subscript { inlines } => {
                output.push_str("<sub>");
                output.push_str(&render_inlines_html(
                    site, inlines, link_mode, context, scope,
                ));
                output.push_str("</sub>");
            }
            CllInline::Superscript { inlines } => {
                output.push_str("<sup>");
                output.push_str(&render_inlines_html(
                    site, inlines, link_mode, context, scope,
                ));
                output.push_str("</sup>");
            }
            CllInline::Link {
                target,
                inlines,
                kind,
            } => match link_mode {
                CllLinkRenderMode::Web => {
                    output.push_str("<a href=\"");
                    output.push_str(&escape_html_in_scope(
                        &cll_link_href(site, *kind, target),
                        &scope,
                    ));
                    output.push_str("\" class=\"spa-cll-link ");
                    output.push_str(link_kind_class(*kind));
                    output.push_str("\">");
                    output.push_str(&render_inlines_html(
                        site,
                        inlines,
                        link_mode,
                        context.in_link(*kind),
                        scope,
                    ));
                    output.push_str("</a>");
                }
                CllLinkRenderMode::Plain => match kind.plain_disposition() {
                    CllPlainLinkDisposition::KeepContent => {
                        output.push_str(&render_inlines_html(
                            site,
                            inlines,
                            link_mode,
                            context.in_link(*kind),
                            scope,
                        ));
                    }
                    CllPlainLinkDisposition::Drop => {}
                },
            },
            CllInline::Code(text) => {
                output.push_str("<code>");
                output.push_str(&escape_html_in_scope(text, &scope));
                output.push_str("</code>");
            }
            CllInline::Elidable {
                shown,
                forced,
                inlines,
            } => {
                let class = if *forced {
                    "cll-elidable cll-elidable-forced"
                } else {
                    "cll-elidable"
                };
                output.push_str("<span class=\"");
                output.push_str(class);
                output.push_str("\">");
                if inlines.is_empty() {
                    output.push_str(&escape_html_in_scope(&context.display(shown), &scope));
                } else {
                    output.push_str(&render_inlines_html(
                        site, inlines, link_mode, context, scope,
                    ));
                }
                output.push_str("</span>");
            }
            CllInline::InlineMath { markup, .. } => {
                output.push_str("<span class=\"cll-inline-math\">");
                output.push_str(markup);
                output.push_str("</span>");
            }
            CllInline::Anchor { id } => {
                output.push_str("<span id=\"");
                output.push_str(&escape_html_in_scope(id, &scope));
                output.push_str("\"></span>");
            }
            CllInline::Place { place } => {
                output.push_str(&scope.format(format_args!(
                    "<span class=\"cll-place\">{}<sub>{}</sub></span>",
                    place.variable, place.index
                )));
            }
        }
    }
    output.into_piece()
}

#[requires(true)]
#[ensures(true)]
fn render_optional_id(id: Option<&str>, scope: &jbotci_budget::TextScope) -> String {
    id.map(|value| {
        scope.format(format_args!(
            " id=\"{}\"",
            escape_html_in_scope(value, &scope)
        ))
    })
    .unwrap_or_default()
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn render_optional_lang(
    language: Option<&CllLanguage>,
    scope: &jbotci_budget::TextScope,
) -> String {
    language
        .map(|value| {
            scope.format(format_args!(
                " lang=\"{}\"",
                escape_html_in_scope(value.as_str(), scope)
            ))
        })
        .unwrap_or_default()
}

#[requires(true)]
#[ensures(scope.is_exceeded() || !ret.is_empty())]
fn table_classes(classes: &[String], scope: &jbotci_budget::TextScope) -> String {
    let mut output = scope.buffer_with(&("cll-table"));
    for class in classes {
        output.push(' ');
        output.push_str("cll-table-");
        output.push_str(class);
    }
    output.into_piece()
}

#[requires(!tag_name.is_empty())]
#[ensures(true)]
fn render_table_rows_html(
    site: &CllSite,
    tag_name: &str,
    rows: &[Vec<CllTableCell>],
    output: &mut jbotci_budget::TextBuffer,
    link_mode: CllLinkRenderMode,
    context: CllTextContext,
) {
    let scope = output.scope();
    for row in rows {
        output.push_str("<tr");
        output.push_str(&render_table_row_parse_attrs(row, &scope));
        output.push('>');
        for cell in row {
            output.push('<');
            output.push_str(tag_name);
            if let Some(col_span) = cell.col_span {
                output.push_str(&scope.format(format_args!(" colspan=\"{col_span}\"")));
            }
            if let Some(row_span) = cell.row_span {
                output.push_str(&scope.format(format_args!(" rowspan=\"{row_span}\"")));
            }
            output.push_str(&render_optional_lang(cell.language.as_ref(), &scope));
            output.push('>');
            if link_mode == CllLinkRenderMode::Web
                && let Some(parse_href) = &cell.parse_href
            {
                output.push_str("<a class=\"");
                output.push_str(&escape_html_in_scope(
                    &table_cell_parse_link_class(cell, &scope),
                    &scope,
                ));
                output.push_str("\" href=\"");
                output.push_str(&escape_html_in_scope(parse_href, &scope));
                output.push_str("\">Parse</a>");
            }
            // A cell's own language decides for its text, as on the web.
            let context = context.within(cell.language.as_ref());
            for block in &cell.blocks {
                output.push_str(&render_block_html_in_scope(
                    site, block, link_mode, context, &scope,
                ));
            }
            output.push_str("</");
            output.push_str(tag_name);
            output.push('>');
        }
        output.push_str("</tr>");
    }
}

#[requires(true)]
#[ensures(true)]
fn render_table_row_parse_attrs(row: &[CllTableCell], scope: &jbotci_budget::TextScope) -> String {
    let Some(group) = table_row_parse_group(row) else {
        return String::new();
    };
    let mut classes = vec!["cll-parse-group-row"];
    if group.row_count > 1 {
        classes.push("cll-parse-group-multi");
    }
    if group.row_index == 0 {
        classes.push("cll-parse-group-start");
    }
    if group.row_index + 1 == group.row_count {
        classes.push("cll-parse-group-end");
    }
    if group.row_index > 0 {
        classes.push("cll-parse-group-continuation");
    }
    scope.format(format_args!(
        " class=\"{}\" data-cll-parse-group=\"{}\"",
        classes.join(" "),
        escape_html_in_scope(&group.group_id, &scope)
    ))
}

#[requires(true)]
#[ensures(true)]
fn table_row_parse_group(row: &[CllTableCell]) -> Option<&CllTableParseGroup> {
    row.first().and_then(|cell| cell.parse_group.as_ref())
}

#[requires(true)]
#[ensures(scope.is_exceeded() || !ret.is_empty())]
fn table_cell_parse_link_class(cell: &CllTableCell, scope: &jbotci_budget::TextScope) -> String {
    let mut class_name =
        "cll-parse-example cll-parse-snippet spa-cll-link spa-cll-link-parse".to_owned();
    if cell
        .parse_group
        .as_ref()
        .is_some_and(|group| group.row_count > 1)
    {
        class_name.push_str(" cll-parse-group-link");
    }
    class_name
}

#[requires(true)]
#[ensures(true)]
fn render_simple_list_table_html(
    site: &CllSite,
    id: Option<&str>,
    orientation: CllSimpleListOrientation,
    rows: &[Vec<Option<Vec<CllInline>>>],
    link_mode: CllLinkRenderMode,
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
) -> String {
    let orientation_class = match orientation {
        CllSimpleListOrientation::Horizontal => "horizontal",
        CllSimpleListOrientation::Vertical => "vertical",
    };
    let mut output = scope.buffer_with(
        &(scope.format(format_args!(
            "<table{} class=\"cll-simplelist cll-simplelist-{orientation_class}\"><tbody>",
            render_optional_id(id, scope)
        ))),
    );
    for row in rows {
        output.push_str("<tr>");
        for cell in row {
            output.push_str("<td>");
            if let Some(inlines) = cell {
                output.push_str(&render_inlines_html(
                    site, inlines, link_mode, context, scope,
                ));
            }
            output.push_str("</td>");
        }
        output.push_str("</tr>");
    }
    output.push_str("</tbody></table>");
    output.into_piece()
}

/// HTML for an interlinear gloss, laid out the way the book's HTML build
/// lays it out: the rows form one table, and the notes follow it in source
/// order (`table_split` in `scripts/xml_preprocess.rb`). In an aligned
/// table, a full-width row spans every column. The import already joined
/// each continuation line to the row that it continues.
#[requires(true)]
#[ensures(true)]
fn render_interlinear_html(
    site: &CllSite,
    id: Option<&str>,
    aligned: bool,
    itemized: bool,
    parse_href: Option<&str>,
    lines: &[CllInterlinearLine],
    link_mode: CllLinkRenderMode,
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
) -> String {
    // A row is Lojban by its kind, and a note is not Lojban, as on the web.
    let mut output = scope.buffer_with(
        &(scope.format(format_args!(
            "<div{} class=\"cll-interlinear{}\">",
            render_optional_id(id, scope),
            if aligned {
                " cll-interlinear-aligned"
            } else {
                ""
            }
        ))),
    );
    if link_mode == CllLinkRenderMode::Web
        && let Some(parse_href) = parse_href
    {
        output.push_str("<a class=\"cll-parse-example spa-cll-link spa-cll-link-parse\" href=\"");
        output.push_str(&escape_html_in_scope(parse_href, &scope));
        output.push_str("\">Parse</a>");
    }
    let rows = lines
        .iter()
        .filter_map(CllInterlinearLine::as_row)
        .collect::<Vec<_>>();
    if !rows.is_empty() {
        if aligned {
            let width = rows
                .iter()
                .filter(|row| row.kind.is_word_aligned())
                .map(|row| row.cells.len())
                .max()
                .unwrap_or(1);
            output.push_str("<table class=\"cll-interlinear-table");
            if !itemized {
                output.push_str(" cll-interlinear-table-plain");
            }
            output.push_str("\"><tbody>");
            for row in &rows {
                let (row, row_context) = row.for_render(context);
                output.push_str("<tr class=\"cll-interlinear-row cll-interlinear-row-");
                output.push_str(row.kind.as_str());
                output.push_str("\">");
                if row.kind.is_word_aligned() {
                    for cell in &row.cells {
                        output.push_str("<td>");
                        output.push_str(&render_inlines_html(
                            site,
                            cell,
                            link_mode,
                            row_context,
                            scope,
                        ));
                        output.push_str("</td>");
                    }
                } else {
                    output.push_str(&scope.format(format_args!("<td colspan=\"{width}\">")));
                    for cell in &row.cells {
                        output.push_str(&render_inlines_html(
                            site,
                            cell,
                            link_mode,
                            row_context,
                            scope,
                        ));
                    }
                    output.push_str("</td>");
                }
                output.push_str("</tr>");
            }
            output.push_str("</tbody></table>");
        } else {
            output.push_str("<div class=\"cll-interlinear-itemized\">");
            for row in &rows {
                let (row, row_context) = row.for_render(context);
                output.push_str(
                    "<div class=\"cll-ig-line-wrap\"><p class=\"cll-ig-line cll-ig-inline cll-ig-",
                );
                output.push_str(row.kind.as_str());
                output.push_str("\">");
                for cell in &row.cells {
                    output.push_str(&render_inlines_html(
                        site,
                        cell,
                        link_mode,
                        row_context,
                        scope,
                    ));
                }
                output.push_str("</p></div>");
            }
            output.push_str("</div>");
        }
    }
    for note in lines.iter().filter_map(CllInterlinearLine::as_note) {
        output.push_str(match note.kind {
            CllInterlinearNoteKind::Natlang => "<p class=\"cll-natlang\">",
            CllInterlinearNoteKind::Comment => "<p class=\"cll-interlinear-comment\">",
            CllInterlinearNoteKind::Para => "<p class=\"cll-interlinear-para\">",
        });
        output.push_str(&render_inlines_html(
            site,
            &note.inlines,
            link_mode,
            context.with_scope(CllLanguageScope::OUTSIDE),
            scope,
        ));
        output.push_str("</p>");
    }
    output.push_str("</div>");
    output.into_piece()
}

#[requires(true)]
#[ensures(true)]
fn render_cmavo_list_html(
    site: &CllSite,
    id: Option<&str>,
    titles: &[Vec<CllInline>],
    headers: &[Vec<CllInline>],
    rows: &[Vec<CllCmavoListCell>],
    link_mode: CllLinkRenderMode,
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
) -> String {
    let mut output = scope.buffer_with(
        &(scope.format(format_args!(
            "<div{} class=\"cll-cmavo-list\">",
            render_optional_id(id, scope)
        ))),
    );
    for title in titles {
        output.push_str("<p class=\"cll-cmavo-list-title\">");
        output.push_str(&render_inlines_html(site, title, link_mode, context, scope));
        output.push_str("</p>");
    }
    output.push_str("<table><tbody>");
    if !headers.is_empty() {
        output.push_str("<tr>");
        for header in headers {
            output.push_str("<th>");
            output.push_str(&render_inlines_html(
                site, header, link_mode, context, scope,
            ));
            output.push_str("</th>");
        }
        output.push_str("</tr>");
    }
    for row in rows {
        output.push_str("<tr>");
        for cell in row {
            output.push_str("<td");
            output.push_str(&render_optional_lang(cell.language(), scope));
            output.push('>');
            output.push_str(&render_cmavo_list_cell_html(
                site, cell, link_mode, context, scope,
            ));
            output.push_str("</td>");
        }
        output.push_str("</tr>");
    }
    output.push_str("</tbody></table></div>");
    output.into_piece()
}

/// HTML for one cmavo-list body cell.
///
/// An unlinked `[word]` word cell wraps the word in a Lojban span. A linked
/// bracket and every ordinary cell render their inlines.
#[requires(true)]
#[ensures(true)]
fn render_cmavo_list_cell_html(
    site: &CllSite,
    cell: &CllCmavoListCell,
    link_mode: CllLinkRenderMode,
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
) -> String {
    if let Some((word, None)) = cell.word_cell().and_then(CllCmavoWordCell::bracket) {
        let mut output = scope.buffer();
        output.push('[');
        output.push_str("<span class=\"spa-cll-jbophrase\" lang=\"jbo\">");
        output.push_str(&escape_html_in_scope(&context.cmavo_word(word), scope));
        output.push_str("</span>]");
        return output.into_piece();
    }
    render_inlines_html(
        site,
        cell.inlines(),
        link_mode,
        context.cmavo_cell(cell),
        scope,
    )
}

#[requires(true)]
#[ensures(true)]
fn render_lojbanization_html(
    site: &CllSite,
    id: Option<&str>,
    lines: &[CllLojbanizationLine],
    link_mode: CllLinkRenderMode,
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
) -> String {
    let mut output = scope.buffer_with(
        &(scope.format(format_args!(
            "<table{} class=\"cll-lojbanization\"><tbody>",
            render_optional_id(id, scope)
        ))),
    );
    for line in lines {
        output.push_str("<tr class=\"cll-lojbanization-line cll-lojbanization-line-");
        output.push_str(&escape_html_in_scope(line.kind.as_str(), &scope));
        output.push_str("\"><th>");
        output.push_str(&escape_html_in_scope(line.kind.as_str(), &scope));
        output.push_str("</th><td>");
        output.push_str(&render_inlines_html(
            site,
            &line.body,
            link_mode,
            context.with_scope(CllLanguageScope::lojban_if(line.kind.is_lojban())),
            scope,
        ));
        output.push_str("</td><td");
        if let Some(comment) = &line.comment {
            output.push_str(&render_optional_lang(comment.language.as_ref(), scope));
            output.push('>');
            output.push_str(&render_inlines_html(
                site,
                &comment.inlines,
                link_mode,
                context.with_scope(CllLanguageScope::of_line_comment(comment)),
                scope,
            ));
        } else {
            output.push('>');
        }
        output.push_str("</td></tr>");
    }
    output.push_str("</tbody></table>");
    output.into_piece()
}

#[requires(true)]
#[ensures(true)]
fn render_lujvo_making_html(
    site: &CllSite,
    id: Option<&str>,
    parts: &[CllLujvoPart],
    link_mode: CllLinkRenderMode,
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
) -> String {
    let mut output = scope.buffer_with(
        &(scope.format(format_args!(
            "<ul{} class=\"cll-lujvo-making\">",
            render_optional_id(id, scope)
        ))),
    );
    for part in parts {
        output.push_str("<li class=\"cll-lujvo-part cll-lujvo-part-");
        output.push_str(&escape_html_in_scope(part.kind.as_str(), &scope));
        output.push_str("\"><span class=\"cll-lujvo-part-kind\">");
        output.push_str(&escape_html_in_scope(part.kind.as_str(), &scope));
        output.push_str("</span> ");
        output.push_str(&render_inlines_html(
            site,
            &part.body,
            link_mode,
            context.with_scope(CllLanguageScope::lojban_if(part.kind.is_lojban())),
            scope,
        ));
        if let Some(comment) = &part.comment {
            output.push_str(" <span class=\"cll-lujvo-part-comment\"");
            output.push_str(&render_optional_lang(comment.language.as_ref(), scope));
            output.push('>');
            output.push_str(&render_inlines_html(
                site,
                &comment.inlines,
                link_mode,
                context.with_scope(CllLanguageScope::of_line_comment(comment)),
                scope,
            ));
            output.push_str("</span>");
        }
        output.push_str("</li>");
    }
    output.push_str("</ul>");
    output.into_piece()
}

#[requires(true)]
#[ensures(true)]
fn render_ebnf_html(
    site: &CllSite,
    id: Option<&str>,
    entries: &[CllEbnfEntry],
    link_mode: CllLinkRenderMode,
    scope: &jbotci_budget::TextScope,
) -> String {
    let mut output = scope.buffer_with(
        &(scope.format(format_args!(
            "<div{} class=\"cll-ebnf\">",
            render_optional_id(id, scope)
        ))),
    );
    for entry in entries {
        for source_anchor_id in &entry.source_anchor_ids {
            output.push_str("<span class=\"cll-anchor-alias\" aria-hidden=\"true\" id=\"");
            output.push_str(&escape_html_in_scope(source_anchor_id, &scope));
            output.push_str("\"></span>");
        }
        output.push_str("<section class=\"cll-ebnf-entry\" id=\"");
        output.push_str(&escape_html_in_scope(&entry.anchor_id, &scope));
        output.push_str("\"><div class=\"cll-ebnf-head\">");
        render_ebnf_link_html(
            site,
            "cll-ebnf-rule",
            &entry.rule_name,
            &entry.rule_href,
            &mut output,
            link_mode,
        );
        output.push_str(" <span class=\"cll-ebnf-assign\">⩴</span></div>");
        output.push_str("<pre class=\"cll-ebnf-rhs\">");
        output.push_str(&render_ebnf_tokens_html(site, &entry.rhs, link_mode, scope));
        output.push_str("</pre></section>");
    }
    output.push_str("</div>");
    output.into_piece()
}

#[requires(true)]
#[ensures(true)]
fn render_ebnf_tokens_html(
    site: &CllSite,
    tokens: &[CllEbnfToken],
    link_mode: CllLinkRenderMode,
    scope: &jbotci_budget::TextScope,
) -> String {
    let lines = wrap_ebnf_choice_lines(tokens);
    if lines.len() == 1 {
        return render_ebnf_token_line_html(site, &lines[0], link_mode, scope);
    }
    let mut output = scope.buffer();
    for line in lines {
        output.push_str("<span class=\"cll-ebnf-choice-line\">");
        output.push_str(&render_ebnf_token_line_html(site, &line, link_mode, scope));
        output.push_str("</span>");
    }
    output.into_piece()
}

#[requires(true)]
#[ensures(true)]
fn render_ebnf_token_line_html(
    site: &CllSite,
    tokens: &[CllEbnfToken],
    link_mode: CllLinkRenderMode,
    scope: &jbotci_budget::TextScope,
) -> String {
    let mut output = scope.buffer();
    for token in tokens {
        match token {
            CllEbnfToken::Text { body } => {
                output.push_str(&escape_html_in_scope(body, &scope));
            }
            CllEbnfToken::Operator { body } => {
                output.push_str("<span class=\"cll-ebnf-op\">");
                output.push_str(&escape_html_in_scope(body, &scope));
                output.push_str("</span>");
            }
            CllEbnfToken::Hash { body } => {
                output.push_str("<span class=\"cll-ebnf-hash\">");
                output.push_str(&escape_html_in_scope(body, &scope));
                output.push_str("</span>");
            }
            CllEbnfToken::Terminal { body, href } => {
                render_ebnf_link_html(
                    site,
                    "cll-ebnf-terminal",
                    body,
                    href,
                    &mut output,
                    link_mode,
                );
            }
            CllEbnfToken::ElidableTerminator { body, href } => {
                render_ebnf_elidable_html(site, body, href, &mut output, link_mode);
            }
            CllEbnfToken::Nonterminal { body, href } => {
                render_ebnf_link_html(
                    site,
                    "cll-ebnf-nonterminal",
                    body,
                    href,
                    &mut output,
                    link_mode,
                );
            }
        }
    }
    output.into_piece()
}

#[requires(true)]
#[ensures(true)]
fn render_ebnf_elidable_html(
    site: &CllSite,
    body: &str,
    href: &Option<String>,
    output: &mut jbotci_budget::TextBuffer,
    link_mode: CllLinkRenderMode,
) {
    let scope = output.scope();
    let body_html = if let Some((prefix, suffix)) = cll_ebnf_elidable_hash_pieces(body, &scope) {
        scope.format(format_args!(
            "{}<span class=\"cll-ebnf-hash\">#</span>{}",
            escape_html_in_scope(&prefix, &scope),
            escape_html_in_scope(&suffix, &scope)
        ))
    } else {
        escape_html_in_scope(body, &scope)
    };
    render_ebnf_link_body_html(
        site,
        "cll-ebnf-elidable",
        &body_html,
        href,
        output,
        link_mode,
    );
}

#[requires(true)]
#[ensures(true)]
fn cll_ebnf_elidable_hash_pieces(
    body: &str,
    scope: &jbotci_budget::TextScope,
) -> Option<(String, String)> {
    let inner = body.strip_prefix('/')?.strip_suffix('/')?;
    let inner_without_hash = inner.strip_suffix('#')?;
    Some((
        scope.format(format_args!("/{inner_without_hash}")),
        "/".to_owned(),
    ))
}

#[requires(!class_name.is_empty())]
#[ensures(true)]
fn render_ebnf_link_html(
    site: &CllSite,
    class_name: &str,
    body: &str,
    href: &Option<String>,
    output: &mut jbotci_budget::TextBuffer,
    link_mode: CllLinkRenderMode,
) {
    let scope = output.scope();
    render_ebnf_link_body_html(
        site,
        class_name,
        &escape_html_in_scope(body, &scope),
        href,
        output,
        link_mode,
    );
}

#[requires(!class_name.is_empty())]
#[ensures(true)]
fn render_ebnf_link_body_html(
    site: &CllSite,
    class_name: &str,
    body_html: &str,
    href: &Option<String>,
    output: &mut jbotci_budget::TextBuffer,
    link_mode: CllLinkRenderMode,
) {
    let scope = output.scope();
    if link_mode == CllLinkRenderMode::Web
        && let Some(href) = href
    {
        output.push_str("<a class=\"");
        output.push_str(class_name);
        output.push_str("\" href=\"");
        output.push_str(&escape_html_in_scope(&render_ebnf_href(site, href), &scope));
        output.push_str("\">");
        output.push_str(body_html);
        output.push_str("</a>");
    } else {
        output.push_str("<span class=\"");
        output.push_str(class_name);
        output.push_str("\">");
        output.push_str(body_html);
        output.push_str("</span>");
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
#[ensures(kind.role().is_none_or(|role| ret.split(' ').filter(|class| *class == role.as_str()).count() == 1))]
pub fn cll_language_span_classes(kind: &CllLanguageSpanKind) -> Cow<'static, str> {
    match kind {
        CllLanguageSpanKind::ForeignPhrase { role: Some(role) } => {
            Cow::Owned(format!("spa-cll-foreignphrase {}", role.as_str()))
        }
        CllLanguageSpanKind::ForeignPhrase { role: None } => Cow::Borrowed("spa-cll-foreignphrase"),
        // Every `<phrase>` span has the class `cll-phrase`, and its role, if
        // any, as a second class. A phrase without a role only names its
        // language, which the `lang` attribute carries.
        CllLanguageSpanKind::Phrase { role: Some(role) } => {
            Cow::Owned(format!("cll-phrase {}", role.as_str()))
        }
        CllLanguageSpanKind::Phrase { role: None } => Cow::Borrowed("cll-phrase"),
        CllLanguageSpanKind::StatusMark { .. } => Cow::Borrowed("cll-phrase status-mark"),
        CllLanguageSpanKind::JboPhrase
        | CllLanguageSpanKind::MarkedValsi
        | CllLanguageSpanKind::WordGroup => Cow::Borrowed("spa-cll-jbophrase"),
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn link_kind_class(kind: CllLinkKind) -> &'static str {
    match kind {
        CllLinkKind::Section => "spa-cll-link-section",
        CllLinkKind::Example => "spa-cll-link-example",
        CllLinkKind::Dictionary => "spa-cll-link-dictionary",
        CllLinkKind::Rafsi => "spa-cll-link-rafsi",
        CllLinkKind::Parse => "spa-cll-link-parse",
        CllLinkKind::Asset => "spa-cll-link-asset",
        CllLinkKind::External => "spa-cll-link-external",
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn render_block_html(
    site: &CllSite,
    block: &CllBlock,
    link_mode: CllLinkRenderMode,
) -> String {
    let scope = jbotci_budget::TextScope::new(
        jbotci_budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    );
    scope
        .finish(render_block_html_in_scope(
            site,
            block,
            link_mode,
            CllTextContext::latin(),
            &scope,
        ))
        .expect("unrestricted HTML rendering")
}
