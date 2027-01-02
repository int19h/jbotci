//! Renderer for the source-backed syntax tree output format.

use crate::budget::{AccountedString, BudgetedWriter, ByteLimit, OutputBudget};
use std::io::Write;

#[allow(unused_imports)]
use bityzba::{contract_trait, data, ensures, expensive_ensures, invariant, new, requires};
use jbotci_morphology::{
    PhonemeRenderOptions, Phonemes, TreeNode as MorphologyTreeNode, Word, WordKind, WordLike,
};
use jbotci_semantics::references::{
    GeneratedReferenceAnalysis, GeneratedSyntaxIndex, RawSyntaxNodeId,
};
use jbotci_source::SourceSpan;
use jbotci_syntax::generated_model::recovered::{
    AtomRef as RecoveredSyntaxAtomRef, NodeRef as RecoveredSyntaxNodeRef,
    TreeNode as RecoveredSyntaxAstTreeNode,
};
use jbotci_syntax::generated_model::{
    self, AtomRef as GeneratedSyntaxAtomRef, NodeRef as GeneratedSyntaxNodeRef,
    TextSyntax as GeneratedTextSyntax, TreeNode as GeneratedSyntaxAstTreeNode,
};
use jbotci_syntax::{RecoveredSyntaxParse, SyntaxError, Token, WithIndicators, WithIndicatorsData};
use jbotci_tree::{FieldRef, RecoveryItemState, RecoveryProjection, TreeVisitor};
use serde::Serialize;

use crate::references::{ReferenceDisplayModel, ReferenceStemSpelling, verbatim_stem};
use crate::supplied::supplied_terminator;
use crate::{GlyphStyle, Indentation, LojbanOrthography, OutputError, TreeRenderOptions};
use jbotci_orthography::render_latin_word_surface_for_orthography;

#[cfg(any(test, feature = "fixture-test-support"))]
pub mod fixture_test_support;
#[cfg(test)]
mod order_oracle_tests;
pub(crate) mod provenance;

#[derive(Debug)]
#[invariant(true)]
pub struct GeneratedReferenceDisplay<'tree> {
    pub analysis: GeneratedReferenceAnalysis<'tree>,
    pub references: ReferenceDisplayModel,
}
#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
pub(crate) struct TreeEntry {
    field: Option<TreeField>,
    pub(crate) provenance_item: Option<provenance::ProvenanceItemId>,
    pub(crate) value: TreeValue,
}

impl TreeEntry {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn label(&self) -> Option<&'static str> {
        self.field.map(|field| field.name)
    }
}

#[invariant(!name.is_empty())]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TreeField {
    name: &'static str,
    terminal_words: bool,
}

impl TreeField {
    #[requires(!name.is_empty())]
    #[ensures(ret.name == name && !ret.terminal_words)]
    fn ordinary(name: &'static str) -> Self {
        new!(TreeField {
            name: name,
            terminal_words: false,
        })
    }

    #[requires(true)]
    #[ensures(ret.map(|value| value.name) == field.name.filter(|_| !field.primary))]
    #[ensures(ret.is_none_or(|value| value.terminal_words == (contents == FieldContents::TerminalWords)))]
    fn from_visit(field: FieldRef, contents: FieldContents) -> Option<Self> {
        field.name.filter(|_| !field.primary).map(|name| {
            new!(TreeField {
                name: name,
                terminal_words: contents == FieldContents::TerminalWords,
            })
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
pub(crate) struct TreeNode {
    pub(crate) constructor: &'static str,
    pub(crate) provenance_node: Option<provenance::ProvenanceNodeId>,
    pub(crate) entries: Vec<TreeEntry>,
}

#[invariant(error_index < diagnostic_count, "recovery error indices must resolve to a diagnostic")]
#[invariant(!diagnostic_code.is_empty(), "recovery errors must identify their diagnostic")]
#[invariant(!expected.is_empty(), "recovery errors must describe what was expected")]
#[invariant(span.is_some_and(|(start, end)| start <= end && (start == end) == text.is_empty()), "zero-width recovery markers have no source text")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecoveryTreeError {
    pub(crate) text: AccountedString,
    pub(crate) span: Option<(usize, usize)>,
    pub(crate) error_index: usize,
    pub(crate) diagnostic_count: usize,
    pub(crate) diagnostic_code: String,
    pub(crate) expected: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(::Node(..) => true)]
#[invariant(::Collection(..) => true)]
#[invariant(::Syntax { .. } => true)]
#[invariant(::Word => true)]
#[invariant(::Verbatim => true)]
#[invariant(::Error { .. } => true)]
#[invariant(::Text(..) => true)]
#[invariant(::Phonemes(..) => true)]
#[invariant(::Span => true)]
pub(crate) enum TreeValue {
    Node(TreeNode),
    Collection(Vec<TreeValue>),
    Syntax {
        syntax_ids: Vec<RawSyntaxNodeId>,
        value: Box<TreeValue>,
    },
    Word {
        constructor: &'static str,
        phonemes: String,
        span: Option<(usize, usize)>,
        elided: bool,
        provenance_leaf: Option<provenance::ProvenanceLeafId>,
    },
    Verbatim {
        text: AccountedString,
        span: Option<(usize, usize)>,
        provenance_leaf: Option<provenance::ProvenanceLeafId>,
    },
    Error {
        error: RecoveryTreeError,
        provenance_leaf: Option<provenance::ProvenanceLeafId>,
    },
    Text(AccountedString),
    /// The phonemes of a word or a word part. The word builder reads them
    /// directly, and other nodes write them with the phoneme options.
    Phonemes(Phonemes),
    Span {
        byte_start: usize,
        byte_end: usize,
        char_start: usize,
        char_end: usize,
    },
}
impl TreeValue {
    /// A leaf that owns no heap data, used to swap nested values out of a tree being torn down.
    #[requires(true)]
    #[ensures(true)]
    fn detached_leaf() -> Self {
        TreeValue::Span {
            byte_start: 0,
            byte_end: 0,
            char_start: 0,
            char_end: 0,
        }
    }

    /// Moves every directly nested tree value out of `self` onto `pending`, leaving `self`
    /// shallow. Values in `pending` may themselves still hold nested values.
    #[requires(true)]
    #[ensures(true)]
    fn detach_children_into(&mut self, pending: &mut Vec<TreeValue>) {
        match self {
            TreeValue::Node(node) => {
                pending.extend(
                    std::mem::take(&mut node.entries)
                        .into_iter()
                        .map(|mut entry| {
                            std::mem::replace(&mut entry.value, Self::detached_leaf())
                        }),
                );
            }
            TreeValue::Collection(items) => pending.append(items),
            TreeValue::Syntax { value, .. } => {
                pending.push(std::mem::replace(value.as_mut(), Self::detached_leaf()));
            }
            TreeValue::Word { .. }
            | TreeValue::Verbatim { .. }
            | TreeValue::Error { .. }
            | TreeValue::Text(_)
            | TreeValue::Phonemes(_)
            | TreeValue::Span { .. } => {}
        }
    }
}

/// Tears a node's subtree down iteratively.
///
/// A rendered tree nests as deeply as the syntax tree it projects, and dropping it with the
/// compiler-generated recursive glue put several native frames per nesting level on the
/// stack. Safari's WebAssembly tiers reserve well over half a kilobyte per native frame, so a
/// deep discarded subtree (for example the entries a custom node rendering replaces) overflowed
/// the worker stack (#913). Every nested value is emptied of its own nested values before it is
/// dropped, so the generated glue only ever drops shallow values. `TreeValue` itself stays free
/// of `Drop` so the renderer can keep destructuring it by value; the unbounded nesting always
/// passes through a node's entries.
impl Drop for TreeNode {
    #[requires(true)]
    #[ensures(self.entries.is_empty())]
    fn drop(&mut self) {
        let mut pending = Vec::new();
        pending.extend(
            std::mem::take(&mut self.entries)
                .into_iter()
                .map(|mut entry| std::mem::replace(&mut entry.value, TreeValue::detached_leaf())),
        );
        while let Some(mut value) = pending.pop() {
            value.detach_children_into(&mut pending);
        }
    }
}

#[doc(hidden)]
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| !text.is_empty()) || ret.is_err())]
pub fn pretty_generated_model_tree_with_options(
    tree: &GeneratedTextSyntax,
    source: &str,
    options: TreeRenderOptions,
) -> Result<String, OutputError> {
    pretty_generated_model_tree_with_limit(
        tree,
        source,
        options,
        ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
        &jbotci_interrupt::CancellationToken::never(),
    )
}

/// Render the tree until `cancellation` is set.
///
/// A set flag returns [`OutputError::Interrupted`] and no partial document.
/// Reference analysis that was in progress is dropped with this call.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn pretty_generated_model_tree_with_limit(
    tree: &GeneratedTextSyntax,
    source: &str,
    options: TreeRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<String, OutputError> {
    let request = crate::budget::RequestOutput::for_text(limit);
    if options.show_refs {
        let base_options = TreeRenderOptions {
            show_refs: false,
            ..options
        };
        let base_value = projected_generated_syntax_tree_value_with_index(
            tree,
            source,
            base_options,
            &request.account(limit),
            None,
        )?;
        render_tree_value_with_budget(
            &base_value,
            base_options,
            None,
            request.account(limit),
            cancellation,
        )?;
    }
    let reference_analysis = if options.show_refs {
        Some(reference_analysis_for_tree(
            tree,
            options.features,
            cancellation,
        )?)
    } else {
        None
    };
    let syntax_index = reference_analysis
        .as_ref()
        .map(|analysis| &analysis.syntax_index);
    let value = projected_generated_syntax_tree_value_with_index(
        tree,
        source,
        options,
        &request.projection(),
        syntax_index,
    )?;
    cancellation
        .check_entry()
        .map_err(|_| OutputError::Interrupted)?;
    // The model already has the spelling of this tree, with its orthography
    // and its stress and glide marks.
    let references = reference_analysis.as_ref().map(|analysis| {
        ReferenceDisplayModel::new_generated(analysis, &value, source, options, &verbatim_stem)
    });
    let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
        "output.tree-render",
    ));
    render_tree_value_with_budget(
        &value,
        options,
        references.as_ref(),
        request.response(),
        cancellation,
    )
}
#[doc(hidden)]
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| !text.is_empty()) || ret.is_err())]
pub fn pretty_generated_model_tree_with_reference_display(
    generated_tree: &GeneratedTextSyntax,
    source: &str,
    options: TreeRenderOptions,
    display: &GeneratedReferenceDisplay<'_>,
) -> Result<String, OutputError> {
    let generated_value = projected_generated_syntax_tree_value_with_index(
        generated_tree,
        source,
        options,
        &crate::budget::OutputBudget::unlimited(),
        Some(&display.analysis.syntax_index),
    )?;
    Ok(render_tree_value_with_options(
        &generated_value,
        options,
        Some(&display.references),
    ))
}

/// Build the reference display until `cancellation` is set.
///
/// `stem_spelling` is the way that the view writes the stems of the labels.
/// Words that look the same in that spelling get longer stems.
///
/// An interrupt drops the index and the display. Callers do not receive a
/// partial marker list.
#[requires(true)]
#[ensures(true)]
pub fn generated_reference_display<'tree>(
    generated_tree: &'tree GeneratedTextSyntax,
    source: &str,
    options: TreeRenderOptions,
    stem_spelling: &ReferenceStemSpelling<'_>,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<GeneratedReferenceDisplay<'tree>, OutputError> {
    let reference_analysis =
        reference_analysis_for_tree(generated_tree, options.features, cancellation)?;
    let generated_value = projected_generated_syntax_tree_value_with_index(
        generated_tree,
        source,
        options,
        &crate::budget::OutputBudget::unlimited(),
        Some(&reference_analysis.syntax_index),
    )?;
    let references = ReferenceDisplayModel::new_generated(
        &reference_analysis,
        &generated_value,
        source,
        options,
        stem_spelling,
    );
    Ok(GeneratedReferenceDisplay {
        analysis: reference_analysis,
        references,
    })
}

/// Map a cancelled reference walk to the renderer's interrupted outcome.
///
/// [`OutputError::References`] would present the stop as a failed analysis.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|analysis| analysis.syntax_index.node_count() > 0) || ret.is_err())]
fn reference_analysis_for_tree<'tree>(
    tree: &'tree GeneratedTextSyntax,
    features: jbotci_dialect::DialectFeatureSet,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<GeneratedReferenceAnalysis<'tree>, OutputError> {
    GeneratedReferenceAnalysis::analyze(tree, features, cancellation).map_err(|error| {
        if matches!(
            error,
            jbotci_semantics::references::ReferenceAnalysisError::Interrupted
        ) {
            OutputError::Interrupted
        } else {
            OutputError::References(error)
        }
    })
}
#[requires(true)]
#[ensures(true)]
pub(crate) fn projected_generated_syntax_tree_value_with_index(
    tree: &GeneratedTextSyntax,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
) -> Result<TreeValue, OutputError> {
    projected_generated_syntax_tree_value_with_index_and_provenance(
        tree,
        source,
        options,
        leaf_budget,
        syntax_index,
        None,
    )
}

#[requires(true)]
#[ensures(true)]
fn projected_generated_syntax_tree_value_with_index_and_provenance(
    tree: &GeneratedTextSyntax,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    mut provenance: Option<&mut provenance::TreeProvenanceTable>,
) -> Result<TreeValue, OutputError> {
    let value = generated_syntax_tree_value_with_provenance(
        tree,
        source,
        options,
        leaf_budget,
        syntax_index,
        provenance.as_deref_mut(),
    )?;
    Ok(project_text_tree(collapse_value_with_provenance(
        value, provenance,
    )))
}

#[requires(true)]
#[ensures(true)]
fn project_text_tree(value: TreeValue) -> TreeValue {
    generated_singleton_collection_projection(project_text_names_and_fields(value))
}

#[requires(true)]
#[ensures(!matches!(&ret, TreeValue::Node(node) if node.constructor == "TextBody"))]
fn project_text_names_and_fields(value: TreeValue) -> TreeValue {
    jbotci_tree::with_tree_stack(|| project_text_names_and_fields_step(value))
}

#[requires(true)]
#[ensures(!matches!(&ret, TreeValue::Node(node) if node.constructor == "TextBody"))]
fn project_text_names_and_fields_step(value: TreeValue) -> TreeValue {
    match value {
        TreeValue::Node(mut node) => {
            // This alias is for tree output. Recovered JSON uses the model name.
            if node.constructor == "TextBody" {
                node.constructor = "Text";
            }
            node.entries = std::mem::take(&mut node.entries)
                .into_iter()
                .map(project_text_entry)
                .collect();
            TreeValue::Node(node)
        }
        TreeValue::Collection(items) => TreeValue::Collection(
            items
                .into_iter()
                .map(project_text_names_and_fields)
                .collect(),
        ),
        TreeValue::Syntax { syntax_ids, value } => {
            syntax_value(syntax_ids, project_text_names_and_fields(*value))
        }
        TreeValue::Word { .. }
        | TreeValue::Verbatim { .. }
        | TreeValue::Error { .. }
        | TreeValue::Text(..)
        | TreeValue::Phonemes(_)
        | TreeValue::Span { .. } => value,
    }
}

#[requires(true)]
#[ensures(true)]
fn project_text_entry(entry: TreeEntry) -> TreeEntry {
    jbotci_tree::with_tree_stack(|| project_text_entry_step(entry))
}

#[requires(true)]
#[ensures(true)]
fn project_text_entry_step(entry: TreeEntry) -> TreeEntry {
    let label = entry.label();
    let value = project_text_names_and_fields(entry.value);
    let value = if label == Some("text") {
        generated_singleton_collection_projection(value)
    } else {
        value
    };
    TreeEntry {
        field: entry.field,
        provenance_item: entry.provenance_item,
        value,
    }
}

