#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_ensures, invariant, new, requires};
use roxmltree::Node;

use super::{escape_html, normalized_plain_text, raw_text};

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CllMathDisplay {
    Inline,
    Block,
}

#[invariant(markup.starts_with("<math") && markup.ends_with("</math>"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CllMathRender {
    pub(crate) text: String,
    pub(crate) latex: String,
    pub(crate) markup: String,
}

#[requires(node.is_element())]
#[ensures(!ret.markup.is_empty())]
pub(crate) fn render_math_node(node: Node<'_, '_>, display: CllMathDisplay) -> CllMathRender {
    let text = normalized_plain_text(&raw_text(node));
    let latex = render_math_latex_node(node);
    let tag_name = node.tag_name().name();
    let markup = if tag_name == "math" {
        render_math_element(node)
    } else {
        let display_attr = match display {
            CllMathDisplay::Inline => "",
            CllMathDisplay::Block => " display=\"block\"",
        };
        format!("<math{display_attr}>{}</math>", render_math_body(node))
    };
    new!(CllMathRender {
        text,
        latex,
        markup,
    })
}

#[requires(node.is_element())]
#[ensures(!ret.is_empty())]
fn render_math_body(node: Node<'_, '_>) -> String {
    let rendered = render_math_nodes(node);
    if rendered.is_empty() {
        format!(
            "<mtext>{}</mtext>",
            escape_html(&normalized_plain_text(&raw_text(node)))
        )
    } else {
        rendered
    }
}

#[requires(parent.is_element())]
#[ensures(true)]
fn render_math_nodes(parent: Node<'_, '_>) -> String {
    let mut parts = Vec::new();
    for child in parent.children() {
        if child.is_text() {
            let text = child.text().unwrap_or_default().trim();
            if !text.is_empty() {
                parts.push(format!("<mtext>{}</mtext>", escape_html(text)));
            }
        } else if child.is_element() {
            let child_tag = child.tag_name().name();
            match child_tag {
                "superscript" => attach_math_script(&mut parts, "msup", render_math_script(child)),
                "subscript" => attach_math_script(&mut parts, "msub", render_math_script(child)),
                "indexterm" => {}
                _ if is_math_ml_tag_name(child_tag) => parts.push(render_math_element(child)),
                _ => {
                    let rendered = render_math_nodes(child);
                    if !rendered.is_empty() {
                        parts.push(rendered);
                    }
                }
            }
        }
    }
    parts.concat()
}

#[requires(node.is_element())]
#[ensures(!ret.is_empty())]
fn render_math_script(node: Node<'_, '_>) -> String {
    let rendered = render_math_nodes(node);
    if rendered.is_empty() {
        "<mtext></mtext>".to_owned()
    } else {
        rendered
    }
}

#[requires(!tag_name.is_empty())]
#[ensures(true)]
fn attach_math_script(parts: &mut Vec<String>, tag_name: &str, script: String) {
    let base = parts.pop().unwrap_or_else(|| "<mtext></mtext>".to_owned());
    parts.push(format!(
        "<{tag_name}><mrow>{base}</mrow><mrow>{script}</mrow></{tag_name}>"
    ));
}

#[requires(node.is_element())]
#[ensures(!ret.is_empty())]
fn render_math_element(node: Node<'_, '_>) -> String {
    let tag_name = node.tag_name().name();
    let attrs = node
        .attributes()
        .map(|attribute| {
            format!(
                " {}=\"{}\"",
                escape_html(attribute.name()),
                escape_html(attribute.value())
            )
        })
        .collect::<String>();
    format!(
        "<{tag_name}{attrs}>{}</{tag_name}>",
        render_math_nodes(node)
    )
}

#[requires(!tag_name.is_empty())]
#[ensures(true)]
fn is_math_ml_tag_name(tag_name: &str) -> bool {
    matches!(
        tag_name,
        "math"
            | "mrow"
            | "mfrac"
            | "msqrt"
            | "mroot"
            | "msub"
            | "msup"
            | "msubsup"
            | "munder"
            | "mover"
            | "munderover"
            | "mi"
            | "mn"
            | "mo"
            | "mtext"
            | "mtable"
            | "mtr"
            | "mtd"
            | "mlabeledtr"
            | "mstyle"
            | "mspace"
            | "mfenced"
            | "menclose"
            | "semantics"
            | "annotation"
            | "annotation-xml"
    )
}

/// How tall a fragment is, with no font measurement.
///
/// `Line` fits on one line. `Script` is one superscript, subscript, or
/// over/underscript layer. `Tall` is a fraction, a radical, a matrix, or two
/// or more script layers on one path. A fence copies the height of its
/// contents. Parentheses alone do not add a layer.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MathHeight {
    Line,
    Script,
    Tall,
}

