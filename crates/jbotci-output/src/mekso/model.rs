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
    /// A supplied pair needed only by the linear form of a stacked division.
    LinearParentheses,
}

/// The words that a notation node stands for, together with the words of its
/// children: a half-open range of plain occurrence identifiers. Every node of
/// a formula covers a contiguous stretch of the source, because every syntax
/// node does.
#[invariant(start < end, "a notation node stands for at least one word")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct WordSpan {
    pub start: usize,
    pub end: usize,
}

impl WordSpan {
    /// The words from the start of `first` to the end of `last`.
    #[requires(first.start <= last.start && first.end <= last.end)]
    #[ensures(ret.start == first.start && ret.end == last.end)]
    pub fn through(first: WordSpan, last: WordSpan) -> WordSpan {
        WordSpan::from_data(data!(WordSpan {
            start: first.start,
            end: last.end,
        }))
    }

    #[requires(true)]
    #[ensures(ret == (self.start <= inner.start && inner.end <= self.end))]
    pub fn contains(self, inner: WordSpan) -> bool {
        self.start <= inner.start && inner.end <= self.end
    }
}

/// Where a numeral or a pair of parentheses comes from (§3.3).
#[invariant(::Written { .. } => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotationOrigin {
    /// The notation stands for these words. A pair of parentheses is written
    /// when it replaces written delimiter words, such as `vei ... ve'o` or a
    /// KE group after a connective. Its span then covers the opening word, the
    /// body and a written closer. An elided closer still closes the pair, but
    /// it is no word.
    Written { words: WordSpan },
    /// The notation stands for no word: a numeral that the notation supplies,
    /// such as the 1 of `su'o` alone, or parentheses that keep the reading of
    /// a child unambiguous (§2).
    Supplied,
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

/// A calculus operation selected by the identity of its parsed operator.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CalculusKind {
    Integral,
    Derivative,
}

/// A conventional function selected from the identity of its parsed operator.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StandardFunction {
    Logarithm,
    Factorial,
    AbsoluteValue,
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

/// One operator and its right operand in a flat left fold. The operator word
/// lies between the previous operand and this one.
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

impl PlainOccurrence {
    /// Whether the occurrence shows a recovery item. The plain projection
    /// writes each recovery item that it keeps as one occurrence of error
    /// leaves, and no other occurrence holds an error leaf.
    #[requires(true)]
    #[ensures(ret == self.leaves.iter().any(|leaf| leaf.role == BracketSourceFragmentRole::Error))]
    pub fn is_recovery_item(&self) -> bool {
        self.leaves
            .iter()
            .any(|leaf| leaf.role == BracketSourceFragmentRole::Error)
    }
}

/// Whether `part` can be one part of a literal: written text on one line,
/// without control characters, padding or a double space. The model
/// invariant of a literal and the notation check of the projection both use
/// this rule.
#[requires(true)]
#[ensures(ret -> !part.is_empty())]
pub(crate) fn literal_part_is_valid(part: &str) -> bool {
    !part.is_empty()
        && !part.chars().any(char::is_control)
        && !part.starts_with(char::is_whitespace)
        && !part.ends_with(char::is_whitespace)
        && !part.contains("  ")
}

#[invariant(::Plain { occurrences } => !occurrences.is_empty())]
#[invariant(::Formula { original, expression } => !original.is_empty()
    && original.windows(2).all(|pair| pair[0].id + 1 == pair[1].id)
    && expression.words().is_some_and(|words| words.start == original[0].id
        && words.end == original[original.len() - 1].id + 1),
    "the words of a formula are contiguous, and the expression stands for exactly those words")]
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

/// The spaces that plain writes between its leaves, carried across the runs
/// of a document (spec 1). A space goes before a leaf unless the leaf is the
/// first one, the previous leaf ends a line, or the leaf starts a line. A
/// formula stands for plain's words, so it takes the space that its first
/// word takes, and the next leaf sees its last word.
#[invariant(true)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlainSpacing {
    written: bool,
    line_ended: bool,
}

