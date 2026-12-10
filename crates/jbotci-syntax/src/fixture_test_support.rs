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
use std::sync::OnceLock;

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use jbotci_morphology::{WordLike, WordLikeData};
use jbotci_tree::{FieldRef, RecoveryItemState, TreeVisitor};
use vec1::Vec1;

use crate::generated_model::{self as model, SYNTAX_GRAMMAR_RULES, SyntaxGrammarRule, recovered};
pub use crate::grammar::{AcceptedParserRecoveryEmission, ParserRecoveryEmissionSite};
use crate::grammar::{replacement, with_captured_parse_construction_trace};
use crate::tree::SyntaxRecoveryItemData;
use crate::{
    ParseOptions, SyntaxRecoveryItem, SyntaxRecoveryParse, SyntaxRecoveryParseData, TextSyntax,
    Token, parse_syntax_tree_with_recovery_with_source_and_options_attempt,
};

/// Slot kind of an error owner in the recovered syntax AST.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndependentOwnerSlotKind {
    FieldPrefix,
    Payload,
    NodeTrailing,
}

/// Recovery error owner observed on the final recovered AST.
#[invariant(!node_constructor.is_empty())]
#[invariant(field_name.is_none_or(|name| !name.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AstObservedRecoveryOwner {
    pub node_constructor: &'static str,
    pub field_name: Option<&'static str>,
    pub field_index: Option<usize>,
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
    static INDEX: OnceLock<GrammarRuleSchemaIndex> = OnceLock::new();
    INDEX.get_or_init(|| {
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
    })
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
#[invariant(::Skipped => tokens.iter().all(|token| !token.source_spans().is_empty()))]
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
    constructor: &'static str,
    is_grammar_struct: bool,
    visited_fields: Vec<(Option<&'static str>, usize)>,
}

#[invariant(::Node => !frame.constructor.is_empty())]
#[invariant(::Field => !enclosing_constructor.is_empty())]
#[derive(Debug, Clone)]
enum IndependentVisitFrame {
    Node {
        frame: ActiveNodeFrame,
    },
    Field {
        enclosing_constructor: &'static str,
        is_direct_grammar_field: bool,
        field: FieldRef,
    },
    Sequence,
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
            enclosing_constructor,
            is_direct_grammar_field,
            field,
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
            .push(new!(IndependentVisitFrame::Sequence));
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
    fn innermost_grammar_field(&self) -> Option<(&'static str, FieldRef)> {
        self.frames
            .borrow()
            .iter()
            .rev()
            .find_map(|frame| match frame.as_data() {
                data!(IndependentVisitFrame::Field {
                    enclosing_constructor,
                    is_direct_grammar_field,
                    field,
                }) if *is_direct_grammar_field => Some((*enclosing_constructor, *field)),
                _ => None,
            })
    }

