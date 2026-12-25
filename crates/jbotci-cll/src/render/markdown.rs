//! Markdown rendering of the book model in two dialects.
//!
//! GitHub-flavoured Markdown is what the CLI and the MCP tool emit: pipe
//! tables, math in the forms of `jbotci_github_markdown`, Unicode or HTML sub-
//! and superscripts, and the book's text with a backslash before each `<`
//! and `&`. A joined run of cmavo parts is not book prose. That run goes
//! through the shared literal escaper, so markup in the run stays text.
//! Discord's dialect has none of those, escapes ordinary text so the client
//! cannot misread it as formatting, and folds tabular content into code
//! blocks. Both dialects omit link destinations. HTML rendering is separate
//! and can keep them. Which link kinds survive, how a rule-status note is
//! labelled, and the example line kinds are shared between the two dialects.

use std::borrow::Cow;

use jbotci_github_markdown::{
    GithubLinePosition, write_github_display_math, write_github_inline_math,
    write_github_markup_text, write_github_text,
};
use jbotci_unicode_script::{ScriptPosition, script_character};

use super::*;
use crate::quote::QuoteDepth;
use crate::visitor::visit_inline_run_through_spans;
use crate::xml_space::{
    NO_BREAK_SPACE, is_all_xml_space, plain_preformatted_text, plain_prose_text, split_plain_space,
    trim_xml_space, trim_xml_space_end,
};

/// Appends `text` as inert content in the dialect. Markdown writes U+00A0
/// as an ordinary space.
#[requires(true)]
#[ensures(true)]
fn push_text(output: &mut jbotci_budget::TextBuffer, text: &str, dialect: CllMarkdownDialect) {
    let scope = output.scope();
    output.push_str(&dialect_text_in_scope(text, dialect, &scope));
}

/// `text` as inert content in the dialect. Markdown writes U+00A0 as an
/// ordinary space.
///
/// GitHub gets the book's text as it is, except that each `<` and `&` gets
/// a backslash. The dialect writes real `<sub>` and `<sup>` tags, so a tag
/// or an entity reference written as text in the book must stay text.
#[requires(true)]
#[ensures(!ret.contains(NO_BREAK_SPACE))]
pub(crate) fn dialect_text_in_scope<'text>(
    text: &'text str,
    dialect: CllMarkdownDialect,
    scope: &jbotci_budget::TextScope,
) -> Cow<'text, str> {
    let text = plain_prose_text(text);
    match dialect {
        CllMarkdownDialect::GitHub if !text.contains(['<', '&']) => text,
        CllMarkdownDialect::GitHub => {
            let mut escaped = scope.buffer();
            // An exceeded scope is recorded in the scope, so the caller sees it.
            let _ = write_github_markup_text(&mut escaped, &text);
            Cow::Owned(escaped.into_piece())
        }
        CllMarkdownDialect::Discord => Cow::Owned(escape_discord_markdown_in_scope(&text, &scope)),
    }
}

#[requires(true)]
#[expensive_ensures(
    output.scope().is_exceeded() || !output[old(output.len())..].contains(NO_BREAK_SPACE),
    "Markdown writes U+00A0 as an ordinary space"
)]
pub(crate) fn render_block_markdown_to(
    site: &CllSite,
    block: &CllBlock,
    output: &mut jbotci_budget::TextBuffer,
    depth: usize,
    dialect: CllMarkdownDialect,
) {
    let scope = output.scope();
    match block {
        CllBlock::Paragraph {
            role,
            inlines,
            text,
            ..
        } => {
            let body = if inlines.is_empty() {
                dialect_text_in_scope(text, dialect, &scope)
            } else {
                Cow::Owned(render_inlines_markdown(inlines, dialect, &scope))
            };
            if role.as_ref().is_some_and(CllParagraphRole::is_status_note) {
                push_status_note_markdown(output, &body);
            } else {
                output.push_str(&body);
            }
            output.push_str("\n\n");
        }
        CllBlock::List { ordered, items } => {
            for (index, item) in items.iter().enumerate() {
                let marker = if *ordered {
                    scope.format(format_args!("{}.", index + 1))
                } else {
                    "-".to_owned()
                };
                output.push_str(&scope.repeat("  ", depth));
                output.push_str(&marker);
                output.push(' ');
                let mut item_text = scope.buffer();
                for block in item {
                    render_block_markdown_to(site, block, &mut item_text, depth + 1, dialect);
                }
                output.push_str(trim_xml_space(&item_text));
                output.push('\n');
            }
            output.push('\n');
        }
        CllBlock::Example { example_id } => {
            if let Some(example) = cll_lookup_example(site, example_id) {
                render_example_markdown_to(site, example, output, dialect);
            }
        }
        CllBlock::Table {
            caption,
            header_rows,
            body_rows,
            ..
        } => match dialect {
            CllMarkdownDialect::GitHub => {
                render_table_markdown(site, caption.as_deref(), header_rows, body_rows, output)
            }
            CllMarkdownDialect::Discord => {
                if let Some(caption) = caption {
                    output.push_str("**");
                    output.push_str(&render_inlines_markdown(caption, dialect, &scope));
                    output.push_str("**\n\n");
                }
                push_discord_rows(
                    header_rows.iter().chain(body_rows.iter()).map(|row| {
                        row.iter()
                            .map(|cell| {
                                single_line(
                                    &blocks_plain_text_in_scope(site, &cell.blocks, &scope),
                                    &scope,
                                )
                            })
                            .collect::<Vec<_>>()
                    }),
                    output,
                );
            }
        },
        CllBlock::SimpleListTable { rows, .. } => match dialect {
            CllMarkdownDialect::GitHub => {
                render_simple_list_table_markdown(rows, output);
            }
            CllMarkdownDialect::Discord => push_discord_rows(
                rows.iter().map(|row| {
                    row.iter()
                        .map(|cell| {
                            cell.as_deref()
                                .map(|inlines| {
                                    single_line(
                                        &inline_plain_text_in_scope(inlines, &scope),
                                        &scope,
                                    )
                                })
                                .unwrap_or_default()
                        })
                        .collect::<Vec<_>>()
                }),
                output,
            ),
        },
        CllBlock::VariableList { entries, .. } => {
            for entry in entries {
                output.push_str("**");
                output.push_str(&render_inlines_markdown(&entry.term, dialect, &scope));
                output.push_str("**\n\n");
                for block in &entry.blocks {
                    render_block_markdown_to(site, block, output, depth, dialect);
                }
            }
        }
        CllBlock::Media {
            title,
            alt,
            text_diagram,
            ..
        } => {
            // Neither dialect writes an image link. The description is the
            // content a reader can use, and the text diagram is the only
            // picture the reader gets.
            push_text(output, alt, dialect);
            output.push_str("\n\n");
            if let Some(title) = title {
                output.push_str(&render_inlines_markdown(title, dialect, &scope));
                output.push_str("\n\n");
            }
            if let Some(diagram) = text_diagram {
                push_code_block(output, diagram, dialect);
            }
        }
        CllBlock::Rule { term, body, .. } => {
            output.push_str("**");
            push_text(output, term, dialect);
            output.push_str("**\n\n");
            for block in body {
                render_block_markdown_to(site, block, output, depth, dialect);
            }
        }
        CllBlock::Code { text, .. } => {
            push_code_block(output, text, dialect);
        }
        CllBlock::DisplayMath { text, latex, .. } => match dialect {
            CllMarkdownDialect::GitHub => {
                // The scope records an exceeded limit, so the result adds
                // nothing.
                let _ = write_github_display_math(output, &plain_prose_text(latex));
                output.push_str("\n\n");
            }
            // Discord renders no math; the readable text form is shown, or
            // the LaTeX source when the book carries no text form.
            CllMarkdownDialect::Discord => {
                push_code_block(output, math_text(text, latex), dialect);
            }
        },
        CllBlock::Heading { level, inlines, .. } => {
            let level = match dialect {
                CllMarkdownDialect::GitHub => usize::from(*level),
                // Discord supports three heading levels.
                CllMarkdownDialect::Discord => usize::from(*level).clamp(1, 3),
            };
            output.push_str(&scope.repeat("#", level));
            output.push(' ');
            output.push_str(&render_inlines_markdown(inlines, dialect, &scope));
            output.push_str("\n\n");
        }
        CllBlock::BlockQuote { blocks, .. } => {
            let mut inner = scope.buffer();
            for block in blocks {
                render_block_markdown_to(site, block, &mut inner, depth, dialect);
            }
            // The inner blocks end with a blank line. trim removes it.
            // The quote writes that blank line again after its own lines.
            let quoted = trim_xml_space(&inner);
            if quoted.is_empty() {
                output.push('\n');
            } else {
                push_markdown_quote_lines(output, quoted, true);
                output.push_str("\n\n");
            }
        }
        CllBlock::Definition { body, .. } | CllBlock::GrammarTemplate { body, .. } => {
            output.push_str(&render_inlines_markdown(body, dialect, &scope));
            output.push_str("\n\n");
        }
        CllBlock::InterlinearGloss { aligned, lines, .. } => match dialect {
            CllMarkdownDialect::GitHub => render_interlinear_markdown(*aligned, lines, output),
            CllMarkdownDialect::Discord => render_interlinear_discord(lines, output),
        },
        CllBlock::CmavoList {
            titles,
            headers,
            rows,
            ..
        } => match dialect {
            CllMarkdownDialect::GitHub => {
                render_cmavo_list_markdown(titles, headers, rows, output);
            }
            CllMarkdownDialect::Discord => {
                render_cmavo_list_discord(titles, headers, rows, output);
            }
        },
        CllBlock::Lojbanization { lines, .. } => match dialect {
            CllMarkdownDialect::GitHub => {
                render_lojbanization_markdown(lines, output);
            }
            CllMarkdownDialect::Discord => {
                for line in lines {
                    output.push_str("- **");
                    output.push_str(line.kind.as_str());
                    output.push_str("**: ");
                    output.push_str(&render_inlines_markdown(&line.body, dialect, &scope));
                    if let Some(comment) = &line.comment {
                        output.push_str(" — ");
                        output.push_str(&render_inlines_markdown(
                            &comment.inlines,
                            dialect,
                            &scope,
                        ));
                    }
                    output.push('\n');
                }
                output.push('\n');
            }
        },
        CllBlock::LujvoMaking { parts, .. } => {
            for part in parts {
                output.push_str("- **");
                output.push_str(part.kind.as_str());
                output.push_str("**: ");
                output.push_str(&render_inlines_markdown(&part.body, dialect, &scope));
                if let Some(comment) = &part.comment {
                    output.push_str(" — ");
                    output.push_str(&render_inlines_markdown(&comment.inlines, dialect, &scope));
                }
                output.push('\n');
            }
            output.push('\n');
        }
        CllBlock::Ebnf { entries, .. } => match dialect {
            CllMarkdownDialect::GitHub => render_ebnf_markdown(entries, output),
            CllMarkdownDialect::Discord => render_ebnf_discord(entries, output),
        },
    }
}

