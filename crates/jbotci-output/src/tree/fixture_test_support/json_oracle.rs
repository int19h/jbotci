//! Streaming duplicate-key-retaining JSON reader and schema-driven recovered-model JSON order oracle.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::sync::OnceLock;

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use jbotci_morphology::{Cmavo, Phonemes, TreeNode as MorphologyTreeNode};
use jbotci_syntax::generated_model::{
    GENERATED_MODEL_FIELD_SCHEMAS, GeneratedModelConstructorSchema, GeneratedModelConstructorShape,
    GeneratedModelFieldSchema, TextSyntax as StrictTextSyntax, recovered,
};
use jbotci_syntax::tree::SyntaxRecoveryItemData;
use jbotci_syntax::{
    RecoveredSyntaxParse, SyntaxRecoveryItem, Token, WithIndicators, WithIndicatorsData,
    elidable_terminator_for_absent_field_ref,
};
use jbotci_tree::{FieldRef, RecoveryItemState, TreeVisitor};
use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

use super::grammar_trace::{find_syntax_field_by_index, find_syntax_schema};
use crate::budget::{ByteLimit, OutputBudget};
use crate::tree::{
    TreeValue, projected_generated_syntax_tree_value_with_index,
    projected_recovered_generated_model_tree_value,
};
use crate::{
    JsonRenderOptions, TreeRenderOptions, compact_generated_model_json_string_with_options,
    compact_recovered_syntax_json_string_with_options, json, render_compact_json_value_with_limit,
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
    pub fn to_serde_value(&self) -> Value {
        match self.as_data() {
            data!(OrderedJsonValue::Scalar { scalar }) => scalar.clone(),
            data!(OrderedJsonValue::Array { items }) => {
                Value::Array(items.iter().map(Self::to_serde_value).collect())
            }
            data!(OrderedJsonValue::Object { entries }) => {
                let mut map = serde_json::Map::with_capacity(entries.len());
                for (key, val) in entries {
                    map.insert(key.clone(), val.to_serde_value());
                }
                Value::Object(map)
            }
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
    let json_text = compact_recovered_syntax_json_string_with_options(recovered, options)
        .map_err(|err| format!("recovered syntax JSON serialization failed: {err}"))?;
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
    verify_wire_error_slot_sequence(recovered, &actual, options)?;
    Ok(stats)
}

/// Verify the complete round-trip property for recovered syntax JSON (#1244, #1287):
/// 1. Public compacted JSON (`compact_recovered_syntax_json_string_with_options`) preserves every
///    model field, every error slot (`FieldPrefix`, payload/sequence `Error`, `NodeTrailing`), and
///    their exact wire order, and round-trips through `OrderedJsonValue -> Value -> compact JSON`
///    byte-for-byte.
/// 2. Typed recovered model JSON (`recovered::TextSyntax` `Serialize` -> `Deserialize`, made
///    collision-free by removing `Recovered::Prefix`) round-trips to an equal `recovered::TextSyntax`
///    and re-renders to the exact same public compacted JSON bytes.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|s| s.duplicate_key_count == 0) || ret.is_err())]
pub fn verify_recovered_json_round_trip(
    recovered: &RecoveredSyntaxParse,
    options: JsonRenderOptions,
) -> Result<JsonOrderAuditStats, String> {
    let cli_json = compact_recovered_syntax_json_string_with_options(recovered, options)
        .map_err(|err| format!("recovered syntax JSON serialization failed: {err}"))?;
    let stats = verify_direct_recovered_json_string(recovered, &cli_json, options)?;

    let ordered = parse_ordered_json(&cli_json)?;
    let unlimited = ByteLimit::new(usize::MAX).expect("positive unlimited limit");
    let re_rendered =
        render_compact_json_value_with_limit(&ordered.to_serde_value(), options, unlimited)
            .map_err(|err| format!("re-rendering decoded ordered JSON failed: {err}"))?;
    if re_rendered != cli_json {
        return Err(format!(
            "ordered JSON re-render diverged from original CLI JSON ({} vs {} bytes)",
            re_rendered.len(),
            cli_json.len()
        ));
    }

    let mut typed_bytes = Vec::new();
    let mut ser = serde_json::Serializer::new(&mut typed_bytes);
    serde::Serialize::serialize(
        recovered.parse_tree.as_ref(),
        serde_stacker::Serializer::new(&mut ser),
    )
    .map_err(|err| format!("typed recovered::TextSyntax serialize failed: {err}"))?;

    let mut de = serde_json::Deserializer::from_slice(&typed_bytes);
    de.disable_recursion_limit();
    let decoded_tree: recovered::TextSyntax =
        serde::Deserialize::deserialize(serde_stacker::Deserializer::new(&mut de))
            .map_err(|err| format!("typed recovered::TextSyntax deserialize failed: {err}"))?;
    de.end()
        .map_err(|err| format!("trailing bytes after typed recovered::TextSyntax: {err}"))?;

    let mut re_typed_bytes = Vec::new();
    let mut re_ser = serde_json::Serializer::new(&mut re_typed_bytes);
    serde::Serialize::serialize(&decoded_tree, serde_stacker::Serializer::new(&mut re_ser))
        .map_err(|err| format!("re-serializing decoded recovered::TextSyntax failed: {err}"))?;
    if re_typed_bytes != typed_bytes {
        return Err(format!(
            "typed recovered::TextSyntax serialize-deserialize-serialize bytes diverged ({} vs {} bytes)",
            re_typed_bytes.len(),
            typed_bytes.len()
        ));
    }

    let original_events = collect_model_round_trip_events(recovered.parse_tree.as_ref(), options)?;
    let decoded_events = collect_model_round_trip_events(&decoded_tree, options)?;
    if decoded_events != original_events {
        return Err(format!(
            "typed recovered::TextSyntax round-trip structural event mismatch ({} vs {} events)",
            decoded_events.len(),
            original_events.len()
        ));
    }
    if spans_match_compact_wire_mirror(&recovered.parse_tree)
        && decoded_tree != *recovered.parse_tree
    {
        return Err(
            "typed recovered::TextSyntax round-trip failed direct PartialEq on wire-mirrored spans"
                .to_owned(),
        );
    }

    let round_tripped_parse = new!(RecoveredSyntaxParse {
        parse_tree: Box::new(decoded_tree),
        errors: recovered.errors.clone(),
        warnings: recovered.warnings.clone(),
    });
    let round_tripped_cli_json =
        compact_recovered_syntax_json_string_with_options(&round_tripped_parse, options)
            .map_err(|err| format!("re-compacting round-tripped model failed: {err}"))?;
    if round_tripped_cli_json != cli_json {
        return Err(format!(
            "round-tripped model produced different CLI JSON ({} vs {} bytes)",
            round_tripped_cli_json.len(),
            cli_json.len()
        ));
    }

    Ok(stats)
}

/// Verify that strict serialization and recovered-model serialization produce
/// byte-identical JSON, identical ordered key structure, and clean round-trip on valid input.
#[requires(recovered.errors.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|s| s.duplicate_key_count == 0) || ret.is_err())]
pub fn verify_strict_and_recovered_json_parity(
    strict: &StrictTextSyntax,
    recovered: &RecoveredSyntaxParse,
    options: JsonRenderOptions,
) -> Result<JsonOrderAuditStats, String> {
    let strict_json = compact_generated_model_json_string_with_options(strict, options)
        .map_err(|err| format!("strict JSON render failed: {err}"))?;
    let recovered_json = compact_recovered_syntax_json_string_with_options(recovered, options)
        .map_err(|err| format!("recovered syntax JSON render failed: {err}"))?;
    if strict_json != recovered_json {
        return Err(format!(
            "strict JSON and recovered syntax JSON diverged ({} vs {} bytes)",
            strict_json.len(),
            recovered_json.len()
        ));
    }
    verify_direct_recovered_json_string(recovered, &recovered_json, options)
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
                    let li = entries.remove(pos);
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

#[invariant(!structs.is_empty() && !variants.is_empty())]
struct OrderedSchemaIndex {
    structs: HashMap<&'static str, &'static GeneratedModelConstructorSchema>,
    variants: HashMap<&'static str, &'static GeneratedModelConstructorSchema>,
}

#[requires(true)]
#[ensures(true)]
fn ordered_schema_index() -> &'static OrderedSchemaIndex {
    static INDEX: OnceLock<OrderedSchemaIndex> = OnceLock::new();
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
        new!(OrderedSchemaIndex { structs, variants })
    })
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
fn find_ordered_struct_schema(
    constructor: &str,
) -> Option<&'static GeneratedModelConstructorSchema> {
    ordered_schema_index().structs.get(constructor).copied()
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
fn find_ordered_variant_schema(
    constructor: &str,
) -> Option<&'static GeneratedModelConstructorSchema> {
    ordered_schema_index().variants.get(constructor).copied()
}

