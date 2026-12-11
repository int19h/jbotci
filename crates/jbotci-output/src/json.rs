//! Compact JSON DOM builders over generated tree traversal.

use std::collections::HashMap;
use std::sync::OnceLock;

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use jbotci_morphology::{
    Cmavo, PhonemeRenderOptions, Phonemes, TreeNode as MorphologyTreeNode, ValsiUnit,
    ValsiUnitData, WordLike,
};
use jbotci_source::SourceSpan;
use jbotci_syntax::elidable_terminator_for_absent_field_ref;
use jbotci_syntax::generated_model::{
    GENERATED_MODEL_FIELD_SCHEMAS, GeneratedModelConstructorSchema, GeneratedModelConstructorShape,
    GeneratedModelFieldSchema,
};
use jbotci_tree::{FieldRef, TreeVisitor};
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq)]
#[invariant(true)]
struct JsonEntry {
    label: Option<&'static str>,
    value: Value,
}

#[derive(Debug, Clone, PartialEq)]
#[invariant(::Node => true)]
#[invariant(::Field => true)]
#[invariant(::Sequence => true)]
enum JsonFrame<N> {
    Node {
        node: N,
        entries: Vec<JsonEntry>,
    },
    Field {
        name: Option<&'static str>,
        values: Vec<Value>,
        nested_entries: Vec<JsonEntry>,
    },
    Sequence {
        items: Vec<Value>,
    },
}

/// Borrow the parser model until the bounded serializer accepts its projection.
#[invariant(true)]
struct MorphologyProjection<'a>(&'a [WordLike]);
impl serde::Serialize for MorphologyProjection<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut sequence = serializer.serialize_seq(Some(self.0.len()))?;
        for word in self.0 {
            #[cfg(test)]
            record_projection_visit();
            sequence.serialize_element(word)?;
        }
        sequence.end()
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn morphology_projection_with_limit(
    words: &[WordLike],
    limit: crate::budget::ByteLimit,
) -> Result<Value, crate::OutputError> {
    crate::compact_json_value_with_limit(&MorphologyProjection(words), limit)
}

#[cfg(test)]
thread_local! { static PROJECTION_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn record_projection_visit() {
    PROJECTION_VISITS.with(|count| count.set(count.get() + 1));
}
#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn reset_projection_visits() {
    PROJECTION_VISITS.with(|count| count.set(0));
}
#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn projection_visits() -> usize {
    PROJECTION_VISITS.with(|count| count.get())
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn morphology_json_value(words: &[WordLike], phonemes: PhonemeRenderOptions) -> Value {
    Value::Array(
        words
            .iter()
            .map(|word_like| morphology_word_like_value(word_like, phonemes))
            .collect(),
    )
}

