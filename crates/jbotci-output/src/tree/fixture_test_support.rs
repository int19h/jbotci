//! Tree renderings for the fixture parity tests in xtask-full.

use bityzba::{data, invariant, new, requires};
use jbotci_syntax::{RecoveredSyntaxParse, SyntaxParse, generated_model};

use super::{
    TreeValue, projected_generated_syntax_tree_value_with_index,
    projected_recovered_generated_model_tree_value, render_tree_value_with_options,
};
use crate::{OutputError, TreeRenderOptions, budget::OutputBudget};

#[invariant(!strict.is_empty() && !recovered.is_empty())]
#[derive(Debug)]
pub struct TreeRenderPair {
    pub strict: String,
    pub recovered: String,
}

#[invariant(!empty_description_order_only || leading_i.is_some())]
#[derive(Debug)]
pub struct FixtureTreeRenderings {
    pub full: TreeRenderPair,
    pub leading_i: Option<TreeRenderPair>,
    pub empty_description_order_only: bool,
}

#[requires(!options.show_refs)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub fn fixture_tree_renderings(
    parsed: SyntaxParse,
    source: &str,
    options: TreeRenderOptions,
) -> Result<FixtureTreeRenderings, OutputError> {
    let data!(jbotci_syntax::SyntaxParse {
        parse_tree,
        warnings
    }) = parsed.into_data();
    let has_leading_i = !parse_tree.leading_i_statements.is_empty();
    let budget = OutputBudget::unlimited();
    let strict = projected_generated_syntax_tree_value_with_index(
        &parse_tree,
        source,
        options,
        &budget,
        None,
    )?;
    // The parser uses this conversion for valid input. Exercise the recovered renderer directly.
    let recovered = new!(RecoveredSyntaxParse {
        parse_tree: Box::new(generated_model::recovered::TextSyntax::from_valid(
            *parse_tree
        )),
        errors: Vec::new(),
        warnings,
    });
    let recovered =
        projected_recovered_generated_model_tree_value(&recovered, source, options, &budget)?;
    let full = render_pair(&strict, &recovered, options);
    let mut empty_description_order_only = false;
    let leading_i = has_leading_i.then(|| {
        let strict = root_leading_i_projection(&strict);
        let recovered = root_leading_i_projection(&recovered);
        let rendered = render_pair(strict, recovered, options);
        if rendered.strict != rendered.recovered {
            let mut strict = strict.clone();
            let mut recovered = recovered.clone();
            order_empty_description_fields_last(&mut strict);
            order_empty_description_fields_last(&mut recovered);
            empty_description_order_only = strict == recovered;
        }
        rendered
    });
    Ok(new!(FixtureTreeRenderings {
        full,
        leading_i,
        empty_description_order_only,
    }))
}

#[requires(true)]
#[ensures(true)]
fn render_pair(
    strict: &TreeValue,
    recovered: &TreeValue,
    options: TreeRenderOptions,
) -> TreeRenderPair {
    new!(TreeRenderPair {
        strict: render_tree_value_with_options(strict, options, None),
        recovered: render_tree_value_with_options(recovered, options, None),
    })
}

#[requires(true)]
#[ensures(true)]
fn root_leading_i_projection(value: &TreeValue) -> &TreeValue {
    if let TreeValue::Node(node) = value
        && node.constructor == "Text"
        && let Some(entry) = node
            .entries
            .iter()
            .find(|entry| entry.label() == Some("leading_i_statements"))
    {
        return &entry.value;
    }
    // A marker-only root collapses to the markers themselves.
    value
}

// Issue #1219 tracks recovery's reordering of empty description fields.
// Keep the other entries in their original order, including the markers.
#[requires(true)]
#[ensures(true)]
fn order_empty_description_fields_last(value: &mut TreeValue) {
    match value {
        TreeValue::Node(node) => {
            if node.constructor == "DescriptionTail" {
                node.entries.sort_by_key(|entry| {
                    entry.label() == Some("leading_tail_elements")
                        && matches!(
                            &entry.value,
                            TreeValue::Node(lead)
                                if lead.constructor == "LeadingDescriptionTailElements"
                                    && lead.entries.is_empty()
                        )
                });
            }
            for entry in &mut node.entries {
                order_empty_description_fields_last(&mut entry.value);
            }
        }
        TreeValue::Collection(items) => {
            for item in items {
                order_empty_description_fields_last(item);
            }
        }
        TreeValue::Syntax { value, .. } => order_empty_description_fields_last(value),
        _ => {}
    }
}