/// An example: its label, then its content blocks, or its legacy line list
/// when the book carries no blocks for it.
#[requires(true)]
#[ensures(dialect == CllMarkdownDialect::Discord || output.scope().is_exceeded() || output.contains(dialect_text_in_scope(&example.label, dialect, &output.scope()).as_ref()))]
#[expensive_ensures(
    output.scope().is_exceeded() || !output[old(output.len())..].contains(NO_BREAK_SPACE),
    "Markdown writes U+00A0 as an ordinary space"
)]
pub(crate) fn render_example_markdown_to(
    site: &CllSite,
    example: &CllExample,
    output: &mut jbotci_budget::TextBuffer,
    dialect: CllMarkdownDialect,
) {
    let scope = output.scope();
    match dialect {
        CllMarkdownDialect::GitHub => {
            output.push_str(&scope.format(format_args!(
                "### {}\n\n",
                dialect_text_in_scope(&example.label, dialect, &scope)
            )));
        }
        // Discord headings are large; a bold line keeps a section with many
        // examples readable, and the example title becomes subtext.
        CllMarkdownDialect::Discord => {
            output.push_str("**");
            push_text(output, &example.label, dialect);
            output.push_str("**\n");
            if let Some(title) = &example.title {
                output.push_str("-# ");
                push_text(output, title, dialect);
                output.push('\n');
            }
        }
    }
    for block in &example.blocks {
        render_block_markdown_to(site, block, output, 0, dialect);
    }
    if example.blocks.is_empty() {
        for line in &example.lines {
            match dialect {
                CllMarkdownDialect::GitHub => {
                    let display = line.display_text();
                    let text = dialect_text_in_scope(&display, dialect, &scope);
                    if line.kind == CllExampleLineKind::Text {
                        output.push_str(&text);
                    } else {
                        output.push_str(&scope.format(format_args!(
                            "{}: {}",
                            line.kind.as_str(),
                            text
                        )));
                    }
                }
                CllMarkdownDialect::Discord => {
                    output.push_str("- ");
                    if line.kind != CllExampleLineKind::Text {
                        output.push_str("**");
                        output.push_str(line.kind.as_str());
                        output.push_str("**: ");
                    }
                    push_text(output, &line.display_text(), dialect);
                }
            }
            output.push('\n');
        }
        output.push('\n');
    }
}

#[requires(true)]
#[expensive_ensures(
    scope.is_exceeded() || !ret.contains(NO_BREAK_SPACE),
    "Markdown writes U+00A0 as an ordinary space"
)]
pub(crate) fn render_inlines_markdown(
    inlines: &[CllInline],
    dialect: CllMarkdownDialect,
    scope: &jbotci_budget::TextScope,
) -> String {
    render_inlines_markdown_in(inlines, dialect, false, QuoteDepth::OUTSIDE, scope)
}

