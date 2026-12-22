use std::collections::HashMap;

#[allow(unused_imports)]
use bityzba::{contract_trait, data, ensures, invariant, new, requires, try_new};
use jbotci_morphology::{Cmavo, WordLikeData};
use jbotci_syntax::generated_model::{self as model, TreeWalkable as _};
use jbotci_syntax::{Token, WithIndicatorsData};

use crate::budget::{ByteLimit, RequestOutput};
use crate::mekso::model::{MeksoExprData, MeksoRunData};
use crate::mekso::{
    FractionKind, GroupKind, HorizontalOperator, IndexKind, MeksoNumberSign, MeksoPrefix,
};
use crate::{BracketRenderOptions, OutputError};

use super::{MeksoDocument, MeksoExpr, MeksoRun, PlainOccurrence};

#[requires(true)]
#[ensures(true)]
fn discard_supplied_sentence_vau(occurrences: &mut Vec<PlainOccurrence>) {
    // The supplied outer sentence closer is outside the mekso display. A
    // written VAU has a normal role and remains in source order.
    if occurrences.last().is_some_and(|occurrence| {
        occurrence.leaves.len() == 1
            && occurrence.leaves[0].role == crate::BracketSourceFragmentRole::Elided
            && occurrence.leaves[0].text == "vau"
    }) {
        occurrences.pop();
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub fn project_mekso(
    tree: &model::TextSyntax,
    source: &str,
    options: BracketRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<MeksoDocument, OutputError> {
    let _ = source;
    let request = RequestOutput::for_text(limit);
    let mut occurrences = crate::brackets::generated_model_plain_occurrences(
        tree,
        options,
        &request.projection(),
        cancellation,
    )?;
    discard_supplied_sentence_vau(&mut occurrences);
    project_valid_node_with_occurrences(
        tree,
        options,
        request.projection(),
        occurrences,
        cancellation,
    )
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn project_valid_node<T>(
    node: &T,
    options: BracketRenderOptions,
    budget: crate::budget::OutputBudget,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<MeksoDocument, OutputError>
where
    T: model::TreeNode + for<'tree> model::TreeWalkable<'tree>,
{
    let occurrences =
        crate::brackets::generated_model_plain_occurrences(node, options, &budget, cancellation)?;
    project_valid_node_with_occurrences(node, options, budget, occurrences, cancellation)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn project_valid_node_with_occurrences<T>(
    node: &T,
    options: BracketRenderOptions,
    budget: crate::budget::OutputBudget,
    occurrences: Vec<PlainOccurrence>,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<MeksoDocument, OutputError>
where
    T: model::TreeNode + for<'tree> model::TreeWalkable<'tree>,
{
    let mut projection = ValidProjection {
        occurrences,
        cursor: 0,
        runs: Vec::new(),
        options,
        cancellation: cancellation.clone(),
        error: None,
        math_depth: 0,
        operator_words: 0,
        budget,
    };
    node.walk_with(&mut projection);
    if let Some(error) = projection.error {
        return Err(error);
    }
    projection.flush_elided();
    if projection.cursor != projection.occurrences.len() {
        return Err(OutputError::Render(
            "mekso projection did not consume every plain occurrence".to_owned(),
        ));
    }
    Ok(new!(MeksoDocument {
        runs: projection.runs,
    }))
}

#[invariant(true)]
struct ValidProjection {
    occurrences: Vec<PlainOccurrence>,
    cursor: usize,
    runs: Vec<MeksoRun>,
    options: BracketRenderOptions,
    cancellation: jbotci_interrupt::CancellationToken,
    error: Option<OutputError>,
    math_depth: usize,
    operator_words: usize,
    budget: crate::budget::OutputBudget,
}

#[invariant(true)]
#[derive(Default)]
struct MeksoShape {
    operations: usize,
    bihe: bool,
    free_modifiers: bool,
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
    #[ensures(true)]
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

    #[requires(true)]
    #[ensures(true)]
    fn walk_free_modifier(&mut self, node: &'tree model::FreeModifierSyntax) {
        if !matches!(node, model::FreeModifierSyntax::XiFreeModifier(_)) {
            self.free_modifiers = true;
        }
        model::walk::free_modifier(self, node);
    }
}

impl ValidProjection {
    #[requires(true)]
    #[ensures(true)]
    fn flush_elided(&mut self) {
        while let Some(occurrence) = self.occurrences.get(self.cursor)
            && occurrence
                .leaves
                .iter()
                .all(|leaf| leaf.role == crate::BracketSourceFragmentRole::Elided)
        {
            self.push_plain_occurrence();
        }
    }

    #[requires(self.cursor < self.occurrences.len())]
    #[ensures(self.cursor == old(self.cursor) + 1)]
    fn push_plain_occurrence(&mut self) {
        let occurrence = self.occurrences[self.cursor].clone();
        self.cursor += 1;
        self.runs.push(new!(MeksoRun::Plain {
            occurrences: vec![occurrence],
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn emit_atom(&mut self) {
        self.flush_elided();
        if self.cursor < self.occurrences.len() {
            self.push_plain_occurrence();
        } else {
            self.error = Some(OutputError::Render(
                "mekso projection consumed too many plain occurrences".to_owned(),
            ));
        }
    }

    #[requires(true)]
    #[ensures(ret || self.cursor >= old(self.cursor))]
    fn try_replace<T>(&mut self, node: &T) -> bool
    where
        T: model::TreeNode + for<'tree> model::TreeWalkable<'tree>,
    {
        if self.error.is_some() || self.cancellation.is_cancelled() {
            return false;
        }
        self.flush_elided();
        let start = self.cursor;
        let Some(expression) =
            ExpressionBuilder::build(node, self.options, self.budget.clone(), &self.cancellation)
        else {
            return false;
        };
        if !expression_literals_supported(&expression) {
            return false;
        }
        // This pass only counts the candidate's occurrences. Charging it would
        // count the same source leaves a second time.
        let original = match crate::brackets::generated_model_plain_occurrences(
            node,
            self.options,
            &crate::budget::OutputBudget::unlimited(),
            &self.cancellation,
        ) {
            Ok(original) => original,
            Err(error) => {
                self.error = Some(error);
                return false;
            }
        };
        let Some(end) = start.checked_add(original.len()) else {
            self.error = Some(OutputError::Render(
                "mekso occurrence count overflowed".to_owned(),
            ));
            return false;
        };
        if end > self.occurrences.len() {
            self.error = Some(OutputError::Render(
                "mekso formula extends beyond the plain projection".to_owned(),
            ));
            return false;
        }
        let original = self.occurrences[start..end].to_vec();
        self.cursor = end;
        self.runs.push(new!(MeksoRun::Formula {
            original,
            expression,
        }));
        true
    }
}

impl<'tree> model::TreeWalker<'tree> for ValidProjection {
    #[requires(true)]
    #[ensures(true)]
    fn walk_atom(&mut self, atom: model::AtomRef<'tree>) {
        let model::AtomRef::Token(_token) = atom;
        self.emit_atom();
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso(&mut self, node: &'tree model::MeksoSyntax) {
        let shape = MeksoShape::of(node);
        if !self.options.show_elided && !shape.free_modifiers && self.try_replace(node) {
            return;
        }
        self.math_depth += 1;
        if shape.retain_operator_words() {
            self.operator_words += 1;
        }
        model::walk::mekso(self, node);
        if shape.retain_operator_words() {
            self.operator_words -= 1;
        }
        self.math_depth -= 1;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_number_words(&mut self, node: &'tree model::NumberWordsSyntax) {
        if !self.try_replace(node) {
            model::walk::number_words(self, node);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_number_or_letter_words(&mut self, node: &'tree model::NumberOrLetterWordsSyntax) {
        if !self.try_replace(node) {
            model::walk::number_or_letter_words(self, node);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_pa_run_quantifier(&mut self, node: &'tree model::PaRunQuantifierSyntax) {
        if self.options.show_elided || node.free_modifiers.is_empty() || !self.try_replace(node) {
            model::walk::pa_run_quantifier(self, node);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso_quantifier(&mut self, node: &'tree model::MeksoQuantifierSyntax) {
        if !self.options.show_elided && self.try_replace(node) {
            return;
        }
        self.math_depth += 1;
        model::walk::mekso_quantifier(self, node);
        self.math_depth -= 1;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_mekso_quantifier(&mut self, node: &'tree model::ExpMeksoQuantifierSyntax) {
        if !self.options.show_elided && self.try_replace(node) {
            return;
        }
        self.math_depth += 1;
        model::walk::exp_mekso_quantifier(self, node);
        self.math_depth -= 1;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_number_mekso(&mut self, node: &'tree model::NumberMeksoSyntax) {
        if !self.options.show_elided && self.try_replace(node) {
            return;
        }
        model::walk::number_mekso(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_lerfu_string_mekso(&mut self, node: &'tree model::LerfuStringMeksoSyntax) {
        if !self.options.show_elided && self.try_replace(node) {
            return;
        }
        self.math_depth += 1;
        model::walk::lerfu_string_mekso(self, node);
        self.math_depth -= 1;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_lerfu_string_sumti(&mut self, node: &'tree model::LerfuStringSumtiSyntax) {
        let has_numeric_continuation = node.words.continuations.iter().any(|continuation| {
            matches!(
                &**continuation,
                model::LetterStringContinuationSyntax::LetterStringPaContinuation(_)
            )
        });
        if (has_numeric_continuation || !node.free_modifiers.is_empty()) && self.try_replace(node) {
            return;
        }
        model::walk::lerfu_string_sumti(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_parenthesized_mekso_operand(
        &mut self,
        node: &'tree model::ParenthesizedMeksoOperandSyntax,
    ) {
        if !self.options.show_elided && self.try_replace(node) {
            return;
        }
        self.math_depth += 1;
        model::walk::parenthesized_mekso_operand(self, node);
        self.math_depth -= 1;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_atomic_mekso_operator(&mut self, node: &'tree model::AtomicMeksoOperatorSyntax) {
        if self.operator_words == 0 && self.try_replace(node) {
            return;
        }
        model::walk::atomic_mekso_operator(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_letter_string(&mut self, node: &'tree model::LetterStringSyntax) {
        if self.math_depth > 0 && self.try_replace(node) {
            return;
        }
        model::walk::letter_string(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_mex2(&mut self, node: &'tree model::ExpMex2Syntax) {
        if !self.options.show_elided && self.try_replace(node) {
            return;
        }
        self.math_depth += 1;
        model::walk::exp_mex2(self, node);
        self.math_depth -= 1;
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub fn project_recovered_mekso(
    recovered: &jbotci_syntax::RecoveredSyntaxParse,
    source: &str,
    options: BracketRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<MeksoDocument, OutputError> {
    let request = RequestOutput::for_text(limit);
    let mut occurrences = crate::recovered::recovered_plain_occurrences(
        recovered.parse_tree.as_ref(),
        &recovered.errors,
        source,
        options,
        &request.projection(),
        cancellation,
    )?;
    discard_supplied_sentence_vau(&mut occurrences);
    let mut projection = RecoveredProjection {
        occurrences,
        cursor: 0,
        runs: Vec::new(),
        options,
        cancellation: cancellation.clone(),
        error: None,
        errors: &recovered.errors,
        source,
        math_depth: 0,
        operator_words: 0,
        budget: request.projection(),
        recovery_projection: jbotci_tree::RecoveryProjection::default(),
    };
    recovered::TreeWalkable::walk_with(recovered.parse_tree.as_ref(), &mut projection);
    if let Some(error) = projection.error {
        return Err(error);
    }
    projection.flush_elided();
    if projection.cursor != projection.occurrences.len() {
        return Err(OutputError::Render(
            "recovered mekso projection did not consume every plain occurrence".to_owned(),
        ));
    }
    Ok(new!(MeksoDocument {
        runs: projection.runs,
    }))
}

use jbotci_syntax::generated_model::recovered;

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

#[invariant(true)]
struct RecoveredProjection<'a> {
    occurrences: Vec<PlainOccurrence>,
    cursor: usize,
    runs: Vec<MeksoRun>,
    options: BracketRenderOptions,
    cancellation: jbotci_interrupt::CancellationToken,
    error: Option<OutputError>,
    errors: &'a [jbotci_syntax::SyntaxError],
    source: &'a str,
    math_depth: usize,
    operator_words: usize,
    budget: crate::budget::OutputBudget,
    recovery_projection: jbotci_tree::RecoveryProjection,
}

impl RecoveredProjection<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn flush_elided(&mut self) {
        while let Some(occurrence) = self.occurrences.get(self.cursor)
            && occurrence
                .leaves
                .iter()
                .all(|leaf| leaf.role == crate::BracketSourceFragmentRole::Elided)
        {
            self.recovery_projection.separate();
            self.push_plain_occurrence();
        }
    }

    #[requires(self.cursor < self.occurrences.len())]
    #[ensures(self.cursor == old(self.cursor) + 1)]
    fn push_plain_occurrence(&mut self) {
        let occurrence = self.occurrences[self.cursor].clone();
        self.cursor += 1;
        self.runs.push(new!(MeksoRun::Plain {
            occurrences: vec![occurrence],
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn emit_atom(&mut self) {
        self.flush_elided();
        if self.cursor < self.occurrences.len() {
            self.push_plain_occurrence();
        } else {
            self.error = Some(OutputError::Render(
                "recovered mekso projection consumed too many plain occurrences".to_owned(),
            ));
        }
    }

    #[requires(true)]
    #[ensures(ret || self.cursor >= old(self.cursor))]
    fn try_replace<T>(&mut self, node: &T) -> bool
    where
        T: recovered::TreeNode + for<'tree> recovered::TreeWalkable<'tree> + RecoveredMeksoNode,
    {
        if self.error.is_some() || self.cancellation.is_cancelled() {
            return false;
        }
        self.flush_elided();
        let start = self.cursor;
        let Ok(valid) = node.clone().into_valid() else {
            return false;
        };
        let Some(expression) = ExpressionBuilder::build(
            &valid,
            self.options,
            self.budget.clone(),
            &self.cancellation,
        ) else {
            return false;
        };
        if !expression_literals_supported(&expression) {
            return false;
        }
        // This pass only counts the candidate's occurrences. Charging it would
        // count the same source leaves a second time.
        let original = match crate::recovered::recovered_plain_occurrences(
            node,
            self.errors,
            self.source,
            self.options,
            &crate::budget::OutputBudget::unlimited(),
            &self.cancellation,
        ) {
            Ok(original) => original,
            Err(error) => {
                self.error = Some(error);
                return false;
            }
        };
        let Some(end) = start.checked_add(original.len()) else {
            self.error = Some(OutputError::Render(
                "recovered mekso occurrence count overflowed".to_owned(),
            ));
            return false;
        };
        if end > self.occurrences.len() {
            self.error = Some(OutputError::Render(
                "recovered mekso formula extends beyond the plain projection".to_owned(),
            ));
            return false;
        }
        let original = self.occurrences[start..end].to_vec();
        self.recovery_projection.separate();
        self.cursor = end;
        self.runs.push(new!(MeksoRun::Formula {
            original,
            expression,
        }));
        true
    }
}

impl<'tree> recovered::TreeWalker<'tree> for RecoveredProjection<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn walk_atom(&mut self, atom: recovered::AtomRef<'tree>) {
        let recovered::AtomRef::Token(_token) = atom;
        self.recovery_projection.separate();
        self.emit_atom();
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_recovered_error(&mut self, item: &'tree jbotci_syntax::SyntaxRecoveryItem) {
        if self.recovery_projection.include(item) {
            self.emit_atom();
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso(&mut self, node: &'tree recovered::MeksoSyntax) {
        let shape = node
            .clone()
            .into_valid()
            .map(|valid| MeksoShape::of(&valid))
            .unwrap_or_default();
        if !self.options.show_elided && !shape.free_modifiers && self.try_replace(node) {
            return;
        }
        self.math_depth += 1;
        if shape.retain_operator_words() {
            self.operator_words += 1;
        }
        recovered::walk::mekso(self, node);
        if shape.retain_operator_words() {
            self.operator_words -= 1;
        }
        self.math_depth -= 1;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_number_words(&mut self, node: &'tree recovered::NumberWordsSyntax) {
        if !self.try_replace(node) {
            recovered::walk::number_words(self, node);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_number_or_letter_words(&mut self, node: &'tree recovered::NumberOrLetterWordsSyntax) {
        if !self.try_replace(node) {
            recovered::walk::number_or_letter_words(self, node);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_pa_run_quantifier(&mut self, node: &'tree recovered::PaRunQuantifierSyntax) {
        if self.options.show_elided
            || node.free_modifiers.payload().is_empty()
            || !self.try_replace(node)
        {
            recovered::walk::pa_run_quantifier(self, node);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso_quantifier(&mut self, node: &'tree recovered::MeksoQuantifierSyntax) {
        if !self.options.show_elided && self.try_replace(node) {
            return;
        }
        self.math_depth += 1;
        recovered::walk::mekso_quantifier(self, node);
        self.math_depth -= 1;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_mekso_quantifier(&mut self, node: &'tree recovered::ExpMeksoQuantifierSyntax) {
        if !self.options.show_elided && self.try_replace(node) {
            return;
        }
        self.math_depth += 1;
        recovered::walk::exp_mekso_quantifier(self, node);
        self.math_depth -= 1;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_number_mekso(&mut self, node: &'tree recovered::NumberMeksoSyntax) {
        if !self.options.show_elided && self.try_replace(node) {
            return;
        }
        recovered::walk::number_mekso(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_lerfu_string_mekso(&mut self, node: &'tree recovered::LerfuStringMeksoSyntax) {
        if !self.options.show_elided && self.try_replace(node) {
            return;
        }
        self.math_depth += 1;
        recovered::walk::lerfu_string_mekso(self, node);
        self.math_depth -= 1;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_lerfu_string_sumti(&mut self, node: &'tree recovered::LerfuStringSumtiSyntax) {
        let has_numeric_continuation = match &**node.words.payload() {
            recovered::Recovered::Valid(words) => words.continuations.payload().iter().any(|continuation| {
                matches!(
                    &**continuation,
                    recovered::Recovered::Valid(continuation)
                        if matches!(
                            &**continuation,
                            recovered::LetterStringContinuationSyntax::LetterStringPaContinuation(_)
                        )
                )
            }),
            recovered::Recovered::Error(_) => false,
        };
        if (has_numeric_continuation || !node.free_modifiers.payload().is_empty())
            && self.try_replace(node)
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
        if !self.options.show_elided && self.try_replace(node) {
            return;
        }
        self.math_depth += 1;
        recovered::walk::parenthesized_mekso_operand(self, node);
        self.math_depth -= 1;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_atomic_mekso_operator(&mut self, node: &'tree recovered::AtomicMeksoOperatorSyntax) {
        if self.operator_words == 0 && self.try_replace(node) {
            return;
        }
        recovered::walk::atomic_mekso_operator(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_letter_string(&mut self, node: &'tree recovered::LetterStringSyntax) {
        if self.math_depth > 0 && self.try_replace(node) {
            return;
        }
        recovered::walk::letter_string(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_mex2(&mut self, node: &'tree recovered::ExpMex2Syntax) {
        if !self.options.show_elided && self.try_replace(node) {
            return;
        }
        self.math_depth += 1;
        recovered::walk::exp_mex2(self, node);
        self.math_depth -= 1;
    }
}

#[invariant(true)]
struct ExpressionBuilder {
    expressions: HashMap<usize, MeksoExpr>,
    options: BracketRenderOptions,
    cancellation: jbotci_interrupt::CancellationToken,
    unsupported: bool,
    budget: crate::budget::OutputBudget,
}

impl ExpressionBuilder {
    #[requires(true)]
    #[ensures(true)]
    fn build<T>(
        node: &T,
        options: BracketRenderOptions,
        budget: crate::budget::OutputBudget,
        cancellation: &jbotci_interrupt::CancellationToken,
    ) -> Option<MeksoExpr>
    where
        T: for<'tree> model::TreeWalkable<'tree>,
    {
        let mut builder = Self {
            expressions: HashMap::new(),
            options,
            cancellation: cancellation.clone(),
            unsupported: false,
            budget,
        };
        node.walk_with(&mut builder);
        if builder.unsupported || builder.cancellation.is_cancelled() {
            return None;
        }
        builder.expressions.remove(&node_key(node))
    }

    #[requires(true)]
    #[ensures(true)]
    fn store<T>(&mut self, node: &T, expression: MeksoExpr) {
        self.expressions.insert(node_key(node), expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn take<T>(&mut self, node: &T) -> MeksoExpr {
        self.expressions.remove(&node_key(node)).unwrap_or_else(|| {
            panic!(
                "generated walker reduces {} children before their parent",
                std::any::type_name::<T>()
            )
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn try_take<T>(&mut self, node: &T) -> Option<MeksoExpr> {
        self.expressions.remove(&node_key(node))
    }
}

#[requires(true)]
#[ensures(true)]
fn node_key<T>(node: &T) -> usize {
    std::ptr::from_ref(node) as usize
}

impl<'tree> model::TreeWalker<'tree> for ExpressionBuilder {
    #[requires(true)]
    #[ensures(true)]
    fn walk_atom(&mut self, atom: model::AtomRef<'tree>) {
        let model::AtomRef::Token(token) = atom;
        if !matches!(
            token.as_indicators().as_data(),
            WithIndicatorsData::Plain(_)
        ) {
            self.unsupported = true;
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_number_words(&mut self, node: &'tree model::NumberWordsSyntax) {
        model::walk::number_words(self, node);
        let expression = match number_tokens(node) {
            Some(tokens) => parse_number_tokens(&tokens, self.options),
            None => literal(node_plain_text(node, self.options)),
        };
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_letter_string(&mut self, node: &'tree model::LetterStringSyntax) {
        model::walk::letter_string(self, node);
        let expression = parse_letter_string(node, self.options);
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_number_or_letter_words(&mut self, node: &'tree model::NumberOrLetterWordsSyntax) {
        model::walk::number_or_letter_words(self, node);
        let expression = match node {
            model::NumberOrLetterWordsSyntax::NumberWords(number) => self.take(&**number),
            model::NumberOrLetterWordsSyntax::LetterString(letters) => self.take(&**letters),
        };
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_pa_run_quantifier(&mut self, node: &'tree model::PaRunQuantifierSyntax) {
        model::walk::pa_run_quantifier(self, node);
        let mut expression = self.take(&*node.number);
        for modifier in &node.free_modifiers {
            let Some(index) = self.try_take(&**modifier) else {
                self.unsupported = true;
                return;
            };
            expression = attach_xi(expression, index);
        }
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_number_mekso(&mut self, node: &'tree model::NumberMeksoSyntax) {
        model::walk::number_mekso(self, node);
        let expression = self.take(&*node.0);
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_lerfu_string_mekso(&mut self, node: &'tree model::LerfuStringMeksoSyntax) {
        model::walk::lerfu_string_mekso(self, node);
        let mut expression = self.take(&*node.letters);
        for modifier in &node.free_modifiers {
            let Some(index) = self.try_take(&**modifier) else {
                self.unsupported = true;
                return;
            };
            expression = attach_xi(expression, index);
        }
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_lerfu_string_sumti(&mut self, node: &'tree model::LerfuStringSumtiSyntax) {
        model::walk::lerfu_string_sumti(self, node);
        let mut expression = self.take(&*node.words);
        for modifier in &node.free_modifiers {
            let Some(index) = self.try_take(&**modifier) else {
                self.unsupported = true;
                return;
            };
            expression = attach_xi(expression, index);
        }
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_xi_number_free_modifier(&mut self, node: &'tree model::XiNumberFreeModifierSyntax) {
        model::walk::xi_number_free_modifier(self, node);
        let expression = self.take(&*node.expression);
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_xi_lerfu_string_free_modifier(
        &mut self,
        node: &'tree model::XiLerfuStringFreeModifierSyntax,
    ) {
        model::walk::xi_lerfu_string_free_modifier(self, node);
        let expression = self.take(&*node.expression);
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_xi_parenthesized_free_modifier(
        &mut self,
        node: &'tree model::XiParenthesizedFreeModifierSyntax,
    ) {
        model::walk::xi_parenthesized_free_modifier(self, node);
        let expression = self.take(&*node.expression);
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_mex2_xi_free_modifier(&mut self, node: &'tree model::ExpMex2XiFreeModifierSyntax) {
        model::walk::exp_mex2_xi_free_modifier(self, node);
        let expression = self.take(&*node.expression);
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_free_modifier(&mut self, node: &'tree model::FreeModifierSyntax) {
        match node {
            model::FreeModifierSyntax::XiFreeModifier(modifier) => {
                model::walk::free_modifier_xi_free_modifier(self, modifier);
                let expression = match &**modifier {
                    model::XiFreeModifierSyntax::XiNumberFreeModifier(number) => {
                        self.take(&**number)
                    }
                    model::XiFreeModifierSyntax::XiLerfuStringFreeModifier(letters) => {
                        self.take(&**letters)
                    }
                    model::XiFreeModifierSyntax::XiParenthesizedFreeModifier(group) => {
                        self.take(&**group)
                    }
                    model::XiFreeModifierSyntax::ExpMex2XiFreeModifier(expression) => {
                        self.take(&**expression)
                    }
                };
                self.store(node, expression);
            }
            _ => self.unsupported = true,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso(&mut self, node: &'tree model::MeksoSyntax) {
        model::walk::mekso(self, node);
        let expression = match node {
            model::MeksoSyntax::InfixMekso(infix) => self.take(&**infix),
            model::MeksoSyntax::ReversePolishMekso(postfix) => self.take(&**postfix),
        };
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_infix_mekso(&mut self, node: &'tree model::InfixMeksoSyntax) {
        model::walk::infix_mekso(self, node);
        let mut expression = self.take(&*node.first_expression);
        for continuation in &node.continuations {
            let operator = self.take(&*continuation.operator);
            let right = self.take(&*continuation.right_expression);
            expression = make_infix(expression, operator, right);
        }
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso_precedence(&mut self, node: &'tree model::MeksoPrecedenceSyntax) {
        model::walk::mekso_precedence(self, node);
        let mut expression = self.take(&*node.left_expression);
        if let Some(tail) = &node.tail {
            let operator = self.take(&*tail.operator);
            let right = self.take(&*tail.right_expression);
            expression = make_infix(expression, operator, right);
        }
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso_base(&mut self, node: &'tree model::MeksoBaseSyntax) {
        model::walk::mekso_base(self, node);
        let expression = match node {
            model::MeksoBaseSyntax::MeksoOperand(operand) => self.take(&**operand),
            model::MeksoBaseSyntax::ForethoughtCallMekso(call) => self.take(&**call),
        };
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso_quantifier(&mut self, node: &'tree model::MeksoQuantifierSyntax) {
        model::walk::mekso_quantifier(self, node);
        let body = self.take(&*node.mekso);
        self.store(node, parenthesized(body));
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_mekso_quantifier(&mut self, node: &'tree model::ExpMeksoQuantifierSyntax) {
        model::walk::exp_mekso_quantifier(self, node);
        let expression = self.take(&*node.0);
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_parenthesized_mekso_operand(
        &mut self,
        node: &'tree model::ParenthesizedMeksoOperandSyntax,
    ) {
        model::walk::parenthesized_mekso_operand(self, node);
        let body = self.take(&*node.inner_expression);
        self.store(node, parenthesized(body));
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_forethought_call_mekso(&mut self, node: &'tree model::ForethoughtCallMeksoSyntax) {
        model::walk::forethought_call_mekso(self, node);
        let function = self.take(&*node.operator);
        let arguments = node
            .operands
            .iter()
            .map(|operand| self.take(&**operand))
            .collect::<Vec<_>>();
        self.store(node, make_call(function, arguments));
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso_operand(&mut self, node: &'tree model::MeksoOperandSyntax) {
        model::walk::mekso_operand(self, node);
        let expression = if node.grouped_continuation.is_some() {
            self.unsupported = true;
            return;
        } else {
            self.take(&*node.connected_expression)
        };
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_afterthought_mekso_operand(
        &mut self,
        node: &'tree model::AfterthoughtMeksoOperandSyntax,
    ) {
        model::walk::afterthought_mekso_operand(self, node);
        let first = self.take(&*node.0.first);
        if node.0.links.is_empty() {
            self.store(node, first);
            return;
        }
        let mut items = vec![first];
        for link in &node.0.links {
            items.push(new!(MeksoExpr::Space));
            items.push(literal(node_plain_text(
                &link.operand_connective,
                self.options,
            )));
            items.push(new!(MeksoExpr::Space));
            items.push(self.take(&*link.trailing_expression));
        }
        self.store(node, parenthesized(row(items)));
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bound_or_simple_mekso_operand(
        &mut self,
        node: &'tree model::BoundOrSimpleMeksoOperandSyntax,
    ) {
        model::walk::bound_or_simple_mekso_operand(self, node);
        let expression = match node {
            model::BoundOrSimpleMeksoOperandSyntax::BoundMeksoOperand(operator) => {
                let left = self.take(&*operator.left_expression);
                let right = self.take(&*operator.right_expression);
                parenthesized(row(vec![
                    left,
                    new!(MeksoExpr::Space),
                    literal(node_plain_text(&operator.operand_connective, self.options)),
                    new!(MeksoExpr::Space),
                    token_literal(&operator.bo.value, self.options),
                    new!(MeksoExpr::Space),
                    right,
                ]))
            }
            model::BoundOrSimpleMeksoOperandSyntax::SimpleMeksoOperand(operand) => {
                self.take(&**operand)
            }
        };
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_simple_mekso_operand(&mut self, node: &'tree model::SimpleMeksoOperandSyntax) {
        model::walk::simple_mekso_operand(self, node);
        let expression = match node {
            model::SimpleMeksoOperandSyntax::ParenthesizedMeksoOperand(group) => {
                self.take(&**group)
            }
            model::SimpleMeksoOperandSyntax::NumberMekso(number) => self.take(&**number),
            model::SimpleMeksoOperandSyntax::LerfuStringMekso(letters) => self.take(&**letters),
            model::SimpleMeksoOperandSyntax::LaheQualifiedMeksoOperand(group) => {
                self.take(&**group)
            }
            model::SimpleMeksoOperandSyntax::QualifiedMeksoOperand(group) => self.take(&**group),
            model::SimpleMeksoOperandSyntax::ScalarNegatedMeksoOperand(group) => {
                self.take(&**group)
            }
            model::SimpleMeksoOperandSyntax::SumtiMeksoOperand(group) => self.take(&**group),
            model::SimpleMeksoOperandSyntax::SelbriMeksoOperand(group) => self.take(&**group),
            model::SimpleMeksoOperandSyntax::ArrayMeksoOperand(array) => self.take(&**array),
            _ => {
                self.unsupported = true;
                return;
            }
        };
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_lahe_qualified_mekso_operand(
        &mut self,
        node: &'tree model::LaheQualifiedMeksoOperandSyntax,
    ) {
        model::walk::lahe_qualified_mekso_operand(self, node);
        let introducer = token_literal(&node.lahe.value, self.options);
        let body = self.take(&*node.inner_expression);
        self.store(
            node,
            new!(MeksoExpr::NamedGroup {
                introducer: Box::new(introducer),
                body: Box::new(body),
            }),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_qualified_mekso_operand(&mut self, node: &'tree model::QualifiedMeksoOperandSyntax) {
        model::walk::qualified_mekso_operand(self, node);
        let introducer = row(vec![
            token_literal(&node.nahe, self.options),
            new!(MeksoExpr::Space),
            token_literal(&node.bo, self.options),
        ]);
        let body = self.take(&*node.inner_expression);
        self.store(
            node,
            new!(MeksoExpr::NamedGroup {
                introducer: Box::new(introducer),
                body: Box::new(body),
            }),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_scalar_negated_mekso_operand(
        &mut self,
        node: &'tree model::ScalarNegatedMeksoOperandSyntax,
    ) {
        model::walk::scalar_negated_mekso_operand(self, node);
        let introducer = token_literal(&node.nahe.value, self.options);
        let body = self.take(&*node.inner_expression);
        self.store(
            node,
            new!(MeksoExpr::NamedGroup {
                introducer: Box::new(introducer),
                body: Box::new(body),
            }),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_sumti_mekso_operand(&mut self, node: &'tree model::SumtiMeksoOperandSyntax) {
        model::walk::sumti_mekso_operand(self, node);
        let introducer = token_literal(&node.mohe.value, self.options);
        let body = match project_valid_node(
            &*node.sumti,
            self.options,
            self.budget.clone(),
            &self.cancellation,
        )
        .ok()
        .and_then(words_expression)
        {
            Some(body) => body,
            None => {
                self.unsupported = true;
                return;
            }
        };
        self.store(
            node,
            new!(MeksoExpr::NamedGroup {
                introducer: Box::new(introducer),
                body: Box::new(body),
            }),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_selbri_mekso_operand(&mut self, node: &'tree model::SelbriMeksoOperandSyntax) {
        model::walk::selbri_mekso_operand(self, node);
        let introducer = token_literal(&node.nihe.value, self.options);
        let body = match project_valid_node(
            &*node.selbri,
            self.options,
            self.budget.clone(),
            &self.cancellation,
        )
        .ok()
        .and_then(words_expression)
        {
            Some(body) => body,
            None => {
                self.unsupported = true;
                return;
            }
        };
        self.store(
            node,
            new!(MeksoExpr::NamedGroup {
                introducer: Box::new(introducer),
                body: Box::new(body),
            }),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_array_mekso_operand(&mut self, node: &'tree model::ArrayMeksoOperandSyntax) {
        model::walk::array_mekso_operand(self, node);
        let elements = node
            .expressions
            .iter()
            .map(|expression| self.take(&**expression))
            .collect();
        self.store(node, new!(MeksoExpr::Vector { elements }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_standard_mekso_array_element(
        &mut self,
        node: &'tree model::StandardMeksoArrayElementSyntax,
    ) {
        model::walk::standard_mekso_array_element(self, node);
        let expression = match node {
            model::StandardMeksoArrayElementSyntax::MeksoOperand(operand) => self.take(&**operand),
            model::StandardMeksoArrayElementSyntax::ForethoughtCallMekso(call) => {
                self.take(&**call)
            }
        };
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_primitive_mekso_operator(&mut self, node: &'tree model::PrimitiveMeksoOperatorSyntax) {
        model::walk::primitive_mekso_operator(self, node);
        let expression = operator_for_token(&node.0.value, self.options);
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_atomic_mekso_operator(&mut self, node: &'tree model::AtomicMeksoOperatorSyntax) {
        model::walk::atomic_mekso_operator(self, node);
        let expression = match node {
            model::AtomicMeksoOperatorSyntax::PrimitiveMeksoOperator(operator) => {
                self.take(&**operator)
            }
            model::AtomicMeksoOperatorSyntax::ConvertedMeksoOperator(operator) => {
                self.take(&**operator)
            }
            model::AtomicMeksoOperatorSyntax::ScalarNegatedMeksoOperator(operator) => {
                self.take(&**operator)
            }
            model::AtomicMeksoOperatorSyntax::SelbriMeksoOperator(operator) => {
                self.take(&**operator)
            }
            model::AtomicMeksoOperatorSyntax::OperandMeksoOperator(operator) => {
                self.take(&**operator)
            }
            model::AtomicMeksoOperatorSyntax::ExperimentalConnectiveMeksoOperator(_) => {
                self.unsupported = true;
                return;
            }
        };
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_converted_mekso_operator(&mut self, node: &'tree model::ConvertedMeksoOperatorSyntax) {
        model::walk::converted_mekso_operator(self, node);
        let inner = self.take(&*node.inner_operator);
        self.store(
            node,
            parenthesized(row(vec![
                token_literal(&node.se.value, self.options),
                new!(MeksoExpr::Space),
                inner,
            ])),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_scalar_negated_mekso_operator(
        &mut self,
        node: &'tree model::ScalarNegatedMeksoOperatorSyntax,
    ) {
        model::walk::scalar_negated_mekso_operator(self, node);
        let inner = self.take(&*node.inner_operator);
        self.store(
            node,
            parenthesized(row(vec![
                token_literal(&node.nahe.value, self.options),
                new!(MeksoExpr::Space),
                inner,
            ])),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_selbri_mekso_operator(&mut self, node: &'tree model::SelbriMeksoOperatorSyntax) {
        model::walk::selbri_mekso_operator(self, node);
        let introducer = token_literal(&node.nahu.value, self.options);
        let body = match project_valid_node(
            &*node.selbri,
            self.options,
            self.budget.clone(),
            &self.cancellation,
        )
        .ok()
        .and_then(words_expression)
        {
            Some(body) => body,
            None => {
                self.unsupported = true;
                return;
            }
        };
        self.store(
            node,
            new!(MeksoExpr::NamedGroup {
                introducer: Box::new(introducer),
                body: Box::new(body),
            }),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_operand_mekso_operator(&mut self, node: &'tree model::OperandMeksoOperatorSyntax) {
        model::walk::operand_mekso_operator(self, node);
        let body = self.take(&*node.mekso);
        let function = match body.as_data() {
            data!(MeksoExpr::Identifier { .. }) => body,
            _ => {
                let introducer = token_literal(&node.maho.value, self.options);
                new!(MeksoExpr::NamedGroup {
                    introducer: Box::new(introducer),
                    body: Box::new(body),
                })
            }
        };
        self.store(node, function);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_simple_mekso_operator(&mut self, node: &'tree model::SimpleMeksoOperatorSyntax) {
        model::walk::simple_mekso_operator(self, node);
        let expression = match node {
            model::SimpleMeksoOperatorSyntax::AtomicMeksoOperator(operator) => {
                self.take(&**operator)
            }
            model::SimpleMeksoOperatorSyntax::GroupedMeksoOperator(operator) => {
                self.take(&**operator)
            }
        };
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_grouped_mekso_operator(&mut self, node: &'tree model::GroupedMeksoOperatorSyntax) {
        model::walk::grouped_mekso_operator(self, node);
        let inner = self.take(&*node.inner_operator);
        self.store(
            node,
            parenthesized(row(vec![
                token_literal(&node.ke.value, self.options),
                new!(MeksoExpr::Space),
                inner,
            ])),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_inner_mekso_operator(&mut self, node: &'tree model::InnerMeksoOperatorSyntax) {
        model::walk::inner_mekso_operator(self, node);
        let expression = match node {
            model::InnerMeksoOperatorSyntax::SimpleMeksoOperator(operator) => {
                self.take(&**operator)
            }
            model::InnerMeksoOperatorSyntax::BoundMeksoOperator(operator) => {
                let left = self.take(&*operator.left_operator);
                let right = self.take(&*operator.right_operator);
                parenthesized(row(vec![
                    left,
                    new!(MeksoExpr::Space),
                    literal(node_plain_text(&operator.connective, self.options)),
                    new!(MeksoExpr::Space),
                    token_literal(&operator.bo.value, self.options),
                    new!(MeksoExpr::Space),
                    right,
                ]))
            }
            model::InnerMeksoOperatorSyntax::ForethoughtMeksoOperator(_) => {
                self.unsupported = true;
                return;
            }
        };
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso_operator(&mut self, node: &'tree model::MeksoOperatorSyntax) {
        model::walk::mekso_operator(self, node);
        let leading = self.take(&*node.leading_operator);
        if node.continuations.is_empty() {
            self.store(node, leading);
            return;
        }
        let mut items = vec![leading];
        for continuation in &node.continuations {
            match &**continuation {
                model::MeksoOperatorContinuationSyntax::AfterthoughtMeksoOperatorContinuation(
                    part,
                ) => {
                    items.push(new!(MeksoExpr::Space));
                    items.push(literal(node_plain_text(&part.connective, self.options)));
                    items.push(new!(MeksoExpr::Space));
                    items.push(self.take(&*part.trailing_operator));
                }
                model::MeksoOperatorContinuationSyntax::GroupedMeksoOperatorContinuation(_) => {
                    self.unsupported = true;
                    return;
                }
            }
        }
        self.store(node, parenthesized(row(items)));
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_mex2(&mut self, node: &'tree model::ExpMex2Syntax) {
        model::walk::exp_mex2(self, node);
        let expression = match node {
            model::ExpMex2Syntax::QualifiedMeksoOperand(group) => self.take(&**group),
            model::ExpMex2Syntax::ScalarNegatedMeksoOperand(group) => self.take(&**group),
            model::ExpMex2Syntax::LaheQualifiedMeksoOperand(group) => self.take(&**group),
            model::ExpMex2Syntax::SumtiMeksoOperand(group) => self.take(&**group),
            model::ExpMex2Syntax::SelbriMeksoOperand(group) => self.take(&**group),
            model::ExpMex2Syntax::ExpPehoForethoughtCallMekso(call) => self.take(&**call),
            model::ExpMex2Syntax::ExpReversePolishMex(postfix) => self.take(&**postfix),
            _ => {
                self.unsupported = true;
                return;
            }
        };
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_complete_mex2(&mut self, node: &'tree model::ExpCompleteMex2Syntax) {
        model::walk::exp_complete_mex2(self, node);
        let expression = match node {
            model::ExpCompleteMex2Syntax::ExpNumberMex(number) => self.take(&**number),
            model::ExpCompleteMex2Syntax::LerfuStringMekso(letters) => self.take(&**letters),
            model::ExpCompleteMex2Syntax::ExpParenthesizedMex(group) => self.take(&**group),
            model::ExpCompleteMex2Syntax::ExpMex2(expression) => self.take(&**expression),
        };
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_number_mex(&mut self, node: &'tree model::ExpNumberMexSyntax) {
        model::walk::exp_number_mex(self, node);
        let expression = self.take(&*node.0);
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_parenthesized_mex(&mut self, node: &'tree model::ExpParenthesizedMexSyntax) {
        model::walk::exp_parenthesized_mex(self, node);
        let body = self.take(&*node.inner_expression);
        self.store(node, parenthesized(body));
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_mex(&mut self, node: &'tree model::ExpMexSyntax) {
        model::walk::exp_mex(self, node);
        let mut expression = self.take(&*node.first_expression);
        for continuation in &node.continuations {
            let operator = self.take(&*continuation.operator);
            let right = self.take(&*continuation.right_expression);
            expression = make_infix(expression, operator, right);
        }
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_mex1(&mut self, node: &'tree model::ExpMex1Syntax) {
        model::walk::exp_mex1(self, node);
        let mut expression = self.take(&*node.left_expression);
        if let Some(tail) = &node.tail {
            let operator = self.take(&*tail.operator);
            let right = self.take(&*tail.right_expression);
            expression = make_infix(expression, operator, right);
        }
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_peho_forethought_call_mekso(
        &mut self,
        node: &'tree model::ExpPehoForethoughtCallMeksoSyntax,
    ) {
        model::walk::exp_peho_forethought_call_mekso(self, node);
        let function = self.take(&*node.operator);
        let arguments = node
            .operands
            .iter()
            .map(|operand| self.take(&**operand))
            .collect::<Vec<_>>();
        self.store(node, make_call(function, arguments));
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_rp_parts(&mut self, node: &'tree model::ExpRpPartsSyntax) {
        model::walk::exp_rp_parts(self, node);
        let mut expression = self.take(&*node.first_operand);
        for tail in &node.tails {
            let right = self.take(&*tail.right_parts);
            let operator = self.take(&*tail.operator);
            expression = new!(MeksoExpr::Postfix {
                left: Box::new(expression),
                right: Box::new(right),
                operator: Box::new(operator),
            });
        }
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_reverse_polish_mex(&mut self, node: &'tree model::ExpReversePolishMexSyntax) {
        model::walk::exp_reverse_polish_mex(self, node);
        let body = self.take(&*node.parts);
        self.store(
            node,
            row(vec![
                token_literal(&node.fuha, self.options),
                new!(MeksoExpr::Space),
                body,
            ]),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_reverse_polish_parts(&mut self, node: &'tree model::ReversePolishPartsSyntax) {
        model::walk::reverse_polish_parts(self, node);
        let mut expression = self.take(&*node.first_operand);
        for tail in &node.tails {
            let right = self.take(&*tail.right_parts);
            let operator = self.take(&*tail.operator);
            expression = new!(MeksoExpr::Postfix {
                left: Box::new(expression),
                right: Box::new(right),
                operator: Box::new(operator),
            });
        }
        self.store(node, expression);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_reverse_polish_mekso(&mut self, node: &'tree model::ReversePolishMeksoSyntax) {
        model::walk::reverse_polish_mekso(self, node);
        let body = self.take(&*node.parts);
        self.store(
            node,
            row(vec![
                token_literal(&node.fuha.value, self.options),
                new!(MeksoExpr::Space),
                body,
            ]),
        );
    }
}

#[requires(true)]
#[ensures(true)]
fn words_expression(document: MeksoDocument) -> Option<MeksoExpr> {
    let mut items = Vec::new();
    let mut plain = String::new();
    for run in document.into_data().runs {
        match run.into_data() {
            data!(MeksoRun::Plain { occurrences }) => {
                for occurrence in occurrences {
                    for leaf in occurrence.into_data().leaves {
                        if !plain.is_empty() {
                            plain.push(' ');
                        }
                        plain.push_str(&leaf.text);
                    }
                }
            }
            data!(MeksoRun::Formula { expression, .. }) => {
                if !plain.is_empty() {
                    items.push(try_new!(MeksoExpr::Literal { text: plain }).ok()?);
                    items.push(new!(MeksoExpr::Space));
                    plain = String::new();
                }
                items.push(expression);
                items.push(new!(MeksoExpr::Space));
            }
        }
    }
    if !plain.is_empty() {
        items.push(try_new!(MeksoExpr::Literal { text: plain }).ok()?);
    } else if matches!(
        items.last().map(MeksoExpr::as_data),
        Some(data!(MeksoExpr::Space))
    ) {
        items.pop();
    }
    if items.is_empty() {
        None
    } else {
        Some(row(items))
    }
}

#[requires(!items.is_empty())]
#[ensures(true)]
fn row(items: Vec<MeksoExpr>) -> MeksoExpr {
    if items.len() == 1 {
        items.into_iter().next().expect("one row item")
    } else {
        new!(MeksoExpr::Row { items })
    }
}

#[requires(true)]
#[ensures(true)]
fn parenthesized(body: MeksoExpr) -> MeksoExpr {
    new!(MeksoExpr::Group {
        kind: GroupKind::Parentheses,
        body: Box::new(body),
    })
}

#[requires(!text.is_empty())]
#[ensures(true)]
fn literal(text: String) -> MeksoExpr {
    new!(MeksoExpr::Literal { text })
}

#[requires(true)]
#[ensures(true)]
fn numeral(text: String) -> MeksoExpr {
    new!(MeksoExpr::Numeral { text })
}

#[requires(true)]
#[ensures(true)]
fn identifier(text: String, upright: bool) -> MeksoExpr {
    new!(MeksoExpr::Identifier { text, upright })
}

#[requires(true)]
#[ensures(true)]
fn operator(text: &str) -> MeksoExpr {
    new!(MeksoExpr::Operator {
        text: text.to_owned()
    })
}

#[requires(true)]
#[ensures(true)]
fn token_literal(token: &Token, options: BracketRenderOptions) -> MeksoExpr {
    literal(token_plain_text(token, options))
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn token_plain_text(token: &Token, options: BracketRenderOptions) -> String {
    if let Some(cmavo) = token.cmavo()
        && matches!(
            token.as_indicators().as_data(),
            WithIndicatorsData::Plain(_)
        )
    {
        return cmavo.canonical_text().to_owned();
    }
    let context =
        crate::brackets::BracketContext::new(options, crate::budget::OutputBudget::unlimited());
    let expr = crate::brackets::word(token, &context).expect("unbounded token rendering");
    let occurrence = crate::sexpr::plain_occurrence(0, &expr);
    occurrence
        .leaves
        .iter()
        .map(|leaf| leaf.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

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
    occurrences
        .iter()
        .flat_map(|occurrence| &occurrence.leaves)
        .map(|leaf| leaf.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

#[requires(true)]
#[ensures(true)]
fn operator_for_token(token: &Token, options: BracketRenderOptions) -> MeksoExpr {
    match token.cmavo() {
        Some(Cmavo::Suhi) => operator("+"),
        Some(Cmavo::Vuhu) => operator("−"),
        Some(Cmavo::Pihi) => operator("×"),
        Some(Cmavo::Fehi) => operator("÷"),
        Some(Cmavo::Teha) => operator("^"),
        Some(Cmavo::Pahi) => operator("∶"),
        _ => token_literal(token, options),
    }
}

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
            data!(MeksoExpr::Horizontal { left, right, .. }) => {
                pending.push(left);
                pending.push(right);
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

#[requires(true)]
#[ensures(true)]
fn make_infix(left: MeksoExpr, operator: MeksoExpr, right: MeksoExpr) -> MeksoExpr {
    if matches!(operator.as_data(), data!(MeksoExpr::Literal { text }) if text == "fe'a") {
        return new!(MeksoExpr::Root {
            radicand: Box::new(left),
            index: Some(Box::new(right)),
        });
    }
    let operator_text = match operator.as_data() {
        data!(MeksoExpr::Operator { text }) => Some(text.as_str()),
        _ => None,
    };
    match operator_text {
        Some("+") => horizontal(left, HorizontalOperator::Add, right),
        Some("−") => horizontal(left, HorizontalOperator::Subtract, right),
        Some("×") => horizontal(left, HorizontalOperator::Multiply, right),
        Some("∶") => horizontal(left, HorizontalOperator::Ratio, right),
        Some("÷") => new!(MeksoExpr::Fraction {
            kind: FractionKind::Division,
            numerator: Box::new(left),
            denominator: Box::new(right),
        }),
        Some("^") => new!(MeksoExpr::Power {
            base: Box::new(script_base(left)),
            exponent: Box::new(right),
        }),
        Some("√") => new!(MeksoExpr::Root {
            radicand: Box::new(left),
            index: Some(Box::new(right)),
        }),
        _ if matches!(operator.as_data(), data!(MeksoExpr::Literal { text }) if text == "ju'u") => {
            if is_decimal_numeral(&left) && is_unsigned_decimal(&right) {
                new!(MeksoExpr::Index {
                    kind: IndexKind::Base,
                    base: Box::new(script_base(left)),
                    index: Box::new(right),
                })
            } else {
                named_infix(left, operator, right)
            }
        }
        _ => named_infix(left, operator, right),
    }
}

#[requires(true)]
#[ensures(true)]
fn make_call(function: MeksoExpr, arguments: Vec<MeksoExpr>) -> MeksoExpr {
    if arguments.len() == 1 {
        let argument = arguments.into_iter().next().expect("one argument");
        match function.as_data() {
            data!(MeksoExpr::Literal { text }) if text == "fe'a" => {
                return new!(MeksoExpr::Root {
                    radicand: Box::new(argument),
                    index: None,
                });
            }
            data!(MeksoExpr::Literal { text }) if text == "va'a" => {
                return new!(MeksoExpr::Signed {
                    sign: MeksoNumberSign::Negative,
                    body: Box::new(script_base(argument)),
                });
            }
            _ => {}
        }
        return new!(MeksoExpr::Call {
            function: Box::new(function),
            arguments: vec![argument],
        });
    }
    new!(MeksoExpr::Call {
        function: Box::new(function),
        arguments,
    })
}

#[requires(true)]
#[ensures(true)]
fn named_infix(left: MeksoExpr, operator: MeksoExpr, right: MeksoExpr) -> MeksoExpr {
    row(vec![
        fence_compound(left),
        new!(MeksoExpr::Space),
        operator,
        new!(MeksoExpr::Space),
        fence_compound(right),
    ])
}

#[requires(true)]
#[ensures(true)]
fn horizontal(left: MeksoExpr, operator: HorizontalOperator, right: MeksoExpr) -> MeksoExpr {
    let level = match operator {
        HorizontalOperator::Add | HorizontalOperator::Subtract => 1,
        HorizontalOperator::Multiply => 2,
        HorizontalOperator::Ratio => 0,
    };
    new!(MeksoExpr::Horizontal {
        left: Box::new(fence_horizontal_child(left, level, false)),
        operator,
        right: Box::new(fence_horizontal_child(right, level, true)),
    })
}

#[requires(true)]
#[ensures(true)]
fn fence_horizontal_child(expression: MeksoExpr, parent_level: u8, right: bool) -> MeksoExpr {
    match expression.as_data() {
        data!(MeksoExpr::Horizontal { operator, .. }) => {
            let child_level = match operator {
                HorizontalOperator::Add | HorizontalOperator::Subtract => 1,
                HorizontalOperator::Multiply => 2,
                HorizontalOperator::Ratio => 0,
            };
            if child_level < parent_level || (right && child_level == parent_level) {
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
fn fence_compound(expression: MeksoExpr) -> MeksoExpr {
    match expression.as_data() {
        data!(MeksoExpr::Horizontal { .. })
        | data!(MeksoExpr::Row { .. })
        | data!(MeksoExpr::Postfix { .. }) => parenthesized(expression),
        _ => expression,
    }
}

#[requires(true)]
#[ensures(true)]
fn attach_xi(expression: MeksoExpr, index: MeksoExpr) -> MeksoExpr {
    let mut bases = Vec::new();
    let mut current = expression;
    loop {
        let data = current.into_data();
        match data {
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

#[requires(true)]
#[ensures(true)]
fn script_base(expression: MeksoExpr) -> MeksoExpr {
    match expression.as_data() {
        data!(MeksoExpr::Horizontal { .. })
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
#[ensures(true)]
fn is_decimal_numeral(expression: &MeksoExpr) -> bool {
    matches!(expression.as_data(), data!(MeksoExpr::Numeral { text }) if text.chars().all(|character| character.is_ascii_digit() || character == '.'))
}

#[requires(true)]
#[ensures(true)]
fn is_unsigned_decimal(expression: &MeksoExpr) -> bool {
    matches!(expression.as_data(), data!(MeksoExpr::Numeral { text }) if !text.is_empty() && text.chars().all(|character| character.is_ascii_digit()))
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|tokens| !tokens.is_empty()))]
fn number_tokens(node: &model::NumberWordsSyntax) -> Option<Vec<Token>> {
    let mut tokens = vec![node.first_number.clone()];
    for continuation in &node.continuations {
        match &**continuation {
            model::NumberWordContinuationSyntax::NumberWordPaContinuation(part) => {
                tokens.push(part.0.clone());
            }
            model::NumberWordContinuationSyntax::NumberWordLerfuContinuation(part) => {
                let model::LetterTokensSyntax::SimpleLerfuWord(simple) = &*part.0 else {
                    return None;
                };
                tokens.push(simple.0.clone());
            }
        }
    }
    Some(tokens)
}

#[requires(true)]
#[ensures(true)]
fn parse_number_tokens(tokens: &[Token], options: BracketRenderOptions) -> MeksoExpr {
    let literal_text = tokens
        .iter()
        .map(|token| token_plain_text(token, options))
        .collect::<Vec<_>>()
        .join(" ");
    let Some(items) = tokens.iter().map(Token::cmavo).collect::<Option<Vec<_>>>() else {
        return literal(literal_text);
    };
    parse_pa_items(&items).unwrap_or_else(|| literal(literal_text))
}

#[requires(!items.is_empty())]
#[ensures(true)]
fn parse_pa_items(items: &[Cmavo]) -> Option<MeksoExpr> {
    let (sign, body) = match items {
        [Cmavo::Mahu, rest @ ..] if !rest.is_empty() => (Some(MeksoNumberSign::Positive), rest),
        [Cmavo::Nihu, rest @ ..] if !rest.is_empty() => (Some(MeksoNumberSign::Negative), rest),
        _ => (None, items),
    };
    let (percent, body) = match body {
        [rest @ .., Cmavo::Cehi] if !rest.is_empty() => (true, rest),
        _ => (false, body),
    };
    let mut expression = parse_unsigned_pa(body)?;
    if percent {
        expression = row(vec![expression, operator("%")]);
    }
    if let Some(sign) = sign {
        expression = new!(MeksoExpr::Signed {
            sign,
            body: Box::new(expression),
        });
    }
    Some(expression)
}

#[requires(!items.is_empty())]
#[ensures(true)]
fn parse_unsigned_pa(items: &[Cmavo]) -> Option<MeksoExpr> {
    match items {
        [Cmavo::Pai] => return Some(identifier("π".to_owned(), false)),
        [Cmavo::Teho] => return Some(identifier("e".to_owned(), true)),
        [Cmavo::Kaho] => return Some(identifier("i".to_owned(), true)),
        [Cmavo::Cihi] => return Some(operator("∞")),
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
    if items.iter().any(|item| *item == Cmavo::Xo)
        && items
            .iter()
            .all(|item| decimal_digit(item).is_some() || *item == Cmavo::Xo)
    {
        return Some(numeral(
            items
                .iter()
                .map(|item| {
                    if *item == Cmavo::Xo {
                        '?'.to_string()
                    } else {
                        decimal_digit(item).unwrap().to_string()
                    }
                })
                .collect(),
        ));
    }
    if items.len() == 3
        && decimal_digits(&items[..1])
        && items[1] == Cmavo::Kaho
        && decimal_digits(&items[2..])
    {
        return Some(row(vec![
            numeral(decimal_text(&items[..1], false)?),
            new!(MeksoExpr::Space),
            literal("ka'o".to_owned()),
            new!(MeksoExpr::Space),
            numeral(decimal_text(&items[2..], false)?),
        ]));
    }
    decimal_text(items, true).map(numeral)
}

#[requires(true)]
#[ensures(true)]
fn simple_decimal_items(items: &[Cmavo]) -> bool {
    !items.is_empty()
        && items
            .iter()
            .all(|item| decimal_digit(item).is_some() || *item == Cmavo::Pi)
        && items.iter().filter(|item| **item == Cmavo::Pi).count() <= 1
        && !items.ends_with(&[Cmavo::Pi])
}

#[requires(true)]
#[ensures(true)]
fn decimal_digits(items: &[Cmavo]) -> bool {
    items.iter().all(|item| decimal_digit(item).is_some())
}

#[requires(true)]
#[ensures(true)]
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
                    ".".to_owned()
                } else {
                    decimal_digit(item).unwrap().to_string()
                }
            })
            .collect::<String>()
            .into();
    }
    let point = items.iter().position(|item| *item == Cmavo::Pi);
    let integer = &items[..point.unwrap_or(items.len())];
    let fraction = point.map(|position| &items[position + 1..]);
    let integer = grouped_digits(integer, false)?;
    let fraction = match fraction {
        Some(fraction) => Some(grouped_digits(fraction, true)?),
        None => None,
    };
    let mut output = integer;
    if let Some(fraction) = fraction {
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
    let mut groups = Vec::<Vec<Cmavo>>::new();
    let mut current = Vec::new();
    for item in items {
        if *item == Cmavo::Kiho {
            groups.push(std::mem::take(&mut current));
        } else {
            current.push(*item);
        }
    }
    groups.push(current);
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
        let zeros = width.saturating_sub(group.len());
        output.extend(std::iter::repeat_n('0', zeros));
        for item in group {
            output.push(decimal_digit(item)?);
        }
    }
    Some(output)
}

#[requires(true)]
#[ensures(true)]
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

#[requires(true)]
#[ensures(true)]
fn parse_letter_string(
    node: &model::LetterStringSyntax,
    options: BracketRenderOptions,
) -> MeksoExpr {
    let mut tokens = vec![(*node.first_letter).clone()];
    let mut digits = Vec::new();
    for continuation in &node.continuations {
        match &**continuation {
            model::LetterStringContinuationSyntax::LetterStringLerfuContinuation(part) => {
                tokens.push((*part.0).clone());
            }
            model::LetterStringContinuationSyntax::LetterStringPaContinuation(part) => {
                digits.push(part.0.clone());
            }
        }
    }
    let literal_text = node_plain_text(node, options);
    let mut output = String::new();
    let mut uppercase = None;
    for token in tokens {
        let model::LetterTokensSyntax::SimpleLerfuWord(simple) = token else {
            return literal(literal_text);
        };
        match simple.0.cmavo() {
            Some(Cmavo::Gahe) => {
                if uppercase.is_some() {
                    return literal(literal_text);
                }
                uppercase = Some(true);
                continue;
            }
            Some(Cmavo::Toha) => {
                if uppercase.is_some() {
                    return literal(literal_text);
                }
                uppercase = Some(false);
                continue;
            }
            Some(Cmavo::Tau) => {
                if uppercase.is_some() {
                    return literal(literal_text);
                }
                uppercase = Some(true);
                continue;
            }
            _ => {}
        }
        let Some(letter) = basic_letter_token(&simple.0) else {
            return literal(literal_text);
        };
        let letter = match uppercase.take() {
            Some(true) => letter.to_ascii_uppercase(),
            Some(false) => letter.to_ascii_lowercase(),
            None => letter,
        };
        output.push(letter);
    }
    if output.is_empty() || uppercase.is_some() {
        return literal(literal_text);
    }
    for digit in digits {
        let Some(cmavo) = digit.cmavo().and_then(|item| decimal_digit(&item)) else {
            return literal(literal_text);
        };
        output.push(cmavo);
    }
    identifier(output, false)
}

#[requires(true)]
#[ensures(true)]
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
#[ensures(true)]
fn basic_letter(word: Cmavo) -> Option<char> {
    Some(match word.canonical_text() {
        "abu" => 'a',
        "by" => 'b',
        "cy" => 'c',
        "dy" => 'd',
        "ebu" => 'e',
        "fy" => 'f',
        "gy" => 'g',
        "ibu" => 'i',
        "jy" => 'j',
        "ky" => 'k',
        "ly" => 'l',
        "my" => 'm',
        "ny" => 'n',
        "obu" => 'o',
        "py" => 'p',
        "ry" => 'r',
        "sy" => 's',
        "ty" => 't',
        "ubu" => 'u',
        "vy" => 'v',
        "xy" => 'x',
        "zy" => 'z',
        "ybu" => 'y',
        "y'y" => '\'',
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
            data!(MeksoExpr::Horizontal {
                left,
                operator,
                right,
            }) => {
                output.push_str("<mrow>");
                expected_mathml_body(left, output);
                expected_text_element(
                    "mo",
                    "",
                    match operator {
                        HorizontalOperator::Add => "+",
                        HorizontalOperator::Subtract => "−",
                        HorizontalOperator::Multiply => "×",
                        HorizontalOperator::Ratio => "∶",
                    },
                    output,
                );
                expected_mathml_body(right, output);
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
            "li $2$ boi $+$ $1$ boi lo'o"
        );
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