impl PlainSpacing {
    /// Whether a space goes before a leaf with `text`. The leaf counts as
    /// written afterwards.
    #[requires(!text.is_empty())]
    #[ensures(ret == (old(self.written) && !old(self.line_ended) && !text.starts_with(['\n', '\r'])))]
    #[ensures(self.written && self.line_ended == text.ends_with(['\n', '\r']))]
    pub fn before_leaf(&mut self, text: &str) -> bool {
        let space = self.written && !self.line_ended && !text.starts_with(['\n', '\r']);
        self.written = true;
        self.line_ended = text.ends_with(['\n', '\r']);
        space
    }

    /// Whether a space goes before a formula that stands for `original`. The
    /// formula counts as written afterwards.
    #[requires(!original.is_empty())]
    #[ensures(self.written)]
    pub fn before_formula(&mut self, original: &[PlainOccurrence]) -> bool {
        let first = &original[0].leaves[0].text;
        let last = original[original.len() - 1]
            .leaves
            .last()
            .map(|leaf| leaf.text.as_str())
            .expect("an occurrence has leaves");
        let space = self.written && !self.line_ended && !first.starts_with(['\n', '\r']);
        self.written = true;
        self.line_ended = last.ends_with(['\n', '\r']);
        space
    }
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

#[invariant(::Numeral { text, .. } => !text.is_empty()
    && text.chars().all(|character| matches!(character, '0'..='9' | 'A'..='F' | '.' | '?' | '\u{202f}')),
    "digits, a radix point, question slots and narrow thousands gaps")]
#[invariant(::Identifier {name,upright,..} => !*upright || (name.rest.is_empty() && matches!(name.first.as_data(), super::letters::LetterData::Single(x) if matches!(x.glyph(),'e'|'i'))), "only the constants e and i use upright type")]
#[invariant(::Literal { parts, .. } => !parts.is_empty() && parts.iter().all(|part| literal_part_is_valid(part)))]
#[invariant(::Operator { text, .. } => !text.is_empty())]
#[invariant(::Row { items, words } => items.len() >= 2 && nest(*words, items))]
#[invariant(::Group { kind, origin, body } => (match origin {
    NotationOrigin::Written { words } => body.words().is_some_and(|inner| words.contains(inner)),
    NotationOrigin::Supplied => body.words().is_some(),
}) && (!matches!(kind, GroupKind::LinearParentheses)
    || matches!((origin, body.as_data()), (NotationOrigin::Supplied, data!(MeksoExpr::Fraction { kind: FractionKind::Division, .. })))),
"written parentheses enclose the words of their body, and linear-only pairs enclose a supplied stacked division")]
#[invariant(::Signed { body, words, .. } => nest(*words, [&**body]))]
#[invariant(::Prefix { body, words, .. } => nest(*words, [&**body]))]
#[invariant(::Chain { first, links, words } => !links.is_empty()
    && links.iter().all(|link| link.operator.level() == links[0].operator.level())
    && (links[0].operator != HorizontalOperator::Ratio || links.len() == 1)
    && nest(*words, std::iter::once(&**first).chain(links.iter().map(|link| &link.operand))))]
#[invariant(::Fraction { numerator, denominator, words, .. } => nest(*words, [&**numerator, &**denominator]))]
#[invariant(::Power { base, exponent, words } => nest(*words, [&**base, &**exponent]))]
#[invariant(::Root { radicand, index, words } => nest(*words, std::iter::once(&**radicand).chain(index.as_deref())))]
#[invariant(::Index { base, index, words, .. } => nest(*words, [&**base, &**index]))]
#[invariant(::Repeat { prefix, period, words } => !period.is_empty()
    && period.chars().all(|character| character.is_ascii_digit())
    && nest(*words, [&**prefix]))]
#[invariant(::Interval { left, operator, right, words } =>
    left.words().is_some() && right.words().is_some()
    && (matches!(operator.as_data(), data!(MeksoExpr::Literal { .. }))
        || matches!(operator.as_data(), data!(MeksoExpr::Operator { text, .. }) if matches!(text.as_str(), "∪" | "∩")))
    && nest(*words, [&**left, &**operator, &**right]))]
#[invariant(::Sum { body, variable, range, words } =>
    matches!(body.as_data(), data!(MeksoExpr::Group { kind: GroupKind::Parentheses, .. }))
    && body.words().is_some_and(|inner| words.start < inner.start)
    && variable.is_sum_variable() && range.is_sum_range()
    && nest(*words, [&**body, &**variable, &**range]))]
