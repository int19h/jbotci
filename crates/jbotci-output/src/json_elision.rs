use std::collections::BTreeMap;

use bityzba::{invariant, requires};
use jbotci_morphology::{Cmavo, PhonemeRenderOptions, Phonemes};
use jbotci_syntax::elidable_terminator_for_absent_field_ref;
use jbotci_syntax::generated_model::{
    GeneratedModelConstructorSchema, GeneratedModelConstructorShape, GeneratedModelFieldSchema,
};
use jbotci_tree::FieldRef;

use crate::JsonRenderOptions;
use crate::json_document::{JsonDocument, JsonHandle, JsonNode};

#[invariant(true)]
#[derive(Debug, Clone, Copy)]
struct ElidedSpec {
    cmavo: Cmavo,
    char_end: usize,
}

#[invariant(true)]
#[derive(Debug, Default)]
struct ElisionActions {
    named: BTreeMap<JsonHandle, &'static GeneratedModelConstructorSchema>,
    insert: BTreeMap<(JsonHandle, &'static str), ElidedSpec>,
    tuple_insert: BTreeMap<JsonHandle, (&'static str, ElidedSpec)>,
    replace: BTreeMap<JsonHandle, ElidedSpec>,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, Default)]
struct SpanSummary {
    advance: Option<usize>,
    independent: bool,
    max: Option<usize>,
}

#[requires(true)]
#[ensures(ret.root.0 < ret.nodes.len())]
pub(crate) fn insert_elided_terminators(
    document: &JsonDocument,
    options: JsonRenderOptions,
) -> JsonDocument {
    let summaries = span_summaries(document);
    let mut actions = ElisionActions::default();
    let mut previous_end = None;
    let mut steps = vec![InsertStep::Value {
        handle: document.root(),
        expected_struct: Some("Text"),
    }];
    while let Some(step) = steps.pop() {
        match step {
            InsertStep::Value {
                handle,
                expected_struct,
            } => insert_value(
                document,
                &summaries,
                &mut previous_end,
                &mut steps,
                handle,
                expected_struct,
            ),
            InsertStep::RecoveredField { handle, schema } => {
                if let JsonNode::Object(fields) = document.node(handle)
                    && is_prefixed_field_object(document, fields)
                {
                    if let Some(prefix) = object_field(fields, "prefix") {
                        advance(document, &summaries, &mut previous_end, prefix);
                    }
                    if let Some(value) = object_field(fields, "value") {
                        steps.push(InsertStep::CleanField {
                            handle: value,
                            schema,
                        });
                    }
                } else {
                    steps.push(InsertStep::CleanField { handle, schema });
                }
            }
            InsertStep::CleanField { handle, schema } => {
                if is_error_object(document, handle) {
                    advance(document, &summaries, &mut previous_end, handle);
                    continue;
                }
                if matches!(document.node(handle), JsonNode::Null) && schema.is_optional {
                    if let Some(spec) = elided_field_value(schema, previous_end, options) {
                        actions.replace.insert(handle, spec);
                    }
                    continue;
                }
                if schema.is_chain {
                    if let JsonNode::Object(fields) = document.node(handle) {
                        if let Some(links) = object_field(fields, "links") {
                            if let JsonNode::Array(links) = document.node(links) {
                                for link in links.iter().rev() {
                                    steps.push(InsertStep::Value {
                                        handle: *link,
                                        expected_struct: schema.chain_link_struct_constructor,
                                    });
                                }
                            }
                        }
                        if let Some(first) = object_field(fields, "first") {
                            steps.push(InsertStep::Value {
                                handle: first,
                                expected_struct: schema.value_struct_constructor,
                            });
                        }
                    } else {
                        advance(document, &summaries, &mut previous_end, handle);
                    }
                    continue;
                }
                if schema.is_sequence {
                    if let JsonNode::Array(items) = document.node(handle) {
                        for item in items.iter().rev() {
                            steps.push(InsertStep::SingleElement {
                                handle: *item,
                                has_with_free_modifiers: schema.has_with_free_modifiers,
                                target_struct: schema.value_struct_constructor,
                            });
                        }
                    } else {
                        advance(document, &summaries, &mut previous_end, handle);
                    }
                    continue;
                }
                steps.push(InsertStep::SingleElement {
                    handle,
                    has_with_free_modifiers: schema.has_with_free_modifiers,
                    target_struct: schema.value_struct_constructor,
                });
            }
            InsertStep::SingleElement {
                handle,
                has_with_free_modifiers,
                target_struct,
            } => {
                if has_with_free_modifiers && let JsonNode::Array(items) = document.node(handle) {
                    if let Some((base, modifiers)) = items.split_first() {
                        for modifier in modifiers.iter().rev() {
                            steps.push(InsertStep::Value {
                                handle: *modifier,
                                expected_struct: None,
                            });
                        }
                        steps.push(InsertStep::Value {
                            handle: *base,
                            expected_struct: target_struct,
                        });
                    }
                } else {
                    steps.push(InsertStep::Value {
                        handle,
                        expected_struct: target_struct,
                    });
                }
            }
            InsertStep::MissingField { handle, schema } => {
                if let Some(spec) = elided_field_value(schema, previous_end, options) {
                    actions.insert.insert((handle, schema.name), spec);
                }
            }
            InsertStep::TupleMissingField { handle, schema } => {
                if let Some(spec) = elided_field_value(schema, previous_end, options) {
                    actions.tuple_insert.insert(handle, (schema.name, spec));
                }
            }
            InsertStep::Advance { handle } => {
                advance(document, &summaries, &mut previous_end, handle);
            }
            InsertStep::SchemaFields { handle, schema } => {
                let JsonNode::Object(fields) = document.node(handle) else {
                    advance(document, &summaries, &mut previous_end, handle);
                    continue;
                };
                actions.named.insert(handle, schema);
                if let Some(trailing) = object_field(fields, "trailing") {
                    steps.push(InsertStep::Advance { handle: trailing });
                }
                for (key, child) in fields.iter().rev() {
                    if key != "trailing" && !schema.fields.iter().any(|field| field.name == key) {
                        steps.push(InsertStep::Value {
                            handle: *child,
                            expected_struct: None,
                        });
                    }
                }
                for field in schema.fields.iter().rev() {
                    if let Some(child) = object_field(fields, field.name) {
                        steps.push(InsertStep::RecoveredField {
                            handle: child,
                            schema: field,
                        });
                    } else {
                        steps.push(InsertStep::MissingField {
                            handle,
                            schema: field,
                        });
                    }
                }
            }
        }
    }
    transform(document, actions, options)
}

#[invariant(::Value { .. } => true)]
#[invariant(::RecoveredField { .. } => true)]
#[invariant(::CleanField { .. } => true)]
#[invariant(::SingleElement { .. } => true)]
#[invariant(::MissingField { .. } => true)]
#[invariant(::TupleMissingField { .. } => true)]
#[invariant(::Advance { .. } => true)]
#[invariant(::SchemaFields { .. } => true)]
#[derive(Debug, Clone, Copy)]
enum InsertStep {
    Value {
        handle: JsonHandle,
        expected_struct: Option<&'static str>,
    },
    RecoveredField {
        handle: JsonHandle,
        schema: &'static GeneratedModelFieldSchema,
    },
    CleanField {
        handle: JsonHandle,
        schema: &'static GeneratedModelFieldSchema,
    },
    SingleElement {
        handle: JsonHandle,
        has_with_free_modifiers: bool,
        target_struct: Option<&'static str>,
    },
    MissingField {
        handle: JsonHandle,
        schema: &'static GeneratedModelFieldSchema,
    },
    TupleMissingField {
        handle: JsonHandle,
        schema: &'static GeneratedModelFieldSchema,
    },
    Advance {
        handle: JsonHandle,
    },
    SchemaFields {
        handle: JsonHandle,
        schema: &'static GeneratedModelConstructorSchema,
    },
}

#[requires(true)]
#[ensures(true)]
fn insert_value(
    document: &JsonDocument,
    summaries: &[SpanSummary],
    previous_end: &mut Option<usize>,
    steps: &mut Vec<InsertStep>,
    handle: JsonHandle,
    expected_struct: Option<&'static str>,
) {
    if is_error_object(document, handle) {
        advance(document, summaries, previous_end, handle);
        return;
    }
    if let Some(constructor) = expected_struct {
        let Some(schema) = crate::json::find_generated_struct_schema(constructor) else {
            advance(document, summaries, previous_end, handle);
            return;
        };
        match schema.shape {
            GeneratedModelConstructorShape::TupleNewtype => {
                let field = &schema.fields[0];
                let is_trailing_wrapper = matches!(
                    document.node(handle),
                    JsonNode::Object(fields)
                        if object_field(fields, "trailing").is_some()
                            && fields.iter().all(|(key, _)| key == &field.name || key == "trailing")
                );
                if is_trailing_wrapper {
                    let JsonNode::Object(fields) = document.node(handle) else {
                        unreachable!()
                    };
                    if let Some(trailing) = object_field(fields, "trailing") {
                        steps.push(InsertStep::Advance { handle: trailing });
                    }
                    if let Some(child) = object_field(fields, field.name) {
                        steps.push(InsertStep::RecoveredField {
                            handle: child,
                            schema: field,
                        });
                    } else {
                        steps.push(InsertStep::TupleMissingField {
                            handle,
                            schema: field,
                        });
                    }
                } else {
                    steps.push(InsertStep::RecoveredField {
                        handle,
                        schema: field,
                    });
                }
            }
            GeneratedModelConstructorShape::NamedStruct => {
                steps.push(InsertStep::SchemaFields { handle, schema });
            }
            GeneratedModelConstructorShape::DispatchVariant => unreachable!(),
        }
        return;
    }

    match document.node(handle) {
        JsonNode::Object(fields) => {
            if fields.len() == 1 {
                let constructor = &fields[0].0;
                if let Some(variant) = crate::json::find_generated_variant_schema(constructor) {
                    steps.push(InsertStep::RecoveredField {
                        handle: fields[0].1,
                        schema: &variant.fields[0],
                    });
                    return;
                }
            }
            if let Some((end, elided)) = direct_span_char_end(document, fields) {
                if !elided {
                    *previous_end = Some(end);
                }
                return;
            }
            for child in fields.iter().rev() {
                steps.push(InsertStep::Value {
                    handle: child.1,
                    expected_struct: None,
                });
            }
        }
        JsonNode::Array(items) => {
            for item in items.iter().rev() {
                steps.push(InsertStep::Value {
                    handle: *item,
                    expected_struct: None,
                });
            }
        }
        JsonNode::Null | JsonNode::Bool(_) | JsonNode::Number(_) | JsonNode::String(_) => {}
    }
}

#[requires(true)]
#[ensures(true)]
fn transform(
    document: &JsonDocument,
    actions: ElisionActions,
    options: JsonRenderOptions,
) -> JsonDocument {
    let mut result = JsonDocument::new();
    let mut mapped = Vec::with_capacity(document.nodes.len());
    for index in 0..document.nodes.len() {
        let source = JsonHandle(index);
        if let Some(spec) = actions.replace.get(&source) {
            let value = push_elided_token(&mut result, *spec, options);
            mapped.push(Some(value));
            continue;
        }
        let value = match document.node(source) {
            JsonNode::Null => result.push(JsonNode::Null),
            JsonNode::Bool(value) => result.push(JsonNode::Bool(*value)),
            JsonNode::Number(value) => result.push(JsonNode::Number(value.clone())),
            JsonNode::String(value) => result.push(JsonNode::String(value.clone())),
            JsonNode::Array(items) => {
                let items = items
                    .iter()
                    .map(|child| mapped[child.0].expect("child transformed before parent"))
                    .collect();
                result.push(JsonNode::Array(items))
            }
            JsonNode::Object(fields) => {
                if is_prefixed_field_object(document, fields) {
                    result.push(JsonNode::Object(transform_fields(fields, &mapped)))
                } else if let Some(schema) = actions.named.get(&source) {
                    transform_named_object(
                        &actions,
                        &mut result,
                        &mapped,
                        fields,
                        schema,
                        source,
                        options,
                    )
                } else if let Some((name, spec)) = actions.tuple_insert.get(&source) {
                    let mut fields = transform_fields(fields, &mapped);
                    fields.insert(
                        0,
                        (
                            (*name).to_owned(),
                            push_elided_token(&mut result, *spec, options),
                        ),
                    );
                    result.push(JsonNode::Object(fields))
                } else {
                    result.push(JsonNode::Object(transform_fields(fields, &mapped)))
                }
            }
        };
        mapped.push(Some(value));
    }
    result.finish(mapped[document.root().0].expect("root transformed"))
}

#[requires(true)]
#[ensures(ret.0 < result.nodes.len())]
fn transform_named_object(
    actions: &ElisionActions,
    result: &mut JsonDocument,
    mapped: &[Option<JsonHandle>],
    fields: &[(String, JsonHandle)],
    schema: &GeneratedModelConstructorSchema,
    source: JsonHandle,
    options: JsonRenderOptions,
) -> JsonHandle {
    let mut entries = Vec::new();
    let mut deferred_leading = None;
    for field in schema.fields {
        if let Some(child) = object_field(fields, field.name) {
            let child = mapped[child.0].expect("field transformed before parent");
            if schema.constructor == "Text" && field.name == "leading_indicators" {
                deferred_leading = Some(child);
            } else {
                entries.push((field.name.to_owned(), child));
            }
        } else if let Some(spec) = actions.insert.get(&(source, field.name)) {
            entries.push((
                field.name.to_owned(),
                push_elided_token(result, *spec, options),
            ));
        }
    }
    for (key, child) in fields {
        if key != "trailing" && !schema.fields.iter().any(|field| field.name == key) {
            entries.push((key.clone(), mapped[child.0].expect("leftover transformed")));
        }
    }
    if let Some(child) = deferred_leading {
        entries.push(("leading_indicators".to_owned(), child));
    }
    if let Some(child) = object_field(fields, "trailing") {
        entries.push((
            "trailing".to_owned(),
            mapped[child.0].expect("trailing transformed"),
        ));
    }
    result.push(JsonNode::Object(entries))
}

#[requires(fields.iter().all(|(_, child)| child.0 < mapped.len()))]
#[ensures(true)]
fn transform_fields(
    fields: &[(String, JsonHandle)],
    mapped: &[Option<JsonHandle>],
) -> Vec<(String, JsonHandle)> {
    fields
        .iter()
        .map(|(key, child)| {
            (
                key.clone(),
                mapped[child.0].expect("child transformed before parent"),
            )
        })
        .collect()
}

#[requires(true)]
#[ensures(ret.0 < result.nodes.len())]
fn push_elided_token(
    result: &mut JsonDocument,
    spec: ElidedSpec,
    options: JsonRenderOptions,
) -> JsonHandle {
    let phonemes = Phonemes::from_canonical(spec.cmavo.canonical_text().to_owned())
        .expect("cmavo canonical text is valid phoneme text")
        .render(options.phonemes);
    let phonemes = result.push(JsonNode::String(phonemes));
    let start = result.push(JsonNode::Number(spec.char_end.into()));
    let end = result.push(JsonNode::Number(spec.char_end.into()));
    let span = result.push(JsonNode::Array(vec![start, end]));
    let elided = result.push(JsonNode::Bool(true));
    let cmavo_fields = result.push(JsonNode::Object(vec![
        ("phonemes".to_owned(), phonemes),
        ("span".to_owned(), span),
        ("elided".to_owned(), elided),
    ]));
    let cmavo = result.push(JsonNode::Object(vec![("Cmavo".to_owned(), cmavo_fields)]));
    let plain_word = result.push(JsonNode::Object(vec![("PlainWord".to_owned(), cmavo)]));
    result.push(JsonNode::Object(vec![("Plain".to_owned(), plain_word)]))
}

#[requires(true)]
#[ensures(true)]
fn elided_field_value(
    field: &GeneratedModelFieldSchema,
    previous_end: Option<usize>,
    options: JsonRenderOptions,
) -> Option<ElidedSpec> {
    let field_ref = if field.positional {
        FieldRef::positional_with_name(field.name, field.model_index, field.primary)
    } else {
        FieldRef::new(Some(field.name), field.model_index, field.primary)
    };
    let cmavo = elidable_terminator_for_absent_field_ref(field_ref)?;
    let _ = options;
    Some(ElidedSpec {
        cmavo,
        char_end: previous_end?,
    })
}

#[requires(true)]
#[ensures(true)]
fn is_error_object(document: &JsonDocument, handle: JsonHandle) -> bool {
    matches!(document.node(handle), JsonNode::Object(fields) if fields.len() == 1 && fields[0].0 == "Error")
}

#[requires(fields.iter().all(|(_, child)| child.0 < document.nodes.len()))]
#[ensures(true)]
fn is_prefixed_field_object(document: &JsonDocument, fields: &[(String, JsonHandle)]) -> bool {
    fields.len() == 2
        && object_field(fields, "prefix").is_some_and(
            |prefix| matches!(document.node(prefix), JsonNode::Array(items) if !items.is_empty()),
        )
        && object_field(fields, "value").is_some()
}

#[requires(true)]
#[ensures(true)]
fn object_field(fields: &[(String, JsonHandle)], name: &str) -> Option<JsonHandle> {
    fields
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, child)| *child)
}

