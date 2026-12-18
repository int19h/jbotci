//! Synthetic tree-model tests for `RecoveredField`, `RecoveryError`, `NodeTrailing`,
//! borrowed `FieldView` / `TrailingSlice` projections, conversions, paths, and Serde.

use crate::recovered::TreeNode as _;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};
use std::sync::Arc;

#[allow(unused_imports)]
use bityzba::{contract_trait, ensures, invariant, requires};
use jbotci_tree::pretty_debug::RawDebug;
use jbotci_tree::{
    Chain, FieldRef, NodeTrailing, PrettyDebug, RecoveredField, RecoveredFieldState, RecoveryError,
    RecoveryItemKind, RecoveryItemState, TreePathStep, TreeVisitor, tree_model,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vec1::vec1;

thread_local! {
    static ALLOCATIONS: Cell<Option<usize>> = const { Cell::new(None) };
}

#[invariant(true)]
struct CountingAllocator;

unsafe impl GlobalAlloc for CountingAllocator {
    #[requires(true)]
    #[ensures(true)]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATIONS.try_with(|count| {
            if let Some(value) = count.get() {
                count.set(Some(value + 1));
            }
        });
        unsafe { System.alloc(layout) }
    }

    #[requires(true)]
    #[ensures(true)]
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

#[invariant(::Skipped => !label.is_empty())]
#[invariant(::Missing => !expected.is_empty())]
#[derive(Debug, PrettyDebug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecoveryTreeItem {
    Skipped { label: String },
    Missing { expected: String },
}

#[contract_trait]
impl RecoveryItemState for RecoveryTreeItem {
    type JsonWord = ();

    #[requires(true)]
    #[ensures(true)]
    fn recovery_item_kind(&self) -> RecoveryItemKind {
        match self.as_data() {
            bityzba::data!(RecoveryTreeItem::Skipped { .. }) => RecoveryItemKind::Invalid,
            bityzba::data!(RecoveryTreeItem::Missing { .. }) => RecoveryItemKind::Missing,
        }
    }
}

#[requires(!label.is_empty())]
#[ensures(ret.recovery_item_kind() == RecoveryItemKind::Invalid)]
fn skipped(label: &str) -> RecoveryTreeItem {
    bityzba::new!(RecoveryTreeItem::Skipped {
        label: label.to_owned(),
    })
}

#[requires(!expected.is_empty())]
#[ensures(ret.recovery_item_kind() == RecoveryItemKind::Missing)]
fn missing(expected: &str) -> RecoveryTreeItem {
    bityzba::new!(RecoveryTreeItem::Missing {
        expected: expected.to_owned(),
    })
}

#[invariant(!self.0.is_empty())]
#[derive(Debug, PrettyDebug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Word(String);

impl Word {
    #[requires(!text.is_empty())]
    #[ensures(ret.as_str() == text)]
    pub fn parse(text: &str) -> Self {
        bityzba::new!(Word(text.to_owned()))
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn as_str(&self) -> &str {
        self.as_data().0.as_str()
    }
}

#[contract_trait]
impl RecoveredFieldState for Word {
    #[requires(true)]
    #[ensures(ret == 0)]
    fn recovery_error_slots(&self) -> usize {
        0
    }
}

#[invariant(true)]
#[derive(Debug, PrettyDebug, Clone, PartialEq, Eq)]
pub struct WithFreeModifiers<T, F = FreeModifierSyntax> {
    pub value: T,
    pub free_modifiers: Vec<F>,
}

impl<T: Serialize, F: Serialize> Serialize for WithFreeModifiers<T, F> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        jbotci_tree::serialize_recovered_with_free_modifiers(
            &self.value,
            &self.free_modifiers,
            serializer,
        )
    }
}

impl<'de, T: Deserialize<'de>, F: Deserialize<'de>> Deserialize<'de> for WithFreeModifiers<T, F> {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        jbotci_tree::deserialize_recovered_with_free_modifiers(deserializer).map(
            |(value, free_modifiers)| Self {
                value,
                free_modifiers,
            },
        )
    }
}

