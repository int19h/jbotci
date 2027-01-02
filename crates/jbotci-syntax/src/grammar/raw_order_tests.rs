//! Raw order, field-plan schema, owner-placement, and strict/recovered decision-parity tests (#1245, #1247).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use bityzba::contract_trait;
use jbotci_dialect::{DialectDefinition, builtin_dialects, parse_dialect_definition};
use jbotci_morphology::{
    MorphologyOptions, WordLikeData, segment_words_with_modifiers,
    segment_words_with_modifiers_with_options_and_source_id,
};
use jbotci_tree::{FieldRef, RecoveredFieldState, RecoveryError, TreeVisitor};

use super::generated::generated_model::{
    self as model, GENERATED_MODEL_FIELD_SCHEMAS, GeneratedModelConstructorShape,
    SYNTAX_GRAMMAR_RULES, recovered, view,
};
use super::*;

#[invariant(::ConsumedToken => !token.source_spans().is_empty())]
#[expensive_invariant(::Skipped => tokens.iter().all(|token| !token.source_spans().is_empty()))]
#[invariant(::Missing => !expected.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
enum RawWalkEvent {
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

impl RawWalkEvent {
    #[requires(true)]
    #[ensures(true)]
    fn from_recovery_item(item: &SyntaxRecoveryItem) -> Self {
        match item.as_data() {
            data!(SyntaxRecoveryItem::SkippedTokens {
                error_index,
                tokens,
            }) => new!(RawWalkEvent::Skipped {
                error_index: *error_index,
                tokens: tokens.clone(),
            }),
            data!(SyntaxRecoveryItem::MissingRequiredField {
                error_index,
                expected,
                ..
            }) => new!(RawWalkEvent::Missing {
                error_index: *error_index,
                expected: expected.clone(),
            }),
        }
    }
}

#[invariant(::FieldPrefix => *prefix_index < usize::MAX)]
#[invariant(::PayloadSlot => *field_depth > 0)]
#[invariant(::NodeTrailing => *trailing_index < usize::MAX)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ErrorOwnerSlot {
    FieldPrefix {
        prefix_index: usize,
    },
    PayloadSlot {
        field_depth: usize,
        in_sequence: bool,
    },
    NodeTrailing {
        trailing_index: usize,
    },
}

#[invariant(!node_constructor.is_empty())]
#[invariant(field_name.is_none_or(|name| !name.is_empty()))]
#[invariant(!summary.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
struct ObservedErrorOwner {
    node_constructor: &'static str,
    field_name: Option<&'static str>,
    field_index: Option<usize>,
    slot: ErrorOwnerSlot,
    summary: String,
}

#[invariant(::Node => !constructor.is_empty())]
#[invariant(::Field => !enclosing_node.is_empty() && field.name.is_none_or(|name| !name.is_empty()))]
#[invariant(::Sequence => *depth > 0)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FlatVisitFrame {
    Node {
        constructor: &'static str,
    },
    Field {
        enclosing_node: &'static str,
        field: FieldRef,
    },
    Sequence {
        depth: usize,
    },
}

#[invariant(!expected_root_constructor.is_empty())]
struct FlatRawVisitor {
    expected_root_constructor: &'static str,
    frames: RefCell<Vec<FlatVisitFrame>>,
    events: RefCell<Vec<RawWalkEvent>>,
    owners: RefCell<Vec<ObservedErrorOwner>>,
}

impl FlatRawVisitor {
    #[requires(!expected_root_constructor.is_empty())]
    #[ensures(ret.frames.borrow().is_empty())]
    fn new(expected_root_constructor: &'static str) -> Self {
        new!(FlatRawVisitor {
            expected_root_constructor,
            frames: RefCell::new(Vec::new()),
            events: RefCell::new(Vec::new()),
            owners: RefCell::new(Vec::new()),
        })
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn top_node_constructor(&self) -> &'static str {
        self.frames
            .borrow()
            .iter()
            .rev()
            .find_map(|frame| match frame.as_data() {
                data!(FlatVisitFrame::Node { constructor }) => Some(*constructor),
                data!(FlatVisitFrame::Field { .. }) | data!(FlatVisitFrame::Sequence { .. }) => {
                    None
                }
            })
            .expect("every visited field or error lies inside an active syntax node")
    }

    #[requires(true)]
    #[ensures(true)]
    fn top_field(&self) -> Option<(&'static str, FieldRef)> {
        self.frames
            .borrow()
            .iter()
            .rev()
            .find_map(|frame| match frame.as_data() {
                data!(FlatVisitFrame::Field {
                    enclosing_node,
                    field,
                }) => Some((*enclosing_node, *field)),
                data!(FlatVisitFrame::Node { .. }) => None,
                data!(FlatVisitFrame::Sequence { .. }) => None,
            })
    }

