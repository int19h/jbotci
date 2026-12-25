//! Renderings and grammar-order verification oracles for unit tests and xtask-full corpus gates.

#[allow(unused_imports)]
use bityzba::{ensures, expensive_ensures, invariant, new, requires};
use jbotci_syntax::{RecoveredSyntaxParse, generated_model::TextSyntax};

pub mod grammar_trace;
pub mod json_oracle;
pub mod tree_oracle;

pub use grammar_trace::{
    IndependentGrammarTrace, LexicalConstructorSchema, LexicalFieldSchema, TraceLeafKind,
    TraceLeafRecord, TraceNodeId, TraceNodeRecord, TraceOwnerPosition, display_name_for_schema,
    find_lexical_schema, find_syntax_field_by_index, find_syntax_schema,
    find_syntax_schemas_by_display_name, syntax_schema_has_single_primary,
};
pub use json_oracle::{
    ElidedLeafRecord, JsonOrderAuditStats, OrderedJsonValue, parse_ordered_json,
    verify_direct_recovered_json_order, verify_direct_recovered_json_string,
    verify_recovered_json_and_tree_elided_leaves, verify_recovered_json_round_trip,
    verify_recovered_plain_and_show_elided_json_shapes, verify_strict_and_recovered_json_parity,
    verify_strict_json_and_tree_elided_leaves, verify_strict_plain_and_show_elided_json_shapes,
};
pub use tree_oracle::{
    TreeOrderAuditStats, verify_rendered_pretty_tree_text_schema, verify_strict_tree_grammar_order,
    verify_tree_grammar_order,
};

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
#[ensures(true)]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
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
