use std::fmt;
use std::io::{self, Write};

use jbotci_github_markdown::{
    GithubLinePosition, GithubTextBuffer, write_github_display_math, write_github_inline_math,
    write_github_text,
};

#[allow(unused_imports)]
use bityzba::{contract_trait, data, ensures, expensive_invariant, invariant, new, requires};

use super::letters::*;
use super::model::{MeksoExprData, MeksoRunData};
use super::presentation::{PresentationWriter, Slot, present};
use super::{
    CalculusKind, FractionKind, GroupKind, HorizontalOperator, MathPlacement, MeksoDocument,
    MeksoExpr, MeksoNumberSign, MeksoPrefix, PlainSpacing, StandardFunction,
};
use crate::Indentation;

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
            Slot::SumVariable => output.write_all(b"\\sum_{")?,
            Slot::SumRange => output.write_all(b"\\in ")?,
            Slot::IntegralRange | Slot::DerivativeVariable => output.write_all(b"_{")?,
            Slot::DerivativeOrder => output.write_all(b"^{")?,
            Slot::IntegralVariable => write!(
                output,
                "\\,\\mathrm{{{}}}",
                CalculusLetter::Differential.text()
            )?,

            Slot::Denominator(FractionKind::Literal) => output.write_all(b"/")?,
            Slot::Denominator(FractionKind::Division) => output.write_all(b"}{")?,
            Slot::Exponent => output.write_all(b"^{")?,
            Slot::LogBase => output.write_all(b"_{")?,
            Slot::LogArgument => output.write_all(b"(")?,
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
            // The space that the old row held before its operator and its
            // right operand.
            Slot::NamedOperator | Slot::NamedRight => output.write_all(b"\\;")?,
            _ => {}
        }
        match node.as_data() {
            data!(MeksoExpr::Numeral { text, .. }) => write_tex_numeral(text, output),
            data!(MeksoExpr::Identifier { name, upright, .. }) => {
                write_tex_identifier(name, *upright, self.ascii, output)
            }
            data!(MeksoExpr::Literal { parts, .. }) => {
                write_tex_literal(literal_characters(parts), output)
            }
            data!(MeksoExpr::Operator { text, .. }) => {
                let symbol = match text.as_str() {
                    "+" => "+",
                    "=" => "=",
                    "−" => "-",
                    "×" => "\\times",
                    "÷" => "\\div",
                    "∪" => "\\cup",
                    "∩" => "\\cap",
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
            data!(MeksoExpr::Fraction {
                kind: FractionKind::Division,
                ..
            }) => output.write_all(b"\\frac{"),
            data!(MeksoExpr::Fraction {
                kind: FractionKind::Literal,
                ..
            }) => Ok(()),
            data!(MeksoExpr::Root { index, .. }) => output.write_all(if index.is_some() {
                b"\\sqrt[".as_slice()
            } else {
                b"\\sqrt"
            }),
            data!(MeksoExpr::Calculus { kind, .. }) => match kind {
                CalculusKind::Integral => output.write_all(b"\\int"),
                CalculusKind::Derivative => {
                    write!(output, "\\mathrm{{{}}}", CalculusLetter::Derivative.text())
                }
            },
            data!(MeksoExpr::StandardFunction { kind, .. }) => output.write_all(match kind {
                StandardFunction::Logarithm => b"\\log".as_slice(),
                StandardFunction::Factorial => b"",
                StandardFunction::AbsoluteValue => b"|",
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
            | data!(MeksoExpr::Sum { .. })
            | data!(MeksoExpr::Interval { .. })
            | data!(MeksoExpr::NamedInfix { .. })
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
            data!(MeksoExpr::Fraction {
                kind: FractionKind::Division,
                ..
            }) => output.write_all(b"}")?,
            data!(MeksoExpr::StandardFunction { kind, .. }) => output.write_all(match kind {
                StandardFunction::Logarithm => b"".as_slice(),
                StandardFunction::Factorial => b"!",
                StandardFunction::AbsoluteValue => b"|",
            })?,
            data!(MeksoExpr::Repeat { period, .. }) => {
                output.write_all(b"\\overline{")?;
                write_tex_numeral(period, output)?;
                output.write_all(b"}")?
            }
            _ => {}
        }
        match slot {
            Slot::LogArgument => output.write_all(b")"),
            Slot::SumRange
            | Slot::IntegralRange
            | Slot::DerivativeVariable
            | Slot::DerivativeOrder
            | Slot::Exponent
            | Slot::Index(_)
            | Slot::LogBase
            | Slot::Radicand { .. } => output.write_all(b"}"),
            Slot::ScriptBase if !bare_script_base(node) => output.write_all(b"}"),
            Slot::RootIndex if !is_unsigned_decimal(node) => output.write_all(b"}"),
            _ => Ok(()),
        }
    }
}

#[requires(height <= 2)]
#[ensures((height == 2 && kind != GroupKind::LinearParentheses) == ret.0.starts_with("\\left") && (height == 2 && kind != GroupKind::LinearParentheses) == ret.1.starts_with("\\right"))]
fn group_tex(kind: GroupKind, height: u8) -> (&'static str, &'static str) {
    match (kind, height) {
        (GroupKind::LinearParentheses, _) => ("", ""),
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
        data!(MeksoExpr::Identifier { name, .. }) if name.rest.is_empty()
        && matches!(name.first.as_data(),LetterData::Single(c) if matches!(c.stem,Stem::Simple(Base::Latin(_) | Base::Greek(_) | Base::Aleph)) && !matches!(c.stem,Stem::Simple(Base::Latin(Latin::Thorn|Latin::Edh))))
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
            data!(MeksoExpr::Fraction {
                kind: FractionKind::Literal,
                numerator,
                denominator,
                ..
            }) => {
                pending.push((numerator, scripts));
                pending.push((denominator, scripts));
                scripts
            }
            data!(MeksoExpr::Fraction {
                kind: FractionKind::Division,
                ..
            })
            | data!(MeksoExpr::Root { .. }) => 2,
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
            data!(MeksoExpr::StandardFunction {
                kind,
                arguments,
                ..
            }) => {
                let script = u8::from(*kind == StandardFunction::Logarithm && arguments.len() == 2);
                pending.extend(
                    arguments
                        .iter()
                        .map(|argument| (argument, scripts + script)),
                );
                scripts + script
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
            data!(MeksoExpr::Calculus {
                body,
                variable,
                parameter,
                ..
            }) => {
                pending.push((body, scripts));
                pending.push((variable, scripts + 1));
                if let Some(parameter) = parameter {
                    pending.push((parameter, scripts + 1));
                }
                scripts + 1
            }
            data!(MeksoExpr::Sum {
                body,
                variable,
                range,
                ..
            }) => {
                pending.push((body, scripts));
                pending.push((variable, scripts + 1));
                pending.push((range, scripts + 1));
                scripts + 1
            }
            data!(MeksoExpr::Interval {
                left,
                operator,
                right,
                ..
            })
            | data!(MeksoExpr::NamedInfix {
                left,
                operator,
                right,
                ..
            }) => {
                pending.push((left, scripts));
                pending.push((operator, scripts));
                pending.push((right, scripts));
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
#[ensures(ret.is_err() || run.is_empty())]
fn write_tex_hexadecimal_run(run: &mut String, output: &mut impl Write) -> io::Result<()> {
    if !run.is_empty() {
        write!(output, "\\mathrm{{{run}}}")?;
        run.clear();
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn write_tex_identifier(
    name: &Name,
    upright: bool,
    ascii: bool,
    output: &mut impl Write,
) -> io::Result<()> {
    let multiple = !name.rest.is_empty() || matches!(name.first.as_data(), LetterData::Group(_));
    let mut greek = false;
    let mut apostrophe = false;
    let mut plain = true;
    let supported: Result<(), ()> = name.visit_display(|item| {
        if let Item::Letter { base, marks } = item {
            greek |= matches!(base.stem, Stem::Simple(Base::Greek(_)));
            apostrophe |= base.stem == Stem::Simple(Base::Apostrophe);
            plain &= marks.is_empty()
                && matches!(base.stem, Stem::Simple(Base::Latin(_) | Base::Apostrophe));
            tex_glyph(*base, marks, ascii).ok_or(())?;
        }
        Ok(())
    });
    if supported.is_err() {
        return write_tex_literal(literal_characters(&name.spelling), output);
    }
    if apostrophe && !greek && plain {
        return write_tex_literal(name.text().chars(), output);
    }
    if multiple || upright {
        output.write_all(b"\\mathrm{")?;
    }
    name.visit_display(|item| {
        let (base, marks) = match item {
            Item::StartHebrew => return output.write_all(b"\\text{"),
            Item::EndHebrew => return output.write_all(b"}"),
            Item::Digit(d) => return write!(output, "{d}"),
            Item::Letter { base, marks } => (base, marks),
        };
        let glyph = tex_glyph(*base, marks, ascii).expect("the first pass checked each glyph");
        if matches!(base.stem, Stem::Simple(Base::Hebrew(_))) {
            return write!(output, "{glyph}");
        }
        let accent = match marks {
            [mark] => tex_accent(*mark),
            _ => None,
        };
        if let Some(command) = accent {
            write!(output, "{command}{{")?;
        }
        match base.stem {
            Stem::Simple(Base::Greek(g)) if ascii => {
                let tex = g.tex(base.upper);
                if multiple && accent.is_none() {
                    write!(output, "{{{tex}}}")?;
                } else {
                    output.write_all(tex.as_bytes())?;
                }
            }
            Stem::Simple(Base::Aleph) if ascii => output.write_all(b"\\aleph")?,
            Stem::Simple(Base::Apostrophe) => output.write_all(b"\\text{'}")?,
            _ if accent.is_some() && glyph == 'i' => output.write_all(b"\\imath")?,
            _ if accent.is_some() && glyph == 'j' => output.write_all(b"\\jmath")?,
            _ if glyph.is_ascii_alphabetic()
                || matches!(base.stem, Stem::Simple(Base::Greek(_) | Base::Aleph))
                    && (marks.is_empty() || accent.is_some()) =>
            {
                write!(output, "{glyph}")?
            }
            _ => write!(output, "\\text{{{glyph}}}")?,
        }
        if accent.is_some() {
            output.write_all(b"}")?;
        }
        Ok(())
    })?;
    if multiple || upright {
        output.write_all(b"}")?;
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.is_none_or(|s|s.starts_with('\\')))]
fn tex_accent(mark: Mark) -> Option<&'static str> {
    use Mark::*;
    Some(match mark {
        Acute => "\\acute",
        Grave => "\\grave",
        Circumflex => "\\hat",
        Tilde => "\\tilde",
        Macron => "\\bar",
        Breve => "\\breve",
        Dot => "\\dot",
        Diaeresis => "\\ddot",
        Ring => "\\mathring",
        Caron => "\\check",
        _ => return None,
    })
}

/// MathJax can separate a combining mark from its host in a text box.
/// Use a single glyph there. Hebrew presentation forms decompose even
/// under NFC, so compare their canonical decompositions explicitly.
#[requires(marks.len()<=3)]
#[ensures(ret.is_none_or(|c|!c.is_control()))]
fn tex_glyph(base: Cased, marks: &[Mark], ascii: bool) -> Option<char> {
    use unicode_normalization::UnicodeNormalization;
    let glyph = base.glyph();
    if ascii
        && !glyph.is_ascii()
        && !matches!(base.stem, Stem::Simple(Base::Greek(_) | Base::Aleph))
    {
        return None;
    }
    if marks.is_empty() {
        return Some(glyph);
    }
    let chars = || std::iter::once(glyph).chain(marks.iter().map(|m| m.glyph()));
    if matches!(base.stem, Stem::Simple(Base::Hebrew(_))) {
        return ('\u{fb1d}'..='\u{fb4f}').find(|c| std::iter::once(*c).nfd().eq(chars().nfd()));
    }
    if marks.len() == 1 && tex_accent(marks[0]).is_some() {
        return Some(glyph);
    }
    if ascii {
        return None;
    }
    let mut normalized = chars().nfc();
    let single = normalized.next()?;
    normalized.next().is_none().then_some(single)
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
            // A backslash, a caret and a tilde are TeX syntax that text mode
            // cannot hold. A backtick is an opening quote mark in TeX text
            // mode, and it would end GitHub's inline math form early. The
            // projection keeps a word with one of these in source order, so
            // only a formula built some other way reaches this error.
            '\\' | '^' | '~' | '`' => {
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
    let mut tex = Vec::new();
    write_tex_body_with_ascii(expression, ascii, &mut tex)?;
    let tex = String::from_utf8(tex)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    // The TeX writer writes no backtick: every fixed string it writes has
    // none, and `write_tex_literal` refuses one in a literal or an operator.
    let mut markdown = String::new();
    let written = match placement {
        MathPlacement::Inline => write_github_inline_math(&mut markdown, &tex),
        MathPlacement::Display => write_github_display_math(&mut markdown, &tex)
            .and_then(|()| fmt::Write::write_str(&mut markdown, "\n\n")),
    };
    written.map_err(io::Error::other)?;
    output.write_all(markdown.as_bytes())
}

/// The widest element, in characters of its compact markup, that an
/// indented layout keeps on one line. The indent does not count.
const MATHML_LINE_WIDTH: usize = 56;

/// Write `expression` as one `<math>` element. With
/// `Indentation::compact()` all markup is on one line, for a formula in
/// running text. Any other width lays the markup out as source for a
/// reader: one element per line, `indent` spaces per level. An element whose
/// compact markup fits in `MATHML_LINE_WIDTH` characters stays on one line,
/// and so does every token and empty element. The `<math>` element always
/// takes lines of its own. The result differs from the compact markup only
/// by line breaks and indents between elements, which MathML ignores, so the
/// text of a token never changes.
#[requires(true)]
#[ensures(true)]
pub fn write_inline_mathml(
    expression: &MeksoExpr,
    indent: Indentation,
    output: &mut impl Write,
) -> io::Result<()> {
    if indent == Indentation::compact() {
        return write_math(expression, &mut CompactMathml { output });
    }
    // The layout of an element depends on the width of all its markup, so
    // the writer collects an outline of the formula and lays it out when the
    // formula is complete.
    let mut outline = MathmlOutlineBuilder::default();
    write_math(expression, &mut outline)?;
    outline.finish().write_indented(indent, output)
}

#[requires(true)]
#[ensures(true)]
fn write_math(expression: &MeksoExpr, sink: &mut impl MathmlSink) -> io::Result<()> {
    sink.start(MathmlTag::Math)?;
    present(expression, &mut MathmlWriter { sink: &mut *sink })?;
    sink.end(MathmlTag::Math)
}

/// The elements that the MathML writer uses. Each variant fixes the
/// attributes of its start tag, so the markup vocabulary is closed.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MathmlTag {
    Math,
    Mrow,
    Mfrac,
    Msup,
    Msub,
    Msqrt,
    Mroot,
    Mover,
    Mi,
    /// An identifier in upright type.
    MiUpright,
    Mn,
    Mo,
    /// An operator that stretches over its base.
    MoStretchy,
    MoMovableLimits,
    Mtext,
    /// A quarter em of space.
    Mspace,
}

/// What an element holds.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MathmlContent {
    /// Child elements.
    Elements,
    /// Text: the element is a token.
    Text,
    /// Nothing: the element is one empty tag.
    Empty,
}

impl MathmlTag {
    #[requires(true)]
    #[ensures((ret == MathmlContent::Text) == matches!(
        self,
        MathmlTag::Mi | MathmlTag::MiUpright | MathmlTag::Mn | MathmlTag::Mo | MathmlTag::MoStretchy | MathmlTag::MoMovableLimits | MathmlTag::Mtext
    ))]
    #[ensures((ret == MathmlContent::Empty) == (self == MathmlTag::Mspace))]
    fn content(self) -> MathmlContent {
        match self {
            MathmlTag::Math
            | MathmlTag::Mrow
            | MathmlTag::Mfrac
            | MathmlTag::Msup
            | MathmlTag::Msub
            | MathmlTag::Msqrt
            | MathmlTag::Mroot
            | MathmlTag::Mover => MathmlContent::Elements,
            MathmlTag::Mi
            | MathmlTag::MiUpright
            | MathmlTag::Mn
            | MathmlTag::Mo
            | MathmlTag::MoStretchy
            | MathmlTag::MoMovableLimits
            | MathmlTag::Mtext => MathmlContent::Text,
            MathmlTag::Mspace => MathmlContent::Empty,
        }
    }

    /// The start tag, or the whole element for an empty element.
    #[requires(true)]
    #[ensures(ret.is_ascii() && ret.starts_with('<') && ret.ends_with('>'))]
    #[ensures((self.content() == MathmlContent::Empty) == ret.ends_with("/>"))]
    fn start(self) -> &'static str {
        match self {
            MathmlTag::Math => {
                "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">"
            }
            MathmlTag::Mrow => "<mrow>",
            MathmlTag::Mfrac => "<mfrac>",
            MathmlTag::Msup => "<msup>",
            MathmlTag::Msub => "<msub>",
            MathmlTag::Msqrt => "<msqrt>",
            MathmlTag::Mroot => "<mroot>",
            MathmlTag::Mover => "<mover accent=\"true\">",
            MathmlTag::Mi => "<mi>",
            MathmlTag::MiUpright => "<mi mathvariant=\"normal\">",
            MathmlTag::Mn => "<mn>",
            MathmlTag::Mo => "<mo>",
            MathmlTag::MoMovableLimits => "<mo movablelimits=\"true\">",
            MathmlTag::MoStretchy => "<mo stretchy=\"true\">",
            MathmlTag::Mtext => "<mtext>",
            MathmlTag::Mspace => "<mspace width=\"0.25em\"/>",
        }
    }

    /// The end tag. An empty element has none.
    #[requires(true)]
    #[ensures((self.content() == MathmlContent::Empty) == ret.is_empty())]
    #[ensures(ret.is_empty() || (ret.is_ascii() && ret.starts_with("</") && ret.ends_with('>')))]
    fn end(self) -> &'static str {
        match self {
            MathmlTag::Math => "</math>",
            MathmlTag::Mrow => "</mrow>",
            MathmlTag::Mfrac => "</mfrac>",
            MathmlTag::Msup => "</msup>",
            MathmlTag::Msub => "</msub>",
            MathmlTag::Msqrt => "</msqrt>",
            MathmlTag::Mroot => "</mroot>",
            MathmlTag::Mover => "</mover>",
            MathmlTag::Mi | MathmlTag::MiUpright => "</mi>",
            MathmlTag::Mn => "</mn>",
            MathmlTag::Mo | MathmlTag::MoStretchy | MathmlTag::MoMovableLimits => "</mo>",
            MathmlTag::Mtext => "</mtext>",
            MathmlTag::Mspace => "",
        }
    }
}

/// The text of a token element, before escaping.
#[invariant(::Plain(..) => true)]
#[invariant(::Words(..) => true)]
#[derive(Debug, Clone, Copy)]
enum MathmlText<'t> {
    Plain(&'t str),
    /// Words with one space between them, like the parts of a literal.
    Words(&'t [String]),
}

/// Write one token element. User text goes through `write_xml_text`.
#[requires(tag.content() == MathmlContent::Text)]
#[ensures(true)]
fn write_mathml_token(
    tag: MathmlTag,
    text: MathmlText<'_>,
    output: &mut impl Write,
) -> io::Result<()> {
    output.write_all(tag.start().as_bytes())?;
    match text {
        MathmlText::Plain(text) => write_xml_text(text, output)?,
        MathmlText::Words(words) => {
            for (index, word) in words.iter().enumerate() {
                if index > 0 {
                    output.write_all(b" ")?;
                }
                write_xml_text(word, output)?;
            }
        }
    }
    output.write_all(tag.end().as_bytes())
}

/// Where the MathML writer sends its elements: straight to the output for
/// the compact layout, or into an outline for an indented layout. A token
/// or an empty element arrives whole, so no layout can split its text.
#[contract_trait]
trait MathmlSink {
    #[requires(tag.content() == MathmlContent::Elements)]
    #[ensures(true)]
    fn start(&mut self, tag: MathmlTag) -> io::Result<()>;

    #[requires(tag.content() == MathmlContent::Elements)]
    #[ensures(true)]
    fn end(&mut self, tag: MathmlTag) -> io::Result<()>;

    #[requires(tag.content() == MathmlContent::Text)]
    #[ensures(true)]
    fn token(&mut self, tag: MathmlTag, text: MathmlText<'_>) -> io::Result<()>;

    #[requires(tag.content() == MathmlContent::Empty)]
    #[ensures(true)]
    fn empty(&mut self, tag: MathmlTag) -> io::Result<()>;
}

/// The compact layout writes each element as it arrives.
#[invariant(true)]
struct CompactMathml<'o, W: Write> {
    output: &'o mut W,
}

#[contract_trait]
impl<W: Write> MathmlSink for CompactMathml<'_, W> {
    fn start(&mut self, tag: MathmlTag) -> io::Result<()> {
        self.output.write_all(tag.start().as_bytes())
    }

    fn end(&mut self, tag: MathmlTag) -> io::Result<()> {
        self.output.write_all(tag.end().as_bytes())
    }

    fn token(&mut self, tag: MathmlTag, text: MathmlText<'_>) -> io::Result<()> {
        write_mathml_token(tag, text, self.output)
    }

    fn empty(&mut self, tag: MathmlTag) -> io::Result<()> {
        self.output.write_all(tag.start().as_bytes())
    }
}

/// One step of the outline of a formula, in document order.
#[invariant(::Start { tag, width, .. } =>
    tag.content() == MathmlContent::Elements && *width >= tag.start().len() + tag.end().len())]
