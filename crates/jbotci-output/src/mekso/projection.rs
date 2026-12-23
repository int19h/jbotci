//! Projection of a gentufa syntax tree onto plain occurrences and formulas.
//!
//! One walker drives the whole projection. In plain mode it moves a cursor over
//! the occurrence list of the plain projection, one word at a time. At an entry
//! role of §1 it tries a formula: it switches to build mode and walks the same
//! subtree once, reducing every node onto a value stack. A successful candidate
//! records the half-open occurrence range that its words consumed. A failed
//! candidate rewinds the cursor, and the walk descends in plain mode, so clean
//! children can still become formulas. At the end the occurrences move into runs
//! without copies.
//!
//! Embedded prose (a MOhE sumti, or a NIhE or NAhU selbri) is walked in plain
//! mode inside a build, so its own numbers become nested formulas in the same
//! pass. A recovered tree uses the same reductions: the recovered walker locates
//! the candidates, and a candidate without recovery items converts to the strict
//! model and runs through this walker.

#[allow(unused_imports)]
use bityzba::{
    contract_trait, data, ensures, expensive_ensures, invariant, new, requires, try_new,
};
use jbotci_morphology::{Cmavo, WordLikeData};
use jbotci_syntax::generated_model::{self as model, TreeWalkable as _, recovered};
use jbotci_syntax::{Token, WithIndicatorsData};

use crate::budget::{ByteLimit, RequestOutput};
use crate::mekso::model::{MeksoExprData, MeksoRunData};
use crate::mekso::{
    ChainLink, FractionKind, GroupKind, HorizontalOperator, IndexKind, MeksoNumberSign,
    MeksoPrefix, NotationOrigin, WordSpan,
};
use crate::{BracketRenderOptions, BracketSourceFragmentRole, OutputError};

use super::{MeksoDocument, MeksoExpr, MeksoRun, PlainOccurrence};

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
#[expensive_ensures(ret.as_ref().is_err() || reconstructs(
    ret.as_ref().expect("checked"),
    &crate::brackets::generated_model_plain_occurrences(
        tree,
        options,
        &crate::budget::OutputBudget::unlimited(),
        &jbotci_interrupt::CancellationToken::never(),
    ).expect("an unlimited plain projection succeeds"),
), "the runs reconstruct plain exactly")]
pub fn project_mekso(
    tree: &model::TextSyntax,
    source: &str,
    options: BracketRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<MeksoDocument, OutputError> {
    // The strict tree holds its own spans. The source is part of the shared
    // signature because the recovered projection needs it for its markers.
    let _ = source;
    let request = RequestOutput::for_text(limit);
    let occurrences = crate::brackets::generated_model_plain_occurrences(
        tree,
        options,
        &request.projection(),
        cancellation,
    )?;
    let formulas = {
        let mut projection = Projection::new(&occurrences, options, cancellation);
        tree.walk_with(&mut projection);
        projection.finish()?
    };
    Ok(assemble(occurrences, formulas))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
#[expensive_ensures(ret.as_ref().is_err() || reconstructs(
    ret.as_ref().expect("checked"),
    &crate::recovered::recovered_plain_occurrences(
        recovered.parse_tree.as_ref(),
        &recovered.errors,
        source,
        options,
        &crate::budget::OutputBudget::unlimited(),
        &jbotci_interrupt::CancellationToken::never(),
    ).expect("an unlimited plain projection succeeds"),
), "the runs reconstruct plain exactly")]
pub fn project_recovered_mekso(
    recovered: &jbotci_syntax::RecoveredSyntaxParse,
    source: &str,
    options: BracketRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<MeksoDocument, OutputError> {
    let request = RequestOutput::for_text(limit);
    let occurrences = crate::recovered::recovered_plain_occurrences(
        recovered.parse_tree.as_ref(),
        &recovered.errors,
        source,
        options,
        &request.projection(),
        cancellation,
    )?;
    let formulas = {
        let mut projection = RecoveredProjection {
            inner: Projection::new(&occurrences, options, cancellation),
            recovery: jbotci_tree::RecoveryProjection::default(),
        };
        recovered::TreeWalkable::walk_with(recovered.parse_tree.as_ref(), &mut projection);
        projection.inner.finish()?
    };
    Ok(assemble(occurrences, formulas))
}

/// Whether the runs hold exactly the plain occurrences, in order. Both public
/// projections state this as their reconstruction postcondition.
#[requires(true)]
#[ensures(true)]
fn reconstructs(document: &MeksoDocument, plain: &[PlainOccurrence]) -> bool {
    document
        .runs
        .iter()
        .flat_map(|run| match run.as_data() {
            data!(MeksoRun::Plain { occurrences })
            | data!(MeksoRun::Formula {
                original: occurrences,
                ..
            }) => occurrences.iter(),
        })
        .eq(plain.iter())
}

/// Move the occurrences into runs: each planned formula takes its range, and
/// the words between formulas form one plain run.
#[requires(formulas.windows(2).all(|pair| pair[0].end <= pair[1].start))]
#[requires(formulas.last().is_none_or(|formula| formula.end <= occurrences.len()))]
#[ensures(ret.runs.iter().filter(|run| matches!(run.as_data(), data!(MeksoRun::Formula { .. }))).count() == old(formulas.len()))]
fn assemble(occurrences: Vec<PlainOccurrence>, formulas: Vec<PlannedFormula>) -> MeksoDocument {
    let mut runs = Vec::with_capacity(formulas.len() * 2 + 1);
    let mut occurrences = occurrences.into_iter().enumerate().peekable();
    let mut plain = Vec::new();
    for formula in formulas {
        let data!(PlannedFormula {
            start,
            end,
            expression,
        }) = formula.into_data();
        while let Some((_, occurrence)) = occurrences.next_if(|(index, _)| *index < start) {
            plain.push(occurrence);
        }
        if !plain.is_empty() {
            runs.push(new!(MeksoRun::Plain {
                occurrences: std::mem::take(&mut plain),
            }));
        }
        let original = occurrences
            .by_ref()
            .take(end - start)
            .map(|(_, occurrence)| occurrence)
            .collect();
        runs.push(new!(MeksoRun::Formula {
            original,
            expression,
        }));
    }
    plain.extend(occurrences.map(|(_, occurrence)| occurrence));
    if !plain.is_empty() {
        runs.push(new!(MeksoRun::Plain { occurrences: plain }));
    }
    new!(MeksoDocument { runs })
}

/// A supplied terminator: every leaf of the occurrence is elided.
#[requires(true)]
#[ensures(ret == occurrence.leaves.iter().all(|leaf| leaf.role == BracketSourceFragmentRole::Elided))]
fn is_supplied(occurrence: &PlainOccurrence) -> bool {
    occurrence
        .leaves
        .iter()
        .all(|leaf| leaf.role == BracketSourceFragmentRole::Elided)
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Plain words. Entry roles try a formula.
    Plain,
    /// A formula candidate. Every reduced node pushes exactly one value.
    Build,
}

/// A formula over the half-open occurrence range `start..end`.
#[invariant(start < end, "a formula holds at least one word")]
#[invariant(expression.words().is_some_and(|words| words.start == *start && words.end == *end),
    "the expression stands for exactly the words of the formula")]
#[derive(Debug)]
struct PlannedFormula {
    start: usize,
    end: usize,
    expression: MeksoExpr,
}

/// The identity of an operator, decided from its cmavo and never from its
/// spelling. The words keep the spelling of the plain projection.
#[invariant(::Power { .. } => true, "any word of the operator token")]
#[invariant(::Root { .. } => true, "any word of the operator token")]
#[invariant(::RadixBase { .. } => true, "any word of the operator token")]
#[invariant(::Negate { .. } => true, "any word of the operator token")]
#[invariant(::Named { .. } => true, "any operator display")]
#[derive(Debug)]
enum Operator {
    Add,
    Subtract,
    Multiply,
    Divide,
    Ratio,
    /// `te'a`: a power.
    Power {
        word: MeksoExpr,
    },
    /// `fe'a`: a root. Binary with an index, unary as a square root.
    Root {
        word: MeksoExpr,
    },
    /// `ju'u`: a numeral base.
    RadixBase {
        word: MeksoExpr,
    },
    /// `va'a`: a negation when it has one operand.
    Negate {
        word: MeksoExpr,
    },
    /// Any other operator, shown by its words.
    Named {
        display: MeksoExpr,
    },
}

impl Operator {
    /// The operator of one token. `word` shows the token as plain does. Only
    /// an operator that keeps its word asks for it, and a missing word gives
    /// no operator.
    #[requires(true)]
    #[ensures(true)]
    fn from_token(token: &Token, word: impl FnOnce() -> Option<MeksoExpr>) -> Option<Self> {
        Some(match token.cmavo() {
            Some(Cmavo::Suhi) => Self::Add,
            Some(Cmavo::Vuhu) => Self::Subtract,
            Some(Cmavo::Pihi) => Self::Multiply,
            Some(Cmavo::Fehi) => Self::Divide,
            Some(Cmavo::Pahi) => Self::Ratio,
            Some(Cmavo::Teha) => Self::Power { word: word()? },
            Some(Cmavo::Feha) => Self::Root { word: word()? },
            Some(Cmavo::Juhu) => Self::RadixBase { word: word()? },
            Some(Cmavo::Vaha) => Self::Negate { word: word()? },
            _ => Self::Named { display: word()? },
        })
    }
}

/// A reduced operator and the words that it stands for. A shown operator
/// stands for the same words.
#[invariant(match operator {
    Operator::Add | Operator::Subtract | Operator::Multiply | Operator::Divide | Operator::Ratio => true,
    Operator::Power { word }
    | Operator::Root { word }
    | Operator::RadixBase { word }
    | Operator::Negate { word }
    | Operator::Named { display: word } => word.words() == Some(*words),
})]
#[derive(Debug)]
struct SpannedOperator {
    operator: Operator,
    words: WordSpan,
}

impl SpannedOperator {
    /// The notation for the operator on its own.
    #[requires(true)]
    #[ensures(ret.words() == Some(old(self.words)))]
    fn into_display(self) -> MeksoExpr {
        let data!(SpannedOperator { operator, words }) = self.into_data();
        match operator {
            Operator::Add => operator_symbol("+", words),
            Operator::Subtract => operator_symbol("−", words),
            Operator::Multiply => operator_symbol("×", words),
            Operator::Divide => operator_symbol("÷", words),
            Operator::Ratio => operator_symbol("∶", words),
            Operator::Power { word }
            | Operator::Root { word }
            | Operator::RadixBase { word }
            | Operator::Negate { word }
            | Operator::Named { display: word } => word,
        }
    }
}

/// A reduced child on the build stack.
#[invariant(::Expr(_) => true, "any reduced formula")]
#[invariant(::Operator(_) => true, "any reduced operator")]
#[invariant(::Prose(_) => true, "any prose row")]
#[derive(Debug)]
enum Value {
    Expr(MeksoExpr),
    Operator(SpannedOperator),
    /// Embedded prose: words and nested formulas of a MOhE sumti or a NIhE or
    /// NAhU selbri.
    Prose(MeksoExpr),
}

/// The values that the children of one node pushed, in source order.
#[invariant(true)]
struct Children {
    values: std::vec::IntoIter<Value>,
}

