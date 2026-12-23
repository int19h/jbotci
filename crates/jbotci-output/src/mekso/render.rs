use std::io::{self, Write};

#[allow(unused_imports)]
use bityzba::{contract_trait, data, ensures, invariant, requires};

use super::model::{MeksoExprData, MeksoRunData};
use super::presentation::{PresentationWriter, Slot, present};
use super::{
    FractionKind, GroupKind, HorizontalOperator, MathPlacement, MeksoDocument, MeksoExpr,
    MeksoNumberSign, MeksoPrefix, PlainSpacing,
};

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
    let mut writer = TexWriter {
        output,
        ascii,
        fences: Vec::new(),
    };
    present(expression, &mut writer)?;
    writer.finish();
    Ok(())
}

/// The TeX writer. `fences` holds the open and close fences of the groups,
/// calls, vectors and named groups that are open, innermost last.
#[invariant(true)]
struct TexWriter<'o, W: Write> {
    output: &'o mut W,
    ascii: bool,
    fences: Vec<(&'static str, &'static str)>,
}

impl<W: Write> TexWriter<'_, W> {
    /// The end of a complete event stream: every group closed its fence.
    #[requires(self.fences.is_empty(), "every TeX fence closes")]
    #[ensures(true)]
    fn finish(self) {}
}

#[contract_trait]
impl<W: Write> PresentationWriter for TexWriter<'_, W> {
    fn root_index_first(&self) -> bool {
        true
    }

    fn open(&mut self, node: &MeksoExpr, slot: Slot) -> io::Result<()> {
        let output = &mut *self.output;
        match slot {
            Slot::Operand(operator) => output.write_all(match operator {
                HorizontalOperator::Add => b"+".as_slice(),
                HorizontalOperator::Subtract => b"-",
                HorizontalOperator::Multiply => b" \\times ",
                HorizontalOperator::Ratio => b" \\mathbin{:} ",
            })?,
            Slot::Denominator(_) => output.write_all(b"}{")?,
            Slot::Exponent => output.write_all(b"^{")?,
            Slot::Index(_) => output.write_all(b"_{")?,
            Slot::ScriptBase if !bare_script_base(node) => output.write_all(b"{")?,
            Slot::RootIndex if !is_unsigned_decimal(node) => output.write_all(b"{")?,
            Slot::Radicand { indexed: true } => output.write_all(b"]{")?,
            Slot::Radicand { indexed: false } => output.write_all(b"{")?,
            Slot::Argument { first: true } | Slot::NamedBody => {
                let (open, _) = self.fences.last().expect("a call or named group is open");
                output.write_all(open.as_bytes())?
            }
            Slot::Argument { first: false } | Slot::Element { first: false } => {
                output.write_all(b",")?
            }
            Slot::PostfixRight | Slot::PostfixOperator => output.write_all(b"\\;")?,
            _ => {}
        }
        match node.as_data() {
            data!(MeksoExpr::Numeral { text, .. }) => write_tex_numeral(text, output),
            data!(MeksoExpr::Identifier { text, upright, .. }) => {
                write_tex_identifier(text, *upright, self.ascii, output)
            }
            data!(MeksoExpr::Literal { parts, .. }) => {
                write_tex_literal(literal_characters(parts), output)
            }
            data!(MeksoExpr::Operator { text, .. }) => {
                let symbol = match text.as_str() {
                    "+" => "+",
                    "−" => "-",
                    "×" => "\\times",
                    "÷" => "\\div",
                    "∞" if self.ascii => "\\infty",
                    "∞" => "∞",
                    "^" => "\\text{te'a}",
                    "∶" => "\\mathbin{:}",
                    _ => return write_tex_literal(text.chars(), output),
                };
                output.write_all(symbol.as_bytes())
            }
            data!(MeksoExpr::Space) => output.write_all(b"\\;"),
            data!(MeksoExpr::Group { kind, body, .. }) => {
                let fence = group_tex(*kind, structural_height(body));
                output.write_all(fence.0.as_bytes())?;
                self.fences.push(fence);
                Ok(())
            }
            data!(MeksoExpr::Signed { sign, .. }) => output.write_all(match sign {
                MeksoNumberSign::Positive => b"+",
                MeksoNumberSign::Negative => b"-",
            }),
            data!(MeksoExpr::Prefix { operator, .. }) => output.write_all(
                match (operator, self.ascii) {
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
                }
                .as_bytes(),
            ),
            data!(MeksoExpr::Fraction { .. }) => output.write_all(b"\\frac{"),
            data!(MeksoExpr::Root { index, .. }) => output.write_all(if index.is_some() {
                b"\\sqrt[".as_slice()
            } else {
                b"\\sqrt"
            }),
            data!(MeksoExpr::Call { arguments, .. }) => {
                self.fences.push(group_tex(
                    GroupKind::Parentheses,
                    structural_height_of_slice(arguments),
                ));
                Ok(())
            }
            data!(MeksoExpr::Vector { elements, .. }) => {
                let fence = group_tex(GroupKind::Brackets, structural_height_of_slice(elements));
                output.write_all(fence.0.as_bytes())?;
                self.fences.push(fence);
                Ok(())
            }
            data!(MeksoExpr::NamedGroup { body, .. }) => {
                self.fences
                    .push(group_tex(GroupKind::Parentheses, structural_height(body)));
                Ok(())
            }
            data!(MeksoExpr::Row { .. })
            | data!(MeksoExpr::Chain { .. })
            | data!(MeksoExpr::Power { .. })
            | data!(MeksoExpr::Index { .. })
            | data!(MeksoExpr::Repeat { .. })
            | data!(MeksoExpr::Postfix { .. }) => Ok(()),
        }
    }

    fn close(&mut self, node: &MeksoExpr, slot: Slot) -> io::Result<()> {
        let output = &mut *self.output;
        match node.as_data() {
            data!(MeksoExpr::Group { .. })
            | data!(MeksoExpr::Call { .. })
            | data!(MeksoExpr::Vector { .. })
            | data!(MeksoExpr::NamedGroup { .. }) => {
                let (_, close) = self.fences.pop().expect("the node opened its fence");
                output.write_all(close.as_bytes())?
            }
            data!(MeksoExpr::Fraction { .. }) => output.write_all(b"}")?,
            data!(MeksoExpr::Repeat { period, .. }) => {
                output.write_all(b"\\overline{")?;
                write_tex_numeral(period, output)?;
                output.write_all(b"}")?
            }
            _ => {}
        }
        match slot {
            Slot::Exponent | Slot::Index(_) | Slot::Radicand { .. } => output.write_all(b"}"),
            Slot::ScriptBase if !bare_script_base(node) => output.write_all(b"}"),
            Slot::RootIndex if !is_unsigned_decimal(node) => output.write_all(b"}"),
            _ => Ok(()),
        }
    }
}

