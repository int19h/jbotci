//! Independent grammar trace and schema lookup for tree, blocks, and JSON order audits.

use std::cell::{Cell, RefCell};
use std::num::NonZeroU32;

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use jbotci_morphology::{
    Cmavo, Phonemes, Verbatim, Word, WordLike, WordLikeData, segment_words_with_modifiers,
};
use jbotci_syntax::generated_model::{
    GENERATED_MODEL_FIELD_SCHEMAS, GeneratedModelConstructorSchema, GeneratedModelFieldSchema,
    TextSyntax as StrictTextSyntax, TreeNode as StrictSyntaxTreeNode, recovered,
};
use jbotci_syntax::{
    RecoveredSyntaxParse, SyntaxError, SyntaxRecoveryItem, Token, WithIndicators,
    WithIndicatorsData, elidable_terminator_for_field,
};
use jbotci_tree::{FieldRef, RecoveryItemState, RecoveryProjection, TreeVisitor};

/// Schema descriptor for one field of a lexical node rendered by tree output.
#[invariant(field_name.is_none_or(|name| !name.is_empty()))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LexicalFieldSchema {
    pub field_index: usize,
    pub field_name: Option<&'static str>,
    pub primary: bool,
    pub is_sequence: bool,
}

/// Schema descriptor for one lexical constructor rendered by tree output.
#[invariant(!constructor.is_empty() && !fields.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexicalConstructorSchema {
    pub constructor: &'static str,
    pub fields: Vec<LexicalFieldSchema>,
}

#[requires(field_name.is_none_or(|name| !name.is_empty()))]
#[ensures(ret.field_index == field_index)]
fn lex_field(
    field_index: usize,
    field_name: Option<&'static str>,
    primary: bool,
    is_sequence: bool,
) -> LexicalFieldSchema {
    new!(LexicalFieldSchema {
        field_index,
        field_name,
        primary,
        is_sequence,
    })
}

/// The phonemes that `cmavo` has as a typed word. The order oracles read the
/// word with the ordinary segmentation, so that they do not depend on the
/// table that the writers use for a supplied word.
#[requires(true)]
#[ensures(Cmavo::from_text(ret.as_str()) == Some(cmavo))]
pub(super) fn typed_cmavo_phonemes(cmavo: Cmavo) -> Phonemes {
    let words =
        segment_words_with_modifiers(cmavo.canonical_text()).expect("a cmavo is a valid word");
    let [word] = words.as_slice() else {
        panic!("the cmavo {cmavo} is one word");
    };
    word.bare_word()
        .expect("a cmavo is a plain word")
        .phonemes()
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
pub fn find_lexical_schema(constructor: &str) -> Option<LexicalConstructorSchema> {
    let (ctor, fields): (&'static str, Vec<LexicalFieldSchema>) = match constructor {
        "Emphasized" => (
            "Emphasized",
            vec![
                lex_field(0, Some("bahe"), false, false),
                lex_field(1, Some("extra_bahe"), false, true),
                lex_field(2, None, true, false),
            ],
        ),
        "WithIndicator" => (
            "WithIndicator",
            vec![
                lex_field(0, None, true, false),
                lex_field(1, Some("indicator"), false, false),
                lex_field(2, Some("nai"), false, false),
            ],
        ),
        "PlainWord" => ("PlainWord", vec![lex_field(0, None, true, false)]),
        "QuotedWord" => (
            "QuotedWord",
            vec![
                lex_field(0, Some("zo"), false, false),
                lex_field(1, Some("word"), true, false),
            ],
        ),
        "SelmahoQuotedWord" => (
            "SelmahoQuotedWord",
            vec![
                lex_field(0, Some("mahoi"), false, false),
                lex_field(1, Some("word"), true, false),
            ],
        ),
        "DelimitedNonLojbanQuote" => (
            "DelimitedNonLojbanQuote",
            vec![
                lex_field(0, Some("zoi"), false, false),
                lex_field(1, Some("opening_delimiter"), false, false),
                lex_field(2, Some("quoted_text"), false, false),
                lex_field(3, Some("closing_delimiter"), false, false),
            ],
        ),
        "QuotedWords" => (
            "QuotedWords",
            vec![
                lex_field(0, Some("lohu"), false, false),
                lex_field(1, Some("quoted_words"), true, true),
                lex_field(2, Some("lehu"), false, false),
            ],
        ),
        "ReplacementQuote" => (
            "ReplacementQuote",
            vec![
                lex_field(0, Some("runs"), true, true),
                lex_field(1, Some("lehai"), false, false),
            ],
        ),
        "ReplacementQuoteRun" => (
            "ReplacementQuoteRun",
            vec![
                lex_field(0, Some("marker"), false, false),
                lex_field(1, Some("words"), true, true),
            ],
        ),
        "ReplacementQuoteWord" => (
            "ReplacementQuoteWord",
            vec![lex_field(0, Some("word"), true, false)],
        ),
        "DelimitedWordQuote" => (
            "DelimitedWordQuote",
            vec![
                lex_field(0, Some("marker"), false, false),
                lex_field(1, Some("quoted_text"), true, false),
            ],
        ),
        "LerfuWord" => (
            "LerfuWord",
            vec![
                lex_field(0, Some("base"), true, false),
                lex_field(1, Some("bu"), false, false),
            ],
        ),
        "ZeiCompound" => (
            "ZeiCompound",
            vec![
                lex_field(0, Some("left"), false, false),
                lex_field(1, Some("zei"), false, false),
                lex_field(2, Some("right"), true, false),
            ],
        ),
        _ => return None,
    };
    Some(new!(LexicalConstructorSchema {
        constructor: ctor,
        fields,
    }))
}

/// Look up the generated syntax constructor schema from a `NodeRef::constructor_name()`.
#[requires(!raw_constructor.is_empty())]
#[ensures(true)]
pub fn find_syntax_schema(
    raw_constructor: &str,
) -> Option<&'static GeneratedModelConstructorSchema> {
    if let Some(struct_ctor) = raw_constructor.strip_suffix("Syntax") {
        GENERATED_MODEL_FIELD_SCHEMAS
            .iter()
            .find(|schema| schema.enum_constructor.is_none() && schema.constructor == struct_ctor)
    } else {
        GENERATED_MODEL_FIELD_SCHEMAS.iter().find(|schema| {
            schema.enum_constructor.is_some() && schema.constructor == raw_constructor
        })
    }
}