impl MathHeight {
    #[requires(true)]
    #[ensures(matches!(
        (self, other, ret),
        (MathHeight::Tall, _, MathHeight::Tall)
            | (_, MathHeight::Tall, MathHeight::Tall)
            | (MathHeight::Script, MathHeight::Script, MathHeight::Script)
            | (MathHeight::Script, MathHeight::Line, MathHeight::Script)
            | (MathHeight::Line, MathHeight::Script, MathHeight::Script)
            | (MathHeight::Line, MathHeight::Line, MathHeight::Line)
    ))]
    fn join(self, other: Self) -> Self {
        match (self, other) {
            (Self::Tall, _) | (_, Self::Tall) => Self::Tall,
            (Self::Script, _) | (_, Self::Script) => Self::Script,
            (Self::Line, Self::Line) => Self::Line,
        }
    }

    /// One script layer above `self`, and never more than `Tall`.
    #[requires(true)]
    #[ensures(ret != MathHeight::Line)]
    #[ensures(self == MathHeight::Line || ret == MathHeight::Tall)]
    fn add_layer(self) -> Self {
        match self {
            Self::Line => Self::Script,
            Self::Script | Self::Tall => Self::Tall,
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct TexPiece {
    tex: String,
    height: MathHeight,
}

/// Which way a fence character faces.
///
/// A bar pairs with a bar. An open pairs with a close, including a mixed
/// interval such as `(a,b]`. The two families do not pair with each other.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FenceSide {
    Open,
    Close,
    Bar,
}

/// One direct child of a horizontal row, before fence pairs are chosen.
///
/// A fence stays a fence until the row is assembled. Searching the finished
/// TeX for delimiters would also resize parentheses that the author wrote
/// as text. A piece may hold any rendered fragment. A fence's plain token,
/// sized token and side are the same delimiter.
#[invariant(::Piece(_) => true)]
#[invariant(::Fence { plain, sized, side, .. } => matches!(
    (plain.as_str(), sized.as_deref(), side),
    ("(", Some("("), FenceSide::Open)
        | ("[", Some("["), FenceSide::Open)
        | ("\\{", Some("\\{"), FenceSide::Open)
        | (")", Some(")"), FenceSide::Close)
        | ("]", Some("]"), FenceSide::Close)
        | ("\\}", Some("\\}"), FenceSide::Close)
        | ("|", Some("|"), FenceSide::Bar)
))]
#[derive(Debug, Clone, PartialEq, Eq)]
enum HorizontalItem {
    Piece(TexPiece),
    Fence {
        /// TeX for the fence when it is not stretched. `{` is already `\{`.
        plain: String,
        /// Token that may follow `\left` or `\right`.
        sized: Option<String>,
        side: FenceSide,
        stretchy: bool,
    },
}

/// The opening or closing attribute of `mfenced`.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct Delimiter {
    plain: String,
    sized: Option<String>,
}

#[requires(node.is_element())]
#[ensures(true)]
fn render_math_latex_node(node: Node<'_, '_>) -> String {
    render_piece(node).tex
}

#[requires(node.is_element())]
#[ensures(true)]
fn render_piece(node: Node<'_, '_>) -> TexPiece {
    match node.tag_name().name() {
        "superscript" => render_docbook_script(node, DocbookScript::Sup),
        "subscript" => render_docbook_script(node, DocbookScript::Sub),
        "math" | "mrow" | "mstyle" | "semantics" | "annotation" | "annotation-xml" | "mtd" => {
            assemble(&horizontal_items(node))
        }
        "mfrac" => render_frac(node),
        "msqrt" => render_sqrt(node),
        "mroot" => render_root(node),
        "msub" | "munder" => render_scripted(node, ScriptForm::Sub),
        "msup" | "mover" => render_scripted(node, ScriptForm::Sup),
        "msubsup" | "munderover" => render_scripted(node, ScriptForm::SubSup),
        "mfenced" => render_mfenced(node),
        "mtable" => render_table(node),
        "mtr" | "mlabeledtr" => render_table_row(node),
        "mi" | "mn" | "mo" | "mtext" => TexPiece {
            tex: math_latex_text(&raw_text(node)),
            height: MathHeight::Line,
        },
        "mspace" => TexPiece {
            tex: " ".to_owned(),
            height: MathHeight::Line,
        },
        "indexterm" => TexPiece {
            tex: String::new(),
            height: MathHeight::Line,
        },
        _ => assemble(&horizontal_items(node)),
    }
}

/// DocBook `superscript` and `subscript` name only the script.
///
/// The base is the preceding sibling. MathML `msup` carries both, so the two
/// shapes stay separate. `mover` stays a superscript here. Cukta does not
/// turn it into an overline.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DocbookScript {
    Sub,
    Sup,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScriptForm {
    Sub,
    Sup,
    /// One layer over the deepest of the base, the subscript, and the
    /// superscript. The two scripts on one base are not two layers.
    SubSup,
}

#[requires(node.is_element())]
#[ensures(ret.height != MathHeight::Line)]
fn render_docbook_script(node: Node<'_, '_>, script: DocbookScript) -> TexPiece {
    let inner = assemble(&horizontal_items(node));
    let mut tex = String::new();
    append_tex(
        &mut tex,
        match script {
            DocbookScript::Sub => "_{",
            DocbookScript::Sup => "^{",
        },
    );
    append_tex(&mut tex, &inner.tex);
    tex.push('}');
    TexPiece {
        tex,
        height: inner.height.add_layer(),
    }
}

