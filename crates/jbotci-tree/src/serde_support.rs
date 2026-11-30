//! Stack-guarded serde helpers shared by `jbotci_tree` and generated tree models.

use std::{fmt, marker::PhantomData};

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};
use serde::{Deserialize, de};

use crate::with_tree_stack;

/// Stack-guarded equivalent of [`serde::de::IgnoredAny`].
///
/// Uses `deserialize_any` rather than `deserialize_ignored_any` because
/// formats such as `serde_json` implement `deserialize_ignored_any` with a
/// native recursive skip that bypasses visitor callbacks. Driving nested
/// sequences and maps through `Self::deserialize` lets every level grow the
/// stack via [`with_tree_stack`].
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

/// Non-generic seed that maps a field identifier to its index in `names`.
#[doc(hidden)]
#[invariant(true)]
#[derive(Debug, Clone, Copy)]
pub struct FieldIndexSeed {
    pub names: &'static [&'static str],
}

impl<'de> de::DeserializeSeed<'de> for FieldIndexSeed {
    type Value = Option<usize>;

    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_identifier(self)
    }
}

impl<'de> de::Visitor<'de> for FieldIndexSeed {
    type Value = Option<usize>;

    #[requires(true)]
    #[ensures(true)]
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("field identifier")
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
        Ok(usize::try_from(value)
            .ok()
            .filter(|&index| index < self.names.len()))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
        Ok(self.names.iter().position(|&name| name == value))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bytes<E: de::Error>(self, value: &[u8]) -> Result<Self::Value, E> {
        Ok(self.names.iter().position(|&name| name.as_bytes() == value))
    }
}

/// Non-generic seed that maps a variant identifier to its index in `names`.
#[doc(hidden)]
#[invariant(true)]
#[derive(Debug, Clone, Copy)]
pub struct VariantIndexSeed {
    pub names: &'static [&'static str],
}

impl<'de> de::DeserializeSeed<'de> for VariantIndexSeed {
    type Value = usize;

    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_identifier(self)
    }
}

impl<'de> de::Visitor<'de> for VariantIndexSeed {
    type Value = usize;

    #[requires(true)]
    #[ensures(true)]
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("variant identifier")
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
        match usize::try_from(value) {
            Ok(index) if index < self.names.len() => Ok(index),
            _ => Err(de::Error::invalid_value(
                de::Unexpected::Unsigned(value),
                &"variant index",
            )),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
        self.names
            .iter()
            .position(|&name| name == value)
            .ok_or_else(|| de::Error::unknown_variant(value, self.names))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bytes<E: de::Error>(self, value: &[u8]) -> Result<Self::Value, E> {
        if let Some(index) = self.names.iter().position(|&name| name.as_bytes() == value) {
            return Ok(index);
        }
        let text = String::from_utf8_lossy(value);
        Err(de::Error::unknown_variant(&text, self.names))
    }
}

/// Format-agnostic buffered serde value with stack-guarded decoding, stack-guarded
/// replay, and iterative drop.
///
/// Used only when an adjacently tagged map delivers `"value"` before `"kind"`.
#[invariant(true)]
pub(crate) struct GuardedBufferedValue(BufferedValueKind);

#[invariant(true)]
#[invariant(::Bool(_) => true)]
#[invariant(::I64(_) => true)]
#[invariant(::I128(_) => true)]
#[invariant(::U64(_) => true)]
#[invariant(::U128(_) => true)]
#[invariant(::F64(_) => true)]
#[invariant(::Char(_) => true)]
#[invariant(::String(_) => true)]
#[invariant(::Bytes(_) => true)]
#[invariant(::None => true)]
#[invariant(::Some(_) => true)]
#[invariant(::Unit => true)]
#[invariant(::Seq(_) => true)]
#[invariant(::Map(_) => true)]
enum BufferedValueKind {
    Bool(bool),
    I64(i64),
    I128(i128),
    U64(u64),
    U128(u128),
    F64(f64),
    Char(char),
    String(String),
    Bytes(Vec<u8>),
    None,
    Some(Box<GuardedBufferedValue>),
    Unit,
    Seq(Vec<GuardedBufferedValue>),
    Map(Vec<(GuardedBufferedValue, GuardedBufferedValue)>),
}

impl GuardedBufferedValue {
    #[requires(true)]
    #[ensures(true)]
    fn into_kind(mut self) -> BufferedValueKind {
        std::mem::replace(&mut self.0, BufferedValueKind::Unit)
    }
}

impl Drop for GuardedBufferedValue {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        let first = std::mem::replace(&mut self.0, BufferedValueKind::Unit);
        let mut pending = match first {
            BufferedValueKind::Some(inner) => vec![*inner],
            BufferedValueKind::Seq(items) => items,
            BufferedValueKind::Map(entries) => {
                let mut list = Vec::with_capacity(entries.len() * 2);
                for (key, value) in entries {
                    list.push(key);
                    list.push(value);
                }
                list
            }
            _ => return,
        };
        while let Some(current) = pending.pop() {
            match current.into_kind() {
                BufferedValueKind::Some(inner) => pending.push(*inner),
                BufferedValueKind::Seq(items) => pending.extend(items),
                BufferedValueKind::Map(entries) => {
                    for (key, value) in entries {
                        pending.push(key);
                        pending.push(value);
                    }
                }
                _ => {}
            }
        }
    }
}

