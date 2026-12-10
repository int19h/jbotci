//! Streaming, stack-safe Serde implementations for recovered fields, slots, and wrappers.
//!
//! Avoid `#[serde(untagged)]` buffering: `Content` buffers entire subtrees in
//! memory and bypasses `serde_stacker` on deep trees (`cadga`), turning linear
//! deserialization into quadratic work and overflowing the call stack. The
//! visitors below inspect at most the opening token (and at most the first map
//! key) before streaming the rest directly from the underlying deserializer.

use std::fmt;
use std::marker::PhantomData;

#[allow(unused_imports)]
use bityzba::{ensures, invariant, new, requires};
use serde::de::value::{MapAccessDeserializer, SeqAccessDeserializer, StrDeserializer};
use serde::de::{
    self, Deserialize, DeserializeSeed, Deserializer, IgnoredAny, IntoDeserializer, MapAccess,
    SeqAccess, Visitor,
};
use serde::ser::{Serialize, SerializeSeq, SerializeStruct, Serializer};
use vec1::Vec1;

use crate::{
    NodeTrailing, PrefixedField, Recovered, RecoveredField, RecoveredPrefix, RecoveryError,
    with_tree_stack,
};

impl<E: Serialize> Serialize for RecoveryError<E> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_newtype_variant("RecoveryError", 0, "Error", &self.item)
    }
}

impl<'de, E: Deserialize<'de>> Deserialize<'de> for RecoveryError<E> {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[invariant(::Error(_) => true)]
        #[derive(serde::Deserialize)]
        enum WireRecoveryError<T> {
            Error(T),
        }

        let WireRecoveryError::Error(item) = WireRecoveryError::<E>::deserialize(deserializer)?;
        Ok(Self::new(item))
    }
}

/// Borrowed serializer view writing `{"Error": item}` without cloning `E`.
#[invariant(true)]
struct RecoveryErrorRef<'a, E>(&'a E);

impl<E: Serialize> Serialize for RecoveryErrorRef<'_, E> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_newtype_variant("RecoveryError", 0, "Error", self.0)
    }
}

/// Borrowed slice serializer writing `[RecoveryErrorRef(&e), ...]`.
#[invariant(true)]
struct RecoveryErrorSliceRef<'a, E>(&'a [E]);

impl<E: Serialize> Serialize for RecoveryErrorSliceRef<'_, E> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for item in self.0 {
            seq.serialize_element(&RecoveryErrorRef(item))?;
        }
        seq.end()
    }
}

impl<T: Serialize, E: Serialize> Serialize for Recovered<T, E> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        with_tree_stack(|| match self {
            Self::Valid(value) => value.serialize(serializer),
            Self::Error(item) => RecoveryErrorRef(item).serialize(serializer),
            Self::Prefix(prefix) => {
                let mut state = serializer.serialize_struct("RecoveredPrefix", 2)?;
                state
                    .serialize_field("prefix", &RecoveryErrorSliceRef(prefix.errors.as_slice()))?;
                state.serialize_field("value", &prefix.value)?;
                state.end()
            }
        })
    }
}

impl<'de, T: Deserialize<'de>, E: Deserialize<'de>> Deserialize<'de> for Recovered<T, E> {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        with_tree_stack(|| deserializer.deserialize_any(RecoveredVisitor(PhantomData)))
    }
}

impl<T: Serialize, E: Serialize> Serialize for RecoveredField<T, E> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        with_tree_stack(|| match self {
            Self::Clean(value) => value.serialize(serializer),
            Self::Prefixed(prefixed) => {
                let mut state = serializer.serialize_struct("PrefixedField", 2)?;
                state.serialize_field("prefix", &prefixed.prefix)?;
                state.serialize_field("value", &prefixed.value)?;
                state.end()
            }
        })
    }
}