#[invariant(::End { tag } => tag.content() == MathmlContent::Elements)]
#[invariant(::Leaf { markup } => markup.starts_with('<') && markup.ends_with('>'))]
#[derive(Debug)]
enum MathmlStep {
    /// The start of an element with children. `width` is the length of the
    /// compact markup of the whole element in characters, and `end` is the
    /// index of its `End` step.
    Start {
        tag: MathmlTag,
        width: usize,
        end: usize,
    },
    End {
        tag: MathmlTag,
    },
    /// A token or an empty element, as compact markup.
    Leaf {
        markup: String,
    },
}

/// An element that has started and not ended yet: the index of its `Start`
/// step and the width of its markup so far.
#[invariant(true)]
#[derive(Debug)]
struct OpenMathml {
    index: usize,
    width: usize,
}

/// Collects the outline of a formula for an indented layout. An element
/// learns its width and the index of its end step when it ends.
#[invariant(true)]
#[derive(Debug, Default)]
struct MathmlOutlineBuilder {
    steps: Vec<MathmlStep>,
    /// The elements that started and did not end yet, innermost last.
    open: Vec<OpenMathml>,
}

// Each open element starts after the one that holds it, so the cheap check
// of the innermost element covers the others. The expensive check scans them.
#[invariant(
    self.open.last().is_none_or(|open| open.index < self.steps.len()),
    "the innermost open element started at an existing step"
)]
#[expensive_invariant(
    self.open.windows(2).all(|pair| pair[0].index < pair[1].index)
        && self.open.iter().all(|open| open.index < self.steps.len()),
    "the open elements started in order, each at an existing step"
)]
impl MathmlOutlineBuilder {
    /// Add a token or an empty element to the innermost open element.
    #[requires(!self.open.is_empty(), "the math element holds every leaf")]
    #[ensures(self.steps.len() == old(self.steps.len()) + 1)]
    fn leaf(&mut self, markup: Vec<u8>) {
        let markup = String::from_utf8(markup).expect("MathML markup is UTF-8");
        self.open
            .last_mut()
            .expect("the math element is open")
            .width += markup.chars().count();
        self.steps.push(new!(MathmlStep::Leaf { markup }));
    }
}