/// Markdown for `inlines` whose parent is Lojban text when `lojban` is true.
///
/// An ordinary role span, such as a `<phrase>`, adds no mark of its own, so
/// the run looks through it. In Discord, a Lojban phrase in text that is not
/// Lojban is set in italics, the same as a `jbophrase`; inside Lojban text
/// it needs no mark, and a mark there would nest the italics.
#[requires(true)]
#[expensive_ensures(
    scope.is_exceeded() || !ret.contains(NO_BREAK_SPACE),
    "Markdown writes U+00A0 as an ordinary space"
)]
fn render_inlines_markdown_in(
    inlines: &[CllInline],
    dialect: CllMarkdownDialect,
    lojban: bool,
    quote_depth: QuoteDepth,
    scope: &jbotci_budget::TextScope,
) -> String {
    let mut output = scope.buffer();
    let see_through = |kind: &CllLanguageSpanKind, language: Option<&CllLanguage>| {
        kind.is_ordinary_role_span()
            && !(dialect == CllMarkdownDialect::Discord
                && !lojban
                && cll_lojban_context(false, kind, language))
    };
    visit_inline_run_through_spans(inlines, &see_through, |inline| {
        match inline {
            CllInline::Text(text) => push_text(&mut output, text, dialect),
            CllInline::Emphasis { inlines, .. } => {
                output.push('*');
                output.push_str(&render_inlines_markdown_in(
                    inlines,
                    dialect,
                    lojban,
                    quote_depth,
                    scope,
                ));
                output.push('*');
            }
            // The book's own Markdown build writes the marks that a browser
            // shows for `<q>`: double marks outside, single marks inside,
            // and so on alternately. The plain text uses the same rule.
            CllInline::Quote { inlines, .. } => {
                let marks = quote_depth.marks();
                output.push(marks.open);
                output.push_str(&render_inlines_markdown_in(
                    inlines,
                    dialect,
                    lojban,
                    quote_depth.inside(),
                    scope,
                ));
                output.push(marks.close);
            }
            CllInline::LanguageSpan {
                kind,
                language,
                inlines,
            } => {
                let body = render_inlines_markdown_in(
                    inlines,
                    dialect,
                    cll_lojban_context(lojban, kind, language.as_ref()),
                    quote_depth,
                    scope,
                );
                match dialect {
                    CllMarkdownDialect::GitHub => output.push_str(&body),
                    // The web reader sets Lojban and foreign phrases in
                    // italics; Discord can do the same.
                    CllMarkdownDialect::Discord => {
                        output.push('*');
                        output.push_str(&body);
                        output.push('*');
                    }
                }
            }
            CllInline::CiteTitle { inlines } => {
                let body = render_inlines_markdown_in(inlines, dialect, lojban, quote_depth, scope);
                match dialect {
                    CllMarkdownDialect::GitHub => output.push_str(&body),
                    // The web reader sets cited titles in italics; Discord can
                    // do the same.
                    CllMarkdownDialect::Discord => {
                        output.push('*');
                        output.push_str(&body);
                        output.push('*');
                    }
                }
            }
            CllInline::Subscript { inlines } => push_script(
                &mut output,
                inlines,
                ScriptPosition::Subscript,
                dialect,
                lojban,
                quote_depth,
            ),
            CllInline::Superscript { inlines } => push_script(
                &mut output,
                inlines,
                ScriptPosition::Superscript,
                dialect,
                lojban,
                quote_depth,
            ),
            CllInline::Link {
                target,
                inlines,
                kind,
            } => {
                let text = render_inlines_markdown_in(inlines, dialect, lojban, quote_depth, scope);
                let text = if text.is_empty() {
                    dialect_text_in_scope(target, dialect, &scope)
                } else {
                    Cow::Owned(text)
                };
                match kind.plain_disposition() {
                    CllPlainLinkDisposition::KeepContent => output.push_str(&text),
                    CllPlainLinkDisposition::Drop => {}
                }
            }
            CllInline::Code(text) => {
                let text = plain_prose_text(text);
                match dialect {
                    CllMarkdownDialect::GitHub => {
                        output.push_str(&scope.format(format_args!("`{text}`")))
                    }
                    CllMarkdownDialect::Discord => {
                        output.push_str(&discord_inline_code_in_scope(&text, &scope))
                    }
                }
            }
            CllInline::Elidable { shown, inlines, .. } => {
                let text = render_inlines_markdown_in(inlines, dialect, lojban, quote_depth, scope);
                output.push('[');
                if text.is_empty() {
                    push_text(&mut output, shown, dialect);
                } else {
                    output.push_str(&text);
                }
                output.push(']');
            }
            CllInline::InlineMath { text, latex, .. } => match dialect {
                // The import rejects a formula whose TeX holds a backtick.
                // The scope records an exceeded limit, so the result adds
                // nothing.
                CllMarkdownDialect::GitHub => {
                    let _ = write_github_inline_math(&mut output, &plain_prose_text(latex));
                }
                CllMarkdownDialect::Discord => {
                    output.push_str(&discord_inline_code_in_scope(
                        &plain_prose_text(math_text(text, latex)),
                        &scope,
                    ));
                }
            },
            CllInline::Anchor { .. } => {}
            // Neither dialect has subscript markup that works in every
            // context, so the index is a Unicode subscript.
            CllInline::Place { place } => output.push_str(&place.subscript_text()),
        }
    });
    output.into_piece()
}

/// A sub- or superscript.
///
/// Text made only of characters that have a Unicode script form prints in
/// that form in both dialects, such as the `₁` of `x₁`. Any other content
/// prints as `<sub>…</sub>` or `<sup>…</sup>` on GitHub. Discord shows an
/// HTML tag as text, so there the content prints as it is.
#[requires(true)]
#[ensures(true)]
fn push_script(
    output: &mut jbotci_budget::TextBuffer,
    inlines: &[CllInline],
    position: ScriptPosition,
    dialect: CllMarkdownDialect,
    lojban: bool,
    quote_depth: QuoteDepth,
) {
    let scope = output.scope();
    if let Some(text) = unicode_script_text(inlines, position) {
        output.push_str(&text);
        return;
    }
    let body = render_inlines_markdown_in(inlines, dialect, lojban, quote_depth, &scope);
    match dialect {
        CllMarkdownDialect::GitHub => {
            let tag = match position {
                ScriptPosition::Subscript => "sub",
                ScriptPosition::Superscript => "sup",
            };
            output.push_str(&scope.format(format_args!("<{tag}>{body}</{tag}>")));
        }
        CllMarkdownDialect::Discord => output.push_str(&body),
    }
}

/// The Unicode script form of `inlines`, when they are text and each of its
/// characters has a script form in `position`.
#[requires(true)]
#[ensures(ret.is_some() == (
    inlines.iter().any(|inline| matches!(inline, CllInline::Text(text) if !text.is_empty()))
        && inlines.iter().all(|inline| matches!(inline, CllInline::Text(text)
            if text.chars().all(|character| script_character(character, position).is_some())))
))]
fn unicode_script_text(inlines: &[CllInline], position: ScriptPosition) -> Option<String> {
    let mut script = String::new();
    for inline in inlines {
        let CllInline::Text(text) = inline else {
            return None;
        };
        for character in text.chars() {
            script.push(script_character(character, position)?);
        }
    }
    (!script.is_empty()).then_some(script)
}

/// The readable form of a formula, or its LaTeX when the book has none.
#[requires(true)]
#[ensures(true)]
fn math_text<'a>(text: &'a str, latex: &'a str) -> &'a str {
    if is_all_xml_space(text) { latex } else { text }
}

/// A cell's text on one line. Markdown writes U+00A0 as an ordinary space.
#[requires(true)]
#[ensures(!ret.contains('\n') && !ret.contains(NO_BREAK_SPACE))]
fn single_line(text: &str, scope: &jbotci_budget::TextScope) -> String {
    scope.join(split_plain_space(text), " ")
}

/// A code block. Preformatted text keeps each space, so each U+00A0 becomes
/// one ordinary space.
#[requires(true)]
#[ensures(true)]
fn push_code_block(
    output: &mut jbotci_budget::TextBuffer,
    text: &str,
    dialect: CllMarkdownDialect,
) {
    let scope = output.scope();
    let text = &plain_preformatted_text(text);
    match dialect {
        CllMarkdownDialect::GitHub => {
            output.push_str("```\n");
            output.push_str(text);
            output.push_str("\n```\n\n");
        }
        CllMarkdownDialect::Discord => {
            output.push_str(&discord_code_block_in_scope(text, &scope));
            output.push_str("\n\n");
        }
    }
}

/// Discord has no tables: rows become ` | `-separated lines in a code block,
/// which keeps them legible without relying on column alignment.
#[requires(true)]
#[ensures(true)]
fn push_discord_rows<I>(rows: I, output: &mut jbotci_budget::TextBuffer)
where
    I: IntoIterator<Item = Vec<String>>,
{
    let scope = output.scope();
    let lines = scope.join(
        rows.into_iter()
            .map(|row| scope.join(row, " | "))
            .filter(|line| !is_all_xml_space(line)),
        "\n",
    );
    if lines.is_empty() {
        return;
    }
    output.push_str(&discord_code_block_in_scope(&lines, &scope));
    output.push_str("\n\n");
}