#[requires(true)]
#[ensures(ret.as_array().is_some_and(|items| items.len() == words.len()))]
pub fn compact_valsi_words_json_value(words: &[ValsiUnit]) -> Value {
    let phonemes = PhonemeRenderOptions::default();
    Value::Array(
        words
            .iter()
            .map(|unit| match unit.as_data() {
                data!(ValsiUnit::PlainWord(word)) => {
                    constructor_value("PlainWord", morphology_node_value(word, phonemes))
                }
                data!(ValsiUnit::YLetterWord { word, .. }) => {
                    morphology_word_like_value(word, phonemes)
                }
                data!(ValsiUnit::Hesitation {
                    phonemes: run,
                    span
                }) => constructor_value(
                    "Hesitation",
                    serde_json::json!({"phonemes": run.render(phonemes), "span": span_value(span)}),
                ),
            })
            .collect(),
    )
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn morphology_word_like_value(
    word_like: &WordLike,
    phonemes: PhonemeRenderOptions,
) -> Value {
    morphology_node_value(word_like, phonemes)
}

#[requires(true)]
#[ensures(true)]
fn morphology_node_value(node: &impl MorphologyTreeNode, phonemes: PhonemeRenderOptions) -> Value {
    let mut builder = MorphologyJsonBuilder::new(phonemes);
    node.visit_in_order(&mut builder);
    builder.finish()
}

#[derive(Debug)]
#[invariant(true)]
struct MorphologyJsonBuilder {
    phonemes: PhonemeRenderOptions,
    stack: Vec<JsonFrame<MorphologyNodeInfo>>,
    root: Option<Value>,
}

impl MorphologyJsonBuilder {
    #[requires(true)]
    #[ensures(ret.phonemes == phonemes)]
    fn new(phonemes: PhonemeRenderOptions) -> Self {
        Self {
            phonemes,
            stack: Vec::new(),
            root: None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn finish(self) -> Value {
        self.root.expect("morphology JSON walk produced a root")
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_value(&mut self, value: Value) {
        push_value(&mut self.stack, &mut self.root, value);
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_entry(&mut self, entry: JsonEntry) {
        push_entry(&mut self.stack, entry);
    }
}

impl<'tree> TreeVisitor<'tree> for MorphologyJsonBuilder {
    type Node = jbotci_morphology::NodeRef<'tree>;
    type Atom = jbotci_morphology::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        self.stack.push(JsonFrame::Node {
            node: MorphologyNodeInfo {
                constructor: node.constructor_name(),
                variant: node.is_variant(),
            },
            entries: Vec::new(),
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, _node: Self::Node) {
        let Some(JsonFrame::Node { node, entries }) = self.stack.pop() else {
            panic!("morphology JSON walker exited a node without entering it");
        };
        let value = node_value(node.constructor, node.variant, entries);
        self.push_value(value);
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, field: FieldRef) {
        self.stack.push(JsonFrame::Field {
            name: field.name,
            values: Vec::new(),
            nested_entries: Vec::new(),
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, _field: FieldRef) {
        let Some(JsonFrame::Field {
            name,
            values,
            nested_entries,
        }) = self.stack.pop()
        else {
            panic!("morphology JSON walker exited a field without entering it");
        };
        let Some(value) = field_value(values, nested_entries) else {
            return;
        };
        if let Some(label) = name {
            self.push_entry(JsonEntry {
                label: Some(label),
                value,
            });
        } else {
            self.push_value(value);
        }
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
            panic!("morphology JSON walker exited a sequence without entering it");
        };
        if !items.is_empty() {
            self.push_value(Value::Array(items));
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        self.push_value(match atom {
            jbotci_morphology::AtomRef::Phonemes(phonemes) => {
                Value::String(phonemes.render(self.phonemes))
            }
            jbotci_morphology::AtomRef::String(text) => Value::String(text.clone()),
            jbotci_morphology::AtomRef::SourceSpan(span) => span_value(span),
            jbotci_morphology::AtomRef::WordSource(source) => span_value(source.span()),
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
struct MorphologyNodeInfo {
    constructor: &'static str,
    variant: bool,
}

#[requires(true)]
#[ensures(true)]
fn push_value<N>(stack: &mut [JsonFrame<N>], root: &mut Option<Value>, value: Value) {
    match stack.last_mut() {
        Some(JsonFrame::Node { entries, .. }) => entries.push(JsonEntry { label: None, value }),
        Some(JsonFrame::Field { values, .. }) => values.push(value),
        Some(JsonFrame::Sequence { items }) => items.push(value),
        None => *root = Some(value),
    }
}

#[requires(true)]
#[ensures(true)]
fn push_entry<N>(stack: &mut [JsonFrame<N>], entry: JsonEntry) {
    match stack.last_mut() {
        Some(JsonFrame::Node { entries, .. }) => entries.push(entry),
        Some(JsonFrame::Field { nested_entries, .. }) => nested_entries.push(entry),
        Some(JsonFrame::Sequence { .. }) | None => {
            panic!("JSON walker produced a labelled field outside a node or field")
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn field_value(values: Vec<Value>, nested_entries: Vec<JsonEntry>) -> Option<Value> {
    if nested_entries.is_empty() {
        return values_to_value(values);
    }
    if nested_entries
        .iter()
        .all(|entry| entry.label == Some("free_modifiers"))
    {
        let mut items = values;
        for entry in nested_entries {
            match entry.value {
                Value::Array(values) => items.extend(values),
                value => items.push(value),
            }
        }
        return (!items.is_empty()).then_some(Value::Array(items));
    }
    let mut object = Map::new();
    if let Some(value) = values_to_value(values) {
        object.insert("value".to_owned(), value);
    }
    for entry in nested_entries {
        if let Some(label) = entry.label {
            object.insert(label.to_owned(), entry.value);
        }
    }
    (!object.is_empty()).then_some(Value::Object(object))
}

#[requires(true)]
#[ensures(true)]
fn values_to_value(values: Vec<Value>) -> Option<Value> {
    match values.len() {
        0 => None,
        1 => values.into_iter().next(),
        _ => Some(Value::Array(values)),
    }
}

#[requires(true)]
#[ensures(true)]
fn node_value(constructor: &'static str, variant: bool, entries: Vec<JsonEntry>) -> Value {
    if variant {
        constructor_value(constructor, variant_payload(constructor, entries))
    } else {
        Value::Object(struct_fields(constructor, entries))
    }
}

#[requires(true)]
#[ensures(true)]
fn variant_payload(constructor: &'static str, mut entries: Vec<JsonEntry>) -> Value {
    if entries.is_empty() {
        return Value::Object(Map::new());
    }
    if let Some(value) = compact_single_payload(constructor, &mut entries) {
        return value;
    }
    if entries.len() == 1 && entries[0].label.is_none() {
        return entries.into_iter().next().expect("length checked").value;
    }
    if entries.iter().all(|entry| entry.label.is_some()) {
        return Value::Object(entries_to_object(entries));
    }
    Value::Array(entries.into_iter().map(|entry| entry.value).collect())
}

#[requires(true)]
#[ensures(true)]
fn compact_single_payload(constructor: &str, entries: &mut Vec<JsonEntry>) -> Option<Value> {
    let field = constructor_single_payload_field(constructor)?;
    if entries.len() == 1 && entries[0].label == Some(field) {
        return Some(entries.pop().expect("length checked").value);
    }
    None
}

#[requires(true)]
#[ensures(ret.is_none_or(|field| !field.is_empty()))]
pub(crate) fn constructor_single_payload_field(constructor: &str) -> Option<&'static str> {
    Some(match constructor {
        "PlainWord" => "word",
        "ForethoughtBridiTailConnection" => "forethought_bridi_tail_connection",
        "Sumti" => "sumti",
        "LinkedSumtiContinuation" => "bei_only_links",
        "RelativeClauses" => "relative_clauses",
        "Mekso" => "mekso",
        "Selbri" => "selbri",
        "Description" => "description",
        "DescriptionConnection" => "description_connection",
        "Abstraction" => "abstraction",
        _ => return None,
    })
}

#[requires(true)]
#[ensures(true)]
fn struct_fields(constructor: &'static str, entries: Vec<JsonEntry>) -> Map<String, Value> {
    if constructor == "Word" {
        return word_fields(entries);
    }
    entries_to_object(entries)
}

#[requires(true)]
#[ensures(true)]
fn entries_to_object(entries: Vec<JsonEntry>) -> Map<String, Value> {
    let mut object = Map::new();
    let mut leading_indicators = None;
    for entry in entries {
        if let Some(label) = entry.label {
            if label == "leading_indicators" {
                leading_indicators = Some(entry.value);
            } else {
                object.insert(label.to_owned(), entry.value);
            }
        }
    }
    if let Some(leading_indicators) = leading_indicators {
        object.insert("leading_indicators".to_owned(), leading_indicators);
    }
    object
}

#[requires(true)]
#[ensures(true)]
fn word_fields(entries: Vec<JsonEntry>) -> Map<String, Value> {
    let mut span = None;
    let mut phonemes = None;
    let mut kind = None;
    let mut rest = Vec::new();
    for entry in entries {
        match entry.label {
            Some("span") => span = Some(entry.value),
            Some("phonemes") => phonemes = Some(entry.value),
            Some("kind") => kind = Some(entry.value),
            Some(other) => rest.push((other.to_owned(), entry.value)),
            None => {}
        }
    }
    let mut ordered = Map::new();
    if let Some(value) = span {
        ordered.insert("span".to_owned(), value);
    }
    if let Some(value) = phonemes {
        ordered.insert("phonemes".to_owned(), value);
    }
    if let Some(value) = kind {
        ordered.insert("kind".to_owned(), value);
    }
    ordered.extend(rest);
    ordered
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn constructor_value(constructor: &str, payload: Value) -> Value {
    Value::Object([(constructor.to_owned(), payload)].into_iter().collect())
}

#[requires(true)]
#[ensures(true)]
fn generated_elided_cmavo_token_value(
    cmavo: Cmavo,
    char_end: usize,
    options: crate::JsonRenderOptions,
) -> Value {
    let phonemes = Phonemes::from_canonical(cmavo.canonical_text().to_owned())
        .expect("cmavo canonical text is valid phoneme text")
        .render(options.phonemes);
    let mut cmavo_fields = Map::new();
    cmavo_fields.insert("phonemes".to_owned(), Value::String(phonemes));
    cmavo_fields.insert(
        "span".to_owned(),
        Value::Array(vec![char_end.into(), char_end.into()]),
    );
    cmavo_fields.insert("elided".to_owned(), Value::Bool(true));

    constructor_value(
        "Plain",
        constructor_value(
            "PlainWord",
            constructor_value("Cmavo", Value::Object(cmavo_fields)),
        ),
    )
}

#[invariant(!structs.is_empty() && !variants.is_empty())]
struct GeneratedModelSchemaIndex {
    structs: HashMap<&'static str, &'static GeneratedModelConstructorSchema>,
    variants: HashMap<&'static str, &'static GeneratedModelConstructorSchema>,
}

#[requires(true)]
#[ensures(true)]
fn generated_model_schema_index() -> &'static GeneratedModelSchemaIndex {
    static INDEX: OnceLock<GeneratedModelSchemaIndex> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut structs = HashMap::new();
        let mut variants = HashMap::new();
        for schema in GENERATED_MODEL_FIELD_SCHEMAS {
            if schema.enum_constructor.is_none() {
                structs.insert(schema.constructor, schema);
            } else {
                variants.insert(schema.constructor, schema);
            }
        }
        new!(GeneratedModelSchemaIndex { structs, variants })
    })
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
fn find_generated_struct_schema(
    constructor: &str,
) -> Option<&'static GeneratedModelConstructorSchema> {
    generated_model_schema_index()
        .structs
        .get(constructor)
        .copied()
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
fn find_generated_variant_schema(
    constructor: &str,
) -> Option<&'static GeneratedModelConstructorSchema> {
    generated_model_schema_index()
        .variants
        .get(constructor)
        .copied()
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn insert_generated_model_elided_terminators(
    value: &mut Value,
    options: crate::JsonRenderOptions,
) {
    let mut previous_end = None;
    insert_elided_in_value(value, Some("Text"), &mut previous_end, options);
}

#[requires(true)]
#[ensures(true)]
fn insert_elided_in_value(
    value: &mut Value,
    expected_struct: Option<&str>,
    previous_end: &mut Option<usize>,
    options: crate::JsonRenderOptions,
) {
    if let Value::Object(object) = value
        && object.len() == 1
        && object.contains_key("Error")
    {
        advance_json_char_end(previous_end, value);
        return;
    }

    if let Some(struct_constructor) = expected_struct {
        let Some(schema) = find_generated_struct_schema(struct_constructor) else {
            advance_json_char_end(previous_end, value);
            return;
        };
        match schema.shape {
            GeneratedModelConstructorShape::TupleNewtype => {
                let field_schema = &schema.fields[0];
                let is_trailing_wrapper = matches!(
                    value,
                    Value::Object(object)
                        if object.contains_key("trailing")
                            && object
                                .keys()
                                .all(|key| key == field_schema.name || key == "trailing")
                );
                if is_trailing_wrapper {
                    if let Value::Object(object) = value {
                        if let Some(field_val) = object.get_mut(field_schema.name) {
                            process_recovered_field_slot(
                                field_val,
                                field_schema,
                                previous_end,
                                options,
                            );
                        }
                        if let Some(trailing_val) = object.get("trailing") {
                            advance_json_char_end(previous_end, trailing_val);
                        }
                    }
                } else if matches!(value, Value::Object(object) if object.is_empty())
                    && field_schema.is_optional
                {
                    // Compacted empty optional newtype (e.g. `TaggedElidedSumti(None)` -> `{}`).
                } else {
                    process_recovered_field_slot(value, field_schema, previous_end, options);
                }
            }
            GeneratedModelConstructorShape::NamedStruct => {
                let Value::Object(fields) = value else {
                    advance_json_char_end(previous_end, value);
                    return;
                };
                insert_elided_in_schema_fields(
                    schema.constructor,
                    schema.fields,
                    fields,
                    previous_end,
                    options,
                );
            }
            GeneratedModelConstructorShape::DispatchVariant => {
                advance_json_char_end(previous_end, value);
            }
        }
        return;
    }

    match value {
        Value::Object(object) => {
            if object.len() == 1 {
                let constructor = object.keys().next().cloned().expect("len checked");
                if let Some(variant_schema) = find_generated_variant_schema(&constructor) {
                    if let Some(inner) = object.get_mut(&constructor) {
                        insert_elided_in_dispatch_variant(
                            variant_schema,
                            inner,
                            previous_end,
                            options,
                        );
                    }
                    return;
                }
            }
            if let Some(end) = direct_span_char_end(object) {
                if !matches!(object.get("elided"), Some(Value::Bool(true))) {
                    *previous_end = Some(end);
                }
                return;
            }
            for child in object.values_mut() {
                insert_elided_in_value(child, None, previous_end, options);
            }
        }
        Value::Array(items) => {
            for item in items {
                insert_elided_in_value(item, None, previous_end, options);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

#[requires(true)]
#[ensures(true)]
fn insert_elided_in_dispatch_variant(
    variant_schema: &'static GeneratedModelConstructorSchema,
    inner: &mut Value,
    previous_end: &mut Option<usize>,
    options: crate::JsonRenderOptions,
) {
    if variant_schema.fields.len() == 1 && variant_schema.fields[0].positional {
        process_recovered_field_slot(inner, &variant_schema.fields[0], previous_end, options);
        return;
    }
    if variant_schema.fields.len() == 1
        && let Some(single_field) = constructor_single_payload_field(variant_schema.constructor)
    {
        let field_schema = &variant_schema.fields[0];
        let is_uncompacted_fields_obj = matches!(
            inner,
            Value::Object(map)
                if (map.contains_key(single_field) || map.contains_key("trailing"))
                    && map
                        .keys()
                        .all(|key| key == single_field || key == "trailing")
        );
        if is_uncompacted_fields_obj {
            if let Value::Object(fields) = inner {
                insert_elided_in_schema_fields(
                    variant_schema.constructor,
                    variant_schema.fields,
                    fields,
                    previous_end,
                    options,
                );
            }
        } else {
            process_recovered_field_slot(inner, field_schema, previous_end, options);
        }
        return;
    }
    if let Value::Object(fields) = inner {
        insert_elided_in_schema_fields(
            variant_schema.constructor,
            variant_schema.fields,
            fields,
            previous_end,
            options,
        );
    } else {
        advance_json_char_end(previous_end, inner);
    }
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
fn insert_elided_in_schema_fields(
    constructor: &str,
    schema_fields: &'static [GeneratedModelFieldSchema],
    fields: &mut Map<String, Value>,
    previous_end: &mut Option<usize>,
    options: crate::JsonRenderOptions,
) {
    let mut entries: Vec<(String, Value)> = std::mem::take(fields).into_iter().collect();
    let trailing = entries
        .iter()
        .position(|(key, _)| key == "trailing")
        .map(|pos| entries.remove(pos).1);
    let mut deferred_leading_indicators = None;
    let mut rebuilt = Map::new();

    for field_schema in schema_fields {
        let field = field_schema.name;
        if let Some(pos) = entries.iter().position(|(key, _)| key == field) {
            let (_, mut value) = entries.remove(pos);
            process_recovered_field_slot(&mut value, field_schema, previous_end, options);
            if constructor == "Text" && field == "leading_indicators" {
                deferred_leading_indicators = Some(value);
            } else {
                rebuilt.insert(field.to_owned(), value);
            }
            continue;
        }
        let field_ref = FieldRef::new(
            (!field_schema.positional).then_some(field),
            field_schema.model_index,
            field_schema.primary,
        );
        let Some(cmavo) = elidable_terminator_for_absent_field_ref(field_ref) else {
            continue;
        };
        let Some(char_end) = *previous_end else {
            continue;
        };
        rebuilt.insert(
            field.to_owned(),
            generated_elided_cmavo_token_value(cmavo, char_end, options),
        );
    }
    for (key, mut value) in entries {
        insert_elided_in_value(&mut value, None, previous_end, options);
        rebuilt.insert(key, value);
    }
    if let Some(leading_indicators) = deferred_leading_indicators {
        rebuilt.insert("leading_indicators".to_owned(), leading_indicators);
    }
    if let Some(trailing) = trailing {
        advance_json_char_end(previous_end, &trailing);
        rebuilt.insert("trailing".to_owned(), trailing);
    }
    *fields = rebuilt;
}

#[requires(true)]
#[ensures(true)]
fn process_recovered_field_slot(
    slot: &mut Value,
    field_schema: &'static GeneratedModelFieldSchema,
    previous_end: &mut Option<usize>,
    options: crate::JsonRenderOptions,
) {
    if let Value::Object(prefixed) = slot
        && crate::is_prefixed_field_object(prefixed)
    {
        if let Some(prefix) = prefixed.get("prefix") {
            advance_json_char_end(previous_end, prefix);
        }
        if matches!(prefixed.get("value"), Some(Value::Null)) {
            let field_ref = FieldRef::new(
                (!field_schema.positional).then_some(field_schema.name),
                field_schema.model_index,
                field_schema.primary,
            );
            if let (Some(cmavo), Some(char_end)) = (
                elidable_terminator_for_absent_field_ref(field_ref),
                *previous_end,
            ) && let Some(val_slot) = prefixed.get_mut("value")
            {
                *val_slot = generated_elided_cmavo_token_value(cmavo, char_end, options);
            }
        } else if let Some(inner) = prefixed.get_mut("value") {
            process_clean_field_payload(inner, field_schema, previous_end, options);
        }
        return;
    }
    process_clean_field_payload(slot, field_schema, previous_end, options);
}

#[requires(true)]
#[ensures(true)]
fn process_clean_field_payload(
    payload: &mut Value,
    field_schema: &'static GeneratedModelFieldSchema,
    previous_end: &mut Option<usize>,
    options: crate::JsonRenderOptions,
) {
    if let Value::Object(object) = payload
        && object.len() == 1
        && object.contains_key("Error")
    {
        advance_json_char_end(previous_end, payload);
        return;
    }
    if field_schema.is_chain {
        if let Value::Object(chain_obj) = payload {
            if let Some(first) = chain_obj.get_mut("first") {
                insert_elided_in_value(
                    first,
                    field_schema.value_struct_constructor,
                    previous_end,
                    options,
                );
            }
            if let Some(Value::Array(links)) = chain_obj.get_mut("links") {
                for link in links {
                    insert_elided_in_value(
                        link,
                        field_schema.chain_link_struct_constructor,
                        previous_end,
                        options,
                    );
                }
            }
        } else {
            advance_json_char_end(previous_end, payload);
        }
        return;
    }
    if field_schema.is_sequence {
        if let Value::Array(items) = payload {
            for item in items {
                process_single_element_payload(
                    item,
                    field_schema.has_with_free_modifiers,
                    field_schema.value_struct_constructor,
                    previous_end,
                    options,
                );
            }
        } else {
            advance_json_char_end(previous_end, payload);
        }
        return;
    }
    process_single_element_payload(
        payload,
        field_schema.has_with_free_modifiers,
        field_schema.value_struct_constructor,
        previous_end,
        options,
    );
}

#[requires(true)]
#[ensures(true)]
fn process_single_element_payload(
    element: &mut Value,
    has_with_free_modifiers: bool,
    target_struct: Option<&str>,
    previous_end: &mut Option<usize>,
    options: crate::JsonRenderOptions,
) {
    if has_with_free_modifiers && let Value::Array(wfm_items) = element {
        if let Some((base, modifiers)) = wfm_items.split_first_mut() {
            insert_elided_in_value(base, target_struct, previous_end, options);
            for modifier in modifiers {
                insert_elided_in_value(modifier, None, previous_end, options);
            }
        }
        return;
    }
    insert_elided_in_value(element, target_struct, previous_end, options);
}

#[requires(true)]
#[ensures(true)]
fn advance_json_char_end(previous_end: &mut Option<usize>, value: &Value) {
    match value {
        Value::Array(items) => {
            for item in items {
                advance_json_char_end(previous_end, item);
            }
        }
        Value::Object(object) => {
            if object.len() == 1
                && let Some(error) = object.get("Error")
            {
                *previous_end = (*previous_end).max(json_max_char_end_position(error));
                return;
            }
            if let Some(end) = direct_span_char_end(object) {
                if !matches!(object.get("elided"), Some(Value::Bool(true))) {
                    *previous_end = Some(end);
                }
                return;
            }
            for child in object.values() {
                advance_json_char_end(previous_end, child);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

#[requires(true)]
#[ensures(true)]
fn direct_span_char_end(object: &Map<String, Value>) -> Option<usize> {
    let Value::Array(span) = object.get("span")? else {
        return None;
    };
    if span.len() != 2 {
        return None;
    }
    usize::try_from(span.get(1)?.as_u64()?).ok()
}

#[requires(true)]
#[ensures(true)]
fn json_max_char_end_position(value: &Value) -> Option<usize> {
    match value {
        Value::Array(items) => items.iter().filter_map(json_max_char_end_position).max(),
        Value::Object(object) => {
            if let Some(end) = direct_span_char_end(object) {
                return Some(end);
            }
            object.values().filter_map(json_max_char_end_position).max()
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => None,
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn render_phoneme_fields_in_json_value(
    value: &mut Value,
    phonemes: PhonemeRenderOptions,
) {
    match value {
        Value::Array(items) => {
            for item in items {
                render_phoneme_fields_in_json_value(item, phonemes);
            }
        }
        Value::Object(object) => {
            for (key, value) in object {
                if key == "phonemes"
                    && let Value::String(text) = value
                    && let Ok(rendered) = Phonemes::render_canonical(text, phonemes)
                {
                    *text = rendered;
                } else {
                    render_phoneme_fields_in_json_value(value, phonemes);
                }
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

#[requires(span.char_start <= span.char_end)]
#[ensures(true)]
fn span_value(span: &SourceSpan) -> Value {
    Value::Array(vec![span.char_start.into(), span.char_end.into()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compact_json_value;
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};
    use jbotci_morphology::{
        MorphologyOptions, segment_words_with_modifiers_with_options_and_source_id,
    };

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_tree_json_matches_existing_compact_shape() {
        for (text, dialect) in [
            ("mi klama", None),
            ("zo broda cu melbi", None),
            ("zoi gy hello gy", None),
            ("mi broda zei brode", None),
            ("mi viska ko'oi", Some("((ko'oi -> lo ba'e mlatu ku))")),
        ] {
            let mut options = MorphologyOptions::default();
            if let Some(dialect) = dialect {
                let dialect = jbotci_dialect::parse_dialect_definition(dialect).unwrap();
                options = options.with_dialect_definition(&dialect);
            }
            let cancellation = jbotci_interrupt::CancellationToken::trip_after_checks(1_000_000);
            let options = options.with_cancellation(&cancellation);
            let words =
                segment_words_with_modifiers_with_options_and_source_id(text, &options, None)
                    .expect("morphology");
            let expected = morphology_json_value(&words, PhonemeRenderOptions::default());
            assert_eq!(
                compact_json_value(&words).expect("serde compact JSON"),
                expected
            );
            assert_eq!(
                morphology_projection_with_limit(
                    &words,
                    crate::budget::ByteLimit::new(8192).unwrap()
                )
                .expect("bounded compact JSON"),
                expected,
            );
        }
    }
}
