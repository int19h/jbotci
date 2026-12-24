#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_ensures, invariant, new, requires};
use roxmltree::Node;

use super::{escape_html, normalized_plain_text, raw_text};
use crate::xml_space::{is_plain_space, is_xml_space, plain_text_projection, trim_xml_space};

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
            let text = trim_xml_space(child.text().unwrap_or_default());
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

/// One rendered fragment and its height.
///
/// A line-height fragment may be empty. An `indexterm` and a missing child
/// are empty. A script or a tall fragment always has TeX. Those heights come
/// from a command, or from a child that already has text.
///
/// `atoms` is the number of TeX atoms in this fragment, capped at 2. A
/// following script attaches to the last atom. `scripted` means a script is
/// already attached at this level. An outer script then wraps the fragment,
/// so the new script covers the earlier one. A fraction, a radical, and a
/// stretched fence are one atom, and a script inside them stays inside.
#[invariant(self.height == MathHeight::Line || !self.tex.is_empty())]
#[invariant(self.atoms <= 2)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct TexPiece {
    tex: String,
    height: MathHeight,
    atoms: u8,
    scripted: bool,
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
/// as text. A piece may hold any rendered fragment. The plain token is also
/// the token after `\left` or `\right`. An `mo` fence is one of the seven
/// visible delimiters, so the two forms are the same string.
#[invariant(::Piece(_) => true)]
#[invariant(::Fence { plain, side, .. } => matches!(
    (plain.as_str(), side),
    ("(", FenceSide::Open)
        | ("[", FenceSide::Open)
        | ("\\{", FenceSide::Open)
        | (")", FenceSide::Close)
        | ("]", FenceSide::Close)
        | ("\\}", FenceSide::Close)
        | ("|", FenceSide::Bar)
))]
#[derive(Debug, Clone, PartialEq, Eq)]
enum HorizontalItem {
    Piece(TexPiece),
    Fence {
        /// TeX for the fence. `{` is already `\{`. The same token follows
        /// `\left` or `\right` when the pair stretches.
        plain: String,
        side: FenceSide,
        stretchy: bool,
    },
}

/// The opening or closing attribute of `mfenced`.
///
/// A single fence character keeps that TeX token for the plain form and for
/// `\left` or `\right`. An empty delimiter uses `.` as the null token after
/// those commands. Any other authored string is plain TeX and has no sizing
/// token. A sizing token that is not one of those eight values cannot render.
/// `atoms` counts the plain form, capped at 2.
#[invariant(self.atoms <= 2)]
#[invariant(
    matches!(
        (self.plain.as_str(), self.sized.as_deref()),
        ("(", Some("("))
            | ("[", Some("["))
            | ("\\{", Some("\\{"))
            | (")", Some(")"))
            | ("]", Some("]"))
            | ("\\}", Some("\\}"))
            | ("|", Some("|"))
            | ("", Some("."))
    ) || self.sized.is_none()
)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct Delimiter {
    plain: String,
    sized: Option<String>,
    atoms: u8,
}

#[requires(node.is_element())]
#[ensures(true)]
fn render_math_latex_node(node: Node<'_, '_>) -> String {
    // `TexPiece` only lends its fields. Move the string out of the owned piece.
    render_piece(node).into_data().tex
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
        "msup" => render_scripted(node, ScriptForm::Sup),
        "mover" => render_mover(node),
        "msubsup" | "munderover" => render_scripted(node, ScriptForm::SubSup),
        "mfenced" => render_mfenced(node),
        "mtable" => render_table(node),
        "mtr" | "mlabeledtr" => render_table_row(node),
        "mi" | "mn" | "mo" | "mtext" => {
            let data!(LatexRun { tex, atoms }) = math_latex_text(&raw_text(node)).into_data();
            new!(TexPiece {
                tex,
                height: MathHeight::Line,
                atoms,
                scripted: false,
            })
        }
        "mspace" => new!(TexPiece {
            tex: " ".to_owned(),
            height: MathHeight::Line,
            atoms: 0,
            scripted: false,
        }),
        "indexterm" => new!(TexPiece {
            tex: String::new(),
            height: MathHeight::Line,
            atoms: 0,
            scripted: false,
        }),
        _ => assemble(&horizontal_items(node)),
    }
}

/// DocBook `superscript` and `subscript` name only the script.
///
/// The base is the preceding sibling. MathML `msup` carries both, so the two
/// shapes stay separate. A `mover` with an overbar accent (`¯`, `‾` or `ˉ`)
/// is an overline. Other `mover` elements stay superscripts.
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
    // The base is the preceding sibling. This piece is only the script.
    new!(TexPiece {
        tex,
        height: inner.height.add_layer(),
        atoms: 0,
        scripted: true,
    })
}

/// A script attaches to the last atom of its base.
///
/// Wrap a base that already carries a script, or that has more than one
/// atom. The group is one atom, so the new script covers the whole base.
/// A single atom with no script stays bare, as in `x^{2}`.
#[requires(true)]
#[ensures(tex.len() >= old(tex.len()))]
#[ensures(!(base.scripted || base.atoms > 1) || tex.ends_with('}'))]
fn append_script_base(tex: &mut String, base: &TexPiece) {
    if base.scripted || base.atoms > 1 {
        append_tex(tex, "{");
        append_tex(tex, &base.tex);
        tex.push('}');
    } else {
        append_tex(tex, &base.tex);
    }
}

