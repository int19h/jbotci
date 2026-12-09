//! Streaming duplicate-key-retaining JSON reader and schema-driven recovered-model JSON order oracle.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::fmt;

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use jbotci_morphology::{Cmavo, Phonemes};
use jbotci_syntax::generated_model::{
    GENERATED_MODEL_FIELD_ORDERS, GeneratedModelConstructorShape, TextSyntax as StrictTextSyntax,
    recovered,
};
use jbotci_syntax::tree::SyntaxRecoveryItemData;
use jbotci_syntax::{
    RecoveredSyntaxParse, SyntaxRecoveryItem, Token, elidable_terminator_for_absent_field_ref,
};
use jbotci_tree::{FieldRef, RecoveryItemState, TreeVisitor};
use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

use super::grammar_trace::{find_syntax_field_by_index, find_syntax_schema};
use crate::{
    JsonRenderOptions, compact_generated_model_json_string_with_options,
    compact_recovered_model_json_string_with_options, json,
};

/// Ordered JSON value decoded by a streaming visitor that preserves exact wire key order
/// and retains duplicate object keys for audit.
#[invariant(::Scalar => matches!(
    scalar,
    Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)
))]
#[invariant(::Array => items.len() < (u32::MAX as usize))]
#[invariant(::Object => entries.len() < (u32::MAX as usize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrderedJsonValue {
    Scalar {
        scalar: Value,
    },
    Array {
        items: Vec<OrderedJsonValue>,
    },
    Object {
        entries: Vec<(String, OrderedJsonValue)>,
    },
}

