//! The presentation event stream that every formula writer consumes (spec §5).
//!
//! One traversal decides the order of the children of every node and the slot
//! that each child fills. The TeX, MathML and linear writers only map these
//! events to their own text. The traversal keeps its own stack, so a deep
//! formula costs heap memory instead of call stack.

use std::io;

#[allow(unused_imports)]
use bityzba::{contract_trait, data, ensures, invariant, requires};

use super::model::MeksoExprData;
use super::{
    CalculusKind, FractionKind, HorizontalOperator, IndexKind, MeksoExpr, StandardFunction,
};

/// The place of a node in its parent. A writer decides from it what goes
/// before and after the node: an operator before a chain operand, a fraction
/// bar before a denominator, or a fence around a script.
#[invariant(::Operand(..) => true)]
#[invariant(::Numerator(..) => true)]
#[invariant(::Denominator(..) => true)]
#[invariant(::Index(..) => true)]
#[invariant(::Radicand { .. } => true)]
#[invariant(::Argument { .. } => true)]
#[invariant(::Element { .. } => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    /// The formula itself.
    Root,
    /// An item of a row.
    Item,
    /// The body of a group, a signed value or a prefix.
    Body,
    /// The first operand of a chain.
    First,
    /// A later operand of a chain, after its operator.
    Operand(HorizontalOperator),
    Numerator(FractionKind),
    Denominator(FractionKind),
    /// The base of a power or an index.
    ScriptBase,
    Exponent,
    /// The index of a subscript or a base.
    Index(IndexKind),
    /// The radicand of a root. `indexed` tells whether the root has an index.
    Radicand {
        indexed: bool,
    },
    RootIndex,
    /// The digits before a repeating part.
    RepeatPrefix,
    SumVariable,
    SumRange,
    IntegralRange,
    IntegralVariable,
    DerivativeVariable,
    DerivativeOrder,
    Function,
    /// The displayed base of a logarithm.
    LogBase,
    /// The argument of a logarithm.
    LogArgument,
    /// An argument of a call. `first` tells whether it opens the list.
    Argument {
        first: bool,
    },
    /// An element of a vector. `first` tells whether it opens the list.
    Element {
        first: bool,
    },
    PostfixLeft,
    PostfixRight,
    PostfixOperator,
    Introducer,
    /// The body of a named group, inside its parentheses.
    NamedBody,
    /// The left operand of a named infix operation.
    NamedLeft,
    /// The operator of a named infix operation.
    NamedOperator,
    /// The right operand of a named infix operation.
    NamedRight,
    /// The first operand of a ratio, whose single link is a ratio.
    RatioFirst,
}

/// A writer of formula notation. The stream opens and closes every node in
/// reading order, and every open has a matching close with the same slot.
#[contract_trait]
pub(crate) trait PresentationWriter {
    /// Whether this notation writes the index of a root before its radicand,
    /// as TeX `\sqrt[3]{x}` does.
    #[requires(true)]
    #[ensures(true)]
    fn root_index_first(&self) -> bool;

    #[requires(true)]
    #[ensures(true)]
    fn open(&mut self, node: &MeksoExpr, slot: Slot) -> io::Result<()>;

    #[requires(true)]
    #[ensures(true)]
    fn close(&mut self, node: &MeksoExpr, slot: Slot) -> io::Result<()>;
}