impl<'de, T: Deserialize<'de>, E: Deserialize<'de>> Deserialize<'de> for RecoveredField<T, E> {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        with_tree_stack(|| deserializer.deserialize_any(RecoveredFieldVisitor(PhantomData)))
    }
}

impl<E: Serialize> Serialize for NodeTrailing<E> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.as_slice().serialize(serializer)
    }
}

impl<'de, E: Deserialize<'de>> Deserialize<'de> for NodeTrailing<E> {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let items = Vec::<RecoveryError<E>>::deserialize(deserializer)?;
        Ok(Self::from_vec(items))
    }
}

/// Serialize a 1-field recovered newtype transparently when `trailing` is empty,
/// and as `{field_name: field, "trailing": trailing}` when `trailing` is non-empty.
#[requires(!struct_name.is_empty() && !field_name.is_empty() && field_name != "trailing" && field_name != "prefix" && field_name != "Error")]
#[ensures(true)]
pub fn serialize_recovered_newtype<T, E, S>(
    field: &RecoveredField<T, E>,
    trailing: &NodeTrailing<E>,
    struct_name: &'static str,
    field_name: &'static str,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    T: Serialize,
    E: Serialize,
    S: Serializer,
{
    with_tree_stack(|| {
        if trailing.is_empty() {
            field.serialize(serializer)
        } else {
            let mut state = serializer.serialize_struct(struct_name, 2)?;
            state.serialize_field(field_name, field)?;
            state.serialize_field("trailing", trailing)?;
            state.end()
        }
    })
}

/// Deserialize a 1-field recovered newtype produced by [`serialize_recovered_newtype`].
#[requires(!field_name.is_empty() && field_name != "trailing" && field_name != "prefix" && field_name != "Error")]
#[ensures(true)]
pub fn deserialize_recovered_newtype<'de, T, E, D>(
    field_name: &'static str,
    deserializer: D,
) -> Result<(RecoveredField<T, E>, NodeTrailing<E>), D::Error>
where
    T: Deserialize<'de>,
    E: Deserialize<'de>,
    D: Deserializer<'de>,
{
    with_tree_stack(|| {
        deserializer.deserialize_any(new!(RecoveredNewtypeVisitor {
            field_name,
            marker: PhantomData,
        }))
    })
}

/// Serialize a recovered `WithFreeModifiers` wrapper using the same compact shape as strict
/// `WithFreeModifiers`: transparent `value` when `free_modifiers` is empty, and
/// `[value, mod_0, mod_1, ...]` when `free_modifiers` is non-empty.
#[requires(true)]
#[ensures(true)]
pub fn serialize_recovered_with_free_modifiers<T, F, S>(
    value: &T,
    free_modifiers: &[F],
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    T: Serialize,
    F: Serialize,
    S: Serializer,
{
    with_tree_stack(|| {
        if free_modifiers.is_empty() {
            return value.serialize(serializer);
        }
        let mut seq = serializer.serialize_seq(Some(1 + free_modifiers.len()))?;
        seq.serialize_element(value)?;
        for modifier in free_modifiers {
            seq.serialize_element(modifier)?;
        }
        seq.end()
    })
}

/// Deserialize a recovered `WithFreeModifiers` wrapper from either a transparent `value`
/// or a `[value, mod_0, mod_1, ...]` sequence.
#[requires(true)]
#[ensures(true)]
pub fn deserialize_recovered_with_free_modifiers<'de, T, F, D>(
    deserializer: D,
) -> Result<(T, Vec<F>), D::Error>
where
    T: Deserialize<'de>,
    F: Deserialize<'de>,
    D: Deserializer<'de>,
{
    with_tree_stack(|| deserializer.deserialize_any(WithFreeModifiersVisitor(PhantomData)))
}

#[invariant(true)]
struct RecoveredVisitor<T, E>(PhantomData<fn() -> (T, E)>);

impl<'de, T: Deserialize<'de>, E: Deserialize<'de>> Visitor<'de> for RecoveredVisitor<T, E> {
    type Value = Recovered<T, E>;