#[requires(true)]
#[ensures(true)]
fn render_table_markdown(
    site: &CllSite,
    caption: Option<&[CllInline]>,
    header_rows: &[Vec<CllTableCell>],
    body_rows: &[Vec<CllTableCell>],
    output: &mut jbotci_budget::TextBuffer,
) {
    let scope = output.scope();
    if let Some(caption) = caption {
        output.push_str("**");
        output.push_str(&render_inlines_markdown(
            caption,
            CllMarkdownDialect::GitHub,
            &scope,
        ));
        output.push_str("**\n\n");
    }
    let width = header_rows
        .iter()
        .chain(body_rows.iter())
        .map(Vec::len)
        .max()
        .unwrap_or(0);
    render_markdown_table_rows(
        header_rows.iter().chain(body_rows.iter()).map(|row| {
            row.iter()
                .map(|cell| table_cell_markdown_text(site, cell, &scope))
                .collect::<Vec<_>>()
        }),
        output,
        width,
    );
}

#[requires(true)]
#[ensures(true)]
fn render_simple_list_table_markdown(
    rows: &[Vec<Option<Vec<CllInline>>>],
    output: &mut jbotci_budget::TextBuffer,
) {
    let scope = output.scope();
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    render_markdown_table_rows(
        rows.iter().map(|row| {
            row.iter()
                .map(|cell| {
                    cell.as_deref()
                        .map(|inlines| {
                            markdown_table_cell_text(
                                &render_inlines_markdown(
                                    inlines,
                                    CllMarkdownDialect::GitHub,
                                    &scope,
                                ),
                                &scope,
                            )
                        })
                        .unwrap_or_default()
                })
                .collect::<Vec<_>>()
        }),
        output,
        width,
    );
}

#[requires(true)]
#[ensures(true)]
fn render_markdown_table_rows<I>(rows: I, output: &mut jbotci_budget::TextBuffer, width: usize)
where
    I: IntoIterator<Item = Vec<String>>,
{
    let mut rows = rows.into_iter().peekable();
    if width == 0 || rows.peek().is_none() {
        return;
    }
    for (row_index, row) in rows.enumerate() {
        output.push('|');
        for cell_index in 0..width {
            output.push(' ');
            output.push_str(row.get(cell_index).map(String::as_str).unwrap_or_default());
            output.push_str(" |");
        }
        output.push('\n');
        if row_index == 0 {
            output.push('|');
            for _ in 0..width {
                output.push_str(" --- |");
            }
            output.push('\n');
        }
    }
    output.push('\n');
}

/// One GitHub pipe-table cell.
///
/// Each line ending becomes `<br>`. A line ending is LF, CRLF, or a lone
/// CR. CRLF is one ending. Each `|` becomes `\|`. A rule-12 word does not
/// use this helper. The GitHub escaper already wrote `\|` in that word, and
/// a part has no line ending.
#[requires(true)]
#[ensures(scope.is_exceeded() || (!ret.contains('\n') && !ret.contains('\r')))]
#[ensures(scope.is_exceeded() || ret.matches('\\').count() == text.matches('\\').count() + text.matches('|').count())]
fn markdown_table_cell_text(text: &str, scope: &jbotci_budget::TextScope) -> String {
    let mut output = scope.buffer();
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\r' {
            output.push_str("<br>");
            index += 1;
            if bytes.get(index) == Some(&b'\n') {
                index += 1;
            }
            continue;
        }
        if bytes[index] == b'\n' {
            output.push_str("<br>");
            index += 1;
            continue;
        }
        if bytes[index] == b'|' {
            output.push_str("\\|");
            index += 1;
            continue;
        }
        let start = index;
        index += 1;
        while index < bytes.len()
            && bytes[index] != b'\n'
            && bytes[index] != b'\r'
            && bytes[index] != b'|'
        {
            index += 1;
        }
        output.push_str(&text[start..index]);
    }
    output.into_piece()
}

#[requires(true)]
#[ensures(true)]
fn table_cell_markdown_text(
    site: &CllSite,
    cell: &CllTableCell,
    scope: &jbotci_budget::TextScope,
) -> String {
    markdown_table_cell_text(
        &blocks_plain_text_in_scope(site, &cell.blocks, &scope),
        &scope,
    )
}

/// GitHub Markdown for an interlinear gloss, laid out the way the book's
/// Markdown build lays it out (`render_gloss_group` in
/// `scripts/docbook_to_gfm.rb`, tag v1.5.0): lines keep source order. In an
/// aligned gloss, a run of `jbo` rows and the run of `gloss` rows after it
/// form one table. Every other line stands alone. The book's build joins a
/// continuation group to the table before it; the import already joined
/// each continuation line to the row that it continues.
#[requires(true)]
#[ensures(true)]
fn render_interlinear_markdown(
    aligned: bool,
    lines: &[CllInterlinearLine],
    output: &mut jbotci_budget::TextBuffer,
) {
    let scope = output.scope();
    let dialect = CllMarkdownDialect::GitHub;
    let cell_text = |cell: &[CllInline]| {
        markdown_table_cell_text(&render_inlines_markdown(cell, dialect, &scope), &scope)
    };
    if !aligned {
        for line in lines {
            match line {
                CllInterlinearLine::Row { row } => {
                    let body = scope.join(
                        row.cells
                            .iter()
                            .map(|cell| render_inlines_markdown(cell, dialect, &scope))
                            .filter(|cell| !cell.is_empty()),
                        " ",
                    );
                    if !body.is_empty() {
                        output.push_str(row.kind.as_str());
                        output.push_str(": ");
                        output.push_str(&body);
                        output.push('\n');
                    }
                }
                CllInterlinearLine::Note { note } => {
                    output.push_str(note.kind.as_str());
                    output.push_str(": ");
                    output.push_str(&render_inlines_markdown(&note.inlines, dialect, &scope));
                    output.push('\n');
                }
            }
        }
        output.push('\n');
        return;
    }

    let mut index = 0;
    while index < lines.len() {
        match &lines[index] {
            CllInterlinearLine::Row { row } if row.kind == CllInterlinearRowKind::Jbo => {
                let mut rows = Vec::new();
                for kind in [CllInterlinearRowKind::Jbo, CllInterlinearRowKind::Gloss] {
                    while let Some(CllInterlinearLine::Row { row }) = lines.get(index)
                        && row.kind == kind
                    {
                        rows.push(
                            row.cells
                                .iter()
                                .map(|cell| cell_text(cell))
                                .collect::<Vec<_>>(),
                        );
                        index += 1;
                    }
                }
                let width = rows.iter().map(Vec::len).max().unwrap_or(0);
                render_markdown_table_rows(rows, output, width);
            }
            line => {
                match line {
                    CllInterlinearLine::Row { row } => {
                        let body = scope.join(
                            row.cells
                                .iter()
                                .map(|cell| render_inlines_markdown(cell, dialect, &scope))
                                .filter(|cell| !cell.is_empty()),
                            " ",
                        );
                        if !body.is_empty() {
                            output.push_str(row.kind.as_str());
                            output.push_str(": ");
                            output.push_str(&body);
                            output.push_str("\n\n");
                        }
                    }
                    CllInterlinearLine::Note { note } => {
                        let body = render_inlines_markdown(&note.inlines, dialect, &scope);
                        match note.kind {
                            CllInterlinearNoteKind::Natlang => {
                                output.push_str("> ");
                                output.push_str(&body);
                            }
                            CllInterlinearNoteKind::Comment => {
                                output.push('_');
                                output.push_str(&body);
                                output.push('_');
                            }
                            CllInterlinearNoteKind::Para => output.push_str(&body),
                        }
                        output.push_str("\n\n");
                    }
                }
                index += 1;
            }
        }
    }
}

