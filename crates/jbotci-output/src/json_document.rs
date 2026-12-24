use std::collections::BTreeMap;

#[allow(unused_imports)]
use bityzba::{expensive_ensures, expensive_requires, invariant, requires};
use serde::{Deserialize, Serialize};
use serde_json::{Number, Value};

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct JsonHandle(pub(crate) usize);

#[invariant(::Null => true)]
#[invariant(::Bool(_) => true)]
#[invariant(::Number(_) => true)]
#[invariant(::String(_) => true)]
#[invariant(::Array(_) => true)]
#[invariant(::Object(_) => true)]
#[derive(Debug, Clone)]
pub(crate) enum JsonNode {
    Null,
    Bool(bool),
    Number(Number),
    String(String),
    Array(Vec<JsonHandle>),
    Object(Vec<(String, JsonHandle)>),
}

#[invariant(true)]
#[derive(Debug)]
pub(crate) struct JsonDocument {
    pub(crate) nodes: Vec<JsonNode>,
    pub(crate) root: JsonHandle,
}

impl JsonDocument {
    #[requires(true)]
    #[ensures(ret.root.0 == 0)]
    pub(crate) fn new() -> Self {
        Self {
            nodes: Vec::new(),
            root: JsonHandle(0),
        }
    }

    #[requires(true)]
    #[ensures(ret.0 < self.nodes.len())]
    pub(crate) fn push(&mut self, node: JsonNode) -> JsonHandle {
        let handle = JsonHandle(self.nodes.len());
        self.nodes.push(node);
        handle
    }