    #[requires(true)]
    #[ensures(true)]
    fn in_immediate_sequence(&self) -> bool {
        let frames = self.frames.borrow();
        matches!(
            frames.last().map(FlatVisitFrame::as_data),
            Some(data!(FlatVisitFrame::Sequence { .. }))
        )
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn summarize_recovery_item(item: &SyntaxRecoveryItem) -> String {
    match item.as_data() {
        data!(SyntaxRecoveryItem::SkippedTokens {
            error_index,
            tokens,
        }) => {
            let words = tokens
                .iter()
                .map(token_surface_summary)
                .collect::<Vec<_>>()
                .join(", ");
            format!("skip:{error_index}:[{words}]")
        }
        data!(SyntaxRecoveryItem::MissingRequiredField {
            error_index,
            expected,
            ..
        }) => format!("missing:{error_index}:{expected}"),
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn word_like_surface_summary(word_like: &WordLike) -> String {
    match word_like.as_data() {
        data!(WordLike::PlainWord(word)) => word.phonemes().as_str().to_owned(),
        data!(WordLike::QuotedWord { zo, word }) => {
            format!("{} {}", zo.phonemes().as_str(), word.phonemes().as_str())
        }
        data!(WordLike::SelmahoQuotedWord { mahoi, word }) => {
            format!("{} {}", mahoi.phonemes().as_str(), word.phonemes().as_str())
        }
        data!(WordLike::DelimitedNonLojbanQuote {
            zoi,
            opening_delimiter,
            quoted_text,
            closing_delimiter,
        }) => format!(
            "{}({}, {:?}, {})",
            zoi.phonemes().as_str(),
            opening_delimiter.phonemes().as_str(),
            quoted_text.text,
            closing_delimiter.phonemes().as_str(),
        ),
        data!(WordLike::QuotedWords {
            lohu,
            quoted_words,
            lehu,
        }) => {
            let inner = quoted_words
                .iter()
                .map(|word| word.phonemes().as_str().to_owned())
                .collect::<Vec<_>>()
                .join(" ");
            format!(
                "{} [{}] {}",
                lohu.phonemes().as_str(),
                inner,
                lehu.phonemes().as_str()
            )
        }
        data!(WordLike::ReplacementQuote { lehai, .. }) => {
            format!("replacement(..{})", lehai.phonemes().as_str())
        }
        data!(WordLike::DelimitedWordQuote {
            marker,
            quoted_text,
        }) => format!("{}({:?})", marker.phonemes().as_str(), quoted_text.text),
        data!(WordLike::LerfuWord { base, bu }) => {
            format!(
                "{} {}",
                word_like_surface_summary(base),
                bu.phonemes().as_str()
            )
        }
        data!(WordLike::ZeiCompound { left, zei, right }) => format!(
            "{} {} {}",
            word_like_surface_summary(left),
            zei.phonemes().as_str(),
            right.phonemes().as_str(),
        ),
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn token_surface_summary(token: &Token) -> String {
    word_like_surface_summary(token.core_word())
}

impl<'tree> TreeVisitor<'tree> for FlatRawVisitor {
    type Node = recovered::NodeRef<'tree>;
    type Atom = recovered::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        let mut frames = self.frames.borrow_mut();
        if frames.is_empty() {
            assert_eq!(
                node.constructor_name(),
                self.expected_root_constructor,
                "root constructor matches expected entry root"
            );
        }
        frames.push(new!(FlatVisitFrame::Node {
            constructor: node.constructor_name(),
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, node: Self::Node) {
        let popped = self
            .frames
            .borrow_mut()
            .pop()
            .expect("exit_node balances enter_node");
        assert_eq!(
            popped,
            new!(FlatVisitFrame::Node {
                constructor: node.constructor_name(),
            }),
            "exit_node closes the innermost open node"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, field: FieldRef) {
        let enclosing_node = self.top_node_constructor();
        self.frames.borrow_mut().push(new!(FlatVisitFrame::Field {
            enclosing_node,
            field,
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, field: FieldRef) {
        let popped = self
            .frames
            .borrow_mut()
            .pop()
            .expect("exit_field balances enter_field");
        match popped.as_data() {
            data!(FlatVisitFrame::Field {
                field: opened_field,
                ..
            }) => assert_eq!(*opened_field, field, "exit_field matches enter_field"),
            other => panic!("expected Field frame on exit_field, found {other:?}"),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence(&mut self) {
        let mut frames = self.frames.borrow_mut();
        let depth = frames
            .iter()
            .filter(|frame| matches!(frame.as_data(), data!(FlatVisitFrame::Sequence { .. })))
            .count()
            + 1;
        frames.push(new!(FlatVisitFrame::Sequence { depth }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_sequence(&mut self) {
        let popped = self
            .frames
            .borrow_mut()
            .pop()
            .expect("exit_sequence balances enter_sequence");
        assert!(
            matches!(popped.as_data(), data!(FlatVisitFrame::Sequence { .. })),
            "exit_sequence closes an open Sequence frame, found {popped:?}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let recovered::AtomRef::Token(token) = atom;
        self.events
            .borrow_mut()
            .push(new!(RawWalkEvent::ConsumedToken {
                token: token.clone(),
            }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error(
        &mut self,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        let decoded: SyntaxRecoveryItem =
            serde_json::from_value(serde_json::to_value(item).expect("serialize syntax error"))
                .expect("deserialize syntax recovery item");
        let in_sequence = self.in_immediate_sequence();
        let field_depth = self
            .frames
            .borrow()
            .iter()
            .filter(|frame| matches!(frame.as_data(), data!(FlatVisitFrame::Field { .. })))
            .count();
        let (node_constructor, field_name, field_index) = match self.top_field() {
            Some((enclosing_node, field)) => (enclosing_node, field.name, Some(field.index)),
            None => (self.top_node_constructor(), None, None),
        };
        self.owners.borrow_mut().push(new!(ObservedErrorOwner {
            node_constructor,
            field_name,
            field_index,
            slot: new!(ErrorOwnerSlot::PayloadSlot {
                field_depth,
                in_sequence,
            }),
            summary: summarize_recovery_item(&decoded),
        }));
        self.events
            .borrow_mut()
            .push(RawWalkEvent::from_recovery_item(&decoded));
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_field_prefix_error(
        &mut self,
        index: usize,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        let top = self
            .frames
            .borrow()
            .last()
            .cloned()
            .expect("field prefix error occurs inside an open frame");
        let data!(FlatVisitFrame::Field {
            enclosing_node,
            field,
        }) = top.as_data()
        else {
            panic!(
                "visit_field_prefix_error must occur directly inside a Field frame, found {top:?}"
            );
        };
        let decoded: SyntaxRecoveryItem =
            serde_json::from_value(serde_json::to_value(item).expect("serialize prefix error"))
                .expect("deserialize prefix recovery item");
        self.owners.borrow_mut().push(new!(ObservedErrorOwner {
            node_constructor: *enclosing_node,
            field_name: field.name,
            field_index: Some(field.index),
            slot: new!(ErrorOwnerSlot::FieldPrefix {
                prefix_index: index,
            }),
            summary: summarize_recovery_item(&decoded),
        }));
        self.events
            .borrow_mut()
            .push(RawWalkEvent::from_recovery_item(&decoded));
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_node_trailing_error(
        &mut self,
        index: usize,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        let top = self
            .frames
            .borrow()
            .last()
            .cloned()
            .expect("node trailing error occurs inside an open node frame");
        let data!(FlatVisitFrame::Node { constructor }) = top.as_data() else {
            panic!(
                "visit_node_trailing_error must occur directly inside a Node frame after all fields closed, found {top:?}"
            );
        };
        let decoded: SyntaxRecoveryItem =
            serde_json::from_value(serde_json::to_value(item).expect("serialize trailing error"))
                .expect("deserialize trailing recovery item");
        self.owners.borrow_mut().push(new!(ObservedErrorOwner {
            node_constructor: *constructor,
            field_name: None,
            field_index: None,
            slot: new!(ErrorOwnerSlot::NodeTrailing {
                trailing_index: index,
            }),
            summary: summarize_recovery_item(&decoded),
        }));
        self.events
            .borrow_mut()
            .push(RawWalkEvent::from_recovery_item(&decoded));
    }
}

#[invariant(!case_label.is_empty())]
struct RecursiveRawWalker {
    case_label: &'static str,
    events: RefCell<Vec<RawWalkEvent>>,
}

impl RecursiveRawWalker {
    #[requires(!case_label.is_empty())]
    #[ensures(ret.events.borrow().is_empty())]
    fn new(case_label: &'static str) -> Self {
        new!(RecursiveRawWalker {
            case_label,
            events: RefCell::new(Vec::new()),
        })
    }
}

impl<'tree> recovered::TreeWalker<'tree> for RecursiveRawWalker {
    #[requires(true)]
    #[ensures(true)]
    fn walk_atom(&mut self, atom: recovered::AtomRef<'tree>) {
        let _ = self.case_label;
        let recovered::AtomRef::Token(token) = atom;
        self.events
            .borrow_mut()
            .push(new!(RawWalkEvent::ConsumedToken {
                token: token.clone(),
            }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_recovered_error(&mut self, item: &'tree SyntaxRecoveryItem) {
        self.events
            .borrow_mut()
            .push(RawWalkEvent::from_recovery_item(item));
    }
}

#[invariant(!case_label.is_empty())]
struct BorrowedViewRawWalker {
    case_label: &'static str,
    tokens: RefCell<Vec<Token>>,
    errors: Cell<usize>,
}

impl BorrowedViewRawWalker {
    #[requires(!case_label.is_empty())]
    #[ensures(ret.errors.get() == 0)]
    fn new(case_label: &'static str) -> Self {
        new!(BorrowedViewRawWalker {
            case_label,
            tokens: RefCell::new(Vec::new()),
            errors: Cell::new(0),
        })
    }
}

#[contract_trait]
impl<'tree> view::Walker<'tree> for BorrowedViewRawWalker {
    #[requires(true)]
    #[ensures(true)]
    fn walk_atom(&mut self, atom: model::AtomRef<'tree>) {
        let _ = self.case_label;
        let model::AtomRef::Token(token) = atom;
        self.tokens.borrow_mut().push(token.clone());
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_error(&mut self) {
        self.errors.set(self.errors.get() + 1);
    }
}

#[invariant(!case_label.is_empty())]
struct StrictTokenCollector {
    case_label: &'static str,
    tokens: RefCell<Vec<Token>>,
}

impl StrictTokenCollector {
    #[requires(!case_label.is_empty())]
    #[ensures(ret.tokens.borrow().is_empty())]
    fn new(case_label: &'static str) -> Self {
        new!(StrictTokenCollector {
            case_label,
            tokens: RefCell::new(Vec::new()),
        })
    }
}

impl<'tree> TreeVisitor<'tree> for StrictTokenCollector {
    type Node = model::NodeRef<'tree>;
    type Atom = model::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let _ = self.case_label;
        let model::AtomRef::Token(token) = atom;
        self.tokens.borrow_mut().push(token.clone());
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn projected_replacement_subtokens(token: &Token) -> Vec<Token> {
    let projected = replacement::project_strict(crate::tree::WithFreeModifiers::new(
        token.clone(),
        Vec::new(),
    ));
    let mut collector = StrictTokenCollector::new("replacement_projection");
    model::TreeNode::visit_in_order(&projected, &mut collector);
    let tokens = collector.tokens.borrow().clone();
    assert!(
        !tokens.is_empty(),
        "a replacement quote projects to at least its closing LEhAI marker"
    );
    tokens
}

#[requires(!case_label.is_empty())]
#[ensures(true)]
fn verify_all_traversals_and_stream_partition(
    case_label: &'static str,
    prepared_tokens: &[Token],
    tree: &recovered::TextSyntax,
) -> Vec<ObservedErrorOwner> {
    let mut flat = FlatRawVisitor::new("TextSyntax");
    recovered::TreeNode::visit_in_order(tree, &mut flat);
    assert!(
        flat.frames.borrow().is_empty(),
        "{case_label}: flat visitor left unclosed frames: {:?}",
        flat.frames.borrow()
    );

    let mut recursive = RecursiveRawWalker::new(case_label);
    recovered::TreeWalkable::walk_with(tree, &mut recursive);

    let flat_events = flat.events.borrow().clone();
    let recursive_events = recursive.events.borrow().clone();
    assert_eq!(
        flat_events, recursive_events,
        "{case_label}: TreeVisitor and recovered::TreeWalker disagreed on raw event order"
    );

    let mut view_walker = BorrowedViewRawWalker::new(case_label);
    {
        use view::{AsView, Walkable};
        let root_ref = recovered::Recovered::valid(tree.clone());
        root_ref.as_view().walk_with(&mut view_walker);
    }

    let flat_consumed_tokens = flat_events
        .iter()
        .filter_map(|event| match event.as_data() {
            data!(RawWalkEvent::ConsumedToken { token }) => Some(token.clone()),
            data!(RawWalkEvent::Skipped { .. }) | data!(RawWalkEvent::Missing { .. }) => None,
        })
        .collect::<Vec<_>>();
    let flat_error_count = flat_events
        .iter()
        .filter(|event| {
            matches!(
                event.as_data(),
                data!(RawWalkEvent::Skipped { .. }) | data!(RawWalkEvent::Missing { .. })
            )
        })
        .count();

    assert_eq!(
        view_walker.tokens.borrow().as_slice(),
        flat_consumed_tokens.as_slice(),
        "{case_label}: view::Walker disagreed on consumed token order"
    );
    assert_eq!(
        view_walker.errors.get(),
        flat_error_count,
        "{case_label}: view::Walker disagreed on error count"
    );
    assert_eq!(
        tree.recovery_error_slots(),
        flat_error_count,
        "{case_label}: RecoveredFieldState::recovery_error_slots disagreed with visited errors"
    );

    // Verify exact monotonic partition of `prepared_tokens[0..prepared_tokens.len()]`.
    let mut cursor = 0usize;
    let mut pending_replacement: Vec<Token> = Vec::new();
    let mut first_expected_error: Option<RawWalkEvent> = None;

    // Walk `recursive_events` (built directly from `&'tree SyntaxRecoveryItem` without Serde
    // rehydration) so skipped-token `Arc` `TokenIdentity` pointers are checked alongside value equality.
    for event in &recursive_events {
        match event.as_data() {
            data!(RawWalkEvent::ConsumedToken { token }) => {
                if !pending_replacement.is_empty() {
                    let expected = pending_replacement.remove(0);
                    assert_eq!(
                        token, &expected,
                        "{case_label}: replacement quote subtoken mismatch before cursor {cursor}"
                    );
                    continue;
                }
                assert!(
                    cursor < prepared_tokens.len(),
                    "{case_label}: AST consumed extra token {token:?} past prepared stream end {}",
                    prepared_tokens.len()
                );
                let expected = &prepared_tokens[cursor];
                if matches!(
                    expected.core_word().as_data(),
                    data!(WordLike::ReplacementQuote { .. })
                ) {
                    let mut subtokens = projected_replacement_subtokens(expected);
                    let first = subtokens.remove(0);
                    assert_eq!(
                        token, &first,
                        "{case_label}: replacement quote opening token mismatch at prepared index {cursor}"
                    );
                    pending_replacement = subtokens;
                    cursor += 1;
                } else {
                    assert_eq!(
                        token, expected,
                        "{case_label}: consumed token mismatch at prepared index {cursor}"
                    );
                    assert_eq!(
                        token.identity(),
                        expected.identity(),
                        "{case_label}: consumed token identity mismatch at prepared index {cursor}"
                    );
                    cursor += 1;
                }
            }
            data!(RawWalkEvent::Skipped { tokens, .. }) => {
                assert!(
                    pending_replacement.is_empty(),
                    "{case_label}: skipped tokens cannot interrupt a projected replacement quote"
                );
                if first_expected_error.is_none() {
                    first_expected_error = Some(event.clone());
                }
                let end = cursor + tokens.len();
                assert!(
                    end <= prepared_tokens.len(),
                    "{case_label}: skipped slice {cursor}..{end} exceeds prepared token count {}",
                    prepared_tokens.len()
                );
                for (offset, skipped_token) in tokens.iter().enumerate() {
                    let expected = &prepared_tokens[cursor + offset];
                    assert_eq!(
                        skipped_token,
                        expected,
                        "{case_label}: skipped token mismatch at prepared index {}",
                        cursor + offset
                    );
                    assert_eq!(
                        skipped_token.identity(),
                        expected.identity(),
                        "{case_label}: skipped token identity mismatch at prepared index {}",
                        cursor + offset
                    );
                }
                cursor = end;
            }
            data!(RawWalkEvent::Missing { .. }) => {
                if first_expected_error.is_none() {
                    first_expected_error = Some(event.clone());
                }
            }
        }
    }

    assert!(
        pending_replacement.is_empty(),
        "{case_label}: replacement quote left unvisited subtokens: {pending_replacement:?}"
    );
    assert_eq!(
        cursor,
        prepared_tokens.len(),
        "{case_label}: raw walk ended at token {cursor} instead of prepared stream length {}",
        prepared_tokens.len()
    );

    match first_expected_error {
        None => {
            let strict = tree
                .clone()
                .try_into_valid()
                .expect("clean recovered tree converts back to strict");
            assert_eq!(
                &recovered::TextSyntax::from_valid(strict),
                tree,
                "{case_label}: strict round-trip changed clean recovered tree"
            );
        }
        Some(expected_first) => {
            let conversion_error = tree
                .clone()
                .try_into_valid()
                .expect_err("damaged recovered tree must fail try_into_valid");
            assert_eq!(
                RawWalkEvent::from_recovery_item(&conversion_error.item),
                expected_first,
                "{case_label}: try_into_valid did not report the first error in walk order"
            );
        }
    }

    flat.owners.borrow().clone()
}

#[requires(true)]
#[ensures(true)]
fn prepare_and_parse_recovered(
    entry: SyntaxParseEntry,
    source: &str,
    dialect_formula: Option<&str>,
    max_errors: Option<usize>,
) -> (Vec<Token>, recovered::TextSyntax) {
    let budget = CancellationToken::trip_after_checks(2_000_000);
    let dialect = dialect_formula.map_or_else(DialectDefinition::default, |formula| {
        parse_dialect_definition(formula).expect("valid test dialect formula")
    });
    let morph_options = MorphologyOptions::default()
        .with_dialect_definition(&dialect)
        .with_cancellation(&budget);
    let words =
        segment_words_with_modifiers_with_options_and_source_id(source, &morph_options, None)
            .expect("valid morphology for syntax raw-order test");
    let prepared = syntax_tokens(&words);
    let mut parse_options = ParseOptions::default()
        .with_dialect_definition(&dialect)
        .with_cancellation(&budget);
    if let Some(limit) = max_errors {
        parse_options = parse_options.with_max_recovery_errors(limit);
    }
    let (attempt, _captured_tokens, captured_trace) =
        with_captured_parse_construction_trace(|| {
            parse_generated_model_syntax_entry_tokens_with_recovery_attempt(
                entry,
                prepared.clone(),
                Some(&IndexedSource::borrowed(source)),
                &parse_options,
            )
        });
    let tree = match attempt.result.into_data() {
        data!(SyntaxRecoveryParse::Valid { parse }) => {
            assert!(
                captured_trace.emissions.is_empty(),
                "valid parse on {source:?} emitted unexpected recovery items"
            );
            recovered::TextSyntax::from_valid(*parse.into_data().parse_tree)
        }
        data!(SyntaxRecoveryParse::Recovered { parse }) => *parse.into_data().parse_tree,
        data!(SyntaxRecoveryParse::InvalidPreparedTokenOrder { error: err }) => {
            panic!("unexpected invalid token order on {source:?}: {err:?}")
        }
        data!(SyntaxRecoveryParse::Interrupted) => {
            panic!("unexpected cancellation on {source:?}")
        }
    };
    if !captured_trace.emissions.is_empty() {
        crate::fixture_test_support::verify_recovered_tree_against_independent_sources(
            &prepared,
            &tree,
            &captured_trace,
            true,
        )
        .unwrap_or_else(|err| {
            panic!("independent construction/token oracle failed on {source:?}: {err}")
        });
    } else {
        let mut strict_check =
            crate::fixture_test_support::AcceptedParserConstructionTrace::default();
        strict_check.occurrences = captured_trace.occurrences;
        crate::fixture_test_support::verify_recovered_tree_against_independent_sources(
            &prepared,
            &tree,
            &strict_check,
            true,
        )
        .unwrap_or_else(|err| {
            panic!("independent construction/token oracle failed on {source:?}: {err}")
        });
    }
    (prepared, tree)
}

#[test]
#[requires(true)]
#[ensures(true)]
fn macro_field_schemas_match_consuming_sequences_across_all_grammar_rules() {
    let mut struct_schemas = BTreeMap::new();
    let mut enum_schemas: BTreeMap<(&str, &str), _> = BTreeMap::new();

    for schema in GENERATED_MODEL_FIELD_SCHEMAS {
        match schema.shape {
            GeneratedModelConstructorShape::TupleNewtype
            | GeneratedModelConstructorShape::NamedStruct => {
                assert!(
                    schema.enum_constructor.is_none(),
                    "struct schema {} must not name an enum_constructor",
                    schema.constructor
                );
                assert!(
                    struct_schemas.insert(schema.rule_name, schema).is_none(),
                    "duplicate struct schema for rule {}",
                    schema.rule_name
                );
            }
            GeneratedModelConstructorShape::DispatchVariant => {
                let enum_name = schema
                    .enum_constructor
                    .expect("dispatch variant schema names its owning enum");
                assert!(
                    enum_schemas
                        .insert((enum_name, schema.constructor), schema)
                        .is_none(),
                    "duplicate dispatch variant schema {enum_name}::{}",
                    schema.constructor
                );
            }
        }
    }

    let mut struct_rule_count = 0usize;
    let mut guard_trailing_struct_rules = Vec::new();

    for rule in SYNTAX_GRAMMAR_RULES {
        match rule.kind {
            "struct" => {
                struct_rule_count += 1;
                let schema = struct_schemas
                    .get(rule.name)
                    .unwrap_or_else(|| panic!("missing struct schema for rule {}", rule.name));

                let mut expected_model_fields = Vec::new();
                let mut parser_step = 0usize;
                for item in rule.fields {
                    match item.kind {
                        "field" => {
                            expected_model_fields.push((item.name, Some(parser_step)));
                            parser_step += 1;
                        }
                        "require" => {
                            parser_step += 1;
                        }
                        "computed" => {
                            expected_model_fields.push((item.name, None));
                        }
                        "let" => {}
                        other => panic!("unexpected struct field kind {other} in {}", rule.name),
                    }
                }

                assert_eq!(
                    schema.parser_step_count, parser_step,
                    "parser_step_count mismatch on rule {}",
                    rule.name
                );
                assert_eq!(
                    schema.fields.len(),
                    expected_model_fields.len(),
                    "model field count mismatch on rule {}",
                    rule.name
                );
                let expected_shape = if expected_model_fields.len() == 1 {
                    GeneratedModelConstructorShape::TupleNewtype
                } else {
                    GeneratedModelConstructorShape::NamedStruct
                };
                assert_eq!(
                    schema.shape, expected_shape,
                    "constructor shape mismatch on rule {}",
                    rule.name
                );

                for (expected_index, (actual, &(expected_name, expected_parser_index))) in
                    schema.fields.iter().zip(&expected_model_fields).enumerate()
                {
                    assert_eq!(actual.name, expected_name, "field name on {}", rule.name);
                    assert_eq!(
                        actual.model_index, expected_index,
                        "model_index on {}.{}",
                        rule.name, actual.name
                    );
                    assert_eq!(
                        actual.parser_index, expected_parser_index,
                        "parser_index on {}.{}",
                        rule.name, actual.name
                    );
                    assert_eq!(
                        actual.positional,
                        expected_model_fields.len() == 1,
                        "positional flag on {}.{}",
                        rule.name,
                        actual.name
                    );
                }

                let last_stored_parser_step = schema
                    .fields
                    .iter()
                    .rev()
                    .find_map(|field| field.parser_index)
                    .expect("every struct rule has at least one stored field");
                if last_stored_parser_step + 1 < schema.parser_step_count {
                    guard_trailing_struct_rules.push(rule.name);
                }
            }
            "enum" => {
                let enum_constructor = rule.output.strip_suffix("Syntax").unwrap_or(rule.output);
                let matching_variants = GENERATED_MODEL_FIELD_SCHEMAS
                    .iter()
                    .filter(|schema| schema.enum_constructor == Some(enum_constructor))
                    .count();
                assert_eq!(
                    matching_variants,
                    rule.fields.len(),
                    "enum variant schema count mismatch on {}",
                    rule.name
                );
            }
            "alias" | "terminal" => {}
            other => panic!("unexpected rule kind {other}"),
        }
    }

    let non_rule_struct_schemas = struct_schemas
        .keys()
        .copied()
        .filter(|name| {
            !SYNTAX_GRAMMAR_RULES
                .iter()
                .any(|rule| rule.kind == "struct" && rule.name == *name)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        non_rule_struct_schemas,
        vec![
            "close_only_text_replacement_free_modifier",
            "full_text_replacement_free_modifier",
            "new_only_text_replacement_free_modifier",
        ],
        "only the 3 projected replacement-quote structs may exist outside `struct` rules"
    );
    assert_eq!(
        struct_schemas.len(),
        struct_rule_count + non_rule_struct_schemas.len(),
        "every generated struct schema corresponds to a struct grammar rule or projected terminal struct"
    );

    // Explicit audit of the two design hazards: intervening negative guard (`pa_run_quantifier`)
    // and trailing positive guard on a single-field newtype (`zi_before_zi_leading_term_tag_tense`).
    let pa_run = struct_schemas["pa_run_quantifier"];
    assert_eq!(pa_run.shape, GeneratedModelConstructorShape::NamedStruct);
    assert_eq!(pa_run.parser_step_count, 4);
    assert_eq!(
        pa_run
            .fields
            .iter()
            .map(|field| (field.name, field.model_index, field.parser_index))
            .collect::<Vec<_>>(),
        vec![
            ("number", 0, Some(0)),
            ("boi", 1, Some(2)),
            ("free_modifiers", 2, Some(3)),
        ]
    );

    let zi_before_zi = struct_schemas["zi_before_zi_leading_term_tag_tense"];
    assert_eq!(
        zi_before_zi.shape,
        GeneratedModelConstructorShape::TupleNewtype
    );
    assert_eq!(zi_before_zi.parser_step_count, 2);
    assert_eq!(zi_before_zi.fields.len(), 1);
    assert_eq!(zi_before_zi.fields[0].name, "zi");
    assert!(zi_before_zi.fields[0].positional);
    assert_eq!(zi_before_zi.fields[0].model_index, 0);
    assert_eq!(zi_before_zi.fields[0].parser_index, Some(0));

    assert_eq!(
        guard_trailing_struct_rules.len(),
        11,
        "expected the 11 guard-trailing struct rules identified in preflight: {guard_trailing_struct_rules:?}"
    );
    assert!(guard_trailing_struct_rules.contains(&"zi_before_zi_leading_term_tag_tense"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn raw_traversals_agree_and_partition_prepared_token_stream_in_order() {
    let cases: &[(&str, SyntaxParseEntry, &str, Option<&str>, Option<usize>)] = &[
        ("empty", SyntaxParseEntry::Text, "", None, None),
        (
            "clean_control_1",
            SyntaxParseEntry::Text,
            "mi klama",
            None,
            None,
        ),
        (
            "clean_control_2",
            SyntaxParseEntry::Text,
            "lo mlatu ku",
            None,
            None,
        ),
        (
            "entry_prefix_cu",
            SyntaxParseEntry::Text,
            "mi ku cu klama",
            None,
            None,
        ),
        (
            "trailing_checkpoint_ku",
            SyntaxParseEntry::Text,
            "lo mlatu ku'o ku",
            None,
            None,
        ),
        (
            "across_optional_tag_bo",
            SyntaxParseEntry::Text,
            "mi klama .e to broda toi nai .i do cadzu",
            None,
            None,
        ),
        (
            "across_optional_tag_bo_eof",
            SyntaxParseEntry::Text,
            "mi klama .e to broda toi nai",
            None,
            None,
        ),
        (
            "quote_final_selector",
            SyntaxParseEntry::Text,
            "lu toi li'u toi",
            None,
            None,
        ),
        (
            "paren_trailing",
            SyntaxParseEntry::Text,
            "to lu toi li'u toi",
            None,
            None,
        ),
        (
            "nested_quotes_1",
            SyntaxParseEntry::Text,
            "lu lu toi li'u toi",
            None,
            None,
        ),
        (
            "nested_quotes_2",
            SyntaxParseEntry::Text,
            "lu lu mi klama li'u toi",
            None,
            None,
        ),
        (
            "finite_anchor_newtype_trailing",
            SyntaxParseEntry::Text,
            "zi ku'o zi",
            None,
            None,
        ),
        (
            "skip_through_abandoned",
            SyntaxParseEntry::Text,
            "le nu ma ku",
            None,
            None,
        ),
        (
            "repetition_interior_skip",
            SyntaxParseEntry::Text,
            "la djan ku la djon",
            None,
            None,
        ),
        (
            "natural_stop_repetition",
            SyntaxParseEntry::Text,
            "mi tarti li ka broda je brode",
            None,
            None,
        ),
        (
            "boundary_resync_before_r",
            SyntaxParseEntry::Text,
            "mi zo'u do .i je mi klama",
            None,
            None,
        ),
        (
            "boundary_resync_leading_nai",
            SyntaxParseEntry::Text,
            "i ku i do",
            None,
            None,
        ),
        (
            "boundary_resync_equals_r",
            SyntaxParseEntry::Text,
            "mi zo'u do .i mi klama",
            None,
            None,
        ),
        (
            "degraded_max_errors_1",
            SyntaxParseEntry::Text,
            "gleki ku klama zei klama",
            None,
            Some(1),
        ),
        (
            "control_damaged_terms_prefix",
            SyntaxParseEntry::Text,
            "mi klama toi",
            None,
            None,
        ),
        (
            "pa_run_quantifier_free_modifiers",
            SyntaxParseEntry::Text,
            "li pa sei broda se'u boi lo'o",
            None,
            None,
        ),
        (
            "missing_be_link",
            SyntaxParseEntry::Text,
            "mi broda be be'o",
            None,
            None,
        ),
        (
            "number_sumti_primary_mutation_case",
            SyntaxParseEntry::Text,
            "mi tarti li ka broda",
            None,
            None,
        ),
        (
            "vocative_indicator_before_skip",
            SyntaxParseEntry::Text,
            "je'e .io toi ni valsi toi",
            None,
            None,
        ),
        (
            "negated_selbri_vocative_before_skip",
            SyntaxParseEntry::Text,
            ".i le na mu'o se jdice cu cmalu pagbu le cukta",
            None,
            None,
        ),
        (
            "empty_zoi_and_nonempty_zoi",
            SyntaxParseEntry::Text,
            "zoi gy broda gy .e zoily lylyly ly",
            None,
            None,
        ),
        (
            "replacement_quote_clean",
            SyntaxParseEntry::Text,
            "mi klama lo'ai broda sa'ai brode le'ai",
            None,
            None,
        ),
        (
            "replacement_quote_damaged",
            SyntaxParseEntry::Text,
            "mi klama lo'ai broda sa'ai brode le'ai ku",
            None,
            None,
        ),
        (
            "dialect_quote_expansion_damaged",
            SyntaxParseEntry::Text,
            "mi cusku ko'oi klama li'u .i ku",
            Some("((ko'oi -> lu mi))"),
            None,
        ),
        (
            "dialect_adjacent_descriptions_damaged",
            SyntaxParseEntry::Text,
            "mi viska ko'oi",
            Some("((ko'oi -> lo ku lo ku))"),
            None,
        ),
        (
            "dialect_valid_expansion",
            SyntaxParseEntry::Text,
            "mi viska ko'oi",
            Some("((ko'oi -> lo mlatu ku))"),
            None,
        ),
        (
            "dialect_jboponei",
            SyntaxParseEntry::Text,
            "mi nelci lo mlatu po do",
            Some("(jboponei)"),
            None,
        ),
        (
            "niho_entry_valid",
            SyntaxParseEntry::NihoParagraphs,
            "ni'o mi klama ni'o do cadzu",
            None,
            None,
        ),
        (
            "niho_entry_damaged",
            SyntaxParseEntry::NihoParagraphs,
            "ni'o mi ku cu klama ni'o do toi",
            None,
            None,
        ),
    ];

    for &(label, entry, source, dialect, max_errors) in cases {
        let (prepared, tree) = prepare_and_parse_recovered(entry, source, dialect, max_errors);
        let _ = verify_all_traversals_and_stream_partition(label, &prepared, &tree);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn representative_recovery_shapes_place_skips_and_replacements_at_exact_owners() {
    let inspect = |label: &'static str, source: &str, max_errors: Option<usize>| {
        let (prepared, tree) =
            prepare_and_parse_recovered(SyntaxParseEntry::Text, source, None, max_errors);
        let owners = verify_all_traversals_and_stream_partition(label, &prepared, &tree);
        (tree, owners)
    };

    // 1. Entry prefix before explicit CU.
    let (_, owners) = inspect("entry_cu", "mi ku cu klama", None);
    assert_eq!(
        owners,
        vec![new!(ObservedErrorOwner {
            node_constructor: "BridiWithLeadingTermsSyntax",
            field_name: Some("cu"),
            field_index: Some(1),
            slot: new!(ErrorOwnerSlot::FieldPrefix { prefix_index: 0 }),
            summary: "skip:0:[ku]".to_owned(),
        })]
    );

    // 2. Trailing checkpoint forwarded to `DescriptorWithGadriSumti.ku.prefix`.
    let (_, owners) = inspect("gadri_ku_prefix", "lo mlatu ku'o ku", None);
    assert_eq!(
        owners,
        vec![new!(ObservedErrorOwner {
            node_constructor: "DescriptorWithGadriSumtiSyntax",
            field_name: Some("ku"),
            field_index: Some(2),
            slot: new!(ErrorOwnerSlot::FieldPrefix { prefix_index: 0 }),
            summary: "skip:0:[ku'o]".to_owned(),
        })]
    );

    // 3. Trailing checkpoint across optional `ExpSentenceTrailer.tag_bo` (after TOI, not inside connective).
    let (_, owners) = inspect(
        "trailer_tag_bo_prefix",
        "mi klama .e to broda toi nai .i do cadzu",
        None,
    );
    assert_eq!(
        owners,
        vec![new!(ObservedErrorOwner {
            node_constructor: "ExpSentenceTrailerSyntax",
            field_name: Some("tag_bo"),
            field_index: Some(1),
            slot: new!(ErrorOwnerSlot::FieldPrefix { prefix_index: 0 }),
            summary: "skip:0:[naĭ]".to_owned(),
        })]
    );

    // 4. `lu toi li'u toi` (prefix + replacement on `TextQuote.text`) vs
    //    `to lu toi li'u toi` (`ParentheticalText.trailing` after explicit TOI).
    let (_, quote_owners) = inspect("quote_text_prefix_and_slot", "lu toi li'u toi", None);
    assert_eq!(quote_owners.len(), 2);
    assert_eq!(
        quote_owners[0],
        new!(ObservedErrorOwner {
            node_constructor: "TextQuoteSyntax",
            field_name: Some("text"),
            field_index: Some(1),
            slot: new!(ErrorOwnerSlot::FieldPrefix { prefix_index: 0 }),
            summary: "skip:0:[toĭ, li'u, toĭ]".to_owned(),
        })
    );
    assert_eq!(quote_owners[1].node_constructor, "TextQuoteSyntax");
    assert_eq!(quote_owners[1].field_name, Some("text"));
    assert!(matches!(
        quote_owners[1].slot.as_data(),
        data!(ErrorOwnerSlot::PayloadSlot {
            in_sequence: false,
            ..
        })
    ));
    assert!(quote_owners[1].summary.starts_with("missing:0:"));

    let (_, paren_owners) = inspect("paren_trailing", "to lu toi li'u toi", None);
    assert_eq!(
        paren_owners,
        vec![new!(ObservedErrorOwner {
            node_constructor: "ParentheticalTextSyntax",
            field_name: None,
            field_index: None,
            slot: new!(ErrorOwnerSlot::NodeTrailing { trailing_index: 0 }),
            summary: "skip:0:[li'u, toĭ]".to_owned(),
        })]
    );

    // 5. Finite anchor after positive guard on single-field newtype (`zi ku'o zi`).
    let (_, zi_owners) = inspect("zi_newtype_trailing", "zi ku'o zi", None);
    assert_eq!(
        zi_owners,
        vec![new!(ObservedErrorOwner {
            node_constructor: "ZiBeforeZiLeadingTermTagTenseSyntax",
            field_name: None,
            field_index: None,
            slot: new!(ErrorOwnerSlot::NodeTrailing { trailing_index: 0 }),
            summary: "skip:0:[ku'o]".to_owned(),
        })]
    );

    // 6. SkipThrough at first required abandoned slot (`le nu ma gi`). If the word after the
    // error still closes the description, the same slot has a missing item (`le nu ma ku`).
    let (_, closed_owners) = inspect("closed_after_missing", "le nu ma ku", None);
    let (_, skip_through_owners) = inspect("skip_through", "le nu ma gi", None);
    assert_eq!(closed_owners.len(), 1);
    assert_eq!(
        (
            closed_owners[0].node_constructor,
            closed_owners[0].field_name
        ),
        (
            skip_through_owners[0].node_constructor,
            skip_through_owners[0].field_name
        )
    );
    assert_eq!(
        closed_owners[0].summary,
        "missing:0:bridi_with_leading_terms"
    );
    assert_eq!(skip_through_owners.len(), 1);
    assert_eq!(
        skip_through_owners[0].node_constructor,
        "BridiWithLeadingTermsSyntax"
    );
    assert_eq!(skip_through_owners[0].field_name, Some("bridi_tail"));
    assert_eq!(skip_through_owners[0].field_index, Some(2));
    assert!(matches!(
        skip_through_owners[0].slot.as_data(),
        data!(ErrorOwnerSlot::PayloadSlot {
            in_sequence: false,
            ..
        })
    ));
    assert_eq!(skip_through_owners[0].summary, "skip:0:[gi]");

    // 7. Resume inside a repetition (`la djan ku la djon`).
    let (_, rep_owners) = inspect("repetition_interior", "la djan ku la djon", None);
    assert_eq!(rep_owners.len(), 1);
    assert_eq!(rep_owners[0].node_constructor, "TermsFragmentSyntax");
    assert_eq!(rep_owners[0].field_name, Some("terms"));
    assert_eq!(rep_owners[0].field_index, Some(0));
    assert!(matches!(
        rep_owners[0].slot.as_data(),
        data!(ErrorOwnerSlot::PayloadSlot {
            in_sequence: true,
            ..
        })
    ));
    assert_eq!(rep_owners[0].summary, "skip:0:[ku]");

    // 8a. Earlier natural stop in repetition (`mi tarti li ka broda je brode`).
    let (_, nat_owners) = inspect("natural_stop_je", "mi tarti li ka broda je brode", None);
    assert_eq!(nat_owners.len(), 1);
    assert_eq!(
        nat_owners[0].node_constructor,
        "SelbriSimpleBridiTailSyntax"
    );
    assert_eq!(nat_owners[0].field_name, Some("terms"));
    assert_eq!(nat_owners[0].field_index, Some(1));
    assert!(matches!(
        nat_owners[0].slot.as_data(),
        data!(ErrorOwnerSlot::PayloadSlot {
            in_sequence: true,
            ..
        })
    ));
    assert_eq!(nat_owners[0].summary, "skip:0:[li, ka, bróda]");

    // 8b. Directed natural-stop replay of `mi tarti li ka broda` (`selbri_simple_bridi_tail@1`,
    //     fail 3, resume 5, usize::MAX, natural_stop_enabled) vs default NumberSumti parse.
    {
        let source = "mi tarti li ka broda";
        let words = segment_words_with_modifiers(source).expect("valid morphology");
        let strict_error =
            crate::parse_syntax_tree(&words).expect_err("strict rejects mi tarti li ka broda");
        let tokens = syntax_tokens(&words);
        assert_eq!(tokens.len(), 5);
        let parser_tokens = tokens::spanned_tokens(&tokens);
        let directive = RecoveryDirective::new(
            RuleInstance::new("selbri_simple_bridi_tail", TokenLocation::at_index(1, 5)),
            TokenLocation::at_index(3, 5),
            TokenLocation::eof(5),
            ResumeTarget::Return,
            0,
            strict_error,
        )
        .with_natural_stop_enabled();
        let mut session = model::GeneratedRecoveryParseSession::new_with_continuation_time_limit(
            SyntaxParseEntry::Text,
            None,
        );
        let attempt = model::parse_recovered_text_attempt_with_session(
            &tokens,
            &parser_tokens,
            Some(&IndexedSource::borrowed(source)),
            &ParseOptions::default(),
            &[directive],
            &mut session,
        )
        .into_data();
        assert_eq!(attempt.unconsumed_directives, 0);
        assert_eq!(
            attempt.effective_fail_token_indices,
            vec![TokenLocation::at_index(2, 5)],
            "terms loop must rewind to LI at token index 2"
        );
        let tree = attempt
            .result
            .expect("directed natural-stop replay succeeds")
            .text
            .into_owned();
        let directed_owners =
            verify_all_traversals_and_stream_partition("directed_natural_stop_eof", &tokens, &tree);
        assert_eq!(directed_owners.len(), 1);
        assert_eq!(
            directed_owners[0].node_constructor,
            "SelbriSimpleBridiTailSyntax"
        );
        assert_eq!(directed_owners[0].field_name, Some("terms"));
        assert_eq!(directed_owners[0].field_index, Some(1));
        assert!(matches!(
            directed_owners[0].slot.as_data(),
            data!(ErrorOwnerSlot::PayloadSlot {
                in_sequence: true,
                ..
            })
        ));
        assert_eq!(directed_owners[0].summary, "skip:0:[li, ka, bróda]");

        let (_, default_owners) = inspect("default_number_sumti", source, None);
        assert_eq!(default_owners.len(), 2);
        assert_eq!(default_owners[0].node_constructor, "NumberSumtiSyntax");
        assert_eq!(default_owners[0].field_name, Some("expression"));
        assert_eq!(
            default_owners[0].slot,
            new!(ErrorOwnerSlot::FieldPrefix { prefix_index: 0 })
        );
        assert_eq!(default_owners[0].summary, "skip:0:[ka, bróda]");
        assert_eq!(default_owners[1].node_constructor, "NumberSumtiSyntax");
        assert_eq!(default_owners[1].field_name, Some("expression"));
    }

    // 9. Boundary resync after failure, field < R (`mi zo'u do .i je mi klama` and `i ku i do`).
    let (_, i_conn_owners) = inspect("boundary_before_r", "mi zo'u do .i je mi klama", None);
    assert_eq!(i_conn_owners.len(), 1);
    assert_eq!(
        i_conn_owners[0].node_constructor,
        "IStatementConnectionSyntax"
    );
    assert_eq!(i_conn_owners[0].field_name, Some("leading_statement"));
    assert_eq!(i_conn_owners[0].field_index, Some(0));
    assert!(matches!(
        i_conn_owners[0].slot.as_data(),
        data!(ErrorOwnerSlot::PayloadSlot {
            in_sequence: false,
            ..
        })
    ));
    assert_eq!(i_conn_owners[0].summary, "skip:0:[do]");

    let (leading_nai_tree, nai_owners) = inspect("boundary_leading_nai", "i ku i do", None);
    assert!(leading_nai_tree.leading_nai.is_clean());
    assert_eq!(leading_nai_tree.leading_nai.payload().len(), 1);
    assert_eq!(nai_owners.len(), 1);
    assert_eq!(nai_owners[0].node_constructor, "TextSyntax");
    assert_eq!(nai_owners[0].field_name, Some("leading_nai"));
    assert_eq!(nai_owners[0].field_index, Some(0));
    assert!(matches!(
        nai_owners[0].slot.as_data(),
        data!(ErrorOwnerSlot::PayloadSlot {
            in_sequence: true,
            ..
        })
    ));
    assert_eq!(nai_owners[0].summary, "skip:0:[i, ku]");

    // 10. Boundary resync after failure, field == R (`mi zo'u do .i mi klama`).
    let (_, eq_r_owners) = inspect("boundary_equals_r", "mi zo'u do .i mi klama", None);
    assert_eq!(eq_r_owners.len(), 1);
    assert_eq!(
        eq_r_owners[0].node_constructor,
        "ParagraphStatementSequenceSyntax"
    );
    assert_eq!(eq_r_owners[0].field_name, Some("following"));
    assert_eq!(eq_r_owners[0].field_index, Some(1));
    assert!(matches!(
        eq_r_owners[0].slot.as_data(),
        data!(ErrorOwnerSlot::PayloadSlot {
            in_sequence: true,
            ..
        })
    ));
    assert_eq!(eq_r_owners[0].summary, "skip:0:[do]");

    // 11. Degraded parse (`gleki ku klama zei klama` with `--max-errors 1`) places error in `Text.trailing`.
    let (degraded_tree, degraded_owners) =
        inspect("degraded_shell", "gleki ku klama zei klama", Some(1));
    assert!(degraded_tree.leading_nai.is_clean());
    assert!(
        degraded_tree.leading_nai.payload().is_empty(),
        "degraded parse must not fabricate a failed leading_nai item"
    );
    assert_eq!(degraded_tree.trailing.len(), 1);
    assert_eq!(
        degraded_owners,
        vec![new!(ObservedErrorOwner {
            node_constructor: "TextSyntax",
            field_name: None,
            field_index: None,
            slot: new!(ErrorOwnerSlot::NodeTrailing { trailing_index: 0 }),
            summary: "skip:0:[gléki, ku, kláma zeĭ kláma]".to_owned(),
        })]
    );

    // 12. `#1244` control damaged input (`mi klama toi`): empty `terms` owns prefix `[toi]`.
    let (_, toi_owners) = inspect("control_mi_klama_toi", "mi klama toi", None);
    assert_eq!(
        toi_owners,
        vec![new!(ObservedErrorOwner {
            node_constructor: "SelbriSimpleBridiTailSyntax",
            field_name: Some("terms"),
            field_index: Some(1),
            slot: new!(ErrorOwnerSlot::FieldPrefix { prefix_index: 0 }),
            summary: "skip:0:[toĭ]".to_owned(),
        })]
    );

    // 13. Multiple consecutive required abandoned fields (`ga`): first required abandoned slot
    //     (`leading_sumti`) takes `SkipThrough`, and second required abandoned slot (`first_branch`)
    //     takes `Abandon(Some(missing))` (`generated_runtime.rs:1744-1767`).
    let (_, multi_req_owners) = inspect("consecutive_required_abandoned", "ga", None);
    assert_eq!(multi_req_owners.len(), 2);
    assert_eq!(multi_req_owners[0].field_name, Some("leading_sumti"));
    assert!(matches!(
        multi_req_owners[0].slot.as_data(),
        data!(ErrorOwnerSlot::PayloadSlot {
            in_sequence: false,
            ..
        })
    ));
    assert!(multi_req_owners[0].summary.starts_with("missing:0:"));
    assert_eq!(multi_req_owners[1].field_name, Some("first_branch"));
    assert!(matches!(
        multi_req_owners[1].slot.as_data(),
        data!(ErrorOwnerSlot::PayloadSlot {
            in_sequence: false,
            ..
        })
    ));
    assert!(multi_req_owners[1].summary.starts_with("missing:0:"));
}

#[invariant(!label.is_empty())]
struct TextQuoteExtractor {
    label: &'static str,
    found: RefCell<Option<recovered::TextQuoteSyntax>>,
}

impl<'tree> recovered::TreeWalker<'tree> for TextQuoteExtractor {
    #[requires(true)]
    #[ensures(true)]
    fn walk_text_quote(&mut self, node: &'tree recovered::TextQuoteSyntax) {
        let _ = self.label;
        if self.found.borrow().is_none() {
            *self.found.borrow_mut() = Some(node.clone());
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn constructed_real_text_quote_with_prefixes_modifiers_and_trailing_walks_in_exact_order() {
    let extract_quote = |source: &str| {
        let words = segment_words_with_modifiers(source).expect("valid quote morphology");
        let strict = crate::parse_syntax_tree(&words)
            .expect("strict quote parse")
            .into_data()
            .parse_tree;
        let recovered_tree = recovered::TextSyntax::from_valid(*strict);
        let mut extractor = new!(TextQuoteExtractor {
            label: "extract_text_quote",
            found: RefCell::new(None),
        });
        recovered::TreeWalkable::walk_with(&recovered_tree, &mut extractor);
        extractor
            .found
            .borrow_mut()
            .take()
            .expect("parsed lu ... li'u contains TextQuoteSyntax")
    };
    let mut text_quote = extract_quote("lu sei broda se'u mi klama li'u");
    let second_quote = extract_quote("lu sei brode se'u mi klama li'u");
    let second_mod = second_quote.lu.payload().free_modifiers[0].clone();
    text_quote.lu.payload_mut().free_modifiers.push(second_mod);

    let extra_words = segment_words_with_modifiers("ku ku'o toi").expect("extra skip tokens");
    let extra_tokens = syntax_tokens(&extra_words);
    assert_eq!(extra_tokens.len(), 3);
    let make_skip = |index: usize, token: &Token| {
        RecoveryError::new(new!(SyntaxRecoveryItem::SkippedTokens {
            error_index: index,
            tokens: Vec1::new(token.clone()),
        }))
    };

    assert_eq!(text_quote.lu.payload().free_modifiers.len(), 2);
    let empty_span = Arc::new(SourceSpan::new(None, 0, 0, 0, 0).expect("ordered empty span"));
    let lu = std::mem::replace(
        &mut text_quote.lu,
        recovered::RecoveredField::clean(recovered::WithFreeModifiers {
            value: recovered::Recovered::error(new!(SyntaxRecoveryItem::MissingRequiredField {
                error_index: 99,
                span: Arc::clone(&empty_span),
                expected: "lu".to_owned(),
            })),
            free_modifiers: Vec::new(),
        }),
    );
    text_quote.lu = lu.with_prepended_prefix([make_skip(0, &extra_tokens[0])]);

    let body = std::mem::replace(
        &mut text_quote.text,
        recovered::RecoveredField::clean(Arc::new(recovered::Recovered::error(new!(
            SyntaxRecoveryItem::MissingRequiredField {
                error_index: 99,
                span: empty_span,
                expected: "text".to_owned(),
            }
        )))),
    );
    text_quote.text = body.with_prepended_prefix([make_skip(1, &extra_tokens[1])]);
    text_quote.trailing.push(make_skip(2, &extra_tokens[2]));

    let mut flat = FlatRawVisitor::new("TextQuoteSyntax");
    recovered::TreeNode::visit_in_order(&text_quote, &mut flat);
    let mut recursive = RecursiveRawWalker::new("constructed_text_quote");
    recovered::TreeWalkable::walk_with(&text_quote, &mut recursive);
    assert_eq!(*flat.events.borrow(), *recursive.events.borrow());

    let rendered_sequence = flat
        .events
        .borrow()
        .iter()
        .map(|event| match event.as_data() {
            data!(RawWalkEvent::ConsumedToken { token }) => token_surface_summary(token),
            data!(RawWalkEvent::Skipped { tokens, .. }) => {
                format!("!{{{}}}", token_surface_summary(&tokens[0]))
            }
            data!(RawWalkEvent::Missing { expected, .. }) => format!("!{{missing:{expected}}}"),
        })
        .collect::<Vec<_>>();

    assert_eq!(
        rendered_sequence,
        vec![
            "!{ku}", "lu", "seĭ", "bróda", "se'u", "seĭ", "bróde", "se'u", "!{ku'o}", "mi",
            "kláma", "li'u", "!{toĭ}",
        ]
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn strict_and_recovered_decisions_match_across_entries_and_dialect_trials() {
    let sentinel_words = segment_words_with_modifiers("su'i").expect("valid su'i morphology");
    let sentinel_error =
        crate::parse_syntax_tree(&sentinel_words).expect_err("bare su'i fails strict parse");

    let mut dialects: Vec<(String, DialectDefinition)> = builtin_dialects()
        .iter()
        .map(|builtin| (builtin.name.to_owned(), builtin.dialect.clone()))
        .collect();
    for (name, formula) in [
        ("custom-quote-expansion", "((ko'oi -> lu mi))"),
        ("custom-gadri-expansion", "((ko'oi -> lo mlatu ku))"),
        ("custom-jboponei", "(jboponei)"),
    ] {
        dialects.push((
            name.to_owned(),
            parse_dialect_definition(formula).expect("valid custom dialect"),
        ));
    }

    let text_samples: &[&str] = &[
        "",
        "mi klama",
        "lo mi .e do pendo cu klama",
        "ge mi gi do broda",
        "re da poi broda ku'o prami do",
        "pu zi ku mi klama",
        "li pe'o su'i pa boi re ku'e",
        "mi broda be pa bei re be'o",
        "mi broda be na ku .e bo na ku be'o",
        "la .djan. klama",
        "la .djan. .mlatu.",
        "mi nelci lo mlatu po do",
        "mi viska ko'oi",
        "mi cusku ko'oi klama li'u",
        "zoi gy broda gy .e zoily lylyly ly",
        "mi klama lo'ai broda sa'ai brode le'ai",
        // Invalid inputs whose strict/recovered acceptance decision must agree on rejection:
        "mi ku cu klama",
        "lo mlatu ku'o ku",
        "ge mi ku'o gi do broda",
        "mi broda be na ku ku be'o",
        "mi broda be na ku'o ku be'o",
    ];

    let niho_samples: &[&str] = &[
        "ni'o mi klama ni'o do cadzu",
        "ni'o ge mi gi do broda ni'o re da poi broda ku'o prami do",
        "mi klama",
        "ni'o mi ku cu klama",
    ];

    for (dialect_name, dialect) in &dialects {
        for &(entry, samples) in &[
            (SyntaxParseEntry::Text, text_samples),
            (SyntaxParseEntry::NihoParagraphs, niho_samples),
        ] {
            for &source in samples {
                let budget = CancellationToken::trip_after_checks(2_000_000);
                let morph_options = MorphologyOptions::default()
                    .with_dialect_definition(dialect)
                    .with_cancellation(&budget);
                let parse_options = ParseOptions::default()
                    .with_dialect_definition(dialect)
                    .with_cancellation(&budget);
                let Ok(words) = segment_words_with_modifiers_with_options_and_source_id(
                    source,
                    &morph_options,
                    None,
                ) else {
                    continue;
                };
                let strict_attempt = crate::parse_syntax_entry_with_source_and_options_attempt(
                    entry,
                    &words,
                    &parse_options,
                );
                let recovery_attempt = crate::parse_syntax_entry_with_recovery_indexed(
                    entry,
                    &words,
                    &jbotci_source::IndexedSource::borrowed(source),
                    &parse_options,
                );

                // Also run the generated recovered parser spine directly with an unreachable
                // sentinel directive so valid inputs execute every generated `recovered_*`
                // constructor and view classifier rather than short-circuiting through strict.
                let tokens = syntax_tokens(&words);
                let parser_tokens = tokens::spanned_tokens(&tokens);
                let eof = TokenLocation::eof(tokens.len());
                let sentinel_directive = RecoveryDirective::new(
                    RuleInstance::new("__unused_sentinel_rule", eof),
                    eof,
                    eof,
                    ResumeTarget::Field { step: 0 },
                    0,
                    sentinel_error.clone(),
                );
                let mut session =
                    model::GeneratedRecoveryParseSession::new_with_continuation_time_limit(
                        entry, None,
                    );
                let direct_recovered = model::parse_recovered_text_attempt_with_session(
                    &tokens,
                    &parser_tokens,
                    Some(&IndexedSource::borrowed(source)),
                    &parse_options,
                    &[sentinel_directive],
                    &mut session,
                )
                .into_data();
                assert_eq!(
                    direct_recovered.unconsumed_directives, 1,
                    "sentinel directive must never fire ({dialect_name}, {entry:?}, {source:?})"
                );

                match strict_attempt.result {
                    Ok(strict_parse) => {
                        let strict_data = strict_parse.into_data();
                        match recovery_attempt.result.into_data() {
                            data!(SyntaxRecoveryParse::Valid { parse }) => {
                                let valid_data = parse.into_data();
                                assert_eq!(
                                    valid_data.parse_tree, strict_data.parse_tree,
                                    "public valid recovery tree mismatch ({dialect_name}, {entry:?}, {source:?})"
                                );
                                assert_eq!(
                                    valid_data.warnings, strict_data.warnings,
                                    "public valid recovery warnings mismatch ({dialect_name}, {entry:?}, {source:?})"
                                );
                            }
                            other => panic!(
                                "public recovery rejected strictly valid input ({dialect_name}, {entry:?}, {source:?}): {other:?}"
                            ),
                        }

                        let direct_ok = direct_recovered.result.unwrap_or_else(|failure| {
                            panic!(
                                "generated recovered parser rejected strictly valid input ({dialect_name}, {entry:?}, {source:?}): {:?}",
                                failure.public_error
                            )
                        });
                        let recovered_tree = direct_ok.text.into_owned();
                        assert_eq!(
                            recovered_tree.recovery_error_slots(),
                            0,
                            "zero-directive recovered tree must be error-free"
                        );
                        let converted_strict = recovered_tree
                            .clone()
                            .try_into_valid()
                            .expect("zero-directive recovered tree converts to strict");
                        assert_eq!(
                            converted_strict, *strict_data.parse_tree,
                            "generated recovered parser chose a different syntax tree than strict ({dialect_name}, {entry:?}, {source:?})"
                        );
                        assert_eq!(
                            recovered::TextSyntax::from_valid(*strict_data.parse_tree),
                            recovered_tree,
                            "from_valid mismatch ({dialect_name}, {entry:?}, {source:?})"
                        );

                        let mut direct_warnings = direct_ok.warnings;
                        add_generated_construct_warnings(
                            &converted_strict,
                            &tokens,
                            parse_options
                                .dialect
                                .features
                                .contains(&DialectFeature::Cbm),
                            &mut direct_warnings,
                        );
                        assert_eq!(
                            direct_warnings, strict_data.warnings,
                            "generated recovered parser emitted different warnings than strict ({dialect_name}, {entry:?}, {source:?})"
                        );
                    }
                    Err(_) => {
                        assert!(
                            direct_recovered.result.is_err(),
                            "generated recovered parser accepted strictly invalid input without consuming any directive ({dialect_name}, {entry:?}, {source:?})"
                        );
                        match recovery_attempt.result.into_data() {
                            data!(SyntaxRecoveryParse::Recovered { parse }) => {
                                let parse_data = parse.into_data();
                                assert!(
                                    !parse_data.errors.is_empty(),
                                    "recovered parse of invalid input must report diagnostics"
                                );
                                assert!(
                                    parse_data.parse_tree.recovery_error_slots() > 0,
                                    "recovered tree of invalid input must retain at least one error slot"
                                );
                            }
                            other => panic!(
                                "expected Recovered outcome on strictly invalid input ({dialect_name}, {entry:?}, {source:?}), got {other:?}"
                            ),
                        }
                    }
                }
            }
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn issue_1086_output_oracles_preserve_tokens_spans_and_error_links() {
    let events = |label: &'static str, source: &str| {
        let (prepared, tree) =
            prepare_and_parse_recovered(SyntaxParseEntry::Text, source, None, None);
        verify_all_traversals_and_stream_partition(label, &prepared, &tree);
        let mut flat = FlatRawVisitor::new("TextSyntax");
        recovered::TreeNode::visit_in_order(&tree, &mut flat);
        (prepared, flat.events.borrow().clone())
    };
    let diagnostics = |source: &str| {
        let words = segment_words_with_modifiers(source).expect("valid morphology");
        let attempt = crate::parse_syntax_entry_with_recovery_indexed(
            crate::SyntaxParseEntry::Text,
            &words,
            &jbotci_source::IndexedSource::borrowed(source),
            &ParseOptions::default(),
        );
        let data!(SyntaxRecoveryParse::Recovered { parse }) = attempt.result.into_data() else {
            panic!("{source:?} should recover with errors");
        };
        parse
            .errors
            .iter()
            .map(|error| match error {
                SyntaxError::Parse {
                    kind,
                    byte_start,
                    byte_end,
                    ..
                } => (*kind, *byte_start, *byte_end),
                other => panic!("unexpected public error: {other:?}"),
            })
            .collect::<Vec<_>>()
    };
    let consumed = |tokens: &[Token]| {
        tokens
            .iter()
            .cloned()
            .map(|token| new!(RawWalkEvent::ConsumedToken { token }))
            .collect::<Vec<_>>()
    };

    let (prepared, lo_events) = events("issue-1086-lo", "lo");
    assert_eq!(lo_events.len(), 2, "lo events: {lo_events:?}");
    assert_eq!(lo_events[0], consumed(&prepared)[0]);
    assert!(matches!(
        lo_events[1].as_data(),
        data!(RawWalkEvent::Missing { error_index: 0, expected })
            if expected == "descriptor_with_gadri_sumti"
    ));
    assert_eq!(
        diagnostics("lo"),
        [(crate::SyntaxErrorKind::IncompleteSumti, 2, 2)]
    );

    for (label, source, kind, end) in [
        (
            "issue-1086-lo-lo",
            "lo lo",
            crate::SyntaxErrorKind::IncompleteSumti,
            5,
        ),
        (
            "issue-1086-k2",
            "mi klama lo nu lo nu mi ku",
            crate::SyntaxErrorKind::UnexpectedCmavo,
            26,
        ),
        (
            "issue-1086-u2",
            "lo nu lo nu",
            crate::SyntaxErrorKind::IncompleteSelbri,
            11,
        ),
    ] {
        let (prepared, events) = events(label, source);
        assert_eq!(events.len(), 1, "{label}: one root trailing item");
        match events[0].as_data() {
            data!(RawWalkEvent::Skipped {
                error_index: 0,
                tokens
            }) => {
                assert_eq!(tokens.as_slice(), prepared.as_slice(), "{label}")
            }
            other => panic!("{label}: expected all tokens skipped, got {other:?}"),
        }
        let expected_end = if kind == crate::SyntaxErrorKind::UnexpectedCmavo {
            end - 2
        } else {
            end
        };
        assert_eq!(diagnostics(source), [(kind, expected_end, end)], "{label}");
    }

    let (k1_prepared, k1_events) = events("issue-1086-k1", "mi klama lo nu mi ku");
    // `ku` closes the description, so the only item stands for the missing predicate before it.
    let (k1_ku, k1_before) = k1_prepared.split_last().expect("K(1) has words");
    assert_eq!(k1_events.len(), k1_prepared.len() + 1);
    assert_eq!(k1_events[..k1_before.len()], consumed(k1_before));
    assert!(matches!(
        k1_events[k1_before.len()].as_data(),
        data!(RawWalkEvent::Missing { error_index: 0, .. })
    ));
    assert_eq!(
        k1_events[k1_before.len() + 1..],
        consumed(std::slice::from_ref(k1_ku))
    );
    assert_eq!(
        diagnostics("mi klama lo nu mi ku"),
        [(crate::SyntaxErrorKind::UnexpectedCmavo, 18, 20)]
    );

    let source = "mi ku i do ku i mi klama";
    let (repeated_prepared, repeated_events) = events("issue-1086-repeated-ku", source);
    let kept = [0, 2, 3, 5, 6, 7]
        .into_iter()
        .map(|index| repeated_prepared[index].clone())
        .collect::<Vec<_>>();
    assert_eq!(
        repeated_events
            .iter()
            .filter_map(|event| match event.as_data() {
                data!(RawWalkEvent::ConsumedToken { token }) => Some(token.clone()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        kept
    );
    let skipped = repeated_events
        .iter()
        .filter_map(|event| match event.as_data() {
            data!(RawWalkEvent::Skipped {
                error_index,
                tokens
            }) => Some((error_index, tokens.clone())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(skipped.len(), 2);
    assert_eq!(skipped[0].0, &0);
    assert_eq!(skipped[0].1.as_slice(), &repeated_prepared[1..2]);
    assert_eq!(skipped[1].0, &1);
    assert_eq!(skipped[1].1.as_slice(), &repeated_prepared[4..5]);
    assert_eq!(
        diagnostics(source),
        [
            (crate::SyntaxErrorKind::UnexpectedCmavo, 3, 5),
            (crate::SyntaxErrorKind::UnexpectedCmavo, 11, 13),
        ]
    );

    let (le_prepared, le_events) = events("issue-1086-le-ku-do", "le ku do");
    assert_eq!(
        le_events
            .iter()
            .filter_map(|event| match event.as_data() {
                data!(RawWalkEvent::ConsumedToken { token }) => Some(token.clone()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        consumed(&le_prepared)
            .into_iter()
            .filter_map(|event| match event.into_data() {
                data!(RawWalkEvent::ConsumedToken { token }) => Some(token),
                _ => None,
            })
            .collect::<Vec<_>>()
    );
    assert!(le_events.iter().any(|event| matches!(
        event.as_data(),
        data!(RawWalkEvent::Missing { error_index: 0, .. })
    )));
    assert_eq!(
        diagnostics("le ku do"),
        [(crate::SyntaxErrorKind::UnexpectedCmavo, 3, 5)]
    );

    let valid_source = "lo broda ".repeat(64);
    let work = with_parser_work_budget(
        crate::ParserWorkBudget {
            trials: Some(0),
            recovery_memo_stores: None,
            syntax_memo_stores: None,
        },
        || {
            let (prepared, recovered) =
                prepare_and_parse_recovered(SyntaxParseEntry::Text, &valid_source, None, None);
            let words = segment_words_with_modifiers(&valid_source).expect("valid morphology");
            let strict = crate::parse_syntax_tree(&words).expect("strict control parses");
            assert_eq!(
                recovered,
                recovered::TextSyntax::from_valid(strict.parse_tree.as_ref().clone())
            );
            verify_all_traversals_and_stream_partition(
                "issue-1086-valid-control",
                &prepared,
                &recovered,
            );
        },
    );
    assert_eq!(work.work.trials, 0);
}