/// Discord keeps every gloss as one labelled list line, aligned or not: the
/// client wraps table-like content on narrow screens, so word-by-word column
/// alignment cannot be relied on there. Lines keep source order. The import
/// already joined each continuation line to the row that it continues.
#[requires(true)]
#[ensures(true)]
fn render_interlinear_discord(
    lines: &[CllInterlinearLine],
    output: &mut jbotci_budget::TextBuffer,
) {
    let scope = output.scope();
    let dialect = CllMarkdownDialect::Discord;
    for line in lines {
        let (label, body) = match line {
            CllInterlinearLine::Row { row } => (
                row.kind.as_str(),
                scope.join(
                    row.cells
                        .iter()
                        .map(|cell| render_inlines_markdown(cell, dialect, &scope))
                        .filter(|cell| !cell.is_empty()),
                    " ",
                ),
            ),
            CllInterlinearLine::Note { note } => (
                note.kind.as_str(),
                render_inlines_markdown(&note.inlines, dialect, &scope),
            ),
        };
        if !body.is_empty() {
            output.push_str("- **");
            output.push_str(label);
            output.push_str("**: ");
            output.push_str(&body);
            output.push('\n');
        }
    }
    output.push('\n');
}

#[requires(true)]
#[ensures(true)]
fn render_cmavo_list_markdown(
    titles: &[Vec<CllInline>],
    headers: &[Vec<CllInline>],
    rows: &[Vec<CllCmavoListCell>],
    output: &mut jbotci_budget::TextBuffer,
) {
    let scope = output.scope();
    let dialect = CllMarkdownDialect::GitHub;
    for title in titles {
        output.push_str("**");
        output.push_str(&render_inlines_markdown(title, dialect, &scope));
        output.push_str("**\n\n");
    }
    if headers.is_empty() {
        for row in rows {
            let mut rendered_cells = Vec::new();
            let mut at_line_start = true;
            for cell in row {
                let rendered = if let Some(parts) = cell.word_parts() {
                    render_github_cmavo_word_parts(&parts, &scope, at_line_start)
                } else {
                    trim_xml_space(&render_inlines_markdown(cell.inlines(), dialect, &scope))
                        .to_owned()
                };
                if rendered.is_empty() {
                    continue;
                }
                rendered_cells.push(rendered);
                at_line_start = false;
            }
            if rendered_cells.is_empty() {
                continue;
            }
            output.push_str(&scope.join(&rendered_cells, " | "));
            output.push_str("\n\n");
        }
        return;
    }
    let header = headers
        .iter()
        .map(|cell| {
            markdown_table_cell_text(&render_inlines_markdown(cell, dialect, &scope), &scope)
        })
        .collect::<Vec<_>>();
    let rendered_rows = rows.iter().map(|row| {
        row.iter()
            .map(|cell| {
                if let Some(parts) = cell.word_parts() {
                    // The cell sits after `| `, so it does not start a line.
                    // The GitHub escaper already wrote `\|`. A part has no
                    // line ending, so the cell text needs no second pass.
                    render_github_cmavo_word_parts(&parts, &scope, false)
                } else {
                    markdown_table_cell_text(
                        &render_inlines_markdown(cell.inlines(), dialect, &scope),
                        &scope,
                    )
                }
            })
            .collect::<Vec<_>>()
    });
    render_markdown_table_rows(
        std::iter::once(header).chain(rendered_rows),
        output,
        headers
            .len()
            .max(rows.iter().map(Vec::len).max().unwrap_or(0)),
    );
}

/// `text` as literal GitHub Markdown, through the shared GitHub escaper.
///
/// Book prose does not use it: book text keeps its markup, and only each
/// `<` and `&` gets a backslash. A cmavo-part run does use it. If `text` begins a line, pass
/// `at_line_start` as true. The line before `text` is taken as blank, so a
/// setext underline on line zero stays as it is. A dictionary token such as
/// `.ui` is unchanged.
#[requires(true)]
#[ensures(scope.is_exceeded() || (text.is_empty() == ret.is_empty()))]
#[ensures(scope.is_exceeded() || !ret.contains("]("))]
#[ensures(
    scope.is_exceeded()
        || !crate::cmavo_table::is_dictionary_token(text)
        || ret == text
)]
fn escape_github_markdown_in_scope(
    text: &str,
    scope: &jbotci_budget::TextScope,
    at_line_start: bool,
) -> String {
    let mut escaped = scope.buffer();
    let mut position = GithubLinePosition {
        at_line_start,
        previous_line_has_text: false,
    };
    // An exceeded scope is recorded in the scope, so the caller sees it.
    let _ = write_github_text(&mut escaped, text, &mut position);
    escaped.into_piece()
}