#[requires(node.is_element())]
#[ensures(ret.height != MathHeight::Line)]
fn render_scripted(node: Node<'_, '_>, form: ScriptForm) -> TexPiece {
    let children = math_latex_child_elements(node);
    let base = child_piece(&children, 0);
    let first = child_piece(&children, 1);
    let second = child_piece(&children, 2);
    let mut tex = String::new();
    append_tex(&mut tex, &base.tex);
    let height = match form {
        ScriptForm::Sub => {
            append_script(&mut tex, "_{", &first.tex);
            base.height.join(first.height)
        }
        ScriptForm::Sup => {
            append_script(&mut tex, "^{", &first.tex);
            base.height.join(first.height)
        }
        ScriptForm::SubSup => {
            append_script(&mut tex, "_{", &first.tex);
            append_script(&mut tex, "^{", &second.tex);
            base.height.join(first.height).join(second.height)
        }
    };
    TexPiece {
        tex,
        height: height.add_layer(),
    }
}

#[requires(marker == "_{" || marker == "^{")]
#[ensures(tex.ends_with('}'))]
fn append_script(tex: &mut String, marker: &str, script: &str) {
    append_tex(tex, marker);
    append_tex(tex, script);
    tex.push('}');
}

#[requires(node.is_element())]
#[ensures(ret.height == MathHeight::Tall)]
#[ensures(ret.tex.starts_with("\\frac{") && ret.tex.ends_with('}'))]
fn render_frac(node: Node<'_, '_>) -> TexPiece {
    let children = math_latex_child_elements(node);
    let numerator = child_piece(&children, 0);
    let denominator = child_piece(&children, 1);
    let mut tex = String::new();
    append_tex(&mut tex, "\\frac{");
    append_tex(&mut tex, &numerator.tex);
    append_tex(&mut tex, "}{");
    append_tex(&mut tex, &denominator.tex);
    tex.push('}');
    TexPiece {
        tex,
        height: MathHeight::Tall,
    }
}

#[requires(node.is_element())]
#[ensures(ret.height == MathHeight::Tall)]
#[ensures(ret.tex.starts_with("\\sqrt{") && ret.tex.ends_with('}'))]
fn render_sqrt(node: Node<'_, '_>) -> TexPiece {
    // The radicand is the element's own children. A neighbouring `√` in text
    // is `\surd` and does not take those children as an argument.
    let body = assemble(&horizontal_items(node));
    let mut tex = String::new();
    append_tex(&mut tex, "\\sqrt{");
    append_tex(&mut tex, &body.tex);
    tex.push('}');
    TexPiece {
        tex,
        height: MathHeight::Tall,
    }
}

#[requires(node.is_element())]
#[ensures(ret.height == MathHeight::Tall)]
#[ensures(ret.tex.starts_with("\\sqrt[") && ret.tex.ends_with('}'))]
fn render_root(node: Node<'_, '_>) -> TexPiece {
    let children = math_latex_child_elements(node);
    let body = child_piece(&children, 0);
    let index = child_piece(&children, 1);
    let mut tex = String::new();
    append_tex(&mut tex, "\\sqrt[");
    append_tex(&mut tex, &index.tex);
    append_tex(&mut tex, "]{");
    append_tex(&mut tex, &body.tex);
    tex.push('}');
    TexPiece {
        tex,
        height: MathHeight::Tall,
    }
}

#[requires(node.is_element())]
#[ensures(ret.tex.starts_with("\\begin{matrix}") && ret.tex.ends_with("\\end{matrix}"))]
#[ensures(ret.height == MathHeight::Tall)]
fn render_table(node: Node<'_, '_>) -> TexPiece {
    let mut body = String::new();
    let mut started = false;
    for child in math_latex_child_elements(node) {
        let row = render_piece(child);
        if row.tex.is_empty() {
            continue;
        }
        if started {
            append_tex(&mut body, " \\\\ ");
        }
        append_tex(&mut body, &row.tex);
        started = true;
    }
    let mut tex = String::new();
    append_tex(&mut tex, "\\begin{matrix}");
    append_tex(&mut tex, &body);
    append_tex(&mut tex, "\\end{matrix}");
    // A matrix is tall even when every cell is a single digit.
    TexPiece {
        tex,
        height: MathHeight::Tall,
    }
}

#[requires(node.is_element())]
#[ensures(true)]
fn render_table_row(node: Node<'_, '_>) -> TexPiece {
    let cells = math_latex_child_elements(node);
    let mut tex = String::new();
    let mut height = MathHeight::Line;
    for (index, child) in cells.iter().enumerate() {
        if index > 0 {
            append_tex(&mut tex, " & ");
        }
        let cell = render_piece(*child);
        append_tex(&mut tex, &cell.tex);
        height = height.join(cell.height);
    }
    TexPiece { tex, height }
}

#[requires(node.is_element())]
#[ensures(true)]
fn render_mfenced(node: Node<'_, '_>) -> TexPiece {
    let open = delimiter_from_text(&fence_attribute(node, "open", "("));
    let close = delimiter_from_text(&fence_attribute(node, "close", ")"));
    let separators = mfenced_separators(node);
    let children = math_latex_child_elements(node);
    let mut items = Vec::new();
    for (index, child) in children.iter().enumerate() {
        if index > 0 && !separators.is_empty() {
            let separator = separators[(index - 1).min(separators.len() - 1)];
            items.push(new!(HorizontalItem::Piece(TexPiece {
                tex: math_latex_text(&separator.to_string()),
                height: MathHeight::Line,
            })));
        }
        push_element_item(&mut items, *child);
    }
    let inner = assemble(&items);
    wrap_delimiters(
        &open.plain,
        open.sized.as_deref(),
        true,
        &inner,
        &close.plain,
        close.sized.as_deref(),
        true,
    )
}

