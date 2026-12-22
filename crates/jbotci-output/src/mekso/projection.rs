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
    ChainLink, FractionKind, GroupKind, HorizontalOperator, IndexKind, MeksoNumberSign, MeksoPrefix,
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
    #[requires(true)]
    #[ensures(true)]
    fn from_token(token: &Token, options: BracketRenderOptions) -> Self {
        match token.cmavo() {
            Some(Cmavo::Suhi) => Self::Add,
            Some(Cmavo::Vuhu) => Self::Subtract,
            Some(Cmavo::Pihi) => Self::Multiply,
            Some(Cmavo::Fehi) => Self::Divide,
            Some(Cmavo::Pahi) => Self::Ratio,
            Some(Cmavo::Teha) => Self::Power {
                word: token_literal(token, options),
            },
            Some(Cmavo::Feha) => Self::Root {
                word: token_literal(token, options),
            },
            Some(Cmavo::Juhu) => Self::RadixBase {
                word: token_literal(token, options),
            },
            Some(Cmavo::Vaha) => Self::Negate {
                word: token_literal(token, options),
            },
            _ => Self::Named {
                display: token_literal(token, options),
            },
        }
    }

    /// The notation for the operator on its own.
    #[requires(true)]
    #[ensures(true)]
    fn into_display(self) -> MeksoExpr {
        match self {
            Self::Add => operator_symbol("+"),
            Self::Subtract => operator_symbol("−"),
            Self::Multiply => operator_symbol("×"),
            Self::Divide => operator_symbol("÷"),
            Self::Ratio => operator_symbol("∶"),
            Self::Power { word }
            | Self::Root { word }
            | Self::RadixBase { word }
            | Self::Negate { word }
            | Self::Named { display: word } => word,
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
    Operator(Operator),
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
    fn operator(&mut self) -> Option<Operator> {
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
        if self.cancellation.is_cancelled() {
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
    fn advance_token(&mut self, token: &Token) {
        // Compact notation cannot hold an attached indicator or emphasis (§4).
        if !matches!(
            token.as_indicators().as_data(),
            WithIndicatorsData::Plain(_)
        ) {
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

    #[requires(self.building())]
    #[ensures(self.values.len() == old(self.values.len()) + 1)]
    fn push_named_operator(&mut self, display: MeksoExpr) {
        self.push(Value::Operator(Operator::Named { display }));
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
        match expression {
            Some(expression)
                if end > start
                    && self.range_is_compact(start, end)
                    && expression_literals_supported(&expression) =>
            {
                self.formulas.push(new!(PlannedFormula {
                    start,
                    end,
                    expression,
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
    let mut words = String::new();
    let mut formulas = formulas.into_iter().peekable();
    let mut index = start;
    while index < end {
        if let Some(formula) = formulas.next_if(|formula| formula.start == index) {
            let data!(PlannedFormula {
                end,
                expression,
                ..
            }) = formula.into_data();
            if !words.is_empty() {
                items.push(
                    try_new!(MeksoExpr::Literal {
                        text: std::mem::take(&mut words)
                    })
                    .ok()?,
                );
                items.push(new!(MeksoExpr::Space));
            }
            items.push(expression);
            items.push(new!(MeksoExpr::Space));
            index = end;
            continue;
        }
        for leaf in &occurrences[index].leaves {
            if !words.is_empty() {
                words.push(' ');
            }
            words.push_str(&leaf.text);
        }
        index += 1;
    }
    if !words.is_empty() {
        items.push(try_new!(MeksoExpr::Literal { text: words }).ok()?);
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
        let base = self.values.len();
        model::walk::number_words(self, node);
        if !self.building() {
            return;
        }
        self.values.truncate(base);
        let expression = match number_tokens(node) {
            Some(tokens) => parse_number_tokens(&tokens, self.options),
            None => literal(node_plain_text(node, self.options)),
        };
        self.push_expr(expression);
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
        let base = self.values.len();
        model::walk::letter_string(self, node);
        if !self.building() {
            return;
        }
        self.values.truncate(base);
        let expression = parse_letter_string(node, self.options);
        self.push_expr(expression);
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
        let base = self.values.len();
        model::walk::pa_run_quantifier(self, node);
        self.reduce_subscripted(base);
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
        let base = self.values.len();
        model::walk::lerfu_string_mekso(self, node);
        self.reduce_subscripted(base);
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
        let base = self.values.len();
        model::walk::lerfu_string_sumti(self, node);
        self.reduce_subscripted(base);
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
        let base = self.values.len();
        model::walk::mekso_quantifier(self, node);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(base, 1)
            .and_then(|mut children| children.expr())
        else {
            return self.fail();
        };
        self.push_expr(parenthesized(body));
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
        let base = self.values.len();
        model::walk::parenthesized_mekso_operand(self, node);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(base, 1)
            .and_then(|mut children| children.expr())
        else {
            return self.fail();
        };
        self.push_expr(parenthesized(body));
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
        let base = self.values.len();
        model::walk::infix_mekso(self, node);
        if !self.building() {
            return;
        }
        let count = 1 + 2 * node.continuations.len();
        let Some(children) = self.children(base, count) else {
            return;
        };
        match fold_infix(children) {
            Some(expression) => self.push_expr(expression),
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
        let base = self.values.len();
        model::walk::mekso_precedence(self, node);
        if !self.building() {
            return;
        }
        let count = if node.tail.is_some() { 3 } else { 1 };
        let Some(children) = self.children(base, count) else {
            return;
        };
        match fold_infix(children) {
            Some(expression) => self.push_expr(expression),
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
        let base = self.values.len();
        model::walk::exp_mex(self, node);
        if !self.building() {
            return;
        }
        let count = 1 + 2 * node.continuations.len();
        let Some(children) = self.children(base, count) else {
            return;
        };
        match fold_infix(children) {
            Some(expression) => self.push_expr(expression),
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
        let base = self.values.len();
        model::walk::exp_mex1(self, node);
        if !self.building() {
            return;
        }
        let count = if node.tail.is_some() { 3 } else { 1 };
        let Some(children) = self.children(base, count) else {
            return;
        };
        match fold_infix(children) {
            Some(expression) => self.push_expr(expression),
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
        let base = self.values.len();
        model::walk::forethought_call_mekso(self, node);
        if !self.building() {
            return;
        }
        let Some(children) = self.children(base, 1 + node.operands.len()) else {
            return;
        };
        match reduce_call(children) {
            Some(expression) => self.push_expr(expression),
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
        let base = self.values.len();
        model::walk::exp_peho_forethought_call_mekso(self, node);
        if !self.building() {
            return;
        }
        let Some(children) = self.children(base, 1 + node.operands.len()) else {
            return;
        };
        match reduce_call(children) {
            Some(expression) => self.push_expr(expression),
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
        let base = self.values.len();
        model::walk::mekso_operand(self, node);
        if !self.building() {
            return;
        }
        let Some(continuation) = &node.grouped_continuation else {
            return;
        };
        // `a .e ke b ke'e`: the KE group becomes parentheses after the
        // connective words.
        let Some(mut children) = self.children(base, 2) else {
            return;
        };
        let (Some(left), Some(body)) = (children.expr(), children.expr()) else {
            return self.fail();
        };
        let mut connective = node_plain_text(&continuation.operand_connective, self.options);
        if let Some(tense) = &continuation.tense_modal {
            connective.push(' ');
            connective.push_str(&node_plain_text(&**tense, self.options));
        }
        self.push_expr(parenthesized(row(vec![
            left,
            new!(MeksoExpr::Space),
            literal(connective),
            new!(MeksoExpr::Space),
            parenthesized(body),
        ])));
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
        let base = self.values.len();
        model::walk::afterthought_mekso_operand(self, node);
        if !self.building() || node.0.links.is_empty() {
            return;
        }
        let Some(mut children) = self.children(base, 1 + node.0.links.len()) else {
            return;
        };
        let Some(first) = children.expr() else {
            return self.fail();
        };
        let mut items = vec![first];
        for link in &node.0.links {
            let Some(operand) = children.expr() else {
                return self.fail();
            };
            items.push(new!(MeksoExpr::Space));
            items.push(literal(node_plain_text(
                &link.operand_connective,
                self.options,
            )));
            items.push(new!(MeksoExpr::Space));
            items.push(operand);
        }
        self.push_expr(parenthesized(row(items)));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_bound_mekso_operand(&mut self, node: &'tree model::BoundMeksoOperandSyntax) {
        if self.abandoned() {
            return;
        }
        let base = self.values.len();
        model::walk::bound_mekso_operand(self, node);
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(base, 2) else {
            return;
        };
        let (Some(left), Some(right)) = (children.expr(), children.expr()) else {
            return self.fail();
        };
        self.push_expr(parenthesized(row(vec![
            left,
            new!(MeksoExpr::Space),
            literal(node_plain_text(&node.operand_connective, self.options)),
            new!(MeksoExpr::Space),
            token_literal(&node.bo.value, self.options),
            new!(MeksoExpr::Space),
            right,
        ])));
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
        let base = self.values.len();
        model::walk::forethought_mekso_operand(self, node);
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(base, 2) else {
            return;
        };
        let (Some(left), Some(right)) = (children.expr(), children.expr()) else {
            return self.fail();
        };
        self.push_expr(forethought(
            node_plain_text(&node.gek, self.options),
            left,
            node_plain_text(&node.gik, self.options),
            right,
        ));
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
        let base = self.values.len();
        model::walk::exp_forethought_mex_operand(self, node);
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(base, 2) else {
            return;
        };
        let (Some(left), Some(right)) = (children.expr(), children.expr()) else {
            return self.fail();
        };
        self.push_expr(forethought(
            node_plain_text(&node.gek, self.options),
            left,
            node_plain_text(&node.gik, self.options),
            right,
        ));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_lahe_qualified_mekso_operand(
        &mut self,
        node: &'tree model::LaheQualifiedMeksoOperandSyntax,
    ) {
        let introducer = token_literal(&node.lahe.value, self.options);
        self.reduce_named_group(introducer, |this| {
            model::walk::lahe_qualified_mekso_operand(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_qualified_mekso_operand(&mut self, node: &'tree model::QualifiedMeksoOperandSyntax) {
        let introducer = row(vec![
            token_literal(&node.nahe, self.options),
            new!(MeksoExpr::Space),
            token_literal(&node.bo, self.options),
        ]);
        self.reduce_named_group(introducer, |this| {
            model::walk::qualified_mekso_operand(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_scalar_negated_mekso_operand(
        &mut self,
        node: &'tree model::ScalarNegatedMeksoOperandSyntax,
    ) {
        let introducer = token_literal(&node.nahe.value, self.options);
        self.reduce_named_group(introducer, |this| {
            model::walk::scalar_negated_mekso_operand(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_nahe_bo_mex_operand(&mut self, node: &'tree model::ExpNaheBoMexOperandSyntax) {
        let introducer = row(vec![
            token_literal(&node.nahe.value, self.options),
            new!(MeksoExpr::Space),
            token_literal(&node.bo.value, self.options),
        ]);
        self.reduce_named_group(introducer, |this| {
            model::walk::exp_nahe_bo_mex_operand(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_nahe_mex_operand(&mut self, node: &'tree model::ExpNaheMexOperandSyntax) {
        let introducer = token_literal(&node.nahe.value, self.options);
        self.reduce_named_group(introducer, |this| {
            model::walk::exp_nahe_mex_operand(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_lahe_mex_operand(&mut self, node: &'tree model::ExpLaheMexOperandSyntax) {
        let introducer = token_literal(&node.lahe.value, self.options);
        self.reduce_named_group(introducer, |this| {
            model::walk::exp_lahe_mex_operand(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_sumti_mekso_operand(&mut self, node: &'tree model::SumtiMeksoOperandSyntax) {
        let introducer = token_literal(&node.mohe.value, self.options);
        self.reduce_prose_group(introducer, |this| {
            model::walk::sumti_mekso_operand(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_selbri_mekso_operand(&mut self, node: &'tree model::SelbriMeksoOperandSyntax) {
        let introducer = token_literal(&node.nihe.value, self.options);
        self.reduce_prose_group(introducer, |this| {
            model::walk::selbri_mekso_operand(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_parenthesized_mex(&mut self, node: &'tree model::ExpParenthesizedMexSyntax) {
        if self.abandoned() {
            return;
        }
        let base = self.values.len();
        model::walk::exp_parenthesized_mex(self, node);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(base, 1)
            .and_then(|mut children| children.expr())
        else {
            return self.fail();
        };
        self.push_expr(parenthesized(body));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_array_mekso_operand(&mut self, node: &'tree model::ArrayMeksoOperandSyntax) {
        if self.abandoned() {
            return;
        }
        let base = self.values.len();
        model::walk::array_mekso_operand(self, node);
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(base, node.expressions.len()) else {
            return;
        };
        let mut elements = Vec::with_capacity(node.expressions.len());
        for _ in 0..node.expressions.len() {
            let Some(element) = children.expr() else {
                return self.fail();
            };
            elements.push(element);
        }
        self.push_expr(new!(MeksoExpr::Vector { elements }));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_primitive_mekso_operator(&mut self, node: &'tree model::PrimitiveMeksoOperatorSyntax) {
        if self.abandoned() {
            return;
        }
        let base = self.values.len();
        model::walk::primitive_mekso_operator(self, node);
        if !self.building() || self.children(base, 0).is_none() {
            return;
        }
        let operator = Operator::from_token(&node.0.value, self.options);
        self.push(Value::Operator(operator));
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
        let base = self.values.len();
        model::walk::experimental_connective_mekso_operator(self, node);
        if !self.building() || self.children(base, 0).is_none() {
            return;
        }
        self.push_named_operator(literal(node_plain_text(node, self.options)));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_converted_mekso_operator(&mut self, node: &'tree model::ConvertedMeksoOperatorSyntax) {
        let word = token_literal(&node.se.value, self.options);
        self.reduce_prefixed_operator(word, |this| {
            model::walk::converted_mekso_operator(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_scalar_negated_mekso_operator(
        &mut self,
        node: &'tree model::ScalarNegatedMeksoOperatorSyntax,
    ) {
        let word = token_literal(&node.nahe.value, self.options);
        self.reduce_prefixed_operator(word, |this| {
            model::walk::scalar_negated_mekso_operator(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_grouped_mekso_operator(&mut self, node: &'tree model::GroupedMeksoOperatorSyntax) {
        let word = token_literal(&node.ke.value, self.options);
        self.reduce_prefixed_operator(word, |this| model::walk::grouped_mekso_operator(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_selbri_mekso_operator(&mut self, node: &'tree model::SelbriMeksoOperatorSyntax) {
        if self.abandoned() {
            return;
        }
        let base = self.values.len();
        model::walk::selbri_mekso_operator(self, node);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(base, 1)
            .and_then(|mut children| children.prose())
        else {
            return self.fail();
        };
        let introducer = token_literal(&node.nahu.value, self.options);
        self.push_named_operator(new!(MeksoExpr::NamedGroup {
            introducer: Box::new(introducer),
            body: Box::new(body),
        }));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_operand_mekso_operator(&mut self, node: &'tree model::OperandMeksoOperatorSyntax) {
        if self.abandoned() {
            return;
        }
        let base = self.values.len();
        model::walk::operand_mekso_operator(self, node);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(base, 1)
            .and_then(|mut children| children.expr())
        else {
            return self.fail();
        };
        // `ma'o fy` names the function f. Any other operand keeps its MAhO.
        let display = match body.as_data() {
            data!(MeksoExpr::Identifier { .. }) => body,
            _ => new!(MeksoExpr::NamedGroup {
                introducer: Box::new(token_literal(&node.maho.value, self.options)),
                body: Box::new(body),
            }),
        };
        self.push_named_operator(display);
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_bound_mekso_operator(&mut self, node: &'tree model::BoundMeksoOperatorSyntax) {
        if self.abandoned() {
            return;
        }
        let base = self.values.len();
        model::walk::bound_mekso_operator(self, node);
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(base, 2) else {
            return;
        };
        let (Some(left), Some(right)) = (children.operator(), children.operator()) else {
            return self.fail();
        };
        let mut connective = node_plain_text(&node.connective, self.options);
        if let Some(tense) = &node.tense_modal {
            connective.push(' ');
            connective.push_str(&node_plain_text(&**tense, self.options));
        }
        self.push_named_operator(parenthesized(row(vec![
            left.into_display(),
            new!(MeksoExpr::Space),
            literal(connective),
            new!(MeksoExpr::Space),
            token_literal(&node.bo.value, self.options),
            new!(MeksoExpr::Space),
            right.into_display(),
        ])));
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
        let base = self.values.len();
        model::walk::forethought_mekso_operator(self, node);
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(base, 2) else {
            return;
        };
        let (Some(left), Some(right)) = (children.operator(), children.operator()) else {
            return self.fail();
        };
        self.push_named_operator(forethought(
            node_plain_text(&node.guhek, self.options),
            left.into_display(),
            node_plain_text(&node.gik, self.options),
            right.into_display(),
        ));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_mekso_operator(&mut self, node: &'tree model::MeksoOperatorSyntax) {
        if self.abandoned() {
            return;
        }
        let base = self.values.len();
        model::walk::mekso_operator(self, node);
        if !self.building() || node.continuations.is_empty() {
            return;
        }
        let Some(mut children) = self.children(base, 1 + node.continuations.len()) else {
            return;
        };
        let Some(leading) = children.operator() else {
            return self.fail();
        };
        let mut items = vec![leading.into_display()];
        for continuation in &node.continuations {
            let Some(operator) = children.operator() else {
                return self.fail();
            };
            items.push(new!(MeksoExpr::Space));
            match &**continuation {
                model::MeksoOperatorContinuationSyntax::AfterthoughtMeksoOperatorContinuation(
                    part,
                ) => {
                    items.push(literal(node_plain_text(&part.connective, self.options)));
                    items.push(new!(MeksoExpr::Space));
                    items.push(operator.into_display());
                }
                model::MeksoOperatorContinuationSyntax::GroupedMeksoOperatorContinuation(part) => {
                    let mut connective = node_plain_text(&*part.connective, self.options);
                    if let Some(tense) = &part.tense_modal {
                        connective.push(' ');
                        connective.push_str(&node_plain_text(&**tense, self.options));
                    }
                    items.push(literal(connective));
                    items.push(new!(MeksoExpr::Space));
                    items.push(parenthesized(operator.into_display()));
                }
            }
        }
        self.push_named_operator(parenthesized(row(items)));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_rp_parts(&mut self, node: &'tree model::ExpRpPartsSyntax) {
        if self.abandoned() {
            return;
        }
        let base = self.values.len();
        model::walk::exp_rp_parts(self, node);
        if !self.building() {
            return;
        }
        let Some(children) = self.children(base, 1 + 2 * node.tails.len()) else {
            return;
        };
        match fold_postfix(children) {
            Some(expression) => self.push_expr(expression),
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
        let base = self.values.len();
        model::walk::reverse_polish_parts(self, node);
        if !self.building() {
            return;
        }
        let Some(children) = self.children(base, 1 + 2 * node.tails.len()) else {
            return;
        };
        match fold_postfix(children) {
            Some(expression) => self.push_expr(expression),
            None => self.fail(),
        }
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_reverse_polish_mex(&mut self, node: &'tree model::ExpReversePolishMexSyntax) {
        let introducer = token_literal(&node.fuha, self.options);
        self.reduce_introduced(introducer, |this| {
            model::walk::exp_reverse_polish_mex(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_reverse_polish_mekso(&mut self, node: &'tree model::ReversePolishMeksoSyntax) {
        let introducer = token_literal(&node.fuha.value, self.options);
        self.reduce_introduced(introducer, |this| {
            model::walk::reverse_polish_mekso(this, node)
        });
    }
}

impl Projection<'_> {
    /// Attach the XI subscripts that follow a number or letter string.
    #[requires(true)]
    #[ensures(true)]
    fn reduce_subscripted(&mut self, base: usize) {
        if !self.building() {
            return;
        }
        let mut children = self.all_children(base);
        let Some(mut expression) = children.expr() else {
            return self.fail();
        };
        for value in children.values {
            let Value::Expr(index) = value else {
                return self.fail();
            };
            expression = attach_xi(expression, index);
        }
        self.push_expr(expression);
    }

    /// A qualifier word before one operand: `la'e`, `na'e bo`, a scalar
    /// negator.
    #[requires(true)]
    #[ensures(true)]
    fn reduce_named_group(&mut self, introducer: MeksoExpr, descend: impl FnOnce(&mut Self)) {
        if self.abandoned() {
            return;
        }
        let base = self.values.len();
        descend(self);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(base, 1)
            .and_then(|mut children| children.expr())
        else {
            return self.fail();
        };
        self.push_expr(new!(MeksoExpr::NamedGroup {
            introducer: Box::new(introducer),
            body: Box::new(body),
        }));
    }

    /// A MOhE sumti or a NIhE selbri as an operand.
    #[requires(true)]
    #[ensures(true)]
    fn reduce_prose_group(&mut self, introducer: MeksoExpr, descend: impl FnOnce(&mut Self)) {
        if self.abandoned() {
            return;
        }
        let base = self.values.len();
        descend(self);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(base, 1)
            .and_then(|mut children| children.prose())
        else {
            return self.fail();
        };
        self.push_expr(new!(MeksoExpr::NamedGroup {
            introducer: Box::new(introducer),
            body: Box::new(body),
        }));
    }

    /// A word before one operator: `se`, a scalar negator, `ke`.
    #[requires(true)]
    #[ensures(true)]
    fn reduce_prefixed_operator(&mut self, word: MeksoExpr, descend: impl FnOnce(&mut Self)) {
        if self.abandoned() {
            return;
        }
        let base = self.values.len();
        descend(self);
        if !self.building() {
            return;
        }
        let Some(inner) = self
            .children(base, 1)
            .and_then(|mut children| children.operator())
        else {
            return self.fail();
        };
        self.push_named_operator(parenthesized(row(vec![
            word,
            new!(MeksoExpr::Space),
            inner.into_display(),
        ])));
    }

    /// A reverse Polish expression after its `fu'a`.
    #[requires(true)]
    #[ensures(true)]
    fn reduce_introduced(&mut self, introducer: MeksoExpr, descend: impl FnOnce(&mut Self)) {
        if self.abandoned() {
            return;
        }
        let base = self.values.len();
        descend(self);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(base, 1)
            .and_then(|mut children| children.expr())
        else {
            return self.fail();
        };
        self.push_expr(row(vec![introducer, new!(MeksoExpr::Space), body]));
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
        let operator = children.operator()?;
        expression = new!(MeksoExpr::Postfix {
            left: Box::new(expression),
            right: Box::new(right),
            operator: Box::new(operator.into_display()),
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
#[requires(!first_word.is_empty() && !second_word.is_empty())]
#[ensures(matches!(ret.as_data(), data!(MeksoExpr::Group { .. })))]
fn forethought(
    first_word: String,
    first: MeksoExpr,
    second_word: String,
    second: MeksoExpr,
) -> MeksoExpr {
    parenthesized(row(vec![
        literal(first_word),
        new!(MeksoExpr::Space),
        first,
        new!(MeksoExpr::Space),
        literal(second_word),
        new!(MeksoExpr::Space),
        second,
    ]))
}

#[requires(!items.is_empty())]
#[ensures(old(items.len()) == 1 || matches!(ret.as_data(), data!(MeksoExpr::Row { .. })))]
fn row(items: Vec<MeksoExpr>) -> MeksoExpr {
    if items.len() == 1 {
        items.into_iter().next().expect("one row item")
    } else {
        new!(MeksoExpr::Row { items })
    }
}

#[requires(true)]
#[ensures(matches!(ret.as_data(), data!(MeksoExpr::Group { kind: GroupKind::Parentheses, .. })))]
fn parenthesized(body: MeksoExpr) -> MeksoExpr {
    new!(MeksoExpr::Group {
        kind: GroupKind::Parentheses,
        body: Box::new(body),
    })
}

#[requires(!text.is_empty())]
#[ensures(matches!(ret.as_data(), data!(MeksoExpr::Literal { .. })))]
fn literal(text: String) -> MeksoExpr {
    new!(MeksoExpr::Literal { text })
}

#[requires(!text.is_empty())]
#[ensures(matches!(ret.as_data(), data!(MeksoExpr::Numeral { .. })))]
fn numeral(text: String) -> MeksoExpr {
    new!(MeksoExpr::Numeral { text })
}

#[requires(!text.is_empty())]
#[ensures(matches!(ret.as_data(), data!(MeksoExpr::Identifier { .. })))]
fn identifier(text: String, upright: bool) -> MeksoExpr {
    new!(MeksoExpr::Identifier { text, upright })
}

#[requires(!text.is_empty())]
#[ensures(matches!(ret.as_data(), data!(MeksoExpr::Operator { .. })))]
fn operator_symbol(text: &str) -> MeksoExpr {
    new!(MeksoExpr::Operator {
        text: text.to_owned()
    })
}

#[requires(true)]
#[ensures(matches!(ret.as_data(), data!(MeksoExpr::Literal { .. })))]
fn token_literal(token: &Token, options: BracketRenderOptions) -> MeksoExpr {
    literal(token_plain_text(token, options))
}

/// The words of one token exactly as plain shows them, in the selected script.
#[requires(true)]
#[ensures(!ret.is_empty())]
fn token_plain_text(token: &Token, options: BracketRenderOptions) -> String {
    // Only the projection charges the request budget. This copy is the source
    // of a notation literal, which the writers charge when they emit it.
    let context =
        crate::brackets::BracketContext::new(options, crate::budget::OutputBudget::unlimited());
    let expr = crate::brackets::word(token, &context).expect("unbounded token rendering");
    let occurrence = crate::sexpr::plain_occurrence(0, &expr);
    join_leaves(std::slice::from_ref(&occurrence))
}

/// The words of a node exactly as plain shows them, in the selected script.
#[requires(true)]
#[ensures(!ret.is_empty())]
fn node_plain_text<T: model::TreeNode>(node: &T, options: BracketRenderOptions) -> String {
    let occurrences = crate::brackets::generated_model_plain_occurrences(
        node,
        options,
        &crate::budget::OutputBudget::unlimited(),
        &jbotci_interrupt::CancellationToken::never(),
    )
    .expect("unbounded node rendering");
    join_leaves(&occurrences)
}

#[requires(occurrences.iter().any(|occurrence| !occurrence.leaves.is_empty()))]
#[ensures(!ret.is_empty())]
fn join_leaves(occurrences: &[PlainOccurrence]) -> String {
    let mut text = String::new();
    for leaf in occurrences.iter().flat_map(|occurrence| &occurrence.leaves) {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&leaf.text);
    }
    text
}

/// Whether every literal can go into TeX `\text{...}` and MathML `mtext`.
#[requires(true)]
#[ensures(true)]
fn expression_literals_supported(root: &MeksoExpr) -> bool {
    let mut pending = vec![root];
    while let Some(expression) = pending.pop() {
        match expression.as_data() {
            data!(MeksoExpr::Literal { text }) => {
                if text.chars().any(|character| {
                    matches!(character, '\\' | '^' | '~') || character.is_control()
                }) {
                    return false;
                }
            }
            data!(MeksoExpr::Numeral { .. })
            | data!(MeksoExpr::Identifier { .. })
            | data!(MeksoExpr::Operator { .. })
            | data!(MeksoExpr::Space) => {}
            data!(MeksoExpr::Row { items }) => pending.extend(items),
            data!(MeksoExpr::Group { body, .. })
            | data!(MeksoExpr::Signed { body, .. })
            | data!(MeksoExpr::Prefix { body, .. }) => pending.push(body),
            data!(MeksoExpr::Chain { first, links }) => {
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
            data!(MeksoExpr::Power { base, exponent }) => {
                pending.push(base);
                pending.push(exponent);
            }
            data!(MeksoExpr::Root { radicand, index }) => {
                pending.push(radicand);
                pending.extend(index.as_deref());
            }
            data!(MeksoExpr::Index { base, index, .. }) => {
                pending.push(base);
                pending.push(index);
            }
            data!(MeksoExpr::Repeat { prefix, .. })
            | data!(MeksoExpr::Overline { body: prefix }) => pending.push(prefix),
            data!(MeksoExpr::Call {
                function,
                arguments
            }) => {
                pending.push(function);
                pending.extend(arguments);
            }
            data!(MeksoExpr::Vector { elements }) => pending.extend(elements),
            data!(MeksoExpr::Postfix {
                left,
                right,
                operator
            }) => {
                pending.push(left);
                pending.push(right);
                pending.push(operator);
            }
            data!(MeksoExpr::NamedGroup { introducer, body }) => {
                pending.push(introducer);
                pending.push(body);
            }
        }
    }
    true
}

/// One infix operation of the left fold (§2).
#[requires(true)]
#[ensures(true)]
fn make_infix(left: MeksoExpr, operator: Operator, right: MeksoExpr) -> MeksoExpr {
    match operator {
        Operator::Add => chain(left, HorizontalOperator::Add, right),
        Operator::Subtract => chain(left, HorizontalOperator::Subtract, right),
        Operator::Multiply => chain(left, HorizontalOperator::Multiply, right),
        Operator::Ratio => chain(left, HorizontalOperator::Ratio, right),
        Operator::Divide => new!(MeksoExpr::Fraction {
            kind: FractionKind::Division,
            numerator: Box::new(left),
            denominator: Box::new(right),
        }),
        Operator::Power { .. } => new!(MeksoExpr::Power {
            base: Box::new(script_base(left)),
            exponent: Box::new(right),
        }),
        // `a fe'a b` is the b-th root of a.
        Operator::Root { .. } => new!(MeksoExpr::Root {
            radicand: Box::new(left),
            index: Some(Box::new(right)),
        }),
        Operator::RadixBase { word } => {
            if is_decimal_numeral(&left) && is_unsigned_decimal(&right) {
                new!(MeksoExpr::Index {
                    kind: IndexKind::Base,
                    base: Box::new(script_base(left)),
                    index: Box::new(right),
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
    let right = fence_chain_operand(right, level, true);
    match left.into_data() {
        data!(MeksoExpr::Chain { first, mut links })
            if level != 0 && links[0].operator.level() == level =>
        {
            links.push(ChainLink {
                operator,
                operand: right,
            });
            new!(MeksoExpr::Chain { first, links })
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
        data!(MeksoExpr::Literal { text }) if text.contains(' ') => parenthesized(expression),
        _ => expression,
    }
}

#[requires(true)]
#[ensures(true)]
fn make_call(function: Operator, arguments: Vec<MeksoExpr>) -> MeksoExpr {
    if arguments.len() == 1 {
        let argument = arguments.into_iter().next().expect("one argument");
        return match function {
            Operator::Root { .. } => new!(MeksoExpr::Root {
                radicand: Box::new(argument),
                index: None,
            }),
            Operator::Negate { .. } => new!(MeksoExpr::Signed {
                sign: MeksoNumberSign::Negative,
                body: Box::new(signed_body(argument)),
            }),
            function => new!(MeksoExpr::Call {
                function: Box::new(function.into_display()),
                arguments: vec![argument],
            }),
        };
    }
    new!(MeksoExpr::Call {
        function: Box::new(function.into_display()),
        arguments,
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
        data!(MeksoExpr::Literal { text }) if text.contains(' ') => parenthesized(expression),
        _ => expression,
    }
}

#[requires(true)]
#[ensures(matches!(ret.as_data(), data!(MeksoExpr::Row { .. })))]
fn named_infix(left: MeksoExpr, operator: MeksoExpr, right: MeksoExpr) -> MeksoExpr {
    new!(MeksoExpr::Row {
        items: vec![
            fence_compound(left),
            new!(MeksoExpr::Space),
            operator,
            new!(MeksoExpr::Space),
            fence_compound(right),
        ]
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

#[requires(true)]
#[ensures(matches!(ret.as_data(), data!(MeksoExpr::Index { kind: IndexKind::Subscript, .. })))]
fn attach_xi(expression: MeksoExpr, index: MeksoExpr) -> MeksoExpr {
    // A subscript on a subscripted base nests inside the innermost index.
    let mut bases = Vec::new();
    let mut current = expression;
    loop {
        match current.into_data() {
            data!(MeksoExpr::Index {
                kind: IndexKind::Subscript,
                base,
                index,
            }) => {
                bases.push(base);
                current = *index;
            }
            other => {
                let current = MeksoExpr::from_data(other);
                if bases.is_empty() {
                    return new!(MeksoExpr::Index {
                        kind: IndexKind::Subscript,
                        base: Box::new(script_base(current)),
                        index: Box::new(index),
                    });
                }
                let mut nested = new!(MeksoExpr::Index {
                    kind: IndexKind::Subscript,
                    base: Box::new(current),
                    index: Box::new(index),
                });
                for base in bases.into_iter().rev() {
                    nested = new!(MeksoExpr::Index {
                        kind: IndexKind::Subscript,
                        base,
                        index: Box::new(nested),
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
        data!(MeksoExpr::Literal { text }) if text.contains(' ') => parenthesized(expression),
        _ => expression,
    }
}

#[requires(true)]
#[ensures(ret -> matches!(expression.as_data(), data!(MeksoExpr::Numeral { .. })))]
fn is_decimal_numeral(expression: &MeksoExpr) -> bool {
    matches!(expression.as_data(), data!(MeksoExpr::Numeral { text }) if text.chars().all(|character| character.is_ascii_digit() || character == '.'))
}

#[requires(true)]
#[ensures(ret -> matches!(expression.as_data(), data!(MeksoExpr::Numeral { .. })))]
fn is_unsigned_decimal(expression: &MeksoExpr) -> bool {
    matches!(expression.as_data(), data!(MeksoExpr::Numeral { text }) if !text.is_empty() && text.chars().all(|character| character.is_ascii_digit()))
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

#[requires(!tokens.is_empty())]
#[ensures(true)]
fn parse_number_tokens(tokens: &[&Token], options: BracketRenderOptions) -> MeksoExpr {
    let parsed = tokens
        .iter()
        .map(|token| token.cmavo())
        .collect::<Option<Vec<_>>>()
        .and_then(|items| parse_pa_items(&items, tokens, options));
    parsed.unwrap_or_else(|| {
        let mut text = String::new();
        for token in tokens {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&token_plain_text(token, options));
        }
        literal(text)
    })
}

#[requires(!items.is_empty() && items.len() == tokens.len())]
#[ensures(true)]
fn parse_pa_items(
    items: &[Cmavo],
    tokens: &[&Token],
    options: BracketRenderOptions,
) -> Option<MeksoExpr> {
    let (sign, body, body_tokens) = match items {
        [Cmavo::Mahu, rest @ ..] if !rest.is_empty() => {
            (Some(MeksoNumberSign::Positive), rest, &tokens[1..])
        }
        [Cmavo::Nihu, rest @ ..] if !rest.is_empty() => {
            (Some(MeksoNumberSign::Negative), rest, &tokens[1..])
        }
        _ => (None, items, tokens),
    };
    let (percent, body, body_tokens) = match body {
        [rest @ .., Cmavo::Cehi] if !rest.is_empty() => {
            (true, rest, &body_tokens[..body_tokens.len() - 1])
        }
        _ => (false, body, body_tokens),
    };
    let mut expression = parse_unsigned_pa(body, body_tokens, options)?;
    if percent {
        expression = row(vec![expression, operator_symbol("%")]);
    }
    if let Some(sign) = sign {
        expression = new!(MeksoExpr::Signed {
            sign,
            body: Box::new(expression),
        });
    }
    Some(expression)
}

#[requires(!items.is_empty() && items.len() == tokens.len())]
#[ensures(true)]
fn parse_unsigned_pa(
    items: &[Cmavo],
    tokens: &[&Token],
    options: BracketRenderOptions,
) -> Option<MeksoExpr> {
    match items {
        [Cmavo::Pai] => return Some(identifier("π".to_owned(), false)),
        [Cmavo::Teho] => return Some(identifier("e".to_owned(), true)),
        [Cmavo::Kaho] => return Some(identifier("i".to_owned(), true)),
        [Cmavo::Cihi] => return Some(operator_symbol("∞")),
        [Cmavo::Cihi, Cmavo::No] => {
            return Some(new!(MeksoExpr::Index {
                kind: IndexKind::Subscript,
                base: Box::new(identifier("ℵ".to_owned(), false)),
                index: Box::new(numeral("0".to_owned())),
            }));
        }
        [Cmavo::Fihu] => return Some(identifier("φ".to_owned(), false)),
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
        let text = if rest.is_empty() {
            "1".to_owned()
        } else {
            decimal_text(rest, false)?
        };
        return Some(new!(MeksoExpr::Prefix {
            operator,
            body: Box::new(numeral(text)),
        }));
    }
    if let Some(position) = items.iter().position(|item| *item == Cmavo::Fihu) {
        let (numerator, denominator) = items.split_at(position);
        let denominator = &denominator[1..];
        if decimal_digits(numerator) && decimal_digits(denominator) && !denominator.is_empty() {
            return Some(new!(MeksoExpr::Fraction {
                kind: FractionKind::Literal,
                numerator: Box::new(numeral(if numerator.is_empty() {
                    "1".to_owned()
                } else {
                    decimal_text(numerator, false)?
                })),
                denominator: Box::new(numeral(decimal_text(denominator, false)?)),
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
            let period = decimal_text(period, false)?;
            if prefix.is_empty() {
                return Some(new!(MeksoExpr::Overline {
                    body: Box::new(numeral(period)),
                }));
            }
            let prefix = if prefix == [Cmavo::Pi] {
                ".".to_owned()
            } else {
                decimal_text(prefix, true)?
            };
            return Some(new!(MeksoExpr::Repeat {
                prefix: Box::new(numeral(prefix)),
                period,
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
        ));
    }
    // A complex number `a ka'o b` keeps its word between two decimal parts.
    if let Some(position) = items.iter().position(|item| *item == Cmavo::Kaho)
        && position > 0
        && simple_decimal_items(&items[..position])
        && simple_decimal_items(&items[position + 1..])
    {
        return Some(row(vec![
            numeral(decimal_text(&items[..position], false)?),
            new!(MeksoExpr::Space),
            token_literal(tokens[position], options),
            new!(MeksoExpr::Space),
            numeral(decimal_text(&items[position + 1..], false)?),
        ]));
    }
    decimal_text(items, true).map(numeral)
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
/// that letter only, relative to the active shift (CLL §17.3). Anything else
/// keeps the words.
#[requires(true)]
#[ensures(true)]
fn parse_letter_string(
    node: &model::LetterStringSyntax,
    options: BracketRenderOptions,
) -> MeksoExpr {
    let literal_words = || literal(node_plain_text(node, options));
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
        return literal_words();
    }
    for continuation in &node.continuations {
        match &**continuation {
            model::LetterStringContinuationSyntax::LetterStringLerfuContinuation(part) => {
                if letter(&*part.0, &mut output).is_none() {
                    return literal_words();
                }
            }
            model::LetterStringContinuationSyntax::LetterStringPaContinuation(part) => {
                let Some(digit) = part.0.cmavo().and_then(|item| decimal_digit(&item)) else {
                    return literal_words();
                };
                output.push(digit);
            }
        }
    }
    if output.is_empty() || dangling_shift {
        return literal_words();
    }
    identifier(output, false)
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
            data!(MeksoExpr::Numeral { text }) => expected_text_element("mn", "", text, output),
            data!(MeksoExpr::Identifier { text, upright }) => expected_text_element(
                "mi",
                if *upright {
                    " mathvariant=\"normal\""
                } else {
                    ""
                },
                text,
                output,
            ),
            data!(MeksoExpr::Literal { text }) => expected_text_element("mtext", "", text, output),
            data!(MeksoExpr::Operator { text }) => expected_text_element("mo", "", text, output),
            data!(MeksoExpr::Row { items }) => {
                expected_mathml_row(&items.iter().collect::<Vec<_>>(), output)
            }
            data!(MeksoExpr::Space) => output.push_str("<mspace width=\"0.25em\"/>"),
            data!(MeksoExpr::Group { kind, body }) => {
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
            data!(MeksoExpr::Signed { sign, body }) => {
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
            data!(MeksoExpr::Prefix { operator, body }) => {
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
            data!(MeksoExpr::Chain { first, links }) => {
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
            data!(MeksoExpr::Power { base, exponent }) => {
                expected_mathml_children("msup", "", &[base, exponent], output)
            }
            data!(MeksoExpr::Root { radicand, index }) => {
                if let Some(index) = index {
                    expected_mathml_children("mroot", "", &[radicand, index], output);
                } else {
                    expected_mathml_children("msqrt", "", &[radicand], output);
                }
            }
            data!(MeksoExpr::Index { base, index, .. }) => {
                expected_mathml_children("msub", "", &[base, index], output)
            }
            data!(MeksoExpr::Repeat { prefix, period }) => {
                output.push_str("<mrow>");
                expected_mathml_body(prefix, output);
                output.push_str("<mover accent=\"true\">");
                expected_text_element("mn", "", period, output);
                expected_text_element("mo", " stretchy=\"true\"", "¯", output);
                output.push_str("</mover></mrow>");
            }
            data!(MeksoExpr::Overline { body }) => {
                output.push_str("<mover accent=\"true\">");
                expected_mathml_body(body, output);
                expected_text_element("mo", " stretchy=\"true\"", "¯", output);
                output.push_str("</mover>");
            }
            data!(MeksoExpr::Call {
                function,
                arguments,
            }) => {
                output.push_str("<mrow>");
                expected_mathml_body(function, output);
                expected_mathml_list("(", ")", arguments, output);
                output.push_str("</mrow>");
            }
            data!(MeksoExpr::Vector { elements }) => {
                expected_mathml_list("[", "]", elements, output);
            }
            data!(MeksoExpr::Postfix {
                left,
                right,
                operator,
            }) => {
                output.push_str("<mrow>");
                expected_mathml_body(left, output);
                output.push_str("<mspace width=\"0.25em\"/>");
                expected_mathml_body(right, output);
                output.push_str("<mspace width=\"0.25em\"/>");
                expected_mathml_body(operator, output);
                output.push_str("</mrow>");
            }
            data!(MeksoExpr::NamedGroup { introducer, body }) => {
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
}