/// GitHub text for adjacent valsi parts, as one word.
///
/// The function joins every part, then escapes that word once. When the word
/// starts a line, a heading, a list, or a thematic break in it stays text.
/// No space is added between parts. A dictionary token such as `.ui` is
/// written as it is.
#[requires(true)]
#[ensures(scope.is_exceeded() || ret.is_empty() == parts.is_empty())]
#[ensures(scope.is_exceeded() || !ret.contains("]("))]
fn render_github_cmavo_word_parts(
    parts: &[CllCmavoWordPart<'_>],
    scope: &jbotci_budget::TextScope,
    at_line_start: bool,
) -> String {
    if parts.is_empty() {
        return String::new();
    }
    let word = crate::cmavo_parts_plain_text(parts, scope);
    escape_github_markdown_in_scope(&plain_prose_text(&word), scope, at_line_start)
}

#[requires(true)]
#[ensures(true)]
fn render_cmavo_list_discord(
    titles: &[Vec<CllInline>],
    headers: &[Vec<CllInline>],
    rows: &[Vec<CllCmavoListCell>],
    output: &mut jbotci_budget::TextBuffer,
) {
    let scope = output.scope();
    let dialect = CllMarkdownDialect::Discord;
    for title in titles {
        output.push_str("**");
        output.push_str(&render_inlines_markdown(title, dialect, &scope));
        output.push_str("**\n\n");
    }
    if headers.is_empty() {
        for row in rows {
            let mut rendered_cells = Vec::new();
            let mut at_line_start = true;
            for cell in row {
                let rendered = if let Some(parts) = cell.word_parts() {
                    render_discord_cmavo_word_parts(&parts, &scope, at_line_start)
                } else {
                    trim_xml_space(&render_inlines_markdown(cell.inlines(), dialect, &scope))
                        .to_owned()
                };
                if rendered.is_empty() {
                    continue;
                }
                rendered_cells.push(rendered);
                at_line_start = false;
            }
            if rendered_cells.is_empty() {
                continue;
            }
            output.push_str(&scope.join(&rendered_cells, " · "));
            output.push('\n');
        }
        output.push('\n');
        return;
    }
    let header = headers
        .iter()
        .map(|cell| single_line(&inline_plain_text_in_scope(cell, &scope), &scope))
        .collect::<Vec<_>>();
    let body = rows.iter().map(|row| {
        row.iter()
            .map(|cell| single_line(&cmavo_list_cell_plain_text_in_scope(cell, &scope), &scope))
            .collect::<Vec<_>>()
    });
    push_discord_rows(std::iter::once(header).chain(body), output);
}

/// Discord text for adjacent valsi parts, as one word.
///
/// The function joins the parts, then escapes that word once. It wraps the
/// word in one italic span when every part is unlinked. When the word starts
/// a line, a heading or a list in it stays text. No space is added between
/// parts. A dictionary token such as `.ui` is written as it is.
#[requires(true)]
#[ensures(scope.is_exceeded() || ret.is_empty() == parts.is_empty())]
#[ensures(scope.is_exceeded() || !ret.contains("]("))]
fn render_discord_cmavo_word_parts(
    parts: &[CllCmavoWordPart<'_>],
    scope: &jbotci_budget::TextScope,
    at_line_start: bool,
) -> String {
    if parts.is_empty() {
        return String::new();
    }
    let word = crate::cmavo_parts_plain_text(parts, scope);
    let word = escape_discord_markdown_at(&plain_prose_text(&word), scope, at_line_start);
    if parts.iter().all(|part| part.target.is_none()) {
        scope.format(format_args!("*{word}*"))
    } else {
        word
    }
}

#[requires(true)]
#[ensures(true)]
fn render_lojbanization_markdown(
    lines: &[CllLojbanizationLine],
    output: &mut jbotci_budget::TextBuffer,
) {
    let scope = output.scope();
    let dialect = CllMarkdownDialect::GitHub;
    let rows = lines.iter().map(|line| {
        vec![
            line.kind.as_str().to_owned(),
            markdown_table_cell_text(
                &render_inlines_markdown(&line.body, dialect, &scope),
                &scope,
            ),
            line.comment
                .as_ref()
                .map(|comment| {
                    markdown_table_cell_text(
                        &render_inlines_markdown(&comment.inlines, dialect, &scope),
                        &scope,
                    )
                })
                .unwrap_or_default(),
        ]
    });
    render_markdown_table_rows(rows, output, 3);
}

#[requires(true)]
#[ensures(true)]
fn render_ebnf_markdown(entries: &[CllEbnfEntry], output: &mut jbotci_budget::TextBuffer) {
    let scope = output.scope();
    for entry in entries {
        for source_anchor_id in &entry.source_anchor_ids {
            output.push_str("<a id=\"");
            output.push_str(&escape_html_in_scope(source_anchor_id, &scope));
            output.push_str("\"></a>");
        }
        output.push_str("**");
        output.push_str(&dialect_text_in_scope(
            &entry.rule_name,
            CllMarkdownDialect::GitHub,
            &scope,
        ));
        output.push_str("** ⩴\n");
        for line in wrap_ebnf_choice_lines(&entry.rhs) {
            output.push_str("  ");
            for token in &line {
                output.push_str(&dialect_text_in_scope(
                    ebnf_token_body(token),
                    CllMarkdownDialect::GitHub,
                    &scope,
                ));
            }
            output.push('\n');
        }
        output.push_str("\n\n");
    }
}

/// Discord carries no anchors or in-text links, so grammar rules go into one
/// code block, which also preserves their indentation.
#[requires(true)]
#[ensures(true)]
fn render_ebnf_discord(entries: &[CllEbnfEntry], output: &mut jbotci_budget::TextBuffer) {
    let scope = output.scope();
    let mut text = scope.buffer();
    for (index, entry) in entries.iter().enumerate() {
        if index > 0 {
            text.push('\n');
        }
        text.push_str(&entry.rule_name);
        text.push_str(" ⩴\n");
        for line in wrap_ebnf_choice_lines(&entry.rhs) {
            text.push_str("  ");
            for token in &line {
                text.push_str(ebnf_token_body(token));
            }
            text.push('\n');
        }
    }
    if text.is_empty() {
        return;
    }
    output.push_str(&discord_code_block_in_scope(
        &plain_preformatted_text(trim_xml_space_end(&text)),
        &scope,
    ));
    output.push_str("\n\n");
}

#[requires(true)]
#[ensures(true)]
fn ebnf_token_body(token: &CllEbnfToken) -> &str {
    match token {
        CllEbnfToken::Text { body }
        | CllEbnfToken::Operator { body }
        | CllEbnfToken::Hash { body }
        | CllEbnfToken::Terminal { body, .. }
        | CllEbnfToken::ElidableTerminator { body, .. }
        | CllEbnfToken::Nonterminal { body, .. } => body,
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn render_block_markdown(
    site: &CllSite,
    block: &CllBlock,
    output: &mut String,
    depth: usize,
    dialect: CllMarkdownDialect,
) {
    let scope = jbotci_budget::TextScope::new(
        jbotci_budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    );
    let mut bounded = scope.buffer();
    render_block_markdown_to(site, block, &mut bounded, depth, dialect);
    output.push_str(
        &scope
            .finish(bounded.into_piece())
            .expect("unrestricted Markdown rendering"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn discord_markdown_keeps_role_marked_phrases_plain() {
        let scope = jbotci_budget::TextScope::new(
            jbotci_budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
        );
        let inlines = [
            CllInline::Text("an apostrophe, ".to_owned()),
            CllInline::LanguageSpan {
                kind: CllLanguageSpanKind::Phrase {
                    role: Some(CllPhraseRole::Ipa),
                },
                language: None,
                inlines: vec![CllInline::Text("[h]".to_owned())],
            },
            CllInline::Text(".".to_owned()),
        ];
        assert_eq!(
            render_inlines_markdown(&inlines, CllMarkdownDialect::Discord, &scope),
            render_inlines_markdown(
                &[CllInline::Text("an apostrophe, [h].".to_owned())],
                CllMarkdownDialect::Discord,
                &scope,
            ),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn github(text: &str, at_line_start: bool) -> String {
        let scope = jbotci_budget::TextScope::new(
            jbotci_budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
        );
        escape_github_markdown_in_scope(text, &scope, at_line_start)
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn github_escaper_makes_markup_literal_and_keeps_a_dictionary_token() {
        assert_eq!(github(".ui", true), ".ui");
        assert_eq!(github(".uinai", true), ".uinai");
        assert_eq!(github(".ui", false), ".ui");
        assert_eq!(github("www.example.com", false), "www.example.com");

        assert_eq!(github("# a", true), r"\# a");
        assert_eq!(github("## a", true), r"\## a");
        assert_eq!(github("#a", true), "#a");
        assert_eq!(github("# a", false), "# a");
        assert_eq!(github("- a", true), r"\- a");
        assert_eq!(github("+ a", true), r"\+ a");
        assert_eq!(github("roi-nai", true), "roi-nai");
        assert_eq!(github("-nai", false), "-nai");
        assert_eq!(github("a + b", true), "a + b");
        assert_eq!(github("> quote", true), r"\> quote");
        assert_eq!(github("1. aroi", true), r"1\. aroi");
        assert_eq!(github("1. aroi", false), "1. aroi");
        assert_eq!(github("1.5", true), "1.5");
        assert_eq!(github("*a* _b_", false), r"\*a\* \_b\_");
        assert_eq!(github("[a](b)", false), r"\[a\]\(b\)");
        assert_eq!(
            github("https://example.invalid", false),
            "https://example.invalid"
        );
        assert_eq!(
            github("http://www.lojban.org", false),
            "http://www.lojban.org"
        );
        assert_eq!(github("user@example.com", false), "user@example.com");
        assert_eq!(github("mailto:a@b.co", false), "mailto:a@b.co");
        assert_eq!(github("xmpp:a@b.co", false), "xmpp:a@b.co");
        assert_eq!(github("&copy;", false), r"\&copy;");
        assert_eq!(github("<em>", false), r"\<em\>");
        assert_eq!(github("`code`", false), r"\`code\`");
        assert_eq!(github("^2^", false), r"\^2\^");
        assert_eq!(github("a|b", false), r"a\|b");
        assert_eq!(github("![alt](x)", false), r"!\[alt\]\(x\)");

        assert_eq!(github("---", true), r"\---");
        assert_eq!(github("---", false), "---");
        assert_eq!(github("----", true), r"\----");
        assert_eq!(github("---\t", true), "\\---\t");
        assert_eq!(github("- - -", true), r"\- - -");
        assert_eq!(github("   ---", true), r"   \---");
        assert_eq!(github("    ---\n", true), "&#32;   ---\n");
        assert_eq!(github("    ---\r\n", true), "&#32;   ---\r\n");
        assert_eq!(github("    ---\r", true), "&#32;   ---\r");
        assert_eq!(github("\t---\n", true), "&#9;---\n");
        assert_eq!(github("\t---\r\n", true), "&#9;---\r\n");
        assert_eq!(github("\t---\r", true), "&#9;---\r");
        assert_eq!(github("***", true), r"\*\*\*");
        assert_eq!(github("___", true), r"\_\_\_");
        assert_eq!(github("* * *", true), r"\* \* \*");
        assert_eq!(github("--", true), "--");
        assert_eq!(github("---a", true), "---a");
        assert_eq!(github("===", true), "===");
        assert_eq!(github("Title\n---", true), "Title\n\\---");
        assert_eq!(github("Title\n--", true), "Title\n\\--");
        assert_eq!(github("Title\n=", true), "Title\n\\=");
        assert_eq!(github("Title\n===", false), "Title\n\\===");
        assert_eq!(github("Title\n\n=", true), "Title\n\n=");
        assert_eq!(github("Title\n= =", true), "Title\n= =");
        assert_eq!(github("---\r\n", true), "\\---\r\n");
        assert_eq!(github("Title\r\n==\r\n", true), "Title\r\n\\==\r\n");
        assert_eq!(github("#\r\n", true), "\\#\r\n");
        assert_eq!(github("1.\r\n", true), "1\\.\r\n");
        assert_eq!(github("Title\r==\r", true), "Title\r\\==\r");
        assert_eq!(github("---\r", true), "\\---\r");
        assert_eq!(github("\n===", false), "\n\\===");
        assert_eq!(github("   \n--", false), "   \n\\--");
        assert_eq!(github("\n\n===", false), "\n\n===");
        assert_eq!(github("\n    code", false), "\n    code");
        assert_eq!(github("\u{00a0}\n===", true), "\u{00a0}\n\\===");
        assert_eq!(github("Title\n:-", true), "Title\n\\:-");
        assert_eq!(github("Title\n-:", true), "Title\n\\-:");
        assert_eq!(github("Title\n:-:", true), "Title\n\\:-:");
        assert_eq!(github("Title\n   :-", true), "Title\n   \\:-");
        assert_eq!(github("Title\r:-", true), "Title\r\\:-");
        assert_eq!(github("Title\r\n:-:", true), "Title\r\n\\:-:");
        assert_eq!(github(":-", true), ":-");
        assert_eq!(github("Title\n:", true), "Title\n:");
        assert_eq!(github("Title\n:::", true), "Title\n:::");
        assert_eq!(github("Title\n:-\u{000b}", true), "Title\n\\:-\u{000b}");
        assert_eq!(github("Title\n:-\u{000c}", true), "Title\n\\:-\u{000c}");
        assert_eq!(github("Title\n:- \u{000c}", true), "Title\n\\:- \u{000c}");
        assert_eq!(github("Title\n-\u{000c}", true), "Title\n\\-\u{000c}");
        assert_eq!(github("Title\n=\u{000b}", true), "Title\n=\u{000b}");
        assert_eq!(github("Title\n=\u{000c}", true), "Title\n=\u{000c}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_joined_word_escapes_markup_and_has_no_link() {
        let site = crate::import::embedded_cll_site().expect("embedded CLL site");
        let word = new!(CllCmavoListCell::Adjacent {
            inlines: vec![
                CllInline::LanguageSpan {
                    kind: CllLanguageSpanKind::JboPhrase,
                    language: None,
                    inlines: vec![CllInline::Text("*www.example.com".to_owned())],
                },
                CllInline::Link {
                    target: "roi".to_owned(),
                    inlines: vec![CllInline::Text("roi".to_owned())],
                    kind: CllLinkKind::Dictionary,
                },
            ],
            valsi_words: Vec::new(),
        });
        assert!(word.word_parts().is_some());
        let block = CllBlock::CmavoList {
            id: None,
            titles: Vec::new(),
            headers: Vec::new(),
            rows: vec![vec![
                word,
                new!(CllCmavoListCell::Other {
                    inlines: vec![CllInline::Text("never".to_owned())],
                    language: None,
                }),
            ]],
        };
        let mut rendered = String::new();
        render_block_markdown(site, &block, &mut rendered, 0, CllMarkdownDialect::GitHub);
        assert_eq!(rendered, "\\*www.example.comroi | never\n\n");
        assert!(!rendered.contains("]("));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_headerless_discord_row_escapes_a_marker_at_the_end_of_a_cell() {
        for (cell, escaped) in [("-", "\\-"), ("1.", "1\\."), ("-#", "\\-#")] {
            let block = CllBlock::CmavoList {
                id: None,
                titles: Vec::new(),
                headers: Vec::new(),
                rows: vec![vec![
                    new!(CllCmavoListCell::Word {
                        inlines: vec![CllInline::Text(cell.to_owned())],
                        valsi_words: Vec::new(),
                    }),
                    new!(CllCmavoListCell::Other {
                        inlines: vec![CllInline::Text("none".to_owned())],
                        language: None,
                    }),
                ]],
            };
            assert_eq!(
                render_dialect(&block, CllMarkdownDialect::Discord),
                format!("{escaped} · none\n\n"),
                "{cell:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_headered_word_cell_escapes_a_pipe_inside_a_part() {
        let site = crate::import::embedded_cll_site().expect("embedded CLL site");
        let word = new!(CllCmavoListCell::Adjacent {
            inlines: vec![
                CllInline::LanguageSpan {
                    kind: CllLanguageSpanKind::JboPhrase,
                    language: None,
                    inlines: vec![CllInline::Text("a|b".to_owned())],
                },
                CllInline::LanguageSpan {
                    kind: CllLanguageSpanKind::JboPhrase,
                    language: None,
                    inlines: vec![CllInline::Text("z".to_owned())],
                },
            ],
            valsi_words: Vec::new(),
        });
        assert!(word.word_parts().is_some());
        let block = CllBlock::CmavoList {
            id: None,
            titles: Vec::new(),
            headers: vec![
                vec![CllInline::Text("cmavo".to_owned())],
                vec![CllInline::Text("gloss".to_owned())],
            ],
            rows: vec![vec![
                word,
                new!(CllCmavoListCell::Other {
                    inlines: vec![CllInline::Text("never".to_owned())],
                    language: None,
                }),
            ]],
        };
        let mut github = String::new();
        render_block_markdown(site, &block, &mut github, 0, CllMarkdownDialect::GitHub);
        assert_eq!(
            github,
            "| cmavo | gloss |\n| --- | --- |\n| a\\|bz | never |\n\n"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_ordinary_cell_with_a_line_ending_stays_in_the_row() {
        let site = crate::import::embedded_cll_site().expect("embedded CLL site");
        let word = new!(CllCmavoListCell::Other {
            inlines: vec![
                CllInline::LanguageSpan {
                    kind: CllLanguageSpanKind::JboPhrase,
                    language: None,
                    inlines: vec![CllInline::Text("a|b\r\nc\nd\re".to_owned())],
                },
                CllInline::LanguageSpan {
                    kind: CllLanguageSpanKind::JboPhrase,
                    language: None,
                    inlines: vec![CllInline::Text("z".to_owned())],
                },
            ],
            language: None,
        });
        let block = CllBlock::CmavoList {
            id: None,
            titles: Vec::new(),
            headers: vec![
                vec![CllInline::Text("cmavo".to_owned())],
                vec![CllInline::Text("gloss".to_owned())],
            ],
            rows: vec![vec![
                word,
                new!(CllCmavoListCell::Other {
                    inlines: vec![CllInline::Text("never".to_owned())],
                    language: None,
                }),
            ]],
        };
        let mut github = String::new();
        render_block_markdown(site, &block, &mut github, 0, CllMarkdownDialect::GitHub);
        assert_eq!(
            github,
            "| cmavo | gloss |\n| --- | --- |\n| a\\|b<br>c<br>d<br>ez | never |\n\n"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_header_and_an_ordinary_cell_keep_each_line_ending_inside_the_row() {
        let site = crate::import::embedded_cll_site().expect("embedded CLL site");
        let block = CllBlock::CmavoList {
            id: None,
            titles: Vec::new(),
            headers: vec![
                vec![CllInline::Text("p|q\nr".to_owned())],
                vec![CllInline::Text("c\r\nd".to_owned())],
                vec![CllInline::Text("e\rf".to_owned())],
            ],
            rows: vec![vec![
                new!(CllCmavoListCell::Other {
                    inlines: vec![CllInline::Text("g\nh".to_owned())],
                    language: None,
                }),
                new!(CllCmavoListCell::Other {
                    inlines: vec![CllInline::Text("i|j\r\nk".to_owned())],
                    language: None,
                }),
                new!(CllCmavoListCell::Other {
                    inlines: vec![CllInline::Text("l\rm".to_owned())],
                    language: None,
                }),
            ]],
        };
        let mut github = String::new();
        render_block_markdown(site, &block, &mut github, 0, CllMarkdownDialect::GitHub);
        assert_eq!(
            github,
            "| p\\|q<br>r | c<br>d | e<br>f |\n| --- | --- | --- |\n| g<br>h | i\\|j<br>k | l<br>m |\n\n"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn render_dialect(block: &CllBlock, dialect: CllMarkdownDialect) -> String {
        let site = crate::import::embedded_cll_site().expect("embedded CLL site");
        let mut output = String::new();
        render_block_markdown(site, block, &mut output, 0, dialect);
        output
    }

    #[requires(true)]
    #[ensures(true)]
    fn prose_paragraph(text: &str, status_note: bool) -> CllBlock {
        CllBlock::Paragraph {
            anchor_id: None,
            role: status_note.then(|| {
                CllParagraphRole::parse("status-note", Some("status:de-facto"))
                    .expect("status note")
                    .expect("status note")
            }),
            language: None,
            inlines: Vec::new(),
            text: text.to_owned(),
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_quote_prefixes_every_line_and_keeps_the_line_ending() {
        // `quoted` is the text after the first `> `, with each later line
        // already marked. A blank line keeps its `> `.
        let cases = [
            ("first\rsecond", "first\r> second"),
            ("first\r\rsecond", "first\r> \r> second"),
            ("first\r# second", "first\r> # second"),
            ("first\r\nsecond", "first\r\n> second"),
            ("first\r\n\r\nsecond", "first\r\n> \r\n> second"),
            ("first\r\n# second", "first\r\n> # second"),
        ];
        for (text, quoted) in cases {
            let note = format!("> **{CLL_STATUS_NOTE_LABEL}.** {quoted}");
            assert_eq!(status_note_markdown(text), note, "{text:?}");
            assert_eq!(
                render_dialect(&prose_paragraph(text, true), CllMarkdownDialect::GitHub),
                format!("{note}\n\n"),
                "status {text:?}"
            );
            assert_eq!(
                render_dialect(
                    &CllBlock::BlockQuote {
                        id: None,
                        blocks: vec![prose_paragraph(text, false)],
                    },
                    CllMarkdownDialect::GitHub,
                ),
                format!("> {quoted}\n\n"),
                "quote {text:?}"
            );
        }
        // Discord escapes the heading before the quote prefix. GitHub copies
        // the book text, so the same heading stays `#`.
        for (text, ending) in [("first\r# second", "\r"), ("first\r\n# second", "\r\n")] {
            let discord_quoted = format!("first{ending}> \\# second");
            assert_eq!(
                render_dialect(&prose_paragraph(text, true), CllMarkdownDialect::Discord),
                format!("> **{CLL_STATUS_NOTE_LABEL}.** {discord_quoted}\n\n"),
                "discord status {text:?}"
            );
            assert_eq!(
                render_dialect(
                    &CllBlock::BlockQuote {
                        id: None,
                        blocks: vec![prose_paragraph(text, false)],
                    },
                    CllMarkdownDialect::Discord,
                ),
                format!("> {discord_quoted}\n\n"),
                "discord quote {text:?}"
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn inline_paragraph(inlines: Vec<CllInline>) -> CllBlock {
        CllBlock::Paragraph {
            anchor_id: None,
            role: None,
            language: None,
            inlines,
            text: String::new(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn text(text: &str) -> CllInline {
        CllInline::Text(text.to_owned())
    }

    /// A script whose characters all have a Unicode script form prints in
    /// that form. Other content prints as an HTML tag on GitHub and as it is
    /// on Discord, which shows HTML tags as text.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn scripts_print_in_unicode_or_as_html_on_github_only() {
        let block = inline_paragraph(vec![
            text("x"),
            CllInline::Subscript {
                inlines: vec![text("12")],
            },
            text(" is the 4"),
            CllInline::Superscript {
                inlines: vec![text("th")],
            },
            text(", y"),
            CllInline::Superscript {
                inlines: vec![text("(\u{2212}1)")],
            },
            text(" and z"),
            CllInline::Subscript {
                inlines: vec![text("a b")],
            },
        ]);
        assert_eq!(
            render_dialect(&block, CllMarkdownDialect::GitHub),
            "x\u{2081}\u{2082} is the 4<sup>th</sup>, y\u{207d}\u{207b}\u{00b9}\u{207e} and z<sub>a b</sub>\n\n"
        );
        assert_eq!(
            render_dialect(&block, CllMarkdownDialect::Discord),
            "x\u{2081}\u{2082} is the 4th, y\u{207d}\u{207b}\u{00b9}\u{207e} and za b\n\n"
        );
    }

    /// GitHub inline math takes the backtick form, so Markdown in the TeX,
    /// such as `_`, stays TeX. Discord keeps the readable text in a code span.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn inline_math_takes_the_github_backtick_form() {
        let block = inline_paragraph(vec![
            text("so "),
            CllInline::InlineMath {
                text: "x\u{2081}".to_owned(),
                latex: "x_{1}^{*}".to_owned(),
                markup: String::new(),
            },
            text(" holds"),
        ]);
        assert_eq!(
            render_dialect(&block, CllMarkdownDialect::GitHub),
            "so $`x_{1}^{*}`$ holds\n\n"
        );
        assert_eq!(
            render_dialect(&block, CllMarkdownDialect::Discord),
            "so `x\u{2081}` holds\n\n"
        );
    }

    /// A quotation takes the marks that the book's own Markdown build
    /// writes: double marks outside, single marks inside, and double marks
    /// again inside those. Both dialects use them.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn markdown_quotations_take_the_books_marks() {
        let quote = |inlines| CllInline::Quote { inlines };
        let block = inline_paragraph(vec![
            text("A "),
            quote(vec![
                text("b "),
                quote(vec![text("c "), quote(vec![text("d")])]),
            ]),
            text(" e"),
        ]);
        for dialect in [CllMarkdownDialect::GitHub, CllMarkdownDialect::Discord] {
            assert_eq!(
                render_dialect(&block, dialect),
                "A \u{201c}b \u{2018}c \u{201c}d\u{201d}\u{2019}\u{201d} e\n\n",
                "{dialect:?}"
            );
        }
    }

    /// The GitHub dialect writes real `<sub>` and `<sup>` tags, so every `<`
    /// and `&` in the book's text gets a backslash and stays text. That
    /// includes one that cannot start HTML on its own, because the next
    /// inline can complete it: here `<` and `&` end one text and the next
    /// text starts with `b>` and `amp;`.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn book_text_cannot_start_html_on_github() {
        let block = prose_paragraph(
            "a <sub>1</sub> <!-- x --> <?p?> <https://x> &amp; &#35; &#x2212; b < c & d &post_word &x",
            false,
        );
        assert_eq!(
            render_dialect(&block, CllMarkdownDialect::GitHub),
            "a \\<sub>1\\</sub> \\<!-- x --> \\<?p?> \\<https://x> \\&amp; \\&#35; \\&#x2212; b \\< c \\& d \\&post_word \\&x\n\n"
        );
        let joined = inline_paragraph(vec![text("a <"), text("b> &"), text("amp; *c*")]);
        assert_eq!(
            render_dialect(&joined, CllMarkdownDialect::GitHub),
            "a \\<b> \\&amp; *c*\n\n"
        );
    }
}