#[requires(node.is_element())]
#[ensures(ret.height != MathHeight::Line)]
fn render_mover(node: Node<'_, '_>) -> TexPiece {
    let children = math_latex_child_elements(node);
    if children.get(1).is_some_and(|accent| {
        matches!(
            normalized_plain_text(&raw_text(*accent)).as_str(),
            "¯" | "‾" | "ˉ"
        )
    }) {
        let base = child_piece(&children, 0);
        let mut tex = String::new();
        if base.tex.is_empty() {
            // KaTeX gives `\overline{}` no width. An empty base is a bare
            // overbar, the same as the flat character.
            append_tex(&mut tex, "\\bar{\\enspace}");
        } else {
            append_tex(&mut tex, "\\overline{");
            append_tex(&mut tex, &base.tex);
            tex.push('}');
        }
        new!(TexPiece {
            tex,
            height: base.height.add_layer(),
            atoms: 1,
            scripted: false,
        })
    } else {
        render_scripted(node, ScriptForm::Sup)
    }
}

#[requires(node.is_element())]
#[ensures(ret.height != MathHeight::Line)]
#[ensures(ret.scripted && ret.atoms <= 1)]
fn render_scripted(node: Node<'_, '_>, form: ScriptForm) -> TexPiece {
    let children = math_latex_child_elements(node);
    let base = child_piece(&children, 0);
    let first = child_piece(&children, 1);
    let second = child_piece(&children, 2);
    let mut tex = String::new();
    append_script_base(&mut tex, &base);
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
    // Grouping a compound base makes one atom. The script does not add one.
    let atoms = u8::from(base.scripted || base.atoms >= 1);
    new!(TexPiece {
        tex,
        height: height.add_layer(),
        atoms,
        scripted: true,
    })
}

/// `^` and `_` here are script markers. They are not authored characters.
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
    // A fraction is one atom. A script inside a slot stays in that slot.
    new!(TexPiece {
        tex,
        height: MathHeight::Tall,
        atoms: 1,
        scripted: false,
    })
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
    // A radical is one atom. A script inside the radicand stays inside it.
    new!(TexPiece {
        tex,
        height: MathHeight::Tall,
        atoms: 1,
        scripted: false,
    })
}

#[requires(node.is_element())]
#[ensures(ret.height == MathHeight::Tall)]
#[ensures(ret.tex.starts_with("\\sqrt[{") && ret.tex.ends_with('}'))]
fn render_root(node: Node<'_, '_>) -> TexPiece {
    let children = math_latex_child_elements(node);
    let body = child_piece(&children, 0);
    let index = child_piece(&children, 1);
    let mut tex = String::new();
    // The index is always a group. A `]` or `\right]` inside it then cannot
    // end the optional argument.
    append_tex(&mut tex, "\\sqrt[{");
    append_tex(&mut tex, &index.tex);
    append_tex(&mut tex, "}]{");
    append_tex(&mut tex, &body.tex);
    tex.push('}');
    new!(TexPiece {
        tex,
        height: MathHeight::Tall,
        atoms: 1,
        scripted: false,
    })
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
            // A row break is generated syntax. It is not authored text.
            append_tex(&mut body, " \\\\ ");
        }
        append_tex(&mut body, &row.tex);
        started = true;
    }
    let mut tex = String::new();
    append_tex(&mut tex, "\\begin{matrix}");
    append_tex(&mut tex, &body);
    append_tex(&mut tex, "\\end{matrix}");
    // A matrix is tall even when every cell is a single digit. It is never
    // one atom, so a script on the matrix wraps the whole environment.
    new!(TexPiece {
        tex,
        height: MathHeight::Tall,
        atoms: 2,
        scripted: false,
    })
}

#[requires(node.is_element())]
#[ensures(true)]
fn render_table_row(node: Node<'_, '_>) -> TexPiece {
    let cells = math_latex_child_elements(node);
    let mut tex = String::new();
    let mut height = MathHeight::Line;
    let mut atoms = 0u8;
    let mut scripted = false;
    for (index, child) in cells.iter().enumerate() {
        if index > 0 {
            // Matrix alignment is generated syntax. It is not an authored `&`.
            append_tex(&mut tex, " & ");
        }
        let cell = render_piece(*child);
        append_tex(&mut tex, &cell.tex);
        height = height.join(cell.height);
        atoms = cap_atoms(atoms, cell.atoms);
        scripted = scripted || cell.scripted;
    }
    new!(TexPiece {
        tex,
        height,
        atoms,
        scripted,
    })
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
            let data!(LatexRun { tex, atoms }) =
                math_latex_text(&separator.to_string()).into_data();
            items.push(new!(HorizontalItem::Piece(new!(TexPiece {
                tex,
                height: MathHeight::Line,
                atoms,
                scripted: false,
            }))));
        }
        push_element_item(&mut items, *child);
    }
    let inner = assemble(&items);
    wrap_delimiters(
        &open.plain,
        open.sized.as_deref(),
        true,
        open.atoms,
        &inner,
        &close.plain,
        close.sized.as_deref(),
        true,
        close.atoms,
    )
}

