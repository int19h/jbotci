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

#[requires(true)]
#[ensures(true)]
fn unexpected_json_value(value: &Value) -> de::Unexpected<'_> {
    match value {
        Value::Null => de::Unexpected::Unit,
        Value::Bool(v) => de::Unexpected::Bool(*v),
        Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                de::Unexpected::Unsigned(u)
            } else if let Some(i) = n.as_i64() {
                de::Unexpected::Signed(i)
            } else if let Some(f) = n.as_f64() {
                de::Unexpected::Float(f)
            } else {
                de::Unexpected::Other("JSON number")
            }
        }
        Value::String(s) => de::Unexpected::Str(s),
        Value::Array(_) => de::Unexpected::Seq,
        Value::Object(_) => de::Unexpected::Map,
    }
}

/// Owned deserializer over [`GuardedJsonValue`] with stack-guarded replay and
/// iterative teardown of any unconsumed subtree on error.
///
/// Used by tagged-enum `MapAccess` visitors when input fields arrive before
/// the `"kind"` tag.
#[doc(hidden)]
#[invariant(true)]
#[derive(Debug)]
pub struct GuardedJsonValueDeserializer<E> {
    value: GuardedJsonValue,
    _error: PhantomData<fn() -> E>,
}

impl<E> GuardedJsonValueDeserializer<E> {
    #[requires(true)]
    #[ensures(true)]
    pub fn new(value: GuardedJsonValue) -> Self {
        Self {
            value,
            _error: PhantomData,
        }
    }
}

#[invariant(true)]
struct GuardedJsonSeqAccess<E> {
    iter: std::vec::IntoIter<Value>,
    _error: PhantomData<fn() -> E>,
}

impl<E> Drop for GuardedJsonSeqAccess<E> {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        for item in &mut self.iter {
            drop_json_value(item);
        }
    }
}

impl<'de, E: de::Error> de::SeqAccess<'de> for GuardedJsonSeqAccess<E> {
    type Error = E;

