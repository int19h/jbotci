#[allow(unused_imports)]
use bityzba::{data, ensures, requires, try_new};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::model::{MeksoExprData, MeksoRunData};
use super::{
    ChainLink, FractionKind, GroupKind, HorizontalOperator, IndexKind, MeksoDocument, MeksoExpr,
    MeksoNumberSign, MeksoPrefix, MeksoRun, NotationOrigin, PlainOccurrence, WordSpan,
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
/// Every node except a spacer records its words as `[start, end]`. A numeral
/// or a group that the notation supplies records `null` instead (§3.3).
#[requires(true)]
#[ensures(matches!(&ret, Value::Object(object) if object.contains_key("kind")))]
fn node_record(expression: &MeksoExpr) -> Value {
    match expression.as_data() {
        data!(MeksoExpr::Numeral { text, origin }) => json(
            "numeral",
            [
                ("text", text.as_str().into()),
                ("words", origin_to_json(origin)),
            ],
        ),
        data!(MeksoExpr::Identifier {
            name,
            upright,
            words
        }) => json(
            "identifier",
            [
                ("name", serde_json::to_value(name).expect("letter name")),
                ("upright", (*upright).into()),
                ("words", words_to_json(words)),
            ],
        ),
        data!(MeksoExpr::Literal { parts, words }) => json(
            "literal",
            [
                (
                    "parts",
                    Value::Array(parts.iter().map(|part| part.as_str().into()).collect()),
                ),
                ("words", words_to_json(words)),
            ],
        ),
        data!(MeksoExpr::Operator { text, words }) => json(
            "operator",
            [
                ("text", text.as_str().into()),
                ("words", words_to_json(words)),
            ],
        ),
        data!(MeksoExpr::Row { items, words }) => json(
            "row",
            [
                ("count", items.len().into()),
                ("words", words_to_json(words)),
            ],
        ),
        data!(MeksoExpr::Space) => json("space", []),
        data!(MeksoExpr::Group { kind, origin, .. }) => json(
            "group",
            [
                ("group-kind", kind_to_json(kind)),
                ("words", origin_to_json(origin)),
            ],
        ),
        data!(MeksoExpr::Signed { sign, words, .. }) => json(
            "signed",
            [
                ("sign", sign_to_json(sign)),
                ("words", words_to_json(words)),
            ],
        ),
        data!(MeksoExpr::Prefix {
            operator,
            words,
            ..
        }) => json(
            "prefix",
            [
                ("operator", prefix_to_json(operator)),
                ("words", words_to_json(words)),
            ],
        ),
        data!(MeksoExpr::Chain { links, words, .. }) => json(
            "chain",
            [
                (
                    "operators",
                    Value::Array(
                        links
                            .iter()
                            .map(|link| horizontal_to_json(&link.operator))
                            .collect(),
                    ),
                ),
                ("words", words_to_json(words)),
            ],
        ),
        data!(MeksoExpr::Fraction { kind, words, .. }) => json(
            "fraction",
            [
                ("fraction-kind", fraction_to_json(kind)),
                ("words", words_to_json(words)),
            ],
        ),
        data!(MeksoExpr::Power { words, .. }) => json("power", [("words", words_to_json(words))]),
        data!(MeksoExpr::Root { index, words, .. }) => json(
            "root",
            [
                ("indexed", index.is_some().into()),
                ("words", words_to_json(words)),
            ],
        ),
        data!(MeksoExpr::Index { kind, words, .. }) => json(
            "index",
            [
                ("index-kind", index_to_json(kind)),
                ("words", words_to_json(words)),
            ],
        ),
        data!(MeksoExpr::Repeat { period, words, .. }) => json(
            "repeat",
            [
                ("period", period.as_str().into()),
                ("words", words_to_json(words)),
            ],
        ),
        data!(MeksoExpr::Calculus {
            kind,
            operator_words,
            parameter,
            words,
            ..
        }) => json(
            "calculus",
            [
                (
                    "calculus-kind",
                    serde_json::to_value(kind).expect("calculus kind"),
                ),
                ("has-parameter", parameter.is_some().into()),
                ("operator-words", words_to_json(operator_words)),
                ("words", words_to_json(words)),
            ],
        ),
        data!(MeksoExpr::Sum { words, .. }) => json("sum", [("words", words_to_json(words))]),
        data!(MeksoExpr::Interval { words, .. }) => {
            json("interval", [("words", words_to_json(words))])
        }
        data!(MeksoExpr::StandardFunction {
            kind,
            arguments,
            words
        }) => json(
            "standard-function",
            [
                (
                    "function-kind",
                    serde_json::to_value(kind).expect("function kind"),
                ),
                ("count", arguments.len().into()),
                ("words", words_to_json(words)),
            ],
        ),
        data!(MeksoExpr::Call {
            arguments,
            words,
            ..
        }) => json(
            "call",
            [
                ("count", arguments.len().into()),
                ("words", words_to_json(words)),
            ],
        ),
        data!(MeksoExpr::Vector { elements, words }) => json(
            "vector",
            [
                ("count", elements.len().into()),
                ("words", words_to_json(words)),
            ],
        ),
        data!(MeksoExpr::Postfix { words, .. }) => {
            json("postfix", [("words", words_to_json(words))])
        }
        data!(MeksoExpr::NamedGroup { words, .. }) => {
            json("named-group", [("words", words_to_json(words))])
        }
        data!(MeksoExpr::NamedInfix { words, .. }) => {
            json("named-infix", [("words", words_to_json(words))])
        }
    }
}

#[requires(true)]
#[ensures(matches!(&ret, Value::Array(bounds) if bounds.len() == 2))]
fn words_to_json(words: &WordSpan) -> Value {
    Value::Array(vec![words.start.into(), words.end.into()])
}

#[requires(true)]
#[ensures(matches!(origin, NotationOrigin::Supplied) == ret.is_null())]
fn origin_to_json(origin: &NotationOrigin) -> Value {
    match origin {
        NotationOrigin::Written { words } => words_to_json(words),
        NotationOrigin::Supplied => Value::Null,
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
        data!(MeksoExpr::Row { items, .. }) => pending.extend(items.iter().rev()),
        data!(MeksoExpr::Group { body, .. })
        | data!(MeksoExpr::Signed { body, .. })
        | data!(MeksoExpr::Prefix { body, .. }) => pending.push(body),
        data!(MeksoExpr::Chain { first, links, .. }) => {
            pending.extend(links.iter().rev().map(|link| &link.operand));
            pending.push(first);
        }
        data!(MeksoExpr::Fraction {
            numerator,
            denominator,
            ..
        }) => pending.extend([&**denominator, &**numerator]),
        data!(MeksoExpr::Power { base, exponent, .. }) => pending.extend([&**exponent, &**base]),
        data!(MeksoExpr::Root {
            radicand,
            index,
            ..
        }) => {
            if let Some(index) = index {
                pending.push(index);
            }
            pending.push(radicand);
        }
        data!(MeksoExpr::Index { base, index, .. }) => pending.extend([&**index, &**base]),
        data!(MeksoExpr::Repeat { prefix, .. }) => pending.push(prefix),
        data!(MeksoExpr::StandardFunction { arguments, .. }) => {
            pending.extend(arguments.iter().rev())
        }
        data!(MeksoExpr::Call {
            function,
            arguments,
            ..
        }) => {
            pending.extend(arguments.iter().rev());
            pending.push(function);
        }
        data!(MeksoExpr::Vector { elements, .. }) => pending.extend(elements.iter().rev()),
        data!(MeksoExpr::Postfix {
            left,
            right,
            operator,
            ..
        }) => pending.extend([&**operator, &**right, &**left]),
        data!(MeksoExpr::NamedGroup {
            introducer,
            body,
            ..
        }) => pending.extend([&**body, &**introducer]),
        data!(MeksoExpr::Calculus {
            body,
            variable,
            parameter,
            ..
        }) => {
            if let Some(parameter) = parameter {
                pending.push(parameter);
            }
            pending.push(variable);
            pending.push(body);
        }
        data!(MeksoExpr::Sum {
            body,
            variable,
            range,
            ..
        }) => pending.extend([&**range, &**variable, &**body]),
        data!(MeksoExpr::Interval {
            left,
            operator,
            right,
            ..
        })
        | data!(MeksoExpr::NamedInfix {
            left,
            operator,
            right,
            ..
        }) => pending.extend([&**right, &**operator, &**left]),
    }
}

#[requires(fields.iter().enumerate().all(|(index, (key, _))| *key != "kind" && fields[..index].iter().all(|(other, _)| other != key)))]
#[ensures(matches!(&ret, Value::Object(object) if object.len() == N + 1 && object.get("kind").and_then(Value::as_str) == Some(kind)))]
fn json<const N: usize>(kind: &'static str, fields: [(&'static str, Value); N]) -> Value {
    let mut object = Map::new();
    object.insert("kind".to_owned(), kind.into());
    for (key, value) in fields {
        object.insert(key.to_owned(), value);
    }
    Value::Object(object)
}