// Follow leading syntax wrappers and unwrap one singleton collection. The item
// can still be a collection. An exact check would need to retain and compare
// the original subtree, including the IDs that syntax_value drops or merges.
#[requires(true)]
#[ensures(true)]
fn generated_singleton_collection_projection(value: TreeValue) -> TreeValue {
    match value {
        TreeValue::Collection(mut items) if items.len() == 1 => {
            items.pop().expect("length checked")
        }
        TreeValue::Syntax { syntax_ids, value } => syntax_value(
            syntax_ids,
            generated_singleton_collection_projection(*value),
        ),
        value => value,
    }
}
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| !text.is_empty()) || ret.is_err())]
pub(crate) fn pretty_generated_model_raw_tree_with_options(
    tree: &GeneratedTextSyntax,
    source: &str,
    options: TreeRenderOptions,
) -> Result<String, OutputError> {
    let value = collapse_value(raw_generated_syntax_tree_value(
        tree,
        source,
        options,
        &crate::budget::OutputBudget::unlimited(),
        None,
    )?);
    Ok(render_tree_value_with_options(&value, options, None))
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub(crate) fn pretty_recovered_generated_model_tree_with_limit(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: TreeRenderOptions,
    limit: crate::budget::ByteLimit,
) -> Result<String, OutputError> {
    render_recovered_generated_model_tree_with_limit(recovered, source, options, limit)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
fn render_recovered_generated_model_tree_with_limit(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: TreeRenderOptions,
    limit: crate::budget::ByteLimit,
) -> Result<String, OutputError> {
    if options.show_refs
        && recovered.errors.is_empty()
        && let Ok(valid) = recovered.parse_tree.as_ref().clone().try_into_valid()
    {
        return pretty_generated_model_tree_with_limit(
            &valid,
            source,
            options,
            limit,
            &jbotci_interrupt::CancellationToken::never(),
        );
    }
    let request = crate::budget::RequestOutput::for_text(limit);
    let value = projected_recovered_generated_model_tree_value(
        recovered,
        source,
        options,
        &request.projection(),
    )?;
    render_tree_value_with_budget(
        &value,
        options,
        None,
        request.response(),
        &jbotci_interrupt::CancellationToken::never(),
    )
}

#[cfg(any(test, feature = "fixture-test-support"))]
#[requires(true)]
#[ensures(true)]
pub(crate) fn projected_generated_syntax_tree_value_with_provenance(
    tree: &GeneratedTextSyntax,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    provenance: &mut provenance::TreeProvenanceTable,
) -> Result<TreeValue, OutputError> {
    projected_generated_syntax_tree_value_with_index_and_provenance(
        tree,
        source,
        options,
        leaf_budget,
        None,
        Some(provenance),
    )
}

#[cfg(any(test, feature = "fixture-test-support"))]
#[requires(true)]
#[ensures(true)]
pub(crate) fn projected_recovered_generated_model_tree_value_with_provenance(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    provenance: &mut provenance::TreeProvenanceTable,
) -> Result<TreeValue, OutputError> {
    recovered_generated_model_tree_value_with_provenance(
        recovered,
        source,
        options,
        leaf_budget,
        Some(provenance),
    )
    .map(project_text_tree)
}

#[requires(true)]
#[ensures(true)]
fn projected_recovered_generated_model_tree_value(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
) -> Result<TreeValue, OutputError> {
    recovered_generated_model_tree_value(recovered, source, options, leaf_budget)
        .map(project_text_tree)
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub(crate) fn recovered_generated_model_tree_value(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
) -> Result<TreeValue, OutputError> {
    recovered_generated_model_tree_value_with_provenance(
        recovered,
        source,
        options,
        leaf_budget,
        None,
    )
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn recovered_generated_model_tree_value_with_provenance(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    mut provenance: Option<&mut provenance::TreeProvenanceTable>,
) -> Result<TreeValue, OutputError> {
    let mut visitor =
        SyntaxTreeBuilder::<RecoveredSyntaxRenderModel>::new_recovered_with_provenance(
            source,
            options,
            leaf_budget,
            &recovered.errors,
            provenance.as_deref_mut(),
        );
    let _ = recovered.parse_tree.try_visit_in_order(&mut visitor);
    let mut value = visitor.finish_recovered()?;
    if options.show_elided && !recovered.errors.is_empty() {
        assign_recovered_elided_spans(&mut value);
    }
    Ok(collapse_value_with_provenance(value, provenance))
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn pretty_morphology_tree_with_options(
    words: &[WordLike],
    source: &str,
    options: TreeRenderOptions,
) -> Result<String, OutputError> {
    pretty_morphology_tree_with_limit(
        words,
        source,
        options,
        ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
        &jbotci_interrupt::CancellationToken::never(),
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn pretty_morphology_tree_with_limit(
    words: &[WordLike],
    source: &str,
    options: TreeRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<String, OutputError> {
    let request = crate::budget::RequestOutput::for_text(limit);
    let leaves = request.projection();
    let value = collapse_value(TreeValue::Collection(
        words
            .iter()
            .map(|word_like| morphology_tree_value(word_like, source, options, &leaves))
            .collect::<Result<Vec<_>, _>>()?,
    ));
    render_tree_value_with_budget(&value, options, None, request.response(), cancellation)
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(crate) fn render_tree_value_with_options(
    value: &TreeValue,
    options: TreeRenderOptions,
    references: Option<&ReferenceDisplayModel>,
) -> String {
    render_tree_value_with_limit(
        value,
        options,
        references,
        ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
        &jbotci_interrupt::CancellationToken::never(),
    )
    .expect("unrestricted tree rendering")
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub(crate) fn render_tree_value_with_limit(
    value: &TreeValue,
    options: TreeRenderOptions,
    references: Option<&ReferenceDisplayModel>,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<String, OutputError> {
    render_tree_value_with_limit_and_trace(value, options, references, limit, cancellation, None)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= old(output.limit()).get()) || ret.is_err())]
pub(crate) fn render_tree_value_with_budget(
    value: &TreeValue,
    options: TreeRenderOptions,
    references: Option<&ReferenceDisplayModel>,
    output: OutputBudget,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<String, OutputError> {
    render_tree_value_with_budget_and_trace(value, options, references, output, cancellation, None)
}

#[cfg(any(test, feature = "fixture-test-support"))]
#[requires(true)]
#[ensures(!ret.is_empty())]
pub(crate) fn render_tree_value_with_writer_trace(
    value: &TreeValue,
    options: TreeRenderOptions,
    references: Option<&ReferenceDisplayModel>,
    writer_trace: &mut Vec<provenance::WriterTraceEvent>,
) -> String {
    let request = crate::budget::RequestOutput::for_text(
        ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    );
    render_tree_value_with_budget_and_trace(
        value,
        options,
        references,
        request.response(),
        &jbotci_interrupt::CancellationToken::never(),
        Some(writer_trace),
    )
    .expect("unrestricted traced tree rendering")
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
fn render_tree_value_with_limit_and_trace(
    value: &TreeValue,
    options: TreeRenderOptions,
    references: Option<&ReferenceDisplayModel>,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
    writer_trace: Option<&mut Vec<provenance::WriterTraceEvent>>,
) -> Result<String, OutputError> {
    let request = crate::budget::RequestOutput::for_text(limit);
    render_tree_value_with_budget_and_trace(
        value,
        options,
        references,
        request.response(),
        cancellation,
        writer_trace,
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= old(output.limit()).get()) || ret.is_err())]
fn render_tree_value_with_budget_and_trace(
    value: &TreeValue,
    options: TreeRenderOptions,
    references: Option<&ReferenceDisplayModel>,
    output: OutputBudget,
    cancellation: &jbotci_interrupt::CancellationToken,
    writer_trace: Option<&mut Vec<provenance::WriterTraceEvent>>,
) -> Result<String, OutputError> {
    let limit = output.limit();
    let mut renderer = TreeRenderer {
        color: options.color,
        glyphs: options.glyphs,
        place_notation: options.place_notation,
        orthography: options.orthography,
        phonemes: options.view_phonemes(),
        indent_step: options.indent,
        show_spans: options.show_spans,
        references,
        cancellation,
        output: output.writer(),
        writer_trace,
    };
    renderer
        .render_value(value, 0, 0)
        .map_err(|error| OutputError::from_render_io(error, limit))?;
    Ok(renderer.output.into_string().expect("tree output is UTF-8"))
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn with_indicators_tree_value(
    word: &WithIndicators<WordLike>,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
) -> Result<TreeValue, OutputError> {
    with_indicators_tree_value_with_provenance(word, source, options, leaf_budget, None)
}

#[requires(true)]
#[ensures(true)]
fn with_indicators_tree_value_with_provenance(
    word: &WithIndicators<WordLike>,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    provenance: Option<(
        &mut provenance::TreeProvenanceTable,
        provenance::ProvenanceSlot,
    )>,
) -> Result<TreeValue, OutputError> {
    jbotci_tree::with_tree_stack(|| {
        with_indicators_tree_value_step(word, source, options, leaf_budget, provenance)
    })
}

#[requires(true)]
#[ensures(true)]
fn with_indicators_tree_value_step(
    word: &WithIndicators<WordLike>,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    provenance: Option<(
        &mut provenance::TreeProvenanceTable,
        provenance::ProvenanceSlot,
    )>,
) -> Result<TreeValue, OutputError> {
    match word.as_data() {
        data!(WithIndicators::Plain(word_like)) => morphology_tree_value_with_provenance(
            word_like,
            source,
            options,
            leaf_budget,
            provenance,
        ),
        data!(WithIndicators::Emphasized {
            bahe,
            extra_bahe,
            word_like,
        }) => {
            if let Some((table, enclosing_slot)) = provenance {
                let node_id = table.push_node(
                    Some(enclosing_slot.owner_node()),
                    Some(enclosing_slot),
                    new!(provenance::ProvenanceNodeKind::Lexical {
                        constructor: "Emphasized",
                    }),
                );
                let bahe_slot = new!(provenance::ProvenanceSlot::LexicalField {
                    owner_node: node_id,
                    constructor: "Emphasized",
                    field_index: 0,
                    field_name: Some("bahe"),
                    primary: false,
                    sequence_index: None,
                });
                let bahe_item = table.push_item(bahe_slot);
                let mut entries = vec![TreeEntry {
                    field: Some(TreeField::ordinary("bahe")),
                    provenance_item: Some(bahe_item),
                    value: word_tree_value_with_provenance(
                        bahe,
                        source,
                        options,
                        leaf_budget,
                        Some((table, bahe_slot)),
                    )?,
                }];
                if !extra_bahe.is_empty() {
                    let extra_item =
                        table.push_item(new!(provenance::ProvenanceSlot::LexicalField {
                            owner_node: node_id,
                            constructor: "Emphasized",
                            field_index: 1,
                            field_name: Some("extra_bahe"),
                            primary: false,
                            sequence_index: None,
                        }));
                    let mut extra_values = Vec::with_capacity(extra_bahe.len());
                    for (seq_idx, extra_word) in extra_bahe.iter().enumerate() {
                        let seq_slot = new!(provenance::ProvenanceSlot::LexicalField {
                            owner_node: node_id,
                            constructor: "Emphasized",
                            field_index: 1,
                            field_name: Some("extra_bahe"),
                            primary: false,
                            sequence_index: Some(seq_idx),
                        });
                        extra_values.push(word_tree_value_with_provenance(
                            extra_word,
                            source,
                            options,
                            leaf_budget,
                            Some((table, seq_slot)),
                        )?);
                    }
                    entries.push(TreeEntry {
                        field: Some(TreeField::ordinary("extra_bahe")),
                        provenance_item: Some(extra_item),
                        value: TreeValue::Collection(extra_values),
                    });
                }
                let word_slot = new!(provenance::ProvenanceSlot::LexicalField {
                    owner_node: node_id,
                    constructor: "Emphasized",
                    field_index: 2,
                    field_name: None,
                    primary: true,
                    sequence_index: None,
                });
                let word_item = table.push_item(word_slot);
                entries.push(TreeEntry {
                    field: None,
                    provenance_item: Some(word_item),
                    value: morphology_tree_value_with_provenance(
                        word_like,
                        source,
                        options,
                        leaf_budget,
                        Some((table, word_slot)),
                    )?,
                });
                Ok(TreeValue::Node(TreeNode {
                    constructor: "Emphasized",
                    provenance_node: Some(node_id),
                    entries,
                }))
            } else {
                let mut entries = vec![TreeEntry {
                    field: Some(TreeField::ordinary("bahe")),
                    provenance_item: None,
                    value: word_tree_value(bahe, source, options, leaf_budget)?,
                }];
                if !extra_bahe.is_empty() {
                    entries.push(TreeEntry {
                        field: Some(TreeField::ordinary("extra_bahe")),
                        provenance_item: None,
                        value: TreeValue::Collection(
                            extra_bahe
                                .iter()
                                .map(|bahe| word_tree_value(bahe, source, options, leaf_budget))
                                .collect::<Result<Vec<_>, _>>()?,
                        ),
                    });
                }
                entries.push(TreeEntry {
                    field: None,
                    provenance_item: None,
                    value: morphology_tree_value(word_like, source, options, leaf_budget)?,
                });
                Ok(TreeValue::Node(TreeNode {
                    constructor: "Emphasized",
                    provenance_node: None,
                    entries,
                }))
            }
        }
        data!(WithIndicators::WithIndicator {
            base,
            indicator_bahe,
            indicator,
            nai_bahe,
            nai,
        }) => {
            if let Some((table, enclosing_slot)) = provenance {
                let node_id = table.push_node(
                    Some(enclosing_slot.owner_node()),
                    Some(enclosing_slot),
                    new!(provenance::ProvenanceNodeKind::Lexical {
                        constructor: "WithIndicator",
                    }),
                );
                let base_slot = new!(provenance::ProvenanceSlot::LexicalField {
                    owner_node: node_id,
                    constructor: "WithIndicator",
                    field_index: 0,
                    field_name: None,
                    primary: true,
                    sequence_index: None,
                });
                let base_item = table.push_item(base_slot);
                let base_value = with_indicators_tree_value_with_provenance(
                    base,
                    source,
                    options,
                    leaf_budget,
                    Some((table, base_slot)),
                )?;
                let ind_slot = new!(provenance::ProvenanceSlot::LexicalField {
                    owner_node: node_id,
                    constructor: "WithIndicator",
                    field_index: 1,
                    field_name: Some("indicator"),
                    primary: false,
                    sequence_index: None,
                });
                let ind_item = table.push_item(ind_slot);
                let ind_value = modified_word_tree_value_with_provenance(
                    indicator_bahe,
                    indicator,
                    source,
                    options,
                    leaf_budget,
                    Some((table, ind_slot)),
                )?;
                let mut entries = vec![
                    TreeEntry {
                        field: None,
                        provenance_item: Some(base_item),
                        value: base_value,
                    },
                    TreeEntry {
                        field: Some(TreeField::ordinary("indicator")),
                        provenance_item: Some(ind_item),
                        value: ind_value,
                    },
                ];
                if let Some(nai) = nai {
                    let nai_slot = new!(provenance::ProvenanceSlot::LexicalField {
                        owner_node: node_id,
                        constructor: "WithIndicator",
                        field_index: 2,
                        field_name: Some("nai"),
                        primary: false,
                        sequence_index: None,
                    });
                    let nai_item = table.push_item(nai_slot);
                    entries.push(TreeEntry {
                        field: Some(TreeField::ordinary("nai")),
                        provenance_item: Some(nai_item),
                        value: modified_word_tree_value_with_provenance(
                            nai_bahe,
                            nai,
                            source,
                            options,
                            leaf_budget,
                            Some((table, nai_slot)),
                        )?,
                    });
                }
                Ok(TreeValue::Node(TreeNode {
                    constructor: "WithIndicator",
                    provenance_node: Some(node_id),
                    entries,
                }))
            } else {
                let mut entries = vec![
                    TreeEntry {
                        field: None,
                        provenance_item: None,
                        value: with_indicators_tree_value(base, source, options, leaf_budget)?,
                    },
                    TreeEntry {
                        field: Some(TreeField::ordinary("indicator")),
                        provenance_item: None,
                        value: modified_word_tree_value_with_provenance(
                            indicator_bahe,
                            indicator,
                            source,
                            options,
                            leaf_budget,
                            None,
                        )?,
                    },
                ];
                if let Some(nai) = nai {
                    entries.push(TreeEntry {
                        field: Some(TreeField::ordinary("nai")),
                        provenance_item: None,
                        value: modified_word_tree_value_with_provenance(
                            nai_bahe,
                            nai,
                            source,
                            options,
                            leaf_budget,
                            None,
                        )?,
                    });
                }
                Ok(TreeValue::Node(TreeNode {
                    constructor: "WithIndicator",
                    provenance_node: None,
                    entries,
                }))
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn modified_word_tree_value_with_provenance(
    bahe: &[Word],
    word: &Word,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    provenance: Option<(
        &mut provenance::TreeProvenanceTable,
        provenance::ProvenanceSlot,
    )>,
) -> Result<TreeValue, OutputError> {
    if bahe.is_empty() {
        word_tree_value_with_provenance(word, source, options, leaf_budget, provenance)
    } else if let Some((table, enclosing_slot)) = provenance {
        let node_id = table.push_node(
            Some(enclosing_slot.owner_node()),
            Some(enclosing_slot),
            new!(provenance::ProvenanceNodeKind::Lexical {
                constructor: "Emphasized",
            }),
        );
        let bahe_slot = new!(provenance::ProvenanceSlot::LexicalField {
            owner_node: node_id,
            constructor: "Emphasized",
            field_index: 0,
            field_name: Some("bahe"),
            primary: false,
            sequence_index: None,
        });
        let bahe_item = table.push_item(bahe_slot);
        let mut entries = vec![TreeEntry {
            field: Some(TreeField::ordinary("bahe")),
            provenance_item: Some(bahe_item),
            value: word_tree_value_with_provenance(
                &bahe[0],
                source,
                options,
                leaf_budget,
                Some((table, bahe_slot)),
            )?,
        }];
        if bahe.len() > 1 {
            let extra_item = table.push_item(new!(provenance::ProvenanceSlot::LexicalField {
                owner_node: node_id,
                constructor: "Emphasized",
                field_index: 1,
                field_name: Some("extra_bahe"),
                primary: false,
                sequence_index: None,
            }));
            let mut extra_values = Vec::with_capacity(bahe.len() - 1);
            for (seq_idx, extra_word) in bahe[1..].iter().enumerate() {
                let seq_slot = new!(provenance::ProvenanceSlot::LexicalField {
                    owner_node: node_id,
                    constructor: "Emphasized",
                    field_index: 1,
                    field_name: Some("extra_bahe"),
                    primary: false,
                    sequence_index: Some(seq_idx),
                });
                extra_values.push(word_tree_value_with_provenance(
                    extra_word,
                    source,
                    options,
                    leaf_budget,
                    Some((table, seq_slot)),
                )?);
            }
            entries.push(TreeEntry {
                field: Some(TreeField::ordinary("extra_bahe")),
                provenance_item: Some(extra_item),
                value: TreeValue::Collection(extra_values),
            });
        }
        let word_slot = new!(provenance::ProvenanceSlot::LexicalField {
            owner_node: node_id,
            constructor: "Emphasized",
            field_index: 2,
            field_name: None,
            primary: true,
            sequence_index: None,
        });
        let word_item = table.push_item(word_slot);
        entries.push(TreeEntry {
            field: None,
            provenance_item: Some(word_item),
            value: word_tree_value_with_provenance(
                word,
                source,
                options,
                leaf_budget,
                Some((table, word_slot)),
            )?,
        });
        Ok(TreeValue::Node(TreeNode {
            constructor: "Emphasized",
            provenance_node: Some(node_id),
            entries,
        }))
    } else {
        let mut entries = vec![TreeEntry {
            field: Some(TreeField::ordinary("bahe")),
            provenance_item: None,
            value: word_tree_value(&bahe[0], source, options, leaf_budget)?,
        }];
        if bahe.len() > 1 {
            entries.push(TreeEntry {
                field: Some(TreeField::ordinary("extra_bahe")),
                provenance_item: None,
                value: TreeValue::Collection(
                    bahe[1..]
                        .iter()
                        .map(|bahe| word_tree_value(bahe, source, options, leaf_budget))
                        .collect::<Result<Vec<_>, _>>()?,
                ),
            });
        }
        entries.push(TreeEntry {
            field: None,
            provenance_item: None,
            value: word_tree_value(word, source, options, leaf_budget)?,
        });
        Ok(TreeValue::Node(TreeNode {
            constructor: "Emphasized",
            provenance_node: None,
            entries,
        }))
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn word_tree_value(
    word: &Word,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
) -> Result<TreeValue, OutputError> {
    word_tree_value_with_provenance(word, source, options, leaf_budget, None)
}

#[requires(true)]
#[ensures(true)]
fn word_tree_value_with_provenance(
    word: &Word,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    provenance: Option<(
        &mut provenance::TreeProvenanceTable,
        provenance::ProvenanceSlot,
    )>,
) -> Result<TreeValue, OutputError> {
    morphology_tree_value_with_provenance(
        &WordLike::bare(word.clone()),
        source,
        options,
        leaf_budget,
        provenance,
    )
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn morphology_tree_value(
    word_like: &WordLike,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
) -> Result<TreeValue, OutputError> {
    morphology_tree_value_with_provenance(word_like, source, options, leaf_budget, None)
}

#[requires(true)]
#[ensures(true)]
fn morphology_tree_value_with_provenance(
    word_like: &WordLike,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    provenance: Option<(
        &mut provenance::TreeProvenanceTable,
        provenance::ProvenanceSlot,
    )>,
) -> Result<TreeValue, OutputError> {
    let mut visitor =
        MorphologyTreeBuilder::new_with_provenance(source, options, leaf_budget, provenance);
    let _ = word_like.try_visit_in_order(&mut visitor);
    visitor.finish()
}

#[requires(true)]
#[ensures(true)]
fn generated_syntax_tree_value_with_provenance(
    tree: &GeneratedTextSyntax,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    provenance: Option<&mut provenance::TreeProvenanceTable>,
) -> Result<TreeValue, OutputError> {
    let mut visitor = SyntaxTreeBuilder::<GeneratedSyntaxRenderModel>::new_with_provenance(
        source,
        options,
        leaf_budget,
        syntax_index,
        provenance,
    );
    let _ = tree.try_visit_in_order(&mut visitor);
    visitor.finish()
}

#[requires(true)]
#[ensures(true)]
fn raw_generated_syntax_tree_value(
    tree: &GeneratedTextSyntax,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
) -> Result<TreeValue, OutputError> {
    let mut visitor = SyntaxTreeBuilder::<RawGeneratedSyntaxRenderModel>::new(
        source,
        options,
        leaf_budget,
        syntax_index,
    );
    let _ = tree.try_visit_in_order(&mut visitor);
    visitor.finish()
}
#[contract_trait]
trait SyntaxRenderModel {
    type Node<'tree>: Copy;
    type Atom<'tree>: Copy;
    type Index<'tree>;

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn raw_constructor_name<'tree>(node: Self::Node<'tree>) -> &'static str;

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn constructor_name<'tree>(node: Self::Node<'tree>) -> &'static str;

    #[requires(true)]
    #[ensures(true)]
    fn syntax_id<'tree>(
        node: Self::Node<'tree>,
        syntax_index: Option<&Self::Index<'tree>>,
    ) -> Option<RawSyntaxNodeId>;

    #[requires(true)]
    #[ensures(true)]
    fn atom_tree_value<'tree>(
        atom: Self::Atom<'tree>,
        source: &str,
        options: TreeRenderOptions,
        leaf_budget: &crate::budget::OutputBudget,
        provenance: Option<(
            &mut provenance::TreeProvenanceTable,
            provenance::ProvenanceSlot,
        )>,
    ) -> Result<TreeValue, OutputError>;

    #[requires(true)]
    #[ensures(true)]
    fn atom_contents<'tree>(atom: Self::Atom<'tree>) -> FieldContents;

    #[requires(true)]
    #[ensures(true)]
    fn atom_end_position<'tree>(atom: Self::Atom<'tree>) -> Option<usize>;

    #[requires(!constructor.is_empty() && !label.is_empty())]
    #[ensures(true)]
    fn chain_link_element_field(constructor: &'static str, label: &'static str) -> bool;
}
#[invariant(true)]
struct GeneratedSyntaxRenderModel;

#[contract_trait]
impl SyntaxRenderModel for GeneratedSyntaxRenderModel {
    type Node<'tree> = GeneratedSyntaxNodeRef<'tree>;
    type Atom<'tree> = GeneratedSyntaxAtomRef<'tree>;
    type Index<'tree> = GeneratedSyntaxIndex<'tree>;

    fn raw_constructor_name<'tree>(node: Self::Node<'tree>) -> &'static str {
        node.constructor_name()
    }

    fn constructor_name<'tree>(node: Self::Node<'tree>) -> &'static str {
        generated_syntax_constructor_name(node.constructor_name())
    }

    fn syntax_id<'tree>(
        node: Self::Node<'tree>,
        syntax_index: Option<&Self::Index<'tree>>,
    ) -> Option<RawSyntaxNodeId> {
        syntax_index.and_then(|index| index.id_of(node))
    }

    fn atom_tree_value<'tree>(
        atom: Self::Atom<'tree>,
        source: &str,
        options: TreeRenderOptions,
        leaf_budget: &crate::budget::OutputBudget,
        provenance: Option<(
            &mut provenance::TreeProvenanceTable,
            provenance::ProvenanceSlot,
        )>,
    ) -> Result<TreeValue, OutputError> {
        let GeneratedSyntaxAtomRef::Token(word) = atom;
        with_indicators_tree_value_with_provenance(
            word.as_indicators(),
            source,
            options,
            leaf_budget,
            provenance,
        )
    }

    fn atom_contents<'tree>(atom: Self::Atom<'tree>) -> FieldContents {
        match atom {
            GeneratedSyntaxAtomRef::Token(_) => FieldContents::TerminalWords,
        }
    }

    fn atom_end_position<'tree>(atom: Self::Atom<'tree>) -> Option<usize> {
        match atom {
            GeneratedSyntaxAtomRef::Token(token) => token_end_position(token),
        }
    }

    fn chain_link_element_field(constructor: &'static str, label: &'static str) -> bool {
        generated_model::GENERATED_MODEL_CHAIN_LINK_TREE_ELEMENT_FIELDS
            .iter()
            .any(|(link_constructor, element_label)| {
                *link_constructor == constructor && *element_label == label
            })
    }
}

#[requires(!constructor.is_empty())]
#[ensures(!ret.is_empty())]
fn generated_syntax_constructor_name(constructor: &'static str) -> &'static str {
    let constructor = constructor.strip_suffix("Syntax").unwrap_or(constructor);
    match constructor {
        "Regular" => "TextSyntax",
        "Paragraph" | "NihoParagraph" => "ParagraphSyntax",
        "FollowingParagraphStatement" | "IParagraphStatement" | "InitialParagraphStatement" => {
            "ParagraphStatementSyntax"
        }
        "PrenexFragment" => "Prenex",
        "EkConnective" | "JehiConnective" => "Afterthought",
        "JekConnective" | "ParagraphJekConnective" => "Selbri",
        "GihekConnective" => "BridiTail",
        "ExpNaJoiConnective"
        | "ExpParagraphNaJoiConnective"
        | "JoiConnective"
        | "ParagraphJoiConnective"
        | "VuhuNonlogicalConnective" => "NonLogical",
        "ClosedIntervalConnective"
        | "ExpSentenceClosedIntervalConnective"
        | "ExpSentenceSimpleIntervalConnective"
        | "ParagraphClosedIntervalConnective"
        | "ParagraphSimpleIntervalConnective"
        | "SimpleIntervalConnective" => "Interval",
        "GaForethoughtConnective" | "GikConnective" | "GuhekConnective" => "Forethought",
        constructor => constructor,
    }
}

#[invariant(true)]
struct RawGeneratedSyntaxRenderModel;

#[contract_trait]
impl SyntaxRenderModel for RawGeneratedSyntaxRenderModel {
    type Node<'tree> = GeneratedSyntaxNodeRef<'tree>;
    type Atom<'tree> = GeneratedSyntaxAtomRef<'tree>;
    type Index<'tree> = GeneratedSyntaxIndex<'tree>;

    fn raw_constructor_name<'tree>(node: Self::Node<'tree>) -> &'static str {
        node.constructor_name()
    }

    fn constructor_name<'tree>(node: Self::Node<'tree>) -> &'static str {
        node.constructor_name()
    }

    fn syntax_id<'tree>(
        node: Self::Node<'tree>,
        syntax_index: Option<&Self::Index<'tree>>,
    ) -> Option<RawSyntaxNodeId> {
        syntax_index.and_then(|index| index.id_of(node))
    }

    fn atom_tree_value<'tree>(
        atom: Self::Atom<'tree>,
        source: &str,
        options: TreeRenderOptions,
        leaf_budget: &crate::budget::OutputBudget,
        provenance: Option<(
            &mut provenance::TreeProvenanceTable,
            provenance::ProvenanceSlot,
        )>,
    ) -> Result<TreeValue, OutputError> {
        GeneratedSyntaxRenderModel::atom_tree_value(atom, source, options, leaf_budget, provenance)
    }

    fn atom_contents<'tree>(atom: Self::Atom<'tree>) -> FieldContents {
        GeneratedSyntaxRenderModel::atom_contents(atom)
    }

    fn atom_end_position<'tree>(atom: Self::Atom<'tree>) -> Option<usize> {
        GeneratedSyntaxRenderModel::atom_end_position(atom)
    }

    fn chain_link_element_field(_constructor: &'static str, _label: &'static str) -> bool {
        false
    }
}

