#[allow(unused_imports)]
use bityzba::{data, ensures, requires, try_new};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::model::{MeksoExprData, MeksoRunData};
use super::{
    ChainLink, FractionKind, GroupKind, HorizontalOperator, IndexKind, MeksoDocument, MeksoExpr,
    MeksoNumberSign, MeksoPrefix, MeksoRun, PlainOccurrence,
};

/// A formula as a flat list of node records in pre-order. Each record holds
/// the scalar fields of one node, and the records of its children follow it.
/// The JSON nesting stays constant, so a formula with deep grouping crosses
/// the worker boundary under the default recursion limit of serde_json.
#[requires(true)]
#[ensures(matches!(&ret, Value::Array(records) if !records.is_empty()))]
fn expression_to_json(expression: &MeksoExpr) -> Value {
    let mut records = Vec::new();
    let mut pending = vec![expression];
    while let Some(expression) = pending.pop() {
        records.push(node_record(expression));
        push_children_reversed(expression, &mut pending);
    }
    Value::Array(records)
}

/// The scalar fields of one node. They determine its number of children.
#[requires(true)]
#[ensures(matches!(&ret, Value::Object(object) if object.contains_key("kind")))]
fn node_record(expression: &MeksoExpr) -> Value {
    match expression.as_data() {
        data!(MeksoExpr::Numeral { text }) => json("numeral", [("text", text.as_str().into())]),
        data!(MeksoExpr::Identifier { text, upright }) => json(
            "identifier",
            [
                ("text", text.as_str().into()),
                ("upright", (*upright).into()),
            ],
        ),
        data!(MeksoExpr::Literal { text }) => json("literal", [("text", text.as_str().into())]),
        data!(MeksoExpr::Operator { text }) => json("operator", [("text", text.as_str().into())]),
        data!(MeksoExpr::Row { items }) => json("row", [("count", items.len().into())]),
        data!(MeksoExpr::Space) => json("space", []),
        data!(MeksoExpr::Group { kind, .. }) => json("group", [("group-kind", kind_to_json(kind))]),
        data!(MeksoExpr::Signed { sign, .. }) => json("signed", [("sign", sign_to_json(sign))]),
        data!(MeksoExpr::Prefix { operator, .. }) => {
            json("prefix", [("operator", prefix_to_json(operator))])
        }
        data!(MeksoExpr::Chain { links, .. }) => json(
            "chain",
            [(
                "operators",
                Value::Array(
                    links
                        .iter()
                        .map(|link| horizontal_to_json(&link.operator))
                        .collect(),
                ),
            )],
        ),
        data!(MeksoExpr::Fraction { kind, .. }) => {
            json("fraction", [("fraction-kind", fraction_to_json(kind))])
        }
        data!(MeksoExpr::Power { .. }) => json("power", []),
        data!(MeksoExpr::Root { index, .. }) => json("root", [("indexed", index.is_some().into())]),
        data!(MeksoExpr::Index { kind, .. }) => {
            json("index", [("index-kind", index_to_json(kind))])
        }
        data!(MeksoExpr::Repeat { period, .. }) => {
            json("repeat", [("period", period.as_str().into())])
        }
        data!(MeksoExpr::Overline { .. }) => json("overline", []),
        data!(MeksoExpr::Call { arguments, .. }) => {
            json("call", [("count", arguments.len().into())])
        }
        data!(MeksoExpr::Vector { elements }) => json("vector", [("count", elements.len().into())]),
        data!(MeksoExpr::Postfix { .. }) => json("postfix", []),
        data!(MeksoExpr::NamedGroup { .. }) => json("named-group", []),
    }
}