#[requires(true)]
#[ensures(ret.as_str().is_some_and(|text| !text.is_empty()))]
fn kind_to_json(kind: &GroupKind) -> Value {
    match kind {
        GroupKind::Parentheses => "parentheses",
        GroupKind::Brackets => "brackets",
        GroupKind::LinearParentheses => "linear-parentheses",
    }
    .into()
}

#[requires(true)]
#[ensures(ret.as_str().is_some_and(|text| !text.is_empty()))]
fn sign_to_json(sign: &MeksoNumberSign) -> Value {
    match sign {
        MeksoNumberSign::Positive => "positive",
        MeksoNumberSign::Negative => "negative",
    }
    .into()
}

#[requires(true)]
#[ensures(ret.as_str().is_some_and(|text| !text.is_empty()))]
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
#[ensures(ret.as_str().is_some_and(|text| !text.is_empty()))]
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
#[ensures(ret.as_str().is_some_and(|text| !text.is_empty()))]
fn fraction_to_json(kind: &FractionKind) -> Value {
    match kind {
        FractionKind::Literal => "literal",
        FractionKind::Division => "division",
    }
    .into()
}

#[requires(true)]
#[ensures(ret.as_str().is_some_and(|text| !text.is_empty()))]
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
#[ensures(ret.is_err() || old(matches!(&value, Value::Array(records) if !records.is_empty())))]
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
            origin: origin_field(object)?,
        }),
        "identifier" => try_new!(MeksoExpr::Identifier {
            name: serde_json::from_value(object.remove("name").ok_or("missing name")?)
                .map_err(|e| e.to_string())?,
            upright: bool_field(object, "upright")?,
            words: words_field(object)?,
        }),
        "literal" => try_new!(MeksoExpr::Literal {
            parts: parts_field(object)?,
            words: words_field(object)?,
        }),
        "operator" => try_new!(MeksoExpr::Operator {
            text: text_field(object, "text")?,
            words: words_field(object)?,
        }),
        "row" => {
            let words = words_field(object)?;
            let items = take_children(built, count_field(object)?)?;
            try_new!(MeksoExpr::Row { items, words })
        }
        "space" => try_new!(MeksoExpr::Space),
        "group" => {
            let kind = group_kind_field(object)?;
            let origin = origin_field(object)?;
            let body = Box::new(take_child(built)?);
            try_new!(MeksoExpr::Group { kind, origin, body })
        }
        "signed" => {
            let sign = sign_field(object)?;
            let words = words_field(object)?;
            let body = Box::new(take_child(built)?);
            try_new!(MeksoExpr::Signed { sign, body, words })
        }
        "prefix" => {
            let operator = prefix_field(object)?;
            let words = words_field(object)?;
            let body = Box::new(take_child(built)?);
            try_new!(MeksoExpr::Prefix {
                operator,
                body,
                words
            })
        }
        "chain" => {
            let operators = operators_field(object)?;
            let words = words_field(object)?;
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
            try_new!(MeksoExpr::Chain {
                first,
                links,
                words
            })
        }
        "fraction" => {
            let kind = fraction_kind_field(object)?;
            let words = words_field(object)?;
            let numerator = Box::new(take_child(built)?);
            let denominator = Box::new(take_child(built)?);
            try_new!(MeksoExpr::Fraction {
                kind,
                numerator,
                denominator,
                words,
            })
        }
        "power" => {
            let words = words_field(object)?;
            let base = Box::new(take_child(built)?);
            let exponent = Box::new(take_child(built)?);
            try_new!(MeksoExpr::Power {
                base,
                exponent,
                words
            })
        }
        "root" => {
            let indexed = bool_field(object, "indexed")?;
            let words = words_field(object)?;
            let radicand = Box::new(take_child(built)?);
            let index = if indexed {
                Some(Box::new(take_child(built)?))
            } else {
                None
            };
            try_new!(MeksoExpr::Root {
                radicand,
                index,
                words
            })
        }
        "index" => {
            let kind = index_kind_field(object)?;
            let words = words_field(object)?;
            let base = Box::new(take_child(built)?);
            let index = Box::new(take_child(built)?);
            try_new!(MeksoExpr::Index {
                kind,
                base,
                index,
                words
            })
        }
        "repeat" => {
            let period = text_field(object, "period")?;
            let words = words_field(object)?;
            let prefix = Box::new(take_child(built)?);
            try_new!(MeksoExpr::Repeat {
                prefix,
                period,
                words
            })
        }
        "standard-function" => {
            let kind = serde_json::from_value(
                object
                    .remove("function-kind")
                    .ok_or("missing function kind")?,
            )
            .map_err(|e| format!("{e}"))?;
            let count = count_field(object)?;
            let words = words_field(object)?;
            let arguments = take_children(built, count)?;
            try_new!(MeksoExpr::StandardFunction {
                kind,
                arguments,
                words
            })
        }
        "call" => {
            let count = count_field(object)?;
            let words = words_field(object)?;
            let function = Box::new(take_child(built)?);
            let arguments = take_children(built, count)?;
            try_new!(MeksoExpr::Call {
                function,
                arguments,
                words,
            })
        }
        "vector" => {
            let words = words_field(object)?;
            let elements = take_children(built, count_field(object)?)?;
            try_new!(MeksoExpr::Vector { elements, words })
        }
        "postfix" => {
            let words = words_field(object)?;
            let left = Box::new(take_child(built)?);
            let right = Box::new(take_child(built)?);
            let operator = Box::new(take_child(built)?);
            try_new!(MeksoExpr::Postfix {
                left,
                right,
                operator,
                words,
            })
        }
        "calculus" => {
            let kind = serde_json::from_value(
                object
                    .remove("calculus-kind")
                    .ok_or("missing calculus kind")?,
            )
            .map_err(|e| format!("{e}"))?;
            let has_parameter = bool_field(object, "has-parameter")?;
            let operator_words = words_from_json(object.remove("operator-words"))?;
            let words = words_field(object)?;
            let body = Box::new(take_child(built)?);
            let variable = Box::new(take_child(built)?);
            let parameter = if has_parameter {
                Some(Box::new(take_child(built)?))
            } else {
                None
            };
            try_new!(MeksoExpr::Calculus {
                kind,
                operator_words,
                body,
                variable,
                parameter,
                words
            })
        }
        "sum" => {
            let words = words_field(object)?;
            let body = Box::new(take_child(built)?);
            let variable = Box::new(take_child(built)?);
            let range = Box::new(take_child(built)?);
            try_new!(MeksoExpr::Sum {
                body,
                variable,
                range,
                words
            })
        }
        "interval" | "named-infix" => {
            let words = words_field(object)?;
            let left = Box::new(take_child(built)?);
            let operator = Box::new(take_child(built)?);
            let right = Box::new(take_child(built)?);
            if kind == "interval" {
                try_new!(MeksoExpr::Interval {
                    left,
                    operator,
                    right,
                    words
                })
            } else {
                try_new!(MeksoExpr::NamedInfix {
                    left,
                    operator,
                    right,
                    words
                })
            }
        }
        "named-group" => {
            let words = words_field(object)?;
            let introducer = Box::new(take_child(built)?);
            let body = Box::new(take_child(built)?);
            try_new!(MeksoExpr::NamedGroup {
                introducer,
                body,
                words
            })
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
#[ensures(!object.contains_key("count"))]
fn count_field(object: &mut Map<String, Value>) -> Result<usize, String> {
    object
        .remove("count")
        .and_then(|count| count.as_u64())
        .and_then(|count| usize::try_from(count).ok())
        .ok_or_else(|| "missing child count".to_owned())
}

#[requires(true)]
#[ensures(!object.contains_key("operators") && (ret.as_ref().is_ok_and(|operators| !operators.is_empty()) || ret.is_err()))]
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
#[ensures(!object.contains_key(key))]
fn expression_field(object: &mut Map<String, Value>, key: &str) -> Result<MeksoExpr, String> {
    expression_from_json(object.remove(key).ok_or_else(|| format!("missing {key}"))?)
}

#[requires(true)]
#[ensures(!object.contains_key(key))]
fn text_field(object: &mut Map<String, Value>, key: &str) -> Result<String, String> {
    match object.remove(key) {
        Some(Value::String(text)) => Ok(text),
        _ => Err(format!("{key} must be a string")),
    }
}

/// The words of a node as `[start, end]`.
#[requires(true)]
#[ensures(!object.contains_key("words"))]
fn words_field(object: &mut Map<String, Value>) -> Result<WordSpan, String> {
    words_from_json(object.remove("words"))
}

#[requires(true)]
#[ensures(ret.is_err() || old(matches!(&value, Some(Value::Array(bounds)) if bounds.len() == 2)))]
fn words_from_json(value: Option<Value>) -> Result<WordSpan, String> {
    let bounds = match value {
        Some(Value::Array(bounds)) if bounds.len() == 2 => bounds,
        _ => return Err("words must be a [start, end] array".to_owned()),
    };
    let bound = |value: &Value| {
        value
            .as_u64()
            .and_then(|bound| usize::try_from(bound).ok())
            .ok_or_else(|| "a word bound must be an unsigned integer".to_owned())
    };
    let start = bound(&bounds[0])?;
    let end = bound(&bounds[1])?;
    try_new!(WordSpan { start, end }).map_err(|error| error.to_string())
}

/// The origin of a numeral or a group: its words, or `null` when the notation
/// supplies it.
#[requires(true)]
#[ensures(!object.contains_key("words"))]
fn origin_field(object: &mut Map<String, Value>) -> Result<NotationOrigin, String> {
    match object.remove("words") {
        Some(Value::Null) => Ok(NotationOrigin::Supplied),
        words => Ok(NotationOrigin::Written {
            words: words_from_json(words)?,
        }),
    }
}

#[requires(true)]
#[ensures(!object.contains_key("parts") && (ret.as_ref().is_ok_and(|parts| !parts.is_empty()) || ret.is_err()))]
fn parts_field(object: &mut Map<String, Value>) -> Result<Vec<String>, String> {
    let Some(Value::Array(parts)) = object.remove("parts") else {
        return Err("a literal needs a parts array".to_owned());
    };
    if parts.is_empty() {
        return Err("a literal needs at least one part".to_owned());
    }
    parts
        .into_iter()
        .map(|part| match part {
            Value::String(part) => Ok(part),
            _ => Err("a literal part must be a string".to_owned()),
        })
        .collect()
}

#[requires(true)]
#[ensures(!object.contains_key(key))]
fn bool_field(object: &mut Map<String, Value>, key: &str) -> Result<bool, String> {
    match object.remove(key) {
        Some(Value::Bool(value)) => Ok(value),
        _ => Err(format!("{key} must be a boolean")),
    }
}

#[requires(true)]
#[ensures(!object.contains_key("group-kind"))]
fn group_kind_field(object: &mut Map<String, Value>) -> Result<GroupKind, String> {
    match text_field(object, "group-kind")?.as_str() {
        "parentheses" => Ok(GroupKind::Parentheses),
        "brackets" => Ok(GroupKind::Brackets),
        "linear-parentheses" => Ok(GroupKind::LinearParentheses),
        _ => Err("unknown group kind".to_owned()),
    }
}

#[requires(true)]
#[ensures(!object.contains_key("sign"))]
fn sign_field(object: &mut Map<String, Value>) -> Result<MeksoNumberSign, String> {
    match text_field(object, "sign")?.as_str() {
        "positive" => Ok(MeksoNumberSign::Positive),
        "negative" => Ok(MeksoNumberSign::Negative),
        _ => Err("unknown sign".to_owned()),
    }
}

#[requires(true)]
#[ensures(!object.contains_key("operator"))]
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
#[ensures(!object.contains_key("fraction-kind"))]
fn fraction_kind_field(object: &mut Map<String, Value>) -> Result<FractionKind, String> {
    match text_field(object, "fraction-kind")?.as_str() {
        "literal" => Ok(FractionKind::Literal),
        "division" => Ok(FractionKind::Division),
        _ => Err("unknown fraction kind".to_owned()),
    }
}

#[requires(true)]
#[ensures(!object.contains_key("index-kind"))]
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
#[ensures(matches!(&ret, Value::Object(object) if match run.as_data() {
    data!(MeksoRun::Plain { .. }) => object.contains_key("occurrences"),
    data!(MeksoRun::Formula { .. }) => object.contains_key("original") && object.contains_key("expression"),
}))]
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
#[ensures(ret.is_err() || old(value.is_object()))]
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
#[ensures(ret.get("runs").and_then(Value::as_array).is_some_and(|runs| runs.len() == document.runs.len()))]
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
#[ensures(ret.as_ref().is_err() || ret.as_ref().ok().map(|document| document.runs.len()) == old(value.get("runs").and_then(Value::as_array).map(Vec::len)))]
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