#[invariant(::Calculus { kind, body, variable, parameter, operator_words, words } =>
    words.contains(*operator_words) &&
    matches!(body.as_data(), data!(MeksoExpr::Group { kind: GroupKind::Parentheses, .. }))
    && variable.is_sum_variable()
    && (match kind { CalculusKind::Integral => parameter.as_ref().is_some_and(|range| range.is_sum_range()),
        CalculusKind::Derivative => parameter.as_ref().is_none_or(|order| order.is_derivative_order()) })
    && nest(*words, std::iter::once(&**body).chain(std::iter::once(&**variable)).chain(parameter.as_deref())))]
#[invariant(::StandardFunction { kind, arguments, words } =>
    (match kind { StandardFunction::Logarithm => (1..=2).contains(&arguments.len()),
        StandardFunction::Factorial | StandardFunction::AbsoluteValue => arguments.len() == 1 })
    && nest(*words, arguments))]
#[invariant(::Call { function, arguments, words } => !arguments.is_empty()
    && nest(*words, std::iter::once(&**function).chain(arguments)))]
#[invariant(::Vector { elements, words } => !elements.is_empty() && nest(*words, elements))]
#[invariant(::Postfix { left, right, operator, words } => nest(*words, [&**left, &**right, &**operator]))]
#[invariant(::NamedGroup { introducer, body, words } => nest(*words, [&**introducer, &**body]))]
#[invariant(::NamedInfix { left, operator, right, words } => left.words().is_some() && operator.words().is_some() && right.words().is_some() && nest(*words, [&**left, &**operator, &**right]))]
#[invariant(::Space => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeksoExpr {
    Numeral {
        text: String,
        origin: NotationOrigin,
    },
    Identifier {
        name: super::letters::Name,
        upright: bool,
        words: WordSpan,
    },
    /// Words kept as they are, one part per plain leaf, in the spelling of
    /// plain. A literal of more than one part is a compound operand, which a
    /// horizontal parent fences (§2). Its span can also hold delimiters that it
    /// absorbs without showing them, such as a BOI.
    Literal {
        parts: Vec<String>,
        words: WordSpan,
    },
    Operator {
        text: String,
        words: WordSpan,
    },
    Row {
        items: Vec<MeksoExpr>,
        words: WordSpan,
    },
    /// A separator between the items of a row. It stands for no word.
    Space,
    Group {
        kind: GroupKind,
        origin: NotationOrigin,
        body: Box<MeksoExpr>,
    },
    Signed {
        sign: MeksoNumberSign,
        body: Box<MeksoExpr>,
        words: WordSpan,
    },
    Prefix {
        operator: MeksoPrefix,
        body: Box<MeksoExpr>,
        words: WordSpan,
    },
    /// A flat left fold `first op1 x1 op2 x2 ...` of one display level.
    Chain {
        first: Box<MeksoExpr>,
        links: Vec<ChainLink>,
        words: WordSpan,
    },
    Fraction {
        kind: FractionKind,
        numerator: Box<MeksoExpr>,
        denominator: Box<MeksoExpr>,
        words: WordSpan,
    },
    Power {
        base: Box<MeksoExpr>,
        exponent: Box<MeksoExpr>,
        words: WordSpan,
    },
    Root {
        radicand: Box<MeksoExpr>,
        index: Option<Box<MeksoExpr>>,
        words: WordSpan,
    },
    Index {
        kind: IndexKind,
        base: Box<MeksoExpr>,
        index: Box<MeksoExpr>,
        words: WordSpan,
    },
    Repeat {
        prefix: Box<MeksoExpr>,
        period: String,
        words: WordSpan,
    },
    /// A single plain interval or set link. An interval operator retains
    /// both endpoint markers when present, in spoken order.
    Interval {
        left: Box<MeksoExpr>,
        operator: Box<MeksoExpr>,
        right: Box<MeksoExpr>,
        words: WordSpan,
    },
    /// Source order, including any written groups. The presentation walk
    /// puts the last two arguments under the sign.
    Sum {
        body: Box<MeksoExpr>,
        variable: Box<MeksoExpr>,
        range: Box<MeksoExpr>,
        words: WordSpan,
    },
    /// A calculus operation with operands in spoken order.
    Calculus {
        kind: CalculusKind,
        operator_words: WordSpan,
        body: Box<MeksoExpr>,
        variable: Box<MeksoExpr>,
        parameter: Option<Box<MeksoExpr>>,
        words: WordSpan,
    },
    /// Arguments remain in spoken order even if a writer presents them in a different order.
    StandardFunction {
        kind: StandardFunction,
        arguments: Vec<MeksoExpr>,
        words: WordSpan,
    },
    Call {
        function: Box<MeksoExpr>,
        arguments: Vec<MeksoExpr>,
        words: WordSpan,
    },
    Vector {
        elements: Vec<MeksoExpr>,
        words: WordSpan,
    },
    Postfix {
        left: Box<MeksoExpr>,
        right: Box<MeksoExpr>,
        operator: Box<MeksoExpr>,
        words: WordSpan,
    },
    NamedGroup {
        introducer: Box<MeksoExpr>,
        body: Box<MeksoExpr>,
        words: WordSpan,
    },
    /// One infix operation whose operator keeps its words: a name, a letter
    /// function, a compound operator or a fallback such as `ju'u`. The
    /// operator subtree is complete. Each of the three children stands for
    /// words of its own, and they stand in source order inside `words`,
    /// which may also hold absorbed delimiters.
    NamedInfix {
        left: Box<MeksoExpr>,
        operator: Box<MeksoExpr>,
        right: Box<MeksoExpr>,
        words: WordSpan,
    },
}