// `finish` consumes the builder, so the invariant of the block above has no
// value to check after it.
impl MathmlOutlineBuilder {
    #[requires(self.open.is_empty(), "every element ends")]
    #[ensures(true)]
    fn finish(self) -> MathmlOutline {
        new!(MathmlOutline { steps: self.steps })
    }
}

#[contract_trait]
impl MathmlSink for MathmlOutlineBuilder {
    fn start(&mut self, tag: MathmlTag) -> io::Result<()> {
        let index = self.steps.len();
        // The width and the end are placeholders until the element ends.
        self.steps.push(new!(MathmlStep::Start {
            tag,
            width: tag.start().len() + tag.end().len(),
            end: index,
        }));
        self.open.push(OpenMathml {
            index,
            width: tag.start().len(),
        });
        Ok(())
    }

    fn end(&mut self, tag: MathmlTag) -> io::Result<()> {
        let OpenMathml { index, width } = self.open.pop().expect("an element ends after it starts");
        assert!(
            matches!(self.steps[index].as_data(), data!(MathmlStep::Start { tag: started, .. }) if *started == tag),
            "an element ends with the tag that started it"
        );
        let width = width + tag.end().len();
        self.steps.push(new!(MathmlStep::End { tag }));
        self.steps[index] = new!(MathmlStep::Start {
            tag,
            width,
            end: self.steps.len() - 1,
        });
        if let Some(parent) = self.open.last_mut() {
            parent.width += width;
        }
        Ok(())
    }

    fn token(&mut self, tag: MathmlTag, text: MathmlText<'_>) -> io::Result<()> {
        let mut markup = Vec::new();
        write_mathml_token(tag, text, &mut markup)?;
        self.leaf(markup);
        Ok(())
    }

    fn empty(&mut self, tag: MathmlTag) -> io::Result<()> {
        self.leaf(tag.start().as_bytes().to_vec());
        Ok(())
    }
}

/// The outline of one whole formula: the `<math>` element and all it holds.
#[invariant(
    steps.first().is_some_and(|first| matches!(
        first.as_data(),
        data!(MathmlStep::Start { tag: MathmlTag::Math, end, .. }) if *end + 1 == steps.len()
    )),
    "the math element holds the whole outline"
)]
#[expensive_invariant(
    steps.iter().enumerate().all(|(at, step)| match step.as_data() {
        data!(MathmlStep::Start { tag, end, .. }) => *end > at && steps.get(*end).is_some_and(|closing| {
            matches!(closing.as_data(), data!(MathmlStep::End { tag: closing }) if closing == tag)
        }),
        _ => true,
    }),
    "each start names the end of its own element"
)]
#[derive(Debug)]
struct MathmlOutline {
    steps: Vec<MathmlStep>,
}

impl MathmlOutline {
    #[requires(indent != Indentation::compact())]
    #[ensures(true)]
    fn write_indented(&self, indent: Indentation, output: &mut impl Write) -> io::Result<()> {
        let mut depth = 0usize;
        let mut at = 0;
        while let Some(step) = self.steps.get(at) {
            if matches!(step.as_data(), data!(MathmlStep::End { .. })) {
                depth -= 1;
            }
            if at > 0 {
                output.write_all(b"\n")?;
            }
            for _ in 0..depth * indent.spaces() {
                output.write_all(b" ")?;
            }
            at = match step.as_data() {
                // The math element is at 0, and it always breaks.
                data!(MathmlStep::Start { width, end, .. })
                    if at > 0 && *width <= MATHML_LINE_WIDTH =>
                {
                    self.write_compact(at, *end, output)?;
                    end + 1
                }
                data!(MathmlStep::Start { tag, .. }) => {
                    output.write_all(tag.start().as_bytes())?;
                    depth += 1;
                    at + 1
                }
                data!(MathmlStep::End { tag }) => {
                    output.write_all(tag.end().as_bytes())?;
                    at + 1
                }
                data!(MathmlStep::Leaf { markup }) => {
                    output.write_all(markup.as_bytes())?;
                    at + 1
                }
            };
        }
        Ok(())
    }