#[invariant(true)]
struct RecoveredSyntaxRenderModel;

#[contract_trait]
impl SyntaxRenderModel for RecoveredSyntaxRenderModel {
    type Node<'tree> = RecoveredSyntaxNodeRef<'tree>;
    type Atom<'tree> = RecoveredSyntaxAtomRef<'tree>;
    type Index<'tree> = ();

    fn raw_constructor_name<'tree>(node: Self::Node<'tree>) -> &'static str {
        node.constructor_name()
    }

    fn constructor_name<'tree>(node: Self::Node<'tree>) -> &'static str {
        generated_syntax_constructor_name(node.constructor_name())
    }

    fn syntax_id<'tree>(
        _node: Self::Node<'tree>,
        _syntax_index: Option<&Self::Index<'tree>>,
    ) -> Option<RawSyntaxNodeId> {
        None
    }

    fn atom_tree_value<'tree>(
        atom: Self::Atom<'tree>,
        source: &str,
        options: TreeRenderOptions,
        leaf_budget: &crate::budget::OutputBudget,
        provenance: Option<(
            &mut provenance::TreeProvenanceTable,
            provenance::ProvenanceSlot,
        )>,
    ) -> Result<TreeValue, OutputError> {
        let RecoveredSyntaxAtomRef::Token(token) = atom;
        with_indicators_tree_value_with_provenance(
            token.as_indicators(),
            source,
            options,
            leaf_budget,
            provenance,
        )
    }

    fn atom_contents<'tree>(atom: Self::Atom<'tree>) -> FieldContents {
        match atom {
            RecoveredSyntaxAtomRef::Token(_) => FieldContents::TerminalWords,
        }
    }

    fn atom_end_position<'tree>(atom: Self::Atom<'tree>) -> Option<usize> {
        let RecoveredSyntaxAtomRef::Token(token) = atom;
        token
            .source_spans()
            .into_iter()
            .last()
            .map(|span| span.char_end)
    }

    fn chain_link_element_field(constructor: &'static str, label: &'static str) -> bool {
        generated_model::GENERATED_MODEL_CHAIN_LINK_TREE_ELEMENT_FIELDS
            .iter()
            .any(|(link_constructor, element_label)| {
                *link_constructor == constructor && *element_label == label
            })
    }
}

#[requires(true)]
#[ensures(true)]
fn token_end_position(token: &Token) -> Option<usize> {
    token
        .source_spans()
        .into_iter()
        .last()
        .map(|span| span.char_end)
}

#[invariant(::Direct { value, .. } => !matches!(value, TreeValue::Collection(items) if items.is_empty()))]
#[invariant(::Nested { entry } => entry.field.is_some())]
#[derive(Debug, Clone, PartialEq, Eq)]
enum FieldFrameItem {
    Direct {
        value: TreeValue,
        provenance_item: Option<provenance::ProvenanceItemId>,
    },
    Nested {
        entry: TreeEntry,
    },
}

#[invariant(::FieldPrefix { prefix_index } => *prefix_index < (u32::MAX as usize))]
#[invariant(::NodeTrailing { trailing_index } => *trailing_index < (u32::MAX as usize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingErrorOrigin {
    FieldPrefix { prefix_index: usize },
    NodeTrailing { trailing_index: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(::Node => true)]
#[invariant(::Field => true)]
#[invariant(::Collection => true)]
#[invariant(::Chain => true)]
enum SyntaxFrame {
    Node {
        raw_constructor: &'static str,
        constructor: &'static str,
        syntax_id: Option<RawSyntaxNodeId>,
        provenance_node: Option<provenance::ProvenanceNodeId>,
        entries: Vec<TreeEntry>,
    },
    Field {
        field: FieldRef,
        is_free_modifiers: bool,
        contents: FieldContents,
        items: Vec<FieldFrameItem>,
    },
    Collection {
        items: Vec<TreeValue>,
        next_sequence_index: usize,
    },
    Chain {
        items: Vec<(TreeValue, Option<provenance::ProvenanceItemId>)>,
        next_sequence_index: usize,
    },
}

#[invariant(true)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldContents {
    // Empty fields and fields with only recovery errors or scalar data.
    NoWordsOrNodes,
    TerminalWords,
    Syntax,
}

impl FieldContents {
    #[requires(true)]
    #[ensures(*self == if child == Self::NoWordsOrNodes || old(*self) == Self::Syntax {
        old(*self)
    } else {
        child
    })]
    fn observe(&mut self, child: Self) {
        if child != Self::NoWordsOrNodes && *self != Self::Syntax {
            *self = child;
        }
    }
}

#[invariant(true)]
struct SyntaxTreeBuilder<'source, 'index, 'tree, M: SyntaxRenderModel> {
    source: &'source str,
    options: TreeRenderOptions,
    leaf_budget: crate::budget::OutputBudget,
    syntax_index: Option<&'index M::Index<'tree>>,
    recovery_errors: Option<&'index [SyntaxError]>,
    provenance: Option<&'index mut provenance::TreeProvenanceTable>,
    pending_error_origin: Option<PendingErrorOrigin>,
    stack: Vec<SyntaxFrame>,
    last_position: Option<usize>,
    root: Option<TreeValue>,
    render_error: Option<OutputError>,
    recovery_projection: RecoveryProjection,
    _model: std::marker::PhantomData<M>,
}

