use bityzba::{data, invariant};
use serde::{Deserialize, Serialize};

use crate::{BracketSourceFragmentRole, BracketSourceRange};

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MathPlacement {
    Inline,
    Display,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GroupKind {
    Parentheses,
    Brackets,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FractionKind {
    Literal,
    Division,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IndexKind {
    Subscript,
    Base,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HorizontalOperator {
    Add,
    Subtract,
    Multiply,
    Ratio,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MeksoNumberSign {
    Positive,
    Negative,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MeksoPrefix {
    Approximate,
    AtMost,
    AtLeast,
    LessThan,
    GreaterThan,
}

#[invariant(range.is_none_or(|range| range.byte_start <= range.byte_end))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct PlainLeaf {
    pub text: String,
    pub range: Option<BracketSourceRange>,
    pub role: BracketSourceFragmentRole,
}

#[invariant(leaves.iter().all(|leaf| !leaf.text.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct PlainOccurrence {
    pub id: usize,
    pub leaves: Vec<PlainLeaf>,
}

#[invariant(::Plain { .. } => true)]
#[invariant(::Formula { original, .. } => !original.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeksoRun {
    Plain {
        occurrences: Vec<PlainOccurrence>,
    },
    Formula {
        original: Vec<PlainOccurrence>,
        expression: MeksoExpr,
    },
}

#[invariant(runs.iter().flat_map(|run| match run.as_data() {
    data!(MeksoRun::Plain { occurrences }) | data!(MeksoRun::Formula { original: occurrences, .. }) => occurrences,
}).map(|occurrence| occurrence.id).collect::<std::collections::BTreeSet<_>>().len()
    == runs.iter().map(|run| match run.as_data() {
        data!(MeksoRun::Plain { occurrences }) | data!(MeksoRun::Formula { original: occurrences, .. }) => occurrences.len(),
    }).sum::<usize>())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeksoDocument {
    pub runs: Vec<MeksoRun>,
}

#[invariant(::Numeral { text } => !text.is_empty())]
#[invariant(::Identifier { text, .. } => !text.is_empty())]
#[invariant(::Literal { text } => !text.is_empty()
    && !text.chars().any(char::is_control)
    && !text.starts_with(char::is_whitespace)
    && !text.ends_with(char::is_whitespace)
    && !text.contains("  "))]
#[invariant(::Operator { text } => !text.is_empty())]
#[invariant(::Row { items } => items.len() >= 2)]
#[invariant(::Group { .. } => true)]
#[invariant(::Signed { .. } => true)]
#[invariant(::Prefix { .. } => true)]
#[invariant(::Horizontal { .. } => true)]
#[invariant(::Fraction { .. } => true)]
#[invariant(::Power { .. } => true)]
#[invariant(::Root { .. } => true)]
#[invariant(::Index { .. } => true)]
#[invariant(::Repeat { period, .. } => !period.is_empty() && period.chars().all(|character| character.is_ascii_digit()))]
#[invariant(::Overline { .. } => true)]
#[invariant(::Call { arguments, .. } => !arguments.is_empty())]
#[invariant(::Vector { elements } => !elements.is_empty())]
#[invariant(::Postfix { .. } => true)]
#[invariant(::NamedGroup { .. } => true)]
#[invariant(::Space => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeksoExpr {
    Numeral {
        text: String,
    },
    Identifier {
        text: String,
        upright: bool,
    },
    Literal {
        text: String,
    },
    Operator {
        text: String,
    },
    Row {
        items: Vec<MeksoExpr>,
    },
    Space,
    Group {
        kind: GroupKind,
        body: Box<MeksoExpr>,
    },
    Signed {
        sign: MeksoNumberSign,
        body: Box<MeksoExpr>,
    },
    Prefix {
        operator: MeksoPrefix,
        body: Box<MeksoExpr>,
    },
    Horizontal {
        left: Box<MeksoExpr>,
        operator: HorizontalOperator,
        right: Box<MeksoExpr>,
    },
    Fraction {
        kind: FractionKind,
        numerator: Box<MeksoExpr>,
        denominator: Box<MeksoExpr>,
    },
    Power {
        base: Box<MeksoExpr>,
        exponent: Box<MeksoExpr>,
    },
    Root {
        radicand: Box<MeksoExpr>,
        index: Option<Box<MeksoExpr>>,
    },
    Index {
        kind: IndexKind,
        base: Box<MeksoExpr>,
        index: Box<MeksoExpr>,
    },
    Repeat {
        prefix: Box<MeksoExpr>,
        period: String,
    },
    Overline {
        body: Box<MeksoExpr>,
    },
    Call {
        function: Box<MeksoExpr>,
        arguments: Vec<MeksoExpr>,
    },
    Vector {
        elements: Vec<MeksoExpr>,
    },
    Postfix {
        left: Box<MeksoExpr>,
        right: Box<MeksoExpr>,
        operator: Box<MeksoExpr>,
    },
    NamedGroup {
        introducer: Box<MeksoExpr>,
        body: Box<MeksoExpr>,
    },
}
