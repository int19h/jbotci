//! Independent corpus verification oracles for syntax field order, morphology token-stream
//! partitioning, and accepted parser-construction recovery ownership (`design.md:169`).
//!
//! Two independent sources break any shared-descent tautology (`B1`):
//! 1. **Field & token order**: `jbotci_syntax::syntax_tokens(words)` (the prepared morphology
//!    token stream, independent of `jbotci-tree-macros` and `jbotci-syntax-macros` traversal)
//!    partitioned monotonically 1-to-1 by visited `ConsumedToken` and `SkippedTokens`
//!    occurrences, paired with per-node field-sequence verification directly against
//!    `SYNTAX_GRAMMAR_RULES` (catching even zero-token `Option::None` / empty-`Vec` field swaps).
//! 2. **Skip & replacement ownership**: `AcceptedParserRecoveryEmission` events captured directly
//!    from the handwritten runtime emission sites (`recovered_field_parser`,
//!    `recovered_greedy_many_field_parser`, and `degraded_recovered_text`) with automatic
//!    backtracking rollback and packrat memo replay, resolved purely against
//!    `SYNTAX_GRAMMAR_RULES` (`next_stored_field` vs `NodeTrailing`) and checked 1-to-1 against
//!    the final AST's `(constructor, field_name, field_index, slot_kind, item)` owners.

use std::cell::RefCell;
use std::collections::HashMap;

#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_invariant, invariant, new, requires};
use jbotci_morphology::{WordLike, WordLikeData};
use jbotci_tree::{FieldRef, TreeVisitor};
use vec1::Vec1;

use crate::generated_model::{self as model, SYNTAX_GRAMMAR_RULES, SyntaxGrammarRule, recovered};
pub use crate::grammar::{
    AcceptedParserConstructionTrace, AcceptedParserRecoveryEmission,
    AcceptedParserRecoveryEmissionData, AcceptedRuleOccurrence, AcceptedRuleOccurrenceData,
    AcceptedRuleParentLink, ParserRecoveryEmissionSite,
};
use crate::grammar::{replacement, with_captured_parse_construction_trace};
use crate::tree::SyntaxRecoveryItemData;
use crate::{
    ParseOptions, SyntaxRecoveryItem, SyntaxRecoveryParse, SyntaxRecoveryParseData, TextSyntax,
    Token, parse_syntax_entry_with_recovery_indexed,
};

/// Slot kind of an error owner in the recovered syntax AST.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndependentOwnerSlotKind {
    FieldPrefix,
    Payload,
    NodeTrailing,
}

/// Parent link of an observed grammar struct node occurrence in the final recovered AST.
#[invariant(!parent_constructor.is_empty())]
#[invariant(parent_field_name.is_none_or(|name| !name.is_empty()))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AstObservedParentLink {
    pub parent_ast_occurrence_id: usize,
    pub parent_constructor: &'static str,
    pub parent_field_name: Option<&'static str>,
    pub parent_field_index: usize,
    pub parent_sequence_index: Option<usize>,
}

/// Observed grammar struct node occurrence in the final recovered AST.
#[invariant(!constructor.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AstObservedNodeOccurrence {
    pub constructor: &'static str,
    pub parent: Option<AstObservedParentLink>,
}

/// Recovery error owner observed on the final recovered AST.
#[invariant(!node_constructor.is_empty())]
#[invariant(field_name.is_none_or(|name| !name.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AstObservedRecoveryOwner {
    pub owner_ast_occurrence_id: Option<usize>,
    pub node_constructor: &'static str,
    pub field_name: Option<&'static str>,
    pub field_index: Option<usize>,
    pub sequence_index: Option<usize>,
    pub slot: IndependentOwnerSlotKind,
    pub item: SyntaxRecoveryItem,
}

#[invariant(!rule_output.is_empty())]
#[derive(Debug, Clone)]
struct GrammarStructRuleSchema {
    rule_output: &'static str,
    allowed_ast_constructors: Vec<&'static str>,
    /// `(name, is_stored_field)` for every `field` or `require` parser step in `SYNTAX_GRAMMAR_RULES`.
    parser_steps: Vec<(&'static str, bool)>,
    /// Stored model field names in grammar declaration order (`kind == "field"`).
    stored_fields: Vec<&'static str>,
}

#[invariant(!by_rule_name.is_empty() && !by_ast_constructor.is_empty())]
struct GrammarRuleSchemaIndex {
    by_rule_name: HashMap<&'static str, GrammarStructRuleSchema>,
    by_ast_constructor: HashMap<&'static str, Vec<(Option<&'static str>, usize)>>,
}

#[requires(true)]
#[ensures(true)]
fn grammar_rule_schema_index() -> &'static GrammarRuleSchemaIndex {
    static INDEX: jbotci_process_table::ProcessTable<GrammarRuleSchemaIndex> =
        jbotci_process_table::ProcessTable::new(|| {
            let mut by_rule_name = HashMap::new();
            let mut by_ast_constructor = HashMap::new();
            for rule in SYNTAX_GRAMMAR_RULES {
                if rule.kind != "struct" {
                    continue;
                }
                let schema = build_struct_rule_schema(rule);
                let expected_field_refs: Vec<(Option<&'static str>, usize)> =
                    if schema.stored_fields.len() == 1 {
                        vec![(None, 0)]
                    } else {
                        schema
                            .stored_fields
                            .iter()
                            .enumerate()
                            .map(|(idx, &name)| (Some(name), idx))
                            .collect()
                    };
                by_ast_constructor.insert(rule.output, expected_field_refs);
                by_rule_name.insert(rule.name, schema);
            }
            new!(GrammarRuleSchemaIndex {
                by_rule_name,
                by_ast_constructor,
            })
        });
    &*INDEX
}

#[requires(rule.kind == "struct")]
#[ensures(!ret.allowed_ast_constructors.is_empty())]
fn build_struct_rule_schema(rule: &'static SyntaxGrammarRule) -> GrammarStructRuleSchema {
    let mut allowed_ast_constructors = vec![rule.output];
    match rule.output {
        "BaselineTermConnectedTenseModalSyntax" => {
            allowed_ast_constructors.push("ConnectedTenseModalSyntax");
        }
        "BaselineTermConnectedTenseModalContinuationSyntax" => {
            allowed_ast_constructors.push("ConnectedTenseModalContinuationSyntax");
        }
        _ => {}
    }
    let parser_steps = rule
        .fields
        .iter()
        .filter(|f| f.kind == "field" || f.kind == "require")
        .map(|f| (f.name, f.kind == "field"))
        .collect();
    let stored_fields = rule
        .fields
        .iter()
        .filter(|f| f.kind == "field")
        .map(|f| f.name)
        .collect();
    new!(GrammarStructRuleSchema {
        rule_output: rule.output,
        allowed_ast_constructors,
        parser_steps,
        stored_fields,
    })
}

#[invariant(::ConsumedToken => !token.source_spans().is_empty())]
#[expensive_invariant(::Skipped => tokens.iter().all(|token| !token.source_spans().is_empty()))]
#[invariant(::Missing => !expected.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
enum IndependentTokenEvent {
    ConsumedToken {
        token: Token,
    },
    Skipped {
        error_index: usize,
        tokens: Vec1<Token>,
    },
    Missing {
        error_index: usize,
        expected: String,
    },
}

