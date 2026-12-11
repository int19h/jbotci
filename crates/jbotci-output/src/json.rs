//! Compact JSON DOM builders over generated tree traversal.

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, requires};
use jbotci_morphology::{
    Cmavo, PhonemeRenderOptions, Phonemes, TreeNode as MorphologyTreeNode, ValsiUnit,
    ValsiUnitData, WordLike,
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

#[requires(true)]
#[ensures(true)]
pub(crate) fn insert_generated_model_elided_terminators(
    value: &mut Value,
    options: crate::JsonRenderOptions,
) {
    match value {
        Value::Array(items) => {
            for item in items {
                insert_generated_model_elided_terminators(item, options);
            }
        }
        Value::Object(object) => {
            let constructor = if object.len() == 1 {
                object.keys().next().cloned()
            } else {
                None
            };
            if let Some(constructor) = constructor {
                if let Some(inner) = object.get_mut(&constructor) {
                    insert_generated_model_elided_terminators(inner, options);
                    if let Value::Object(fields) = inner {
                        insert_generated_model_elided_terminator_fields(
                            &constructor,
                            fields,
                            options,
                        );
                    }
                }
            } else {
                for child in object.values_mut() {
                    insert_generated_model_elided_terminators(child, options);
                }
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
fn insert_generated_model_elided_terminator_fields(
    constructor: &str,
    fields: &mut Map<String, Value>,
    options: crate::JsonRenderOptions,
) {
    let Some(order) = generated_model_field_order(constructor) else {
        return;
    };
    let mut entries: Vec<(String, Value)> = std::mem::take(fields).into_iter().collect();
    let trailing = entries
        .iter()
        .position(|(key, _)| key == "trailing")
        .map(|pos| entries.remove(pos).1);
    let mut rebuilt = Map::new();
    let mut previous_end = None;
    for (index, field) in order.iter().copied().enumerate() {
        if let Some(pos) = entries.iter().position(|(key, _)| key == field) {
            let (_, mut value) = entries.remove(pos);
            if let Value::Object(prefixed) = &mut value
                && crate::is_prefixed_field_object(prefixed)
            {
                if let Some(prefix) = prefixed.get("prefix") {
                    advance_json_char_end(&mut previous_end, prefix);
                }
                if matches!(prefixed.get("value"), Some(Value::Null)) {
                    let field_ref = FieldRef::new(Some(field), index, false);
                    if let (Some(cmavo), Some(char_end)) = (
                        elidable_terminator_for_absent_field_ref(field_ref),
                        previous_end,
                    ) {
                        if let Some(slot) = prefixed.get_mut("value") {
                            *slot = generated_elided_cmavo_token_value(cmavo, char_end, options);
                        }
                    }
                } else if let Some(inner) = prefixed.get("value") {
                    advance_json_char_end(&mut previous_end, inner);
                }
                rebuilt.insert(field.to_owned(), value);
                continue;
            }
            advance_json_char_end(&mut previous_end, &value);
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
    for (key, value) in entries {
        rebuilt.insert(key, value);
    }
    if let Some(trailing) = trailing {
        rebuilt.insert("trailing".to_owned(), trailing);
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