impl<'de> Deserialize<'de> for GuardedBufferedValue {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[invariant(true)]
        struct GuardedBufferedValueVisitor;

        impl<'de> de::Visitor<'de> for GuardedBufferedValueVisitor {
            type Value = GuardedBufferedValue;

            #[requires(true)]
            #[ensures(true)]
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("any buffered value")
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_bool<E: de::Error>(self, value: bool) -> Result<Self::Value, E> {
                Ok(GuardedBufferedValue(BufferedValueKind::Bool(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
                Ok(GuardedBufferedValue(BufferedValueKind::I64(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_i128<E: de::Error>(self, value: i128) -> Result<Self::Value, E> {
                Ok(GuardedBufferedValue(BufferedValueKind::I128(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
                Ok(GuardedBufferedValue(BufferedValueKind::U64(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_u128<E: de::Error>(self, value: u128) -> Result<Self::Value, E> {
                Ok(GuardedBufferedValue(BufferedValueKind::U128(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_f64<E: de::Error>(self, value: f64) -> Result<Self::Value, E> {
                Ok(GuardedBufferedValue(BufferedValueKind::F64(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_char<E: de::Error>(self, value: char) -> Result<Self::Value, E> {
                Ok(GuardedBufferedValue(BufferedValueKind::Char(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(GuardedBufferedValue(BufferedValueKind::String(
                    value.to_owned(),
                )))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_string<E: de::Error>(self, value: String) -> Result<Self::Value, E> {
                Ok(GuardedBufferedValue(BufferedValueKind::String(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_bytes<E: de::Error>(self, value: &[u8]) -> Result<Self::Value, E> {
                Ok(GuardedBufferedValue(BufferedValueKind::Bytes(
                    value.to_vec(),
                )))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_byte_buf<E: de::Error>(self, value: Vec<u8>) -> Result<Self::Value, E> {
                Ok(GuardedBufferedValue(BufferedValueKind::Bytes(value)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(GuardedBufferedValue(BufferedValueKind::None))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_some<D: de::Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> Result<Self::Value, D::Error> {
                Ok(GuardedBufferedValue(BufferedValueKind::Some(Box::new(
                    GuardedBufferedValue::deserialize(deserializer)?,
                ))))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(GuardedBufferedValue(BufferedValueKind::Unit))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_newtype_struct<D: de::Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> Result<Self::Value, D::Error> {
                GuardedBufferedValue::deserialize(deserializer)
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element::<GuardedBufferedValue>()? {
                    items.push(item);
                }
                Ok(GuardedBufferedValue(BufferedValueKind::Seq(items)))
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut entries = Vec::new();
                while let Some(entry) =
                    map.next_entry::<GuardedBufferedValue, GuardedBufferedValue>()?
                {
                    entries.push(entry);
                }
                Ok(GuardedBufferedValue(BufferedValueKind::Map(entries)))
            }
        }

        with_tree_stack(|| deserializer.deserialize_any(GuardedBufferedValueVisitor))
    }
}

impl BufferedValueKind {
    #[requires(true)]
    #[ensures(true)]
    fn unexpected(&self) -> de::Unexpected<'_> {
        match self {
            Self::Bool(value) => de::Unexpected::Bool(*value),
            Self::I64(value) => de::Unexpected::Signed(*value),
            Self::I128(_) => de::Unexpected::Other("i128"),
            Self::U64(value) => de::Unexpected::Unsigned(*value),
            Self::U128(_) => de::Unexpected::Other("u128"),
            Self::F64(value) => de::Unexpected::Float(*value),
            Self::Char(value) => de::Unexpected::Char(*value),
            Self::String(value) => de::Unexpected::Str(value),
            Self::Bytes(value) => de::Unexpected::Bytes(value),
            Self::None => de::Unexpected::Option,
            Self::Some(_) => de::Unexpected::Option,
            Self::Unit => de::Unexpected::Unit,
            Self::Seq(_) => de::Unexpected::Seq,
            Self::Map(_) => de::Unexpected::Map,
        }
    }
}

#[invariant(true)]
pub(crate) struct GuardedBufferedValueDeserializer<E> {
    value: GuardedBufferedValue,
    _error: PhantomData<fn() -> E>,
}

impl<E> GuardedBufferedValueDeserializer<E> {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn new(value: GuardedBufferedValue) -> Self {
        Self {
            value,
            _error: PhantomData,
        }
    }
}

#[invariant(true)]
struct BufferedSeqAccess<E> {
    iter: std::vec::IntoIter<GuardedBufferedValue>,
    _error: PhantomData<fn() -> E>,
}

impl<'de, E: de::Error> de::SeqAccess<'de> for BufferedSeqAccess<E> {
    type Error = E;

    #[requires(true)]
    #[ensures(true)]
    fn next_element_seed<T: de::DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Self::Error> {
        match self.iter.next() {
            Some(value) => seed
                .deserialize(GuardedBufferedValueDeserializer::new(value))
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
struct BufferedMapAccess<E> {
    iter: std::vec::IntoIter<(GuardedBufferedValue, GuardedBufferedValue)>,
    value: Option<GuardedBufferedValue>,
    _error: PhantomData<fn() -> E>,
}

impl<'de, E: de::Error> de::MapAccess<'de> for BufferedMapAccess<E> {
    type Error = E;

    #[requires(true)]
    #[ensures(true)]
    fn next_key_seed<K: de::DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        match self.iter.next() {
            Some((key, value)) => {
                self.value = Some(value);
                seed.deserialize(GuardedBufferedValueDeserializer::new(key))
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
            .expect("next_value_seed called after next_key_seed");
        seed.deserialize(GuardedBufferedValueDeserializer::new(value))
    }

    #[requires(true)]
    #[ensures(true)]
    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

#[invariant(true)]
struct BufferedUnitVariantAccess<E> {
    _error: PhantomData<fn() -> E>,
}

impl<'de, E: de::Error> de::VariantAccess<'de> for BufferedUnitVariantAccess<E> {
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
struct BufferedUnitEnumAccess<E> {
    variant: GuardedBufferedValue,
    _error: PhantomData<fn() -> E>,
}

impl<'de, E: de::Error> de::EnumAccess<'de> for BufferedUnitEnumAccess<E> {
    type Error = E;
    type Variant = BufferedUnitVariantAccess<E>;

    #[requires(true)]
    #[ensures(true)]
    fn variant_seed<V: de::DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), Self::Error> {
        let variant = seed.deserialize(GuardedBufferedValueDeserializer::new(self.variant))?;
        Ok((
            variant,
            BufferedUnitVariantAccess {
                _error: PhantomData,
            },
        ))
    }
}

#[invariant(true)]
struct BufferedValueVariantAccess<E> {
    value: GuardedBufferedValue,
    _error: PhantomData<fn() -> E>,
}

impl<'de, E: de::Error> de::VariantAccess<'de> for BufferedValueVariantAccess<E> {
    type Error = E;

    #[requires(true)]
    #[ensures(true)]
    fn unit_variant(self) -> Result<(), Self::Error> {
        de::Deserialize::deserialize(GuardedBufferedValueDeserializer::new(self.value))
    }

    #[requires(true)]
    #[ensures(true)]
    fn newtype_variant_seed<T: de::DeserializeSeed<'de>>(
        self,
        seed: T,
    ) -> Result<T::Value, Self::Error> {
        seed.deserialize(GuardedBufferedValueDeserializer::new(self.value))
    }

    #[requires(true)]
    #[ensures(true)]
    fn tuple_variant<V: de::Visitor<'de>>(
        self,
        _len: usize,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        de::Deserializer::deserialize_seq(
            GuardedBufferedValueDeserializer::new(self.value),
            visitor,
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn struct_variant<V: de::Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        de::Deserializer::deserialize_any(
            GuardedBufferedValueDeserializer::new(self.value),
            visitor,
        )
    }
}

#[invariant(true)]
struct BufferedMapEnumAccess<E> {
    key: GuardedBufferedValue,
    value: GuardedBufferedValue,
    _error: PhantomData<fn() -> E>,
}

impl<'de, E: de::Error> de::EnumAccess<'de> for BufferedMapEnumAccess<E> {
    type Error = E;
    type Variant = BufferedValueVariantAccess<E>;

    #[requires(true)]
    #[ensures(true)]
    fn variant_seed<V: de::DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), Self::Error> {
        let variant = seed.deserialize(GuardedBufferedValueDeserializer::new(self.key))?;
        Ok((
            variant,
            BufferedValueVariantAccess {
                value: self.value,
                _error: PhantomData,
            },
        ))
    }
}

impl<'de, E: de::Error> de::Deserializer<'de> for GuardedBufferedValueDeserializer<E> {
    type Error = E;

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_any<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        with_tree_stack(|| match self.value.into_kind() {
            BufferedValueKind::Bool(value) => visitor.visit_bool(value),
            BufferedValueKind::I64(value) => visitor.visit_i64(value),
            BufferedValueKind::I128(value) => visitor.visit_i128(value),
            BufferedValueKind::U64(value) => visitor.visit_u64(value),
            BufferedValueKind::U128(value) => visitor.visit_u128(value),
            BufferedValueKind::F64(value) => visitor.visit_f64(value),
            BufferedValueKind::Char(value) => visitor.visit_char(value),
            BufferedValueKind::String(value) => visitor.visit_string(value),
            BufferedValueKind::Bytes(value) => visitor.visit_byte_buf(value),
            BufferedValueKind::None => visitor.visit_none(),
            BufferedValueKind::Some(inner) => {
                visitor.visit_some(GuardedBufferedValueDeserializer::new(*inner))
            }
            BufferedValueKind::Unit => visitor.visit_unit(),
            BufferedValueKind::Seq(items) => visitor.visit_seq(BufferedSeqAccess {
                iter: items.into_iter(),
                _error: PhantomData,
            }),
            BufferedValueKind::Map(entries) => visitor.visit_map(BufferedMapAccess {
                iter: entries.into_iter(),
                value: None,
                _error: PhantomData,
            }),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_option<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        with_tree_stack(|| match self.value.into_kind() {
            BufferedValueKind::None | BufferedValueKind::Unit => visitor.visit_none(),
            BufferedValueKind::Some(inner) => {
                visitor.visit_some(GuardedBufferedValueDeserializer::new(*inner))
            }
            other => visitor.visit_some(GuardedBufferedValueDeserializer::new(
                GuardedBufferedValue(other),
            )),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_unit<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        with_tree_stack(|| match self.value.into_kind() {
            BufferedValueKind::None | BufferedValueKind::Unit => visitor.visit_unit(),
            other => GuardedBufferedValueDeserializer::new(GuardedBufferedValue(other))
                .deserialize_any(visitor),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_unit_struct<V: de::Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        self.deserialize_unit(visitor)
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
        with_tree_stack(|| match self.value.into_kind() {
            other @ (BufferedValueKind::String(_) | BufferedValueKind::Bytes(_)) => visitor
                .visit_enum(BufferedUnitEnumAccess {
                    variant: GuardedBufferedValue(other),
                    _error: PhantomData,
                }),
            BufferedValueKind::Map(entries) => {
                let mut iter = entries.into_iter();
                let Some((key, value)) = iter.next() else {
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
                visitor.visit_enum(BufferedMapEnumAccess {
                    key,
                    value,
                    _error: PhantomData,
                })
            }
            other => Err(de::Error::invalid_type(
                other.unexpected(),
                &"string or map",
            )),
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
        bytes byte_buf seq tuple tuple_struct map struct identifier
    }
}