impl IndependentTokenEvent {
    #[requires(true)]
    #[ensures(true)]
    fn from_recovery_item(item: &SyntaxRecoveryItem) -> Self {
        match item.as_data() {
            data!(SyntaxRecoveryItem::SkippedTokens {
                error_index,
                tokens,
            }) => new!(IndependentTokenEvent::Skipped {
                error_index: *error_index,
                tokens: tokens.clone(),
            }),
            data!(SyntaxRecoveryItem::MissingRequiredField {
                error_index,
                expected,
                ..
            }) => new!(IndependentTokenEvent::Missing {
                error_index: *error_index,
                expected: expected.clone(),
            }),
        }
    }
}

#[invariant(!constructor.is_empty())]
#[derive(Debug, Clone)]
struct ActiveNodeFrame {
    ast_occurrence_id: Option<usize>,
    constructor: &'static str,
    is_grammar_struct: bool,
    visited_fields: Vec<(Option<&'static str>, usize)>,
}

#[invariant(::Node => !frame.constructor.is_empty())]
#[invariant(::Field => !enclosing_constructor.is_empty())]
#[invariant(::Sequence => attached_field_frame_idx.is_none_or(|idx| idx > 0))]
#[derive(Debug, Clone)]
enum IndependentVisitFrame {
    Node {
        frame: ActiveNodeFrame,
    },
    Field {
        owner_ast_occurrence_id: Option<usize>,
        enclosing_constructor: &'static str,
        is_direct_grammar_field: bool,
        is_free_modifiers_wrapper_field: bool,
        field: FieldRef,
        direct_sequence_index: Option<usize>,
    },
    Sequence {
        attached_field_frame_idx: Option<usize>,
    },
}

#[invariant(field_order_error.borrow().as_ref().is_none_or(|err| !err.is_empty()))]
struct StrictTokenAndFieldVisitor {
    frames: RefCell<Vec<IndependentVisitFrame>>,
    tokens: RefCell<Vec<Token>>,
    field_order_error: RefCell<Option<String>>,
}

impl StrictTokenAndFieldVisitor {
    #[requires(true)]
    #[ensures(true)]
    fn new() -> Self {
        new!(StrictTokenAndFieldVisitor {
            frames: RefCell::new(Vec::new()),
            tokens: RefCell::new(Vec::new()),
            field_order_error: RefCell::new(None),
        })
    }

