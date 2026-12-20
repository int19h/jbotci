use std::io::{self, Write};

#[allow(unused_imports)]
use bityzba::{data, expensive_ensures, invariant, requires};
use jbotci_morphology::{PhonemeRenderOptions, Word, WordLike, WordLikeData};
use jbotci_syntax::Token;
use jbotci_syntax::generated_model::{
    GeneratedModelConstructorSchema, GeneratedModelConstructorShape,
};
use jbotci_tree::{FieldRef, RecoveryItemState, TreeVisitor};
use serde::Serialize;

use crate::budget::{ByteLimit, OutputBudget};
use crate::json_document::{JsonDocument, JsonHandle, JsonNode};
use crate::{JsonRenderOptions, OutputError};

#[invariant(true)]
#[derive(Debug)]
struct JsonEntry {
    field: FieldRef,
    value: JsonHandle,
}

#[invariant(::Node { .. } => true)]
#[invariant(::Field { .. } => true)]
#[invariant(::Sequence { .. } => true)]
#[invariant(::Chain { .. } => true)]
#[derive(Debug)]
enum JsonFrame {
    Node {
        constructor: &'static str,
        is_variant: bool,
        fields: Vec<JsonEntry>,
        positional_values: Vec<JsonHandle>,
        trailing: Vec<JsonHandle>,
    },
    Field {
        field: FieldRef,
        is_free_modifiers: bool,
        prefix: Vec<JsonHandle>,
        values: Vec<JsonHandle>,
        dialect_origin: Option<JsonHandle>,
    },
    Sequence {
        items: Vec<JsonHandle>,
    },
    Chain {
        items: Vec<JsonHandle>,
    },
}

#[invariant(true)]
#[derive(Debug)]
struct FlatJsonBuilder<'doc> {
    schema_for: Option<fn(&str) -> Option<&'static GeneratedModelConstructorSchema>>,
    document: &'doc mut JsonDocument,
    stack: Vec<JsonFrame>,
    root: Option<JsonHandle>,
    error: Option<OutputError>,
    phonemes: Option<PhonemeRenderOptions>,
}

#[::bityzba::contract_trait]
impl jbotci_tree::RecoveryItemJsonVisitor for FlatJsonBuilder<'_> {
    type Handle = JsonHandle;
    type Word = WordLike;

    #[requires(true)]
    #[ensures(ret.is_none_or(|handle| handle.0 < self.document.nodes.len()))]
    #[ensures(old(self.error.is_some()) <= self.error.is_some())]
    fn word(&mut self, word: &Self::Word) -> Option<Self::Handle> {
        if self.error.is_some() {
            return None;
        }
        match append_word(self.document, word, self.phonemes) {
            Ok(handle) => Some(handle),
            Err(error) => {
                self.error = Some(error);
                None
            }
        }
    }

    #[requires(true)]
    #[ensures(ret.is_none_or(|handle| handle.0 < self.document.nodes.len()))]
    fn serialize<T: Serialize>(&mut self, value: &T) -> Option<Self::Handle> {
        self.serialized_handle(value)
    }

    #[requires(true)]
    #[ensures(ret.0 < self.document.nodes.len())]
    fn array(&mut self, items: Vec<Self::Handle>) -> Self::Handle {
        self.document.push(JsonNode::Array(items))
    }

    #[requires(true)]
    #[ensures(ret.0 < self.document.nodes.len())]
    fn object(&mut self, fields: Vec<(String, Self::Handle)>) -> Self::Handle {
        self.document.push(JsonNode::Object(fields))
    }
}

impl<'doc> FlatJsonBuilder<'doc> {
    #[requires(true)]
    #[ensures(ret.stack.is_empty() && ret.root.is_none() && ret.error.is_none())]
    fn new(
        document: &'doc mut JsonDocument,
        schema_for: Option<fn(&str) -> Option<&'static GeneratedModelConstructorSchema>>,
        phonemes: Option<PhonemeRenderOptions>,
    ) -> Self {
        Self {
            schema_for,
            document,
            stack: Vec::new(),
            root: None,
            error: None,
            phonemes,
        }
    }

    #[requires(self.root.is_some() || self.error.is_some())]
    #[ensures(ret.is_ok() == old(self.error.is_none()))]
    fn take_root(&mut self) -> Result<JsonHandle, OutputError> {
        if let Some(error) = self.error.take() {
            return Err(error);
        }
        assert!(
            self.stack.is_empty(),
            "a finished JSON tree has no open frames"
        );
        let root = self.root.take().expect("a JSON tree has one root");
        assert!(
            root.0 < self.document.nodes.len(),
            "a JSON root belongs to its document"
        );
        Ok(root)
    }

    #[requires(true)]
    #[ensures(old(self.error.is_some()) <= self.error.is_some())]
    #[ensures(ret.is_some() == (old(self.error.is_none()) && self.error.is_none()))]
    fn serialized_handle<T: Serialize>(&mut self, value: &T) -> Option<JsonHandle> {
        if self.error.is_some() {
            return None;
        }
        match self.document.append_serialized(value) {
            Ok(handle) => Some(handle),
            Err(error) => {
                self.error = Some(error);
                None
            }
        }
    }