tree_model! {
    #![tree_with_free_modifiers]
    #![tree_recovered]
    #![tree_pretty_debug]
    #![tree_view]

    #[invariant(!tag.as_str().is_empty())]
    #[derive(Debug, Clone, PartialEq, Eq, Serialize)]
    pub struct FreeModifierSyntax {
        pub tag: Word,
    }

    #[invariant(true)]
    #[derive(Debug, Clone, PartialEq, Eq, Serialize)]
    pub struct QuoteBody {
        pub words: Vec<Arc<TermNode>>,
        pub pair: (Option<Word>, Word),
        pub shared_left: Arc<TermNode>,
        pub shared_right: Arc<TermNode>,
    }

    #[invariant(true)]
    #[derive(Debug, Clone, PartialEq, Eq, Serialize)]
    pub struct TermNode {
        pub word: Word,
    }

    #[invariant(true)]
    #[derive(Debug, Clone, PartialEq, Eq, Serialize)]
    pub struct TextQuote {
        pub lu: WithFreeModifiers<Word>,
        #[tree_child(primary)]
        pub text: Box<QuoteBody>,
        pub lihu: Option<WithFreeModifiers<Word>>,
    }

    #[invariant(true)]
    #[derive(Debug, Clone, PartialEq, Eq, Serialize)]
    pub struct ZiBeforeZi(#[tree_field_name = "zi"] pub WithFreeModifiers<Word>);

    #[invariant(true)]
    #[derive(Debug, Clone, PartialEq, Eq, Serialize)]
    pub struct UnnamedNewtype(pub Word);

    #[invariant(::Zi(_) => true)]
    #[invariant(::Quote(_) => true)]
    #[invariant(::Inlined => true)]
    #[derive(Debug, Clone, PartialEq, Eq, Serialize)]
    pub enum SampleChoice {
        Zi(ZiBeforeZi),
        Quote(Box<TextQuote>),
        Inlined {
            lead: Word,
            tail: Option<Word>,
        },
        Empty,
    }

    #[invariant(::Leaf(_) => true)]
    #[invariant(::Wrap(_) => true)]
    #[derive(Debug, Clone, PartialEq, Eq, Serialize)]
    pub enum DeepChain {
        Leaf(Word),
        Wrap(Box<DeepChain>),
    }
}

#[requires(!text.is_empty())]
#[ensures(true)]
fn recovered_wf_word(
    text: &str,
    modifiers: &[&str],
) -> recovered::WithFreeModifiers<recovered::Recovered<Word>> {
    recovered::WithFreeModifiers {
        value: recovered::Recovered::valid(Word::parse(text)),
        free_modifiers: modifiers
            .iter()
            .map(|tag| {
                recovered::Recovered::valid(recovered::FreeModifierSyntax {
                    tag: RecoveredField::clean(recovered::Recovered::valid(Word::parse(tag))),
                    trailing: NodeTrailing::empty(),
                })
            })
            .collect(),
    }
}

#[requires(true)]
#[ensures(true)]
fn item_tag(item: &RecoveryTreeItem) -> String {
    match item.as_data() {
        bityzba::data!(RecoveryTreeItem::Skipped { label }) => format!("err:skip:{label}"),
        bityzba::data!(RecoveryTreeItem::Missing { expected }) => format!("err:miss:{expected}"),
    }
}

#[invariant(true)]
#[derive(Default)]
struct FlatOrderVisitor {
    leaves: Vec<String>,
    absent_fields: Vec<String>,
    detailed_errors: Vec<String>,
}

impl<'tree> TreeVisitor<'tree> for FlatOrderVisitor {
    type Node = recovered::NodeRef<'tree>;
    type Atom = recovered::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn visit_absent_optional_field(&mut self, field: FieldRef) {
        self.absent_fields
            .push(field.name.unwrap_or("<unnamed>").to_owned());
        self.leaves
            .push(format!("absent:{}", field.name.unwrap_or("<unnamed>")));
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        match atom {
            recovered::AtomRef::Word(word) => self.leaves.push(format!("word:{}", word.as_str())),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error(
        &mut self,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        let encoded = serde_json::to_value(item).expect("serialize error item");
        let decoded: RecoveryTreeItem =
            serde_json::from_value(encoded).expect("round-trip test error item");
        let tag = item_tag(&decoded);
        self.detailed_errors.push(format!("slot:{tag}"));
        self.leaves.push(tag);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_field_prefix_error(
        &mut self,
        index: usize,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        let encoded = serde_json::to_value(item).expect("serialize prefix item");
        let decoded: RecoveryTreeItem =
            serde_json::from_value(encoded).expect("round-trip prefix item");
        let tag = item_tag(&decoded);
        self.detailed_errors.push(format!("prefix[{index}]:{tag}"));
        self.leaves.push(tag);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_node_trailing_error(
        &mut self,
        index: usize,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        let encoded = serde_json::to_value(item).expect("serialize trailing item");
        let decoded: RecoveryTreeItem =
            serde_json::from_value(encoded).expect("round-trip trailing item");
        let tag = item_tag(&decoded);
        self.detailed_errors
            .push(format!("trailing[{index}]:{tag}"));
        self.leaves.push(tag);
    }
}

#[invariant(true)]
struct BreakAtEvent {
    stop: &'static str,
    events: Vec<&'static str>,
}

impl BreakAtEvent {
    #[requires(true)]
    #[ensures(true)]
    fn record(&mut self, event: &'static str) {
        self.events.push(event);
    }
}

impl<'tree> TreeVisitor<'tree> for BreakAtEvent {
    type Node = recovered::NodeRef<'tree>;
    type Atom = recovered::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn visit_status(&self) -> std::ops::ControlFlow<(), ()> {
        if self.events.last() == Some(&self.stop) {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, _node: Self::Node) {
        self.record("enter_node");
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, _node: Self::Node) {
        self.record("exit_node");
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, _field: FieldRef) {
        self.record("enter_field");
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, _field: FieldRef) {
        self.record("exit_field");
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_absent_optional_field(&mut self, _field: FieldRef) {
        self.record("visit_absent_optional_field");
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence(&mut self) {
        self.record("enter_sequence");
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence_element(&mut self, _index: usize) {
        self.record("enter_sequence_element");
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_sequence_element(&mut self, _index: usize) {
        self.record("exit_sequence_element");
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_sequence(&mut self) {
        self.record("exit_sequence");
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_chain(&mut self) {
        self.record("enter_chain");
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_chain(&mut self) {
        self.record("exit_chain");
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, _atom: Self::Atom) {
        self.record("visit_atom");
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error(
        &mut self,
        _item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        self.record("visit_recovered_error");
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_field_prefix_error(
        &mut self,
        _index: usize,
        _item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        self.record("visit_field_prefix_error");
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_node_trailing_error(
        &mut self,
        _index: usize,
        _item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        self.record("visit_node_trailing_error");
    }
}

#[requires(true)]
#[ensures(true)]
fn break_test_quote() -> recovered::TextQuote {
    let shared = Arc::new(recovered::Recovered::valid(recovered::TermNode {
        word: RecoveredField::clean(recovered::Recovered::valid(Word::parse("shared"))),
        trailing: NodeTrailing::empty(),
    }));
    recovered::TextQuote {
        lu: RecoveredField::prefixed(
            vec1![RecoveryError::new(skipped("pre-lu"))],
            recovered_wf_word("lu", &[]),
        ),
        text: RecoveredField::clean(Box::new(recovered::Recovered::valid(
            recovered::QuoteBody {
                words: RecoveredField::clean(vec![
                    Arc::new(recovered::Recovered::valid(recovered::TermNode {
                        word: RecoveredField::clean(recovered::Recovered::valid(Word::parse("mi"))),
                        trailing: NodeTrailing::empty(),
                    })),
                    Arc::new(recovered::Recovered::error(missing("middle-term"))),
                ]),
                pair: RecoveredField::clean((
                    None,
                    recovered::Recovered::valid(Word::parse("pair-tail")),
                )),
                shared_left: RecoveredField::clean(Arc::clone(&shared)),
                shared_right: RecoveredField::clean(shared),
                trailing: NodeTrailing::empty(),
            },
        ))),
        lihu: RecoveredField::clean(None),
        trailing: NodeTrailing::from_errors(vec1![RecoveryError::new(skipped("tail"))]),
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn break_at_each_generated_event_kind_makes_that_event_last() {
    for stop in [
        "enter_node",
        "exit_node",
        "enter_field",
        "exit_field",
        "visit_absent_optional_field",
        "visit_field_prefix_error",
        "visit_node_trailing_error",
        "visit_recovered_error",
        "enter_sequence",
        "enter_sequence_element",
        "exit_sequence_element",
        "exit_sequence",
        "enter_chain",
        "exit_chain",
        "visit_atom",
    ] {
        let mut visitor = BreakAtEvent {
            stop,
            events: Vec::new(),
        };
        let status = if matches!(stop, "enter_chain" | "exit_chain") {
            Chain::new(
                recovered::Recovered::valid(Word::parse("first")),
                vec![recovered::Recovered::valid(Word::parse("second"))],
            )
            .try_visit_in_order(&mut visitor)
        } else {
            break_test_quote().try_visit_in_order(&mut visitor)
        };
        assert_eq!(
            status,
            std::ops::ControlFlow::Break(()),
            "{stop}: {:?}",
            visitor.events
        );
        assert_eq!(
            visitor.events.iter().position(|event| *event == stop),
            visitor.events.len().checked_sub(1),
            "{stop}: {:?}",
            visitor.events
        );
    }
}

#[invariant(true)]
#[derive(Default)]
struct DefaultForwardingVisitor {
    leaves: Vec<String>,
}

impl<'tree> TreeVisitor<'tree> for DefaultForwardingVisitor {
    type Node = recovered::NodeRef<'tree>;
    type Atom = recovered::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        match atom {
            recovered::AtomRef::Word(word) => self.leaves.push(format!("word:{}", word.as_str())),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error(
        &mut self,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        let encoded = serde_json::to_value(item).expect("serialize error item");
        let decoded: RecoveryTreeItem =
            serde_json::from_value(encoded).expect("round-trip test error item");
        self.leaves.push(item_tag(&decoded));
    }
}

#[invariant(true)]
#[derive(Default)]
struct RecursiveOrderWalker {
    leaves: RefCell<Vec<String>>,
}

impl<'tree> recovered::TreeWalker<'tree> for RecursiveOrderWalker {
    #[requires(true)]
    #[ensures(true)]
    fn walk_atom(&mut self, atom: recovered::AtomRef<'tree>) {
        match atom {
            recovered::AtomRef::Word(word) => self
                .leaves
                .borrow_mut()
                .push(format!("word:{}", word.as_str())),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_recovered_error(&mut self, item: &'tree RecoveryTreeItem) {
        self.leaves.borrow_mut().push(item_tag(item));
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn text_quote_synthetic_product_preserves_exact_order_across_all_descents() {
    let shared = Arc::new(recovered::Recovered::valid(recovered::TermNode {
        word: RecoveredField::clean(recovered::Recovered::valid(Word::parse("shared"))),
        trailing: NodeTrailing::empty(),
    }));
    let body = recovered::QuoteBody {
        words: RecoveredField::clean(vec![
            Arc::new(recovered::Recovered::valid(recovered::TermNode {
                word: RecoveredField::clean(recovered::Recovered::valid(Word::parse("mi"))),
                trailing: NodeTrailing::empty(),
            })),
            Arc::new(recovered::Recovered::error(missing("middle-term"))),
            Arc::new(recovered::Recovered::valid(recovered::TermNode {
                word: RecoveredField::clean(recovered::Recovered::valid(Word::parse("klama"))),
                trailing: NodeTrailing::empty(),
            })),
        ]),
        pair: RecoveredField::clean((None, recovered::Recovered::valid(Word::parse("pair-tail")))),
        shared_left: RecoveredField::clean(Arc::clone(&shared)),
        shared_right: RecoveredField::clean(shared),
        trailing: NodeTrailing::empty(),
    };
    let quote = recovered::TextQuote {
        lu: RecoveredField::prefixed(
            vec1![RecoveryError::new(skipped("pre-lu"))],
            recovered_wf_word("lu", &["ui", "cai"]),
        ),
        text: RecoveredField::prefixed(
            vec1![RecoveryError::new(skipped("after-lu-mods"))],
            Box::new(recovered::Recovered::valid(body)),
        ),
        lihu: RecoveredField::clean(Some(recovered_wf_word("li'u", &[]))),
        trailing: NodeTrailing::from_errors(vec1![RecoveryError::new(skipped("after-lihu"))]),
    };

    let expected_non_absent = vec![
        "err:skip:pre-lu",
        "word:lu",
        "word:ui",
        "word:cai",
        "err:skip:after-lu-mods",
        "word:mi",
        "err:miss:middle-term",
        "word:klama",
        "word:pair-tail",
        "word:shared",
        "word:shared",
        "word:li'u",
        "err:skip:after-lihu",
    ];

    let mut flat = FlatOrderVisitor::default();
    recovered::TreeNode::visit_in_order(&quote, &mut flat);
    assert!(flat.absent_fields.is_empty());
    assert_eq!(flat.leaves, expected_non_absent);
    assert_eq!(
        flat.detailed_errors,
        vec![
            "prefix[0]:err:skip:pre-lu",
            "prefix[0]:err:skip:after-lu-mods",
            "slot:err:miss:middle-term",
            "trailing[0]:err:skip:after-lihu",
        ]
    );

    let mut forwarding = DefaultForwardingVisitor::default();
    recovered::TreeNode::visit_in_order(&quote, &mut forwarding);
    assert_eq!(forwarding.leaves, expected_non_absent);

    let mut walker = RecursiveOrderWalker::default();
    recovered::TreeWalkable::walk_with(&quote, &mut walker);
    assert_eq!(walker.leaves.into_inner(), expected_non_absent);

    assert_eq!(quote.recovery_error_slots(), 4);
    assert_eq!(quote.missing_error_slots(), 1);
    assert_eq!(quote.invalid_error_slots(), 3);

    // Absent elidable terminator with a prefix visits the prefix before `visit_absent_optional_field`.
    let mut elided_quote = quote.clone();
    elided_quote.lihu = RecoveredField::prefixed(
        vec1![RecoveryError::new(skipped("before-elided-lihu"))],
        None,
    );
    let mut elided_flat = FlatOrderVisitor::default();
    recovered::TreeNode::visit_in_order(&elided_quote, &mut elided_flat);
    assert_eq!(elided_flat.absent_fields, vec!["lihu"]);
    assert_eq!(
        &elided_flat.leaves[elided_flat.leaves.len() - 3..],
        &[
            "err:skip:before-elided-lihu".to_owned(),
            "absent:lihu".to_owned(),
            "err:skip:after-lihu".to_owned(),
        ]
    );
}

#[invariant(true)]
struct ZeroAllocViewCounter {
    atoms: usize,
    errors: usize,
}

#[contract_trait]
impl<'tree> view::Walker<'tree> for ZeroAllocViewCounter {
    #[requires(true)]
    #[ensures(self.atoms == old(self.atoms) + 1)]
    fn walk_atom(&mut self, _atom: AtomRef<'tree>) {
        self.atoms += 1;
    }

    #[requires(true)]
    #[ensures(self.errors == old(self.errors) + 1)]
    fn walk_error(&mut self) {
        self.errors += 1;
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn borrowed_field_and_node_views_project_and_walk_with_zero_allocations() {
    use view::{AsView, Walkable};

    let shared = Arc::new(TermNode {
        word: Word::parse("shared"),
    });
    let strict_quote = TextQuote {
        lu: WithFreeModifiers {
            value: Word::parse("lu"),
            free_modifiers: vec![bityzba::new!(FreeModifierSyntax {
                tag: Word::parse("ui"),
            })],
        },
        text: Box::new(QuoteBody {
            words: vec![Arc::new(TermNode {
                word: Word::parse("broda"),
            })],
            pair: (None, Word::parse("tail")),
            shared_left: Arc::clone(&shared),
            shared_right: shared,
        }),
        lihu: None,
    };

    let mut recovered_quote = recovered::TextQuote::from_valid(strict_quote.clone());
    recovered_quote.lu = RecoveredField::prefixed(
        vec1![RecoveryError::new(skipped("pre-lu"))],
        recovered_quote.lu.into_payload(),
    );
    recovered_quote.lihu =
        RecoveredField::prefixed(vec1![RecoveryError::new(skipped("pre-lihu"))], None);
    recovered_quote
        .trailing
        .push(RecoveryError::new(skipped("post-quote")));

    let zi = recovered::ZiBeforeZi(
        RecoveredField::clean(recovered_wf_word("zi", &[])),
        NodeTrailing::from_errors(vec1![RecoveryError::new(skipped("ku'o"))]),
    );

    ALLOCATIONS.with(|count| count.set(Some(0)));

    let strict_ref = strict_quote.as_view().valid().expect("strict root");
    assert!(!strict_ref.has_errors());
    assert!(strict_ref.trailing().is_empty());
    let view::TextQuoteView {
        lu: strict_lu,
        text: strict_text,
        lihu: strict_lihu,
        trailing: strict_trailing,
    } = strict_ref.get();
    assert!(strict_lu.is_clean());
    assert_eq!(strict_lu.payload.value.valid().unwrap().as_str(), "lu");
    assert!(view::valid(strict_text).is_some());
    assert!(strict_lihu.is_clean() && strict_lihu.payload.is_none());
    assert!(strict_trailing.is_empty());

    let rec_ref = recovered_quote.as_view().valid().expect("recovered root");
    assert!(rec_ref.has_errors());
    assert_eq!(rec_ref.trailing().len(), 1);
    let view::TextQuoteView {
        lu: rec_lu,
        text: rec_text,
        lihu: rec_lihu,
        trailing: rec_trailing,
    } = rec_ref.get();
    assert!(rec_lu.has_prefix());
    assert!(rec_lu.clean_payload().is_none());
    assert_eq!(rec_lu.payload.value.valid().unwrap().as_str(), "lu");
    assert!(rec_text.valid().is_some());
    assert!(view::valid(rec_text).is_some());
    assert!(rec_lihu.has_prefix() && rec_lihu.payload.is_none());
    assert_eq!(rec_trailing.len(), 1);

    let zi_ref = zi.as_view().valid().expect("zi root");
    assert!(zi_ref.has_errors());
    assert_eq!(zi_ref.trailing().len(), 1);
    let view::ZiBeforeZiView(zi_field, zi_trailing) = zi_ref.get();
    assert!(zi_field.is_clean());
    assert_eq!(zi_field.payload.value.valid().unwrap().as_str(), "zi");
    assert_eq!(zi_trailing.len(), 1);

    let mut counter = ZeroAllocViewCounter {
        atoms: 0,
        errors: 0,
    };
    rec_ref.walk_with(&mut counter);
    assert_eq!(counter.atoms, 6);
    assert_eq!(counter.errors, 3);

    let mut zi_counter = ZeroAllocViewCounter {
        atoms: 0,
        errors: 0,
    };
    zi_ref.walk_with(&mut zi_counter);
    assert_eq!(zi_counter.atoms, 1);
    assert_eq!(zi_counter.errors, 1);

    let allocations = ALLOCATIONS.with(|count| count.replace(None)).unwrap();
    assert_eq!(allocations, 0);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn conversions_and_paths_report_exact_owners_and_round_trip_modifiers() {
    use recovered::TreeNode as _;

    let shared = Arc::new(TermNode {
        word: Word::parse("shared"),
    });
    let strict_quote = TextQuote {
        lu: WithFreeModifiers {
            value: Word::parse("lu"),
            free_modifiers: vec![bityzba::new!(FreeModifierSyntax {
                tag: Word::parse("ui"),
            })],
        },
        text: Box::new(QuoteBody {
            words: vec![Arc::new(TermNode {
                word: Word::parse("mi"),
            })],
            pair: (Some(Word::parse("first")), Word::parse("second")),
            shared_left: Arc::clone(&shared),
            shared_right: shared,
        }),
        lihu: Some(WithFreeModifiers {
            value: Word::parse("li'u"),
            free_modifiers: Vec::new(),
        }),
    };

    let clean_recovered = recovered::TextQuote::from_valid(strict_quote.clone());
    assert_eq!(clean_recovered.recovery_error_slots(), 0);
    assert_eq!(
        clean_recovered.clone().try_into_valid(),
        Ok(strict_quote.clone())
    );

    // Path lookup through `RecoveredField`, `WithFreeModifiers` (synthetic `free_modifiers`),
    // `Box`, `Vec`, and twice-visited shared `Arc` child.
    let recovered::Recovered::Valid(lu_mod) = &clean_recovered.lu.payload().free_modifiers[0]
    else {
        panic!("expected valid free modifier");
    };
    let lu_mod_ref = recovered::NodeRef::FreeModifierSyntax(lu_mod);
    let lu_mod_path = clean_recovered
        .path_to_node(lu_mod_ref)
        .expect("modifier path");
    assert_eq!(lu_mod_path.to_string(), "lu.free_modifiers[0]");
    assert_eq!(clean_recovered.node_at_path(&lu_mod_path), Some(lu_mod_ref));

    let recovered::Recovered::Valid(body_box) = clean_recovered.text.payload().as_ref() else {
        panic!("expected valid body");
    };
    let recovered::Recovered::Valid(shared_node) = body_box.shared_left.payload().as_ref() else {
        panic!("expected valid shared child");
    };
    let shared_ref = recovered::NodeRef::TermNode(shared_node);
    let shared_path = clean_recovered
        .path_to_node(shared_ref)
        .expect("first occurrence of shared Arc child");
    assert_eq!(shared_path.to_string(), "text.shared_left");
    assert_eq!(clean_recovered.node_at_path(&shared_path), Some(shared_ref));

    // First-error path reporting: field prefix vs inner slot vs node trailing.
    let mut with_prefix = clean_recovered.clone();
    with_prefix.lihu = RecoveredField::prefixed(
        vec1![RecoveryError::new(skipped("ku'o"))],
        with_prefix.lihu.into_payload(),
    );
    with_prefix
        .trailing
        .push(RecoveryError::new(skipped("after-quote")));
    let err = with_prefix.try_into_valid().unwrap_err();
    assert_eq!(err.item, skipped("ku'o"));
    assert_eq!(
        err.path.steps(),
        &[
            TreePathStep::field(Some("lihu"), 2),
            TreePathStep::field_prefix(0),
        ]
    );
    assert_eq!(err.path.to_string(), "lihu<prefix:0>");

    let mut with_trailing = clean_recovered;
    with_trailing
        .trailing
        .push(RecoveryError::new(skipped("after-quote")));
    let err = with_trailing.try_into_valid().unwrap_err();
    assert_eq!(err.item, skipped("after-quote"));
    assert_eq!(err.path.steps(), &[TreePathStep::node_trailing(0)]);
    assert_eq!(err.path.to_string(), "<trailing:0>");

    // Newtype and inlined enum-variant conversions.
    let strict_choice = SampleChoice::Inlined {
        lead: Word::parse("lead"),
        tail: None,
    };
    let mut rec_choice = recovered::SampleChoice::from_valid(strict_choice.clone());
    assert_eq!(rec_choice.clone().try_into_valid(), Ok(strict_choice));
    if let recovered::SampleChoice::Inlined { trailing, .. } = &mut rec_choice {
        trailing.push(RecoveryError::new(missing("tail-guard")));
    }
    let choice_err = rec_choice.try_into_valid().unwrap_err();
    assert_eq!(choice_err.item, missing("tail-guard"));
    assert_eq!(choice_err.path.steps(), &[TreePathStep::node_trailing(0)]);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn serde_and_pretty_debug_preserve_strict_clean_shape_and_round_trip_deep_and_damaged_trees() {
    let shared = Arc::new(TermNode {
        word: Word::parse("shared"),
    });
    let strict_quote = TextQuote {
        lu: WithFreeModifiers {
            value: Word::parse("lu"),
            free_modifiers: vec![bityzba::new!(FreeModifierSyntax {
                tag: Word::parse("ui"),
            })],
        },
        text: Box::new(QuoteBody {
            words: vec![Arc::new(TermNode {
                word: Word::parse("mi"),
            })],
            pair: (None, Word::parse("second")),
            shared_left: Arc::clone(&shared),
            shared_right: shared,
        }),
        lihu: Some(WithFreeModifiers {
            value: Word::parse("li'u"),
            free_modifiers: Vec::new(),
        }),
    };

    let clean_recovered = recovered::TextQuote::from_valid(strict_quote.clone());
    assert_eq!(
        serde_json::to_value(&clean_recovered).unwrap(),
        serde_json::to_value(&strict_quote).unwrap(),
        "clean recovered tree must serialize identically to strict tree"
    );

    let strict_zi = SampleChoice::Zi(ZiBeforeZi(WithFreeModifiers {
        value: Word::parse("zi"),
        free_modifiers: Vec::new(),
    }));
    let clean_zi = recovered::SampleChoice::from_valid(strict_zi.clone());
    assert_eq!(
        serde_json::to_value(&clean_zi).unwrap(),
        json!({ "Zi": "zi" }),
        "clean newtype with clean WithFreeModifiers stays transparent"
    );
    assert_eq!(
        serde_json::to_value(&clean_zi).unwrap(),
        serde_json::to_value(&strict_zi).unwrap()
    );

    // Newtype with trailing items exposes its stored field name and trailing list last.
    let damaged_zi =
        recovered::SampleChoice::Zi(recovered::Recovered::valid(recovered::ZiBeforeZi(
            RecoveredField::clean(recovered_wf_word("zi", &[])),
            NodeTrailing::from_errors(vec1![RecoveryError::new(skipped("ku'o"))]),
        )));
    let damaged_zi_json = serde_json::to_string(&damaged_zi).unwrap();
    assert_eq!(
        damaged_zi_json,
        r#"{"Zi":{"zi":"zi","trailing":[{"Error":{"Skipped":{"label":"ku'o"}}}]}}"#
    );
    let decoded_zi: recovered::SampleChoice = serde_json::from_str(&damaged_zi_json).unwrap();
    assert_eq!(decoded_zi, damaged_zi);

    // Unnamed newtype without `#[tree_field_name]` defaults to `"value"` + `"trailing"`.
    let unnamed = recovered::UnnamedNewtype(
        RecoveredField::prefixed(
            vec1![RecoveryError::new(skipped("pre"))],
            recovered::Recovered::valid(Word::parse("zo")),
        ),
        NodeTrailing::from_errors(vec1![RecoveryError::new(skipped("post"))]),
    );
    let unnamed_json = serde_json::to_string(&unnamed).unwrap();
    assert_eq!(
        unnamed_json,
        r#"{"value":{"prefix":[{"Error":{"Skipped":{"label":"pre"}}}],"value":"zo"},"trailing":[{"Error":{"Skipped":{"label":"post"}}}]}"#
    );
    let decoded_unnamed: recovered::UnnamedNewtype = serde_json::from_str(&unnamed_json).unwrap();
    assert_eq!(decoded_unnamed, unnamed);

    // Prefixed absence (`value: null`), prefixed empty sequence (`value: []`), replacement slot
    // (`{"Error": ...}`), and trailing emitted last on named struct.
    let mut damaged_quote = clean_recovered;
    let recovered::Recovered::Valid(mut body) = *damaged_quote.text.into_payload() else {
        panic!("valid body");
    };
    body.words = RecoveredField::prefixed(vec1![RecoveryError::new(skipped("toi"))], Vec::new());
    body.shared_right =
        RecoveredField::clean(Arc::new(recovered::Recovered::error(missing("term"))));
    damaged_quote.text = RecoveredField::clean(Box::new(recovered::Recovered::valid_boxed(body)));
    damaged_quote.lihu = RecoveredField::prefixed(vec1![RecoveryError::new(skipped("ku'o"))], None);
    damaged_quote
        .trailing
        .push(RecoveryError::new(skipped("tail")));

    let damaged_quote_text = serde_json::to_string(&damaged_quote).unwrap();
    assert!(
        damaged_quote_text.ends_with(r#","trailing":[{"Error":{"Skipped":{"label":"tail"}}}]}"#),
        "trailing field must serialize last: {damaged_quote_text}"
    );
    let damaged_quote_val: Value = serde_json::from_str(&damaged_quote_text).unwrap();
    assert_eq!(
        damaged_quote_val["lihu"],
        json!({
            "prefix": [{ "Error": { "Skipped": { "label": "ku'o" } } }],
            "value": null
        })
    );
    assert_eq!(
        damaged_quote_val["text"]["words"],
        json!({
            "prefix": [{ "Error": { "Skipped": { "label": "toi" } } }],
            "value": []
        })
    );
    assert_eq!(
        damaged_quote_val["text"]["shared_right"],
        json!({ "Error": { "Missing": { "expected": "term" } } })
    );
    let round_tripped_quote: recovered::TextQuote =
        serde_json::from_str(&damaged_quote_text).unwrap();
    assert_eq!(round_tripped_quote, damaged_quote);

    // PrettyDebug matches native `{:#?}` byte-for-byte.
    let mut pretty = String::new();
    RawDebug(&damaged_quote).write(&mut pretty).unwrap();
    assert_eq!(pretty, format!("{damaged_quote:#?}"));

    // Deep 1024-level recovered tree round-trips cleanly through `with_tree_stack` streaming serde.
    let mut deep = DeepChain::Leaf(Word::parse("bottom"));
    for _ in 0..1024 {
        deep = DeepChain::Wrap(Box::new(deep));
    }
    let rec_deep = recovered::DeepChain::from_valid(deep);
    let deep_json = serde_json::to_string(&rec_deep).unwrap();
    let mut de = serde_json::Deserializer::from_str(&deep_json);
    de.disable_recursion_limit();
    let decoded_deep = recovered::DeepChain::deserialize(&mut de).unwrap();
    assert_eq!(decoded_deep, rec_deep);

    // Without `Recovered::Prefix`, all four `RecoveredField<Recovered<T, E>, E>` states
    // (`Clean(Valid)`, `Clean(Error)`, `Prefixed(Valid)`, `Prefixed(Error)`) serialize and
    // deserialize unambiguously with no wire-shape collision (#1287, #1244).
    type SlotField = recovered::RecoveredField<recovered::Recovered<Word>>;
    let states: [SlotField; 4] = [
        RecoveredField::clean(recovered::Recovered::valid(Word::parse("mi"))),
        RecoveredField::clean(recovered::Recovered::error(missing("word"))),
        RecoveredField::prefixed(
            vec1![RecoveryError::new(skipped("toi"))],
            recovered::Recovered::valid(Word::parse("klama")),
        ),
        RecoveredField::prefixed(
            vec1![RecoveryError::new(skipped("ku'o"))],
            recovered::Recovered::error(missing("sumti")),
        ),
    ];
    for state in &states {
        let encoded = serde_json::to_string(state).unwrap();
        let decoded: SlotField = serde_json::from_str(&encoded).unwrap();
        assert_eq!(&decoded, state, "round-trip failed for {encoded}");
    }
}