/// Whether an infix word operand needs a boundary of its own.
#[requires(true)]
#[ensures(true)]
pub(super) fn infix_operand_needs_fence(node: &MeksoExpr) -> bool {
    match node.as_data() {
        data!(MeksoExpr::Numeral { .. })
        | data!(MeksoExpr::Identifier { .. })
        | data!(MeksoExpr::Operator { .. })
        | data!(MeksoExpr::Group { .. })
        | data!(MeksoExpr::Call { .. })
        | data!(MeksoExpr::StandardFunction { .. })
        | data!(MeksoExpr::Vector { .. }) => false,
        data!(MeksoExpr::Literal { parts, .. }) => parts.len() > 1,
        data!(MeksoExpr::Root { index, .. }) => index.is_some(),
        data!(MeksoExpr::Power { base, .. }) | data!(MeksoExpr::Index { base, .. }) => {
            !matches!(
                base.as_data(),
                data!(MeksoExpr::Numeral { .. })
                    | data!(MeksoExpr::Identifier { .. })
                    | data!(MeksoExpr::Operator { .. })
            ) && !matches!(base.as_data(), data!(MeksoExpr::Literal { parts, .. }) if parts.len() == 1)
        }
        data!(MeksoExpr::Space)
        | data!(MeksoExpr::Row { .. })
        | data!(MeksoExpr::Signed { .. })
        | data!(MeksoExpr::Prefix { .. })
        | data!(MeksoExpr::Chain { .. })
        | data!(MeksoExpr::Fraction { .. })
        | data!(MeksoExpr::Repeat { .. })
        | data!(MeksoExpr::Interval { .. })
        | data!(MeksoExpr::Sum { .. })
        | data!(MeksoExpr::Calculus { .. })
        | data!(MeksoExpr::Postfix { .. })
        | data!(MeksoExpr::NamedGroup { .. })
        | data!(MeksoExpr::NamedInfix { .. }) => true,
    }
}

impl MeksoExpr {
    #[requires(true)]
    #[ensures(ret -> self.words().is_some())]
    pub(super) fn is_sum_variable(&self) -> bool {
        // The bound Latin i in ∑_(i ∈ R) is the index. The upright
        // imaginary unit cannot bind, and the range has no binding role.
        self.sum_letter().is_some()
    }