/// `separators` is a list of characters. XML whitespace in the attribute is
/// not a separator. MathML repeats the last character when it runs out, and it
/// inserts nothing when the list is empty.
#[requires(node.is_element())]
#[ensures(ret.first().is_none_or(|ch| !is_xml_space(*ch)))]
#[ensures(ret.last().is_none_or(|ch| !is_xml_space(*ch)))]
#[expensive_ensures(ret.iter().all(|ch| !is_xml_space(*ch)))]
fn mfenced_separators(node: Node<'_, '_>) -> Vec<char> {
    match node.attribute("separators") {
        Some(value) => value.chars().filter(|ch| !is_xml_space(*ch)).collect(),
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
        return new!(Delimiter {
            plain: tex.to_owned(),
            sized: Some(tex.to_owned()),
            atoms: 1,
        });
    }
    if text.is_empty() {
        // TeX has no empty delimiter. `.` is the null delimiter, and it is
        // emitted only together with `\left` or `\right` on the other side.
        return new!(Delimiter {
            plain: String::new(),
            sized: Some(".".to_owned()),
            atoms: 0,
        });
    }
    let data!(LatexRun { tex, atoms }) = math_latex_text(text).into_data();
    new!(Delimiter {
        plain: tex,
        sized: None,
        atoms,
    })
}

#[requires(node.is_element())]
#[ensures(true)]
fn horizontal_items(node: Node<'_, '_>) -> Vec<HorizontalItem> {
    let mut items = Vec::new();
    for child in node.children() {
        if child.is_text() {
            let data!(LatexRun { tex, atoms }) =
                math_latex_text(child.text().unwrap_or_default()).into_data();
            if !tex.is_empty() {
                items.push(new!(HorizontalItem::Piece(new!(TexPiece {
                    tex,
                    height: MathHeight::Line,
                    atoms,
                    scripted: false,
                }))));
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
        .is_some_and(|value| trim_xml_space(value) == expected)
}

#[requires(true)]
#[ensures(match ret {
    None => true,
    Some((tex, side)) => matches!(
        (tex, side),
        ("(", FenceSide::Open)
            | ("[", FenceSide::Open)
            | ("\\{", FenceSide::Open)
            | (")", FenceSide::Close)
            | ("]", FenceSide::Close)
            | ("\\}", FenceSide::Close)
            | ("|", FenceSide::Bar)
    ),
})]
fn fence_tex(ch: char) -> Option<(&'static str, FenceSide)> {
    let side = match ch {
        '(' | '[' | '{' => FenceSide::Open,
        ')' | ']' | '}' => FenceSide::Close,
        '|' => FenceSide::Bar,
        _ => return None,
    };
    // `{` and `}` use the same escape as every other authored character.
    let tex = if let Some(tex) = authored_char_tex(ch) {
        tex
    } else {
        match ch {
            '(' => "(",
            '[' => "[",
            ')' => ")",
            ']' => "]",
            '|' => "|",
            _ => return None,
        }
    };
    Some((tex, side))
}

#[requires(true)]
#[ensures(ret == left.saturating_add(right).min(2))]
fn cap_atoms(left: u8, right: u8) -> u8 {
    left.saturating_add(right).min(2)
}

#[requires(true)]
#[ensures(!ret.tex.starts_with(is_plain_space) && !ret.tex.ends_with(is_plain_space))]
#[expensive_ensures(ret.tex == plain_text_projection(&ret.tex))]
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
#[ensures(ret.len() == items.len())]
#[expensive_ensures(ret.iter().enumerate().all(|(open, close)| match close {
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
#[ensures(!ret.tex.starts_with(is_plain_space) && !ret.tex.ends_with(is_plain_space))]
#[expensive_ensures(ret.tex == plain_text_projection(&ret.tex))]
fn assemble_range(
    items: &[HorizontalItem],
    close_of: &[Option<usize>],
    start: usize,
    end: usize,
) -> TexPiece {
    let mut tex = String::new();
    let mut height = MathHeight::Line;
    let mut atoms = 0u8;
    let mut scripted = false;
    let mut index = start;
    while index < end {
        if let Some(close) = close_of[index].filter(|close| *close < end) {
            let inner = assemble_range(items, close_of, index + 1, close);
            let wrapped = wrap_item_pair(&items[index], &inner, &items[close]);
            append_tex(&mut tex, &wrapped.tex);
            height = height.join(wrapped.height);
            atoms = cap_atoms(atoms, wrapped.atoms);
            scripted = scripted || wrapped.scripted;
            index = close + 1;
        } else {
            match items[index].as_data() {
                data!(HorizontalItem::Piece(piece)) => {
                    append_tex(&mut tex, &piece.tex);
                    height = height.join(piece.height);
                    atoms = cap_atoms(atoms, piece.atoms);
                    scripted = scripted || piece.scripted;
                }
                data!(HorizontalItem::Fence { plain, .. }) => {
                    append_tex(&mut tex, plain);
                    if !plain.is_empty() {
                        atoms = cap_atoms(atoms, 1);
                    }
                }
            }
            index += 1;
        }
    }
    new!(TexPiece {
        tex: plain_text_projection(&tex),
        height,
        atoms,
        scripted,
    })
}