#[requires(fields.iter().all(|(_, child)| child.0 < document.nodes.len()))]
#[ensures(true)]
fn direct_span_char_end(
    document: &JsonDocument,
    fields: &[(String, JsonHandle)],
) -> Option<(usize, bool)> {
    let span = object_field(fields, "span")?;
    let JsonNode::Array(span) = document.node(span) else {
        return None;
    };
    if span.len() != 2 {
        return None;
    }
    let JsonNode::Number(end) = document.node(span[1]) else {
        return None;
    };
    let end = usize::try_from(end.as_u64()?).ok()?;
    let elided = matches!(object_field(fields, "elided"), Some(handle) if matches!(document.node(handle), JsonNode::Bool(true)));
    Some((end, elided))
}

#[requires(true)]
#[ensures(true)]
fn advance(
    document: &JsonDocument,
    summaries: &[SpanSummary],
    previous_end: &mut Option<usize>,
    handle: JsonHandle,
) {
    let summary = summaries[handle.0];
    if summary.independent {
        *previous_end = summary.advance;
    } else {
        *previous_end = (*previous_end).max(summary.advance);
    }
    let _ = document;
}

#[requires(document.root.0 < document.nodes.len())]
#[ensures(ret.len() == document.nodes.len())]
fn span_summaries(document: &JsonDocument) -> Vec<SpanSummary> {
    let mut summaries = Vec::with_capacity(document.nodes.len());
    for node in &document.nodes {
        let summary = match node {
            JsonNode::Null | JsonNode::Bool(_) | JsonNode::Number(_) | JsonNode::String(_) => {
                SpanSummary::default()
            }
            JsonNode::Array(items) => {
                items.iter().fold(SpanSummary::default(), |current, child| {
                    compose_summary(current, summaries[child.0])
                })
            }
            JsonNode::Object(fields) => {
                if fields.len() == 1 && fields[0].0 == "Error" {
                    let child = summaries[fields[0].1.0];
                    SpanSummary {
                        advance: child.max,
                        independent: false,
                        max: child.max,
                    }
                } else if let Some((end, elided)) = direct_span_char_end(document, fields) {
                    SpanSummary {
                        advance: (!elided).then_some(end),
                        independent: !elided,
                        max: Some(end),
                    }
                } else {
                    fields
                        .iter()
                        .fold(SpanSummary::default(), |current, (_, child)| {
                            compose_summary(current, summaries[child.0])
                        })
                }
            }
        };
        summaries.push(summary);
    }
    summaries
}

#[requires(true)]
#[ensures(true)]
fn compose_summary(current: SpanSummary, child: SpanSummary) -> SpanSummary {
    let (advance, independent) = if child.independent {
        (child.advance, true)
    } else {
        (current.advance.max(child.advance), current.independent)
    };
    SpanSummary {
        advance,
        independent,
        max: current.max.max(child.max),
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn render_phoneme_fields(document: &mut JsonDocument, phonemes: PhonemeRenderOptions) {
    for index in 0..document.nodes.len() {
        let field_count = match document.node(JsonHandle(index)) {
            JsonNode::Object(fields) => fields.len(),
            _ => continue,
        };
        for field_index in 0..field_count {
            let JsonNode::Object(fields) = document.node(JsonHandle(index)) else {
                unreachable!()
            };
            let (key, handle) = &fields[field_index];
            if key != "phonemes" {
                continue;
            }
            let handle = *handle;
            let rendered = match document.node(handle) {
                JsonNode::String(text) => Phonemes::render_canonical(text, phonemes).ok(),
                _ => None,
            };
            if let Some(rendered) = rendered {
                let JsonNode::String(text) = &mut document.nodes[handle.0] else {
                    unreachable!()
                };
                *text = rendered;
            }
        }
    }
}