    #[requires(true)]
    #[ensures(old(self.error.is_some()) <= self.error.is_some())]
    fn push_serialized<T: Serialize>(&mut self, value: &T) {
        if let Some(handle) = self.serialized_handle(value) {
            self.push_value(handle);
        }
    }

    #[requires(value.0 < self.document.nodes.len())]
    #[ensures(true)]
    fn push_value(&mut self, value: JsonHandle) {
        if self.error.is_some() {
            return;
        }
        match self.stack.last_mut() {
            Some(JsonFrame::Node {
                positional_values, ..
            }) => positional_values.push(value),
            Some(JsonFrame::Field { values, .. }) => values.push(value),
            Some(JsonFrame::Sequence { items }) | Some(JsonFrame::Chain { items }) => {
                items.push(value)
            }
            None => self.root = Some(value),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_entry(&mut self, entry: JsonEntry) {
        match self.stack.last_mut() {
            Some(JsonFrame::Node { fields, .. }) => fields.push(entry),
            _ => panic!("a named grammar field must have a node parent"),
        }
    }

    #[requires(true)]
    #[ensures(ret.is_none_or(|handle| handle.0 < self.document.nodes.len()))]
    fn error_handle(&mut self, item: &jbotci_syntax::SyntaxRecoveryItem) -> Option<JsonHandle> {
        if self.error.is_some() {
            return None;
        }
        let payload = item.visit_json_payload(self);
        if self.error.is_some() {
            return None;
        }
        let payload = payload.expect("a syntax recovery item has a JSON payload");
        Some(
            self.document
                .push(JsonNode::Object(vec![("Error".to_owned(), payload)])),
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_error(&mut self, item: &jbotci_syntax::SyntaxRecoveryItem) {
        if let Some(error) = self.error_handle(item) {
            self.push_value(error);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, constructor: &'static str, is_variant: bool) {
        self.stack.push(JsonFrame::Node {
            constructor,
            is_variant,
            fields: Vec::new(),
            positional_values: Vec::new(),
            trailing: Vec::new(),
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self) {
        let Some(JsonFrame::Node {
            constructor,
            is_variant,
            fields,
            mut positional_values,
            trailing,
        }) = self.stack.pop()
        else {
            panic!("node exit must match a node entry")
        };
        let schema = if self.schema_for.is_none() {
            None
        } else if is_variant {
            crate::json::find_generated_variant_schema(constructor)
        } else {
            self.schema_for
                .and_then(|schema_for| schema_for(crate::json::generated_schema_name(constructor)))
        };
        if self.schema_for.is_some() {
            schema.expect("every generated node has a constructor schema");
        }
        let value = match schema.map(|schema| schema.shape) {
            Some(GeneratedModelConstructorShape::TupleNewtype) => {
                let mut fields = fields;
                assert_eq!(
                    fields.len() + positional_values.len(),
                    1,
                    "a tuple newtype has one projected value"
                );
                let payload = match (fields.pop(), positional_values.pop()) {
                    (Some(entry), None) => entry.value,
                    (None, Some(value)) => value,
                    _ => unreachable!("the projected-value count was checked"),
                };
                if trailing.is_empty() {
                    payload
                } else {
                    let field = schema.expect("tuple schema").fields[0].name.to_owned();
                    let trailing = self.document.push(JsonNode::Array(trailing));
                    self.document.push(JsonNode::Object(vec![
                        (field, payload),
                        ("trailing".to_owned(), trailing),
                    ]))
                }
            }
            Some(GeneratedModelConstructorShape::NamedStruct) => {
                assert!(
                    positional_values.is_empty(),
                    "a named struct has no positional payload"
                );
                self.named_object(fields, trailing, None)
            }
            Some(GeneratedModelConstructorShape::DispatchVariant) => self.generated_variant_object(
                schema.expect("variant schema"),
                fields,
                positional_values,
                trailing,
            ),
            None if is_variant => {
                self.variant_object(constructor, fields, positional_values, trailing)
            }
            None if fields.is_empty() && positional_values.len() == 1 && trailing.is_empty() => {
                positional_values.pop().expect("one positional value")
            }
            None => self.named_object(fields, trailing, Some(constructor)),
        };
        self.push_value(value);
    }

    #[requires(true)]
    #[ensures(ret.0 < self.document.nodes.len())]
    fn named_object(
        &mut self,
        fields: Vec<JsonEntry>,
        trailing: Vec<JsonHandle>,
        constructor: Option<&'static str>,
    ) -> JsonHandle {
        let mut fields = fields;
        // Word's Serialize implementation places span, phonemes and kind first.
        if constructor == Some("Word") {
            let mut span = None;
            let mut phonemes = None;
            let mut kind = None;
            let mut rest = Vec::new();
            for entry in fields {
                match entry.field.name {
                    Some("span") => span = Some(entry),
                    Some("phonemes") => phonemes = Some(entry),
                    Some("kind") => kind = Some(entry),
                    _ => rest.push(entry),
                }
            }
            fields = Vec::new();
            fields.extend(span);
            fields.extend(phonemes);
            fields.extend(kind);
            fields.extend(rest);
        }
        let mut entries = fields
            .into_iter()
            .map(|entry| {
                (
                    entry
                        .field
                        .declared_name()
                        .expect("named struct field")
                        .to_owned(),
                    entry.value,
                )
            })
            .collect::<Vec<_>>();
        if !trailing.is_empty() {
            let trailing = self.document.push(JsonNode::Array(trailing));
            entries.push(("trailing".to_owned(), trailing));
        }
        self.document.push(JsonNode::Object(entries))
    }

    #[requires(true)]
    #[ensures(ret.0 < self.document.nodes.len())]
    fn generated_variant_object(
        &mut self,
        schema: &'static GeneratedModelConstructorSchema,
        fields: Vec<JsonEntry>,
        mut positional_values: Vec<JsonHandle>,
        trailing: Vec<JsonHandle>,
    ) -> JsonHandle {
        assert!(
            trailing.is_empty(),
            "recovered enum variants carry trailing errors in their fields"
        );
        let positional = schema.fields[0].positional;
        assert!(
            schema
                .fields
                .iter()
                .all(|field| field.positional == positional)
        );
        let payload = if positional {
            assert!(fields.is_empty(), "a tuple variant has no named fields");
            match positional_values.len() {
                1 => positional_values.pop().expect("one variant payload"),
                0 => panic!("a generated variant has at least one field"),
                _ => self.document.push(JsonNode::Array(positional_values)),
            }
        } else {
            assert!(
                positional_values.is_empty(),
                "a struct variant has no positional payload"
            );
            self.named_object(fields, trailing, None)
        };
        self.document.push(JsonNode::Object(vec![(
            schema.constructor.to_owned(),
            payload,
        )]))
    }

    #[requires(!constructor.is_empty())]
    #[ensures(ret.0 < self.document.nodes.len())]
    fn variant_object(
        &mut self,
        constructor: &'static str,
        fields: Vec<JsonEntry>,
        mut positional_values: Vec<JsonHandle>,
        trailing: Vec<JsonHandle>,
    ) -> JsonHandle {
        let payload = if !fields.is_empty() && positional_values.is_empty() {
            self.named_object(fields, trailing, None)
        } else {
            if !trailing.is_empty() {
                let trailing = self.document.push(JsonNode::Array(trailing));
                positional_values.push(trailing);
            }
            match positional_values.len() {
                0 => self.document.push(JsonNode::Object(Vec::new())),
                1 => positional_values.pop().expect("one variant payload"),
                _ => self.document.push(JsonNode::Array(positional_values)),
            }
        };
        self.document
            .push(JsonNode::Object(vec![(constructor.to_owned(), payload)]))
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, field: FieldRef) {
        let is_free_modifiers = field.name == Some("free_modifiers")
            && !matches!(self.stack.last(), Some(JsonFrame::Node { .. }));
        self.stack.push(JsonFrame::Field {
            field,
            is_free_modifiers,
            prefix: Vec::new(),
            values: Vec::new(),
            dialect_origin: None,
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self) {
        let Some(JsonFrame::Field {
            field,
            is_free_modifiers,
            prefix,
            mut values,
            dialect_origin,
        }) = self.stack.pop()
        else {
            panic!("field exit must match a field entry")
        };
        if is_free_modifiers {
            // Mirror serialize_recovered_with_free_modifiers after the base value.
            let modifiers = values
                .pop()
                .unwrap_or_else(|| self.document.push(JsonNode::Array(Vec::new())));
            let base = self.pop_parent_value();
            let JsonNode::Array(modifiers) = self.document.node(modifiers) else {
                panic!("free modifiers are a sequence")
            };
            let mut combined = vec![base];
            combined.extend(modifiers);
            let combined = self.document.push(JsonNode::Array(combined));
            self.push_value(combined);
            return;
        }
        let payload = values
            .pop()
            .expect("every visited field produces one value");
        assert!(
            values.is_empty(),
            "a scalar, optional, sequence, or chain field has one payload"
        );
        let payload = if prefix.is_empty() {
            payload
        } else {
            let prefix = self.document.push(JsonNode::Array(prefix));
            self.document.push(JsonNode::Object(vec![
                ("prefix".to_owned(), prefix),
                ("value".to_owned(), payload),
            ]))
        };
        if field.name.is_some() {
            self.push_entry(JsonEntry {
                field,
                value: payload,
            });
        } else {
            self.push_value(payload);
        }
        if let Some(origin) = dialect_origin {
            self.push_entry(JsonEntry {
                field: FieldRef::new(Some("dialect_origin"), field.index, field.primary),
                value: origin,
            });
        }
    }

    #[requires(!self.stack.is_empty())]
    #[ensures(true)]
    fn pop_parent_value(&mut self) -> JsonHandle {
        match self.stack.last_mut() {
            Some(JsonFrame::Node {
                positional_values, ..
            }) => positional_values.pop(),
            Some(JsonFrame::Field { values, .. }) => values.pop(),
            Some(JsonFrame::Sequence { items }) | Some(JsonFrame::Chain { items }) => items.pop(),
            None => panic!("free modifiers need a preceding base value"),
        }
        .expect("free modifiers need a preceding base value")
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence(&mut self) {
        self.stack.push(JsonFrame::Sequence { items: Vec::new() });
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_sequence(&mut self) {
        let Some(JsonFrame::Sequence { items }) = self.stack.pop() else {
            panic!("sequence exit must match a sequence entry")
        };
        let value = self.document.push(JsonNode::Array(items));
        self.push_value(value);
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_chain(&mut self) {
        self.stack.push(JsonFrame::Chain { items: Vec::new() });
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_chain(&mut self) {
        let Some(JsonFrame::Chain { items }) = self.stack.pop() else {
            panic!("chain exit must match a chain entry")
        };
        let mut items = items.into_iter();
        let first = items.next().expect("a chain has a first item");
        let links = self.document.push(JsonNode::Array(items.collect()));
        let value = self.document.push(JsonNode::Object(vec![
            ("first".to_owned(), first),
            ("links".to_owned(), links),
        ]));
        self.push_value(value);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_prefix(&mut self, item: &jbotci_syntax::SyntaxRecoveryItem) {
        if let Some(error) = self.error_handle(item) {
            let Some(JsonFrame::Field { prefix, .. }) = self.stack.last_mut() else {
                panic!("a field prefix error needs a field frame")
            };
            prefix.push(error);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_trailing(&mut self, item: &jbotci_syntax::SyntaxRecoveryItem) {
        if let Some(error) = self.error_handle(item) {
            let Some(JsonFrame::Node { trailing, .. }) = self.stack.last_mut() else {
                panic!("a trailing error needs a node frame")
            };
            trailing.push(error);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_word_source(&mut self, source: &jbotci_morphology::WordSource) {
        self.push_serialized(source.span());
        if self.error.is_some() {
            return;
        }
        let origin = source.dialect_origin().map(|origin| {
            self.document
                .append_serialized(origin)
                .expect("source spans serialize")
        });
        let Some(JsonFrame::Field { dialect_origin, .. }) = self.stack.last_mut() else {
            panic!("a word source needs a field frame")
        };
        *dialect_origin = origin;
    }
}

macro_rules! forward_json_visitor {
    (@enter_node $this:ident $field:tt $node:ident) => {
        $this.$field.enter_node($node.constructor_name(), $node.is_variant())
    };
    (@enter_node $this:ident $field:tt $node:ident, $method:ident) => {
        $this.$method($node)
    };
    (@exit_node $this:ident $field:tt $node:ident) => {
        $this.$field.exit_node()
    };
    (@exit_node $this:ident $field:tt $node:ident, $method:ident) => {
        $this.$method($node)
    };
    ($builder:ty, $field:tt, $node:ty, $atom:ty, $atom_method:ident) => {
        forward_json_visitor!(@impl $builder, $field, $node, $atom, $atom_method, [], []);
    };
    ($builder:ty, $field:tt, $node:ty, $atom:ty, $atom_method:ident, recovery $recovery:ident) => {
        forward_json_visitor!(@impl $builder, $field, $node, $atom, $atom_method, [$recovery], []);
    };
    ($builder:ty, $field:tt, $node:ty, $atom:ty, $atom_method:ident, $enter_node:ident, $should_descend:ident, $exit_node:ident) => {
        forward_json_visitor!(@impl $builder, $field, $node, $atom, $atom_method, [], [$enter_node $should_descend $exit_node]);
    };
    (@impl $builder:ty, $field:tt, $node:ty, $atom:ty, $atom_method:ident, [$($recovery:ident)?], [$($enter_node:ident $should_descend:ident $exit_node:ident)?]) => {
        impl<'tree, 'doc> TreeVisitor<'tree> for $builder {
            type Node = $node;
            type Atom = $atom;

            #[requires(true)]
            #[ensures(true)]
            fn visit_status(&self) -> std::ops::ControlFlow<(), ()> {
                if self.$field.error.is_none() {
                    std::ops::ControlFlow::Continue(())
                } else {
                    std::ops::ControlFlow::Break(())
                }
            }

            #[requires(true)]
            #[ensures(true)]
            fn enter_node(&mut self, node: Self::Node) {
                forward_json_visitor!(@enter_node self $field node $(, $enter_node)?);
            }

            $(
                #[requires(true)]
                #[ensures(true)]
                fn should_descend(&mut self, node: Self::Node) -> bool {
                    self.$should_descend(node)
                }
            )?

            #[requires(true)]
            #[ensures(true)]
            fn exit_node(&mut self, _node: Self::Node) {
                forward_json_visitor!(@exit_node self $field _node $(, $exit_node)?);
            }

            #[requires(true)]
            #[ensures(true)]
            fn enter_field(&mut self, field: FieldRef) {
                self.$field.enter_field(field);
            }

            #[requires(true)]
            #[ensures(true)]
            fn exit_field(&mut self, _field: FieldRef) {
                self.$field.exit_field();
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_absent_optional_field(&mut self, _field: FieldRef) {
                let value = self.$field.document.push(JsonNode::Null);
                self.$field.push_value(value);
            }

            #[requires(true)]
            #[ensures(true)]
            fn enter_sequence(&mut self) {
                self.$field.enter_sequence();
            }

            #[requires(true)]
            #[ensures(true)]
            fn exit_sequence(&mut self) {
                self.$field.exit_sequence();
            }

            #[requires(true)]
            #[ensures(true)]
            fn enter_chain(&mut self) {
                self.$field.enter_chain();
            }

            #[requires(true)]
            #[ensures(true)]
            fn exit_chain(&mut self) {
                self.$field.exit_chain();
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_atom(&mut self, atom: Self::Atom) {
                self.$field.$atom_method(atom);
            }

            $(
                #[requires(true)]
                #[ensures(true)]
                fn visit_recovered_error(
                    &mut self,
                    item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
                ) {
                    let _ = stringify!($recovery);
                    self.$field.push_error(item);
                }

                #[requires(true)]
                #[ensures(true)]
                fn visit_field_prefix_error(
                    &mut self,
                    _index: usize,
                    item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
                ) {
                    self.$field.visit_prefix(item);
                }

                #[requires(true)]
                #[ensures(true)]
                fn visit_node_trailing_error(
                    &mut self,
                    _index: usize,
                    item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
                ) {
                    self.$field.visit_trailing(item);
                }
            )?
        }
    };
}

#[invariant(true)]
#[derive(Debug)]
pub(crate) struct GeneratedJsonBuilder<'doc>(FlatJsonBuilder<'doc>);

forward_json_visitor!(
    GeneratedJsonBuilder<'doc>,
    0,
    jbotci_syntax::generated_model::NodeRef<'tree>,
    jbotci_syntax::generated_model::AtomRef<'tree>,
    visit_generated_atom
);

impl<'doc> GeneratedJsonBuilder<'doc> {
    #[requires(true)]
    #[ensures(true)]
    fn new(document: &'doc mut JsonDocument) -> Self {
        Self(FlatJsonBuilder::new(
            document,
            Some(crate::json::find_generated_schema),
            None,
        ))
    }
}

impl FlatJsonBuilder<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn indicator_token(&mut self, token: &Token) -> Option<JsonHandle> {
        token.visit_json_payload(self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_indicator_token(&mut self, token: &Token) {
        if let Some(value) = self.indicator_token(token) {
            self.push_value(value);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_generated_atom(&mut self, atom: jbotci_syntax::generated_model::AtomRef<'_>) {
        let jbotci_syntax::generated_model::AtomRef::Token(token) = atom;
        self.push_indicator_token(token);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_atom(
        &mut self,
        atom: jbotci_syntax::generated_model::recovered::AtomRef<'_>,
    ) {
        let jbotci_syntax::generated_model::recovered::AtomRef::Token(token) = atom;
        self.push_indicator_token(token);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_morphology_atom(&mut self, atom: jbotci_morphology::AtomRef<'_>) {
        match atom {
            jbotci_morphology::AtomRef::Phonemes(phonemes) => {
                let text = self.phonemes.map_or_else(
                    || phonemes.as_str().to_owned(),
                    |options| phonemes.render(options),
                );
                let value = self.document.push(JsonNode::String(text));
                self.push_value(value);
            }
            jbotci_morphology::AtomRef::String(text) => {
                let value = self.document.push(JsonNode::String(text.clone()));
                self.push_value(value);
            }
            jbotci_morphology::AtomRef::SourceSpan(span) => self.push_serialized(span),
            jbotci_morphology::AtomRef::WordSource(source) => self.visit_word_source(source),
        }
    }
}

#[invariant(true)]
#[derive(Debug)]
pub(crate) struct RecoveredJsonBuilder<'doc>(FlatJsonBuilder<'doc>);

forward_json_visitor!(
    RecoveredJsonBuilder<'doc>,
    0,
    jbotci_syntax::generated_model::recovered::NodeRef<'tree>,
    jbotci_syntax::generated_model::recovered::AtomRef<'tree>,
    visit_recovered_atom,
    recovery syntax
);

impl<'doc> RecoveredJsonBuilder<'doc> {
    #[requires(true)]
    #[ensures(true)]
    fn new(document: &'doc mut JsonDocument) -> Self {
        Self(FlatJsonBuilder::new(
            document,
            Some(crate::json::find_generated_schema),
            None,
        ))
    }
}

#[invariant(true)]
#[derive(Debug)]
pub(crate) struct MorphologyJsonBuilder<'doc>(FlatJsonBuilder<'doc>);

forward_json_visitor!(
    MorphologyJsonBuilder<'doc>,
    0,
    jbotci_morphology::NodeRef<'tree>,
    jbotci_morphology::AtomRef<'tree>,
    visit_morphology_atom
);

impl<'doc> MorphologyJsonBuilder<'doc> {
    #[requires(true)]
    #[ensures(true)]
    fn new(document: &'doc mut JsonDocument, phonemes: Option<PhonemeRenderOptions>) -> Self {
        Self(FlatJsonBuilder::new(document, None, phonemes))
    }
}

#[invariant(::LerfuWord { .. } => true)]
#[invariant(::ZeiCompound { .. } => true)]
#[derive(Debug, Clone, Copy)]
enum WordContinuation<'tree> {
    LerfuWord {
        base: &'tree WordLike,
        bu: &'tree Word,
    },
    ZeiCompound {
        left: &'tree WordLike,
        zei: &'tree Word,
        right: &'tree Word,
    },
}

impl<'tree> WordContinuation<'tree> {
    #[requires(true)]
    #[ensures(true)]
    fn child(&self) -> &'tree WordLike {
        match self {
            WordContinuation::LerfuWord { base, .. } => base,
            WordContinuation::ZeiCompound { left, .. } => left,
        }
    }
}

#[invariant(true)]
#[derive(Debug)]
struct WordLayerJsonBuilder<'tree, 'doc> {
    builder: FlatJsonBuilder<'doc>,
    continuation: Option<WordContinuation<'tree>>,
    at_root: bool,
    skip_exit: bool,
}

forward_json_visitor!(
    WordLayerJsonBuilder<'tree, 'doc>,
    builder,
    jbotci_morphology::NodeRef<'tree>,
    jbotci_morphology::AtomRef<'tree>,
    visit_morphology_atom,
    layer_enter_node,
    layer_should_descend,
    layer_exit_node
);

impl<'tree, 'doc> WordLayerJsonBuilder<'tree, 'doc> {
    #[requires(true)]
    #[ensures(ret.at_root && !ret.skip_exit && ret.continuation.is_none())]
    fn new(document: &'doc mut JsonDocument, phonemes: Option<PhonemeRenderOptions>) -> Self {
        Self {
            builder: FlatJsonBuilder::new(document, None, phonemes),
            continuation: None,
            at_root: true,
            skip_exit: false,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn layer_enter_node(&mut self, node: jbotci_morphology::NodeRef<'tree>) {
        if !self.at_root {
            self.builder
                .enter_node(node.constructor_name(), node.is_variant());
            return;
        }
        self.at_root = false;
        let continuation = match node {
            jbotci_morphology::NodeRef::WordLikeLerfuWord(word) => match word.as_data() {
                data!(WordLike::LerfuWord { base, bu }) => {
                    Some(WordContinuation::LerfuWord { base, bu })
                }
                _ => unreachable!("the node variant selects the WordLike variant"),
            },
            jbotci_morphology::NodeRef::WordLikeZeiCompound(word) => match word.as_data() {
                data!(WordLike::ZeiCompound { left, zei, right }) => {
                    Some(WordContinuation::ZeiCompound { left, zei, right })
                }
                _ => unreachable!("the node variant selects the WordLike variant"),
            },
            _ => None,
        };
        if let Some(continuation) = continuation {
            self.continuation = Some(continuation);
            self.skip_exit = true;
        } else {
            self.builder
                .enter_node(node.constructor_name(), node.is_variant());
        }
    }

    #[requires(true)]
    #[ensures(ret == self.continuation.is_none())]
    fn layer_should_descend(&mut self, _node: jbotci_morphology::NodeRef<'tree>) -> bool {
        self.continuation.is_none()
    }

    #[requires(true)]
    #[ensures(true)]
    fn layer_exit_node(&mut self, _node: jbotci_morphology::NodeRef<'tree>) {
        if self.skip_exit {
            self.skip_exit = false;
        } else {
            self.builder.exit_node();
        }
    }
}

#[cfg(test)]
thread_local! {
    static WORD_LAYER_SAVES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static WORD_LAYER_POPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn reset_word_layer_counts() {
    WORD_LAYER_SAVES.with(|count| count.set(0));
    WORD_LAYER_POPS.with(|count| count.set(0));
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn word_layer_counts() -> (usize, usize) {
    (
        WORD_LAYER_SAVES.with(std::cell::Cell::get),
        WORD_LAYER_POPS.with(std::cell::Cell::get),
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|handle| handle.0 < document.nodes.len()) || ret.is_err())]
fn append_morphology_node(
    document: &mut JsonDocument,
    node: &impl jbotci_morphology::TreeNode,
    phonemes: Option<PhonemeRenderOptions>,
) -> Result<JsonHandle, OutputError> {
    let mut builder = MorphologyJsonBuilder::new(document, phonemes);
    node.visit_in_order(&mut builder);
    builder.0.take_root()
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|handle| handle.0 < document.nodes.len()) || ret.is_err())]
pub(crate) fn append_word(
    document: &mut JsonDocument,
    word: &WordLike,
    phonemes: Option<PhonemeRenderOptions>,
) -> Result<JsonHandle, OutputError> {
    let mut continuations = Vec::new();
    let mut current = word;
    let mut result = loop {
        let mut builder = WordLayerJsonBuilder::new(document, phonemes);
        jbotci_morphology::TreeNode::visit_in_order(current, &mut builder);
        if let Some(continuation) = builder.continuation.take() {
            #[cfg(test)]
            WORD_LAYER_SAVES.with(|count| count.set(count.get() + 1));
            current = continuation.child();
            continuations.push(continuation);
        } else {
            break builder.builder.take_root()?;
        }
    };
    while let Some(continuation) = continuations.pop() {
        result = match continuation {
            WordContinuation::LerfuWord { bu, .. } => {
                let bu = append_morphology_node(document, bu, phonemes)?;
                let payload = document.push(JsonNode::Object(vec![
                    ("base".to_owned(), result),
                    ("bu".to_owned(), bu),
                ]));
                document.push(JsonNode::Object(vec![("LerfuWord".to_owned(), payload)]))
            }
            WordContinuation::ZeiCompound { zei, right, .. } => {
                let zei = append_morphology_node(document, zei, phonemes)?;
                let right = append_morphology_node(document, right, phonemes)?;
                let payload = document.push(JsonNode::Object(vec![
                    ("left".to_owned(), result),
                    ("zei".to_owned(), zei),
                    ("right".to_owned(), right),
                ]));
                document.push(JsonNode::Object(vec![("ZeiCompound".to_owned(), payload)]))
            }
        };
        #[cfg(test)]
        WORD_LAYER_POPS.with(|count| count.set(count.get() + 1));
    }
    Ok(result)
}

#[requires(true)]
#[ensures(true)]
fn raw_serde_matches<T: Serialize>(document: &JsonDocument, value: &T) -> bool {
    let expected = JsonDocument::from_serde(value).expect("the Serde reference serializes");
    document.assert_json_equal(&expected);
    true
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|document| document.root().0 < document.nodes.len()) || ret.is_err())]
#[expensive_ensures(ret.as_ref().is_ok_and(|document| raw_serde_matches(document, tree)) || ret.is_err())]
pub(crate) fn generated_json_document(
    tree: &jbotci_syntax::generated_model::TextSyntax,
    projection_limit: ByteLimit,
) -> Result<JsonDocument, OutputError> {
    let mut document = JsonDocument::new();
    let root = {
        let mut builder = GeneratedJsonBuilder::new(&mut document);
        jbotci_syntax::generated_model::TreeNode::visit_in_order(tree, &mut builder);
        builder.0.take_root()?
    };
    let document = document.finish(root);
    charge_document(&document, projection_limit)?;
    Ok(document)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|document| document.root().0 < document.nodes.len()) || ret.is_err())]
#[expensive_ensures(ret.as_ref().is_ok_and(|document| raw_serde_matches(document, tree)) || ret.is_err())]
pub(crate) fn recovered_json_document(
    tree: &jbotci_syntax::generated_model::recovered::TextSyntax,
    projection_limit: ByteLimit,
) -> Result<JsonDocument, OutputError> {
    let mut document = JsonDocument::new();
    let root = {
        let mut builder = RecoveredJsonBuilder::new(&mut document);
        jbotci_syntax::generated_model::recovered::TreeNode::visit_in_order(tree, &mut builder);
        builder.0.take_root()?
    };
    let document = document.finish(root);
    charge_document(&document, projection_limit)?;
    Ok(document)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|document| document.root().0 < document.nodes.len()) || ret.is_err())]
#[expensive_ensures(ret.as_ref().is_ok_and(|document| raw_serde_matches(document, &words)) || ret.is_err())]
pub(crate) fn morphology_json_document(
    words: &[WordLike],
    projection_limit: ByteLimit,
) -> Result<JsonDocument, OutputError> {
    let mut builder = MorphologyJsonSequenceBuilder::new(projection_limit, None);
    for word in words {
        builder.push_word(word)?;
    }
    builder.finish()
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|document| document.root().0 < document.nodes.len()) || ret.is_err())]
pub(crate) fn morphology_json_document_with_phonemes(
    words: &[WordLike],
    projection_limit: ByteLimit,
    phonemes: PhonemeRenderOptions,
) -> Result<JsonDocument, OutputError> {
    let mut builder = MorphologyJsonSequenceBuilder::new(projection_limit, Some(phonemes));
    for word in words {
        builder.push_word(word)?;
    }
    builder.finish()
}

#[invariant(true)]
pub(crate) struct MorphologyJsonSequenceBuilder {
    document: JsonDocument,
    roots: Vec<JsonHandle>,
    budget: OutputBudget,
    limit: ByteLimit,
    phonemes: Option<PhonemeRenderOptions>,
}

impl MorphologyJsonSequenceBuilder {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn new(limit: ByteLimit, phonemes: Option<PhonemeRenderOptions>) -> Self {
        Self {
            document: JsonDocument::new(),
            roots: Vec::new(),
            budget: OutputBudget::new(limit),
            limit,
            phonemes,
        }
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok() == (self.roots.len() == old(self.roots.len()) + 1) || ret.is_err())]
    pub(crate) fn push_word(&mut self, word: &WordLike) -> Result<(), OutputError> {
        #[cfg(test)]
        crate::json::record_projection_visit();
        self.start_item()?;
        let root = append_word(&mut self.document, word, self.phonemes)?;
        // Charge before the push. A refused root never enters the accepted roots.
        self.charge(root)?;
        self.roots.push(root);
        Ok(())
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok() == (self.roots.len() == old(self.roots.len()) + 1) || ret.is_err())]
    pub(crate) fn push_error(
        &mut self,
        error: &crate::recovered::MorphologyErrorConstructor,
    ) -> Result<(), OutputError> {
        #[cfg(test)]
        crate::json::record_projection_visit();
        self.start_item()?;
        let mut writer = self.budget.writer();
        serde_json::to_writer(&mut writer, error)
            .map_err(|error| OutputError::from_json(error, self.limit))?;
        let bytes = writer.into_bytes();
        let value = serde_json::from_slice(&bytes)
            .map_err(|error| OutputError::from_json(error, self.limit))?;
        // The budget writer charged the error bytes above, before this push.
        let root = self.document.append_value(value);
        self.roots.push(root);
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    fn start_item(&mut self) -> Result<(), OutputError> {
        charge_bytes(
            &self.budget,
            self.limit,
            if self.roots.is_empty() { b"[" } else { b"," },
        )
    }

    #[requires(root.0 < self.document.nodes.len())]
    #[ensures(true)]
    fn charge(&self, root: JsonHandle) -> Result<(), OutputError> {
        charge_document_root_with_budget(&self.document, root, &self.budget, self.limit)
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|document| document.root().0 < document.nodes.len()) || ret.is_err())]
    pub(crate) fn finish(mut self) -> Result<JsonDocument, OutputError> {
        if self.roots.is_empty() {
            charge_bytes(&self.budget, self.limit, b"[")?;
        }
        charge_bytes(&self.budget, self.limit, b"]")?;
        let root = self.document.push(JsonNode::Array(self.roots));
        Ok(self.document.finish(root))
    }
}

#[invariant(true)]
#[derive(Debug)]
struct ProjectionChargeWriter {
    budget: OutputBudget,
}

impl ProjectionChargeWriter {
    #[requires(true)]
    #[ensures(true)]
    fn new(budget: &OutputBudget) -> Self {
        Self {
            budget: budget.clone(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn charge(&self, bytes: usize) -> io::Result<()> {
        self.budget
            .charge(bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::FileTooLarge, error))
    }
}

impl Write for ProjectionChargeWriter {
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|written| *written == bytes.len()) || ret.is_err())]
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.charge(bytes.len())?;
        Ok(bytes.len())
    }

    #[requires(true)]
    #[ensures(ret.is_ok())]
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[::bityzba::contract_trait]
impl crate::json_writer::JsonByteWriter for ProjectionChargeWriter {
    #[requires(true)]
    #[ensures(true)]
    fn repeat(&mut self, _byte: u8, count: usize) -> io::Result<()> {
        self.charge(count)
    }
}

#[requires(true)]
#[ensures(true)]
fn charge_document(document: &JsonDocument, limit: ByteLimit) -> Result<(), OutputError> {
    charge_document_root(document, document.root(), limit)
}

#[requires(root.0 < document.nodes.len())]
#[ensures(true)]
fn charge_document_root(
    document: &JsonDocument,
    root: JsonHandle,
    limit: ByteLimit,
) -> Result<(), OutputError> {
    charge_document_root_with_budget(document, root, &OutputBudget::new(limit), limit)
}

#[requires(root.0 < document.nodes.len())]
#[ensures(true)]
fn charge_document_root_with_budget(
    document: &JsonDocument,
    root: JsonHandle,
    budget: &OutputBudget,
    limit: ByteLimit,
) -> Result<(), OutputError> {
    crate::json_writer::write_document_root(
        &mut ProjectionChargeWriter::new(budget),
        document,
        root,
        0,
        JsonRenderOptions {
            indent: crate::Indentation::compact(),
            ..JsonRenderOptions::default()
        },
        false,
    )
    .map_err(|error| OutputError::from_json(serde_json::Error::io(error), limit))
}

#[requires(true)]
#[ensures(true)]
fn charge_bytes(budget: &OutputBudget, limit: ByteLimit, bytes: &[u8]) -> Result<(), OutputError> {
    ProjectionChargeWriter::new(budget)
        .write_all(bytes)
        .map_err(|error| OutputError::from_json(serde_json::Error::io(error), limit))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use bityzba::{ensures, invariant, requires};
    use serde::Serialize;

    use super::FlatJsonBuilder;
    use crate::OutputError;
    use crate::json_document::JsonDocument;

    #[invariant(true)]
    #[derive(Debug)]
    struct FailingSerialize;

    impl Serialize for FailingSerialize {
        #[requires(true)]
        #[ensures(true)]
        fn serialize<S: serde::Serializer>(&self, _serializer: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("expected leaf failure"))
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn refused_first_word_counts_one_visit_and_accepts_no_root() {
        let words =
            jbotci_morphology::segment_words_with_modifiers("mi klama").expect("valid morphology");
        crate::json::reset_projection_visits();
        // A limit of one byte pays for the opening bracket. The first word
        // root does not fit, so its charge refuses it.
        let limit = crate::budget::ByteLimit::new(1).unwrap();
        let mut builder = super::MorphologyJsonSequenceBuilder::new(limit, None);
        let result = builder.push_word(&words[0]);
        assert!(
            matches!(result, Err(OutputError::Limit { limit: refused }) if refused == limit),
            "the first word must refuse at its root charge: {result:?}"
        );
        assert_eq!(crate::json::projection_visits(), 1);
        assert!(
            builder.roots.is_empty(),
            "no accepted root stays after a refusal"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn failed_leaf_serialization_is_sticky_through_take_root() {
        let mut document = JsonDocument::new();
        let mut builder = FlatJsonBuilder::new(&mut document, None, None);
        assert!(builder.serialized_handle(&FailingSerialize).is_none());
        assert!(builder.serialized_handle(&"not visited").is_none());
        assert!(
            matches!(builder.take_root(), Err(OutputError::Json(message)) if message.contains("expected leaf failure"))
        );
    }
}