#[requires(true)]
#[ensures(true)]
fn insert_ordered_elided_terminators(value: &mut OrderedJsonValue, options: JsonRenderOptions) {
    let mut previous_end = None;
    insert_ordered_elided_in_value(value, Some("Text"), &mut previous_end, options);
}

#[requires(true)]
#[ensures(true)]
fn insert_ordered_elided_in_value(
    value: &mut OrderedJsonValue,
    expected_struct: Option<&str>,
    previous_end: &mut Option<usize>,
    options: JsonRenderOptions,
) {
    if let data!(OrderedJsonValue::Object { entries }) = value.as_data()
        && entries.len() == 1
        && entries[0].0 == "Error"
    {
        advance_ordered_char_end(previous_end, value);
        return;
    }

    if let Some(struct_constructor) = expected_struct {
        let Some(schema) = find_ordered_struct_schema(struct_constructor) else {
            advance_ordered_char_end(previous_end, value);
            return;
        };
        match schema.shape {
            GeneratedModelConstructorShape::TupleNewtype => {
                let field_schema = &schema.fields[0];
                let is_trailing_wrapper = matches!(
                    value.as_data(),
                    data!(OrderedJsonValue::Object { entries })
                        if entries.iter().any(|(k, _)| k == "trailing")
                            && entries
                                .iter()
                                .all(|(k, _)| k == field_schema.name || k == "trailing")
                );
                if is_trailing_wrapper {
                    let mut v_data = value.clone().into_data();
                    if let data!(OrderedJsonValue::Object { entries }) = &mut v_data {
                        if let Some((_, field_val)) =
                            entries.iter_mut().find(|(k, _)| k == field_schema.name)
                        {
                            process_ordered_recovered_field_slot(
                                field_val,
                                field_schema,
                                previous_end,
                                options,
                            );
                        }
                        if let Some((_, trailing_val)) =
                            entries.iter().find(|(k, _)| k == "trailing")
                        {
                            advance_ordered_char_end(previous_end, trailing_val);
                        }
                    }
                    *value = OrderedJsonValue::from_data(v_data);
                } else if matches!(
                    value.as_data(),
                    data!(OrderedJsonValue::Object { entries }) if entries.is_empty()
                ) && field_schema.is_optional
                {
                    // Compacted empty optional newtype (`TaggedElidedSumti(None)` -> `{}`).
                } else {
                    process_ordered_recovered_field_slot(
                        value,
                        field_schema,
                        previous_end,
                        options,
                    );
                }
            }
            GeneratedModelConstructorShape::NamedStruct => {
                let mut v_data = value.clone().into_data();
                if let data!(OrderedJsonValue::Object { entries }) = &mut v_data {
                    insert_ordered_elided_in_schema_fields(
                        schema.constructor,
                        schema.fields,
                        entries,
                        previous_end,
                        options,
                    );
                    *value = OrderedJsonValue::from_data(v_data);
                } else {
                    advance_ordered_char_end(previous_end, value);
                }
            }
            GeneratedModelConstructorShape::DispatchVariant => {
                advance_ordered_char_end(previous_end, value);
            }
        }
        return;
    }

    let mut v_data = value.clone().into_data();
    match &mut v_data {
        data!(OrderedJsonValue::Object { entries }) => {
            if entries.len() == 1 {
                let ctor = entries[0].0.clone();
                if let Some(variant_schema) = find_ordered_variant_schema(&ctor) {
                    insert_ordered_elided_in_dispatch_variant(
                        variant_schema,
                        &mut entries[0].1,
                        previous_end,
                        options,
                    );
                    *value = OrderedJsonValue::from_data(v_data);
                    return;
                }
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
                insert_ordered_elided_in_value(child, None, previous_end, options);
            }
        }
        data!(OrderedJsonValue::Array { items }) => {
            for item in items {
                insert_ordered_elided_in_value(item, None, previous_end, options);
            }
        }
        data!(OrderedJsonValue::Scalar { .. }) => {}
    }
    *value = OrderedJsonValue::from_data(v_data);
}