/// Look up all syntax constructor schemas that can produce `display_constructor` in rendered
/// pretty-tree text (accounting for `TextBody -> Text` and `generated_syntax_constructor_name`
/// display aliases).
#[requires(!display_constructor.is_empty())]
#[ensures(true)]
pub fn find_syntax_schemas_by_display_name(
    display_constructor: &str,
) -> Vec<&'static GeneratedModelConstructorSchema> {
    GENERATED_MODEL_FIELD_SCHEMAS
        .iter()
        .filter(|schema| display_name_for_schema(schema) == display_constructor)
        .collect()
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn display_name_for_schema(schema: &GeneratedModelConstructorSchema) -> &'static str {
    let base = super::super::generated_syntax_constructor_name(schema.constructor);
    let stripped = super::super::syntax_constructor_name(base);
    if stripped == "TextBody" {
        "Text"
    } else {
        stripped
    }
}

#[requires(true)]
#[ensures(true)]
pub fn syntax_schema_has_single_primary(schema: &GeneratedModelConstructorSchema) -> bool {
    schema.fields.iter().filter(|field| field.primary).count() == 1
}

#[requires(true)]
#[ensures(true)]
pub fn find_syntax_field_by_index(
    schema: &'static GeneratedModelConstructorSchema,
    field_index: usize,
) -> Option<&'static GeneratedModelFieldSchema> {
    schema
        .fields
        .iter()
        .find(|field| field.model_index == field_index)
}

/// 1-based node occurrence handle in [`IndependentGrammarTrace`].
#[invariant(raw.get() > 0)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TraceNodeId {
    pub raw: NonZeroU32,
}

impl TraceNodeId {
    #[requires(index < u32::MAX as usize)]
    #[ensures(ret.index() == index)]
    pub fn from_index(index: usize) -> Self {
        let raw = NonZeroU32::new((index as u32) + 1).expect("checked < u32::MAX");
        new!(TraceNodeId { raw })
    }

    #[requires(true)]
    #[ensures(ret == (self.raw.get() as usize) - 1)]
    pub fn index(self) -> usize {
        (self.raw.get() as usize) - 1
    }
}

/// Position of a leaf or child node within its owning syntax node.
#[invariant(::FieldPrefix => field_name.is_none_or(|name| !name.is_empty()))]
#[invariant(::FieldPayload => field_name.is_none_or(|name| !name.is_empty()))]
#[invariant(::FieldElided => field_name.is_none_or(|name| !name.is_empty()))]
#[invariant(::FreeModifiers => field_name.is_none_or(|name| !name.is_empty()))]
#[invariant(::NodeTrailing => *trailing_index < (u32::MAX as usize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraceOwnerPosition {
    FieldPrefix {
        owner_node: TraceNodeId,
        field_index: usize,
        field_name: Option<&'static str>,
        prefix_index: usize,
    },
    FieldPayload {
        owner_node: TraceNodeId,
        field_index: usize,
        field_name: Option<&'static str>,
        sequence_index: Option<usize>,
    },
    FieldElided {
        owner_node: TraceNodeId,
        field_index: usize,
        field_name: Option<&'static str>,
    },
    FreeModifiers {
        owner_node: TraceNodeId,
        field_index: usize,
        field_name: Option<&'static str>,
        sequence_index: Option<usize>,
        modifier_index: usize,
    },
    NodeTrailing {
        owner_node: TraceNodeId,
        trailing_index: usize,
    },
}

impl TraceOwnerPosition {
    #[requires(true)]
    #[ensures(true)]
    pub fn owner_node(&self) -> TraceNodeId {
        match self.as_data() {
            data!(TraceOwnerPosition::FieldPrefix { owner_node, .. })
            | data!(TraceOwnerPosition::FieldPayload { owner_node, .. })
            | data!(TraceOwnerPosition::FieldElided { owner_node, .. })
            | data!(TraceOwnerPosition::FreeModifiers { owner_node, .. })
            | data!(TraceOwnerPosition::NodeTrailing { owner_node, .. }) => *owner_node,
        }
    }
}

/// One syntax node occurrence in [`IndependentGrammarTrace`].
#[invariant(!raw_constructor.is_empty() && (parent.is_some() == enclosing_position.is_some()))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceNodeRecord {
    pub id: TraceNodeId,
    pub parent: Option<TraceNodeId>,
    pub enclosing_position: Option<TraceOwnerPosition>,
    pub raw_constructor: &'static str,
}