#[requires(height <= 2)]
#[ensures((height == 2) == ret.0.starts_with("\\left") && (height == 2) == ret.1.starts_with("\\right"))]
fn group_tex(kind: GroupKind, height: u8) -> (&'static str, &'static str) {
    match (kind, height) {
        (GroupKind::Parentheses, 2) => ("\\left(", "\\right)"),
        (GroupKind::Brackets, 2) => ("\\left[", "\\right]"),
        (GroupKind::Parentheses, _) => ("(", ")"),
        (GroupKind::Brackets, _) => ("[", "]"),
    }
}

#[requires(true)]
#[ensures(ret -> matches!(base.as_data(), data!(MeksoExpr::Identifier { .. }) | data!(MeksoExpr::Numeral { .. }) | data!(MeksoExpr::Group { .. }) | data!(MeksoExpr::Operator { .. })))]
fn bare_script_base(base: &MeksoExpr) -> bool {
    matches!(
        base.as_data(),
        data!(MeksoExpr::Identifier { text, .. }) if text.chars().count() == 1
    ) || matches!(base.as_data(), data!(MeksoExpr::Numeral { text, .. }) if text.chars().count() == 1)
        || matches!(base.as_data(), data!(MeksoExpr::Group { .. }))
        || matches!(base.as_data(), data!(MeksoExpr::Operator { text, .. }) if text.chars().count() == 1)
}

/// The height class of §3: 0 for a flat row, 1 with one script level, 2 with
/// a fraction, a root or nested scripts. Groups at height 2 use `\left` and
/// `\right`. The walk uses an explicit stack and stops at the first height 2.
#[requires(true)]
#[ensures(ret <= 2)]
fn structural_height(root: &MeksoExpr) -> u8 {
    let mut height = 0;
    let mut pending = vec![(root, 0_u8)];
    while let Some((expression, scripts)) = pending.pop() {
        let candidate = match expression.as_data() {
            data!(MeksoExpr::Numeral { .. })
            | data!(MeksoExpr::Identifier { .. })
            | data!(MeksoExpr::Literal { .. })
            | data!(MeksoExpr::Operator { .. })
            | data!(MeksoExpr::Space) => scripts,
            data!(MeksoExpr::Fraction { .. }) | data!(MeksoExpr::Root { .. }) => 2,
            data!(MeksoExpr::Row { items, .. }) => {
                pending.extend(items.iter().map(|item| (item, scripts)));
                scripts
            }
            data!(MeksoExpr::Group { body, .. })
            | data!(MeksoExpr::Signed { body, .. })
            | data!(MeksoExpr::Prefix { body, .. }) => {
                pending.push((body, scripts));
                scripts
            }
            data!(MeksoExpr::Chain { first, links, .. }) => {
                pending.push((first, scripts));
                pending.extend(links.iter().map(|link| (&link.operand, scripts)));
                scripts
            }
            data!(MeksoExpr::Power {
                base,
                exponent: index,
                ..
            })
            | data!(MeksoExpr::Index { base, index, .. }) => {
                pending.push((base, scripts + 1));
                pending.push((index, scripts + 1));
                scripts + 1
            }
            data!(MeksoExpr::Repeat { prefix, .. }) => {
                pending.push((prefix, scripts + 1));
                scripts + 1
            }
            data!(MeksoExpr::Call {
                function,
                arguments,
                ..
            }) => {
                pending.push((function, scripts));
                pending.extend(arguments.iter().map(|argument| (argument, scripts)));
                scripts
            }
            data!(MeksoExpr::Vector { elements, .. }) => {
                pending.extend(elements.iter().map(|element| (element, scripts)));
                scripts
            }
            data!(MeksoExpr::Postfix {
                left,
                right,
                operator,
                ..
            }) => {
                pending.push((left, scripts));
                pending.push((right, scripts));
                pending.push((operator, scripts));
                scripts
            }
            data!(MeksoExpr::NamedGroup {
                introducer,
                body,
                ..
            }) => {
                pending.push((introducer, scripts));
                pending.push((body, scripts));
                scripts
            }
        };
        height = height.max(candidate.min(2));
        if height == 2 {
            break;
        }
    }
    height
}