/// `separators` is a list of characters. Whitespace in the attribute is not
/// a separator. MathML repeats the last character when it runs out, and it
/// inserts nothing when the list is empty.
#[requires(node.is_element())]
#[ensures(ret.iter().all(|ch| !ch.is_whitespace()))]
fn mfenced_separators(node: Node<'_, '_>) -> Vec<char> {
    match node.attribute("separators") {
        Some(value) => value.chars().filter(|ch| !ch.is_whitespace()).collect(),
        None => vec![','],
    }
}

#[requires(!name.is_empty())]
#[ensures(true)]
fn fence_attribute(node: Node<'_, '_>, name: &str, default: &str) -> String {
    match node.attribute(name) {
        Some(value) => normalized_plain_text(value),
        None => default.to_owned(),
    }
}

#[requires(true)]
#[ensures(text.is_empty() == (ret.sized.as_deref() == Some(".")))]
#[ensures(!text.is_empty() || ret.plain.is_empty())]
fn delimiter_from_text(text: &str) -> Delimiter {
    let mut chars = text.chars();
    if let (Some(ch), None) = (chars.next(), chars.next())
        && let Some((tex, _)) = fence_tex(ch)
    {
        return Delimiter {
            plain: tex.to_owned(),
            sized: Some(tex.to_owned()),
        };
    }
    if text.is_empty() {
        // TeX has no empty delimiter. `.` is the null delimiter, and it is
        // emitted only together with `\left` or `\right` on the other side.
        return Delimiter {
            plain: String::new(),
            sized: Some(".".to_owned()),
        };
    }
    Delimiter {
        plain: math_latex_text(text),
        sized: None,
    }
}

#[requires(node.is_element())]
#[ensures(true)]
fn horizontal_items(node: Node<'_, '_>) -> Vec<HorizontalItem> {
    let mut items = Vec::new();
    for child in node.children() {
        if child.is_text() {
            let tex = math_latex_text(child.text().unwrap_or_default());
            if !tex.is_empty() {
                items.push(new!(HorizontalItem::Piece(TexPiece {
                    tex,
                    height: MathHeight::Line,
                })));
            }
        } else if child.is_element() && !child.has_tag_name("indexterm") {
            push_element_item(&mut items, child);
        }
    }
    items
}

#[requires(node.is_element())]
#[ensures(true)]
fn push_element_item(items: &mut Vec<HorizontalItem>, node: Node<'_, '_>) {
    if node.has_tag_name("mo")
        && let Some(fence) = mo_fence(node)
    {
        items.push(fence);
        return;
    }
    items.push(new!(HorizontalItem::Piece(render_piece(node))));
}

/// A single fence character in an `mo`, unless the author turned the fence
/// off or marked the operator as a separator.
#[requires(node.is_element())]
#[ensures(ret.as_ref().is_none_or(|item| matches!(item.as_data(), data!(HorizontalItem::Fence { .. }))))]
fn mo_fence(node: Node<'_, '_>) -> Option<HorizontalItem> {
    if attr_is(node, "fence", "false") || attr_is(node, "separator", "true") {
        return None;
    }
    let text = normalized_plain_text(&raw_text(node));
    let mut chars = text.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let (tex, side) = fence_tex(ch)?;
    Some(new!(HorizontalItem::Fence {
        plain: tex.to_owned(),
        sized: Some(tex.to_owned()),
        side,
        // A fence stretches unless the author sets `stretchy="false"`.
        // Stretching one side alone would emit an unmatched `\left` or `\right`.
        stretchy: !attr_is(node, "stretchy", "false"),
    }))
}

#[requires(node.is_element() && !name.is_empty())]
#[ensures(true)]
fn attr_is(node: Node<'_, '_>, name: &str, expected: &str) -> bool {
    node.attribute(name)
        .is_some_and(|value| value.trim() == expected)
}

#[requires(true)]
#[ensures(true)]
fn fence_tex(ch: char) -> Option<(&'static str, FenceSide)> {
    match ch {
        '(' => Some(("(", FenceSide::Open)),
        '[' => Some(("[", FenceSide::Open)),
        '{' => Some(("\\{", FenceSide::Open)),
        ')' => Some((")", FenceSide::Close)),
        ']' => Some(("]", FenceSide::Close)),
        '}' => Some(("\\}", FenceSide::Close)),
        '|' => Some(("|", FenceSide::Bar)),
        _ => None,
    }
}

#[requires(true)]
#[ensures(ret.tex.chars().next().is_none_or(|ch| !ch.is_whitespace()))]
#[ensures(ret.tex.chars().next_back().is_none_or(|ch| !ch.is_whitespace()))]
#[expensive_ensures(ret.tex == normalized_plain_text(&ret.tex))]
fn assemble(items: &[HorizontalItem]) -> TexPiece {
    assemble_range(items, &match_pairs(items), 0, items.len())
}