    /// A derivative order is a positive decimal integer or a simple variable.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn is_derivative_order(&self) -> bool {
        self.is_sum_variable()
            || matches!(self.as_data(), data!(MeksoExpr::Numeral { text, .. })
                if !text.is_empty()
                    && text.chars().all(|character| character.is_ascii_digit() || character == '\u{202f}')
                    && text.chars().any(|character| matches!(character, '1'..='9')))
    }

    #[requires(true)]
    #[ensures(ret.is_some() -> self.words().is_some())]
    fn sum_letter(&self) -> Option<char> {
        use super::letters::{Base, LetterData, Stem};
        let data!(MeksoExpr::Identifier {
            name,
            upright: false,
            ..
        }) = self.as_data()
        else {
            return None;
        };
        let LetterData::Single(letter) = name.first.as_data() else {
            return None;
        };
        if !name.rest.is_empty()
            || !matches!(
                letter.stem,
                Stem::Simple(Base::Latin(_) | Base::Greek(_) | Base::Hebrew(_) | Base::Cyrillic(_))
            )
        {
            return None;
        }
        match letter.glyph() {
            'π' | 'φ' => None,
            glyph => Some(glyph),
        }
    }

    /// The subscript already delimits a range. Keep its written pair in
    /// the source model but present the child directly.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn inside_parentheses(&self) -> &Self {
        match self.as_data() {
            data!(MeksoExpr::Group {
                kind: GroupKind::Parentheses,
                body,
                ..
            }) => body,
            _ => self,
        }
    }

    #[requires(true)]
    #[ensures(ret -> self.words().is_some())]
    pub(super) fn is_sum_range(&self) -> bool {
        let range = self.inside_parentheses();
        match range.as_data() {
            data!(MeksoExpr::Interval {
                left,
                right,
                operator,
                ..
            }) if matches!(operator.as_data(), data!(MeksoExpr::Literal { .. })) => {
                [left, right].into_iter().all(|end| {
                    // Display-only pairs do not change the endpoint's value;
                    // a written group remains a distinct expression.
                    let end = match end.as_data() {
                        data!(MeksoExpr::Group {
                            origin: NotationOrigin::Supplied,
                            body,
                            ..
                        }) => body.as_ref(),
                        _ => end.as_ref(),
                    };
                    end.sum_letter().is_some_and(|glyph| glyph != 'i')
                        || matches!(end.as_data(), data!(MeksoExpr::Numeral { .. }))
                        || matches!(end.as_data(), data!(MeksoExpr::Signed { body, .. })
                        if matches!(body.as_data(), data!(MeksoExpr::Numeral { .. })))
                })
            }
            _ => range.sum_letter().is_some_and(|glyph| glyph != 'i'),
        }
    }

    /// The words that the node stands for, with the words of its children. A
    /// spacer and a supplied numeral stand for none. Supplied parentheses
    /// stand for the words of their body.
    #[requires(true)]
    #[ensures(matches!(self.as_data(), data!(MeksoExpr::Space)) -> ret.is_none())]
    pub fn words(&self) -> Option<WordSpan> {
        let mut current = self;
        loop {
            return match current.as_data() {
                data!(MeksoExpr::Space)
                | data!(MeksoExpr::Numeral {
                    origin: NotationOrigin::Supplied,
                    ..
                }) => None,
                data!(MeksoExpr::Group {
                    origin: NotationOrigin::Supplied,
                    body,
                    ..
                }) => {
                    current = body;
                    continue;
                }
                data!(MeksoExpr::Group {
                    origin: NotationOrigin::Written { words },
                    ..
                })
                | data!(MeksoExpr::Numeral {
                    origin: NotationOrigin::Written { words },
                    ..
                })
                | data!(MeksoExpr::Identifier { words, .. })
                | data!(MeksoExpr::Literal { words, .. })
                | data!(MeksoExpr::Operator { words, .. })
                | data!(MeksoExpr::Row { words, .. })
                | data!(MeksoExpr::Signed { words, .. })
                | data!(MeksoExpr::Prefix { words, .. })
                | data!(MeksoExpr::Chain { words, .. })
                | data!(MeksoExpr::Fraction { words, .. })
                | data!(MeksoExpr::Power { words, .. })
                | data!(MeksoExpr::Root { words, .. })
                | data!(MeksoExpr::Index { words, .. })
                | data!(MeksoExpr::Repeat { words, .. })
                | data!(MeksoExpr::Interval { words, .. })
                | data!(MeksoExpr::Sum { words, .. })
                | data!(MeksoExpr::Calculus { words, .. })
                | data!(MeksoExpr::StandardFunction { words, .. })
                | data!(MeksoExpr::Call { words, .. })
                | data!(MeksoExpr::Vector { words, .. })
                | data!(MeksoExpr::Postfix { words, .. })
                | data!(MeksoExpr::NamedGroup { words, .. })
                | data!(MeksoExpr::NamedInfix { words, .. }) => Some(*words),
            };
        }
    }
}