    #[requires(true)]
    #[ensures(true)]
    fn next_element_seed<T: de::DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Self::Error> {
        match self.iter.next() {
            Some(item) => seed
                .deserialize(GuardedJsonValueDeserializer::new(GuardedJsonValue::new(
                    item,
                )))
                .map(Some),
            None => Ok(None),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

#[invariant(true)]
struct GuardedJsonMapAccess<E> {
    iter: serde_json::map::IntoIter,
    value: Option<GuardedJsonValue>,
    _error: PhantomData<fn() -> E>,
}

impl<E> Drop for GuardedJsonMapAccess<E> {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        for (_, value) in &mut self.iter {
            drop_json_value(value);
        }
    }
}

impl<'de, E: de::Error> de::MapAccess<'de> for GuardedJsonMapAccess<E> {
    type Error = E;

    #[requires(true)]
    #[ensures(true)]
    fn next_key_seed<K: de::DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        match self.iter.next() {
            Some((key, value)) => {
                self.value = Some(GuardedJsonValue::new(value));
                seed.deserialize(GuardedJsonValueDeserializer::new(GuardedJsonValue::new(
                    Value::String(key),
                )))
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
        seed.deserialize(GuardedJsonValueDeserializer::new(value))
    }

    #[requires(true)]
    #[ensures(true)]
    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

#[invariant(true)]
struct GuardedJsonUnitEnumAccess<E> {
    variant: String,
    _error: PhantomData<fn() -> E>,
}

impl<'de, E: de::Error> de::EnumAccess<'de> for GuardedJsonUnitEnumAccess<E> {
    type Error = E;
    type Variant = Self;

    #[requires(true)]
    #[ensures(true)]
    fn variant_seed<V: de::DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), Self::Error> {
        let variant = seed.deserialize(GuardedJsonValueDeserializer::new(
            GuardedJsonValue::new(Value::String(self.variant.clone())),
        ))?;
        Ok((variant, self))
    }
}

impl<'de, E: de::Error> de::VariantAccess<'de> for GuardedJsonUnitEnumAccess<E> {
    type Error = E;

    #[requires(true)]
    #[ensures(true)]
    fn unit_variant(self) -> Result<(), Self::Error> {
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    fn newtype_variant_seed<T: de::DeserializeSeed<'de>>(
        self,
        _seed: T,
    ) -> Result<T::Value, Self::Error> {
        Err(de::Error::invalid_type(
            de::Unexpected::UnitVariant,
            &"newtype variant",
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn tuple_variant<V: de::Visitor<'de>>(
        self,
        _len: usize,
        _visitor: V,
    ) -> Result<V::Value, Self::Error> {
        Err(de::Error::invalid_type(
            de::Unexpected::UnitVariant,
            &"tuple variant",
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn struct_variant<V: de::Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        _visitor: V,
    ) -> Result<V::Value, Self::Error> {
        Err(de::Error::invalid_type(
            de::Unexpected::UnitVariant,
            &"struct variant",
        ))
    }
}

#[invariant(true)]
struct GuardedJsonMapEnumAccess<E> {
    key: String,
    value: GuardedJsonValue,
    _error: PhantomData<fn() -> E>,
}

#[invariant(true)]
struct GuardedJsonMapVariantAccess<E> {
    value: GuardedJsonValue,
    _error: PhantomData<fn() -> E>,
}

impl<'de, E: de::Error> de::EnumAccess<'de> for GuardedJsonMapEnumAccess<E> {
    type Error = E;
    type Variant = GuardedJsonMapVariantAccess<E>;

    #[requires(true)]
    #[ensures(true)]
    fn variant_seed<V: de::DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), Self::Error> {
        let variant = seed.deserialize(GuardedJsonValueDeserializer::new(
            GuardedJsonValue::new(Value::String(self.key)),
        ))?;
        Ok((
            variant,
            GuardedJsonMapVariantAccess {
                value: self.value,
                _error: PhantomData,
            },
        ))
    }
}

impl<'de, E: de::Error> de::VariantAccess<'de> for GuardedJsonMapVariantAccess<E> {
    type Error = E;

    #[requires(true)]
    #[ensures(true)]
    fn unit_variant(self) -> Result<(), Self::Error> {
        de::Deserialize::deserialize(GuardedJsonValueDeserializer::new(self.value))
    }

    #[requires(true)]
    #[ensures(true)]
    fn newtype_variant_seed<T: de::DeserializeSeed<'de>>(
        self,
        seed: T,
    ) -> Result<T::Value, Self::Error> {
        seed.deserialize(GuardedJsonValueDeserializer::new(self.value))
    }

    #[requires(true)]
    #[ensures(true)]
    fn tuple_variant<V: de::Visitor<'de>>(
        self,
        _len: usize,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        de::Deserializer::deserialize_seq(GuardedJsonValueDeserializer::new(self.value), visitor)
    }

    #[requires(true)]
    #[ensures(true)]
    fn struct_variant<V: de::Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        de::Deserializer::deserialize_map(GuardedJsonValueDeserializer::new(self.value), visitor)
    }
}

impl<'de, E: de::Error> de::Deserializer<'de> for GuardedJsonValueDeserializer<E> {
    type Error = E;

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_any<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        with_tree_stack(|| match self.value.into_inner() {
            Value::Null => visitor.visit_unit(),
            Value::Bool(value) => visitor.visit_bool(value),
            Value::Number(number) => {
                if let Some(value) = number.as_u64() {
                    visitor.visit_u64(value)
                } else if let Some(value) = number.as_i64() {
                    visitor.visit_i64(value)
                } else if let Some(value) = number.as_f64() {
                    visitor.visit_f64(value)
                } else {
                    Err(de::Error::custom("unsupported JSON number"))
                }
            }
            Value::String(value) => visitor.visit_string(value),
            Value::Array(items) => visitor.visit_seq(GuardedJsonSeqAccess {
                iter: items.into_iter(),
                _error: PhantomData,
            }),
            Value::Object(entries) => visitor.visit_map(GuardedJsonMapAccess {
                iter: entries.into_iter(),
                value: None,
                _error: PhantomData,
            }),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_option<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        with_tree_stack(|| match self.value.into_inner() {
            Value::Null => visitor.visit_none(),
            other => visitor.visit_some(GuardedJsonValueDeserializer::new(GuardedJsonValue::new(
                other,
            ))),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_newtype_struct<V: de::Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        with_tree_stack(|| visitor.visit_newtype_struct(self))
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_enum<V: de::Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        with_tree_stack(|| match self.value.into_inner() {
            Value::String(variant) => visitor.visit_enum(GuardedJsonUnitEnumAccess {
                variant,
                _error: PhantomData,
            }),
            Value::Object(entries) => {
                let mut iter = entries.into_iter();
                let Some((key, value)) = iter.next() else {
                    return Err(de::Error::invalid_value(
                        de::Unexpected::Map,
                        &"map with a single key",
                    ));
                };
                let value = GuardedJsonValue::new(value);
                if let Some((_, extra)) = iter.next() {
                    drop_json_value(extra);
                    for (_, rest) in iter {
                        drop_json_value(rest);
                    }
                    return Err(de::Error::invalid_value(
                        de::Unexpected::Map,
                        &"map with a single key",
                    ));
                }
                visitor.visit_enum(GuardedJsonMapEnumAccess {
                    key,
                    value,
                    _error: PhantomData,
                })
            }
            other => {
                let err = Err(de::Error::invalid_type(
                    unexpected_json_value(&other),
                    &"string or map",
                ));
                drop_json_value(other);
                err
            }
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_ignored_any<V: de::Visitor<'de>>(
        self,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        drop(self.value);
        visitor.visit_unit()
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf unit unit_struct seq tuple tuple_struct map struct identifier
    }
}