    #[requires(!err.is_empty())]
    #[ensures(true)]
    fn record_error(&self, err: String) {
        let mut slot = self.field_order_error.borrow_mut();
        if slot.is_none() {
            *slot = Some(err);
        }
    }
}

impl<'tree> TreeVisitor<'tree> for StrictTokenAndFieldVisitor {
    type Node = model::NodeRef<'tree>;
    type Atom = model::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        let constructor = node.constructor_name();
        let is_grammar_struct = !node.is_variant()
            && grammar_rule_schema_index()
                .by_ast_constructor
                .contains_key(constructor);
        self.frames
            .borrow_mut()
            .push(new!(IndependentVisitFrame::Node {
                frame: new!(ActiveNodeFrame {
                    ast_occurrence_id: None,
                    constructor,
                    is_grammar_struct,
                    visited_fields: Vec::new(),
                }),
            }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, node: Self::Node) {
        let Some(popped) = self.frames.borrow_mut().pop() else {
            self.record_error(format!(
                "unbalanced exit_node for {}",
                node.constructor_name()
            ));
            return;
        };
        let data!(IndependentVisitFrame::Node { frame }) = popped.as_data() else {
            self.record_error(format!(
                "expected Node frame on exit_node({}), found {popped:?}",
                node.constructor_name()
            ));
            return;
        };
        if frame.is_grammar_struct
            && let Some(expected) = grammar_rule_schema_index()
                .by_ast_constructor
                .get(frame.constructor)
            && &frame.visited_fields != expected
        {
            self.record_error(format!(
                "grammar field order mismatch on `{}`: visited {:?} != SYNTAX_GRAMMAR_RULES {:?}",
                frame.constructor, frame.visited_fields, expected
            ));
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, field: FieldRef) {
        let mut frames = self.frames.borrow_mut();
        let mut enclosing_constructor = "<missing>";
        let direct_parent = match frames.last().map(IndependentVisitFrame::as_data) {
            Some(data!(IndependentVisitFrame::Node { frame })) => {
                enclosing_constructor = frame.constructor;
                Some(frame.clone())
            }
            _ => {
                for ancestor in frames.iter().rev() {
                    if let data!(IndependentVisitFrame::Node { frame }) = ancestor.as_data() {
                        enclosing_constructor = frame.constructor;
                        break;
                    }
                }
                None
            }
        };
        let is_direct_grammar_field = direct_parent
            .as_ref()
            .is_some_and(|parent| parent.is_grammar_struct);
        if let Some(parent) = direct_parent {
            let mut parent_data = parent.into_data();
            parent_data.visited_fields.push((field.name, field.index));
            *frames.last_mut().expect("checked non-empty") = new!(IndependentVisitFrame::Node {
                frame: ActiveNodeFrame::from_data(parent_data),
            });
        }
        frames.push(new!(IndependentVisitFrame::Field {
            owner_ast_occurrence_id: None,
            enclosing_constructor,
            is_direct_grammar_field,
            is_free_modifiers_wrapper_field: false,
            field,
            direct_sequence_index: None,
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, _field: FieldRef) {
        let _ = self.frames.borrow_mut().pop();
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence(&mut self) {
        self.frames
            .borrow_mut()
            .push(new!(IndependentVisitFrame::Sequence {
                attached_field_frame_idx: None,
            }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_sequence(&mut self) {
        let _ = self.frames.borrow_mut().pop();
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let model::AtomRef::Token(token) = atom;
        self.tokens.borrow_mut().push(token.clone());
    }
}

#[invariant(true)]
struct ExactRecoveryItemCollector<'tree> {
    items: Vec<&'tree SyntaxRecoveryItem>,
}

impl<'tree> recovered::TreeWalker<'tree> for ExactRecoveryItemCollector<'tree> {
    #[requires(true)]
    #[ensures(true)]
    fn walk_recovered_error(&mut self, item: &'tree SyntaxRecoveryItem) {
        self.items.push(item);
    }
}

#[invariant(
    next_exact_item.get() <= exact_items.len()
        && structural_error.borrow().as_ref().is_none_or(|err| !err.is_empty())
)]
struct RecoveredOracleVisitor<'tree> {
    exact_items: Vec<&'tree SyntaxRecoveryItem>,
    next_exact_item: std::cell::Cell<usize>,
    frames: RefCell<Vec<IndependentVisitFrame>>,
    ast_occurrences: RefCell<Vec<AstObservedNodeOccurrence>>,
    events: RefCell<Vec<IndependentTokenEvent>>,
    owners: RefCell<Vec<AstObservedRecoveryOwner>>,
    structural_error: RefCell<Option<String>>,
}

impl<'tree> RecoveredOracleVisitor<'tree> {
    #[requires(true)]
    #[ensures(true)]
    fn new(exact_items: Vec<&'tree SyntaxRecoveryItem>) -> Self {
        new!(RecoveredOracleVisitor {
            exact_items,
            next_exact_item: std::cell::Cell::new(0),
            frames: RefCell::new(Vec::new()),
            ast_occurrences: RefCell::new(Vec::new()),
            events: RefCell::new(Vec::new()),
            owners: RefCell::new(Vec::new()),
            structural_error: RefCell::new(None),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn take_exact_recovery_item<E>(&self, visited: &'tree E) -> Option<SyntaxRecoveryItem> {
        let idx = self.next_exact_item.get();
        let Some(&exact) = self.exact_items.get(idx) else {
            self.record_error(format!(
                "TreeNode::visit_in_order visited more recovery items than TreeWalkable ({})",
                self.exact_items.len()
            ));
            return None;
        };
        self.next_exact_item.set(idx + 1);
        let visited_ptr = std::ptr::from_ref(visited).cast::<u8>();
        let exact_ptr = std::ptr::from_ref(exact).cast::<u8>();
        if visited_ptr != exact_ptr {
            self.record_error(format!(
                "TreeNode::visit_in_order and TreeWalkable disagreed on recovery item pointer at index {idx}"
            ));
            return None;
        }
        Some(exact.clone())
    }

    #[requires(!err.is_empty())]
    #[ensures(true)]
    fn record_error(&self, err: String) {
        let mut slot = self.structural_error.borrow_mut();
        if slot.is_none() {
            *slot = Some(err);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn innermost_grammar_field(
        &self,
    ) -> Option<(Option<usize>, &'static str, FieldRef, Option<usize>)> {
        self.frames
            .borrow()
            .iter()
            .rev()
            .find_map(|frame| match frame.as_data() {
                data!(IndependentVisitFrame::Field {
                    owner_ast_occurrence_id,
                    enclosing_constructor,
                    is_direct_grammar_field,
                    field,
                    direct_sequence_index,
                    ..
                }) if *is_direct_grammar_field => Some((
                    *owner_ast_occurrence_id,
                    *enclosing_constructor,
                    *field,
                    *direct_sequence_index,
                )),
                _ => None,
            })
    }

    #[requires(true)]
    #[ensures(true)]
    fn innermost_grammar_node(&self) -> Option<(Option<usize>, &'static str)> {
        self.frames
            .borrow()
            .iter()
            .rev()
            .find_map(|frame| match frame.as_data() {
                data!(IndependentVisitFrame::Node { frame }) if frame.is_grammar_struct => {
                    Some((frame.ast_occurrence_id, frame.constructor))
                }
                _ => None,
            })
    }
}

impl<'tree> TreeVisitor<'tree> for RecoveredOracleVisitor<'tree> {
    type Node = recovered::NodeRef<'tree>;
    type Atom = recovered::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        let constructor = node.constructor_name();
        let is_grammar_struct = !node.is_variant()
            && grammar_rule_schema_index()
                .by_ast_constructor
                .contains_key(constructor);
        let ast_occurrence_id = if is_grammar_struct {
            let parent = self.innermost_grammar_field().and_then(
                |(owner_occ_id, parent_ctor, field, seq_idx)| {
                    owner_occ_id.map(|parent_ast_occurrence_id| {
                        new!(AstObservedParentLink {
                            parent_ast_occurrence_id,
                            parent_constructor: parent_ctor,
                            parent_field_name: field.name,
                            parent_field_index: field.index,
                            parent_sequence_index: seq_idx,
                        })
                    })
                },
            );
            let mut occs = self.ast_occurrences.borrow_mut();
            let occ_id = occs.len();
            occs.push(new!(AstObservedNodeOccurrence {
                constructor,
                parent,
            }));
            Some(occ_id)
        } else {
            None
        };
        self.frames
            .borrow_mut()
            .push(new!(IndependentVisitFrame::Node {
                frame: new!(ActiveNodeFrame {
                    ast_occurrence_id,
                    constructor,
                    is_grammar_struct,
                    visited_fields: Vec::new(),
                }),
            }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, node: Self::Node) {
        let Some(popped) = self.frames.borrow_mut().pop() else {
            self.record_error(format!(
                "unbalanced exit_node for {}",
                node.constructor_name()
            ));
            return;
        };
        let data!(IndependentVisitFrame::Node { frame }) = popped.as_data() else {
            self.record_error(format!(
                "expected Node frame on exit_node({}), found {popped:?}",
                node.constructor_name()
            ));
            return;
        };
        if frame.is_grammar_struct
            && let Some(expected) = grammar_rule_schema_index()
                .by_ast_constructor
                .get(frame.constructor)
            && &frame.visited_fields != expected
        {
            self.record_error(format!(
                "recovered grammar field order mismatch on `{}`: visited {:?} != SYNTAX_GRAMMAR_RULES {:?}",
                frame.constructor, frame.visited_fields, expected
            ));
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, field: FieldRef) {
        let mut frames = self.frames.borrow_mut();
        let mut enclosing_constructor = "<missing>";
        let direct_parent = match frames.last().map(IndependentVisitFrame::as_data) {
            Some(data!(IndependentVisitFrame::Node { frame })) => {
                enclosing_constructor = frame.constructor;
                Some(frame.clone())
            }
            _ => {
                for ancestor in frames.iter().rev() {
                    if let data!(IndependentVisitFrame::Node { frame }) = ancestor.as_data() {
                        enclosing_constructor = frame.constructor;
                        break;
                    }
                }
                None
            }
        };
        let is_direct_grammar_field = direct_parent
            .as_ref()
            .is_some_and(|parent| parent.is_grammar_struct);
        let owner_ast_occurrence_id = direct_parent
            .as_ref()
            .and_then(|parent| parent.ast_occurrence_id);
        let is_free_modifiers_wrapper_field =
            !is_direct_grammar_field && field.name == Some("free_modifiers");
        if let Some(parent) = direct_parent {
            let mut parent_data = parent.into_data();
            parent_data.visited_fields.push((field.name, field.index));
            *frames.last_mut().expect("checked non-empty") = new!(IndependentVisitFrame::Node {
                frame: ActiveNodeFrame::from_data(parent_data),
            });
        }
        frames.push(new!(IndependentVisitFrame::Field {
            owner_ast_occurrence_id,
            enclosing_constructor,
            is_direct_grammar_field,
            is_free_modifiers_wrapper_field,
            field,
            direct_sequence_index: None,
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, _field: FieldRef) {
        let _ = self.frames.borrow_mut().pop();
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence(&mut self) {
        let mut frames = self.frames.borrow_mut();
        let mut attached_field_frame_idx = None;
        for (idx, frame) in frames.iter().enumerate().rev() {
            match frame.as_data() {
                data!(IndependentVisitFrame::Node { frame }) if frame.is_grammar_struct => {
                    break;
                }
                data!(IndependentVisitFrame::Field {
                    is_free_modifiers_wrapper_field: true,
                    ..
                }) => {
                    break;
                }
                data!(IndependentVisitFrame::Sequence {
                    attached_field_frame_idx: Some(_),
                }) => {
                    break;
                }
                data!(IndependentVisitFrame::Field {
                    is_direct_grammar_field: true,
                    direct_sequence_index: None,
                    ..
                }) => {
                    attached_field_frame_idx = Some(idx);
                    break;
                }
                _ => {}
            }
        }
        frames.push(new!(IndependentVisitFrame::Sequence {
            attached_field_frame_idx,
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence_element(&mut self, index: usize) {
        let mut frames = self.frames.borrow_mut();
        let Some(target_idx) = frames.last().and_then(|top| match top.as_data() {
            data!(IndependentVisitFrame::Sequence {
                attached_field_frame_idx,
            }) => *attached_field_frame_idx,
            _ => None,
        }) else {
            return;
        };
        let prev = frames[target_idx].clone();
        if let data!(IndependentVisitFrame::Field {
            owner_ast_occurrence_id,
            enclosing_constructor,
            is_direct_grammar_field,
            is_free_modifiers_wrapper_field,
            field,
            ..
        }) = prev.as_data()
        {
            frames[target_idx] = new!(IndependentVisitFrame::Field {
                owner_ast_occurrence_id: *owner_ast_occurrence_id,
                enclosing_constructor: *enclosing_constructor,
                is_direct_grammar_field: *is_direct_grammar_field,
                is_free_modifiers_wrapper_field: *is_free_modifiers_wrapper_field,
                field: *field,
                direct_sequence_index: Some(index),
            });
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_sequence_element(&mut self, _index: usize) {
        let mut frames = self.frames.borrow_mut();
        let Some(target_idx) = frames.last().and_then(|top| match top.as_data() {
            data!(IndependentVisitFrame::Sequence {
                attached_field_frame_idx,
            }) => *attached_field_frame_idx,
            _ => None,
        }) else {
            return;
        };
        let prev = frames[target_idx].clone();
        if let data!(IndependentVisitFrame::Field {
            owner_ast_occurrence_id,
            enclosing_constructor,
            is_direct_grammar_field,
            is_free_modifiers_wrapper_field,
            field,
            ..
        }) = prev.as_data()
        {
            frames[target_idx] = new!(IndependentVisitFrame::Field {
                owner_ast_occurrence_id: *owner_ast_occurrence_id,
                enclosing_constructor: *enclosing_constructor,
                is_direct_grammar_field: *is_direct_grammar_field,
                is_free_modifiers_wrapper_field: *is_free_modifiers_wrapper_field,
                field: *field,
                direct_sequence_index: None,
            });
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_sequence(&mut self) {
        let _ = self.frames.borrow_mut().pop();
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let recovered::AtomRef::Token(token) = atom;
        self.events
            .borrow_mut()
            .push(new!(IndependentTokenEvent::ConsumedToken {
                token: token.clone(),
            }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error(
        &mut self,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        let Some(decoded) = self.take_exact_recovery_item(item) else {
            return;
        };
        let (owner_ast_occurrence_id, node_constructor, field_name, field_index, sequence_index) =
            match self.innermost_grammar_field() {
                Some((occ_id, ctor, field, seq_idx)) => {
                    (occ_id, ctor, field.name, Some(field.index), seq_idx)
                }
                None => {
                    let (occ_id, ctor) =
                        self.innermost_grammar_node().unwrap_or((None, "<unknown>"));
                    (occ_id, ctor, None, None, None)
                }
            };
        self.events
            .borrow_mut()
            .push(IndependentTokenEvent::from_recovery_item(&decoded));
        self.owners
            .borrow_mut()
            .push(new!(AstObservedRecoveryOwner {
                owner_ast_occurrence_id,
                node_constructor,
                field_name,
                field_index,
                sequence_index,
                slot: IndependentOwnerSlotKind::Payload,
                item: decoded,
            }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_field_prefix_error(
        &mut self,
        _index: usize,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        let Some(decoded) = self.take_exact_recovery_item(item) else {
            return;
        };
        let frames = self.frames.borrow();
        let Some(top) = frames.last() else {
            drop(frames);
            self.record_error("visit_field_prefix_error outside any frame".to_owned());
            return;
        };
        let data!(IndependentVisitFrame::Field {
            owner_ast_occurrence_id,
            enclosing_constructor,
            field,
            ..
        }) = top.as_data()
        else {
            let msg = format!("visit_field_prefix_error outside direct Field frame: {top:?}");
            drop(frames);
            self.record_error(msg);
            return;
        };
        let occ_id = *owner_ast_occurrence_id;
        let ctor = *enclosing_constructor;
        let fname = field.name;
        let fidx = Some(field.index);
        drop(frames);
        self.events
            .borrow_mut()
            .push(IndependentTokenEvent::from_recovery_item(&decoded));
        self.owners
            .borrow_mut()
            .push(new!(AstObservedRecoveryOwner {
                owner_ast_occurrence_id: occ_id,
                node_constructor: ctor,
                field_name: fname,
                field_index: fidx,
                sequence_index: None,
                slot: IndependentOwnerSlotKind::FieldPrefix,
                item: decoded,
            }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_node_trailing_error(
        &mut self,
        _index: usize,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        let Some(decoded) = self.take_exact_recovery_item(item) else {
            return;
        };
        let frames = self.frames.borrow();
        let Some(top) = frames.last() else {
            drop(frames);
            self.record_error("visit_node_trailing_error outside any frame".to_owned());
            return;
        };
        let data!(IndependentVisitFrame::Node { frame }) = top.as_data() else {
            let msg = format!("visit_node_trailing_error outside direct Node frame: {top:?}");
            drop(frames);
            self.record_error(msg);
            return;
        };
        let occ_id = frame.ast_occurrence_id;
        let ctor = frame.constructor;
        drop(frames);
        self.events
            .borrow_mut()
            .push(IndependentTokenEvent::from_recovery_item(&decoded));
        self.owners
            .borrow_mut()
            .push(new!(AstObservedRecoveryOwner {
                owner_ast_occurrence_id: occ_id,
                node_constructor: ctor,
                field_name: None,
                field_index: None,
                sequence_index: None,
                slot: IndependentOwnerSlotKind::NodeTrailing,
                item: decoded,
            }));
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn projected_replacement_subtokens(token: &Token) -> Vec<Token> {
    let projected = replacement::project_strict(crate::tree::WithFreeModifiers::new(
        token.clone(),
        Vec::new(),
    ));
    let mut visitor = StrictTokenAndFieldVisitor::new();
    model::TreeNode::visit_in_order(&projected, &mut visitor);
    let tokens = visitor.tokens.borrow().clone();
    assert!(
        !tokens.is_empty(),
        "a replacement quote projects to at least its closing LEhAI marker"
    );
    tokens
}

#[requires(true)]
#[ensures(true)]
fn verify_events_partition_prepared_tokens(
    prepared_tokens: &[Token],
    events: &[IndependentTokenEvent],
    check_identity: bool,
) -> Result<(), String> {
    let mut cursor = 0usize;
    let mut pending_replacement: Vec<Token> = Vec::new();

    for event in events {
        match event.as_data() {
            data!(IndependentTokenEvent::ConsumedToken { token }) => {
                if !pending_replacement.is_empty() {
                    let expected = pending_replacement.remove(0);
                    if token != &expected {
                        return Err(format!(
                            "replacement quote subtoken mismatch before prepared index {cursor}: actual={token:?} != expected={expected:?}"
                        ));
                    }
                    continue;
                }
                if cursor >= prepared_tokens.len() {
                    return Err(format!(
                        "tree consumed extra token {token:?} past prepared morphology stream end {}",
                        prepared_tokens.len()
                    ));
                }
                let expected = &prepared_tokens[cursor];
                if matches!(
                    expected.core_word().as_data(),
                    data!(WordLike::ReplacementQuote { .. })
                ) {
                    let mut subtokens = projected_replacement_subtokens(expected);
                    let first = subtokens.remove(0);
                    if token != &first {
                        return Err(format!(
                            "replacement quote opening token mismatch at prepared index {cursor}: actual={token:?} != expected={first:?}"
                        ));
                    }
                    pending_replacement = subtokens;
                    cursor += 1;
                } else {
                    if token != expected {
                        return Err(format!(
                            "consumed token order mismatch against prepared morphology tokens at index {cursor}: actual={token:?} != expected={expected:?}"
                        ));
                    }
                    if check_identity && token.identity() != expected.identity() {
                        return Err(format!(
                            "consumed token identity mismatch against prepared morphology tokens at index {cursor}"
                        ));
                    }
                    cursor += 1;
                }
            }
            data!(IndependentTokenEvent::Skipped { tokens, .. }) => {
                if !pending_replacement.is_empty() {
                    return Err(
                        "skipped tokens interrupted a projected replacement quote".to_owned()
                    );
                }
                let end = cursor + tokens.len();
                if end > prepared_tokens.len() {
                    return Err(format!(
                        "skipped token slice {cursor}..{end} exceeds prepared morphology token count {}",
                        prepared_tokens.len()
                    ));
                }
                for (offset, skipped_token) in tokens.iter().enumerate() {
                    let expected = &prepared_tokens[cursor + offset];
                    if skipped_token != expected {
                        return Err(format!(
                            "skipped token mismatch against prepared morphology tokens at index {}: actual={skipped_token:?} != expected={expected:?}",
                            cursor + offset
                        ));
                    }
                    if check_identity && skipped_token.identity() != expected.identity() {
                        return Err(format!(
                            "skipped token identity mismatch against prepared morphology tokens at index {}",
                            cursor + offset
                        ));
                    }
                }
                cursor = end;
            }
            data!(IndependentTokenEvent::Missing { .. }) => {}
        }
    }

    if !pending_replacement.is_empty() {
        return Err(format!(
            "replacement quote left {} unvisited subtokens",
            pending_replacement.len()
        ));
    }
    if cursor != prepared_tokens.len() {
        return Err(format!(
            "tree token walk ended at prepared index {cursor} instead of prepared morphology stream length {}",
            prepared_tokens.len()
        ));
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn resolve_stored_parser_step<'a>(
    index: &'a GrammarRuleSchemaIndex,
    rule_name: &str,
    parser_field_index: usize,
    context: &str,
) -> Result<(&'a GrammarStructRuleSchema, Option<&'static str>, usize), String> {
    let Some(schema) = index.by_rule_name.get(rule_name) else {
        return Err(format!(
            "{context} references unknown struct rule `{rule_name}` in SYNTAX_GRAMMAR_RULES"
        ));
    };
    let Some(&(field_name_str, is_stored)) = schema.parser_steps.get(parser_field_index) else {
        return Err(format!(
            "{context} parser_field_index {parser_field_index} out of bounds ({}) on rule `{rule_name}`",
            schema.parser_steps.len()
        ));
    };
    if !is_stored {
        return Err(format!(
            "{context} targeted non-stored require step {parser_field_index} on rule `{rule_name}`"
        ));
    }
    let model_idx = schema.parser_steps[..parser_field_index]
        .iter()
        .filter(|(_, stored)| *stored)
        .count();
    let is_newtype = schema.stored_fields.len() == 1;
    Ok((schema, (!is_newtype).then_some(field_name_str), model_idx))
}

#[requires(true)]
#[ensures(true)]
fn verify_occurrence_ancestor_spine(
    pos: usize,
    trace: &AcceptedParserConstructionTrace,
    ast_occurrences: &[AstObservedNodeOccurrence],
    mut trace_occ_id: usize,
    mut ast_occ_id: usize,
    index: &GrammarRuleSchemaIndex,
    trace_to_ast: &mut HashMap<usize, usize>,
    ast_to_trace: &mut HashMap<usize, usize>,
) -> Result<(), String> {
    loop {
        if let Some(&prev_ast) = trace_to_ast.get(&trace_occ_id)
            && prev_ast != ast_occ_id
        {
            return Err(format!(
                "occurrence identity bijection violation at emission #{pos}: trace occurrence #{trace_occ_id} mapped to both AST occurrence #{prev_ast} and #{ast_occ_id}"
            ));
        }
        if let Some(&prev_trace) = ast_to_trace.get(&ast_occ_id)
            && prev_trace != trace_occ_id
        {
            return Err(format!(
                "occurrence identity bijection violation at emission #{pos}: AST occurrence #{ast_occ_id} mapped to both trace occurrence #{prev_trace} and #{trace_occ_id}"
            ));
        }
        trace_to_ast.insert(trace_occ_id, ast_occ_id);
        ast_to_trace.insert(ast_occ_id, trace_occ_id);

        let Some(trace_occ) = trace.occurrences.get(trace_occ_id) else {
            return Err(format!(
                "emission #{pos} references out-of-bounds trace occurrence #{trace_occ_id} (len {})",
                trace.occurrences.len()
            ));
        };
        let Some(ast_occ) = ast_occurrences.get(ast_occ_id) else {
            return Err(format!(
                "emission #{pos} references out-of-bounds AST occurrence #{ast_occ_id} (len {})",
                ast_occurrences.len()
            ));
        };
        let Some(schema) = index.by_rule_name.get(trace_occ.rule) else {
            return Err(format!(
                "trace occurrence #{trace_occ_id} references unknown struct rule `{}`",
                trace_occ.rule
            ));
        };
        if !schema
            .allowed_ast_constructors
            .contains(&ast_occ.constructor)
        {
            return Err(format!(
                "occurrence constructor mismatch at emission #{pos}: trace occurrence #{trace_occ_id} (`{}`) expected {:?}, found AST occurrence #{ast_occ_id} (`{}`)",
                trace_occ.rule, schema.allowed_ast_constructors, ast_occ.constructor
            ));
        }

        match (trace_occ.parent, ast_occ.parent) {
            (None, None) => return Ok(()),
            (Some(tp), Some(ap)) => {
                let Some(parent_trace_occ) = trace.occurrences.get(tp.parent_occurrence_id) else {
                    return Err(format!(
                        "trace occurrence #{trace_occ_id} references out-of-bounds parent #{}",
                        tp.parent_occurrence_id
                    ));
                };
                let (parent_schema, expected_p_fname, expected_p_fidx) =
                    resolve_stored_parser_step(
                        index,
                        parent_trace_occ.rule,
                        tp.parent_parser_field_index,
                        &format!("emission #{pos} ancestor parent link"),
                    )?;
                if !parent_schema
                    .allowed_ast_constructors
                    .contains(&ap.parent_constructor)
                    || ap.parent_field_name != expected_p_fname
                    || ap.parent_field_index != expected_p_fidx
                    || ap.parent_sequence_index != tp.parent_sequence_index
                {
                    return Err(format!(
                        "ancestor occurrence link mismatch at emission #{pos}: trace parent #{} (`{}`, field={:?}, idx={}, seq={:?}) != AST parent #{} (`{}`, field={:?}, idx={}, seq={:?})",
                        tp.parent_occurrence_id,
                        parent_trace_occ.rule,
                        expected_p_fname,
                        expected_p_fidx,
                        tp.parent_sequence_index,
                        ap.parent_ast_occurrence_id,
                        ap.parent_constructor,
                        ap.parent_field_name,
                        ap.parent_field_index,
                        ap.parent_sequence_index,
                    ));
                }
                trace_occ_id = tp.parent_occurrence_id;
                ast_occ_id = ap.parent_ast_occurrence_id;
            }
            (Some(tp), None) => {
                return Err(format!(
                    "ancestor depth mismatch at emission #{pos}: trace occurrence #{trace_occ_id} has parent #{}, but AST occurrence #{ast_occ_id} (`{}`) is root",
                    tp.parent_occurrence_id, ast_occ.constructor
                ));
            }
            (None, Some(ap)) => {
                return Err(format!(
                    "ancestor depth mismatch at emission #{pos}: trace occurrence #{trace_occ_id} (`{}`) is root, but AST occurrence #{ast_occ_id} has parent #{}",
                    trace_occ.rule, ap.parent_ast_occurrence_id
                ));
            }
        }
    }
}

/// Resolve each `AcceptedParserRecoveryEmission` purely from `SYNTAX_GRAMMAR_RULES` and verify
/// 1-to-1 agreement (including enclosing rule-occurrence identity, ancestor parent links, and
/// repeated-field sequence index) with the recovery error owners observed in the final AST.
#[requires(true)]
#[ensures(true)]
pub fn verify_recovered_owners_against_construction_trace(
    trace: &AcceptedParserConstructionTrace,
    ast_occurrences: &[AstObservedNodeOccurrence],
    actual_owners: &[AstObservedRecoveryOwner],
) -> Result<(), String> {
    let emissions = &trace.emissions;
    if emissions.len() != actual_owners.len() {
        return Err(format!(
            "parser construction trace recorded {} recovery emissions, but AST contains {} recovery errors",
            emissions.len(),
            actual_owners.len()
        ));
    }
    let index = grammar_rule_schema_index();
    let mut trace_to_ast = HashMap::new();
    let mut ast_to_trace = HashMap::new();
    for (pos, (emission, actual)) in emissions.iter().zip(actual_owners.iter()).enumerate() {
        if emission.item != actual.item {
            return Err(format!(
                "recovery item #{pos} mismatch between parser construction trace and AST: trace={:?} != ast={:?}",
                emission.item, actual.item
            ));
        }
        let Some(trace_occ_id) = emission.owner_occurrence_id else {
            return Err(format!(
                "emission #{pos} on rule `{}` is missing owner_occurrence_id",
                emission.rule
            ));
        };
        let Some(ast_occ_id) = actual.owner_ast_occurrence_id else {
            return Err(format!(
                "AST owner #{pos} on `{}` is missing owner_ast_occurrence_id",
                actual.node_constructor
            ));
        };
        verify_occurrence_ancestor_spine(
            pos,
            trace,
            ast_occurrences,
            trace_occ_id,
            ast_occ_id,
            index,
            &mut trace_to_ast,
            &mut ast_to_trace,
        )?;

        if emission.site == ParserRecoveryEmissionSite::DegradedRootTrailing {
            if actual.node_constructor != "TextSyntax"
                || actual.field_name.is_some()
                || actual.field_index.is_some()
                || actual.sequence_index.is_some()
                || actual.slot != IndependentOwnerSlotKind::NodeTrailing
            {
                return Err(format!(
                    "degraded root emission #{pos} expected owner TextSyntax.trailing, found {actual:?}"
                ));
            }
            continue;
        }
        let (schema, direct_field_name, model_idx) = resolve_stored_parser_step(
            index,
            emission.rule,
            emission.parser_field_index,
            &format!("emission #{pos}"),
        )?;

        let (expected_field_name, expected_field_index, expected_seq_idx, expected_slot) =
            match emission.site {
                ParserRecoveryEmissionSite::PreFieldPrefix => (
                    direct_field_name,
                    Some(model_idx),
                    None,
                    IndependentOwnerSlotKind::FieldPrefix,
                ),
                ParserRecoveryEmissionSite::PayloadReplacement => (
                    direct_field_name,
                    Some(model_idx),
                    emission.sequence_index,
                    IndependentOwnerSlotKind::Payload,
                ),
                ParserRecoveryEmissionSite::AfterFieldTrailing => {
                    if model_idx + 1 < schema.stored_fields.len() {
                        let next_name = schema.stored_fields[model_idx + 1];
                        (
                            Some(next_name),
                            Some(model_idx + 1),
                            None,
                            IndependentOwnerSlotKind::FieldPrefix,
                        )
                    } else {
                        (None, None, None, IndependentOwnerSlotKind::NodeTrailing)
                    }
                }
                ParserRecoveryEmissionSite::DegradedRootTrailing => unreachable!("handled above"),
            };

        if !schema
            .allowed_ast_constructors
            .contains(&actual.node_constructor)
            || actual.field_name != expected_field_name
            || actual.field_index != expected_field_index
            || actual.sequence_index != expected_seq_idx
            || actual.slot != expected_slot
        {
            return Err(format!(
                "recovery owner mismatch at emission #{pos} (rule `{}`, parser_step={}, seq={:?}, site={:?}): \
                 independent SYNTAX_GRAMMAR_RULES oracle expected ({:?}, field={:?}, idx={:?}, seq={:?}, slot={:?}), \
                 but AST had (`{}`, field={:?}, idx={:?}, seq={:?}, slot={:?})",
                emission.rule,
                emission.parser_field_index,
                emission.sequence_index,
                emission.site,
                schema.allowed_ast_constructors,
                expected_field_name,
                expected_field_index,
                expected_seq_idx,
                expected_slot,
                actual.node_constructor,
                actual.field_name,
                actual.field_index,
                actual.sequence_index,
                actual.slot,
            ));
        }
    }
    Ok(())
}

/// Verify a strict parse tree against prepared morphology tokens and `SYNTAX_GRAMMAR_RULES` field order.
#[requires(true)]
#[ensures(true)]
pub fn verify_strict_tree_against_prepared_tokens(
    prepared_tokens: &[Token],
    strict_tree: &TextSyntax,
    check_identity: bool,
) -> Result<(), String> {
    let mut visitor = StrictTokenAndFieldVisitor::new();
    model::TreeNode::visit_in_order(strict_tree, &mut visitor);
    let visitor_data = visitor.into_data();
    if let Some(err) = visitor_data.field_order_error.into_inner() {
        return Err(err);
    }
    let open_frames = visitor_data.frames.into_inner();
    if !open_frames.is_empty() {
        return Err(format!(
            "unbalanced strict visitor stack: {} open frames",
            open_frames.len()
        ));
    }
    let events: Vec<IndependentTokenEvent> = visitor_data
        .tokens
        .into_inner()
        .into_iter()
        .map(|token| new!(IndependentTokenEvent::ConsumedToken { token }))
        .collect();
    verify_events_partition_prepared_tokens(prepared_tokens, &events, check_identity)
}

/// Verify a recovered parse tree against prepared morphology tokens, `SYNTAX_GRAMMAR_RULES` field
/// order, and the accepted parser-construction occurrence & recovery-emission trace.
#[requires(true)]
#[ensures(true)]
pub fn verify_recovered_tree_against_independent_sources(
    prepared_tokens: &[Token],
    recovered_tree: &recovered::TextSyntax,
    construction_trace: &AcceptedParserConstructionTrace,
    check_identity: bool,
) -> Result<(), String> {
    let mut collector = ExactRecoveryItemCollector { items: Vec::new() };
    recovered::TreeWalkable::walk_with(recovered_tree, &mut collector);
    let expected_exact_count = collector.items.len();
    let mut visitor = RecoveredOracleVisitor::new(collector.items);
    recovered::TreeNode::visit_in_order(recovered_tree, &mut visitor);
    let visitor_data = visitor.into_data();
    if let Some(err) = visitor_data.structural_error.into_inner() {
        return Err(err);
    }
    if visitor_data.next_exact_item.get() != expected_exact_count {
        return Err(format!(
            "TreeNode::visit_in_order visited {} recovery items, expected {} from TreeWalkable",
            visitor_data.next_exact_item.get(),
            expected_exact_count
        ));
    }
    let open_frames = visitor_data.frames.into_inner();
    if !open_frames.is_empty() {
        return Err(format!(
            "unbalanced recovered visitor stack: {} open frames",
            open_frames.len()
        ));
    }
    let ast_occurrences = visitor_data.ast_occurrences.into_inner();
    let events = visitor_data.events.into_inner();
    let owners = visitor_data.owners.into_inner();
    verify_events_partition_prepared_tokens(prepared_tokens, &events, check_identity)?;
    verify_recovered_owners_against_construction_trace(
        construction_trace,
        &ast_occurrences,
        &owners,
    )
}

/// Parse `words` with recovery and return `(parse_result, captured_tokens, captured_trace)` after
/// verifying that `captured_tokens` matches `jbotci_syntax::syntax_tokens(words)`.
#[requires(true)]
#[ensures(true)]
pub fn parse_syntax_tree_with_recovery_and_captured_trace(
    words: &[WordLike],
    source: &str,
    options: &ParseOptions,
) -> Result<
    (
        SyntaxRecoveryParse,
        Vec<Token>,
        AcceptedParserConstructionTrace,
    ),
    String,
> {
    let independent_tokens = crate::syntax_tokens(words)
        .map_err(|err| format!("prepare morphology syntax_tokens failed: {err}"))?;
    let (parse_result, captured_tokens, captured_trace) =
        with_captured_parse_construction_trace(|| {
            parse_syntax_entry_with_recovery_indexed(
                crate::SyntaxParseEntry::Text,
                words,
                &jbotci_source::IndexedSource::borrowed(source),
                options,
            )
            .result
        });
    if captured_tokens != independent_tokens {
        return Err(format!(
            "parser prepared tokens ({}) differed from independent syntax_tokens(words) ({})",
            captured_tokens.len(),
            independent_tokens.len()
        ));
    }
    Ok((parse_result, captured_tokens, captured_trace))
}

/// Verify only the 1-to-1 prepared morphology token-stream partition of `recovered_tree` (without
/// checking the construction-trace owner oracle).
#[requires(true)]
#[ensures(true)]
pub fn verify_recovered_tree_token_partition_only(
    prepared_tokens: &[Token],
    recovered_tree: &recovered::TextSyntax,
    check_identity: bool,
) -> Result<(), String> {
    let mut collector = ExactRecoveryItemCollector { items: Vec::new() };
    recovered::TreeWalkable::walk_with(recovered_tree, &mut collector);
    let mut visitor = RecoveredOracleVisitor::new(collector.items);
    recovered::TreeNode::visit_in_order(recovered_tree, &mut visitor);
    let events: Vec<IndependentTokenEvent> = visitor.into_data().events.into_inner();
    verify_events_partition_prepared_tokens(prepared_tokens, &events, check_identity)
}

/// Parse `words` with recovery while capturing the accepted parser-construction trace, and verify
/// both independent sources before returning [`SyntaxRecoveryParse`]:
/// 1. Prepared morphology token-stream 1-to-1 partition (`jbotci_syntax::syntax_tokens`) +
///    `SYNTAX_GRAMMAR_RULES` per-node field-sequence check (proves field & token order).
/// 2. `AcceptedParserConstructionTrace` (with rule-occurrence identity, parent links, and
///    sequence position) + `SYNTAX_GRAMMAR_RULES` forward-skip/trailing resolution (proves skip
///    & replacement ownership).
#[requires(true)]
#[ensures(true)]
pub fn parse_syntax_tree_with_recovery_and_verify_independent_oracles(
    words: &[WordLike],
    source: &str,
    options: &ParseOptions,
) -> Result<SyntaxRecoveryParse, String> {
    let (parse_result, captured_tokens, captured_trace) =
        parse_syntax_tree_with_recovery_and_captured_trace(words, source, options)?;
    match parse_result.as_data() {
        data!(SyntaxRecoveryParse::Valid { parse }) => {
            if !captured_trace.emissions.is_empty() {
                return Err(format!(
                    "valid strict parse recorded {} unexpected recovery emissions",
                    captured_trace.emissions.len()
                ));
            }
            verify_strict_tree_against_prepared_tokens(
                &captured_tokens,
                parse.parse_tree.as_ref(),
                true,
            )?;
        }
        data!(SyntaxRecoveryParse::Recovered { parse }) => {
            verify_recovered_tree_against_independent_sources(
                &captured_tokens,
                parse.parse_tree.as_ref(),
                &captured_trace,
                true,
            )?;
        }
        data!(SyntaxRecoveryParse::InvalidPreparedTokenOrder { error }) => {
            return Err(format!("unexpected InvalidPreparedTokenOrder: {error}"));
        }
        data!(SyntaxRecoveryParse::Interrupted) => {
            return Err("unexpected Interrupted parse".to_owned());
        }
    }
    Ok(parse_result)
}

#[cfg(test)]
mod occurrence_oracle_tests {
    use std::sync::Arc;

    #[allow(unused_imports)]
    use bityzba::{data, ensures, invariant, new, requires};
    use jbotci_morphology::segment_words_with_modifiers;
    use jbotci_source::SourceSpan;

    use super::{
        AcceptedParserRecoveryEmission, ExactRecoveryItemCollector, IndependentTokenEvent,
        ParserRecoveryEmissionSite, RecoveredOracleVisitor, SyntaxRecoveryItemData,
        parse_syntax_entry_with_recovery_indexed, verify_events_partition_prepared_tokens,
        verify_recovered_tree_against_independent_sources, with_captured_parse_construction_trace,
    };
    use crate::generated_model::recovered;
    use crate::{ParseOptions, SyntaxRecoveryItem, syntax_tokens};

    #[requires(true)]
    #[ensures(true)]
    fn get_niho_paragraphs_mut(
        t: &mut recovered::TextSyntax,
    ) -> &mut vec1::Vec1<Arc<recovered::Recovered<recovered::NihoParagraphSyntax>>> {
        let Some(paragraphs_arc) = t.paragraphs.payload_mut() else {
            panic!("expected Some(TextParagraphsSyntax)");
        };
        let recovered::Recovered::Valid(text_paragraphs) = Arc::make_mut(paragraphs_arc) else {
            panic!("expected Valid TextParagraphsSyntax");
        };
        let recovered::TextParagraphsSyntax::TextNihoParagraphs(niho_list_arc) =
            &mut **text_paragraphs
        else {
            panic!("expected TextNihoParagraphs");
        };
        let recovered::Recovered::Valid(niho_list) = Arc::make_mut(niho_list_arc) else {
            panic!("expected Valid TextNihoParagraphsSyntax");
        };
        niho_list.0.payload_mut()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn oracle_rejects_moving_missing_item_past_valid_item_in_same_sequence() {
        let source = "sei broda se'u mi klama vau vau";
        let words = segment_words_with_modifiers(source).expect("valid morphology");
        let prepared = syntax_tokens(&words).expect("prepared tokens");
        let (parse_result, captured_tokens, mut trace) =
            with_captured_parse_construction_trace(|| {
                parse_syntax_entry_with_recovery_indexed(
                    crate::SyntaxParseEntry::Text,
                    &words,
                    &jbotci_source::IndexedSource::borrowed(source),
                    &ParseOptions::default(),
                )
                .result
            });
        assert_eq!(captured_tokens, prepared);
        let data!(crate::SyntaxRecoveryParse::Recovered { parse }) = parse_result.into_data()
        else {
            panic!("expected Recovered parse");
        };
        let mut tree = *parse.into_data().parse_tree;
        assert_eq!(tree.leading_free_modifiers.payload().len(), 1);
        let text_occ_id = trace
            .occurrences
            .iter()
            .position(|occ| occ.rule == "text")
            .expect("parser construction trace must record root `text` occurrence");

        let missing = new!(SyntaxRecoveryItem::MissingRequiredField {
            error_index: 99,
            span: Arc::new(SourceSpan::new(None, 0, 0, 0, 0).expect("empty span")),
            expected: "free modifier".to_owned(),
        });
        tree.leading_free_modifiers
            .payload_mut()
            .insert(0, Arc::new(recovered::Recovered::error(missing.clone())));
        trace.emissions.insert(
            0,
            new!(AcceptedParserRecoveryEmission {
                owner_occurrence_id: Some(text_occ_id),
                rule: "text",
                parser_field_index: 3, // `leading_free_modifiers`
                sequence_index: Some(0),
                site: ParserRecoveryEmissionSite::PayloadReplacement,
                item: missing,
            }),
        );

        verify_recovered_tree_against_independent_sources(&captured_tokens, &tree, &trace, true)
            .expect("unmutated `[Missing(e), Valid(item)]` at seq=Some(0) passes oracle");

        // Mutant: move the zero-token `Missing` item past the `Valid` item in the same sequence
        // (`[Missing(e), Valid(item)] -> [Valid(item), Missing(e)]`), keeping the token stream,
        // enclosing occurrence, constructor, field, slot, and error list unchanged.
        tree.leading_free_modifiers.payload_mut().swap(0, 1);

        let mut mut_collector = ExactRecoveryItemCollector { items: Vec::new() };
        recovered::TreeWalkable::walk_with(&tree, &mut mut_collector);
        let mut mut_visitor = RecoveredOracleVisitor::new(mut_collector.items);
        recovered::TreeNode::visit_in_order(&tree, &mut mut_visitor);
        let mut_events: Vec<IndependentTokenEvent> = mut_visitor.into_data().events.into_inner();
        verify_events_partition_prepared_tokens(&captured_tokens, &mut_events, true)
            .expect("zero-token Missing swap leaves prepared morphology token stream unchanged");

        let err = verify_recovered_tree_against_independent_sources(
            &captured_tokens,
            &tree,
            &trace,
            true,
        )
        .expect_err("moving Missing past Valid in the same sequence must fail owner oracle");
        println!("[MUTATION CAUGHT: sequence_move_missing_past_valid] {err}");
        assert!(
            err.contains("seq=Some(0)") && err.contains("seq=Some(1)"),
            "expected sequence-index mismatch error, got: {err}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn oracle_rejects_moving_missing_item_to_isomorphic_sibling_occurrence_at_same_sequence_index()
    {
        let source = "ni'o sei broda se'u mi klama ni'o sei brode se'u do cadzu vau vau";
        let words = segment_words_with_modifiers(source).expect("valid morphology");
        let prepared = syntax_tokens(&words).expect("prepared tokens");
        let (parse_result, captured_tokens, mut trace) =
            with_captured_parse_construction_trace(|| {
                parse_syntax_entry_with_recovery_indexed(
                    crate::SyntaxParseEntry::Text,
                    &words,
                    &jbotci_source::IndexedSource::borrowed(source),
                    &ParseOptions::default(),
                )
                .result
            });
        assert_eq!(captured_tokens, prepared);
        let data!(crate::SyntaxRecoveryParse::Recovered { parse }) = parse_result.into_data()
        else {
            panic!("expected Recovered parse");
        };
        let mut tree = *parse.into_data().parse_tree;

        // Collect the final two accepted `niho_paragraph` occurrences whose parent is the
        // accepted `text_niho_paragraphs` occurrence.
        let text_occ_id = trace
            .occurrences
            .iter()
            .rposition(|occ| occ.rule == "text")
            .expect("parser construction trace must record root `text` occurrence");
        let niho_list_occ_id = trace
            .occurrences
            .iter()
            .enumerate()
            .rfind(|(_, occ)| {
                occ.rule == "text_niho_paragraphs"
                    && occ.parent.map(|p| p.parent_occurrence_id) == Some(text_occ_id)
            })
            .map(|(idx, _)| idx)
            .expect("parser construction trace must record `text_niho_paragraphs` occurrence");
        let niho_occ_ids: Vec<usize> = trace
            .occurrences
            .iter()
            .enumerate()
            .filter_map(|(idx, occ)| {
                (occ.rule == "niho_paragraph"
                    && occ.parent.map(|p| p.parent_occurrence_id) == Some(niho_list_occ_id))
                .then_some(idx)
            })
            .collect();
        assert_eq!(
            niho_occ_ids.len(),
            2,
            "parser construction trace must record two distinct `niho_paragraph` occurrences"
        );
        assert_eq!(
            trace.occurrences[niho_occ_ids[0]]
                .parent
                .map(|p| p.parent_sequence_index),
            Some(Some(0))
        );
        assert_eq!(
            trace.occurrences[niho_occ_ids[1]]
                .parent
                .map(|p| p.parent_sequence_index),
            Some(Some(1))
        );

        let missing = new!(SyntaxRecoveryItem::MissingRequiredField {
            error_index: 99,
            span: Arc::new(SourceSpan::new(None, 0, 0, 0, 0).expect("empty span")),
            expected: "free modifier".to_owned(),
        });

        {
            let nihos = get_niho_paragraphs_mut(&mut tree);
            assert_eq!(nihos.len(), 2);
            let recovered::Recovered::Valid(p0) = Arc::make_mut(&mut nihos[0]) else {
                panic!("expected Valid niho 0");
            };
            p0.free_modifiers
                .payload_mut()
                .insert(0, Arc::new(recovered::Recovered::error(missing.clone())));
        }
        trace.emissions.insert(
            0,
            new!(AcceptedParserRecoveryEmission {
                owner_occurrence_id: Some(niho_occ_ids[0]),
                rule: "niho_paragraph",
                parser_field_index: 1, // `free_modifiers` on `niho_paragraph`
                sequence_index: Some(0),
                site: ParserRecoveryEmissionSite::PayloadReplacement,
                item: missing,
            }),
        );

        verify_recovered_tree_against_independent_sources(&captured_tokens, &tree, &trace, true)
            .expect("unmutated sibling #0 Missing at seq=Some(0) passes oracle");

        // Mutant: move `Missing` from `niho_paragraph` #0's `free_modifiers[0]` to
        // `niho_paragraph` #1's `free_modifiers[0]` (leaving token stream, constructor,
        // field, slot, AND local `sequence_index == Some(0)` unchanged!).
        {
            let nihos = get_niho_paragraphs_mut(&mut tree);
            let recovered::Recovered::Valid(p0) = Arc::make_mut(&mut nihos[0]) else {
                panic!("expected Valid niho 0");
            };
            let removed = p0.free_modifiers.payload_mut().remove(0);
            let recovered::Recovered::Valid(p1) = Arc::make_mut(&mut nihos[1]) else {
                panic!("expected Valid niho 1");
            };
            p1.free_modifiers.payload_mut().insert(0, removed);
        }

        let mut mut_collector = ExactRecoveryItemCollector { items: Vec::new() };
        recovered::TreeWalkable::walk_with(&tree, &mut mut_collector);
        let mut mut_visitor = RecoveredOracleVisitor::new(mut_collector.items);
        recovered::TreeNode::visit_in_order(&tree, &mut mut_visitor);
        let mut_events: Vec<IndependentTokenEvent> = mut_visitor.into_data().events.into_inner();
        verify_events_partition_prepared_tokens(&captured_tokens, &mut_events, true)
            .expect("zero-token sibling Missing move leaves prepared token stream unchanged");

        let err = verify_recovered_tree_against_independent_sources(
            &captured_tokens,
            &tree,
            &trace,
            true,
        )
        .expect_err("moving Missing to sibling occurrence at same local seq=Some(0) must fail");
        println!("[MUTATION CAUGHT: occurrence_move_missing_to_isomorphic_sibling] {err}");
        assert!(
            err.contains("ancestor occurrence link mismatch")
                && err.contains("seq=Some(0)")
                && err.contains("seq=Some(1)"),
            "expected ancestor occurrence sequence mismatch error, got: {err}"
        );
    }
}