#[requires(true)]
#[ensures(ret.height == inner.height)]
fn wrap_item_pair(open: &HorizontalItem, inner: &TexPiece, close: &HorizontalItem) -> TexPiece {
    match (open.as_data(), close.as_data()) {
        (
            data!(HorizontalItem::Fence {
                plain: open_plain,
                stretchy: open_stretchy,
                ..
            }),
            data!(HorizontalItem::Fence {
                plain: close_plain,
                stretchy: close_stretchy,
                ..
            }),
        ) => wrap_delimiters(
            open_plain,
            Some(open_plain.as_str()),
            *open_stretchy,
            1,
            inner,
            close_plain,
            Some(close_plain.as_str()),
            *close_stretchy,
            1,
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
#[requires(
    matches!(
        (open_plain, open_sized),
        ("(", Some("("))
            | ("[", Some("["))
            | ("\\{", Some("\\{"))
            | (")", Some(")"))
            | ("]", Some("]"))
            | ("\\}", Some("\\}"))
            | ("|", Some("|"))
            | ("", Some("."))
    ) || open_sized.is_none()
)]
#[requires(
    matches!(
        (close_plain, close_sized),
        ("(", Some("("))
            | ("[", Some("["))
            | ("\\{", Some("\\{"))
            | (")", Some(")"))
            | ("]", Some("]"))
            | ("\\}", Some("\\}"))
            | ("|", Some("|"))
            | ("", Some("."))
    ) || close_sized.is_none()
)]
#[requires(open_atoms <= 2 && close_atoms <= 2)]
#[ensures(ret.height == inner.height)]
fn wrap_delimiters(
    open_plain: &str,
    open_sized: Option<&str>,
    open_stretchy: bool,
    open_atoms: u8,
    inner: &TexPiece,
    close_plain: &str,
    close_sized: Option<&str>,
    close_stretchy: bool,
    close_atoms: u8,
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
    // `\left` and `\right` make one atom. An ordinary pair keeps each side.
    let (atoms, scripted) = if sized.is_some() {
        (1, false)
    } else {
        (
            cap_atoms(cap_atoms(open_atoms, inner.atoms), close_atoms),
            inner.scripted,
        )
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
    new!(TexPiece {
        tex,
        height: inner.height,
        atoms,
        scripted,
    })
}

#[requires(true)]
#[ensures(index < children.len() || ret.tex.is_empty())]
fn child_piece(children: &[Node<'_, '_>], index: usize) -> TexPiece {
    children
        .get(index)
        .map(|child| render_piece(*child))
        .unwrap_or(new!(TexPiece {
            tex: String::new(),
            height: MathHeight::Line,
            atoms: 0,
            scripted: false,
        }))
}

#[requires(node.is_element())]
#[ensures(ret.first().is_none_or(|child| child.is_element() && !child.has_tag_name("indexterm")))]
#[ensures(ret.last().is_none_or(|child| child.is_element() && !child.has_tag_name("indexterm")))]
#[expensive_ensures(ret.iter().all(|child| child.is_element() && !child.has_tag_name("indexterm")))]
fn math_latex_child_elements<'a, 'input>(node: Node<'a, 'input>) -> Vec<Node<'a, 'input>> {
    node.children()
        .filter(|child| child.is_element() && !child.has_tag_name("indexterm"))
        .collect()
}

/// TeX for one authored character that must not be copied unchanged.
///
/// Token text, `mfenced` open, close, and separators, and a paired `mo`
/// fence all use this table. Generated syntax does not. Matrix `&` and
/// `\\`, and the script markers `^` and `_`, stay as written.
#[requires(true)]
#[ensures(ret.is_none_or(|tex| !tex.is_empty() && tex.starts_with('\\')))]
fn authored_char_tex(ch: char) -> Option<&'static str> {
    match ch {
        '×' => Some("\\times"),
        '÷' => Some("\\div"),
        // U+2236 RATIO. ASCII ':' is not in this table and stays a colon.
        '∶' => Some("\\mathbin{:}"),
        '√' => Some("\\surd"),
        // An overbar: U+00AF MACRON, U+203E OVERLINE (`&OverBar;`) and
        // U+02C9 MODIFIER LETTER MACRON. Strict KaTeX rejects all three. The
        // `\enspace` base gives the accent a width, so it does not clip or
        // overlap the next character.
        '¯' | '‾' | 'ˉ' => Some("\\bar{\\enspace}"),
        '%' => Some("\\%"),
        '{' => Some("\\{"),
        '}' => Some("\\}"),
        '$' => Some("\\$"),
        '&' => Some("\\&"),
        '#' => Some("\\#"),
        '_' => Some("\\_"),
        _ => None,
    }
}

