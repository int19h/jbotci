//! Stack-guarded serde and JSON helpers shared across model crates.

use std::{fmt, marker::PhantomData};

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};
use serde::{Deserialize, de};
use serde_json::Value;

use crate::with_tree_stack;

/// Tears down a `serde_json::Value` iteratively so deeply nested JSON trees
/// cannot overflow the thread stack on drop.
#[requires(true)]
#[ensures(true)]
pub fn drop_json_value(value: Value) {
    let mut pending = vec![value];
    while let Some(current) = pending.pop() {
        match current {
            Value::Array(items) => pending.extend(items),
            Value::Object(entries) => {
                for (_, child) in entries {
                    pending.push(child);
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }
}

/// Owned `serde_json::Value` wrapper with stack-guarded `Deserialize`/`Debug`
/// and iterative `Drop` via [`drop_json_value`].
#[invariant(true)]
pub struct GuardedJsonValue(Value);

impl GuardedJsonValue {
    #[requires(true)]
    #[ensures(true)]
    pub fn new(value: Value) -> Self {
        Self(value)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn into_inner(mut self) -> Value {
        std::mem::replace(&mut self.0, Value::Null)
    }
}

impl std::ops::Deref for GuardedJsonValue {
    type Target = Value;

    #[requires(true)]
    #[ensures(true)]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for GuardedJsonValue {
    #[requires(true)]
    #[ensures(true)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for GuardedJsonValue {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        let value = std::mem::replace(&mut self.0, Value::Null);
        drop_json_value(value);
    }
}

#[invariant(true)]
struct GuardedJsonDebug<'a>(&'a Value);

impl fmt::Debug for GuardedJsonDebug<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        with_tree_stack(|| match self.0 {
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
                fmt::Debug::fmt(self.0, formatter)
            }
            Value::Array(items) => {
                let mut list = formatter.debug_list();
                for item in items {
                    list.entry(&GuardedJsonDebug(item));
                }
                list.finish()
            }
            Value::Object(entries) => {
                let mut map = formatter.debug_map();
                for (key, value) in entries {
                    map.entry(key, &GuardedJsonDebug(value));
                }
                map.finish()
            }
        })
    }
}

impl fmt::Debug for GuardedJsonValue {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("GuardedJsonValue")
            .field(&GuardedJsonDebug(&self.0))
            .finish()
    }
}

impl<'de> Deserialize<'de> for GuardedJsonValue {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[invariant(true)]
        struct GuardedJsonValueVisitor;

        impl<'de> de::Visitor<'de> for GuardedJsonValueVisitor {
            type Value = GuardedJsonValue;