#[requires(true)]
#[ensures(true)]
fn insert_ordered_elided_in_dispatch_variant(
    variant_schema: &'static GeneratedModelConstructorSchema,
    inner: &mut OrderedJsonValue,
    previous_end: &mut Option<usize>,
    options: JsonRenderOptions,
) {
    if variant_schema.fields.len() == 1 && variant_schema.fields[0].positional {
        process_ordered_recovered_field_slot(
            inner,
            &variant_schema.fields[0],
            previous_end,
            options,
        );
        return;
    }
    if variant_schema.fields.len() == 1
        && let Some(single_field) =
            json::constructor_single_payload_field(variant_schema.constructor)
    {
        let field_schema = &variant_schema.fields[0];
        let is_uncompacted_fields_obj = matches!(
            inner.as_data(),
            data!(OrderedJsonValue::Object { entries })
                if (entries.iter().any(|(k, _)| k == single_field)
                    || entries.iter().any(|(k, _)| k == "trailing"))
                    && entries
                        .iter()
                        .all(|(k, _)| k == single_field || k == "trailing")
        );
        if is_uncompacted_fields_obj {
            let mut inner_data = inner.clone().into_data();
            if let data!(OrderedJsonValue::Object { entries }) = &mut inner_data {
                insert_ordered_elided_in_schema_fields(
                    variant_schema.constructor,
                    variant_schema.fields,
                    entries,
                    previous_end,
                    options,
                );
                *inner = OrderedJsonValue::from_data(inner_data);
            }
        } else {
            process_ordered_recovered_field_slot(inner, field_schema, previous_end, options);
        }
        return;
    }
    let mut inner_data = inner.clone().into_data();
    if let data!(OrderedJsonValue::Object { entries }) = &mut inner_data {
        insert_ordered_elided_in_schema_fields(
            variant_schema.constructor,
            variant_schema.fields,
            entries,
            previous_end,
            options,
        );
        *inner = OrderedJsonValue::from_data(inner_data);
    } else {
        advance_ordered_char_end(previous_end, inner);
    }
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
fn insert_ordered_elided_in_schema_fields(
    constructor: &str,
    schema_fields: &'static [GeneratedModelFieldSchema],
    entries: &mut Vec<(String, OrderedJsonValue)>,
    previous_end: &mut Option<usize>,
    options: JsonRenderOptions,
) {
    let mut original = std::mem::take(entries);
    let trailing = original
        .iter()
        .position(|(k, _)| k == "trailing")
        .map(|pos| original.remove(pos).1);
    let mut deferred_leading_indicators = None;
    let mut rebuilt = Vec::new();

    for field_schema in schema_fields {
        let field_name = field_schema.name;
        if let Some(pos) = original.iter().position(|(k, _)| k == field_name) {
            let (key, mut val) = original.remove(pos);
            process_ordered_recovered_field_slot(&mut val, field_schema, previous_end, options);
            if constructor == "Text" && field_name == "leading_indicators" {
                deferred_leading_indicators = Some((key, val));
            } else {
                rebuilt.push((key, val));
            }
            continue;
        }
        let field_ref = FieldRef::new(
            (!field_schema.positional).then_some(field_name),
            field_schema.model_index,
            field_schema.primary,
        );
        let Some(cmavo) = elidable_terminator_for_absent_field_ref(field_ref) else {
            continue;
        };
        let Some(char_end) = *previous_end else {
            continue;
        };
        rebuilt.push((
            field_name.to_owned(),
            ordered_elided_cmavo_token(cmavo, char_end, options),
        ));
    }
    for (key, mut val) in original {
        insert_ordered_elided_in_value(&mut val, None, previous_end, options);
        rebuilt.push((key, val));
    }
    if let Some(leading_indicators) = deferred_leading_indicators {
        rebuilt.push(leading_indicators);
    }
    if let Some(trailing_val) = trailing {
        advance_ordered_char_end(previous_end, &trailing_val);
        rebuilt.push(("trailing".to_owned(), trailing_val));
    }
    *entries = rebuilt;
}

#[requires(true)]
#[ensures(true)]
fn process_ordered_recovered_field_slot(
    slot: &mut OrderedJsonValue,
    field_schema: &'static GeneratedModelFieldSchema,
    previous_end: &mut Option<usize>,
    options: JsonRenderOptions,
) {
    if slot.is_prefixed_field() {
        let mut p_data = slot.clone().into_data();
        if let data!(OrderedJsonValue::Object { entries: pe }) = &mut p_data {
            advance_ordered_char_end(previous_end, &pe[0].1);
            if matches!(
                pe[1].1.as_data(),
                data!(OrderedJsonValue::Scalar {
                    scalar: Value::Null
                })
            ) {
                let field_ref = FieldRef::new(
                    (!field_schema.positional).then_some(field_schema.name),
                    field_schema.model_index,
                    field_schema.primary,
                );
                if let (Some(cmavo), Some(char_end)) = (
                    elidable_terminator_for_absent_field_ref(field_ref),
                    *previous_end,
                ) {
                    pe[1].1 = ordered_elided_cmavo_token(cmavo, char_end, options);
                }
            } else {
                process_ordered_clean_field_payload(
                    &mut pe[1].1,
                    field_schema,
                    previous_end,
                    options,
                );
            }
        }
        *slot = OrderedJsonValue::from_data(p_data);
        return;
    }
    process_ordered_clean_field_payload(slot, field_schema, previous_end, options);
}

#[requires(true)]
#[ensures(true)]
fn process_ordered_clean_field_payload(
    payload: &mut OrderedJsonValue,
    field_schema: &'static GeneratedModelFieldSchema,
    previous_end: &mut Option<usize>,
    options: JsonRenderOptions,
) {
    if let data!(OrderedJsonValue::Object { entries }) = payload.as_data()
        && entries.len() == 1
        && entries[0].0 == "Error"
    {
        advance_ordered_char_end(previous_end, payload);
        return;
    }
    if field_schema.is_chain {
        let mut c_data = payload.clone().into_data();
        if let data!(OrderedJsonValue::Object { entries }) = &mut c_data {
            if let Some((_, first)) = entries.iter_mut().find(|(k, _)| k == "first") {
                insert_ordered_elided_in_value(
                    first,
                    field_schema.value_struct_constructor,
                    previous_end,
                    options,
                );
            }
            if let Some((_, links_val)) = entries.iter_mut().find(|(k, _)| k == "links") {
                let mut l_data = links_val.clone().into_data();
                if let data!(OrderedJsonValue::Array { items }) = &mut l_data {
                    for link in items {
                        insert_ordered_elided_in_value(
                            link,
                            field_schema.chain_link_struct_constructor,
                            previous_end,
                            options,
                        );
                    }
                    *links_val = OrderedJsonValue::from_data(l_data);
                }
            }
            *payload = OrderedJsonValue::from_data(c_data);
        } else {
            advance_ordered_char_end(previous_end, payload);
        }
        return;
    }
    if field_schema.is_sequence {
        let mut s_data = payload.clone().into_data();
        if let data!(OrderedJsonValue::Array { items }) = &mut s_data {
            for item in items {
                process_ordered_single_element_payload(
                    item,
                    field_schema.has_with_free_modifiers,
                    field_schema.value_struct_constructor,
                    previous_end,
                    options,
                );
            }
            *payload = OrderedJsonValue::from_data(s_data);
        } else {
            advance_ordered_char_end(previous_end, payload);
        }
        return;
    }
    process_ordered_single_element_payload(
        payload,
        field_schema.has_with_free_modifiers,
        field_schema.value_struct_constructor,
        previous_end,
        options,
    );
}

#[requires(true)]
#[ensures(true)]
fn process_ordered_single_element_payload(
    element: &mut OrderedJsonValue,
    has_with_free_modifiers: bool,
    target_struct: Option<&str>,
    previous_end: &mut Option<usize>,
    options: JsonRenderOptions,
) {
    if has_with_free_modifiers {
        let mut e_data = element.clone().into_data();
        if let data!(OrderedJsonValue::Array { items }) = &mut e_data {
            if let Some((base, modifiers)) = items.split_first_mut() {
                insert_ordered_elided_in_value(base, target_struct, previous_end, options);
                for modifier in modifiers {
                    insert_ordered_elided_in_value(modifier, None, previous_end, options);
                }
            }
            *element = OrderedJsonValue::from_data(e_data);
            return;
        }
    }
    insert_ordered_elided_in_value(element, target_struct, previous_end, options);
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

#[invariant(::FieldPrefix => *prefix_index < (u32::MAX as usize))]
#[invariant(::PayloadSlot => *slot_tag == 0)]
#[invariant(::NodeTrailing => *trailing_index < (u32::MAX as usize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WireErrorSlotRole {
    FieldPrefix { prefix_index: usize },
    PayloadSlot { slot_tag: u8 },
    NodeTrailing { trailing_index: usize },
}

#[invariant(matches!(
    payload.as_data(),
    data!(OrderedJsonValue::Object { entries }) if !entries.is_empty()
))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct WireErrorSlotRecord {
    role: WireErrorSlotRole,
    payload: OrderedJsonValue,
}