/// One authored text run after the character table.
///
/// `atoms` counts TeX atoms, capped at 2. A space is not an atom. One
/// escape, such as `\&` or `\mathbin{:}`, is one atom.
#[invariant(self.atoms <= 2 && (self.atoms == 0 || !self.tex.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct LatexRun {
    tex: String,
    atoms: u8,
}

/// Map one text run to TeX.
///
/// A character stays a character when both KaTeX and MathJax give it the same
/// glyph and the same spacing class as the command. `\times` and `\div` stay
/// commands because MathJax gives `×` and `÷` ordinary spacing. The ratio
/// sign U+2236 stays `\mathbin{:}` because strict KaTeX rejects it and
/// MathJax 3 draws it as text. ASCII `:` stays a colon. The literal specials
/// `{ } $ % & # _` stay commands because the raw character is TeX syntax.
/// A bare `√` is `\surd`. A root with a radicand is `msqrt` or `mroot`, not
/// this function. A flat overbar (`¯`, `‾` or `ˉ`) is `\bar{\enspace}`
/// because strict KaTeX rejects the raw characters and MathJax's base packages
/// do not evaluate text accents. An empty base would give the bar no width.
/// U+2062 is invisible times and contributes nothing.
#[requires(true)]
#[ensures(ret.atoms <= 2)]
#[ensures(ret.tex.chars().next().is_none_or(|ch| {
    ch != '\u{2062}' && ch != '√' && ch != '¯' && ch != '‾' && ch != 'ˉ' && ch != '×' && ch != '÷' && ch != '∶'
}))]
#[ensures(ret.tex.chars().next_back().is_none_or(|ch| {
    ch != '\u{2062}' && ch != '√' && ch != '¯' && ch != '‾' && ch != 'ˉ' && ch != '×' && ch != '÷' && ch != '∶'
}))]
#[expensive_ensures(
    !ret.tex.contains('\u{2062}')
        && !ret.tex.contains('√')
        && !ret.tex.contains('¯')
        && !ret.tex.contains('‾')
        && !ret.tex.contains('ˉ')
        && !ret.tex.contains('×')
        && !ret.tex.contains('÷')
        && !ret.tex.contains('∶')
)]
fn math_latex_text(text: &str) -> LatexRun {
    // TeX source writes U+00A0 as an ordinary space.
    let normalized = plain_text_projection(text);
    let mut tex = String::new();
    let mut atoms = 0u8;
    for character in normalized.chars() {
        if character == '\u{2062}' {
            continue;
        }
        if character == ' ' {
            append_char(&mut tex, character);
            continue;
        }
        if let Some(command) = authored_char_tex(character) {
            append_tex(&mut tex, command);
            atoms = cap_atoms(atoms, 1);
            continue;
        }
        append_char(&mut tex, character);
        atoms = cap_atoms(atoms, 1);
    }
    new!(LatexRun { tex, atoms })
}