    #[requires(handle.0 < self.nodes.len())]
    #[expensive_requires(self.nodes.iter().enumerate().all(|(index, node)| match node {
        JsonNode::Array(children) => children.iter().all(|child| child.0 < index),
        JsonNode::Object(entries) => entries.iter().all(|(_, child)| child.0 < index),
        JsonNode::Null | JsonNode::Bool(_) | JsonNode::Number(_) | JsonNode::String(_) => true,
    }))]
    #[ensures(ret.root == handle)]
    pub(crate) fn finish(mut self, handle: JsonHandle) -> Self {
        self.root = handle;
        self
    }

    #[requires(self.root.0 < self.nodes.len())]
    #[ensures(true)]
    pub(crate) fn root(&self) -> JsonHandle {
        self.root
    }

    #[requires(handle.0 < self.nodes.len())]
    #[ensures(true)]
    pub(crate) fn node(&self, handle: JsonHandle) -> &JsonNode {
        &self.nodes[handle.0]
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|document| document.root.0 < document.nodes.len()) || ret.is_err())]
    pub(crate) fn from_bounded_serde<T: Serialize>(
        value: &T,
        limit: crate::budget::ByteLimit,
    ) -> Result<Self, crate::OutputError> {
        let bytes = crate::budget::bounded_json(value, limit)
            .map_err(|error| crate::OutputError::from_json(error, limit))?;
        let mut deserializer = serde_json::Deserializer::from_slice(&bytes);
        deserializer.disable_recursion_limit();
        let value = Value::deserialize(serde_stacker::Deserializer::new(&mut deserializer))
            .map_err(|error| crate::OutputError::Json(error.to_string()))?;
        Ok(Self::from_value(value))
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|document| document.root.0 < document.nodes.len()) || ret.is_err())]
    pub(crate) fn from_serde<T: Serialize>(value: &T) -> Result<Self, crate::OutputError> {
        let value = value
            .serialize(serde_stacker::Serializer::new(
                serde_json::value::Serializer,
            ))
            .map_err(|error| crate::OutputError::Json(error.to_string()))?;
        Ok(Self::from_value(value))
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|handle| handle.0 < self.nodes.len()) || ret.is_err())]
    pub(crate) fn append_serialized<T: Serialize>(
        &mut self,
        value: &T,
    ) -> Result<JsonHandle, crate::OutputError> {
        let value = value
            .serialize(serde_stacker::Serializer::new(
                serde_json::value::Serializer,
            ))
            .map_err(|error| crate::OutputError::Json(error.to_string()))?;
        Ok(self.append_value(value))
    }

    #[requires(true)]
    #[ensures(ret.root.0 < ret.nodes.len())]
    pub(crate) fn from_value(value: Value) -> Self {
        let mut document = Self::new();
        let root = document.append_value(value);
        document.finish(root)
    }

    #[requires(true)]
    #[ensures(ret.0 < self.nodes.len())]
    pub(crate) fn append_value(&mut self, value: Value) -> JsonHandle {
        #[invariant(::Value(_) => true)]
        #[invariant(::Array { .. } => true)]
        #[invariant(::Object { .. } => true)]
        enum Frame {
            Value(Value),
            Array {
                items: std::vec::IntoIter<Value>,
                children: Vec<JsonHandle>,
            },
            Object {
                fields: serde_json::map::IntoIter,
                pending_key: Option<String>,
                entries: Vec<(String, JsonHandle)>,
            },
        }

        let mut frames = vec![Frame::Value(value)];
        let mut completed = None;
        while let Some(frame) = frames.pop() {
            match frame {
                Frame::Value(value) => match value {
                    Value::Array(items) => frames.push(Frame::Array {
                        items: items.into_iter(),
                        children: Vec::new(),
                    }),
                    Value::Object(fields) => frames.push(Frame::Object {
                        fields: fields.into_iter(),
                        pending_key: None,
                        entries: Vec::new(),
                    }),
                    Value::Null => completed = Some(self.push(JsonNode::Null)),
                    Value::Bool(value) => completed = Some(self.push(JsonNode::Bool(value))),
                    Value::Number(value) => completed = Some(self.push(JsonNode::Number(value))),
                    Value::String(value) => completed = Some(self.push(JsonNode::String(value))),
                },
                Frame::Array {
                    mut items,
                    mut children,
                } => {
                    if let Some(child) = completed.take() {
                        children.push(child);
                    }
                    if let Some(item) = items.next() {
                        frames.push(Frame::Array { items, children });
                        frames.push(Frame::Value(item));
                    } else {
                        completed = Some(self.push(JsonNode::Array(children)));
                    }
                }
                Frame::Object {
                    mut fields,
                    pending_key,
                    mut entries,
                } => {
                    if let Some(child) = completed.take() {
                        entries.push((pending_key.expect("an object value has a key"), child));
                    }
                    if let Some((key, value)) = fields.next() {
                        frames.push(Frame::Object {
                            fields,
                            pending_key: Some(key),
                            entries,
                        });
                        frames.push(Frame::Value(value));
                    } else {
                        completed = Some(self.push(JsonNode::Object(entries)));
                    }
                }
            }
        }
        completed.expect("a JSON value produces one root")
    }

    #[requires(self.root.0 < self.nodes.len())]
    #[expensive_requires({
        let mut reachable = vec![false; self.nodes.len()];
        let mut pending = vec![self.root];
        let mut unique = true;
        while let Some(handle) = pending.pop() {
            if reachable[handle.0] {
                unique = false;
                continue;
            }
            reachable[handle.0] = true;
            match &self.nodes[handle.0] {
                JsonNode::Array(children) => pending.extend(children),
                JsonNode::Object(entries) => {
                    pending.extend(entries.iter().map(|(_, child)| *child))
                }
                JsonNode::Null | JsonNode::Bool(_) | JsonNode::Number(_) | JsonNode::String(_) => {}
            }
        }
        unique
    })]
    #[ensures(true)]
    pub(crate) fn into_value(self) -> Value {
        let Self { nodes, root } = self;
        let mut reachable = vec![false; nodes.len()];
        let mut pending = vec![root];
        while let Some(handle) = pending.pop() {
            if reachable[handle.0] {
                continue;
            }
            reachable[handle.0] = true;
            match &nodes[handle.0] {
                JsonNode::Array(children) => pending.extend(children),
                JsonNode::Object(entries) => {
                    pending.extend(entries.iter().map(|(_, child)| *child))
                }
                JsonNode::Null | JsonNode::Bool(_) | JsonNode::Number(_) | JsonNode::String(_) => {}
            }
        }
        let mut values = nodes.iter().map(|_| None).collect::<Vec<_>>();
        for (index, node) in nodes.into_iter().enumerate() {
            if !reachable[index] {
                continue;
            }
            let value = match node {
                JsonNode::Null => Value::Null,
                JsonNode::Bool(value) => Value::Bool(value),
                JsonNode::Number(value) => Value::Number(value),
                JsonNode::String(value) => Value::String(value),
                JsonNode::Array(children) => Value::Array(
                    children
                        .into_iter()
                        .map(|child| {
                            values[child.0]
                                .take()
                                .expect("child converted before parent")
                        })
                        .collect(),
                ),
                JsonNode::Object(entries) => Value::Object(
                    entries
                        .into_iter()
                        .map(|(key, child)| {
                            (
                                key,
                                values[child.0]
                                    .take()
                                    .expect("child converted before parent"),
                            )
                        })
                        .collect(),
                ),
            };
            values[index] = Some(value);
        }
        values[root.0]
            .take()
            .expect("the root is converted exactly once")
    }

    #[requires(self.root.0 < self.nodes.len())]
    #[ensures(ret.root.0 < ret.nodes.len())]
    pub(crate) fn compact(&self) -> Self {
        let mut result = Self::new();
        let mut mapped = Vec::with_capacity(self.nodes.len());
        for index in 0..self.nodes.len() {
            let source = JsonHandle(index);
            let compacted = self.compact_node(source, &mut result, &mapped);
            mapped.push(Some(compacted));
        }
        result.finish(mapped[self.root.0].expect("the root was compacted"))
    }

    #[requires(source.0 < self.nodes.len())]
    #[requires(mapped.len() == source.0)]
    #[ensures(ret.0 < result.nodes.len())]
    fn compact_node(
        &self,
        source: JsonHandle,
        result: &mut Self,
        mapped: &[Option<JsonHandle>],
    ) -> JsonHandle {
        match self.node(source) {
            JsonNode::Null => result.push(JsonNode::Null),
            JsonNode::Bool(value) => result.push(JsonNode::Bool(*value)),
            JsonNode::Number(value) => result.push(JsonNode::Number(value.clone())),
            JsonNode::String(value) => result.push(JsonNode::String(value.clone())),
            JsonNode::Array(children) => {
                let children = children
                    .iter()
                    .map(|child| mapped[child.0].expect("child compacted before parent"))
                    .filter(|child| !result.is_omitted(*child))
                    .collect();
                result.push(JsonNode::Array(children))
            }
            JsonNode::Object(entries) => {
                let entries = if entries.iter().any(|(key, _)| key == "span")
                    && entries.iter().any(|(key, _)| key == "dialect_origin")
                {
                    entries
                        .iter()
                        .filter(|(key, _)| key != "dialect_origin")
                        .cloned()
                        .collect::<Vec<_>>()
                } else {
                    entries.clone()
                };
                if let Some(span) = compact_span_object(self, &entries, mapped) {
                    return result.push(span);
                }
                if let Some(constructor) = self.compact_raw_constructor(&entries, result, mapped) {
                    return constructor;
                }
                if let Some(constructor) = entries.iter().find_map(|(key, value)| {
                    if key != "kind" {
                        return None;
                    }
                    let JsonNode::String(kind) = self.node(*value) else {
                        return None;
                    };
                    compact_constructor_name(kind)
                }) {
                    let payload = entries
                        .iter()
                        .filter(|(key, _)| key != "kind")
                        .filter_map(|(key, child)| {
                            let child = mapped[child.0].expect("child compacted before parent");
                            (!result.is_omitted(child)).then_some((key.clone(), child))
                        })
                        .collect();
                    let payload = result.push(JsonNode::Object(payload));
                    return result.push(JsonNode::Object(vec![(constructor.to_owned(), payload)]));
                }
                if is_prefixed_field_object(self, &entries) {
                    let mut compacted = Vec::new();
                    for name in ["prefix", "value"] {
                        for (key, child) in &entries {
                            if key == name {
                                compacted.push((
                                    key.clone(),
                                    mapped[child.0].expect("child compacted before parent"),
                                ));
                            }
                        }
                    }
                    return result.push(JsonNode::Object(compacted));
                }

                // A generated enum variant serializes as a one-key wrapper,
                // `{"Variant": payload}`. The key is the only record of the
                // variant, so it stays even when the payload compacts to null
                // or `[]`. Otherwise the wrapper becomes `{}`, and plain JSON
                // gets a different shape from `--show-elided` JSON, which
                // puts the elided terminator in that payload (#1301).
                let wraps_variant = matches!(
                    entries.as_slice(),
                    [(key, _)] if crate::json::find_generated_variant_schema(key).is_some()
                );
                let mut compacted = Vec::new();
                let mut leading_indicators = None;
                let mut trailing = None;
                for (key, child) in &entries {
                    let child = mapped[child.0].expect("child compacted before parent");
                    if key == "leading_indicators" {
                        let child = compact_leading_indicators(result, child);
                        if !result.is_omitted(child) {
                            leading_indicators = Some(child);
                        }
                        continue;
                    }
                    if result.is_omitted(child) && !wraps_variant {
                        continue;
                    }
                    if key == "trailing" {
                        trailing = Some((key.clone(), child));
                    } else {
                        compacted.push((key.clone(), child));
                    }
                }
                if let Some(child) = leading_indicators {
                    compacted.push(("leading_indicators".to_owned(), child));
                }
                if let Some(trailing) = trailing {
                    compacted.push(trailing);
                }
                let object = result.push(JsonNode::Object(compacted));
                result.compact_result_constructor(object).unwrap_or(object)
            }
        }
    }

    #[expensive_requires(entries.iter().all(|(_, child)| child.0 < mapped.len()))]
    #[ensures(ret.is_none_or(|handle| handle.0 < result.nodes.len()))]
    fn compact_raw_constructor(
        &self,
        entries: &[(String, JsonHandle)],
        result: &mut Self,
        mapped: &[Option<JsonHandle>],
    ) -> Option<JsonHandle> {
        let [(constructor, payload)] = entries else {
            return None;
        };
        let field = crate::json::constructor_single_payload_field(constructor)?;
        let JsonNode::Object(fields) = self.node(*payload) else {
            return None;
        };
        if fields.len() != 1 {
            return None;
        }
        let (name, child) = &fields[0];
        if name != field {
            return None;
        }
        let child = mapped[child.0].expect("child compacted before parent");
        let payload = result.push(JsonNode::Object(vec![(constructor.clone(), child)]));
        Some(payload)
    }

    #[requires(object.0 < self.nodes.len())]
    #[ensures(ret.is_none_or(|handle| handle.0 < self.nodes.len()))]
    fn compact_result_constructor(&mut self, object: JsonHandle) -> Option<JsonHandle> {
        let JsonNode::Object(entries) = self.node(object).clone() else {
            return None;
        };
        let [(constructor, payload)] = entries.as_slice() else {
            return None;
        };
        let field = crate::json::constructor_single_payload_field(constructor)?;
        let JsonNode::Object(fields) = self.node(*payload) else {
            return None;
        };
        if fields.len() != 1 || fields[0].0 != field {
            return None;
        }
        let child = fields[0].1;
        Some(self.push(JsonNode::Object(vec![(constructor.clone(), child)])))
    }

    #[requires(self.root.0 < self.nodes.len() && expected.root.0 < expected.nodes.len())]
    #[ensures(true)]
    pub(crate) fn assert_json_equal(&self, expected: &Self) {
        let mut pending = vec![(self.root(), expected.root(), "$".to_owned())];
        while let Some((actual, expected_handle, path)) = pending.pop() {
            match (self.node(actual), expected.node(expected_handle)) {
                (JsonNode::Null, JsonNode::Null) => {}
                (JsonNode::Bool(actual), JsonNode::Bool(expected)) => {
                    assert_eq!(actual, expected, "JSON mismatch at {path}")
                }
                (JsonNode::Number(actual), JsonNode::Number(expected)) => {
                    assert_eq!(actual, expected, "JSON mismatch at {path}")
                }
                (JsonNode::String(actual), JsonNode::String(expected)) => {
                    assert_eq!(actual, expected, "JSON mismatch at {path}")
                }
                (JsonNode::Array(actual), JsonNode::Array(expected)) => {
                    assert_eq!(actual.len(), expected.len(), "array length at {path}");
                    for (index, (actual, expected)) in actual.iter().zip(expected).enumerate().rev()
                    {
                        pending.push((*actual, *expected, format!("{path}[{index}]")));
                    }
                }
                (JsonNode::Object(actual), JsonNode::Object(expected)) => {
                    assert_eq!(actual.len(), expected.len(), "object field count at {path}");
                    for ((actual_name, actual), (expected_name, expected)) in
                        actual.iter().zip(expected).rev()
                    {
                        assert_eq!(actual_name, expected_name, "object field order at {path}");
                        pending.push((*actual, *expected, format!("{path}.{actual_name}")));
                    }
                }
                (actual, expected) => panic!(
                    "JSON node kind mismatch at {path}: actual {actual:?}, expected {expected:?}"
                ),
            }
        }
    }

    #[requires(handle.0 < self.nodes.len())]
    #[ensures(true)]
    fn is_omitted(&self, handle: JsonHandle) -> bool {
        matches!(self.node(handle), JsonNode::Null)
            || matches!(self.node(handle), JsonNode::Array(items) if items.is_empty())
    }
}