impl OrderedJsonValue {
    #[requires(true)]
    #[ensures(true)]
    pub fn null() -> Self {
        new!(OrderedJsonValue::Scalar {
            scalar: Value::Null,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn bool_val(v: bool) -> Self {
        new!(OrderedJsonValue::Scalar {
            scalar: Value::Bool(v),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn uint_val(v: u64) -> Self {
        new!(OrderedJsonValue::Scalar {
            scalar: Value::Number(v.into()),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn str_val(v: impl Into<String>) -> Self {
        new!(OrderedJsonValue::Scalar {
            scalar: Value::String(v.into()),
        })
    }

    #[requires(items.len() < u32::MAX as usize)]
    #[ensures(true)]
    pub fn array_val(items: Vec<OrderedJsonValue>) -> Self {
        new!(OrderedJsonValue::Array { items })
    }

    #[requires(entries.len() < u32::MAX as usize)]
    #[ensures(true)]
    pub fn object_val(entries: Vec<(String, OrderedJsonValue)>) -> Self {
        new!(OrderedJsonValue::Object { entries })
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn from_serde_value(value: Value) -> Self {
        match value {
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
                new!(OrderedJsonValue::Scalar { scalar: value })
            }
            Value::Array(items) => new!(OrderedJsonValue::Array {
                items: items.into_iter().map(Self::from_serde_value).collect(),
            }),
            Value::Object(map) => new!(OrderedJsonValue::Object {
                entries: map
                    .into_iter()
                    .map(|(k, v)| (k, Self::from_serde_value(v)))
                    .collect(),
            }),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn is_omitted_compact(&self) -> bool {
        match self.as_data() {
            data!(OrderedJsonValue::Scalar {
                scalar: Value::Null,
            }) => true,
            data!(OrderedJsonValue::Array { items }) => items.is_empty(),
            _ => false,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn is_prefixed_field(&self) -> bool {
        let data!(OrderedJsonValue::Object { entries }) = self.as_data() else {
            return false;
        };
        entries.len() == 2
            && entries[0].0 == "prefix"
            && matches!(entries[0].1.as_data(), data!(OrderedJsonValue::Array { items }) if !items.is_empty())
            && entries[1].0 == "value"
    }
}

#[invariant(*max_depth > 0)]
#[derive(Clone, Copy)]
struct OrderedJsonSeed {
    max_depth: usize,
}

impl<'de> DeserializeSeed<'de> for OrderedJsonSeed {
    type Value = OrderedJsonValue;

    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for OrderedJsonSeed {
    type Value = OrderedJsonValue;

    #[requires(true)]
    #[ensures(true)]
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("any valid JSON value")
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
        Ok(OrderedJsonValue::null())
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
        Ok(OrderedJsonValue::null())
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
        Ok(OrderedJsonValue::bool_val(v))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
        Ok(new!(OrderedJsonValue::Scalar {
            scalar: Value::Number(v.into()),
        }))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
        Ok(OrderedJsonValue::uint_val(v))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Self::Value, E> {
        let num = serde_json::Number::from_f64(v)
            .ok_or_else(|| E::custom(format!("non-finite JSON float {v}")))?;
        Ok(new!(OrderedJsonValue::Scalar {
            scalar: Value::Number(num),
        }))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
        Ok(OrderedJsonValue::str_val(v))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
        Ok(OrderedJsonValue::str_val(v))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element_seed(self)? {
            items.push(item);
        }
        Ok(OrderedJsonValue::array_val(items))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut entries = Vec::new();
        while let Some(key) = map.next_key::<String>()? {
            let val = map.next_value_seed(self)?;
            entries.push((key, val));
        }
        Ok(OrderedJsonValue::object_val(entries))
    }
}

/// Decode a JSON document with a streaming reader that preserves key order and retains duplicate keys.
#[requires(true)]
#[ensures(true)]
pub fn parse_ordered_json(json_text: &str) -> Result<OrderedJsonValue, String> {
    let mut de = serde_json::Deserializer::from_str(json_text);
    de.disable_recursion_limit();
    let stacker = serde_stacker::Deserializer::new(&mut de);
    let seed = new!(OrderedJsonSeed {
        max_depth: usize::MAX,
    });
    let value = seed
        .deserialize(stacker)
        .map_err(|err| format!("ordered JSON parse failed: {err}"))?;
    de.end()
        .map_err(|err| format!("trailing characters after JSON document: {err}"))?;
    Ok(value)
}

/// Audit statistics for one direct recovered-model JSON document.
#[invariant(*duplicate_key_count == 0)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsonOrderAuditStats {
    pub objects_checked: usize,
    pub arrays_checked: usize,
    pub duplicate_key_count: usize,
    pub error_objects_checked: usize,
    pub prefixed_fields_checked: usize,
    pub trailing_lists_checked: usize,
    pub undamaged_subtrees_checked: usize,
}

impl JsonOrderAuditStats {
    #[requires(true)]
    #[ensures(ret.duplicate_key_count == 0 && ret.objects_checked == 0)]
    pub fn zero() -> Self {
        new!(JsonOrderAuditStats {
            objects_checked: 0,
            arrays_checked: 0,
            duplicate_key_count: 0,
            error_objects_checked: 0,
            prefixed_fields_checked: 0,
            trailing_lists_checked: 0,
            undamaged_subtrees_checked: 0,
        })
    }
}

#[requires(true)]
#[ensures(true)]
fn update_json_stats(
    stats: &mut JsonOrderAuditStats,
    f: impl FnOnce(&mut JsonOrderAuditStatsData),
) {
    let mut d = (*stats).into_data();
    f(&mut d);
    *stats = JsonOrderAuditStats::from_data(d);
}

/// Verify that `json_text` has zero duplicate keys and matches the schema-ordered direct
/// serialization of `recovered.parse_tree` under `options`.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|s| s.duplicate_key_count == 0) || ret.is_err())]
pub fn verify_direct_recovered_json_order(
    recovered: &RecoveredSyntaxParse,
    options: JsonRenderOptions,
) -> Result<JsonOrderAuditStats, String> {
    let json_text = compact_recovered_model_json_string_with_options(recovered, options)
        .map_err(|err| format!("direct recovered model JSON serialization failed: {err}"))?;
    verify_direct_recovered_json_string(recovered, &json_text, options)
}

/// Verify an already-serialized JSON string against `recovered.parse_tree` (used both by
/// `verify_direct_recovered_json_order` and by writer-order/duplicate-key mutation tests).
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|s| s.duplicate_key_count == 0) || ret.is_err())]
pub fn verify_direct_recovered_json_string(
    recovered: &RecoveredSyntaxParse,
    json_text: &str,
    options: JsonRenderOptions,
) -> Result<JsonOrderAuditStats, String> {
    let actual = parse_ordered_json(json_text)?;
    let mut stats = JsonOrderAuditStats::zero();
    audit_no_duplicate_keys_and_shapes(&actual, &mut stats)?;

    let mut builder = ExpectedOrderedJsonBuilder::new(options);
    recovered::TreeNode::visit_in_order(recovered.parse_tree.as_ref(), &mut builder);
    let builder_data = builder.into_data();
    if let Some(err) = builder_data.error.into_inner() {
        return Err(err);
    }
    let mut expected = builder_data
        .root
        .into_inner()
        .ok_or_else(|| "expected JSON builder produced no root".to_owned())?;
    if options.show_elided {
        insert_ordered_elided_terminators(&mut expected, options);
    }
    let undamaged = builder_data.undamaged_subtrees_checked.get();
    update_json_stats(&mut stats, |d| d.undamaged_subtrees_checked = undamaged);

    compare_ordered_json(&actual, &expected, "$")?;
    Ok(stats)
}

/// Verify that strict serialization and forced direct recovered-model serialization produce
/// byte-identical JSON and identical ordered key structure on valid input.
#[requires(recovered.errors.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|s| s.duplicate_key_count == 0) || ret.is_err())]
pub fn verify_strict_and_recovered_json_parity(
    strict: &StrictTextSyntax,
    recovered: &RecoveredSyntaxParse,
    options: JsonRenderOptions,
) -> Result<JsonOrderAuditStats, String> {
    let strict_json = compact_generated_model_json_string_with_options(strict, options)
        .map_err(|err| format!("strict JSON render failed: {err}"))?;
    let forced_recovered_json =
        compact_recovered_model_json_string_with_options(recovered, options)
            .map_err(|err| format!("forced direct recovered JSON render failed: {err}"))?;
    if strict_json != forced_recovered_json {
        return Err(format!(
            "strict JSON and forced direct recovered JSON diverged ({} vs {} bytes)",
            strict_json.len(),
            forced_recovered_json.len()
        ));
    }
    verify_direct_recovered_json_string(recovered, &forced_recovered_json, options)
}

#[requires(true)]
#[ensures(true)]
fn audit_no_duplicate_keys_and_shapes(
    value: &OrderedJsonValue,
    stats: &mut JsonOrderAuditStats,
) -> Result<(), String> {
    match value.as_data() {
        data!(OrderedJsonValue::Scalar { .. }) => Ok(()),
        data!(OrderedJsonValue::Array { items }) => {
            update_json_stats(stats, |d| d.arrays_checked += 1);
            for item in items {
                audit_no_duplicate_keys_and_shapes(item, stats)?;
            }
            Ok(())
        }
        data!(OrderedJsonValue::Object { entries }) => {
            update_json_stats(stats, |d| d.objects_checked += 1);
            let mut seen = BTreeSet::new();
            for (k, _) in entries {
                if !seen.insert(k.as_str()) {
                    return Err(format!("duplicate JSON object key `{k}` in wire output"));
                }
            }
            if entries.len() == 1 && entries[0].0 == "Error" {
                update_json_stats(stats, |d| d.error_objects_checked += 1);
                verify_error_object_wire_key_order(&entries[0].1)?;
            }
            if value.is_prefixed_field() {
                update_json_stats(stats, |d| d.prefixed_fields_checked += 1);
            }
            if let Some((last_key, last_val)) = entries.last()
                && last_key == "trailing"
            {
                update_json_stats(stats, |d| d.trailing_lists_checked += 1);
                if !matches!(last_val.as_data(), data!(OrderedJsonValue::Array { items }) if !items.is_empty())
                {
                    return Err("`trailing` key must be a non-empty array when present".to_owned());
                }
            }
            for (idx, (k, v)) in entries.iter().enumerate() {
                if k == "trailing" && idx + 1 != entries.len() {
                    return Err(format!(
                        "`trailing` key appeared at position {idx} of {} instead of last",
                        entries.len()
                    ));
                }
                audit_no_duplicate_keys_and_shapes(v, stats)?;
            }
            Ok(())
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn verify_error_object_wire_key_order(error_payload: &OrderedJsonValue) -> Result<(), String> {
    let data!(OrderedJsonValue::Object { entries }) = error_payload.as_data() else {
        return Err(format!(
            "`Error` payload must be an object, found {error_payload:?}"
        ));
    };
    let keys: Vec<&str> = entries.iter().map(|(k, _)| k.as_str()).collect();
    if keys.first().copied() != Some("kind") {
        return Err(format!(
            "`Error` payload must serialize `kind` first, found keys {keys:?}"
        ));
    }
    let kind_str = match entries[0].1.as_data() {
        data!(OrderedJsonValue::Scalar {
            scalar: Value::String(s),
        }) => s.as_str(),
        _ => return Err("`Error.kind` must be a string".to_owned()),
    };
    let expected_keys: &[&str] = match kind_str {
        "skipped-tokens" => &["kind", "error_index", "tokens"],
        "missing-required-field" => &["kind", "error_index", "span", "expected"],
        other => return Err(format!("unknown `Error.kind` `{other}`")),
    };
    if keys != expected_keys {
        return Err(format!(
            "`Error` object key order mismatch: got {keys:?}, expected {expected_keys:?}"
        ));
    }
    Ok(())
}

#[requires(!path.is_empty())]
#[ensures(true)]
fn compare_ordered_json(
    actual: &OrderedJsonValue,
    expected: &OrderedJsonValue,
    path: &str,
) -> Result<(), String> {
    match (actual.as_data(), expected.as_data()) {
        (
            data!(OrderedJsonValue::Scalar { scalar: a }),
            data!(OrderedJsonValue::Scalar { scalar: e }),
        ) => {
            if a != e {
                return Err(format!(
                    "scalar mismatch at {path}: actual {a} != expected {e}"
                ));
            }
            Ok(())
        }
        (
            data!(OrderedJsonValue::Array { items: a }),
            data!(OrderedJsonValue::Array { items: e }),
        ) => {
            if a.len() != e.len() {
                return Err(format!(
                    "array cardinality mismatch at {path}: actual len {} != expected len {}",
                    a.len(),
                    e.len()
                ));
            }
            for (idx, (ai, ei)) in a.iter().zip(e).enumerate() {
                compare_ordered_json(ai, ei, &format!("{path}[{idx}]"))?;
            }
            Ok(())
        }
        (
            data!(OrderedJsonValue::Object { entries: a }),
            data!(OrderedJsonValue::Object { entries: e }),
        ) => {
            let a_keys: Vec<&str> = a.iter().map(|(k, _)| k.as_str()).collect();
            let e_keys: Vec<&str> = e.iter().map(|(k, _)| k.as_str()).collect();
            if a_keys != e_keys {
                return Err(format!(
                    "object key sequence mismatch at {path}: actual keys {a_keys:?} != expected keys {e_keys:?}"
                ));
            }
            for ((k, av), (_, ev)) in a.iter().zip(e) {
                compare_ordered_json(av, ev, &format!("{path}.{k}"))?;
            }
            Ok(())
        }
        _ => Err(format!(
            "JSON type mismatch at {path}: actual {actual:?} != expected {expected:?}"
        )),
    }
}

#[invariant(::Node => !raw_constructor.is_empty())]
#[invariant(::Field => field.name.is_none_or(|name| !name.is_empty()))]
#[invariant(::Sequence => items.len() < (u32::MAX as usize))]
#[invariant(::Chain => items.len() < (u32::MAX as usize))]
#[derive(Debug, Clone)]
enum ExpectedJsonFrame {
    Node {
        raw_constructor: &'static str,
        is_variant: bool,
        errors_before: usize,
        fields: Vec<(usize, String, OrderedJsonValue)>,
        positional_values: Vec<OrderedJsonValue>,
        trailing: Vec<OrderedJsonValue>,
    },
    Field {
        field: FieldRef,
        is_free_modifiers: bool,
        prefix: Vec<OrderedJsonValue>,
        values: Vec<OrderedJsonValue>,
        free_modifiers: Option<OrderedJsonValue>,
    },
    Sequence {
        items: Vec<OrderedJsonValue>,
    },
    Chain {
        items: Vec<OrderedJsonValue>,
    },
}

#[invariant(*max_nodes > 0)]
struct ExpectedOrderedJsonBuilder {
    max_nodes: usize,
    options: JsonRenderOptions,
    stack: RefCell<Vec<ExpectedJsonFrame>>,
    root: RefCell<Option<OrderedJsonValue>>,
    total_errors_seen: Cell<usize>,
    undamaged_subtrees_checked: Cell<usize>,
    error: RefCell<Option<String>>,
}

impl ExpectedOrderedJsonBuilder {
    #[requires(true)]
    #[ensures(ret.stack.borrow().is_empty() && ret.root.borrow().is_none())]
    fn new(options: JsonRenderOptions) -> Self {
        new!(ExpectedOrderedJsonBuilder {
            max_nodes: u32::MAX as usize,
            options,
            stack: RefCell::new(Vec::new()),
            root: RefCell::new(None),
            total_errors_seen: Cell::new(0),
            undamaged_subtrees_checked: Cell::new(0),
            error: RefCell::new(None),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn fail(&self, msg: String) {
        let _ = self.max_nodes;
        let mut slot = self.error.borrow_mut();
        if slot.is_none() {
            *slot = Some(msg);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_value(&self, val: OrderedJsonValue) {
        let mut stack = self.stack.borrow_mut();
        let Some(top) = stack.last_mut() else {
            *self.root.borrow_mut() = Some(val);
            return;
        };
        let mut frame = top.clone().into_data();
        match &mut frame {
            data!(ExpectedJsonFrame::Field { values, .. }) => values.push(val),
            data!(ExpectedJsonFrame::Sequence { items }) => {
                if !val.is_omitted_compact() {
                    items.push(val);
                }
            }
            data!(ExpectedJsonFrame::Chain { items }) => items.push(val),
            data!(ExpectedJsonFrame::Node {
                positional_values,
                ..
            }) => positional_values.push(val),
        }
        *top = ExpectedJsonFrame::from_data(frame);
    }

    #[requires(true)]
    #[ensures(true)]
    fn build_token_json(&self, token: &Token) -> OrderedJsonValue {
        match crate::compact_json_value(token) {
            Ok(mut val) => {
                json::render_phoneme_fields_in_json_value(&mut val, self.options.phonemes);
                OrderedJsonValue::from_serde_value(val)
            }
            Err(err) => {
                self.fail(format!("failed to compact token to JSON: {err}"));
                OrderedJsonValue::null()
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn build_error_json<E: RecoveryItemState + serde::Serialize>(
        &self,
        item: &E,
    ) -> OrderedJsonValue {
        self.total_errors_seen.set(self.total_errors_seen.get() + 1);
        let decoded: SyntaxRecoveryItem =
            match serde_json::to_value(item).and_then(serde_json::from_value) {
                Ok(d) => d,
                Err(err) => {
                    self.fail(format!("failed to decode SyntaxRecoveryItem: {err}"));
                    return OrderedJsonValue::null();
                }
            };
        let inner_entries = match decoded.as_data() {
            data!(SyntaxRecoveryItem::SkippedTokens {
                error_index,
                tokens,
            }) => {
                let tok_items = tokens.iter().map(|t| self.build_token_json(t)).collect();
                vec![
                    (
                        "kind".to_owned(),
                        OrderedJsonValue::str_val("skipped-tokens"),
                    ),
                    (
                        "error_index".to_owned(),
                        OrderedJsonValue::uint_val(*error_index as u64),
                    ),
                    ("tokens".to_owned(), OrderedJsonValue::array_val(tok_items)),
                ]
            }
            data!(SyntaxRecoveryItem::MissingRequiredField {
                error_index,
                span,
                expected,
            }) => vec![
                (
                    "kind".to_owned(),
                    OrderedJsonValue::str_val("missing-required-field"),
                ),
                (
                    "error_index".to_owned(),
                    OrderedJsonValue::uint_val(*error_index as u64),
                ),
                (
                    "span".to_owned(),
                    OrderedJsonValue::array_val(vec![
                        OrderedJsonValue::uint_val(span.char_start as u64),
                        OrderedJsonValue::uint_val(span.char_end as u64),
                    ]),
                ),
                (
                    "expected".to_owned(),
                    OrderedJsonValue::str_val(expected.clone()),
                ),
            ],
        };
        OrderedJsonValue::object_val(vec![(
            "Error".to_owned(),
            OrderedJsonValue::object_val(inner_entries),
        )])
    }
}

impl<'tree> TreeVisitor<'tree> for ExpectedOrderedJsonBuilder {
    type Node = recovered::NodeRef<'tree>;
    type Atom = recovered::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        self.stack.borrow_mut().push(new!(ExpectedJsonFrame::Node {
            raw_constructor: node.constructor_name(),
            is_variant: node.is_variant(),
            errors_before: self.total_errors_seen.get(),
            fields: Vec::new(),
            positional_values: Vec::new(),
            trailing: Vec::new(),
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, _node: Self::Node) {
        let popped = self.stack.borrow_mut().pop();
        let Some(popped) = popped else {
            self.fail("exit_node on empty stack".to_owned());
            return;
        };
        let data!(ExpectedJsonFrame::Node {
            raw_constructor,
            is_variant,
            errors_before,
            mut fields,
            mut positional_values,
            trailing,
        }) = popped.into_data()
        else {
            self.fail("exit_node popped non-Node frame".to_owned());
            return;
        };

        let is_undamaged = self.total_errors_seen.get() == errors_before;
        let Some(schema) = find_syntax_schema(raw_constructor) else {
            self.fail(format!("unknown syntax constructor `{raw_constructor}`"));
            return;
        };

        // Check fields were collected in strictly increasing schema model_index order.
        for pair in fields.windows(2) {
            if pair[0].0 >= pair[1].0 {
                self.fail(format!(
                    "`{raw_constructor}` visited fields out of model_index order: {} >= {}",
                    pair[0].0, pair[1].0
                ));
                return;
            }
        }

        let node_json = match schema.shape {
            GeneratedModelConstructorShape::TupleNewtype => {
                let field_name = schema.fields[0].name;
                let payload = positional_values
                    .pop()
                    .unwrap_or_else(OrderedJsonValue::null);
                if trailing.is_empty() {
                    payload
                } else {
                    let mut entries = Vec::new();
                    if !payload.is_omitted_compact() {
                        entries.push((field_name.to_owned(), payload));
                    }
                    entries.push(("trailing".to_owned(), OrderedJsonValue::array_val(trailing)));
                    OrderedJsonValue::object_val(entries)
                }
            }
            GeneratedModelConstructorShape::NamedStruct => {
                let mut entries: Vec<(String, OrderedJsonValue)> = fields
                    .drain(..)
                    .filter(|(_, _, val)| !val.is_omitted_compact())
                    .map(|(_, name, val)| (name, val))
                    .collect();
                if let Some(pos) = entries.iter().position(|(k, _)| k == "leading_indicators") {
                    let li = entries.swap_remove(pos);
                    entries.push(li);
                }
                if !trailing.is_empty() {
                    entries.push(("trailing".to_owned(), OrderedJsonValue::array_val(trailing)));
                }
                compact_object_if_constructor_wrapper(OrderedJsonValue::object_val(entries))
            }
            GeneratedModelConstructorShape::DispatchVariant => {
                if schema.fields.len() == 1 && schema.fields[0].positional {
                    let child = positional_values
                        .pop()
                        .unwrap_or_else(OrderedJsonValue::null);
                    compact_variant_wrapper(schema.constructor, child)
                } else {
                    let mut entries: Vec<(String, OrderedJsonValue)> = fields
                        .drain(..)
                        .filter(|(_, _, val)| !val.is_omitted_compact())
                        .map(|(_, name, val)| (name, val))
                        .collect();
                    if !trailing.is_empty() {
                        entries
                            .push(("trailing".to_owned(), OrderedJsonValue::array_val(trailing)));
                    }
                    let inner = OrderedJsonValue::object_val(entries);
                    compact_variant_wrapper(schema.constructor, inner)
                }
            }
        };

        if is_undamaged {
            if let Err(err) = verify_undamaged_json_contains_no_recovery_wrappers(&node_json) {
                self.fail(format!(
                    "undamaged subtree `{raw_constructor}` leaked recovery JSON wrapper: {err}"
                ));
                return;
            }
            self.undamaged_subtrees_checked
                .set(self.undamaged_subtrees_checked.get() + 1);
        }
        let _ = is_variant;
        self.push_value(node_json);
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, field: FieldRef) {
        let mut stack = self.stack.borrow_mut();
        let is_free_modifiers = !matches!(
            stack.last().map(|f| f.as_data()),
            Some(data!(ExpectedJsonFrame::Node { .. }))
        );
        stack.push(new!(ExpectedJsonFrame::Field {
            field,
            is_free_modifiers,
            prefix: Vec::new(),
            values: Vec::new(),
            free_modifiers: None,
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, _field: FieldRef) {
        let popped = self.stack.borrow_mut().pop();
        let Some(popped) = popped else {
            self.fail("exit_field on empty stack".to_owned());
            return;
        };
        let data!(ExpectedJsonFrame::Field {
            field,
            is_free_modifiers,
            prefix,
            mut values,
            free_modifiers,
        }) = popped.into_data()
        else {
            self.fail("exit_field popped non-Field frame".to_owned());
            return;
        };

        if is_free_modifiers {
            let mods = values
                .pop()
                .unwrap_or_else(|| OrderedJsonValue::array_val(Vec::new()));
            let mut missing_base = false;
            {
                let mut stack = self.stack.borrow_mut();
                if let Some(parent) = stack.last_mut() {
                    let mut p_data = parent.clone().into_data();
                    match &mut p_data {
                        data!(ExpectedJsonFrame::Field { values: pv, .. })
                        | data!(ExpectedJsonFrame::Sequence { items: pv })
                        | data!(ExpectedJsonFrame::Chain { items: pv })
                        | data!(ExpectedJsonFrame::Node {
                            positional_values: pv,
                            ..
                        }) => {
                            if let Some(last_val) = pv.pop() {
                                let combined = combine_with_free_modifiers_json(last_val, mods);
                                pv.push(combined);
                            } else {
                                missing_base = true;
                            }
                        }
                    }
                    *parent = ExpectedJsonFrame::from_data(p_data);
                }
            }
            if missing_base {
                self.fail("free_modifiers exited with no preceding base value".to_owned());
            }
            return;
        }

        let _ = free_modifiers;
        let mut payload = values.pop().unwrap_or_else(OrderedJsonValue::null);
        if field.name == Some("leading_indicators") {
            payload = compact_ordered_leading_indicators(payload);
        }
        let field_val = if prefix.is_empty() {
            payload
        } else {
            OrderedJsonValue::object_val(vec![
                ("prefix".to_owned(), OrderedJsonValue::array_val(prefix)),
                ("value".to_owned(), payload),
            ])
        };

        let mut fail_msg = None;
        {
            let mut stack = self.stack.borrow_mut();
            let Some(parent) = stack.last_mut() else {
                drop(stack);
                self.fail("grammar field exited without parent node".to_owned());
                return;
            };
            let mut p_data = parent.clone().into_data();
            match &mut p_data {
                data!(ExpectedJsonFrame::Node {
                    raw_constructor,
                    fields,
                    positional_values,
                    ..
                }) => {
                    if let Some(schema) = find_syntax_schema(raw_constructor)
                        && let Some(fs) = find_syntax_field_by_index(schema, field.index)
                    {
                        if fs.positional {
                            positional_values.push(field_val);
                        } else {
                            fields.push((field.index, fs.name.to_owned(), field_val));
                        }
                    } else {
                        fail_msg = Some(format!(
                            "missing field schema for `{raw_constructor}`[{}]",
                            field.index
                        ));
                    }
                }
                _ => {
                    fail_msg = Some("non-modifier grammar field parent was not Node".to_owned());
                }
            }
            *parent = ExpectedJsonFrame::from_data(p_data);
        }
        if let Some(msg) = fail_msg {
            self.fail(msg);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence(&mut self) {
        self.stack
            .borrow_mut()
            .push(new!(ExpectedJsonFrame::Sequence { items: Vec::new() }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_sequence(&mut self) {
        let popped = self.stack.borrow_mut().pop();
        let Some(popped) = popped else {
            self.fail("exit_sequence on empty stack".to_owned());
            return;
        };
        let data!(ExpectedJsonFrame::Sequence { items }) = popped.into_data() else {
            self.fail("exit_sequence popped non-Sequence frame".to_owned());
            return;
        };
        self.push_value(OrderedJsonValue::array_val(items));
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_chain(&mut self) {
        self.stack
            .borrow_mut()
            .push(new!(ExpectedJsonFrame::Chain { items: Vec::new() }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_chain(&mut self) {
        let popped = self.stack.borrow_mut().pop();
        let Some(popped) = popped else {
            self.fail("exit_chain on empty stack".to_owned());
            return;
        };
        let data!(ExpectedJsonFrame::Chain { items }) = popped.into_data() else {
            self.fail("exit_chain popped non-Chain frame".to_owned());
            return;
        };
        let mut iter = items.into_iter();
        let first = iter.next().unwrap_or_else(OrderedJsonValue::null);
        let links: Vec<OrderedJsonValue> = iter.filter(|item| !item.is_omitted_compact()).collect();
        let mut entries = Vec::new();
        if !first.is_omitted_compact() {
            entries.push(("first".to_owned(), first));
        }
        if !links.is_empty() {
            entries.push(("links".to_owned(), OrderedJsonValue::array_val(links)));
        }
        self.push_value(OrderedJsonValue::object_val(entries));
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let recovered::AtomRef::Token(token) = atom;
        let val = self.build_token_json(token);
        self.push_value(val);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_absent_optional_field(&mut self, _field: FieldRef) {
        self.push_value(OrderedJsonValue::null());
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_field_prefix_error<E: RecoveryItemState + serde::Serialize>(
        &mut self,
        _index: usize,
        item: &'tree E,
    ) {
        let err_val = self.build_error_json(item);
        let mut wrong_frame = false;
        {
            let mut stack = self.stack.borrow_mut();
            let Some(top) = stack.last_mut() else {
                drop(stack);
                self.fail("visit_field_prefix_error on empty stack".to_owned());
                return;
            };
            let mut f_data = top.clone().into_data();
            if let data!(ExpectedJsonFrame::Field { prefix, .. }) = &mut f_data {
                prefix.push(err_val);
            } else {
                wrong_frame = true;
            }
            *top = ExpectedJsonFrame::from_data(f_data);
        }
        if wrong_frame {
            self.fail("visit_field_prefix_error outside Field frame".to_owned());
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_node_trailing_error<E: RecoveryItemState + serde::Serialize>(
        &mut self,
        _index: usize,
        item: &'tree E,
    ) {
        let err_val = self.build_error_json(item);
        let mut wrong_frame = false;
        {
            let mut stack = self.stack.borrow_mut();
            let Some(top) = stack.last_mut() else {
                drop(stack);
                self.fail("visit_node_trailing_error on empty stack".to_owned());
                return;
            };
            let mut n_data = top.clone().into_data();
            if let data!(ExpectedJsonFrame::Node { trailing, .. }) = &mut n_data {
                trailing.push(err_val);
            } else {
                wrong_frame = true;
            }
            *top = ExpectedJsonFrame::from_data(n_data);
        }
        if wrong_frame {
            self.fail("visit_node_trailing_error outside Node frame".to_owned());
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error<E: RecoveryItemState + serde::Serialize>(&mut self, item: &'tree E) {
        let err_val = self.build_error_json(item);
        self.push_value(err_val);
    }
}

#[requires(true)]
#[ensures(true)]
fn combine_with_free_modifiers_json(
    base: OrderedJsonValue,
    mods: OrderedJsonValue,
) -> OrderedJsonValue {
    let data!(OrderedJsonValue::Array { items }) = mods.into_data() else {
        return base;
    };
    if items.is_empty() {
        return base;
    }
    let mut seq = Vec::with_capacity(1 + items.len());
    if !base.is_omitted_compact() {
        seq.push(base);
    }
    for m in items {
        if !m.is_omitted_compact() {
            seq.push(m);
        }
    }
    OrderedJsonValue::array_val(seq)
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
fn compact_variant_wrapper(constructor: &str, payload: OrderedJsonValue) -> OrderedJsonValue {
    if payload.is_omitted_compact() {
        return OrderedJsonValue::object_val(Vec::new());
    }
    if let Some(expected_field) = json::constructor_single_payload_field(constructor)
        && let data!(OrderedJsonValue::Object { entries }) = payload.as_data()
        && entries.len() == 1
        && entries[0].0 == expected_field
    {
        return OrderedJsonValue::object_val(vec![(constructor.to_owned(), entries[0].1.clone())]);
    }
    OrderedJsonValue::object_val(vec![(constructor.to_owned(), payload)])
}

#[requires(true)]
#[ensures(true)]
fn compact_object_if_constructor_wrapper(value: OrderedJsonValue) -> OrderedJsonValue {
    if let data!(OrderedJsonValue::Object { entries }) = value.as_data()
        && entries.len() == 1
    {
        let (ctor, inner) = &entries[0];
        if json::constructor_single_payload_field(ctor).is_some() {
            return compact_variant_wrapper(ctor, inner.clone());
        }
    }
    value
}

#[requires(true)]
#[ensures(true)]
fn compact_ordered_leading_indicators(value: OrderedJsonValue) -> OrderedJsonValue {
    match value.into_data() {
        data!(OrderedJsonValue::Array { items }) => {
            let flattened: Vec<OrderedJsonValue> = items
                .into_iter()
                .flat_map(flatten_single_leading_indicator)
                .filter(|item| !item.is_omitted_compact())
                .collect();
            OrderedJsonValue::array_val(flattened)
        }
        other => OrderedJsonValue::from_data(other),
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn flatten_single_leading_indicator(value: OrderedJsonValue) -> Vec<OrderedJsonValue> {
    let data!(OrderedJsonValue::Object { entries }) = value.as_data() else {
        return vec![value];
    };
    if entries.len() != 1 || entries[0].0 != "WithIndicator" {
        return vec![value];
    }
    let data!(OrderedJsonValue::Object {
        entries: payload_entries,
    }) = entries[0].1.as_data()
    else {
        return vec![value];
    };
    let Some((_, base)) = payload_entries.iter().find(|(k, _)| k == "base") else {
        return vec![value];
    };
    let mut indicators = flatten_single_leading_indicator(base.clone());
    let all_records = !indicators.is_empty()
        && indicators.iter().all(|item| {
            matches!(item.as_data(), data!(OrderedJsonValue::Object { entries }) if entries.iter().any(|(k, _)| k == "indicator"))
        });
    if !all_records {
        return vec![value];
    }
    let mut current = Vec::new();
    if let Some((_, ind)) = payload_entries.iter().find(|(k, _)| k == "indicator") {
        current.push(("indicator".to_owned(), ind.clone()));
    }
    if let Some((_, nai)) = payload_entries.iter().find(|(k, _)| k == "nai")
        && !nai.is_omitted_compact()
    {
        current.push(("nai".to_owned(), nai.clone()));
    }
    indicators.push(OrderedJsonValue::object_val(current));
    indicators
}

#[requires(true)]
#[ensures(true)]
fn verify_undamaged_json_contains_no_recovery_wrappers(
    value: &OrderedJsonValue,
) -> Result<(), String> {
    match value.as_data() {
        data!(OrderedJsonValue::Scalar { .. }) => Ok(()),
        data!(OrderedJsonValue::Array { items }) => {
            for item in items {
                verify_undamaged_json_contains_no_recovery_wrappers(item)?;
            }
            Ok(())
        }
        data!(OrderedJsonValue::Object { entries }) => {
            if entries.len() == 1 && entries[0].0 == "Error" {
                return Err("found `Error` object in undamaged subtree".to_owned());
            }
            if value.is_prefixed_field() {
                return Err("found `{prefix, value}` wrapper in undamaged subtree".to_owned());
            }
            for (k, v) in entries {
                if k == "trailing" {
                    return Err("found `trailing` key in undamaged subtree".to_owned());
                }
                verify_undamaged_json_contains_no_recovery_wrappers(v)?;
            }
            Ok(())
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn insert_ordered_elided_terminators(value: &mut OrderedJsonValue, options: JsonRenderOptions) {
    let mut data = value.clone().into_data();
    match &mut data {
        data!(OrderedJsonValue::Array { items }) => {
            for item in items {
                insert_ordered_elided_terminators(item, options);
            }
        }
        data!(OrderedJsonValue::Object { entries }) => {
            if entries.len() == 1 {
                let ctor = entries[0].0.clone();
                insert_ordered_elided_terminators(&mut entries[0].1, options);
                let mut inner_data = entries[0].1.clone().into_data();
                if let data!(OrderedJsonValue::Object {
                    entries: field_entries,
                }) = &mut inner_data
                {
                    insert_ordered_elided_terminator_fields(&ctor, field_entries, options);
                    entries[0].1 = OrderedJsonValue::from_data(inner_data);
                }
            } else {
                for (_, child) in entries {
                    insert_ordered_elided_terminators(child, options);
                }
            }
        }
        data!(OrderedJsonValue::Scalar { .. }) => {}
    }
    *value = OrderedJsonValue::from_data(data);
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
fn insert_ordered_elided_terminator_fields(
    constructor: &str,
    entries: &mut Vec<(String, OrderedJsonValue)>,
    options: JsonRenderOptions,
) {
    let Some(order) = GENERATED_MODEL_FIELD_ORDERS
        .iter()
        .find(|o| o.constructor == constructor)
        .map(|o| o.fields)
    else {
        return;
    };
    let mut original = std::mem::take(entries);
    let mut rebuilt = Vec::new();
    let mut previous_end: Option<usize> = None;

    for (index, &field_name) in order.iter().enumerate() {
        if let Some(pos) = original.iter().position(|(k, _)| k == field_name) {
            let (key, mut val) = original.remove(pos);
            if val.is_prefixed_field() {
                let mut p_data = val.into_data();
                if let data!(OrderedJsonValue::Object { entries: pe }) = &mut p_data {
                    advance_ordered_char_end(&mut previous_end, &pe[0].1);
                    if matches!(
                        pe[1].1.as_data(),
                        data!(OrderedJsonValue::Scalar {
                            scalar: Value::Null
                        })
                    ) {
                        let field_ref = FieldRef::new(Some(field_name), index, false);
                        if let (Some(cmavo), Some(char_end)) = (
                            elidable_terminator_for_absent_field_ref(field_ref),
                            previous_end,
                        ) {
                            pe[1].1 = ordered_elided_cmavo_token(cmavo, char_end, options);
                        }
                    } else {
                        advance_ordered_char_end(&mut previous_end, &pe[1].1);
                    }
                }
                val = OrderedJsonValue::from_data(p_data);
                rebuilt.push((key, val));
                continue;
            }
            advance_ordered_char_end(&mut previous_end, &val);
            rebuilt.push((key, val));
            continue;
        }
        let field_ref = FieldRef::new(Some(field_name), index, false);
        let Some(cmavo) = elidable_terminator_for_absent_field_ref(field_ref) else {
            continue;
        };
        let Some(char_end) = previous_end else {
            continue;
        };
        rebuilt.push((
            field_name.to_owned(),
            ordered_elided_cmavo_token(cmavo, char_end, options),
        ));
    }
    rebuilt.extend(original);
    *entries = rebuilt;
}

#[requires(true)]
#[ensures(true)]
fn ordered_elided_cmavo_token(
    cmavo: Cmavo,
    char_end: usize,
    options: JsonRenderOptions,
) -> OrderedJsonValue {
    let phonemes = Phonemes::from_canonical(cmavo.canonical_text().to_owned())
        .expect("cmavo canonical text is valid phoneme text")
        .render(options.phonemes);
    let cmavo_obj = OrderedJsonValue::object_val(vec![
        ("phonemes".to_owned(), OrderedJsonValue::str_val(phonemes)),
        (
            "span".to_owned(),
            OrderedJsonValue::array_val(vec![
                OrderedJsonValue::uint_val(char_end as u64),
                OrderedJsonValue::uint_val(char_end as u64),
            ]),
        ),
        ("elided".to_owned(), OrderedJsonValue::bool_val(true)),
    ]);
    OrderedJsonValue::object_val(vec![(
        "Plain".to_owned(),
        OrderedJsonValue::object_val(vec![(
            "PlainWord".to_owned(),
            OrderedJsonValue::object_val(vec![("Cmavo".to_owned(), cmavo_obj)]),
        )]),
    )])
}

#[requires(true)]
#[ensures(true)]
fn advance_ordered_char_end(previous_end: &mut Option<usize>, value: &OrderedJsonValue) {
    match value.as_data() {
        data!(OrderedJsonValue::Array { items }) => {
            for item in items {
                advance_ordered_char_end(previous_end, item);
            }
        }
        data!(OrderedJsonValue::Object { entries }) => {
            if entries.len() == 1 && entries[0].0 == "Error" {
                *previous_end = (*previous_end).max(ordered_max_char_end(&entries[0].1));
                return;
            }
            if let Some(end) = direct_ordered_span_end(entries) {
                let is_elided = entries.iter().any(|(k, v)| {
                    k == "elided"
                        && matches!(
                            v.as_data(),
                            data!(OrderedJsonValue::Scalar {
                                scalar: Value::Bool(true)
                            })
                        )
                });
                if !is_elided {
                    *previous_end = Some(end);
                }
                return;
            }
            for (_, child) in entries {
                advance_ordered_char_end(previous_end, child);
            }
        }
        data!(OrderedJsonValue::Scalar { .. }) => {}
    }
}

#[requires(true)]
#[ensures(true)]
fn direct_ordered_span_end(entries: &[(String, OrderedJsonValue)]) -> Option<usize> {
    let (_, span_val) = entries.iter().find(|(k, _)| k == "span")?;
    let data!(OrderedJsonValue::Array { items }) = span_val.as_data() else {
        return None;
    };
    if items.len() != 2 {
        return None;
    }
    let data!(OrderedJsonValue::Scalar {
        scalar: Value::Number(n),
    }) = items[1].as_data()
    else {
        return None;
    };
    usize::try_from(n.as_u64()?).ok()
}

#[requires(true)]
#[ensures(true)]
fn ordered_max_char_end(value: &OrderedJsonValue) -> Option<usize> {
    match value.as_data() {
        data!(OrderedJsonValue::Array { items }) => {
            items.iter().filter_map(ordered_max_char_end).max()
        }
        data!(OrderedJsonValue::Object { entries }) => {
            if let Some(end) = direct_ordered_span_end(entries) {
                return Some(end);
            }
            entries
                .iter()
                .filter_map(|(_, v)| ordered_max_char_end(v))
                .max()
        }
        data!(OrderedJsonValue::Scalar { .. }) => None,
    }
}
