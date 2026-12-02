//! Renderer for the source-backed syntax tree output format.

use crate::budget::{BudgetedWriter, ByteLimit, OutputBudget};
use std::io::Write;
use std::sync::Arc;

#[allow(unused_imports)]
use bityzba::{contract_trait, data, ensures, expensive_ensures, invariant, new, requires};
use jbotci_morphology::{
    Cmavo, Phonemes, TreeNode as MorphologyTreeNode, Word, WordKind, WordLike,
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
use jbotci_syntax::{
    RecoveredSyntaxParse, SyntaxError, Token, WithIndicators, WithIndicatorsData,
    elidable_terminator_for_absent_field_ref,
};
use jbotci_tree::{FieldRef, RecoveryItemState, RecoveryProjection, TreeVisitor};
use serde::Serialize;

use crate::references::{ReferenceDisplayModel, ReferenceName};
use crate::{GlyphStyle, Indentation, OutputError, TreeRenderOptions};

#[derive(Debug)]
#[invariant(true)]
pub struct GeneratedReferenceDisplay<'tree> {
    pub analysis: GeneratedReferenceAnalysis<'tree>,
    pub references: ReferenceDisplayModel,
}
#[invariant(true)]
pub(crate) struct TreeEntry {
    pub(crate) label: Option<&'static str>,
    pub(crate) value: TreeValue,
}

#[invariant(true)]
pub(crate) struct TreeNode {
    pub(crate) constructor: &'static str,
    pub(crate) entries: Vec<TreeEntry>,
}

#[invariant(error_index < diagnostic_count, "recovery error indices must resolve to a diagnostic")]
#[invariant(!diagnostic_code.is_empty(), "recovery errors must identify their diagnostic")]
#[invariant(!expected.is_empty(), "recovery errors must describe what was expected")]
#[invariant(span.is_some_and(|(start, end)| start <= end && (start == end) == text.is_empty()), "zero-width recovery markers have no source text")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecoveryTreeError {
    pub(crate) text: String,
    pub(crate) span: Option<(usize, usize)>,
    pub(crate) error_index: usize,
    pub(crate) diagnostic_count: usize,
    pub(crate) diagnostic_code: String,
    pub(crate) expected: Vec<String>,
}

#[invariant(true)]
#[invariant(::Node(..) => true)]
#[invariant(::Collection(..) => true)]
#[invariant(::Syntax { .. } => true)]
#[invariant(::Word => true)]
#[invariant(::Verbatim => true)]
#[invariant(::Error { .. } => true)]
#[invariant(::Text(..) => true)]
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
    },
    Verbatim {
        text: String,
        span: Option<(usize, usize)>,
    },
    Error {
        error: RecoveryTreeError,
    },
    Text(String),
    Span {
        byte_start: usize,
        byte_end: usize,
        char_start: usize,
        char_end: usize,
    },
}

impl Clone for TreeEntry {
    #[requires(true)]
    #[ensures(true)]
    fn clone(&self) -> Self {
        jbotci_tree::with_tree_stack(|| Self {
            label: self.label,
            value: self.value.clone(),
        })
    }
}

impl PartialEq for TreeEntry {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        jbotci_tree::with_tree_stack(|| self.label == other.label && self.value == other.value)
    }
}

impl Eq for TreeEntry {}

impl std::fmt::Debug for TreeEntry {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        jbotci_tree::with_tree_stack(|| {
            formatter
                .debug_struct("TreeEntry")
                .field("label", &self.label)
                .field("value", &self.value)
                .finish()
        })
    }
}

impl Clone for TreeNode {
    #[requires(true)]
    #[ensures(true)]
    fn clone(&self) -> Self {
        jbotci_tree::with_tree_stack(|| Self {
            constructor: self.constructor,
            entries: self.entries.clone(),
        })
    }
}

impl PartialEq for TreeNode {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        jbotci_tree::with_tree_stack(|| {
            self.constructor == other.constructor && self.entries == other.entries
        })
    }
}

impl Eq for TreeNode {}

impl std::fmt::Debug for TreeNode {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        jbotci_tree::with_tree_stack(|| {
            formatter
                .debug_struct("TreeNode")
                .field("constructor", &self.constructor)
                .field("entries", &self.entries)
                .finish()
        })
    }
}

impl Clone for TreeValue {
    #[requires(true)]
    #[ensures(true)]
    fn clone(&self) -> Self {
        jbotci_tree::with_tree_stack(|| match self {
            Self::Node(node) => Self::Node(node.clone()),
            Self::Collection(items) => Self::Collection(items.clone()),
            Self::Syntax { syntax_ids, value } => Self::Syntax {
                syntax_ids: syntax_ids.clone(),
                value: value.clone(),
            },
            Self::Word {
                constructor,
                phonemes,
                span,
                elided,
            } => Self::Word {
                constructor,
                phonemes: phonemes.clone(),
                span: *span,
                elided: *elided,
            },
            Self::Verbatim { text, span } => Self::Verbatim {
                text: text.clone(),
                span: *span,
            },
            Self::Error { error } => Self::Error {
                error: error.clone(),
            },
            Self::Text(text) => Self::Text(text.clone()),
            Self::Span {
                byte_start,
                byte_end,
                char_start,
                char_end,
            } => Self::Span {
                byte_start: *byte_start,
                byte_end: *byte_end,
                char_start: *char_start,
                char_end: *char_end,
            },
        })
    }
}

impl PartialEq for TreeValue {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        jbotci_tree::with_tree_stack(|| match (self, other) {
            (Self::Node(left), Self::Node(right)) => left == right,
            (Self::Collection(left), Self::Collection(right)) => left == right,
            (
                Self::Syntax {
                    syntax_ids: left_ids,
                    value: left_value,
                },
                Self::Syntax {
                    syntax_ids: right_ids,
                    value: right_value,
                },
            ) => left_ids == right_ids && left_value == right_value,
            (
                Self::Word {
                    constructor: left_ctor,
                    phonemes: left_phonemes,
                    span: left_span,
                    elided: left_elided,
                },
                Self::Word {
                    constructor: right_ctor,
                    phonemes: right_phonemes,
                    span: right_span,
                    elided: right_elided,
                },
            ) => {
                left_ctor == right_ctor
                    && left_phonemes == right_phonemes
                    && left_span == right_span
                    && left_elided == right_elided
            }
            (
                Self::Verbatim {
                    text: left_text,
                    span: left_span,
                },
                Self::Verbatim {
                    text: right_text,
                    span: right_span,
                },
            ) => left_text == right_text && left_span == right_span,
            (Self::Error { error: left }, Self::Error { error: right }) => left == right,
            (Self::Text(left), Self::Text(right)) => left == right,
            (
                Self::Span {
                    byte_start: l_bs,
                    byte_end: l_be,
                    char_start: l_cs,
                    char_end: l_ce,
                },
                Self::Span {
                    byte_start: r_bs,
                    byte_end: r_be,
                    char_start: r_cs,
                    char_end: r_ce,
                },
            ) => l_bs == r_bs && l_be == r_be && l_cs == r_cs && l_ce == r_ce,
            _ => false,
        })
    }
}

impl Eq for TreeValue {}