/// Intrinsic leaf payload in [`IndependentGrammarTrace`].
#[invariant(::Word => !word_constructor.is_empty() && !canonical_phonemes.is_empty() && byte_span.0 <= byte_span.1 && char_span.0 <= char_span.1)]
#[invariant(::Verbatim => byte_span.0 <= byte_span.1 && char_span.0 <= char_span.1)]
#[invariant(::Elided => !canonical_phonemes.is_empty())]
#[invariant(::Error => byte_span.0 <= byte_span.1 && char_span.0 <= char_span.1)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TraceLeafKind {
    Word {
        token_index_in_trace: usize,
        compound_part_index: usize,
        word_ptr: usize,
        word_constructor: &'static str,
        canonical_phonemes: String,
        rendered_phonemes: String,
        byte_span: (usize, usize),
        char_span: (usize, usize),
    },
    Verbatim {
        token_index_in_trace: usize,
        compound_part_index: usize,
        verbatim_ptr: usize,
        trimmed_text: String,
        byte_span: (usize, usize),
        char_span: (usize, usize),
    },
    Elided {
        cmavo: Cmavo,
        canonical_phonemes: String,
        rendered_phonemes: String,
    },
    Error {
        error_index: usize,
        is_missing: bool,
        displayed_by_projection: bool,
        text: String,
        byte_span: (usize, usize),
        char_span: (usize, usize),
    },
}

/// One leaf occurrence in [`IndependentGrammarTrace`].
#[invariant(!owner_raw_constructor.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceLeafRecord {
    pub owner_raw_constructor: &'static str,
    pub position: TraceOwnerPosition,
    pub kind: TraceLeafKind,
}

/// Independent grammar trace built directly from the syntax AST and cross-checked against
/// the default generated recursive walker (`recovered::TreeWalker`).
#[invariant(!nodes.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndependentGrammarTrace {
    pub nodes: Vec<TraceNodeRecord>,
    pub leaves: Vec<TraceLeafRecord>,
    pub has_recovery_errors: bool,
}

impl IndependentGrammarTrace {
    /// Build and cross-check an independent grammar trace from a recovered parse.
    #[requires(
        options.orthography == jbotci_orthography::LojbanOrthography::Latin,
        "the oracle writes Latin leaf text, so it checks only Latin trees"
    )]
    #[ensures(ret.as_ref().is_ok_and(|trace| !trace.nodes.is_empty()) || ret.is_err())]
    pub fn build_recovered(
        recovered: &RecoveredSyntaxParse,
        source: &str,
        options: crate::TreeRenderOptions,
    ) -> Result<Self, String> {
        let mut builder = IndependentTraceVisitor::new(source, options, Some(&recovered.errors));
        recovered::TreeNode::visit_in_order(recovered.parse_tree.as_ref(), &mut builder);
        let builder = builder.into_data();
        if let Some(err) = builder.schema_error.into_inner() {
            return Err(err);
        }
        let frames = builder.frames.into_inner();
        if !frames.is_empty() {
            return Err(format!(
                "unbalanced trace visitor stack at end of walk: {} open frames",
                frames.len()
            ));
        }

        // Cross-check consumed tokens and recovery errors against default generated recursive walker.
        let mut walker = IndependentRecursiveCheckWalker::new();
        recovered::TreeWalkable::walk_with(recovered.parse_tree.as_ref(), &mut walker);
        let raw_checks = builder.raw_walk_checks.into_inner();
        let walker_events = walker.into_data().events.into_inner();
        if raw_checks != walker_events {
            return Err(format!(
                "TreeVisitor and default recovered::TreeWalker disagreed on raw token/error sequence ({} vs {} events)",
                raw_checks.len(),
                walker_events.len()
            ));
        }

        let nodes = builder.nodes.into_inner();
        if nodes.is_empty() {
            return Err("independent grammar trace recorded zero syntax nodes".to_owned());
        }
        Ok(new!(IndependentGrammarTrace {
            nodes,
            leaves: builder.leaves.into_inner(),
            has_recovery_errors: !recovered.errors.is_empty(),
        }))
    }

    /// Build an independent grammar trace from a strict syntax tree.
    #[requires(
        options.orthography == jbotci_orthography::LojbanOrthography::Latin,
        "the oracle writes Latin leaf text, so it checks only Latin trees"
    )]
    #[ensures(ret.as_ref().is_ok_and(|trace| !trace.nodes.is_empty() && !trace.has_recovery_errors) || ret.is_err())]
    pub fn build_strict(
        strict: &StrictTextSyntax,
        source: &str,
        options: crate::TreeRenderOptions,
    ) -> Result<Self, String> {
        let mut adaptor = new!(StrictTraceVisitorAdaptor {
            max_nodes: u32::MAX as usize,
            inner: IndependentTraceVisitor::new(source, options, None),
        });
        StrictSyntaxTreeNode::visit_in_order(strict, &mut adaptor);
        let builder = adaptor.into_data().inner.into_data();
        if let Some(err) = builder.schema_error.into_inner() {
            return Err(err);
        }
        let frames = builder.frames.into_inner();
        if !frames.is_empty() {
            return Err(format!(
                "unbalanced strict trace visitor stack: {} open frames",
                frames.len()
            ));
        }
        let nodes = builder.nodes.into_inner();
        if nodes.is_empty() {
            return Err("strict independent grammar trace recorded zero syntax nodes".to_owned());
        }
        Ok(new!(IndependentGrammarTrace {
            nodes,
            leaves: builder.leaves.into_inner(),
            has_recovery_errors: false,
        }))
    }

    /// Project the visible leaf sequence for a given `show_elided` mode, honoring
    /// `RecoveryProjection` coalescing and strict leading-spanless elision omission.
    #[requires(true)]
    #[ensures(true)]
    pub fn visible_tree_leaves(&self, show_elided: bool) -> Vec<&TraceLeafRecord> {
        let mut out = Vec::new();
        let mut has_prior_position = false;
        for leaf in &self.leaves {
            match leaf.kind.as_data() {
                data!(TraceLeafKind::Word { .. }) | data!(TraceLeafKind::Verbatim { .. }) => {
                    has_prior_position = true;
                    out.push(leaf);
                }
                data!(TraceLeafKind::Error {
                    displayed_by_projection,
                    ..
                }) => {
                    if *displayed_by_projection {
                        has_prior_position = true;
                        out.push(leaf);
                    }
                }
                data!(TraceLeafKind::Elided { .. }) => {
                    if !show_elided {
                        continue;
                    }
                    if !self.has_recovery_errors && !has_prior_position {
                        continue;
                    }
                    out.push(leaf);
                }
            }
        }
        out
    }
}