/// The children stand for words inside `words`, in source order and without
/// overlap. A spacer or a supplied numeral stands for none and is skipped. The
/// node itself stands for any word between its children, such as an operator
/// word or an absorbed delimiter.
#[requires(true)]
#[ensures(true)]
fn nest<'a>(words: WordSpan, children: impl IntoIterator<Item = &'a MeksoExpr>) -> bool {
    let mut next = words.start;
    for child in children.into_iter() {
        let Some(child) = child.words() else {
            continue;
        };
        if child.start < next || child.end > words.end {
            return false;
        }
        next = child.end;
    }
    true
}

impl MeksoExpr {
    /// The same node, standing for `words`. A syntax node that reduces to
    /// notation absorbs its delimiters this way, such as a BOI or the KUhE of
    /// a call (§3.3). Supplied parentheses pass the span to their body.
    #[requires(self.words().is_some_and(|inner| words.contains(inner)))]
    #[ensures(ret.words() == Some(words))]
    pub fn with_words(self, words: WordSpan) -> MeksoExpr {
        // Supplied groups nest only a few levels, so the descent is a loop
        // that rebuilds the pairs on the way out.
        let mut pairs = Vec::new();
        let mut current = self;
        loop {
            match current.into_data() {
                data!(MeksoExpr::Group {
                    kind,
                    origin: NotationOrigin::Supplied,
                    body,
                }) => {
                    pairs.push(kind);
                    current = *body;
                }
                data => {
                    let mut node = MeksoExpr::from_data(set_words(data, words));
                    for kind in pairs.into_iter().rev() {
                        node = MeksoExpr::from_data(data!(MeksoExpr::Group {
                            kind,
                            origin: NotationOrigin::Supplied,
                            body: Box::new(node),
                        }));
                    }
                    return node;
                }
            }
        }
    }
}

/// Replace the span of a node that stands for words.
#[requires(!matches!(data, data!(MeksoExpr::Space) | data!(MeksoExpr::Numeral { origin: NotationOrigin::Supplied, .. }) | data!(MeksoExpr::Group { origin: NotationOrigin::Supplied, .. })))]
#[ensures(true)]
fn set_words(mut data: MeksoExprData, span: WordSpan) -> MeksoExprData {
    match &mut data {
        data!(MeksoExpr::Numeral { origin, .. }) | data!(MeksoExpr::Group { origin, .. }) => {
            *origin = NotationOrigin::Written { words: span };
        }
        data!(MeksoExpr::Identifier { words, .. })
        | data!(MeksoExpr::Literal { words, .. })
        | data!(MeksoExpr::Operator { words, .. })
        | data!(MeksoExpr::Row { words, .. })
        | data!(MeksoExpr::Signed { words, .. })
        | data!(MeksoExpr::Prefix { words, .. })
        | data!(MeksoExpr::Chain { words, .. })
        | data!(MeksoExpr::Fraction { words, .. })
        | data!(MeksoExpr::Power { words, .. })
        | data!(MeksoExpr::Root { words, .. })
        | data!(MeksoExpr::Index { words, .. })
        | data!(MeksoExpr::Repeat { words, .. })
        | data!(MeksoExpr::Interval { words, .. })
        | data!(MeksoExpr::Sum { words, .. })
        | data!(MeksoExpr::Calculus { words, .. })
        | data!(MeksoExpr::StandardFunction { words, .. })
        | data!(MeksoExpr::Call { words, .. })
        | data!(MeksoExpr::Vector { words, .. })
        | data!(MeksoExpr::Postfix { words, .. })
        | data!(MeksoExpr::NamedGroup { words, .. })
        | data!(MeksoExpr::NamedInfix { words, .. }) => *words = span,
        data!(MeksoExpr::Space) => {}
    }
    data
}
