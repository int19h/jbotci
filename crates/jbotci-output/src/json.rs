//! Compact JSON DOM builders over generated tree traversal.

use std::collections::HashMap;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
#[cfg(test)]
use jbotci_morphology::WordLike;
use jbotci_morphology::{
    PhonemeRenderOptions, TreeNode as MorphologyTreeNode, ValsiUnit, ValsiUnitData,
};
use jbotci_source::SourceSpan;
use jbotci_syntax::generated_model::{
    GENERATED_MODEL_FIELD_SCHEMAS, GeneratedModelConstructorSchema,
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
#[cfg(test)]
#[invariant(true)]
struct MorphologyProjection<'a>(&'a [WordLike]);
#[cfg(test)]
impl serde::Serialize for MorphologyProjection<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut sequence = serializer.serialize_seq(Some(self.0.len()))?;
        for word in self.0 {
            #[cfg(test)]
            record_reference_projection_visit();
            sequence.serialize_element(word)?;
        }
        sequence.end()
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn morphology_projection_with_limit(
    words: &[WordLike],
    limit: crate::budget::ByteLimit,
) -> Result<Value, crate::OutputError> {
    crate::compact_json_value_with_limit(&MorphologyProjection(words), limit)
}

#[cfg(test)]
thread_local! {
    static PROJECTION_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static REFERENCE_PROJECTION_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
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
/// The Serde reference count stays separate from the product count. A test
/// can read each attempt count without the other path adding to it.
#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn record_reference_projection_visit() {
    REFERENCE_PROJECTION_VISITS.with(|count| count.set(count.get() + 1));
}
#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn reset_reference_projection_visits() {
    REFERENCE_PROJECTION_VISITS.with(|count| count.set(0));
}
#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn reference_projection_visits() -> usize {
    REFERENCE_PROJECTION_VISITS.with(|count| count.get())
}

#[cfg(test)]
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
    compact_valsi_words_json_value_with_options(words, PhonemeRenderOptions::default())
}