#[invariant(::Token => *token_ptr != 0)]
#[invariant(::Error => *error_index < (u32::MAX as usize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RawCheckEvent {
    Token {
        token_ptr: usize,
        byte_start: usize,
        byte_end: usize,
    },
    Error {
        error_index: usize,
        is_missing: bool,
    },
}

#[invariant(*max_events > 0)]
struct IndependentRecursiveCheckWalker {
    max_events: usize,
    events: RefCell<Vec<RawCheckEvent>>,
}

impl IndependentRecursiveCheckWalker {
    #[requires(true)]
    #[ensures(ret.events.borrow().is_empty())]
    fn new() -> Self {
        new!(IndependentRecursiveCheckWalker {
            max_events: u32::MAX as usize,
            events: RefCell::new(Vec::new()),
        })
    }
}

impl<'tree> recovered::TreeWalker<'tree> for IndependentRecursiveCheckWalker {
    #[requires(true)]
    #[ensures(true)]
    fn walk_atom(&mut self, atom: recovered::AtomRef<'tree>) {
        let _ = self.max_events;
        let recovered::AtomRef::Token(token) = atom;
        let (byte_start, byte_end) = token_byte_hull(token);
        self.events.borrow_mut().push(new!(RawCheckEvent::Token {
            token_ptr: std::ptr::from_ref(token) as usize,
            byte_start,
            byte_end,
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_recovered_error(&mut self, item: &'tree SyntaxRecoveryItem) {
        self.events.borrow_mut().push(new!(RawCheckEvent::Error {
            error_index: item.recovery_error_index().unwrap_or(0),
            is_missing: item.is_unconsumed_missing_error(),
        }));
    }
}

#[invariant(::Node => !raw_constructor.is_empty())]
#[invariant(::Field => field.name.is_none_or(|name| !name.is_empty()))]
#[invariant(::Sequence => *next_index < (u32::MAX as usize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TraceVisitFrame {
    Node {
        id: TraceNodeId,
        raw_constructor: &'static str,
        next_expected_field_index: usize,
    },
    Field {
        field: FieldRef,
        is_free_modifiers: bool,
    },
    Sequence {
        next_index: usize,
    },
}

#[invariant(::FieldPrefix => *prefix_index < (u32::MAX as usize))]
#[invariant(::NodeTrailing => *trailing_index < (u32::MAX as usize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TracePendingError {
    FieldPrefix { prefix_index: usize },
    NodeTrailing { trailing_index: usize },
}

#[invariant(*max_nodes > 0)]
struct IndependentTraceVisitor<'a> {
    max_nodes: usize,
    source: &'a str,
    options: crate::TreeRenderOptions,
    errors: Option<&'a [SyntaxError]>,
    frames: RefCell<Vec<TraceVisitFrame>>,
    nodes: RefCell<Vec<TraceNodeRecord>>,
    leaves: RefCell<Vec<TraceLeafRecord>>,
    raw_walk_checks: RefCell<Vec<RawCheckEvent>>,
    next_token_index: Cell<usize>,
    pending_error: Cell<Option<TracePendingError>>,
    recovery_projection: RefCell<RecoveryProjection>,
    schema_error: RefCell<Option<String>>,
}

impl<'a> IndependentTraceVisitor<'a> {
    #[requires(
        options.orthography == jbotci_orthography::LojbanOrthography::Latin,
        "the oracle writes Latin leaf text, so it checks only Latin trees"
    )]
    #[ensures(ret.nodes.borrow().is_empty() && ret.leaves.borrow().is_empty())]
    fn new(
        source: &'a str,
        options: crate::TreeRenderOptions,
        errors: Option<&'a [SyntaxError]>,
    ) -> Self {
        new!(IndependentTraceVisitor {
            max_nodes: u32::MAX as usize,
            source,
            options,
            errors,
            frames: RefCell::new(Vec::new()),
            nodes: RefCell::new(Vec::new()),
            leaves: RefCell::new(Vec::new()),
            raw_walk_checks: RefCell::new(Vec::new()),
            next_token_index: Cell::new(0),
            pending_error: Cell::new(None),
            recovery_projection: RefCell::new(RecoveryProjection::default()),
            schema_error: RefCell::new(None),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn record_error(&self, msg: String) {
        let _ = self.max_nodes;
        let mut slot = self.schema_error.borrow_mut();
        if slot.is_none() {
            *slot = Some(msg);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn advance_top_sequence(&self) {
        let mut frames = self.frames.borrow_mut();
        if let Some(frame) = frames.last_mut()
            && let data!(TraceVisitFrame::Sequence { next_index }) = frame.as_data()
        {
            let next = *next_index + 1;
            *frame = new!(TraceVisitFrame::Sequence { next_index: next });
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn current_position(&self, is_elided: bool) -> Option<(TraceOwnerPosition, &'static str)> {
        let frames_snapshot = self.frames.borrow().clone();
        if let Some(pending) = self.pending_error.get()
            && let data!(TracePendingError::NodeTrailing { trailing_index }) = pending.as_data()
        {
            for frame in frames_snapshot.iter().rev() {
                if let data!(TraceVisitFrame::Node {
                    id,
                    raw_constructor,
                    ..
                }) = frame.as_data()
                {
                    return Some((
                        new!(TraceOwnerPosition::NodeTrailing {
                            owner_node: *id,
                            trailing_index: *trailing_index,
                        }),
                        *raw_constructor,
                    ));
                }
            }
            self.record_error("node trailing error visited outside any syntax node".to_owned());
            return None;
        }

        let mut inner_seq = None;
        let mut iter = frames_snapshot.iter().rev();
        while let Some(frame) = iter.next() {
            match frame.as_data() {
                data!(TraceVisitFrame::Sequence { next_index }) => {
                    if inner_seq.is_none() {
                        inner_seq = Some(*next_index);
                    }
                }
                data!(TraceVisitFrame::Field {
                    field,
                    is_free_modifiers: true,
                }) => {
                    let modifier_index = inner_seq.unwrap_or(0);
                    let mut outer_seq = None;
                    let mut outer_field = None;
                    for anc in iter {
                        match anc.as_data() {
                            data!(TraceVisitFrame::Sequence { next_index })
                                if outer_field.is_none() && outer_seq.is_none() =>
                            {
                                outer_seq = Some(next_index.saturating_sub(1));
                            }
                            data!(TraceVisitFrame::Field {
                                field: outer_f,
                                is_free_modifiers: false,
                            }) if outer_field.is_none() => {
                                outer_field = Some(*outer_f);
                            }
                            data!(TraceVisitFrame::Node {
                                id,
                                raw_constructor,
                                ..
                            }) => {
                                let f = outer_field.unwrap_or(*field);
                                self.validate_field_against_schema(*raw_constructor, f, true);
                                return Some((
                                    new!(TraceOwnerPosition::FreeModifiers {
                                        owner_node: *id,
                                        field_index: f.index,
                                        field_name: f.name,
                                        sequence_index: outer_seq,
                                        modifier_index,
                                    }),
                                    *raw_constructor,
                                ));
                            }
                            _ => {}
                        }
                    }
                    self.record_error("free_modifiers field without enclosing node".to_owned());
                    return None;
                }
                data!(TraceVisitFrame::Field {
                    field,
                    is_free_modifiers: false,
                }) => {
                    for anc in iter {
                        if let data!(TraceVisitFrame::Node {
                            id,
                            raw_constructor,
                            ..
                        }) = anc.as_data()
                        {
                            self.validate_field_against_schema(*raw_constructor, *field, false);
                            if let Some(pending) = self.pending_error.get()
                                && let data!(TracePendingError::FieldPrefix { prefix_index }) =
                                    pending.as_data()
                            {
                                return Some((
                                    new!(TraceOwnerPosition::FieldPrefix {
                                        owner_node: *id,
                                        field_index: field.index,
                                        field_name: field.name,
                                        prefix_index: *prefix_index,
                                    }),
                                    *raw_constructor,
                                ));
                            }
                            if is_elided {
                                return Some((
                                    new!(TraceOwnerPosition::FieldElided {
                                        owner_node: *id,
                                        field_index: field.index,
                                        field_name: field.name,
                                    }),
                                    *raw_constructor,
                                ));
                            }
                            return Some((
                                new!(TraceOwnerPosition::FieldPayload {
                                    owner_node: *id,
                                    field_index: field.index,
                                    field_name: field.name,
                                    sequence_index: inner_seq,
                                }),
                                *raw_constructor,
                            ));
                        }
                    }
                    self.record_error("field without enclosing syntax node".to_owned());
                    return None;
                }
                data!(TraceVisitFrame::Node { .. }) => return None,
            }
        }
        None
    }

    #[requires(!raw_constructor.is_empty())]
    #[ensures(true)]
    fn validate_field_against_schema(
        &self,
        raw_constructor: &'static str,
        field: FieldRef,
        require_free_modifiers: bool,
    ) {
        let Some(schema) = find_syntax_schema(raw_constructor) else {
            self.record_error(format!(
                "missing GENERATED_MODEL_FIELD_SCHEMAS entry for syntax constructor `{raw_constructor}`"
            ));
            return;
        };
        let Some(field_schema) = find_syntax_field_by_index(schema, field.index) else {
            self.record_error(format!(
                "syntax constructor `{raw_constructor}` visited undeclared field index {} ({:?})",
                field.index, field.name
            ));
            return;
        };
        if field_schema.positional {
            if field.name.is_some() {
                self.record_error(format!(
                    "positional field {}.0 reported field name {:?}",
                    raw_constructor, field.name
                ));
            }
        } else if field.name != Some(field_schema.name) {
            self.record_error(format!(
                "field {}.{} reported mismatched name {:?} (expected {:?})",
                raw_constructor, field.index, field.name, field_schema.name
            ));
        }
        if field.primary != field_schema.primary {
            self.record_error(format!(
                "field {}.{} primary flag mismatch ({} vs {})",
                raw_constructor, field.index, field.primary, field_schema.primary
            ));
        }
        if require_free_modifiers && !field_schema.has_with_free_modifiers {
            self.record_error(format!(
                "field {}.{} emitted free_modifiers without WithFreeModifiers in schema",
                raw_constructor, field_schema.name
            ));
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_token_leaves(&self, token: &Token) {
        let (byte_start, byte_end) = token_byte_hull(token);
        self.raw_walk_checks
            .borrow_mut()
            .push(new!(RawCheckEvent::Token {
                token_ptr: std::ptr::from_ref(token) as usize,
                byte_start,
                byte_end,
            }));
        self.recovery_projection.borrow_mut().separate();
        let Some((position, owner_raw_constructor)) = self.current_position(false) else {
            self.record_error("visited token atom outside any syntax field".to_owned());
            return;
        };
        let token_idx = self.next_token_index.get();
        self.next_token_index.set(token_idx + 1);
        let mut part_idx = 0usize;
        self.collect_with_indicators_leaves(
            token.as_indicators(),
            owner_raw_constructor,
            position,
            token_idx,
            &mut part_idx,
        );
        self.advance_top_sequence();
    }

    #[requires(!owner_raw_constructor.is_empty())]
    #[ensures(true)]
    fn collect_with_indicators_leaves(
        &self,
        indicators: &WithIndicators<WordLike>,
        owner_raw_constructor: &'static str,
        position: TraceOwnerPosition,
        token_idx: usize,
        part_idx: &mut usize,
    ) {
        match indicators.as_data() {
            data!(WithIndicators::Plain(word_like)) => {
                self.collect_word_like_leaves(
                    word_like,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
            }
            data!(WithIndicators::Emphasized {
                bahe,
                extra_bahe,
                word_like,
            }) => {
                self.push_single_word_leaf(
                    bahe,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
                for extra in extra_bahe {
                    self.push_single_word_leaf(
                        extra,
                        owner_raw_constructor,
                        position,
                        token_idx,
                        part_idx,
                    );
                }
                self.collect_word_like_leaves(
                    word_like,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
            }
            data!(WithIndicators::WithIndicator {
                base,
                indicator_bahe,
                indicator,
                nai_bahe,
                nai,
            }) => {
                self.collect_with_indicators_leaves(
                    base,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
                for b in indicator_bahe {
                    self.push_single_word_leaf(
                        b,
                        owner_raw_constructor,
                        position,
                        token_idx,
                        part_idx,
                    );
                }
                self.push_single_word_leaf(
                    indicator,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
                if let Some(nai_word) = nai {
                    for b in nai_bahe {
                        self.push_single_word_leaf(
                            b,
                            owner_raw_constructor,
                            position,
                            token_idx,
                            part_idx,
                        );
                    }
                    self.push_single_word_leaf(
                        nai_word,
                        owner_raw_constructor,
                        position,
                        token_idx,
                        part_idx,
                    );
                }
            }
        }
    }

    #[requires(!owner_raw_constructor.is_empty())]
    #[ensures(true)]
    fn collect_word_like_leaves(
        &self,
        word_like: &WordLike,
        owner_raw_constructor: &'static str,
        position: TraceOwnerPosition,
        token_idx: usize,
        part_idx: &mut usize,
    ) {
        match word_like.as_data() {
            data!(WordLike::PlainWord(word)) => {
                self.push_single_word_leaf(
                    word,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
            }
            data!(WordLike::QuotedWord { zo, word }) => {
                self.push_single_word_leaf(
                    zo,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
                self.push_single_word_leaf(
                    word,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
            }
            data!(WordLike::SelmahoQuotedWord { mahoi, word }) => {
                self.push_single_word_leaf(
                    mahoi,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
                self.push_single_word_leaf(
                    word,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
            }
            data!(WordLike::DelimitedNonLojbanQuote {
                zoi,
                opening_delimiter,
                quoted_text,
                closing_delimiter,
            }) => {
                self.push_single_word_leaf(
                    zoi,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
                self.push_single_word_leaf(
                    opening_delimiter,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
                self.push_verbatim_leaf(
                    quoted_text,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
                self.push_single_word_leaf(
                    closing_delimiter,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
            }
            data!(WordLike::QuotedWords {
                lohu,
                quoted_words,
                lehu,
            }) => {
                self.push_single_word_leaf(
                    lohu,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
                for w in quoted_words {
                    self.push_single_word_leaf(
                        w,
                        owner_raw_constructor,
                        position,
                        token_idx,
                        part_idx,
                    );
                }
                self.push_single_word_leaf(
                    lehu,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
            }
            data!(WordLike::ReplacementQuote { runs, lehai }) => {
                for run in runs {
                    self.push_single_word_leaf(
                        &run.marker,
                        owner_raw_constructor,
                        position,
                        token_idx,
                        part_idx,
                    );
                    for rw in &run.words {
                        self.collect_word_like_leaves(
                            &rw.word,
                            owner_raw_constructor,
                            position,
                            token_idx,
                            part_idx,
                        );
                    }
                }
                self.push_single_word_leaf(
                    lehai,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
            }
            data!(WordLike::DelimitedWordQuote {
                marker,
                quoted_text,
            }) => {
                self.push_single_word_leaf(
                    marker,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
                self.push_verbatim_leaf(
                    quoted_text,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
            }
            data!(WordLike::LerfuWord { base, bu }) => {
                self.collect_word_like_leaves(
                    base,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
                self.push_single_word_leaf(
                    bu,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
            }
            data!(WordLike::ZeiCompound { left, zei, right }) => {
                self.collect_word_like_leaves(
                    left,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
                self.push_single_word_leaf(
                    zei,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
                self.push_single_word_leaf(
                    right,
                    owner_raw_constructor,
                    position,
                    token_idx,
                    part_idx,
                );
            }
        }
    }

    #[requires(!owner_raw_constructor.is_empty())]
    #[ensures(*part_idx == old(*part_idx) + 1)]
    fn push_single_word_leaf(
        &self,
        word: &Word,
        owner_raw_constructor: &'static str,
        position: TraceOwnerPosition,
        token_idx: usize,
        part_idx: &mut usize,
    ) {
        let word_constructor = match word.kind() {
            jbotci_morphology::WordKind::Cmavo => "Cmavo",
            jbotci_morphology::WordKind::Gismu => "Gismu",
            jbotci_morphology::WordKind::Lujvo => "Lujvo",
            jbotci_morphology::WordKind::Fuhivla => "Fuhivla",
            jbotci_morphology::WordKind::Cmevla => "Cmevla",
        };
        let rendered_phonemes = if let Some(parts) = word.lujvo_parts() {
            let sep = if self.options.decompose_lujvo {
                self.options.glyphs.lujvo_separator()
            } else {
                ""
            };
            parts
                .iter()
                .map(|part| part.phonemes().render(self.options.phonemes))
                .collect::<Vec<_>>()
                .join(sep)
        } else {
            word.phonemes().render(self.options.phonemes)
        };
        let span = word.span();
        let current_part = *part_idx;
        *part_idx += 1;
        self.leaves.borrow_mut().push(new!(TraceLeafRecord {
            owner_raw_constructor,
            position,
            kind: new!(TraceLeafKind::Word {
                token_index_in_trace: token_idx,
                compound_part_index: current_part,
                word_ptr: std::ptr::from_ref(word) as usize,
                word_constructor,
                canonical_phonemes: word.phonemes().as_str().to_owned(),
                rendered_phonemes,
                byte_span: (span.byte_start, span.byte_end),
                char_span: (span.char_start, span.char_end),
            }),
        }));
    }

    #[requires(!owner_raw_constructor.is_empty())]
    #[ensures(*part_idx == old(*part_idx) + 1)]
    fn push_verbatim_leaf(
        &self,
        verbatim: &Verbatim,
        owner_raw_constructor: &'static str,
        position: TraceOwnerPosition,
        token_idx: usize,
        part_idx: &mut usize,
    ) {
        let current_part = *part_idx;
        *part_idx += 1;
        self.leaves.borrow_mut().push(new!(TraceLeafRecord {
            owner_raw_constructor,
            position,
            kind: new!(TraceLeafKind::Verbatim {
                token_index_in_trace: token_idx,
                compound_part_index: current_part,
                verbatim_ptr: std::ptr::from_ref(verbatim) as usize,
                trimmed_text: verbatim.text.trim().to_owned(),
                byte_span: (verbatim.span.byte_start, verbatim.span.byte_end),
                char_span: (verbatim.span.char_start, verbatim.span.char_end),
            }),
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn handle_enter_node(&self, raw_constructor: &'static str) {
        if find_syntax_schema(raw_constructor).is_none() {
            self.record_error(format!(
                "visited syntax node `{raw_constructor}` missing from GENERATED_MODEL_FIELD_SCHEMAS"
            ));
        }
        let enclosing_position = self.current_position(false).map(|(pos, _)| pos);
        let parent = enclosing_position
            .as_ref()
            .map(TraceOwnerPosition::owner_node);
        let id = TraceNodeId::from_index(self.nodes.borrow().len());
        self.nodes.borrow_mut().push(new!(TraceNodeRecord {
            id,
            parent,
            enclosing_position,
            raw_constructor,
        }));
        self.frames.borrow_mut().push(new!(TraceVisitFrame::Node {
            id,
            raw_constructor,
            next_expected_field_index: 0,
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn handle_exit_node(&self, raw_constructor: &'static str) {
        let popped = self.frames.borrow_mut().pop();
        let Some(popped) = popped else {
            self.record_error(format!("exit_node(`{raw_constructor}`) on empty stack"));
            return;
        };
        match popped.as_data() {
            data!(TraceVisitFrame::Node {
                raw_constructor: actual,
                next_expected_field_index,
                ..
            }) if *actual == raw_constructor => {
                if let Some(schema) = find_syntax_schema(raw_constructor)
                    && *next_expected_field_index != schema.fields.len()
                {
                    self.record_error(format!(
                        "syntax node `{raw_constructor}` visited {} direct fields, expected {} in SYNTAX_GRAMMAR_RULES",
                        *next_expected_field_index,
                        schema.fields.len(),
                    ));
                }
            }
            other => {
                self.record_error(format!(
                    "exit_node(`{raw_constructor}`) mismatched top frame {other:?}"
                ));
            }
        }
        self.advance_top_sequence();
    }

    #[requires(true)]
    #[ensures(true)]
    fn handle_enter_field(&self, field: FieldRef) {
        let mut frames = self.frames.borrow_mut();
        let mut field_order_err = None;
        let is_free_modifiers = match frames.last().map(|f| f.as_data()) {
            Some(
                data!(TraceVisitFrame::Node {
                    id,
                    raw_constructor,
                    next_expected_field_index,
                }),
            ) => {
                let id_val = *id;
                let ctor_val = *raw_constructor;
                let expected_idx = *next_expected_field_index;
                if field.index != expected_idx {
                    field_order_err = Some(format!(
                        "syntax node `{ctor_val}` visited field index {} ({:?}) out of grammar declaration order (expected index {expected_idx})",
                        field.index, field.name,
                    ));
                }
                *frames.last_mut().expect("checked non-empty") = new!(TraceVisitFrame::Node {
                    id: id_val,
                    raw_constructor: ctor_val,
                    next_expected_field_index: expected_idx + 1,
                });
                false
            }
            _ => true,
        };
        frames.push(new!(TraceVisitFrame::Field {
            field,
            is_free_modifiers,
        }));
        drop(frames);
        if let Some(err) = field_order_err {
            self.record_error(err);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn handle_exit_field(&self, field: FieldRef) {
        let popped = self.frames.borrow_mut().pop();
        let Some(popped) = popped else {
            self.record_error(format!("exit_field({field:?}) on empty stack"));
            return;
        };
        if !matches!(popped.as_data(), data!(TraceVisitFrame::Field { .. })) {
            self.record_error(format!(
                "exit_field({field:?}) popped non-Field frame {popped:?}"
            ));
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn handle_absent_optional_field(&self, field: FieldRef) {
        let Some(cmavo) = elidable_terminator_for_field(field) else {
            return;
        };
        self.recovery_projection.borrow_mut().separate();
        let Some((position, owner_raw_constructor)) = self.current_position(true) else {
            self.record_error(format!(
                "absent optional elidable field {field:?} outside syntax node"
            ));
            return;
        };
        let phonemes = typed_cmavo_phonemes(cmavo);
        let rendered_phonemes = phonemes.render(self.options.phonemes);
        self.leaves.borrow_mut().push(new!(TraceLeafRecord {
            owner_raw_constructor,
            position,
            kind: new!(TraceLeafKind::Elided {
                cmavo,
                canonical_phonemes: phonemes.as_str().to_owned(),
                rendered_phonemes,
            }),
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn handle_recovery_error<E: RecoveryItemState + serde::Serialize>(&self, item: &E) {
        let is_payload = self.pending_error.get().is_none();
        self.raw_walk_checks
            .borrow_mut()
            .push(new!(RawCheckEvent::Error {
                error_index: item.recovery_error_index().unwrap_or(0),
                is_missing: item.is_unconsumed_missing_error(),
            }));
        let displayed = self.recovery_projection.borrow_mut().include(item);
        let Some(errors) = self.errors else {
            self.record_error("visited recovery error without error table".to_owned());
            return;
        };
        let budget = crate::budget::OutputBudget::unlimited();
        let rendered = match crate::recovered::syntax_recovery_item(
            item,
            errors,
            self.source,
            &budget,
            crate::recovered::LeafEncoding::JsonString,
        ) {
            Ok(rendered) => rendered,
            Err(err) => {
                self.record_error(format!("failed to project syntax recovery item: {err}"));
                return;
            }
        };
        let Some((position, owner_raw_constructor)) = self.current_position(false) else {
            self.record_error("recovery error visited without owning syntax node".to_owned());
            return;
        };
        self.leaves.borrow_mut().push(new!(TraceLeafRecord {
            owner_raw_constructor,
            position,
            kind: new!(TraceLeafKind::Error {
                error_index: rendered.error_index,
                is_missing: item.is_unconsumed_missing_error(),
                displayed_by_projection: displayed,
                text: rendered.text.as_str().to_owned(),
                byte_span: (rendered.span.byte_start, rendered.span.byte_end),
                char_span: (rendered.span.char_start, rendered.span.char_end),
            }),
        }));
        if is_payload {
            self.advance_top_sequence();
        }
    }
}

impl<'tree> TreeVisitor<'tree> for IndependentTraceVisitor<'_> {
    type Node = recovered::NodeRef<'tree>;
    type Atom = recovered::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        self.handle_enter_node(node.constructor_name());
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, node: Self::Node) {
        self.handle_exit_node(node.constructor_name());
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, field: FieldRef) {
        self.handle_enter_field(field);
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, field: FieldRef) {
        self.handle_exit_field(field);
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence(&mut self) {
        self.frames
            .borrow_mut()
            .push(new!(TraceVisitFrame::Sequence { next_index: 0 }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_sequence(&mut self) {
        let _ = self.frames.borrow_mut().pop();
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_chain(&mut self) {
        self.frames
            .borrow_mut()
            .push(new!(TraceVisitFrame::Sequence { next_index: 0 }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_chain(&mut self) {
        let _ = self.frames.borrow_mut().pop();
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let recovered::AtomRef::Token(token) = atom;
        self.push_token_leaves(token);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_absent_optional_field(&mut self, field: FieldRef) {
        self.handle_absent_optional_field(field);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_field_prefix_error(
        &mut self,
        index: usize,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        self.pending_error
            .set(Some(new!(TracePendingError::FieldPrefix {
                prefix_index: index,
            })));
        self.handle_recovery_error(item);
        self.pending_error.set(None);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_node_trailing_error(
        &mut self,
        index: usize,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        self.pending_error
            .set(Some(new!(TracePendingError::NodeTrailing {
                trailing_index: index,
            })));
        self.handle_recovery_error(item);
        self.pending_error.set(None);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error(
        &mut self,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        self.handle_recovery_error(item);
    }
}

/// Separate strict-model visitor adaptor so `build_strict` walks `&StrictTextSyntax` directly.
#[invariant(*max_nodes > 0)]
struct StrictTraceVisitorAdaptor<'a> {
    max_nodes: usize,
    inner: IndependentTraceVisitor<'a>,
}

impl<'tree> TreeVisitor<'tree> for StrictTraceVisitorAdaptor<'_> {
    type Node = jbotci_syntax::generated_model::NodeRef<'tree>;
    type Atom = jbotci_syntax::generated_model::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        let _ = self.max_nodes;
        self.inner.handle_enter_node(node.constructor_name());
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, node: Self::Node) {
        self.inner.handle_exit_node(node.constructor_name());
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, field: FieldRef) {
        self.inner.handle_enter_field(field);
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, field: FieldRef) {
        self.inner.handle_exit_field(field);
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence(&mut self) {
        self.inner
            .frames
            .borrow_mut()
            .push(new!(TraceVisitFrame::Sequence { next_index: 0 }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_sequence(&mut self) {
        let _ = self.inner.frames.borrow_mut().pop();
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_chain(&mut self) {
        self.inner
            .frames
            .borrow_mut()
            .push(new!(TraceVisitFrame::Sequence { next_index: 0 }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_chain(&mut self) {
        let _ = self.inner.frames.borrow_mut().pop();
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let jbotci_syntax::generated_model::AtomRef::Token(token) = atom;
        self.inner.push_token_leaves(token);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_absent_optional_field(&mut self, field: FieldRef) {
        self.inner.handle_absent_optional_field(field);
    }
}

#[requires(true)]
#[ensures(ret.0 <= ret.1)]
fn token_byte_hull(token: &Token) -> (usize, usize) {
    let spans = token.source_spans();
    let start = spans.first().map_or(0, |s| s.byte_start);
    let end = spans.last().map_or(start, |s| s.byte_end);
    (start, end)
}