impl std::fmt::Debug for TreeValue {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        jbotci_tree::with_tree_stack(|| match self {
            Self::Node(node) => formatter.debug_tuple("Node").field(node).finish(),
            Self::Collection(items) => formatter.debug_tuple("Collection").field(items).finish(),
            Self::Syntax { syntax_ids, value } => formatter
                .debug_struct("Syntax")
                .field("syntax_ids", syntax_ids)
                .field("value", value)
                .finish(),
            Self::Word {
                constructor,
                phonemes,
                span,
                elided,
            } => formatter
                .debug_struct("Word")
                .field("constructor", constructor)
                .field("phonemes", phonemes)
                .field("span", span)
                .field("elided", elided)
                .finish(),
            Self::Verbatim { text, span } => formatter
                .debug_struct("Verbatim")
                .field("text", text)
                .field("span", span)
                .finish(),
            Self::Error { error } => formatter
                .debug_struct("Error")
                .field("error", error)
                .finish(),
            Self::Text(text) => formatter.debug_tuple("Text").field(text).finish(),
            Self::Span {
                byte_start,
                byte_end,
                char_start,
                char_end,
            } => formatter
                .debug_struct("Span")
                .field("byte_start", byte_start)
                .field("byte_end", byte_end)
                .field("char_start", char_start)
                .field("char_end", char_end)
                .finish(),
        })
    }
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
    let reference_analysis = if options.show_refs {
        Some(reference_analysis_for_tree(tree, cancellation)?)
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
        &crate::budget::OutputBudget::new(limit),
        syntax_index,
    )?;
    cancellation.check().map_err(|_| OutputError::Interrupted)?;
    let references = reference_analysis
        .as_ref()
        .map(|analysis| ReferenceDisplayModel::new_generated(analysis, &value, source, options));
    render_tree_value_with_limit(&value, options, references.as_ref(), limit, cancellation)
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
/// An interrupt drops the index and the display. Callers do not receive a
/// partial marker list.
#[requires(true)]
#[ensures(true)]
pub fn generated_reference_display<'tree>(
    generated_tree: &'tree GeneratedTextSyntax,
    source: &str,
    options: TreeRenderOptions,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<GeneratedReferenceDisplay<'tree>, OutputError> {
    let reference_analysis = reference_analysis_for_tree(generated_tree, cancellation)?;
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
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<GeneratedReferenceAnalysis<'tree>, OutputError> {
    GeneratedReferenceAnalysis::analyze(tree, cancellation).map_err(|error| {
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
    Ok(generated_root_projection(
        generated_singular_text_field_projection(collapse_value(generated_syntax_tree_value(
            tree,
            source,
            options,
            leaf_budget,
            syntax_index,
        )?)),
    ))
}

#[requires(true)]
#[ensures(true)]
fn generated_root_projection(value: TreeValue) -> TreeValue {
    generated_singleton_collection_projection(value)
}

#[invariant(true)]
#[invariant(::Node { .. } => true)]
#[invariant(::Collection { .. } => true)]
#[invariant(::Syntax { .. } => true)]
enum SingularTextFrame {
    Node {
        constructor: &'static str,
        remaining: std::vec::IntoIter<TreeEntry>,
        current_label: Option<&'static str>,
        done: Vec<TreeEntry>,
    },
    Collection {
        remaining: std::vec::IntoIter<TreeValue>,
        done: Vec<TreeValue>,
    },
    Syntax {
        syntax_ids: Vec<RawSyntaxNodeId>,
    },
}

#[requires(true)]
#[ensures(true)]
fn generated_singular_text_field_projection(mut current: TreeValue) -> TreeValue {
    let mut stack: Vec<SingularTextFrame> = Vec::new();
    loop {
        let mut completed = loop {
            match current {
                TreeValue::Node(mut node) => {
                    let mut remaining = std::mem::take(&mut node.entries).into_iter();
                    if let Some(first) = remaining.next() {
                        stack.push(SingularTextFrame::Node {
                            constructor: node.constructor,
                            remaining,
                            current_label: first.label,
                            done: Vec::new(),
                        });
                        current = first.value;
                    } else {
                        break TreeValue::Node(node);
                    }
                }
                TreeValue::Collection(items) => {
                    let mut remaining = items.into_iter();
                    if let Some(first) = remaining.next() {
                        stack.push(SingularTextFrame::Collection {
                            remaining,
                            done: Vec::new(),
                        });
                        current = first;
                    } else {
                        break TreeValue::Collection(Vec::new());
                    }
                }
                TreeValue::Syntax { syntax_ids, value } => {
                    stack.push(SingularTextFrame::Syntax { syntax_ids });
                    current = *value;
                }
                TreeValue::Word { .. }
                | TreeValue::Verbatim { .. }
                | TreeValue::Error { .. }
                | TreeValue::Text(..)
                | TreeValue::Span { .. } => break current,
            }
        };

        loop {
            let Some(frame) = stack.pop() else {
                return completed;
            };
            match frame {
                SingularTextFrame::Node {
                    constructor,
                    mut remaining,
                    current_label,
                    mut done,
                } => {
                    let value = if current_label == Some("text") {
                        generated_singleton_collection_projection(completed)
                    } else {
                        completed
                    };
                    done.push(TreeEntry {
                        label: current_label,
                        value,
                    });
                    if let Some(next) = remaining.next() {
                        stack.push(SingularTextFrame::Node {
                            constructor,
                            remaining,
                            current_label: next.label,
                            done,
                        });
                        current = next.value;
                        break;
                    }
                    completed = TreeValue::Node(TreeNode {
                        constructor,
                        entries: done,
                    });
                }
                SingularTextFrame::Collection {
                    mut remaining,
                    mut done,
                } => {
                    done.push(completed);
                    if let Some(next) = remaining.next() {
                        stack.push(SingularTextFrame::Collection { remaining, done });
                        current = next;
                        break;
                    }
                    completed = TreeValue::Collection(done);
                }
                SingularTextFrame::Syntax { syntax_ids } => {
                    completed = syntax_value(syntax_ids, completed);
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_singleton_collection_projection(mut value: TreeValue) -> TreeValue {
    let mut syntax_layers = Vec::new();
    let mut current = loop {
        match value {
            TreeValue::Syntax {
                syntax_ids,
                value: inner,
            } => {
                syntax_layers.push(syntax_ids);
                value = *inner;
            }
            TreeValue::Collection(mut items) if items.len() == 1 => {
                break items.pop().expect("length checked");
            }
            other => break other,
        }
    };
    for syntax_ids in syntax_layers.into_iter().rev() {
        current = syntax_value(syntax_ids, current);
    }
    current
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
#[ensures(true)]
pub(crate) fn pretty_recovered_generated_model_tree_with_limit(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: TreeRenderOptions,
    limit: crate::budget::ByteLimit,
) -> Result<String, OutputError> {
    if let Ok(valid) = recovered.parse_tree.as_ref().clone().try_into_valid() {
        return pretty_generated_model_tree_with_limit(
            &valid,
            source,
            options,
            limit,
            &jbotci_interrupt::CancellationToken::never(),
        );
    }
    let value = recovered_generated_model_tree_value(
        recovered,
        source,
        options,
        &crate::budget::OutputBudget::new(limit),
    )?;
    render_tree_value_with_limit(
        &value,
        options,
        None,
        limit,
        &jbotci_interrupt::CancellationToken::never(),
    )
}

#[requires(!recovered.errors.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub(crate) fn recovered_generated_model_tree_value(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
) -> Result<TreeValue, OutputError> {
    let mut visitor = SyntaxTreeBuilder::<RecoveredSyntaxRenderModel>::new_recovered(
        source,
        options,
        leaf_budget,
        &recovered.errors,
    );
    recovered.parse_tree.visit_in_order(&mut visitor);
    let value = visitor.finish_recovered()?;
    Ok(collapse_value(value))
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
    let leaves = crate::budget::OutputBudget::new(limit);
    let value = collapse_value(TreeValue::Collection(
        words
            .iter()
            .map(|word_like| morphology_tree_value(word_like, source, options, &leaves))
            .collect::<Result<Vec<_>, _>>()?,
    ));
    render_tree_value_with_limit(&value, options, None, limit, cancellation)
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
    let mut renderer = TreeRenderer {
        color: options.color,
        glyphs: options.glyphs,
        indent_step: options.indent,
        show_spans: options.show_spans,
        references,
        cancellation,
        output: OutputBudget::new(limit).writer(),
    };
    renderer
        .render_value(value, 0)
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
    let mut layers: Vec<(&[Word], &Word, &[Word], Option<&Word>)> = Vec::new();
    let mut current = word;
    let mut value = loop {
        match current.as_data() {
            data!(WithIndicators::WithIndicator {
                base,
                indicator_bahe,
                indicator,
                nai_bahe,
                nai,
            }) => {
                layers.push((indicator_bahe, indicator, nai_bahe, nai.as_ref()));
                current = base;
            }
            data!(WithIndicators::Plain(word_like)) => {
                break morphology_tree_value(word_like, source, options, leaf_budget)?;
            }
            data!(WithIndicators::Emphasized {
                bahe,
                extra_bahe,
                word_like,
            }) => {
                let mut entries = vec![TreeEntry {
                    label: Some("bahe"),
                    value: word_tree_value(bahe, source, options, leaf_budget)?,
                }];
                if !extra_bahe.is_empty() {
                    entries.push(TreeEntry {
                        label: Some("extra_bahe"),
                        value: TreeValue::Collection(
                            extra_bahe
                                .iter()
                                .map(|bahe| word_tree_value(bahe, source, options, leaf_budget))
                                .collect::<Result<Vec<_>, _>>()?,
                        ),
                    });
                }
                entries.push(TreeEntry {
                    label: None,
                    value: morphology_tree_value(word_like, source, options, leaf_budget)?,
                });
                break TreeValue::Node(TreeNode {
                    constructor: "Emphasized",
                    entries,
                });
            }
        }
    };
    for (indicator_bahe, indicator, nai_bahe, nai) in layers.into_iter().rev() {
        let mut entries = vec![
            TreeEntry { label: None, value },
            TreeEntry {
                label: Some("indicator"),
                value: modified_word_tree_value(
                    indicator_bahe,
                    indicator,
                    source,
                    options,
                    leaf_budget,
                )?,
            },
        ];
        if let Some(nai) = nai {
            entries.push(TreeEntry {
                label: Some("nai"),
                value: modified_word_tree_value(nai_bahe, nai, source, options, leaf_budget)?,
            });
        }
        value = TreeValue::Node(TreeNode {
            constructor: "WithIndicator",
            entries,
        });
    }
    Ok(value)
}

#[requires(true)]
#[ensures(true)]
fn modified_word_tree_value(
    bahe: &[Word],
    word: &Word,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
) -> Result<TreeValue, OutputError> {
    if bahe.is_empty() {
        word_tree_value(word, source, options, leaf_budget)
    } else {
        let mut entries = vec![TreeEntry {
            label: Some("bahe"),
            value: word_tree_value(&bahe[0], source, options, leaf_budget)?,
        }];
        if bahe.len() > 1 {
            entries.push(TreeEntry {
                label: Some("extra_bahe"),
                value: TreeValue::Collection(
                    bahe[1..]
                        .iter()
                        .map(|bahe| word_tree_value(bahe, source, options, leaf_budget))
                        .collect::<Result<Vec<_>, _>>()?,
                ),
            });
        }
        entries.push(TreeEntry {
            label: None,
            value: word_tree_value(word, source, options, leaf_budget)?,
        });
        Ok(TreeValue::Node(TreeNode {
            constructor: "Emphasized",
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
    morphology_tree_value(&WordLike::bare(word.clone()), source, options, leaf_budget)
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn morphology_tree_value(
    word_like: &WordLike,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
) -> Result<TreeValue, OutputError> {
    let mut visitor = MorphologyTreeBuilder::new(source, options, leaf_budget);
    word_like.visit_in_order(&mut visitor);
    visitor.finish()
}

#[requires(true)]
#[ensures(true)]
fn generated_syntax_tree_value(
    tree: &GeneratedTextSyntax,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
) -> Result<TreeValue, OutputError> {
    let mut visitor = SyntaxTreeBuilder::<GeneratedSyntaxRenderModel>::new(
        source,
        options,
        leaf_budget,
        syntax_index,
    );
    tree.visit_in_order(&mut visitor);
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
    tree.visit_in_order(&mut visitor);
    visitor.finish()
}
#[contract_trait]
trait SyntaxRenderModel {
    type Node<'tree>: Copy;
    type Atom<'tree>: Copy;
    type Index<'tree>;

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
    ) -> Result<TreeValue, OutputError>;

    #[requires(true)]
    #[ensures(true)]
    fn atom_end_position<'tree>(atom: Self::Atom<'tree>) -> Option<RenderedPosition>;

    #[requires(true)]
    #[ensures(true)]
    fn elidable_terminator<'tree>(node: Self::Node<'tree>, field: FieldRef) -> Option<Cmavo>;

    #[requires(true)]
    #[ensures(true)]
    fn has_custom_node_tree_value<'tree>(node: Self::Node<'tree>) -> bool;

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|value| value.is_some() == Self::has_custom_node_tree_value(node)) || ret.is_err())]
    fn custom_node_tree_value<'tree>(
        node: Self::Node<'tree>,
        source: &str,
        options: TreeRenderOptions,
        leaf_budget: &crate::budget::OutputBudget,
        syntax_index: Option<&Self::Index<'tree>>,
        last_position: &mut Option<RenderedPosition>,
    ) -> Result<Option<TreeValue>, OutputError>;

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
    ) -> Result<TreeValue, OutputError> {
        match atom {
            GeneratedSyntaxAtomRef::Token(word) => {
                with_indicators_tree_value(word.as_indicators(), source, options, leaf_budget)
            }
        }
    }

    fn atom_end_position<'tree>(atom: Self::Atom<'tree>) -> Option<RenderedPosition> {
        match atom {
            GeneratedSyntaxAtomRef::Token(token) => token_end_position(token),
        }
    }

    fn elidable_terminator<'tree>(_node: Self::Node<'tree>, field: FieldRef) -> Option<Cmavo> {
        elidable_terminator_for_absent_field_ref(field)
    }

    fn has_custom_node_tree_value<'tree>(node: Self::Node<'tree>) -> bool {
        matches!(
            node,
            GeneratedSyntaxNodeRef::TextSyntax(_)
                | GeneratedSyntaxNodeRef::TextBodySyntax(_)
                | GeneratedSyntaxNodeRef::FragmentStatementSyntaxMultipleNaFragment(_)
                | GeneratedSyntaxNodeRef::FragmentStatementSyntaxSingleNaFragment(_)
                | GeneratedSyntaxNodeRef::FragmentStatementSyntaxLinkedSumtiFragment(_)
                | GeneratedSyntaxNodeRef::StatementBaseSyntaxBridiStatement(_)
        )
    }

    fn custom_node_tree_value<'tree>(
        node: Self::Node<'tree>,
        source: &str,
        options: TreeRenderOptions,
        leaf_budget: &crate::budget::OutputBudget,
        syntax_index: Option<&Self::Index<'tree>>,
        last_position: &mut Option<RenderedPosition>,
    ) -> Result<Option<TreeValue>, OutputError> {
        match node {
            GeneratedSyntaxNodeRef::TextSyntax(text) => Ok(Some(generated_text_tree_value(
                text,
                source,
                options,
                leaf_budget,
                syntax_index,
                last_position,
            )?)),
            GeneratedSyntaxNodeRef::TextBodySyntax(text) => {
                Ok(Some(generated_text_body_tree_value(
                    text,
                    source,
                    options,
                    leaf_budget,
                    syntax_index,
                    last_position,
                )?))
            }
            GeneratedSyntaxNodeRef::FragmentStatementSyntaxMultipleNaFragment(statement) => {
                Ok(Some(generated_multiple_na_fragment_tree_value(
                    statement,
                    source,
                    options,
                    leaf_budget,
                    last_position,
                )?))
            }
            GeneratedSyntaxNodeRef::FragmentStatementSyntaxSingleNaFragment(statement) => {
                Ok(Some(generated_single_na_fragment_tree_value(
                    statement,
                    source,
                    options,
                    leaf_budget,
                    syntax_index,
                    last_position,
                )?))
            }
            GeneratedSyntaxNodeRef::FragmentStatementSyntaxLinkedSumtiFragment(statement) => {
                Ok(Some(generated_linked_sumti_fragment_tree_value(
                    statement,
                    source,
                    options,
                    leaf_budget,
                    syntax_index,
                    last_position,
                )?))
            }
            GeneratedSyntaxNodeRef::StatementBaseSyntaxBridiStatement(statement) => {
                Ok(Some(generated_bridi_statement_tree_value(
                    statement,
                    source,
                    options,
                    leaf_budget,
                    syntax_index,
                    last_position,
                )?))
            }
            _ => Ok(None),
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
    ) -> Result<TreeValue, OutputError> {
        GeneratedSyntaxRenderModel::atom_tree_value(atom, source, options, leaf_budget)
    }

    fn atom_end_position<'tree>(atom: Self::Atom<'tree>) -> Option<RenderedPosition> {
        GeneratedSyntaxRenderModel::atom_end_position(atom)
    }

    fn elidable_terminator<'tree>(_node: Self::Node<'tree>, field: FieldRef) -> Option<Cmavo> {
        elidable_terminator_for_absent_field_ref(field)
    }

    fn has_custom_node_tree_value<'tree>(_node: Self::Node<'tree>) -> bool {
        false
    }

    fn custom_node_tree_value<'tree>(
        _node: Self::Node<'tree>,
        _source: &str,
        _options: TreeRenderOptions,
        _leaf_budget: &crate::budget::OutputBudget,
        _syntax_index: Option<&Self::Index<'tree>>,
        _last_position: &mut Option<RenderedPosition>,
    ) -> Result<Option<TreeValue>, OutputError> {
        Ok(None)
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
    ) -> Result<TreeValue, OutputError> {
        let RecoveredSyntaxAtomRef::Token(token) = atom;
        with_indicators_tree_value(token.as_indicators(), source, options, leaf_budget)
    }

    fn atom_end_position<'tree>(atom: Self::Atom<'tree>) -> Option<RenderedPosition> {
        let RecoveredSyntaxAtomRef::Token(token) = atom;
        token
            .source_spans()
            .into_iter()
            .last()
            .map(span_end_position)
    }

    fn elidable_terminator<'tree>(_node: Self::Node<'tree>, field: FieldRef) -> Option<Cmavo> {
        elidable_terminator_for_absent_field_ref(field)
    }

    fn has_custom_node_tree_value<'tree>(_node: Self::Node<'tree>) -> bool {
        false
    }

    fn custom_node_tree_value<'tree>(
        _node: Self::Node<'tree>,
        _source: &str,
        _options: TreeRenderOptions,
        _leaf_budget: &crate::budget::OutputBudget,
        _syntax_index: Option<&Self::Index<'tree>>,
        _last_position: &mut Option<RenderedPosition>,
    ) -> Result<Option<TreeValue>, OutputError> {
        Ok(None)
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
fn generated_syntax_subtree_value<T>(
    value: &T,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<Option<TreeValue>, OutputError>
where
    T: GeneratedSyntaxAstTreeNode,
{
    let mut visitor = SyntaxTreeBuilder::<GeneratedSyntaxRenderModel>::new(
        source,
        options,
        leaf_budget,
        syntax_index,
    );
    value.visit_in_order(&mut visitor);
    let child_last_position = visitor.last_position;
    let result = visitor.finish_optional()?;
    if child_last_position.is_some() {
        *last_position = child_last_position;
    }
    Ok(result)
}

#[requires(true)]
#[ensures(true)]
fn required_generated_syntax_subtree_value_with_index<T>(
    value: &T,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<TreeValue, OutputError>
where
    T: GeneratedSyntaxAstTreeNode,
{
    Ok(generated_syntax_subtree_value(
        value,
        source,
        options,
        leaf_budget,
        syntax_index,
        last_position,
    )?
    .expect("generated syntax atom tree walk produced a root"))
}

#[requires(true)]
#[ensures(true)]
fn generated_text_tree_value(
    text: &GeneratedTextSyntax,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<TreeValue, OutputError> {
    let generated_model::TextSyntax {
        leading_nai,
        leading_cmevla,
        leading_indicators,
        leading_free_modifiers,
        leading_connective,
        leading_i_statements,
        paragraphs,
    } = text;
    let mut entries = Vec::new();
    if let Some(entry) = labelled_tree_collection_entry_from_values(
        "leading_nai",
        leading_nai
            .iter()
            .map(|token| {
                generated_token_tree_value(token, source, options, leaf_budget, last_position)
            })
            .collect::<Result<Vec<_>, _>>()?,
    ) {
        entries.push(entry);
    }
    if let Some(entry) = labelled_tree_collection_entry_from_values(
        "leading_cmevla",
        leading_cmevla
            .iter()
            .map(|token| {
                generated_token_tree_value(token, source, options, leaf_budget, last_position)
            })
            .collect::<Result<Vec<_>, _>>()?,
    ) {
        entries.push(entry);
    }
    if let Some(entry) = labelled_tree_collection_entry_from_values(
        "leading_indicators",
        leading_indicators
            .iter()
            .map(|indicator| {
                required_generated_syntax_subtree_value_with_index(
                    indicator,
                    source,
                    options,
                    leaf_budget,
                    syntax_index,
                    last_position,
                )
            })
            .collect::<Result<Vec<_>, _>>()?,
    ) {
        entries.push(entry);
    }
    if let Some(entry) = labelled_tree_collection_entry_from_values(
        "leading_free_modifiers",
        generated_free_modifier_tree_values_with_index(
            leading_free_modifiers,
            source,
            options,
            leaf_budget,
            syntax_index,
            last_position,
        )?,
    ) {
        entries.push(entry);
    }
    if let Some(connective) = leading_connective {
        entries.push(TreeEntry {
            label: Some("leading_connective"),
            value: generated_standard_statement_connective_tree_value(
                connective,
                source,
                options,
                leaf_budget,
                syntax_index,
                last_position,
            )?,
        });
    }
    append_generated_text_body_entries(
        &mut entries,
        leading_i_statements,
        paragraphs.as_deref(),
        source,
        options,
        leaf_budget,
        syntax_index,
        last_position,
    )?;

    Ok(TreeValue::Node(TreeNode {
        constructor: "Text",
        entries,
    }))
}

#[requires(true)]
#[ensures(true)]
fn generated_text_body_tree_value(
    text: &generated_model::TextBodySyntax,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<TreeValue, OutputError> {
    let mut entries = Vec::new();
    append_generated_text_body_entries(
        &mut entries,
        &text.leading_i_statements,
        text.paragraphs.as_deref(),
        source,
        options,
        leaf_budget,
        syntax_index,
        last_position,
    )?;
    Ok(TreeValue::Node(TreeNode {
        constructor: "Text",
        entries,
    }))
}

#[requires(true)]
#[ensures(entries.len() >= old(entries.len()))]
fn append_generated_text_body_entries(
    entries: &mut Vec<TreeEntry>,
    leading_i_statements: &[Arc<generated_model::LeadingIStatementSyntax>],
    paragraphs: Option<&generated_model::TextParagraphsSyntax>,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<(), OutputError> {
    let mut paragraphs_last_position = None;
    let mut paragraph_values = paragraphs
        .into_iter()
        .map(|paragraph| {
            required_generated_syntax_subtree_value_with_index(
                paragraph,
                source,
                options,
                leaf_budget,
                syntax_index,
                &mut paragraphs_last_position,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    // Known defect (#1183): on a NIhO paragraph, `set_generated_paragraph_statement_connective`
    // overwrites any connective from later leading-I markers as the reverse loop folds toward
    // index 0, losing those connectives from the tree output. Skipping overwritten connectives
    // here only avoids charging leaf budget for text that the tree does not keep.
    let first_paragraph_is_niho = matches!(
        paragraphs,
        Some(generated_model::TextParagraphsSyntax::TextNihoParagraphs(_))
    );
    let mut markers_last_position = None;
    let last_marker_index = leading_i_statements.len().saturating_sub(1);
    for (index, marker) in leading_i_statements.iter().enumerate().rev() {
        let mut marker_last_position = None;
        let include_connective = !first_paragraph_is_niho || index == 0;
        prepend_generated_leading_i_statement_value(
            marker,
            include_connective,
            &mut paragraph_values,
            source,
            options,
            leaf_budget,
            syntax_index,
            &mut marker_last_position,
        )?;
        if index == last_marker_index && marker_last_position.is_some() {
            markers_last_position = marker_last_position;
        }
    }
    if paragraphs_last_position.is_some() {
        *last_position = paragraphs_last_position;
    } else if markers_last_position.is_some() {
        *last_position = markers_last_position;
    }
    entries.extend(
        paragraph_values
            .into_iter()
            .map(|value| TreeEntry { label: None, value }),
    );
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn labelled_tree_collection_entry_from_values(
    label: &'static str,
    values: Vec<TreeValue>,
) -> Option<TreeEntry> {
    if values.is_empty() {
        return None;
    }
    Some(TreeEntry {
        label: Some(label),
        value: TreeValue::Collection(values),
    })
}

#[requires(true)]
#[ensures(true)]
fn generated_free_modifier_tree_values_with_index(
    free_modifiers: &[Arc<generated_model::FreeModifierSyntax>],
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<Vec<TreeValue>, OutputError> {
    free_modifiers
        .iter()
        .map(|free_modifier| {
            required_generated_syntax_subtree_value_with_index(
                free_modifier,
                source,
                options,
                leaf_budget,
                syntax_index,
                last_position,
            )
        })
        .collect::<Result<Vec<_>, _>>()
}

#[requires(true)]
#[ensures(true)]
fn prepend_generated_leading_i_statement_value(
    marker: &generated_model::LeadingIStatementSyntax,
    include_connective: bool,
    paragraph_values: &mut Vec<TreeValue>,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<(), OutputError> {
    if paragraph_values.is_empty() {
        paragraph_values.push(generated_paragraph_with_marker_value(
            marker,
            None,
            source,
            options,
            leaf_budget,
            syntax_index,
            last_position,
        )?);
        return Ok(());
    }

    let first_paragraph =
        std::mem::replace(&mut paragraph_values[0], TreeValue::Collection(Vec::new()));
    paragraph_values[0] = generated_prepend_marker_to_paragraph_value(
        marker,
        include_connective,
        first_paragraph,
        source,
        options,
        leaf_budget,
        syntax_index,
        last_position,
    )?;
    Ok(())
}

#[invariant(true)]
#[invariant(::NodeEntry { .. } => true)]
#[invariant(::Syntax { .. } => true)]
#[invariant(::CollectionFirst { .. } => true)]
enum PrependParagraphStep {
    NodeEntry { node: TreeNode, position: usize },
    Syntax { syntax_ids: Vec<RawSyntaxNodeId> },
    CollectionFirst { rest: Vec<TreeValue> },
}

#[requires(true)]
#[ensures(true)]
fn generated_prepend_marker_to_paragraph_value(
    marker: &generated_model::LeadingIStatementSyntax,
    include_connective: bool,
    mut current: TreeValue,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<TreeValue, OutputError> {
    let mut path: Vec<PrependParagraphStep> = Vec::new();
    let mut result = loop {
        match current {
            TreeValue::Node(mut node)
                if node.constructor == "TextParagraphWithAdditionalNiho"
                    || node.constructor == "TextNihoParagraphs" =>
            {
                if let Some(position) = node.entries.iter().position(|entry| {
                    entry.label == Some("text_paragraph_with_additional_niho")
                        || entry.label == Some("text_niho_paragraphs")
                        || entry.label == Some("paragraphs")
                        || entry.label.is_none()
                }) {
                    let child = std::mem::replace(
                        &mut node.entries[position].value,
                        TreeValue::Collection(Vec::new()),
                    );
                    path.push(PrependParagraphStep::NodeEntry { node, position });
                    current = child;
                } else {
                    break TreeValue::Node(node);
                }
            }
            TreeValue::Node(mut node) if node.constructor == "Paragraph" => {
                if generated_paragraph_has_niho(&node) {
                    prepend_generated_marker_to_paragraph_node(
                        marker,
                        include_connective,
                        &mut node,
                        source,
                        options,
                        leaf_budget,
                        syntax_index,
                        last_position,
                    )?;
                    break TreeValue::Node(node);
                }
                let statement_position = node.entries.iter().position(|entry| {
                    entry.label.is_none() || entry.label == Some("simple_paragraph")
                });
                let statement_already_marked = statement_position
                    .and_then(|position| node.entries.get(position))
                    .is_some_and(|entry| generated_paragraph_statement_value_has_i(&entry.value));
                if statement_already_marked {
                    node.entries.insert(
                        statement_position.expect("checked above"),
                        TreeEntry {
                            label: None,
                            value: generated_paragraph_statement_with_marker_value(
                                marker,
                                None,
                                source,
                                options,
                                leaf_budget,
                                syntax_index,
                                last_position,
                            )?,
                        },
                    );
                    break TreeValue::Node(node);
                }
                let statement_entry =
                    statement_position.map(|position| node.entries.remove(position));
                let (statement_label, statement_value) = match statement_entry {
                    Some(entry) => (entry.label, Some(entry.value)),
                    None => (None, None),
                };
                let replacement = generated_paragraph_statement_with_marker_value(
                    marker,
                    statement_value,
                    source,
                    options,
                    leaf_budget,
                    syntax_index,
                    last_position,
                )?;
                match statement_position {
                    Some(position) => node.entries.insert(
                        position,
                        TreeEntry {
                            label: statement_label,
                            value: replacement,
                        },
                    ),
                    None => node.entries.insert(
                        0,
                        TreeEntry {
                            label: None,
                            value: replacement,
                        },
                    ),
                }
                break TreeValue::Node(node);
            }
            TreeValue::Syntax { syntax_ids, value } => {
                path.push(PrependParagraphStep::Syntax { syntax_ids });
                current = *value;
            }
            TreeValue::Collection(mut items) => {
                if items.is_empty() {
                    items.push(generated_paragraph_with_marker_value(
                        marker,
                        None,
                        source,
                        options,
                        leaf_budget,
                        syntax_index,
                        last_position,
                    )?);
                    break TreeValue::Collection(items);
                }
                let mut iter = items.into_iter();
                let first_item = iter.next().expect("non-empty checked");
                path.push(PrependParagraphStep::CollectionFirst {
                    rest: iter.collect(),
                });
                current = first_item;
            }
            value => {
                break generated_paragraph_with_marker_value(
                    marker,
                    Some(value),
                    source,
                    options,
                    leaf_budget,
                    syntax_index,
                    last_position,
                )?;
            }
        }
    };

    for step in path.into_iter().rev() {
        match step {
            PrependParagraphStep::NodeEntry { mut node, position } => {
                node.entries[position].value = result;
                result = TreeValue::Node(node);
            }
            PrependParagraphStep::Syntax { syntax_ids } => {
                result = syntax_value(syntax_ids, result);
            }
            PrependParagraphStep::CollectionFirst { rest } => {
                let mut items = Vec::with_capacity(rest.len() + 1);
                items.push(result);
                items.extend(rest);
                result = TreeValue::Collection(items);
            }
        }
    }
    Ok(result)
}

#[requires(true)]
#[ensures(true)]
fn generated_paragraph_has_niho(node: &TreeNode) -> bool {
    node.entries.iter().any(|entry| entry.label == Some("niho"))
}

#[requires(true)]
#[ensures(true)]
fn prepend_generated_marker_to_paragraph_node(
    marker: &generated_model::LeadingIStatementSyntax,
    include_connective: bool,
    node: &mut TreeNode,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<(), OutputError> {
    node.entries.insert(
        0,
        TreeEntry {
            label: Some("i"),
            value: generated_token_tree_value(
                &marker.i,
                source,
                options,
                leaf_budget,
                last_position,
            )?,
        },
    );
    attach_generated_marker_to_niho_paragraph_statement(
        marker,
        include_connective,
        node,
        source,
        options,
        leaf_budget,
        syntax_index,
        last_position,
    )?;
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn attach_generated_marker_to_niho_paragraph_statement(
    marker: &generated_model::LeadingIStatementSyntax,
    include_connective: bool,
    node: &mut TreeNode,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<(), OutputError> {
    let Some(statement_position) = node.entries.iter().position(|entry| entry.label.is_none())
    else {
        node.entries.push(TreeEntry {
            label: None,
            value: generated_niho_marker_paragraph_statement_value(
                marker,
                include_connective,
                source,
                options,
                leaf_budget,
                syntax_index,
                last_position,
            )?,
        });
        return Ok(());
    };
    let statement = std::mem::replace(
        &mut node.entries[statement_position].value,
        TreeValue::Collection(Vec::new()),
    );
    node.entries[statement_position].value = attach_generated_marker_to_paragraph_statement_value(
        marker,
        include_connective,
        statement,
        source,
        options,
        leaf_budget,
        syntax_index,
        last_position,
    )?;
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn generated_niho_marker_paragraph_statement_value(
    marker: &generated_model::LeadingIStatementSyntax,
    include_connective: bool,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<TreeValue, OutputError> {
    Ok(TreeValue::Node(TreeNode {
        constructor: "ParagraphStatement",
        entries: generated_niho_marker_paragraph_statement_entries(
            marker,
            include_connective,
            source,
            options,
            leaf_budget,
            syntax_index,
            last_position,
        )?,
    }))
}

#[requires(true)]
#[ensures(true)]
fn generated_niho_marker_paragraph_statement_entries(
    marker: &generated_model::LeadingIStatementSyntax,
    include_connective: bool,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<Vec<TreeEntry>, OutputError> {
    let mut entries = Vec::new();
    if include_connective && let Some(connective) = &marker.connective {
        entries.push(TreeEntry {
            label: Some("connective"),
            value: generated_paragraph_i_statement_connective_tree_value(
                connective,
                source,
                options,
                leaf_budget,
                syntax_index,
                last_position,
            )?,
        });
    }
    if let Some(entry) = labelled_tree_collection_entry_from_values(
        "free_modifiers",
        generated_free_modifier_tree_values_with_index(
            &marker.free_modifiers,
            source,
            options,
            leaf_budget,
            syntax_index,
            last_position,
        )?,
    ) {
        entries.push(entry);
    }
    Ok(entries)
}

#[requires(true)]
#[ensures(true)]
fn attach_generated_marker_to_paragraph_statement_value(
    marker: &generated_model::LeadingIStatementSyntax,
    include_connective: bool,
    mut statement: TreeValue,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<TreeValue, OutputError> {
    let mut syntax_layers = Vec::new();
    while let TreeValue::Syntax { syntax_ids, value } = statement {
        syntax_layers.push(syntax_ids);
        statement = *value;
    }
    let mut result = match statement {
        TreeValue::Node(mut node) if node.constructor == "ParagraphStatement" => {
            set_generated_paragraph_statement_connective(
                marker,
                include_connective,
                &mut node,
                source,
                options,
                leaf_budget,
                syntax_index,
                last_position,
            )?;
            prepend_generated_paragraph_statement_free_modifiers(
                marker,
                &mut node,
                source,
                options,
                leaf_budget,
                syntax_index,
                last_position,
            )?;
            TreeValue::Node(node)
        }
        value => {
            let mut entries = generated_niho_marker_paragraph_statement_entries(
                marker,
                include_connective,
                source,
                options,
                leaf_budget,
                syntax_index,
                last_position,
            )?;
            entries.push(TreeEntry { label: None, value });
            TreeValue::Node(TreeNode {
                constructor: "ParagraphStatement",
                entries,
            })
        }
    };
    for syntax_ids in syntax_layers.into_iter().rev() {
        result = syntax_value(syntax_ids, result);
    }
    Ok(result)
}

#[requires(true)]
#[ensures(true)]
fn set_generated_paragraph_statement_connective(
    marker: &generated_model::LeadingIStatementSyntax,
    include_connective: bool,
    node: &mut TreeNode,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<(), OutputError> {
    if !include_connective {
        return Ok(());
    }
    if let Some(position) = node
        .entries
        .iter()
        .position(|entry| entry.label == Some("connective"))
    {
        node.entries.remove(position);
    }
    let Some(connective) = &marker.connective else {
        return Ok(());
    };
    let insertion_index = node
        .entries
        .iter()
        .position(|entry| entry.label == Some("free_modifiers") || entry.label.is_none())
        .unwrap_or(node.entries.len());
    node.entries.insert(
        insertion_index,
        TreeEntry {
            label: Some("connective"),
            value: generated_paragraph_i_statement_connective_tree_value(
                connective,
                source,
                options,
                leaf_budget,
                syntax_index,
                last_position,
            )?,
        },
    );
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn prepend_generated_paragraph_statement_free_modifiers(
    marker: &generated_model::LeadingIStatementSyntax,
    node: &mut TreeNode,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<(), OutputError> {
    let mut marker_free_modifiers = generated_free_modifier_tree_values_with_index(
        &marker.free_modifiers,
        source,
        options,
        leaf_budget,
        syntax_index,
        last_position,
    )?;
    if marker_free_modifiers.is_empty() {
        return Ok(());
    }

    if let Some(position) = node
        .entries
        .iter()
        .position(|entry| entry.label == Some("free_modifiers"))
    {
        let existing = node.entries.remove(position).value;
        marker_free_modifiers.extend(tree_value_collection_items(existing));
        node.entries.insert(
            position,
            TreeEntry {
                label: Some("free_modifiers"),
                value: TreeValue::Collection(marker_free_modifiers),
            },
        );
        return Ok(());
    }

    let insertion_index = node
        .entries
        .iter()
        .position(|entry| entry.label.is_none())
        .unwrap_or(node.entries.len());
    node.entries.insert(
        insertion_index,
        TreeEntry {
            label: Some("free_modifiers"),
            value: TreeValue::Collection(marker_free_modifiers),
        },
    );
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn tree_value_collection_items(value: TreeValue) -> Vec<TreeValue> {
    match value {
        TreeValue::Collection(items) => items,
        value => vec![value],
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_paragraph_statement_value_has_i(mut value: &TreeValue) -> bool {
    while let TreeValue::Syntax { value: inner, .. } = value {
        value = inner;
    }
    match value {
        TreeValue::Node(node) if node.constructor == "ParagraphStatement" => {
            node.entries.iter().any(|entry| entry.label == Some("i"))
        }
        _ => false,
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_paragraph_with_marker_value(
    marker: &generated_model::LeadingIStatementSyntax,
    statement: Option<TreeValue>,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<TreeValue, OutputError> {
    Ok(TreeValue::Node(TreeNode {
        constructor: "Paragraph",
        entries: vec![TreeEntry {
            label: None,
            value: generated_paragraph_statement_with_marker_value(
                marker,
                statement,
                source,
                options,
                leaf_budget,
                syntax_index,
                last_position,
            )?,
        }],
    }))
}

#[requires(true)]
#[ensures(true)]
fn generated_paragraph_statement_with_marker_value(
    marker: &generated_model::LeadingIStatementSyntax,
    statement: Option<TreeValue>,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<TreeValue, OutputError> {
    let mut entries = generated_leading_i_statement_entries(
        marker,
        source,
        options,
        leaf_budget,
        syntax_index,
        last_position,
    )?;
    match statement {
        Some(TreeValue::Node(mut node)) if node.constructor == "ParagraphStatement" => {
            entries.extend(std::mem::take(&mut node.entries));
        }
        Some(TreeValue::Syntax { syntax_ids, value }) => {
            entries.push(TreeEntry {
                label: None,
                value: syntax_value(syntax_ids, *value),
            });
        }
        Some(value) => entries.push(TreeEntry { label: None, value }),
        None => {}
    }
    Ok(TreeValue::Node(TreeNode {
        constructor: "ParagraphStatement",
        entries,
    }))
}

#[requires(true)]
#[ensures(true)]
fn generated_leading_i_statement_entries(
    marker: &generated_model::LeadingIStatementSyntax,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<Vec<TreeEntry>, OutputError> {
    let mut entries = vec![TreeEntry {
        label: Some("i"),
        value: generated_token_tree_value(&marker.i, source, options, leaf_budget, last_position)?,
    }];
    if let Some(connective) = &marker.connective {
        entries.push(TreeEntry {
            label: Some("connective"),
            value: generated_paragraph_i_statement_connective_tree_value(
                connective,
                source,
                options,
                leaf_budget,
                syntax_index,
                last_position,
            )?,
        });
    }
    if let Some(entry) = labelled_tree_collection_entry_from_values(
        "free_modifiers",
        generated_free_modifier_tree_values_with_index(
            &marker.free_modifiers,
            source,
            options,
            leaf_budget,
            syntax_index,
            last_position,
        )?,
    ) {
        entries.push(entry);
    }
    Ok(entries)
}

#[requires(matches!(
    statement,
    generated_model::FragmentStatementSyntax::MultipleNaFragment(_)
))]
#[ensures(true)]
fn generated_multiple_na_fragment_tree_value(
    statement: &generated_model::FragmentStatementSyntax,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    last_position: &mut Option<RenderedPosition>,
) -> Result<TreeValue, OutputError> {
    let generated_model::FragmentStatementSyntax::MultipleNaFragment(statement) = statement else {
        unreachable!("custom node dispatch guarantees MultipleNaFragment");
    };
    let mut entries = vec![
        TreeEntry {
            label: None,
            value: generated_token_tree_value(
                &statement.first_na,
                source,
                options,
                leaf_budget,
                last_position,
            )?,
        },
        TreeEntry {
            label: None,
            value: generated_token_tree_value(
                &statement.second_na,
                source,
                options,
                leaf_budget,
                last_position,
            )?,
        },
    ];
    for token in &statement.additional_na {
        entries.push(TreeEntry {
            label: None,
            value: generated_token_tree_value(token, source, options, leaf_budget, last_position)?,
        });
    }
    Ok(TreeValue::Node(TreeNode {
        constructor: "Other",
        entries,
    }))
}

#[requires(matches!(
    statement,
    generated_model::FragmentStatementSyntax::SingleNaFragment(_)
))]
#[ensures(true)]
fn generated_single_na_fragment_tree_value(
    statement: &generated_model::FragmentStatementSyntax,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<TreeValue, OutputError> {
    let generated_model::FragmentStatementSyntax::SingleNaFragment(statement) = statement else {
        unreachable!("custom node dispatch guarantees SingleNaFragment");
    };
    let statement = &statement.0;
    let mut entries = vec![TreeEntry {
        label: None,
        value: generated_token_tree_value(
            &statement.value,
            source,
            options,
            leaf_budget,
            last_position,
        )?,
    }];
    if let Some(entry) = labelled_tree_collection_entry_from_values(
        "free_modifiers",
        generated_free_modifier_tree_values_with_index(
            &statement.free_modifiers,
            source,
            options,
            leaf_budget,
            syntax_index,
            last_position,
        )?,
    ) {
        entries.push(entry);
    }
    Ok(TreeValue::Node(TreeNode {
        constructor: "Other",
        entries,
    }))
}

#[requires(matches!(
    statement,
    generated_model::FragmentStatementSyntax::LinkedSumtiFragment(_)
))]
#[ensures(true)]
fn generated_linked_sumti_fragment_tree_value(
    statement: &generated_model::FragmentStatementSyntax,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<TreeValue, OutputError> {
    let generated_model::FragmentStatementSyntax::LinkedSumtiFragment(statement) = statement else {
        unreachable!("custom node dispatch guarantees LinkedSumtiFragment");
    };
    Ok(rename_tree_constructor(
        required_generated_syntax_subtree_value_with_index(
            &statement.0,
            source,
            options,
            leaf_budget,
            syntax_index,
            last_position,
        )?,
        "Linkargs",
        "LinkedSumti",
    ))
}

#[requires(!from.is_empty() && !to.is_empty())]
#[ensures(true)]
fn rename_tree_constructor(
    mut value: TreeValue,
    from: &'static str,
    to: &'static str,
) -> TreeValue {
    let mut syntax_layers = Vec::new();
    while let TreeValue::Syntax {
        syntax_ids,
        value: inner,
    } = value
    {
        syntax_layers.push(syntax_ids);
        value = *inner;
    }
    let mut result = match value {
        TreeValue::Node(mut node) if node.constructor == from => {
            node.constructor = to;
            TreeValue::Node(node)
        }
        value => value,
    };
    for syntax_ids in syntax_layers.into_iter().rev() {
        result = syntax_value(syntax_ids, result);
    }
    result
}

#[requires(matches!(
    statement,
    generated_model::StatementBaseSyntax::BridiStatement(_)
))]
#[ensures(true)]
fn generated_bridi_statement_tree_value(
    statement: &generated_model::StatementBaseSyntax,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<TreeValue, OutputError> {
    let generated_model::StatementBaseSyntax::BridiStatement(statement) = statement else {
        unreachable!("custom node dispatch guarantees BridiStatement");
    };
    required_generated_syntax_subtree_value_with_index(
        statement.0.as_ref(),
        source,
        options,
        leaf_budget,
        syntax_index,
        last_position,
    )
}

#[requires(true)]
#[ensures(true)]
fn token_end_position(token: &Token) -> Option<RenderedPosition> {
    token
        .source_spans()
        .into_iter()
        .last()
        .map(span_end_position)
}

#[requires(true)]
#[ensures(true)]
fn generated_token_tree_value(
    token: &Token,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    last_position: &mut Option<RenderedPosition>,
) -> Result<TreeValue, OutputError> {
    if let Some(position) = token_end_position(token) {
        *last_position = Some(position);
    }
    with_indicators_tree_value(token.as_indicators(), source, options, leaf_budget)
}

#[requires(true)]
#[ensures(true)]
fn generated_standard_statement_connective_tree_value(
    connective: &generated_model::StandardStatementConnectiveSyntax,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<TreeValue, OutputError> {
    Ok(collapse_value(
        required_generated_syntax_subtree_value_with_index(
            connective,
            source,
            options,
            leaf_budget,
            syntax_index,
            last_position,
        )?,
    ))
}

#[requires(true)]
#[ensures(true)]
fn generated_paragraph_i_statement_connective_tree_value(
    connective: &generated_model::IParagraphStatementConnectiveSyntax,
    source: &str,
    options: TreeRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    last_position: &mut Option<RenderedPosition>,
) -> Result<TreeValue, OutputError> {
    Ok(collapse_value(
        required_generated_syntax_subtree_value_with_index(
            connective,
            source,
            options,
            leaf_budget,
            syntax_index,
            last_position,
        )?,
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
#[invariant(::Node => true)]
#[invariant(::Field => true)]
#[invariant(::Collection => true)]
#[invariant(::Chain => true)]
enum SyntaxFrame<'tree, M: SyntaxRenderModel> {
    Node {
        node_ref: M::Node<'tree>,
        constructor: &'static str,
        syntax_id: Option<RawSyntaxNodeId>,
        entries: Vec<TreeEntry>,
    },
    Field {
        name: Option<&'static str>,
        primary: bool,
        values: Vec<TreeValue>,
        nested_entries: Vec<TreeEntry>,
    },
    Collection {
        items: Vec<TreeValue>,
    },
    Chain {
        items: Vec<TreeValue>,
    },
}

#[invariant(true)]
struct SyntaxTreeBuilder<'source, 'index, 'tree, M: SyntaxRenderModel> {
    source: &'source str,
    options: TreeRenderOptions,
    leaf_budget: crate::budget::OutputBudget,
    syntax_index: Option<&'index M::Index<'tree>>,
    recovery_errors: Option<&'index [SyntaxError]>,
    stack: Vec<SyntaxFrame<'tree, M>>,
    last_position: Option<RenderedPosition>,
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
    #[ensures(ret.source == source)]
    fn new(
        source: &'source str,
        options: TreeRenderOptions,
        leaf_budget: &crate::budget::OutputBudget,
        syntax_index: Option<&'index M::Index<'tree>>,
    ) -> Self {
        Self {
            source,
            options,
            leaf_budget: leaf_budget.clone(),
            syntax_index,
            recovery_errors: None,
            stack: Vec::new(),
            last_position: None,
            root: None,
            render_error: None,
            recovery_projection: RecoveryProjection::default(),
            _model: std::marker::PhantomData,
        }
    }

    #[requires(true)]
    #[ensures(ret.source == source)]
    fn new_recovered(
        source: &'source str,
        options: TreeRenderOptions,
        leaf_budget: &crate::budget::OutputBudget,
        recovery_errors: &'index [SyntaxError],
    ) -> Self {
        Self {
            source,
            options,
            leaf_budget: leaf_budget.clone(),
            syntax_index: None,
            recovery_errors: Some(recovery_errors),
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

    #[requires(true)]
    #[ensures(true)]
    fn finish_optional(self) -> Result<Option<TreeValue>, OutputError> {
        if let Some(error) = self.render_error {
            return Err(error);
        }
        Ok(self.root)
    }
    #[requires(self.recovery_errors.is_some())]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    fn finish_recovered(self) -> Result<TreeValue, OutputError> {
        if let Some(error) = self.render_error {
            return Err(error);
        }
        self.root.ok_or_else(|| {
            OutputError::Recovery("recovered syntax tree walk produced no root".to_owned())
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_value(&mut self, value: TreeValue) {
        match self.stack.last_mut() {
            Some(SyntaxFrame::Field { values, .. }) => values.push(value),
            Some(SyntaxFrame::Collection { items }) => items.push(value),
            Some(SyntaxFrame::Chain { items }) => items.push(value),
            Some(SyntaxFrame::Node { entries, .. }) => {
                entries.push(TreeEntry { label: None, value })
            }
            None => self.root = Some(value),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_labelled_entry_to_nearest_node(&mut self, label: &'static str, value: TreeValue) {
        for frame in self.stack.iter_mut().rev() {
            match frame {
                SyntaxFrame::Field { nested_entries, .. } => {
                    nested_entries.push(TreeEntry {
                        label: Some(label),
                        value,
                    });
                    return;
                }
                SyntaxFrame::Node { entries, .. } => {
                    entries.push(TreeEntry {
                        label: Some(label),
                        value,
                    });
                    return;
                }
                SyntaxFrame::Collection { .. } | SyntaxFrame::Chain { .. } => {}
            }
        }
        panic!("syntax tree labelled field has no containing node");
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_values_in_order(&mut self, values: Vec<TreeValue>) {
        for value in values {
            match value {
                TreeValue::Collection(items) => {
                    for value in items {
                        self.push_value(value);
                    }
                }
                TreeValue::Syntax { syntax_ids, value } => match *value {
                    TreeValue::Collection(items) => {
                        for value in items {
                            self.push_value(syntax_value(syntax_ids.clone(), value));
                        }
                    }
                    value => self.push_value(syntax_value(syntax_ids, value)),
                },
                value => self.push_value(value),
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_entries_in_order(&mut self, entries: Vec<TreeEntry>) {
        for entry in entries {
            match entry.label {
                Some(label) => self.push_labelled_entry_to_nearest_node(label, entry.value),
                None => self.push_value(entry.value),
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_labelled_field_value(&mut self, label: &'static str, values: Vec<TreeValue>) {
        if values.is_empty() {
            return;
        }
        let value = if values.len() == 1 {
            values.into_iter().next().expect("length checked")
        } else {
            TreeValue::Collection(values)
        };
        self.push_labelled_entry_to_nearest_node(label, value);
    }
}

impl<'source, 'index, 'tree, M> TreeVisitor<'tree> for SyntaxTreeBuilder<'source, 'index, 'tree, M>
where
    M: SyntaxRenderModel,
{
    type Node = M::Node<'tree>;
    type Atom = M::Atom<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        self.stack.push(SyntaxFrame::Node {
            node_ref: node,
            constructor: syntax_constructor_name(M::constructor_name(node)),
            syntax_id: M::syntax_id(node, self.syntax_index),
            entries: Vec::new(),
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn should_descend(&mut self, node: Self::Node) -> bool {
        self.render_error.is_none() && !M::has_custom_node_tree_value(node)
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, _node: Self::Node) {
        let Some(SyntaxFrame::Node {
            node_ref,
            constructor,
            syntax_id,
            mut entries,
        }) = self.stack.pop()
        else {
            panic!("syntax tree walker exited a node without entering it");
        };
        if self.render_error.is_some() {
            self.push_value(TreeValue::Text(String::new()));
            return;
        }
        if self.recovery_errors.is_some() {
            sort_tree_entries_by_source(&mut entries);
        }
        let value = match M::custom_node_tree_value(
            node_ref,
            self.source,
            self.options,
            &self.leaf_budget,
            self.syntax_index,
            &mut self.last_position,
        ) {
            Ok(Some(value)) => value,
            Ok(None) => TreeValue::Node(TreeNode {
                constructor,
                entries,
            }),
            Err(error) => {
                self.render_error = Some(error);
                TreeValue::Text(String::new())
            }
        };
        self.push_value(match syntax_id {
            Some(id) => syntax_value(vec![id], value),
            None => value,
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, field: FieldRef) {
        self.stack.push(SyntaxFrame::Field {
            name: field.name,
            primary: field.primary,
            values: Vec::new(),
            nested_entries: Vec::new(),
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, _field: FieldRef) {
        let Some(SyntaxFrame::Field {
            name,
            primary,
            mut values,
            mut nested_entries,
        }) = self.stack.pop()
        else {
            panic!("syntax tree walker exited a field without entering it");
        };
        if self.recovery_errors.is_some() {
            sort_tree_values_by_source(&mut values);
            sort_tree_entries_by_source(&mut nested_entries);
        }
        if values.is_empty() && nested_entries.is_empty() {
            return;
        }
        if primary || name.is_none() {
            self.push_values_in_order(values);
        } else {
            self.push_labelled_field_value(name.expect("checked above"), values);
        }
        self.push_entries_in_order(nested_entries);
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence(&mut self) {
        self.stack
            .push(SyntaxFrame::Collection { items: Vec::new() });
    }

    #[requires(matches!(self.stack.last(), Some(SyntaxFrame::Collection { .. })))]
    #[ensures(true)]
    fn exit_sequence(&mut self) {
        let Some(SyntaxFrame::Collection { mut items }) = self.stack.pop() else {
            panic!("syntax tree walker exited a collection without entering it");
        };
        if self.recovery_errors.is_some() {
            sort_tree_values_by_source(&mut items);
        }
        if !items.is_empty() {
            self.push_value(TreeValue::Collection(items));
        }
    }

    #[requires(true)]
    #[ensures(matches!(self.stack.last(), Some(SyntaxFrame::Chain { .. })))]
    fn enter_chain(&mut self) {
        self.stack.push(SyntaxFrame::Chain { items: Vec::new() });
    }

    #[requires(matches!(self.stack.last(), Some(SyntaxFrame::Chain { .. })))]
    #[ensures(true)]
    fn exit_chain(&mut self) {
        let Some(SyntaxFrame::Chain { mut items }) = self.stack.pop() else {
            panic!("syntax tree walker exited a chain without entering it");
        };
        if self.recovery_errors.is_some() {
            sort_tree_values_by_source(&mut items);
        }
        let items = flatten_chain_tree_items::<M>(items);
        if !items.is_empty() {
            self.push_value(TreeValue::Collection(items));
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        if self.render_error.is_some() {
            return;
        }
        self.last_position = M::atom_end_position(atom);
        self.recovery_projection.separate();
        match M::atom_tree_value(atom, self.source, self.options, &self.leaf_budget) {
            Ok(value) => self.push_value(value),
            Err(error) => {
                self.render_error = Some(error);
                self.push_value(TreeValue::Text(String::new()));
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_absent_optional_field(&mut self, field: FieldRef) {
        if self.render_error.is_some() || !self.options.show_elided {
            return;
        }
        let Some(node) = current_syntax_node(&self.stack) else {
            return;
        };
        let Some(cmavo) = M::elidable_terminator(node, field) else {
            return;
        };
        let Some(position) = self.last_position.clone() else {
            return;
        };
        self.recovery_projection.separate();
        self.push_value(elided_cmavo_tree_value(cmavo, position, self.options));
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error<E: RecoveryItemState + Serialize>(&mut self, item: &'tree E) {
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
            Ok(item) => self.push_value(TreeValue::Error {
                error: new!(RecoveryTreeError {
                    text: item.text.clone(),
                    span: Some((item.span.char_start, item.span.char_end)),
                    error_index: item.error_index,
                    diagnostic_count: item.diagnostic_count,
                    diagnostic_code: item.diagnostic_code.clone(),
                    expected: item.expected.clone(),
                }),
            }),
            Err(error) => self.render_error = Some(error),
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn flatten_chain_tree_items<M>(items: Vec<TreeValue>) -> Vec<TreeValue>
where
    M: SyntaxRenderModel,
{
    let mut flattened = Vec::new();
    for item in items {
        flattened.extend(split_chain_link_tree_value::<M>(item));
    }
    flattened
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn split_chain_link_tree_value<M>(mut value: TreeValue) -> Vec<TreeValue>
where
    M: SyntaxRenderModel,
{
    let mut syntax_layers = Vec::new();
    while let TreeValue::Syntax {
        syntax_ids,
        value: inner,
    } = value
    {
        syntax_layers.push(syntax_ids);
        value = *inner;
    }
    let mut parts = match value {
        TreeValue::Node(node) => {
            if !node.entries.iter().any(|entry| {
                entry
                    .label
                    .is_some_and(|label| M::chain_link_element_field(node.constructor, label))
            }) {
                vec![TreeValue::Node(node)]
            } else {
                split_chain_link_node_tree_value(node, M::chain_link_element_field)
            }
        }
        value => vec![value],
    };
    for syntax_ids in syntax_layers.into_iter().rev() {
        if let Some(first) = parts.first_mut() {
            let first_value = std::mem::replace(first, TreeValue::Collection(Vec::new()));
            *first = syntax_value(syntax_ids, first_value);
        }
    }
    parts
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn split_chain_link_node_tree_value(
    mut node: TreeNode,
    is_element_field: impl Fn(&'static str, &'static str) -> bool,
) -> Vec<TreeValue> {
    let constructor = node.constructor;
    let Some(element_index) = node.entries.iter().position(|entry| {
        entry
            .label
            .is_some_and(|label| is_element_field(constructor, label))
    }) else {
        return vec![TreeValue::Node(node)];
    };

    let mut prefix = Vec::new();
    let mut suffix = Vec::new();
    let mut element = None;
    for (index, entry) in std::mem::take(&mut node.entries).into_iter().enumerate() {
        if index == element_index {
            element = Some(entry.value);
        } else if index < element_index {
            prefix.push(entry);
        } else {
            suffix.push(entry);
        }
    }

    let mut parts = Vec::new();
    if !prefix.is_empty() {
        parts.push(TreeValue::Node(TreeNode {
            constructor,
            entries: prefix,
        }));
    }
    parts.push(element.expect("element index came from the entries"));
    if !suffix.is_empty() {
        parts.push(TreeValue::Node(TreeNode {
            constructor,
            entries: suffix,
        }));
    }
    parts
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
struct RenderedPosition {
    byte_end: usize,
    char_end: usize,
}

#[requires(true)]
#[ensures(true)]
fn current_syntax_node<'tree, M>(stack: &[SyntaxFrame<'tree, M>]) -> Option<M::Node<'tree>>
where
    M: SyntaxRenderModel,
{
    stack.iter().rev().find_map(|frame| match frame {
        SyntaxFrame::Node { node_ref, .. } => Some(*node_ref),
        SyntaxFrame::Field { .. } | SyntaxFrame::Collection { .. } | SyntaxFrame::Chain { .. } => {
            None
        }
    })
}

#[requires(span.byte_start <= span.byte_end)]
#[requires(span.char_start <= span.char_end)]
#[ensures(ret.byte_end == span.byte_end)]
fn span_end_position(span: &SourceSpan) -> RenderedPosition {
    RenderedPosition {
        byte_end: span.byte_end,
        char_end: span.char_end,
    }
}

#[requires(true)]
#[ensures(true)]
fn elided_cmavo_tree_value(
    cmavo: Cmavo,
    position: RenderedPosition,
    options: TreeRenderOptions,
) -> TreeValue {
    TreeValue::Word {
        constructor: "Cmavo",
        phonemes: elided_cmavo_text(cmavo, options.phonemes),
        span: Some((position.char_end, position.char_end)),
        elided: true,
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn elided_cmavo_text(cmavo: Cmavo, options: jbotci_morphology::PhonemeRenderOptions) -> String {
    Phonemes::from_canonical(cmavo.canonical_text().to_owned())
        .expect("cmavo canonical text is valid phoneme text")
        .render(options)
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
    output_label: Option<&'static str>,
    constructor: Option<&'static str>,
    syntax_ids: Vec<RawSyntaxNodeId>,
    remaining: Vec<TreeEntry>,
    collapsed: Vec<TreeEntry>,
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn collapse_value(value: TreeValue) -> TreeValue {
    let mut next = Some(TreeEntry { label: None, value });
    let mut frames = Vec::<CollapseFrame>::new();
    let mut completed = None;

    loop {
        if let Some(entry) = next.take() {
            match entry.value {
                TreeValue::Node(mut node) => {
                    let mut remaining = std::mem::take(&mut node.entries);
                    remaining.reverse();
                    frames.push(CollapseFrame {
                        output_label: entry.label,
                        constructor: Some(node.constructor),
                        syntax_ids: Vec::new(),
                        remaining,
                        collapsed: Vec::new(),
                    });
                    continue;
                }
                TreeValue::Collection(items) => {
                    let mut remaining = items
                        .into_iter()
                        .map(|value| TreeEntry { label: None, value })
                        .collect::<Vec<_>>();
                    remaining.reverse();
                    frames.push(CollapseFrame {
                        output_label: entry.label,
                        constructor: None,
                        syntax_ids: Vec::new(),
                        remaining,
                        collapsed: Vec::new(),
                    });
                    continue;
                }
                TreeValue::Syntax { syntax_ids, value } => {
                    if syntax_ids.is_empty() {
                        next = Some(TreeEntry {
                            label: entry.label,
                            value: *value,
                        });
                    } else {
                        frames.push(CollapseFrame {
                            output_label: entry.label,
                            constructor: None,
                            syntax_ids,
                            remaining: vec![TreeEntry {
                                label: None,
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

        let value = if let Some(constructor) = frame.constructor {
            let mut entries = frame.collapsed;
            if entries.len() == 1 {
                entries
                    .pop()
                    .expect("length check guarantees one entry")
                    .value
            } else {
                TreeValue::Node(TreeNode {
                    constructor,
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
            let value = frame
                .collapsed
                .pop()
                .expect("syntax collapse frame follows one collapsed child")
                .value;
            syntax_value(frame.syntax_ids, value)
        };
        completed = Some(TreeEntry {
            label: frame.output_label,
            value,
        });
    }
}

/// One step of a tree render.
///
/// The steps sit on a heap stack. A native frame per node overflows the
/// default thread on a deep `lo nu` chain.
#[invariant(true)]
#[invariant(::Value { .. } => true)]
#[invariant(::SyntaxOutgoing { .. } => true)]
#[invariant(::NodeSuffix { .. } => true)]
#[invariant(::EntryPrefix { .. } => true)]
#[invariant(::InlineEntryPrefix { .. } => true)]
#[invariant(::ItemPrefix { .. } => true)]
#[invariant(::InlineItemPrefix { .. } => true)]
#[invariant(::CollectionSuffix { .. } => true)]
#[invariant(::CollectionClose => true)]
#[invariant(::CollectionItems { .. } => true)]
#[invariant(::NodeEntries { .. } => true)]
#[invariant(::Comma => true)]
enum RenderStep<'a> {
    Value {
        value: &'a TreeValue,
        indent: usize,
    },
    SyntaxOutgoing {
        outgoing: Vec<ReferenceName>,
    },
    NodeSuffix {
        indent: usize,
        trail: bool,
    },
    EntryPrefix {
        child_indent: usize,
        label: Option<&'static str>,
    },
    InlineEntryPrefix {
        comma: bool,
        label: Option<&'static str>,
    },
    ItemPrefix {
        child_indent: usize,
    },
    InlineItemPrefix {
        comma: bool,
    },
    CollectionSuffix {
        indent: usize,
    },
    CollectionClose,
    /// The opening bracket is already written. The cursor is the unread tail.
    CollectionItems {
        rest: std::slice::Iter<'a, TreeValue>,
        child_indent: usize,
        inline: bool,
        seen: bool,
    },
    /// The opening brace is already written. The cursor is the unread tail.
    NodeEntries {
        rest: std::slice::Iter<'a, TreeEntry>,
        child_indent: usize,
        inline: bool,
        seen: bool,
    },
    Comma,
}

#[cfg(test)]
thread_local! {
    static TREE_CHILD_VISITS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Children taken from an open tree group since the last read.
#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn take_tree_child_visits() -> u64 {
    TREE_CHILD_VISITS.with(|count| count.replace(0))
}

#[requires(true)]
#[ensures(true)]
fn note_tree_child_visit() {
    #[cfg(test)]
    TREE_CHILD_VISITS.with(|count| count.set(count.get().saturating_add(1)));
}

#[derive(Debug)]
#[invariant(true)]
struct TreeRenderer<'references> {
    color: bool,
    glyphs: GlyphStyle,
    indent_step: Indentation,
    show_spans: bool,
    references: Option<&'references ReferenceDisplayModel>,
    cancellation: &'references jbotci_interrupt::CancellationToken,
    output: BudgetedWriter,
}

impl TreeRenderer<'_> {
    /// One acquire load. The writer turns it into [`OutputError::Interrupted`].
    #[requires(true)]
    #[ensures(ret.is_ok() || self.cancellation.is_cancelled())]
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
    fn render_value(&mut self, value: &TreeValue, indent: usize) -> std::io::Result<()> {
        let mut steps = vec![RenderStep::Value { value, indent }];
        while let Some(step) = steps.pop() {
            match step {
                RenderStep::Comma => {
                    self.output
                        .write_all(self.punctuation_token(",").as_bytes())?;
                }
                RenderStep::SyntaxOutgoing { outgoing } => {
                    for name in &outgoing {
                        self.output.write_all(b" ")?;
                        self.output
                            .write_all(self.punctuation_token(self.glyphs.arrow()).as_bytes())?;
                        self.output.write_all(
                            self.reference_name(name, ReferenceRenderRole::Reference)
                                .as_bytes(),
                        )?;
                    }
                }
                RenderStep::NodeSuffix { indent, trail } => {
                    if trail {
                        self.output.write_all(b"\n")?;
                        self.push_indent(indent)?;
                    }
                    self.output
                        .write_all(self.punctuation_token("}").as_bytes())?;
                }
                RenderStep::CollectionSuffix { indent } => {
                    self.output.write_all(b"\n")?;
                    self.push_indent(indent)?;
                    self.output
                        .write_all(self.punctuation_token("]").as_bytes())?;
                }
                RenderStep::CollectionClose => {
                    self.output
                        .write_all(self.punctuation_token("]").as_bytes())?;
                }
                RenderStep::CollectionItems {
                    mut rest,
                    child_indent,
                    inline,
                    seen,
                } => {
                    // One cursor for this group. The next child stays unread
                    // until this child is emitted.
                    self.stop_if_cancelled()?;
                    let Some(value) = rest.next() else {
                        continue;
                    };
                    note_tree_child_visit();
                    steps.push(RenderStep::CollectionItems {
                        rest,
                        child_indent,
                        inline,
                        seen: true,
                    });
                    if inline {
                        steps.push(RenderStep::Value { value, indent: 0 });
                        steps.push(RenderStep::InlineItemPrefix { comma: seen });
                    } else {
                        steps.push(RenderStep::Comma);
                        steps.push(RenderStep::Value {
                            value,
                            indent: child_indent,
                        });
                        steps.push(RenderStep::ItemPrefix { child_indent });
                    }
                }
                RenderStep::NodeEntries {
                    mut rest,
                    child_indent,
                    inline,
                    seen,
                } => {
                    self.stop_if_cancelled()?;
                    let Some(entry) = rest.next() else {
                        continue;
                    };
                    note_tree_child_visit();
                    steps.push(RenderStep::NodeEntries {
                        rest,
                        child_indent,
                        inline,
                        seen: true,
                    });
                    if inline {
                        steps.push(RenderStep::Value {
                            value: &entry.value,
                            indent: 0,
                        });
                        steps.push(RenderStep::InlineEntryPrefix {
                            comma: seen,
                            label: entry.label,
                        });
                    } else {
                        steps.push(RenderStep::Comma);
                        steps.push(RenderStep::Value {
                            value: &entry.value,
                            indent: child_indent,
                        });
                        steps.push(RenderStep::EntryPrefix {
                            child_indent,
                            label: entry.label,
                        });
                    }
                }
                RenderStep::EntryPrefix {
                    child_indent,
                    label,
                } => {
                    self.stop_if_cancelled()?;
                    self.output.write_all(b"\n")?;
                    self.push_indent(child_indent)?;
                    if let Some(label) = label {
                        self.output.write_all(self.field_token(label).as_bytes())?;
                        self.output
                            .write_all(self.punctuation_token(":").as_bytes())?;
                        self.output.write_all(b" ")?;
                    }
                }
                RenderStep::InlineEntryPrefix { comma, label } => {
                    self.stop_if_cancelled()?;
                    if comma {
                        self.output
                            .write_all(self.punctuation_token(",").as_bytes())?;
                    }
                    if let Some(label) = label {
                        self.output.write_all(self.field_token(label).as_bytes())?;
                        self.output
                            .write_all(self.punctuation_token(":").as_bytes())?;
                    }
                }
                RenderStep::ItemPrefix { child_indent } => {
                    self.stop_if_cancelled()?;
                    self.output.write_all(b"\n")?;
                    self.push_indent(child_indent)?;
                }
                RenderStep::InlineItemPrefix { comma } => {
                    self.stop_if_cancelled()?;
                    if comma {
                        self.output
                            .write_all(self.punctuation_token(",").as_bytes())?;
                    }
                }
                RenderStep::Value { value, indent } => {
                    self.stop_if_cancelled()?;
                    self.queue_tree_value(&mut steps, value, indent)?;
                }
            }
        }
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    fn queue_tree_value<'a>(
        &mut self,
        steps: &mut Vec<RenderStep<'a>>,
        value: &'a TreeValue,
        indent: usize,
    ) -> std::io::Result<()> {
        match value {
            TreeValue::Node(node) => self.queue_tree_node(steps, node, indent),
            TreeValue::Collection(items) => self.queue_tree_collection(steps, items, indent),
            TreeValue::Syntax { syntax_ids, value } => {
                self.queue_syntax_value(steps, syntax_ids, value, indent)
            }
            TreeValue::Word {
                constructor,
                phonemes,
                span,
                elided,
            } => self.render_word(constructor, phonemes, *span, *elided),
            TreeValue::Verbatim { text, span, .. } => self.render_verbatim(text, *span),
            TreeValue::Error { error } => self.render_error(&error.text, error.span),
            TreeValue::Text(text) => self.render_string_literal(text, false, false),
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
    fn queue_syntax_value<'a>(
        &mut self,
        steps: &mut Vec<RenderStep<'a>>,
        syntax_ids: &'a [RawSyntaxNodeId],
        value: &'a TreeValue,
        indent: usize,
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
        if let Some(outgoing) = annotations.map(|annotations| annotations.outgoing) {
            if !outgoing.is_empty() {
                steps.push(RenderStep::SyntaxOutgoing { outgoing });
            }
        }
        steps.push(RenderStep::Value { value, indent });
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    fn queue_tree_node<'a>(
        &mut self,
        steps: &mut Vec<RenderStep<'a>>,
        node: &'a TreeNode,
        indent: usize,
    ) -> std::io::Result<()> {
        self.output
            .write_all(self.constructor_token(node.constructor).as_bytes())?;
        // Span output is off for the usual tree. Skip the walk. A deep tree
        // still fits the default thread.
        if self.show_spans {
            self.render_optional_node_span(tree_node_span(node))?;
        }
        if self.indent_step.spaces() != 0 {
            self.output.write_all(b" ")?;
        }
        self.output
            .write_all(self.punctuation_token("{").as_bytes())?;
        if node.entries.is_empty() {
            self.output
                .write_all(self.punctuation_token("}").as_bytes())?;
            return Ok(());
        }
        let step = self.indent_step.spaces();
        let inline = step == 0;
        let child_indent = if inline {
            0
        } else {
            indent
                .checked_add(step)
                .ok_or_else(|| std::io::Error::other("tree indentation overflow"))?
        };
        steps.push(RenderStep::NodeSuffix {
            indent,
            trail: !inline,
        });
        steps.push(RenderStep::NodeEntries {
            rest: node.entries.iter(),
            child_indent,
            inline,
            seen: false,
        });
        Ok(())
    }

    #[requires(!constructor.is_empty())]
    #[ensures(true)]
    fn render_word(
        &mut self,
        constructor: &str,
        phonemes: &str,
        span: Option<(usize, usize)>,
        elided: bool,
    ) -> std::io::Result<()> {
        self.output
            .write_all(self.constructor_token(constructor).as_bytes())?;
        self.render_optional_node_span(span)?;
        self.output.write_all(b" ")?;
        self.render_string_literal(phonemes, elided, false)
    }

    #[requires(true)]
    #[ensures(true)]
    fn render_verbatim(&mut self, text: &str, span: Option<(usize, usize)>) -> std::io::Result<()> {
        self.output
            .write_all(self.constructor_token("Verbatim").as_bytes())?;
        self.render_optional_node_span(span)?;
        self.output.write_all(b" ")?;
        self.render_string_literal(text, false, false)
    }

    #[requires(true)]
    #[ensures(true)]
    fn render_error(&mut self, text: &str, span: Option<(usize, usize)>) -> std::io::Result<()> {
        self.output
            .write_all(self.error_constructor_token().as_bytes())?;
        self.render_optional_node_span(span)?;
        self.output.write_all(b" ")?;
        self.render_string_literal(text, false, true)
    }

    #[requires(true)]
    #[ensures(true)]
    fn queue_tree_collection<'a>(
        &mut self,
        steps: &mut Vec<RenderStep<'a>>,
        items: &'a [TreeValue],
        indent: usize,
    ) -> std::io::Result<()> {
        self.output
            .write_all(self.punctuation_token("[").as_bytes())?;
        if items.is_empty() {
            self.output
                .write_all(self.punctuation_token("]").as_bytes())?;
            return Ok(());
        }
        let step = self.indent_step.spaces();
        let inline = step == 0;
        let child_indent = if inline {
            0
        } else {
            indent
                .checked_add(step)
                .ok_or_else(|| std::io::Error::other("tree indentation overflow"))?
        };
        if inline {
            steps.push(RenderStep::CollectionClose);
        } else {
            steps.push(RenderStep::CollectionSuffix { indent });
        }
        steps.push(RenderStep::CollectionItems {
            rest: items.iter(),
            child_indent,
            inline,
            seen: false,
        });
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
            output.push_str(&self.punctuation_token(self.glyphs.slot_open()));
            output.push_str(&self.color_token(&slot.text(), ColorRole::ReferenceSlot));
            output.push_str(&self.punctuation_token(self.glyphs.slot_close()));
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
    #[ensures(!self.color -> ret == text)]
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
#[expensive_ensures(values.windows(2).all(|pair| value_span(&pair[0]).map(|span| span.0).unwrap_or(usize::MAX) <= value_span(&pair[1]).map(|span| span.0).unwrap_or(usize::MAX)))]
fn sort_tree_values_by_source(values: &mut [TreeValue]) {
    values.sort_by_key(|value| value_span(value).map(|span| span.0).unwrap_or(usize::MAX));
}

#[requires(true)]
#[expensive_ensures(entries.windows(2).all(|pair| value_span(&pair[0].value).map(|span| span.0).unwrap_or(usize::MAX) <= value_span(&pair[1].value).map(|span| span.0).unwrap_or(usize::MAX)))]
fn sort_tree_entries_by_source(entries: &mut [TreeEntry]) {
    entries.sort_by_key(|entry| {
        value_span(&entry.value)
            .map(|span| span.0)
            .unwrap_or(usize::MAX)
    });
}

#[requires(true)]
#[ensures(ret.is_none_or(|(start, end)| start <= end))]
fn value_span(value: &TreeValue) -> Option<(usize, usize)> {
    // One native frame per node overflows the default thread on a deep tree.
    // The pending values sit on a heap stack. The union does not depend on order.
    let mut pending = vec![value];
    let mut start = None;
    let mut end = None;
    while let Some(value) = pending.pop() {
        match value {
            TreeValue::Node(node) => {
                for entry in &node.entries {
                    pending.push(&entry.value);
                }
            }
            TreeValue::Collection(items) => {
                for item in items {
                    pending.push(item);
                }
            }
            TreeValue::Syntax { value, .. } => pending.push(value),
            TreeValue::Word { span, .. } | TreeValue::Verbatim { span, .. } => {
                if let Some((item_start, item_end)) = *span {
                    start =
                        Some(start.map_or(item_start, |current: usize| current.min(item_start)));
                    end = Some(end.map_or(item_end, |current: usize| current.max(item_end)));
                }
            }
            TreeValue::Error { error } => {
                if let Some((item_start, item_end)) = error.span {
                    start =
                        Some(start.map_or(item_start, |current: usize| current.min(item_start)));
                    end = Some(end.map_or(item_end, |current: usize| current.max(item_end)));
                }
            }
            TreeValue::Text(_) => {}
            TreeValue::Span {
                char_start,
                char_end,
                ..
            } => {
                start = Some(start.map_or(*char_start, |current: usize| current.min(*char_start)));
                end = Some(end.map_or(*char_end, |current: usize| current.max(*char_end)));
            }
        }
    }
    match (start, end) {
        (Some(start), Some(end)) => Some((start, end)),
        _ => None,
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
#[invariant(true)]
#[invariant(::Node => true)]
#[invariant(::Field => true)]
enum MorphologyFrame {
    Node {
        constructor: &'static str,
        entries: Vec<TreeEntry>,
    },
    Field {
        name: Option<&'static str>,
        primary: bool,
        values: Vec<TreeValue>,
    },
}

#[derive(Debug)]
#[invariant(true)]
struct MorphologyTreeBuilder<'source> {
    source: &'source str,
    options: TreeRenderOptions,
    leaf_budget: crate::budget::OutputBudget,
    stack: Vec<MorphologyFrame>,
    root: Option<TreeValue>,
    limit_error: Option<OutputError>,
}

impl<'source> MorphologyTreeBuilder<'source> {
    #[requires(true)]
    #[ensures(ret.source == source)]
    fn new(
        source: &'source str,
        options: TreeRenderOptions,
        leaf_budget: &crate::budget::OutputBudget,
    ) -> Self {
        Self {
            source,
            options,
            leaf_budget: leaf_budget.clone(),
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
    fn push_value(&mut self, value: TreeValue) {
        match self.stack.last_mut() {
            Some(MorphologyFrame::Field { values, .. }) => values.push(value),
            Some(MorphologyFrame::Node { entries, .. }) => {
                entries.push(TreeEntry { label: None, value })
            }
            None => self.root = Some(value),
        }
    }

    /// Copy trimmed quote text and charge its JSON string body.
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|copied| copied.len() <= text.len()) || ret.is_err())]
    #[expensive_ensures(ret.as_ref().is_ok_and(|copied| copied == text.trim()) || ret.is_err())]
    fn copy_quote(&mut self, text: &str) -> Result<String, OutputError> {
        let trimmed = text.trim();
        let Some(bytes) =
            crate::json_writer::json_string_body_len_within(trimmed, self.leaf_budget.remaining())
        else {
            return Err(OutputError::Limit {
                limit: self.leaf_budget.limit(),
            });
        };
        self.leaf_budget
            .copy_accounted(trimmed, bytes)
            .map_err(|error| OutputError::Limit { limit: error.limit })
    }
}

impl<'tree> TreeVisitor<'tree> for MorphologyTreeBuilder<'_> {
    type Node = jbotci_morphology::NodeRef<'tree>;
    type Atom = jbotci_morphology::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        self.stack.push(MorphologyFrame::Node {
            constructor: node.constructor_name(),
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
    fn exit_node(&mut self, _node: Self::Node) {
        let Some(MorphologyFrame::Node {
            constructor,
            entries,
        }) = self.stack.pop()
        else {
            panic!("morphology tree walker exited a node without entering it");
        };
        if self.limit_error.is_some() {
            self.push_value(TreeValue::Text(String::new()));
            return;
        }
        let value = match morphology_node_value(constructor, &entries, self.options) {
            Some(value) => value,
            None => TreeValue::Node(TreeNode {
                constructor,
                entries,
            }),
        };
        self.push_value(value);
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, field: FieldRef) {
        self.stack.push(MorphologyFrame::Field {
            name: field.name,
            primary: field.primary,
            values: Vec::new(),
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, _field: FieldRef) {
        let Some(MorphologyFrame::Field {
            name,
            primary,
            values,
        }) = self.stack.pop()
        else {
            panic!("morphology tree walker exited a field without entering it");
        };
        if values.is_empty() {
            return;
        }
        let Some(MorphologyFrame::Node { entries, .. }) = self.stack.last_mut() else {
            panic!("morphology tree field has no containing node");
        };
        if primary {
            for value in values {
                match value {
                    TreeValue::Collection(items) => {
                        entries.extend(
                            items
                                .into_iter()
                                .map(|value| TreeEntry { label: None, value }),
                        );
                    }
                    value => entries.push(TreeEntry { label: None, value }),
                }
            }
        } else {
            let value = if values.len() == 1 {
                values.into_iter().next().expect("length checked")
            } else {
                TreeValue::Collection(values)
            };
            entries.push(TreeEntry { label: name, value });
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        if self.limit_error.is_some() {
            return;
        }
        let value = match atom {
            jbotci_morphology::AtomRef::Phonemes(phonemes) => {
                TreeValue::Text(phonemes.render(self.options.phonemes))
            }
            jbotci_morphology::AtomRef::String(text) => match self.copy_quote(text) {
                Ok(copied) => TreeValue::Text(copied),
                Err(error) => {
                    self.limit_error = Some(error);
                    TreeValue::Text(String::new())
                }
            },
            jbotci_morphology::AtomRef::SourceSpan(span) => source_span_value(span),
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
) -> Option<TreeValue> {
    word_node_value(constructor, entries, options)
        .or_else(|| jvopau_node_value(constructor, entries, options))
        .or_else(|| verbatim_node_value(constructor, entries))
}

#[requires(true)]
#[ensures(true)]
fn word_node_value(
    constructor: &'static str,
    entries: &[TreeEntry],
    options: TreeRenderOptions,
) -> Option<TreeValue> {
    let kind = word_kind_from_constructor(constructor)?;
    let phonemes = if kind == WordKind::Lujvo && options.decompose_lujvo {
        lujvo_phoneme_text_from_entries(entries, true, options.glyphs)?
    } else if kind == WordKind::Lujvo {
        lujvo_phoneme_text_from_entries(entries, false, options.glyphs)?
    } else {
        phonemes_from_labelled_entries(entries)?.render(options.phonemes)
    };
    Some(TreeValue::Word {
        constructor,
        phonemes,
        span: span_from_labelled_entries(entries),
        elided: false,
    })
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
        phonemes_from_labelled_entries(entries)?.render(options.phonemes),
    ))
}

#[requires(true)]
#[ensures(true)]
fn verbatim_node_value(constructor: &'static str, entries: &[TreeEntry]) -> Option<TreeValue> {
    if constructor != "Verbatim" {
        return None;
    }
    for entry in entries {
        if let (Some("text"), TreeValue::Text(text)) = (entry.label, &entry.value) {
            return Some(TreeValue::Verbatim {
                text: text.trim().to_owned(),
                span: span_from_labelled_entries(entries),
            });
        }
    }
    None
}

#[requires(true)]
#[ensures(true)]
fn phonemes_from_labelled_entries(entries: &[TreeEntry]) -> Option<Phonemes> {
    for entry in entries {
        if let (Some("phonemes") | None, TreeValue::Text(text)) = (entry.label, &entry.value) {
            return Phonemes::from_canonical(text.clone()).ok();
        }
    }
    None
}

#[requires(true)]
#[ensures(true)]
fn lujvo_phoneme_text_from_entries(
    entries: &[TreeEntry],
    decompose: bool,
    glyphs: GlyphStyle,
) -> Option<String> {
    let mut parts = Vec::new();
    for entry in entries {
        match &entry.value {
            TreeValue::Text(part) => parts.push(part.clone()),
            TreeValue::Collection(values) => {
                for part in values {
                    if let TreeValue::Text(part) = part {
                        parts.push(part.clone());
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
        .find_map(|entry| match (&entry.label, &entry.value) {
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
fn word_kind_from_constructor(constructor: &str) -> Option<WordKind> {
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
    fn a_quoted_tree_literal_keeps_the_original_control() {
        let value = TreeValue::Verbatim {
            text: "a\u{1b}b\u{7f}\u{85}c".to_owned(),
            span: None,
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
    fn wide_collection_stops_at_one_byte_after_the_first_item() {
        let _ = take_tree_child_visits();
        let value = TreeValue::Collection(vec![TreeValue::Text("a".to_owned()); 1_000_000]);
        let result = render_tree_value_with_limit(
            &value,
            TreeRenderOptions {
                color: false,
                indent: crate::Indentation::compact(),
                show_spans: false,
                ..TreeRenderOptions::default()
            },
            None,
            ByteLimit::new(1).expect("positive limit"),
            &jbotci_interrupt::CancellationToken::never(),
        );
        // The leaf is JSON text. `serde_json` wraps the budget error, so the
        // public error is not `Limit`. The visit count is the stop.
        assert!(result.is_err(), "{result:?}");
        assert_eq!(take_tree_child_visits(), 1);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wide_node_stops_at_two_bytes_after_the_first_entry() {
        let _ = take_tree_child_visits();
        let value = TreeValue::Node(TreeNode {
            constructor: "N",
            entries: vec![
                TreeEntry {
                    label: None,
                    value: TreeValue::Text("a".to_owned()),
                };
                1_000_000
            ],
        });
        let result = render_tree_value_with_limit(
            &value,
            TreeRenderOptions {
                color: false,
                indent: crate::Indentation::compact(),
                show_spans: false,
                ..TreeRenderOptions::default()
            },
            None,
            ByteLimit::new(2).expect("positive limit"),
            &jbotci_interrupt::CancellationToken::never(),
        );
        // The constructor and the opening brace use the two bytes.
        // The visit count is the stop. The leaf write then fails.
        assert!(result.is_err(), "{result:?}");
        assert_eq!(take_tree_child_visits(), 1);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn deep_tree_renders_on_the_default_test_stack() {
        let mut value = TreeValue::Span {
            byte_start: 0,
            byte_end: 1,
            char_start: 3,
            char_end: 4,
        };
        for _ in 0..64 {
            value = TreeValue::Node(TreeNode {
                constructor: "N",
                entries: vec![TreeEntry { label: None, value }],
            });
        }
        assert_eq!(value_span(&value), Some((3, 4)));
        let output = render_tree_value_with_limit(
            &value,
            TreeRenderOptions {
                color: false,
                indent: crate::Indentation::compact(),
                show_spans: false,
                ..TreeRenderOptions::default()
            },
            None,
            ByteLimit::new(usize::MAX).expect("positive limit"),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("deep tree render");
        assert!(output.starts_with("N{"));
        assert!(output.contains("[3,4]"));
        assert_eq!(take_tree_child_visits(), 64);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wide_collection_scan_stops_when_the_flag_trips() {
        let _ = take_tree_child_visits();
        let value = TreeValue::Collection(vec![TreeValue::Text("a".to_owned()); 1_000]);
        let token = jbotci_interrupt::CancellationToken::trip_after_checks(6);
        let result = render_tree_value_with_limit(
            &value,
            TreeRenderOptions {
                color: false,
                indent: crate::Indentation::compact(),
                show_spans: false,
                ..TreeRenderOptions::default()
            },
            None,
            ByteLimit::new(usize::MAX).expect("positive limit"),
            &token,
        );
        assert!(matches!(result, Err(OutputError::Interrupted)));
        let visits = take_tree_child_visits();
        assert!(visits > 0, "the scan reads the cancellation flag");
        assert!(
            visits < 64,
            "a tripped flag stops the sibling cursor, visits {visits}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chain_link_split_preserves_prefix_element_suffix_order() {
        let parts = split_chain_link_node_tree_value(
            TreeNode {
                constructor: "Link",
                entries: vec![
                    TreeEntry {
                        label: Some("prefix"),
                        value: TreeValue::Text("before".to_owned()),
                    },
                    TreeEntry {
                        label: Some("element"),
                        value: TreeValue::Text("middle".to_owned()),
                    },
                    TreeEntry {
                        label: Some("suffix"),
                        value: TreeValue::Text("after".to_owned()),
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
                    entries: vec![TreeEntry {
                        label: Some("prefix"),
                        value: TreeValue::Text("before".to_owned()),
                    }],
                }),
                TreeValue::Text("middle".to_owned()),
                TreeValue::Node(TreeNode {
                    constructor: "Link",
                    entries: vec![TreeEntry {
                        label: Some("suffix"),
                        value: TreeValue::Text("after".to_owned()),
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
    fn renders_governed_termset_anchor_as_modal_reference() {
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
    fn text_body_custom_projection_fits_exact_output_len_and_rejects_one_byte_short() {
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
    fn discarded_niho_leading_connective_does_not_charge_leaf_budget() {
        let top_level = format!(
            "i i fi'o broda be zoi gy.{}.gy be'o fe'u bo ni'o mi klama",
            "a".repeat(1_000)
        );
        let text_body = format!(
            "tu'e i i fi'o broda be zoi gy.{}.gy be'o fe'u bo ni'o mi klama tu'u",
            "a".repeat(1_000)
        );
        for source in [top_level, text_body] {
            assert_generated_tree_exact_fit_and_short(&source);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn custom_projections_preserve_elided_terminator_spans_and_multiple_na_exact_fit() {
        let options = TreeRenderOptions {
            show_elided: true,
            show_spans: true,
            ..TreeRenderOptions::default()
        };
        let cases = [
            ("lu mi klama", "lihu: Cmavo @[11‥11) \"li'u\""),
            ("tu'e mi klama", "tuhu: Cmavo @[13‥13) \"tu'u\""),
            ("tu'e", "tuhu: Cmavo @[4‥4) \"tu'u\""),
            ("be zoi gy. hi .gy", "beho: Cmavo @[17‥17) \"be'o\""),
            ("na na", "Other @[0‥5)"),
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