/// The height class of a list of expressions, as inside a call or a vector.
#[requires(true)]
#[ensures(ret <= 2)]
fn structural_height_of_slice(expressions: &[MeksoExpr]) -> u8 {
    expressions.iter().map(structural_height).max().unwrap_or(0)
}

#[requires(!text.is_empty() && text.chars().all(|character| matches!(character, '0'..='9' | 'A'..='F' | '.' | '?' | '\u{202f}')))]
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

#[requires(!text.is_empty()
    && text.chars().all(|character| character.is_ascii_alphanumeric() || matches!(character, '\'' | 'π' | 'φ' | 'ℵ')))]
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
        // The apostrophe letter would be a prime in math mode, also alone.
        _ if text.contains('\'') => write_tex_literal(text.chars(), output),
        _ if text.chars().count() == 1 => output.write_all(text.as_bytes()),
        _ => write!(output, "\\mathrm{{{text}}}"),
    }
}

/// The characters of literal words, separated by single spaces.
#[requires(parts.iter().all(|part| !part.is_empty()))]
#[ensures(true)]
fn literal_characters(parts: &[String]) -> impl Iterator<Item = char> + '_ {
    parts
        .iter()
        .enumerate()
        .flat_map(|(index, part)| (index > 0).then_some(' ').into_iter().chain(part.chars()))
}