    /// The compact markup of the steps `first..=last`.
    #[requires(first <= last && last < self.steps.len())]
    #[ensures(true)]
    fn write_compact(&self, first: usize, last: usize, output: &mut impl Write) -> io::Result<()> {
        for step in &self.steps[first..=last] {
            match step.as_data() {
                data!(MathmlStep::Start { tag, .. }) => output.write_all(tag.start().as_bytes())?,
                data!(MathmlStep::End { tag }) => output.write_all(tag.end().as_bytes())?,
                data!(MathmlStep::Leaf { markup }) => output.write_all(markup.as_bytes())?,
            }
        }
        Ok(())
    }
}

/// The MathML writer. It maps the presentation events to elements of the
/// closed vocabulary of `MathmlTag`, and its sink decides the layout.
#[invariant(true)]
struct MathmlWriter<'s, S: MathmlSink> {
    sink: &'s mut S,
}

impl<S: MathmlSink> MathmlWriter<'_, S> {
    /// Open a row that starts with the fence `open`.
    #[requires(!open.is_empty())]
    #[ensures(true)]
    fn open_fence(&mut self, open: &str) -> io::Result<()> {
        self.sink.start(MathmlTag::Mrow)?;
        self.sink.token(MathmlTag::Mo, MathmlText::Plain(open))
    }

    /// Close a row with the fence `close`.
    #[requires(!close.is_empty())]
    #[ensures(true)]
    fn close_fence(&mut self, close: &str) -> io::Result<()> {
        self.sink.token(MathmlTag::Mo, MathmlText::Plain(close))?;
        self.sink.end(MathmlTag::Mrow)
    }
}

