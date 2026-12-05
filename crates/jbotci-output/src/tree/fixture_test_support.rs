//! Renderings for the corpus parity test in xtask-full.

use bityzba::{invariant, new, requires};
use jbotci_syntax::{RecoveredSyntaxParse, generated_model::TextSyntax};

use super::{
    projected_generated_syntax_tree_value_with_index,
    projected_recovered_generated_model_tree_value, render_tree_value_with_options,
};
use crate::{OutputError, TreeRenderOptions, budget::OutputBudget};

#[invariant(!strict_tree.is_empty() && !recovered_tree.is_empty())]
#[derive(Debug)]
pub struct FixtureSyntaxRenderings {
    pub strict_tree: String,
    pub recovered_tree: String,
}

#[requires(!options.show_refs)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub fn fixture_syntax_renderings(
    strict: &TextSyntax,
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: TreeRenderOptions,
) -> Result<FixtureSyntaxRenderings, OutputError> {
    let budget = OutputBudget::unlimited();
    let strict_tree =
        projected_generated_syntax_tree_value_with_index(strict, source, options, &budget, None)?;
    // The public tree renderer converts valid input back to the strict model.
    let recovered_tree =
        projected_recovered_generated_model_tree_value(recovered, source, options, &budget)?;
    Ok(new!(FixtureSyntaxRenderings {
        strict_tree: render_tree_value_with_options(&strict_tree, options, None),
        recovered_tree: render_tree_value_with_options(&recovered_tree, options, None),
    }))
}