#[requires(true)]
#[ensures(true)]
fn compact_constructor_name(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "rafsi" => "Rafsi",
        "hyphen" => "Hyphen",
        _ => return None,
    })
}

#[expensive_requires(entries.iter().all(|(_, child)| child.0 < document.nodes.len()))]
#[ensures(true)]
fn is_prefixed_field_object(document: &JsonDocument, entries: &[(String, JsonHandle)]) -> bool {
    entries.len() == 2
        && entries.iter().any(|(key, child)| {
            key == "prefix"
                && matches!(document.node(*child), JsonNode::Array(items) if !items.is_empty())
        })
        && entries.iter().any(|(key, _)| key == "value")
}

#[expensive_requires(entries.iter().all(|(_, child)| child.0 < document.nodes.len()))]
#[expensive_requires(entries.iter().all(|(_, child)| child.0 < mapped.len()))]
#[ensures(true)]
fn compact_span_object(
    document: &JsonDocument,
    entries: &[(String, JsonHandle)],
    mapped: &[Option<JsonHandle>],
) -> Option<JsonNode> {
    let fields = entries
        .iter()
        .map(|(key, child)| (key.as_str(), *child))
        .collect::<BTreeMap<_, _>>();
    for key in [
        "source_id",
        "byte_start",
        "byte_end",
        "char_start",
        "char_end",
    ] {
        if !fields.contains_key(key) {
            return None;
        }
    }
    for key in ["char_start", "char_end"] {
        let JsonNode::Number(value) = document.node(fields[key]) else {
            return None;
        };
        value.as_u64()?;
    }
    Some(JsonNode::Array(vec![
        mapped[fields["char_start"].0].expect("span start compacted before its object"),
        mapped[fields["char_end"].0].expect("span end compacted before its object"),
    ]))
}

