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
    GithubBlockStartEscape, GithubLinePosition, github_block_start_escape,
    write_github_display_math, write_github_inline_math, write_github_markup_text,
    write_github_text,
};
use jbotci_unicode_script::{ScriptPosition, script_character};

use super::*;
use crate::quote::QuoteDepth;
use crate::visitor::{self, visit_shown_inline_run_through_spans};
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
    context: CllTextContext,
) {
    let scope = output.scope();
    match block {
        CllBlock::Paragraph {
            role,
            language,
            inlines,
            text,
            ..
        } => {
            let context = context.within(language.as_ref());
            // A status note writes its body after its label, in the middle
            // of a line. Any other paragraph starts a block.
            if role.as_ref().is_some_and(CllParagraphRole::is_status_note) {
                let body = if inlines.is_empty() {
                    Cow::Owned(
                        dialect_text_in_scope(&context.display(text), dialect, &scope).into_owned(),
                    )
                } else {
                    Cow::Owned(render_inlines_markdown(
                        inlines,
                        dialect,
                        InlinePosition::MidLine,
                        context,
                        &scope,
                    ))
                };
                push_status_note_markdown(output, &body);
            } else if inlines.is_empty() {
                output.push_str(&dialect_block_text_in_scope(
                    &context.display(text),
                    dialect,
                    false,
                    &scope,
                ));
            } else {
                output.push_str(&render_inlines_markdown(
                    inlines,
                    dialect,
                    InlinePosition::BlockStart,
                    context,
                    &scope,
                ));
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
                    render_block_markdown_to(
                        site,
                        block,
                        &mut item_text,
                        depth + 1,
                        dialect,
                        context,
                    );
                }
                output.push_str(trim_xml_space(&item_text));
                output.push('\n');
            }
            output.push('\n');
        }
        CllBlock::Example { example_id } => {
            if let Some(example) = cll_lookup_example(site, example_id) {
                render_example_markdown_to(site, example, output, dialect, context);
            }
        }
        CllBlock::Table {
            caption,
            header_rows,
            body_rows,
            ..
        } => match dialect {
            CllMarkdownDialect::GitHub => render_table_markdown(
                site,
                caption.as_deref(),
                header_rows,
                body_rows,
                output,
                context,
            ),
            CllMarkdownDialect::Discord => {
                if let Some(caption) = caption {
                    output.push_str("**");
                    output.push_str(&render_inlines_markdown(
                        caption,
                        dialect,
                        InlinePosition::MidLine,
                        context,
                        &scope,
                    ));
                    output.push_str("**\n\n");
                }
                push_discord_rows(
                    header_rows.iter().chain(body_rows.iter()).map(|row| {
                        row.iter()
                            .map(|cell| {
                                single_line(
                                    &blocks_text_in_scope(
                                        site,
                                        &cell.blocks,
                                        context.within(cell.language.as_ref()),
                                        &scope,
                                    ),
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
                render_simple_list_table_markdown(rows, output, context);
            }
            CllMarkdownDialect::Discord => push_discord_rows(
                rows.iter().map(|row| {
                    row.iter()
                        .map(|cell| {
                            cell.as_deref()
                                .map(|inlines| {
                                    single_line(
                                        &inline_text_in_scope(inlines, context, &scope),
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
                output.push_str(&render_inlines_markdown(
                    &entry.term,
                    dialect,
                    InlinePosition::MidLine,
                    context,
                    &scope,
                ));
                output.push_str("**\n\n");
                for block in &entry.blocks {
                    render_block_markdown_to(site, block, output, depth, dialect, context);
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
            output.push_str(&dialect_block_text_in_scope(alt, dialect, false, &scope));
            output.push_str("\n\n");
            if let Some(title) = title {
                output.push_str(&render_inlines_markdown(
                    title,
                    dialect,
                    InlinePosition::BlockStart,
                    context,
                    &scope,
                ));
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
                render_block_markdown_to(site, block, output, depth, dialect, context);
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
            output.push_str(&render_inlines_markdown(
                inlines,
                dialect,
                InlinePosition::MidLine,
                context,
                &scope,
            ));
            output.push_str("\n\n");
        }
        CllBlock::BlockQuote { blocks, .. } => {
            let mut inner = scope.buffer();
            for block in blocks {
                render_block_markdown_to(site, block, &mut inner, depth, dialect, context);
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
            output.push_str(&render_inlines_markdown(
                body,
                dialect,
                InlinePosition::BlockStart,
                context,
                &scope,
            ));
            output.push_str("\n\n");
        }
        CllBlock::InterlinearGloss { aligned, lines, .. } => match dialect {
            CllMarkdownDialect::GitHub => {
                render_interlinear_markdown(*aligned, lines, output, context)
            }
            CllMarkdownDialect::Discord => render_interlinear_discord(lines, output, context),
        },
        CllBlock::CmavoList {
            titles,
            headers,
            rows,
            ..
        } => match dialect {
            CllMarkdownDialect::GitHub => {
                render_cmavo_list_markdown(titles, headers, rows, output, context);
            }
            CllMarkdownDialect::Discord => {
                render_cmavo_list_discord(titles, headers, rows, output, context);
            }
        },
        CllBlock::Lojbanization { lines, .. } => match dialect {
            CllMarkdownDialect::GitHub => {
                render_lojbanization_markdown(lines, output, context);
            }
            CllMarkdownDialect::Discord => {
                for line in lines {
                    output.push_str("- **");
                    output.push_str(line.kind.as_str());
                    output.push_str("**: ");
                    output.push_str(&render_inlines_markdown(
                        &line.body,
                        dialect,
                        InlinePosition::MidLine,
                        context.with_scope(CllLanguageScope::lojban_if(line.kind.is_lojban())),
                        &scope,
                    ));
                    if let Some(comment) = &line.comment {
                        output.push_str(" — ");
                        output.push_str(&render_inlines_markdown(
                            &comment.inlines,
                            dialect,
                            InlinePosition::MidLine,
                            context.with_scope(CllLanguageScope::of_line_comment(comment)),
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
                output.push_str(&render_inlines_markdown(
                    &part.body,
                    dialect,
                    InlinePosition::MidLine,
                    context.with_scope(CllLanguageScope::lojban_if(part.kind.is_lojban())),
                    &scope,
                ));
                if let Some(comment) = &part.comment {
                    output.push_str(" — ");
                    output.push_str(&render_inlines_markdown(
                        &comment.inlines,
                        dialect,
                        InlinePosition::MidLine,
                        context.with_scope(CllLanguageScope::of_line_comment(comment)),
                        &scope,
                    ));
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
#[expensive_ensures(dialect == CllMarkdownDialect::Discord || output.scope().is_exceeded() || output.contains(dialect_text_in_scope(&example.label, dialect, &output.scope()).as_ref()))]
#[expensive_ensures(
    output.scope().is_exceeded() || !output[old(output.len())..].contains(NO_BREAK_SPACE),
    "Markdown writes U+00A0 as an ordinary space"
)]
pub(crate) fn render_example_markdown_to(
    site: &CllSite,
    example: &CllExample,
    output: &mut jbotci_budget::TextBuffer,
    dialect: CllMarkdownDialect,
    context: CllTextContext,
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
        render_block_markdown_to(site, block, output, 0, dialect, context);
    }
    if example.blocks.is_empty() {
        for (index, line) in example.lines.iter().enumerate() {
            let display = line.display_text_in(context.orthography());
            match dialect {
                CllMarkdownDialect::GitHub => {
                    if line.kind == CllExampleLineKind::Text {
                        // The lines form one paragraph, so a later line
                        // continues the text of the line before it.
                        output.push_str(&dialect_block_text_in_scope(
                            &display,
                            dialect,
                            index > 0,
                            &scope,
                        ));
                    } else {
                        let text = dialect_text_in_scope(&display, dialect, &scope);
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
                    push_text(output, &display, dialect);
                }
            }
            output.push('\n');
        }
        output.push('\n');
    }
}

/// Where a run of the book's inlines goes in the Markdown output. Every
/// caller of `render_inlines_markdown` states it, so no caller can write
/// book inlines at the start of a block without the block-start rule.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InlinePosition {
    /// The inlines start block content: a paragraph, or the content after a
    /// list marker or a quote prefix.
    BlockStart,
    /// Something else comes first on the line, such as generated markup or
    /// a label, or the inlines fill a table cell.
    MidLine,
}

/// Markdown for `inlines` at `position`.
///
/// On GitHub, the book's literal text at a block start must not open a
/// block, such as the heading that `# is shorthand for …` would open. The
/// first pass renders the inlines and measures the literal text that they
/// write before any markup. When the shared rule finds a block opener inside
/// that literal text, the second pass writes its escape there. A marker that
/// the renderer writes itself, such as the `*` of an emphasis, stays markup.
/// Discord has no such rule.
#[requires(true)]
#[expensive_ensures(
    scope.is_exceeded() || !ret.contains(NO_BREAK_SPACE),
    "Markdown writes U+00A0 as an ordinary space"
)]
pub(crate) fn render_inlines_markdown(
    inlines: &[CllInline],
    dialect: CllMarkdownDialect,
    position: InlinePosition,
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
) -> String {
    let render = |block_start: &mut BlockStartLiteral| {
        render_inlines_markdown_in(
            inlines,
            dialect,
            false,
            context,
            QuoteDepth::OUTSIDE,
            block_start,
            scope,
        )
    };
    if dialect == CllMarkdownDialect::Discord || position == InlinePosition::MidLine {
        return render(&mut new!(BlockStartLiteral::Closed));
    }
    let mut measure = new!(BlockStartLiteral::Measuring { literal_len: 0 });
    let body = render(&mut measure);
    let literal_len = match measure.as_data() {
        data!(BlockStartLiteral::Measuring { literal_len })
        | data!(BlockStartLiteral::Measured { literal_len }) => *literal_len,
        _ => unreachable!("the first pass only measures"),
    };
    match github_block_start_escape(&body, false) {
        Some(escape) if escape.at() < literal_len => {
            render(&mut new!(BlockStartLiteral::Escaping {
                written: 0,
                escape
            }))
        }
        _ => body,
    }
}

/// `text`, the book's literal text, as content that starts a block in the
/// dialect. On GitHub, the shared rule keeps the start from opening a block
/// (see `render_inlines_markdown`). `under_text` says that the
/// text instead starts a line that continues a paragraph.
#[requires(true)]
#[expensive_ensures(!ret.contains(NO_BREAK_SPACE))]
pub(crate) fn dialect_block_text_in_scope<'text>(
    text: &'text str,
    dialect: CllMarkdownDialect,
    under_text: bool,
    scope: &jbotci_budget::TextScope,
) -> Cow<'text, str> {
    let written = dialect_text_in_scope(text, dialect, scope);
    match dialect {
        CllMarkdownDialect::GitHub => match github_block_start_escape(&written, under_text) {
            Some(escape) => {
                let mut escaped = scope.buffer();
                // An exceeded scope is recorded in the scope, so the caller sees it.
                let _ = escape.write(&mut escaped, &written, 0);
                Cow::Owned(escaped.into_piece())
            }
            None => written,
        },
        CllMarkdownDialect::Discord => written,
    }
}

/// The literal text at the start of a block, for
/// `render_inlines_markdown` at a block start.
///
/// Literal text is what `push_text` writes for a text inline, and the
/// target that a link with no content shows. Any other output is markup,
/// even when it looks like text, such as the subscript of a place.
#[invariant(::Measuring { .. } => true)]
#[invariant(::Measured { .. } => true)]
#[invariant(::Escaping { written, escape } => *written <= escape.at())]
#[derive(Debug, Clone, PartialEq, Eq)]
enum BlockStartLiteral {
    /// No block starts here, or markup came before any escape.
    Closed,
    /// The first pass: `literal_len` bytes of literal text came first.
    Measuring { literal_len: usize },
    /// Markup ended the literal text after `literal_len` bytes.
    Measured { literal_len: usize },
    /// The second pass: `written` bytes of literal text came first, and the
    /// escape comes at `escape.at()`.
    Escaping {
        written: usize,
        escape: GithubBlockStartEscape,
    },
}

impl BlockStartLiteral {
    /// Writes `text`, which is literal text in its written form, and counts
    /// or escapes it. A buffer that reaches its limit keeps only part of the
    /// output, or none of it, and the scope records that.
    #[requires(true)]
    #[ensures(
        output.scope().is_exceeded() || output.len() >= old(output.len()) + text.len(),
        "the whole text is written unless the buffer reached its limit"
    )]
    fn push_literal(&mut self, output: &mut jbotci_budget::TextBuffer, text: &str) {
        let next = match self.as_data() {
            // The second pass places the escape by the offsets of the first
            // pass, so its literal text must be the same. After the scope
            // fails, a text that needs a scope buffer comes back empty, and
            // the offsets no longer hold. Nothing more reaches the output
            // then, and the caller discards it, so the escape ends here.
            data!(BlockStartLiteral::Escaping { .. }) if output.scope().is_exceeded() => {
                *self = new!(BlockStartLiteral::Closed);
                return;
            }
            data!(BlockStartLiteral::Measuring { literal_len }) => {
                new!(BlockStartLiteral::Measuring {
                    literal_len: *literal_len + text.len(),
                })
            }
            data!(BlockStartLiteral::Escaping { written, escape })
                if escape.at() < *written + text.len() =>
            {
                // An exceeded scope is recorded in the scope, so the caller sees it.
                let _ = escape.write(output, text, *written);
                *self = new!(BlockStartLiteral::Closed);
                return;
            }
            data!(BlockStartLiteral::Escaping { written, escape }) => {
                new!(BlockStartLiteral::Escaping {
                    written: *written + text.len(),
                    escape: *escape,
                })
            }
            _ => {
                output.push_str(text);
                return;
            }
        };
        *self = next;
        output.push_str(text);
    }

    /// Records that markup comes next, so the literal text at the start of
    /// the block has ended.
    #[requires(!matches!(self.as_data(), data!(BlockStartLiteral::Escaping { .. })), "the escape lies inside the literal text")]
    #[ensures(!matches!(self.as_data(), data!(BlockStartLiteral::Measuring { .. })))]
    fn end_literal(&mut self) {
        if let data!(BlockStartLiteral::Measuring { literal_len }) = self.as_data() {
            *self = new!(BlockStartLiteral::Measured {
                literal_len: *literal_len,
            });
        }
    }
}

/// Markdown for `inlines` whose parent is Lojban text when `lojban` is true.
///
/// `lojban` only decides the Discord marks. `context` decides the letters
/// of the text, by the rules that the web reader uses.
///
/// An ordinary role span, such as a `<phrase>`, adds no mark of its own, so
/// the run looks through it. In Discord, a Lojban phrase in text that is not
/// Lojban is set in italics, the same as a `jbophrase`; inside Lojban text
/// it needs no mark, and a mark there would nest the italics. `block_start`
/// follows the literal text at the start of a block through the nested runs,
/// which write in the same order as the output.
#[requires(true)]
#[expensive_ensures(
    scope.is_exceeded() || !ret.contains(NO_BREAK_SPACE),
    "Markdown writes U+00A0 as an ordinary space"
)]
fn render_inlines_markdown_in(
    inlines: &[CllInline],
    dialect: CllMarkdownDialect,
    lojban: bool,
    context: CllTextContext,
    quote_depth: QuoteDepth,
    block_start: &mut BlockStartLiteral,
    scope: &jbotci_budget::TextScope,
) -> String {
    let mut output = scope.buffer();
    let see_through = |kind: &CllLanguageSpanKind, language: Option<&CllLanguage>| {
        kind.is_ordinary_role_span()
            && !(dialect == CllMarkdownDialect::Discord
                && !lojban
                && cll_lojban_context(false, kind, language))
    };
    visit_shown_inline_run_through_spans(inlines, context, &see_through, |item| {
        let (inline, context) = match item.into_data() {
            data!(visitor::ShownRunItem::Text(text)) => {
                block_start
                    .push_literal(&mut output, &dialect_text_in_scope(&text, dialect, scope));
                return;
            }
            data!(visitor::ShownRunItem::Inline { inline, context }) => (inline, context),
        };
        match inline {
            CllInline::Text(_) => unreachable!("the run item invariant keeps text out of `Inline`"),
            CllInline::Emphasis { inlines, .. } => {
                block_start.end_literal();
                output.push('*');
                output.push_str(&render_inlines_markdown_in(
                    inlines,
                    dialect,
                    lojban,
                    context,
                    quote_depth,
                    block_start,
                    scope,
                ));
                output.push('*');
            }
            // The book's own Markdown build writes the marks that a browser
            // shows for `<q>`: double marks outside, single marks inside,
            // and so on alternately. The plain text uses the same rule.
            CllInline::Quote { inlines, .. } => {
                block_start.end_literal();
                let marks = quote_depth.marks();
                output.push(marks.open);
                output.push_str(&render_inlines_markdown_in(
                    inlines,
                    dialect,
                    lojban,
                    context,
                    quote_depth.inside(),
                    block_start,
                    scope,
                ));
                output.push(marks.close);
            }
            CllInline::LanguageSpan {
                kind: CllLanguageSpanKind::WordGroup,
                inlines,
                ..
            } => {
                // Escape punctuation in the context of the whole label.
                let text = inline_plain_text(inlines);
                let shown = context.in_link(CllLinkKind::Dictionary).display(&text);
                block_start
                    .push_literal(&mut output, &dialect_text_in_scope(&shown, dialect, scope));
            }
            CllInline::LanguageSpan {
                kind,
                language,
                inlines,
            } => match dialect {
                CllMarkdownDialect::GitHub => output.push_str(&render_inlines_markdown_in(
                    inlines,
                    dialect,
                    cll_lojban_context(lojban, kind, language.as_ref()),
                    context.in_span(kind, language.as_ref()),
                    quote_depth,
                    block_start,
                    scope,
                )),
                // The web reader sets Lojban and foreign phrases in
                // italics; Discord can do the same.
                CllMarkdownDialect::Discord => {
                    block_start.end_literal();
                    output.push('*');
                    output.push_str(&render_inlines_markdown_in(
                        inlines,
                        dialect,
                        cll_lojban_context(lojban, kind, language.as_ref()),
                        context.in_span(kind, language.as_ref()),
                        quote_depth,
                        block_start,
                        scope,
                    ));
                    output.push('*');
                }
            },
            CllInline::CiteTitle { inlines } => match dialect {
                CllMarkdownDialect::GitHub => output.push_str(&render_inlines_markdown_in(
                    inlines,
                    dialect,
                    lojban,
                    context,
                    quote_depth,
                    block_start,
                    scope,
                )),
                // The web reader sets cited titles in italics; Discord can
                // do the same.
                CllMarkdownDialect::Discord => {
                    block_start.end_literal();
                    output.push('*');
                    output.push_str(&render_inlines_markdown_in(
                        inlines,
                        dialect,
                        lojban,
                        context,
                        quote_depth,
                        block_start,
                        scope,
                    ));
                    output.push('*');
                }
            },
            CllInline::Subscript { inlines } => {
                block_start.end_literal();
                push_script(
                    &mut output,
                    inlines,
                    ScriptPosition::Subscript,
                    dialect,
                    lojban,
                    context,
                    quote_depth,
                    block_start,
                );
            }
            CllInline::Superscript { inlines } => {
                block_start.end_literal();
                push_script(
                    &mut output,
                    inlines,
                    ScriptPosition::Superscript,
                    dialect,
                    lojban,
                    context,
                    quote_depth,
                    block_start,
                );
            }
            CllInline::Link {
                target,
                inlines,
                kind,
            } => match kind.plain_disposition() {
                CllPlainLinkDisposition::KeepContent => {
                    let link_context = context.in_link(*kind);
                    let text = render_inlines_markdown_in(
                        inlines,
                        dialect,
                        lojban,
                        link_context,
                        quote_depth,
                        block_start,
                        scope,
                    );
                    if text.is_empty() {
                        // A link with no content shows its target. The
                        // target of a Lojban link is the word, so it is
                        // text in the link. Any other target is an
                        // address and keeps its letters.
                        let shown = if cll_link_text_is_lojban(*kind) {
                            link_context.display(target)
                        } else {
                            Cow::Borrowed(target.as_str())
                        };
                        block_start.push_literal(
                            &mut output,
                            &dialect_text_in_scope(&shown, dialect, scope),
                        );
                    } else {
                        output.push_str(&text);
                    }
                }
                CllPlainLinkDisposition::Drop => {}
            },
            CllInline::Code(text) => {
                block_start.end_literal();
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
                block_start.end_literal();
                let text = render_inlines_markdown_in(
                    inlines,
                    dialect,
                    lojban,
                    context,
                    quote_depth,
                    block_start,
                    scope,
                );
                output.push('[');
                if text.is_empty() {
                    push_text(&mut output, &context.display(shown), dialect);
                } else {
                    output.push_str(&text);
                }
                output.push(']');
            }
            CllInline::InlineMath { text, latex, .. } => {
                block_start.end_literal();
                match dialect {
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
                }
            }
            CllInline::Anchor { .. } => {}
            // Neither dialect has subscript markup that works in every
            // context, so the index is a Unicode subscript.
            CllInline::Place { place } => {
                block_start.end_literal();
                output.push_str(&place.subscript_text());
            }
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
    context: CllTextContext,
    quote_depth: QuoteDepth,
    block_start: &mut BlockStartLiteral,
) {
    let scope = output.scope();
    if let Some(text) = unicode_script_text(inlines, position, context) {
        output.push_str(&text);
        return;
    }
    let body = render_inlines_markdown_in(
        inlines,
        dialect,
        lojban,
        context,
        quote_depth,
        block_start,
        &scope,
    );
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

/// The Unicode script form of `inlines`, when they are text and each
/// character of their shown text has a script form in `position`.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|script| !script.is_empty()))]
#[expensive_ensures(ret.is_some() == (
    inlines.iter().any(|inline| matches!(inline, CllInline::Text(text) if !context.display(text).is_empty()))
        && inlines.iter().all(|inline| matches!(inline, CllInline::Text(text)
            if context.display(text).chars().all(|character| script_character(character, position).is_some())))
))]
fn unicode_script_text(
    inlines: &[CllInline],
    position: ScriptPosition,
    context: CllTextContext,
) -> Option<String> {
    let mut script = String::new();
    for inline in inlines {
        let CllInline::Text(text) = inline else {
            return None;
        };
        for character in context.display(text).chars() {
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
    context: CllTextContext,
) {
    let scope = output.scope();
    if let Some(caption) = caption {
        output.push_str("**");
        output.push_str(&render_inlines_markdown(
            caption,
            CllMarkdownDialect::GitHub,
            InlinePosition::MidLine,
            context,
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
                .map(|cell| table_cell_markdown_text(site, cell, context, &scope))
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
    context: CllTextContext,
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
                                    InlinePosition::MidLine,
                                    context,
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
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
) -> String {
    // The cell's text is the book's text, so it gets the same backslash
    // before each `<` and `&` as the prose. A cell's own language decides
    // for its text, as on the web.
    markdown_table_cell_text(
        &dialect_text_in_scope(
            &blocks_text_in_scope(
                site,
                &cell.blocks,
                context.within(cell.language.as_ref()),
                &scope,
            ),
            CllMarkdownDialect::GitHub,
            scope,
        ),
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
    context: CllTextContext,
) {
    let scope = output.scope();
    let dialect = CllMarkdownDialect::GitHub;
    // A row is Lojban by its kind, and a note is not Lojban, as on the web.
    let note_context = context.with_scope(CllLanguageScope::OUTSIDE);
    let cell_text = |cell: &[CllInline], row_context: CllTextContext| {
        markdown_table_cell_text(
            &render_inlines_markdown(cell, dialect, InlinePosition::MidLine, row_context, &scope),
            &scope,
        )
    };
    if !aligned {
        for line in lines {
            match line {
                CllInterlinearLine::Row { row } => {
                    let (row, row_context) = row.for_render(context);
                    let body = scope.join(
                        row.cells
                            .iter()
                            .map(|cell| {
                                render_inlines_markdown(
                                    cell,
                                    dialect,
                                    InlinePosition::MidLine,
                                    row_context,
                                    &scope,
                                )
                            })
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
                    output.push_str(&render_inlines_markdown(
                        &note.inlines,
                        dialect,
                        InlinePosition::MidLine,
                        note_context,
                        &scope,
                    ));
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
                        let (row, row_context) = row.for_render(context);
                        rows.push(
                            row.cells
                                .iter()
                                .map(|cell| cell_text(cell, row_context))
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
                        let (row, row_context) = row.for_render(context);
                        let body = scope.join(
                            row.cells
                                .iter()
                                .map(|cell| {
                                    render_inlines_markdown(
                                        cell,
                                        dialect,
                                        InlinePosition::MidLine,
                                        row_context,
                                        &scope,
                                    )
                                })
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
                        // A natlang note starts the content of a quote and a
                        // paragraph note starts a paragraph. The marks of a
                        // comment come before its text.
                        let position = match note.kind {
                            CllInterlinearNoteKind::Natlang | CllInterlinearNoteKind::Para => {
                                InlinePosition::BlockStart
                            }
                            CllInterlinearNoteKind::Comment => InlinePosition::MidLine,
                        };
                        let body = render_inlines_markdown(
                            &note.inlines,
                            dialect,
                            position,
                            note_context,
                            &scope,
                        );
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
    context: CllTextContext,
) {
    let scope = output.scope();
    let dialect = CllMarkdownDialect::Discord;
    for line in lines {
        let (label, body) = match line {
            CllInterlinearLine::Row { row } => {
                let (row, row_context) = row.for_render(context);
                (
                    row.kind.as_str(),
                    scope.join(
                        row.cells
                            .iter()
                            .map(|cell| {
                                render_inlines_markdown(
                                    cell,
                                    dialect,
                                    InlinePosition::MidLine,
                                    row_context,
                                    &scope,
                                )
                            })
                            .filter(|cell| !cell.is_empty()),
                        " ",
                    ),
                )
            }
            CllInterlinearLine::Note { note } => (
                note.kind.as_str(),
                render_inlines_markdown(
                    &note.inlines,
                    dialect,
                    InlinePosition::MidLine,
                    context.with_scope(CllLanguageScope::OUTSIDE),
                    &scope,
                ),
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
    context: CllTextContext,
) {
    let scope = output.scope();
    let dialect = CllMarkdownDialect::GitHub;
    for title in titles {
        output.push_str("**");
        output.push_str(&render_inlines_markdown(
            title,
            dialect,
            InlinePosition::MidLine,
            context,
            &scope,
        ));
        output.push_str("**\n\n");
    }
    if headers.is_empty() {
        for row in rows {
            let mut rendered_cells = Vec::new();
            let mut at_line_start = true;
            for cell in row {
                let rendered = if let Some(parts) = cell.word_parts() {
                    render_github_cmavo_word_parts(&parts, context, &scope, at_line_start)
                } else {
                    // Each row is a paragraph, so the first written cell
                    // starts a block, the same as a word-part cell.
                    let position = if at_line_start {
                        InlinePosition::BlockStart
                    } else {
                        InlinePosition::MidLine
                    };
                    trim_xml_space(&render_inlines_markdown(
                        cell.inlines(),
                        dialect,
                        position,
                        context.cmavo_cell(cell),
                        &scope,
                    ))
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
            markdown_table_cell_text(
                &render_inlines_markdown(cell, dialect, InlinePosition::MidLine, context, &scope),
                &scope,
            )
        })
        .collect::<Vec<_>>();
    let rendered_rows = rows.iter().map(|row| {
        row.iter()
            .map(|cell| {
                if let Some(parts) = cell.word_parts() {
                    // The cell sits after `| `, so it does not start a line.
                    // The GitHub escaper already wrote `\|`. A part has no
                    // line ending, so the cell text needs no second pass.
                    render_github_cmavo_word_parts(&parts, context, &scope, false)
                } else {
                    markdown_table_cell_text(
                        &render_inlines_markdown(
                            cell.inlines(),
                            dialect,
                            InlinePosition::MidLine,
                            context.cmavo_cell(cell),
                            &scope,
                        ),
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
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
    at_line_start: bool,
) -> String {
    if parts.is_empty() {
        return String::new();
    }
    let word = crate::cmavo_parts_text(parts, context, scope);
    escape_github_markdown_in_scope(&plain_prose_text(&word), scope, at_line_start)
}

#[requires(true)]
#[ensures(true)]
fn render_cmavo_list_discord(
    titles: &[Vec<CllInline>],
    headers: &[Vec<CllInline>],
    rows: &[Vec<CllCmavoListCell>],
    output: &mut jbotci_budget::TextBuffer,
    context: CllTextContext,
) {
    let scope = output.scope();
    let dialect = CllMarkdownDialect::Discord;
    for title in titles {
        output.push_str("**");
        output.push_str(&render_inlines_markdown(
            title,
            dialect,
            InlinePosition::MidLine,
            context,
            &scope,
        ));
        output.push_str("**\n\n");
    }
    if headers.is_empty() {
        for row in rows {
            let mut rendered_cells = Vec::new();
            let mut at_line_start = true;
            for cell in row {
                let rendered = if let Some(parts) = cell.word_parts() {
                    render_discord_cmavo_word_parts(&parts, context, &scope, at_line_start)
                } else {
                    // Each row is a paragraph, so the first written cell
                    // starts a block, the same as a word-part cell.
                    let position = if at_line_start {
                        InlinePosition::BlockStart
                    } else {
                        InlinePosition::MidLine
                    };
                    trim_xml_space(&render_inlines_markdown(
                        cell.inlines(),
                        dialect,
                        position,
                        context.cmavo_cell(cell),
                        &scope,
                    ))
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
        .map(|cell| single_line(&inline_text_in_scope(cell, context, &scope), &scope))
        .collect::<Vec<_>>();
    let body = rows.iter().map(|row| {
        row.iter()
            .map(|cell| {
                single_line(
                    &cmavo_list_cell_text_in_scope(cell, context, &scope),
                    &scope,
                )
            })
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
    context: CllTextContext,
    scope: &jbotci_budget::TextScope,
    at_line_start: bool,
) -> String {
    if parts.is_empty() {
        return String::new();
    }
    let word = crate::cmavo_parts_text(parts, context, scope);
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
    context: CllTextContext,
) {
    let scope = output.scope();
    let dialect = CllMarkdownDialect::GitHub;
    let rows = lines.iter().map(|line| {
        vec![
            line.kind.as_str().to_owned(),
            markdown_table_cell_text(
                &render_inlines_markdown(
                    &line.body,
                    dialect,
                    InlinePosition::MidLine,
                    context.with_scope(CllLanguageScope::lojban_if(line.kind.is_lojban())),
                    &scope,
                ),
                &scope,
            ),
            line.comment
                .as_ref()
                .map(|comment| {
                    markdown_table_cell_text(
                        &render_inlines_markdown(
                            &comment.inlines,
                            dialect,
                            InlinePosition::MidLine,
                            context.with_scope(CllLanguageScope::of_line_comment(comment)),
                            &scope,
                        ),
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
        // Each line of choices continues the paragraph that the rule name
        // opens, so the shared rule escapes only a marker that would
        // interrupt it.
        for line in wrap_ebnf_choice_lines(&entry.rhs) {
            let mut text = scope.buffer();
            for token in &line {
                text.push_str(ebnf_token_body(token));
            }
            output.push_str("  ");
            output.push_str(&dialect_block_text_in_scope(
                &text,
                CllMarkdownDialect::GitHub,
                true,
                &scope,
            ));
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
    render_block_markdown_to(
        site,
        block,
        &mut bounded,
        depth,
        dialect,
        CllTextContext::latin(),
    );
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
            render_inlines_markdown(
                &inlines,
                CllMarkdownDialect::Discord,
                InlinePosition::MidLine,
                CllTextContext::latin(),
                &scope
            ),
            render_inlines_markdown(
                &[CllInline::Text("an apostrophe, [h].".to_owned())],
                CllMarkdownDialect::Discord,
                InlinePosition::MidLine,
                CllTextContext::latin(),
                &scope,
            ),
        );
    }

    /// A paragraph of `inlines`.
    #[requires(true)]
    #[ensures(true)]
    fn paragraph(inlines: Vec<CllInline>) -> CllBlock {
        CllBlock::Paragraph {
            anchor_id: None,
            role: None,
            language: None,
            text: crate::inline_plain_text(&inlines),
            inlines,
        }
    }

    /// The Markdown of `block` in `dialect`.
    #[requires(true)]
    #[ensures(true)]
    fn block_markdown(block: &CllBlock, dialect: CllMarkdownDialect) -> String {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let mut markdown = String::new();
        render_block_markdown(site, block, &mut markdown, 0, dialect);
        markdown
    }

    /// The book's literal text at the start of a block opens no block on
    /// GitHub: alone, after a list marker and after a quote prefix. The rule
    /// sees text through a wrapper that writes no markup, so `##` in one run
    /// and ` word` in the next still read as a heading marker. A marker in
    /// the middle of a line, a hash with no space after it, and the markup
    /// that the renderer writes stay as they are. Discord is unchanged.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn literal_text_at_a_block_start_opens_no_block() {
        let text = |value: &str| CllInline::Text(value.to_owned());
        let github = |block: &CllBlock| block_markdown(block, CllMarkdownDialect::GitHub);
        let hash_word = || paragraph(vec![text("# word")]);
        assert_eq!(github(&hash_word()), "\\# word\n\n");
        assert_eq!(
            github(&CllBlock::List {
                ordered: false,
                items: vec![vec![hash_word()]],
            }),
            "- \\# word\n\n"
        );
        assert_eq!(
            github(&CllBlock::BlockQuote {
                id: None,
                blocks: vec![hash_word()],
            }),
            "> \\# word\n\n"
        );
        assert_eq!(
            github(&paragraph(vec![
                CllInline::CiteTitle {
                    inlines: vec![text("##")],
                },
                text(" word"),
            ])),
            "\\## word\n\n"
        );
        assert_eq!(
            github(&CllBlock::List {
                ordered: false,
                items: vec![vec![paragraph(vec![text("1. word")])]],
            }),
            "- 1\\. word\n\n"
        );
        // A paragraph with no inlines writes its text, with the same rule.
        assert_eq!(
            github(&CllBlock::Paragraph {
                anchor_id: None,
                role: None,
                language: None,
                inlines: Vec::new(),
                text: "> word".to_owned(),
            }),
            "\\> word\n\n"
        );
        for (inlines, expected) in [
            (vec![text("a # b")], "a # b\n\n"),
            (vec![text("#word")], "#word\n\n"),
            (
                vec![CllInline::Emphasis {
                    inlines: vec![text("word")],
                }],
                "*word*\n\n",
            ),
        ] {
            assert_eq!(github(&paragraph(inlines)), expected);
        }
        assert_eq!(
            github(&CllBlock::Heading {
                id: None,
                level: 2,
                title: "Title".to_owned(),
                inlines: vec![text("Title")],
            }),
            "## Title\n\n"
        );
        let scope = jbotci_budget::TextScope::new(
            jbotci_budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
        );
        assert_eq!(
            block_markdown(&hash_word(), CllMarkdownDialect::Discord),
            format!(
                "{}\n\n",
                render_inlines_markdown(
                    &[text("# word")],
                    CllMarkdownDialect::Discord,
                    InlinePosition::MidLine,
                    CllTextContext::latin(),
                    &scope
                )
            )
        );
    }

    /// Every other place that writes the book's text at the start of block
    /// content uses the same rule on GitHub: the notes of an aligned gloss,
    /// the first cell of a cmavo row without headers, a media description
    /// and title, a definition, and the lines of an example that has no
    /// blocks. A later example line continues the paragraph, so only a
    /// marker that interrupts a paragraph gets the escape there.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_github_block_start_escapes_literal_markers() {
        let text = |value: &str| CllInline::Text(value.to_owned());
        let github = |block: &CllBlock| block_markdown(block, CllMarkdownDialect::GitHub);
        let gloss_note = |kind: CllInterlinearNoteKind, value: &str| CllBlock::InterlinearGloss {
            id: None,
            aligned: true,
            itemized: false,
            parse_href: None,
            lines: vec![CllInterlinearLine::Note {
                note: new!(CllInterlinearNote {
                    kind,
                    inlines: vec![text(value)],
                }),
            }],
        };
        assert_eq!(
            github(&gloss_note(CllInterlinearNoteKind::Natlang, "# word")),
            "> \\# word\n\n"
        );
        assert_eq!(
            github(&gloss_note(CllInterlinearNoteKind::Para, "- word")),
            "\\- word\n\n"
        );
        let other = |value: &str| {
            new!(CllCmavoListCell::Other {
                inlines: vec![text(value)],
                language: None,
            })
        };
        assert_eq!(
            github(&CllBlock::CmavoList {
                id: None,
                titles: Vec::new(),
                headers: Vec::new(),
                rows: vec![vec![other("1. word"), other("X")]],
            }),
            "1\\. word | X\n\n"
        );
        assert_eq!(
            github(&CllBlock::Media {
                id: None,
                title: Some(vec![text("- b")]),
                src: "probe.svg".to_owned(),
                alt: "# a".to_owned(),
                text_diagram: None,
            }),
            "\\# a\n\n\\- b\n\n"
        );
        assert_eq!(
            github(&CllBlock::Definition {
                id: None,
                body: vec![text("> c")],
            }),
            "\\> c\n\n"
        );
        let site = embedded_cll_site().expect("embedded CLL should load");
        let line = |value: &str| {
            new!(CllExampleLine {
                kind: CllExampleLineKind::Text,
                text: value.to_owned(),
                comment: None,
            })
        };
        let example = site
            .examples_by_id
            .values()
            .next()
            .expect("the book has examples")
            .clone()
            .with_data(data! {
                blocks: Vec::new(),
                lines: vec![line("2. word"), line("2. word")],
            });
        let scope = jbotci_budget::TextScope::new(
            jbotci_budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
        );
        let mut output = scope.buffer();
        render_example_markdown_to(
            site,
            &example,
            &mut output,
            CllMarkdownDialect::GitHub,
            CllTextContext::latin(),
        );
        let output = output.into_piece();
        assert!(output.ends_with("\n\n2\\. word\n2. word\n\n"), "{output}");
    }

    /// Renders `inlines` at a GitHub block start at every limit up to the
    /// full length. Each run either reports the limit through the scope or
    /// gives the full output, with no contract failure. Returns the full
    /// output.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn assert_block_start_limits(inlines: &[CllInline]) -> String {
        let limited = |limit: usize| {
            jbotci_budget::TextScope::new(
                jbotci_budget::ByteLimit::new(limit).expect("positive limit"),
            )
        };
        let unlimited = limited(usize::MAX);
        let full = render_inlines_markdown(
            inlines,
            CllMarkdownDialect::GitHub,
            InlinePosition::BlockStart,
            CllTextContext::latin(),
            &unlimited,
        );
        assert!(!unlimited.is_exceeded());
        for limit in 1..=full.len() {
            let scope = limited(limit);
            let output = render_inlines_markdown(
                inlines,
                CllMarkdownDialect::GitHub,
                InlinePosition::BlockStart,
                CllTextContext::latin(),
                &scope,
            );
            // The renderer writes into a buffer of the scope, so a limit
            // below the full length always fails.
            assert!(
                limit == full.len() || scope.is_exceeded(),
                "{inlines:?} at {limit}"
            );
            assert!(
                scope.is_exceeded() || output == full,
                "{inlines:?} at {limit}"
            );
        }
        full
    }

    /// A limited buffer keeps only part of the output. At every limit up to
    /// the full length, each block-start path either reports the limit
    /// through the scope or gives the full output, with no contract failure.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn block_start_paths_report_every_output_limit() {
        let text = |value: &str| CllInline::Text(value.to_owned());
        let limited = |limit: usize| {
            jbotci_budget::TextScope::new(
                jbotci_budget::ByteLimit::new(limit).expect("positive limit"),
            )
        };
        for inlines in [
            vec![text("# word")],
            vec![text("1"), text(". word")],
            vec![
                text(" "),
                CllInline::Emphasis {
                    inlines: vec![text(" x")],
                },
            ],
        ] {
            assert_block_start_limits(&inlines);
        }
        for (line, under_text) in [("# word", false), ("2. word", true), ("    code", false)] {
            let unlimited = limited(usize::MAX);
            let full = dialect_block_text_in_scope(
                line,
                CllMarkdownDialect::GitHub,
                under_text,
                &unlimited,
            )
            .into_owned();
            for limit in 1..=full.len() {
                let scope = limited(limit);
                let output = dialect_block_text_in_scope(
                    line,
                    CllMarkdownDialect::GitHub,
                    under_text,
                    &scope,
                );
                // Text that needs no escape comes back borrowed, so only the
                // caller's buffer charges it to the scope.
                assert!(scope.is_exceeded() || output == full, "{line:?} at {limit}");
            }
        }
    }

    /// At a cut just after the first text, the scope fails in the first
    /// pass, which still finds the escape. The second pass then starts with
    /// a failed scope, and the text with `&` comes back empty, because it
    /// needs a scope buffer. So the escape is still pending when the
    /// emphasis ends the literal text. `push_literal` ends the escape first,
    /// or `end_literal` fails its precondition.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_failed_scope_ends_the_escape_before_markup() {
        let text = |value: &str| CllInline::Text(value.to_owned());
        assert_block_start_limits(&[
            text("# a&b"),
            CllInline::Emphasis {
                inlines: vec![text(&"c".repeat(40))],
            },
        ]);
    }

    /// As above, but a cited title follows. On GitHub it writes its text
    /// with no markup and as its own literal text, so the second pass gives
    /// `xyz` to the escape writer at an offset that the first pass measured
    /// for `\# a\&b`. `push_literal` ends the escape first, or the writer
    /// fails its punctuation precondition.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_failed_scope_ends_the_escape_before_more_literal_text() {
        let text = |value: &str| CllInline::Text(value.to_owned());
        let full = assert_block_start_limits(&[
            text("# a&b"),
            CllInline::CiteTitle {
                inlines: vec![text("xyz")],
            },
        ]);
        assert_eq!(full, "\\# a\\&bxyz");
    }

    /// The measurement of the literal text at a block start stops at the
    /// renderer's markup. Here a space comes first, and an emphasis with a
    /// space inside follows, so the output starts ` * x`. The rule sees a
    /// bullet after the space, but the `*` is the emphasis, so it stays
    /// markup and gets no escape.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn markup_inside_the_block_start_run_gets_no_escape() {
        let text = |value: &str| CllInline::Text(value.to_owned());
        let block = paragraph(vec![
            text(" "),
            CllInline::Emphasis {
                inlines: vec![text(" x")],
            },
        ]);
        assert_eq!(
            block_markdown(&block, CllMarkdownDialect::GitHub),
            " * x*\n\n"
        );
    }

    /// A GitHub table cell writes the book's text with a backslash before
    /// each `<` and `&`, the same as the prose.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn github_table_cells_escape_angle_brackets_and_ampersands() {
        let cell = |value: &str| {
            new!(CllTableCell {
                language: None,
                blocks: vec![paragraph(vec![CllInline::Text(value.to_owned())])],
                col_span: None,
                row_span: None,
                parse_href: None,
                parse_group: None,
            })
        };
        let table = CllBlock::Table {
            id: None,
            caption: None,
            header_rows: vec![vec![cell("h")]],
            body_rows: vec![vec![cell("a <b> & c")]],
            classes: Vec::new(),
        };
        assert_eq!(
            block_markdown(&table, CllMarkdownDialect::GitHub),
            "| h |\n| --- |\n| a \\<b> \\& c |\n\n"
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