impl Children {
    #[requires(true)]
    #[ensures(true)]
    fn expr(&mut self) -> Option<MeksoExpr> {
        match self.values.next()? {
            Value::Expr(expression) => Some(expression),
            Value::Operator(_) | Value::Prose(_) => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn operator(&mut self) -> Option<SpannedOperator> {
        match self.values.next()? {
            Value::Operator(operator) => Some(operator),
            Value::Expr(_) | Value::Prose(_) => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn prose(&mut self) -> Option<MeksoExpr> {
        match self.values.next()? {
            Value::Prose(prose) => Some(prose),
            Value::Expr(_) | Value::Operator(_) => None,
        }
    }
}

/// Where a node starts: the values on the build stack and the cursor before
/// its walk.
#[invariant(true)]
#[derive(Debug, Clone, Copy)]
struct Frame {
    base: usize,
    start: usize,
}

/// The walker state. Its fields change on every event, so its consistency is
/// stated on the methods that change it.
#[invariant(true)]
struct Projection<'o> {
    occurrences: &'o [PlainOccurrence],
    /// The next unconsumed occurrence.
    cursor: usize,
    /// Accepted formulas in source order. An embedded frame takes back the ones
    /// that it planned.
    formulas: Vec<PlannedFormula>,
    options: BracketRenderOptions,
    cancellation: jbotci_interrupt::CancellationToken,
    error: Option<OutputError>,
    mode: Mode,
    values: Vec<Value>,
    /// The current candidate cannot become one formula.
    failed: bool,
    /// Plain-mode depth inside a mekso whose compact form failed. A letter
    /// string there is mathematical.
    math_depth: usize,
    /// Plain-mode depth inside a chain that keeps its operator words (§4).
    operator_words: usize,
}

impl<'o> Projection<'o> {
    #[requires(true)]
    #[ensures(ret.cursor == 0 && ret.formulas.is_empty() && ret.mode == Mode::Plain && ret.values.is_empty())]
    fn new(
        occurrences: &'o [PlainOccurrence],
        options: BracketRenderOptions,
        cancellation: &jbotci_interrupt::CancellationToken,
    ) -> Self {
        Self {
            occurrences,
            cursor: 0,
            formulas: Vec::new(),
            options,
            cancellation: cancellation.clone(),
            error: None,
            mode: Mode::Plain,
            values: Vec::new(),
            failed: false,
            math_depth: 0,
            operator_words: 0,
        }
    }

    /// The planned formulas, after the walk consumed every occurrence.
    #[requires(self.mode == Mode::Plain)]
    #[ensures(ret.as_ref().is_ok_and(|formulas| formulas.windows(2).all(|pair| pair[0].end <= pair[1].start)) || ret.is_err())]
    fn finish(mut self) -> Result<Vec<PlannedFormula>, OutputError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        // A walk that the flag stopped planned only part of the text.
        if self.cancellation.is_cancelled_exit() {
            return Err(OutputError::Interrupted);
        }
        // Supplied terminators after the last word close the text.
        while self.occurrences.get(self.cursor).is_some_and(is_supplied) {
            self.cursor += 1;
        }
        if self.cursor != self.occurrences.len() {
            return Err(OutputError::Render(
                "mekso projection did not consume every plain occurrence".to_owned(),
            ));
        }
        Ok(self.formulas)
    }

    /// The next occurrence that is not a supplied terminator.
    #[requires(true)]
    #[ensures(ret.is_none_or(|index| index >= self.cursor && index < self.occurrences.len() && !is_supplied(&self.occurrences[index])))]
    fn next_word(&self) -> Option<usize> {
        let mut index = self.cursor;
        while let Some(occurrence) = self.occurrences.get(index) {
            if !is_supplied(occurrence) {
                return Some(index);
            }
            index += 1;
        }
        None
    }

    /// Whether supplied terminators wait before the next word.
    #[requires(true)]
    #[ensures(true)]
    fn has_pending_supplied(&self) -> bool {
        self.occurrences.get(self.cursor).is_some_and(is_supplied)
    }

    /// Consume one word, with the supplied terminators before it.
    #[requires(true)]
    #[ensures(self.error.is_some() || self.cursor > old(self.cursor))]
    fn advance(&mut self) {
        match self.next_word() {
            Some(index) => self.cursor = index + 1,
            None => {
                self.error = Some(OutputError::Render(
                    "mekso projection consumed too many plain occurrences".to_owned(),
                ));
            }
        }
    }

    /// Consume the occurrence of one token of a formula candidate.
    #[requires(self.mode == Mode::Build)]
    #[ensures(self.error.is_some() || self.cursor > old(self.cursor))]
    #[ensures(!self.failed -> self.cursor == old(self.cursor) + 1)]
    fn advance_token(&mut self, token: &Token) {
        // Compact notation cannot hold an attached indicator or emphasis, or a
        // supplied terminator (§4). Failing here instead of at the end of the
        // candidate keeps tokens and occurrences one to one while a candidate
        // builds, so the occurrence of a token is the cursor before it.
        if !matches!(
            token.as_indicators().as_data(),
            WithIndicatorsData::Plain(_)
        ) || self.has_pending_supplied()
        {
            self.failed = true;
        }
        self.advance();
    }

    #[requires(true)]
    #[ensures(ret == (self.mode == Mode::Build && (self.failed || self.error.is_some())))]
    fn abandoned(&self) -> bool {
        self.mode == Mode::Build && (self.failed || self.error.is_some())
    }

    #[requires(true)]
    #[ensures(ret == (self.mode == Mode::Build && !self.failed && self.error.is_none()))]
    fn building(&self) -> bool {
        self.mode == Mode::Build && !self.failed && self.error.is_none()
    }

    #[requires(true)]
    #[ensures(self.failed)]
    fn fail(&mut self) {
        self.failed = true;
    }

    /// The build stack and the cursor before a node.
    #[requires(true)]
    #[ensures(ret.base == self.values.len() && ret.start == self.cursor)]
    fn frame(&self) -> Frame {
        Frame {
            base: self.values.len(),
            start: self.cursor,
        }
    }

    /// The words that the node of `frame` consumed. A node without a word
    /// cannot become notation, so the candidate fails.
    #[requires(frame.start <= self.cursor)]
    #[ensures(ret.is_some_and(|words| words.start == frame.start && words.end == self.cursor) || self.failed)]
    fn frame_words(&mut self, frame: Frame) -> Option<WordSpan> {
        let words = try_new!(WordSpan {
            start: frame.start,
            end: self.cursor,
        })
        .ok();
        if words.is_none() {
            self.fail();
        }
        words
    }

    /// One literal that shows the words of `start..end` as plain shows them.
    /// A failed literal fails the candidate.
    #[requires(end <= self.cursor)]
    #[ensures(ret.is_some() || self.failed)]
    fn literal(&mut self, start: usize, end: usize) -> Option<MeksoExpr> {
        let literal = occurrence_literal(self.occurrences, start, end);
        if literal.is_none() {
            self.fail();
        }
        literal
    }

    /// One literal per word of `start..end`, separated by spaces, as a row
    /// when there is more than one word.
    #[requires(end <= self.cursor)]
    #[ensures(ret.is_some() || self.failed)]
    fn word_literals(&mut self, start: usize, end: usize) -> Option<MeksoExpr> {
        if start >= end {
            self.fail();
            return None;
        }
        let mut items = Vec::with_capacity(2 * (end - start) - 1);
        for index in start..end {
            if index > start {
                items.push(new!(MeksoExpr::Space));
            }
            items.push(self.literal(index, index + 1)?);
        }
        Some(row(items))
    }

    /// The words that a reduced child stands for. A child without words
    /// cannot take part in notation, so the candidate fails.
    #[requires(true)]
    #[ensures(ret.is_some() || self.failed)]
    fn words_of(&mut self, expression: &MeksoExpr) -> Option<WordSpan> {
        let words = expression.words();
        if words.is_none() {
            self.fail();
        }
        words
    }

    /// The words between two connected operands or operators: the connective
    /// with any tense, then `bo`, which stands right before the right child,
    /// because a candidate holds no free modifier.
    #[requires(left.end < right.start && right.end <= self.cursor)]
    #[ensures(ret.is_some() || self.failed)]
    fn bound_connective(
        &mut self,
        left: WordSpan,
        right: WordSpan,
    ) -> Option<(MeksoExpr, MeksoExpr)> {
        let bo = right.start - 1;
        Some((self.literal(left.end, bo)?, self.literal(bo, right.start)?))
    }

    /// The words of a forethought connection of two children inside
    /// `words`: the first connective before the left child, and the `gi`
    /// words between the two.
    #[requires(words.contains(left) && words.contains(right) && left.end <= right.start && words.end <= self.cursor)]
    #[ensures(ret.is_some() || self.failed)]
    fn forethought_words(
        &mut self,
        words: WordSpan,
        left: WordSpan,
        right: WordSpan,
    ) -> Option<(MeksoExpr, MeksoExpr)> {
        Some((
            self.literal(words.start, left.start)?,
            self.literal(left.end, right.start)?,
        ))
    }

    /// Push the result of the node of `frame`, which stands for all the words
    /// that the node consumed, including delimiters that it absorbs.
    #[requires(self.building())]
    #[ensures(self.values.len() == old(self.values.len()) + 1)]
    fn push_reduced(&mut self, words: WordSpan, expression: MeksoExpr) {
        self.push_expr(expression.with_words(words));
    }

    /// Push an operator whose notation the node of `frame` decided.
    #[requires(self.building())]
    #[ensures(self.values.len() == old(self.values.len()) + 1)]
    fn push_named_operator(&mut self, words: WordSpan, display: MeksoExpr) {
        let display = display.with_words(words);
        self.push(Value::Operator(new!(SpannedOperator {
            operator: Operator::Named { display },
            words,
        })));
    }

    #[requires(self.building())]
    #[ensures(self.values.len() == old(self.values.len()) + 1)]
    fn push(&mut self, value: Value) {
        self.values.push(value);
    }

    #[requires(self.building())]
    #[ensures(self.values.len() == old(self.values.len()) + 1)]
    fn push_expr(&mut self, expression: MeksoExpr) {
        self.push(Value::Expr(expression));
    }

    /// Take the values that the children of a node pushed. Any other count
    /// means that the subtree holds a construct without a reduction here, for
    /// example a number inside a tense of a connective, so the candidate fails.
    #[requires(base <= self.values.len())]
    #[ensures(self.values.len() == base)]
    #[ensures(ret.is_some() == (old(self.values.len()) == base + count))]
    #[ensures(ret.is_none() -> self.failed)]
    fn children(&mut self, base: usize, count: usize) -> Option<Children> {
        if self.values.len() != base + count {
            self.values.truncate(base);
            self.failed = true;
            return None;
        }
        Some(Children {
            values: self.values.split_off(base).into_iter(),
        })
    }

    /// All the values that the children of a node pushed.
    #[requires(base <= self.values.len())]
    #[ensures(self.values.len() == base)]
    fn all_children(&mut self, base: usize) -> Children {
        Children {
            values: self.values.split_off(base).into_iter(),
        }
    }

    /// Plain-mode descent into a sumti or selbri. Prose inside a failed mekso,
    /// such as a MOhE sumti, starts outside every mekso again: its letters are
    /// words, and its chains do not inherit the outer operator words.
    #[requires(self.mode == Mode::Plain)]
    #[ensures(self.math_depth == old(self.math_depth) && self.operator_words == old(self.operator_words))]
    fn outside_math(&mut self, descend: impl FnOnce(&mut Self)) {
        let saved = (self.math_depth, self.operator_words);
        self.math_depth = 0;
        self.operator_words = 0;
        descend(self);
        (self.math_depth, self.operator_words) = saved;
    }

    /// Plain-mode descent below an entry role whose compact form failed.
    #[requires(self.mode == Mode::Plain)]
    #[ensures(self.math_depth == old(self.math_depth) && self.operator_words == old(self.operator_words))]
    fn descend_math(&mut self, retain_operator_words: bool, descend: impl FnOnce(&mut Self)) {
        self.math_depth += 1;
        if retain_operator_words {
            self.operator_words += 1;
        }
        descend(self);
        if retain_operator_words {
            self.operator_words -= 1;
        }
        self.math_depth -= 1;
    }

    /// Try to replace the subtree at `node` with one formula. The result is
    /// true when the subtree needs no further descent: it became a formula, or
    /// the projection stopped with an error.
    #[requires(self.mode == Mode::Plain)]
    #[ensures(self.mode == Mode::Plain && self.values.len() == old(self.values.len()))]
    #[ensures(!ret -> self.formulas.len() == old(self.formulas.len()))]
    #[ensures(ret && self.error.is_none() -> self.formulas.len() == old(self.formulas.len()) + 1)]
    fn try_formula<T>(&mut self, node: &T) -> bool
    where
        T: for<'tree> model::TreeWalkable<'tree>,
    {
        if self.error.is_some() {
            return true;
        }
        if self.cancellation.is_cancelled() {
            self.error = Some(OutputError::Interrupted);
            return true;
        }
        let Some(start) = self.next_word() else {
            return false;
        };
        let base = self.values.len();
        self.cursor = start;
        self.mode = Mode::Build;
        self.failed = false;
        node.walk_with(self);
        let built = self.building() && self.values.len() == base + 1;
        self.mode = Mode::Plain;
        self.failed = false;
        let value = if built { self.values.pop() } else { None };
        self.values.truncate(base);
        if self.error.is_some() {
            return true;
        }
        let end = self.cursor;
        let expression = match value {
            Some(Value::Expr(expression)) => Some(expression),
            Some(Value::Operator(operator)) => Some(operator.into_display()),
            Some(Value::Prose(_)) | None => None,
        };
        let words = try_new!(WordSpan { start, end }).ok();
        match (expression, words) {
            (Some(expression), Some(words))
                if self.range_is_compact(start, end)
                    && expression_literals_supported(&expression) =>
            {
                // The formula stands for every word of its range, including
                // the delimiters of a node that passed its child through.
                self.formulas.push(new!(PlannedFormula {
                    start,
                    end,
                    expression: expression.with_words(words),
                }));
                true
            }
            _ => {
                self.cursor = start;
                false
            }
        }
    }

    /// Compact notation needs written words on one line: a supplied
    /// terminator, a recovery marker or a hard break inside it keeps the
    /// source order (§4).
    #[requires(start <= end && end <= self.occurrences.len())]
    #[ensures(true)]
    fn range_is_compact(&self, start: usize, end: usize) -> bool {
        self.occurrences[start..end].iter().all(|occurrence| {
            occurrence.leaves.iter().all(|leaf| {
                leaf.role == BracketSourceFragmentRole::Normal && !leaf.text.contains(['\n', '\r'])
            })
        })
    }

    /// Walk embedded prose in plain mode inside a candidate, then push its
    /// words and nested formulas as one prose value.
    #[requires(self.mode == Mode::Build)]
    #[ensures(self.mode == Mode::Build)]
    #[ensures(self.math_depth == old(self.math_depth) && self.operator_words == old(self.operator_words))]
    #[ensures(self.formulas.len() == old(self.formulas.len()))]
    fn embedded_prose(&mut self, descend: impl FnOnce(&mut Self)) {
        if self.abandoned() {
            return;
        }
        let start = self.cursor;
        let formulas = self.formulas.len();
        let saved = (self.math_depth, self.operator_words);
        // The prose starts outside every mekso: its letters are words again,
        // and its own chains do not inherit the outer operator words.
        self.mode = Mode::Plain;
        self.math_depth = 0;
        self.operator_words = 0;
        descend(self);
        self.mode = Mode::Build;
        (self.math_depth, self.operator_words) = saved;
        let nested = self.formulas.split_off(formulas);
        if self.error.is_some() {
            return;
        }
        match prose_expression(self.occurrences, start, self.cursor, nested) {
            Some(prose) => self.push(Value::Prose(prose)),
            None => self.fail(),
        }
    }
}

/// Words and nested formulas of embedded prose as one row.
#[requires(start <= end && end <= occurrences.len())]
#[requires(formulas.iter().all(|formula| start <= formula.start && formula.end <= end))]
#[ensures(true)]
fn prose_expression(
    occurrences: &[PlainOccurrence],
    start: usize,
    end: usize,
    formulas: Vec<PlannedFormula>,
) -> Option<MeksoExpr> {
    let mut items = Vec::new();
    // The first word of the current stretch of words between formulas.
    let mut words_start = start;
    let mut formulas = formulas.into_iter().peekable();
    let mut index = start;
    while index < end {
        if let Some(formula) = formulas.next_if(|formula| formula.start == index) {
            let data!(PlannedFormula {
                end,
                expression,
                ..
            }) = formula.into_data();
            if words_start < index {
                items.push(occurrence_literal(occurrences, words_start, index)?);
                items.push(new!(MeksoExpr::Space));
            }
            items.push(expression);
            items.push(new!(MeksoExpr::Space));
            index = end;
            words_start = end;
            continue;
        }
        index += 1;
    }
    if words_start < end {
        items.push(occurrence_literal(occurrences, words_start, end)?);
    } else if matches!(
        items.last().map(MeksoExpr::as_data),
        Some(data!(MeksoExpr::Space))
    ) {
        items.pop();
    }
    (!items.is_empty()).then(|| row(items))
}

/// The plain shape of a mekso that decides whether a source-order rendering
/// keeps its operator words (§4).
#[invariant(true)]
#[derive(Default)]
struct MeksoShape {
    operations: usize,
    bihe: bool,
}

impl MeksoShape {
    #[requires(true)]
    #[ensures(true)]
    fn of(node: &model::MeksoSyntax) -> Self {
        let mut shape = Self::default();
        node.walk_with(&mut shape);
        shape
    }

    #[requires(true)]
    #[ensures(ret == (self.operations > 1 || self.bihe))]
    fn retain_operator_words(&self) -> bool {
        self.operations > 1 || self.bihe
    }
}

impl<'tree> model::TreeWalker<'tree> for MeksoShape {
    #[requires(true)]
    #[ensures(self.operations >= old(self.operations) + node.continuations.len())]
    fn walk_infix_mekso(&mut self, node: &'tree model::InfixMeksoSyntax) {
        self.operations += node.continuations.len();
        model::walk::infix_mekso(self, node);
    }

    #[requires(true)]
    #[ensures(self.bihe)]
    fn walk_mekso_precedence_tail(&mut self, node: &'tree model::MeksoPrecedenceTailSyntax) {
        self.bihe = true;
        model::walk::mekso_precedence_tail(self, node);
    }
}

impl<'tree> model::TreeWalker<'tree> for Projection<'_> {
    #[requires(true)]
    #[ensures(self.error.is_some() || self.abandoned() || self.cursor > old(self.cursor))]
    fn walk_atom(&mut self, atom: model::AtomRef<'tree>) {
        let model::AtomRef::Token(token) = atom;
        match self.mode {
            Mode::Plain => self.advance(),
            Mode::Build if self.abandoned() => {}
            Mode::Build => self.advance_token(token),
        }
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_free_modifier(&mut self, node: &'tree model::FreeModifierSyntax) {
        if self.abandoned() {
            return;
        }
        // Only an XI subscript belongs to notation. Any other free modifier
        // keeps the source order (§4).
        if self.mode == Mode::Build && !matches!(node, model::FreeModifierSyntax::XiFreeModifier(_))
        {
            self.fail();
            return;
        }
        model::walk::free_modifier(self, node);
    }

    #[requires(true)]
    #[ensures(self.math_depth == old(self.math_depth))]
    fn walk_sumti(&mut self, node: &'tree model::SumtiSyntax) {
        match self.mode {
            Mode::Plain => self.outside_math(|this| model::walk::sumti(this, node)),
            Mode::Build => self.embedded_prose(|this| model::walk::sumti(this, node)),
        }
    }

    #[requires(true)]
    #[ensures(self.math_depth == old(self.math_depth))]
    fn walk_selbri(&mut self, node: &'tree model::SelbriSyntax) {
        match self.mode {
            Mode::Plain => self.outside_math(|this| model::walk::selbri(this, node)),
            Mode::Build => self.embedded_prose(|this| model::walk::selbri(this, node)),
        }
    }

    // Entry roles (§1). In plain mode each tries a formula, then descends.

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_mekso(&mut self, node: &'tree model::MeksoSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Build {
            model::walk::mekso(self, node);
            return;
        }
        if !self.options.show_elided && self.try_formula(node) {
            return;
        }
        let retain = MeksoShape::of(node).retain_operator_words();
        self.descend_math(retain, |this| model::walk::mekso(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_number_words(&mut self, node: &'tree model::NumberWordsSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            if !self.try_formula(node) {
                model::walk::number_words(self, node);
            }
            return;
        }
        // A number reads its tokens directly. Values inside a composite
        // letter word are not separate operands.
        let frame = self.frame();
        model::walk::number_words(self, node);
        if !self.building() {
            return;
        }
        self.values.truncate(frame.base);
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let parsed = number_tokens(node)
            .and_then(|tokens| number_expression(&tokens, words, self.occurrences));
        let Some(expression) = parsed.or_else(|| self.literal(words.start, words.end)) else {
            return;
        };
        self.push_reduced(words, expression);
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_letter_string(&mut self, node: &'tree model::LetterStringSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            if !(self.math_depth > 0 && self.try_formula(node)) {
                model::walk::letter_string(self, node);
            }
            return;
        }
        let frame = self.frame();
        model::walk::letter_string(self, node);
        if !self.building() {
            return;
        }
        self.values.truncate(frame.base);
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let parsed = parse_letter_string(node).map(|text| identifier(text, false, words));
        let Some(expression) = parsed.or_else(|| self.literal(words.start, words.end)) else {
            return;
        };
        self.push_reduced(words, expression);
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_number_or_letter_words(&mut self, node: &'tree model::NumberOrLetterWordsSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain && self.try_formula(node) {
            return;
        }
        model::walk::number_or_letter_words(self, node);
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_pa_run_quantifier(&mut self, node: &'tree model::PaRunQuantifierSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            // A bare number becomes a formula at the number words. Only an
            // attached XI makes the quantifier itself the candidate.
            if self.options.show_elided || node.free_modifiers.is_empty() || !self.try_formula(node)
            {
                model::walk::pa_run_quantifier(self, node);
            }
            return;
        }
        let frame = self.frame();
        model::walk::pa_run_quantifier(self, node);
        self.reduce_subscripted(frame);
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_number_mekso(&mut self, node: &'tree model::NumberMeksoSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain && !self.options.show_elided && self.try_formula(node) {
            return;
        }
        model::walk::number_mekso(self, node);
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_lerfu_string_mekso(&mut self, node: &'tree model::LerfuStringMeksoSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            if !self.options.show_elided && self.try_formula(node) {
                return;
            }
            self.descend_math(false, |this| model::walk::lerfu_string_mekso(this, node));
            return;
        }
        let frame = self.frame();
        model::walk::lerfu_string_mekso(self, node);
        self.reduce_subscripted(frame);
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_lerfu_string_sumti(&mut self, node: &'tree model::LerfuStringSumtiSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            // A plain letter sumti stays a word. Digits or a subscript make it
            // an identifier.
            let has_numeric_continuation = node.words.continuations.iter().any(|continuation| {
                matches!(
                    &**continuation,
                    model::LetterStringContinuationSyntax::LetterStringPaContinuation(_)
                )
            });
            if !((has_numeric_continuation || !node.free_modifiers.is_empty())
                && self.try_formula(node))
            {
                model::walk::lerfu_string_sumti(self, node);
            }
            return;
        }
        let frame = self.frame();
        model::walk::lerfu_string_sumti(self, node);
        self.reduce_subscripted(frame);
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_mekso_quantifier(&mut self, node: &'tree model::MeksoQuantifierSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            if !self.options.show_elided && self.try_formula(node) {
                return;
            }
            self.descend_math(false, |this| model::walk::mekso_quantifier(this, node));
            return;
        }
        let frame = self.frame();
        model::walk::mekso_quantifier(self, node);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(frame.base, 1)
            .and_then(|mut children| children.expr())
        else {
            return self.fail();
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        // The pair replaces `vei` and a written `ve'o`. It stays even when
        // the body needs no grouping (§2).
        self.push_expr(written_parentheses(words, body));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_mekso_quantifier(&mut self, node: &'tree model::ExpMeksoQuantifierSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            if !self.options.show_elided && self.try_formula(node) {
                return;
            }
            self.descend_math(false, |this| model::walk::exp_mekso_quantifier(this, node));
            return;
        }
        model::walk::exp_mekso_quantifier(self, node);
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_parenthesized_mekso_operand(
        &mut self,
        node: &'tree model::ParenthesizedMeksoOperandSyntax,
    ) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            if !self.options.show_elided && self.try_formula(node) {
                return;
            }
            self.descend_math(false, |this| {
                model::walk::parenthesized_mekso_operand(this, node)
            });
            return;
        }
        let frame = self.frame();
        model::walk::parenthesized_mekso_operand(self, node);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(frame.base, 1)
            .and_then(|mut children| children.expr())
        else {
            return self.fail();
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        // The pair replaces `vei` and a written `ve'o`. It stays even when
        // the body needs no grouping (§2).
        self.push_expr(written_parentheses(words, body));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_atomic_mekso_operator(&mut self, node: &'tree model::AtomicMeksoOperatorSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain && self.operator_words == 0 && self.try_formula(node) {
            return;
        }
        model::walk::atomic_mekso_operator(self, node);
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_mex2(&mut self, node: &'tree model::ExpMex2Syntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            if !self.options.show_elided && self.try_formula(node) {
                return;
            }
            self.descend_math(false, |this| model::walk::exp_mex2(this, node));
            return;
        }
        model::walk::exp_mex2(self, node);
    }

    // Reductions. In plain mode each only descends.

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_infix_mekso(&mut self, node: &'tree model::InfixMeksoSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::infix_mekso(self, node);
        if !self.building() {
            return;
        }
        let count = 1 + 2 * node.continuations.len();
        let Some(children) = self.children(frame.base, count) else {
            return;
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        match fold_infix(children) {
            Some(expression) => self.push_reduced(words, expression),
            None => self.fail(),
        }
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_mekso_precedence(&mut self, node: &'tree model::MeksoPrecedenceSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::mekso_precedence(self, node);
        if !self.building() {
            return;
        }
        let count = if node.tail.is_some() { 3 } else { 1 };
        let Some(children) = self.children(frame.base, count) else {
            return;
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        match fold_infix(children) {
            Some(expression) => self.push_reduced(words, expression),
            None => self.fail(),
        }
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_mex(&mut self, node: &'tree model::ExpMexSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::exp_mex(self, node);
        if !self.building() {
            return;
        }
        let count = 1 + 2 * node.continuations.len();
        let Some(children) = self.children(frame.base, count) else {
            return;
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        match fold_infix(children) {
            Some(expression) => self.push_reduced(words, expression),
            None => self.fail(),
        }
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_mex1(&mut self, node: &'tree model::ExpMex1Syntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::exp_mex1(self, node);
        if !self.building() {
            return;
        }
        let count = if node.tail.is_some() { 3 } else { 1 };
        let Some(children) = self.children(frame.base, count) else {
            return;
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        match fold_infix(children) {
            Some(expression) => self.push_reduced(words, expression),
            None => self.fail(),
        }
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_forethought_call_mekso(&mut self, node: &'tree model::ForethoughtCallMeksoSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::forethought_call_mekso(self, node);
        if !self.building() {
            return;
        }
        let Some(children) = self.children(frame.base, 1 + node.operands.len()) else {
            return;
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        match reduce_call(children) {
            Some(expression) => self.push_reduced(words, expression),
            None => self.fail(),
        }
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_peho_forethought_call_mekso(
        &mut self,
        node: &'tree model::ExpPehoForethoughtCallMeksoSyntax,
    ) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::exp_peho_forethought_call_mekso(self, node);
        if !self.building() {
            return;
        }
        let Some(children) = self.children(frame.base, 1 + node.operands.len()) else {
            return;
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        match reduce_call(children) {
            Some(expression) => self.push_reduced(words, expression),
            None => self.fail(),
        }
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_mekso_operand(&mut self, node: &'tree model::MeksoOperandSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::mekso_operand(self, node);
        if !self.building() {
            return;
        }
        if node.grouped_continuation.is_none() {
            return;
        }
        // `a .e ke b ke'e`: the KE group becomes parentheses after the
        // connective words.
        let Some(mut children) = self.children(frame.base, 2) else {
            return;
        };
        let (Some(left), Some(body)) = (children.expr(), children.expr()) else {
            return self.fail();
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let (Some(left_words), Some(body_words)) = (self.words_of(&left), self.words_of(&body))
        else {
            return;
        };
        // `ke` stands right before the body, because a candidate holds no free
        // modifier. The pair ends with the continuation, after a written
        // `ke'e`.
        let ke = body_words.start - 1;
        let Some(connective) = self.literal(left_words.end, ke) else {
            return;
        };
        let group = new!(WordSpan {
            start: ke,
            end: words.end,
        });
        self.push_reduced(
            words,
            parenthesized(row(vec![
                left,
                new!(MeksoExpr::Space),
                connective,
                new!(MeksoExpr::Space),
                written_parentheses(group, body),
            ])),
        );
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_afterthought_mekso_operand(
        &mut self,
        node: &'tree model::AfterthoughtMeksoOperandSyntax,
    ) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::afterthought_mekso_operand(self, node);
        if !self.building() || node.0.links.is_empty() {
            return;
        }
        let Some(mut children) = self.children(frame.base, 1 + node.0.links.len()) else {
            return;
        };
        let Some(first) = children.expr() else {
            return self.fail();
        };
        let Some(mut previous) = self.words_of(&first) else {
            return;
        };
        let mut items = vec![first];
        for _ in &node.0.links {
            // The connective words lie between two operands.
            let Some((operand, words)) = children
                .expr()
                .and_then(|operand| operand.words().map(|words| (operand, words)))
            else {
                return self.fail();
            };
            let Some(connective) = self.literal(previous.end, words.start) else {
                return;
            };
            items.push(new!(MeksoExpr::Space));
            items.push(connective);
            items.push(new!(MeksoExpr::Space));
            items.push(operand);
            previous = words;
        }
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        self.push_reduced(words, parenthesized(row(items)));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_bound_mekso_operand(&mut self, node: &'tree model::BoundMeksoOperandSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::bound_mekso_operand(self, node);
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(frame.base, 2) else {
            return;
        };
        let (Some(left), Some(right)) = (children.expr(), children.expr()) else {
            return self.fail();
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let (Some(left_words), Some(right_words)) = (self.words_of(&left), self.words_of(&right))
        else {
            return;
        };
        let Some((connective, bo)) = self.bound_connective(left_words, right_words) else {
            return;
        };
        self.push_reduced(
            words,
            parenthesized(row(vec![
                left,
                new!(MeksoExpr::Space),
                connective,
                new!(MeksoExpr::Space),
                bo,
                new!(MeksoExpr::Space),
                right,
            ])),
        );
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_forethought_mekso_operand(
        &mut self,
        node: &'tree model::ForethoughtMeksoOperandSyntax,
    ) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::forethought_mekso_operand(self, node);
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(frame.base, 2) else {
            return;
        };
        let (Some(left), Some(right)) = (children.expr(), children.expr()) else {
            return self.fail();
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let (Some(left_words), Some(right_words)) = (self.words_of(&left), self.words_of(&right))
        else {
            return;
        };
        let Some((gek, gik)) = self.forethought_words(words, left_words, right_words) else {
            return;
        };
        self.push_reduced(words, forethought(gek, left, gik, right));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_forethought_mex_operand(
        &mut self,
        node: &'tree model::ExpForethoughtMexOperandSyntax,
    ) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::exp_forethought_mex_operand(self, node);
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(frame.base, 2) else {
            return;
        };
        let (Some(left), Some(right)) = (children.expr(), children.expr()) else {
            return self.fail();
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let (Some(left_words), Some(right_words)) = (self.words_of(&left), self.words_of(&right))
        else {
            return;
        };
        let Some((gek, gik)) = self.forethought_words(words, left_words, right_words) else {
            return;
        };
        self.push_reduced(words, forethought(gek, left, gik, right));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_lahe_qualified_mekso_operand(
        &mut self,
        node: &'tree model::LaheQualifiedMeksoOperandSyntax,
    ) {
        self.reduce_named_group(|this| model::walk::lahe_qualified_mekso_operand(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_qualified_mekso_operand(&mut self, node: &'tree model::QualifiedMeksoOperandSyntax) {
        self.reduce_named_group(|this| model::walk::qualified_mekso_operand(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_scalar_negated_mekso_operand(
        &mut self,
        node: &'tree model::ScalarNegatedMeksoOperandSyntax,
    ) {
        self.reduce_named_group(|this| model::walk::scalar_negated_mekso_operand(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_nahe_bo_mex_operand(&mut self, node: &'tree model::ExpNaheBoMexOperandSyntax) {
        self.reduce_named_group(|this| model::walk::exp_nahe_bo_mex_operand(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_nahe_mex_operand(&mut self, node: &'tree model::ExpNaheMexOperandSyntax) {
        self.reduce_named_group(|this| model::walk::exp_nahe_mex_operand(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_lahe_mex_operand(&mut self, node: &'tree model::ExpLaheMexOperandSyntax) {
        self.reduce_named_group(|this| model::walk::exp_lahe_mex_operand(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_sumti_mekso_operand(&mut self, node: &'tree model::SumtiMeksoOperandSyntax) {
        self.reduce_prose_group(|this| model::walk::sumti_mekso_operand(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_selbri_mekso_operand(&mut self, node: &'tree model::SelbriMeksoOperandSyntax) {
        self.reduce_prose_group(|this| model::walk::selbri_mekso_operand(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_parenthesized_mex(&mut self, node: &'tree model::ExpParenthesizedMexSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::exp_parenthesized_mex(self, node);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(frame.base, 1)
            .and_then(|mut children| children.expr())
        else {
            return self.fail();
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        // The pair replaces `vei` and a written `ve'o`. It stays even when
        // the body needs no grouping (§2).
        self.push_expr(written_parentheses(words, body));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_array_mekso_operand(&mut self, node: &'tree model::ArrayMeksoOperandSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::array_mekso_operand(self, node);
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(frame.base, node.expressions.len()) else {
            return;
        };
        let mut elements = Vec::with_capacity(node.expressions.len());
        for _ in 0..node.expressions.len() {
            let Some(element) = children.expr() else {
                return self.fail();
            };
            elements.push(element);
        }
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        self.push_expr(new!(MeksoExpr::Vector { elements, words }));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_primitive_mekso_operator(&mut self, node: &'tree model::PrimitiveMeksoOperatorSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::primitive_mekso_operator(self, node);
        if !self.building() || self.children(frame.base, 0).is_none() {
            return;
        }
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let Some(operator) =
            Operator::from_token(&node.0.value, || self.literal(words.start, words.end))
        else {
            return;
        };
        self.push(Value::Operator(new!(SpannedOperator { operator, words })));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_experimental_connective_mekso_operator(
        &mut self,
        node: &'tree model::ExperimentalConnectiveMeksoOperatorSyntax,
    ) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::experimental_connective_mekso_operator(self, node);
        if !self.building() || self.children(frame.base, 0).is_none() {
            return;
        }
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let Some(display) = self.literal(words.start, words.end) else {
            return;
        };
        self.push_named_operator(words, display);
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_converted_mekso_operator(&mut self, node: &'tree model::ConvertedMeksoOperatorSyntax) {
        self.reduce_prefixed_operator(|this| model::walk::converted_mekso_operator(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_scalar_negated_mekso_operator(
        &mut self,
        node: &'tree model::ScalarNegatedMeksoOperatorSyntax,
    ) {
        self.reduce_prefixed_operator(|this| {
            model::walk::scalar_negated_mekso_operator(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_grouped_mekso_operator(&mut self, node: &'tree model::GroupedMeksoOperatorSyntax) {
        self.reduce_prefixed_operator(|this| model::walk::grouped_mekso_operator(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_selbri_mekso_operator(&mut self, node: &'tree model::SelbriMeksoOperatorSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::selbri_mekso_operator(self, node);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(frame.base, 1)
            .and_then(|mut children| children.prose())
        else {
            return self.fail();
        };
        let (Some(words), Some(body_words)) = (self.frame_words(frame), self.words_of(&body))
        else {
            return;
        };
        let Some(introducer) = self.word_literals(words.start, body_words.start) else {
            return;
        };
        self.push_named_operator(
            words,
            new!(MeksoExpr::NamedGroup {
                introducer: Box::new(introducer),
                body: Box::new(body),
                words,
            }),
        );
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_operand_mekso_operator(&mut self, node: &'tree model::OperandMeksoOperatorSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::operand_mekso_operator(self, node);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(frame.base, 1)
            .and_then(|mut children| children.expr())
        else {
            return self.fail();
        };
        let (Some(words), Some(body_words)) = (self.frame_words(frame), self.words_of(&body))
        else {
            return;
        };
        // `ma'o fy` names the function f, which absorbs the MAhO. Any other
        // operand keeps its MAhO.
        let display = if matches!(body.as_data(), data!(MeksoExpr::Identifier { .. })) {
            body
        } else {
            let Some(introducer) = self.word_literals(words.start, body_words.start) else {
                return;
            };
            new!(MeksoExpr::NamedGroup {
                introducer: Box::new(introducer),
                body: Box::new(body),
                words,
            })
        };
        self.push_named_operator(words, display);
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_bound_mekso_operator(&mut self, node: &'tree model::BoundMeksoOperatorSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::bound_mekso_operator(self, node);
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(frame.base, 2) else {
            return;
        };
        let (Some(left), Some(right)) = (children.operator(), children.operator()) else {
            return self.fail();
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let Some((connective, bo)) = self.bound_connective(left.words, right.words) else {
            return;
        };
        self.push_named_operator(
            words,
            parenthesized(row(vec![
                left.into_display(),
                new!(MeksoExpr::Space),
                connective,
                new!(MeksoExpr::Space),
                bo,
                new!(MeksoExpr::Space),
                right.into_display(),
            ])),
        );
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_forethought_mekso_operator(
        &mut self,
        node: &'tree model::ForethoughtMeksoOperatorSyntax,
    ) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::forethought_mekso_operator(self, node);
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(frame.base, 2) else {
            return;
        };
        let (Some(left), Some(right)) = (children.operator(), children.operator()) else {
            return self.fail();
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let Some((guhek, gik)) = self.forethought_words(words, left.words, right.words) else {
            return;
        };
        self.push_named_operator(
            words,
            forethought(guhek, left.into_display(), gik, right.into_display()),
        );
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_mekso_operator(&mut self, node: &'tree model::MeksoOperatorSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::mekso_operator(self, node);
        if !self.building() || node.continuations.is_empty() {
            return;
        }
        let Some(mut children) = self.children(frame.base, 1 + node.continuations.len()) else {
            return;
        };
        let Some(leading) = children.operator() else {
            return self.fail();
        };
        let mut previous = leading.words;
        let mut items = vec![leading.into_display()];
        for continuation in &node.continuations {
            let Some(operator) = children.operator() else {
                return self.fail();
            };
            let operator_words = operator.words;
            items.push(new!(MeksoExpr::Space));
            match &**continuation {
                model::MeksoOperatorContinuationSyntax::AfterthoughtMeksoOperatorContinuation(
                    _,
                ) => {
                    let Some(connective) = self.literal(previous.end, operator_words.start) else {
                        return;
                    };
                    items.push(connective);
                    items.push(new!(MeksoExpr::Space));
                    items.push(operator.into_display());
                    previous = operator_words;
                }
                model::MeksoOperatorContinuationSyntax::GroupedMeksoOperatorContinuation(part) => {
                    // `ke` stands right before the operator, because a
                    // candidate holds no free modifier, and a written `ke'e`
                    // right after it. The pair replaces both.
                    let ke = operator_words.start - 1;
                    let Some(connective) = self.literal(previous.end, ke) else {
                        return;
                    };
                    let group = new!(WordSpan {
                        start: ke,
                        end: operator_words.end + usize::from(part.kehe.is_some()),
                    });
                    items.push(connective);
                    items.push(new!(MeksoExpr::Space));
                    items.push(written_parentheses(group, operator.into_display()));
                    previous = group;
                }
            }
        }
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        self.push_named_operator(words, parenthesized(row(items)));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_rp_parts(&mut self, node: &'tree model::ExpRpPartsSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::exp_rp_parts(self, node);
        if !self.building() {
            return;
        }
        let Some(children) = self.children(frame.base, 1 + 2 * node.tails.len()) else {
            return;
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        match fold_postfix(children) {
            Some(expression) => self.push_reduced(words, expression),
            None => self.fail(),
        }
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_reverse_polish_parts(&mut self, node: &'tree model::ReversePolishPartsSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::reverse_polish_parts(self, node);
        if !self.building() {
            return;
        }
        let Some(children) = self.children(frame.base, 1 + 2 * node.tails.len()) else {
            return;
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        match fold_postfix(children) {
            Some(expression) => self.push_reduced(words, expression),
            None => self.fail(),
        }
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_reverse_polish_mex(&mut self, node: &'tree model::ExpReversePolishMexSyntax) {
        self.reduce_introduced(|this| model::walk::exp_reverse_polish_mex(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_reverse_polish_mekso(&mut self, node: &'tree model::ReversePolishMeksoSyntax) {
        self.reduce_introduced(|this| model::walk::reverse_polish_mekso(this, node));
    }
}

impl Projection<'_> {
    /// Attach the XI subscripts that follow a number or letter string.
    #[requires(true)]
    #[ensures(true)]
    fn reduce_subscripted(&mut self, frame: Frame) {
        if !self.building() {
            return;
        }
        let mut children = self.all_children(frame.base);
        let Some(mut expression) = children.expr() else {
            return self.fail();
        };
        for value in children.values {
            let Value::Expr(index) = value else {
                return self.fail();
            };
            expression = attach_xi(expression, index);
        }
        // The result also stands for a BOI after the base or the last index
        // (§3.3).
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        self.push_reduced(words, expression);
    }

    /// A qualifier word before one operand: `la'e`, `na'e bo`, a scalar
    /// negator. Each qualifier word stays a separate literal.
    #[requires(true)]
    #[ensures(true)]
    fn reduce_named_group(&mut self, descend: impl FnOnce(&mut Self)) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        descend(self);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(frame.base, 1)
            .and_then(|mut children| children.expr())
        else {
            return self.fail();
        };
        self.push_named_group(frame, body);
    }

    /// A MOhE sumti or a NIhE selbri as an operand.
    #[requires(true)]
    #[ensures(true)]
    fn reduce_prose_group(&mut self, descend: impl FnOnce(&mut Self)) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        descend(self);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(frame.base, 1)
            .and_then(|mut children| children.prose())
        else {
            return self.fail();
        };
        self.push_named_group(frame, body);
    }

    /// The words before `body` introduce it, and a closer after it is
    /// absorbed.
    #[requires(self.building())]
    #[ensures(true)]
    fn push_named_group(&mut self, frame: Frame, body: MeksoExpr) {
        let (Some(words), Some(body_words)) = (self.frame_words(frame), self.words_of(&body))
        else {
            return;
        };
        let Some(introducer) = self.word_literals(words.start, body_words.start) else {
            return;
        };
        self.push_reduced(
            words,
            new!(MeksoExpr::NamedGroup {
                introducer: Box::new(introducer),
                body: Box::new(body),
                words,
            }),
        );
    }

    /// A word before one operator: `se`, a scalar negator, `ke`. A `ke'e`
    /// after the operator is absorbed.
    #[requires(true)]
    #[ensures(true)]
    fn reduce_prefixed_operator(&mut self, descend: impl FnOnce(&mut Self)) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        descend(self);
        if !self.building() {
            return;
        }
        let Some(inner) = self
            .children(frame.base, 1)
            .and_then(|mut children| children.operator())
        else {
            return self.fail();
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let Some(word) = self.word_literals(words.start, inner.words.start) else {
            return;
        };
        self.push_named_operator(
            words,
            parenthesized(row(vec![
                word,
                new!(MeksoExpr::Space),
                inner.into_display(),
            ])),
        );
    }

    /// A reverse Polish expression after its `fu'a`.
    #[requires(true)]
    #[ensures(true)]
    fn reduce_introduced(&mut self, descend: impl FnOnce(&mut Self)) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        descend(self);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(frame.base, 1)
            .and_then(|mut children| children.expr())
        else {
            return self.fail();
        };
        let (Some(words), Some(body_words)) = (self.frame_words(frame), self.words_of(&body))
        else {
            return;
        };
        let Some(introducer) = self.word_literals(words.start, body_words.start) else {
            return;
        };
        self.push_reduced(words, row(vec![introducer, new!(MeksoExpr::Space), body]));
    }
}

/// The recovered walker locates candidates and keeps recovery items as
/// barriers. A candidate without recovery items converts to the strict model
/// and runs through the shared reductions.
#[invariant(true)]
struct RecoveredProjection<'o> {
    inner: Projection<'o>,
    recovery: jbotci_tree::RecoveryProjection,
}

impl RecoveredProjection<'_> {
    /// Supplied terminators before a word are non-recovery items for the
    /// marker deduplication, exactly as in the plain projection.
    #[requires(true)]
    #[ensures(true)]
    fn separate_pending_supplied(&mut self) {
        if self.inner.has_pending_supplied() {
            self.recovery.separate();
        }
    }

    #[requires(self.inner.mode == Mode::Plain)]
    #[ensures(self.inner.mode == Mode::Plain)]
    fn try_valid<T: RecoveredMeksoNode>(&mut self, node: &T) -> bool {
        self.separate_pending_supplied();
        let Ok(valid) = node.clone().into_valid() else {
            return false;
        };
        self.try_converted(&valid)
    }

    #[requires(self.inner.mode == Mode::Plain)]
    #[ensures(self.inner.mode == Mode::Plain)]
    fn try_converted<T>(&mut self, valid: &T) -> bool
    where
        T: for<'tree> model::TreeWalkable<'tree>,
    {
        let replaced = self.inner.try_formula(valid);
        if replaced {
            self.recovery.separate();
        }
        replaced
    }

    #[requires(self.inner.mode == Mode::Plain)]
    #[ensures(self.inner.math_depth == old(self.inner.math_depth))]
    fn descend_math(&mut self, retain_operator_words: bool, descend: impl FnOnce(&mut Self)) {
        self.inner.math_depth += 1;
        if retain_operator_words {
            self.inner.operator_words += 1;
        }
        descend(self);
        if retain_operator_words {
            self.inner.operator_words -= 1;
        }
        self.inner.math_depth -= 1;
    }
}

#[contract_trait]
trait RecoveredMeksoNode: Clone {
    type Valid: for<'tree> model::TreeWalkable<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn into_valid(self) -> Result<Self::Valid, recovered::RecoveryConversionError>;
}

macro_rules! recovered_mekso_node {
    ($name:ident) => {
        #[contract_trait]
        impl RecoveredMeksoNode for recovered::$name {
            type Valid = model::$name;

            #[requires(true)]
            #[ensures(true)]
            fn into_valid(self) -> Result<Self::Valid, recovered::RecoveryConversionError> {
                self.try_into_valid()
            }
        }
    };
}

recovered_mekso_node!(MeksoSyntax);
recovered_mekso_node!(NumberWordsSyntax);
recovered_mekso_node!(NumberOrLetterWordsSyntax);
recovered_mekso_node!(PaRunQuantifierSyntax);
recovered_mekso_node!(MeksoQuantifierSyntax);
recovered_mekso_node!(ExpMeksoQuantifierSyntax);
recovered_mekso_node!(NumberMeksoSyntax);
recovered_mekso_node!(LerfuStringMeksoSyntax);
recovered_mekso_node!(LerfuStringSumtiSyntax);
recovered_mekso_node!(ParenthesizedMeksoOperandSyntax);
recovered_mekso_node!(AtomicMeksoOperatorSyntax);
recovered_mekso_node!(ExpMex2Syntax);
recovered_mekso_node!(LetterStringSyntax);

impl<'tree> recovered::TreeWalker<'tree> for RecoveredProjection<'_> {
    #[requires(true)]
    #[ensures(self.inner.math_depth == old(self.inner.math_depth))]
    fn walk_sumti(&mut self, node: &'tree recovered::SumtiSyntax) {
        let saved = (self.inner.math_depth, self.inner.operator_words);
        self.inner.math_depth = 0;
        self.inner.operator_words = 0;
        recovered::walk::sumti(self, node);
        (self.inner.math_depth, self.inner.operator_words) = saved;
    }

    #[requires(true)]
    #[ensures(self.inner.math_depth == old(self.inner.math_depth))]
    fn walk_selbri(&mut self, node: &'tree recovered::SelbriSyntax) {
        let saved = (self.inner.math_depth, self.inner.operator_words);
        self.inner.math_depth = 0;
        self.inner.operator_words = 0;
        recovered::walk::selbri(self, node);
        (self.inner.math_depth, self.inner.operator_words) = saved;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_atom(&mut self, atom: recovered::AtomRef<'tree>) {
        let recovered::AtomRef::Token(_token) = atom;
        self.recovery.separate();
        self.inner.advance();
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_recovered_error(&mut self, item: &'tree jbotci_syntax::SyntaxRecoveryItem) {
        if self.recovery.include(item) {
            self.separate_pending_supplied();
            self.inner.advance();
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso(&mut self, node: &'tree recovered::MeksoSyntax) {
        let valid = node.clone().into_valid().ok();
        if let Some(valid) = &valid
            && !self.inner.options.show_elided
        {
            self.separate_pending_supplied();
            if self.try_converted(valid) {
                return;
            }
        }
        let retain = valid
            .as_ref()
            .is_some_and(|valid| MeksoShape::of(valid).retain_operator_words());
        self.descend_math(retain, |this| recovered::walk::mekso(this, node));
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_number_words(&mut self, node: &'tree recovered::NumberWordsSyntax) {
        if !self.try_valid(node) {
            recovered::walk::number_words(self, node);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_number_or_letter_words(&mut self, node: &'tree recovered::NumberOrLetterWordsSyntax) {
        if !self.try_valid(node) {
            recovered::walk::number_or_letter_words(self, node);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_pa_run_quantifier(&mut self, node: &'tree recovered::PaRunQuantifierSyntax) {
        if self.inner.options.show_elided
            || node.free_modifiers.payload().is_empty()
            || !self.try_valid(node)
        {
            recovered::walk::pa_run_quantifier(self, node);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso_quantifier(&mut self, node: &'tree recovered::MeksoQuantifierSyntax) {
        if !self.inner.options.show_elided && self.try_valid(node) {
            return;
        }
        self.descend_math(false, |this| recovered::walk::mekso_quantifier(this, node));
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_mekso_quantifier(&mut self, node: &'tree recovered::ExpMeksoQuantifierSyntax) {
        if !self.inner.options.show_elided && self.try_valid(node) {
            return;
        }
        self.descend_math(false, |this| {
            recovered::walk::exp_mekso_quantifier(this, node)
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_number_mekso(&mut self, node: &'tree recovered::NumberMeksoSyntax) {
        if !self.inner.options.show_elided && self.try_valid(node) {
            return;
        }
        recovered::walk::number_mekso(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_lerfu_string_mekso(&mut self, node: &'tree recovered::LerfuStringMeksoSyntax) {
        if !self.inner.options.show_elided && self.try_valid(node) {
            return;
        }
        self.descend_math(false, |this| {
            recovered::walk::lerfu_string_mekso(this, node)
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_lerfu_string_sumti(&mut self, node: &'tree recovered::LerfuStringSumtiSyntax) {
        let has_numeric_continuation = match &**node.words.payload() {
            recovered::Recovered::Valid(words) => {
                words.continuations.payload().iter().any(|continuation| {
                    matches!(
                        &**continuation,
                        recovered::Recovered::Valid(continuation)
                            if matches!(
                                &**continuation,
                                recovered::LetterStringContinuationSyntax::LetterStringPaContinuation(_)
                            )
                    )
                })
            }
            recovered::Recovered::Error(_) => false,
        };
        if (has_numeric_continuation || !node.free_modifiers.payload().is_empty())
            && self.try_valid(node)
        {
            return;
        }
        recovered::walk::lerfu_string_sumti(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_parenthesized_mekso_operand(
        &mut self,
        node: &'tree recovered::ParenthesizedMeksoOperandSyntax,
    ) {
        if !self.inner.options.show_elided && self.try_valid(node) {
            return;
        }
        self.descend_math(false, |this| {
            recovered::walk::parenthesized_mekso_operand(this, node)
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_atomic_mekso_operator(&mut self, node: &'tree recovered::AtomicMeksoOperatorSyntax) {
        if self.inner.operator_words == 0 && self.try_valid(node) {
            return;
        }
        recovered::walk::atomic_mekso_operator(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_letter_string(&mut self, node: &'tree recovered::LetterStringSyntax) {
        if self.inner.math_depth > 0 && self.try_valid(node) {
            return;
        }
        recovered::walk::letter_string(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_mex2(&mut self, node: &'tree recovered::ExpMex2Syntax) {
        if !self.inner.options.show_elided && self.try_valid(node) {
            return;
        }
        self.descend_math(false, |this| recovered::walk::exp_mex2(this, node));
    }
}

/// Fold `first (operator operand)*` to the left (§2): every continuation takes
/// the accumulated result as its left operand.
#[requires(true)]
#[ensures(true)]
fn fold_infix(mut children: Children) -> Option<MeksoExpr> {
    let mut expression = children.expr()?;
    while children.values.len() > 0 {
        let operator = children.operator()?;
        let right = children.expr()?;
        expression = make_infix(expression, operator, right);
    }
    Some(expression)
}

/// Fold reverse Polish parts: each tail is a right operand and an operator.
#[requires(true)]
#[ensures(true)]
fn fold_postfix(mut children: Children) -> Option<MeksoExpr> {
    let mut expression = children.expr()?;
    while children.values.len() > 0 {
        let right = children.expr()?;
        let operator = children.operator()?.into_display();
        let words = span(&expression, &operator);
        expression = new!(MeksoExpr::Postfix {
            left: Box::new(expression),
            right: Box::new(right),
            operator: Box::new(operator),
            words,
        });
    }
    Some(expression)
}

/// An operator applied to its operands in forethought.
#[requires(true)]
#[ensures(true)]
fn reduce_call(mut children: Children) -> Option<MeksoExpr> {
    let function = children.operator()?;
    let mut arguments = Vec::new();
    for value in children.values {
        let Value::Expr(argument) = value else {
            return None;
        };
        arguments.push(argument);
    }
    (!arguments.is_empty()).then(|| make_call(function, arguments))
}

/// `ga a gi b` and similar forethought connections keep their words.
#[requires(first.words().is_some() && second.words().is_some())]
#[ensures(matches!(ret.as_data(), data!(MeksoExpr::Group { .. })))]
fn forethought(
    first_word: MeksoExpr,
    first: MeksoExpr,
    second_word: MeksoExpr,
    second: MeksoExpr,
) -> MeksoExpr {
    parenthesized(row(vec![
        first_word,
        new!(MeksoExpr::Space),
        first,
        new!(MeksoExpr::Space),
        second_word,
        new!(MeksoExpr::Space),
        second,
    ]))
}

/// The items in order. A row stands for the words from its first item to its
/// last, and both stand for words.
#[requires(!items.is_empty())]
#[requires(items[0].words().is_some() && items[items.len() - 1].words().is_some())]
#[ensures(old(items.len()) == 1 || matches!(ret.as_data(), data!(MeksoExpr::Row { .. })))]
fn row(items: Vec<MeksoExpr>) -> MeksoExpr {
    if items.len() == 1 {
        return items.into_iter().next().expect("one row item");
    }
    let words = span(&items[0], &items[items.len() - 1]);
    new!(MeksoExpr::Row { items, words })
}

/// The words from the first word of `first` to the last word of `last`.
#[requires(first.words().is_some_and(|first| last.words().is_some_and(|last| first.start <= last.start && first.end <= last.end)))]
#[ensures(ret.start == first.words().expect("checked").start && ret.end == last.words().expect("checked").end)]
fn span(first: &MeksoExpr, last: &MeksoExpr) -> WordSpan {
    WordSpan::through(
        first.words().expect("the precondition gives words"),
        last.words().expect("the precondition gives words"),
    )
}

/// Parentheses that the notation supplies for reading (§2).
#[requires(body.words().is_some())]
#[ensures(matches!(ret.as_data(), data!(MeksoExpr::Group { kind: GroupKind::Parentheses, origin: NotationOrigin::Supplied, .. })))]
fn parenthesized(body: MeksoExpr) -> MeksoExpr {
    new!(MeksoExpr::Group {
        kind: GroupKind::Parentheses,
        origin: NotationOrigin::Supplied,
        body: Box::new(body),
    })
}

/// Parentheses that replace the written delimiters of `words`, such as
/// `vei ... ve'o`.
#[requires(body.words().is_some_and(|inner| words.contains(inner)))]
#[ensures(ret.words() == Some(words))]
fn written_parentheses(words: WordSpan, body: MeksoExpr) -> MeksoExpr {
    new!(MeksoExpr::Group {
        kind: GroupKind::Parentheses,
        origin: NotationOrigin::Written { words },
        body: Box::new(body),
    })
}

/// One literal that shows the words of `start..end` as plain shows them, one
/// part per leaf. A leaf that a literal cannot hold gives none.
#[requires(end <= occurrences.len())]
#[ensures(ret.as_ref().is_none_or(|literal| literal.words().is_some_and(|words| words.start == start && words.end == end)))]
fn occurrence_literal(
    occurrences: &[PlainOccurrence],
    start: usize,
    end: usize,
) -> Option<MeksoExpr> {
    let words = try_new!(WordSpan { start, end }).ok()?;
    let parts = occurrences[start..end]
        .iter()
        .flat_map(|occurrence| &occurrence.leaves)
        .map(|leaf| leaf.text.clone())
        .collect();
    try_new!(MeksoExpr::Literal { parts, words }).ok()
}

/// The words of tokens `range` of a token run that starts at occurrence
/// `first`. A candidate keeps tokens and occurrences one to one.
#[requires(range.start < range.end)]
#[ensures(ret.start == first + range.start && ret.end == first + range.end)]
fn token_words(first: usize, range: std::ops::Range<usize>) -> WordSpan {
    new!(WordSpan {
        start: first + range.start,
        end: first + range.end,
    })
}

#[requires(!text.is_empty())]
#[ensures(ret.words() == Some(words))]
fn numeral(text: String, words: WordSpan) -> MeksoExpr {
    new!(MeksoExpr::Numeral {
        text,
        origin: NotationOrigin::Written { words },
    })
}

/// A numeral that no word stands for, such as the 1 of `ji'i` alone (§3.3).
#[requires(!text.is_empty())]
#[ensures(ret.words().is_none())]
fn supplied_numeral(text: String) -> MeksoExpr {
    new!(MeksoExpr::Numeral {
        text,
        origin: NotationOrigin::Supplied,
    })
}

#[requires(!text.is_empty())]
#[ensures(ret.words() == Some(words))]
fn identifier(text: String, upright: bool, words: WordSpan) -> MeksoExpr {
    new!(MeksoExpr::Identifier {
        text,
        upright,
        words
    })
}

#[requires(!text.is_empty())]
#[ensures(ret.words() == Some(words))]
fn operator_symbol(text: &str, words: WordSpan) -> MeksoExpr {
    new!(MeksoExpr::Operator {
        text: text.to_owned(),
        words,
    })
}

/// Whether every literal can go into TeX `\text{...}` and MathML `mtext`.
#[requires(true)]
#[ensures(true)]
fn expression_literals_supported(root: &MeksoExpr) -> bool {
    let mut pending = vec![root];
    while let Some(expression) = pending.pop() {
        match expression.as_data() {
            data!(MeksoExpr::Literal { parts, .. }) => {
                if parts.iter().flat_map(|part| part.chars()).any(|character| {
                    matches!(character, '\\' | '^' | '~') || character.is_control()
                }) {
                    return false;
                }
            }
            data!(MeksoExpr::Numeral { .. })
            | data!(MeksoExpr::Identifier { .. })
            | data!(MeksoExpr::Operator { .. })
            | data!(MeksoExpr::Space) => {}
            data!(MeksoExpr::Row { items, .. }) => pending.extend(items),
            data!(MeksoExpr::Group { body, .. })
            | data!(MeksoExpr::Signed { body, .. })
            | data!(MeksoExpr::Prefix { body, .. }) => pending.push(body),
            data!(MeksoExpr::Chain { first, links, .. }) => {
                pending.push(first);
                pending.extend(links.iter().map(|link| &link.operand));
            }
            data!(MeksoExpr::Fraction {
                numerator,
                denominator,
                ..
            }) => {
                pending.push(numerator);
                pending.push(denominator);
            }
            data!(MeksoExpr::Power { base, exponent, .. }) => {
                pending.push(base);
                pending.push(exponent);
            }
            data!(MeksoExpr::Root {
                radicand,
                index,
                ..
            }) => {
                pending.push(radicand);
                pending.extend(index.as_deref());
            }
            data!(MeksoExpr::Index { base, index, .. }) => {
                pending.push(base);
                pending.push(index);
            }
            data!(MeksoExpr::Repeat { prefix, .. })
            | data!(MeksoExpr::Overline { body: prefix, .. }) => pending.push(prefix),
            data!(MeksoExpr::Call {
                function,
                arguments,
                ..
            }) => {
                pending.push(function);
                pending.extend(arguments);
            }
            data!(MeksoExpr::Vector { elements, .. }) => pending.extend(elements),
            data!(MeksoExpr::Postfix {
                left,
                right,
                operator,
                ..
            }) => {
                pending.push(left);
                pending.push(right);
                pending.push(operator);
            }
            data!(MeksoExpr::NamedGroup {
                introducer,
                body,
                ..
            }) => {
                pending.push(introducer);
                pending.push(body);
            }
        }
    }
    true
}

/// One infix operation of the left fold (§2).
#[requires(left.words().is_some_and(|left| right.words().is_some_and(|right| left.end <= right.start)))]
#[ensures(ret.words().is_some_and(|words| Some(words.start) == old(left.words().map(|left| left.start))
    && Some(words.end) == old(right.words().map(|right| right.end))))]
fn make_infix(left: MeksoExpr, operator: SpannedOperator, right: MeksoExpr) -> MeksoExpr {
    // The operation stands for its operands and the operator word between
    // them.
    let words = span(&left, &right);
    let data!(SpannedOperator { operator, .. }) = operator.into_data();
    match operator {
        Operator::Add => chain(left, HorizontalOperator::Add, right),
        Operator::Subtract => chain(left, HorizontalOperator::Subtract, right),
        Operator::Multiply => chain(left, HorizontalOperator::Multiply, right),
        Operator::Ratio => chain(left, HorizontalOperator::Ratio, right),
        Operator::Divide => new!(MeksoExpr::Fraction {
            kind: FractionKind::Division,
            numerator: Box::new(left),
            denominator: Box::new(right),
            words,
        }),
        Operator::Power { .. } => new!(MeksoExpr::Power {
            base: Box::new(script_base(left)),
            exponent: Box::new(right),
            words,
        }),
        // `a fe'a b` is the b-th root of a.
        Operator::Root { .. } => new!(MeksoExpr::Root {
            radicand: Box::new(left),
            index: Some(Box::new(right)),
            words,
        }),
        Operator::RadixBase { word } => {
            if is_decimal_numeral(&left) && is_unsigned_decimal(&right) {
                new!(MeksoExpr::Index {
                    kind: IndexKind::Base,
                    base: Box::new(script_base(left)),
                    index: Box::new(right),
                    words,
                })
            } else {
                named_infix(left, word, right)
            }
        }
        Operator::Negate { word } => named_infix(left, word, right),
        Operator::Named { display } => named_infix(left, display, right),
    }
}

/// Extend a flat chain of the same level, or start a new one. The exact fold
/// stays in the model: a coalesced chain is a left fold, and every other child
/// keeps its parentheses.
#[requires(true)]
#[ensures(matches!(ret.as_data(), data!(MeksoExpr::Chain { .. })))]
fn chain(left: MeksoExpr, operator: HorizontalOperator, right: MeksoExpr) -> MeksoExpr {
    let level = operator.level();
    let words = span(&left, &right);
    let right = fence_chain_operand(right, level, true);
    match left.into_data() {
        data!(MeksoExpr::Chain {
            first, mut links, ..
        }) if level != 0 && links[0].operator.level() == level => {
            links.push(ChainLink {
                operator,
                operand: right,
            });
            new!(MeksoExpr::Chain {
                first,
                links,
                words
            })
        }
        left => new!(MeksoExpr::Chain {
            first: Box::new(fence_chain_operand(
                MeksoExpr::from_data(left),
                level,
                false
            )),
            links: vec![ChainLink {
                operator,
                operand: right,
            }],
            words,
        }),
    }
}

/// Parentheses for an operand of a chain at `parent_level`. A ratio fences
/// every chain operand (§2: `(1+2) : 3`).
#[requires(parent_level <= 2)]
#[ensures(true)]
fn fence_chain_operand(expression: MeksoExpr, parent_level: u8, right: bool) -> MeksoExpr {
    match expression.as_data() {
        data!(MeksoExpr::Chain { links, .. }) => {
            let child_level = links[0].operator.level();
            if parent_level == 0
                || child_level < parent_level
                || (right && child_level == parent_level)
            {
                parenthesized(expression)
            } else {
                expression
            }
        }
        data!(MeksoExpr::Signed { .. })
        | data!(MeksoExpr::Prefix { .. })
        | data!(MeksoExpr::Row { .. })
        | data!(MeksoExpr::Postfix { .. }) => parenthesized(expression),
        data!(MeksoExpr::Literal { parts, .. }) if parts.len() > 1 => parenthesized(expression),
        _ => expression,
    }
}

/// An operator applied to its operands in forethought. The application
/// stands for the operator, its operands and the words between them.
#[requires(!arguments.is_empty())]
#[requires(arguments.iter().all(|argument| argument.words().is_some_and(|words| function.words.end <= words.start)))]
#[ensures(ret.words().is_some())]
fn make_call(function: SpannedOperator, arguments: Vec<MeksoExpr>) -> MeksoExpr {
    let last = arguments[arguments.len() - 1]
        .words()
        .expect("the precondition gives words");
    let words = WordSpan::through(function.words, last);
    if arguments.len() == 1 {
        let argument = arguments.into_iter().next().expect("one argument");
        return if matches!(function.operator, Operator::Root { .. }) {
            new!(MeksoExpr::Root {
                radicand: Box::new(argument),
                index: None,
                words,
            })
        } else if matches!(function.operator, Operator::Negate { .. }) {
            new!(MeksoExpr::Signed {
                sign: MeksoNumberSign::Negative,
                body: Box::new(signed_body(argument)),
                words,
            })
        } else {
            new!(MeksoExpr::Call {
                function: Box::new(function.into_display()),
                arguments: vec![argument],
                words,
            })
        };
    }
    new!(MeksoExpr::Call {
        function: Box::new(function.into_display()),
        arguments,
        words,
    })
}

/// Parentheses after a sign. A fraction, power or subscript stays bare:
/// `−\frac{a}{b}` and `−x^2` already read as the negation of the whole.
#[requires(true)]
#[ensures(true)]
fn signed_body(expression: MeksoExpr) -> MeksoExpr {
    match expression.as_data() {
        data!(MeksoExpr::Chain { .. })
        | data!(MeksoExpr::Signed { .. })
        | data!(MeksoExpr::Prefix { .. })
        | data!(MeksoExpr::Row { .. })
        | data!(MeksoExpr::Postfix { .. }) => parenthesized(expression),
        data!(MeksoExpr::Literal { parts, .. }) if parts.len() > 1 => parenthesized(expression),
        _ => expression,
    }
}

#[requires(true)]
#[ensures(matches!(ret.as_data(), data!(MeksoExpr::Row { .. })))]
fn named_infix(left: MeksoExpr, operator: MeksoExpr, right: MeksoExpr) -> MeksoExpr {
    let words = span(&left, &right);
    new!(MeksoExpr::Row {
        items: vec![
            fence_compound(left),
            new!(MeksoExpr::Space),
            operator,
            new!(MeksoExpr::Space),
            fence_compound(right),
        ],
        words,
    })
}

#[requires(true)]
#[ensures(true)]
fn fence_compound(expression: MeksoExpr) -> MeksoExpr {
    match expression.as_data() {
        data!(MeksoExpr::Chain { .. })
        | data!(MeksoExpr::Row { .. })
        | data!(MeksoExpr::Postfix { .. }) => parenthesized(expression),
        _ => expression,
    }
}

#[requires(expression.words().is_some_and(|base| index.words().is_some_and(|index| base.end <= index.start)))]
#[ensures(matches!(ret.as_data(), data!(MeksoExpr::Index { kind: IndexKind::Subscript, .. })))]
fn attach_xi(expression: MeksoExpr, index: MeksoExpr) -> MeksoExpr {
    // A subscript on a subscripted base nests inside the innermost index.
    // Each subscript stands for its base, its index and the XI between them.
    let mut bases = Vec::new();
    let mut current = expression;
    loop {
        match current.into_data() {
            data!(MeksoExpr::Index {
                kind: IndexKind::Subscript,
                base,
                index,
                ..
            }) => {
                bases.push(base);
                current = *index;
            }
            other => {
                let current = MeksoExpr::from_data(other);
                let words = span(&current, &index);
                if bases.is_empty() {
                    return new!(MeksoExpr::Index {
                        kind: IndexKind::Subscript,
                        base: Box::new(script_base(current)),
                        index: Box::new(index),
                        words,
                    });
                }
                let mut nested = new!(MeksoExpr::Index {
                    kind: IndexKind::Subscript,
                    base: Box::new(current),
                    index: Box::new(index),
                    words,
                });
                for base in bases.into_iter().rev() {
                    let words = span(&base, &nested);
                    nested = new!(MeksoExpr::Index {
                        kind: IndexKind::Subscript,
                        base,
                        index: Box::new(nested),
                        words,
                    });
                }
                return nested;
            }
        }
    }
}

/// Parentheses for the base of a power or subscript.
#[requires(true)]
#[ensures(true)]
fn script_base(expression: MeksoExpr) -> MeksoExpr {
    match expression.as_data() {
        data!(MeksoExpr::Chain { .. })
        | data!(MeksoExpr::Signed { .. })
        | data!(MeksoExpr::Prefix { .. })
        | data!(MeksoExpr::Power { .. })
        | data!(MeksoExpr::Index { .. })
        | data!(MeksoExpr::Row { .. })
        | data!(MeksoExpr::Postfix { .. })
        | data!(MeksoExpr::Fraction { .. })
        | data!(MeksoExpr::Repeat { .. })
        | data!(MeksoExpr::Overline { .. }) => parenthesized(expression),
        data!(MeksoExpr::Literal { parts, .. }) if parts.len() > 1 => parenthesized(expression),
        _ => expression,
    }
}

#[requires(true)]
#[ensures(ret -> matches!(expression.as_data(), data!(MeksoExpr::Numeral { .. })))]
fn is_decimal_numeral(expression: &MeksoExpr) -> bool {
    matches!(expression.as_data(), data!(MeksoExpr::Numeral { text, .. }) if text.chars().all(|character| character.is_ascii_digit() || character == '.'))
}

#[requires(true)]
#[ensures(ret -> matches!(expression.as_data(), data!(MeksoExpr::Numeral { .. })))]
fn is_unsigned_decimal(expression: &MeksoExpr) -> bool {
    matches!(expression.as_data(), data!(MeksoExpr::Numeral { text, .. }) if !text.is_empty() && text.chars().all(|character| character.is_ascii_digit()))
}

/// The tokens of a number run, or nothing when a letter word in it is not a
/// simple lerfu word.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|tokens| tokens.len() == 1 + node.continuations.len()))]
fn number_tokens(node: &model::NumberWordsSyntax) -> Option<Vec<&Token>> {
    let mut tokens = Vec::with_capacity(1 + node.continuations.len());
    tokens.push(&node.first_number);
    for continuation in &node.continuations {
        match &**continuation {
            model::NumberWordContinuationSyntax::NumberWordPaContinuation(part) => {
                tokens.push(&part.0);
            }
            model::NumberWordContinuationSyntax::NumberWordLerfuContinuation(part) => {
                let model::LetterTokensSyntax::SimpleLerfuWord(simple) = &*part.0 else {
                    return None;
                };
                tokens.push(&simple.0);
            }
        }
    }
    Some(tokens)
}

/// The exact notation of a number run, or nothing when the run has none.
/// Token `i` is occurrence `words.start + i`, because a candidate keeps tokens
/// and occurrences one to one.
#[requires(!tokens.is_empty() && tokens.len() == words.end - words.start && words.end <= occurrences.len())]
#[ensures(ret.as_ref().is_none_or(|expression| expression.words() == Some(words)))]
fn number_expression(
    tokens: &[&Token],
    words: WordSpan,
    occurrences: &[PlainOccurrence],
) -> Option<MeksoExpr> {
    let items = tokens
        .iter()
        .map(|token| token.cmavo())
        .collect::<Option<Vec<_>>>()?;
    parse_pa_items(&items, words.start, occurrences)
}

/// A number with an optional sign before it and an optional `ce'i` after it.
/// Its first item is occurrence `first`.
#[requires(!items.is_empty() && first + items.len() <= occurrences.len())]
#[ensures(ret.as_ref().is_none_or(|expression| expression.words() == Some(token_words(first, 0..items.len()))))]
fn parse_pa_items(
    items: &[Cmavo],
    first: usize,
    occurrences: &[PlainOccurrence],
) -> Option<MeksoExpr> {
    let all = token_words(first, 0..items.len());
    let (sign, body, body_first) = match items {
        [Cmavo::Mahu, rest @ ..] if !rest.is_empty() => {
            (Some(MeksoNumberSign::Positive), rest, first + 1)
        }
        [Cmavo::Nihu, rest @ ..] if !rest.is_empty() => {
            (Some(MeksoNumberSign::Negative), rest, first + 1)
        }
        _ => (None, items, first),
    };
    let (percent, body) = match body {
        [rest @ .., Cmavo::Cehi] if !rest.is_empty() => (true, rest),
        _ => (false, body),
    };
    let mut expression = parse_unsigned_pa(body, body_first, occurrences)?;
    if percent {
        let cehi = token_words(body_first, body.len()..body.len() + 1);
        expression = row(vec![expression, operator_symbol("%", cehi)]);
    }
    if let Some(sign) = sign {
        expression = new!(MeksoExpr::Signed {
            sign,
            body: Box::new(expression),
            words: all,
        });
    }
    Some(expression)
}

/// A number without a sign or `ce'i`. Its first item is occurrence `first`.
#[requires(!items.is_empty() && first + items.len() <= occurrences.len())]
#[ensures(ret.as_ref().is_none_or(|expression| expression.words() == Some(token_words(first, 0..items.len()))))]
fn parse_unsigned_pa(
    items: &[Cmavo],
    first: usize,
    occurrences: &[PlainOccurrence],
) -> Option<MeksoExpr> {
    let all = token_words(first, 0..items.len());
    let part = |range: std::ops::Range<usize>| token_words(first, range);
    match items {
        [Cmavo::Pai] => return Some(identifier("π".to_owned(), false, all)),
        [Cmavo::Teho] => return Some(identifier("e".to_owned(), true, all)),
        [Cmavo::Kaho] => return Some(identifier("i".to_owned(), true, all)),
        [Cmavo::Cihi] => return Some(operator_symbol("∞", all)),
        [Cmavo::Cihi, Cmavo::No] => {
            return Some(new!(MeksoExpr::Index {
                kind: IndexKind::Subscript,
                base: Box::new(identifier("ℵ".to_owned(), false, part(0..1))),
                index: Box::new(numeral("0".to_owned(), part(1..2))),
                words: all,
            }));
        }
        [Cmavo::Fihu] => return Some(identifier("φ".to_owned(), false, all)),
        _ => {}
    }
    if let [
        prefix @ (Cmavo::Jihi | Cmavo::Suhe | Cmavo::Suho | Cmavo::Mehi | Cmavo::Zahu),
        rest @ ..,
    ] = items
        && (rest.is_empty() || simple_decimal_items(rest))
    {
        let operator = match prefix {
            Cmavo::Jihi => MeksoPrefix::Approximate,
            Cmavo::Suhe => MeksoPrefix::AtMost,
            Cmavo::Suho => MeksoPrefix::AtLeast,
            Cmavo::Mehi => MeksoPrefix::LessThan,
            Cmavo::Zahu => MeksoPrefix::GreaterThan,
            _ => unreachable!("matched bound prefix"),
        };
        // A bound word alone bounds a 1 that no word stands for (§3.3).
        let body = if rest.is_empty() {
            supplied_numeral("1".to_owned())
        } else {
            numeral(decimal_text(rest, false)?, part(1..items.len()))
        };
        return Some(new!(MeksoExpr::Prefix {
            operator,
            body: Box::new(body),
            words: all,
        }));
    }
    if let Some(position) = items.iter().position(|item| *item == Cmavo::Fihu) {
        let (numerator, denominator) = items.split_at(position);
        let denominator = &denominator[1..];
        if decimal_digits(numerator) && decimal_digits(denominator) && !denominator.is_empty() {
            // `fi'u re` is 1/2 with a numerator that no word stands for.
            let numerator = if numerator.is_empty() {
                supplied_numeral("1".to_owned())
            } else {
                numeral(decimal_text(numerator, false)?, part(0..position))
            };
            return Some(new!(MeksoExpr::Fraction {
                kind: FractionKind::Literal,
                numerator: Box::new(numerator),
                denominator: Box::new(numeral(
                    decimal_text(denominator, false)?,
                    part(position + 1..items.len())
                )),
                words: all,
            }));
        }
        return None;
    }
    if let Some(position) = items.iter().position(|item| *item == Cmavo::Rahe) {
        let (prefix, period) = items.split_at(position);
        let period = &period[1..];
        if !period.is_empty()
            && decimal_digits(period)
            && prefix
                .iter()
                .all(|item| decimal_digit(item).is_some() || *item == Cmavo::Pi)
            && prefix.iter().filter(|item| **item == Cmavo::Pi).count() <= 1
        {
            let period_text = decimal_text(period, false)?;
            if prefix.is_empty() {
                return Some(new!(MeksoExpr::Overline {
                    body: Box::new(numeral(period_text, part(position + 1..items.len()))),
                    words: all,
                }));
            }
            let prefix_text = if prefix == [Cmavo::Pi] {
                ".".to_owned()
            } else {
                decimal_text(prefix, true)?
            };
            return Some(new!(MeksoExpr::Repeat {
                prefix: Box::new(numeral(prefix_text, part(0..position))),
                period: period_text,
                words: all,
            }));
        }
        return None;
    }
    if items.contains(&Cmavo::Xo)
        && items
            .iter()
            .all(|item| decimal_digit(item).is_some() || *item == Cmavo::Xo)
    {
        return Some(numeral(
            items
                .iter()
                .map(|item| decimal_digit(item).unwrap_or('?'))
                .collect(),
            all,
        ));
    }
    // A complex number `a ka'o b` keeps its word between two decimal parts.
    if let Some(position) = items.iter().position(|item| *item == Cmavo::Kaho)
        && position > 0
        && simple_decimal_items(&items[..position])
        && simple_decimal_items(&items[position + 1..])
    {
        return Some(row(vec![
            numeral(decimal_text(&items[..position], false)?, part(0..position)),
            new!(MeksoExpr::Space),
            occurrence_literal(occurrences, first + position, first + position + 1)?,
            new!(MeksoExpr::Space),
            numeral(
                decimal_text(&items[position + 1..], false)?,
                part(position + 1..items.len()),
            ),
        ]));
    }
    decimal_text(items, true).map(|text| numeral(text, all))
}

#[requires(true)]
#[ensures(ret -> !items.is_empty())]
fn simple_decimal_items(items: &[Cmavo]) -> bool {
    !items.is_empty()
        && items
            .iter()
            .all(|item| decimal_digit(item).is_some() || *item == Cmavo::Pi)
        && items.iter().filter(|item| **item == Cmavo::Pi).count() <= 1
        && !items.ends_with(&[Cmavo::Pi])
}

#[requires(true)]
#[ensures(ret == items.iter().all(|item| decimal_digit(item).is_some()))]
fn decimal_digits(items: &[Cmavo]) -> bool {
    items.iter().all(|item| decimal_digit(item).is_some())
}

#[requires(true)]
#[ensures(items.is_empty() -> ret.as_deref() == Some(""))]
fn decimal_text(items: &[Cmavo], grouping: bool) -> Option<String> {
    if items.is_empty() {
        return Some(String::new());
    }
    if !grouping || !items.contains(&Cmavo::Kiho) {
        if !simple_decimal_items(items) {
            return None;
        }
        return items
            .iter()
            .map(|item| {
                if *item == Cmavo::Pi {
                    Some('.')
                } else {
                    decimal_digit(item)
                }
            })
            .collect();
    }
    let point = items.iter().position(|item| *item == Cmavo::Pi);
    let integer = &items[..point.unwrap_or(items.len())];
    let fraction = point.map(|position| &items[position + 1..]);
    let mut output = grouped_digits(integer, false)?;
    if let Some(fraction) = fraction {
        let fraction = grouped_digits(fraction, true)?;
        if fraction.is_empty() {
            return None;
        }
        output.push('.');
        output.push_str(&fraction);
    }
    Some(output)
}

#[requires(true)]
#[ensures(true)]
fn grouped_digits(items: &[Cmavo], fractional: bool) -> Option<String> {
    if !items.contains(&Cmavo::Kiho) {
        return decimal_text(items, false);
    }
    let groups = items.split(|item| *item == Cmavo::Kiho).collect::<Vec<_>>();
    if groups.len() < 2 || groups.iter().any(|group| !decimal_digits(group)) {
        return None;
    }
    if !fractional && !(1..=3).contains(&groups[0].len()) {
        return None;
    }
    let mut output = String::new();
    for (index, group) in groups.iter().enumerate() {
        if fractional && index == 0 && group.is_empty() {
            continue;
        }
        if !fractional && index > 0 {
            output.push('\u{202f}');
        }
        let width = if index == 0 && !fractional {
            group.len()
        } else {
            3
        };
        output.extend(std::iter::repeat_n('0', width.saturating_sub(group.len())));
        for item in *group {
            output.push(decimal_digit(item)?);
        }
    }
    Some(output)
}

#[requires(true)]
#[ensures(ret.is_none_or(|digit| digit.is_ascii_hexdigit() && !digit.is_ascii_lowercase()))]
fn decimal_digit(item: &Cmavo) -> Option<char> {
    Some(match item {
        Cmavo::No => '0',
        Cmavo::Pa => '1',
        Cmavo::Re => '2',
        Cmavo::Ci => '3',
        Cmavo::Vo => '4',
        Cmavo::Mu => '5',
        Cmavo::Xa => '6',
        Cmavo::Ze => '7',
        Cmavo::Bi => '8',
        Cmavo::So => '9',
        Cmavo::Dau => 'A',
        Cmavo::Fei => 'B',
        Cmavo::Gai => 'C',
        Cmavo::Jau => 'D',
        Cmavo::Rei => 'E',
        Cmavo::Vai => 'F',
        _ => return None,
    })
}

/// A letter string as one identifier. `ga'e` and `to'a` shift every following
/// letter up or down until another shift. `tau` is a LAU word, so it forms
/// one lerfu word with the basic letter after it, and it changes the case of
/// that letter only, relative to the active shift (CLL §17.3). The result is
/// the text of the identifier. Anything else keeps the words.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|text| !text.is_empty()))]
fn parse_letter_string(node: &model::LetterStringSyntax) -> Option<String> {
    let mut output = String::new();
    let mut upper_shift = false;
    // A shift word without a following letter has nothing to shift.
    let mut dangling_shift = false;
    let mut letter = |token: &model::LetterTokensSyntax, output: &mut String| -> Option<()> {
        let (simple, toggle) = match token {
            model::LetterTokensSyntax::SimpleLerfuWord(simple) => (simple, false),
            model::LetterTokensSyntax::LauLerfuWord(part)
                if matches!(part.lau.cmavo(), Some(Cmavo::Tau)) =>
            {
                let model::LetterTokensSyntax::SimpleLerfuWord(simple) = &*part.letter else {
                    return None;
                };
                (simple, true)
            }
            _ => return None,
        };
        match simple.0.cmavo() {
            // `tau` applies to one basic letter, never to a shift word.
            Some(Cmavo::Gahe | Cmavo::Toha) if toggle => return None,
            Some(Cmavo::Gahe) => {
                upper_shift = true;
                dangling_shift = true;
                return Some(());
            }
            Some(Cmavo::Toha) => {
                upper_shift = false;
                dangling_shift = true;
                return Some(());
            }
            _ => {}
        }
        let letter = basic_letter_token(&simple.0)?;
        let upper = upper_shift != toggle;
        dangling_shift = false;
        output.push(if upper {
            letter.to_ascii_uppercase()
        } else {
            letter.to_ascii_lowercase()
        });
        Some(())
    };
    if letter(&*node.first_letter, &mut output).is_none() {
        return None;
    }
    for continuation in &node.continuations {
        match &**continuation {
            model::LetterStringContinuationSyntax::LetterStringLerfuContinuation(part) => {
                if letter(&*part.0, &mut output).is_none() {
                    return None;
                }
            }
            model::LetterStringContinuationSyntax::LetterStringPaContinuation(part) => {
                let Some(digit) = part.0.cmavo().and_then(|item| decimal_digit(&item)) else {
                    return None;
                };
                output.push(digit);
            }
        }
    }
    if output.is_empty() || dangling_shift {
        return None;
    }
    Some(output)
}

#[requires(true)]
#[ensures(ret.is_none_or(|letter| letter == '\'' || letter.is_ascii_lowercase()))]
fn basic_letter_token(token: &Token) -> Option<char> {
    match token.core_word().as_data() {
        data!(WordLike::PlainWord(word)) => basic_letter(word.cmavo()?),
        data!(WordLike::LerfuWord { base, .. }) => {
            let data!(WordLike::PlainWord(base)) = base.as_data() else {
                return None;
            };
            Some(match base.cmavo()? {
                Cmavo::A => 'a',
                Cmavo::E => 'e',
                Cmavo::I => 'i',
                Cmavo::O => 'o',
                Cmavo::U => 'u',
                _ => return None,
            })
        }
        _ => None,
    }
}

#[requires(true)]
#[ensures(ret.is_none_or(|letter| letter == '\'' || letter.is_ascii_lowercase()))]
fn basic_letter(word: Cmavo) -> Option<char> {
    Some(match word {
        Cmavo::By => 'b',
        Cmavo::Cy => 'c',
        Cmavo::Dy => 'd',
        Cmavo::Fy => 'f',
        Cmavo::Gy => 'g',
        Cmavo::Jy => 'j',
        Cmavo::Ky => 'k',
        Cmavo::Ly => 'l',
        Cmavo::My => 'm',
        Cmavo::Ny => 'n',
        Cmavo::Py => 'p',
        Cmavo::Ry => 'r',
        Cmavo::Sy => 's',
        Cmavo::Ty => 't',
        Cmavo::Vy => 'v',
        Cmavo::Xy => 'x',
        Cmavo::Zy => 'z',
        Cmavo::Yhy => '\'',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};
    use jbotci_morphology::segment_words_with_modifiers;
    use jbotci_syntax::{ParseOptions, parse_syntax_tree_generated_model_with_source_and_options};

    use super::*;
    use crate::mekso::append_mekso_markdown;

    #[requires(true)]
    #[ensures(true)]
    fn assert_mathml(document: &MeksoDocument) {
        for run in &document.runs {
            if let data!(MeksoRun::Formula { expression, .. }) = run.as_data() {
                let mut actual = Vec::new();
                crate::mekso::write_inline_mathml(expression, &mut actual).expect("MathML");
                let actual = String::from_utf8(actual).expect("MathML is UTF-8");
                let expected = expected_mathml(expression);
                roxmltree::Document::parse(&actual).expect("valid actual MathML");
                roxmltree::Document::parse(&expected).expect("valid expected MathML");
                assert_eq!(actual, expected);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn expected_mathml(expression: &MeksoExpr) -> String {
        let mut output =
            String::from("<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">");
        expected_mathml_body(expression, &mut output);
        output.push_str("</math>");
        output
    }

    #[requires(true)]
    #[ensures(true)]
    fn expected_mathml_body(expression: &MeksoExpr, output: &mut String) {
        match expression.as_data() {
            data!(MeksoExpr::Numeral { text, .. }) => expected_text_element("mn", "", text, output),
            data!(MeksoExpr::Identifier { text, upright, .. }) => expected_text_element(
                "mi",
                if *upright {
                    " mathvariant=\"normal\""
                } else {
                    ""
                },
                text,
                output,
            ),
            data!(MeksoExpr::Literal { parts, .. }) => {
                expected_text_element("mtext", "", &parts.join(" "), output)
            }
            data!(MeksoExpr::Operator { text, .. }) => {
                expected_text_element("mo", "", text, output)
            }
            data!(MeksoExpr::Row { items, .. }) => {
                expected_mathml_row(&items.iter().collect::<Vec<_>>(), output)
            }
            data!(MeksoExpr::Space) => output.push_str("<mspace width=\"0.25em\"/>"),
            data!(MeksoExpr::Group { kind, body, .. }) => {
                let (open, close) = match kind {
                    GroupKind::Parentheses => ("(", ")"),
                    GroupKind::Brackets => ("[", "]"),
                };
                output.push_str("<mrow>");
                expected_text_element("mo", "", open, output);
                expected_mathml_body(body, output);
                expected_text_element("mo", "", close, output);
                output.push_str("</mrow>");
            }
            data!(MeksoExpr::Signed { sign, body, .. }) => {
                output.push_str("<mrow>");
                expected_text_element(
                    "mo",
                    "",
                    match sign {
                        MeksoNumberSign::Positive => "+",
                        MeksoNumberSign::Negative => "−",
                    },
                    output,
                );
                expected_mathml_body(body, output);
                output.push_str("</mrow>");
            }
            data!(MeksoExpr::Prefix { operator, body, .. }) => {
                output.push_str("<mrow>");
                expected_text_element(
                    "mo",
                    "",
                    match operator {
                        MeksoPrefix::Approximate => "≈",
                        MeksoPrefix::AtMost => "≤",
                        MeksoPrefix::AtLeast => "≥",
                        MeksoPrefix::LessThan => "<",
                        MeksoPrefix::GreaterThan => ">",
                    },
                    output,
                );
                expected_mathml_body(body, output);
                output.push_str("</mrow>");
            }
            data!(MeksoExpr::Chain { first, links, .. }) => {
                output.push_str("<mrow>");
                expected_mathml_body(first, output);
                for link in links {
                    expected_text_element(
                        "mo",
                        "",
                        match link.operator {
                            HorizontalOperator::Add => "+",
                            HorizontalOperator::Subtract => "−",
                            HorizontalOperator::Multiply => "×",
                            HorizontalOperator::Ratio => "∶",
                        },
                        output,
                    );
                    expected_mathml_body(&link.operand, output);
                }
                output.push_str("</mrow>");
            }
            data!(MeksoExpr::Fraction {
                numerator,
                denominator,
                ..
            }) => expected_mathml_children("mfrac", "", &[numerator, denominator], output),
            data!(MeksoExpr::Power { base, exponent, .. }) => {
                expected_mathml_children("msup", "", &[base, exponent], output)
            }
            data!(MeksoExpr::Root {
                radicand,
                index,
                ..
            }) => {
                if let Some(index) = index {
                    expected_mathml_children("mroot", "", &[radicand, index], output);
                } else {
                    expected_mathml_children("msqrt", "", &[radicand], output);
                }
            }
            data!(MeksoExpr::Index { base, index, .. }) => {
                expected_mathml_children("msub", "", &[base, index], output)
            }
            data!(MeksoExpr::Repeat { prefix, period, .. }) => {
                output.push_str("<mrow>");
                expected_mathml_body(prefix, output);
                output.push_str("<mover accent=\"true\">");
                expected_text_element("mn", "", period, output);
                expected_text_element("mo", " stretchy=\"true\"", "¯", output);
                output.push_str("</mover></mrow>");
            }
            data!(MeksoExpr::Overline { body, .. }) => {
                output.push_str("<mover accent=\"true\">");
                expected_mathml_body(body, output);
                expected_text_element("mo", " stretchy=\"true\"", "¯", output);
                output.push_str("</mover>");
            }
            data!(MeksoExpr::Call {
                function,
                arguments,
                ..
            }) => {
                output.push_str("<mrow>");
                expected_mathml_body(function, output);
                expected_mathml_list("(", ")", arguments, output);
                output.push_str("</mrow>");
            }
            data!(MeksoExpr::Vector { elements, .. }) => {
                expected_mathml_list("[", "]", elements, output);
            }
            data!(MeksoExpr::Postfix {
                left,
                right,
                operator,
                ..
            }) => {
                output.push_str("<mrow>");
                expected_mathml_body(left, output);
                output.push_str("<mspace width=\"0.25em\"/>");
                expected_mathml_body(right, output);
                output.push_str("<mspace width=\"0.25em\"/>");
                expected_mathml_body(operator, output);
                output.push_str("</mrow>");
            }
            data!(MeksoExpr::NamedGroup {
                introducer,
                body,
                ..
            }) => {
                output.push_str("<mrow>");
                expected_mathml_body(introducer, output);
                output.push_str("<mrow>");
                expected_text_element("mo", "", "(", output);
                expected_mathml_body(body, output);
                expected_text_element("mo", "", ")", output);
                output.push_str("</mrow></mrow>");
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn expected_mathml_row(expressions: &[&MeksoExpr], output: &mut String) {
        expected_mathml_children("mrow", "", expressions, output);
    }

    #[requires(true)]
    #[ensures(true)]
    fn expected_mathml_children(
        name: &str,
        attributes: &str,
        expressions: &[&MeksoExpr],
        output: &mut String,
    ) {
        output.push_str("<");
        output.push_str(name);
        output.push_str(attributes);
        output.push('>');
        for expression in expressions {
            expected_mathml_body(expression, output);
        }
        output.push_str("</");
        output.push_str(name);
        output.push('>');
    }

    #[requires(true)]
    #[ensures(true)]
    fn expected_mathml_list(
        open: &str,
        close: &str,
        expressions: &[MeksoExpr],
        output: &mut String,
    ) {
        output.push_str("<mrow>");
        expected_text_element("mo", "", open, output);
        for (index, expression) in expressions.iter().enumerate() {
            if index > 0 {
                expected_text_element("mo", "", ",", output);
            }
            expected_mathml_body(expression, output);
        }
        expected_text_element("mo", "", close, output);
        output.push_str("</mrow>");
    }

    #[requires(true)]
    #[ensures(true)]
    fn expected_text_element(name: &str, attributes: &str, text: &str, output: &mut String) {
        output.push_str("<");
        output.push_str(name);
        output.push_str(attributes);
        output.push('>');
        for character in text.chars() {
            match character {
                '&' => output.push_str("&amp;"),
                '<' => output.push_str("&lt;"),
                '>' => output.push_str("&gt;"),
                _ => output.push(character),
            }
        }
        output.push_str("</");
        output.push_str(name);
        output.push('>');
    }

    #[requires(true)]
    #[ensures(true)]
    fn acceptance_options() -> BracketRenderOptions {
        BracketRenderOptions {
            phonemes: crate::PhonemeRenderOptions {
                mark_stress: crate::StressMark::None,
                mark_glides: crate::GlideMark::None,
            },
            ..BracketRenderOptions::default()
        }
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn render(source: &str) -> String {
        let words = segment_words_with_modifiers(source).expect("morphology");
        let tree = parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .unwrap_or_else(|error| panic!("syntax for {source:?}: {error:?}"));
        let document = project_mekso(
            tree.as_ref(),
            source,
            acceptance_options(),
            ByteLimit::new(usize::MAX).unwrap(),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("mekso projection");
        assert_mathml(&document);
        let mut output = Vec::new();
        append_mekso_markdown(&document, &mut output).expect("Markdown");
        String::from_utf8(output).expect("UTF-8")
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn render_with_limit(source: &str, limit: ByteLimit) -> Result<String, OutputError> {
        let words = segment_words_with_modifiers(source).expect("morphology");
        let tree = parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("syntax");
        let document = project_mekso(
            tree.as_ref(),
            source,
            acceptance_options(),
            ByteLimit::new(usize::MAX).unwrap(),
            &jbotci_interrupt::CancellationToken::never(),
        )?;
        let mut output = crate::budget::OutputBudget::new(limit).writer();
        append_mekso_markdown(&document, &mut output)
            .map_err(|error| OutputError::from_render_io(error, limit))?;
        Ok(output.into_string().expect("Markdown is UTF-8"))
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn render_with_elision(source: &str) -> String {
        let words = segment_words_with_modifiers(source).expect("morphology");
        let tree = parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("syntax");
        let document = project_mekso(
            tree.as_ref(),
            source,
            BracketRenderOptions {
                show_elided: true,
                ..acceptance_options()
            },
            ByteLimit::new(usize::MAX).unwrap(),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("mekso projection");
        assert_mathml(&document);
        let mut output = Vec::new();
        append_mekso_markdown(&document, &mut output).expect("Markdown");
        String::from_utf8(output).expect("UTF-8")
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn render_bare_mex(source: &str) -> String {
        let dialect = jbotci_dialect::parse_dialect_definition("(+mex-quantifier)")
            .expect("bare-mex dialect");
        let words = segment_words_with_modifiers(source).expect("morphology");
        let tree = parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &ParseOptions::default().with_dialect_definition(&dialect),
        )
        .expect("syntax");
        let document = project_mekso(
            tree.as_ref(),
            source,
            acceptance_options(),
            ByteLimit::new(usize::MAX).unwrap(),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("mekso projection");
        assert_mathml(&document);
        let mut output = Vec::new();
        append_mekso_markdown(&document, &mut output).expect("Markdown");
        String::from_utf8(output).expect("UTF-8")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_acceptance_arithmetic() {
        assert_eq!(render_bare_mex("ci su'i re prenu"), "$3+2$ prenu");
        for (source, expected) in [
            ("re prenu cu klama", "$2$ prenu cu klama"),
            ("mi viska re lo ci prenu", "mi viska $2$ lo $3$ prenu"),
            (
                "li ci su'i vo pi'i mu du li cimu",
                "li $(3+4) \\times 5$ du li $35$",
            ),
            (
                "li ci su'i vo bi'e pi'i mu du li reci",
                "li $3+4 \\times 5$ du li $23$",
            ),
            (
                "li pa su'i re bi'e pi'i ci bi'e te'a vo",
                "li $1+2 \\times 3^{4}$",
            ),
            ("li pa vu'u re bi'e vu'u ci", "li $1-(2-3)$"),
            ("li vei pa su'i re ve'o pi'i ci", "li $(1+2) \\times 3$"),
            ("li ni'u re te'a ci", "li $(-2)^{3}$"),
            (
                "li fi'u ze su'i re fe'i mu",
                "li $\\frac{\\frac{1}{7}+2}{5}$",
            ),
            ("li so fe'a re", "li $\\sqrt[2]{9}$"),
            ("li zy du li ma'o fy boi xy", "li $z$ du li $f(x)$"),
            ("li jo'i pa boi re te'u", "li $[1,2]$"),
            (
                "li fu'a reboi ci pi'i voboi mu pi'i su'i",
                "li $\\text{fu'a}\\;2\\;3\\;\\times\\;4\\;5\\;\\times\\;+$",
            ),
        ] {
            assert_eq!(render(source), expected, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_numbers_letters_and_suffixes() {
        for (source, expected) in [
            ("pa mai mi re roi klama", "$1$ mai mi $2$ roi klama"),
            (
                "li xy boi xi ci du li xy boi xi pa su'i xy boi xi re",
                "li $x_{3}$ du li $x_{1}+x_{2}$",
            ),
            ("pa ki'o re ci ki'o vo", "$1\\,023\\,004$"),
            ("pi ci mu ra'e pa vo re bi mu ze", "$.35\\overline{142857}$"),
            ("re fi'u ze", "$\\frac{2}{7}$"),
            ("ni'u pa", "$-1$"),
            ("ci mu ce'i", "$35\\%$"),
            ("ci ka'o re", "$3\\;\\text{ka'o}\\;2$"),
            ("ji'i vo no", "$≈40$"),
            ("ro re", "$\\text{ro re}$"),
            ("xy ci klama", "$\\mathrm{x3}$ klama"),
            ("mi nu'a su'i do", "mi nu'a $+$ do"),
            ("mi nu'a te'a do", "mi nu'a $\\text{te'a}$ do"),
        ] {
            assert_eq!(render(source), expected, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_remaining_exact_acceptance_cases() {
        for (source, expected) in [
            ("li vei pa su'i re", "li $(1+2)$"),
            ("li vei pa su'i re ve'o", "li $(1+2)$"),
            ("li fe'a so boi re ku'e", "li $\\text{fe'a}(9,2)$"),
            ("li xy boi xi vei ny su'i pa ve'o", "li $x_{(n+1)}$"),
            ("li la'e pa lu'u su'i ci", "li $\\text{la'e}(1)+3$"),
            (
                "li ni'e ni canlu kei te'u su'i pa",
                "li $\\text{ni'e}(\\text{ni canlu kei})+1$",
            ),
            (
                "li re na'u tanjo te'u ci",
                "li $2\\;\\text{na'u}(\\text{tanjo})\\;3$",
            ),
            (
                "li pa su'i mo'e re prenu te'u pi'i ci",
                "li $(1+\\text{mo'e}(2\\;\\text{prenu})) \\times 3$",
            ),
            ("li pa ni'u re su'i ci", "li $(\\text{pa ni'u re})+3$"),
            (
                "li fu'a pa boi re su'i ci boi vo vu'u pi'i mu fe'i",
                "li $\\text{fu'a}\\;1\\;2\\;+\\;3\\;4\\;-\\;\\times\\;5\\;\\div$",
            ),
            (
                "li pa su'i re pi'i ci vu'u vo fe'i mu su'i xa pi'i ze",
                "li $\\left(\\frac{(1+2) \\times 3-4}{5}+6\\right) \\times 7$",
            ),
            (
                "li pa bi'e su'i re bi'e su'i ci bi'e su'i vo bi'e su'i mu",
                "li $1+(2+(3+(4+5)))$",
            ),
            (
                "li re bi'e su'i ci bi'e pi'i vo bi'e su'i mu bi'e pi'i bi",
                "li $2+3 \\times (4+5 \\times 8)$",
            ),
            ("li re fe'i ci fe'i vo", "li $\\frac{\\frac{2}{3}}{4}$"),
            ("li re te'a ci bi'e te'a vo", "li $2^{3^{4}}$"),
            ("li re te'a ci te'a vo", "li $(2^{3})^{4}$"),
            ("me'o re su'i re du me'o vo", "me'o $2+2$ du me'o $4$"),
            ("li re su'i re du li vo", "li $2+2$ du li $4$"),
            ("li re su'i pa lo'o", "li $2+1$ lo'o"),
            (
                "vei re su'i ci ve'o prenu cu klama",
                "$(2+3)$ prenu cu klama",
            ),
            ("mi pa moi", "mi $1$ moi"),
            ("ny moi", "$n$ moi"),
            ("re roi", "$2$ roi"),
            ("pa mai", "$1$ mai"),
            ("pa so mo'o", "$19$ mo'o"),
            ("ny mai", "$n$ mai"),
            ("ko'a xi re klama", "ko'a xi $2$ klama"),
            (
                "mi cusku lu li pa su'i re li'u",
                "mi cusku lu li $1+2$ li'u",
            ),
            ("pa re", "$12$"),
            ("pi mu", "$.5$"),
            ("dau fei gai", "$\\mathrm{ABC}$"),
            ("ci no no ki'o ki'o", "$300\\,000\\,000$"),
            ("pi ki'o re re", "$.022$"),
            ("pi pa ki'o pa re ki'o pa", "$.001012001$"),
            ("pi ra'e ci", "$.\\overline{3}$"),
            ("fi'u ze", "$\\frac{1}{7}$"),
            ("fi'u", "$φ$"),
            ("ma'u ci'i", "$+∞$"),
            ("pai", "$π$"),
            ("te'o", "$\\mathrm{e}$"),
            ("ka'o", "$\\mathrm{i}$"),
            ("ci'i", "$∞$"),
            ("ci'i no", "$ℵ_{0}$"),
            ("pa xo no", "$1?0$"),
            ("xo", "$?$"),
            ("su'e re", "$≤2$"),
            ("su'o", "$≥1$"),
            ("me'i re", "$<2$"),
            ("za'u re", "$>2$"),
            ("ro", "$\\text{ro}$"),
            ("so'i", "$\\text{so'i}$"),
            ("rau", "$\\text{rau}$"),
            ("da'a", "$\\text{da'a}$"),
            ("pi ro", "$\\text{pi ro}$"),
            ("tu'o", "$\\text{tu'o}$"),
            (
                "ci pi'e re re pi'e vo no",
                "$\\text{ci pi'e re re pi'e vo no}$",
            ),
            ("pa xy", "$\\text{pa xy}$"),
            ("li .abu by cy", "li $\\mathrm{abc}$"),
            ("pa pi re pi ci", "$\\text{pa pi re pi ci}$"),
            ("pa ni'u re", "$\\text{pa ni'u re}$"),
            ("xy re", "$\\mathrm{x2}$"),
            ("xy boi xi by boi xi vo", "$x_{b_{4}}$"),
            ("xi vei by ce'o dy ve'o", "xi $((b\\;\\text{ce'o}\\;d))$"),
            ("li fe'a so", "li $\\sqrt{9}$"),
            ("li pa bi'e vu'u re bi'e vu'u ci", "li $1-(2-3)$"),
            ("li pa no pa no ju'u re", "li ${1010}_{2}$"),
            ("li pe'o su'i pa boi re boi ci boi ku'e", "li $+(1,2,3)$"),
            ("li bi gei ci", "li $8\\;\\text{gei}\\;3$"),
            ("li ma'o fy boi xy", "li $f(x)$"),
            (
                "mi nu'a na'u tanjo te'u",
                "mi nu'a $\\text{na'u}(\\text{tanjo})$",
            ),
            (
                "li mo'e vo danlu te'u su'i re",
                "li $\\text{mo'e}(4\\;\\text{danlu})+2$",
            ),
            (
                "li re su'i je pi'i re",
                "li $2\\;(+\\;\\text{je}\\;\\times)\\;2$",
            ),
            ("li ci se vu'u vo", "li $3\\;(\\text{se}\\;-)\\;4$"),
            ("li re pa'i ci", "li $2 \\mathbin{:} 3$"),
            ("li pa pi'i xy", "li $1 \\times x$"),
        ] {
            assert_eq!(render(source), expected, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn long_addition_chains_have_linear_output() {
        for count in [8usize, 64, 512] {
            let source = format!("li {}", vec!["pa"; count].join(" su'i "));
            let expected = format!("li ${}$", vec!["1"; count].join("+"));
            assert_eq!(render(&source), expected, "count={count}");
        }
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn project(source: &str, options: BracketRenderOptions) -> MeksoDocument {
        let words = segment_words_with_modifiers(source).expect("morphology");
        let tree = parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .unwrap_or_else(|error| panic!("syntax for {source:?}: {error:?}"));
        project_mekso(
            tree.as_ref(),
            source,
            options,
            ByteLimit::new(usize::MAX).unwrap(),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("mekso projection")
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn render_linear(source: &str) -> String {
        let mut output = Vec::new();
        crate::mekso::append_mekso_linear(&project(source, acceptance_options()), &mut output)
            .expect("linear");
        String::from_utf8(output).expect("UTF-8")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_advisor_defect_cases() {
        // C2: a ratio fences its chain operands.
        assert_eq!(render("li pa su'i re pa'i ci"), "li $(1+2) \\mathbin{:} 3$");
        // C3: `ga'e` shifts every following letter, `tau` only the next one.
        // A name of several letters is upright (spec I rule).
        assert_eq!(render("li ga'e by cy"), "li $\\mathrm{BC}$");
        assert_eq!(render("li ga'e by tau cy"), "li $\\mathrm{Bc}$");
        assert_eq!(render("li by tau cy"), "li $\\mathrm{bC}$");
        // C4: a complex number with several digits on each side.
        assert_eq!(render("li ci no ka'o re"), "li $30\\;\\text{ka'o}\\;2$");
        // C7: prose inside a failed mekso is not mathematical.
        assert!(
            !render_with_elision("li mo'e by te'u su'i pa").contains("$b$"),
            "a MOhE body keeps its words"
        );
        // C8: a fraction after a multiplication keeps its grouping in linear text.
        assert_eq!(
            render_linear("li re pi'i ci bi'e fe'i vo"),
            "li 2 × (3 ÷ 4)"
        );
        // A product before `÷` already reads left to right.
        assert_eq!(render_linear("li re pi'i ci fe'i vo"), "li 2 × 3 ÷ 4");
        // C9: a negated fraction needs no parentheses.
        assert_eq!(render("li va'a pa fi'u re"), "li $-\\frac{1}{2}$");
        // Embedded prose keeps its own numbers as nested formulas.
        assert_eq!(
            render("li mo'e vo danlu te'u su'i re"),
            "li $\\text{mo'e}(4\\;\\text{danlu})+2$"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn kept_words_use_the_selected_script() {
        let options = BracketRenderOptions {
            script: jbotci_orthography::LojbanScript::Cyrillic,
            ..acceptance_options()
        };
        let document = project("li mo'e lo danlu te'u su'i re", options);
        let mut output = Vec::new();
        append_mekso_markdown(&document, &mut output).expect("Markdown");
        let output = String::from_utf8(output).expect("UTF-8");
        assert!(output.contains('$'), "{output}");
        assert!(
            !output.contains("mo'e") && !output.contains("danlu"),
            "{output}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn long_chains_stay_flat_through_worker_json() {
        let source = format!("li {}", vec!["pa"; 512].join(" su'i "));
        let document = project(&source, acceptance_options());
        let json = serde_json::to_string(&document).expect("serialize");
        // The default recursion limit of 128 applies, as in the app.
        let decoded: MeksoDocument = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(decoded, document);
        let formula = document
            .runs
            .iter()
            .find_map(|run| match run.as_data() {
                data!(MeksoRun::Formula { expression, .. }) => Some(expression),
                data!(MeksoRun::Plain { .. }) => None,
            })
            .expect("one formula");
        let data!(MeksoExpr::Chain { links, .. }) = formula.as_data() else {
            panic!("a flat chain: {formula:?}");
        };
        assert_eq!(links.len(), 511);
    }

    /// Without BIhE every continuation takes the result so far as its left
    /// operand, so alternating sums and products nest one group per pair.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn alternating_chains_group_left_and_cross_worker_json() {
        assert_eq!(
            render("li pa su'i pa pi'i pa su'i pa"),
            "li $(1+1) \\times 1+1$"
        );
        for count in [8usize, 64, 512] {
            let operands = vec!["pa"; count + 1];
            let mut source = String::from("li pa");
            for (index, operand) in operands.iter().skip(1).enumerate() {
                source.push_str(if index % 2 == 0 { " su'i " } else { " pi'i " });
                source.push_str(operand);
            }
            let document = project(&source, acceptance_options());
            let json = serde_json::to_string(&document).expect("serialize");
            // The default recursion limit of 128 applies, as in the app.
            let decoded: MeksoDocument = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(decoded, document, "count={count}");
            let mut output = Vec::new();
            append_mekso_markdown(&document, &mut output).expect("Markdown");
            let output = String::from_utf8(output).expect("UTF-8");
            assert_eq!(
                output.matches('+').count(),
                count.div_ceil(2),
                "count={count}"
            );
            assert_eq!(
                output.matches("\\times").count(),
                count / 2,
                "count={count}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn leaves_nonmath_and_opaque_text_unchanged() {
        assert_eq!(
            render("mi viska zoi gy price $5 gy li re"),
            "mi viska zoi gy price \\$5 gy li $2$"
        );
        assert_eq!(
            render("mi viska zoi gy first\nsecond gy li re"),
            "mi viska zoi gy first\nsecond gy li $2$"
        );
        for source in [
            "by klama",
            "lo me do moi",
            "zo re",
            "lo'u li pa le'u",
            "zoi gy. li pa .gy.",
            "mi klama lo'ai broda sa'ai brode le'ai",
            "pa zei re",
        ] {
            let output = render(source);
            assert!(!output.contains('$'), "{source}: {output}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn honors_limits_and_cancellation() {
        let expected = render("li ci su'i vo pi'i mu du li cimu");
        assert_eq!(
            render_with_limit(
                "li ci su'i vo pi'i mu du li cimu",
                ByteLimit::new(expected.len()).unwrap(),
            )
            .expect("exact fit"),
            expected
        );
        assert!(matches!(
            render_with_limit(
                "li ci su'i vo pi'i mu du li cimu",
                ByteLimit::new(expected.len() - 1).unwrap(),
            ),
            Err(OutputError::Limit { .. })
        ));

        let source = "li pa su'i re";
        let cancellation = jbotci_interrupt::CancellationSource::new();
        cancellation.cancel();
        let words = segment_words_with_modifiers(source).expect("morphology");
        let tree = parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("syntax");
        assert!(matches!(
            project_mekso(
                tree.as_ref(),
                source,
                acceptance_options(),
                ByteLimit::new(usize::MAX).unwrap(),
                &cancellation.token(),
            ),
            Err(OutputError::Interrupted)
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_errors_stay_plain_barriers() {
        let source = "li re su'i";
        let words = segment_words_with_modifiers(source).expect("morphology");
        let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("recovered syntax");
        let document = project_recovered_mekso(
            &recovered,
            source,
            acceptance_options(),
            ByteLimit::new(usize::MAX).unwrap(),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("recovered projection");
        let mut output = Vec::new();
        append_mekso_markdown(&document, &mut output).expect("Markdown");
        let output = String::from_utf8(output).expect("UTF-8");
        assert!(output.contains("su'i"), "{output}");
        assert!(!output.contains("\\times"), "{output}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_elided_and_interleaved_source_order() {
        assert_eq!(
            render_with_elision("li re su'i pa lo'o"),
            // Plain shows the supplied sentence closer too (§3 Prose, §4).
            "li $2$ boi $+$ $1$ boi lo'o vau"
        );
        assert!(render_with_elision("mi viska re lo ci prenu").ends_with(" vau"));
        assert_eq!(
            render("li pa su'i re boi .ui pi'i ci"),
            "li $1$ su'i $2$ boi .ui pi'i $3$"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_the_quadratic_formula_acceptance_case() {
        let source = "go li .abu bi'e pi'i vei xy. te'a re ve'o su'i by. bi'e pi'i xy. su'i cy. du li no gi li xy. du li vei va'a by. ku'e su'i ja vu'u fe'a vei by. bi'e te'a re vu'u vo bi'e pi'i .abu bi'e pi'i cy. ve'o ku'e ve'o fe'i re bi'e pi'i .abu";
        let expected = "go li $a \\times (x^{2})+b \\times x+c$ du li $0$ gi li $x$ du li $\\frac{\\left(-b\\;(+\\;\\text{ja}\\;-)\\;\\sqrt{(b^{2}-4 \\times (a \\times c))}\\right)}{2 \\times a}$";
        assert_eq!(render(source), expected);
    }

    /// The node kinds of a formula in pre-order, each with the words that it
    /// stands for, or `-` when the notation supplies it.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn outline(expression: &MeksoExpr) -> String {
        let mut output = String::new();
        outline_into(expression, &mut output);
        output
    }

    #[requires(true)]
    #[ensures(output.len() > old(output.len()))]
    fn outline_into(expression: &MeksoExpr, output: &mut String) {
        let (name, children): (String, Vec<&MeksoExpr>) = match expression.as_data() {
            data!(MeksoExpr::Numeral { text, .. }) => (format!("num {text}"), Vec::new()),
            data!(MeksoExpr::Identifier { text, .. }) => (format!("id {text}"), Vec::new()),
            data!(MeksoExpr::Literal { parts, .. }) => {
                (format!("text {}", parts.join("|")), Vec::new())
            }
            data!(MeksoExpr::Operator { text, .. }) => (format!("op {text}"), Vec::new()),
            data!(MeksoExpr::Space) => {
                output.push('_');
                return;
            }
            data!(MeksoExpr::Row { items, .. }) => ("row".to_owned(), items.iter().collect()),
            data!(MeksoExpr::Group { body, origin, .. }) => (
                match origin {
                    NotationOrigin::Written { .. } => "written-group".to_owned(),
                    NotationOrigin::Supplied => "group".to_owned(),
                },
                vec![&**body],
            ),
            data!(MeksoExpr::Signed { body, .. }) => ("signed".to_owned(), vec![&**body]),
            data!(MeksoExpr::Prefix { body, .. }) => ("prefix".to_owned(), vec![&**body]),
            data!(MeksoExpr::Chain { first, links, .. }) => (
                "chain".to_owned(),
                std::iter::once(&**first)
                    .chain(links.iter().map(|link| &link.operand))
                    .collect(),
            ),
            data!(MeksoExpr::Fraction {
                numerator,
                denominator,
                ..
            }) => ("fraction".to_owned(), vec![&**numerator, &**denominator]),
            data!(MeksoExpr::Power { base, exponent, .. }) => {
                ("power".to_owned(), vec![&**base, &**exponent])
            }
            data!(MeksoExpr::Root {
                radicand,
                index,
                ..
            }) => (
                "root".to_owned(),
                std::iter::once(&**radicand)
                    .chain(index.as_deref())
                    .collect(),
            ),
            data!(MeksoExpr::Index { base, index, .. }) => {
                ("index".to_owned(), vec![&**base, &**index])
            }
            data!(MeksoExpr::Repeat { prefix, .. }) => ("repeat".to_owned(), vec![&**prefix]),
            data!(MeksoExpr::Overline { body, .. }) => ("overline".to_owned(), vec![&**body]),
            data!(MeksoExpr::Call {
                function,
                arguments,
                ..
            }) => (
                "call".to_owned(),
                std::iter::once(&**function).chain(arguments).collect(),
            ),
            data!(MeksoExpr::Vector { elements, .. }) => {
                ("vector".to_owned(), elements.iter().collect())
            }
            data!(MeksoExpr::Postfix {
                left,
                right,
                operator,
                ..
            }) => ("postfix".to_owned(), vec![&**left, &**right, &**operator]),
            data!(MeksoExpr::NamedGroup {
                introducer,
                body,
                ..
            }) => ("named".to_owned(), vec![&**introducer, &**body]),
        };
        output.push_str(&name);
        match expression.words() {
            Some(words) => output.push_str(&format!(" {}..{}", words.start, words.end)),
            None => output.push_str(" -"),
        }
        if !children.is_empty() {
            output.push_str(" (");
            for (index, child) in children.into_iter().enumerate() {
                if index > 0 {
                    output.push_str(", ");
                }
                outline_into(child, output);
            }
            output.push(')');
        }
    }

    /// The outline of every formula of `source`, after a round trip through
    /// the worker JSON.
    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn formula_outlines(source: &str) -> Vec<String> {
        let document = project(source, acceptance_options());
        let json = serde_json::to_string(&document).expect("serialize");
        let decoded: MeksoDocument = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(decoded, document, "{json}");
        document
            .runs
            .iter()
            .filter_map(|run| match run.as_data() {
                data!(MeksoRun::Formula { expression, .. }) => Some(outline(expression)),
                data!(MeksoRun::Plain { .. }) => None,
            })
            .collect()
    }

    /// Every notation node records the words that it stands for, including
    /// delimiters that it absorbs. Supplied numerals and supplied parentheses
    /// stand for no word of their own (spec §3.3).
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn notation_records_its_words() {
        // `vei ... ve'o` becomes a written pair over both delimiters.
        // li0 vei1 ci2 su'i3 re4 ve'o5 pi'i6 vo7
        assert_eq!(
            formula_outlines("li vei ci su'i re ve'o pi'i vo"),
            ["chain 1..8 (written-group 1..6 (chain 2..5 (num 3 2..3, num 2 4..5)), num 4 7..8)"]
        );
        // The pair stays when its body needs no grouping.
        // li0 vei1 ci2 ve'o3 su'i4 re5
        assert_eq!(
            formula_outlines("li vei ci ve'o su'i re"),
            ["chain 1..6 (written-group 1..4 (num 3 2..3), num 2 5..6)"]
        );
        // `ji'i` alone supplies the 1 that it qualifies.
        // li0 ji'i1
        assert_eq!(formula_outlines("li ji'i"), ["prefix 1..2 (num 1 -)"]);
        // `fi'u re` supplies the numerator 1.
        // li0 fi'u1 re2
        assert_eq!(
            formula_outlines("li fi'u re"),
            ["fraction 1..3 (num 1 -, num 2 2..3)"]
        );
        // A KE group after a connective is a written pair from `ke` through
        // `ke'e`, inside the supplied pair of the connection.
        // li0 pa1 .e2 ke3 re4 ke'e5
        assert_eq!(
            formula_outlines("li pa .e ke re ke'e"),
            [
                "group 1..6 (row 1..6 (num 1 1..2, _, text .e 2..3, _, written-group 3..6 (num 2 4..5)))"
            ]
        );
        // A bound operand keeps the tense of its connective.
        // li0 pa1 .e2 ba3 bo4 re5
        assert_eq!(
            formula_outlines("li pa .e ba bo re"),
            [
                "group 1..6 (row 1..6 (num 1 1..2, _, text .e|ba 2..4, _, text bo 4..5, _, \
                 num 2 5..6))"
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn worker_json_rejects_invalid_words() {
        for json in [
            r#"[{"kind":"numeral","text":"1","words":[3,2]}]"#,
            r#"[{"kind":"numeral","text":"1","words":[2,2]}]"#,
            r#"[{"kind":"identifier","text":"x","upright":false}]"#,
            r#"[{"kind":"literal","parts":[],"words":[0,1]}]"#,
            // A power must lie inside its own words.
            r#"[{"kind":"power","words":[0,2]},{"kind":"numeral","text":"1","words":[0,1]},{"kind":"numeral","text":"2","words":[2,3]}]"#,
        ] {
            assert!(
                serde_json::from_str::<MeksoExpr>(json).is_err(),
                "{json} must not decode"
            );
        }
        let supplied = r#"[{"kind":"group","group-kind":"parentheses","words":null},{"kind":"numeral","text":"1","words":[0,1]}]"#;
        let decoded = serde_json::from_str::<MeksoExpr>(supplied).expect("a supplied pair decodes");
        assert_eq!(outline(&decoded), "group 0..1 (num 1 0..1)");
        let json = serde_json::to_string(&decoded).expect("serialize");
        assert!(json.contains(r#""words":null"#), "{json}");
        assert_eq!(
            serde_json::from_str::<MeksoExpr>(&json).expect("deserialize"),
            decoded
        );
    }

    /// The reading of a formula as an operator tree. Groups only show the
    /// reading, so they disappear. Any notation outside the matrix
    /// vocabulary fails the test.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn reading(expression: &MeksoExpr) -> String {
        match expression.as_data() {
            data!(MeksoExpr::Identifier { text, .. }) | data!(MeksoExpr::Numeral { text, .. }) => {
                text.clone()
            }
            data!(MeksoExpr::Group { body, .. }) => reading(body),
            data!(MeksoExpr::Chain { first, links, .. }) => {
                links.iter().fold(reading(first), |left, link| {
                    let operator = match link.operator {
                        HorizontalOperator::Add => "+",
                        HorizontalOperator::Subtract => "-",
                        HorizontalOperator::Multiply => "*",
                        HorizontalOperator::Ratio => ":",
                    };
                    format!("({operator} {left} {})", reading(&link.operand))
                })
            }
            data!(MeksoExpr::Fraction {
                kind: FractionKind::Division,
                numerator,
                denominator,
                ..
            }) => format!("(/ {} {})", reading(numerator), reading(denominator)),
            data!(MeksoExpr::Power { base, exponent, .. }) => {
                format!("(^ {} {})", reading(base), reading(exponent))
            }
            data!(MeksoExpr::Root {
                radicand,
                index: Some(index),
                ..
            }) => format!("(root {} {})", reading(radicand), reading(index)),
            _ => panic!("notation outside the operator matrix: {expression:?}"),
        }
    }

    /// The CLL reading of `operands[0] op operands[1] op ...` (§18.5): an
    /// operator with `bi'e` binds closer than one without, operators with
    /// `bi'e` group from the right, and the others from the left. This is
    /// the mex and mex-1 grammar written as a fold, independent of the
    /// projection.
    #[requires(operands.len() == operators.len() + 1)]
    #[ensures(!ret.is_empty())]
    fn independent_reading(operands: &[&str], operators: &[(&str, bool)]) -> String {
        // Each mex-1 is a right-grouped run of operands joined by `bi'e`
        // operators.
        let mut runs: Vec<(Vec<&str>, Vec<&str>)> = vec![(vec![operands[0]], Vec::new())];
        let mut joins = Vec::new();
        for (index, (operator, bihe)) in operators.iter().enumerate() {
            if *bihe {
                let run = runs.last_mut().expect("a run");
                run.0.push(operands[index + 1]);
                run.1.push(*operator);
            } else {
                joins.push(*operator);
                runs.push((vec![operands[index + 1]], Vec::new()));
            }
        }
        let run_reading = |(run_operands, run_operators): &(Vec<&str>, Vec<&str>)| {
            let mut reading = run_operands[run_operands.len() - 1].to_owned();
            for index in (0..run_operators.len()).rev() {
                reading = format!(
                    "({} {} {reading})",
                    run_operators[index], run_operands[index]
                );
            }
            reading
        };
        let mut reading = run_reading(&runs[0]);
        for (operator, run) in joins.iter().zip(&runs[1..]) {
            reading = format!("({operator} {reading} {})", run_reading(run));
        }
        reading
    }

    /// Every ordered pair of the six operators, joined by plain chaining and
    /// by `bi'e` on either or both, reads as the CLL fold says. Every writer
    /// accepts the formula.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn operator_pairs_read_as_the_independent_fold() {
        // (Lojban operator, reading name)
        let operators = [
            ("su'i", "+"),
            ("vu'u", "-"),
            ("pi'i", "*"),
            ("fe'i", "/"),
            ("te'a", "^"),
            ("fe'a", "root"),
        ];
        let mut cases = 0;
        for (first, first_name) in operators {
            for (second, second_name) in operators {
                for (first_bihe, second_bihe) in
                    [(false, false), (true, false), (false, true), (true, true)]
                {
                    let bihe = |flag: bool| if flag { "bi'e " } else { "" };
                    let source = format!(
                        "li by {}{first} cy {}{second} dy",
                        bihe(first_bihe),
                        bihe(second_bihe)
                    );
                    let expected = independent_reading(
                        &["b", "c", "d"],
                        &[(first_name, first_bihe), (second_name, second_bihe)],
                    );
                    let document = project(&source, acceptance_options());
                    let formulas = document
                        .runs
                        .iter()
                        .filter_map(|run| match run.as_data() {
                            data!(MeksoRun::Formula { expression, .. }) => Some(expression),
                            data!(MeksoRun::Plain { .. }) => None,
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(formulas.len(), 1, "{source}: one formula");
                    assert_eq!(reading(formulas[0]), expected, "{source}");
                    // Every writer takes the formula. The Markdown test of
                    // render checks the shape of TeX, MathML parses as XML,
                    // and the linear text keeps the operands in order.
                    assert_mathml(&document);
                    let markdown = render(&source);
                    assert!(
                        markdown.starts_with("li $") && markdown.ends_with('$'),
                        "{markdown}"
                    );
                    let linear = render_linear(&source);
                    let order = ["𝑏", "𝑐", "𝑑"]
                        .map(|letter| linear.find(letter).unwrap_or_else(|| panic!("{linear}")));
                    assert!(order[0] < order[1] && order[1] < order[2], "{linear}");
                    cases += 1;
                }
            }
        }
        assert_eq!(cases, 144);
    }

    /// Redundant `vei` keeps a written pair and changes no reading.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn redundant_parentheses_keep_the_reading() {
        for (source, expected) in [
            ("li vei by su'i cy ve'o pi'i dy", "(* (+ b c) d)"),
            ("li by su'i vei cy pi'i dy ve'o", "(+ b (* c d))"),
            ("li vei vei by ve'o ve'o su'i cy", "(+ b c)"),
            ("li by vu'u vei cy vu'u dy", "(- b (- c d))"),
        ] {
            let document = project(source, acceptance_options());
            let expression = document
                .runs
                .iter()
                .find_map(|run| match run.as_data() {
                    data!(MeksoRun::Formula { expression, .. }) => Some(expression),
                    data!(MeksoRun::Plain { .. }) => None,
                })
                .unwrap_or_else(|| panic!("{source}: a formula"));
            assert_eq!(reading(expression), expected, "{source}");
            assert_mathml(&document);
        }
    }

    /// Whether the braces of a TeX body balance. An escaped brace is text.
    #[requires(true)]
    #[ensures(true)]
    fn tex_braces_balance(body: &str) -> bool {
        let mut depth = 0_usize;
        let mut characters = body.chars();
        while let Some(character) = characters.next() {
            match character {
                '\\' => {
                    characters.next();
                }
                '{' => depth += 1,
                '}' => match depth.checked_sub(1) {
                    Some(next) => depth = next,
                    None => return false,
                },
                _ => {}
            }
        }
        depth == 0
    }

    /// The case identifiers of the chapter 18 sweep that need the recovering
    /// parser. Each one is a bare mex that the book shows without `li`, so it
    /// is no complete text.
    const CLL_18_RECOVERED: &[&str] = &["18.77", "18.78", "18.105", "18.106", "18.108", "18.109"];

    /// The cases of the sweep without a formula. 18.39 names its variables
    /// with lerfu sumti, which stay words outside a mex (spec §1). 18.94 and
    /// 18.143 hold no math. The recovering parser marks all of 18.106, 18.108
    /// and 18.109 as one error, so no formula forms there.
    const CLL_18_WITHOUT_FORMULA: &[&str] =
        &["18.39", "18.94", "18.106", "18.108", "18.109", "18.143"];

    /// Every Lojban line of CLL chapter 18 projects, every formula matches the
    /// independent MathML oracle, crosses the worker JSON unchanged, and has a
    /// nonempty TeX body with balanced braces and a nonempty linear text.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cll_chapter_18_sweep() {
        let mut recovered = Vec::new();
        let mut without_formula = Vec::new();
        let mut cases = 0;
        let mut formulas = 0;
        for line in include_str!("testdata/cll-chapter-18.txt").lines() {
            if line.starts_with('#') {
                continue;
            }
            let (id, source) = line.split_once('\t').expect("an example id and a text");
            let words = segment_words_with_modifiers(source)
                .unwrap_or_else(|error| panic!("{id}: morphology: {error:?}"));
            let limit = ByteLimit::new(usize::MAX).unwrap();
            let never = jbotci_interrupt::CancellationToken::never();
            let document = match parse_syntax_tree_generated_model_with_source_and_options(
                &words,
                source,
                &ParseOptions::default(),
            ) {
                Ok(tree) => {
                    project_mekso(tree.as_ref(), source, acceptance_options(), limit, &never)
                }
                Err(_) => {
                    recovered.push(id);
                    let tree = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
                        &words,
                        source,
                        &ParseOptions::default(),
                    )
                    .unwrap_or_else(|error| panic!("{id}: recovered syntax: {error:?}"));
                    project_recovered_mekso(&tree, source, acceptance_options(), limit, &never)
                }
            }
            .unwrap_or_else(|error| panic!("{id}: projection: {error}"));
            assert_mathml(&document);
            let json = serde_json::to_string(&document).expect("serialize");
            let decoded: MeksoDocument = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(decoded, document, "{id}");
            let mut markdown = Vec::new();
            append_mekso_markdown(&document, &mut markdown).expect("Markdown");
            String::from_utf8(markdown).expect("Markdown is UTF-8");
            let formulas_before = formulas;
            for run in &document.runs {
                let data!(MeksoRun::Formula { expression, .. }) = run.as_data() else {
                    continue;
                };
                formulas += 1;
                let mut tex = Vec::new();
                crate::mekso::write_tex_body(expression, &mut tex).expect("TeX");
                let tex = String::from_utf8(tex).expect("TeX is UTF-8");
                assert!(!tex.is_empty() && tex_braces_balance(&tex), "{id}: {tex}");
                let mut linear = Vec::new();
                crate::mekso::write_mekso_linear(expression, &mut linear).expect("linear");
                assert!(!linear.is_empty(), "{id}");
            }
            if formulas == formulas_before {
                without_formula.push(id);
            }
            cases += 1;
        }
        assert_eq!(cases, 151);
        assert_eq!(recovered, CLL_18_RECOVERED);
        assert_eq!(without_formula, CLL_18_WITHOUT_FORMULA);
        assert_eq!(formulas, 205);
    }
}