#[contract_trait]
impl<S: MathmlSink> PresentationWriter for MathmlWriter<'_, S> {
    fn root_index_first(&self) -> bool {
        false
    }

    fn open(&mut self, node: &MeksoExpr, slot: Slot) -> io::Result<()> {
        match slot {
            Slot::SumVariable => {
                self.sink.start(MathmlTag::Msub)?;
                self.sink
                    .token(MathmlTag::MoMovableLimits, MathmlText::Plain("∑"))?;
                self.sink.start(MathmlTag::Mrow)?;
            }
            Slot::SumRange => self.sink.token(MathmlTag::Mo, MathmlText::Plain("∈"))?,
            Slot::IntegralVariable => self.sink.token(
                MathmlTag::MiUpright,
                MathmlText::Plain(CalculusLetter::Differential.text()),
            )?,

            Slot::Denominator(FractionKind::Literal) => {
                self.sink.token(MathmlTag::Mo, MathmlText::Plain("/"))?
            }
            Slot::Operand(operator) => self.sink.token(
                MathmlTag::Mo,
                MathmlText::Plain(match operator {
                    HorizontalOperator::Add => "+",
                    HorizontalOperator::Subtract => "−",
                    HorizontalOperator::Multiply => "×",
                    HorizontalOperator::Ratio => "∶",
                }),
            )?,
            Slot::Argument { first: true } | Slot::NamedBody | Slot::LogArgument => {
                self.open_fence("(")?
            }
            Slot::Argument { first: false } | Slot::Element { first: false } => {
                self.sink.token(MathmlTag::Mo, MathmlText::Plain(","))?
            }
            Slot::PostfixRight | Slot::PostfixOperator => self.sink.empty(MathmlTag::Mspace)?,
            // The quarter-em space that the old row held before its
            // operator and its right operand.
            Slot::NamedOperator | Slot::NamedRight => self.sink.empty(MathmlTag::Mspace)?,
            _ => {}
        }
        match node.as_data() {
            data!(MeksoExpr::Numeral { text, .. }) => {
                self.sink.token(MathmlTag::Mn, MathmlText::Plain(text))
            }
            data!(MeksoExpr::Identifier { name, upright, .. }) => self.sink.token(
                if *upright {
                    MathmlTag::MiUpright
                } else {
                    MathmlTag::Mi
                },
                MathmlText::Plain(&name.mathml_text()),
            ),
            data!(MeksoExpr::Literal { parts, .. }) => {
                self.sink.token(MathmlTag::Mtext, MathmlText::Words(parts))
            }
            data!(MeksoExpr::Operator { text, .. }) => {
                self.sink.token(MathmlTag::Mo, MathmlText::Plain(text))
            }
            data!(MeksoExpr::Space) => self.sink.empty(MathmlTag::Mspace),
            data!(MeksoExpr::Group {
                kind: GroupKind::LinearParentheses,
                ..
            }) => self.sink.start(MathmlTag::Mrow),
            data!(MeksoExpr::Group { kind, .. }) => self.open_fence(match kind {
                GroupKind::Parentheses => "(",
                GroupKind::Brackets => "[",
                GroupKind::LinearParentheses => unreachable!(),
            }),
            data!(MeksoExpr::Signed { sign, .. }) => self.open_fence(match sign {
                MeksoNumberSign::Positive => "+",
                MeksoNumberSign::Negative => "−",
            }),
            data!(MeksoExpr::Prefix { operator, .. }) => self.open_fence(match operator {
                MeksoPrefix::Approximate => "≈",
                MeksoPrefix::AtMost => "≤",
                MeksoPrefix::AtLeast => "≥",
                MeksoPrefix::LessThan => "<",
                MeksoPrefix::GreaterThan => ">",
            }),
            data!(MeksoExpr::Calculus {
                kind,
                parameter,
                ..
            }) => {
                self.sink.start(MathmlTag::Mrow)?;
                if *kind == CalculusKind::Derivative && parameter.is_some() {
                    self.sink.start(MathmlTag::Msup)?;
                }
                self.sink.start(MathmlTag::Msub)?;
                match kind {
                    CalculusKind::Integral => {
                        self.sink.token(MathmlTag::Mo, MathmlText::Plain("∫"))
                    }
                    CalculusKind::Derivative => self.sink.token(
                        MathmlTag::MiUpright,
                        MathmlText::Plain(CalculusLetter::Derivative.text()),
                    ),
                }
            }
            data!(MeksoExpr::StandardFunction {
                kind,
                arguments,
                ..
            }) => {
                self.sink.start(MathmlTag::Mrow)?;
                match kind {
                    StandardFunction::Logarithm => {
                        if arguments.len() == 2 {
                            self.sink.start(MathmlTag::Msub)?;
                        }
                        self.sink
                            .token(MathmlTag::MiUpright, MathmlText::Plain("log"))
                    }
                    StandardFunction::Factorial => Ok(()),
                    StandardFunction::AbsoluteValue => {
                        self.sink.token(MathmlTag::Mo, MathmlText::Plain("|"))
                    }
                }
            }
            data!(MeksoExpr::Vector { .. }) => self.open_fence("["),
            data!(MeksoExpr::Fraction {
                kind: FractionKind::Division,
                ..
            }) => self.sink.start(MathmlTag::Mfrac),
            data!(MeksoExpr::Fraction {
                kind: FractionKind::Literal,
                ..
            }) => self.sink.start(MathmlTag::Mrow),
            data!(MeksoExpr::Power { .. }) => self.sink.start(MathmlTag::Msup),
            data!(MeksoExpr::Root { index, .. }) => self.sink.start(if index.is_some() {
                MathmlTag::Mroot
            } else {
                MathmlTag::Msqrt
            }),
            data!(MeksoExpr::Index { .. }) => self.sink.start(MathmlTag::Msub),
            data!(MeksoExpr::Row { .. })
            | data!(MeksoExpr::Chain { .. })
            | data!(MeksoExpr::Repeat { .. })
            | data!(MeksoExpr::Call { .. })
            | data!(MeksoExpr::Postfix { .. })
            | data!(MeksoExpr::Sum { .. })
            | data!(MeksoExpr::Interval { .. })
            | data!(MeksoExpr::NamedInfix { .. })
            | data!(MeksoExpr::NamedGroup { .. }) => self.sink.start(MathmlTag::Mrow),
        }
    }

    fn close(&mut self, node: &MeksoExpr, slot: Slot) -> io::Result<()> {
        match node.as_data() {
            data!(MeksoExpr::Numeral { .. })
            | data!(MeksoExpr::Identifier { .. })
            | data!(MeksoExpr::Literal { .. })
            | data!(MeksoExpr::Operator { .. })
            | data!(MeksoExpr::Space) => {}
            data!(MeksoExpr::Group {
                kind: GroupKind::LinearParentheses,
                ..
            }) => self.sink.end(MathmlTag::Mrow)?,
            data!(MeksoExpr::Group { kind, .. }) => self.close_fence(match kind {
                GroupKind::Parentheses => ")",
                GroupKind::Brackets => "]",
                GroupKind::LinearParentheses => unreachable!(),
            })?,
            data!(MeksoExpr::StandardFunction { kind, .. }) => {
                match kind {
                    StandardFunction::Logarithm => {}
                    StandardFunction::Factorial => {
                        self.sink.token(MathmlTag::Mo, MathmlText::Plain("!"))?
                    }
                    StandardFunction::AbsoluteValue => {
                        self.sink.token(MathmlTag::Mo, MathmlText::Plain("|"))?
                    }
                }
                self.sink.end(MathmlTag::Mrow)?;
            }
            data!(MeksoExpr::Vector { .. }) => self.close_fence("]")?,
            // The arguments sit in a fenced row inside the row of the call.
            data!(MeksoExpr::Call { .. }) => {
                self.close_fence(")")?;
                self.sink.end(MathmlTag::Mrow)?
            }
            data!(MeksoExpr::Fraction {
                kind: FractionKind::Division,
                ..
            }) => self.sink.end(MathmlTag::Mfrac)?,
            data!(MeksoExpr::Fraction {
                kind: FractionKind::Literal,
                ..
            }) => self.sink.end(MathmlTag::Mrow)?,
            data!(MeksoExpr::Power { .. }) => self.sink.end(MathmlTag::Msup)?,
            data!(MeksoExpr::Root { index, .. }) => self.sink.end(if index.is_some() {
                MathmlTag::Mroot
            } else {
                MathmlTag::Msqrt
            })?,
            data!(MeksoExpr::Index { .. }) => self.sink.end(MathmlTag::Msub)?,
            data!(MeksoExpr::Repeat { period, .. }) => {
                self.sink.start(MathmlTag::Mover)?;
                self.sink.token(MathmlTag::Mn, MathmlText::Plain(period))?;
                self.sink
                    .token(MathmlTag::MoStretchy, MathmlText::Plain("¯"))?;
                self.sink.end(MathmlTag::Mover)?;
                self.sink.end(MathmlTag::Mrow)?
            }
            data!(MeksoExpr::Row { .. })
            | data!(MeksoExpr::Signed { .. })
            | data!(MeksoExpr::Prefix { .. })
            | data!(MeksoExpr::Chain { .. })
            | data!(MeksoExpr::Postfix { .. })
            | data!(MeksoExpr::Sum { .. })
            | data!(MeksoExpr::Calculus { .. })
            | data!(MeksoExpr::Interval { .. })
            | data!(MeksoExpr::NamedInfix { .. })
            | data!(MeksoExpr::NamedGroup { .. }) => self.sink.end(MathmlTag::Mrow)?,
        }
        match slot {
            Slot::SumRange => {
                self.sink.end(MathmlTag::Mrow)?;
                self.sink.end(MathmlTag::Msub)
            }
            Slot::IntegralRange | Slot::DerivativeVariable => self.sink.end(MathmlTag::Msub),
            Slot::DerivativeOrder => self.sink.end(MathmlTag::Msup),
            Slot::NamedBody | Slot::LogArgument => self.close_fence(")"),
            Slot::LogBase => self.sink.end(MathmlTag::Msub),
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
    let mut position = GithubLinePosition::DOCUMENT_START;
    let mut pending = GithubTextBuffer::default();
    for run in &document.runs {
        match run.as_data() {
            data!(MeksoRun::Plain { occurrences }) => {
                for leaf in occurrences.iter().flat_map(|occurrence| &occurrence.leaves) {
                    if spacing.before_leaf(&leaf.text) {
                        pending.push(" ");
                    }
                    pending.push(&crate::styled::escape_terminal_controls(&leaf.text));
                }
            }
            data!(MeksoRun::Formula {
                original,
                expression
            }) => {
                let mut text = String::new();
                pending
                    .flush(&mut text, &mut position)
                    .map_err(io::Error::other)?;
                output.write_all(text.as_bytes())?;
                if spacing.before_formula(original) {
                    output.write_all(b" ")?;
                }
                write_markdown_math_with_ascii(expression, MathPlacement::Inline, ascii, output)?;
                position = GithubLinePosition::AFTER_TEXT;
            }
        }
    }
    let mut text = String::new();
    pending
        .flush(&mut text, &mut position)
        .map_err(io::Error::other)?;
    output.write_all(text.as_bytes())?;
    Ok(())
}

/// Writes `text` as literal GitHub text. A C0 control other than a line
/// ending or a tab is written as `\u{…}` first, as in the other text
/// outputs, so the GitHub escaper sees the text that the output holds.
#[requires(true)]
#[ensures(ret.is_err() || text.is_empty() || position.at_line_start == text.ends_with(['\n', '\r']))]
fn write_markdown_prose(
    text: &str,
    output: &mut impl Write,
    position: &mut GithubLinePosition,
) -> io::Result<()> {
    let text = crate::styled::escape_terminal_controls(text);
    let mut markdown = String::new();
    write_github_text(&mut markdown, &text, position).map_err(io::Error::other)?;
    output.write_all(markdown.as_bytes())
}

#[requires(true)]
#[ensures(true)]
pub fn append_mekso_markdown_prose(text: &str, output: &mut impl Write) -> io::Result<()> {
    let mut position = GithubLinePosition::DOCUMENT_START;
    write_markdown_prose(text, output, &mut position)
}

/// Writes `document` as an HTML fragment: the words as text and each formula
/// as one `<math>` element, laid out with `indent` as `write_inline_mathml`
/// lays it out. The spaces between words and formulas are those of the
/// Markdown output.
#[requires(true)]
#[ensures(true)]
pub fn append_mekso_mathml(
    document: &MeksoDocument,
    indent: Indentation,
    output: &mut impl Write,
) -> io::Result<()> {
    let mut spacing = PlainSpacing::default();
    for run in &document.runs {
        match run.as_data() {
            data!(MeksoRun::Plain { occurrences }) => {
                for leaf in occurrences.iter().flat_map(|occurrence| &occurrence.leaves) {
                    if spacing.before_leaf(&leaf.text) {
                        output.write_all(b" ")?;
                    }
                    append_mekso_html_prose(&leaf.text, output)?;
                }
            }
            data!(MeksoRun::Formula {
                original,
                expression
            }) => {
                if spacing.before_formula(original) {
                    output.write_all(b" ")?;
                }
                write_inline_mathml(expression, indent, output)?;
            }
        }
    }
    Ok(())
}

/// Writes `text` as HTML text. A C0 control other than a line ending or a
/// tab is written as `\u{…}` first, as in the other text outputs. Then `&`,
/// `<` and `>` become character references, so the text can stand next to
/// MathML markup in one HTML fragment.
#[requires(true)]
#[ensures(true)]
pub fn append_mekso_html_prose(text: &str, output: &mut impl Write) -> io::Result<()> {
    write_xml_text(&crate::styled::escape_terminal_controls(text), output)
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

#[requires(true)]
#[ensures(true)]
fn write_linear_name(name: &Name, upright: bool, output: &mut impl Write) -> io::Result<()> {
    use unicode_normalization::UnicodeNormalization;
    let italic =
        !upright && name.rest.is_empty() && matches!(name.first.as_data(), LetterData::Single(_));
    name.visit_display(|item| match item {
        Item::StartHebrew | Item::EndHebrew => write!(output, "\u{200e}"),
        Item::Digit(d) => write!(output, "{d}"),
        Item::Letter { base, .. } if italic => write!(
            output,
            "{}",
            crate::unicode_math::mathematical_italic_character(base.glyph())
        ),
        Item::Letter { base, marks } => {
            for c in std::iter::once(base.glyph())
                .chain(marks.iter().map(|m| m.glyph()))
                .nfc()
            {
                write!(output, "{c}")?;
            }
            Ok(())
        }
    })
}

/// Whether a linear slot holds a digit string that becomes Unicode
/// superscript or subscript digits.
#[requires(true)]
#[ensures(ret -> matches!(slot, Slot::Exponent | Slot::Index(_) | Slot::LogBase | Slot::DerivativeOrder))]
fn linear_script_digits(node: &MeksoExpr, slot: Slot) -> bool {
    matches!(
        slot,
        Slot::Exponent | Slot::Index(_) | Slot::LogBase | Slot::DerivativeOrder
    ) && is_unsigned_decimal(node)
}

/// Whether a node needs parentheses in its linear slot. Linear text reads
/// left to right: `2 × 3 ÷ 4` means (2 × 3) ÷ 4. So a fraction after `×`, a
/// script that is not a digit string, a sum on either side of a fraction, a
/// chain after its operator, and any chain around a literal `/` keep their
/// grouping with parentheses (§3). Root, named-infix and ratio operands
/// fence any expression without its own clear boundary. A group already
/// separates its contents, so it never takes another pair.
#[requires(true)]
#[ensures(ret -> matches!(slot, Slot::Operand(_) | Slot::Exponent | Slot::Index(_) | Slot::LogBase | Slot::Numerator(_) | Slot::Denominator(_) | Slot::NamedLeft | Slot::NamedRight | Slot::RatioFirst | Slot::First | Slot::Radicand { .. } | Slot::RootIndex))]
fn linear_fence(node: &MeksoExpr, slot: Slot) -> bool {
    match (slot, node.as_data()) {
        (
            Slot::First
            | Slot::Operand(_)
            | Slot::NamedLeft
            | Slot::NamedRight
            | Slot::RatioFirst
            | Slot::Numerator(_)
            | Slot::Denominator(_),
            data!(MeksoExpr::Root { index: Some(_), .. }),
        ) => true,
        (
            Slot::Radicand { indexed: true }
            | Slot::RootIndex
            | Slot::NamedLeft
            | Slot::NamedRight
            | Slot::RatioFirst
            | Slot::Operand(HorizontalOperator::Ratio),
            _,
        ) => super::model::infix_operand_needs_fence(node),
        (Slot::Operand(HorizontalOperator::Multiply), data!(MeksoExpr::Fraction { .. })) => true,
        (
            Slot::Numerator(FractionKind::Division) | Slot::Denominator(FractionKind::Division),
            data!(MeksoExpr::Interval { .. }) | data!(MeksoExpr::NamedInfix { .. }),
        ) => true,
        // A pair of parentheses around a script, such as a VEI group, already
        // delimits it (§3).
        (
            Slot::Exponent | Slot::Index(_) | Slot::LogBase,
            data!(MeksoExpr::Group {
                kind: GroupKind::Parentheses | GroupKind::LinearParentheses,
                ..
            }),
        ) => false,
        (Slot::Exponent | Slot::Index(_) | Slot::LogBase, _) => !is_unsigned_decimal(node),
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
            Slot::SumVariable => output.write_all("∑_(".as_bytes())?,
            Slot::SumRange => output.write_all(" ∈ ".as_bytes())?,
            Slot::IntegralRange | Slot::DerivativeVariable => output.write_all(b"_(")?,
            Slot::IntegralVariable => write!(output, " {}", CalculusLetter::Differential.text())?,
            Slot::DerivativeOrder if !linear_script_digits(node, slot) => {
                output.write_all(b"^(")?
            }

            Slot::Denominator(FractionKind::Literal) => output.write_all(b"/")?,
            Slot::Denominator(FractionKind::Division) => output.write_all(" ÷ ".as_bytes())?,
            Slot::Exponent if !linear_script_digits(node, slot) => output.write_all(b"^")?,
            Slot::Index(_) | Slot::LogBase if !linear_script_digits(node, slot) => {
                output.write_all(b"_")?
            }
            Slot::LogArgument => output.write_all(b"(")?,
            Slot::RootIndex => output.write_all(b" fe'a ")?,
            Slot::Argument { first: false } | Slot::Element { first: false } => {
                output.write_all(b", ")?
            }
            Slot::Argument { first: true } | Slot::NamedBody => output.write_all(b"(")?,
            Slot::PostfixRight | Slot::PostfixOperator => output.write_all(b" ")?,
            // The space that the old row held before its operator and its
            // right operand. It comes before any fence of the right operand.
            Slot::NamedOperator | Slot::NamedRight => output.write_all(b" ")?,
            _ => {}
        }
        if linear_fence(node, slot) {
            output.write_all(b"(")?;
        }
        match node.as_data() {
            data!(MeksoExpr::Numeral { text, .. }) if linear_script_digits(node, slot) => {
                let superscript = matches!(slot, Slot::Exponent | Slot::DerivativeOrder);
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
            data!(MeksoExpr::Identifier { name, upright, .. }) => {
                write_linear_name(name, *upright, output)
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
                GroupKind::Parentheses | GroupKind::LinearParentheses => b"(",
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
                "".as_bytes()
            } else {
                "√(".as_bytes()
            }),
            data!(MeksoExpr::Calculus { kind, .. }) => output.write_all(match kind {
                CalculusKind::Integral => "∫".as_bytes(),
                CalculusKind::Derivative => CalculusLetter::Derivative.text().as_bytes(),
            }),
            data!(MeksoExpr::StandardFunction { kind, .. }) => output.write_all(match kind {
                StandardFunction::Logarithm => b"log".as_slice(),
                StandardFunction::Factorial => b"",
                StandardFunction::AbsoluteValue => b"|",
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
            | data!(MeksoExpr::Sum { .. })
            | data!(MeksoExpr::Interval { .. })
            | data!(MeksoExpr::NamedInfix { .. })
            | data!(MeksoExpr::NamedGroup { .. }) => Ok(()),
        }
    }

    fn close(&mut self, node: &MeksoExpr, slot: Slot) -> io::Result<()> {
        let output = &mut *self.output;
        match node.as_data() {
            data!(MeksoExpr::Group {
                kind: GroupKind::Parentheses | GroupKind::LinearParentheses,
                ..
            })
            | data!(MeksoExpr::Root { index: None, .. })
            | data!(MeksoExpr::Call { .. }) => output.write_all(b")")?,
            data!(MeksoExpr::Group {
                kind: GroupKind::Brackets,
                ..
            })
            | data!(MeksoExpr::Vector { .. }) => output.write_all(b"]")?,
            data!(MeksoExpr::StandardFunction { kind, .. }) => output.write_all(match kind {
                StandardFunction::Logarithm => b"".as_slice(),
                StandardFunction::Factorial => b"!",
                StandardFunction::AbsoluteValue => b"|",
            })?,
            data!(MeksoExpr::Repeat { period, .. }) => write!(output, "({period})")?,
            _ => {}
        }
        if linear_fence(node, slot) {
            output.write_all(b")")?;
        }
        match slot {
            Slot::IntegralRange | Slot::DerivativeVariable => output.write_all(b")"),
            Slot::DerivativeOrder if !linear_script_digits(node, slot) => output.write_all(b")"),
            Slot::SumRange | Slot::NamedBody | Slot::LogArgument => output.write_all(b")"),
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
pub(super) mod tests {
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
    pub(crate) fn identifier(text: &str, at: usize) -> MeksoExpr {
        let mut letters = text.chars().map(|c| {
            let base = match c {
                'ℵ' => Base::Aleph,
                'a' => Base::Latin(Latin::A),
                'b' => Base::Latin(Latin::B),
                'f' => Base::Latin(Latin::F),
                'x' => Base::Latin(Latin::X),
                'y' => Base::Latin(Latin::Y),
                'α' | 'Α' => Base::Greek(Greek::Alpha),
                'β' | 'Β' => Base::Greek(Greek::Beta),
                'γ' | 'Γ' => Base::Greek(Greek::Gamma),
                'δ' | 'Δ' => Base::Greek(Greek::Delta),
                'ε' | 'Ε' => Base::Greek(Greek::Epsilon),
                'ζ' | 'Ζ' => Base::Greek(Greek::Zeta),
                'η' | 'Η' => Base::Greek(Greek::Eta),
                'θ' | 'Θ' => Base::Greek(Greek::Theta),
                'ι' | 'Ι' => Base::Greek(Greek::Iota),
                'κ' | 'Κ' => Base::Greek(Greek::Kappa),
                'λ' | 'Λ' => Base::Greek(Greek::Lambda),
                'μ' | 'Μ' => Base::Greek(Greek::Mu),
                'ν' | 'Ν' => Base::Greek(Greek::Nu),
                'ξ' | 'Ξ' => Base::Greek(Greek::Xi),
                'ο' | 'Ο' => Base::Greek(Greek::Omicron),
                'π' | 'Π' => Base::Greek(Greek::Pi),
                'ρ' | 'Ρ' => Base::Greek(Greek::Rho),
                'σ' | 'Σ' => Base::Greek(Greek::Sigma),
                'τ' | 'Τ' => Base::Greek(Greek::Tau),
                'υ' | 'Υ' => Base::Greek(Greek::Upsilon),
                'φ' | 'Φ' => Base::Greek(Greek::Phi),
                'χ' | 'Χ' => Base::Greek(Greek::Chi),
                'ψ' | 'Ψ' => Base::Greek(Greek::Psi),
                'ω' | 'Ω' => Base::Greek(Greek::Omega),
                _ => panic!("unexpected test letter {c}"),
            };
            new!(Letter::Single(Cased::simple(base, c.is_uppercase())))
        });
        new!(MeksoExpr::Identifier {
            name: new!(Name {
                first: letters.next().unwrap(),
                rest: letters.map(|l| new!(Continuation::Letter(l))).collect(),
                spelling: vec![text.to_owned()]
            }),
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
    fn division(numerator: MeksoExpr, denominator: MeksoExpr) -> MeksoExpr {
        let words = between(&numerator, &denominator);
        new!(MeksoExpr::Fraction {
            kind: FractionKind::Division,
            numerator: Box::new(numerator),
            denominator: Box::new(denominator),
            words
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
        write_inline_mathml(expression, Indentation::compact(), &mut output)
            .expect("MathML writer");
        String::from_utf8(output).expect("UTF-8")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn writes_exact_display_math_delimiters() {
        let expression = fraction(numeral("2", 0), numeral("7", 2));
        let mut output = Vec::new();
        write_markdown_math(&expression, MathPlacement::Display, &mut output).expect("display");
        assert_eq!(output, b"$$\n2/7\n$$\n\n");
    }

    /// Markdown prose goes through the shared GitHub escaper. A terminal
    /// control is written as `\u{…}` first, so the escaper also protects
    /// the backslash of that form.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn markdown_prose_escapes_controls_and_markup() {
        let mut output = Vec::new();
        append_mekso_markdown_prose("a\u{1b}[31m <b> & c\n# d", &mut output).expect("prose");
        assert_eq!(
            String::from_utf8(output).expect("UTF-8"),
            "a\\\\u{1b}\\[31m \\<b\\> \\& c\n\\# d"
        );
    }

    /// Inline math takes GitHub's backtick form. A literal with a backtick
    /// cannot use that form, so the writer reports an error and writes
    /// nothing, not a broken formula.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn writes_inline_math_in_the_backtick_form_or_refuses_a_backtick() {
        let expression = fraction(numeral("2", 0), numeral("7", 2));
        let mut output = Vec::new();
        write_markdown_math(&expression, MathPlacement::Inline, &mut output).expect("inline");
        assert_eq!(output, b"$`2/7`$");
        for placement in [MathPlacement::Inline, MathPlacement::Display] {
            let mut output = Vec::new();
            let error = write_markdown_math(&literal(&["a`b"], 0), placement, &mut output)
                .expect_err("a backtick in a literal is an error");
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert!(output.is_empty());
        }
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
    fn infix_word_operands_have_boundaries_on_both_sides() {
        for (make, shown) in [
            (0, "1"),
            (1, "(−1)"),
            (2, "(<1)"),
            (3, "(1/2)"),
            (4, "(1 + 2)"),
            (5, "(re ka'o ci)"),
            (6, "(1)"),
            (7, "1²"),
            (8, "1₂"),
            (9, "√(1)"),
            (10, "(1 fe'a 2)"),
            (11, "𝑓(1)"),
            (12, "[1]"),
            (13, "𝑥"),
            (14, "tu'o"),
            (15, "(1 bi'i 2)"),
            (16, "(1 2)"),
            (17, "(1 ju'u 2)"),
            (18, "(.(3))"),
            (19, "(na'u(1))"),
            (20, "(1 2 su'i)"),
            (21, "(∑_(𝑥 ∈ 𝑦)(1))"),
            (22, "∞"),
        ] {
            let value = |at| match make {
                0 => numeral("1", at),
                1 => new!(MeksoExpr::Signed {
                    sign: MeksoNumberSign::Negative,
                    body: Box::new(numeral("1", at + 1)),
                    words: words(at, at + 2)
                }),
                2 => new!(MeksoExpr::Prefix {
                    operator: MeksoPrefix::LessThan,
                    body: Box::new(numeral("1", at + 1)),
                    words: words(at, at + 2)
                }),
                3 => fraction(numeral("1", at), numeral("2", at + 2)),
                4 => chain(
                    numeral("1", at),
                    HorizontalOperator::Add,
                    numeral("2", at + 2),
                ),
                5 => literal(&["re", "ka'o", "ci"], at),
                6 => group(numeral("1", at)),
                7 => power(numeral("1", at), numeral("2", at + 2)),
                8 => index(numeral("1", at), numeral("2", at + 2)),
                9 => root(numeral("1", at), None),
                10 => root(numeral("1", at), Some(numeral("2", at + 2))),
                11 => call(identifier("f", at), vec![numeral("1", at + 1)]),
                12 => vector(vec![numeral("1", at)]),
                13 => identifier("x", at),
                14 => literal(&["tu'o"], at),
                15 => new!(MeksoExpr::Interval {
                    left: Box::new(numeral("1", at)),
                    operator: Box::new(literal(&["bi'i"], at + 1)),
                    right: Box::new(numeral("2", at + 2)),
                    words: words(at, at + 3)
                }),
                16 => new!(MeksoExpr::Row {
                    items: vec![
                        numeral("1", at),
                        new!(MeksoExpr::Space),
                        numeral("2", at + 1)
                    ],
                    words: words(at, at + 2)
                }),
                17 => new!(MeksoExpr::NamedInfix {
                    left: Box::new(numeral("1", at)),
                    operator: Box::new(literal(&["ju'u"], at + 1)),
                    right: Box::new(numeral("2", at + 2)),
                    words: words(at, at + 3)
                }),
                18 => repeat("3", at),
                19 => new!(MeksoExpr::NamedGroup {
                    introducer: Box::new(literal(&["na'u"], at)),
                    body: Box::new(numeral("1", at + 1)),
                    words: words(at, at + 2)
                }),
                20 => new!(MeksoExpr::Postfix {
                    left: Box::new(numeral("1", at)),
                    right: Box::new(numeral("2", at + 1)),
                    operator: Box::new(literal(&["su'i"], at + 2)),
                    words: words(at, at + 3)
                }),
                21 => new!(MeksoExpr::Sum {
                    body: Box::new(group(numeral("1", at + 1))),
                    variable: Box::new(identifier("x", at + 2)),
                    range: Box::new(identifier("y", at + 3)),
                    words: words(at, at + 4)
                }),
                22 => new!(MeksoExpr::Operator {
                    text: "∞".to_owned(),
                    words: words(at, at + 1)
                }),
                _ => unreachable!(),
            };
            for slot in [
                Slot::Radicand { indexed: true },
                Slot::RootIndex,
                Slot::NamedLeft,
                Slot::NamedRight,
                Slot::RatioFirst,
                Slot::Operand(HorizontalOperator::Ratio),
            ] {
                assert_eq!(
                    linear_fence(&value(0), slot),
                    shown.starts_with('(') && make != 6,
                    "case {make}, {slot:?}"
                );
            }
            for (expr, expected) in [
                (
                    root(value(0), Some(numeral("3", 10))),
                    format!("{shown} fe'a 3"),
                ),
                (
                    root(numeral("3", 0), Some(value(10))),
                    format!("3 fe'a {shown}"),
                ),
            ] {
                let mut output = Vec::new();
                write_mekso_linear(&expr, &mut output).unwrap();
                assert_eq!(String::from_utf8(output).unwrap(), expected, "case {make}");
            }
        }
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
    fn greek_identifier_formats() {
        for (text, expected) in [
            ("α", "\\alpha"),
            ("β", "\\beta"),
            ("γ", "\\gamma"),
            ("δ", "\\delta"),
            ("ε", "\\epsilon"),
            ("ζ", "\\zeta"),
            ("η", "\\eta"),
            ("θ", "\\theta"),
            ("ι", "\\iota"),
            ("κ", "\\kappa"),
            ("λ", "\\lambda"),
            ("μ", "\\mu"),
            ("ν", "\\nu"),
            ("ξ", "\\xi"),
            ("ο", "o"),
            ("π", "\\pi"),
            ("ρ", "\\rho"),
            ("σ", "\\sigma"),
            ("τ", "\\tau"),
            ("υ", "\\upsilon"),
            ("φ", "\\varphi"),
            ("χ", "\\chi"),
            ("ψ", "\\psi"),
            ("ω", "\\omega"),
            ("Α", "A"),
            ("Β", "B"),
            ("Γ", "\\Gamma"),
            ("Δ", "\\Delta"),
            ("Ε", "E"),
            ("Ζ", "Z"),
            ("Η", "H"),
            ("Θ", "\\Theta"),
            ("Ι", "I"),
            ("Κ", "K"),
            ("Λ", "\\Lambda"),
            ("Μ", "M"),
            ("Ν", "N"),
            ("Ξ", "\\Xi"),
            ("Ο", "O"),
            ("Π", "\\Pi"),
            ("Ρ", "P"),
            ("Σ", "\\Sigma"),
            ("Τ", "T"),
            ("Υ", "\\Upsilon"),
            ("Φ", "\\Phi"),
            ("Χ", "X"),
            ("Ψ", "\\Psi"),
            ("Ω", "\\Omega"),
        ] {
            let mut output = Vec::new();
            write_tex_body_with_ascii(&identifier(text, 0), true, &mut output).unwrap();
            assert_eq!(output, expected.as_bytes(), "{text}");
        }
        let expression = identifier("αb", 0);
        let mut output = Vec::new();
        write_tex_body_with_ascii(&expression, true, &mut output).unwrap();
        assert_eq!(output, b"\\mathrm{{\\alpha}b}");
        output.clear();
        write_inline_mathml(&expression, Indentation::compact(), &mut output).unwrap();
        assert!(String::from_utf8(output).unwrap().contains("<mi>αb</mi>"));
        let mut output = Vec::new();
        write_mekso_linear(&expression, &mut output).unwrap();
        assert_eq!(output, "αb".as_bytes());
        let json = serde_json::to_string(&expression).unwrap();
        assert_eq!(
            serde_json::from_str::<MeksoExpr>(&json).unwrap(),
            expression
        );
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
        assert_eq!(tex(&group(half(0))), "(1/2)");
        assert_eq!(tex(&group(repeat("123", 0))), "(.\\overline{123})");
        assert_eq!(
            tex(&group(root(identifier("x", 0), None))),
            "\\left(\\sqrt{x}\\right)"
        );
        assert_eq!(
            tex(&group(root(identifier("x", 0), Some(numeral("3", 2))))),
            "\\left(\\sqrt[3]{x}\\right)"
        );
        assert_eq!(tex(&group(group(half(0)))), "((1/2))");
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
            "f((x),1/2)"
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
            "mi ni'o\n$`2`$\nmi du $`2`$ $`3`$"
        );
        let mut linear = Vec::new();
        append_mekso_linear(&document, &mut linear).expect("linear");
        assert_eq!(
            String::from_utf8(linear).expect("UTF-8"),
            "mi ni'o\n2\nmi du 2 3"
        );
    }

    /// Check the MathML of `expression` with each indentation width against
    /// its compact MathML. Each line holds whole elements, so its text
    /// starts and ends a tag: escaped text has no angle brackets, and a
    /// break inside a token would leave a line that starts or ends with
    /// text. Without the indents and line breaks the lines are the compact
    /// markup. A line wider than the limit holds one token or empty element,
    /// and an element that takes several lines is wider than the limit.
    #[requires(true)]
    #[ensures(true)]
    pub(in crate::mekso) fn assert_indented_mathml(expression: &MeksoExpr) {
        let compact = mathml_with(expression, Indentation::compact());
        assert!(!compact.contains('\n'), "{compact}");
        for spaces in 1..=Indentation::MAX_SPACES {
            let indent = Indentation::try_from(spaces).expect("bounded indentation");
            let indented = mathml_with(expression, indent);
            Document::parse(&indented).expect("valid indented MathML");
            let lines = indented
                .split('\n')
                .map(|line| {
                    let text = line.trim_start_matches(' ');
                    let width = line.len() - text.len();
                    assert_eq!(width % spaces, 0, "{spaces} spaces per level: {indented}");
                    assert!(
                        text.starts_with('<') && text.ends_with('>'),
                        "{text:?} in {indented}"
                    );
                    (width / spaces, text)
                })
                .collect::<Vec<_>>();
            assert_eq!(
                lines.first(),
                Some(&(0, MathmlTag::Math.start())),
                "{indented}"
            );
            assert_eq!(lines.last(), Some(&(0, "</math>")), "{indented}");
            assert_eq!(
                lines.iter().map(|(_, text)| *text).collect::<String>(),
                compact
            );
            for (at, (depth, text)) in lines.iter().enumerate() {
                let tags = text.matches('<').count();
                if text.chars().count() > MATHML_LINE_WIDTH && at > 0 && at + 1 < lines.len() {
                    assert!(
                        tags <= 2 && !text.starts_with("</"),
                        "{text:?} in {indented}"
                    );
                }
                // A start tag alone on its line: its element ends on the
                // next line at the same depth, and it is wider than the
                // limit.
                if at > 0 && tags == 1 && !text.starts_with("</") && !text.ends_with("/>") {
                    let end = at
                        + lines[at..]
                            .iter()
                            .position(|(other, closing)| {
                                other == depth && closing.starts_with("</")
                            })
                            .expect("the element ends");
                    let width = lines[at..=end]
                        .iter()
                        .map(|(_, text)| text.chars().count())
                        .sum::<usize>();
                    assert!(width > MATHML_LINE_WIDTH, "{text:?} in {indented}");
                }
            }
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn mathml_with(expression: &MeksoExpr, indent: Indentation) -> String {
        let mut output = Vec::new();
        write_inline_mathml(expression, indent, &mut output).expect("MathML writer");
        String::from_utf8(output).expect("UTF-8")
    }

    /// The MathML of `expression` with the default indentation, two spaces.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn indented_mathml(expression: &MeksoExpr) -> String {
        assert_indented_mathml(expression);
        mathml_with(expression, Indentation::default())
    }

    /// An element that fits in 56 characters stays on one line, a wider one
    /// takes a line for each tag and child, and the math element always
    /// takes lines of its own.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn indents_mathml_by_element_width() {
        let product = chain(
            identifier("a", 2),
            HorizontalOperator::Multiply,
            identifier("b", 4),
        );
        let expression = chain(
            power(identifier("x", 0), numeral("2", 1)),
            HorizontalOperator::Add,
            division(product, numeral("1234567890", 6)),
        );
        assert_eq!(
            indented_mathml(&expression),
            concat!(
                "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">\n",
                "  <mrow>\n",
                "    <msup><mi>x</mi><mn>2</mn></msup>\n",
                "    <mo>+</mo>\n",
                "    <mfrac>\n",
                "      <mrow><mi>a</mi><mo>×</mo><mi>b</mi></mrow>\n",
                "      <mn>1234567890</mn>\n",
                "    </mfrac>\n",
                "  </mrow>\n",
                "</math>",
            )
        );
        assert_eq!(
            indented_mathml(&numeral("12", 0)),
            concat!(
                "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">\n",
                "  <mn>12</mn>\n",
                "</math>",
            )
        );
    }

    /// Width 0 is the compact markup of the formula in the line, and any
    /// other width only changes the spaces before each line.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn indents_mathml_by_the_given_width() {
        let product = chain(
            identifier("a", 2),
            HorizontalOperator::Multiply,
            identifier("b", 4),
        );
        let expression = chain(
            power(identifier("x", 0), numeral("2", 1)),
            HorizontalOperator::Add,
            division(product, numeral("1234567890", 6)),
        );
        assert_eq!(
            mathml_with(&expression, Indentation::compact()),
            concat!(
                "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">",
                "<mrow><msup><mi>x</mi><mn>2</mn></msup><mo>+</mo><mfrac>",
                "<mrow><mi>a</mi><mo>×</mo><mi>b</mi></mrow><mn>1234567890</mn>",
                "</mfrac></mrow></math>",
            )
        );
        assert_eq!(
            mathml_with(
                &expression,
                Indentation::try_from(3).expect("bounded indentation")
            ),
            concat!(
                "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">\n",
                "   <mrow>\n",
                "      <msup><mi>x</mi><mn>2</mn></msup>\n",
                "      <mo>+</mo>\n",
                "      <mfrac>\n",
                "         <mrow><mi>a</mi><mo>×</mo><mi>b</mi></mrow>\n",
                "         <mn>1234567890</mn>\n",
                "      </mfrac>\n",
                "   </mrow>\n",
                "</math>",
            )
        );
    }

    /// The limit counts the characters of the compact markup, escapes
    /// included: 56 fit, and 57 break.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn indents_mathml_at_exactly_the_width_limit() {
        let over = |second: &str| {
            division(
                chain(
                    numeral("1234567", 0),
                    HorizontalOperator::Add,
                    numeral(second, 2),
                ),
                numeral("2", 4),
            )
        };
        assert_eq!(
            indented_mathml(&over("12345678")),
            concat!(
                "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">\n",
                "  <mfrac>\n",
                "    <mrow><mn>1234567</mn><mo>+</mo><mn>12345678</mn></mrow>\n",
                "    <mn>2</mn>\n",
                "  </mfrac>\n",
                "</math>",
            )
        );
        assert_eq!(
            indented_mathml(&over("123456789")),
            concat!(
                "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">\n",
                "  <mfrac>\n",
                "    <mrow>\n",
                "      <mn>1234567</mn>\n",
                "      <mo>+</mo>\n",
                "      <mn>123456789</mn>\n",
                "    </mrow>\n",
                "    <mn>2</mn>\n",
                "  </mfrac>\n",
                "</math>",
            )
        );
        // `&lt;` takes four characters of markup, so the 22-digit row is 57
        // characters wide, where its text alone would make 54.
        let less = |digits: &str| {
            division(
                new!(MeksoExpr::Prefix {
                    operator: MeksoPrefix::LessThan,
                    body: Box::new(numeral(digits, 1)),
                    words: words(0, 2),
                }),
                numeral("2", 3),
            )
        };
        let fits = indented_mathml(&less("123456789012345678901"));
        assert!(
            fits.contains("\n    <mrow><mo>&lt;</mo><mn>123456789012345678901</mn></mrow>\n"),
            "{fits}"
        );
        let breaks = indented_mathml(&less("1234567890123456789012"));
        assert!(
            breaks.contains(concat!(
                "\n    <mrow>\n",
                "      <mo>&lt;</mo>\n",
                "      <mn>1234567890123456789012</mn>\n",
                "    </mrow>\n",
            )),
            "{breaks}"
        );
    }

    /// A token keeps its text whole, however wide it is: no white space goes
    /// inside `mi`, `mn`, `mo` or `mtext`.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn indented_mathml_keeps_tokens_whole() {
        let words = [
            "na'e", "bo", "lo", "ka", "ce'u", "barda", "kei", "ku", "zi'o", "xe'e",
        ];
        let expression = fraction(literal(&words, 0), identifier("y", 10));
        let indented = indented_mathml(&expression);
        assert!(
            indented.contains("\n    <mtext>na'e bo lo ka ce'u barda kei ku zi'o xe'e</mtext>\n"),
            "{indented}"
        );
        // The same tokens in the compact form of a row that fits.
        let row = chain(
            identifier("x", 0),
            HorizontalOperator::Subtract,
            literal(&["a b"], 2),
        );
        assert_eq!(
            indented_mathml(&row),
            concat!(
                "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">\n",
                "  <mrow><mi>x</mi><mo>−</mo><mtext>a b</mtext></mrow>\n",
                "</math>",
            )
        );
        for expression in [
            group(power(identifier("x", 0), numeral("2", 2))),
            call(
                identifier("f", 0),
                vec![
                    group(identifier("x", 1)),
                    fraction(numeral("1", 2), numeral("2", 4)),
                ],
            ),
            vector(vec![
                root(identifier("x", 1), None),
                root(identifier("y", 2), Some(numeral("3", 3))),
            ]),
            group(repeat("123", 0)),
            index(
                identifier("x", 0),
                index(identifier("b", 2), numeral("4", 4)),
            ),
        ] {
            assert_indented_mathml(&expression);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_hexadecimal_run_reports_a_full_writer() {
        let error = super::write_tex_hexadecimal_run(&mut "AB".to_owned(), &mut [].as_mut_slice())
            .expect_err("a full writer refuses the run");
        assert_eq!(error.kind(), std::io::ErrorKind::WriteZero);
    }
}
