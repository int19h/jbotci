use std::collections::HashMap;
use std::io::{self, Write};

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, requires};

use super::model::{MeksoExprData, MeksoRunData};
use super::{
    FractionKind, GroupKind, HorizontalOperator, MathPlacement, MeksoDocument, MeksoExpr,
    MeksoNumberSign, MeksoPrefix, PlainOccurrence,
};

#[invariant(::Expr(..) => true)]
#[invariant(::Base(..) => true)]
#[invariant(::RootIndex(..) => true)]
#[invariant(::Static(..) => true)]
#[invariant(::Numeral(..) => true)]
#[invariant(::Identifier(..) => true)]
#[invariant(::Literal(..) => true)]
#[derive(Clone, Copy)]
enum TexAction<'a> {
    Expr(&'a MeksoExpr),
    Base(&'a MeksoExpr),
    RootIndex(&'a MeksoExpr),
    Static(&'static str),
    Numeral(&'a str),
    Identifier(&'a str, bool),
    Literal(&'a str),
}

#[requires(true)]
#[ensures(true)]
pub fn write_tex_body(expression: &MeksoExpr, output: &mut impl Write) -> io::Result<()> {
    write_tex_body_with_ascii(expression, false, output)
}

#[requires(true)]
#[ensures(true)]
pub fn write_tex_body_with_ascii(
    expression: &MeksoExpr,
    ascii: bool,
    output: &mut impl Write,
) -> io::Result<()> {
    let heights = structural_heights(expression);
    let mut actions = vec![TexAction::Expr(expression)];
    while let Some(action) = actions.pop() {
        match action {
            TexAction::Expr(expression) => {
                push_tex_expression(expression, ascii, &heights, &mut actions)
            }
            TexAction::Base(base) => {
                let bare = bare_script_base(base);
                if !bare {
                    actions.push(TexAction::Static("}"));
                }
                actions.push(TexAction::Expr(base));
                if !bare {
                    actions.push(TexAction::Static("{"));
                }
            }
            TexAction::RootIndex(index) => {
                if !is_unsigned_decimal(index) {
                    actions.push(TexAction::Static("}"));
                }
                actions.push(TexAction::Expr(index));
                if !is_unsigned_decimal(index) {
                    actions.push(TexAction::Static("{"));
                }
            }
            TexAction::Static(text) => output.write_all(text.as_bytes())?,
            TexAction::Numeral(text) => write_tex_numeral(text, output)?,
            TexAction::Identifier(text, upright) => {
                write_tex_identifier(text, upright, ascii, output)?
            }
            TexAction::Literal(text) => write_tex_literal(text, output)?,
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn push_tex_expression<'a>(
    expression: &'a MeksoExpr,
    ascii: bool,
    heights: &HashMap<usize, u8>,
    actions: &mut Vec<TexAction<'a>>,
) {
    match expression.as_data() {
        data!(MeksoExpr::Numeral { text }) => actions.push(TexAction::Numeral(text)),
        data!(MeksoExpr::Identifier { text, upright }) => {
            actions.push(TexAction::Identifier(text, *upright))
        }
        data!(MeksoExpr::Literal { text }) => actions.push(TexAction::Literal(text)),
        data!(MeksoExpr::Operator { text }) => {
            actions.push(TexAction::Static(match text.as_str() {
                "+" => "+",
                "−" => "-",
                "×" => "\\times",
                "÷" => "\\div",
                "∞" => {
                    if ascii {
                        "\\infty"
                    } else {
                        "∞"
                    }
                }
                "^" => "\\text{te'a}",
                "∶" => "\\mathbin{:}",
                _ => return actions.push(TexAction::Literal(text)),
            }))
        }
        data!(MeksoExpr::Row { items }) => {
            for item in items.iter().rev() {
                actions.push(TexAction::Expr(item));
            }
        }
        data!(MeksoExpr::Space) => actions.push(TexAction::Static("\\;")),
        data!(MeksoExpr::Group { kind, body }) => {
            let (open, close) = group_tex(*kind, height_of(body, heights));
            actions.push(TexAction::Static(close));
            actions.push(TexAction::Expr(body));
            actions.push(TexAction::Static(open));
        }
        data!(MeksoExpr::Signed { sign, body }) => {
            actions.push(TexAction::Expr(body));
            actions.push(TexAction::Static(match sign {
                MeksoNumberSign::Positive => "+",
                MeksoNumberSign::Negative => "-",
            }));
        }
        data!(MeksoExpr::Prefix { operator, body }) => {
            actions.push(TexAction::Expr(body));
            actions.push(TexAction::Static(match (operator, ascii) {
                (MeksoPrefix::Approximate, false) => "≈",
                (MeksoPrefix::AtMost, false) => "≤",
                (MeksoPrefix::AtLeast, false) => "≥",
                (MeksoPrefix::LessThan, false) => "<",
                (MeksoPrefix::GreaterThan, false) => ">",
                (MeksoPrefix::Approximate, true) => "\\approx ",
                (MeksoPrefix::AtMost, true) => "\\le ",
                (MeksoPrefix::AtLeast, true) => "\\ge ",
                (MeksoPrefix::LessThan, true) => "\\lt ",
                (MeksoPrefix::GreaterThan, true) => "\\gt ",
            }));
        }
        data!(MeksoExpr::Horizontal {
            left,
            operator,
            right,
        }) => {
            actions.push(TexAction::Expr(right));
            actions.push(TexAction::Static(match operator {
                HorizontalOperator::Add => "+",
                HorizontalOperator::Subtract => "-",
                HorizontalOperator::Multiply => " \\times ",
                HorizontalOperator::Ratio => " \\mathbin{:} ",
            }));
            actions.push(TexAction::Expr(left));
        }
        data!(MeksoExpr::Fraction {
            numerator,
            denominator,
            ..
        }) => {
            actions.push(TexAction::Static("}"));
            actions.push(TexAction::Expr(denominator));
            actions.push(TexAction::Static("}{"));
            actions.push(TexAction::Expr(numerator));
            actions.push(TexAction::Static("\\frac{"));
        }
        data!(MeksoExpr::Power { base, exponent }) => {
            actions.push(TexAction::Static("}"));
            actions.push(TexAction::Expr(exponent));
            actions.push(TexAction::Static("^{"));
            actions.push(TexAction::Base(base));
        }
        data!(MeksoExpr::Root { radicand, index }) => {
            actions.push(TexAction::Static("}"));
            actions.push(TexAction::Expr(radicand));
            actions.push(TexAction::Static("{"));
            if let Some(index) = index {
                actions.push(TexAction::Static("]"));
                actions.push(TexAction::RootIndex(index));
                actions.push(TexAction::Static("\\sqrt["));
            } else {
                actions.push(TexAction::Static("\\sqrt"));
            }
        }
        data!(MeksoExpr::Index { base, index, .. }) => {
            actions.push(TexAction::Static("}"));
            actions.push(TexAction::Expr(index));
            actions.push(TexAction::Static("_{"));
            actions.push(TexAction::Base(base));
        }
        data!(MeksoExpr::Repeat { prefix, period }) => {
            actions.push(TexAction::Static("}"));
            actions.push(TexAction::Numeral(period));
            actions.push(TexAction::Static("\\overline{"));
            actions.push(TexAction::Expr(prefix));
        }
        data!(MeksoExpr::Overline { body }) => {
            actions.push(TexAction::Static("}"));
            actions.push(TexAction::Expr(body));
            actions.push(TexAction::Static("\\overline{"));
        }
        data!(MeksoExpr::Call {
            function,
            arguments,
        }) => {
            let (open, close) =
                group_tex(GroupKind::Parentheses, height_of_slice(arguments, heights));
            actions.push(TexAction::Static(close));
            for argument in arguments.iter().rev() {
                actions.push(TexAction::Expr(argument));
                actions.push(TexAction::Static(","));
            }
            actions.pop();
            actions.push(TexAction::Static(open));
            actions.push(TexAction::Expr(function));
        }
        data!(MeksoExpr::Vector { elements }) => {
            let (open, close) = group_tex(GroupKind::Brackets, height_of_slice(elements, heights));
            actions.push(TexAction::Static(close));
            for element in elements.iter().rev() {
                actions.push(TexAction::Expr(element));
                actions.push(TexAction::Static(","));
            }
            actions.pop();
            actions.push(TexAction::Static(open));
        }
        data!(MeksoExpr::Postfix {
            left,
            right,
            operator,
        }) => {
            actions.push(TexAction::Expr(operator));
            actions.push(TexAction::Static("\\;"));
            actions.push(TexAction::Expr(right));
            actions.push(TexAction::Static("\\;"));
            actions.push(TexAction::Expr(left));
        }
        data!(MeksoExpr::NamedGroup { introducer, body }) => {
            let (open, close) = group_tex(GroupKind::Parentheses, height_of(body, heights));
            actions.push(TexAction::Static(close));
            actions.push(TexAction::Expr(body));
            actions.push(TexAction::Static(open));
            actions.push(TexAction::Expr(introducer));
        }
    }
}

#[requires(height <= 2)]
#[ensures(true)]
fn group_tex(kind: GroupKind, height: u8) -> (&'static str, &'static str) {
    match (kind, height) {
        (GroupKind::Parentheses, 2) => ("\\left(", "\\right)"),
        (GroupKind::Brackets, 2) => ("\\left[", "\\right]"),
        (GroupKind::Parentheses, _) => ("(", ")"),
        (GroupKind::Brackets, _) => ("[", "]"),
    }
}

#[requires(true)]
#[ensures(true)]
fn bare_script_base(base: &MeksoExpr) -> bool {
    matches!(
        base.as_data(),
        data!(MeksoExpr::Identifier { text, .. }) if text.chars().count() == 1
    ) || matches!(base.as_data(), data!(MeksoExpr::Numeral { text }) if text.chars().count() == 1)
        || matches!(base.as_data(), data!(MeksoExpr::Group { .. }))
        || matches!(base.as_data(), data!(MeksoExpr::Operator { text }) if text.chars().count() == 1)
}

#[requires(true)]
#[ensures(ret.contains_key(&(std::ptr::from_ref(root) as usize)))]
fn structural_heights(root: &MeksoExpr) -> HashMap<usize, u8> {
    let mut heights = HashMap::new();
    let mut pending = vec![(root, false)];
    while let Some((expression, visited)) = pending.pop() {
        let key = std::ptr::from_ref(expression) as usize;
        if visited {
            let height = expression_height(expression, &heights);
            heights.insert(key, height);
        } else {
            pending.push((expression, true));
            for child in expression_children(expression) {
                pending.push((child, false));
            }
        }
    }
    heights
}

#[requires(true)]
#[ensures(true)]
fn expression_children(expression: &MeksoExpr) -> Vec<&MeksoExpr> {
    match expression.as_data() {
        data!(MeksoExpr::Numeral { .. })
        | data!(MeksoExpr::Identifier { .. })
        | data!(MeksoExpr::Literal { .. })
        | data!(MeksoExpr::Operator { .. })
        | data!(MeksoExpr::Space) => Vec::new(),
        data!(MeksoExpr::Row { items }) => items.iter().collect(),
        data!(MeksoExpr::Group { body, .. })
        | data!(MeksoExpr::Signed { body, .. })
        | data!(MeksoExpr::Prefix { body, .. }) => vec![body],
        data!(MeksoExpr::Horizontal { left, right, .. }) => vec![left, right],
        data!(MeksoExpr::Fraction {
            numerator,
            denominator,
            ..
        }) => vec![numerator, denominator],
        data!(MeksoExpr::Power { base, exponent }) => vec![base, exponent],
        data!(MeksoExpr::Root { radicand, index }) => index
            .iter()
            .map(Box::as_ref)
            .chain(std::iter::once(radicand.as_ref()))
            .collect(),
        data!(MeksoExpr::Index { base, index, .. }) => vec![base, index],
        data!(MeksoExpr::Repeat { prefix, .. }) | data!(MeksoExpr::Overline { body: prefix }) => {
            vec![prefix]
        }
        data!(MeksoExpr::Call {
            function,
            arguments
        }) => std::iter::once(function.as_ref())
            .chain(arguments.iter())
            .collect(),
        data!(MeksoExpr::Vector { elements }) => elements.iter().collect(),
        data!(MeksoExpr::Postfix {
            left,
            right,
            operator
        }) => vec![left, right, operator],
        data!(MeksoExpr::NamedGroup { introducer, body }) => vec![introducer, body],
    }
}

#[requires(true)]
#[ensures(ret <= 2)]
fn expression_height(expression: &MeksoExpr, heights: &HashMap<usize, u8>) -> u8 {
    match expression.as_data() {
        data!(MeksoExpr::Numeral { .. })
        | data!(MeksoExpr::Identifier { .. })
        | data!(MeksoExpr::Literal { .. })
        | data!(MeksoExpr::Operator { .. })
        | data!(MeksoExpr::Space) => 0,
        data!(MeksoExpr::Row { items }) => height_of_slice(items, heights),
        data!(MeksoExpr::Group { body, .. })
        | data!(MeksoExpr::Signed { body, .. })
        | data!(MeksoExpr::Prefix { body, .. }) => height_of(body, heights),
        data!(MeksoExpr::Horizontal { left, right, .. }) => {
            height_of(left, heights).max(height_of(right, heights))
        }
        data!(MeksoExpr::Fraction { .. }) | data!(MeksoExpr::Root { .. }) => 2,
        data!(MeksoExpr::Power { base, exponent }) => {
            1 + height_of(base, heights).max(height_of(exponent, heights))
        }
        data!(MeksoExpr::Index { base, index, .. }) => {
            1 + height_of(base, heights).max(height_of(index, heights))
        }
        data!(MeksoExpr::Repeat { prefix, .. }) | data!(MeksoExpr::Overline { body: prefix }) => {
            1 + height_of(prefix, heights)
        }
        data!(MeksoExpr::Call {
            function,
            arguments
        }) => height_of(function, heights).max(height_of_slice(arguments, heights)),
        data!(MeksoExpr::Vector { elements }) => height_of_slice(elements, heights),
        data!(MeksoExpr::Postfix {
            left,
            right,
            operator
        }) => height_of(left, heights)
            .max(height_of(right, heights))
            .max(height_of(operator, heights)),
        data!(MeksoExpr::NamedGroup { introducer, body }) => {
            height_of(introducer, heights).max(height_of(body, heights))
        }
    }
    .min(2)
}

#[requires(true)]
#[ensures(ret <= 2)]
fn height_of(expression: &MeksoExpr, heights: &HashMap<usize, u8>) -> u8 {
    heights[&(std::ptr::from_ref(expression) as usize)]
}

#[requires(true)]
#[ensures(ret <= 2)]
fn height_of_slice(expressions: &[MeksoExpr], heights: &HashMap<usize, u8>) -> u8 {
    expressions
        .iter()
        .map(|expression| height_of(expression, heights))
        .max()
        .unwrap_or(0)
}

#[requires(!text.is_empty())]
#[ensures(true)]
fn write_tex_numeral(text: &str, output: &mut impl Write) -> io::Result<()> {
    let mut hexadecimal = String::new();
    for character in text.chars() {
        if character.is_ascii_hexdigit() && character.is_ascii_alphabetic() {
            hexadecimal.push(character);
            continue;
        }
        write_tex_hexadecimal_run(&mut hexadecimal, output)?;
        match character {
            '\u{202f}' => output.write_all(b"\\,")?,
            _ => write!(output, "{character}")?,
        }
    }
    write_tex_hexadecimal_run(&mut hexadecimal, output)
}

#[requires(true)]
#[ensures(run.is_empty())]
fn write_tex_hexadecimal_run(run: &mut String, output: &mut impl Write) -> io::Result<()> {
    if !run.is_empty() {
        write!(output, "\\mathrm{{{run}}}")?;
        run.clear();
    }
    Ok(())
}

#[requires(!text.is_empty())]
#[ensures(true)]
fn write_tex_identifier(
    text: &str,
    upright: bool,
    ascii: bool,
    output: &mut impl Write,
) -> io::Result<()> {
    match text {
        "π" if ascii => output.write_all(b"\\pi"),
        "φ" if ascii => output.write_all(b"\\varphi"),
        "ℵ" if ascii => output.write_all(b"\\aleph"),
        "π" | "φ" | "ℵ" => output.write_all(text.as_bytes()),
        "e" | "i" if upright => write!(output, "\\mathrm{{{text}}}"),
        _ if text.chars().count() == 1 => output.write_all(text.as_bytes()),
        _ if text.contains('\'') => write_tex_literal(text, output),
        _ => write!(output, "\\mathrm{{{text}}}"),
    }
}

#[requires(!text.is_empty())]
#[ensures(true)]
fn write_tex_literal(text: &str, output: &mut impl Write) -> io::Result<()> {
    let mut text_open = false;
    for character in text.chars() {
        let escaped = match character {
            '{' => Some("\\{"),
            '}' => Some("\\}"),
            '$' => Some("\\$"),
            '%' => Some("\\%"),
            '&' => Some("\\&"),
            '#' => Some("\\#"),
            '_' => Some("\\_"),
            '\\' | '^' | '~' => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "literal character requires source-order rendering",
                ));
            }
            _ => None,
        };
        if let Some(escaped) = escaped {
            if text_open {
                output.write_all(b"}")?;
                text_open = false;
            }
            output.write_all(escaped.as_bytes())?;
            continue;
        }
        if !text_open {
            output.write_all(b"\\text{")?;
            text_open = true;
        }
        write!(output, "{character}")?;
    }
    if text_open {
        output.write_all(b"}")?;
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
pub fn write_markdown_math(
    expression: &MeksoExpr,
    placement: MathPlacement,
    output: &mut impl Write,
) -> io::Result<()> {
    write_markdown_math_with_ascii(expression, placement, false, output)
}

#[requires(true)]
#[ensures(true)]
fn write_markdown_math_with_ascii(
    expression: &MeksoExpr,
    placement: MathPlacement,
    ascii: bool,
    output: &mut impl Write,
) -> io::Result<()> {
    match placement {
        MathPlacement::Inline => {
            output.write_all(b"$")?;
            write_tex_body_with_ascii(expression, ascii, output)?;
            output.write_all(b"$")
        }
        MathPlacement::Display => {
            output.write_all(b"$$\n")?;
            write_tex_body_with_ascii(expression, ascii, output)?;
            output.write_all(b"\n$$\n\n")
        }
    }
}

#[invariant(::Expr(..) => true)]
#[invariant(::Static(..) => true)]
#[invariant(::Identifier(..) => true)]
#[invariant(::Text(..) => true)]
#[derive(Clone, Copy)]
enum MathAction<'a> {
    Expr(&'a MeksoExpr),
    Static(&'static str),
    Identifier(&'a str, bool),
    Text(&'a str),
}

#[requires(true)]
#[ensures(true)]
pub fn write_inline_mathml(expression: &MeksoExpr, output: &mut impl Write) -> io::Result<()> {
    output.write_all(b"<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">")?;
    let mut actions = vec![MathAction::Expr(expression)];
    while let Some(action) = actions.pop() {
        match action {
            MathAction::Expr(expression) => push_mathml_expression(expression, &mut actions),
            MathAction::Static(text) => output.write_all(text.as_bytes())?,
            MathAction::Identifier(text, upright) => {
                if upright {
                    output.write_all(b"<mi mathvariant=\"normal\">")?;
                } else {
                    output.write_all(b"<mi>")?;
                }
                write_xml_text(text, output)?;
                output.write_all(b"</mi>")?;
            }
            MathAction::Text(text) => write_xml_text(text, output)?,
        }
    }
    output.write_all(b"</math>")
}

#[requires(true)]
#[ensures(true)]
fn push_mathml_expression<'a>(expression: &'a MeksoExpr, actions: &mut Vec<MathAction<'a>>) {
    match expression.as_data() {
        data!(MeksoExpr::Numeral { text }) => {
            actions.push(MathAction::Static("</mn>"));
            actions.push(MathAction::Text(text));
            actions.push(MathAction::Static("<mn>"));
        }
        data!(MeksoExpr::Identifier { text, upright }) => {
            actions.push(MathAction::Identifier(text, *upright))
        }
        data!(MeksoExpr::Literal { text }) => {
            actions.push(MathAction::Static("</mtext>"));
            actions.push(MathAction::Text(text));
            actions.push(MathAction::Static("<mtext>"));
        }
        data!(MeksoExpr::Operator { text }) => {
            actions.push(MathAction::Static("</mo>"));
            actions.push(MathAction::Text(text));
            actions.push(MathAction::Static("<mo>"));
        }
        data!(MeksoExpr::Row { items }) => push_mathml_row(items, actions),
        data!(MeksoExpr::Space) => actions.push(MathAction::Static("<mspace width=\"0.25em\"/>")),
        data!(MeksoExpr::Group { kind, body }) => {
            let (open, close) = match kind {
                GroupKind::Parentheses => ("(", ")"),
                GroupKind::Brackets => ("[", "]"),
            };
            actions.push(MathAction::Static("</mrow>"));
            actions.push(MathAction::Static("</mo>"));
            actions.push(MathAction::Text(close));
            actions.push(MathAction::Static("<mo>"));
            actions.push(MathAction::Expr(body));
            actions.push(MathAction::Static("</mo>"));
            actions.push(MathAction::Text(open));
            actions.push(MathAction::Static("<mrow><mo>"));
        }
        data!(MeksoExpr::Signed { sign, body }) => {
            actions.push(MathAction::Static("</mrow>"));
            actions.push(MathAction::Expr(body));
            actions.push(MathAction::Static("</mo>"));
            actions.push(MathAction::Text(match sign {
                MeksoNumberSign::Positive => "+",
                MeksoNumberSign::Negative => "−",
            }));
            actions.push(MathAction::Static("<mrow><mo>"));
        }
        data!(MeksoExpr::Prefix { operator, body }) => {
            actions.push(MathAction::Static("</mrow>"));
            actions.push(MathAction::Expr(body));
            actions.push(MathAction::Static("</mo>"));
            actions.push(MathAction::Text(match operator {
                MeksoPrefix::Approximate => "≈",
                MeksoPrefix::AtMost => "≤",
                MeksoPrefix::AtLeast => "≥",
                MeksoPrefix::LessThan => "<",
                MeksoPrefix::GreaterThan => ">",
            }));
            actions.push(MathAction::Static("<mrow><mo>"));
        }
        data!(MeksoExpr::Horizontal {
            left,
            operator,
            right,
        }) => {
            actions.push(MathAction::Static("</mrow>"));
            actions.push(MathAction::Expr(right));
            actions.push(MathAction::Static("</mo>"));
            actions.push(MathAction::Text(match operator {
                HorizontalOperator::Add => "+",
                HorizontalOperator::Subtract => "−",
                HorizontalOperator::Multiply => "×",
                HorizontalOperator::Ratio => "∶",
            }));
            actions.push(MathAction::Static("<mo>"));
            actions.push(MathAction::Expr(left));
            actions.push(MathAction::Static("<mrow>"));
        }
        data!(MeksoExpr::Fraction {
            numerator,
            denominator,
            ..
        }) => {
            actions.push(MathAction::Static("</mfrac>"));
            actions.push(MathAction::Expr(denominator));
            actions.push(MathAction::Expr(numerator));
            actions.push(MathAction::Static("<mfrac>"));
        }
        data!(MeksoExpr::Power { base, exponent }) => {
            actions.push(MathAction::Static("</msup>"));
            actions.push(MathAction::Expr(exponent));
            actions.push(MathAction::Expr(base));
            actions.push(MathAction::Static("<msup>"));
        }
        data!(MeksoExpr::Root { radicand, index }) => {
            if let Some(index) = index {
                actions.push(MathAction::Static("</mroot>"));
                actions.push(MathAction::Expr(index));
                actions.push(MathAction::Expr(radicand));
                actions.push(MathAction::Static("<mroot>"));
            } else {
                actions.push(MathAction::Static("</msqrt>"));
                actions.push(MathAction::Expr(radicand));
                actions.push(MathAction::Static("<msqrt>"));
            }
        }
        data!(MeksoExpr::Index { base, index, .. }) => {
            actions.push(MathAction::Static("</msub>"));
            actions.push(MathAction::Expr(index));
            actions.push(MathAction::Expr(base));
            actions.push(MathAction::Static("<msub>"));
        }
        data!(MeksoExpr::Repeat { prefix, period }) => {
            actions.push(MathAction::Static("</mrow>"));
            actions.push(MathAction::Static("</mover>"));
            actions.push(MathAction::Static("<mo stretchy=\"true\">¯</mo>"));
            actions.push(MathAction::Static("</mn>"));
            actions.push(MathAction::Text(period));
            actions.push(MathAction::Static("<mn>"));
            actions.push(MathAction::Static("<mover accent=\"true\">"));
            actions.push(MathAction::Expr(prefix));
            actions.push(MathAction::Static("<mrow>"));
        }
        data!(MeksoExpr::Overline { body }) => {
            actions.push(MathAction::Static("</mover>"));
            actions.push(MathAction::Static("<mo stretchy=\"true\">¯</mo>"));
            actions.push(MathAction::Expr(body));
            actions.push(MathAction::Static("<mover accent=\"true\">"));
        }
        data!(MeksoExpr::Call {
            function,
            arguments,
        }) => {
            actions.push(MathAction::Static("</mrow></mrow>"));
            actions.push(MathAction::Static("</mo>"));
            actions.push(MathAction::Text(")"));
            actions.push(MathAction::Static("<mo>"));
            for argument in arguments.iter().rev() {
                actions.push(MathAction::Expr(argument));
                actions.push(MathAction::Static("</mo>"));
                actions.push(MathAction::Text(","));
                actions.push(MathAction::Static("<mo>"));
            }
            actions.pop();
            actions.pop();
            actions.pop();
            actions.push(MathAction::Static("</mo>"));
            actions.push(MathAction::Text("("));
            actions.push(MathAction::Static("<mrow><mo>"));
            actions.push(MathAction::Expr(function));
            actions.push(MathAction::Static("<mrow>"));
        }
        data!(MeksoExpr::Vector { elements }) => {
            actions.push(MathAction::Static("</mrow>"));
            actions.push(MathAction::Static("</mo>"));
            actions.push(MathAction::Text("]"));
            actions.push(MathAction::Static("<mo>"));
            for element in elements.iter().rev() {
                actions.push(MathAction::Expr(element));
                actions.push(MathAction::Static("</mo>"));
                actions.push(MathAction::Text(","));
                actions.push(MathAction::Static("<mo>"));
            }
            actions.pop();
            actions.pop();
            actions.pop();
            actions.push(MathAction::Static("</mo>"));
            actions.push(MathAction::Text("["));
            actions.push(MathAction::Static("<mrow><mo>"));
        }
        data!(MeksoExpr::Postfix {
            left,
            right,
            operator,
        }) => {
            actions.push(MathAction::Static("</mrow>"));
            actions.push(MathAction::Expr(operator));
            actions.push(MathAction::Static("<mspace width=\"0.25em\"/>"));
            actions.push(MathAction::Expr(right));
            actions.push(MathAction::Static("<mspace width=\"0.25em\"/>"));
            actions.push(MathAction::Expr(left));
            actions.push(MathAction::Static("<mrow>"));
        }
        data!(MeksoExpr::NamedGroup { introducer, body }) => {
            actions.push(MathAction::Static("</mrow></mrow>"));
            actions.push(MathAction::Static("</mo>"));
            actions.push(MathAction::Text(")"));
            actions.push(MathAction::Static("<mo>"));
            actions.push(MathAction::Expr(body));
            actions.push(MathAction::Static("</mo>"));
            actions.push(MathAction::Text("("));
            actions.push(MathAction::Static("<mrow><mo>"));
            actions.push(MathAction::Expr(introducer));
            actions.push(MathAction::Static("<mrow>"));
        }
    }
}

#[requires(items.len() >= 2)]
#[ensures(true)]
fn push_mathml_row<'a>(items: &'a [MeksoExpr], actions: &mut Vec<MathAction<'a>>) {
    actions.push(MathAction::Static("</mrow>"));
    for item in items.iter().rev() {
        actions.push(MathAction::Expr(item));
    }
    actions.push(MathAction::Static("<mrow>"));
}

#[requires(true)]
#[ensures(true)]
fn write_xml_text(text: &str, output: &mut impl Write) -> io::Result<()> {
    for character in text.chars() {
        match character {
            '&' => output.write_all(b"&amp;")?,
            '<' => output.write_all(b"&lt;")?,
            '>' => output.write_all(b"&gt;")?,
            _ => write!(output, "{character}")?,
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
pub fn append_mekso_markdown(document: &MeksoDocument, output: &mut impl Write) -> io::Result<()> {
    append_mekso_markdown_with_ascii(document, false, output)
}

#[requires(true)]
#[ensures(true)]
pub fn append_mekso_markdown_with_ascii(
    document: &MeksoDocument,
    ascii: bool,
    output: &mut impl Write,
) -> io::Result<()> {
    let mut separated = false;
    let mut at_line_start = true;
    let mut previous_has_text = false;
    let mut previous_line_empty = true;
    for run in &document.runs {
        match run.as_data() {
            data!(MeksoRun::Plain { occurrences }) => {
                for occurrence in occurrences {
                    write_plain_occurrence_markdown(
                        occurrence,
                        output,
                        &mut separated,
                        &mut at_line_start,
                        &mut previous_has_text,
                        &mut previous_line_empty,
                    )?;
                }
            }
            data!(MeksoRun::Formula { expression, .. }) => {
                if separated {
                    output.write_all(b" ")?;
                }
                write_markdown_math_with_ascii(expression, MathPlacement::Inline, ascii, output)?;
                separated = true;
                at_line_start = false;
                previous_has_text = true;
                previous_line_empty = false;
            }
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn write_plain_occurrence_markdown(
    occurrence: &PlainOccurrence,
    output: &mut impl Write,
    separated: &mut bool,
    at_line_start: &mut bool,
    previous_has_text: &mut bool,
    previous_line_empty: &mut bool,
) -> io::Result<()> {
    for leaf in &occurrence.leaves {
        if leaf.text.is_empty() {
            continue;
        }
        if *separated && !*previous_line_empty && !leaf.text.starts_with(['\n', '\r']) {
            output.write_all(b" ")?;
        }
        write_markdown_prose(&leaf.text, output, at_line_start, previous_has_text)?;
        *separated = true;
        *previous_line_empty = leaf.text.ends_with(['\n', '\r']);
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn write_markdown_prose(
    text: &str,
    output: &mut impl Write,
    at_line_start: &mut bool,
    previous_has_text: &mut bool,
) -> io::Result<()> {
    for (index, (line, ending)) in commonmark_lines(text).into_iter().enumerate() {
        let starts_line = *at_line_start || index > 0;
        let under_text = *previous_has_text;
        if starts_line
            && !under_text
            && let Some(indent) = github_indented_code_byte(line)
        {
            output.write_all(if indent == b' ' {
                &b"&#32;"[..]
            } else {
                &b"&#9;"[..]
            })?;
            push_github_inline(output, &line[1..])?;
        } else {
            let mut rest = line;
            if starts_line {
                let bytes = line.as_bytes();
                let mut indent = 0;
                while indent < bytes.len() && indent < 3 && bytes[indent] == b' ' {
                    indent += 1;
                }
                if bytes.get(indent) != Some(&b' ') {
                    let tail = &line[indent..];
                    let skip = github_line_marker_bytes(tail).or_else(|| {
                        (under_text
                            && (github_setext_underline(tail) || github_one_column_delimiter(tail)))
                        .then_some(1)
                    });
                    if let Some(skip) = skip {
                        output.write_all(&bytes[..indent])?;
                        push_github_marker(output, &tail[..skip])?;
                        rest = &tail[skip..];
                    }
                }
            }
            push_github_inline(output, rest)?;
        }
        output.write_all(ending.as_bytes())?;
        *previous_has_text = (index == 0 && !*at_line_start) || commonmark_line_has_text(line);
    }
    *at_line_start = text.ends_with(['\n', '\r']);
    Ok(())
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn commonmark_lines(text: &str) -> Vec<(&str, &str)> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\n' {
            lines.push((&text[start..index], "\n"));
            index += 1;
            start = index;
        } else if bytes[index] == b'\r' {
            let width = if bytes.get(index + 1) == Some(&b'\n') {
                2
            } else {
                1
            };
            let ending = if width == 2 { "\r\n" } else { "\r" };
            lines.push((&text[start..index], ending));
            index += width;
            start = index;
        } else {
            index += 1;
        }
    }
    lines.push((&text[start..], ""));
    lines
}

#[requires(true)]
#[ensures(true)]
fn commonmark_line_has_text(line: &str) -> bool {
    line.bytes().any(|byte| byte != b' ' && byte != b'\t')
}

#[requires(true)]
#[ensures(true)]
fn push_github_inline(output: &mut impl Write, text: &str) -> io::Result<()> {
    let text = crate::styled::escape_terminal_controls(text);
    for character in text.chars() {
        if matches!(
            character,
            '\\' | '`'
                | '*'
                | '_'
                | '['
                | ']'
                | '('
                | ')'
                | '<'
                | '>'
                | '~'
                | '$'
                | '^'
                | '&'
                | '|'
        ) {
            output.write_all(b"\\")?;
        }
        write!(output, "{character}")?;
    }
    Ok(())
}

#[requires(!marker.is_empty())]
#[ensures(true)]
fn push_github_marker(output: &mut impl Write, marker: &str) -> io::Result<()> {
    if let Some(digits) = marker.strip_suffix('.') {
        output.write_all(digits.as_bytes())?;
        output.write_all(b"\\.")?;
    } else {
        output.write_all(b"\\")?;
        write!(
            output,
            "{}",
            marker.chars().next().expect("nonempty marker")
        )?;
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.is_none_or(|skip| skip > 0 && skip <= tail.len()))]
fn github_line_marker_bytes(tail: &str) -> Option<usize> {
    let bytes = tail.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let hashes = bytes.iter().take_while(|byte| **byte == b'#').count();
    if (1..=6).contains(&hashes)
        && bytes
            .get(hashes)
            .is_none_or(|byte| matches!(byte, b' ' | b'\t'))
    {
        return Some(1);
    }
    if matches!(bytes[0], b'-' | b'+')
        && bytes.get(1).is_none_or(|byte| matches!(byte, b' ' | b'\t'))
    {
        return Some(1);
    }
    let digits = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if (1..=9).contains(&digits)
        && bytes.get(digits) == Some(&b'.')
        && bytes
            .get(digits + 1)
            .is_none_or(|byte| matches!(byte, b' ' | b'\t'))
    {
        return Some(digits + 1);
    }
    github_thematic_break_bytes(tail)
}

#[requires(true)]
#[ensures(ret.is_none_or(|skip| skip == 1))]
fn github_thematic_break_bytes(tail: &str) -> Option<usize> {
    let bytes = tail.as_bytes();
    let &marker = bytes.first()?;
    if !matches!(marker, b'-' | b'*' | b'_') {
        return None;
    }
    let count = bytes.iter().filter(|byte| **byte == marker).count();
    let valid = bytes
        .iter()
        .all(|byte| *byte == marker || matches!(*byte, b' ' | b'\t'));
    (valid && count >= 3).then_some(1)
}

#[requires(true)]
#[ensures(true)]
fn github_setext_underline(tail: &str) -> bool {
    let bytes = tail.as_bytes();
    let Some(&marker) = bytes.first() else {
        return false;
    };
    if !matches!(marker, b'=' | b'-') {
        return false;
    }
    let count = bytes.iter().take_while(|byte| **byte == marker).count();
    count >= 1
        && bytes[count..]
            .iter()
            .all(|byte| matches!(*byte, b' ' | b'\t'))
}

#[requires(true)]
#[ensures(true)]
fn github_one_column_delimiter(tail: &str) -> bool {
    tail.as_bytes()
        .first()
        .is_some_and(|byte| matches!(byte, b':' | b'-'))
        && tail.contains('-')
        && tail
            .bytes()
            .all(|byte| matches!(byte, b':' | b'-' | b' ' | b'\t' | b'\x0b' | b'\x0c'))
}

#[requires(true)]
#[ensures(ret.is_none_or(|byte| matches!(byte, b' ' | b'\t')))]
fn github_indented_code_byte(line: &str) -> Option<u8> {
    let bytes = line.as_bytes();
    let mut column = 0usize;
    for (index, byte) in bytes.iter().enumerate() {
        column = match *byte {
            b' ' => column + 1,
            b'\t' => column + 4 - (column % 4),
            _ => return None,
        };
        if column >= 4 {
            if bytes[index + 1..]
                .iter()
                .all(|byte| matches!(*byte, b' ' | b'\t'))
            {
                return None;
            }
            return Some(bytes[0]);
        }
    }
    None
}

#[requires(true)]
#[ensures(true)]
pub fn append_mekso_markdown_prose(text: &str, output: &mut impl Write) -> io::Result<()> {
    write_markdown_prose(text, output, &mut true, &mut false)
}

#[requires(true)]
#[ensures(true)]
pub fn append_mekso_linear(document: &MeksoDocument, output: &mut impl Write) -> io::Result<()> {
    let mut separated = false;
    let mut previous_line_empty = true;
    for run in &document.runs {
        match run.as_data() {
            data!(MeksoRun::Plain { occurrences }) => {
                for occurrence in occurrences {
                    for leaf in &occurrence.leaves {
                        if leaf.text.is_empty() {
                            continue;
                        }
                        if separated && !previous_line_empty && !leaf.text.starts_with(['\n', '\r'])
                        {
                            output.write_all(b" ")?;
                        }
                        output.write_all(leaf.text.as_bytes())?;
                        separated = true;
                        previous_line_empty = leaf.text.ends_with(['\n', '\r']);
                    }
                }
            }
            data!(MeksoRun::Formula { expression, .. }) => {
                if separated {
                    output.write_all(b" ")?;
                }
                write_mekso_linear(expression, output)?;
                separated = true;
                previous_line_empty = false;
            }
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
pub fn write_mekso_linear(expression: &MeksoExpr, output: &mut impl Write) -> io::Result<()> {
    match expression.as_data() {
        data!(MeksoExpr::Numeral { text }) => {
            output.write_all(text.replace('\u{202f}', " ").as_bytes())
        }
        data!(MeksoExpr::Identifier { text, upright }) => {
            if !upright && text.chars().count() == 1 {
                let character = text.chars().next().expect("one identifier character");
                write!(
                    output,
                    "{}",
                    crate::unicode_math::mathematical_italic_character(character)
                )
            } else {
                output.write_all(text.as_bytes())
            }
        }
        data!(MeksoExpr::Literal { text }) => output.write_all(text.as_bytes()),
        data!(MeksoExpr::Operator { text }) => output.write_all(text.as_bytes()),
        data!(MeksoExpr::Row { items }) => {
            for item in items {
                write_mekso_linear(item, output)?;
            }
            Ok(())
        }
        data!(MeksoExpr::Space) => output.write_all(b" "),
        data!(MeksoExpr::Group { kind, body }) => {
            let (open, close) = match kind {
                GroupKind::Parentheses => ("(", ")"),
                GroupKind::Brackets => ("[", "]"),
            };
            output.write_all(open.as_bytes())?;
            write_mekso_linear(body, output)?;
            output.write_all(close.as_bytes())
        }
        data!(MeksoExpr::Signed { sign, body }) => {
            output.write_all(match sign {
                MeksoNumberSign::Positive => b"+",
                MeksoNumberSign::Negative => "−".as_bytes(),
            })?;
            write_mekso_linear(body, output)
        }
        data!(MeksoExpr::Prefix { operator, body }) => {
            output.write_all(
                match operator {
                    MeksoPrefix::Approximate => "≈",
                    MeksoPrefix::AtMost => "≤",
                    MeksoPrefix::AtLeast => "≥",
                    MeksoPrefix::LessThan => "<",
                    MeksoPrefix::GreaterThan => ">",
                }
                .as_bytes(),
            )?;
            write_mekso_linear(body, output)
        }
        data!(MeksoExpr::Horizontal {
            left,
            operator,
            right,
        }) => {
            write_mekso_linear(left, output)?;
            output.write_all(
                match operator {
                    HorizontalOperator::Add => " + ",
                    HorizontalOperator::Subtract => " − ",
                    HorizontalOperator::Multiply => " × ",
                    HorizontalOperator::Ratio => " ∶ ",
                }
                .as_bytes(),
            )?;
            if matches!(operator, HorizontalOperator::Multiply)
                && matches!(
                    right.as_data(),
                    data!(MeksoExpr::Fraction {
                        kind: FractionKind::Literal,
                        ..
                    })
                )
            {
                output.write_all(b"(")?;
                write_mekso_linear(right, output)?;
                output.write_all(b")")
            } else {
                write_mekso_linear(right, output)
            }
        }
        data!(MeksoExpr::Fraction {
            kind,
            numerator,
            denominator,
        }) => {
            write_linear_fraction_slot(numerator, false, output)?;
            output.write_all(
                match kind {
                    FractionKind::Literal => "/",
                    FractionKind::Division => " ÷ ",
                }
                .as_bytes(),
            )?;
            write_linear_fraction_slot(denominator, true, output)
        }
        data!(MeksoExpr::Power { base, exponent }) => {
            write_mekso_linear(base, output)?;
            write_linear_script(exponent, true, output)
        }
        data!(MeksoExpr::Root { radicand, index }) => {
            if let Some(index) = index {
                output.write_all(b"root(")?;
                write_mekso_linear(radicand, output)?;
                output.write_all(b", ")?;
                write_mekso_linear(index, output)?;
                output.write_all(b")")
            } else {
                output.write_all("√(".as_bytes())?;
                write_mekso_linear(radicand, output)?;
                output.write_all(b")")
            }
        }
        data!(MeksoExpr::Index { base, index, .. }) => {
            write_mekso_linear(base, output)?;
            write_linear_script(index, false, output)
        }
        data!(MeksoExpr::Repeat { prefix, period }) => {
            write_mekso_linear(prefix, output)?;
            write!(output, "repeat({period})")
        }
        data!(MeksoExpr::Overline { body }) => {
            output.write_all(b"repeat(")?;
            write_mekso_linear(body, output)?;
            output.write_all(b")")
        }
        data!(MeksoExpr::Call {
            function,
            arguments,
        }) => {
            write_mekso_linear(function, output)?;
            write_linear_list(arguments, '(', ')', output)
        }
        data!(MeksoExpr::Vector { elements }) => write_linear_list(elements, '[', ']', output),
        data!(MeksoExpr::Postfix {
            left,
            right,
            operator,
        }) => {
            write_mekso_linear(left, output)?;
            output.write_all(b" ")?;
            write_mekso_linear(right, output)?;
            output.write_all(b" ")?;
            write_mekso_linear(operator, output)
        }
        data!(MeksoExpr::NamedGroup { introducer, body }) => {
            write_mekso_linear(introducer, output)?;
            output.write_all(b"(")?;
            write_mekso_linear(body, output)?;
            output.write_all(b")")
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn write_linear_fraction_slot(
    expression: &MeksoExpr,
    right: bool,
    output: &mut impl Write,
) -> io::Result<()> {
    let fence = matches!(expression.as_data(), data!(MeksoExpr::Horizontal { .. }))
        || (right && matches!(expression.as_data(), data!(MeksoExpr::Fraction { .. })));
    if fence {
        output.write_all(b"(")?;
    }
    write_mekso_linear(expression, output)?;
    if fence {
        output.write_all(b")")?;
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn write_linear_list(
    items: &[MeksoExpr],
    open: char,
    close: char,
    output: &mut impl Write,
) -> io::Result<()> {
    write!(output, "{open}")?;
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            output.write_all(b", ")?;
        }
        write_mekso_linear(item, output)?;
    }
    write!(output, "{close}")
}

#[requires(true)]
#[ensures(true)]
fn write_linear_script(
    script: &MeksoExpr,
    superscript: bool,
    output: &mut impl Write,
) -> io::Result<()> {
    if let data!(MeksoExpr::Numeral { text }) = script.as_data()
        && text.chars().all(|character| character.is_ascii_digit())
    {
        for character in text.chars() {
            let mapped = match (superscript, character) {
                (true, '0') => '⁰',
                (true, '1') => '¹',
                (true, '2') => '²',
                (true, '3') => '³',
                (true, '4') => '⁴',
                (true, '5') => '⁵',
                (true, '6') => '⁶',
                (true, '7') => '⁷',
                (true, '8') => '⁸',
                (true, '9') => '⁹',
                (false, '0') => '₀',
                (false, '1') => '₁',
                (false, '2') => '₂',
                (false, '3') => '₃',
                (false, '4') => '₄',
                (false, '5') => '₅',
                (false, '6') => '₆',
                (false, '7') => '₇',
                (false, '8') => '₈',
                (false, '9') => '₉',
                _ => unreachable!("the numeral contains only decimal digits"),
            };
            write!(output, "{mapped}")?;
        }
        return Ok(());
    }
    output.write_all(if superscript { b"^(" } else { b"_(" })?;
    write_mekso_linear(script, output)?;
    output.write_all(b")")
}

#[requires(true)]
#[ensures(true)]
fn is_unsigned_decimal(expression: &MeksoExpr) -> bool {
    matches!(expression.as_data(), data!(MeksoExpr::Numeral { text }) if !text.is_empty() && text.chars().all(|character| character.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use bityzba::{ensures, new, requires};
    use roxmltree::Document;

    use super::*;
    use crate::mekso::IndexKind;

    #[requires(true)]
    #[ensures(true)]
    fn numeral(text: &str) -> MeksoExpr {
        new!(MeksoExpr::Numeral {
            text: text.to_owned()
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn identifier(text: &str) -> MeksoExpr {
        new!(MeksoExpr::Identifier {
            text: text.to_owned(),
            upright: false,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn group(body: MeksoExpr) -> MeksoExpr {
        new!(MeksoExpr::Group {
            kind: GroupKind::Parentheses,
            body: Box::new(body),
        })
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn tex(expression: &MeksoExpr) -> String {
        let mut output = Vec::new();
        write_tex_body(expression, &mut output).expect("TeX writer");
        String::from_utf8(output).expect("UTF-8")
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn mathml(expression: &MeksoExpr) -> String {
        let mut output = Vec::new();
        write_inline_mathml(expression, &mut output).expect("MathML writer");
        String::from_utf8(output).expect("UTF-8")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn writes_exact_display_math_delimiters() {
        let expression = new!(MeksoExpr::Fraction {
            kind: FractionKind::Literal,
            numerator: Box::new(numeral("2")),
            denominator: Box::new(numeral("7")),
        });
        let mut output = Vec::new();
        write_markdown_math(&expression, MathPlacement::Display, &mut output).expect("display");
        assert_eq!(output, b"$$\n\\frac{2}{7}\n$$\n\n");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn writes_exact_grouped_mathml_and_tex() {
        let sum = new!(MeksoExpr::Horizontal {
            left: Box::new(numeral("3")),
            operator: HorizontalOperator::Add,
            right: Box::new(numeral("4")),
        });
        let expression = new!(MeksoExpr::Horizontal {
            left: Box::new(new!(MeksoExpr::Group {
                kind: GroupKind::Parentheses,
                body: Box::new(sum),
            })),
            operator: HorizontalOperator::Multiply,
            right: Box::new(numeral("5")),
        });
        assert_eq!(tex(&expression), "(3+4) \\times 5");
        let xml = mathml(&expression);
        Document::parse(&xml).expect("valid MathML");
        assert_eq!(
            xml,
            concat!(
                "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">",
                "<mrow><mrow><mo>(</mo><mrow><mn>3</mn><mo>+</mo><mn>4</mn></mrow>",
                "<mo>)</mo></mrow><mo>×</mo><mn>5</mn></mrow></math>"
            )
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn escapes_literal_tex_once() {
        let expression = new!(MeksoExpr::Literal {
            text: "{}$%&#_".to_owned(),
        });
        assert_eq!(tex(&expression), "\\{\\}\\$\\%\\&\\#\\_");
        let expression = new!(MeksoExpr::Literal {
            text: "a_b".to_owned(),
        });
        assert_eq!(tex(&expression), "\\text{a}\\_\\text{b}");
        let expression = new!(MeksoExpr::Literal {
            text: "\\^~".to_owned(),
        });
        let mut output = Vec::new();
        assert!(write_tex_body(&expression, &mut output).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn serde_round_trip_validates_the_formula_model() {
        let expression = group(new!(MeksoExpr::Power {
            base: Box::new(identifier("x")),
            exponent: Box::new(numeral("2")),
        }));
        let json = serde_json::to_string(&expression).expect("serialize formula");
        let decoded: MeksoExpr = serde_json::from_str(&json).expect("deserialize formula");
        assert_eq!(decoded, expression);
        let invalid = r#"{"kind":"literal","text":""}"#;
        assert!(serde_json::from_str::<MeksoExpr>(invalid).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn writes_ascii_bounds_and_constants() {
        let expression = new!(MeksoExpr::Prefix {
            operator: MeksoPrefix::AtLeast,
            body: Box::new(numeral("2")),
        });
        let mut output = Vec::new();
        write_tex_body_with_ascii(&expression, true, &mut output).expect("ASCII TeX");
        assert_eq!(output, b"\\ge 2");
        for (text, expected) in [("π", "\\pi"), ("φ", "\\varphi"), ("ℵ", "\\aleph")] {
            let expression = identifier(text);
            let mut output = Vec::new();
            write_tex_body_with_ascii(&expression, true, &mut output).expect("ASCII TeX");
            assert_eq!(output, expected.as_bytes());
        }
        let expression = new!(MeksoExpr::Operator {
            text: "∞".to_owned(),
        });
        let mut output = Vec::new();
        write_tex_body_with_ascii(&expression, true, &mut output).expect("ASCII TeX");
        assert_eq!(output, b"\\infty");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sizes_fences_from_structural_height() {
        let power = |base, exponent| {
            new!(MeksoExpr::Power {
                base: Box::new(base),
                exponent: Box::new(exponent),
            })
        };
        let index = |base, subscript| {
            new!(MeksoExpr::Index {
                kind: IndexKind::Subscript,
                base: Box::new(base),
                index: Box::new(subscript),
            })
        };
        let fraction = || {
            new!(MeksoExpr::Fraction {
                kind: FractionKind::Literal,
                numerator: Box::new(numeral("1")),
                denominator: Box::new(numeral("2")),
            })
        };
        let call = |arguments| {
            new!(MeksoExpr::Call {
                function: Box::new(identifier("f")),
                arguments,
            })
        };
        assert_eq!(tex(&call(vec![identifier("a"), identifier("b")])), "f(a,b)");
        assert_eq!(
            tex(&new!(MeksoExpr::Vector {
                elements: vec![numeral("1"), numeral("2")],
            })),
            "[1,2]"
        );
        assert_eq!(tex(&group(power(identifier("x"), numeral("2")))), "(x^{2})");
        assert_eq!(tex(&group(index(identifier("x"), numeral("2")))), "(x_{2})");
        assert_eq!(
            tex(&group(new!(MeksoExpr::Horizontal {
                left: Box::new(power(identifier("x"), numeral("2"))),
                operator: HorizontalOperator::Add,
                right: Box::new(index(identifier("y"), numeral("3"))),
            }))),
            "(x^{2}+y_{3})"
        );
        assert_eq!(tex(&group(fraction())), "\\left(\\frac{1}{2}\\right)");
        assert_eq!(
            tex(&group(new!(MeksoExpr::Overline {
                body: Box::new(numeral("123"))
            }))),
            "(\\overline{123})"
        );
        assert_eq!(
            tex(&group(new!(MeksoExpr::Root {
                radicand: Box::new(identifier("x")),
                index: None,
            }))),
            "\\left(\\sqrt{x}\\right)"
        );
        assert_eq!(
            tex(&group(new!(MeksoExpr::Root {
                radicand: Box::new(identifier("x")),
                index: Some(Box::new(numeral("3"))),
            }))),
            "\\left(\\sqrt[3]{x}\\right)"
        );
        assert_eq!(
            tex(&group(group(fraction()))),
            "\\left(\\left(\\frac{1}{2}\\right)\\right)"
        );
        assert_eq!(
            tex(&group(power(
                identifier("x"),
                power(identifier("y"), numeral("2"))
            ))),
            "\\left(x^{y^{2}}\\right)"
        );
        assert_eq!(
            tex(&group(index(
                identifier("x"),
                index(identifier("b"), numeral("4"))
            ))),
            "\\left(x_{b_{4}}\\right)"
        );
        assert_eq!(
            tex(&group(power(
                identifier("x"),
                new!(MeksoExpr::Overline {
                    body: Box::new(numeral("12"))
                }),
            ))),
            "\\left(x^{\\overline{12}}\\right)"
        );
        assert_eq!(
            tex(&call(vec![group(identifier("x")), fraction()])),
            "f\\left((x),\\frac{1}{2}\\right)"
        );
        let vector = new!(MeksoExpr::Vector {
            elements: vec![
                new!(MeksoExpr::Root {
                    radicand: Box::new(identifier("x")),
                    index: None,
                }),
                identifier("y"),
            ],
        });
        assert_eq!(tex(&vector), "\\left[\\sqrt{x},y\\right]");
    }
}