    #[requires(true)]
    #[ensures(true)]
    fn innermost_grammar_node(&self) -> Option<&'static str> {
        self.frames
            .borrow()
            .iter()
            .rev()
            .find_map(|frame| match frame.as_data() {
                data!(IndependentVisitFrame::Node { frame }) if frame.is_grammar_struct => {
                    Some(frame.constructor)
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
        self.frames
            .borrow_mut()
            .push(new!(IndependentVisitFrame::Node {
                frame: new!(ActiveNodeFrame {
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
        if let Some(parent) = direct_parent {
            let mut parent_data = parent.into_data();
            parent_data.visited_fields.push((field.name, field.index));
            *frames.last_mut().expect("checked non-empty") = new!(IndependentVisitFrame::Node {
                frame: ActiveNodeFrame::from_data(parent_data),
            });
        }
        frames.push(new!(IndependentVisitFrame::Field {
            enclosing_constructor,
            is_direct_grammar_field,
            field,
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
            .push(new!(IndependentVisitFrame::Sequence));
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
    fn visit_recovered_error<E: RecoveryItemState + serde::Serialize>(&mut self, item: &'tree E) {
        let Some(decoded) = self.take_exact_recovery_item(item) else {
            return;
        };
        let (node_constructor, field_name, field_index) = match self.innermost_grammar_field() {
            Some((ctor, field)) => (ctor, field.name, Some(field.index)),
            None => (
                self.innermost_grammar_node().unwrap_or("<unknown>"),
                None,
                None,
            ),
        };
        self.events
            .borrow_mut()
            .push(IndependentTokenEvent::from_recovery_item(&decoded));
        self.owners
            .borrow_mut()
            .push(new!(AstObservedRecoveryOwner {
                node_constructor,
                field_name,
                field_index,
                slot: IndependentOwnerSlotKind::Payload,
                item: decoded,
            }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_field_prefix_error<E: RecoveryItemState + serde::Serialize>(
        &mut self,
        _index: usize,
        item: &'tree E,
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
                node_constructor: ctor,
                field_name: fname,
                field_index: fidx,
                slot: IndependentOwnerSlotKind::FieldPrefix,
                item: decoded,
            }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_node_trailing_error<E: RecoveryItemState + serde::Serialize>(
        &mut self,
        _index: usize,
        item: &'tree E,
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
        let ctor = frame.constructor;
        drop(frames);
        self.events
            .borrow_mut()
            .push(IndependentTokenEvent::from_recovery_item(&decoded));
        self.owners
            .borrow_mut()
            .push(new!(AstObservedRecoveryOwner {
                node_constructor: ctor,
                field_name: None,
                field_index: None,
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

/// Resolve each `AcceptedParserRecoveryEmission` purely from `SYNTAX_GRAMMAR_RULES` and verify
/// 1-to-1 agreement with the recovery error owners observed in the final AST.
#[requires(true)]
#[ensures(true)]
pub fn verify_recovered_owners_against_construction_trace(
    emissions: &[AcceptedParserRecoveryEmission],
    actual_owners: &[AstObservedRecoveryOwner],
) -> Result<(), String> {
    if emissions.len() != actual_owners.len() {
        return Err(format!(
            "parser construction trace recorded {} recovery emissions, but AST contains {} recovery errors",
            emissions.len(),
            actual_owners.len()
        ));
    }
    let index = grammar_rule_schema_index();
    for (pos, (emission, actual)) in emissions.iter().zip(actual_owners.iter()).enumerate() {
        if emission.item != actual.item {
            return Err(format!(
                "recovery item #{pos} mismatch between parser construction trace and AST: trace={:?} != ast={:?}",
                emission.item, actual.item
            ));
        }
        if emission.site == ParserRecoveryEmissionSite::DegradedRootTrailing {
            if actual.node_constructor != "TextSyntax"
                || actual.field_name.is_some()
                || actual.field_index.is_some()
                || actual.slot != IndependentOwnerSlotKind::NodeTrailing
            {
                return Err(format!(
                    "degraded root emission #{pos} expected owner TextSyntax.trailing, found {actual:?}"
                ));
            }
            continue;
        }
        let Some(schema) = index.by_rule_name.get(emission.rule) else {
            return Err(format!(
                "emission #{pos} references unknown struct rule `{}` in SYNTAX_GRAMMAR_RULES",
                emission.rule
            ));
        };
        let Some(&(field_name_str, is_stored)) =
            schema.parser_steps.get(emission.parser_field_index)
        else {
            return Err(format!(
                "emission #{pos} parser_field_index {} out of bounds ({}) on rule `{}`",
                emission.parser_field_index,
                schema.parser_steps.len(),
                emission.rule
            ));
        };
        if !is_stored {
            return Err(format!(
                "emission #{pos} targeted non-stored require step {} on rule `{}`",
                emission.parser_field_index, emission.rule
            ));
        }
        let model_idx = schema.parser_steps[..emission.parser_field_index]
            .iter()
            .filter(|(_, stored)| *stored)
            .count();
        let is_newtype = schema.stored_fields.len() == 1;

        let (expected_field_name, expected_field_index, expected_slot) = match emission.site {
            ParserRecoveryEmissionSite::PreFieldPrefix => (
                (!is_newtype).then_some(field_name_str),
                Some(model_idx),
                IndependentOwnerSlotKind::FieldPrefix,
            ),
            ParserRecoveryEmissionSite::PayloadReplacement => (
                (!is_newtype).then_some(field_name_str),
                Some(model_idx),
                IndependentOwnerSlotKind::Payload,
            ),
            ParserRecoveryEmissionSite::AfterFieldTrailing => {
                if model_idx + 1 < schema.stored_fields.len() {
                    let next_name = schema.stored_fields[model_idx + 1];
                    (
                        Some(next_name),
                        Some(model_idx + 1),
                        IndependentOwnerSlotKind::FieldPrefix,
                    )
                } else {
                    (None, None, IndependentOwnerSlotKind::NodeTrailing)
                }
            }
            ParserRecoveryEmissionSite::DegradedRootTrailing => unreachable!("handled above"),
        };

        if !schema
            .allowed_ast_constructors
            .contains(&actual.node_constructor)
            || actual.field_name != expected_field_name
            || actual.field_index != expected_field_index
            || actual.slot != expected_slot
        {
            return Err(format!(
                "recovery owner mismatch at emission #{pos} (rule `{}`, parser_step={}, site={:?}): \
                 independent SYNTAX_GRAMMAR_RULES oracle expected ({:?}, field={:?}, idx={:?}, slot={:?}), \
                 but AST had (`{}`, field={:?}, idx={:?}, slot={:?})",
                emission.rule,
                emission.parser_field_index,
                emission.site,
                schema.allowed_ast_constructors,
                expected_field_name,
                expected_field_index,
                expected_slot,
                actual.node_constructor,
                actual.field_name,
                actual.field_index,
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
/// order, and the accepted parser-construction recovery-emission trace.
#[requires(true)]
#[ensures(true)]
pub fn verify_recovered_tree_against_independent_sources(
    prepared_tokens: &[Token],
    recovered_tree: &recovered::TextSyntax,
    construction_emissions: &[AcceptedParserRecoveryEmission],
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
    let events = visitor_data.events.into_inner();
    let owners = visitor_data.owners.into_inner();
    verify_events_partition_prepared_tokens(prepared_tokens, &events, check_identity)?;
    verify_recovered_owners_against_construction_trace(construction_emissions, &owners)
}

/// Parse `words` with recovery while capturing the accepted parser-construction trace, and verify
/// both independent sources before returning [`SyntaxRecoveryParse`]:
/// 1. Prepared morphology token-stream 1-to-1 partition (`jbotci_syntax::syntax_tokens`) +
///    `SYNTAX_GRAMMAR_RULES` per-node field-sequence check (proves field & token order).
/// 2. `AcceptedParserRecoveryEmission` trace + `SYNTAX_GRAMMAR_RULES` forward-skip/trailing
///    resolution (proves skip & replacement ownership).
#[requires(true)]
#[ensures(true)]
pub fn parse_syntax_tree_with_recovery_and_verify_independent_oracles(
    words: &[WordLike],
    source: &str,
    options: &ParseOptions,
) -> Result<SyntaxRecoveryParse, String> {
    let independent_tokens = crate::syntax_tokens(words)
        .map_err(|err| format!("prepare morphology syntax_tokens failed: {err}"))?;
    let (parse_result, captured_tokens, captured_emissions) =
        with_captured_parse_construction_trace(|| {
            parse_syntax_tree_with_recovery_with_source_and_options_attempt(words, source, options)
                .result
        });
    if captured_tokens != independent_tokens {
        return Err(format!(
            "parser prepared tokens ({}) differed from independent syntax_tokens(words) ({})",
            captured_tokens.len(),
            independent_tokens.len()
        ));
    }
    match parse_result.as_data() {
        data!(SyntaxRecoveryParse::Valid { parse }) => {
            if !captured_emissions.is_empty() {
                return Err(format!(
                    "valid strict parse recorded {} unexpected recovery emissions",
                    captured_emissions.len()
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
                &captured_emissions,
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