/// Pair fences in one row from the inside outward.
///
/// A close takes the nearest open and leaves bars between them unmatched, so
/// a parenthesis never stretches against a bar. A bar takes only another bar.
/// An open that never meets a close stays an ordinary character. Mixed ends
/// such as `(a,b]` stay a pair, and each end keeps its own character.
#[requires(true)]
#[ensures(ret.iter().enumerate().all(|(open, close)| match close {
    Some(close) => *close > open,
    None => true,
}))]
fn match_pairs(items: &[HorizontalItem]) -> Vec<Option<usize>> {
    let mut close_of = vec![None; items.len()];
    let mut stack = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let Some(side) = fence_side(item) else {
            continue;
        };
        match side {
            FenceSide::Open => stack.push(index),
            FenceSide::Bar => {
                if stack
                    .last()
                    .is_some_and(|top| fence_side(&items[*top]) == Some(FenceSide::Bar))
                {
                    if let Some(open) = stack.pop() {
                        close_of[open] = Some(index);
                    }
                } else {
                    stack.push(index);
                }
            }
            FenceSide::Close => {
                while let Some(top) = stack.pop() {
                    match fence_side(&items[top]) {
                        Some(FenceSide::Open) => {
                            close_of[top] = Some(index);
                            break;
                        }
                        Some(FenceSide::Bar) => {}
                        Some(FenceSide::Close) | None => {
                            stack.push(top);
                            break;
                        }
                    }
                }
            }
        }
    }
    close_of
}

#[requires(true)]
#[ensures(true)]
fn fence_side(item: &HorizontalItem) -> Option<FenceSide> {
    match item.as_data() {
        data!(HorizontalItem::Fence { side, .. }) => Some(*side),
        data!(HorizontalItem::Piece(_)) => None,
    }
}

#[requires(start <= end && end <= items.len() && close_of.len() == items.len())]
#[ensures(ret.tex.chars().next().is_none_or(|ch| !ch.is_whitespace()))]
#[ensures(ret.tex.chars().next_back().is_none_or(|ch| !ch.is_whitespace()))]
#[expensive_ensures(ret.tex == normalized_plain_text(&ret.tex))]
fn assemble_range(
    items: &[HorizontalItem],
    close_of: &[Option<usize>],
    start: usize,
    end: usize,
) -> TexPiece {
    let mut tex = String::new();
    let mut height = MathHeight::Line;
    let mut index = start;
    while index < end {
        if let Some(close) = close_of[index].filter(|close| *close < end) {
            let inner = assemble_range(items, close_of, index + 1, close);
            let wrapped = wrap_item_pair(&items[index], &inner, &items[close]);
            append_tex(&mut tex, &wrapped.tex);
            height = height.join(wrapped.height);
            index = close + 1;
        } else {
            match items[index].as_data() {
                data!(HorizontalItem::Piece(piece)) => {
                    append_tex(&mut tex, &piece.tex);
                    height = height.join(piece.height);
                }
                data!(HorizontalItem::Fence { plain, .. }) => append_tex(&mut tex, plain),
            }
            index += 1;
        }
    }
    TexPiece {
        tex: normalized_plain_text(&tex),
        height,
    }
}

#[requires(true)]
#[ensures(ret.height == inner.height)]
fn wrap_item_pair(open: &HorizontalItem, inner: &TexPiece, close: &HorizontalItem) -> TexPiece {
    match (open.as_data(), close.as_data()) {
        (
            data!(HorizontalItem::Fence {
                plain: open_plain,
                sized: open_sized,
                stretchy: open_stretchy,
                ..
            }),
            data!(HorizontalItem::Fence {
                plain: close_plain,
                sized: close_sized,
                stretchy: close_stretchy,
                ..
            }),
        ) => wrap_delimiters(
            open_plain,
            open_sized.as_deref(),
            *open_stretchy,
            inner,
            close_plain,
            close_sized.as_deref(),
            *close_stretchy,
        ),
        // `match_pairs` records only fence pairs. This arm keeps the inner
        // text if that record is ever wrong, and it does not invent a fence.
        _ => inner.clone(),
    }
}

/// Stretch a pair only when both sides can take `\left` and `\right`.
///
/// One command without the other is unmatched. `stretchy="false"` and a
/// delimiter TeX cannot size both refuse the pair. The height stays the
/// height of the contents.
#[requires(true)]
#[ensures(ret.height == inner.height)]
fn wrap_delimiters(
    open_plain: &str,
    open_sized: Option<&str>,
    open_stretchy: bool,
    inner: &TexPiece,
    close_plain: &str,
    close_sized: Option<&str>,
    close_stretchy: bool,
) -> TexPiece {
    let mut tex = String::new();
    let sized = if inner.height == MathHeight::Tall && open_stretchy && close_stretchy {
        match (open_sized, close_sized) {
            (Some(open_token), Some(close_token)) if !(open_token == "." && close_token == ".") => {
                Some((open_token, close_token))
            }
            _ => None,
        }
    } else {
        None
    };
    if let Some((open_token, close_token)) = sized {
        append_tex(&mut tex, "\\left");
        append_tex(&mut tex, open_token);
        append_tex(&mut tex, &inner.tex);
        append_tex(&mut tex, "\\right");
        append_tex(&mut tex, close_token);
    } else {
        append_tex(&mut tex, open_plain);
        append_tex(&mut tex, &inner.tex);
        append_tex(&mut tex, close_plain);
    }
    TexPiece {
        tex,
        height: inner.height,
    }
}

