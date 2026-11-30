//! Compact JSON DOM builders over generated tree traversal.

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};
use jbotci_morphology::{
    Cmavo, PhonemeRenderOptions, Phonemes, TreeNode as MorphologyTreeNode, WordLike,
};
use jbotci_source::SourceSpan;
use jbotci_syntax::elidable_terminator_for_absent_field_ref;
use jbotci_tree::{FieldRef, TreeVisitor};
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq)]
#[invariant(true)]
struct JsonEntry {
    label: Option<&'static str>,
    value: Value,
}

#[derive(Debug, Clone, PartialEq)]
#[invariant(true)]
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
#[ensures(true)]
pub(crate) fn morphology_word_like_value(
    word_like: &WordLike,
    phonemes: PhonemeRenderOptions,
) -> Value {
    let mut builder = MorphologyJsonBuilder::new(phonemes);
    word_like.visit_in_order(&mut builder);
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
    let mut object: Map<String, Value> = entries
        .into_iter()
        .filter_map(|entry| entry.label.map(|label| (label.to_owned(), entry.value)))
        .collect();
    if let Some(leading_indicators) = object.remove("leading_indicators") {
        object.insert("leading_indicators".to_owned(), leading_indicators);
    }
    object
}

#[requires(true)]
#[ensures(true)]
fn word_fields(entries: Vec<JsonEntry>) -> Map<String, Value> {
    let mut fields = entries_to_object(entries);
    let mut ordered = Map::new();
    for label in ["span", "phonemes", "kind"] {
        if let Some(value) = fields.remove(label) {
            ordered.insert(label.to_owned(), value);
        }
    }
    ordered.extend(fields);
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

#[invariant(true)]
#[invariant(::Array { .. } => true)]
#[invariant(::Object { .. } => true)]
enum ElidedTerminatorFrame {
    Array {
        remaining: std::vec::IntoIter<Value>,
        done: Vec<Value>,
        max_end: Option<usize>,
    },
    Object {
        remaining: serde_json::map::IntoIter,
        current_key: String,
        done: Vec<(String, Value, Option<usize>)>,
        single_key: bool,
    },
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn insert_generated_model_elided_terminators(
    value: &mut Value,
    options: crate::JsonRenderOptions,
) {
    let mut current = std::mem::replace(value, Value::Null);
    let mut stack: Vec<ElidedTerminatorFrame> = Vec::new();
    loop {
        let (mut completed, mut completed_end, mut completed_field_ends) = loop {
            match current {
                Value::Array(items) => {
                    let mut remaining = items.into_iter();
                    if let Some(first) = remaining.next() {
                        stack.push(ElidedTerminatorFrame::Array {
                            remaining,
                            done: Vec::new(),
                            max_end: None,
                        });
                        current = first;
                    } else {
                        break (Value::Array(Vec::new()), None, None);
                    }
                }
                Value::Object(object) => {
                    let single_key = object.len() == 1;
                    let mut remaining = object.into_iter();
                    if let Some((first_key, first_value)) = remaining.next() {
                        stack.push(ElidedTerminatorFrame::Object {
                            remaining,
                            current_key: first_key,
                            done: Vec::new(),
                            single_key,
                        });
                        current = first_value;
                    } else {
                        break (Value::Object(Map::new()), None, Some(Vec::new()));
                    }
                }
                scalar => break (scalar, None, None),
            }
        };

        loop {
            let Some(frame) = stack.pop() else {
                *value = completed;
                return;
            };
            match frame {
                ElidedTerminatorFrame::Array {
                    mut remaining,
                    mut done,
                    mut max_end,
                } => {
                    max_end = max_option_usize(max_end, completed_end);
                    done.push(completed);
                    if let Some(next) = remaining.next() {
                        stack.push(ElidedTerminatorFrame::Array {
                            remaining,
                            done,
                            max_end,
                        });
                        current = next;
                        break;
                    }
                    completed = Value::Array(done);
                    completed_end = max_end;
                    completed_field_ends = None;
                }
                ElidedTerminatorFrame::Object {
                    mut remaining,
                    current_key,
                    mut done,
                    single_key,
                } => {
                    if single_key {
                        if let Value::Object(mut fields) = completed {
                            let child_ends = completed_field_ends.take().unwrap_or_default();
                            insert_generated_model_elided_terminator_fields(
                                &current_key,
                                &mut fields,
                                &child_ends,
                                options,
                            );
                            completed = Value::Object(fields);
                        }
                    }
                    done.push((current_key, completed, completed_end));
                    if let Some((next_key, next_value)) = remaining.next() {
                        stack.push(ElidedTerminatorFrame::Object {
                            remaining,
                            current_key: next_key,
                            done,
                            single_key,
                        });
                        current = next_value;
                        break;
                    }
                    let needs_field_ends = matches!(
                        stack.last(),
                        Some(ElidedTerminatorFrame::Object {
                            single_key: true,
                            ..
                        })
                    );
                    let mut span_end = None;
                    let mut max_end = None;
                    let mut object = Map::with_capacity(done.len());
                    let mut field_ends = needs_field_ends.then(|| Vec::with_capacity(done.len()));
                    for (key, child, child_end) in done {
                        if key == "span" {
                            span_end = span_field_char_end(&child);
                        }
                        max_end = max_option_usize(max_end, child_end);
                        if let Some(field_ends) = field_ends.as_mut() {
                            field_ends.push((key.clone(), child_end));
                        }
                        object.insert(key, child);
                    }
                    completed = Value::Object(object);
                    completed_end = span_end.or(max_end);
                    completed_field_ends = field_ends;
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn max_option_usize(left: Option<usize>, right: Option<usize>) -> Option<usize> {
    match (left, right) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn span_field_char_end(value: &Value) -> Option<usize> {
    let Value::Array(span) = value else {
        return None;
    };
    if span.len() != 2 {
        return None;
    }
    span.get(1)
        .and_then(Value::as_u64)
        .and_then(|end| usize::try_from(end).ok())
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
fn insert_generated_model_elided_terminator_fields(
    constructor: &str,
    fields: &mut Map<String, Value>,
    field_ends: &[(String, Option<usize>)],
    options: crate::JsonRenderOptions,
) {
    let Some(order) = generated_model_field_order(constructor) else {
        return;
    };
    let mut original = std::mem::take(fields);
    let mut rebuilt = Map::new();
    let mut previous_end = None;
    for (index, field) in order.iter().copied().enumerate() {
        if let Some(value) = original.remove(field) {
            let field_end = field_ends
                .iter()
                .find(|(key, _)| key == field)
                .and_then(|(_, end)| *end);
            previous_end = field_end.or(previous_end);
            rebuilt.insert(field.to_owned(), value);
            continue;
        }
        let field_ref = FieldRef::new(Some(field), index, false);
        let Some(cmavo) = elidable_terminator_for_absent_field_ref(field_ref) else {
            continue;
        };
        let Some(char_end) = previous_end else {
            continue;
        };
        rebuilt.insert(
            field.to_owned(),
            generated_elided_cmavo_token_value(cmavo, char_end, options),
        );
    }
    for (key, value) in original {
        rebuilt.insert(key, value);
    }
    *fields = rebuilt;
}

#[requires(!constructor.is_empty())]
#[ensures(ret.is_none_or(|fields| !fields.is_empty()))]
fn generated_model_field_order(constructor: &str) -> Option<&'static [&'static str]> {
    jbotci_syntax::generated_model::GENERATED_MODEL_FIELD_ORDERS
        .iter()
        .find(|order| order.constructor == constructor)
        .map(|order| order.fields)
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn render_phoneme_fields_in_json_value(
    value: &mut Value,
    phonemes: PhonemeRenderOptions,
) {
    let mut pending = vec![value];
    while let Some(current) = pending.pop() {
        match current {
            Value::Array(items) => {
                for item in items.iter_mut().rev() {
                    pending.push(item);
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
                        pending.push(value);
                    }
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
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
    use jbotci_morphology::segment_words_with_modifiers;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_tree_json_matches_existing_compact_shape() {
        for text in [
            "mi klama",
            "zo broda cu melbi",
            "zoi gy hello gy",
            "mi broda zei brode",
        ] {
            let words = segment_words_with_modifiers(text).expect("morphology");
            assert_eq!(
                morphology_json_value(&words, PhonemeRenderOptions::default()),
                compact_json_value(&words).expect("serde compact JSON")
            );
        }
    }
}