#[requires(true)]
#[ensures(true)]
fn write_tex_literal(
    characters: impl Iterator<Item = char>,
    output: &mut impl Write,
) -> io::Result<()> {
    let mut text_open = false;
    for character in characters {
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

#[requires(true)]
#[ensures(true)]
pub fn write_inline_mathml(expression: &MeksoExpr, output: &mut impl Write) -> io::Result<()> {
    output.write_all(b"<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">")?;
    present(expression, &mut MathmlWriter { output })?;
    output.write_all(b"</math>")
}

/// The MathML writer. Every element and attribute comes from a fixed
/// vocabulary, and user text goes through `write_xml_text`.
#[invariant(true)]
struct MathmlWriter<'o, W: Write> {
    output: &'o mut W,
}

impl<W: Write> MathmlWriter<'_, W> {
    /// One element with escaped text.
    #[requires(open.starts_with('<') && open.ends_with('>') && close.starts_with("</") && close.ends_with('>'))]
    #[ensures(true)]
    fn element(&mut self, open: &str, text: &str, close: &str) -> io::Result<()> {
        self.output.write_all(open.as_bytes())?;
        write_xml_text(text, self.output)?;
        self.output.write_all(close.as_bytes())
    }
}

#[contract_trait]
impl<W: Write> PresentationWriter for MathmlWriter<'_, W> {
    fn root_index_first(&self) -> bool {
        false
    }

    fn open(&mut self, node: &MeksoExpr, slot: Slot) -> io::Result<()> {
        match slot {
            Slot::Operand(operator) => self.element(
                "<mo>",
                match operator {
                    HorizontalOperator::Add => "+",
                    HorizontalOperator::Subtract => "−",
                    HorizontalOperator::Multiply => "×",
                    HorizontalOperator::Ratio => "∶",
                },
                "</mo>",
            )?,
            Slot::Argument { first: true } | Slot::NamedBody => {
                self.element("<mrow><mo>", "(", "</mo>")?
            }
            Slot::Argument { first: false } | Slot::Element { first: false } => {
                self.element("<mo>", ",", "</mo>")?
            }
            Slot::PostfixRight | Slot::PostfixOperator => {
                self.output.write_all(b"<mspace width=\"0.25em\"/>")?
            }
            _ => {}
        }
        match node.as_data() {
            data!(MeksoExpr::Numeral { text, .. }) => self.element("<mn>", text, "</mn>"),
            data!(MeksoExpr::Identifier { text, upright, .. }) => {
                let open = if *upright {
                    "<mi mathvariant=\"normal\">"
                } else {
                    "<mi>"
                };
                self.element(open, text, "</mi>")
            }
            data!(MeksoExpr::Literal { parts, .. }) => {
                self.output.write_all(b"<mtext>")?;
                for (index, part) in parts.iter().enumerate() {
                    if index > 0 {
                        self.output.write_all(b" ")?;
                    }
                    write_xml_text(part, self.output)?;
                }
                self.output.write_all(b"</mtext>")
            }
            data!(MeksoExpr::Operator { text, .. }) => self.element("<mo>", text, "</mo>"),
            data!(MeksoExpr::Space) => self.output.write_all(b"<mspace width=\"0.25em\"/>"),
            data!(MeksoExpr::Group { kind, .. }) => self.element(
                "<mrow><mo>",
                match kind {
                    GroupKind::Parentheses => "(",
                    GroupKind::Brackets => "[",
                },
                "</mo>",
            ),
            data!(MeksoExpr::Signed { sign, .. }) => self.element(
                "<mrow><mo>",
                match sign {
                    MeksoNumberSign::Positive => "+",
                    MeksoNumberSign::Negative => "−",
                },
                "</mo>",
            ),
            data!(MeksoExpr::Prefix { operator, .. }) => self.element(
                "<mrow><mo>",
                match operator {
                    MeksoPrefix::Approximate => "≈",
                    MeksoPrefix::AtMost => "≤",
                    MeksoPrefix::AtLeast => "≥",
                    MeksoPrefix::LessThan => "<",
                    MeksoPrefix::GreaterThan => ">",
                },
                "</mo>",
            ),
            data!(MeksoExpr::Vector { .. }) => self.element("<mrow><mo>", "[", "</mo>"),
            data!(MeksoExpr::Fraction { .. }) => self.output.write_all(b"<mfrac>"),
            data!(MeksoExpr::Power { .. }) => self.output.write_all(b"<msup>"),
            data!(MeksoExpr::Root { index, .. }) => self.output.write_all(if index.is_some() {
                b"<mroot>".as_slice()
            } else {
                b"<msqrt>"
            }),
            data!(MeksoExpr::Index { .. }) => self.output.write_all(b"<msub>"),
            data!(MeksoExpr::Row { .. })
            | data!(MeksoExpr::Chain { .. })
            | data!(MeksoExpr::Repeat { .. })
            | data!(MeksoExpr::Call { .. })
            | data!(MeksoExpr::Postfix { .. })
            | data!(MeksoExpr::NamedGroup { .. }) => self.output.write_all(b"<mrow>"),
        }
    }

    fn close(&mut self, node: &MeksoExpr, slot: Slot) -> io::Result<()> {
        match node.as_data() {
            data!(MeksoExpr::Numeral { .. })
            | data!(MeksoExpr::Identifier { .. })
            | data!(MeksoExpr::Literal { .. })
            | data!(MeksoExpr::Operator { .. })
            | data!(MeksoExpr::Space) => {}
            data!(MeksoExpr::Group { kind, .. }) => {
                self.element(
                    "<mo>",
                    match kind {
                        GroupKind::Parentheses => ")",
                        GroupKind::Brackets => "]",
                    },
                    "</mo>",
                )?;
                self.output.write_all(b"</mrow>")?
            }
            data!(MeksoExpr::Vector { .. }) => self.element("<mo>", "]", "</mo></mrow>")?,
            data!(MeksoExpr::Call { .. }) => self.element("<mo>", ")", "</mo></mrow></mrow>")?,
            data!(MeksoExpr::Fraction { .. }) => self.output.write_all(b"</mfrac>")?,
            data!(MeksoExpr::Power { .. }) => self.output.write_all(b"</msup>")?,
            data!(MeksoExpr::Root { index, .. }) => self.output.write_all(if index.is_some() {
                b"</mroot>".as_slice()
            } else {
                b"</msqrt>"
            })?,
            data!(MeksoExpr::Index { .. }) => self.output.write_all(b"</msub>")?,
            data!(MeksoExpr::Repeat { period, .. }) => {
                self.output.write_all(b"<mover accent=\"true\">")?;
                self.element("<mn>", period, "</mn>")?;
                self.output
                    .write_all("<mo stretchy=\"true\">¯</mo></mover></mrow>".as_bytes())?
            }
            data!(MeksoExpr::Row { .. })
            | data!(MeksoExpr::Signed { .. })
            | data!(MeksoExpr::Prefix { .. })
            | data!(MeksoExpr::Chain { .. })
            | data!(MeksoExpr::Postfix { .. })
            | data!(MeksoExpr::NamedGroup { .. }) => self.output.write_all(b"</mrow>")?,
        }
        match slot {
            Slot::NamedBody => self.element("<mo>", ")", "</mo></mrow>"),
            _ => Ok(()),
        }
    }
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
    let mut spacing = PlainSpacing::default();
    let mut at_line_start = true;
    let mut previous_has_text = false;
    for run in &document.runs {
        match run.as_data() {
            data!(MeksoRun::Plain { occurrences }) => {
                for leaf in occurrences.iter().flat_map(|occurrence| &occurrence.leaves) {
                    if spacing.before_leaf(&leaf.text) {
                        output.write_all(b" ")?;
                    }
                    write_markdown_prose(
                        &leaf.text,
                        output,
                        &mut at_line_start,
                        &mut previous_has_text,
                    )?;
                }
            }
            data!(MeksoRun::Formula {
                original,
                expression
            }) => {
                if spacing.before_formula(original) {
                    output.write_all(b" ")?;
                }
                write_markdown_math_with_ascii(expression, MathPlacement::Inline, ascii, output)?;
                at_line_start = false;
                previous_has_text = true;
            }
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.is_err() || *at_line_start == text.ends_with(['\n', '\r']))]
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
#[ensures(!ret.is_empty() && ret.iter().map(|(line, ending)| line.len() + ending.len()).sum::<usize>() == text.len())]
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
#[ensures(ret -> !line.is_empty())]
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

#[requires(marker.len() == 1 || marker.strip_suffix('.').is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())))]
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
#[ensures(ret -> tail.starts_with(['=', '-']))]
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
#[ensures(ret -> tail.starts_with([':', '-']) && tail.contains('-'))]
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
    let mut spacing = PlainSpacing::default();
    for run in &document.runs {
        match run.as_data() {
            data!(MeksoRun::Plain { occurrences }) => {
                for leaf in occurrences.iter().flat_map(|occurrence| &occurrence.leaves) {
                    if spacing.before_leaf(&leaf.text) {
                        output.write_all(b" ")?;
                    }
                    output.write_all(leaf.text.as_bytes())?;
                }
            }
            data!(MeksoRun::Formula {
                original,
                expression
            }) => {
                if spacing.before_formula(original) {
                    output.write_all(b" ")?;
                }
                write_mekso_linear(expression, output)?;
            }
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
pub fn write_mekso_linear(expression: &MeksoExpr, output: &mut impl Write) -> io::Result<()> {
    present(expression, &mut LinearWriter { output })
}

/// The readable one-line writer.
#[invariant(true)]
struct LinearWriter<'o, W: Write> {
    output: &'o mut W,
}

/// Whether a linear slot holds a digit string that becomes Unicode
/// superscript or subscript digits.
#[requires(true)]
#[ensures(ret -> matches!(slot, Slot::Exponent | Slot::Index(_)))]
fn linear_script_digits(node: &MeksoExpr, slot: Slot) -> bool {
    matches!(slot, Slot::Exponent | Slot::Index(_)) && is_unsigned_decimal(node)
}

/// Whether a node needs parentheses in its linear slot. Linear text reads
/// left to right: `2 × 3 ÷ 4` means (2 × 3) ÷ 4. So a fraction after `×`, a
/// script that is not a digit string, a sum on either side of a fraction, a
/// chain after its operator, and any chain around a literal `/` keep their
/// grouping with parentheses (§3).
#[requires(true)]
#[ensures(ret -> matches!(slot, Slot::Operand(_) | Slot::Exponent | Slot::Index(_) | Slot::Numerator(_) | Slot::Denominator(_)))]
fn linear_fence(node: &MeksoExpr, slot: Slot) -> bool {
    match (slot, node.as_data()) {
        (Slot::Operand(HorizontalOperator::Multiply), data!(MeksoExpr::Fraction { .. })) => true,
        // A pair of parentheses around a script, such as a VEI group, already
        // delimits it (§3).
        (
            Slot::Exponent | Slot::Index(_),
            data!(MeksoExpr::Group {
                kind: GroupKind::Parentheses,
                ..
            }),
        ) => false,
        (Slot::Exponent | Slot::Index(_), _) => !is_unsigned_decimal(node),
        (Slot::Numerator(kind), data!(MeksoExpr::Chain { links, .. })) => {
            kind == FractionKind::Literal || links[0].operator != HorizontalOperator::Multiply
        }
        (Slot::Denominator(_), data!(MeksoExpr::Chain { .. }))
        | (Slot::Denominator(_), data!(MeksoExpr::Fraction { .. })) => true,
        _ => false,
    }
}

#[contract_trait]
impl<W: Write> PresentationWriter for LinearWriter<'_, W> {
    fn root_index_first(&self) -> bool {
        false
    }

    fn open(&mut self, node: &MeksoExpr, slot: Slot) -> io::Result<()> {
        let output = &mut *self.output;
        match slot {
            Slot::Operand(operator) => output.write_all(
                match operator {
                    HorizontalOperator::Add => " + ",
                    HorizontalOperator::Subtract => " − ",
                    HorizontalOperator::Multiply => " × ",
                    HorizontalOperator::Ratio => " ∶ ",
                }
                .as_bytes(),
            )?,
            Slot::Denominator(FractionKind::Literal) => output.write_all(b"/")?,
            Slot::Denominator(FractionKind::Division) => output.write_all(" ÷ ".as_bytes())?,
            Slot::Exponent if !linear_script_digits(node, slot) => output.write_all(b"^")?,
            Slot::Index(_) if !linear_script_digits(node, slot) => output.write_all(b"_")?,
            Slot::RootIndex | Slot::Argument { first: false } | Slot::Element { first: false } => {
                output.write_all(b", ")?
            }
            Slot::Argument { first: true } | Slot::NamedBody => output.write_all(b"(")?,
            Slot::PostfixRight | Slot::PostfixOperator => output.write_all(b" ")?,
            _ => {}
        }
        if linear_fence(node, slot) {
            output.write_all(b"(")?;
        }
        match node.as_data() {
            data!(MeksoExpr::Numeral { text, .. }) if linear_script_digits(node, slot) => {
                let superscript = slot == Slot::Exponent;
                for digit in text.chars() {
                    let digit = digit.to_digit(10).expect("a decimal digit") as usize;
                    let mapped = if superscript {
                        ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'][digit]
                    } else {
                        ['₀', '₁', '₂', '₃', '₄', '₅', '₆', '₇', '₈', '₉'][digit]
                    };
                    write!(output, "{mapped}")?;
                }
                Ok(())
            }
            data!(MeksoExpr::Numeral { text, .. }) => {
                output.write_all(text.replace('\u{202f}', " ").as_bytes())
            }
            data!(MeksoExpr::Identifier { text, upright, .. }) => {
                let mut characters = text.chars();
                match (characters.next(), characters.next()) {
                    (Some(character), None) if !upright => write!(
                        output,
                        "{}",
                        crate::unicode_math::mathematical_italic_character(character)
                    ),
                    _ => output.write_all(text.as_bytes()),
                }
            }
            data!(MeksoExpr::Literal { parts, .. }) => {
                for (index, part) in parts.iter().enumerate() {
                    if index > 0 {
                        output.write_all(b" ")?;
                    }
                    output.write_all(part.as_bytes())?;
                }
                Ok(())
            }
            data!(MeksoExpr::Operator { text, .. }) => output.write_all(text.as_bytes()),
            data!(MeksoExpr::Space) => output.write_all(b" "),
            data!(MeksoExpr::Group { kind, .. }) => output.write_all(match kind {
                GroupKind::Parentheses => b"(",
                GroupKind::Brackets => b"[",
            }),
            data!(MeksoExpr::Signed { sign, .. }) => output.write_all(
                match sign {
                    MeksoNumberSign::Positive => "+",
                    MeksoNumberSign::Negative => "−",
                }
                .as_bytes(),
            ),
            data!(MeksoExpr::Prefix { operator, .. }) => output.write_all(
                match operator {
                    MeksoPrefix::Approximate => "≈",
                    MeksoPrefix::AtMost => "≤",
                    MeksoPrefix::AtLeast => "≥",
                    MeksoPrefix::LessThan => "<",
                    MeksoPrefix::GreaterThan => ">",
                }
                .as_bytes(),
            ),
            data!(MeksoExpr::Root { index, .. }) => output.write_all(if index.is_some() {
                "root(".as_bytes()
            } else {
                "√(".as_bytes()
            }),
            data!(MeksoExpr::Vector { .. }) => output.write_all(b"["),
            data!(MeksoExpr::Row { .. })
            | data!(MeksoExpr::Chain { .. })
            | data!(MeksoExpr::Fraction { .. })
            | data!(MeksoExpr::Power { .. })
            | data!(MeksoExpr::Index { .. })
            | data!(MeksoExpr::Repeat { .. })
            | data!(MeksoExpr::Call { .. })
            | data!(MeksoExpr::Postfix { .. })
            | data!(MeksoExpr::NamedGroup { .. }) => Ok(()),
        }
    }

    fn close(&mut self, node: &MeksoExpr, slot: Slot) -> io::Result<()> {
        let output = &mut *self.output;
        match node.as_data() {
            data!(MeksoExpr::Group {
                kind: GroupKind::Parentheses,
                ..
            })
            | data!(MeksoExpr::Root { .. })
            | data!(MeksoExpr::Call { .. }) => output.write_all(b")")?,
            data!(MeksoExpr::Group {
                kind: GroupKind::Brackets,
                ..
            })
            | data!(MeksoExpr::Vector { .. }) => output.write_all(b"]")?,
            data!(MeksoExpr::Repeat { period, .. }) => write!(output, "repeat({period})")?,
            _ => {}
        }
        if linear_fence(node, slot) {
            output.write_all(b")")?;
        }
        match slot {
            Slot::NamedBody => output.write_all(b")"),
            _ => Ok(()),
        }
    }
}

#[requires(true)]
#[ensures(ret -> matches!(expression.as_data(), data!(MeksoExpr::Numeral { text, .. }) if !text.is_empty()))]
fn is_unsigned_decimal(expression: &MeksoExpr) -> bool {
    matches!(expression.as_data(), data!(MeksoExpr::Numeral { text, .. }) if !text.is_empty() && text.chars().all(|character| character.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use bityzba::{ensures, new, requires};
    use roxmltree::Document;

    use super::*;
    use crate::mekso::{
        ChainLink, IndexKind, MeksoRun, NotationOrigin, PlainLeaf, PlainOccurrence, WordSpan,
    };

    // The writers ignore word spans. Each leaf here takes an explicit word
    // position, and each composite stands for the words from its first child
    // to its last, so every tree satisfies the nesting invariants.

    #[requires(start < end)]
    #[ensures(ret.start == start && ret.end == end)]
    fn words(start: usize, end: usize) -> WordSpan {
        new!(WordSpan { start, end })
    }

    #[requires(first.words().is_some() && last.words().is_some())]
    #[ensures(true)]
    fn between(first: &MeksoExpr, last: &MeksoExpr) -> WordSpan {
        WordSpan::through(
            first.words().expect("first child words"),
            last.words().expect("last child words"),
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn numeral(text: &str, at: usize) -> MeksoExpr {
        new!(MeksoExpr::Numeral {
            text: text.to_owned(),
            origin: NotationOrigin::Written {
                words: words(at, at + 1)
            },
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn identifier(text: &str, at: usize) -> MeksoExpr {
        new!(MeksoExpr::Identifier {
            text: text.to_owned(),
            upright: false,
            words: words(at, at + 1),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn literal(parts: &[&str], at: usize) -> MeksoExpr {
        new!(MeksoExpr::Literal {
            parts: parts.iter().map(|part| (*part).to_owned()).collect(),
            words: words(at, at + parts.len()),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn group(body: MeksoExpr) -> MeksoExpr {
        new!(MeksoExpr::Group {
            kind: GroupKind::Parentheses,
            origin: NotationOrigin::Supplied,
            body: Box::new(body),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn power(base: MeksoExpr, exponent: MeksoExpr) -> MeksoExpr {
        let words = between(&base, &exponent);
        new!(MeksoExpr::Power {
            base: Box::new(base),
            exponent: Box::new(exponent),
            words,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn index(base: MeksoExpr, subscript: MeksoExpr) -> MeksoExpr {
        let words = between(&base, &subscript);
        new!(MeksoExpr::Index {
            kind: IndexKind::Subscript,
            base: Box::new(base),
            index: Box::new(subscript),
            words,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn fraction(numerator: MeksoExpr, denominator: MeksoExpr) -> MeksoExpr {
        let words = between(&numerator, &denominator);
        new!(MeksoExpr::Fraction {
            kind: FractionKind::Literal,
            numerator: Box::new(numerator),
            denominator: Box::new(denominator),
            words,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn chain(first: MeksoExpr, operator: HorizontalOperator, operand: MeksoExpr) -> MeksoExpr {
        let words = between(&first, &operand);
        new!(MeksoExpr::Chain {
            first: Box::new(first),
            links: vec![ChainLink { operator, operand }],
            words,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn root(radicand: MeksoExpr, root_index: Option<MeksoExpr>) -> MeksoExpr {
        let words = between(&radicand, root_index.as_ref().unwrap_or(&radicand));
        new!(MeksoExpr::Root {
            radicand: Box::new(radicand),
            index: root_index.map(Box::new),
            words,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn repeat(period: &str, at: usize) -> MeksoExpr {
        new!(MeksoExpr::Repeat {
            prefix: Box::new(numeral(".", at)),
            period: period.to_owned(),
            words: words(at, at + 2),
        })
    }

    #[requires(!arguments.is_empty())]
    #[ensures(true)]
    fn call(function: MeksoExpr, arguments: Vec<MeksoExpr>) -> MeksoExpr {
        let words = between(&function, &arguments[arguments.len() - 1]);
        new!(MeksoExpr::Call {
            function: Box::new(function),
            arguments,
            words,
        })
    }

    #[requires(!elements.is_empty())]
    #[ensures(true)]
    fn vector(elements: Vec<MeksoExpr>) -> MeksoExpr {
        let words = between(&elements[0], &elements[elements.len() - 1]);
        new!(MeksoExpr::Vector { elements, words })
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
        let expression = fraction(numeral("2", 0), numeral("7", 2));
        let mut output = Vec::new();
        write_markdown_math(&expression, MathPlacement::Display, &mut output).expect("display");
        assert_eq!(output, b"$$\n\\frac{2}{7}\n$$\n\n");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn writes_exact_grouped_mathml_and_tex() {
        let sum = chain(numeral("3", 1), HorizontalOperator::Add, numeral("4", 3));
        let parenthesized = new!(MeksoExpr::Group {
            kind: GroupKind::Parentheses,
            origin: NotationOrigin::Written { words: words(0, 5) },
            body: Box::new(sum),
        });
        let expression = chain(parenthesized, HorizontalOperator::Multiply, numeral("5", 6));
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
        assert_eq!(tex(&literal(&["{}$%&#_"], 0)), "\\{\\}\\$\\%\\&\\#\\_");
        assert_eq!(tex(&literal(&["a_b"], 0)), "\\text{a}\\_\\text{b}");
        // The parts of a literal are separate words inside one text run.
        assert_eq!(tex(&literal(&["na'e", "bo"], 0)), "\\text{na'e bo}");
        assert_eq!(
            mathml(&literal(&["na'e", "bo"], 0)),
            concat!(
                "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">",
                "<mtext>na'e bo</mtext></math>"
            )
        );
        let mut linear = Vec::new();
        write_mekso_linear(&literal(&["na'e", "bo"], 0), &mut linear).expect("linear");
        assert_eq!(linear, b"na'e bo");
        let mut output = Vec::new();
        assert!(write_tex_body(&literal(&["\\^~"], 0), &mut output).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn serde_round_trip_validates_the_formula_model() {
        let expression = group(power(identifier("x", 0), numeral("2", 2)));
        let json = serde_json::to_string(&expression).expect("serialize formula");
        let decoded: MeksoExpr = serde_json::from_str(&json).expect("deserialize formula");
        assert_eq!(decoded, expression);
        let invalid = r#"[{"kind":"literal","parts":[""],"words":[0,1]}]"#;
        assert!(serde_json::from_str::<MeksoExpr>(invalid).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn writes_ascii_bounds_and_constants() {
        let expression = new!(MeksoExpr::Prefix {
            operator: MeksoPrefix::AtLeast,
            body: Box::new(numeral("2", 1)),
            words: words(0, 2),
        });
        let mut output = Vec::new();
        write_tex_body_with_ascii(&expression, true, &mut output).expect("ASCII TeX");
        assert_eq!(output, b"\\ge 2");
        for (text, expected) in [("π", "\\pi"), ("φ", "\\varphi"), ("ℵ", "\\aleph")] {
            let expression = identifier(text, 0);
            let mut output = Vec::new();
            write_tex_body_with_ascii(&expression, true, &mut output).expect("ASCII TeX");
            assert_eq!(output, expected.as_bytes());
        }
        let expression = new!(MeksoExpr::Operator {
            text: "∞".to_owned(),
            words: words(0, 1),
        });
        let mut output = Vec::new();
        write_tex_body_with_ascii(&expression, true, &mut output).expect("ASCII TeX");
        assert_eq!(output, b"\\infty");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sizes_fences_from_structural_height() {
        let half = |at: usize| fraction(numeral("1", at), numeral("2", at + 2));
        assert_eq!(
            tex(&call(
                identifier("f", 0),
                vec![identifier("a", 1), identifier("b", 2)]
            )),
            "f(a,b)"
        );
        assert_eq!(
            tex(&vector(vec![numeral("1", 0), numeral("2", 1)])),
            "[1,2]"
        );
        assert_eq!(
            tex(&group(power(identifier("x", 0), numeral("2", 2)))),
            "(x^{2})"
        );
        assert_eq!(
            tex(&group(index(identifier("x", 0), numeral("2", 2)))),
            "(x_{2})"
        );
        assert_eq!(
            tex(&group(chain(
                power(identifier("x", 0), numeral("2", 2)),
                HorizontalOperator::Add,
                index(identifier("y", 4), numeral("3", 6)),
            ))),
            "(x^{2}+y_{3})"
        );
        assert_eq!(tex(&group(half(0))), "\\left(\\frac{1}{2}\\right)");
        assert_eq!(tex(&group(repeat("123", 0))), "(.\\overline{123})");
        assert_eq!(
            tex(&group(root(identifier("x", 0), None))),
            "\\left(\\sqrt{x}\\right)"
        );
        assert_eq!(
            tex(&group(root(identifier("x", 0), Some(numeral("3", 2))))),
            "\\left(\\sqrt[3]{x}\\right)"
        );
        assert_eq!(
            tex(&group(group(half(0)))),
            "\\left(\\left(\\frac{1}{2}\\right)\\right)"
        );
        assert_eq!(
            tex(&group(power(
                identifier("x", 0),
                power(identifier("y", 2), numeral("2", 4))
            ))),
            "\\left(x^{y^{2}}\\right)"
        );
        assert_eq!(
            tex(&group(index(
                identifier("x", 0),
                index(identifier("b", 2), numeral("4", 4))
            ))),
            "\\left(x_{b_{4}}\\right)"
        );
        assert_eq!(
            tex(&group(power(identifier("x", 0), repeat("12", 3),))),
            "\\left(x^{.\\overline{12}}\\right)"
        );
        assert_eq!(
            tex(&call(
                identifier("f", 0),
                vec![group(identifier("x", 1)), half(2)]
            )),
            "f\\left((x),\\frac{1}{2}\\right)"
        );
        let vector = vector(vec![root(identifier("x", 1), None), identifier("y", 2)]);
        assert_eq!(tex(&vector), "\\left[\\sqrt{x},y\\right]");
    }

    /// One occurrence with one leaf of `text`.
    #[requires(!text.is_empty())]
    #[ensures(ret.id == id)]
    fn occurrence(id: usize, text: &str) -> PlainOccurrence {
        new!(PlainOccurrence {
            id,
            leaves: vec![new!(PlainLeaf {
                text: text.to_owned(),
                range: None,
                role: crate::BracketSourceFragmentRole::Normal,
            })],
        })
    }

    /// The space at the edge of a formula is the one that plain writes
    /// there: none after a leaf that ends a line, and none before a leaf
    /// that starts one.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn formula_edges_take_plain_spacing() {
        let formula = |id: usize, text: &str| {
            new!(MeksoRun::Formula {
                original: vec![occurrence(id, "re")],
                expression: numeral(text, id),
            })
        };
        let document = new!(MeksoDocument {
            runs: vec![
                new!(MeksoRun::Plain {
                    occurrences: vec![occurrence(0, "mi"), occurrence(1, "ni'o\n")],
                }),
                formula(2, "2"),
                new!(MeksoRun::Plain {
                    occurrences: vec![occurrence(3, "\nmi"), occurrence(4, "du")],
                }),
                formula(5, "2"),
                formula(6, "3"),
            ],
        });
        let mut markdown = Vec::new();
        append_mekso_markdown(&document, &mut markdown).expect("Markdown");
        assert_eq!(
            String::from_utf8(markdown).expect("UTF-8"),
            "mi ni'o\n$2$\nmi du $2$ $3$"
        );
        let mut linear = Vec::new();
        append_mekso_linear(&document, &mut linear).expect("linear");
        assert_eq!(
            String::from_utf8(linear).expect("UTF-8"),
            "mi ni'o\n2\nmi du 2 3"
        );
    }
}