/// Push the children of a node so that the first child is popped first. The
/// order is the field order of the node, and `node_from_record` takes them in
/// the same order.
#[requires(true)]
#[ensures(pending.len() >= old(pending.len()))]
fn push_children_reversed<'a>(expression: &'a MeksoExpr, pending: &mut Vec<&'a MeksoExpr>) {
    match expression.as_data() {
        data!(MeksoExpr::Numeral { .. })
        | data!(MeksoExpr::Identifier { .. })
        | data!(MeksoExpr::Literal { .. })
        | data!(MeksoExpr::Operator { .. })
        | data!(MeksoExpr::Space) => {}
        data!(MeksoExpr::Row { items }) => pending.extend(items.iter().rev()),
        data!(MeksoExpr::Group { body, .. })
        | data!(MeksoExpr::Signed { body, .. })
        | data!(MeksoExpr::Prefix { body, .. })
        | data!(MeksoExpr::Overline { body }) => pending.push(body),
        data!(MeksoExpr::Chain { first, links }) => {
            pending.extend(links.iter().rev().map(|link| &link.operand));
            pending.push(first);
        }
        data!(MeksoExpr::Fraction {
            numerator,
            denominator,
            ..
        }) => pending.extend([&**denominator, &**numerator]),
        data!(MeksoExpr::Power { base, exponent }) => pending.extend([&**exponent, &**base]),
        data!(MeksoExpr::Root { radicand, index }) => {
            if let Some(index) = index {
                pending.push(index);
            }
            pending.push(radicand);
        }
        data!(MeksoExpr::Index { base, index, .. }) => pending.extend([&**index, &**base]),
        data!(MeksoExpr::Repeat { prefix, .. }) => pending.push(prefix),
        data!(MeksoExpr::Call {
            function,
            arguments,
        }) => {
            pending.extend(arguments.iter().rev());
            pending.push(function);
        }
        data!(MeksoExpr::Vector { elements }) => pending.extend(elements.iter().rev()),
        data!(MeksoExpr::Postfix {
            left,
            right,
            operator,
        }) => pending.extend([&**operator, &**right, &**left]),
        data!(MeksoExpr::NamedGroup { introducer, body }) => {
            pending.extend([&**body, &**introducer])
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn json<const N: usize>(kind: &'static str, fields: [(&'static str, Value); N]) -> Value {
    let mut object = Map::new();
    object.insert("kind".to_owned(), kind.into());
    for (key, value) in fields {
        object.insert(key.to_owned(), value);
    }
    Value::Object(object)
}

#[requires(true)]
#[ensures(true)]
fn kind_to_json(kind: &GroupKind) -> Value {
    match kind {
        GroupKind::Parentheses => "parentheses",
        GroupKind::Brackets => "brackets",
    }
    .into()
}

#[requires(true)]
#[ensures(true)]
fn sign_to_json(sign: &MeksoNumberSign) -> Value {
    match sign {
        MeksoNumberSign::Positive => "positive",
        MeksoNumberSign::Negative => "negative",
    }
    .into()
}

#[requires(true)]
#[ensures(true)]
fn prefix_to_json(prefix: &MeksoPrefix) -> Value {
    match prefix {
        MeksoPrefix::Approximate => "approximate",
        MeksoPrefix::AtMost => "at-most",
        MeksoPrefix::AtLeast => "at-least",
        MeksoPrefix::LessThan => "less-than",
        MeksoPrefix::GreaterThan => "greater-than",
    }
    .into()
}

#[requires(true)]
#[ensures(true)]
fn horizontal_to_json(operator: &HorizontalOperator) -> Value {
    match operator {
        HorizontalOperator::Add => "add",
        HorizontalOperator::Subtract => "subtract",
        HorizontalOperator::Multiply => "multiply",
        HorizontalOperator::Ratio => "ratio",
    }
    .into()
}

#[requires(true)]
#[ensures(true)]
fn fraction_to_json(kind: &FractionKind) -> Value {
    match kind {
        FractionKind::Literal => "literal",
        FractionKind::Division => "division",
    }
    .into()
}

#[requires(true)]
#[ensures(true)]
fn index_to_json(kind: &IndexKind) -> Value {
    match kind {
        IndexKind::Subscript => "subscript",
        IndexKind::Base => "base",
    }
    .into()
}

