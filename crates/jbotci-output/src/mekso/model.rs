#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_invariant, invariant, requires};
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

impl HorizontalOperator {
    /// The display level: a chain holds operators of one level only. A ratio
    /// is loosest and never extends a chain, so it always has a single link.
    #[requires(true)]
    #[ensures(ret <= 2)]
    #[ensures((ret == 0) == (self == Self::Ratio))]
    pub fn level(self) -> u8 {
        match self {
            Self::Ratio => 0,
            Self::Add | Self::Subtract => 1,
            Self::Multiply => 2,
        }
    }
}

/// One operator and its right operand in a flat left fold.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainLink {
    pub operator: HorizontalOperator,
    pub operand: MeksoExpr,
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

#[invariant(!leaves.is_empty() && leaves.iter().all(|leaf| !leaf.text.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct PlainOccurrence {
    pub id: usize,
    pub leaves: Vec<PlainLeaf>,
}

#[invariant(::Plain { occurrences } => !occurrences.is_empty())]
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

/// The runs partition plain's occurrence sequence in source order. Each
/// occurrence appears exactly once, and the identifiers count up from zero.
#[invariant(runs.windows(2).all(|pair| !(matches!(pair[0].as_data(), data!(MeksoRun::Plain { .. }))
    && matches!(pair[1].as_data(), data!(MeksoRun::Plain { .. })))), "adjacent plain runs are merged")]
#[expensive_invariant(runs.iter().flat_map(|run| match run.as_data() {
    data!(MeksoRun::Plain { occurrences }) | data!(MeksoRun::Formula { original: occurrences, .. }) => occurrences,
}).enumerate().all(|(index, occurrence)| occurrence.id == index), "occurrence identifiers are 0..n in order")]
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
#[invariant(::Chain { links, .. } => !links.is_empty()
    && links.iter().all(|link| link.operator.level() == links[0].operator.level())
    && (links[0].operator != HorizontalOperator::Ratio || links.len() == 1))]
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
    /// A flat left fold `first op1 x1 op2 x2 ...` of one display level.
    Chain {
        first: Box<MeksoExpr>,
        links: Vec<ChainLink>,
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