/// TeX treats `\timesx` as one control word. A following ASCII letter needs
/// `{}` so the letter stays a separate token. A digit or a sign already ends
/// the control word, and so does a control symbol such as `\%`.
#[requires(true)]
#[ensures(output.len() >= old(output.len()) + next.len())]
#[expensive_ensures(output.ends_with(next))]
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
    use bityzba::{ensures, requires, try_new};
    use roxmltree::Document;

    use super::{
        Delimiter, FenceSide, HorizontalItem, HorizontalItemData, MathHeight, TexPiece,
        render_math_latex_node,
    };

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
            ("∶", "\\mathbin{:}"),
            ("3:22:40", "3:22:40"),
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
            "\\sqrt[{3}]{9}"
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
            "(\\overline{x})"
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

    #[requires(true)]
    #[ensures(true)]
    fn latex_of_xml(xml: &str) -> String {
        let document = Document::parse(xml)
            .unwrap_or_else(|error| panic!("math fixture should parse: {error} in {xml}"));
        render_math_latex_node(document.root_element())
    }

    // One test for each row of the shared "Which characters to write" table.
    // A row that names a command maps that character. A row that names a
    // character passes that character through.

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn addition_and_positive_sign_stay_characters() {
        assert_eq!(latex_of("+"), "+");
        assert_eq!(latex_of("+1"), "+1");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn subtraction_and_negative_sign_stay_characters() {
        assert_eq!(latex_of("-"), "-");
        assert_eq!(latex_of("-1"), "-1");
        // U+2212 MINUS SIGN. The table keeps it because it matches `-`.
        assert_eq!(latex_of("−"), "−");
        assert_eq!(latex_of("−1"), "−1");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn multiplication_sign_stays_times() {
        assert_eq!(latex_of("×"), "\\times");
        assert_eq!(latex_of("2×3"), "2\\times3");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn division_sign_stays_div() {
        assert_eq!(latex_of("÷"), "\\div");
        assert_eq!(latex_of("2÷3"), "2\\div3");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ratio_sign_stays_mathbin_and_ascii_colon_stays() {
        assert_eq!(
            latex_of_xml("<math><mrow><mn>2</mn><mo>∶</mo><mn>3</mn></mrow></math>"),
            "2\\mathbin{:}3"
        );
        assert_eq!(latex_of("∶"), "\\mathbin{:}");
        assert_eq!(latex_of("2∶3"), "2\\mathbin{:}3");
        // Chapter 18 writes clock times with ASCII ':'.
        assert_eq!(latex_of_xml("<dbmath>3:22:40</dbmath>"), "3:22:40");
        assert_eq!(latex_of("2:3"), "2:3");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn approximation_stays_character() {
        assert_eq!(latex_of("≈"), "≈");
        assert_eq!(latex_of("π≈3"), "π≈3");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn at_most_and_at_least_stay_characters() {
        assert_eq!(latex_of("≤"), "≤");
        assert_eq!(latex_of("≥"), "≥");
        assert_eq!(latex_of("a≤b≥c"), "a≤b≥c");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn less_and_greater_stay_characters() {
        assert_eq!(latex_of("<mo>&lt;</mo>"), "<");
        assert_eq!(latex_of("<mo>&gt;</mo>"), ">");
        assert_eq!(latex_of("<mn>1</mn><mo>&lt;</mo><mn>2</mn>"), "1<2");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn infinity_stays_character() {
        assert_eq!(latex_of("∞"), "∞");
        assert_eq!(latex_of("+∞"), "+∞");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn circle_constant_stays_character() {
        assert_eq!(latex_of("π"), "π");
        assert_eq!(latex_of("2π"), "2π");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn golden_ratio_stays_character() {
        // The table writes φ (U+03C6). It says ϕ (U+03D5) matches `\phi`,
        // so that literal stays a character too. Neither becomes a command.
        assert_eq!(latex_of("φ"), "φ");
        assert_eq!(latex_of("ϕ"), "ϕ");
        assert_eq!(latex_of("(1 + φ) / 2"), "(1 + φ) / 2");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cardinal_symbol_stays_character() {
        assert_eq!(latex_of("ℵ"), "ℵ");
        assert_eq!(latex_of("ℵ<subscript>0</subscript>"), "ℵ_{0}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn euler_and_imaginary_unit_stay_authored_letters() {
        // The table writes `\mathrm{e}` and `\mathrm{i}` for those two roles.
        // A MathML letter does not record the role. Cukta leaves the letter.
        assert_eq!(latex_of("<mi>e</mi>"), "e");
        assert_eq!(latex_of("<mi>i</mi>"), "i");
        assert_eq!(latex_of("<msup><mi>e</mi><mi>i</mi></msup>"), "e^{i}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn percent_stays_comment_escape() {
        assert_eq!(latex_of("%"), "\\%");
        assert_eq!(latex_of("50%"), "50\\%");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn digits_point_question_and_comma_stay_characters() {
        assert_eq!(latex_of("0123456789"), "0123456789");
        assert_eq!(latex_of("3.14"), "3.14");
        assert_eq!(latex_of("?"), "?");
        assert_eq!(latex_of("1,000"), "1,000");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn variables_and_letter_runs_stay_authored() {
        assert_eq!(latex_of("<mi>a</mi>"), "a");
        assert_eq!(latex_of("<mi>Z</mi>"), "Z");
        // A run of letters stays as written. `tan` in the book is not a name
        // that cukta rewrites with `\mathrm`.
        assert_eq!(latex_of("tan"), "tan");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parentheses_and_brackets_stay_characters() {
        assert_eq!(latex_of("(a)"), "(a)");
        assert_eq!(latex_of("[b]"), "[b]");
        assert_eq!(
            latex_of("<mrow><mo>(</mo><mi>a</mi><mo>)</mo></mrow>"),
            "(a)"
        );
        assert_eq!(
            latex_of("<mrow><mo>[</mo><mi>b</mi><mo>]</mo></mrow>"),
            "[b]"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn power_and_index_use_braced_scripts() {
        assert_eq!(latex_of("<msup><mi>a</mi><mn>2</mn></msup>"), "a^{2}");
        assert_eq!(latex_of("<msub><mi>a</mi><mn>2</mn></msub>"), "a_{2}");
        assert_eq!(latex_of("x<superscript>2</superscript>"), "x^{2}");
        assert_eq!(latex_of("x<subscript>2</subscript>"), "x_{2}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fraction_root_and_bar_follow_cukta_structure() {
        assert_eq!(
            latex_of("<mfrac><mn>1</mn><mn>2</mn></mfrac>"),
            "\\frac{1}{2}"
        );
        assert_eq!(latex_of("<msqrt><mn>5</mn></msqrt>"), "\\sqrt{5}");
        assert_eq!(
            latex_of("<mroot><mn>9</mn><mn>3</mn></mroot>"),
            "\\sqrt[{3}]{9}"
        );
        // A bare radical has no radicand, so it is `\surd` and not `\sqrt`.
        assert_eq!(latex_of("√5"), "\\surd5");
        // U+00AF MACRON, U+203E OVERLINE and U+02C9 MODIFIER LETTER MACRON
        // are all an overbar. Over a base, `\overline` covers the whole base.
        // With no base, and in flat text, `\bar{\enspace}` gives the bar a
        // width and does not take the next character as its argument.
        for bar in ['¯', '‾', 'ˉ'] {
            assert_eq!(
                latex_of(&format!("<mover><mi>x</mi><mo>{bar}</mo></mover>")),
                "\\overline{x}"
            );
            assert_eq!(
                latex_of(&format!(
                    "<mover><mrow><mi>x</mi><mo>+</mo><mi>y</mi></mrow><mo>{bar}</mo></mover>"
                )),
                "\\overline{x+y}"
            );
            assert_eq!(
                latex_of(&format!("<mover><mrow></mrow><mo>{bar}</mo></mover>")),
                "\\bar{\\enspace}"
            );
            assert_eq!(latex_of(&bar.to_string()), "\\bar{\\enspace}");
            assert_eq!(latex_of(&format!("{bar}x")), "\\bar{\\enspace}x");
            assert_eq!(
                latex_of(&format!("<msup><mn>3</mn><mo>{bar}</mo></msup>")),
                "3^{\\bar{\\enspace}}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn root_index_is_always_a_group() {
        // A `]` inside the index must not end the optional argument.
        assert_eq!(
            latex_of(
                "<mroot><mi>x</mi><mfenced open=\"[\" close=\"]\"><mi>n</mi></mfenced></mroot>"
            ),
            "\\sqrt[{[n]}]{x}"
        );
        assert_eq!(
            latex_of("<mroot><mi>x</mi><mrow><mo>[</mo><mi>n</mi><mo>]</mo></mrow></mroot>"),
            "\\sqrt[{[n]}]{x}"
        );
        assert_eq!(
            latex_of(
                "<mroot><mi>x</mi><mfenced open=\"[\" close=\"]\"><mfrac><mn>1</mn><mn>2</mn></mfrac></mfenced></mroot>"
            ),
            "\\sqrt[{\\left[\\frac{1}{2}\\right]}]{x}"
        );
        assert_eq!(
            latex_of(
                "<mroot><mi>x</mi><mrow><mo>[</mo><mfrac><mn>1</mn><mn>2</mn></mfrac><mo>]</mo></mrow></mroot>"
            ),
            "\\sqrt[{\\left[\\frac{1}{2}\\right]}]{x}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn script_bases_group_when_scripted_or_compound() {
        // Two script layers are tall, so the fence stretches. The base is a group.
        assert_eq!(
            latex_of(
                "<mrow><mo>(</mo><msup><msup><mi>x</mi><mn>2</mn></msup><mn>3</mn></msup><mo>)</mo></mrow>"
            ),
            "\\left({x^{2}}^{3}\\right)"
        );
        assert_eq!(
            latex_of("<msub><msub><mi>x</mi><mi>i</mi></msub><mi>j</mi></msub>"),
            "{x_{i}}_{j}"
        );
        // The same base rule covers the other four script forms.
        assert_eq!(
            latex_of("<msubsup><msup><mi>x</mi><mn>2</mn></msup><mi>i</mi><mi>j</mi></msubsup>"),
            "{x^{2}}_{i}^{j}"
        );
        assert_eq!(
            latex_of("<mover><msup><mi>x</mi><mn>2</mn></msup><mi>j</mi></mover>"),
            "{x^{2}}^{j}"
        );
        assert_eq!(
            latex_of("<munder><msub><mi>x</mi><mi>i</mi></msub><mi>j</mi></munder>"),
            "{x_{i}}_{j}"
        );
        assert_eq!(
            latex_of(
                "<munderover><msup><mi>x</mi><mn>2</mn></msup><mi>i</mi><mi>j</mi></munderover>"
            ),
            "{x^{2}}_{i}^{j}"
        );
        // A row or another container does not hide a scripted or compound base.
        assert_eq!(
            latex_of("<msup><mrow><msup><mi>x</mi><mn>2</mn></msup></mrow><mn>3</mn></msup>"),
            "{x^{2}}^{3}"
        );
        assert_eq!(
            latex_of("<msup><mrow><mi>x</mi><mo>+</mo><mi>y</mi></mrow><mn>2</mn></msup>"),
            "{x+y}^{2}"
        );
        assert_eq!(
            latex_of("<msup><mtd><msub><mi>x</mi><mi>i</mi></msub></mtd><mi>j</mi></msup>"),
            "{x_{i}}^{j}"
        );
        assert_eq!(
            latex_of("<msup><mtable><mtr><mtd><mn>1</mn></mtd></mtr></mtable><mn>2</mn></msup>"),
            "{\\begin{matrix}1\\end{matrix}}^{2}"
        );
        assert_eq!(latex_of("<msup><mi>tan</mi><mn>2</mn></msup>"), "{tan}^{2}");
        assert_eq!(latex_of("<msup><mn>12</mn><mn>3</mn></msup>"), "{12}^{3}");
        // One atom stays bare. A fraction and a radical are each one atom.
        assert_eq!(
            latex_of("<msup><mrow><mi>x</mi></mrow><mn>2</mn></msup>"),
            "x^{2}"
        );
        assert_eq!(
            latex_of("<msup><mfrac><mn>1</mn><mn>2</mn></mfrac><mn>3</mn></msup>"),
            "\\frac{1}{2}^{3}"
        );
        assert_eq!(
            latex_of("<msup><msqrt><mi>x</mi></msqrt><mn>2</mn></msup>"),
            "\\sqrt{x}^{2}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn authored_specials_use_one_escape() {
        assert_eq!(latex_of("$"), "\\$");
        assert_eq!(latex_of("&amp;"), "\\&");
        assert_eq!(latex_of("#"), "\\#");
        assert_eq!(latex_of("_"), "\\_");
        assert_eq!(latex_of("{"), "\\{");
        assert_eq!(latex_of("}"), "\\}");
        assert_eq!(latex_of("%"), "\\%");
        assert_eq!(
            latex_of("<mfenced separators=\"&amp;\"><mi>a</mi><mi>b</mi></mfenced>"),
            "(a\\&b)"
        );
        assert_eq!(
            latex_of(
                "<mfenced separators=\"$_#\"><mi>a</mi><mi>b</mi><mi>c</mi><mi>d</mi></mfenced>"
            ),
            "(a\\$b\\_c\\#d)"
        );
        assert_eq!(
            latex_of("<mfenced open=\"$\" close=\"#\" separators=\"\"><mi>a</mi></mfenced>"),
            "\\$a\\#"
        );
        // A paired brace is the same escape as token text. Matrix `&` stays.
        assert_eq!(
            latex_of("<mrow><mo>{</mo><mi>a</mi><mo>}</mo></mrow>"),
            "\\{a\\}"
        );
        assert_eq!(
            latex_of("<mtable><mtr><mtd><mn>1</mn></mtd><mtd><mi>&amp;</mi></mtd></mtr></mtable>"),
            "\\begin{matrix}1 & \\&\\end{matrix}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn kept_words_stay_plain_text() {
        // Cukta flattens `mtext`. It does not wrap the word in `\text`, and
        // it does not invent `\,` or `\;` for an authored space.
        assert_eq!(latex_of("<mtext>te'a</mtext>"), "te'a");
        assert_eq!(latex_of("<mtext>a b</mtext>"), "a b");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn equality_inequality_and_plus_or_minus_stay_characters() {
        assert_eq!(latex_of("="), "=");
        assert_eq!(latex_of("≠"), "≠");
        assert_eq!(latex_of("±"), "±");
        assert_eq!(latex_of("2 + 2 ≠ 5"), "2 + 2 ≠ 5");
        assert_eq!(latex_of("±1"), "±1");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn delimiter_and_piece_invariants_reject_unrenderable_values() {
        let bad_token = try_new!(Delimiter {
            plain: "(".to_owned(),
            sized: Some("abc".to_owned()),
            atoms: 1,
        });
        assert!(bad_token.is_err());
        let mismatch = try_new!(Delimiter {
            plain: "(".to_owned(),
            sized: Some(".".to_owned()),
            atoms: 1,
        });
        assert!(mismatch.is_err());
        let empty_token = try_new!(Delimiter {
            plain: String::new(),
            sized: Some("".to_owned()),
            atoms: 0,
        });
        assert!(empty_token.is_err());
        let null_delimiter = try_new!(Delimiter {
            plain: String::new(),
            sized: Some(".".to_owned()),
            atoms: 0,
        });
        assert!(null_delimiter.is_ok());
        let plain_only = try_new!(Delimiter {
            plain: "3:22".to_owned(),
            sized: None,
            atoms: 2,
        });
        assert!(plain_only.is_ok());
        let fence = try_new!(Delimiter {
            plain: "\\{".to_owned(),
            sized: Some("\\{".to_owned()),
            atoms: 1,
        });
        assert!(fence.is_ok());
        let too_many_delimiter_atoms = try_new!(Delimiter {
            plain: "ab".to_owned(),
            sized: None,
            atoms: 3,
        });
        assert!(too_many_delimiter_atoms.is_err());

        let empty_tall = try_new!(TexPiece {
            tex: String::new(),
            height: MathHeight::Tall,
            atoms: 0,
            scripted: false,
        });
        assert!(empty_tall.is_err());
        let empty_script = try_new!(TexPiece {
            tex: String::new(),
            height: MathHeight::Script,
            atoms: 0,
            scripted: false,
        });
        assert!(empty_script.is_err());
        let empty_line = try_new!(TexPiece {
            tex: String::new(),
            height: MathHeight::Line,
            atoms: 0,
            scripted: false,
        });
        assert!(empty_line.is_ok());
        let tall = try_new!(TexPiece {
            tex: "\\frac{1}{2}".to_owned(),
            height: MathHeight::Tall,
            atoms: 1,
            scripted: false,
        });
        assert!(tall.is_ok());
        let too_many_atoms = try_new!(TexPiece {
            tex: "ab".to_owned(),
            height: MathHeight::Line,
            atoms: 3,
            scripted: false,
        });
        assert!(too_many_atoms.is_err());

        let bad_fence = try_new!(HorizontalItem::Fence {
            plain: "abc".to_owned(),
            side: FenceSide::Open,
            stretchy: true,
        });
        assert!(bad_fence.is_err());
        let good_fence = try_new!(HorizontalItem::Fence {
            plain: "(".to_owned(),
            side: FenceSide::Open,
            stretchy: true,
        });
        assert!(good_fence.is_ok());
    }
}