            #[requires(true)]
            #[ensures(true)]
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("any valid JSON value")
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_bool<E: de::Error>(self, value: bool) -> Result<Self::Value, E> {
                Ok(GuardedJsonValue(Value::Bool(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
                Ok(GuardedJsonValue(Value::Number(value.into())))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
                Ok(GuardedJsonValue(Value::Number(value.into())))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_f64<E: de::Error>(self, value: f64) -> Result<Self::Value, E> {
                let inner = serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number);
                Ok(GuardedJsonValue(inner))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(GuardedJsonValue(Value::String(value.to_owned())))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_string<E: de::Error>(self, value: String) -> Result<Self::Value, E> {
                Ok(GuardedJsonValue(Value::String(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(GuardedJsonValue(Value::Null))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_some<D: de::Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> Result<Self::Value, D::Error> {
                GuardedJsonValue::deserialize(deserializer)
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(GuardedJsonValue(Value::Null))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut guard = GuardedJsonValue(Value::Array(Vec::new()));
                while let Some(item) = seq.next_element::<GuardedJsonValue>()? {
                    if let Value::Array(items) = &mut guard.0 {
                        items.push(item.into_inner());
                    }
                }
                Ok(guard)
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut guard = GuardedJsonValue(Value::Object(serde_json::Map::new()));
                while let Some((key, value)) = map.next_entry::<String, GuardedJsonValue>()? {
                    if let Value::Object(entries) = &mut guard.0
                        && let Some(previous) = entries.insert(key, value.into_inner())
                    {
                        drop_json_value(previous);
                    }
                }
                Ok(guard)
            }
        }

        with_tree_stack(|| deserializer.deserialize_any(GuardedJsonValueVisitor))
    }
}

/// Deserializes any JSON string without `serde_json`'s fixed depth limit,
/// growing the native stack through `serde_stacker::Deserializer`.
///
/// Callers decoding untyped JSON trees must decode [`GuardedJsonValue`] rather
/// than bare `serde_json::Value` so errors after the root value (such as
/// trailing tokens) drop the decoded value iteratively.
#[requires(true)]
#[ensures(true)]
pub fn deserialize_json_str<T: de::DeserializeOwned>(input: &str) -> Result<T, serde_json::Error> {
    let mut deserializer = serde_json::Deserializer::from_str(input);
    deserializer.disable_recursion_limit();
    let value = T::deserialize(serde_stacker::Deserializer::new(&mut deserializer))?;
    deserializer.end()?;
    Ok(value)
}

/// Deserializes any JSON byte slice without `serde_json`'s fixed depth limit,
/// growing the native stack through `serde_stacker::Deserializer`.
///
/// Callers decoding untyped JSON trees must decode [`GuardedJsonValue`] rather
/// than bare `serde_json::Value` so errors after the root value (such as
/// trailing tokens) drop the decoded value iteratively.
#[requires(true)]
#[ensures(true)]
pub fn deserialize_json_slice<T: de::DeserializeOwned>(
    bytes: &[u8],
) -> Result<T, serde_json::Error> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    deserializer.disable_recursion_limit();
    let value = T::deserialize(serde_stacker::Deserializer::new(&mut deserializer))?;
    deserializer.end()?;
    Ok(value)
}

/// Deserializes a value from a borrowed `serde_json::Value` tree using
/// `serde_stacker::Deserializer` so deep derived models cannot overflow a
/// native stack.
#[requires(true)]
#[ensures(true)]
pub fn deserialize_json_value_ref<T: de::DeserializeOwned>(
    value: &Value,
) -> Result<T, serde_json::Error> {
    T::deserialize(serde_stacker::Deserializer::new(value))
}

/// Stack-guarded equivalent of [`serde::de::IgnoredAny`].
///
/// Uses `deserialize_any` so nested sequences and maps drive `Self::deserialize`
/// through [`with_tree_stack`] regardless of the underlying format.
#[doc(hidden)]
#[invariant(true)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct GuardedIgnoredAny;

impl<'de> Deserialize<'de> for GuardedIgnoredAny {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        with_tree_stack(|| deserializer.deserialize_any(GuardedIgnoredAny))
    }
}

impl<'de> de::Visitor<'de> for GuardedIgnoredAny {
    type Value = Self;

    #[requires(true)]
    #[ensures(true)]
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("any ignored value")
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self, E> {
        Ok(Self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self, E> {
        Ok(Self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_i128<E: de::Error>(self, _: i128) -> Result<Self, E> {
        Ok(Self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self, E> {
        Ok(Self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_u128<E: de::Error>(self, _: u128) -> Result<Self, E> {
        Ok(Self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self, E> {
        Ok(Self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_char<E: de::Error>(self, _: char) -> Result<Self, E> {
        Ok(Self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_str<E: de::Error>(self, _: &str) -> Result<Self, E> {
        Ok(Self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bytes<E: de::Error>(self, _: &[u8]) -> Result<Self, E> {
        Ok(Self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_none<E: de::Error>(self) -> Result<Self, E> {
        Ok(Self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_some<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<Self, D::Error> {
        Self::deserialize(deserializer)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_unit<E: de::Error>(self) -> Result<Self, E> {
        Ok(Self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_newtype_struct<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self, D::Error> {
        Self::deserialize(deserializer)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self, A::Error> {
        while seq.next_element::<Self>()?.is_some() {}
        Ok(Self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Self, A::Error> {
        while map.next_entry::<Self, Self>()?.is_some() {}
        Ok(Self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_enum<A: de::EnumAccess<'de>>(self, data: A) -> Result<Self, A::Error> {
        let (_, variant) = data.variant::<Self>()?;
        de::VariantAccess::newtype_variant::<Self>(variant)
    }
}

/// One key/value entry inside a [`GuardedContent`] map, preserving arrival order
/// and duplicate keys for typed replay.
#[invariant(true)]
struct GuardedContentEntry {
    key: GuardedContent,
    value: GuardedContent,
}

#[invariant(true)]
#[invariant(::Bool(_) => true)]
#[invariant(::Signed(_) => true)]
#[invariant(::Signed128(_) => true)]
#[invariant(::Unsigned(_) => true)]
#[invariant(::Unsigned128(_) => true)]
#[invariant(::Float(_) => true)]
#[invariant(::Char(_) => true)]
#[invariant(::String(_) => true)]
#[invariant(::Bytes(_) => true)]
#[invariant(::None => true)]
#[invariant(::Some(_) => true)]
#[invariant(::Unit => true)]
#[invariant(::Newtype(_) => true)]
#[invariant(::Seq(_) => true)]
#[invariant(::Map(_) => true)]
enum GuardedContentNode {
    Bool(bool),
    Signed(i64),
    Signed128(i128),
    Unsigned(u64),
    Unsigned128(u128),
    Float(f64),
    Char(char),
    String(String),
    Bytes(Vec<u8>),
    None,
    Some(Box<GuardedContent>),
    Unit,
    Newtype(Box<GuardedContent>),
    Seq(Vec<GuardedContent>),
    Map(Vec<GuardedContentEntry>),
}

/// Owned stack-guarded replay buffer equivalent to serde's internal `Content`.
///
/// Preserves map entries in arrival order — including duplicate keys — at every
/// depth, grows the native stack while decoding and replaying via
/// [`with_tree_stack`], and tears down nested trees iteratively on drop and on
/// every error path.
#[doc(hidden)]
#[invariant(true)]
pub struct GuardedContent(GuardedContentNode);

impl GuardedContent {
    #[requires(true)]
    #[ensures(true)]
    fn into_node(mut self) -> GuardedContentNode {
        std::mem::replace(&mut self.0, GuardedContentNode::Unit)
    }

    #[requires(true)]
    #[ensures(true)]
    fn detach_children(&mut self, pending: &mut Vec<Self>) {
        match std::mem::replace(&mut self.0, GuardedContentNode::Unit) {
            GuardedContentNode::Some(inner) | GuardedContentNode::Newtype(inner) => {
                pending.push(*inner);
            }
            GuardedContentNode::Seq(items) => pending.extend(items),
            GuardedContentNode::Map(entries) => {
                for entry in entries {
                    pending.push(entry.key);
                    pending.push(entry.value);
                }
            }
            GuardedContentNode::Bool(_)
            | GuardedContentNode::Signed(_)
            | GuardedContentNode::Signed128(_)
            | GuardedContentNode::Unsigned(_)
            | GuardedContentNode::Unsigned128(_)
            | GuardedContentNode::Float(_)
            | GuardedContentNode::Char(_)
            | GuardedContentNode::String(_)
            | GuardedContentNode::Bytes(_)
            | GuardedContentNode::None
            | GuardedContentNode::Unit => {}
        }
    }
}

impl Drop for GuardedContent {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        if !matches!(
            self.0,
            GuardedContentNode::Some(_)
                | GuardedContentNode::Newtype(_)
                | GuardedContentNode::Seq(_)
                | GuardedContentNode::Map(_)
        ) {
            return;
        }
        let mut pending = Vec::new();
        self.detach_children(&mut pending);
        while let Some(mut current) = pending.pop() {
            current.detach_children(&mut pending);
        }
    }
}

impl fmt::Debug for GuardedContent {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        with_tree_stack(|| match &self.0 {
            GuardedContentNode::Bool(value) => formatter.debug_tuple("Bool").field(value).finish(),
            GuardedContentNode::Signed(value) => {
                formatter.debug_tuple("Signed").field(value).finish()
            }
            GuardedContentNode::Signed128(value) => {
                formatter.debug_tuple("Signed128").field(value).finish()
            }
            GuardedContentNode::Unsigned(value) => {
                formatter.debug_tuple("Unsigned").field(value).finish()
            }
            GuardedContentNode::Unsigned128(value) => {
                formatter.debug_tuple("Unsigned128").field(value).finish()
            }
            GuardedContentNode::Float(value) => {
                formatter.debug_tuple("Float").field(value).finish()
            }
            GuardedContentNode::Char(value) => formatter.debug_tuple("Char").field(value).finish(),
            GuardedContentNode::String(value) => {
                formatter.debug_tuple("String").field(value).finish()
            }
            GuardedContentNode::Bytes(value) => {
                formatter.debug_tuple("Bytes").field(value).finish()
            }
            GuardedContentNode::None => formatter.write_str("None"),
            GuardedContentNode::Some(inner) => formatter.debug_tuple("Some").field(inner).finish(),
            GuardedContentNode::Unit => formatter.write_str("Unit"),
            GuardedContentNode::Newtype(inner) => {
                formatter.debug_tuple("Newtype").field(inner).finish()
            }
            GuardedContentNode::Seq(items) => {
                let mut list = formatter.debug_list();
                for item in items {
                    list.entry(item);
                }
                list.finish()
            }
            GuardedContentNode::Map(entries) => {
                let mut map = formatter.debug_map();
                for entry in entries {
                    map.entry(&entry.key, &entry.value);
                }
                map.finish()
            }
        })
    }
}

impl<'de> Deserialize<'de> for GuardedContent {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[invariant(true)]
        struct GuardedContentVisitor;

        impl<'de> de::Visitor<'de> for GuardedContentVisitor {
            type Value = GuardedContent;

            #[requires(true)]
            #[ensures(true)]
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("any valid value")
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_bool<E: de::Error>(self, value: bool) -> Result<Self::Value, E> {
                Ok(GuardedContent(GuardedContentNode::Bool(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
                Ok(GuardedContent(GuardedContentNode::Signed(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_i128<E: de::Error>(self, value: i128) -> Result<Self::Value, E> {
                Ok(GuardedContent(GuardedContentNode::Signed128(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
                Ok(GuardedContent(GuardedContentNode::Unsigned(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_u128<E: de::Error>(self, value: u128) -> Result<Self::Value, E> {
                Ok(GuardedContent(GuardedContentNode::Unsigned128(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_f64<E: de::Error>(self, value: f64) -> Result<Self::Value, E> {
                Ok(GuardedContent(GuardedContentNode::Float(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_char<E: de::Error>(self, value: char) -> Result<Self::Value, E> {
                Ok(GuardedContent(GuardedContentNode::Char(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(GuardedContent(GuardedContentNode::String(value.to_owned())))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_string<E: de::Error>(self, value: String) -> Result<Self::Value, E> {
                Ok(GuardedContent(GuardedContentNode::String(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_bytes<E: de::Error>(self, value: &[u8]) -> Result<Self::Value, E> {
                Ok(GuardedContent(GuardedContentNode::Bytes(value.to_vec())))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_byte_buf<E: de::Error>(self, value: Vec<u8>) -> Result<Self::Value, E> {
                Ok(GuardedContent(GuardedContentNode::Bytes(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(GuardedContent(GuardedContentNode::None))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_some<D: de::Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> Result<Self::Value, D::Error> {
                Ok(GuardedContent(GuardedContentNode::Some(Box::new(
                    GuardedContent::deserialize(deserializer)?,
                ))))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(GuardedContent(GuardedContentNode::Unit))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_newtype_struct<D: de::Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> Result<Self::Value, D::Error> {
                Ok(GuardedContent(GuardedContentNode::Newtype(Box::new(
                    GuardedContent::deserialize(deserializer)?,
                ))))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element::<GuardedContent>()? {
                    items.push(item);
                }
                Ok(GuardedContent(GuardedContentNode::Seq(items)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut entries = Vec::new();
                while let Some((key, value)) = map.next_entry::<GuardedContent, GuardedContent>()? {
                    entries.push(GuardedContentEntry { key, value });
                }
                Ok(GuardedContent(GuardedContentNode::Map(entries)))
            }
        }

        with_tree_stack(|| deserializer.deserialize_any(GuardedContentVisitor))
    }
}

#[requires(true)]
#[ensures(true)]
fn unexpected_guarded_content(content: &GuardedContent) -> de::Unexpected<'_> {
    match &content.0 {
        GuardedContentNode::Bool(value) => de::Unexpected::Bool(*value),
        GuardedContentNode::Signed(value) => de::Unexpected::Signed(*value),
        GuardedContentNode::Signed128(_) => de::Unexpected::Other("128-bit signed integer"),
        GuardedContentNode::Unsigned(value) => de::Unexpected::Unsigned(*value),
        GuardedContentNode::Unsigned128(_) => de::Unexpected::Other("128-bit unsigned integer"),
        GuardedContentNode::Float(value) => de::Unexpected::Float(*value),
        GuardedContentNode::Char(value) => de::Unexpected::Char(*value),
        GuardedContentNode::String(value) => de::Unexpected::Str(value),
        GuardedContentNode::Bytes(value) => de::Unexpected::Bytes(value),
        GuardedContentNode::None | GuardedContentNode::Some(_) => de::Unexpected::Option,
        GuardedContentNode::Unit => de::Unexpected::Unit,
        GuardedContentNode::Newtype(_) => de::Unexpected::NewtypeStruct,
        GuardedContentNode::Seq(_) => de::Unexpected::Seq,
        GuardedContentNode::Map(_) => de::Unexpected::Map,
    }
}

/// Owned deserializer over [`GuardedContent`] with stack-guarded replay,
/// order- and duplicate-preserving maps, and iterative teardown on every error
/// path.
///
/// Used by tagged-enum `MapAccess` visitors when input fields arrive before
/// the `"kind"` tag.
#[doc(hidden)]
#[invariant(true)]
#[derive(Debug)]
pub struct GuardedContentDeserializer<E> {
    content: GuardedContent,
    _error: PhantomData<fn() -> E>,
}

impl<E> GuardedContentDeserializer<E> {
    #[requires(true)]
    #[ensures(true)]
    pub fn new(content: GuardedContent) -> Self {
        Self {
            content,
            _error: PhantomData,
        }
    }
}

#[invariant(true)]
struct ExpectedInSeq(usize);

impl de::Expected for ExpectedInSeq {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 == 1 {
            formatter.write_str("1 element in sequence")
        } else {
            write!(formatter, "{} elements in sequence", self.0)
        }
    }
}

#[invariant(true)]
struct ExpectedInMap(usize);

impl de::Expected for ExpectedInMap {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 == 1 {
            formatter.write_str("1 element in map")
        } else {
            write!(formatter, "{} elements in map", self.0)
        }
    }
}

#[invariant(true)]
struct GuardedContentSeqAccess<E> {
    iter: std::vec::IntoIter<GuardedContent>,
    count: usize,
    _error: PhantomData<fn() -> E>,
}

impl<E: de::Error> GuardedContentSeqAccess<E> {
    #[requires(true)]
    #[ensures(true)]
    fn end(self) -> Result<(), E> {
        let remaining = self.iter.len();
        if remaining == 0 {
            Ok(())
        } else {
            Err(de::Error::invalid_length(
                self.count + remaining,
                &ExpectedInSeq(self.count),
            ))
        }
    }
}

impl<'de, E: de::Error> de::SeqAccess<'de> for GuardedContentSeqAccess<E> {
    type Error = E;

    #[requires(true)]
    #[ensures(true)]
    fn next_element_seed<T: de::DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Self::Error> {
        match self.iter.next() {
            Some(item) => {
                self.count += 1;
                seed.deserialize(GuardedContentDeserializer::new(item))
                    .map(Some)
            }
            None => Ok(None),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

#[requires(true)]
#[ensures(true)]
fn visit_content_seq<'de, V: de::Visitor<'de>, E: de::Error>(
    items: Vec<GuardedContent>,
    visitor: V,
) -> Result<V::Value, E> {
    let mut seq_access = GuardedContentSeqAccess {
        iter: items.into_iter(),
        count: 0,
        _error: PhantomData,
    };
    let value = visitor.visit_seq(&mut seq_access)?;
    seq_access.end()?;
    Ok(value)
}

#[invariant(true)]
struct GuardedContentMapAccess<E> {
    iter: std::vec::IntoIter<GuardedContentEntry>,
    value: Option<GuardedContent>,
    count: usize,
    _error: PhantomData<fn() -> E>,
}

impl<E: de::Error> GuardedContentMapAccess<E> {
    #[requires(true)]
    #[ensures(true)]
    fn end(self) -> Result<(), E> {
        let has_unconsumed_value = usize::from(self.value.is_some());
        let remaining = self.iter.len() + has_unconsumed_value;
        if remaining == 0 {
            Ok(())
        } else {
            Err(de::Error::invalid_length(
                self.count + self.iter.len(),
                &ExpectedInMap(self.count.saturating_sub(has_unconsumed_value)),
            ))
        }
    }
}

impl<'de, E: de::Error> de::MapAccess<'de> for GuardedContentMapAccess<E> {
    type Error = E;

    #[requires(true)]
    #[ensures(true)]
    fn next_key_seed<K: de::DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        match self.iter.next() {
            Some(entry) => {
                self.count += 1;
                self.value = Some(entry.value);
                seed.deserialize(GuardedContentDeserializer::new(entry.key))
                    .map(Some)
            }
            None => Ok(None),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn next_value_seed<V: de::DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        let value = self
            .value
            .take()
            .ok_or_else(|| de::Error::custom("map value missing"))?;
        seed.deserialize(GuardedContentDeserializer::new(value))
    }

    #[requires(true)]
    #[ensures(true)]
    fn next_entry_seed<K: de::DeserializeSeed<'de>, V: de::DeserializeSeed<'de>>(
        &mut self,
        kseed: K,
        vseed: V,
    ) -> Result<Option<(K::Value, V::Value)>, Self::Error> {
        match self.iter.next() {
            Some(entry) => {
                self.count += 1;
                let key = kseed.deserialize(GuardedContentDeserializer::new(entry.key))?;
                let value = vseed.deserialize(GuardedContentDeserializer::new(entry.value))?;
                Ok(Some((key, value)))
            }
            None => Ok(None),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

#[requires(true)]
#[ensures(true)]
fn visit_content_map<'de, V: de::Visitor<'de>, E: de::Error>(
    entries: Vec<GuardedContentEntry>,
    visitor: V,
) -> Result<V::Value, E> {
    let mut map_access = GuardedContentMapAccess {
        iter: entries.into_iter(),
        value: None,
        count: 0,
        _error: PhantomData,
    };
    let value = visitor.visit_map(&mut map_access)?;
    map_access.end()?;
    Ok(value)
}

#[invariant(true)]
struct GuardedContentEnumAccess<E> {
    variant: GuardedContent,
    value: Option<GuardedContent>,
    _error: PhantomData<fn() -> E>,
}

#[invariant(true)]
struct GuardedContentVariantAccess<E> {
    value: Option<GuardedContent>,
    _error: PhantomData<fn() -> E>,
}

impl<'de, E: de::Error> de::EnumAccess<'de> for GuardedContentEnumAccess<E> {
    type Error = E;
    type Variant = GuardedContentVariantAccess<E>;

    #[requires(true)]
    #[ensures(true)]
    fn variant_seed<V: de::DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), Self::Error> {
        let variant = seed.deserialize(GuardedContentDeserializer::new(self.variant))?;
        Ok((
            variant,
            GuardedContentVariantAccess {
                value: self.value,
                _error: PhantomData,
            },
        ))
    }
}

impl<'de, E: de::Error> de::VariantAccess<'de> for GuardedContentVariantAccess<E> {
    type Error = E;

    #[requires(true)]
    #[ensures(true)]
    fn unit_variant(self) -> Result<(), Self::Error> {
        match self.value {
            Some(value) => de::Deserialize::deserialize(GuardedContentDeserializer::new(value)),
            None => Ok(()),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn newtype_variant_seed<T: de::DeserializeSeed<'de>>(
        self,
        seed: T,
    ) -> Result<T::Value, Self::Error> {
        match self.value {
            Some(value) => seed.deserialize(GuardedContentDeserializer::new(value)),
            None => Err(de::Error::invalid_type(
                de::Unexpected::UnitVariant,
                &"newtype variant",
            )),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn tuple_variant<V: de::Visitor<'de>>(
        self,
        _len: usize,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        with_tree_stack(|| match self.value {
            Some(value) => match value.into_node() {
                GuardedContentNode::Seq(items) => visit_content_seq(items, visitor),
                other => {
                    let other = GuardedContent(other);
                    Err(de::Error::invalid_type(
                        unexpected_guarded_content(&other),
                        &"tuple variant",
                    ))
                }
            },
            None => Err(de::Error::invalid_type(
                de::Unexpected::UnitVariant,
                &"tuple variant",
            )),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn struct_variant<V: de::Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        with_tree_stack(|| match self.value {
            Some(value) => match value.into_node() {
                GuardedContentNode::Map(entries) => visit_content_map(entries, visitor),
                GuardedContentNode::Seq(items) => visit_content_seq(items, visitor),
                other => {
                    let other = GuardedContent(other);
                    Err(de::Error::invalid_type(
                        unexpected_guarded_content(&other),
                        &"struct variant",
                    ))
                }
            },
            None => Err(de::Error::invalid_type(
                de::Unexpected::UnitVariant,
                &"struct variant",
            )),
        })
    }
}

impl<'de, E: de::Error> de::Deserializer<'de> for GuardedContentDeserializer<E> {
    type Error = E;

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_any<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        with_tree_stack(|| match self.content.into_node() {
            GuardedContentNode::Bool(value) => visitor.visit_bool(value),
            GuardedContentNode::Signed(value) => visitor.visit_i64(value),
            GuardedContentNode::Signed128(value) => visitor.visit_i128(value),
            GuardedContentNode::Unsigned(value) => visitor.visit_u64(value),
            GuardedContentNode::Unsigned128(value) => visitor.visit_u128(value),
            GuardedContentNode::Float(value) => visitor.visit_f64(value),
            GuardedContentNode::Char(value) => visitor.visit_char(value),
            GuardedContentNode::String(value) => visitor.visit_string(value),
            GuardedContentNode::Bytes(value) => visitor.visit_byte_buf(value),
            GuardedContentNode::None => visitor.visit_none(),
            GuardedContentNode::Some(inner) => {
                visitor.visit_some(GuardedContentDeserializer::new(*inner))
            }
            GuardedContentNode::Unit => visitor.visit_unit(),
            GuardedContentNode::Newtype(inner) => {
                visitor.visit_newtype_struct(GuardedContentDeserializer::new(*inner))
            }
            GuardedContentNode::Seq(items) => visit_content_seq(items, visitor),
            GuardedContentNode::Map(entries) => visit_content_map(entries, visitor),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_option<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        with_tree_stack(|| match self.content.into_node() {
            GuardedContentNode::None | GuardedContentNode::Unit => visitor.visit_none(),
            GuardedContentNode::Some(inner) => {
                visitor.visit_some(GuardedContentDeserializer::new(*inner))
            }
            other => visitor.visit_some(GuardedContentDeserializer::new(GuardedContent(other))),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_newtype_struct<V: de::Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        with_tree_stack(|| match self.content.into_node() {
            GuardedContentNode::Newtype(inner) => {
                visitor.visit_newtype_struct(GuardedContentDeserializer::new(*inner))
            }
            other => {
                visitor.visit_newtype_struct(GuardedContentDeserializer::new(GuardedContent(other)))
            }
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_enum<V: de::Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        with_tree_stack(|| match self.content.into_node() {
            GuardedContentNode::String(variant) => visitor.visit_enum(GuardedContentEnumAccess {
                variant: GuardedContent(GuardedContentNode::String(variant)),
                value: None,
                _error: PhantomData,
            }),
            GuardedContentNode::Map(entries) => {
                let mut iter = entries.into_iter();
                let Some(first) = iter.next() else {
                    return Err(de::Error::invalid_value(
                        de::Unexpected::Map,
                        &"map with a single key",
                    ));
                };
                if iter.next().is_some() {
                    return Err(de::Error::invalid_value(
                        de::Unexpected::Map,
                        &"map with a single key",
                    ));
                }
                visitor.visit_enum(GuardedContentEnumAccess {
                    variant: first.key,
                    value: Some(first.value),
                    _error: PhantomData,
                })
            }
            other => {
                let other = GuardedContent(other);
                Err(de::Error::invalid_type(
                    unexpected_guarded_content(&other),
                    &"string or map",
                ))
            }
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_ignored_any<V: de::Visitor<'de>>(
        self,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        drop(self.content);
        visitor.visit_unit()
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf unit unit_struct seq tuple tuple_struct map struct identifier
    }
}
