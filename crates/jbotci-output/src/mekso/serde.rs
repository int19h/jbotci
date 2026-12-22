#[allow(unused_imports)]
use bityzba::{data, ensures, requires, try_new};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::model::{MeksoExprData, MeksoRunData};
use super::{
    ChainLink, FractionKind, GroupKind, HorizontalOperator, IndexKind, MeksoDocument, MeksoExpr,
    MeksoNumberSign, MeksoPrefix, MeksoRun, PlainOccurrence,
};

#[requires(true)]
#[ensures(true)]
fn expression_to_json(expression: &MeksoExpr) -> Value {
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
        data!(MeksoExpr::Row { items }) => json("row", [("items", expressions_to_json(items))]),
        data!(MeksoExpr::Space) => json("space", []),
        data!(MeksoExpr::Group { kind, body }) => json(
            "group",
            [
                ("group-kind", kind_to_json(kind)),
                ("body", expression_to_json(body)),
            ],
        ),
        data!(MeksoExpr::Signed { sign, body }) => json(
            "signed",
            [
                ("sign", sign_to_json(sign)),
                ("body", expression_to_json(body)),
            ],
        ),
        data!(MeksoExpr::Prefix { operator, body }) => json(
            "prefix",
            [
                ("operator", prefix_to_json(operator)),
                ("body", expression_to_json(body)),
            ],
        ),
        // The links of a long fold stay one flat array, so a worker message
        // nests no deeper than the written grouping.
        data!(MeksoExpr::Chain { first, links }) => json(
            "chain",
            [
                ("first", expression_to_json(first)),
                (
                    "links",
                    Value::Array(
                        links
                            .iter()
                            .map(|link| {
                                Value::Object(Map::from_iter([
                                    ("operator".to_owned(), horizontal_to_json(&link.operator)),
                                    ("operand".to_owned(), expression_to_json(&link.operand)),
                                ]))
                            })
                            .collect(),
                    ),
                ),
            ],
        ),
        data!(MeksoExpr::Fraction {
            kind,
            numerator,
            denominator,
        }) => json(
            "fraction",
            [
                ("fraction-kind", fraction_to_json(kind)),
                ("numerator", expression_to_json(numerator)),
                ("denominator", expression_to_json(denominator)),
            ],
        ),
        data!(MeksoExpr::Power { base, exponent }) => json(
            "power",
            [
                ("base", expression_to_json(base)),
                ("exponent", expression_to_json(exponent)),
            ],
        ),
        data!(MeksoExpr::Root { radicand, index }) => json(
            "root",
            [
                ("radicand", expression_to_json(radicand)),
                (
                    "index",
                    index
                        .as_ref()
                        .map_or(Value::Null, |index| expression_to_json(index)),
                ),
            ],
        ),
        data!(MeksoExpr::Index { kind, base, index }) => json(
            "index",
            [
                ("index-kind", index_to_json(kind)),
                ("base", expression_to_json(base)),
                ("index", expression_to_json(index)),
            ],
        ),
        data!(MeksoExpr::Repeat { prefix, period }) => json(
            "repeat",
            [
                ("prefix", expression_to_json(prefix)),
                ("period", period.as_str().into()),
            ],
        ),
        data!(MeksoExpr::Overline { body }) => {
            json("overline", [("body", expression_to_json(body))])
        }
        data!(MeksoExpr::Call {
            function,
            arguments,
        }) => json(
            "call",
            [
                ("function", expression_to_json(function)),
                ("arguments", expressions_to_json(arguments)),
            ],
        ),
        data!(MeksoExpr::Vector { elements }) => {
            json("vector", [("elements", expressions_to_json(elements))])
        }
        data!(MeksoExpr::Postfix {
            left,
            right,
            operator,
        }) => json(
            "postfix",
            [
                ("left", expression_to_json(left)),
                ("right", expression_to_json(right)),
                ("operator", expression_to_json(operator)),
            ],
        ),
        data!(MeksoExpr::NamedGroup { introducer, body }) => json(
            "named-group",
            [
                ("introducer", expression_to_json(introducer)),
                ("body", expression_to_json(body)),
            ],
        ),
    }
}