    #[requires(true)]
    #[ensures(true)]
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a recovered value, error node, or prefixed value")
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bool<Err: de::Error>(self, v: bool) -> Result<Self::Value, Err> {
        T::deserialize(ScalarDeserializer::from_value(ScalarValue::Bool(v))).map(Recovered::valid)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_i64<Err: de::Error>(self, v: i64) -> Result<Self::Value, Err> {
        T::deserialize(ScalarDeserializer::from_value(ScalarValue::I64(v))).map(Recovered::valid)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_i128<Err: de::Error>(self, v: i128) -> Result<Self::Value, Err> {
        T::deserialize(ScalarDeserializer::from_value(ScalarValue::I128(v))).map(Recovered::valid)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_u64<Err: de::Error>(self, v: u64) -> Result<Self::Value, Err> {
        T::deserialize(ScalarDeserializer::from_value(ScalarValue::U64(v))).map(Recovered::valid)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_u128<Err: de::Error>(self, v: u128) -> Result<Self::Value, Err> {
        T::deserialize(ScalarDeserializer::from_value(ScalarValue::U128(v))).map(Recovered::valid)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_f64<Err: de::Error>(self, v: f64) -> Result<Self::Value, Err> {
        T::deserialize(ScalarDeserializer::from_value(ScalarValue::F64(v))).map(Recovered::valid)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_char<Err: de::Error>(self, v: char) -> Result<Self::Value, Err> {
        T::deserialize(ScalarDeserializer::from_value(ScalarValue::Char(v))).map(Recovered::valid)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_str<Err: de::Error>(self, v: &str) -> Result<Self::Value, Err> {
        T::deserialize(ForwardedStrDeserializer::new(v)).map(Recovered::valid)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_string<Err: de::Error>(self, v: String) -> Result<Self::Value, Err> {
        T::deserialize(ForwardedStringDeserializer::new(v)).map(Recovered::valid)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bytes<Err: de::Error>(self, v: &[u8]) -> Result<Self::Value, Err> {
        T::deserialize(ScalarDeserializer::from_value(ScalarValue::Bytes(
            v.to_vec(),
        )))
        .map(Recovered::valid)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_byte_buf<Err: de::Error>(self, v: Vec<u8>) -> Result<Self::Value, Err> {
        T::deserialize(ScalarDeserializer::from_value(ScalarValue::Bytes(v))).map(Recovered::valid)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_none<Err: de::Error>(self) -> Result<Self::Value, Err> {
        T::deserialize(NullDeserializer(PhantomData)).map(Recovered::valid)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_unit<Err: de::Error>(self) -> Result<Self::Value, Err> {
        T::deserialize(NullDeserializer(PhantomData)).map(Recovered::valid)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
        T::deserialize(ForwardedSeqDeserializer(seq)).map(Recovered::valid)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let Some(first_key) = map.next_key::<String>()? else {
            return T::deserialize(PreloadedMapDeserializer {
                first_key: None,
                map,
            })
            .map(Recovered::valid);
        };
        if first_key == "Error" {
            let item = map.next_value::<E>()?;
            if let Some(extra) = map.next_key::<String>()? {
                return Err(de::Error::unknown_field(&extra, &["Error"]));
            }
            return Ok(Recovered::error(item));
        }
        if first_key == "prefix" {
            let wrapped = map.next_value::<Vec1<RecoveryError<E>>>()?;
            let errors = wrapped.mapped(RecoveryError::into_item);
            let Some(second_key) = map.next_key::<String>()? else {
                return Err(de::Error::missing_field("value"));
            };
            if second_key != "value" {
                return Err(de::Error::unknown_field(&second_key, &["prefix", "value"]));
            }
            let value = map.next_value::<Box<T>>()?;
            if let Some(extra) = map.next_key::<String>()? {
                return Err(de::Error::unknown_field(&extra, &["prefix", "value"]));
            }
            return Ok(Recovered::Prefix(RecoveredPrefix { errors, value }));
        }
        T::deserialize(PreloadedMapDeserializer {
            first_key: Some(first_key),
            map,
        })
        .map(Recovered::valid)
    }
}

#[invariant(true)]
struct RecoveredFieldVisitor<T, E>(PhantomData<fn() -> (T, E)>);

impl<'de, T: Deserialize<'de>, E: Deserialize<'de>> Visitor<'de> for RecoveredFieldVisitor<T, E> {
    type Value = RecoveredField<T, E>;

    #[requires(true)]
    #[ensures(true)]
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a clean field payload or a prefixed field object")
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bool<Err: de::Error>(self, v: bool) -> Result<Self::Value, Err> {
        T::deserialize(ScalarDeserializer::from_value(ScalarValue::Bool(v)))
            .map(RecoveredField::clean)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_i64<Err: de::Error>(self, v: i64) -> Result<Self::Value, Err> {
        T::deserialize(ScalarDeserializer::from_value(ScalarValue::I64(v)))
            .map(RecoveredField::clean)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_i128<Err: de::Error>(self, v: i128) -> Result<Self::Value, Err> {
        T::deserialize(ScalarDeserializer::from_value(ScalarValue::I128(v)))
            .map(RecoveredField::clean)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_u64<Err: de::Error>(self, v: u64) -> Result<Self::Value, Err> {
        T::deserialize(ScalarDeserializer::from_value(ScalarValue::U64(v)))
            .map(RecoveredField::clean)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_u128<Err: de::Error>(self, v: u128) -> Result<Self::Value, Err> {
        T::deserialize(ScalarDeserializer::from_value(ScalarValue::U128(v)))
            .map(RecoveredField::clean)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_f64<Err: de::Error>(self, v: f64) -> Result<Self::Value, Err> {
        T::deserialize(ScalarDeserializer::from_value(ScalarValue::F64(v)))
            .map(RecoveredField::clean)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_char<Err: de::Error>(self, v: char) -> Result<Self::Value, Err> {
        T::deserialize(ScalarDeserializer::from_value(ScalarValue::Char(v)))
            .map(RecoveredField::clean)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_str<Err: de::Error>(self, v: &str) -> Result<Self::Value, Err> {
        T::deserialize(ForwardedStrDeserializer::new(v)).map(RecoveredField::clean)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_string<Err: de::Error>(self, v: String) -> Result<Self::Value, Err> {
        T::deserialize(ForwardedStringDeserializer::new(v)).map(RecoveredField::clean)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bytes<Err: de::Error>(self, v: &[u8]) -> Result<Self::Value, Err> {
        T::deserialize(ScalarDeserializer::from_value(ScalarValue::Bytes(
            v.to_vec(),
        )))
        .map(RecoveredField::clean)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_byte_buf<Err: de::Error>(self, v: Vec<u8>) -> Result<Self::Value, Err> {
        T::deserialize(ScalarDeserializer::from_value(ScalarValue::Bytes(v)))
            .map(RecoveredField::clean)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_none<Err: de::Error>(self) -> Result<Self::Value, Err> {
        T::deserialize(NullDeserializer(PhantomData)).map(RecoveredField::clean)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_unit<Err: de::Error>(self) -> Result<Self::Value, Err> {
        T::deserialize(NullDeserializer(PhantomData)).map(RecoveredField::clean)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
        T::deserialize(ForwardedSeqDeserializer(seq)).map(RecoveredField::clean)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let Some(first_key) = map.next_key::<String>()? else {
            return T::deserialize(PreloadedMapDeserializer {
                first_key: None,
                map,
            })
            .map(RecoveredField::clean);
        };
        if first_key == "prefix" {
            let prefix = map.next_value::<Vec1<RecoveryError<E>>>()?;
            let Some(second_key) = map.next_key::<String>()? else {
                return Err(de::Error::missing_field("value"));
            };
            if second_key != "value" {
                return Err(de::Error::unknown_field(&second_key, &["prefix", "value"]));
            }
            let value = map.next_value::<T>()?;
            if let Some(extra) = map.next_key::<String>()? {
                return Err(de::Error::unknown_field(&extra, &["prefix", "value"]));
            }
            return Ok(RecoveredField::Prefixed(Box::new(PrefixedField {
                prefix,
                value,
            })));
        }
        T::deserialize(PreloadedMapDeserializer {
            first_key: Some(first_key),
            map,
        })
        .map(RecoveredField::clean)
    }
}

#[invariant(!field_name.is_empty() && *field_name != "trailing" && *field_name != "prefix" && *field_name != "Error")]
struct RecoveredNewtypeVisitor<T, E> {
    field_name: &'static str,
    marker: PhantomData<fn() -> (T, E)>,
}

impl<'de, T: Deserialize<'de>, E: Deserialize<'de>> Visitor<'de> for RecoveredNewtypeVisitor<T, E> {
    type Value = (RecoveredField<T, E>, NodeTrailing<E>);

    #[requires(true)]
    #[ensures(true)]
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "a recovered newtype value or {{{}, trailing}} object",
            self.field_name
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bool<Err: de::Error>(self, v: bool) -> Result<Self::Value, Err> {
        Ok((
            RecoveredField::deserialize(ScalarDeserializer::from_value(ScalarValue::Bool(v)))?,
            NodeTrailing::empty(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_i64<Err: de::Error>(self, v: i64) -> Result<Self::Value, Err> {
        Ok((
            RecoveredField::deserialize(ScalarDeserializer::from_value(ScalarValue::I64(v)))?,
            NodeTrailing::empty(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_i128<Err: de::Error>(self, v: i128) -> Result<Self::Value, Err> {
        Ok((
            RecoveredField::deserialize(ScalarDeserializer::from_value(ScalarValue::I128(v)))?,
            NodeTrailing::empty(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_u64<Err: de::Error>(self, v: u64) -> Result<Self::Value, Err> {
        Ok((
            RecoveredField::deserialize(ScalarDeserializer::from_value(ScalarValue::U64(v)))?,
            NodeTrailing::empty(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_u128<Err: de::Error>(self, v: u128) -> Result<Self::Value, Err> {
        Ok((
            RecoveredField::deserialize(ScalarDeserializer::from_value(ScalarValue::U128(v)))?,
            NodeTrailing::empty(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_f64<Err: de::Error>(self, v: f64) -> Result<Self::Value, Err> {
        Ok((
            RecoveredField::deserialize(ScalarDeserializer::from_value(ScalarValue::F64(v)))?,
            NodeTrailing::empty(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_char<Err: de::Error>(self, v: char) -> Result<Self::Value, Err> {
        Ok((
            RecoveredField::deserialize(ScalarDeserializer::from_value(ScalarValue::Char(v)))?,
            NodeTrailing::empty(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_str<Err: de::Error>(self, v: &str) -> Result<Self::Value, Err> {
        Ok((
            RecoveredField::deserialize(ForwardedStrDeserializer::new(v))?,
            NodeTrailing::empty(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_string<Err: de::Error>(self, v: String) -> Result<Self::Value, Err> {
        Ok((
            RecoveredField::deserialize(ForwardedStringDeserializer::new(v))?,
            NodeTrailing::empty(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bytes<Err: de::Error>(self, v: &[u8]) -> Result<Self::Value, Err> {
        Ok((
            RecoveredField::deserialize(ScalarDeserializer::from_value(ScalarValue::Bytes(
                v.to_vec(),
            )))?,
            NodeTrailing::empty(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_byte_buf<Err: de::Error>(self, v: Vec<u8>) -> Result<Self::Value, Err> {
        Ok((
            RecoveredField::deserialize(ScalarDeserializer::from_value(ScalarValue::Bytes(v)))?,
            NodeTrailing::empty(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_none<Err: de::Error>(self) -> Result<Self::Value, Err> {
        Ok((
            RecoveredField::deserialize(NullDeserializer(PhantomData))?,
            NodeTrailing::empty(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_unit<Err: de::Error>(self) -> Result<Self::Value, Err> {
        Ok((
            RecoveredField::deserialize(NullDeserializer(PhantomData))?,
            NodeTrailing::empty(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
        Ok((
            RecoveredField::deserialize(ForwardedSeqDeserializer(seq))?,
            NodeTrailing::empty(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let Some(first_key) = map.next_key::<String>()? else {
            let field = RecoveredField::deserialize(PreloadedMapDeserializer {
                first_key: None,
                map,
            })?;
            return Ok((field, NodeTrailing::empty()));
        };
        let expected_field = self.field_name;
        if first_key == expected_field {
            let field = map.next_value::<RecoveredField<T, E>>()?;
            let Some(second_key) = map.next_key::<String>()? else {
                return Err(de::Error::missing_field("trailing"));
            };
            if second_key != "trailing" {
                return Err(de::Error::custom(format!(
                    "unknown field `{second_key}`, expected `{expected_field}` and `trailing`"
                )));
            }
            let trailing = map.next_value::<NodeTrailing<E>>()?;
            if let Some(extra) = map.next_key::<String>()? {
                return Err(de::Error::custom(format!(
                    "unknown field `{extra}`, expected `{expected_field}` and `trailing`"
                )));
            }
            return Ok((field, trailing));
        }
        let field = RecoveredField::deserialize(PreloadedMapDeserializer {
            first_key: Some(first_key),
            map,
        })?;
        Ok((field, NodeTrailing::empty()))
    }
}

#[invariant(true)]
struct WithFreeModifiersVisitor<T, F>(PhantomData<fn() -> (T, F)>);

impl<'de, T: Deserialize<'de>, F: Deserialize<'de>> Visitor<'de>
    for WithFreeModifiersVisitor<T, F>
{
    type Value = (T, Vec<F>);

    #[requires(true)]
    #[ensures(true)]
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a value or [value, free_modifiers...] sequence")
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bool<Err: de::Error>(self, v: bool) -> Result<Self::Value, Err> {
        Ok((
            T::deserialize(ScalarDeserializer::from_value(ScalarValue::Bool(v)))?,
            Vec::new(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_i64<Err: de::Error>(self, v: i64) -> Result<Self::Value, Err> {
        Ok((
            T::deserialize(ScalarDeserializer::from_value(ScalarValue::I64(v)))?,
            Vec::new(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_i128<Err: de::Error>(self, v: i128) -> Result<Self::Value, Err> {
        Ok((
            T::deserialize(ScalarDeserializer::from_value(ScalarValue::I128(v)))?,
            Vec::new(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_u64<Err: de::Error>(self, v: u64) -> Result<Self::Value, Err> {
        Ok((
            T::deserialize(ScalarDeserializer::from_value(ScalarValue::U64(v)))?,
            Vec::new(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_u128<Err: de::Error>(self, v: u128) -> Result<Self::Value, Err> {
        Ok((
            T::deserialize(ScalarDeserializer::from_value(ScalarValue::U128(v)))?,
            Vec::new(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_f64<Err: de::Error>(self, v: f64) -> Result<Self::Value, Err> {
        Ok((
            T::deserialize(ScalarDeserializer::from_value(ScalarValue::F64(v)))?,
            Vec::new(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_char<Err: de::Error>(self, v: char) -> Result<Self::Value, Err> {
        Ok((
            T::deserialize(ScalarDeserializer::from_value(ScalarValue::Char(v)))?,
            Vec::new(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_str<Err: de::Error>(self, v: &str) -> Result<Self::Value, Err> {
        Ok((
            T::deserialize(ForwardedStrDeserializer::new(v))?,
            Vec::new(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_string<Err: de::Error>(self, v: String) -> Result<Self::Value, Err> {
        Ok((
            T::deserialize(ForwardedStringDeserializer::new(v))?,
            Vec::new(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bytes<Err: de::Error>(self, v: &[u8]) -> Result<Self::Value, Err> {
        Ok((
            T::deserialize(ScalarDeserializer::from_value(ScalarValue::Bytes(
                v.to_vec(),
            )))?,
            Vec::new(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_byte_buf<Err: de::Error>(self, v: Vec<u8>) -> Result<Self::Value, Err> {
        Ok((
            T::deserialize(ScalarDeserializer::from_value(ScalarValue::Bytes(v)))?,
            Vec::new(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_none<Err: de::Error>(self) -> Result<Self::Value, Err> {
        Ok((T::deserialize(NullDeserializer(PhantomData))?, Vec::new()))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_unit<Err: de::Error>(self) -> Result<Self::Value, Err> {
        Ok((T::deserialize(NullDeserializer(PhantomData))?, Vec::new()))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let Some(value) = seq.next_element::<T>()? else {
            return Err(de::Error::invalid_length(0, &"at least 1 element"));
        };
        let mut modifiers = Vec::new();
        while let Some(modifier) = seq.next_element::<F>()? {
            modifiers.push(modifier);
        }
        Ok((value, modifiers))
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        let value = T::deserialize(PreloadedMapDeserializer {
            first_key: None,
            map,
        })?;
        Ok((value, Vec::new()))
    }
}

/// Streaming `MapAccess` with at most one already-read key placed back in front.
#[invariant(true)]
struct PreloadedKeyMapAccess<M> {
    first_key: Option<String>,
    map: M,
}

impl<'de, M: MapAccess<'de>> MapAccess<'de> for PreloadedKeyMapAccess<M> {
    type Error = M::Error;

    #[requires(true)]
    #[ensures(true)]
    fn next_key_seed<K>(&mut self, seed: K) -> Result<Option<K::Value>, Self::Error>
    where
        K: DeserializeSeed<'de>,
    {
        if let Some(key) = self.first_key.take() {
            let key_de: de::value::StringDeserializer<Self::Error> = key.into_deserializer();
            seed.deserialize(key_de).map(Some)
        } else {
            self.map.next_key_seed(seed)
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn next_value_seed<V>(&mut self, seed: V) -> Result<V::Value, Self::Error>
    where
        V: DeserializeSeed<'de>,
    {
        self.map.next_value_seed(seed)
    }

    #[requires(true)]
    #[ensures(true)]
    fn size_hint(&self) -> Option<usize> {
        self.map
            .size_hint()
            .map(|rem| rem + usize::from(self.first_key.is_some()))
    }
}

/// Streaming map `Deserializer` that handles `Option` (`visit_some`), newtype
/// structs (`visit_newtype_struct`), and externally tagged enums (`visit_enum`).
#[invariant(true)]
struct PreloadedMapDeserializer<M> {
    first_key: Option<String>,
    map: M,
}

impl<'de, M: MapAccess<'de>> Deserializer<'de> for PreloadedMapDeserializer<M> {
    type Error = M::Error;

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_map(PreloadedKeyMapAccess {
            first_key: self.first_key,
            map: self.map,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_some(self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_newtype_struct(self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_enum(MapAccessDeserializer::new(PreloadedKeyMapAccess {
            first_key: self.first_key,
            map: self.map,
        }))
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf unit unit_struct seq tuple tuple_struct map struct
        identifier ignored_any
    }
}

/// Streaming sequence `Deserializer` that handles `Option` and newtype structs.
#[invariant(true)]
struct ForwardedSeqDeserializer<S>(S);

impl<'de, S: SeqAccess<'de>> Deserializer<'de> for ForwardedSeqDeserializer<S> {
    type Error = S::Error;

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        SeqAccessDeserializer::new(self.0).deserialize_any(visitor)
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_some(self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_newtype_struct(self)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf unit unit_struct seq tuple tuple_struct map struct enum
        identifier ignored_any
    }
}

#[invariant(true)]
struct ForwardedStrDeserializer<'a, E> {
    text: &'a str,
    marker: PhantomData<fn() -> E>,
}

impl<'a, E> ForwardedStrDeserializer<'a, E> {
    #[requires(true)]
    #[ensures(ret.text == text)]
    fn new(text: &'a str) -> Self {
        Self {
            text,
            marker: PhantomData,
        }
    }
}

impl<'de, E: de::Error> Deserializer<'de> for ForwardedStrDeserializer<'_, E> {
    type Error = E;

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_str(self.text)
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_some(self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_newtype_struct(self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_enum(StrDeserializer::<E>::new(self.text))
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf unit unit_struct seq tuple tuple_struct map struct
        identifier ignored_any
    }
}

#[invariant(true)]
struct ForwardedStringDeserializer<E> {
    text: String,
    marker: PhantomData<fn() -> E>,
}

impl<E> ForwardedStringDeserializer<E> {
    #[requires(true)]
    #[ensures(true)]
    fn new(text: String) -> Self {
        Self {
            text,
            marker: PhantomData,
        }
    }
}

impl<'de, E: de::Error> Deserializer<'de> for ForwardedStringDeserializer<E> {
    type Error = E;

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_string(self.text)
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_some(self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_newtype_struct(self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        let de: de::value::StringDeserializer<E> = self.text.into_deserializer();
        visitor.visit_enum(de)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf unit unit_struct seq tuple tuple_struct map struct
        identifier ignored_any
    }
}

#[invariant(true)]
struct NullDeserializer<E>(PhantomData<fn() -> E>);

impl<'de, E: de::Error> Deserializer<'de> for NullDeserializer<E> {
    type Error = E;

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_unit()
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_none()
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_newtype_struct(self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        let _ = IgnoredAny;
        visitor.visit_unit()
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf unit unit_struct seq tuple tuple_struct map struct enum
        identifier
    }
}

#[invariant(true)]
struct ScalarDeserializer<E> {
    value: ScalarValue,
    marker: PhantomData<fn() -> E>,
}

#[invariant(::Bool(_) => true)]
#[invariant(::I64(_) => true)]
#[invariant(::I128(_) => true)]
#[invariant(::U64(_) => true)]
#[invariant(::U128(_) => true)]
#[invariant(::F64(_) => true)]
#[invariant(::Char(_) => true)]
#[invariant(::Bytes(_) => true)]
enum ScalarValue {
    Bool(bool),
    I64(i64),
    I128(i128),
    U64(u64),
    U128(u128),
    F64(f64),
    Char(char),
    Bytes(Vec<u8>),
}

impl<E> ScalarDeserializer<E> {
    #[requires(true)]
    #[ensures(true)]
    fn from_value(value: ScalarValue) -> Self {
        Self {
            value,
            marker: PhantomData,
        }
    }
}

impl<'de, E: de::Error> Deserializer<'de> for ScalarDeserializer<E> {
    type Error = E;

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.value {
            ScalarValue::Bool(v) => visitor.visit_bool(v),
            ScalarValue::I64(v) => visitor.visit_i64(v),
            ScalarValue::I128(v) => visitor.visit_i128(v),
            ScalarValue::U64(v) => visitor.visit_u64(v),
            ScalarValue::U128(v) => visitor.visit_u128(v),
            ScalarValue::F64(v) => visitor.visit_f64(v),
            ScalarValue::Char(v) => visitor.visit_char(v),
            ScalarValue::Bytes(v) => visitor.visit_byte_buf(v),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_some(self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_newtype_struct(self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        self.deserialize_any(visitor)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf unit unit_struct seq tuple tuple_struct map struct
        identifier ignored_any
    }
}