#[requires(true)]
#[ensures(index < children.len() || ret.tex.is_empty())]
fn child_piece(children: &[Node<'_, '_>], index: usize) -> TexPiece {
    children
        .get(index)
        .map(|child| render_piece(*child))
        .unwrap_or(TexPiece {
            tex: String::new(),
            height: MathHeight::Line,
        })
}

#[requires(node.is_element())]
#[ensures(ret.iter().all(|child| child.is_element() && !child.has_tag_name("indexterm")))]
fn math_latex_child_elements<'a, 'input>(node: Node<'a, 'input>) -> Vec<Node<'a, 'input>> {
    node.children()
        .filter(|child| child.is_element() && !child.has_tag_name("indexterm"))
        .collect()
}

/// Map one text run to TeX.
///
/// A character stays a character when both KaTeX and MathJax give it the same
/// glyph and the same spacing class as the command. `\times` and `\div` stay
/// commands because MathJax gives `×` and `÷` ordinary spacing. `\%`, `\{`,
/// and `\}` stay commands because the raw character is a comment or a group.
/// A bare `√` is `\surd`. A root with a radicand is `msqrt` or `mroot`, not
/// this function. U+2062 is invisible times and contributes nothing.
#[requires(true)]
#[ensures(!ret.contains('\u{2062}') && !ret.contains('√') && !ret.contains('×') && !ret.contains('÷'))]
fn math_latex_text(text: &str) -> String {
    let normalized = normalized_plain_text(text);
    let mut output = String::new();
    for character in normalized.chars() {
        match character {
            '\u{2062}' => {}
            '×' => append_tex(&mut output, "\\times"),
            '÷' => append_tex(&mut output, "\\div"),
            '√' => append_tex(&mut output, "\\surd"),
            '%' => append_tex(&mut output, "\\%"),
            '{' => append_tex(&mut output, "\\{"),
            '}' => append_tex(&mut output, "\\}"),
            _ => append_char(&mut output, character),
        }
    }
    output
}

/// TeX treats `\timesx` as one control word. A following ASCII letter needs
/// `{}` so the letter stays a separate token. A digit or a sign already ends
/// the control word, and so does a control symbol such as `\%`.
#[requires(true)]
#[ensures(output.ends_with(next))]
fn append_tex(output: &mut String, next: &str) {
    if !next.is_empty() && ends_with_control_word(output) && starts_with_ascii_letter(next) {
        output.push_str("{}");
    }
    output.push_str(next);
}

#[requires(true)]
#[ensures(output.ends_with(character))]
fn append_char(output: &mut String, character: char) {
    let mut buf = [0u8; 4];
    append_tex(output, character.encode_utf8(&mut buf));
}

#[requires(true)]
#[ensures(!ret || matches!(tex.chars().next_back(), Some(ch) if ch.is_ascii_alphabetic()))]
fn ends_with_control_word(tex: &str) -> bool {
    let mut saw_letter = false;
    for character in tex.chars().rev() {
        if character.is_ascii_alphabetic() {
            saw_letter = true;
            continue;
        }
        return saw_letter && character == '\\';
    }
    false
}