#[requires(true)]
#[ensures(true)]
fn expressions_to_json(expressions: &[MeksoExpr]) -> Value {
    Value::Array(expressions.iter().map(expression_to_json).collect())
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

#[requires(true)]
#[ensures(true)]
fn expression_from_json(value: Value) -> Result<MeksoExpr, String> {
    let Value::Object(mut object) = value else {
        return Err("a formula must be a JSON object".to_owned());
    };
    let kind = object
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing kind".to_owned())?
        .to_owned();
    match kind.as_str() {
        "numeral" => try_new!(MeksoExpr::Numeral {
            text: text_field(&mut object, "text")?,
        }),
        "identifier" => try_new!(MeksoExpr::Identifier {
            text: text_field(&mut object, "text")?,
            upright: bool_field(&mut object, "upright")?,
        }),
        "literal" => try_new!(MeksoExpr::Literal {
            text: text_field(&mut object, "text")?,
        }),
        "operator" => try_new!(MeksoExpr::Operator {
            text: text_field(&mut object, "text")?,
        }),
        "row" => try_new!(MeksoExpr::Row {
            items: expressions_field(&mut object, "items")?,
        }),
        "space" => try_new!(MeksoExpr::Space),
        "group" => try_new!(MeksoExpr::Group {
            kind: group_kind_field(&mut object)?,
            body: Box::new(expression_field(&mut object, "body")?),
        }),
        "signed" => try_new!(MeksoExpr::Signed {
            sign: sign_field(&mut object)?,
            body: Box::new(expression_field(&mut object, "body")?),
        }),
        "prefix" => try_new!(MeksoExpr::Prefix {
            operator: prefix_field(&mut object)?,
            body: Box::new(expression_field(&mut object, "body")?),
        }),
        "chain" => try_new!(MeksoExpr::Chain {
            first: Box::new(expression_field(&mut object, "first")?),
            links: chain_links_field(&mut object)?,
        }),
        "fraction" => try_new!(MeksoExpr::Fraction {
            kind: fraction_kind_field(&mut object)?,
            numerator: Box::new(expression_field(&mut object, "numerator")?),
            denominator: Box::new(expression_field(&mut object, "denominator")?),
        }),
        "power" => try_new!(MeksoExpr::Power {
            base: Box::new(expression_field(&mut object, "base")?),
            exponent: Box::new(expression_field(&mut object, "exponent")?),
        }),
        "root" => try_new!(MeksoExpr::Root {
            radicand: Box::new(expression_field(&mut object, "radicand")?),
            index: optional_expression_field(&mut object, "index")?.map(Box::new),
        }),
        "index" => try_new!(MeksoExpr::Index {
            kind: index_kind_field(&mut object)?,
            base: Box::new(expression_field(&mut object, "base")?),
            index: Box::new(expression_field(&mut object, "index")?),
        }),
        "repeat" => try_new!(MeksoExpr::Repeat {
            prefix: Box::new(expression_field(&mut object, "prefix")?),
            period: text_field(&mut object, "period")?,
        }),
        "overline" => try_new!(MeksoExpr::Overline {
            body: Box::new(expression_field(&mut object, "body")?),
        }),
        "call" => try_new!(MeksoExpr::Call {
            function: Box::new(expression_field(&mut object, "function")?),
            arguments: expressions_field(&mut object, "arguments")?,
        }),
        "vector" => try_new!(MeksoExpr::Vector {
            elements: expressions_field(&mut object, "elements")?,
        }),
        "postfix" => try_new!(MeksoExpr::Postfix {
            left: Box::new(expression_field(&mut object, "left")?),
            right: Box::new(expression_field(&mut object, "right")?),
            operator: Box::new(expression_field(&mut object, "operator")?),
        }),
        "named-group" => try_new!(MeksoExpr::NamedGroup {
            introducer: Box::new(expression_field(&mut object, "introducer")?),
            body: Box::new(expression_field(&mut object, "body")?),
        }),
        _ => return Err(format!("unknown formula kind {kind:?}")),
    }
    .map_err(|error| error.to_string())
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|links| !links.is_empty()) || ret.is_err())]
fn chain_links_field(object: &mut Map<String, Value>) -> Result<Vec<ChainLink>, String> {
    let Some(Value::Array(links)) = object.remove("links") else {
        return Err("a chain needs a links array".to_owned());
    };
    if links.is_empty() {
        return Err("a chain needs at least one link".to_owned());
    }
    links
        .into_iter()
        .map(|link| {
            let Value::Object(mut link) = link else {
                return Err("a chain link must be a JSON object".to_owned());
            };
            Ok(ChainLink {
                operator: horizontal_field(&mut link)?,
                operand: expression_field(&mut link, "operand")?,
            })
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
fn optional_expression_field(
    object: &mut Map<String, Value>,
    key: &str,
) -> Result<Option<MeksoExpr>, String> {
    let value = object.remove(key).ok_or_else(|| format!("missing {key}"))?;
    if value.is_null() {
        Ok(None)
    } else {
        expression_from_json(value).map(Some)
    }
}

#[requires(true)]
#[ensures(true)]
fn expressions_field(object: &mut Map<String, Value>, key: &str) -> Result<Vec<MeksoExpr>, String> {
    let Value::Array(items) = object.remove(key).ok_or_else(|| format!("missing {key}"))? else {
        return Err(format!("{key} must be an array"));
    };
    items.into_iter().map(expression_from_json).collect()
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
fn horizontal_field(object: &mut Map<String, Value>) -> Result<HorizontalOperator, String> {
    match text_field(object, "operator")?.as_str() {
        "add" => Ok(HorizontalOperator::Add),
        "subtract" => Ok(HorizontalOperator::Subtract),
        "multiply" => Ok(HorizontalOperator::Multiply),
        "ratio" => Ok(HorizontalOperator::Ratio),
        _ => Err("unknown horizontal operator".to_owned()),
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