#[requires(true)]
#[ensures(ret.as_array().is_some_and(|items| items.len() == words.len()))]
pub fn compact_valsi_words_json_value_with_options(
    words: &[ValsiUnit],
    phonemes: PhonemeRenderOptions,
) -> Value {
    Value::Array(
        words
            .iter()
            .map(|unit| match unit.as_data() {
                data!(ValsiUnit::PlainWord(word)) => {
                    constructor_value("PlainWord", morphology_node_value(word, phonemes))
                }
                data!(ValsiUnit::YLetterWord { word, .. }) => {
                    let mut document = crate::json_document::JsonDocument::new();
                    let root =
                        crate::json_builder::append_word(&mut document, word, Some(phonemes))
                            .expect("a valsi word serializes");
                    document.finish(root).compact().into_value()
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

#[cfg(test)]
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

#[invariant(!structs.is_empty() && !variants.is_empty())]
struct GeneratedModelSchemaIndex {
    structs: HashMap<&'static str, &'static GeneratedModelConstructorSchema>,
    variants: HashMap<&'static str, &'static GeneratedModelConstructorSchema>,
}

#[cfg(test)]
static GENERATED_MODEL_SCHEMA_INDEX_BUILD_COUNT: AtomicUsize = AtomicUsize::new(0);

#[requires(true)]
#[ensures(
    GENERATED_MODEL_FIELD_SCHEMAS.iter().all(|schema| {
        let representative = if schema.enum_constructor.is_none() {
            ret.structs[schema.constructor]
        } else {
            ret.variants[schema.constructor]
        };
        schema.fields == representative.fields
    }),
    "same-named schemas carry equal field signatures"
)]
fn build_generated_model_schema_index() -> GeneratedModelSchemaIndex {
    let mut structs = HashMap::new();
    let mut variants = HashMap::new();
    for schema in GENERATED_MODEL_FIELD_SCHEMAS {
        if schema.enum_constructor.is_none() {
            structs.insert(schema.constructor, schema);
        } else {
            variants.insert(schema.constructor, schema);
        }
    }
    #[cfg(test)]
    GENERATED_MODEL_SCHEMA_INDEX_BUILD_COUNT.fetch_add(1, Ordering::Relaxed);
    new!(GeneratedModelSchemaIndex { structs, variants })
}

#[requires(true)]
#[ensures(true)]
fn generated_model_schema_index() -> &'static GeneratedModelSchemaIndex {
    static INDEX: jbotci_process_table::ProcessTable<GeneratedModelSchemaIndex> =
        jbotci_process_table::ProcessTable::new(build_generated_model_schema_index);
    &*INDEX
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
pub(crate) fn generated_schema_name(constructor: &str) -> &str {
    constructor.strip_suffix("Syntax").unwrap_or(constructor)
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
pub(crate) fn find_generated_struct_schema(
    constructor: &str,
) -> Option<&'static GeneratedModelConstructorSchema> {
    generated_model_schema_index()
        .structs
        .get(constructor)
        .copied()
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
pub(crate) fn find_generated_schema(
    constructor: &str,
) -> Option<&'static GeneratedModelConstructorSchema> {
    find_generated_struct_schema(constructor).or_else(|| find_generated_variant_schema(constructor))
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
pub(crate) fn find_generated_variant_schema(
    constructor: &str,
) -> Option<&'static GeneratedModelConstructorSchema> {
    generated_model_schema_index()
        .variants
        .get(constructor)
        .copied()
}

#[cfg(any(test, feature = "fixture-test-support"))]
#[requires(true)]
#[ensures(true)]
pub(crate) fn render_phoneme_fields_in_json_value(
    value: &mut Value,
    phonemes: PhonemeRenderOptions,
) {
    let mut pending = vec![value];
    while let Some(value) = pending.pop() {
        match value {
            Value::Array(items) => pending.extend(items),
            Value::Object(object) => {
                for (key, value) in object {
                    if key == "phonemes"
                        && let Value::String(text) = value
                        && let Ok(rendered) =
                            jbotci_morphology::Phonemes::render_canonical(text, phonemes)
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
    use jbotci_morphology::{
        MorphologyOptions, segment_words_with_modifiers,
        segment_words_with_modifiers_with_options_and_source_id,
    };
    use jbotci_syntax::parse_syntax_tree;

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
            let unlimited = crate::budget::ByteLimit::new(usize::MAX).unwrap();
            let options = crate::JsonRenderOptions::default();
            let expected =
                crate::render_compact_json_value_with_limit(&expected, options, unlimited)
                    .expect("render the established shape");
            let actual = crate::compact_morphology_json_string_with_limits(
                &words, options, unlimited, unlimited,
            )
            .expect("flat morphology JSON");
            assert_eq!(actual, expected);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn public_morphology_variants_match_their_main_phoneme_oracles() {
        for mark_stress in [
            jbotci_morphology::StressMark::None,
            jbotci_morphology::StressMark::Caps,
            jbotci_morphology::StressMark::Acute,
        ] {
            for mark_glides in [
                jbotci_morphology::GlideMark::None,
                jbotci_morphology::GlideMark::Breve,
            ] {
                let options = crate::JsonRenderOptions {
                    indent: crate::Indentation::compact(),
                    phonemes: PhonemeRenderOptions {
                        mark_stress,
                        mark_glides,
                    },
                    ..crate::JsonRenderOptions::default()
                };
                for text in ["micyclaxu", "xapcke", "mi klama", "ia"] {
                    let words = segment_words_with_modifiers(text).expect("valid morphology");
                    let unlimited = crate::budget::ByteLimit::new(usize::MAX).unwrap();
                    let expected = morphology_json_value(&words, options.phonemes);
                    let expected =
                        crate::render_compact_json_value_with_limit(&expected, options, unlimited)
                            .expect("unbounded main morphology rendering");
                    assert_eq!(
                        crate::compact_morphology_json_string_with_options(&words, options)
                            .expect("unbounded public morphology"),
                        expected,
                        "with_options changed for {text} with {mark_stress:?} and {mark_glides:?}"
                    );

                    let mut expected = compact_json_value(&words).expect("bounded main Serde");
                    render_phoneme_fields_in_json_value(&mut expected, options.phonemes);
                    let expected =
                        crate::render_compact_json_value_with_limit(&expected, options, unlimited)
                            .expect("bounded main morphology rendering");
                    for actual in [
                        crate::compact_morphology_json_string_with_limit(
                            &words, options, unlimited,
                        )
                        .expect("public morphology with one limit"),
                        crate::compact_morphology_json_string_with_limits(
                            &words, options, unlimited, unlimited,
                        )
                        .expect("public morphology with two limits"),
                    ] {
                        assert_eq!(
                            actual, expected,
                            "bounded morphology changed for {text} with {mark_stress:?} and {mark_glides:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_limits_name_the_reduced_budget_and_stop_visits() {
        let words = segment_words_with_modifiers("mi klama").expect("valid morphology");
        let options = crate::JsonRenderOptions {
            indent: crate::Indentation::compact(),
            ..crate::JsonRenderOptions::default()
        };
        let unlimited = crate::budget::ByteLimit::new(usize::MAX).unwrap();
        let raw_size = crate::budget::bounded_json(&words, unlimited)
            .expect("raw morphology reference")
            .len();
        let full = crate::compact_morphology_json_string_with_limits(
            &words, options, unlimited, unlimited,
        )
        .expect("unlimited morphology");
        let text_size = full.len();
        let exact_text = crate::budget::ByteLimit::new(text_size).unwrap();
        let exact_raw = crate::budget::ByteLimit::new(raw_size).unwrap();
        let decoded = crate::compact_morphology_json_string_with_limits(
            &words, options, exact_text, exact_raw,
        )
        .expect("exact limits accept the morphology");
        assert_eq!(decoded, full);
        let value: Value = serde_json::from_str(&decoded).expect("valid morphology JSON");
        assert!(value.as_array().is_some_and(|items| items.len() == 2));

        let short_raw = crate::budget::ByteLimit::new(raw_size - 1).unwrap();
        assert!(matches!(
            crate::compact_morphology_json_string_with_limits(
                &words, options, exact_text, short_raw,
            ),
            Err(crate::OutputError::Limit { limit }) if limit == short_raw
        ));
        let short_text = crate::budget::ByteLimit::new(text_size - 1).unwrap();
        assert!(matches!(
            crate::compact_morphology_json_string_with_limits(
                &words, options, short_text, exact_raw,
            ),
            Err(crate::OutputError::Limit { limit }) if limit == short_text
        ));

        reset_projection_visits();
        let first_word_raw = crate::budget::bounded_json(&words[0], unlimited)
            .expect("first raw word")
            .len();
        let first_word_limit = crate::budget::ByteLimit::new(first_word_raw).unwrap();
        assert!(matches!(
            crate::compact_morphology_json_string_with_limits(
                &words, options, exact_text, first_word_limit,
            ),
            Err(crate::OutputError::Limit { limit }) if limit == first_word_limit
        ));
        assert_eq!(projection_visits(), 1, "no word is visited after refusal");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn schema_index_builder_runs_once_across_two_renders() {
        let words = segment_words_with_modifiers("mi klama").expect("valid morphology");
        let parsed = parse_syntax_tree(&words)
            .expect("valid syntax")
            .parse_tree
            .as_ref()
            .clone();
        for _ in 0..2 {
            crate::compact_generated_model_json_string_with_options(
                &parsed,
                crate::JsonRenderOptions::default(),
            )
            .expect("compact JSON");
        }
        assert_eq!(
            GENERATED_MODEL_SCHEMA_INDEX_BUILD_COUNT.load(Ordering::Relaxed),
            1
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn compact_valsi_words_json_value_with_options_renders_phoneme_marks_for_all_unit_kinds() {
        let plain_gismu = jbotci_morphology::analyze_valsi("klama")
            .into_data()
            .result
            .into_data()
            .word
            .expect("klama unit");
        let plain_cmavo = jbotci_morphology::analyze_valsi("ia")
            .into_data()
            .result
            .into_data()
            .word
            .expect("ia unit");
        let plain_lujvo = jbotci_morphology::analyze_valsi("jetcybolxada")
            .into_data()
            .result
            .into_data()
            .word
            .expect("jetcybolxada unit");
        let hesitation = jbotci_morphology::analyze_valsi("y")
            .into_data()
            .result
            .into_data()
            .word
            .expect("y unit");
        let lerfu = jbotci_morphology::analyze_valsi("ybu")
            .into_data()
            .result
            .into_data()
            .word
            .expect("ybu unit");
        let units = [plain_gismu, plain_cmavo, plain_lujvo, hesitation, lerfu];

        assert_eq!(
            compact_valsi_words_json_value(&units),
            compact_valsi_words_json_value_with_options(&units, PhonemeRenderOptions::default()),
        );

        let unmarked = compact_valsi_words_json_value_with_options(
            &units,
            PhonemeRenderOptions {
                mark_stress: crate::StressMark::None,
                mark_glides: crate::GlideMark::None,
            },
        );
        assert_eq!(unmarked[0]["PlainWord"]["Gismu"]["phonemes"], "klama");
        assert_eq!(unmarked[1]["PlainWord"]["Cmavo"]["phonemes"], "ia");
        assert_eq!(
            unmarked[2]["PlainWord"]["Lujvo"]["parts"],
            serde_json::json!([
                {"Rafsi": "jetc"},
                {"Hyphen": "y"},
                {"Rafsi": "bolxada"},
            ])
        );
        assert_eq!(unmarked[3]["Hesitation"]["phonemes"], "y");
        assert_eq!(
            unmarked[4]["LerfuWord"]["base"]["PlainWord"]["Cmavo"]["phonemes"],
            "y"
        );
        assert_eq!(unmarked[4]["LerfuWord"]["bu"]["Cmavo"]["phonemes"], "bu");

        let caps = compact_valsi_words_json_value_with_options(
            &units,
            PhonemeRenderOptions {
                mark_stress: crate::StressMark::Caps,
                mark_glides: crate::GlideMark::Breve,
            },
        );
        assert_eq!(caps[0]["PlainWord"]["Gismu"]["phonemes"], "klAma");
        assert_eq!(caps[1]["PlainWord"]["Cmavo"]["phonemes"], "ĭa");
        assert_eq!(
            caps[2]["PlainWord"]["Lujvo"]["parts"][2],
            serde_json::json!({"Rafsi": "bolxAda"})
        );
    }
}