#[invariant(::Open(..) => true)]
#[invariant(::Close(..) => true)]
#[derive(Clone, Copy)]
enum Step<'a> {
    Open(&'a MeksoExpr, Slot),
    Close(&'a MeksoExpr, Slot),
}

/// Send the presentation events of `root` to `writer`. An error from the
/// writer stops the stream, and the writer discards what it wrote.
#[requires(true)]
#[ensures(true)]
pub(crate) fn present(root: &MeksoExpr, writer: &mut impl PresentationWriter) -> io::Result<()> {
    let root_index_first = writer.root_index_first();
    let mut pending = vec![Step::Open(root, Slot::Root)];
    while let Some(step) = pending.pop() {
        match step {
            Step::Open(node, slot) => {
                writer.open(node, slot)?;
                pending.push(Step::Close(node, slot));
                push_children_reversed(node, root_index_first, &mut pending);
            }
            Step::Close(node, slot) => writer.close(node, slot)?,
        }
    }
    Ok(())
}

/// Push the children of `node` so that the first child opens first.
#[requires(true)]
#[ensures(pending[old(pending.len())..].iter().all(|step| matches!(step,
    Step::Open(child, _) if node.words().zip(child.words()).is_none_or(|(outer, inner)| outer.contains(inner)))))]
fn push_children_reversed<'a>(
    node: &'a MeksoExpr,
    root_index_first: bool,
    pending: &mut Vec<Step<'a>>,
) {
    let mut push = |child: &'a MeksoExpr, slot: Slot| pending.push(Step::Open(child, slot));
    match node.as_data() {
        data!(MeksoExpr::Numeral { .. })
        | data!(MeksoExpr::Identifier { .. })
        | data!(MeksoExpr::Literal { .. })
        | data!(MeksoExpr::Operator { .. })
        | data!(MeksoExpr::Space) => {}
        data!(MeksoExpr::Row { items, .. }) => {
            for item in items.iter().rev() {
                push(item, Slot::Item);
            }
        }
        data!(MeksoExpr::Group { body, .. })
        | data!(MeksoExpr::Signed { body, .. })
        | data!(MeksoExpr::Prefix { body, .. }) => push(body, Slot::Body),
        data!(MeksoExpr::Chain { first, links, .. }) => {
            for link in links.iter().rev() {
                push(&link.operand, Slot::Operand(link.operator));
            }
            // A ratio has one link, so this tells its first operand apart
            // from the first operand of an ordinary chain.
            push(
                first,
                if links[0].operator == HorizontalOperator::Ratio {
                    Slot::RatioFirst
                } else {
                    Slot::First
                },
            );
        }
        data!(MeksoExpr::Fraction {
            kind,
            numerator,
            denominator,
            ..
        }) => {
            push(denominator, Slot::Denominator(*kind));
            push(numerator, Slot::Numerator(*kind));
        }
        data!(MeksoExpr::Power { base, exponent, .. }) => {
            push(exponent, Slot::Exponent);
            push(base, Slot::ScriptBase);
        }
        data!(MeksoExpr::Root {
            radicand,
            index,
            ..
        }) => {
            let radicand_slot = Slot::Radicand {
                indexed: index.is_some(),
            };
            match index {
                Some(index) if root_index_first => {
                    push(radicand, radicand_slot);
                    push(index, Slot::RootIndex);
                }
                Some(index) => {
                    push(index, Slot::RootIndex);
                    push(radicand, radicand_slot);
                }
                None => push(radicand, radicand_slot),
            }
        }
        data!(MeksoExpr::Index {
            kind,
            base,
            index,
            ..
        }) => {
            push(index, Slot::Index(*kind));
            push(base, Slot::ScriptBase);
        }
        data!(MeksoExpr::Repeat { prefix, .. }) => push(prefix, Slot::RepeatPrefix),
        data!(MeksoExpr::StandardFunction {
            kind,
            arguments,
            ..
        }) => {
            push(
                &arguments[0],
                if matches!(kind, StandardFunction::Logarithm) {
                    Slot::LogArgument
                } else {
                    Slot::Body
                },
            );
            if matches!(kind, StandardFunction::Logarithm) && arguments.len() == 2 {
                push(&arguments[1], Slot::LogBase);
            }
        }
        data!(MeksoExpr::Call {
            function,
            arguments,
            ..
        }) => {
            for (index, argument) in arguments.iter().enumerate().rev() {
                push(argument, Slot::Argument { first: index == 0 });
            }
            push(function, Slot::Function);
        }
        data!(MeksoExpr::Vector { elements, .. }) => {
            for (index, element) in elements.iter().enumerate().rev() {
                push(element, Slot::Element { first: index == 0 });
            }
        }
        data!(MeksoExpr::Postfix {
            left,
            right,
            operator,
            ..
        }) => {
            push(operator, Slot::PostfixOperator);
            push(right, Slot::PostfixRight);
            push(left, Slot::PostfixLeft);
        }
        data!(MeksoExpr::NamedGroup {
            introducer,
            body,
            ..
        }) => {
            push(body, Slot::NamedBody);
            push(introducer, Slot::Introducer);
        }
        data!(MeksoExpr::Calculus {
            kind,
            body,
            variable,
            parameter,
            ..
        }) => match kind {
            CalculusKind::Integral => {
                push(variable, Slot::IntegralVariable);
                push(body, Slot::Body);
                if let Some(range) = parameter {
                    push(range.inside_parentheses(), Slot::IntegralRange);
                }
            }
            CalculusKind::Derivative => {
                push(body, Slot::Body);
                if let Some(order) = parameter {
                    push(order, Slot::DerivativeOrder);
                }
                push(variable, Slot::DerivativeVariable);
            }
        },
        data!(MeksoExpr::Sum {
            body,
            variable,
            range,
            ..
        }) => {
            push(body, Slot::Body);
            push(range.inside_parentheses(), Slot::SumRange);
            push(variable, Slot::SumVariable);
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
            push(right, Slot::NamedRight);
            push(operator, Slot::NamedOperator);
            push(left, Slot::NamedLeft);
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use bityzba::{contract_trait, ensures, invariant, new, requires};

    use super::*;
    use crate::mekso::{NotationOrigin, WordSpan};

    /// A writer that records each event as a short line.
    #[invariant(true)]
    struct Recorder {
        index_first: bool,
        events: Vec<String>,
    }

    #[requires(true)]
    #[ensures(true)]
    fn name(node: &MeksoExpr) -> &'static str {
        match node.as_data() {
            data!(MeksoExpr::Numeral { .. }) => "num",
            data!(MeksoExpr::Identifier { .. }) => "id",
            data!(MeksoExpr::Root { .. }) => "root",
            _ => "other",
        }
    }

    #[contract_trait]
    impl PresentationWriter for Recorder {
        fn root_index_first(&self) -> bool {
            self.index_first
        }

        fn open(&mut self, node: &MeksoExpr, slot: Slot) -> io::Result<()> {
            self.events.push(format!("open {} {slot:?}", name(node)));
            Ok(())
        }

        fn close(&mut self, node: &MeksoExpr, slot: Slot) -> io::Result<()> {
            self.events.push(format!("close {} {slot:?}", name(node)));
            Ok(())
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn root_index_order_follows_the_writer() {
        let words = |start, end| new!(WordSpan { start, end });
        let root = new!(MeksoExpr::Root {
            radicand: Box::new(crate::mekso::render::tests::identifier("x", 0)),
            index: Some(Box::new(new!(MeksoExpr::Numeral {
                text: "3".to_owned(),
                origin: NotationOrigin::Written { words: words(2, 3) },
            }))),
            words: words(0, 3),
        });
        for (index_first, expected) in [
            (
                true,
                [
                    "open root Root",
                    "open num RootIndex",
                    "close num RootIndex",
                    "open id Radicand { indexed: true }",
                    "close id Radicand { indexed: true }",
                    "close root Root",
                ],
            ),
            (
                false,
                [
                    "open root Root",
                    "open id Radicand { indexed: true }",
                    "close id Radicand { indexed: true }",
                    "open num RootIndex",
                    "close num RootIndex",
                    "close root Root",
                ],
            ),
        ] {
            let mut recorder = Recorder {
                index_first,
                events: Vec::new(),
            };
            present(&root, &mut recorder).expect("recording cannot fail");
            assert_eq!(recorder.events, expected);
        }
    }
}