#[requires(true)]
#[ensures(ret == tex.chars().next().is_some_and(|ch| ch.is_ascii_alphabetic()))]
fn starts_with_ascii_letter(tex: &str) -> bool {
    tex.chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};
    use roxmltree::Document;

    use super::render_math_latex_node;

    #[requires(true)]
    #[ensures(true)]
    fn latex_of(body: &str) -> String {
        let xml = format!("<math>{body}</math>");
        let document = Document::parse(&xml)
            .unwrap_or_else(|error| panic!("math fixture should parse: {error} in {xml}"));
        render_math_latex_node(document.root_element())
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn changed_characters_follow_the_shared_policy() {
        let cases = [
            ("∞", "∞"),
            ("≠", "≠"),
            ("≤", "≤"),
            ("≥", "≥"),
            ("×", "\\times"),
            ("÷", "\\div"),
            ("π", "π"),
            ("φ", "φ"),
            ("ℵ", "ℵ"),
            ("±", "±"),
            ("−", "−"),
            ("+", "+"),
            ("-", "-"),
            ("=", "="),
            ("≈", "≈"),
            ("%", "\\%"),
            ("{", "\\{"),
            ("}", "\\}"),
            ("&lt;", "<"),
            ("&gt;", ">"),
            ("3&#x2062;x", "3x"),
            ("+∞", "+∞"),
            ("2 + 2 ≠ 5", "2 + 2 ≠ 5"),
            ("tan(π/2) = ∞", "tan(π/2) = ∞"),
            ("2 - 2 ≠ 4 + 4", "2 - 2 ≠ 4 + 4"),
        ];
        for (body, expected) in cases {
            assert_eq!(latex_of(body), expected, "{body}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bare_radical_is_surd_and_structural_roots_keep_their_arguments() {
        assert_eq!(latex_of("√-1"), "\\surd-1");
        assert_eq!(latex_of("(1 + √5) / 2"), "(1 + \\surd5) / 2");
        assert_eq!(latex_of("<msqrt><mn>5</mn></msqrt>"), "\\sqrt{5}");
        assert_eq!(
            latex_of("<mroot><mn>9</mn><mn>3</mn></mroot>"),
            "\\sqrt[3]{9}"
        );
        // A bare radical does not take the next element as its radicand.
        assert_eq!(
            latex_of("<mtext>√</mtext><msqrt><mn>4</mn></msqrt>"),
            "\\surd\\sqrt{4}"
        );
        assert_eq!(latex_of("ℵ<subscript>0</subscript>"), "ℵ_{0}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn mfenced_honors_open_close_separators_and_height() {
        assert_eq!(latex_of("<mfenced><mi>x</mi><mi>y</mi></mfenced>"), "(x,y)");
        assert_eq!(
            latex_of(
                "<mfenced open=\"[\" close=\")\" separators=\";\"><mn>0</mn><mn>1</mn></mfenced>"
            ),
            "[0;1)"
        );
        assert_eq!(
            latex_of("<mfenced separators=\";\"><mi>a</mi><mi>b</mi><mi>c</mi></mfenced>"),
            "(a;b;c)"
        );
        assert_eq!(
            latex_of("<mfenced separators=\"\"><mi>a</mi><mo>+</mo><mi>b</mi></mfenced>"),
            "(a+b)"
        );
        assert_eq!(
            latex_of("<mfenced><mrow><mi>a</mi><mo>+</mo><mi>b</mi></mrow></mfenced>"),
            "(a+b)"
        );
        assert_eq!(
            latex_of("<mfenced><mfrac><mn>1</mn><mn>2</mn></mfrac></mfenced>"),
            "\\left(\\frac{1}{2}\\right)"
        );
        assert_eq!(
            latex_of(
                "<mfenced open=\"[\" close=\"]\"><mfrac><mn>1</mn><mn>2</mn></mfrac></mfenced>"
            ),
            "\\left[\\frac{1}{2}\\right]"
        );
        assert_eq!(
            latex_of(
                "<mfenced open=\"\" close=\")\"><mfrac><mn>1</mn><mn>2</mn></mfrac></mfenced>"
            ),
            "\\left.\\frac{1}{2}\\right)"
        );
        // A nested row keeps the inner fence short and stretches the outer one.
        assert_eq!(
            latex_of(
                "<mfenced><mrow><mfenced separators=\"\"><mi>a</mi></mfenced></mrow></mfenced>"
            ),
            "((a))"
        );
        assert_eq!(
            latex_of(
                "<mfenced><mrow><mrow><mfenced separators=\"\"><mi>n</mi><mo>+</mo><mn>1</mn></mfenced><mo>+</mo><mfrac><mn>1</mn><mn>2</mn></mfrac></mrow></mrow></mfenced>"
            ),
            "\\left((n+1)+\\frac{1}{2}\\right)"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn paired_mo_fences_stretch_only_tall_matched_pairs() {
        assert_eq!(
            latex_of("<mrow><mo> ( </mo><mi>a</mi><mo>+</mo><mi>b</mi><mo> ) </mo></mrow>"),
            "(a+b)"
        );
        assert_eq!(
            latex_of("<mrow><mo>(</mo><mfrac><mn>1</mn><mn>2</mn></mfrac><mo>)</mo></mrow>"),
            "\\left(\\frac{1}{2}\\right)"
        );
        assert_eq!(
            latex_of("<mrow><mo>[</mo><mi>a</mi><mo>]</mo></mrow>"),
            "[a]"
        );
        assert_eq!(
            latex_of("<mrow><mo>[</mo><mfrac><mn>1</mn><mn>2</mn></mfrac><mo>]</mo></mrow>"),
            "\\left[\\frac{1}{2}\\right]"
        );
        assert_eq!(
            latex_of("<mrow><mo>{</mo><mi>a</mi><mo>}</mo></mrow>"),
            "\\{a\\}"
        );
        assert_eq!(
            latex_of("<mrow><mo>{</mo><mfrac><mn>1</mn><mn>2</mn></mfrac><mo>}</mo></mrow>"),
            "\\left\\{\\frac{1}{2}\\right\\}"
        );
        assert_eq!(
            latex_of("<mrow><mo>|</mo><mi>x</mi><mo>|</mo></mrow>"),
            "|x|"
        );
        assert_eq!(
            latex_of("<mrow><mo>|</mo><mfrac><mn>1</mn><mn>2</mn></mfrac><mo>|</mo></mrow>"),
            "\\left|\\frac{1}{2}\\right|"
        );
        // The inner row is short. The outer pair sees the fraction beside it.
        assert_eq!(
            latex_of(
                "<mrow><mo>(</mo><mrow><mo>(</mo><mi>a</mi><mo>)</mo></mrow><mo>)</mo></mrow>"
            ),
            "((a))"
        );
        assert_eq!(
            latex_of(
                "<mrow><mo>(</mo><mrow><mfrac><mn>1</mn><mn>2</mn></mfrac></mrow><mo>)</mo></mrow>"
            ),
            "\\left(\\frac{1}{2}\\right)"
        );
        assert_eq!(
            latex_of(
                "<mrow><mo>(</mo><mrow><mo>(</mo><mi>n</mi><mo>+</mo><mn>1</mn><mo>)</mo></mrow><mo>+</mo><mfrac><mn>1</mn><mn>2</mn></mfrac><mo>)</mo></mrow>"
            ),
            "\\left((n+1)+\\frac{1}{2}\\right)"
        );
        assert_eq!(
            latex_of("<mrow><mo>(</mo><mfrac><mn>1</mn><mn>2</mn></mfrac></mrow>"),
            "(\\frac{1}{2}"
        );
        assert_eq!(
            latex_of(
                "<mrow><mo stretchy=\"false\">(</mo><mfrac><mn>1</mn><mn>2</mn></mfrac><mo stretchy=\"false\">)</mo></mrow>"
            ),
            "(\\frac{1}{2})"
        );
        assert_eq!(
            latex_of(
                "<mrow><mo stretchy=\"false\">(</mo><mfrac><mn>1</mn><mn>2</mn></mfrac><mo>)</mo></mrow>"
            ),
            "(\\frac{1}{2})"
        );
        assert_eq!(
            latex_of("<mrow><mo>(</mo><mfrac><mn>1</mn><mn>2</mn></mfrac><mo>]</mo></mrow>"),
            "\\left(\\frac{1}{2}\\right]"
        );
        assert_eq!(
            latex_of(
                "<mrow><mo fence=\"false\">(</mo><mo>(</mo><mfrac><mn>1</mn><mn>2</mn></mfrac><mo>)</mo><mo fence=\"false\">)</mo></mrow>"
            ),
            "(\\left(\\frac{1}{2}\\right))"
        );
        assert_eq!(
            latex_of(
                "<mrow><mo>|</mo><mo>(</mo><mfrac><mn>1</mn><mn>2</mn></mfrac><mo>)</mo><mo>|</mo></mrow>"
            ),
            "\\left|\\left(\\frac{1}{2}\\right)\\right|"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn script_layers_subsup_pair_and_matrix_set_the_height() {
        assert_eq!(
            latex_of("<mrow><mo>(</mo><msup><mi>x</mi><mn>2</mn></msup><mo>)</mo></mrow>"),
            "(x^{2})"
        );
        assert_eq!(
            latex_of("<mrow><mo>(</mo><msub><mi>x</mi><mn>2</mn></msub><mo>)</mo></mrow>"),
            "(x_{2})"
        );
        assert_eq!(
            latex_of(
                "<mrow><mo>(</mo><msup><mi>x</mi><msup><mi>y</mi><mn>2</mn></msup></msup><mo>)</mo></mrow>"
            ),
            "\\left(x^{y^{2}}\\right)"
        );
        assert_eq!(
            latex_of(
                "<mrow><mo>(</mo><msubsup><mi>x</mi><mi>a</mi><mi>b</mi></msubsup><mo>)</mo></mrow>"
            ),
            "(x_{a}^{b})"
        );
        assert_eq!(
            latex_of(
                "<mrow><mo>(</mo><msubsup><mi>x</mi><msub><mi>a</mi><mn>1</mn></msub><mi>b</mi></msubsup><mo>)</mo></mrow>"
            ),
            "\\left(x_{a_{1}}^{b}\\right)"
        );
        assert_eq!(
            latex_of("<mrow><mo>(</mo><mover><mi>x</mi><mo>¯</mo></mover><mo>)</mo></mrow>"),
            "(x^{¯})"
        );
        assert_eq!(
            latex_of(
                "<mrow><msup><mi>x</mi><mn>2</mn></msup><msub><mi>y</mi><mn>3</mn></msub></mrow>"
            ),
            "x^{2}y_{3}"
        );
        assert_eq!(
            latex_of(
                "<mfenced><mtable><mtr><mtd><mn>1</mn></mtd><mtd><mn>2</mn></mtd></mtr><mtr><mtd><mn>3</mn></mtd><mtd><mn>4</mn></mtd></mtr></mtable></mfenced>"
            ),
            "\\left(\\begin{matrix}1 & 2 \\\\ 3 & 4\\end{matrix}\\right)"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn control_words_terminate_before_ascii_letters() {
        assert_eq!(latex_of("<mo>×</mo><mi>x</mi>"), "\\times{}x");
        assert_eq!(latex_of("×x"), "\\times{}x");
        assert_eq!(latex_of("× x"), "\\times x");
        assert_eq!(latex_of("×5"), "\\times5");
        assert_eq!(latex_of("<mo>÷</mo><mi>a</mi>"), "\\div{}a");
        assert_eq!(latex_of("√x"), "\\surd{}x");
        assert_eq!(latex_of("√5"), "\\surd5");
        assert_eq!(latex_of("%a"), "\\%a");
        assert_eq!(latex_of("<mrow><mo>×</mo></mrow><mi>y</mi>"), "\\times{}y");
        assert_eq!(
            latex_of(
                "<mrow><mn>3</mn><mo>&#x2062;</mo><mi>x</mi><mo>+</mo><mn>2</mn><mo>&#x2062;</mo><mi>y</mi></mrow>"
            ),
            "3x+2y"
        );
    }
}