#[invariant(*max_slots > 0)]
struct ModelErrorSlotFrame {
    max_slots: usize,
    is_text_node: bool,
    in_leading_indicators: bool,
    deferred_leading_indicator_slots: Vec<WireErrorSlotRecord>,
    flushed_leading_indicators: bool,
}

#[invariant(*max_slots > 0)]
struct ModelErrorSlotExtractor {
    max_slots: usize,
    options: JsonRenderOptions,
    frames: RefCell<Vec<ModelErrorSlotFrame>>,
    slots: RefCell<Vec<WireErrorSlotRecord>>,
    error: RefCell<Option<String>>,
}

impl ModelErrorSlotExtractor {
    #[requires(true)]
    #[ensures(ret.slots.borrow().is_empty())]
    fn new(options: JsonRenderOptions) -> Self {
        new!(ModelErrorSlotExtractor {
            max_slots: u32::MAX as usize,
            options,
            frames: RefCell::new(Vec::new()),
            slots: RefCell::new(Vec::new()),
            error: RefCell::new(None),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn flush_top_deferred_leading_indicators(&self) {
        let mut frames = self.frames.borrow_mut();
        let Some(top) = frames.last_mut() else {
            return;
        };
        let mut f_data = std::mem::replace(
            top,
            new!(ModelErrorSlotFrame {
                max_slots: 1,
                is_text_node: false,
                in_leading_indicators: false,
                deferred_leading_indicator_slots: Vec::new(),
                flushed_leading_indicators: false,
            }),
        )
        .into_data();
        let _ = f_data.max_slots;
        if f_data.is_text_node && !f_data.flushed_leading_indicators {
            self.slots
                .borrow_mut()
                .append(&mut f_data.deferred_leading_indicator_slots);
            f_data.flushed_leading_indicators = true;
        }
        *top = ModelErrorSlotFrame::from_data(f_data);
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_slot<E: RecoveryItemState + serde::Serialize>(
        &self,
        role: WireErrorSlotRole,
        item: &E,
    ) {
        let _ = self.max_slots;
        let builder = ExpectedOrderedJsonBuilder::new(self.options);
        let wrapped = builder.build_error_json(item);
        if let Some(err) = builder.into_data().error.into_inner() {
            let mut slot = self.error.borrow_mut();
            if slot.is_none() {
                *slot = Some(err);
            }
            return;
        }
        let data!(OrderedJsonValue::Object { mut entries }) = wrapped.into_data() else {
            return;
        };
        if entries.len() == 1 && entries[0].0 == "Error" {
            let (_, payload) = entries.pop().expect("single Error entry");
            let record = new!(WireErrorSlotRecord { role, payload });
            let mut frames = self.frames.borrow_mut();
            if let Some(pos) = frames
                .iter()
                .rposition(|f| f.is_text_node && f.in_leading_indicators)
            {
                let mut f_data = std::mem::replace(
                    &mut frames[pos],
                    new!(ModelErrorSlotFrame {
                        max_slots: 1,
                        is_text_node: false,
                        in_leading_indicators: false,
                        deferred_leading_indicator_slots: Vec::new(),
                        flushed_leading_indicators: false,
                    }),
                )
                .into_data();
                f_data.deferred_leading_indicator_slots.push(record);
                frames[pos] = ModelErrorSlotFrame::from_data(f_data);
                return;
            }
            drop(frames);
            self.slots.borrow_mut().push(record);
        }
    }
}

impl<'tree> TreeVisitor<'tree> for ModelErrorSlotExtractor {
    type Node = recovered::NodeRef<'tree>;
    type Atom = recovered::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        self.frames.borrow_mut().push(new!(ModelErrorSlotFrame {
            max_slots: u32::MAX as usize,
            is_text_node: node.constructor_name() == "TextSyntax",
            in_leading_indicators: false,
            deferred_leading_indicator_slots: Vec::new(),
            flushed_leading_indicators: false,
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, _node: Self::Node) {
        self.flush_top_deferred_leading_indicators();
        self.frames.borrow_mut().pop();
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, field: FieldRef) {
        if field.name == Some("leading_indicators") {
            let mut frames = self.frames.borrow_mut();
            if let Some(top) = frames.last_mut()
                && top.is_text_node
            {
                let mut f_data = std::mem::replace(
                    top,
                    new!(ModelErrorSlotFrame {
                        max_slots: 1,
                        is_text_node: false,
                        in_leading_indicators: false,
                        deferred_leading_indicator_slots: Vec::new(),
                        flushed_leading_indicators: false,
                    }),
                )
                .into_data();
                f_data.in_leading_indicators = true;
                *top = ModelErrorSlotFrame::from_data(f_data);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, field: FieldRef) {
        if field.name == Some("leading_indicators") {
            let mut frames = self.frames.borrow_mut();
            if let Some(top) = frames.last_mut()
                && top.is_text_node
            {
                let mut f_data = std::mem::replace(
                    top,
                    new!(ModelErrorSlotFrame {
                        max_slots: 1,
                        is_text_node: false,
                        in_leading_indicators: false,
                        deferred_leading_indicator_slots: Vec::new(),
                        flushed_leading_indicators: false,
                    }),
                )
                .into_data();
                f_data.in_leading_indicators = false;
                *top = ModelErrorSlotFrame::from_data(f_data);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_field_prefix_error<E: RecoveryItemState + serde::Serialize>(
        &mut self,
        index: usize,
        item: &'tree E,
    ) {
        self.push_slot(
            new!(WireErrorSlotRole::FieldPrefix {
                prefix_index: index
            }),
            item,
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_node_trailing_error<E: RecoveryItemState + serde::Serialize>(
        &mut self,
        index: usize,
        item: &'tree E,
    ) {
        self.flush_top_deferred_leading_indicators();
        self.push_slot(
            new!(WireErrorSlotRole::NodeTrailing {
                trailing_index: index
            }),
            item,
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error<E: RecoveryItemState + serde::Serialize>(&mut self, item: &'tree E) {
        self.push_slot(new!(WireErrorSlotRole::PayloadSlot { slot_tag: 0 }), item);
    }
}

#[requires(true)]
#[ensures(true)]
fn collect_wire_error_slots(
    value: &OrderedJsonValue,
    out: &mut Vec<WireErrorSlotRecord>,
) -> Result<(), String> {
    match value.as_data() {
        data!(OrderedJsonValue::Scalar { .. }) => Ok(()),
        data!(OrderedJsonValue::Array { items }) => {
            for item in items {
                collect_wire_error_slots(item, out)?;
            }
            Ok(())
        }
        data!(OrderedJsonValue::Object { entries }) => {
            if entries.len() == 1 && entries[0].0 == "Error" {
                out.push(new!(WireErrorSlotRecord {
                    role: new!(WireErrorSlotRole::PayloadSlot { slot_tag: 0 }),
                    payload: entries[0].1.clone(),
                }));
                return Ok(());
            }
            if value.is_prefixed_field() {
                let data!(OrderedJsonValue::Array {
                    items: prefix_items
                }) = entries[0].1.as_data()
                else {
                    return Err("prefixed field `prefix` member must be an array".to_owned());
                };
                for (prefix_index, item) in prefix_items.iter().enumerate() {
                    let data!(OrderedJsonValue::Object {
                        entries: item_entries
                    }) = item.as_data()
                    else {
                        return Err(
                            "prefix element must be an `{\"Error\": ...}` object".to_owned()
                        );
                    };
                    if item_entries.len() != 1 || item_entries[0].0 != "Error" {
                        return Err("prefix element must have single `Error` key".to_owned());
                    }
                    out.push(new!(WireErrorSlotRecord {
                        role: new!(WireErrorSlotRole::FieldPrefix { prefix_index }),
                        payload: item_entries[0].1.clone(),
                    }));
                }
                return collect_wire_error_slots(&entries[1].1, out);
            }
            for (key, child) in entries {
                if key == "trailing" {
                    let data!(OrderedJsonValue::Array {
                        items: trailing_items
                    }) = child.as_data()
                    else {
                        return Err("`trailing` member must be an array".to_owned());
                    };
                    for (trailing_index, item) in trailing_items.iter().enumerate() {
                        let data!(OrderedJsonValue::Object {
                            entries: item_entries
                        }) = item.as_data()
                        else {
                            return Err(
                                "trailing element must be an `{\"Error\": ...}` object".to_owned()
                            );
                        };
                        if item_entries.len() != 1 || item_entries[0].0 != "Error" {
                            return Err("trailing element must have single `Error` key".to_owned());
                        }
                        out.push(new!(WireErrorSlotRecord {
                            role: new!(WireErrorSlotRole::NodeTrailing { trailing_index }),
                            payload: item_entries[0].1.clone(),
                        }));
                    }
                } else {
                    collect_wire_error_slots(child, out)?;
                }
            }
            Ok(())
        }
    }
}

/// Independently decode all recovery error slots from the wire `OrderedJsonValue` and verify
/// 1-to-1 ordered conservation against `recovered.parse_tree` and `RecoveredFieldState`.
#[requires(true)]
#[ensures(true)]
fn verify_wire_error_slot_sequence(
    recovered: &RecoveredSyntaxParse,
    wire: &OrderedJsonValue,
    options: JsonRenderOptions,
) -> Result<(), String> {
    let mut wire_slots = Vec::new();
    collect_wire_error_slots(wire, &mut wire_slots)?;

    let mut extractor = ModelErrorSlotExtractor::new(options);
    recovered::TreeNode::visit_in_order(recovered.parse_tree.as_ref(), &mut extractor);
    let extractor_data = extractor.into_data();
    if let Some(err) = extractor_data.error.into_inner() {
        return Err(err);
    }
    let model_slots = extractor_data.slots.into_inner();
    let expected_slot_count =
        jbotci_tree::RecoveredFieldState::recovery_error_slots(recovered.parse_tree.as_ref());
    if model_slots.len() != expected_slot_count {
        return Err(format!(
            "model visitor saw {} error slots but RecoveredFieldState counted {}",
            model_slots.len(),
            expected_slot_count
        ));
    }
    if wire_slots != model_slots {
        return Err(format!(
            "wire JSON error slot sequence mismatch: wire had {} slots, model had {} slots",
            wire_slots.len(),
            model_slots.len()
        ));
    }
    Ok(())
}

#[invariant(!tag.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
struct ModelRoundTripEvent {
    tag: &'static str,
    detail: String,
}

#[invariant(*max_events > 0)]
struct ModelRoundTripEventCollector {
    max_events: usize,
    options: JsonRenderOptions,
    events: Vec<ModelRoundTripEvent>,
    all_wire_mirrored_spans: bool,
    error: Option<String>,
}

impl ModelRoundTripEventCollector {
    #[requires(true)]
    #[ensures(ret.events.is_empty() && ret.all_wire_mirrored_spans)]
    fn new(options: JsonRenderOptions) -> Self {
        new!(ModelRoundTripEventCollector {
            max_events: u32::MAX as usize,
            options,
            events: Vec::new(),
            all_wire_mirrored_spans: true,
            error: None,
        })
    }

    #[requires(!tag.is_empty())]
    #[ensures(true)]
    fn push(&mut self, tag: &'static str, detail: String) {
        let mut data = std::mem::replace(self, Self::new(self.options)).into_data();
        let _ = data.max_events;
        data.events.push(new!(ModelRoundTripEvent { tag, detail }));
        *self = Self::from_data(data);
    }

    #[requires(true)]
    #[ensures(true)]
    fn check_span(&mut self, span: &jbotci_source::SourceSpan) {
        if span.source_id.is_some()
            || span.start.is_some()
            || span.end.is_some()
            || span.byte_start != span.char_start
            || span.byte_end != span.char_end
        {
            let mut data = std::mem::replace(self, Self::new(self.options)).into_data();
            data.all_wire_mirrored_spans = false;
            *self = Self::from_data(data);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn check_morphology_node_spans(&mut self, node: &impl MorphologyTreeNode) {
        #[invariant(*checked_limit > 0)]
        struct MorphologySpanChecker {
            checked_limit: usize,
            all_mirrored: bool,
        }

        impl MorphologySpanChecker {
            #[requires(true)]
            #[ensures(true)]
            fn observe_span(&mut self, span: &jbotci_source::SourceSpan) {
                let ok = span.source_id.is_none()
                    && span.start.is_none()
                    && span.end.is_none()
                    && span.byte_start == span.char_start
                    && span.byte_end == span.char_end;
                if !ok {
                    let mut d = std::mem::replace(
                        self,
                        new!(MorphologySpanChecker {
                            checked_limit: 1,
                            all_mirrored: true,
                        }),
                    )
                    .into_data();
                    let _ = d.checked_limit;
                    d.all_mirrored = false;
                    *self = MorphologySpanChecker::from_data(d);
                }
            }
        }

        impl<'tree> TreeVisitor<'tree> for MorphologySpanChecker {
            type Node = jbotci_morphology::NodeRef<'tree>;
            type Atom = jbotci_morphology::AtomRef<'tree>;

            #[requires(true)]
            #[ensures(true)]
            fn visit_atom(&mut self, atom: Self::Atom) {
                match atom {
                    jbotci_morphology::AtomRef::Phonemes(_)
                    | jbotci_morphology::AtomRef::String(_) => {}
                    jbotci_morphology::AtomRef::SourceSpan(span) => self.observe_span(span),
                    jbotci_morphology::AtomRef::WordSource(source) => {
                        self.observe_span(source.span());
                    }
                }
            }
        }

        let mut checker = new!(MorphologySpanChecker {
            checked_limit: u32::MAX as usize,
            all_mirrored: true,
        });
        MorphologyTreeNode::visit_in_order(node, &mut checker);
        if !checker.into_data().all_mirrored {
            let mut data = std::mem::replace(self, Self::new(self.options)).into_data();
            data.all_wire_mirrored_spans = false;
            *self = Self::from_data(data);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn check_indicators_spans(&mut self, indicators: &WithIndicators<jbotci_morphology::WordLike>) {
        match indicators.as_data() {
            data!(WithIndicators::Plain(word_like)) => self.check_morphology_node_spans(word_like),
            data!(WithIndicators::Emphasized {
                bahe,
                extra_bahe,
                word_like,
            }) => {
                self.check_morphology_node_spans(bahe);
                for extra in extra_bahe {
                    self.check_morphology_node_spans(extra);
                }
                self.check_morphology_node_spans(word_like);
            }
            data!(WithIndicators::WithIndicator {
                base,
                indicator_bahe,
                indicator,
                nai_bahe,
                nai,
            }) => {
                self.check_indicators_spans(base);
                for extra in indicator_bahe {
                    self.check_morphology_node_spans(extra);
                }
                self.check_morphology_node_spans(indicator);
                for extra in nai_bahe {
                    self.check_morphology_node_spans(extra);
                }
                if let Some(nai_word) = nai {
                    self.check_morphology_node_spans(nai_word);
                }
            }
        }
    }

    #[requires(!tag.is_empty())]
    #[ensures(true)]
    fn record_error_item<E: RecoveryItemState + serde::Serialize>(
        &mut self,
        tag: &'static str,
        index: Option<usize>,
        item: &E,
    ) {
        let decoded: SyntaxRecoveryItem =
            match serde_json::to_value(item).and_then(serde_json::from_value) {
                Ok(d) => d,
                Err(err) => {
                    let mut data = std::mem::replace(self, Self::new(self.options)).into_data();
                    if data.error.is_none() {
                        data.error = Some(format!("failed to decode recovery item: {err}"));
                    }
                    *self = Self::from_data(data);
                    return;
                }
            };
        match decoded.as_data() {
            data!(SyntaxRecoveryItem::SkippedTokens { tokens, .. }) => {
                for tok in tokens {
                    self.check_indicators_spans(tok.as_indicators());
                }
            }
            data!(SyntaxRecoveryItem::MissingRequiredField { span, .. }) => {
                self.check_span(span);
            }
        }
        let builder = ExpectedOrderedJsonBuilder::new(self.options);
        let err_json = builder.build_error_json(item);
        self.push(tag, format!("{index:?}:{err_json:?}"));
    }
}

impl<'tree> TreeVisitor<'tree> for ModelRoundTripEventCollector {
    type Node = recovered::NodeRef<'tree>;
    type Atom = recovered::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        self.push(
            "enter_node",
            format!("{}:{}", node.constructor_name(), node.is_variant()),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, node: Self::Node) {
        self.push("exit_node", node.constructor_name().to_owned());
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, field: FieldRef) {
        self.push(
            "enter_field",
            format!("{:?}:{}:{}", field.name, field.index, field.primary),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, field: FieldRef) {
        self.push("exit_field", format!("{:?}:{}", field.name, field.index));
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence(&mut self) {
        self.push("enter_sequence", String::new());
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_sequence(&mut self) {
        self.push("exit_sequence", String::new());
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_chain(&mut self) {
        self.push("enter_chain", String::new());
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_chain(&mut self) {
        self.push("exit_chain", String::new());
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_absent_optional_field(&mut self, field: FieldRef) {
        self.push("absent_field", format!("{:?}:{}", field.name, field.index));
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let recovered::AtomRef::Token(token) = atom;
        self.check_indicators_spans(token.as_indicators());
        let builder = ExpectedOrderedJsonBuilder::new(self.options);
        let tok_json = builder.build_token_json(token);
        self.push("atom", format!("{tok_json:?}"));
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_field_prefix_error<E: RecoveryItemState + serde::Serialize>(
        &mut self,
        index: usize,
        item: &'tree E,
    ) {
        self.record_error_item("field_prefix_error", Some(index), item);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_node_trailing_error<E: RecoveryItemState + serde::Serialize>(
        &mut self,
        index: usize,
        item: &'tree E,
    ) {
        self.record_error_item("node_trailing_error", Some(index), item);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error<E: RecoveryItemState + serde::Serialize>(&mut self, item: &'tree E) {
        self.record_error_item("recovered_error", None, item);
    }
}

#[requires(true)]
#[ensures(true)]
fn collect_model_round_trip_events(
    tree: &recovered::TextSyntax,
    options: JsonRenderOptions,
) -> Result<Vec<ModelRoundTripEvent>, String> {
    let mut collector = ModelRoundTripEventCollector::new(options);
    recovered::TreeNode::visit_in_order(tree, &mut collector);
    let data = collector.into_data();
    if let Some(err) = data.error {
        return Err(err);
    }
    Ok(data.events)
}

#[requires(true)]
#[ensures(true)]
fn spans_match_compact_wire_mirror(tree: &recovered::TextSyntax) -> bool {
    let mut collector = ModelRoundTripEventCollector::new(JsonRenderOptions::default());
    recovered::TreeNode::visit_in_order(tree, &mut collector);
    collector.into_data().all_wire_mirrored_spans
}

/// One rendered elided terminator leaf extracted from either JSON or pretty-tree projection (#1289).
#[invariant(!phonemes.is_empty() && span.is_none_or(|(start, end)| start == end))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElidedLeafRecord {
    pub phonemes: String,
    pub span: Option<(usize, usize)>,
}

#[requires(true)]
#[ensures(true)]
fn collect_tree_value_elided_leaves(value: &TreeValue, out: &mut Vec<ElidedLeafRecord>) {
    match value {
        TreeValue::Node(node) => {
            for entry in &node.entries {
                collect_tree_value_elided_leaves(&entry.value, out);
            }
        }
        TreeValue::Collection(items) => {
            for item in items {
                collect_tree_value_elided_leaves(item, out);
            }
        }
        TreeValue::Syntax { value, .. } => collect_tree_value_elided_leaves(value, out),
        TreeValue::Word {
            phonemes,
            span,
            elided: true,
            ..
        } => {
            out.push(new!(ElidedLeafRecord {
                phonemes: phonemes.clone(),
                span: *span,
            }));
        }
        TreeValue::Word { .. }
        | TreeValue::Verbatim { .. }
        | TreeValue::Error { .. }
        | TreeValue::Span { .. }
        | TreeValue::Text(_) => {}
    }
}

#[requires(true)]
#[ensures(true)]
fn collect_ordered_json_elided_leaves(
    value: &OrderedJsonValue,
    out: &mut Vec<ElidedLeafRecord>,
) -> Result<(), String> {
    match value.as_data() {
        data!(OrderedJsonValue::Scalar { .. }) => Ok(()),
        data!(OrderedJsonValue::Array { items }) => {
            for item in items {
                collect_ordered_json_elided_leaves(item, out)?;
            }
            Ok(())
        }
        data!(OrderedJsonValue::Object { entries }) => {
            let is_elided = entries.iter().any(|(k, v)| {
                k == "elided"
                    && matches!(
                        v.as_data(),
                        data!(OrderedJsonValue::Scalar {
                            scalar: Value::Bool(true)
                        })
                    )
            });
            if is_elided {
                let Some((_, phonemes_val)) = entries.iter().find(|(k, _)| k == "phonemes") else {
                    return Err("elided JSON object missing `phonemes` key".to_owned());
                };
                let data!(OrderedJsonValue::Scalar {
                    scalar: Value::String(phonemes),
                }) = phonemes_val.as_data()
                else {
                    return Err("elided JSON `phonemes` must be a string".to_owned());
                };
                if phonemes.is_empty() {
                    return Err("elided JSON `phonemes` must not be empty".to_owned());
                }
                let span = if let Some((_, span_val)) = entries.iter().find(|(k, _)| k == "span") {
                    let data!(OrderedJsonValue::Array { items }) = span_val.as_data() else {
                        return Err("elided JSON `span` must be an array".to_owned());
                    };
                    if items.len() != 2 {
                        return Err(format!(
                            "elided JSON `span` must have 2 elements, found {}",
                            items.len()
                        ));
                    }
                    let (
                        data!(OrderedJsonValue::Scalar {
                            scalar: Value::Number(n0),
                        }),
                        data!(OrderedJsonValue::Scalar {
                            scalar: Value::Number(n1),
                        }),
                    ) = (items[0].as_data(), items[1].as_data())
                    else {
                        return Err("elided JSON `span` bounds must be numbers".to_owned());
                    };
                    let s = usize::try_from(n0.as_u64().ok_or("non-u64 span start")?)
                        .map_err(|e| e.to_string())?;
                    let e = usize::try_from(n1.as_u64().ok_or("non-u64 span end")?)
                        .map_err(|e| e.to_string())?;
                    if s != e {
                        return Err(format!(
                            "elided JSON `span` must be zero-width, found [{s}, {e}]"
                        ));
                    }
                    Some((s, e))
                } else {
                    None
                };
                out.push(new!(ElidedLeafRecord {
                    phonemes: phonemes.clone(),
                    span,
                }));
                return Ok(());
            }
            for (_, child) in entries {
                collect_ordered_json_elided_leaves(child, out)?;
            }
            Ok(())
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn compare_json_and_tree_elided_leaf_lists(
    json_leaves: &[ElidedLeafRecord],
    tree_leaves: &[ElidedLeafRecord],
    show_elided: bool,
) -> Result<usize, String> {
    if !show_elided {
        if !json_leaves.is_empty() || !tree_leaves.is_empty() {
            return Err(format!(
                "show_elided=false must emit zero elided leaves (json={}, tree={})",
                json_leaves.len(),
                tree_leaves.len()
            ));
        }
        return Ok(0);
    }
    if json_leaves != tree_leaves {
        return Err(format!(
            "JSON elided leaves ({}) diverged from tree elided leaves ({}): json={json_leaves:?} != tree={tree_leaves:?}",
            json_leaves.len(),
            tree_leaves.len()
        ));
    }
    Ok(json_leaves.len())
}

/// Compare the elided leaves of strict JSON against the elided leaves of the strict tree (#1289).
#[requires(true)]
#[ensures(true)]
pub fn verify_strict_json_and_tree_elided_leaves(
    strict: &StrictTextSyntax,
    source: &str,
    options: JsonRenderOptions,
) -> Result<usize, String> {
    let json_text = compact_generated_model_json_string_with_options(strict, options)
        .map_err(|err| format!("strict JSON render failed: {err}"))?;
    let ordered = parse_ordered_json(&json_text)?;
    let mut json_leaves = Vec::new();
    collect_ordered_json_elided_leaves(&ordered, &mut json_leaves)?;

    let tree_opts = TreeRenderOptions {
        phonemes: options.phonemes,
        show_spans: true,
        show_elided: options.show_elided,
        ..TreeRenderOptions::default()
    };
    let tree_val = projected_generated_syntax_tree_value_with_index(
        strict,
        source,
        tree_opts,
        &OutputBudget::unlimited(),
        None,
    )
    .map_err(|err| format!("strict tree projection failed: {err}"))?;
    let mut tree_leaves = Vec::new();
    collect_tree_value_elided_leaves(&tree_val, &mut tree_leaves);

    compare_json_and_tree_elided_leaf_lists(&json_leaves, &tree_leaves, options.show_elided)
}

/// Compare the elided leaves of recovered JSON against the elided leaves of the recovered tree (#1289).
#[requires(true)]
#[ensures(true)]
pub fn verify_recovered_json_and_tree_elided_leaves(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: JsonRenderOptions,
) -> Result<usize, String> {
    let json_text = compact_recovered_syntax_json_string_with_options(recovered, options)
        .map_err(|err| format!("recovered JSON render failed: {err}"))?;
    let ordered = parse_ordered_json(&json_text)?;
    let mut json_leaves = Vec::new();
    collect_ordered_json_elided_leaves(&ordered, &mut json_leaves)?;

    let tree_opts = TreeRenderOptions {
        phonemes: options.phonemes,
        show_spans: true,
        show_elided: options.show_elided,
        ..TreeRenderOptions::default()
    };
    let tree_val = projected_recovered_generated_model_tree_value(
        recovered,
        source,
        tree_opts,
        &OutputBudget::unlimited(),
    )
    .map_err(|err| format!("recovered tree projection failed: {err}"))?;
    let mut tree_leaves = Vec::new();
    collect_tree_value_elided_leaves(&tree_val, &mut tree_leaves);

    compare_json_and_tree_elided_leaf_lists(&json_leaves, &tree_leaves, options.show_elided)
}