/// Rebuild a formula from its pre-order node records. In reverse order every
/// record finds the nodes of its children already built on top of the stack,
/// the first child on top.
#[requires(true)]
#[ensures(true)]
fn expression_from_json(value: Value) -> Result<MeksoExpr, String> {
    let Value::Array(records) = value else {
        return Err("a formula must be a JSON array of node records".to_owned());
    };
    let mut built = Vec::new();
    for record in records.into_iter().rev() {
        let Value::Object(mut object) = record else {
            return Err("a formula node must be a JSON object".to_owned());
        };
        let expression = node_from_record(&mut object, &mut built)?;
        built.push(expression);
    }
    let expression = built
        .pop()
        .ok_or_else(|| "a formula needs at least one node".to_owned())?;
    if !built.is_empty() {
        return Err("a formula holds nodes outside its root".to_owned());
    }
    Ok(expression)
}

/// Build one node from its record, and take its children from the stack.
#[requires(true)]
#[ensures(ret.is_ok() -> built.len() <= old(built.len()))]
fn node_from_record(
    object: &mut Map<String, Value>,
    built: &mut Vec<MeksoExpr>,
) -> Result<MeksoExpr, String> {
    let kind = text_field(object, "kind")?;
    match kind.as_str() {
        "numeral" => try_new!(MeksoExpr::Numeral {
            text: text_field(object, "text")?,
        }),
        "identifier" => try_new!(MeksoExpr::Identifier {
            text: text_field(object, "text")?,
            upright: bool_field(object, "upright")?,
        }),
        "literal" => try_new!(MeksoExpr::Literal {
            text: text_field(object, "text")?,
        }),
        "operator" => try_new!(MeksoExpr::Operator {
            text: text_field(object, "text")?,
        }),
        "row" => {
            let items = take_children(built, count_field(object)?)?;
            try_new!(MeksoExpr::Row { items })
        }
        "space" => try_new!(MeksoExpr::Space),
        "group" => {
            let kind = group_kind_field(object)?;
            let body = Box::new(take_child(built)?);
            try_new!(MeksoExpr::Group { kind, body })
        }
        "signed" => {
            let sign = sign_field(object)?;
            let body = Box::new(take_child(built)?);
            try_new!(MeksoExpr::Signed { sign, body })
        }
        "prefix" => {
            let operator = prefix_field(object)?;
            let body = Box::new(take_child(built)?);
            try_new!(MeksoExpr::Prefix { operator, body })
        }
        "chain" => {
            let operators = operators_field(object)?;
            let first = Box::new(take_child(built)?);
            let links = operators
                .into_iter()
                .map(|operator| {
                    Ok(ChainLink {
                        operator,
                        operand: take_child(built)?,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            try_new!(MeksoExpr::Chain { first, links })
        }
        "fraction" => {
            let kind = fraction_kind_field(object)?;
            let numerator = Box::new(take_child(built)?);
            let denominator = Box::new(take_child(built)?);
            try_new!(MeksoExpr::Fraction {
                kind,
                numerator,
                denominator,
            })
        }
        "power" => {
            let base = Box::new(take_child(built)?);
            let exponent = Box::new(take_child(built)?);
            try_new!(MeksoExpr::Power { base, exponent })
        }
        "root" => {
            let indexed = bool_field(object, "indexed")?;
            let radicand = Box::new(take_child(built)?);
            let index = if indexed {
                Some(Box::new(take_child(built)?))
            } else {
                None
            };
            try_new!(MeksoExpr::Root { radicand, index })
        }
        "index" => {
            let kind = index_kind_field(object)?;
            let base = Box::new(take_child(built)?);
            let index = Box::new(take_child(built)?);
            try_new!(MeksoExpr::Index { kind, base, index })
        }
        "repeat" => {
            let period = text_field(object, "period")?;
            let prefix = Box::new(take_child(built)?);
            try_new!(MeksoExpr::Repeat { prefix, period })
        }
        "overline" => {
            let body = Box::new(take_child(built)?);
            try_new!(MeksoExpr::Overline { body })
        }
        "call" => {
            let count = count_field(object)?;
            let function = Box::new(take_child(built)?);
            let arguments = take_children(built, count)?;
            try_new!(MeksoExpr::Call {
                function,
                arguments,
            })
        }
        "vector" => {
            let elements = take_children(built, count_field(object)?)?;
            try_new!(MeksoExpr::Vector { elements })
        }
        "postfix" => {
            let left = Box::new(take_child(built)?);
            let right = Box::new(take_child(built)?);
            let operator = Box::new(take_child(built)?);
            try_new!(MeksoExpr::Postfix {
                left,
                right,
                operator,
            })
        }
        "named-group" => {
            let introducer = Box::new(take_child(built)?);
            let body = Box::new(take_child(built)?);
            try_new!(MeksoExpr::NamedGroup { introducer, body })
        }
        _ => return Err(format!("unknown formula kind {kind:?}")),
    }
    .map_err(|error| error.to_string())
}

#[requires(true)]
#[ensures(ret.is_ok() -> built.len() + 1 == old(built.len()))]
fn take_child(built: &mut Vec<MeksoExpr>) -> Result<MeksoExpr, String> {
    built
        .pop()
        .ok_or_else(|| "a formula node misses a child".to_owned())
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|children| children.len() == count) || ret.is_err())]
fn take_children(built: &mut Vec<MeksoExpr>, count: usize) -> Result<Vec<MeksoExpr>, String> {
    if count > built.len() {
        return Err("a formula node misses a child".to_owned());
    }
    // The first child is on top of the stack.
    let start = built.len() - count;
    Ok(built.drain(start..).rev().collect())
}

#[requires(true)]
#[ensures(true)]
fn count_field(object: &mut Map<String, Value>) -> Result<usize, String> {
    object
        .remove("count")
        .and_then(|count| count.as_u64())
        .and_then(|count| usize::try_from(count).ok())
        .ok_or_else(|| "missing child count".to_owned())
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|operators| !operators.is_empty()) || ret.is_err())]
fn operators_field(object: &mut Map<String, Value>) -> Result<Vec<HorizontalOperator>, String> {
    let Some(Value::Array(operators)) = object.remove("operators") else {
        return Err("a chain needs an operators array".to_owned());
    };
    if operators.is_empty() {
        return Err("a chain needs at least one operator".to_owned());
    }
    operators
        .iter()
        .map(|operator| match operator.as_str() {
            Some("add") => Ok(HorizontalOperator::Add),
            Some("subtract") => Ok(HorizontalOperator::Subtract),
            Some("multiply") => Ok(HorizontalOperator::Multiply),
            Some("ratio") => Ok(HorizontalOperator::Ratio),
            _ => Err("unknown horizontal operator".to_owned()),
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn expression_field(object: &mut Map<String, Value>, key: &str) -> Result<MeksoExpr, String> {
    expression_from_json(object.remove(key).ok_or_else(|| format!("missing {key}"))?)
}

#[requires(true)]
#[ensures(true)]
fn text_field(object: &mut Map<String, Value>, key: &str) -> Result<String, String> {
    match object.remove(key) {
        Some(Value::String(text)) => Ok(text),
        _ => Err(format!("{key} must be a string")),
    }
}

#[requires(true)]
#[ensures(true)]
fn bool_field(object: &mut Map<String, Value>, key: &str) -> Result<bool, String> {
    match object.remove(key) {
        Some(Value::Bool(value)) => Ok(value),
        _ => Err(format!("{key} must be a boolean")),
    }
}

#[requires(true)]
#[ensures(true)]
fn group_kind_field(object: &mut Map<String, Value>) -> Result<GroupKind, String> {
    match text_field(object, "group-kind")?.as_str() {
        "parentheses" => Ok(GroupKind::Parentheses),
        "brackets" => Ok(GroupKind::Brackets),
        _ => Err("unknown group kind".to_owned()),
    }
}

#[requires(true)]
#[ensures(true)]
fn sign_field(object: &mut Map<String, Value>) -> Result<MeksoNumberSign, String> {
    match text_field(object, "sign")?.as_str() {
        "positive" => Ok(MeksoNumberSign::Positive),
        "negative" => Ok(MeksoNumberSign::Negative),
        _ => Err("unknown sign".to_owned()),
    }
}

#[requires(true)]
#[ensures(true)]
fn prefix_field(object: &mut Map<String, Value>) -> Result<MeksoPrefix, String> {
    match text_field(object, "operator")?.as_str() {
        "approximate" => Ok(MeksoPrefix::Approximate),
        "at-most" => Ok(MeksoPrefix::AtMost),
        "at-least" => Ok(MeksoPrefix::AtLeast),
        "less-than" => Ok(MeksoPrefix::LessThan),
        "greater-than" => Ok(MeksoPrefix::GreaterThan),
        _ => Err("unknown prefix operator".to_owned()),
    }
}

#[requires(true)]
#[ensures(true)]
fn fraction_kind_field(object: &mut Map<String, Value>) -> Result<FractionKind, String> {
    match text_field(object, "fraction-kind")?.as_str() {
        "literal" => Ok(FractionKind::Literal),
        "division" => Ok(FractionKind::Division),
        _ => Err("unknown fraction kind".to_owned()),
    }
}

#[requires(true)]
#[ensures(true)]
fn index_kind_field(object: &mut Map<String, Value>) -> Result<IndexKind, String> {
    match text_field(object, "index-kind")?.as_str() {
        "subscript" => Ok(IndexKind::Subscript),
        "base" => Ok(IndexKind::Base),
        _ => Err("unknown index kind".to_owned()),
    }
}

impl Serialize for MeksoExpr {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        expression_to_json(self).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for MeksoExpr {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        expression_from_json(Value::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

#[requires(true)]
#[ensures(true)]
fn run_to_json(run: &MeksoRun) -> Value {
    match run.as_data() {
        data!(MeksoRun::Plain { occurrences }) => json(
            "plain",
            [(
                "occurrences",
                serde_json::to_value(occurrences).expect("plain occurrences serialize"),
            )],
        ),
        data!(MeksoRun::Formula {
            original,
            expression,
        }) => json(
            "formula",
            [
                (
                    "original",
                    serde_json::to_value(original).expect("original occurrences serialize"),
                ),
                ("expression", expression_to_json(expression)),
            ],
        ),
    }
}

#[requires(true)]
#[ensures(true)]
fn run_from_json(value: Value) -> Result<MeksoRun, String> {
    let Value::Object(mut object) = value else {
        return Err("a mekso run must be a JSON object".to_owned());
    };
    match text_field(&mut object, "kind")?.as_str() {
        "plain" => {
            let occurrences = serde_json::from_value::<Vec<PlainOccurrence>>(
                object.remove("occurrences").ok_or("missing occurrences")?,
            )
            .map_err(|error| error.to_string())?;
            try_new!(MeksoRun::Plain { occurrences }).map_err(|error| error.to_string())
        }
        "formula" => {
            let original = serde_json::from_value::<Vec<PlainOccurrence>>(
                object.remove("original").ok_or("missing original")?,
            )
            .map_err(|error| error.to_string())?;
            let expression = expression_field(&mut object, "expression")?;
            try_new!(MeksoRun::Formula {
                original,
                expression,
            })
            .map_err(|error| error.to_string())
        }
        _ => Err("unknown mekso run kind".to_owned()),
    }
}

impl Serialize for MeksoRun {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        run_to_json(self).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for MeksoRun {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        run_from_json(Value::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

#[requires(true)]
#[ensures(true)]
fn document_to_json(document: &MeksoDocument) -> Value {
    json(
        "document",
        [(
            "runs",
            Value::Array(document.runs.iter().map(run_to_json).collect()),
        )],
    )
}

#[requires(true)]
#[ensures(true)]
fn document_from_json(value: Value) -> Result<MeksoDocument, String> {
    let Value::Object(mut object) = value else {
        return Err("a mekso document must be a JSON object".to_owned());
    };
    if text_field(&mut object, "kind")? != "document" {
        return Err("unknown document kind".to_owned());
    }
    let Value::Array(items) = object.remove("runs").ok_or("missing runs")? else {
        return Err("runs must be an array".to_owned());
    };
    let runs = items
        .into_iter()
        .map(run_from_json)
        .collect::<Result<_, _>>()?;
    try_new!(MeksoDocument { runs }).map_err(|error| error.to_string())
}

impl Serialize for MeksoDocument {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        document_to_json(self).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for MeksoDocument {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        document_from_json(Value::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}
