//! Renderings for the corpus parity test in xtask-full.

use bityzba::{invariant, new, requires};
use jbotci_syntax::{RecoveredSyntaxParse, generated_model::TextSyntax};

use super::{
    projected_generated_syntax_tree_value_with_index,
    projected_recovered_generated_model_tree_value, render_tree_value_with_options,
};
use crate::{
    JsonRenderOptions, OutputError, TreeRenderOptions,
    budget::{ByteLimit, OutputBudget},
    compact_generated_model_json_string_with_limits,
    compact_recovered_syntax_json_string_with_options,
};

#[invariant(!strict_tree.is_empty() && !recovered_tree.is_empty()
    && !strict_json.is_empty() && !recovered_json.is_empty())]
#[derive(Debug)]
pub struct FixtureSyntaxRenderings {
    pub strict_tree: String,
    pub recovered_tree: String,
    pub strict_json: String,
    pub recovered_json: String,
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
    let json_options = JsonRenderOptions {
        show_elided: options.show_elided,
        ..JsonRenderOptions::default()
    };
    let limit = ByteLimit::new(usize::MAX).expect("positive unlimited limit");
    let strict_json =
        compact_generated_model_json_string_with_limits(strict, json_options, limit, limit)?;
    let recovered_json =
        compact_recovered_syntax_json_string_with_options(recovered, source, json_options)?;

    Ok(new!(FixtureSyntaxRenderings {
        strict_tree: render_tree_value_with_options(&strict_tree, options, None),
        recovered_tree: render_tree_value_with_options(&recovered_tree, options, None),
        strict_json,
        recovered_json,
    }))
}