#[requires(child.0 < document.nodes.len())]
#[ensures(ret.0 < document.nodes.len())]
fn compact_leading_indicators(document: &mut JsonDocument, child: JsonHandle) -> JsonHandle {
    let mut prefixed = Vec::new();
    let mut current = child;
    let mut result = loop {
        match document.node(current).clone() {
            JsonNode::Array(items) => {
                let mut compacted = Vec::new();
                for item in items {
                    for item in compact_leading_indicator(document, item) {
                        if !document.is_omitted(item) {
                            compacted.push(item);
                        }
                    }
                }
                break document.push(JsonNode::Array(compacted));
            }
            JsonNode::Object(entries) if is_prefixed_field_object(document, &entries) => {
                current = entries
                    .iter()
                    .find(|(key, _)| key == "value")
                    .expect("a prefixed field has a value")
                    .1;
                prefixed.push(entries);
            }
            _ => break current,
        }
    };
    for entries in prefixed.into_iter().rev() {
        let compacted = entries
            .into_iter()
            .map(|(key, child)| {
                let child = if key == "value" { result } else { child };
                (key, child)
            })
            .collect();
        result = document.push(JsonNode::Object(compacted));
    }
    result
}

#[requires(child.0 < document.nodes.len())]
#[expensive_ensures(ret.iter().all(|child| child.0 < document.nodes.len()))]
fn compact_leading_indicator(document: &mut JsonDocument, child: JsonHandle) -> Vec<JsonHandle> {
    let mut current = child;
    let mut frames = Vec::new();
    loop {
        let JsonNode::Object(entries) = document.node(current) else {
            return if frames.is_empty() {
                vec![current]
            } else {
                vec![child]
            };
        };
        if entries.len() != 1 || entries[0].0 != "WithIndicator" {
            break;
        }
        let JsonNode::Object(payload) = document.node(entries[0].1) else {
            return vec![child];
        };
        let Some(base) = payload.iter().find(|(key, _)| key == "base") else {
            return vec![child];
        };
        let mut record = Vec::new();
        if let Some(indicator) = payload.iter().find(|(key, _)| key == "indicator") {
            record.push(("indicator".to_owned(), indicator.1));
        }
        if let Some(nai) = payload.iter().find(|(key, _)| key == "nai")
            && !document.is_omitted(nai.1)
        {
            record.push(("nai".to_owned(), nai.1));
        }
        frames.push(record);
        current = base.1;
    }
    let valid_base = matches!(document.node(current), JsonNode::Object(entries) if entries.iter().any(|(key, _)| key == "indicator"));
    if !valid_base {
        return vec![child];
    }
    let mut indicators = vec![current];
    for record in frames.into_iter().rev() {
        indicators.push(document.push(JsonNode::Object(record)));
    }
    indicators
}

#[cfg(all(test, feature = "expensive_contracts"))]
mod tests {
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};

    use super::{JsonDocument, JsonHandle, JsonNode};

    #[test]
    #[should_panic]
    #[requires(true)]
    #[ensures(true)]
    fn finish_rejects_an_invalid_first_self_edge() {
        let mut document = JsonDocument::new();
        document.nodes.push(JsonNode::Array(vec![JsonHandle(0)]));
        let _ = document.finish(JsonHandle(0));
    }

    #[test]
    #[should_panic]
    #[requires(true)]
    #[ensures(true)]
    fn into_value_rejects_a_shared_reachable_child() {
        let mut document = JsonDocument::new();
        let leaf = document.push(JsonNode::Null);
        let shared = document.push(JsonNode::Array(vec![leaf]));
        let root = document.push(JsonNode::Array(vec![shared, shared]));
        let document = document.finish(root);
        let _ = document.into_value();
    }
}