impl<'source, 'index, 'tree, M> SyntaxTreeBuilder<'source, 'index, 'tree, M>
where
    M: SyntaxRenderModel,
{
    #[requires(true)]
    #[ensures(std::ptr::eq(ret.source, source))]
    fn new(
        source: &'source str,
        options: TreeRenderOptions,
        leaf_budget: &crate::budget::OutputBudget,
        syntax_index: Option<&'index M::Index<'tree>>,
    ) -> Self {
        Self::new_with_provenance(source, options, leaf_budget, syntax_index, None)
    }

    #[requires(true)]
    #[ensures(std::ptr::eq(ret.source, source))]
    fn new_with_provenance(
        source: &'source str,
        options: TreeRenderOptions,
        leaf_budget: &crate::budget::OutputBudget,
        syntax_index: Option<&'index M::Index<'tree>>,
        provenance: Option<&'index mut provenance::TreeProvenanceTable>,
    ) -> Self {
        Self {
            source,
            options,
            leaf_budget: leaf_budget.clone(),
            syntax_index,
            recovery_errors: None,
            provenance,
            pending_error_origin: None,
            stack: Vec::new(),
            last_position: None,
            root: None,
            render_error: None,
            recovery_projection: RecoveryProjection::default(),
            _model: std::marker::PhantomData,
        }
    }

    #[requires(true)]
    #[ensures(std::ptr::eq(ret.source, source))]
    fn new_recovered_with_provenance(
        source: &'source str,
        options: TreeRenderOptions,
        leaf_budget: &crate::budget::OutputBudget,
        recovery_errors: &'index [SyntaxError],
        provenance: Option<&'index mut provenance::TreeProvenanceTable>,
    ) -> Self {
        Self {
            source,
            options,
            leaf_budget: leaf_budget.clone(),
            syntax_index: None,
            recovery_errors: Some(recovery_errors),
            provenance,
            pending_error_origin: None,
            stack: Vec::new(),
            last_position: None,
            root: None,
            render_error: None,
            recovery_projection: RecoveryProjection::default(),
            _model: std::marker::PhantomData,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn finish(self) -> Result<TreeValue, OutputError> {
        if let Some(error) = self.render_error {
            return Err(error);
        }
        Ok(self.root.expect("syntax tree walk produced a root"))
    }

    #[requires(self.recovery_errors.is_some())]
    #[ensures(true)]
    #[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    fn finish_recovered(self) -> Result<TreeValue, OutputError> {
        if let Some(error) = self.render_error {
            return Err(error);
        }
        self.root.ok_or_else(|| {
            OutputError::Recovery("recovered syntax tree walk produced no root".to_owned())
        })
    }

    #[requires(true)]
    #[ensures(ret == self.recovery_errors.is_some_and(|errors| !errors.is_empty()))]
    fn has_recovery_errors(&self) -> bool {
        self.recovery_errors
            .is_some_and(|errors| !errors.is_empty())
    }

    #[requires(true)]
    #[ensures(true)]
    fn current_provenance_slot(&self, is_elided: bool) -> Option<provenance::ProvenanceSlot> {
        self.provenance.as_ref()?;
        if let Some(origin) = self.pending_error_origin
            && let data!(PendingErrorOrigin::NodeTrailing { trailing_index }) = origin.as_data()
        {
            for frame in self.stack.iter().rev() {
                if let SyntaxFrame::Node {
                    raw_constructor,
                    provenance_node: Some(owner_node),
                    ..
                } = frame
                {
                    return Some(new!(provenance::ProvenanceSlot::SyntaxNodeTrailing {
                        owner_node: *owner_node,
                        raw_constructor: *raw_constructor,
                        trailing_index: *trailing_index,
                    }));
                }
            }
            return None;
        }

        let mut sequence_index = None;
        let mut iter = self.stack.iter().rev();
        while let Some(frame) = iter.next() {
            match frame {
                SyntaxFrame::Collection {
                    next_sequence_index,
                    ..
                }
                | SyntaxFrame::Chain {
                    next_sequence_index,
                    ..
                } => {
                    if sequence_index.is_none() {
                        sequence_index = Some(*next_sequence_index);
                    }
                }
                SyntaxFrame::Field {
                    field,
                    is_free_modifiers: true,
                    ..
                } => {
                    let modifier_index = sequence_index;
                    let mut outer_sequence_index = None;
                    let mut outer_field = None;
                    for ancestor in iter {
                        match ancestor {
                            SyntaxFrame::Collection {
                                next_sequence_index,
                                ..
                            }
                            | SyntaxFrame::Chain {
                                next_sequence_index,
                                ..
                            } if outer_field.is_none() && outer_sequence_index.is_none() => {
                                outer_sequence_index = Some(next_sequence_index.saturating_sub(1));
                            }
                            SyntaxFrame::Field {
                                field: candidate,
                                is_free_modifiers: false,
                                ..
                            } if outer_field.is_none() => {
                                outer_field = Some(*candidate);
                            }
                            SyntaxFrame::Node {
                                raw_constructor,
                                provenance_node: Some(owner_node),
                                ..
                            } => {
                                let outer = outer_field.unwrap_or(*field);
                                return Some(new!(
                                    provenance::ProvenanceSlot::SyntaxFreeModifiers {
                                        owner_node: *owner_node,
                                        raw_constructor: *raw_constructor,
                                        field_index: outer.index,
                                        field_name: outer.name,
                                        primary: outer.primary,
                                        sequence_index: outer_sequence_index,
                                        modifier_index,
                                    }
                                ));
                            }
                            _ => {}
                        }
                    }
                    return None;
                }
                SyntaxFrame::Field {
                    field,
                    is_free_modifiers: false,
                    ..
                } => {
                    for ancestor in iter {
                        if let SyntaxFrame::Node {
                            raw_constructor,
                            provenance_node: Some(owner_node),
                            ..
                        } = ancestor
                        {
                            if let Some(origin) = self.pending_error_origin
                                && let data!(PendingErrorOrigin::FieldPrefix { prefix_index }) =
                                    origin.as_data()
                            {
                                return Some(new!(provenance::ProvenanceSlot::SyntaxFieldPrefix {
                                    owner_node: *owner_node,
                                    raw_constructor: *raw_constructor,
                                    field_index: field.index,
                                    field_name: field.name,
                                    primary: field.primary,
                                    prefix_index: *prefix_index,
                                }));
                            }
                            if is_elided {
                                return Some(new!(provenance::ProvenanceSlot::SyntaxFieldElided {
                                    owner_node: *owner_node,
                                    raw_constructor: *raw_constructor,
                                    field_index: field.index,
                                    field_name: field.name,
                                    primary: field.primary,
                                }));
                            }
                            return Some(new!(provenance::ProvenanceSlot::SyntaxFieldPayload {
                                owner_node: *owner_node,
                                raw_constructor: *raw_constructor,
                                field_index: field.index,
                                field_name: field.name,
                                primary: field.primary,
                                sequence_index,
                            }));
                        }
                    }
                    return None;
                }
                SyntaxFrame::Node { .. } => return None,
            }
        }
        None
    }

    #[requires(true)]
    #[ensures(true)]
    fn allocate_item_for_slot(
        &mut self,
        slot: Option<provenance::ProvenanceSlot>,
    ) -> Option<provenance::ProvenanceItemId> {
        let slot = slot?;
        self.provenance
            .as_deref_mut()
            .map(|table| table.push_item(slot))
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_value_with_item(
        &mut self,
        value: TreeValue,
        provenance_item: Option<provenance::ProvenanceItemId>,
    ) {
        if matches!(&value, TreeValue::Collection(items) if items.is_empty()) {
            return;
        }
        match self.stack.last_mut() {
            Some(SyntaxFrame::Field { items, .. }) => {
                items.push(new!(FieldFrameItem::Direct {
                    value,
                    provenance_item,
                }));
            }
            Some(SyntaxFrame::Collection {
                items,
                next_sequence_index,
            }) => {
                items.push(value);
                *next_sequence_index += 1;
            }
            Some(SyntaxFrame::Chain {
                items,
                next_sequence_index,
            }) => {
                items.push((value, provenance_item));
                *next_sequence_index += 1;
            }
            Some(SyntaxFrame::Node { entries, .. }) => entries.push(TreeEntry {
                field: None,
                provenance_item,
                value,
            }),
            None => self.root = Some(value),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_value(&mut self, value: TreeValue) {
        if self.render_error.is_some() {
            return;
        }
        let slot = self.current_provenance_slot(false);
        let item = self.allocate_item_for_slot(slot);
        self.push_value_with_item(value, item);
    }

    #[requires(true)]
    #[ensures(true)]
    fn flush_open_collections_above(&mut self, target_idx: usize) {
        let mut idx = self.stack.len();
        while idx > target_idx + 1 {
            idx -= 1;
            let flushed = match &mut self.stack[idx] {
                SyntaxFrame::Collection { items, .. } if !items.is_empty() => {
                    Some(TreeValue::Collection(std::mem::take(items)))
                }
                _ => None,
            };
            let Some(flushed) = flushed else {
                continue;
            };
            if idx - 1 > target_idx {
                if let SyntaxFrame::Collection { items, .. } = &mut self.stack[idx - 1] {
                    items.push(flushed);
                }
            } else {
                let slot = self.field_frame_payload_slot(target_idx);
                let item = self.allocate_item_for_slot(slot);
                if let SyntaxFrame::Field { items, .. } = &mut self.stack[target_idx] {
                    items.push(new!(FieldFrameItem::Direct {
                        value: flushed,
                        provenance_item: item,
                    }));
                }
            }
        }
    }

    #[requires(field_idx < self.stack.len())]
    #[ensures(true)]
    fn field_frame_payload_slot(&self, field_idx: usize) -> Option<provenance::ProvenanceSlot> {
        self.provenance.as_ref()?;
        let SyntaxFrame::Field {
            field,
            is_free_modifiers,
            ..
        } = &self.stack[field_idx]
        else {
            return None;
        };
        let field = *field;
        let is_free_modifiers = *is_free_modifiers;
        let mut outer_field = None;
        let mut outer_sequence_index = None;
        for ancestor in self.stack[..field_idx].iter().rev() {
            match ancestor {
                SyntaxFrame::Collection {
                    next_sequence_index,
                    ..
                }
                | SyntaxFrame::Chain {
                    next_sequence_index,
                    ..
                } if is_free_modifiers
                    && outer_field.is_none()
                    && outer_sequence_index.is_none() =>
                {
                    outer_sequence_index = Some(next_sequence_index.saturating_sub(1));
                }
                SyntaxFrame::Field {
                    field: candidate,
                    is_free_modifiers: false,
                    ..
                } if is_free_modifiers && outer_field.is_none() => {
                    outer_field = Some(*candidate);
                }
                SyntaxFrame::Node {
                    raw_constructor,
                    provenance_node: Some(owner_node),
                    ..
                } => {
                    return Some(if is_free_modifiers {
                        let outer = outer_field.unwrap_or(field);
                        new!(provenance::ProvenanceSlot::SyntaxFreeModifiers {
                            owner_node: *owner_node,
                            raw_constructor: *raw_constructor,
                            field_index: outer.index,
                            field_name: outer.name,
                            primary: outer.primary,
                            sequence_index: outer_sequence_index,
                            modifier_index: None,
                        })
                    } else {
                        new!(provenance::ProvenanceSlot::SyntaxFieldPayload {
                            owner_node: *owner_node,
                            raw_constructor: *raw_constructor,
                            field_index: field.index,
                            field_name: field.name,
                            primary: field.primary,
                            sequence_index: None,
                        })
                    });
                }
                _ => {}
            }
        }
        None
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_labelled_entry_to_nearest_node(
        &mut self,
        field: TreeField,
        value: TreeValue,
        provenance_item: Option<provenance::ProvenanceItemId>,
    ) {
        let Some(target_idx) = self.stack.iter().rposition(|frame| {
            matches!(frame, SyntaxFrame::Field { .. } | SyntaxFrame::Node { .. })
        }) else {
            panic!("syntax tree labelled field has no containing node");
        };
        if matches!(self.stack[target_idx], SyntaxFrame::Field { .. }) {
            self.flush_open_collections_above(target_idx);
        }
        match &mut self.stack[target_idx] {
            SyntaxFrame::Field { items, .. } => {
                items.push(new!(FieldFrameItem::Nested {
                    entry: TreeEntry {
                        field: Some(field),
                        provenance_item,
                        value,
                    },
                }));
            }
            SyntaxFrame::Node { entries, .. } => {
                entries.push(TreeEntry {
                    field: Some(field),
                    provenance_item,
                    value,
                });
            }
            SyntaxFrame::Collection { .. } | SyntaxFrame::Chain { .. } => {
                unreachable!("target_idx selected Field or Node")
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_values_in_order(
        &mut self,
        values: Vec<(TreeValue, Option<provenance::ProvenanceItemId>)>,
    ) {
        for (value, prov_item) in values {
            match value {
                TreeValue::Collection(items) => {
                    for value in items {
                        self.push_value_with_item(value, prov_item);
                    }
                }
                TreeValue::Syntax { syntax_ids, value } => match *value {
                    TreeValue::Collection(items) => {
                        for value in items {
                            self.push_value_with_item(
                                syntax_value(syntax_ids.clone(), value),
                                prov_item,
                            );
                        }
                    }
                    value => self.push_value_with_item(syntax_value(syntax_ids, value), prov_item),
                },
                value => self.push_value_with_item(value, prov_item),
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_labelled_field_value(
        &mut self,
        field: TreeField,
        values: Vec<(TreeValue, Option<provenance::ProvenanceItemId>)>,
        fallback_item: Option<provenance::ProvenanceItemId>,
    ) {
        if values.is_empty() {
            return;
        }
        let first_item = values[0].1.or(fallback_item);
        let value = if values.len() == 1 {
            values.into_iter().next().expect("length checked").0
        } else {
            TreeValue::Collection(values.into_iter().map(|(val, _)| val).collect())
        };
        self.push_labelled_entry_to_nearest_node(field, value, first_item);
    }

    // Collections keep their field's child type. A nested node or modifier
    // field owns its own visits. Recovery errors do not establish a child type.
    #[requires(true)]
    #[ensures(true)]
    fn observe_field_child(&mut self, child: FieldContents) {
        if let Some(SyntaxFrame::Field { contents, .. }) = self
            .stack
            .iter_mut()
            .rev()
            .find(|frame| !matches!(frame, SyntaxFrame::Collection { .. }))
        {
            contents.observe(child);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn emit_recovered_error<E: RecoveryItemState + Serialize>(&mut self, item: &'tree E) {
        if self.render_error.is_some() {
            return;
        }
        let Some(errors) = self.recovery_errors else {
            return;
        };
        if !self.recovery_projection.include(item) {
            return;
        }
        match crate::recovered::syntax_recovery_item(
            item,
            errors,
            self.source,
            &self.leaf_budget,
            crate::recovered::LeafEncoding::JsonString,
        ) {
            Ok(rendered) => {
                let slot = self.current_provenance_slot(false);
                let origin = match self.pending_error_origin.as_ref().map(|o| o.as_data()) {
                    Some(data!(PendingErrorOrigin::FieldPrefix { .. })) => {
                        provenance::ProvenanceErrorOrigin::FieldPrefix
                    }
                    Some(data!(PendingErrorOrigin::NodeTrailing { .. })) => {
                        provenance::ProvenanceErrorOrigin::NodeTrailing
                    }
                    None => provenance::ProvenanceErrorOrigin::Payload,
                };
                let span = Some((rendered.span.char_start, rendered.span.char_end));
                let leaf_id =
                    if let (Some(table), Some(slot)) = (self.provenance.as_deref_mut(), slot) {
                        Some(table.push_leaf(
                            slot,
                            new!(provenance::ProvenanceLeafKind::Error {
                                error_index: rendered.error_index,
                                origin,
                                text: rendered.text.as_str().to_owned(),
                                intrinsic_span: span,
                            }),
                        ))
                    } else {
                        None
                    };
                let prov_item = self.allocate_item_for_slot(slot);
                #[cfg(test)]
                crate::measurement::error_copy();
                self.push_value_with_item(
                    TreeValue::Error {
                        error: new!(RecoveryTreeError {
                            text: rendered.text.clone(),
                            span,
                            error_index: rendered.error_index,
                            diagnostic_count: rendered.diagnostic_count,
                            diagnostic_code: rendered.diagnostic_code.clone(),
                            expected: rendered.expected.clone(),
                        }),
                        provenance_leaf: leaf_id,
                    },
                    prov_item,
                );
            }
            Err(error) => self.render_error = Some(error),
        }
    }
}

impl<'source, 'index, 'tree, M> TreeVisitor<'tree> for SyntaxTreeBuilder<'source, 'index, 'tree, M>
where
    M: SyntaxRenderModel,
    M::Node<'tree>: jbotci_tree::TreeModelNode,
{
    type Node = M::Node<'tree>;
    type Atom = M::Atom<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn visit_status(&self) -> std::ops::ControlFlow<(), ()> {
        if self.render_error.is_some() {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        let raw_constructor = M::raw_constructor_name(node);
        let constructor = syntax_constructor_name(M::constructor_name(node));
        let enclosing_slot = self.current_provenance_slot(false);
        let provenance_node = self.provenance.as_deref_mut().map(|table| {
            let parent = enclosing_slot.as_ref().map(|slot| slot.owner_node());
            table.push_node(
                parent,
                enclosing_slot,
                new!(provenance::ProvenanceNodeKind::Syntax {
                    raw_constructor,
                    display_constructor: constructor,
                }),
            )
        });
        self.stack.push(SyntaxFrame::Node {
            raw_constructor,
            constructor,
            syntax_id: M::syntax_id(node, self.syntax_index),
            provenance_node,
            entries: Vec::new(),
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn should_descend(&mut self, _node: Self::Node) -> bool {
        self.render_error.is_none()
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, _node: Self::Node) {
        let Some(SyntaxFrame::Node {
            raw_constructor: _,
            constructor,
            syntax_id,
            provenance_node,
            entries,
        }) = self.stack.pop()
        else {
            panic!("syntax tree walker exited a node without entering it");
        };
        if self.render_error.is_some() {
            self.push_value(TreeValue::Text(AccountedString::default()));
            return;
        }
        let value = TreeValue::Node(TreeNode {
            constructor,
            provenance_node,
            entries,
        });
        self.observe_field_child(FieldContents::Syntax);
        self.push_value(match syntax_id {
            Some(id) => syntax_value(vec![id], value),
            None => value,
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, field: FieldRef) {
        let is_free_modifiers = !matches!(self.stack.last(), Some(SyntaxFrame::Node { .. }));
        self.stack.push(SyntaxFrame::Field {
            field,
            is_free_modifiers,
            contents: FieldContents::NoWordsOrNodes,
            items: Vec::new(),
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, _field: FieldRef) {
        let field_slot = self.field_frame_payload_slot(
            self.stack
                .len()
                .checked_sub(1)
                .expect("exiting entered field"),
        );
        let Some(SyntaxFrame::Field {
            field,
            is_free_modifiers: _,
            contents,
            items,
        }) = self.stack.pop()
        else {
            panic!("syntax tree walker exited a field without entering it");
        };
        if items.is_empty() {
            return;
        }
        let label = TreeField::from_visit(field, contents);
        let fallback_item = self.allocate_item_for_slot(field_slot);
        let mut direct_run = Vec::new();
        for item in items {
            match item.into_data() {
                data!(FieldFrameItem::Direct {
                    value,
                    provenance_item,
                }) => {
                    direct_run.push((value, provenance_item.or(fallback_item)));
                }
                data!(FieldFrameItem::Nested { entry }) => {
                    if !direct_run.is_empty() {
                        let run = std::mem::take(&mut direct_run);
                        if let Some(tree_field) = label {
                            self.push_labelled_field_value(tree_field, run, fallback_item);
                        } else {
                            self.push_values_in_order(run);
                        }
                    }
                    match entry.field {
                        Some(entry_field) => self.push_labelled_entry_to_nearest_node(
                            entry_field,
                            entry.value,
                            entry.provenance_item,
                        ),
                        None => self.push_value_with_item(entry.value, entry.provenance_item),
                    }
                }
            }
        }
        if !direct_run.is_empty() {
            if let Some(tree_field) = label {
                self.push_labelled_field_value(tree_field, direct_run, fallback_item);
            } else {
                self.push_values_in_order(direct_run);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence(&mut self) {
        self.stack.push(SyntaxFrame::Collection {
            items: Vec::new(),
            next_sequence_index: 0,
        });
    }

    #[requires(matches!(self.stack.last(), Some(SyntaxFrame::Collection { .. })))]
    #[ensures(true)]
    fn exit_sequence(&mut self) {
        let Some(SyntaxFrame::Collection {
            items,
            next_sequence_index: _,
        }) = self.stack.pop()
        else {
            panic!("syntax tree walker exited a collection without entering it");
        };
        if !items.is_empty() {
            self.push_value(TreeValue::Collection(items));
        }
    }

    #[requires(true)]
    #[ensures(matches!(self.stack.last(), Some(SyntaxFrame::Chain { .. })))]
    fn enter_chain(&mut self) {
        self.stack.push(SyntaxFrame::Chain {
            items: Vec::new(),
            next_sequence_index: 0,
        });
    }

    #[requires(matches!(self.stack.last(), Some(SyntaxFrame::Chain { .. })))]
    #[ensures(true)]
    fn exit_chain(&mut self) {
        let Some(SyntaxFrame::Chain {
            items,
            next_sequence_index: _,
        }) = self.stack.pop()
        else {
            panic!("syntax tree walker exited a chain without entering it");
        };
        let parts = flatten_chain_tree_items::<M>(items, self.provenance.as_deref_mut());
        if parts.is_empty() {
            return;
        }
        self.observe_field_child(FieldContents::Syntax);
        let parent_is_unlabelled_field = matches!(
            self.stack.last(),
            Some(SyntaxFrame::Field { field, .. }) if field.name.filter(|_| !field.primary).is_none()
        );
        if parent_is_unlabelled_field {
            for (part, prov_item) in parts {
                self.push_value_with_item(part, prov_item);
            }
        } else {
            let first_item = parts[0].1;
            let values = parts.into_iter().map(|(val, _)| val).collect();
            self.push_value_with_item(TreeValue::Collection(values), first_item);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        if self.render_error.is_some() {
            return;
        }
        if self.options.show_elided && !self.has_recovery_errors() {
            self.last_position = M::atom_end_position(atom);
        }
        self.recovery_projection.separate();
        let slot = self.current_provenance_slot(false);
        let prov_item = self.allocate_item_for_slot(slot);
        let atom_prov = match (self.provenance.as_deref_mut(), slot) {
            (Some(table), Some(slot)) => Some((table, slot)),
            _ => None,
        };
        match M::atom_tree_value(
            atom,
            self.source,
            self.options,
            &self.leaf_budget,
            atom_prov,
        ) {
            Ok(value) => {
                self.observe_field_child(M::atom_contents(atom));
                self.push_value_with_item(value, prov_item);
            }
            Err(error) => {
                self.render_error = Some(error);
                self.push_value(TreeValue::Text(AccountedString::default()));
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_absent_optional_field(&mut self, field: FieldRef) {
        if self.render_error.is_some() || !self.options.show_elided {
            return;
        }
        let Some(supplied) = supplied_terminator(field) else {
            return;
        };
        let span = if self.has_recovery_errors() {
            None
        } else {
            let Some(end) = self.last_position else {
                return;
            };
            Some((end, end))
        };
        self.recovery_projection.separate();
        self.observe_field_child(FieldContents::TerminalWords);
        let slot = self.current_provenance_slot(true);
        let text = supplied.text(self.options.orthography, self.options.phonemes);
        let leaf_id = if let (Some(table), Some(slot)) = (self.provenance.as_deref_mut(), slot) {
            Some(table.push_leaf(
                slot,
                new!(provenance::ProvenanceLeafKind::Elided {
                    cmavo: supplied.cmavo,
                    rendered_phonemes: text.clone(),
                }),
            ))
        } else {
            None
        };
        let prov_item = self.allocate_item_for_slot(slot);
        if let Err(error) = self.leaf_budget.charge(text.len()) {
            self.render_error = Some(OutputError::Limit { limit: error.limit });
            return;
        }
        self.push_value_with_item(
            TreeValue::Word {
                constructor: "Cmavo",
                phonemes: text,
                span,
                elided: true,
                provenance_leaf: leaf_id,
            },
            prov_item,
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_field_prefix_error(
        &mut self,
        index: usize,
        item: &'tree <M::Node<'tree> as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        self.pending_error_origin = Some(new!(PendingErrorOrigin::FieldPrefix {
            prefix_index: index,
        }));
        self.emit_recovered_error(item);
        self.pending_error_origin = None;
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_node_trailing_error(
        &mut self,
        index: usize,
        item: &'tree <M::Node<'tree> as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        self.pending_error_origin = Some(new!(PendingErrorOrigin::NodeTrailing {
            trailing_index: index,
        }));
        self.emit_recovered_error(item);
        self.pending_error_origin = None;
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error(
        &mut self,
        item: &'tree <M::Node<'tree> as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        self.emit_recovered_error(item);
    }
}

#[requires(true)]
#[ensures(true)]
fn flatten_chain_tree_items<M>(
    items: Vec<(TreeValue, Option<provenance::ProvenanceItemId>)>,
    mut provenance: Option<&mut provenance::TreeProvenanceTable>,
) -> Vec<(TreeValue, Option<provenance::ProvenanceItemId>)>
where
    M: SyntaxRenderModel,
{
    let mut flattened = Vec::new();
    for (item, outer_item) in items {
        flattened.extend(split_chain_link_tree_value_with_provenance::<M>(
            item,
            outer_item,
            provenance.as_deref_mut(),
        ));
    }
    flattened
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn split_chain_link_tree_value_with_provenance<M>(
    value: TreeValue,
    outer_item: Option<provenance::ProvenanceItemId>,
    provenance: Option<&mut provenance::TreeProvenanceTable>,
) -> Vec<(TreeValue, Option<provenance::ProvenanceItemId>)>
where
    M: SyntaxRenderModel,
{
    match value {
        TreeValue::Syntax { syntax_ids, value } => {
            let mut parts =
                split_chain_link_tree_value_with_provenance::<M>(*value, outer_item, provenance);
            if parts.len() == 1 {
                let (value, item) = parts.pop().expect("length checked");
                return vec![(syntax_value(syntax_ids, value), item)];
            }
            if let Some((first_val, _)) = parts.first_mut() {
                let first_value = std::mem::replace(first_val, TreeValue::Collection(Vec::new()));
                *first_val = syntax_value(syntax_ids, first_value);
            }
            parts
        }
        TreeValue::Node(node) => {
            if !node.entries.iter().any(|entry| {
                entry
                    .label()
                    .is_some_and(|label| M::chain_link_element_field(node.constructor, label))
            }) {
                return vec![(TreeValue::Node(node), outer_item)];
            };
            split_chain_link_node_tree_value_with_provenance(
                node,
                outer_item,
                provenance,
                M::chain_link_element_field,
            )
        }
        value => vec![(value, outer_item)],
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(!ret.is_empty())]
fn split_chain_link_node_tree_value(
    node: TreeNode,
    is_element_field: impl Fn(&'static str, &'static str) -> bool,
) -> Vec<TreeValue> {
    split_chain_link_node_tree_value_with_provenance(node, None, None, is_element_field)
        .into_iter()
        .map(|(value, _)| value)
        .collect()
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn split_chain_link_node_tree_value_with_provenance(
    mut node: TreeNode,
    outer_item: Option<provenance::ProvenanceItemId>,
    provenance: Option<&mut provenance::TreeProvenanceTable>,
    is_element_field: impl Fn(&'static str, &'static str) -> bool,
) -> Vec<(TreeValue, Option<provenance::ProvenanceItemId>)> {
    let constructor = node.constructor;
    let provenance_node = node.provenance_node;
    let Some(element_index) = node.entries.iter().position(|entry| {
        entry
            .label()
            .is_some_and(|label| is_element_field(constructor, label))
    }) else {
        return vec![(TreeValue::Node(node), outer_item)];
    };

    let mut prefix = Vec::new();
    let mut suffix = Vec::new();
    let mut element = None;
    let mut element_item = None;
    for (index, entry) in std::mem::take(&mut node.entries).into_iter().enumerate() {
        if index == element_index {
            element = Some(entry.value);
            element_item = entry.provenance_item;
        } else if index < element_index {
            prefix.push(entry);
        } else {
            suffix.push(entry);
        }
    }

    let merged_element_item = match provenance {
        Some(table) => table.merge_collapsed_items(outer_item, element_item),
        None => outer_item.or(element_item),
    };

    let mut parts = Vec::new();
    if !prefix.is_empty() {
        parts.push((
            TreeValue::Node(TreeNode {
                constructor,
                provenance_node,
                entries: prefix,
            }),
            outer_item,
        ));
    }
    parts.push((
        element.expect("element index came from the entries"),
        merged_element_item,
    ));
    if !suffix.is_empty() {
        parts.push((
            TreeValue::Node(TreeNode {
                constructor,
                provenance_node,
                entries: suffix,
            }),
            outer_item,
        ));
    }
    parts
}

/// A word leaf in `orthography`. The renderer builds every leaf in Latin first,
/// so a Latin tree keeps that text without a copy. The writer trace and the
/// provenance table record the returned text, which is what the writer emits.
/// Reference labels use the same text, so a label quotes a word in the
/// orthography of the tree.
#[requires(true)]
#[ensures(true)]
#[expensive_ensures(orthography == LojbanOrthography::Latin -> ret == old(latin.clone()))]
pub(crate) fn word_leaf_in_orthography(
    kind: WordKind,
    latin: String,
    orthography: LojbanOrthography,
) -> String {
    if orthography == LojbanOrthography::Latin {
        latin
    } else {
        render_latin_word_surface_for_orthography(orthography, kind, &latin)
    }
}

#[requires(true)]
#[ensures(!ret.ends_with("Syntax"))]
fn syntax_constructor_name(constructor: &'static str) -> &'static str {
    constructor.strip_suffix("Syntax").unwrap_or(constructor)
}

#[requires(true)]
#[ensures(true)]
fn syntax_value(syntax_ids: Vec<RawSyntaxNodeId>, value: TreeValue) -> TreeValue {
    if syntax_ids.is_empty() {
        return value;
    }
    match value {
        TreeValue::Syntax {
            syntax_ids: mut inner_ids,
            value,
        } => {
            inner_ids.extend(syntax_ids);
            TreeValue::Syntax {
                syntax_ids: inner_ids,
                value,
            }
        }
        value => TreeValue::Syntax {
            syntax_ids,
            value: Box::new(value),
        },
    }
}

#[invariant(true)]
struct CollapseFrame {
    output_field: Option<TreeField>,
    output_provenance_item: Option<provenance::ProvenanceItemId>,
    constructor: Option<&'static str>,
    provenance_node: Option<provenance::ProvenanceNodeId>,
    syntax_ids: Vec<RawSyntaxNodeId>,
    remaining: Vec<TreeEntry>,
    collapsed: Vec<TreeEntry>,
}

#[requires(true)]
#[expensive_ensures((|| {
    let mut pending = vec![&ret];
    while let Some(value) = pending.pop() {
        match value {
            TreeValue::Node(node) => {
                if let [entry] = node.entries.as_slice()
                    && !entry.field.is_some_and(|field| field.terminal_words)
                {
                    return false;
                }
                pending.extend(node.entries.iter().map(|entry| &entry.value));
            }
            TreeValue::Collection(items) => pending.extend(items),
            TreeValue::Syntax { value, .. } => pending.push(value),
            TreeValue::Word { .. }
            | TreeValue::Verbatim { .. }
            | TreeValue::Error { .. }
            | TreeValue::Text(_)
            | TreeValue::Phonemes(_)
            | TreeValue::Span { .. } => {}
        }
    }
    true
})(), "singleton nodes retain terminal fields")]
pub(crate) fn collapse_value(value: TreeValue) -> TreeValue {
    collapse_value_with_provenance(value, None)
}

#[requires(true)]
#[expensive_ensures((|| {
    let mut pending = vec![&ret];
    while let Some(value) = pending.pop() {
        match value {
            TreeValue::Node(node) => {
                if let [entry] = node.entries.as_slice()
                    && !entry.field.is_some_and(|field| field.terminal_words)
                {
                    return false;
                }
                pending.extend(node.entries.iter().map(|entry| &entry.value));
            }
            TreeValue::Collection(items) => pending.extend(items),
            TreeValue::Syntax { value, .. } => pending.push(value),
            TreeValue::Word { .. }
            | TreeValue::Verbatim { .. }
            | TreeValue::Error { .. }
            | TreeValue::Text(_)
            | TreeValue::Phonemes(_)
            | TreeValue::Span { .. } => {}
        }
    }
    true
})(), "singleton nodes retain terminal fields")]
pub(crate) fn collapse_value_with_provenance(
    value: TreeValue,
    mut provenance: Option<&mut provenance::TreeProvenanceTable>,
) -> TreeValue {
    let mut next = Some(TreeEntry {
        field: None,
        provenance_item: None,
        value,
    });
    let mut frames = Vec::<CollapseFrame>::new();
    let mut completed = None;

    loop {
        if let Some(entry) = next.take() {
            match entry.value {
                TreeValue::Node(mut node) => {
                    let mut remaining = std::mem::take(&mut node.entries);
                    remaining.reverse();
                    frames.push(CollapseFrame {
                        output_field: entry.field,
                        output_provenance_item: entry.provenance_item,
                        constructor: Some(node.constructor),
                        provenance_node: node.provenance_node,
                        syntax_ids: Vec::new(),
                        remaining,
                        collapsed: Vec::new(),
                    });
                    continue;
                }
                TreeValue::Collection(items) => {
                    let mut remaining = items
                        .into_iter()
                        .map(|value| TreeEntry {
                            field: None,
                            provenance_item: None,
                            value,
                        })
                        .collect::<Vec<_>>();
                    remaining.reverse();
                    frames.push(CollapseFrame {
                        output_field: entry.field,
                        output_provenance_item: entry.provenance_item,
                        constructor: None,
                        provenance_node: None,
                        syntax_ids: Vec::new(),
                        remaining,
                        collapsed: Vec::new(),
                    });
                    continue;
                }
                TreeValue::Syntax { syntax_ids, value } => {
                    if syntax_ids.is_empty() {
                        next = Some(TreeEntry {
                            field: entry.field,
                            provenance_item: entry.provenance_item,
                            value: *value,
                        });
                    } else {
                        frames.push(CollapseFrame {
                            output_field: entry.field,
                            output_provenance_item: entry.provenance_item,
                            constructor: None,
                            provenance_node: None,
                            syntax_ids,
                            remaining: vec![TreeEntry {
                                field: None,
                                provenance_item: None,
                                value: *value,
                            }],
                            collapsed: Vec::new(),
                        });
                    }
                    continue;
                }
                TreeValue::Word { .. }
                | TreeValue::Verbatim { .. }
                | TreeValue::Error { .. }
                | TreeValue::Text(..)
                | TreeValue::Phonemes(_)
                | TreeValue::Span { .. } => completed = Some(entry),
            }
        }

        if let Some(entry) = completed.take() {
            if let Some(mut parent) = frames.pop() {
                parent.collapsed.push(entry);
                frames.push(parent);
            } else {
                return entry.value;
            }
        }

        let Some(mut frame) = frames.pop() else {
            panic!("tree collapse traversal lost its root frame");
        };
        if let Some(child) = frame.remaining.pop() {
            frames.push(frame);
            next = Some(child);
            continue;
        }

        let mut output_provenance_item = frame.output_provenance_item;
        let value = if let Some(constructor) = frame.constructor {
            let mut entries = frame.collapsed;
            if matches!(entries.as_slice(), [entry] if !entry.field.is_some_and(|field| field.terminal_words))
            {
                let inner = entries.pop().expect("length check guarantees one entry");
                output_provenance_item = match provenance.as_deref_mut() {
                    Some(table) => {
                        table.merge_collapsed_items(output_provenance_item, inner.provenance_item)
                    }
                    None => output_provenance_item.or(inner.provenance_item),
                };
                inner.value
            } else {
                TreeValue::Node(TreeNode {
                    constructor,
                    provenance_node: frame.provenance_node,
                    entries,
                })
            }
        } else if frame.syntax_ids.is_empty() {
            TreeValue::Collection(
                frame
                    .collapsed
                    .into_iter()
                    .map(|entry| entry.value)
                    .collect::<Vec<_>>(),
            )
        } else {
            let inner = frame
                .collapsed
                .pop()
                .expect("syntax collapse frame follows one collapsed child");
            output_provenance_item = match provenance.as_deref_mut() {
                Some(table) => {
                    table.merge_collapsed_items(output_provenance_item, inner.provenance_item)
                }
                None => output_provenance_item.or(inner.provenance_item),
            };
            syntax_value(frame.syntax_ids, inner.value)
        };
        completed = Some(TreeEntry {
            field: frame.output_field,
            provenance_item: output_provenance_item,
            value,
        });
    }
}

#[derive(Debug)]
#[invariant(true)]
struct TreeRenderer<'references> {
    color: bool,
    glyphs: GlyphStyle,
    place_notation: crate::places::PlaceNotation,
    orthography: LojbanOrthography,
    phonemes: PhonemeRenderOptions,
    indent_step: Indentation,
    show_spans: bool,
    references: Option<&'references ReferenceDisplayModel>,
    cancellation: &'references jbotci_interrupt::CancellationToken,
    output: BudgetedWriter,
    writer_trace: Option<&'references mut Vec<provenance::WriterTraceEvent>>,
}

impl TreeRenderer<'_> {
    /// One acquire load. The writer turns it into [`OutputError::Interrupted`].
    #[requires(true)]
    #[ensures(ret.is_ok() || self.cancellation.is_cancelled_uninstrumented())]
    fn stop_if_cancelled(&self) -> std::io::Result<()> {
        if self.cancellation.is_cancelled() {
            Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "computation interrupted",
            ))
        } else {
            Ok(())
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn render_value(
        &mut self,
        value: &TreeValue,
        indent: usize,
        depth: usize,
    ) -> std::io::Result<()> {
        self.stop_if_cancelled()?;
        match value {
            TreeValue::Node(node) => self.render_node(node, indent, depth),
            TreeValue::Collection(items) => self.render_collection(items, indent, depth),
            TreeValue::Syntax { syntax_ids, value } => {
                self.render_syntax_value(syntax_ids, value, indent, depth)
            }
            TreeValue::Word {
                constructor,
                phonemes,
                span,
                elided,
                provenance_leaf,
            } => self.render_word(
                constructor,
                phonemes,
                *span,
                *elided,
                *provenance_leaf,
                depth,
            ),
            TreeValue::Verbatim {
                text,
                span,
                provenance_leaf,
            } => self.render_verbatim(text, *span, *provenance_leaf, depth),
            TreeValue::Error {
                error,
                provenance_leaf,
            } => self.render_error(&error.text, error.span, *provenance_leaf, depth),
            TreeValue::Text(text) => self.render_string_literal(text, false, false),
            TreeValue::Phonemes(phonemes) => {
                let text = crate::surface::render_phonemes(phonemes, self.phonemes);
                self.render_string_literal(&text, false, false)
            }
            TreeValue::Span {
                char_start,
                char_end,
                ..
            } => self
                .output
                .write_all(self.span_literal(*char_start, *char_end).as_bytes()),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn render_syntax_value(
        &mut self,
        syntax_ids: &[RawSyntaxNodeId],
        value: &TreeValue,
        indent: usize,
        depth: usize,
    ) -> std::io::Result<()> {
        let annotations = self
            .references
            .map(|references| references.annotations_for_syntax_ids(syntax_ids));
        if let Some(annotations) = annotations.as_ref() {
            for name in &annotations.incoming {
                self.output.write_all(
                    self.reference_name(name, ReferenceRenderRole::Referent)
                        .as_bytes(),
                )?;
                self.output
                    .write_all(self.punctuation_token(self.glyphs.arrow()).as_bytes())?;
                self.output.write_all(b" ")?;
            }
        }
        self.render_value(value, indent, depth)?;
        if let Some(annotations) = annotations.as_ref() {
            for name in &annotations.outgoing {
                self.output.write_all(b" ")?;
                self.output
                    .write_all(self.punctuation_token(self.glyphs.arrow()).as_bytes())?;
                self.output.write_all(
                    self.reference_name(name, ReferenceRenderRole::Reference)
                        .as_bytes(),
                )?;
            }
        }
        Ok(())
    }

    #[requires(!constructor.is_empty())]
    #[ensures(true)]
    fn render_word(
        &mut self,
        constructor: &'static str,
        phonemes: &str,
        span: Option<(usize, usize)>,
        elided: bool,
        provenance_leaf: Option<provenance::ProvenanceLeafId>,
        depth: usize,
    ) -> std::io::Result<()> {
        let start_byte = self.output.as_bytes().len();
        self.output
            .write_all(self.constructor_token(constructor).as_bytes())?;
        self.render_optional_node_span(span)?;
        self.output.write_all(b" ")?;
        self.render_string_literal(phonemes, elided, false)?;
        let end_byte = self.output.as_bytes().len();
        if let Some(trace) = self.writer_trace.as_deref_mut() {
            trace.push(new!(provenance::WriterTraceEvent::Leaf {
                start_byte,
                end_byte,
                depth,
                role: if elided {
                    provenance::WriterLeafRole::ElidedWord
                } else {
                    provenance::WriterLeafRole::NormalWord
                },
                constructor,
                spelling: phonemes.to_owned(),
                span: self.show_spans.then_some(span).flatten(),
                provenance_leaf,
            }));
        }
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    fn render_verbatim(
        &mut self,
        text: &str,
        span: Option<(usize, usize)>,
        provenance_leaf: Option<provenance::ProvenanceLeafId>,
        depth: usize,
    ) -> std::io::Result<()> {
        let start_byte = self.output.as_bytes().len();
        self.output
            .write_all(self.constructor_token("Verbatim").as_bytes())?;
        self.render_optional_node_span(span)?;
        self.output.write_all(b" ")?;
        self.render_string_literal(text, false, false)?;
        let end_byte = self.output.as_bytes().len();
        if let Some(trace) = self.writer_trace.as_deref_mut() {
            trace.push(new!(provenance::WriterTraceEvent::Leaf {
                start_byte,
                end_byte,
                depth,
                role: provenance::WriterLeafRole::Verbatim,
                constructor: "Verbatim",
                spelling: text.to_owned(),
                span: self.show_spans.then_some(span).flatten(),
                provenance_leaf,
            }));
        }
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    fn render_error(
        &mut self,
        text: &str,
        span: Option<(usize, usize)>,
        provenance_leaf: Option<provenance::ProvenanceLeafId>,
        depth: usize,
    ) -> std::io::Result<()> {
        let start_byte = self.output.as_bytes().len();
        self.output
            .write_all(self.error_constructor_token().as_bytes())?;
        self.render_optional_node_span(span)?;
        self.output.write_all(b" ")?;
        self.render_string_literal(text, false, true)?;
        let end_byte = self.output.as_bytes().len();
        if let Some(trace) = self.writer_trace.as_deref_mut() {
            trace.push(new!(provenance::WriterTraceEvent::Leaf {
                start_byte,
                end_byte,
                depth,
                role: provenance::WriterLeafRole::Error,
                constructor: "Error",
                spelling: text.to_owned(),
                span: self.show_spans.then_some(span).flatten(),
                provenance_leaf,
            }));
        }
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    fn render_node(&mut self, node: &TreeNode, indent: usize, depth: usize) -> std::io::Result<()> {
        let start_byte = self.output.as_bytes().len();
        let node_span = tree_node_span(node);
        if let Some(trace) = self.writer_trace.as_deref_mut() {
            trace.push(new!(provenance::WriterTraceEvent::EnterNode {
                byte_offset: start_byte,
                depth,
                constructor: node.constructor,
                span: self.show_spans.then_some(node_span).flatten(),
                provenance_node: node.provenance_node,
            }));
        }
        self.output
            .write_all(self.constructor_token(node.constructor).as_bytes())?;
        self.render_optional_node_span(node_span)?;
        if self.indent_step.spaces() != 0 {
            self.output.write_all(b" ")?;
        }
        self.output
            .write_all(self.punctuation_token("{").as_bytes())?;
        if !node.entries.is_empty() {
            if self.indent_step.spaces() == 0 {
                self.render_inline_entries(&node.entries, depth + 1)?;
            } else {
                self.render_entries(&node.entries, indent, depth + 1)?;
                self.output.write_all(b"\n")?;
                self.push_indent(indent)?;
            }
        }
        self.output
            .write_all(self.punctuation_token("}").as_bytes())?;
        let end_byte = self.output.as_bytes().len();
        if let Some(trace) = self.writer_trace.as_deref_mut() {
            trace.push(new!(provenance::WriterTraceEvent::ExitNode {
                start_byte,
                end_byte,
                depth,
            }));
        }
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    fn render_entries(
        &mut self,
        entries: &[TreeEntry],
        indent: usize,
        depth: usize,
    ) -> std::io::Result<()> {
        let child_indent = indent
            .checked_add(self.indent_step.spaces())
            .ok_or_else(|| std::io::Error::other("tree indentation overflow"))?;
        for entry in entries {
            self.stop_if_cancelled()?;
            self.output.write_all(b"\n")?;
            self.push_indent(child_indent)?;
            let start_byte = self.output.as_bytes().len();
            if let Some(trace) = self.writer_trace.as_deref_mut() {
                trace.push(new!(provenance::WriterTraceEvent::EnterEntry {
                    byte_offset: start_byte,
                    depth,
                    label: entry.label(),
                    provenance_item: entry.provenance_item,
                }));
            }
            if let Some(label) = entry.label() {
                self.output.write_all(self.field_token(label).as_bytes())?;
                self.output
                    .write_all(self.punctuation_token(":").as_bytes())?;
                self.output.write_all(b" ")?;
            }
            self.render_value(&entry.value, child_indent, depth)?;
            self.output
                .write_all(self.punctuation_token(",").as_bytes())?;
            let end_byte = self.output.as_bytes().len();
            if let Some(trace) = self.writer_trace.as_deref_mut() {
                trace.push(new!(provenance::WriterTraceEvent::ExitEntry {
                    start_byte,
                    end_byte,
                    depth,
                }));
            }
        }
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    fn render_inline_entries(
        &mut self,
        entries: &[TreeEntry],
        depth: usize,
    ) -> std::io::Result<()> {
        for (index, entry) in entries.iter().enumerate() {
            self.stop_if_cancelled()?;
            if index != 0 {
                self.output
                    .write_all(self.punctuation_token(",").as_bytes())?;
            }
            let start_byte = self.output.as_bytes().len();
            if let Some(trace) = self.writer_trace.as_deref_mut() {
                trace.push(new!(provenance::WriterTraceEvent::EnterEntry {
                    byte_offset: start_byte,
                    depth,
                    label: entry.label(),
                    provenance_item: entry.provenance_item,
                }));
            }
            if let Some(label) = entry.label() {
                self.output.write_all(self.field_token(label).as_bytes())?;
                self.output
                    .write_all(self.punctuation_token(":").as_bytes())?;
            }
            self.render_value(&entry.value, 0, depth)?;
            let end_byte = self.output.as_bytes().len();
            if let Some(trace) = self.writer_trace.as_deref_mut() {
                trace.push(new!(provenance::WriterTraceEvent::ExitEntry {
                    start_byte,
                    end_byte,
                    depth,
                }));
            }
        }
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    fn render_collection(
        &mut self,
        items: &[TreeValue],
        indent: usize,
        depth: usize,
    ) -> std::io::Result<()> {
        let start_byte = self.output.as_bytes().len();
        if let Some(trace) = self.writer_trace.as_deref_mut() {
            trace.push(new!(provenance::WriterTraceEvent::EnterCollection {
                byte_offset: start_byte,
                depth,
            }));
        }
        self.output
            .write_all(self.punctuation_token("[").as_bytes())?;
        let step = self.indent_step.spaces();
        let child_indent = indent
            .checked_add(step)
            .ok_or_else(|| std::io::Error::other("tree indentation overflow"))?;
        for (index, value) in items.iter().enumerate() {
            self.stop_if_cancelled()?;
            if step == 0 {
                if index != 0 {
                    self.output
                        .write_all(self.punctuation_token(",").as_bytes())?;
                }
                self.render_value(value, 0, depth + 1)?;
            } else {
                self.output.write_all(b"\n")?;
                self.push_indent(child_indent)?;
                self.render_value(value, child_indent, depth + 1)?;
                self.output
                    .write_all(self.punctuation_token(",").as_bytes())?;
            }
        }
        if !items.is_empty() && step != 0 {
            self.output.write_all(b"\n")?;
            self.push_indent(indent)?;
        }
        self.output
            .write_all(self.punctuation_token("]").as_bytes())?;
        let end_byte = self.output.as_bytes().len();
        if let Some(trace) = self.writer_trace.as_deref_mut() {
            trace.push(new!(provenance::WriterTraceEvent::ExitCollection {
                start_byte,
                end_byte,
                depth,
            }));
        }
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_indent(&mut self, indent: usize) -> std::io::Result<()> {
        self.output.repeat(b' ', indent)
    }

    #[requires(true)]
    #[ensures(true)]
    fn render_string_literal(
        &mut self,
        text: &str,
        elided: bool,
        error: bool,
    ) -> std::io::Result<()> {
        if self.color {
            self.output.write_all(if error {
                b"\x1b[91m"
            } else {
                ColorRole::String.open().as_bytes()
            })?;
            if error || elided {
                self.output.write_all(b"\x1b[9m")?;
            }
        }
        serde_json::to_writer(&mut self.output, text).map_err(crate::json_writer::json_io_error)?;
        if self.color {
            if error || elided {
                self.output.write_all(b"\x1b[29m")?;
            }
            self.output.write_all(b"\x1b[39m")?;
        }
        Ok(())
    }

    #[requires(char_start <= char_end)]
    #[ensures(!ret.is_empty())]
    fn span_literal(&self, char_start: usize, char_end: usize) -> String {
        let mut output = String::new();
        output.push_str(&self.punctuation_token("["));
        output.push_str(&self.number_token(char_start));
        output.push_str(&self.punctuation_token(","));
        output.push_str(&self.number_token(char_end));
        output.push_str(&self.punctuation_token("]"));
        output
    }

    #[requires(span.is_none_or(|(start, end)| start <= end))]
    #[ensures(true)]
    fn render_optional_node_span(&mut self, span: Option<(usize, usize)>) -> std::io::Result<()> {
        if self.show_spans
            && let Some((char_start, char_end)) = span
        {
            self.output.write_all(b" ")?;
            self.output
                .write_all(self.span_marker(char_start, char_end).as_bytes())?;
        }
        Ok(())
    }

    #[requires(char_start <= char_end)]
    #[ensures(!ret.is_empty())]
    fn span_marker(&self, char_start: usize, char_end: usize) -> String {
        let mut output = String::new();
        output.push_str(&self.punctuation_token("@"));
        output.push_str(&self.punctuation_token("["));
        output.push_str(&self.span_number_token(char_start));
        output.push_str(&self.punctuation_token(self.glyphs.span_leader()));
        output.push_str(&self.span_number_token(char_end));
        output.push_str(&self.punctuation_token(")"));
        output
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn reference_name(
        &self,
        name: &crate::references::ReferenceName,
        role: ReferenceRenderRole,
    ) -> String {
        let mut output = String::new();
        output.push_str(&self.color_token(&name.stem, role.stem_color()));
        if let Some(index) = name.occurrence {
            output.push_str(&self.color_token(
                &self.glyphs.numeric_suffix(index.get()),
                role.suffix_color(),
            ));
        }
        if let Some(slot) = &name.slot {
            let model_number = self.place_notation == crate::places::PlaceNotation::Model
                && matches!(slot, crate::references::ReferenceSlotName::Numbered(_));
            output.push_str(&self.punctuation_token(if model_number {
                ":x"
            } else {
                self.glyphs.slot_open()
            }));
            let text = match slot {
                crate::references::ReferenceSlotName::Fai => {
                    crate::references::fai_slot_display_text(self.orthography, self.phonemes)
                }
                _ => slot.text(),
            };
            output.push_str(&self.color_token(&text, ColorRole::ReferenceSlot));
            if !model_number {
                output.push_str(&self.punctuation_token(self.glyphs.slot_close()));
            }
        }
        output
    }

    #[requires(!text.is_empty())]
    #[ensures(!ret.is_empty())]
    fn constructor_token(&self, text: &str) -> String {
        self.color_token(text, ColorRole::Constructor)
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn error_constructor_token(&self) -> String {
        if !self.color {
            return "Error".to_owned();
        }
        "\x1b[91m\x1b[1mError\x1b[22m\x1b[39m".to_owned()
    }

    #[requires(!text.is_empty())]
    #[ensures(!ret.is_empty())]
    fn field_token(&self, text: &str) -> String {
        self.color_token(text, ColorRole::Field)
    }

    #[requires(!text.is_empty())]
    #[ensures(!ret.is_empty())]
    fn punctuation_token(&self, text: &str) -> String {
        self.color_token(text, ColorRole::Punctuation)
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn number_token(&self, value: usize) -> String {
        self.color_token(&value.to_string(), ColorRole::Number)
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn span_number_token(&self, value: usize) -> String {
        self.color_token(&value.to_string(), ColorRole::SpanNumber)
    }

    #[requires(true)]
    #[ensures(!self.color -> ret.len() == text.len())]
    #[expensive_ensures(!self.color -> ret == text)]
    fn color_token(&self, text: &str, role: ColorRole) -> String {
        if !self.color {
            return text.to_owned();
        }
        format!("{}{}{}", role.open(), text, "\x1b[39m")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
enum ReferenceRenderRole {
    Reference,
    Referent,
}

impl ReferenceRenderRole {
    #[requires(true)]
    #[ensures(matches!(ret, ColorRole::ReferenceStem | ColorRole::ReferentStem))]
    fn stem_color(self) -> ColorRole {
        match self {
            Self::Reference => ColorRole::ReferenceStem,
            Self::Referent => ColorRole::ReferentStem,
        }
    }

    #[requires(true)]
    #[ensures(matches!(ret, ColorRole::ReferenceSuffix | ColorRole::ReferentSuffix))]
    fn suffix_color(self) -> ColorRole {
        match self {
            Self::Reference => ColorRole::ReferenceSuffix,
            Self::Referent => ColorRole::ReferentSuffix,
        }
    }
}

#[requires(true)]
#[ensures(ret.is_none_or(|(start, end)| start <= end))]
fn tree_node_span(node: &TreeNode) -> Option<(usize, usize)> {
    span_from_values(
        node.entries
            .iter()
            .filter_map(|entry| value_span(&entry.value)),
    )
}

#[requires(true)]
#[ensures(true)]
fn tree_value_equal_except_elided_word_spans(before: &TreeValue, after: &TreeValue) -> bool {
    match (before, after) {
        (TreeValue::Node(before), TreeValue::Node(after)) => {
            before.constructor == after.constructor
                && before.provenance_node == after.provenance_node
                && before.entries.len() == after.entries.len()
                && before
                    .entries
                    .iter()
                    .zip(after.entries.iter())
                    .all(|(before, after)| {
                        before.field == after.field
                            && before.provenance_item == after.provenance_item
                            && tree_value_equal_except_elided_word_spans(
                                &before.value,
                                &after.value,
                            )
                    })
        }
        (TreeValue::Collection(before), TreeValue::Collection(after)) => {
            before.len() == after.len()
                && before
                    .iter()
                    .zip(after.iter())
                    .all(|(before, after)| tree_value_equal_except_elided_word_spans(before, after))
        }
        (
            TreeValue::Syntax {
                syntax_ids: before_ids,
                value: before,
            },
            TreeValue::Syntax {
                syntax_ids: after_ids,
                value: after,
            },
        ) => before_ids == after_ids && tree_value_equal_except_elided_word_spans(before, after),
        (
            TreeValue::Word {
                constructor: before_constructor,
                phonemes: before_phonemes,
                span: _,
                elided: true,
                provenance_leaf: before_leaf,
            },
            TreeValue::Word {
                constructor: after_constructor,
                phonemes: after_phonemes,
                span: _,
                elided: true,
                provenance_leaf: after_leaf,
            },
        ) => {
            before_constructor == after_constructor
                && before_phonemes == after_phonemes
                && before_leaf == after_leaf
        }
        _ => before == after,
    }
}

#[requires(true)]
#[ensures(true)]
fn elided_word_spans_are_zero_width_or_absent(value: &TreeValue) -> bool {
    match value {
        TreeValue::Node(node) => node
            .entries
            .iter()
            .all(|entry| elided_word_spans_are_zero_width_or_absent(&entry.value)),
        TreeValue::Collection(items) => {
            items.iter().all(elided_word_spans_are_zero_width_or_absent)
        }
        TreeValue::Syntax { value, .. } => elided_word_spans_are_zero_width_or_absent(value),
        TreeValue::Word {
            constructor: _,
            phonemes: _,
            span,
            elided: true,
            provenance_leaf: _,
        } => span.is_none_or(|(start, end)| start == end),
        _ => true,
    }
}

// Walk the ordered display tree. Each source-backed leaf sets the position
// to its end. Recovery items can extend that position, but a new source leaf
// starts it afresh. This keeps a recovery item in an earlier field from
// moving an elided word past the source leaf that precedes it.
// An elided word gets a zero-width span at that position, if there is one.
#[requires(true)]
#[expensive_ensures(tree_value_equal_except_elided_word_spans(&old((*root).clone()), root))]
#[expensive_ensures(elided_word_spans_are_zero_width_or_absent(root))]
fn assign_recovered_elided_spans(root: &mut TreeValue) {
    let mut last_end = None;
    let mut pending = vec![&mut *root];
    while let Some(value) = pending.pop() {
        match value {
            TreeValue::Node(node) => {
                pending.extend(node.entries.iter_mut().rev().map(|entry| &mut entry.value));
            }
            TreeValue::Collection(items) => pending.extend(items.iter_mut().rev()),
            TreeValue::Syntax { value, .. } => pending.push(value),
            TreeValue::Word {
                span, elided: true, ..
            } => {
                *span = last_end.map(|end| (end, end));
            }
            TreeValue::Error { error, .. } => {
                last_end = last_end.max(error.span.map(|(_, end)| end));
            }
            TreeValue::Word { span, .. } | TreeValue::Verbatim { span, .. } => {
                last_end = span.map(|(_, end)| end).or(last_end);
            }
            TreeValue::Span { char_end, .. } => last_end = Some(*char_end),
            TreeValue::Text(_) | TreeValue::Phonemes(_) => {}
        }
    }
}

#[requires(true)]
#[ensures(ret.is_none_or(|(start, end)| start <= end))]
fn value_span(value: &TreeValue) -> Option<(usize, usize)> {
    match value {
        TreeValue::Node(node) => tree_node_span(node),
        TreeValue::Collection(items) => span_from_values(items.iter().filter_map(value_span)),
        TreeValue::Syntax { value, .. } => value_span(value),
        TreeValue::Word { span, .. } | TreeValue::Verbatim { span, .. } => *span,
        TreeValue::Error { error, .. } => error.span,
        TreeValue::Text(_) | TreeValue::Phonemes(_) => None,
        TreeValue::Span {
            char_start,
            char_end,
            ..
        } => Some((*char_start, *char_end)),
    }
}

#[requires(true)]
#[ensures(ret.is_none_or(|(start, end)| start <= end))]
fn span_from_values<I>(spans: I) -> Option<(usize, usize)>
where
    I: IntoIterator<Item = (usize, usize)>,
{
    let mut iter = spans.into_iter();
    let (mut start, mut end) = iter.next()?;
    for (item_start, item_end) in iter {
        start = start.min(item_start);
        end = end.max(item_end);
    }
    Some((start, end))
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(::Node => true)]
#[invariant(::Field => true)]
enum MorphologyFrame {
    Node {
        constructor: &'static str,
        provenance_node: Option<provenance::ProvenanceNodeId>,
        entries: Vec<TreeEntry>,
    },
    Field {
        field: FieldRef,
        contents: FieldContents,
        values: Vec<TreeValue>,
    },
}

#[derive(Debug)]
#[invariant(true)]
struct MorphologyTreeBuilder<'source, 'prov> {
    source: &'source str,
    options: TreeRenderOptions,
    leaf_budget: crate::budget::OutputBudget,
    provenance: Option<(
        &'prov mut provenance::TreeProvenanceTable,
        provenance::ProvenanceSlot,
    )>,
    stack: Vec<MorphologyFrame>,
    root: Option<TreeValue>,
    limit_error: Option<OutputError>,
}

impl<'source, 'prov> MorphologyTreeBuilder<'source, 'prov> {
    #[requires(true)]
    #[ensures(std::ptr::eq(ret.source, source))]
    fn new_with_provenance(
        source: &'source str,
        options: TreeRenderOptions,
        leaf_budget: &crate::budget::OutputBudget,
        provenance: Option<(
            &'prov mut provenance::TreeProvenanceTable,
            provenance::ProvenanceSlot,
        )>,
    ) -> Self {
        Self {
            source,
            options,
            leaf_budget: leaf_budget.clone(),
            provenance,
            stack: Vec::new(),
            root: None,
            limit_error: None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn finish(self) -> Result<TreeValue, OutputError> {
        if let Some(error) = self.limit_error {
            return Err(error);
        }
        Ok(self.root.expect("morphology tree walk produced a root"))
    }

    #[requires(true)]
    #[ensures(true)]
    fn current_enclosing_slot(
        &self,
        sequence_index: Option<usize>,
    ) -> Option<provenance::ProvenanceSlot> {
        let (_, root_slot) = self.provenance.as_ref()?;
        let mut iter = self.stack.iter().rev();
        while let Some(frame) = iter.next() {
            if let MorphologyFrame::Field { field, .. } = frame {
                for ancestor in iter {
                    if let MorphologyFrame::Node {
                        constructor,
                        provenance_node: Some(owner_node),
                        ..
                    } = ancestor
                    {
                        return Some(new!(provenance::ProvenanceSlot::LexicalField {
                            owner_node: *owner_node,
                            constructor: *constructor,
                            field_index: field.index,
                            field_name: field.name,
                            primary: field.primary,
                            sequence_index,
                        }));
                    }
                }
                return Some(*root_slot);
            }
        }
        Some(*root_slot)
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_value(&mut self, value: TreeValue) {
        match self.stack.last_mut() {
            Some(MorphologyFrame::Field { values, .. }) => values.push(value),
            Some(MorphologyFrame::Node { entries, .. }) => entries.push(TreeEntry {
                field: None,
                provenance_item: None,
                value,
            }),
            None => self.root = Some(value),
        }
    }

    /// Copy trimmed quote text and charge its JSON string body.
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|copied| copied.len() <= text.len()) || ret.is_err())]
    #[expensive_ensures(ret.as_ref().is_ok_and(|copied| copied == text.trim()) || ret.is_err())]
    fn copy_quote(&mut self, text: &str) -> Result<AccountedString, OutputError> {
        let trimmed = text.trim();
        let Some(bytes) =
            crate::json_writer::json_string_body_len_within(trimmed, self.leaf_budget.remaining())
        else {
            return Err(OutputError::Limit {
                limit: self.leaf_budget.limit(),
            });
        };
        #[cfg(test)]
        crate::measurement::quote_copy();
        self.leaf_budget
            .copy_accounted(trimmed, bytes)
            .map_err(|error| OutputError::Limit { limit: error.limit })
    }
}

impl<'tree> TreeVisitor<'tree> for MorphologyTreeBuilder<'_, '_> {
    type Node = jbotci_morphology::NodeRef<'tree>;
    type Atom = jbotci_morphology::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn visit_status(&self) -> std::ops::ControlFlow<(), ()> {
        if self.limit_error.is_some() {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        use jbotci_morphology::NodeRef;
        let constructor = node.constructor_name();
        let is_structural = matches!(
            node,
            NodeRef::ReplacementQuoteWord(_)
                | NodeRef::ReplacementQuoteRun(_)
                | NodeRef::WordLikePlainWord(_)
                | NodeRef::WordLikeQuotedWord(_)
                | NodeRef::WordLikeSelmahoQuotedWord(_)
                | NodeRef::WordLikeDelimitedNonLojbanQuote(_)
                | NodeRef::WordLikeQuotedWords(_)
                | NodeRef::WordLikeReplacementQuote(_)
                | NodeRef::WordLikeDelimitedWordQuote(_)
                | NodeRef::WordLikeLerfuWord(_)
                | NodeRef::WordLikeZeiCompound(_)
        );
        let provenance_node = if is_structural {
            let seq_idx = match self.stack.last() {
                Some(MorphologyFrame::Field { values, .. }) if !values.is_empty() => {
                    Some(values.len())
                }
                _ => None,
            };
            let enclosing = self.current_enclosing_slot(seq_idx);
            match (&mut self.provenance, enclosing) {
                (Some((table, _)), Some(slot)) => Some(table.push_node(
                    Some(slot.owner_node()),
                    Some(slot),
                    new!(provenance::ProvenanceNodeKind::Lexical { constructor }),
                )),
                _ => None,
            }
        } else {
            None
        };
        self.stack.push(MorphologyFrame::Node {
            constructor,
            provenance_node,
            entries: Vec::new(),
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn should_descend(&mut self, _node: Self::Node) -> bool {
        self.limit_error.is_none()
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, node: Self::Node) {
        let Some(MorphologyFrame::Node {
            constructor,
            provenance_node,
            entries,
        }) = self.stack.pop()
        else {
            panic!("morphology tree walker exited a node without entering it");
        };
        if self.limit_error.is_some() {
            self.push_value(TreeValue::Text(AccountedString::default()));
            return;
        }
        let seq_idx = match self.stack.last() {
            Some(MorphologyFrame::Field { values, .. }) if !values.is_empty() => Some(values.len()),
            _ => None,
        };
        let enclosing_slot = self.current_enclosing_slot(seq_idx);
        let value =
            match morphology_node_value(constructor, &entries, self.options, &self.leaf_budget) {
                Ok(Some(mut leaf_val)) => {
                    if let (Some((table, _)), Some(slot)) = (&mut self.provenance, enclosing_slot) {
                        match &mut leaf_val {
                            TreeValue::Word {
                                constructor,
                                phonemes,
                                span,
                                provenance_leaf,
                                ..
                            } => {
                                *provenance_leaf = Some(table.push_leaf(
                                    slot,
                                    new!(provenance::ProvenanceLeafKind::Word {
                                        constructor: *constructor,
                                        phonemes: phonemes.clone(),
                                        intrinsic_span: *span,
                                    }),
                                ));
                            }
                            TreeValue::Verbatim {
                                text,
                                span,
                                provenance_leaf,
                            } => {
                                *provenance_leaf = Some(table.push_leaf(
                                    slot,
                                    new!(provenance::ProvenanceLeafKind::Verbatim {
                                        text: text.as_str().to_owned(),
                                        intrinsic_span: *span,
                                    }),
                                ));
                            }
                            _ => {}
                        }
                    }
                    leaf_val
                }
                Ok(None) => TreeValue::Node(TreeNode {
                    constructor,
                    provenance_node,
                    entries,
                }),
                Err(error) => {
                    self.limit_error = Some(error);
                    self.push_value(TreeValue::Text(AccountedString::default()));
                    return;
                }
            };
        if let Some(MorphologyFrame::Field { contents, .. }) = self.stack.last_mut() {
            use jbotci_morphology::NodeRef;

            let child = match node {
                NodeRef::WordCmavo(_)
                | NodeRef::WordGismu(_)
                | NodeRef::WordLujvo(_)
                | NodeRef::WordFuhivla(_)
                | NodeRef::WordCmevla(_) => FieldContents::TerminalWords,
                NodeRef::LujvoPartRafsi(_)
                | NodeRef::LujvoPartHyphen(_)
                | NodeRef::Verbatim(_)
                | NodeRef::ReplacementQuoteWord(_)
                | NodeRef::ReplacementQuoteRun(_)
                | NodeRef::WordLikePlainWord(_)
                | NodeRef::WordLikeQuotedWord(_)
                | NodeRef::WordLikeSelmahoQuotedWord(_)
                | NodeRef::WordLikeDelimitedNonLojbanQuote(_)
                | NodeRef::WordLikeQuotedWords(_)
                | NodeRef::WordLikeReplacementQuote(_)
                | NodeRef::WordLikeDelimitedWordQuote(_)
                | NodeRef::WordLikeLerfuWord(_)
                | NodeRef::WordLikeZeiCompound(_) => FieldContents::Syntax,
            };
            contents.observe(child);
        }
        self.push_value(value);
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, field: FieldRef) {
        self.stack.push(MorphologyFrame::Field {
            field,
            contents: FieldContents::NoWordsOrNodes,
            values: Vec::new(),
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, _field: FieldRef) {
        let Some(MorphologyFrame::Field {
            field,
            contents,
            values,
        }) = self.stack.pop()
        else {
            panic!("morphology tree walker exited a field without entering it");
        };
        if values.is_empty() {
            return;
        }
        let Some(MorphologyFrame::Node {
            constructor,
            provenance_node,
            entries,
        }) = self.stack.last_mut()
        else {
            panic!("morphology tree field has no containing node");
        };
        let node_info = provenance_node.map(|owner_node| (*constructor, owner_node));
        if field.primary {
            let mut seq = 0usize;
            for value in values {
                match value {
                    TreeValue::Collection(items) => {
                        for item_val in items {
                            let prov_item = match (&mut self.provenance, node_info) {
                                (Some((table, _)), Some((ctor, owner))) => Some(table.push_item(
                                    new!(provenance::ProvenanceSlot::LexicalField {
                                        owner_node: owner,
                                        constructor: ctor,
                                        field_index: field.index,
                                        field_name: field.name,
                                        primary: true,
                                        sequence_index: Some(seq),
                                    }),
                                )),
                                _ => None,
                            };
                            seq += 1;
                            entries.push(TreeEntry {
                                field: None,
                                provenance_item: prov_item,
                                value: item_val,
                            });
                        }
                    }
                    value => {
                        let prov_item = match (&mut self.provenance, node_info) {
                            (Some((table, _)), Some((ctor, owner))) => Some(table.push_item(new!(
                                provenance::ProvenanceSlot::LexicalField {
                                    owner_node: owner,
                                    constructor: ctor,
                                    field_index: field.index,
                                    field_name: field.name,
                                    primary: true,
                                    sequence_index: None,
                                }
                            ))),
                            _ => None,
                        };
                        entries.push(TreeEntry {
                            field: None,
                            provenance_item: prov_item,
                            value,
                        });
                    }
                }
            }
        } else {
            let prov_item = match (&mut self.provenance, node_info) {
                (Some((table, _)), Some((ctor, owner))) => Some(table.push_item(new!(
                    provenance::ProvenanceSlot::LexicalField {
                        owner_node: owner,
                        constructor: ctor,
                        field_index: field.index,
                        field_name: field.name,
                        primary: false,
                        sequence_index: None,
                    }
                ))),
                _ => None,
            };
            let value = if values.len() == 1 {
                values.into_iter().next().expect("length checked")
            } else {
                TreeValue::Collection(values)
            };
            entries.push(TreeEntry {
                field: TreeField::from_visit(field, contents),
                provenance_item: prov_item,
                value,
            });
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        if self.limit_error.is_some() {
            return;
        }
        let value = match atom {
            // The word builder reads the phonemes themselves. Formatted text
            // cannot be read back: caps and unmarked glides lose information.
            jbotci_morphology::AtomRef::Phonemes(phonemes) => TreeValue::Phonemes(phonemes.clone()),
            jbotci_morphology::AtomRef::String(text) => match self.copy_quote(text) {
                Ok(copied) => TreeValue::Text(copied),
                Err(error) => {
                    self.limit_error = Some(error);
                    TreeValue::Text(AccountedString::default())
                }
            },
            jbotci_morphology::AtomRef::SourceSpan(span) => source_span_value(span),
            jbotci_morphology::AtomRef::WordSource(source) => source_span_value(source.span()),
        };
        self.push_value(value);
    }
}

#[requires(true)]
#[ensures(true)]
fn morphology_node_value(
    constructor: &'static str,
    entries: &[TreeEntry],
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
) -> Result<Option<TreeValue>, OutputError> {
    if let Some(value) = word_node_value(constructor, entries, options, leaf_budget)? {
        return Ok(Some(value));
    }
    Ok(jvopau_node_value(constructor, entries, options)
        .or_else(|| verbatim_node_value(constructor, entries)))
}

#[requires(true)]
#[ensures(true)]
fn word_node_value(
    constructor: &'static str,
    entries: &[TreeEntry],
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
) -> Result<Option<TreeValue>, OutputError> {
    let Some(kind) = word_kind_from_constructor(constructor) else {
        return Ok(None);
    };
    let phonemes = if kind == WordKind::Lujvo && options.decompose_lujvo {
        lujvo_phoneme_text_from_entries(entries, true, options.glyphs)
    } else if kind == WordKind::Lujvo {
        lujvo_phoneme_text_from_entries(entries, false, options.glyphs)
    } else {
        phonemes_from_labelled_entries(entries)
            .map(|phonemes| crate::surface::render_phonemes(phonemes, options.view_phonemes()))
    };
    let Some(phonemes) = phonemes else {
        return Ok(None);
    };
    // A decomposed lujvo joins its Latin rafsi with the separator glyph, and
    // the whole leaf is written in the orthography, as the brackets do.
    let phonemes = word_leaf_in_orthography(kind, phonemes, options.orthography);
    leaf_budget
        .charge(phonemes.len())
        .map_err(|error| OutputError::Limit { limit: error.limit })?;
    Ok(Some(TreeValue::Word {
        constructor,
        phonemes,
        span: span_from_labelled_entries(entries),
        elided: false,
        provenance_leaf: None,
    }))
}

#[requires(true)]
#[ensures(true)]
fn jvopau_node_value(
    constructor: &'static str,
    entries: &[TreeEntry],
    options: TreeRenderOptions,
) -> Option<TreeValue> {
    if !matches!(constructor, "Rafsi" | "Hyphen") {
        return None;
    }
    Some(TreeValue::Text(
        crate::surface::render_phonemes(
            phonemes_from_labelled_entries(entries)?,
            options.view_phonemes(),
        )
        .into(),
    ))
}

#[requires(true)]
#[ensures(true)]
fn verbatim_node_value(constructor: &'static str, entries: &[TreeEntry]) -> Option<TreeValue> {
    if constructor != "Verbatim" {
        return None;
    }
    for entry in entries {
        if let (Some("text"), TreeValue::Text(text)) = (entry.label(), &entry.value) {
            #[cfg(test)]
            crate::measurement::quote_copy();
            return Some(TreeValue::Verbatim {
                text: text.clone(),
                span: span_from_labelled_entries(entries),
                provenance_leaf: None,
            });
        }
    }
    None
}

#[requires(true)]
#[ensures(true)]
fn phonemes_from_labelled_entries(entries: &[TreeEntry]) -> Option<&Phonemes> {
    entries
        .iter()
        .find_map(|entry| match (entry.label(), &entry.value) {
            (Some("phonemes") | None, TreeValue::Phonemes(phonemes)) => Some(phonemes),
            _ => None,
        })
}

#[requires(true)]
#[ensures(true)]
fn lujvo_phoneme_text_from_entries(
    entries: &[TreeEntry],
    decompose: bool,
    glyphs: GlyphStyle,
) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for entry in entries {
        match &entry.value {
            TreeValue::Text(part) => parts.push(part.as_str().to_owned()),
            TreeValue::Collection(values) => {
                for part in values {
                    if let TreeValue::Text(part) = part {
                        parts.push(part.as_str().to_owned());
                    }
                }
            }
            _ => {}
        }
    }
    (!parts.is_empty()).then(|| {
        if decompose {
            parts.join(glyphs.lujvo_separator())
        } else {
            parts.join("")
        }
    })
}

#[requires(true)]
#[ensures(ret.is_none_or(|(start, end)| start <= end))]
fn span_from_labelled_entries(entries: &[TreeEntry]) -> Option<(usize, usize)> {
    entries
        .iter()
        .find_map(|entry| match (entry.label(), &entry.value) {
            (
                Some("span"),
                TreeValue::Span {
                    char_start,
                    char_end,
                    ..
                },
            ) => Some((*char_start, *char_end)),
            _ => None,
        })
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn word_kind_from_constructor(constructor: &str) -> Option<WordKind> {
    Some(match constructor {
        "Cmavo" => WordKind::Cmavo,
        "Gismu" => WordKind::Gismu,
        "Lujvo" => WordKind::Lujvo,
        "Fuhivla" => WordKind::Fuhivla,
        "Cmevla" => WordKind::Cmevla,
        _ => return None,
    })
}

#[requires(span.char_start <= span.char_end)]
#[ensures(true)]
fn source_span_value(span: &SourceSpan) -> TreeValue {
    TreeValue::Span {
        byte_start: span.byte_start,
        byte_end: span.byte_end,
        char_start: span.char_start,
        char_end: span.char_end,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColorRole {
    Constructor,
    Field,
    Punctuation,
    Number,
    SpanNumber,
    ReferenceStem,
    ReferenceSuffix,
    ReferentStem,
    ReferentSuffix,
    ReferenceSlot,
    String,
}

impl ColorRole {
    #[requires(true)]
    #[ensures(ret.starts_with("\u{1b}["))]
    fn open(self) -> &'static str {
        match self {
            Self::Constructor => "\x1b[94m",
            Self::Field => "\x1b[32m",
            Self::Punctuation => "\x1b[90m",
            Self::Number => "\x1b[35m",
            Self::SpanNumber => "\x1b[37m",
            Self::ReferenceStem => "\x1b[36m",
            Self::ReferenceSuffix => "\x1b[96m",
            Self::ReferentStem => "\x1b[35m",
            Self::ReferentSuffix => "\x1b[95m",
            Self::ReferenceSlot => "\x1b[97m",
            Self::String => "\x1b[33m",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};
    use jbotci_morphology::{
        GlideMark, PhonemeRenderOptions, StressMark, segment_words_with_modifiers,
    };
    use jbotci_syntax::parse_syntax_tree;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn text_projection_unwraps_only_one_collection_layer() {
        let inner = TreeValue::Collection(vec![TreeValue::Word {
            constructor: "Cmavo",
            phonemes: "i".to_owned(),
            span: None,
            elided: false,
            provenance_leaf: None,
        }]);
        let nested = TreeValue::Collection(vec![inner.clone()]);
        let with_empty_ids = TreeValue::Collection(vec![TreeValue::Syntax {
            syntax_ids: Vec::new(),
            value: Box::new(inner.clone()),
        }]);
        assert_eq!(project_text_tree(nested), inner);
        assert_eq!(project_text_tree(with_empty_ids), inner);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn deep_text_projection_completes_on_a_small_stack() {
        let mut value = TreeValue::Text("mi".into());
        for _ in 0..4_096 {
            value = TreeValue::Node(TreeNode {
                constructor: "TextBody",
                provenance_node: None,
                entries: vec![TreeEntry {
                    field: None,
                    provenance_item: None,
                    value,
                }],
            });
        }
        std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(move || project_text_tree(value))
            .expect("spawn deep text projection")
            .join()
            .expect("deep text projection completes");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn deep_indicator_projection_completes_on_a_small_stack() {
        let mi = Word::from_kind(
            WordKind::Cmavo,
            Phonemes::from_canonical("mi".to_owned()).unwrap(),
            SourceSpan::new(None, 0, 2, 0, 2).unwrap(),
        );
        let ui = Word::from_kind(
            WordKind::Cmavo,
            Phonemes::from_canonical("ui".to_owned()).unwrap(),
            SourceSpan::new(None, 3, 5, 3, 5).unwrap(),
        );
        let mut value = WithIndicators::bare(WordLike::bare(mi));
        for _ in 0..4_096 {
            value = WithIndicators::with_indicator(value, ui.clone(), None);
        }
        let request = crate::budget::RequestOutput::for_text(
            crate::budget::ByteLimit::new(usize::MAX).unwrap(),
        );
        std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(move || {
                with_indicators_tree_value(
                    &value,
                    "mi ui",
                    TreeRenderOptions::default(),
                    &request.projection(),
                )
            })
            .expect("spawn deep indicator projection")
            .join()
            .expect("deep indicator projection completes")
            .expect("deep indicator projection succeeds");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_quoted_tree_literal_keeps_the_original_control() {
        let value = TreeValue::Verbatim {
            text: "a\u{1b}b\u{7f}\u{85}c".to_owned().into(),
            span: None,
            provenance_leaf: None,
        };
        for color in [false, true] {
            let output = render_tree_value_with_options(
                &value,
                TreeRenderOptions {
                    color,
                    ..TreeRenderOptions::default()
                },
                None,
            );
            assert!(output.contains("\\u001b"), "{output:?}");
            assert!(output.contains('\u{7f}'), "{output:?}");
            assert!(output.contains('\u{85}'), "{output:?}");
            let plain = strip_style(&output);
            let literal = quoted_literal(&plain);
            let decoded: String = serde_json::from_str(literal).expect("decode literal");
            assert_eq!(decoded, "a\u{1b}b\u{7f}\u{85}c");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_basic_tree_with_primary_collapse() {
        let output = render("mi klama", false);
        assert_eq!(
            output,
            "BridiWithLeadingTerms {\n  leading_terms: [\n    Cmavo \"mi\",\n  ],\n  bridi_tail: Gismu \"kláma\",\n}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn option_b_tree_projection_bounds_match_the_round_two_probes() {
        for body_size in [73, 74] {
            let source = format!(
                "{}zoi gy. {} .gy.",
                "zo mi .i ".repeat(24),
                "x".repeat(body_size)
            );
            let words = segment_words_with_modifiers(&source).unwrap();
            let valid = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
                &words,
                &source,
                &jbotci_syntax::ParseOptions::default(),
            )
            .unwrap();
            let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
                &words,
                &source,
                &jbotci_syntax::ParseOptions::default(),
            )
            .unwrap();
            for path in 0..4 {
                let render = |limit| match path {
                    0 => crate::pretty_morphology_brackets_with_limit(
                        &words,
                        &source,
                        crate::BracketRenderOptions::default(),
                        limit,
                        &jbotci_interrupt::CancellationToken::never(),
                    ),
                    1 => pretty_generated_model_tree_with_limit(
                        &valid,
                        &source,
                        TreeRenderOptions::default(),
                        limit,
                        &jbotci_interrupt::CancellationToken::never(),
                    ),
                    2 => crate::pretty_recovered_syntax_tree_with_limit(
                        &recovered,
                        &source,
                        TreeRenderOptions::default(),
                        limit,
                    ),
                    _ => pretty_morphology_tree_with_limit(
                        &words,
                        &source,
                        TreeRenderOptions::default(),
                        limit,
                        &jbotci_interrupt::CancellationToken::never(),
                    ),
                };
                let full = render(ByteLimit::new(100_000).unwrap()).unwrap();
                if body_size == 73 {
                    assert_eq!(full.len(), [352, 3_263, 3_263, 1_888][path]);
                }
                let (result, counts) =
                    crate::measurement::measure(|| render(ByteLimit::new(200).unwrap()));
                assert!(matches!(result, Err(OutputError::Limit { .. })));
                assert_eq!(counts.quote_copies, [0, 2, 2, 2][path], "path={path}");
                assert_eq!(counts.error_copies, 0, "path={path}");
                // A tree converts the phonemes of each word once, when it
                // builds the leaf. It keeps the phoneme value until then.
                assert_eq!(
                    counts.phoneme_conversions,
                    [55, 75, 75, 75][path],
                    "path={path} body={body_size}"
                );
                if path == 0 {
                    assert_eq!(counts.sink_events, 144);
                } else {
                    assert_eq!(counts.sink_events, 0, "path={path}");
                }
                println!(
                    "option-b-probe path={path} body={body_size} phonemes={} quotes={} errors={} sinks={}",
                    counts.phoneme_conversions,
                    counts.quote_copies,
                    counts.error_copies,
                    counts.sink_events
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tree_clones_and_the_response_writer_share_live_capacity() {
        let body = "x".repeat(73);
        let source = format!("zoi gy. {body} .gy.");
        let words = segment_words_with_modifiers(&source).expect("morphology");
        let request = crate::budget::RequestOutput::for_text(ByteLimit::new(1_000).unwrap());
        let value = collapse_value(
            morphology_tree_value(
                &words[0],
                &source,
                TreeRenderOptions::default(),
                &request.projection(),
            )
            .expect("tree projection"),
        );
        assert_eq!(request.capacity().current, 73);
        assert_eq!(request.capacity().peak, 146);
        let mut output = request.response().writer();
        output.write_all(b"ok").unwrap();
        assert_eq!(request.capacity().current, 75);
        drop(output);
        assert_eq!(request.capacity().current, 73);
        drop(value);
        assert_eq!(request.capacity().current, 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_keeps_replacement_quote_and_empty_run_markers() {
        for (source, expected) in [
            (
                "le'ai",
                "[\n  ReplacementQuote @[0‥5) {\n    lehai: Cmavo @[0‥5) \"le'aĭ\",\n  },\n]",
            ),
            (
                "lo'ai le'ai",
                concat!(
                    "[\n",
                    "  ReplacementQuote @[0‥11) {\n",
                    "    ReplacementQuoteRun @[0‥5) {\n",
                    "      marker: Cmavo @[0‥5) \"lo'aĭ\",\n",
                    "    },\n",
                    "    lehai: Cmavo @[6‥11) \"le'aĭ\",\n",
                    "  },\n",
                    "]",
                ),
            ),
        ] {
            let words = segment_words_with_modifiers(source).expect("morphology");
            let tree = pretty_morphology_tree_with_options(
                &words,
                source,
                TreeRenderOptions {
                    show_spans: true,
                    ..TreeRenderOptions::default()
                },
            )
            .expect("morphology tree");
            assert_eq!(tree, expected, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn marker_only_paragraph_keeps_niho_in_tree_and_recovered_json() {
        let source = "mi klama ni'o";
        let strict = render(source, false);
        assert!(strict.contains("Paragraph {\n      niho: [\n        Cmavo \"ni'o\","));

        let source = "mi klama ni'o toi";
        let words = segment_words_with_modifiers(source).expect("morphology");
        let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &jbotci_syntax::ParseOptions::default(),
        )
        .expect("recovered syntax");
        assert_eq!(recovered.errors.len(), 1);
        let tree = crate::pretty_recovered_syntax_tree_with_options(
            &recovered,
            source,
            TreeRenderOptions::default(),
        )
        .expect("recovered tree");
        assert!(tree.contains("Paragraph {"), "{tree}");
        assert!(tree.contains("niho: ["), "{tree}");
        assert!(tree.contains("Cmavo \"ni'o\""), "{tree}");
        let json = crate::compact_recovered_syntax_json_string_with_options(
            &recovered,
            crate::JsonRenderOptions::default(),
        )
        .expect("recovered JSON");
        let value: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        let paragraph =
            &value["paragraphs"]["TextParagraphWithAdditionalNiho"]["additional_niho"][0];
        assert_eq!(
            paragraph["niho"],
            serde_json::json!([{"Plain": {"PlainWord": {"Cmavo": {"phonemes": "ni'o", "span": [9, 13]}}}}]),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn terminal_field_elided_vau_keeps_chain_continuation() {
        let source = "mi klama gi'e cadzu";
        let words = segment_words_with_modifiers(source).expect("morphology");
        let parsed = parse_syntax_tree(&words).expect("syntax");
        let tree = pretty_generated_model_tree_with_options(
            &parsed.parse_tree,
            source,
            TreeRenderOptions {
                show_elided: true,
                show_spans: true,
                ..TreeRenderOptions::default()
            },
        )
        .expect("tree");
        assert!(
            tree.contains(concat!(
                "    BridiTailContinuation @[19‥19) {\n",
                "      vau: Cmavo @[19‥19) \"vaŭ\",\n",
                "    },",
            )),
            "{tree}",
        );
        assert!(!tree.contains("\n    Cmavo @[19‥19) \"vaŭ\""), "{tree}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn terminal_field_word_and_recovery_error_keeps_vocative() {
        let source = "coi toi";
        let words = segment_words_with_modifiers(source).expect("morphology");
        let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &jbotci_syntax::ParseOptions::default(),
        )
        .expect("recovered syntax");
        assert_eq!(recovered.errors.len(), 1);
        let tree = crate::pretty_recovered_syntax_tree_with_options(
            &recovered,
            source,
            TreeRenderOptions::default(),
        )
        .expect("recovered tree");
        assert_eq!(
            tree,
            concat!(
                "CoiVocativeMarkerWords {\n",
                "  first_coi: Cmavo \"coĭ\",\n",
                "  first_nai: Error \"toi\",\n",
                "}",
            ),
        );

        let json = crate::compact_recovered_syntax_json_string_with_options(
            &recovered,
            crate::JsonRenderOptions::default(),
        )
        .expect("recovered JSON");
        let value: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        let vocative = &value["leading_free_modifiers"][0]["VocativeFreeModifier"]["vocative_markers"]
            ["CoiVocativeMarkerWords"];
        assert_eq!(
            vocative["first_coi"]["Plain"]["PlainWord"]["Cmavo"],
            serde_json::json!({"phonemes": "coĭ", "span": [0, 3]})
        );
        assert_eq!(vocative["first_nai"]["value"], serde_json::Value::Null);
        let first_nai_err = &vocative["first_nai"]["prefix"][0]["Error"];
        assert_eq!(first_nai_err["kind"], "skipped-tokens");
        assert_eq!(
            first_nai_err["tokens"][0]["Plain"]["PlainWord"]["Cmavo"],
            serde_json::json!({"phonemes": "toĭ", "span": [4, 7]})
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chain_link_split_preserves_prefix_element_suffix_order() {
        let parts = split_chain_link_node_tree_value(
            TreeNode {
                constructor: "Link",
                provenance_node: None,
                entries: vec![
                    TreeEntry {
                        field: Some(TreeField::ordinary("prefix")),
                        provenance_item: None,
                        value: TreeValue::Text("before".to_owned().into()),
                    },
                    TreeEntry {
                        field: Some(TreeField::ordinary("element")),
                        provenance_item: None,
                        value: TreeValue::Text("middle".to_owned().into()),
                    },
                    TreeEntry {
                        field: Some(TreeField::ordinary("suffix")),
                        provenance_item: None,
                        value: TreeValue::Text("after".to_owned().into()),
                    },
                ],
            },
            |_, label| label == "element",
        );

        assert_eq!(
            parts,
            vec![
                TreeValue::Node(TreeNode {
                    constructor: "Link",
                    provenance_node: None,
                    entries: vec![TreeEntry {
                        field: Some(TreeField::ordinary("prefix")),
                        provenance_item: None,
                        value: TreeValue::Text("before".to_owned().into()),
                    }],
                }),
                TreeValue::Text("middle".to_owned().into()),
                TreeValue::Node(TreeNode {
                    constructor: "Link",
                    provenance_node: None,
                    entries: vec![TreeEntry {
                        field: Some(TreeField::ordinary("suffix")),
                        provenance_item: None,
                        value: TreeValue::Text("after".to_owned().into()),
                    }],
                }),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn colorizes_tree_tokens() {
        let output = render("mi klama", true);
        assert!(output.contains("\x1b[94mBridiWithLeadingTerms\x1b[39m"));
        assert!(output.contains("\x1b[32mleading_terms\x1b[39m"));
        assert!(output.contains("\x1b[33m\"mi\"\x1b[39m"));
        assert!(output.contains("\x1b[94mCmavo\x1b[39m"));
        assert!(output.contains("\x1b[90m{\x1b[39m"));
        assert!(output.contains("\x1b[90m[\x1b[39m"));
        assert!(output.contains("\x1b[90m]\x1b[39m"));
        assert!(!output.contains("\x1b[36m"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn colorizes_visible_span_markers_with_white_offsets() {
        let output = run_on_normal_stack(|| {
            let words = segment_words_with_modifiers("mi klama").expect("morphology");
            let parsed = parse_syntax_tree(&words).expect("syntax");
            pretty_generated_model_tree_with_options(
                &parsed.parse_tree,
                "mi klama",
                TreeRenderOptions {
                    color: true,
                    show_spans: true,
                    ..TreeRenderOptions::default()
                },
            )
            .expect("tree render")
        });

        assert!(output.contains(
            "\x1b[90m@\x1b[39m\x1b[90m[\x1b[39m\x1b[37m0\x1b[39m\x1b[90m‥\x1b[39m\x1b[37m8\x1b[39m\x1b[90m)\x1b[39m"
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn colorizes_reference_names_by_direction() {
        let output = render_refs_with_options(
            "mi klama do i do klama mi",
            TreeRenderOptions {
                color: true,
                show_refs: true,
                ..TreeRenderOptions::default()
            },
        );

        assert!(output.contains("\x1b[35mk\x1b[39m\x1b[95m₁\x1b[39m"));
        assert!(output.contains("\x1b[36mk\x1b[39m\x1b[96m₁\x1b[39m"));
        assert!(output.contains("\x1b[90m⟨\x1b[39m\x1b[97m1\x1b[39m\x1b[90m⟩\x1b[39m"));
        assert!(output.contains("\x1b[90m→\x1b[39m"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_translated_references_on_generated_tree_output() {
        let output = render_generated_refs("mi klama do i do klama mi");

        assert!(output.contains("k₁⟨1⟩→ Cmavo \"mi\""));
        assert!(output.contains("Gismu \"kláma\" →k₁"));
        assert!(output.contains("k₂⟨2⟩→ Cmavo \"mi\""));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn keeps_free_modifiers_label_when_present() {
        let output = render("mi klama to coi toi", false);
        assert!(output.contains("free_modifiers: ["));
        assert!(output.contains("ParentheticalText {"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_compound_word_like_values_as_structured_nodes() {
        let zo = render("zo broda cu melbi", false);
        assert!(zo.contains("QuotedWord {"));
        assert!(zo.contains("Cmavo \"zo\""));
        assert!(zo.contains("Gismu \"bróda\""));

        let zoi = render("zoi gy hello gy cu melbi", false);
        assert!(zoi.contains("DelimitedNonLojbanQuote {"));
        assert!(zoi.contains("quoted_text: Verbatim \"hello\""));

        let lohu = render("lo'u mi klama le'u cu melbi", false);
        assert!(lohu.contains("QuotedWords {"));
        assert!(lohu.contains("Gismu \"kláma\""));

        let bu = render("abu cu lerfu", false);
        assert!(bu.contains("LerfuWord {"));
        assert!(bu.contains("bu: Cmavo \"bu\""));

        let zei = render("mi broda zei brode", false);
        assert!(zei.contains("ZeiCompound {"));
        assert!(zei.contains("Gismu \"bróde\""));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_single_line_when_indent_is_zero() {
        run_on_normal_stack(|| {
            let words = segment_words_with_modifiers("mi klama").expect("morphology");
            let parsed = parse_syntax_tree(&words).expect("syntax");
            let output = pretty_generated_model_tree_with_options(
                &parsed.parse_tree,
                "mi klama",
                TreeRenderOptions {
                    color: false,
                    indent: crate::Indentation::compact(),
                    ..TreeRenderOptions::default()
                },
            )
            .expect("tree render");
            assert_eq!(
                output,
                r#"BridiWithLeadingTerms{leading_terms:[Cmavo "mi"],bridi_tail:Gismu "kláma"}"#
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_resolved_references_in_tree_output() {
        let output = render_refs("mi klama le zarci i do klama ri", true);
        assert_eq!(
            output,
            "ParagraphStatementSequence @[0‥31) {\n  BridiWithLeadingTerms @[0‥17) {\n    leading_terms: [\n      k₁⟨1⟩→ Cmavo @[0‥2) \"mi\",\n    ],\n    bridi_tail: SelbriSimpleBridiTail @[3‥17) {\n      selbri: Gismu @[3‥8) \"kláma\" →k₁,\n      terms: [\n        k₁⟨2⟩→ ri₁→ DescriptorWithGadriSumti @[9‥17) {\n          description: Cmavo @[9‥11) \"le\",\n          tail: DescriptionTail @[12‥17) {\n            leading_tail_elements: LeadingDescriptionTailElements {},\n            tail: Gismu @[12‥17) \"zárci\",\n          },\n        },\n      ],\n    },\n  },\n  following: [\n    ParagraphStatement @[18‥31) {\n      i: Cmavo @[18‥19) \"i\",\n      BridiWithLeadingTerms @[20‥31) {\n        leading_terms: [\n          k₂⟨1⟩→ Cmavo @[20‥22) \"do\",\n        ],\n        bridi_tail: SelbriSimpleBridiTail @[23‥31) {\n          selbri: Gismu @[23‥28) \"kláma\" →k₂,\n          terms: [\n            k₂⟨2⟩→ Cmavo @[29‥31) \"ri\" →ri₁,\n          ],\n        },\n      },\n    },\n  ],\n}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_ascii_references_spans_and_phonemes() {
        let output = render_refs_with_options(
            "mi klama le zarci i do klama ri",
            TreeRenderOptions {
                glyphs: GlyphStyle::Ascii,
                show_spans: true,
                show_refs: true,
                phonemes: PhonemeRenderOptions {
                    mark_stress: StressMark::None,
                    mark_glides: GlideMark::None,
                },
                ..TreeRenderOptions::default()
            },
        );

        assert!(output.contains("k1<1>-> Cmavo @[0..2) \"mi\""));
        assert!(output.contains("Gismu @[3..8) \"klama\" ->k1"));
        assert!(output.contains("k1<2>-> ri1-> DescriptorWithGadriSumti"));
        assert!(output.contains("Cmavo @[29..31) \"ri\" ->ri1"));
        assert!(!output.contains('→'));
        assert!(!output.contains('⟨'));
        assert!(!output.contains('⟩'));
        assert!(!output.contains('‥'));
        assert!(!output.contains('á'));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_only_base_frame_for_converted_selbri() {
        let output = render_refs("mi se klama do", false);
        assert!(output.contains("k⟨2⟩→ Cmavo \"mi\""));
        assert!(output.contains("k⟨1⟩→ Cmavo \"do\""));
        assert!(output.contains("Gismu \"kláma\" →k"));
        assert!(!output.contains("s⟨"));
        assert!(!output.contains("Cmavo \"se\" →"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_duplicate_place_fillers_with_same_label() {
        let output = render_refs("fa mi fa do klama", false);
        assert_eq!(output.matches("k⟨1⟩→ Cmavo").count(), 2);
        assert!(output.contains("Gismu \"kláma\" →k"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_modal_place_labels() {
        let output = render_refs("mi ta'i do klama", false);
        assert!(output.contains("k⟨ta'i⟩→ Cmavo \"do\""));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn model_notation_preserves_reference_identity_and_modal_slots() {
        let options = TreeRenderOptions {
            show_refs: true,
            place_notation: crate::PlaceNotation::Model,
            ..TreeRenderOptions::default()
        };
        let output = render_refs_with_options("mi klama do i do klama mi", options);
        assert!(output.contains("k₁:x1→ Cmavo \"mi\""), "{output}");
        assert!(output.contains("Gismu \"kláma\" →k₁"), "{output}");
        assert!(output.contains("k₂:x2→ Cmavo \"mi\""), "{output}");
        let output = render_refs_with_options("mi klama le zarci i do klama ri", options);
        assert!(
            output.contains("k₁:x2→ ri₁→ DescriptorWithGadriSumti"),
            "{output}"
        );
        assert!(output.contains("Cmavo \"ri\" →ri₁"), "{output}");
        let output = render_refs_with_options("mi ta'i do klama", options);
        assert!(output.contains("k⟨ta'i⟩→ Cmavo \"do\""), "{output}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reused_join_shows_only_available_origins() {
        let text = render_refs("mi klama be ta be'o je tavla ti .i do go'i tu", false);
        assert!(text.contains("k⟨3⟩→ t⟨2⟩→ Cmavo \"tu\""), "{text}");
        for input in [
            "mi prami be do .i ti klama je go'i ta",
            "mi prami be do .i ti go'i je klama ta",
        ] {
            let text = render_refs(input, false);
            assert!(text.contains("k⟨2⟩→ Cmavo \"ta\""), "{text}");
            assert!(!text.contains("⟨3⟩"), "{text}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn saved_joins_filter_the_final_dictionary_place() {
        for (input, word, marks) in [
            ("mi prami be do .i ti se go'i je klama ta", "ti", "k⟨1⟩→"),
            ("mi prami be do .i ti klama je se go'i ta", "ti", "k⟨1⟩→"),
            (
                "mi prami cei broda do .i ti te broda je klama ta",
                "ti",
                "k⟨1⟩→",
            ),
            ("mi prami do .i ti go'i je prami ta tu", "tu", ""),
            ("mi prami je prami do .i ti go'i ta tu", "tu", ""),
            (
                "mi klama be ta be'o je pu'u do cadzu kei ti .i do go'i tu",
                "tu",
                "⟨3⟩→",
            ),
            (
                "mi klama je tavla ti .i do go'i je prami tu ko'a",
                "ko'a",
                "k⟨3⟩→ t⟨3⟩→",
            ),
        ] {
            let text = render_refs(input, false);
            let line = text
                .lines()
                .find(|l| l.contains(&format!("Cmavo {word:?}")))
                .unwrap();
            assert!(line.contains(marks), "{input}: {line}");
            assert_eq!(
                line.matches("⟨").count(),
                marks.matches("⟨").count(),
                "{input}: {line}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reuse_marks_only_the_dictionary_places_below_jai() {
        for (input, expected) in [
            (
                "mi jai se krinu ti .i do go'i ta fai ko'a",
                &[("do", ""), ("ta", "1"), ("ko'a", "2")][..],
            ),
            (
                "mi jai se krinu ti .i do se go'i ta",
                &[("do", "1"), ("ta", "")][..],
            ),
            (
                "mi jai se krinu cei broda ti .i do broda ta",
                &[("do", ""), ("ta", "1")][..],
            ),
            (
                "mi jai se krinu ti .i do go'i ta .i lo se go'i ku .e lo go'i ku melbi",
                &[("do", ""), ("ta", "1")][..],
            ),
            (
                "mi jai gau se krinu ti .i do go'i ta fai ko'a",
                &[("do", "gau"), ("ta", "1"), ("ko'a", "2")][..],
            ),
            (
                "mi jai rinka ti .i do go'i ta",
                &[("do", ""), ("ta", "2")][..],
            ),
            (
                "mi jai se krinu cei bu'a ti .i do bu'a ta",
                &[("do", ""), ("ta", "1")][..],
            ),
            (
                "mi jai se krinu ti .i do go'i ta",
                &[("do", ""), ("ta", "1")][..],
            ),
        ] {
            let text = render_refs(input, false);
            for &(target, slot) in expected {
                let line = text
                    .lines()
                    .find(|l| l.contains(&format!("Cmavo {target:?}")))
                    .unwrap();
                let slot = if slot == "gau" { "gaŭ" } else { slot };
                assert_eq!(
                    line.matches('⟨').count(),
                    usize::from(!slot.is_empty()),
                    "{input}: {line}"
                );
                assert!(
                    slot.is_empty() || line.contains(&format!("⟨{slot}⟩")),
                    "{input}: {line}"
                );
            }
        }
        for (input, mark) in [
            ("mi klama ti .i do go'i ta fai ko'a", "⟨fai⟩"),
            ("mi klama be fai ti .i do go'i ta", r#"⟨2⟩→ Cmavo "ta""#),
            ("mi klama ti .i do go'i ta bau ko'a", "⟨baŭ⟩"),
            (
                "mi jai rinka je klama ti .i do go'i ta",
                r#"k⟨1⟩→ Cmavo "do""#,
            ),
        ] {
            assert!(render_refs(input, false).contains(mark), "{input}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reused_marks_keep_dictionary_origins_and_promoted_modals() {
        let text = render_refs("mi klama be ta be'o je prami do .i ti go'i tu ko'a", false);
        for mark in [
            r#"k⟨1⟩→ p⟨1⟩→ Cmavo "ti""#,
            r#"k⟨3⟩→ p⟨2⟩→ Cmavo "tu""#,
            r#"k⟨4⟩→ Cmavo "ko'a""#,
        ] {
            assert!(text.contains(mark), "{text}");
        }
        let text = render_refs(
            "la .lojban. jai bau cusku ti fai mi .i la .gliban. go'i ta fai do",
            false,
        );
        for mark in [
            "⟨baŭ⟩→ NameSumti",
            r#"c⟨1⟩→ Cmavo "do""#,
            r#"c⟨2⟩→ Cmavo "ta""#,
        ] {
            assert!(text.contains(mark), "{text}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_marks_are_plain() {
        for (input, marks) in [
            (
                "mi pe'e ja do ce'e lo zarci cu klama lo briju",
                "k⟨2⟩→ k⟨3⟩→",
            ),
            (
                "mi pe'e ja do ce'e ti cu klama je prami ta",
                "k⟨2⟩→ k⟨3⟩→ p⟨2⟩→",
            ),
            (
                "mi pe'e ja do ce'e ti cu klama je tavla ta",
                "k⟨2⟩→ k⟨3⟩→ t⟨2⟩→ t⟨3⟩→",
            ),
            ("mi klama je cadzu ti", "c⟨2⟩→ k⟨2⟩→"),
        ] {
            let text = render_refs(input, false);
            assert_eq!(text.matches(marks).count(), 1, "{text}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn linked_terms_render_dictionary_places() {
        let output = render_refs("mi klama be ta be'o fe ti", false);
        for (word, place) in [("mi", 1), ("ta", 2), ("ti", 3)] {
            assert!(
                output.contains(&format!("k⟨{place}⟩→ Cmavo {word:?}")),
                "{output}"
            );
        }
        assert_eq!(output.matches("⟨").count(), 3);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ka_renders_only_the_places_of_its_body() {
        for (input, places) in [
            ("ko'a ka mi djica ti", 2),
            ("ti ka mi djica ce'u kei tu", 2),
            ("mi djica lo ka ce'u klama kei be do", 3),
            ("mi djica lo ka ce'u klama kei be fa do", 3),
            ("mi djica lo ka ce'u klama be do be'o kei", 4),
        ] {
            let output = render_refs(input, false);
            assert_eq!(output.matches("⟨").count(), places, "{output}");
            assert!(output.contains("d⟨1⟩→ Cmavo \"mi\""), "{output}");
            assert!(output.contains("d⟨2⟩→"), "{output}");
            if input.contains("ce'u") {
                assert!(output.contains("ce'u₁→ AbstractionTanruUnit"), "{output}");
                assert!(output.contains("Cmavo \"ce'u\" →ce'u₁"), "{output}");
            }
            if input.contains("klama") {
                assert!(output.contains("k⟨1⟩→ Cmavo \"ce'u\""), "{output}");
                assert_eq!(output.contains("k⟨2⟩→ Cmavo \"do\""), places == 4);
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_governed_termset_anchor_as_modal_reference() {
        let text = render_refs("mi klama zu'a nu'i do la'u li mu nu'u ti", false);
        for mark in [
            r#"k⟨1⟩→ Cmavo "mi""#,
            r#"k⟨zu'a⟩→ Cmavo "do""#,
            "k⟨la'u⟩→",
            r#"k⟨2⟩→ Cmavo "ti""#,
        ] {
            assert!(text.contains(mark), "{text}");
        }
        assert_eq!(text.matches("⟨").count(), 4);
        let output = render_refs(
            "la .frank. sanli zu'a nu'i la .djordj. la'u lo mitre be li mu",
            false,
        );
        assert!(output.contains("s⟨zu'a⟩→ NameSumti"));
        assert!(!output.contains("s⟨2⟩→ NameSumti"));
        assert!(output.contains("s⟨la'u⟩→ DescriptorWithGadriSumti"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_relative_phrase_refs_as_marker_places() {
        let output = render_refs("le stizu pe mi cu blanu", false);
        assert!(output.contains("pe₁⟨1⟩→ DescriptorWithGadriSumti"));
        assert!(output.contains("pe₁⟨2⟩→ Cmavo \"mi\""));
        assert!(!output.contains("mi₁→ Description"));
        assert!(!output.contains("Cmavo \"mi\" →mi₁"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_duplicate_prefixes_across_repeated_words() {
        let output = render_refs("mi klama le karce be do i do klama le karce be mi", false);
        assert!(output.contains("Gismu \"kláma\" →kl₁"));
        assert!(output.contains("Gismu \"kláma\" →kl₂"));
        assert!(output.contains("Gismu \"kárce\" →ká₁"));
        assert!(output.contains("Gismu \"kárce\" →ká₂"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_resolved_discourse_reference_kinds() {
        let gohi = render_refs("mi klama .i go'i", false);
        assert!(gohi.contains("go'i₁→ Bridi"));
        assert!(gohi.contains("Cmavo \"go'i\" →go'i₁"));

        let goi = render_refs("le nanmu goi ko'a cu klama .i ko'a cadzu", false);
        assert!(goi.contains("Cmavo \"ko'a\" →ko'a₁"));
        assert!(goi.contains("Cmavo \"ko'a\" →ko'a₂"));
        assert!(goi.contains("ko'a₁→ ko'a₂→ DescriptorWithGadriSumti"));

        let cei = render_refs("mi broda cei klama do", false);
        assert!(cei.contains("k→ Bridi"));
        assert!(cei.contains("Gismu \"bróda\" →b"));
        assert!(!cei.contains("k→ Gismu \"bróda\""));
        assert!(cei.contains("Gismu \"kláma\" →k"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn omits_unresolved_and_vague_discourse_references() {
        let output = render_refs("ri klama .i ra klama .i ru klama", false);
        assert!(!output.contains("→ri"));
        assert!(!output.contains("→ra"));
        assert!(!output.contains("→ru"));
        assert!(!output.contains("ri₁→"));
        assert!(!output.contains("ra₁→"));
        assert!(!output.contains("ru₁→"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn quoted_tree_fits_exact_output_len_and_rejects_one_byte_short() {
        let source = format!("mi nelci zoi gy.{}.gy", "a".repeat(1_000));
        let full = assert_generated_tree_exact_fit_and_short(&source);
        assert!(full.len() <= 1_500, "unexpected tree len {}", full.len());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_lu_quotes_fit_exact_output_len_and_reject_one_byte_short() {
        let source = format!(
            "{}mi nelci zoi gy.{}.gy{}",
            "mi cusku lu ".repeat(8),
            "a".repeat(1_000),
            " li'u".repeat(8)
        );
        let full = assert_generated_tree_exact_fit_and_short(&source);
        let server_limit = ByteLimit::new(1_048_576).expect("positive server limit");
        run_on_normal_stack(move || {
            let words = segment_words_with_modifiers(&source).expect("morphology");
            let parsed = parse_syntax_tree(&words).expect("syntax");
            let rendered = pretty_generated_model_tree_with_limit(
                &parsed.parse_tree,
                &source,
                TreeRenderOptions::default(),
                server_limit,
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("8 nested lu quotes must fit in the default 1 MiB server limit");
            assert_eq!(rendered, full);
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn text_body_projection_fits_exact_output_len_and_rejects_one_byte_short() {
        let source = format!(
            "tu'e tu'e mi nelci zoi gy.{}.gy tu'u tu'u",
            "a".repeat(1_000)
        );
        assert_generated_tree_exact_fit_and_short(&source);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn single_na_fragment_custom_projection_fits_exact_output_len_and_rejects_one_byte_short() {
        let source = format!("na to mi nelci zoi gy.{}.gy toi", "a".repeat(1_000));
        assert_generated_tree_exact_fit_and_short(&source);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn linked_sumti_fragment_custom_projection_fits_exact_output_len_and_rejects_one_byte_short() {
        let source = format!("be zoi gy.{}.gy be'o", "a".repeat(1_000));
        assert_generated_tree_exact_fit_and_short(&source);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_valid_tree_delegation_fits_exact_output_len_and_rejects_one_byte_short() {
        let single = format!("mi nelci zoi gy.{}.gy", "a".repeat(1_000));
        let nested = format!(
            "{}mi nelci zoi gy.{}.gy{}",
            "mi cusku lu ".repeat(8),
            "a".repeat(1_000),
            " li'u".repeat(8)
        );
        for source in [single, nested] {
            run_on_normal_stack(move || {
                let words = segment_words_with_modifiers(&source).expect("morphology");
                let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
                    &words,
                    &source,
                    &jbotci_syntax::ParseOptions::default(),
                )
                .expect("recovered syntax");
                assert!(recovered.errors.is_empty());
                assert!(
                    recovered
                        .parse_tree
                        .as_ref()
                        .clone()
                        .try_into_valid()
                        .is_ok(),
                    "expected recovered parse to delegate to the valid tree path"
                );
                let options = TreeRenderOptions::default();
                let full =
                    crate::pretty_recovered_syntax_tree_with_options(&recovered, &source, options)
                        .expect("unrestricted recovered tree");
                let exact = ByteLimit::new(full.len()).expect("positive exact limit");
                let fitted = crate::pretty_recovered_syntax_tree_with_limit(
                    &recovered, &source, options, exact,
                )
                .expect("recovered valid tree must fit at its exact output length");
                assert_eq!(fitted, full);
                let short = ByteLimit::new(full.len() - 1).expect("positive short limit");
                let refused = crate::pretty_recovered_syntax_tree_with_limit(
                    &recovered, &source, options, short,
                );
                assert_eq!(refused, Err(OutputError::Limit { limit: short }));
            });
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn clean_recovered_trees_keep_reference_labels_at_both_public_boundaries() {
        for source in ["mi klama", "mi klama do i do klama mi"] {
            let words = segment_words_with_modifiers(source).expect("morphology");
            let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
                &words,
                source,
                &jbotci_syntax::ParseOptions::default(),
            )
            .expect("recovered syntax");
            assert!(recovered.errors.is_empty());
            let strict = recovered
                .parse_tree
                .as_ref()
                .clone()
                .try_into_valid()
                .expect("clean recovered tree");
            let options = TreeRenderOptions {
                show_refs: true,
                ..TreeRenderOptions::default()
            };
            let expected =
                crate::pretty_generated_model_tree_with_options(&strict, source, options)
                    .expect("strict tree");
            assert!(expected.contains('→'));
            assert_eq!(
                crate::pretty_recovered_syntax_tree_with_options(&recovered, source, options)
                    .expect("recovered tree"),
                expected
            );
            let exact = ByteLimit::new(expected.len()).expect("positive exact limit");
            assert_eq!(
                crate::pretty_recovered_syntax_tree_with_limit(&recovered, source, options, exact,)
                    .expect("exact fit"),
                expected
            );
            let short = ByteLimit::new(expected.len() - 1).expect("positive short limit");
            assert_eq!(
                crate::pretty_recovered_syntax_tree_with_limit(&recovered, source, options, short,),
                Err(OutputError::Limit { limit: short })
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn leading_i_before_niho_keeps_each_markers_connective_in_source_order() {
        let plain = "    LeadingIStatement {\n      i: Cmavo \"i\",\n    },";
        let connected = "    LeadingIStatement {\n      i: Cmavo \"i\",\n      connective: Cmavo \"je\",\n    },";
        let cases = [
            ("i i je ni'o mi klama", format!("{plain}\n{connected}")),
            ("i je i ni'o mi klama", format!("{connected}\n{plain}")),
        ];
        for (source, expected_markers) in cases {
            let output = render(source, false);
            let text = output
                .strip_prefix("Text {\n  leading_i_statements: [\n")
                .unwrap_or_else(|| panic!("missing leading I markers in:\n{output}"));
            let (markers, paragraphs) = text.split_once("\n  ],").expect("end of marker list");
            assert_eq!(markers, expected_markers, "{source}");
            assert_eq!(output.matches("Cmavo \"i\"").count(), 2, "{output}");
            assert_eq!(output.matches("Cmavo \"je\"").count(), 1, "{output}");
            assert!(paragraphs.contains("Cmavo \"ni'o\""), "{output}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn strict_and_recovered_trees_render_the_same_leading_i_markers() {
        let cases: [(&str, &[&str]); 10] = [
            (
                "i i je mi klama",
                &[
                    "leading_i_statements: [\n    LeadingIStatement {",
                    "connective: Cmavo \"je\"",
                ],
            ),
            (
                "i i ui je to do cadzu toi mi klama",
                &[
                    "i: WithIndicator {",
                    "indicator: Cmavo \"ŭi\"",
                    "connective: Cmavo \"je\"",
                    "free_modifiers: [",
                ],
            ),
            ("i i je ni'o mi klama", &["leading_i_statements: ["]),
            ("ni'o mi klama i do cadzu", &["following: ["]),
            (
                "tu'e i i je mi klama tu'u",
                &["Text {", "leading_i_statements: ["],
            ),
            ("lu i li'u", &["text: LeadingIStatement {"]),
            ("lu i je li'u", &["text: LeadingIStatement {"]),
            ("to i je toi mi klama", &["text: LeadingIStatement {"]),
            ("i", &["LeadingIStatement {"]),
            ("i je", &["LeadingIStatement {"]),
        ];
        for (source, expected) in cases {
            run_on_normal_stack(move || {
                let options = TreeRenderOptions::default();
                let syntax_options = jbotci_syntax::ParseOptions::default();
                let limit = crate::budget::ByteLimit::new(usize::MAX).expect("unlimited output");
                let words = segment_words_with_modifiers(source).expect("strict morphology");
                let parsed = parse_syntax_tree(&words).expect("strict syntax");
                let strict =
                    pretty_generated_model_tree_with_options(&parsed.parse_tree, source, options)
                        .expect("strict tree");

                let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
                    &words,
                    source,
                    &syntax_options,
                )
                .expect("recovery syntax");
                assert!(recovered.errors.is_empty(), "{source}");
                let rendered = render_recovered_generated_model_tree_with_limit(
                    &recovered, source, options, limit,
                )
                .expect("tree from recovery model");
                assert_eq!(strict, rendered, "{source}");

                let damaged = format!("{source} toi");
                let words = segment_words_with_modifiers(&damaged).expect("recovered morphology");
                let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
                    &words,
                    &damaged,
                    &syntax_options,
                )
                .expect("recovered syntax");
                assert_eq!(recovered.errors.len(), 1, "{damaged}");
                let rendered =
                    crate::pretty_recovered_syntax_tree_with_options(&recovered, &damaged, options)
                        .expect("recovered tree");
                for expected in expected {
                    let present = if matches!(source, "i" | "i je") {
                        rendered.starts_with(expected)
                    } else {
                        rendered.contains(expected)
                    };
                    assert!(present, "{damaged}: expected {expected:?} in:\n{rendered}");
                }
            });
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn niho_leading_connective_fits_exact_output_len_and_rejects_one_byte_short() {
        let top_level = format!(
            "i i fi'o broda be zoi gy.{}.gy be'o fe'u bo ni'o mi klama",
            "a".repeat(1_000)
        );
        let text_body = format!(
            "tu'e i i fi'o broda be zoi gy.{}.gy be'o fe'u bo ni'o mi klama tu'u",
            "a".repeat(1_000)
        );
        let quoted = "a".repeat(1_000);
        for source in [top_level, text_body] {
            let full = assert_generated_tree_exact_fit_and_short(&source);
            assert_eq!(full.matches(&quoted).count(), 1, "{full}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn elided_terminator_spans_and_multiple_na_render_with_exact_byte_limit() {
        let options = TreeRenderOptions {
            show_elided: true,
            show_spans: true,
            ..TreeRenderOptions::default()
        };
        let cases = [
            ("mi klama", "vau: Cmavo @[8‥8) \"vaŭ\""),
            ("lu mi klama", "lihu: Cmavo @[11‥11) \"li'u\""),
            ("tu'e mi klama", "tuhu: Cmavo @[13‥13) \"tu'u\""),
            ("tu'e", "tuhu: Cmavo @[4‥4) \"tu'u\""),
            ("be zoi gy. hi .gy", "beho: Cmavo @[17‥17) \"be'o\""),
            ("na na", "MultipleNaFragment @[0‥5)"),
        ];
        for (source, expected_fragment) in cases {
            run_on_normal_stack(move || {
                let words = segment_words_with_modifiers(source).expect("morphology");
                let parsed = parse_syntax_tree(&words).expect("syntax");
                let cancel = jbotci_interrupt::CancellationToken::never();
                let full =
                    pretty_generated_model_tree_with_options(&parsed.parse_tree, source, options)
                        .expect("unrestricted tree");
                assert!(
                    full.contains(expected_fragment),
                    "expected `{expected_fragment}` in:\n{full}"
                );
                let exact = ByteLimit::new(full.len()).expect("positive exact limit");
                let fitted = pretty_generated_model_tree_with_limit(
                    &parsed.parse_tree,
                    source,
                    options,
                    exact,
                    &cancel,
                )
                .expect("exact fit");
                assert_eq!(fitted, full);
                let short = ByteLimit::new(full.len() - 1).expect("positive short limit");
                assert_eq!(
                    pretty_generated_model_tree_with_limit(
                        &parsed.parse_tree,
                        source,
                        options,
                        short,
                        &cancel,
                    ),
                    Err(OutputError::Limit { limit: short })
                );
            });
        }
    }

    #[requires(!source.is_empty())]
    #[ensures(!ret.is_empty())]
    fn assert_generated_tree_exact_fit_and_short(source: &str) -> String {
        let source = source.to_owned();
        run_on_normal_stack(move || {
            let words = segment_words_with_modifiers(&source).expect("morphology");
            let parsed = parse_syntax_tree(&words).expect("syntax");
            let options = TreeRenderOptions::default();
            let cancel = jbotci_interrupt::CancellationToken::never();
            let full =
                pretty_generated_model_tree_with_options(&parsed.parse_tree, &source, options)
                    .expect("unrestricted tree");
            let exact = ByteLimit::new(full.len()).expect("positive exact limit");
            let fitted = pretty_generated_model_tree_with_limit(
                &parsed.parse_tree,
                &source,
                options,
                exact,
                &cancel,
            )
            .expect("tree must fit at its exact output length");
            assert_eq!(fitted, full);
            let short = ByteLimit::new(full.len() - 1).expect("positive short limit");
            let refused = pretty_generated_model_tree_with_limit(
                &parsed.parse_tree,
                &source,
                options,
                short,
                &cancel,
            );
            assert_eq!(refused, Err(OutputError::Limit { limit: short }));
            full
        })
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn strip_style(text: &str) -> String {
        let mut output = String::new();
        let mut characters = text.chars().peekable();
        while let Some(character) = characters.next() {
            if character == '\u{1b}' && characters.peek() == Some(&'[') {
                characters.next();
                for next in characters.by_ref() {
                    if next == 'm' {
                        break;
                    }
                }
                continue;
            }
            output.push(character);
        }
        output
    }

    #[requires(true)]
    #[ensures(ret.starts_with('"') && ret.ends_with('"'))]
    fn quoted_literal(text: &str) -> &str {
        let start = text.find('"').expect("opening quote");
        let bytes = text.as_bytes();
        let mut end = start + 1;
        while end < bytes.len() {
            if bytes[end] == b'\\' {
                end += 2;
                continue;
            }
            if bytes[end] == b'"' {
                return &text[start..=end];
            }
            end += 1;
        }
        panic!("closing quote");
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn render(text: &str, color: bool) -> String {
        let text = text.to_owned();
        run_on_normal_stack(move || {
            let words = segment_words_with_modifiers(&text).expect("morphology");
            let parsed = parse_syntax_tree(&words).expect("syntax");
            pretty_generated_model_tree_with_options(
                &parsed.parse_tree,
                &text,
                TreeRenderOptions {
                    color,
                    indent: crate::Indentation::default(),
                    ..TreeRenderOptions::default()
                },
            )
            .expect("tree render")
        })
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn render_refs(text: &str, show_spans: bool) -> String {
        render_refs_with_options(
            text,
            TreeRenderOptions {
                color: false,
                indent: crate::Indentation::default(),
                show_spans,
                show_refs: true,
                ..TreeRenderOptions::default()
            },
        )
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn render_refs_with_options(text: &str, options: TreeRenderOptions) -> String {
        let text = text.to_owned();
        run_on_normal_stack(move || {
            let words = segment_words_with_modifiers(&text).expect("morphology");
            let parsed = parse_syntax_tree(&words).expect("syntax");
            pretty_generated_model_tree_with_options(&parsed.parse_tree, &text, options)
                .expect("tree render")
        })
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn render_generated_refs(text: &str) -> String {
        let text = text.to_owned();
        run_on_normal_stack(move || {
            let words = segment_words_with_modifiers(&text).expect("morphology");
            let parsed = parse_syntax_tree(&words).expect("syntax");
            pretty_generated_model_tree_with_options(
                &parsed.parse_tree,
                &text,
                TreeRenderOptions {
                    color: false,
                    indent: crate::Indentation::default(),
                    show_refs: true,
                    ..TreeRenderOptions::default()
                },
            )
            .expect("generated tree refs render")
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn run_on_normal_stack<R: Send>(f: impl FnOnce() -> R + Send) -> R {
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .name("jbotci-output-tree-test".to_owned())
                .stack_size(16 * 1024 * 1024)
                .spawn_scoped(scope, f)
                .expect("spawn normal-stack output test thread")
                .join()
                .expect("normal-stack output test thread panicked")
        })
    }
}
