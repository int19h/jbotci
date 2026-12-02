//! Generic ordered tree traversal support.
//!
//! `tree_model!` generates two traversal APIs for each model. `TreeNode` plus
//! [`TreeVisitor`] provides a flat in-order event stream with node, field,
//! sequence, chain, atom, and recovery events; use it for indexing, span
//! collection, rendering, and other scans that do not need grammar-directed
//! control flow. The macro also generates a model-specific recursive
//! `TreeWalker<'tree>` trait and `walk` module in the expanded model. That
//! walker follows the same child order as `TreeNode::visit_in_order`, but its
//! default-descent methods can be overridden and can call the public `walk::*`
//! free functions before, after, or between pass-specific logic.

extern crate self as jbotci_tree;

use std::{fmt, sync::Arc};

#[allow(unused_imports)]
use bityzba::{contract_trait, data, ensures, invariant, new, requires};
use serde::{Deserialize, Serialize};
use vec1::Vec1;

pub use jbotci_tree_macros::tree_model;
#[doc(hidden)]
pub mod node_drop;
#[doc(hidden)]
pub mod serde_support;
pub mod view;

#[doc(hidden)]
pub use serde_support::{GuardedContent, GuardedContentDeserializer, GuardedIgnoredAny};
pub use serde_support::{
    GuardedJsonValue, deserialize_json_slice, deserialize_json_str, deserialize_json_value_ref,
    drop_json_value,
};

/// Red zone for one recursive tree edge in debug builds (see [`with_tree_stack`]).
///
/// Reproducible AArch64 debug measurement on `cargo test --no-run -p jbotci-gentufa --lib`:
/// - `objdump -d` on `generated_model::recovered::SumtiBaseSyntax::try_into_valid_boxed_at_path::{closure#0}`
///   shows a `17,648`-byte frame (`32 + 4 * 4096 + 1232`); adding `576` bytes in
///   `Recovered::try_into_valid_boxed_with` and `368` bytes in the next node's prologue before
///   its `stacker::remaining_stack()` call yields an `18,592`-byte single-edge span (> `16 KiB`).
/// - `gdb` on `tests::deep_blocks_layout_and_svg_survive_2_mib_stack` (`mi klama` + nested
///   `lo nu mi klama`) measures `3,024` bytes from `TextSyntax::visit_in_order`
///   (`with_tree_stack_unit`) through `GeneratedSyntaxIndexBuilder::enter_node`, `HashMap::insert`,
///   and `NodeRef::identity` (`48` bytes).
///
/// `128 KiB` gives >6x headroom over the `18.6 KiB` single-edge span for leaf helpers, allocator
/// calls, hash rehashes, and contracts, and is verified by the 2 MiB debug test suites.
#[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
const TREE_STACK_RED_ZONE: usize = 128 * 1024;

/// Red zone for one recursive tree edge in release builds (see [`with_tree_stack`]).
///
/// Matches `serde_stacker` and the syntax parser's release red zone (`64 KiB`), and is verified
/// by the 2 MiB release and `expensive_contracts` test suites.
#[cfg(all(not(debug_assertions), not(target_arch = "wasm32")))]
const TREE_STACK_RED_ZONE: usize = 64 * 1024;

/// Fresh stack size allocated when a recursive tree edge hits [`TREE_STACK_RED_ZONE`].
#[cfg(not(target_arch = "wasm32"))]
const TREE_STACK_SIZE: usize = 1024 * 1024;

#[cfg(not(target_arch = "wasm32"))]
#[cold]
#[inline(never)]
#[requires(true)]
#[ensures(true)]
fn grow_tree_stack(callback: &mut dyn FnMut()) {
    stacker::grow(TREE_STACK_SIZE, callback);
}

#[cfg(not(target_arch = "wasm32"))]
#[cold]
#[inline(never)]
#[requires(true)]
#[ensures(true)]
#[allow(unreachable_code)]
fn missing_tree_stack_result() -> ! {
    unreachable!("tree stack helper runs callback once")
}

/// Run one tree step on a stack that can hold the next frame.
///
/// On native targets, `with_tree_stack` runs `body` on the current stack while
/// at least [`TREE_STACK_RED_ZONE`] bytes remain (`128 KiB` in debug builds,
/// `64 KiB` in release builds), and otherwise grows into a fresh `1 MiB`
/// auxiliary stack segment via `stacker::grow`. On `wasm32`, no auxiliary stack
/// exists, so `body` runs directly on the host stack.
#[cfg(not(target_arch = "wasm32"))]
#[inline(always)]
#[requires(true)]
#[ensures(true)]
pub fn with_tree_stack<R>(body: impl FnOnce() -> R) -> R {
    if matches!(stacker::remaining_stack(), Some(remaining) if remaining >= TREE_STACK_RED_ZONE) {
        return body();
    }
    let mut body = Some(body);
    let mut result = None;
    grow_tree_stack(&mut || {
        if let Some(body) = body.take() {
            result = Some(body());
        }
    });
    match result {
        Some(value) => value,
        None => missing_tree_stack_result(),
    }
}

/// Run one tree step on the host stack (`wasm32` has no auxiliary stack).
#[cfg(target_arch = "wasm32")]
#[inline(always)]
#[requires(true)]
#[ensures(true)]
pub fn with_tree_stack<R>(body: impl FnOnce() -> R) -> R {
    body()
}

/// Run one unit-returning tree step on a stack that can hold the next frame.
///
/// Passes `body` directly as `&mut dyn FnMut()` on the cold growth path so
/// unit traversals avoid monomorphizing `Option` storage and an adapter closure.
#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
#[inline(always)]
#[requires(true)]
#[ensures(true)]
pub fn with_tree_stack_unit(mut body: impl FnMut()) {
    if matches!(stacker::remaining_stack(), Some(remaining) if remaining >= TREE_STACK_RED_ZONE) {
        body();
    } else {
        grow_tree_stack(&mut body);
    }
}

#[cfg(target_arch = "wasm32")]
#[doc(hidden)]
#[inline(always)]
#[requires(true)]
#[ensures(true)]
pub fn with_tree_stack_unit(mut body: impl FnMut()) {
    body();
}

#[invariant(true)]
#[derive(Deserialize)]
pub struct Chain<E, Links> {
    pub first: E,
    pub links: Links,
}

impl<E: Serialize, Links: Serialize> Serialize for Chain<E, Links> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        with_tree_stack(|| {
            let mut state = serializer.serialize_struct("Chain", 2)?;
            state.serialize_field("first", &self.first)?;
            state.serialize_field("links", &self.links)?;
            state.end()
        })
    }
}

impl<E: Clone, Links: Clone> Clone for Chain<E, Links> {
    #[requires(true)]
    #[ensures(true)]
    fn clone(&self) -> Self {
        with_tree_stack(|| Self {
            first: self.first.clone(),
            links: self.links.clone(),
        })
    }
}

impl<E: PartialEq, Links: PartialEq> PartialEq for Chain<E, Links> {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        with_tree_stack(|| self.first == other.first && self.links == other.links)
    }
}

impl<E: Eq, Links: Eq> Eq for Chain<E, Links> {}

impl<E: fmt::Debug, Links: fmt::Debug> fmt::Debug for Chain<E, Links> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        with_tree_stack(|| {
            formatter
                .debug_struct("Chain")
                .field("first", &self.first)
                .field("links", &self.links)
                .finish()
        })
    }
}

impl<E, Links> Chain<E, Links> {
    #[requires(true)]
    #[ensures(true)]
    pub fn new(first: E, links: Links) -> Self {
        Self { first, links }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecoveryItemKind {
    Missing,
    Invalid,
}

#[contract_trait]
pub trait RecoveredFieldState {
    #[requires(true)]
    #[ensures(true)]
    fn recovery_error_slots(&self) -> usize;

    #[requires(true)]
    #[ensures(true)]
    fn missing_error_slots(&self) -> usize {
        0
    }

    #[requires(true)]
    #[ensures(ret == self.recovery_error_slots().saturating_sub(self.missing_error_slots()))]
    fn invalid_error_slots(&self) -> usize {
        self.recovery_error_slots()
            .saturating_sub(self.missing_error_slots())
    }

    #[requires(true)]
    #[ensures(ret == self.missing_error_slots())]
    fn unconsumed_missing_error_slots(&self) -> usize {
        self.missing_error_slots()
    }

    #[requires(true)]
    #[ensures(ret == (self.recovery_error_slots() > 0 && self.recovery_error_slots() == self.missing_error_slots()))]
    fn is_unconsumed_missing_error(&self) -> bool {
        let error_slots = self.recovery_error_slots();
        error_slots > 0 && error_slots == self.missing_error_slots()
    }
}

#[contract_trait]
pub trait RecoveryItemState {
    #[requires(true)]
    #[ensures(true)]
    fn recovery_item_kind(&self) -> RecoveryItemKind;

    #[requires(true)]
    #[ensures(true)]
    fn visit_source_spans(&self, _visitor: &mut dyn FnMut(&jbotci_source::SourceSpan)) {}

    #[requires(true)]
    #[ensures(true)]
    fn recovery_error_index(&self) -> Option<usize> {
        None
    }

    #[requires(true)]
    #[ensures(ret == (self.recovery_item_kind() == RecoveryItemKind::Missing))]
    fn is_unconsumed_missing_error(&self) -> bool {
        self.recovery_item_kind() == RecoveryItemKind::Missing
    }
}

/// Rendering state for collapsing redundant missing-field recovery markers.
///
/// Generated recovered models retain every recovery slot. Projections use this
/// state to suppress only adjacent, zero-width missing markers that identify
/// the same diagnostic at the same source position.
#[invariant(true, "every optional marker position is valid projection state")]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecoveryProjection {
    previous_missing_marker: Option<MissingRecoveryMarker>,
}

#[invariant(true, "all source positions and diagnostic indices are valid keys")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MissingRecoveryMarker {
    byte_position: usize,
    char_position: usize,
    error_index: usize,
}

impl RecoveryProjection {
    /// Starts a new run after projecting a non-recovery item.
    #[requires(true)]
    #[ensures(self.previous_missing_marker.is_none())]
    pub fn separate(&mut self) {
        self.previous_missing_marker = None;
    }

    /// Returns whether a recovery item should be included in the projection.
    #[requires(true)]
    #[ensures(zero_width_missing_marker(item).is_none() -> ret)]
    #[ensures(!ret -> self.previous_missing_marker == zero_width_missing_marker(item))]
    pub fn include(&mut self, item: &impl RecoveryItemState) -> bool {
        let marker = zero_width_missing_marker(item);
        let include = marker.is_none() || marker != self.previous_missing_marker;
        self.previous_missing_marker = marker;
        include
    }
}

#[requires(true)]
#[ensures(ret.is_some() -> item.recovery_item_kind() == RecoveryItemKind::Missing)]
fn zero_width_missing_marker(item: &impl RecoveryItemState) -> Option<MissingRecoveryMarker> {
    if item.recovery_item_kind() != RecoveryItemKind::Missing {
        return None;
    }
    let error_index = item.recovery_error_index()?;
    let mut position = None;
    let mut valid = true;
    item.visit_source_spans(&mut |span| {
        if !span.is_empty() {
            valid = false;
            return;
        }
        let current = (span.byte_start, span.char_start);
        if position.is_some_and(|position| position != current) {
            valid = false;
        } else {
            position = Some(current);
        }
    });
    let (byte_position, char_position) = position.filter(|_| valid)?;
    Some(MissingRecoveryMarker {
        byte_position,
        char_position,
        error_index,
    })
}

/// Zero-sized token that prevents constructing [`Recovered::Released`] outside
/// `jbotci_tree`'s drop queue.
#[doc(hidden)]
#[invariant(true)]
#[derive(Debug)]
pub struct ReleasedSlot {
    _private: (),
}

impl ReleasedSlot {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) const fn new() -> Self {
        Self { _private: () }
    }
}

#[invariant(true)]
#[invariant(::Valid(_) => true)]
#[invariant(::Error(_) => true)]
#[invariant(::Prefix(_) => true)]
#[invariant(::Released(_) => true)]
pub enum Recovered<T, E> {
    Valid(Box<T>),
    Error(E),
    Prefix(RecoveredPrefix<T, E>),
    /// Drop-time stand-in left in a slot after the drop queue takes the node.
    #[doc(hidden)]
    Released(ReleasedSlot),
}

impl<T: Serialize, E: Serialize> Serialize for Recovered<T, E> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        with_tree_stack(|| match self {
            Self::Valid(value) => {
                let mut state = serializer.serialize_struct("Recovered", 2)?;
                state.serialize_field("kind", "valid")?;
                state.serialize_field("value", value.as_ref())?;
                state.end()
            }
            Self::Error(error) => {
                let mut state = serializer.serialize_struct("Recovered", 2)?;
                state.serialize_field("kind", "error")?;
                state.serialize_field("value", error)?;
                state.end()
            }
            Self::Prefix(prefix) => {
                let mut state = serializer.serialize_struct("Recovered", 2)?;
                state.serialize_field("kind", "prefix")?;
                state.serialize_field("value", prefix)?;
                state.end()
            }
            Self::Released(_) => Err(serde::ser::Error::custom(
                "the enum variant Recovered::Released cannot be serialized",
            )),
        })
    }
}

impl<'de, T: Deserialize<'de>, E: Deserialize<'de>> Deserialize<'de> for Recovered<T, E> {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        const FIELDS: &[&str] = &["kind", "value"];

        #[invariant(true)]
        #[invariant(::Valid => true)]
        #[invariant(::Error => true)]
        #[invariant(::Prefix => true)]
        #[derive(Clone, Copy, Deserialize)]
        #[serde(rename_all = "kebab-case")]
        enum RecoveredKind {
            Valid,
            Error,
            Prefix,
        }

        #[invariant(true)]
        struct RecoveredVisitor<T, E>(std::marker::PhantomData<fn() -> Recovered<T, E>>);

        impl<'de, T: Deserialize<'de>, E: Deserialize<'de>> serde::de::Visitor<'de>
            for RecoveredVisitor<T, E>
        {
            type Value = Recovered<T, E>;

            #[requires(true)]
            #[ensures(true)]
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a tagged Recovered object")
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Self::Value, A::Error> {
                let kind: RecoveredKind = seq
                    .next_element()?
                    .ok_or_else(|| serde::de::Error::invalid_length(0, &self))?;
                match kind {
                    RecoveredKind::Valid => {
                        Ok(Recovered::Valid(seq.next_element()?.ok_or_else(|| {
                            serde::de::Error::invalid_length(1, &self)
                        })?))
                    }
                    RecoveredKind::Error => {
                        Ok(Recovered::Error(seq.next_element()?.ok_or_else(|| {
                            serde::de::Error::invalid_length(1, &self)
                        })?))
                    }
                    RecoveredKind::Prefix => {
                        Ok(Recovered::Prefix(seq.next_element()?.ok_or_else(|| {
                            serde::de::Error::invalid_length(1, &self)
                        })?))
                    }
                }
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut kind: Option<RecoveredKind> = None;
                let mut decoded: Option<Recovered<T, E>> = None;
                let mut buffered: Option<GuardedContent> = None;

                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "kind" => {
                            if kind.is_some() {
                                return Err(serde::de::Error::duplicate_field("kind"));
                            }
                            let parsed_kind: RecoveredKind = map.next_value()?;
                            kind = Some(parsed_kind);
                            if let Some(raw_value) = buffered.take() {
                                let de = GuardedContentDeserializer::new(raw_value);
                                decoded = Some(match parsed_kind {
                                    RecoveredKind::Valid => {
                                        Recovered::Valid(Box::<T>::deserialize(de)?)
                                    }
                                    RecoveredKind::Error => Recovered::Error(E::deserialize(de)?),
                                    RecoveredKind::Prefix => {
                                        Recovered::Prefix(RecoveredPrefix::<T, E>::deserialize(de)?)
                                    }
                                });
                            }
                        }
                        "value" => {
                            if decoded.is_some() || buffered.is_some() {
                                return Err(serde::de::Error::duplicate_field("value"));
                            }
                            if let Some(parsed_kind) = kind {
                                decoded = Some(match parsed_kind {
                                    RecoveredKind::Valid => Recovered::Valid(map.next_value()?),
                                    RecoveredKind::Error => Recovered::Error(map.next_value()?),
                                    RecoveredKind::Prefix => Recovered::Prefix(map.next_value()?),
                                });
                            } else {
                                buffered = Some(map.next_value()?);
                            }
                        }
                        _ => {
                            let _ = map.next_value::<GuardedIgnoredAny>()?;
                        }
                    }
                }

                if kind.is_none() {
                    return Err(serde::de::Error::missing_field("kind"));
                }
                decoded.ok_or_else(|| serde::de::Error::missing_field("value"))
            }
        }

        with_tree_stack(|| {
            deserializer.deserialize_struct(
                "Recovered",
                FIELDS,
                RecoveredVisitor(std::marker::PhantomData),
            )
        })
    }
}

impl<T: Clone, E: Clone> Clone for Recovered<T, E> {
    #[requires(true)]
    #[ensures(true)]
    fn clone(&self) -> Self {
        with_tree_stack(|| match self {
            Self::Valid(value) => Self::Valid(value.clone()),
            Self::Error(error) => Self::Error(error.clone()),
            Self::Prefix(prefix) => Self::Prefix(prefix.clone()),
            Self::Released(_) => unreachable!("released recovery slot is drop-only"),
        })
    }
}

impl<T: PartialEq, E: PartialEq> PartialEq for Recovered<T, E> {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        with_tree_stack(|| match (self, other) {
            (Self::Valid(left), Self::Valid(right)) => left == right,
            (Self::Error(left), Self::Error(right)) => left == right,
            (Self::Prefix(left), Self::Prefix(right)) => left == right,
            (Self::Released(_), _) | (_, Self::Released(_)) => {
                unreachable!("released recovery slot is drop-only")
            }
            _ => false,
        })
    }
}

impl<T: Eq, E: Eq> Eq for Recovered<T, E> {}

impl<T: fmt::Debug, E: fmt::Debug> fmt::Debug for Recovered<T, E> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The label is the variant name alone. Derived Debug prints it that way,
        // and recovered-syntax fixture snapshots compare this text.
        with_tree_stack(|| match self {
            Self::Valid(value) => formatter.debug_tuple("Valid").field(value).finish(),
            Self::Error(error) => formatter.debug_tuple("Error").field(error).finish(),
            Self::Prefix(prefix) => formatter.debug_tuple("Prefix").field(prefix).finish(),
            Self::Released(_) => formatter.write_str("Released"),
        })
    }
}

/// A recovered value parsed after one or more prefix recovery items.
///
/// The non-empty error-list invariant is encoded by `Vec1`.
#[invariant(true)]
#[derive(Deserialize)]
pub struct RecoveredPrefix<T, E> {
    pub errors: Vec1<E>,
    pub value: Box<T>,
}

impl<T: Serialize, E: Serialize> Serialize for RecoveredPrefix<T, E> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        with_tree_stack(|| {
            let mut state = serializer.serialize_struct("RecoveredPrefix", 2)?;
            state.serialize_field("errors", &self.errors)?;
            state.serialize_field("value", &self.value)?;
            state.end()
        })
    }
}

impl<T: Clone, E: Clone> Clone for RecoveredPrefix<T, E> {
    #[requires(true)]
    #[ensures(true)]
    fn clone(&self) -> Self {
        with_tree_stack(|| Self {
            errors: self.errors.clone(),
            value: self.value.clone(),
        })
    }
}

impl<T: PartialEq, E: PartialEq> PartialEq for RecoveredPrefix<T, E> {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        with_tree_stack(|| self.errors == other.errors && self.value == other.value)
    }
}

impl<T: Eq, E: Eq> Eq for RecoveredPrefix<T, E> {}

impl<T: fmt::Debug, E: fmt::Debug> fmt::Debug for RecoveredPrefix<T, E> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        with_tree_stack(|| {
            formatter
                .debug_struct("RecoveredPrefix")
                .field("errors", &self.errors)
                .field("value", &self.value)
                .finish()
        })
    }
}

#[contract_trait]
impl<T, E> RecoveredFieldState for Recovered<T, E>
where
    T: RecoveredFieldState,
    E: RecoveryItemState,
{
    #[requires(true)]
    #[ensures(true)]
    fn recovery_error_slots(&self) -> usize {
        with_tree_stack(|| match self {
            Self::Valid(value) => value.recovery_error_slots(),
            Self::Error(_) => 1,
            Self::Prefix(prefix) => prefix.errors.len() + prefix.value.recovery_error_slots(),
            Self::Released(_) => unreachable!("released recovery slot is drop-only"),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn missing_error_slots(&self) -> usize {
        with_tree_stack(|| match self {
            Self::Valid(value) => value.missing_error_slots(),
            Self::Error(item) => {
                usize::from(item.recovery_item_kind() == RecoveryItemKind::Missing)
            }
            Self::Prefix(prefix) => {
                prefix
                    .errors
                    .iter()
                    .filter(|item| item.recovery_item_kind() == RecoveryItemKind::Missing)
                    .count()
                    + prefix.value.missing_error_slots()
            }
            Self::Released(_) => unreachable!("released recovery slot is drop-only"),
        })
    }
}

#[contract_trait]
impl<T> RecoveredFieldState for Box<T>
where
    T: RecoveredFieldState,
{
    #[requires(true)]
    #[ensures(true)]
    fn recovery_error_slots(&self) -> usize {
        with_tree_stack(|| self.as_ref().recovery_error_slots())
    }

    // The body is the child count.
    // A postcondition that calls the same method repeats the child at every box.
    #[requires(true)]
    #[ensures(true)]
    fn missing_error_slots(&self) -> usize {
        with_tree_stack(|| self.as_ref().missing_error_slots())
    }
}

#[contract_trait]
impl<T> RecoveredFieldState for Arc<T>
where
    T: RecoveredFieldState,
{
    #[requires(true)]
    #[ensures(true)]
    fn recovery_error_slots(&self) -> usize {
        with_tree_stack(|| self.as_ref().recovery_error_slots())
    }

    // The body is the child count.
    // A postcondition that calls the same method repeats the child at every arc.
    #[requires(true)]
    #[ensures(true)]
    fn missing_error_slots(&self) -> usize {
        with_tree_stack(|| self.as_ref().missing_error_slots())
    }
}

#[contract_trait]
impl<T> RecoveredFieldState for Option<T>
where
    T: RecoveredFieldState,
{
    #[requires(true)]
    #[ensures(true)]
    fn recovery_error_slots(&self) -> usize {
        with_tree_stack(|| {
            self.as_ref()
                .map_or(0, RecoveredFieldState::recovery_error_slots)
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn missing_error_slots(&self) -> usize {
        with_tree_stack(|| {
            self.as_ref()
                .map_or(0, RecoveredFieldState::missing_error_slots)
        })
    }
}

#[contract_trait]
impl<T> RecoveredFieldState for Vec<T>
where
    T: RecoveredFieldState,
{
    #[requires(true)]
    #[ensures(true)]
    fn recovery_error_slots(&self) -> usize {
        self.iter()
            .map(RecoveredFieldState::recovery_error_slots)
            .sum()
    }

    #[requires(true)]
    #[ensures(true)]
    fn missing_error_slots(&self) -> usize {
        self.iter()
            .map(RecoveredFieldState::missing_error_slots)
            .sum()
    }
}

#[contract_trait]
impl<A> RecoveredFieldState for smallvec::SmallVec<A>
where
    A: smallvec::Array,
    A::Item: RecoveredFieldState,
{
    #[requires(true)]
    #[ensures(true)]
    fn recovery_error_slots(&self) -> usize {
        self.iter()
            .map(RecoveredFieldState::recovery_error_slots)
            .sum()
    }

    #[requires(true)]
    #[ensures(true)]
    fn missing_error_slots(&self) -> usize {
        self.iter()
            .map(RecoveredFieldState::missing_error_slots)
            .sum()
    }
}

#[contract_trait]
impl<A> RecoveredFieldState for vec1::smallvec_v1::SmallVec1<A>
where
    A: smallvec::Array,
    A::Item: RecoveredFieldState,
{
    #[requires(true)]
    #[ensures(true)]
    fn recovery_error_slots(&self) -> usize {
        self.iter()
            .map(RecoveredFieldState::recovery_error_slots)
            .sum()
    }

    #[requires(true)]
    #[ensures(true)]
    fn missing_error_slots(&self) -> usize {
        self.iter()
            .map(RecoveredFieldState::missing_error_slots)
            .sum()
    }
}

#[contract_trait]
impl<T> RecoveredFieldState for Vec1<T>
where
    T: RecoveredFieldState,
{
    #[requires(true)]
    #[ensures(true)]
    fn recovery_error_slots(&self) -> usize {
        self.iter()
            .map(RecoveredFieldState::recovery_error_slots)
            .sum()
    }

    #[requires(true)]
    #[ensures(true)]
    fn missing_error_slots(&self) -> usize {
        self.iter()
            .map(RecoveredFieldState::missing_error_slots)
            .sum()
    }
}

#[contract_trait]
impl<E, Links> RecoveredFieldState for Chain<E, Links>
where
    E: RecoveredFieldState,
    Links: RecoveredFieldState,
{
    #[requires(true)]
    #[ensures(true)]
    fn recovery_error_slots(&self) -> usize {
        with_tree_stack(|| self.first.recovery_error_slots() + self.links.recovery_error_slots())
    }

    #[requires(true)]
    #[ensures(true)]
    fn missing_error_slots(&self) -> usize {
        with_tree_stack(|| self.first.missing_error_slots() + self.links.missing_error_slots())
    }
}

#[contract_trait]
impl RecoveredFieldState for String {
    #[requires(true)]
    #[ensures(ret == 0)]
    fn recovery_error_slots(&self) -> usize {
        0
    }
}

#[contract_trait]
impl RecoveredFieldState for jbotci_source::SourceSpan {
    #[requires(true)]
    #[ensures(ret == 0)]
    fn recovery_error_slots(&self) -> usize {
        0
    }
}

#[contract_trait]
impl RecoveredFieldState for () {
    #[requires(true)]
    #[ensures(ret == 0)]
    fn recovery_error_slots(&self) -> usize {
        0
    }
}

macro_rules! impl_recovered_field_state_for_tuple {
    ($($name:ident $index:tt),+) => {
        #[contract_trait]
        impl<$($name),+> RecoveredFieldState for ($($name,)+)
        where
            $($name: RecoveredFieldState),+
        {
            #[requires(true)]
            #[ensures(true)]
            fn recovery_error_slots(&self) -> usize {
                with_tree_stack(|| 0usize $(+ self.$index.recovery_error_slots())+)
            }

            #[requires(true)]
            #[ensures(true)]
            fn missing_error_slots(&self) -> usize {
                with_tree_stack(|| 0usize $(+ self.$index.missing_error_slots())+)
            }
        }
    };
}

impl_recovered_field_state_for_tuple!(A 0);
impl_recovered_field_state_for_tuple!(A 0, B 1);
impl_recovered_field_state_for_tuple!(A 0, B 1, C 2);
impl_recovered_field_state_for_tuple!(A 0, B 1, C 2, D 3);
impl_recovered_field_state_for_tuple!(A 0, B 1, C 2, D 3, E 4);
impl_recovered_field_state_for_tuple!(A 0, B 1, C 2, D 3, E 4, F 5);
impl_recovered_field_state_for_tuple!(A 0, B 1, C 2, D 3, E 4, F 5, G 6);
impl_recovered_field_state_for_tuple!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7);

#[contract_trait]
impl RecoveryItemState for () {
    #[requires(true)]
    #[ensures(ret == RecoveryItemKind::Invalid)]
    fn recovery_item_kind(&self) -> RecoveryItemKind {
        RecoveryItemKind::Invalid
    }
}

impl<T, E> Recovered<T, E> {
    #[requires(true)]
    #[ensures(matches!(ret, Self::Valid(_)))]
    pub fn valid(value: T) -> Self {
        Self::Valid(Box::new(value))
    }

    #[requires(true)]
    #[ensures(matches!(ret, Self::Valid(_)))]
    pub fn valid_boxed(value: Box<T>) -> Self {
        Self::Valid(value)
    }

    #[requires(true)]
    #[ensures(matches!(ret, Self::Error(_)))]
    pub fn error(item: E) -> Self {
        Self::Error(item)
    }

    #[requires(!errors.is_empty())]
    #[ensures(matches!(ret, Self::Prefix(_)))]
    pub fn prefix(errors: Vec<E>, value: T) -> Self {
        let errors =
            Vec1::try_from_vec(errors).expect("precondition guarantees non-empty error list");
        Self::Prefix(RecoveredPrefix {
            errors,
            value: Box::new(value),
        })
    }

    #[requires(!errors.is_empty())]
    #[ensures(matches!(ret, Self::Prefix(_)))]
    pub fn prefix_boxed(errors: Vec<E>, value: Box<T>) -> Self {
        let errors =
            Vec1::try_from_vec(errors).expect("precondition guarantees non-empty error list");
        Self::Prefix(RecoveredPrefix { errors, value })
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn try_into_valid_with<V>(
        self,
        path: &mut TreePath,
        convert: impl FnOnce(T, &mut TreePath) -> Result<V, RecoveryError<E>>,
    ) -> Result<V, RecoveryError<E>> {
        match self {
            Self::Valid(value) => convert(*value, path),
            Self::Error(item) => Err(RecoveryError::new(path.clone(), item)),
            Self::Prefix(prefix) => {
                let mut errors = prefix.errors.into_vec();
                Err(RecoveryError::new(path.clone(), errors.remove(0)))
            }
            Self::Released(_) => unreachable!("released recovery slot is drop-only"),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn try_into_valid_boxed_with<V>(
        self,
        path: &mut TreePath,
        convert: impl FnOnce(Box<T>, &mut TreePath) -> Result<V, RecoveryError<E>>,
    ) -> Result<V, RecoveryError<E>> {
        match self {
            Self::Valid(value) => convert(value, path),
            Self::Error(item) => Err(RecoveryError::new(path.clone(), item)),
            Self::Prefix(prefix) => {
                let mut errors = prefix.errors.into_vec();
                Err(RecoveryError::new(path.clone(), errors.remove(0)))
            }
            Self::Released(_) => unreachable!("released recovery slot is drop-only"),
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryError<E> {
    pub path: TreePath,
    pub item: E,
}

impl<E> RecoveryError<E> {
    #[requires(true)]
    #[ensures(ret.path == old(path.clone()))]
    pub fn new(path: TreePath, item: E) -> Self {
        Self { path, item }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn path(&self) -> &TreePath {
        &self.path
    }
}

impl<E> fmt::Display for RecoveryError<E> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "recovered tree error item at {}", self.path)
    }
}

impl<E: fmt::Debug> std::error::Error for RecoveryError<E> {}

#[invariant(true)]
#[invariant(::Field => name.as_ref().is_none_or(|name| !name.is_empty()))]
#[invariant(::SequenceIndex(_) => true)]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "kebab-case")]
pub enum TreePathStep {
    Field { name: Option<String>, index: usize },
    SequenceIndex(usize),
}

impl TreePathStep {
    #[requires(name.is_none_or(|name| !name.is_empty()))]
    #[ensures(ret.is_field(name, index))]
    pub fn field(name: Option<&str>, index: usize) -> Self {
        new!(TreePathStep::Field {
            name: name.map(ToOwned::to_owned),
            index,
        })
    }

    #[requires(true)]
    #[ensures(ret.as_sequence_index() == Some(index))]
    pub fn sequence_index(index: usize) -> Self {
        new!(TreePathStep::SequenceIndex(index))
    }

    #[requires(name.is_none_or(|name| !name.is_empty()))]
    #[ensures(true)]
    pub fn is_field(&self, name: Option<&str>, index: usize) -> bool {
        match self.as_data() {
            data!(TreePathStep::Field {
                name: field_name,
                index: field_index,
            }) => field_name.as_deref() == name && *field_index == index,
            data!(TreePathStep::SequenceIndex(_)) => false,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn as_sequence_index(&self) -> Option<usize> {
        match self.as_data() {
            data!(TreePathStep::Field { .. }) => None,
            data!(TreePathStep::SequenceIndex(index)) => Some(*index),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[invariant(true)]
pub struct TreePath {
    steps: Vec<TreePathStep>,
}

impl TreePath {
    #[requires(true)]
    #[ensures(ret.is_empty())]
    pub fn new() -> Self {
        Self { steps: Vec::new() }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn steps(&self) -> &[TreePathStep] {
        &self.steps
    }

    #[requires(true)]
    #[ensures(ret == self.steps.len())]
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    #[requires(true)]
    #[ensures(ret == self.steps.is_empty())]
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    #[requires(true)]
    #[ensures(!self.steps.is_empty())]
    pub fn push(&mut self, step: TreePathStep) {
        self.steps.push(step);
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn pop(&mut self) -> Option<TreePathStep> {
        self.steps.pop()
    }
}

impl fmt::Display for TreePath {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.steps.is_empty() {
            return formatter.write_str("<root>");
        }

        let mut wrote_field = false;
        for step in &self.steps {
            match step.as_data() {
                data!(TreePathStep::Field {
                    name: Some(name),
                    ..
                }) => {
                    if wrote_field {
                        formatter.write_str(".")?;
                    }
                    formatter.write_str(name)?;
                    wrote_field = true;
                }
                data!(TreePathStep::Field { name: None, index }) => {
                    if wrote_field {
                        formatter.write_str(".")?;
                    }
                    write!(formatter, "<field:{index}>")?;
                    wrote_field = true;
                }
                data!(TreePathStep::SequenceIndex(index)) => write!(formatter, "[{index}]")?,
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
pub struct FieldRef {
    pub name: Option<&'static str>,
    pub index: usize,
    pub primary: bool,
}

impl FieldRef {
    #[requires(name.is_none_or(|name| !name.is_empty()))]
    #[ensures(ret.name == name)]
    #[ensures(ret.index == index)]
    #[ensures(ret.primary == primary)]
    pub fn new(name: Option<&'static str>, index: usize, primary: bool) -> Self {
        Self {
            name,
            index,
            primary,
        }
    }
}

#[contract_trait]
pub trait TreeVisitor<'tree> {
    type Node: Copy;
    type Atom: Copy;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, _node: Self::Node) {}

    /// Return `false` to skip visiting the children of `node`.
    ///
    /// [`TreeNode::visit_in_order`] still calls [`Self::exit_node`] for `node`
    /// so entered node frames remain balanced.
    #[requires(true)]
    #[ensures(true)]
    fn should_descend(&mut self, _node: Self::Node) -> bool {
        true
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, _node: Self::Node) {}

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, _field: FieldRef) {}

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, _field: FieldRef) {}

    #[requires(true)]
    #[ensures(true)]
    fn visit_absent_optional_field(&mut self, _field: FieldRef) {}

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence(&mut self) {}

    #[requires(true)]
    #[ensures(true)]
    fn exit_sequence(&mut self) {}

    #[requires(true)]
    #[ensures(true)]
    fn enter_chain(&mut self) {
        self.enter_sequence();
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_chain(&mut self) {
        self.exit_sequence();
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, _atom: Self::Atom) {}

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error<E: RecoveryItemState + Serialize>(&mut self, _item: &'tree E) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashSet;
    use std::sync::Arc;

    #[allow(unused_imports)]
    use bityzba::{ensures, invariant, requires};
    use jbotci_source::SourceSpan;
    use serde_json::json;
    use smallvec::SmallVec;
    use vec1::Vec1;

    #[invariant(
        true,
        "projection probes intentionally cover valid and invalid combinations"
    )]
    #[derive(Debug, Clone, PartialEq, Eq, Serialize)]
    struct ProjectionRecoveryItem {
        kind: RecoveryItemKind,
        error_index: Option<usize>,
        span: SourceSpan,
    }

    #[contract_trait]
    impl RecoveryItemState for ProjectionRecoveryItem {
        #[requires(true)]
        #[ensures(ret == self.kind)]
        fn recovery_item_kind(&self) -> RecoveryItemKind {
            self.kind
        }

        #[requires(true)]
        #[ensures(true)]
        fn visit_source_spans(&self, visitor: &mut dyn FnMut(&SourceSpan)) {
            visitor(&self.span);
        }

        #[requires(true)]
        #[ensures(ret == self.error_index)]
        fn recovery_error_index(&self) -> Option<usize> {
            self.error_index
        }
    }

    #[requires(byte_start <= byte_end)]
    #[ensures(ret.kind == kind && ret.error_index == Some(error_index))]
    fn projection_item(
        kind: RecoveryItemKind,
        error_index: usize,
        byte_start: usize,
        byte_end: usize,
    ) -> ProjectionRecoveryItem {
        ProjectionRecoveryItem {
            kind,
            error_index: Some(error_index),
            span: SourceSpan::new(None, byte_start, byte_end, byte_start, byte_end)
                .expect("ordered test span"),
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_projection_collapses_only_equal_adjacent_missing_markers() {
        let missing_at_3 = projection_item(RecoveryItemKind::Missing, 0, 3, 3);
        let missing_at_4 = projection_item(RecoveryItemKind::Missing, 0, 4, 4);
        let other_error_at_4 = projection_item(RecoveryItemKind::Missing, 1, 4, 4);
        let skipped_at_4 = projection_item(RecoveryItemKind::Invalid, 1, 4, 5);
        let mut projection = RecoveryProjection::default();

        assert!(projection.include(&missing_at_3));
        assert!(!projection.include(&missing_at_3));
        assert!(projection.include(&missing_at_4));
        assert!(projection.include(&other_error_at_4));
        assert!(projection.include(&skipped_at_4));
        assert!(projection.include(&other_error_at_4));
        assert!(!projection.include(&other_error_at_4));
        projection.separate();
        assert!(projection.include(&other_error_at_4));
    }

    #[invariant(true)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    pub(crate) enum RecoveryTreeItem {
        Missing,
        Invalid,
    }

    #[contract_trait]
    impl RecoveryItemState for RecoveryTreeItem {
        #[requires(true)]
        #[ensures(true)]
        fn recovery_item_kind(&self) -> RecoveryItemKind {
            match self {
                RecoveryTreeItem::Missing => RecoveryItemKind::Missing,
                RecoveryTreeItem::Invalid => RecoveryItemKind::Invalid,
            }
        }
    }

    tree_model! {
        #![tree_recovered]

        pub type LeafAlias = LeafNode;
        pub type LeafList = Vec<LeafNode>;

        #[derive(Debug, Clone, PartialEq, Eq)]
        #[invariant(true, "test fixture leaf nodes accept all field values")]
        pub struct LeafNode {
            pub text: String,
        }

        #[derive(Debug, Clone, PartialEq, Eq)]
        #[invariant(true)]
        pub struct PairNode {
            pub first: LeafNode,
            #[tree_child(false)]
            pub ignored: String,
            #[tree_child(primary)]
            pub rest: Option<Box<LeafNode>>,
            pub many: Vec<LeafNode>,
            pub aliases: LeafList,
            pub alias: Option<LeafAlias>,
            pub vec1: Vec1<LeafNode>,
            pub small: SmallVec<[LeafNode; 2]>,
        }

        #[derive(Debug, Clone, PartialEq, Eq)]

        #[invariant(true)]
        #[invariant(::Tuple(_) => true)]
        #[invariant(::Named => true)]
        pub enum WrappedNode {
            Tuple(LeafNode),
            Named {
                left: LeafNode,
                #[tree_child(primary)]
                right: LeafNode,
            },
            Unit,
        }
    }

    #[derive(Debug, Default)]
    #[invariant(true)]
    struct RecordingVisitor {
        events: Vec<String>,
    }

    impl<'tree> TreeVisitor<'tree> for RecordingVisitor {
        type Node = NodeRef<'tree>;
        type Atom = AtomRef<'tree>;

        #[requires(true)]
        #[ensures(true)]
        fn enter_node(&mut self, node: Self::Node) {
            self.events
                .push(format!("enter:{}", node.constructor_name()));
        }

        #[requires(true)]
        #[ensures(true)]
        fn exit_node(&mut self, node: Self::Node) {
            self.events
                .push(format!("exit:{}", node.constructor_name()));
        }

        #[requires(true)]
        #[ensures(true)]
        fn enter_field(&mut self, field: FieldRef) {
            self.events.push(format!(
                "field:{}:{}:{}",
                field.name.unwrap_or("<tuple>"),
                field.index,
                field.primary
            ));
        }

        #[requires(true)]
        #[ensures(true)]
        fn visit_atom(&mut self, atom: Self::Atom) {
            match atom {
                AtomRef::String(text) => self.events.push(format!("atom:{text}")),
            }
        }
    }

    #[derive(Debug, Default)]
    #[invariant(true)]
    struct RecoveredRecordingVisitor {
        events: Vec<String>,
    }

    impl<'tree> TreeVisitor<'tree> for RecoveredRecordingVisitor {
        type Node = recovered::NodeRef<'tree>;
        type Atom = recovered::AtomRef<'tree>;

        #[requires(true)]
        #[ensures(true)]
        fn enter_node(&mut self, node: Self::Node) {
            self.events
                .push(format!("enter:{}", node.constructor_name()));
        }

        #[requires(true)]
        #[ensures(true)]
        fn exit_node(&mut self, node: Self::Node) {
            self.events
                .push(format!("exit:{}", node.constructor_name()));
        }

        #[requires(true)]
        #[ensures(true)]
        fn enter_field(&mut self, field: FieldRef) {
            self.events.push(format!(
                "field:{}:{}:{}",
                field.name.unwrap_or("<tuple>"),
                field.index,
                field.primary
            ));
        }

        #[requires(true)]
        #[ensures(true)]
        fn visit_atom(&mut self, atom: Self::Atom) {
            match atom {
                recovered::AtomRef::String(text) => self.events.push(format!("atom:{text}")),
            }
        }
    }

    #[requires(true)]
    #[ensures(ret.rest.is_some())]
    #[ensures(ret.many.len() == 1)]
    #[ensures(ret.aliases.len() == 1)]
    #[ensures(!ret.small.is_empty())]
    fn sample_pair_node() -> PairNode {
        PairNode {
            first: LeafNode {
                text: "first".to_owned(),
            },
            ignored: "ignored".to_owned(),
            rest: Some(Box::new(LeafNode {
                text: "rest".to_owned(),
            })),
            many: vec![LeafNode {
                text: "many".to_owned(),
            }],
            aliases: vec![LeafNode {
                text: "aliases".to_owned(),
            }],
            alias: Some(LeafNode {
                text: "alias".to_owned(),
            }),
            vec1: Vec1::new(LeafNode {
                text: "vec1".to_owned(),
            }),
            small: SmallVec::from_vec(vec![LeafNode {
                text: "small".to_owned(),
            }]),
        }
    }

    #[requires(true)]
    #[ensures(matches!(ret, recovered::Recovered::Valid(_)))]
    fn recovered_leaf(text: &str) -> recovered::Recovered<recovered::LeafNode> {
        recovered::Recovered::valid(recovered::LeafNode {
            text: recovered::Recovered::valid(text.to_owned()),
        })
    }

    #[invariant(true)]
    #[derive(Debug, Default)]
    struct NodeKindVisitor {
        nodes: Vec<(&'static str, bool)>,
    }

    impl<'tree> TreeVisitor<'tree> for NodeKindVisitor {
        type Node = NodeRef<'tree>;
        type Atom = AtomRef<'tree>;

        #[requires(true)]
        #[ensures(true)]
        fn enter_node(&mut self, node: Self::Node) {
            self.nodes
                .push((node.constructor_name(), node.is_variant()));
        }
    }

    #[invariant(events.borrow().iter().all(|event| !event.is_empty()))]
    #[derive(Debug, Default)]
    struct RecordingWalker {
        events: RefCell<Vec<String>>,
    }

    impl<'tree> TreeWalker<'tree> for RecordingWalker {
        #[requires(true)]
        #[ensures(true)]
        fn walk_pair_node(&mut self, node: &'tree PairNode) {
            self.events.borrow_mut().push("pair:before".to_owned());
            walk::pair_node(self, node);
            self.events.borrow_mut().push("pair:after".to_owned());
        }

        #[requires(true)]
        #[ensures(true)]
        fn walk_leaf_node(&mut self, node: &'tree LeafNode) {
            self.events.borrow_mut().push(format!("leaf:{}", node.text));
            walk::leaf_node(self, node);
        }

        #[requires(true)]
        #[ensures(true)]
        fn walk_wrapped_node_named(&mut self, _left: &'tree LeafNode, _right: &'tree LeafNode) {
            self.events.borrow_mut().push("named:cutoff".to_owned());
        }

        #[requires(true)]
        #[ensures(true)]
        fn walk_atom(&mut self, atom: AtomRef<'tree>) {
            match atom {
                AtomRef::String(text) => self.events.borrow_mut().push(format!("atom:{text}")),
            }
        }
    }

    #[invariant(events.borrow().iter().all(|event| !event.is_empty()))]
    #[derive(Debug, Default)]
    struct RecoveredRecordingWalker {
        events: RefCell<Vec<String>>,
    }

    impl<'tree> recovered::TreeWalker<'tree> for RecoveredRecordingWalker {
        #[requires(true)]
        #[ensures(true)]
        fn walk_recovered_error(&mut self, item: &'tree RecoveryTreeItem) {
            self.events.borrow_mut().push(format!("error:{item:?}"));
        }

        #[requires(true)]
        #[ensures(true)]
        fn walk_leaf_node(&mut self, node: &'tree recovered::LeafNode) {
            self.events.borrow_mut().push("leaf".to_owned());
            recovered::walk::leaf_node(self, node);
        }

        #[requires(true)]
        #[ensures(true)]
        fn walk_atom(&mut self, atom: recovered::AtomRef<'tree>) {
            match atom {
                recovered::AtomRef::String(text) => {
                    self.events.borrow_mut().push(format!("atom:{text}"))
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn visits_fields_in_declaration_order_and_skips_false_fields() {
        let tree = PairNode {
            first: LeafNode {
                text: "first".to_owned(),
            },
            ignored: "ignored".to_owned(),
            rest: Some(Box::new(LeafNode {
                text: "rest".to_owned(),
            })),
            many: vec![LeafNode {
                text: "many".to_owned(),
            }],
            aliases: vec![LeafNode {
                text: "aliases".to_owned(),
            }],
            alias: Some(LeafNode {
                text: "alias".to_owned(),
            }),
            vec1: Vec1::new(LeafNode {
                text: "vec1".to_owned(),
            }),
            small: SmallVec::from_vec(vec![LeafNode {
                text: "small".to_owned(),
            }]),
        };
        let mut visitor = RecordingVisitor::default();
        tree.visit_in_order(&mut visitor);

        assert_eq!(
            visitor.events,
            vec![
                "enter:PairNode",
                "field:first:0:false",
                "enter:LeafNode",
                "field:text:0:false",
                "atom:first",
                "exit:LeafNode",
                "field:rest:2:true",
                "enter:LeafNode",
                "field:text:0:false",
                "atom:rest",
                "exit:LeafNode",
                "field:many:3:false",
                "enter:LeafNode",
                "field:text:0:false",
                "atom:many",
                "exit:LeafNode",
                "field:aliases:4:false",
                "enter:LeafNode",
                "field:text:0:false",
                "atom:aliases",
                "exit:LeafNode",
                "field:alias:5:false",
                "enter:LeafNode",
                "field:text:0:false",
                "atom:alias",
                "exit:LeafNode",
                "field:vec1:6:false",
                "enter:LeafNode",
                "field:text:0:false",
                "atom:vec1",
                "exit:LeafNode",
                "field:small:7:false",
                "enter:LeafNode",
                "field:text:0:false",
                "atom:small",
                "exit:LeafNode",
                "exit:PairNode",
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn distinguishes_enum_variants_as_node_refs() {
        let mut visitor = RecordingVisitor::default();
        WrappedNode::Named {
            left: LeafNode {
                text: "left".to_owned(),
            },
            right: LeafNode {
                text: "right".to_owned(),
            },
        }
        .visit_in_order(&mut visitor);

        assert_eq!(
            visitor.events.first().map(String::as_str),
            Some("enter:Named")
        );
        assert!(visitor.events.contains(&"field:right:1:true".to_owned()));

        let mut unit_visitor = RecordingVisitor::default();
        WrappedNode::Unit.visit_in_order(&mut unit_visitor);
        assert_eq!(unit_visitor.events, vec!["enter:Unit", "exit:Unit"]);

        let mut tuple_visitor = RecordingVisitor::default();
        WrappedNode::Tuple(LeafNode {
            text: "tuple".to_owned(),
        })
        .visit_in_order(&mut tuple_visitor);
        assert_eq!(
            tuple_visitor.events.first().map(String::as_str),
            Some("enter:Tuple")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn marks_struct_nodes_and_enum_variant_nodes() {
        let mut visitor = NodeKindVisitor::default();
        PairNode {
            first: LeafNode {
                text: "first".to_owned(),
            },
            ignored: "ignored".to_owned(),
            rest: None,
            many: Vec::new(),
            aliases: Vec::new(),
            alias: None,
            vec1: Vec1::new(LeafNode {
                text: "vec1".to_owned(),
            }),
            small: SmallVec::new(),
        }
        .visit_in_order(&mut visitor);
        assert_eq!(visitor.nodes.first(), Some(&("PairNode", false)));

        let mut visitor = NodeKindVisitor::default();
        WrappedNode::Unit.visit_in_order(&mut visitor);
        assert_eq!(visitor.nodes, vec![("Unit", true)]);
    }

    #[invariant(true)]
    #[derive(Default)]
    struct SkippingVisitor {
        skip_constructor: &'static str,
        events: Vec<String>,
    }

    impl<'tree> TreeVisitor<'tree> for SkippingVisitor {
        type Node = NodeRef<'tree>;
        type Atom = AtomRef<'tree>;

        #[requires(true)]
        #[ensures(true)]
        fn enter_node(&mut self, node: Self::Node) {
            self.events
                .push(format!("enter:{}", node.constructor_name()));
        }

        #[requires(true)]
        #[ensures(true)]
        fn should_descend(&mut self, node: Self::Node) -> bool {
            node.constructor_name() != self.skip_constructor
        }

        #[requires(true)]
        #[ensures(true)]
        fn exit_node(&mut self, node: Self::Node) {
            self.events
                .push(format!("exit:{}", node.constructor_name()));
        }

        #[requires(true)]
        #[ensures(true)]
        fn visit_atom(&mut self, atom: Self::Atom) {
            let AtomRef::String(text) = atom;
            self.events.push(format!("atom:{text}"));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn should_descend_false_skips_children_and_balances_exit_for_structs_and_enums() {
        let mut struct_visitor = SkippingVisitor {
            skip_constructor: "PairNode",
            events: Vec::new(),
        };
        sample_pair_node().visit_in_order(&mut struct_visitor);
        assert_eq!(
            struct_visitor.events,
            vec!["enter:PairNode", "exit:PairNode"]
        );

        let mut leaf_visitor = SkippingVisitor {
            skip_constructor: "LeafNode",
            events: Vec::new(),
        };
        WrappedNode::Named {
            left: LeafNode {
                text: "left".to_owned(),
            },
            right: LeafNode {
                text: "right".to_owned(),
            },
        }
        .visit_in_order(&mut leaf_visitor);
        assert_eq!(
            leaf_visitor.events,
            vec![
                "enter:Named",
                "enter:LeafNode",
                "exit:LeafNode",
                "enter:LeafNode",
                "exit:LeafNode",
                "exit:Named",
            ]
        );

        let mut named_visitor = SkippingVisitor {
            skip_constructor: "Named",
            events: Vec::new(),
        };
        WrappedNode::Named {
            left: LeafNode {
                text: "left".to_owned(),
            },
            right: LeafNode {
                text: "right".to_owned(),
            },
        }
        .visit_in_order(&mut named_visitor);
        assert_eq!(named_visitor.events, vec!["enter:Named", "exit:Named"]);

        let mut tuple_visitor = SkippingVisitor {
            skip_constructor: "Tuple",
            events: Vec::new(),
        };
        WrappedNode::Tuple(LeafNode {
            text: "tuple".to_owned(),
        })
        .visit_in_order(&mut tuple_visitor);
        assert_eq!(tuple_visitor.events, vec!["enter:Tuple", "exit:Tuple"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recursive_walker_defaults_descend_in_tree_order() {
        let tree = sample_pair_node();
        let mut walker = RecordingWalker::default();
        tree.walk_with(&mut walker);

        assert_eq!(
            walker.events.borrow().as_slice(),
            [
                "pair:before",
                "leaf:first",
                "atom:first",
                "leaf:rest",
                "atom:rest",
                "leaf:many",
                "atom:many",
                "leaf:aliases",
                "atom:aliases",
                "leaf:alias",
                "atom:alias",
                "leaf:vec1",
                "atom:vec1",
                "leaf:small",
                "atom:small",
                "pair:after",
            ]
            .as_slice()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recursive_walker_overrides_can_cut_off_variant_descent() {
        let tree = WrappedNode::Named {
            left: LeafNode {
                text: "left".to_owned(),
            },
            right: LeafNode {
                text: "right".to_owned(),
            },
        };
        let mut walker = RecordingWalker::default();
        tree.walk_with(&mut walker);

        assert_eq!(walker.events.borrow().as_slice(), ["named:cutoff"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recursive_walker_visits_recovered_prefix_errors_before_value() {
        let tree = recovered::Recovered::prefix(
            vec![RecoveryTreeItem::Missing, RecoveryTreeItem::Invalid],
            recovered::LeafNode {
                text: recovered::Recovered::valid("leaf".to_owned()),
            },
        );
        let mut walker = RecoveredRecordingWalker::default();
        recovered::TreeWalkable::walk_with(&tree, &mut walker);

        assert_eq!(
            walker.events.borrow().as_slice(),
            ["error:Missing", "error:Invalid", "leaf", "atom:leaf",].as_slice()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn node_refs_use_identity_not_structural_equality() {
        let first = LeafNode {
            text: "same".to_owned(),
        };
        let second = LeafNode {
            text: "same".to_owned(),
        };
        let first_ref = NodeRef::LeafNode(&first);
        let repeated_first_ref = NodeRef::LeafNode(&first);
        let second_ref = NodeRef::LeafNode(&second);

        assert_eq!(first_ref, repeated_first_ref);
        assert_ne!(first_ref, second_ref);

        let mut set = HashSet::new();
        set.insert(first_ref);
        set.insert(repeated_first_ref);
        set.insert(second_ref);
        assert_eq!(set.len(), 2);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn node_refs_convert_and_delegate_through_single_node_wrappers() {
        let leaf = LeafNode {
            text: "leaf".to_owned(),
        };
        let leaf_ref: NodeRef<'_> = (&leaf).into();
        assert_eq!(leaf.as_node_ref(), Some(leaf_ref));

        let boxed = Box::new(LeafNode {
            text: "boxed".to_owned(),
        });
        assert_eq!(boxed.as_node_ref(), Some(NodeRef::LeafNode(boxed.as_ref())));

        let arc = Arc::new(LeafNode {
            text: "arc".to_owned(),
        });
        assert_eq!(arc.as_node_ref(), Some(NodeRef::LeafNode(arc.as_ref())));

        let optional = Some(LeafNode {
            text: "optional".to_owned(),
        });
        assert_eq!(
            optional.as_node_ref(),
            Some(NodeRef::LeafNode(optional.as_ref().unwrap()))
        );

        let wrapped = WrappedNode::Named {
            left: LeafNode {
                text: "left".to_owned(),
            },
            right: LeafNode {
                text: "right".to_owned(),
            },
        };
        let wrapped_ref: NodeRef<'_> = (&wrapped).into();
        assert_eq!(wrapped.as_node_ref(), Some(wrapped_ref));
        assert!(wrapped_ref.is_variant());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_from_valid_converts_back_to_valid_tree() {
        let tree = sample_pair_node();
        let recovered = recovered::PairNode::from_valid(tree.clone());

        assert_eq!(recovered.recovery_error_slots(), 0);
        assert_eq!(recovered.missing_error_slots(), 0);
        assert_eq!(recovered.invalid_error_slots(), 0);
        assert_eq!(recovered.try_into_valid(), Ok(tree));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_conversion_reports_first_error_path() {
        let mut recovered = recovered::PairNode::from_valid(sample_pair_node());
        recovered
            .many
            .push(recovered::Recovered::error(RecoveryTreeItem::Missing));
        recovered
            .aliases
            .push(recovered::Recovered::error(RecoveryTreeItem::Invalid));

        assert_eq!(recovered.recovery_error_slots(), 2);
        assert_eq!(recovered.missing_error_slots(), 1);
        assert_eq!(recovered.invalid_error_slots(), 1);

        let error = recovered
            .try_into_valid()
            .expect_err("recovered errors block conversion to a valid tree");
        assert_eq!(error.item, RecoveryTreeItem::Missing);
        assert_eq!(
            error.path,
            TreePath {
                steps: vec![
                    TreePathStep::field(Some("many"), 3),
                    TreePathStep::sequence_index(1),
                ]
            }
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_tree_traversal_visits_valid_fields_in_order() {
        let tree = recovered::PairNode {
            first: recovered_leaf("first"),
            ignored: recovered::Recovered::valid("ignored".to_owned()),
            rest: None,
            many: vec![recovered_leaf("many")],
            aliases: vec![recovered_leaf("aliases")],
            alias: Some(recovered_leaf("alias")),
            vec1: Vec1::new(recovered_leaf("vec1")),
            small: SmallVec::from_vec(vec![recovered_leaf("small")]),
        };
        let mut visitor = RecoveredRecordingVisitor::default();
        recovered::TreeNode::visit_in_order(&tree, &mut visitor);

        assert_eq!(
            visitor.events,
            vec![
                "enter:PairNode",
                "field:first:0:false",
                "enter:LeafNode",
                "field:text:0:false",
                "atom:first",
                "exit:LeafNode",
                "field:rest:2:true",
                "field:many:3:false",
                "enter:LeafNode",
                "field:text:0:false",
                "atom:many",
                "exit:LeafNode",
                "field:aliases:4:false",
                "enter:LeafNode",
                "field:text:0:false",
                "atom:aliases",
                "exit:LeafNode",
                "field:alias:5:false",
                "enter:LeafNode",
                "field:text:0:false",
                "atom:alias",
                "exit:LeafNode",
                "field:vec1:6:false",
                "enter:LeafNode",
                "field:text:0:false",
                "atom:vec1",
                "exit:LeafNode",
                "field:small:7:false",
                "enter:LeafNode",
                "field:text:0:false",
                "atom:small",
                "exit:LeafNode",
                "exit:PairNode",
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn paths_round_trip_named_fields_wrappers_and_sequences() {
        let tree = sample_pair_node();
        let cases = [
            (
                NodeRef::PairNode(&tree),
                TreePath::new(),
                "<root>".to_owned(),
            ),
            (
                NodeRef::LeafNode(&tree.first),
                TreePath {
                    steps: vec![TreePathStep::field(Some("first"), 0)],
                },
                "first".to_owned(),
            ),
            (
                NodeRef::LeafNode(tree.rest.as_deref().expect("rest exists")),
                TreePath {
                    steps: vec![TreePathStep::field(Some("rest"), 2)],
                },
                "rest".to_owned(),
            ),
            (
                NodeRef::LeafNode(&tree.many[0]),
                TreePath {
                    steps: vec![
                        TreePathStep::field(Some("many"), 3),
                        TreePathStep::sequence_index(0),
                    ],
                },
                "many[0]".to_owned(),
            ),
            (
                NodeRef::LeafNode(&tree.aliases[0]),
                TreePath {
                    steps: vec![
                        TreePathStep::field(Some("aliases"), 4),
                        TreePathStep::sequence_index(0),
                    ],
                },
                "aliases[0]".to_owned(),
            ),
            (
                NodeRef::LeafNode(tree.alias.as_ref().expect("alias exists")),
                TreePath {
                    steps: vec![TreePathStep::field(Some("alias"), 5)],
                },
                "alias".to_owned(),
            ),
            (
                NodeRef::LeafNode(&tree.vec1[0]),
                TreePath {
                    steps: vec![
                        TreePathStep::field(Some("vec1"), 6),
                        TreePathStep::sequence_index(0),
                    ],
                },
                "vec1[0]".to_owned(),
            ),
            (
                NodeRef::LeafNode(&tree.small[0]),
                TreePath {
                    steps: vec![
                        TreePathStep::field(Some("small"), 7),
                        TreePathStep::sequence_index(0),
                    ],
                },
                "small[0]".to_owned(),
            ),
        ];

        for (target, expected_path, expected_display) in cases {
            let path = tree.path_to_node(target).expect("target is in tree");
            assert_eq!(path, expected_path);
            assert_eq!(path.to_string(), expected_display);
            assert_eq!(tree.node_at_path(&path), Some(target));
        }

        let skipped_path = TreePath {
            steps: vec![TreePathStep::field(Some("ignored"), 1)],
        };
        assert_eq!(tree.node_at_path(&skipped_path), None);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn paths_round_trip_enum_named_tuple_and_unit_variants() {
        let named = WrappedNode::Named {
            left: LeafNode {
                text: "left".to_owned(),
            },
            right: LeafNode {
                text: "right".to_owned(),
            },
        };
        let WrappedNode::Named { left, right } = &named else {
            unreachable!("constructed as named variant");
        };
        for (target, expected_path) in [
            (NodeRef::WrappedNodeNamed(&named), TreePath::new()),
            (
                NodeRef::LeafNode(left),
                TreePath {
                    steps: vec![TreePathStep::field(Some("left"), 0)],
                },
            ),
            (
                NodeRef::LeafNode(right),
                TreePath {
                    steps: vec![TreePathStep::field(Some("right"), 1)],
                },
            ),
        ] {
            let path = named.path_to_node(target).expect("target is in tree");
            assert_eq!(path, expected_path);
            assert_eq!(named.node_at_path(&path), Some(target));
        }

        let tuple = WrappedNode::Tuple(LeafNode {
            text: "tuple".to_owned(),
        });
        let WrappedNode::Tuple(tuple_leaf) = &tuple else {
            unreachable!("constructed as tuple variant");
        };
        let tuple_path = TreePath {
            steps: vec![TreePathStep::field(None, 0)],
        };
        assert_eq!(
            tuple.path_to_node(NodeRef::LeafNode(tuple_leaf)),
            Some(tuple_path.clone())
        );
        assert_eq!(
            tuple.node_at_path(&tuple_path),
            Some(NodeRef::LeafNode(tuple_leaf))
        );
        assert_eq!(tuple_path.to_string(), "<field:0>");

        let unit = WrappedNode::Unit;
        assert_eq!(
            unit.node_at_path(&TreePath::new()),
            Some(NodeRef::WrappedNodeUnit(&unit))
        );
        assert_eq!(
            unit.node_at_path(&TreePath {
                steps: vec![TreePathStep::field(None, 0)]
            }),
            None
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tree_path_serializes_as_structured_steps() {
        let path = TreePath {
            steps: vec![
                TreePathStep::field(Some("many"), 3),
                TreePathStep::sequence_index(0),
            ],
        };

        let value = serde_json::to_value(&path).expect("path serializes");
        assert_eq!(
            value,
            json!({
                "steps": [
                    {
                        "kind": "field",
                        "value": {
                            "name": "many",
                            "index": 3
                        }
                    },
                    {
                        "kind": "sequence-index",
                        "value": 0
                    }
                ]
            })
        );

        let round_trip: TreePath =
            crate::deserialize_json_value_ref(&value).expect("path deserializes");
        assert_eq!(round_trip, path);
    }

    #[allow(dead_code)]
    #[invariant(true)]
    #[derive(Debug)]
    struct DerivedChain<E, Links> {
        first: E,
        links: Links,
    }

    #[allow(dead_code)]
    #[invariant(true)]
    #[derive(Debug)]
    struct DerivedLeafNode {
        text: String,
    }

    #[allow(dead_code)]
    #[invariant(true)]
    #[derive(Debug)]
    struct DerivedPrefix<T, E> {
        errors: Vec1<E>,
        value: Box<T>,
    }

    #[allow(dead_code)]
    #[invariant(true)]
    #[derive(Debug)]
    struct DerivedRecoveredLeaf {
        text: recovered::Recovered<String>,
    }

    #[allow(dead_code)]
    #[invariant(true)]
    #[invariant(::Valid(_) => true)]
    #[invariant(::Error(_) => true)]
    #[invariant(::Prefix(_) => true)]
    #[derive(Debug)]
    enum DerivedRecovered<T, E> {
        Valid(Box<T>),
        Error(E),
        Prefix(RecoveredPrefix<T, E>),
        Released,
    }

    #[allow(dead_code)]
    #[invariant(true)]
    #[invariant(::Tuple(_) => true)]
    #[invariant(::Named => true)]
    #[derive(Debug)]
    enum DerivedWrapped {
        Tuple(LeafNode),
        Named { left: LeafNode, right: LeafNode },
        Unit,
    }

    #[allow(dead_code)]
    #[invariant(true)]
    #[invariant(::Tuple(_) => true)]
    #[invariant(::Named => true)]
    #[derive(Debug)]
    enum DerivedRecoveredWrapped {
        Tuple(recovered::Recovered<recovered::LeafNode>),
        Named {
            left: recovered::Recovered<recovered::LeafNode>,
            right: recovered::Recovered<recovered::LeafNode>,
        },
        Unit,
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_same_debug(actual: &impl std::fmt::Debug, derived: &impl std::fmt::Debug) {
        assert_eq!(format!("{actual:?}"), format!("{derived:?}"));
        assert_eq!(format!("{actual:#?}"), format!("{derived:#?}"));
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_renamed_debug(
        actual: &impl std::fmt::Debug,
        derived: &impl std::fmt::Debug,
        from: &str,
        to: &str,
    ) {
        assert_eq!(
            format!("{actual:?}"),
            format!("{derived:?}").replace(from, to)
        );
        assert_eq!(
            format!("{actual:#?}"),
            format!("{derived:#?}").replace(from, to)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chain_debug_matches_derived_output() {
        let actual = Chain::new(1u8, vec![2u8, 3]);
        let derived = DerivedChain {
            first: 1u8,
            links: vec![2u8, 3],
        };
        assert_renamed_debug(&actual, &derived, "DerivedChain", "Chain");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_debug_matches_derived_output() {
        let valid = Recovered::<u8, u8>::valid(7);
        assert_same_debug(&valid, &DerivedRecovered::<u8, u8>::Valid(Box::new(7u8)));

        let error = Recovered::<u8, u8>::error(9);
        assert_same_debug(&error, &DerivedRecovered::<u8, u8>::Error(9u8));

        let prefix = Recovered::<u8, u8>::prefix(vec![1, 4], 2);
        let Recovered::Prefix(prefix_value) = &prefix else {
            panic!("prefix constructor returns the prefix variant");
        };
        assert_same_debug(
            &prefix,
            &DerivedRecovered::<u8, u8>::Prefix(RecoveredPrefix {
                errors: prefix_value.errors.clone(),
                value: prefix_value.value.clone(),
            }),
        );

        let released = Recovered::<u8, u8>::Released(ReleasedSlot::new());
        assert_same_debug(&released, &DerivedRecovered::<u8, u8>::Released);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn released_variant_is_rejected_by_serde() {
        assert!(
            crate::deserialize_json_str::<Recovered<u8, u8>>(r#"{"kind":"released"}"#).is_err()
        );
        assert!(
            crate::deserialize_json_str::<Recovered<u8, u8>>(r#"{"kind":"released","value":null}"#)
                .is_err()
        );
        let released = Recovered::<u8, u8>::Released(ReleasedSlot::new());
        assert!(serde_json::to_string(&released).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_prefix_debug_matches_derived_output() {
        let actual = RecoveredPrefix {
            errors: Vec1::new(1u8),
            value: Box::new(2u8),
        };
        let derived = DerivedPrefix {
            errors: Vec1::new(1u8),
            value: Box::new(2u8),
        };
        assert_renamed_debug(&actual, &derived, "DerivedPrefix", "RecoveredPrefix");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_node_debug_matches_derived_output() {
        let leaf = LeafNode {
            text: "leaf".to_owned(),
        };
        assert_renamed_debug(
            &leaf,
            &DerivedLeafNode {
                text: "leaf".to_owned(),
            },
            "DerivedLeafNode",
            "LeafNode",
        );

        let tuple = WrappedNode::Tuple(LeafNode {
            text: "tuple".to_owned(),
        });
        assert_same_debug(
            &tuple,
            &DerivedWrapped::Tuple(LeafNode {
                text: "tuple".to_owned(),
            }),
        );

        let named = WrappedNode::Named {
            left: LeafNode {
                text: "left".to_owned(),
            },
            right: LeafNode {
                text: "right".to_owned(),
            },
        };
        assert_same_debug(
            &named,
            &DerivedWrapped::Named {
                left: LeafNode {
                    text: "left".to_owned(),
                },
                right: LeafNode {
                    text: "right".to_owned(),
                },
            },
        );

        assert_same_debug(&WrappedNode::Unit, &DerivedWrapped::Unit);
    }

    #[requires(true)]
    #[ensures(true)]
    fn recovered_leaf_node(text: &str) -> recovered::LeafNode {
        recovered::LeafNode {
            text: recovered::Recovered::valid(text.to_owned()),
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_node_debug_matches_derived_output() {
        let leaf = recovered_leaf_node("leaf");
        assert_renamed_debug(
            &leaf,
            &DerivedRecoveredLeaf {
                text: recovered::Recovered::valid("leaf".to_owned()),
            },
            "DerivedRecoveredLeaf",
            "LeafNode",
        );

        let tuple = recovered::WrappedNode::Tuple(recovered::Recovered::valid(
            recovered_leaf_node("tuple"),
        ));
        assert_same_debug(
            &tuple,
            &DerivedRecoveredWrapped::Tuple(recovered::Recovered::valid(recovered_leaf_node(
                "tuple",
            ))),
        );

        let named = recovered::WrappedNode::Named {
            left: recovered::Recovered::valid(recovered_leaf_node("left")),
            right: recovered::Recovered::valid(recovered_leaf_node("right")),
        };
        assert_same_debug(
            &named,
            &DerivedRecoveredWrapped::Named {
                left: recovered::Recovered::valid(recovered_leaf_node("left")),
                right: recovered::Recovered::valid(recovered_leaf_node("right")),
            },
        );

        assert_same_debug(
            &recovered::WrappedNode::Unit,
            &DerivedRecoveredWrapped::Unit,
        );
    }
}

#[cfg(test)]
mod deep_drop {
    use super::{Arc, Deserialize, RecoveryItemKind, RecoveryItemState, Serialize};
    use crate::tree_model;

    use bityzba::{contract_trait, invariant, requires};

    #[invariant(true)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    pub(crate) enum DeepRecoveryItem {
        Missing,
    }

    #[contract_trait]
    impl RecoveryItemState for DeepRecoveryItem {
        #[requires(true)]
        #[bityzba::ensures(ret == RecoveryItemKind::Missing)]
        fn recovery_item_kind(&self) -> RecoveryItemKind {
            RecoveryItemKind::Missing
        }
    }

    // The recovered module names its error parameter `RecoveryTreeItem`.
    type RecoveryTreeItem = DeepRecoveryItem;

    tree_model! {
        #![tree_recovered]
        #![tree_with_free_modifiers]

        #[derive(Debug, Clone, PartialEq, Eq)]
        #[allow(dead_code)]
        #[invariant(true)]
        pub struct FreeModifierSyntax;

        #[derive(Debug, Clone, PartialEq, Eq)]
        #[invariant(true)]
        pub struct ArcLink {
            pub next: Option<Arc<ArcLink>>,
        }

        #[derive(Debug, Clone, PartialEq, Eq)]
        #[allow(dead_code)]
        #[invariant(true)]
        pub struct BoxLink {
            pub next: Option<Box<BoxLink>>,
        }

        #[derive(Debug, Clone, PartialEq, Eq)]
        #[allow(dead_code)]
        #[invariant(true)]
        pub struct ModifierLink {
            pub next: Option<WithFreeModifiers<Arc<ModifierLink>, Arc<ModifierLink>>>,
        }

        #[derive(Debug, Clone, PartialEq, Eq)]
        #[allow(dead_code)]
        #[invariant(true)]
        pub struct VecLink {
            pub next: Vec<VecLink>,
        }

        #[derive(Debug, Clone, PartialEq, Eq)]
        #[allow(dead_code)]
        #[invariant(true)]
        pub struct DirectLink {
            pub inner: InnerLink,
        }

        #[derive(Debug, Clone, PartialEq, Eq)]
        #[allow(dead_code)]
        #[invariant(true)]
        pub struct InnerLink {
            pub next: Option<Box<DirectLink>>,
        }

        #[invariant(!tag.is_empty())]
        #[derive(Debug, Clone, PartialEq, Eq)]
        #[allow(dead_code)]
        pub struct CheckedRecord {
            pub tag: String,
        }

        #[invariant(::Leaf(value) => !value.is_empty())]
        #[invariant(::Step { tag, .. } => !tag.is_empty())]
        #[invariant(::Fork { label, .. } => !label.is_empty())]
        #[derive(Debug, Clone, PartialEq, Eq)]
        #[allow(dead_code)]
        pub enum CheckedBoxChain {
            Leaf(String),
            Step {
                next: Box<CheckedBoxChain>,
                tag: String,
            },
            Fork {
                left: Box<CheckedBoxChain>,
                right: Box<CheckedBoxChain>,
                label: String,
            },
        }
    }

    // The field is `Vec<F>`. The type argument is the element, not the field.
    #[derive(Debug, Clone, PartialEq, Eq)]
    #[invariant(true)]
    pub(crate) struct WithFreeModifiers<T, F> {
        value: T,
        free_modifiers: Vec<F>,
    }

    const DEEP_LINKS: usize = 16_384;

    #[test]
    #[bityzba::requires(true)]
    #[bityzba::ensures(true)]
    fn arc_chain_drops_on_the_default_test_stack() {
        let mut next = None;
        for _ in 0..DEEP_LINKS {
            next = Some(Arc::new(ArcLink { next }));
        }
        drop(next);
    }

    #[test]
    #[bityzba::requires(true)]
    #[bityzba::ensures(true)]
    fn box_chain_drops_on_the_default_test_stack() {
        let mut next = None;
        for _ in 0..DEEP_LINKS {
            next = Some(Box::new(BoxLink { next }));
        }
        drop(next);
    }

    #[test]
    #[bityzba::requires(true)]
    #[bityzba::ensures(true)]
    fn shared_arc_tail_stays_alive() {
        let shared = Arc::new(ArcLink { next: None });
        let parent = Arc::new(ArcLink {
            next: Some(Arc::clone(&shared)),
        });
        drop(parent);
        assert_eq!(Arc::strong_count(&shared), 1);
    }

    #[test]
    #[bityzba::requires(true)]
    #[bityzba::ensures(true)]
    fn modifier_chain_drops_on_the_default_test_stack() {
        let mut next = None;
        for _ in 0..DEEP_LINKS {
            next = Some(WithFreeModifiers {
                value: Arc::new(ModifierLink { next }),
                free_modifiers: vec![Arc::new(ModifierLink { next: None })],
            });
        }
        drop(next);
    }

    #[test]
    #[bityzba::requires(true)]
    #[bityzba::ensures(true)]
    fn recovered_arc_chain_drops_on_the_default_test_stack() {
        let mut next = None;
        for _ in 0..DEEP_LINKS {
            next = Some(Arc::new(recovered::Recovered::Valid(Box::new(
                recovered::ArcLink { next },
            ))));
        }
        drop(next);
    }

    #[test]
    #[bityzba::requires(true)]
    #[bityzba::ensures(true)]
    fn recovered_box_chain_drops_on_the_default_test_stack() {
        let mut next = None;
        for _ in 0..DEEP_LINKS {
            next = Some(Box::new(recovered::Recovered::Valid(Box::new(
                recovered::BoxLink { next },
            ))));
        }
        drop(next);
    }

    #[test]
    #[bityzba::requires(true)]
    #[bityzba::ensures(true)]
    fn recovered_modifier_chain_drops_on_the_default_test_stack() {
        let mut next = None;
        for _ in 0..DEEP_LINKS {
            next = Some(recovered::WithFreeModifiers {
                value: Arc::new(recovered::Recovered::Valid(Box::new(
                    recovered::ModifierLink { next },
                ))),
                free_modifiers: vec![Arc::new(recovered::Recovered::Valid(Box::new(
                    recovered::ModifierLink { next: None },
                )))],
            });
        }
        drop(next);
    }

    #[test]
    #[bityzba::requires(true)]
    #[bityzba::ensures(true)]
    fn recovered_vec_chain_drops_on_the_default_test_stack() {
        let mut next = Vec::new();
        for _ in 0..DEEP_LINKS {
            next = vec![recovered::Recovered::Valid(Box::new(recovered::VecLink {
                next,
            }))];
        }
        drop(next);
    }

    #[test]
    #[bityzba::requires(true)]
    #[bityzba::ensures(true)]
    fn recovered_direct_chain_drops_on_the_default_test_stack() {
        let mut next = None;
        for _ in 0..DEEP_LINKS {
            next = Some(Box::new(recovered::Recovered::Valid(Box::new(
                recovered::DirectLink {
                    inner: recovered::Recovered::Valid(Box::new(recovered::InnerLink { next })),
                },
            ))));
        }
        drop(next);
    }

    #[allow(dead_code)]
    #[invariant(true)]
    #[derive(Debug)]
    struct DerivedWithFreeModifiers<T, F> {
        value: T,
        free_modifiers: Vec<F>,
    }

    #[allow(dead_code)]
    #[invariant(true)]
    #[derive(Debug)]
    struct DerivedFreeModifierSyntax;

    #[bityzba::requires(true)]
    #[bityzba::ensures(true)]
    fn assert_renamed_debug(
        actual: &impl std::fmt::Debug,
        derived: &impl std::fmt::Debug,
        from: &str,
        to: &str,
    ) {
        assert_eq!(
            format!("{actual:?}"),
            format!("{derived:?}").replace(from, to)
        );
        assert_eq!(
            format!("{actual:#?}"),
            format!("{derived:#?}").replace(from, to)
        );
    }

    #[test]
    #[bityzba::requires(true)]
    #[bityzba::ensures(true)]
    fn with_free_modifiers_debug_matches_derived_output() {
        let actual = recovered::WithFreeModifiers {
            value: 1u8,
            free_modifiers: vec![2u8, 3],
        };
        let derived = DerivedWithFreeModifiers {
            value: 1u8,
            free_modifiers: vec![2u8, 3],
        };
        assert_renamed_debug(
            &actual,
            &derived,
            "DerivedWithFreeModifiers",
            "WithFreeModifiers",
        );
    }

    #[test]
    #[bityzba::requires(true)]
    #[bityzba::ensures(true)]
    fn generated_unit_debug_matches_derived_output() {
        assert_renamed_debug(
            &FreeModifierSyntax,
            &DerivedFreeModifierSyntax,
            "DerivedFreeModifierSyntax",
            "FreeModifierSyntax",
        );
        assert_renamed_debug(
            &recovered::FreeModifierSyntax,
            &DerivedFreeModifierSyntax,
            "DerivedFreeModifierSyntax",
            "FreeModifierSyntax",
        );
    }

    #[test]
    #[bityzba::requires(true)]
    #[bityzba::ensures(true)]
    fn wrapped_data_types_keep_guarded_traits_and_drop_required_self_boxes_on_2_mib_stack() {
        #[bityzba::requires(true)]
        #[bityzba::ensures(true)]
        fn assert_traits<T: std::fmt::Debug + Clone + PartialEq + Eq>() {}
        assert_traits::<CheckedRecord>();
        assert_traits::<CheckedRecordData>();
        assert_traits::<CheckedBoxChain>();
        assert_traits::<CheckedBoxChainData>();

        let record = bityzba::new!(CheckedRecord {
            tag: String::from("ok"),
        });
        assert_eq!(format!("{record:?}"), "CheckedRecord { tag: \"ok\" }");
        assert_eq!(
            format!("{:?}", record.as_data()),
            "CheckedRecordData { tag: \"ok\" }"
        );
        assert_eq!(record.clone(), record);
        assert_eq!(record.as_data().clone(), *record.as_data());

        let handle = std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                let mut unary = bityzba::new!(CheckedBoxChain::Leaf(String::from("base")));
                for _ in 0..20_000 {
                    unary = bityzba::new!(CheckedBoxChain::Step {
                        next: Box::new(unary),
                        tag: String::from("bu"),
                    });
                }
                let cloned = unary.clone();
                assert_eq!(unary, cloned);
                assert_eq!(unary.as_data(), cloned.as_data());
                let debug_text = format!("{unary:?}");
                assert!(debug_text.starts_with("Step {"));
                drop(cloned);
                drop(unary);

                let mut binary = bityzba::new!(CheckedBoxChain::Leaf(String::from("root")));
                for _ in 0..8_000 {
                    let leaf = bityzba::new!(CheckedBoxChain::Leaf(String::from("leaf")));
                    binary = bityzba::new!(CheckedBoxChain::Fork {
                        left: Box::new(binary),
                        right: Box::new(leaf),
                        label: String::from("fork"),
                    });
                }
                drop(binary);
            })
            .expect("spawn 2 MiB thread");
        handle
            .join()
            .expect("2 MiB thread completed without stack overflow");
    }

    #[test]
    #[bityzba::requires(true)]
    #[bityzba::ensures(true)]
    fn recovered_deserialize_handles_deep_trees_both_key_orders_and_unknown_fields_on_2mib_stack() {
        use crate::{Recovered, deserialize_json_str, with_tree_stack};

        #[invariant(true)]
        #[derive(Debug, PartialEq, Eq, Deserialize)]
        struct DeepRecoveredLink {
            next: Option<Recovered<DeepRecoveredLink, String>>,
        }

        impl Serialize for DeepRecoveredLink {
            #[requires(true)]
            #[ensures(true)]
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                use serde::ser::SerializeStruct;
                with_tree_stack(|| {
                    let mut state = serializer.serialize_struct("DeepRecoveredLink", 1)?;
                    state.serialize_field("next", &self.next)?;
                    state.end()
                })
            }
        }

        impl Drop for DeepRecoveredLink {
            #[requires(true)]
            #[ensures(true)]
            fn drop(&mut self) {
                let mut current = self.next.take();
                while let Some(Recovered::Valid(mut boxed)) = current {
                    current = boxed.next.take();
                }
            }
        }

        let handle = std::thread::Builder::new()
            .name("recovered-serde-2mib".to_owned())
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                let depth = 4_000usize;
                // 1. Standard key order: `"kind"` before `"value"`, with an omitted
                // `Option` field `{}` at the leaf matching derived `Deserialize`.
                let mut kind_first = String::from("{}");
                for _ in 0..depth {
                    kind_first =
                        format!("{{\"next\":{{\"kind\":\"valid\",\"value\":{kind_first}}}}}");
                }
                let decoded_kind_first: DeepRecoveredLink = deserialize_json_str(&kind_first)
                    .expect("deep Recovered kind-first decodes on 2 MiB stack");

                // 2. Reversed key order: `"value"` before `"kind"`, exercising
                // `GuardedContentDeserializer` without `serde::__private::de::Content`.
                let mut value_first = String::from("{\"next\":null}");
                for _ in 0..depth {
                    value_first =
                        format!("{{\"next\":{{\"value\":{value_first},\"kind\":\"valid\"}}}}");
                }
                let decoded_value_first: DeepRecoveredLink = deserialize_json_str(&value_first)
                    .expect("deep Recovered value-first decodes on 2 MiB stack");
                assert_eq!(decoded_kind_first, decoded_value_first);

                // 3. Deep unknown field skipped via `GuardedIgnoredAny`.
                let deep_unknown = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
                let with_unknown = format!(
                    "{{\"kind\":\"valid\",\"unknown\":{deep_unknown},\"value\":{{\"next\":null}}}}"
                );
                let decoded_unknown: Recovered<DeepRecoveredLink, String> =
                    deserialize_json_str(&with_unknown)
                        .expect("Recovered skips deep unknown field on 2 MiB stack");
                assert_eq!(
                    decoded_unknown,
                    Recovered::Valid(Box::new(DeepRecoveredLink { next: None }))
                );

                // 4. `"released"` must still be rejected (including when `"value"` precedes `"kind"`).
                let released_json = format!("{{\"value\":{deep_unknown},\"kind\":\"released\"}}");
                assert!(
                    deserialize_json_str::<Recovered<DeepRecoveredLink, String>>(&released_json)
                        .is_err()
                );

                // 5. Deep duplicate unknown keys inside a buffered `Recovered` map drop
                // iteratively and are ignored by `DeepRecoveredLink` just like main.
                let deep_50k = format!("{}null{}", "[".repeat(50_000), "]".repeat(50_000));
                let dup_unknown = format!(
                    "{{\"next\":{{\"value\":{{\"x\":{deep_50k},\"x\":null}},\"kind\":\"valid\"}}}}"
                );
                let decoded_dup_unknown: DeepRecoveredLink = deserialize_json_str(&dup_unknown)
                    .expect("buffered Recovered duplicate unknown key drops iteratively");
                assert_eq!(
                    decoded_dup_unknown,
                    DeepRecoveredLink {
                        next: Some(Recovered::Valid(Box::new(DeepRecoveredLink { next: None }))),
                    }
                );

                // 6. Duplicate typed field inside a buffered `Recovered` map must be rejected
                // just as main's derived decoder does, while dropping deep trees iteratively.
                let dup_typed_bad_first = format!(
                    "{{\"next\":{{\"value\":{{\"next\":{deep_50k},\"next\":null}},\"kind\":\"valid\"}}}}"
                );
                assert!(
                    deserialize_json_str::<DeepRecoveredLink>(&dup_typed_bad_first).is_err(),
                    "buffered Recovered must not collapse duplicate typed field `next`"
                );
                let dup_typed_null_first = format!(
                    "{{\"next\":{{\"value\":{{\"next\":null,\"next\":{deep_50k}}},\"kind\":\"valid\"}}}}"
                );
                assert!(
                    deserialize_json_str::<DeepRecoveredLink>(&dup_typed_null_first).is_err(),
                    "buffered Recovered must reject duplicate typed field `next` and drop deep value iteratively"
                );

                // 7. When a caller explicitly requests `GuardedJsonValue` (`serde_json::Value`),
                // last-key-wins and iterative drop of the displaced deep value remain intact.
                let raw_dup = format!("{{\"x\":{deep_50k},\"x\":null}}");
                let decoded_raw: crate::GuardedJsonValue = deserialize_json_str(&raw_dup)
                    .expect("GuardedJsonValue keeps last-key-wins and drops displaced value iteratively");
                assert_eq!(&*decoded_raw, &serde_json::json!({ "x": null }));

                drop(decoded_kind_first);
                drop(decoded_value_first);
            })
            .expect("spawn 2 MiB recovered serde thread");
        handle
            .join()
            .expect("2 MiB recovered serde thread completed without stack overflow");
    }

    #[test]
    #[bityzba::requires(true)]
    #[bityzba::ensures(true)]
    fn recovered_decoder_matches_main_derived_adjacently_tagged_enum() {
        use crate::{Recovered, RecoveredPrefix, deserialize_json_str};

        #[invariant(true)]
        #[invariant(::Valid(_) => true)]
        #[invariant(::Error(_) => true)]
        #[invariant(::Prefix(_) => true)]
        #[derive(Debug, PartialEq, Eq, Deserialize)]
        #[serde(tag = "kind", content = "value", rename_all = "kebab-case")]
        enum MainDerivedRecovered<T, E> {
            Valid(Box<T>),
            Error(E),
            Prefix(RecoveredPrefix<T, E>),
        }

        #[invariant(true)]
        #[invariant(::Span { .. } => true)]
        #[derive(Debug, PartialEq, Eq, Deserialize)]
        #[serde(tag = "kind", rename_all = "kebab-case")]
        enum NestedSpan {
            Span { children: Vec<NestedSpan> },
        }

        #[invariant(true)]
        #[invariant(::One(_) => true)]
        #[derive(Debug, PartialEq, Eq, Deserialize)]
        enum ExternalChoice {
            One(u32),
        }

        #[invariant(true)]
        #[derive(Debug, PartialEq, Eq, Deserialize)]
        struct StructuredPayload {
            pair: Option<(u32, u32)>,
            choice: Option<ExternalChoice>,
            raw: Option<serde_json::Value>,
        }

        #[requires(true)]
        #[ensures(true)]
        fn into_recovered<T, E>(value: MainDerivedRecovered<T, E>) -> Recovered<T, E> {
            match value {
                MainDerivedRecovered::Valid(inner) => Recovered::Valid(inner),
                MainDerivedRecovered::Error(err) => Recovered::Error(err),
                MainDerivedRecovered::Prefix(prefix) => Recovered::Prefix(prefix),
            }
        }

        // 1. Nested duplicate fields inside buffered `value`, both tag orders.
        let span_cases = [
            r#"{"kind":"valid","value":{"kind":"span","children":[]}}"#,
            r#"{"value":{"kind":"span","children":[]},"kind":"valid"}"#,
            r#"{"value":{"kind":"span","children":[],"children":[]},"kind":"valid"}"#,
            r#"{"kind":"valid","value":{"kind":"span","children":[],"children":[]}}"#,
            r#"{"value":{"children":[{"kind":"span","children":[],"children":[]}],"kind":"span"},"kind":"valid"}"#,
            r#"{"kind":"valid","value":{"children":[{"kind":"span","children":[],"children":[]}],"kind":"span"}}"#,
            // Prefix with nested duplicate in `value` and in `errors`, both tag orders.
            r#"{"value":{"errors":[{"kind":"span","children":[]}],"value":{"kind":"span","children":[],"children":[]}},"kind":"prefix"}"#,
            r#"{"kind":"prefix","value":{"errors":[{"kind":"span","children":[]}],"value":{"kind":"span","children":[],"children":[]}}}"#,
            r#"{"value":{"errors":[{"kind":"span","children":[],"children":[]}],"value":{"kind":"span","children":[]}},"kind":"prefix"}"#,
            r#"{"kind":"prefix","value":{"errors":[{"kind":"span","children":[],"children":[]}],"value":{"kind":"span","children":[]}}}"#,
            // Error variant with nested duplicate, both tag orders.
            r#"{"value":{"kind":"span","children":[],"children":[]},"kind":"error"}"#,
            r#"{"kind":"error","value":{"kind":"span","children":[],"children":[]}}"#,
            // Outer duplicates and missing fields.
            r#"{"value":{"kind":"span","children":[]},"value":{"kind":"span","children":[]},"kind":"valid"}"#,
            r#"{"kind":"valid","kind":"valid","value":{"kind":"span","children":[]}}"#,
            r#"{"value":{"kind":"span","children":[]}}"#,
            r#"{"kind":"valid"}"#,
        ];

        for json in span_cases {
            let actual = deserialize_json_str::<Recovered<NestedSpan, NestedSpan>>(json);
            let expected =
                deserialize_json_str::<MainDerivedRecovered<NestedSpan, NestedSpan>>(json)
                    .map(into_recovered);
            assert_eq!(
                actual.as_ref().ok(),
                expected.as_ref().ok(),
                "Recovered<NestedSpan, NestedSpan> diverged from main derived serde on {json}: actual={actual:?} expected={expected:?}"
            );
        }

        // 2. Structured payload covering duplicate keys, external enum duplicate keys,
        // fixed-length tuple excess elements, and raw `serde_json::Value` last-key-wins.
        let structured_cases = [
            r#"{"value":{"pair":[1,2],"choice":{"One":7},"raw":{"a":1,"a":2}},"kind":"valid"}"#,
            r#"{"kind":"valid","value":{"pair":[1,2],"choice":{"One":7},"raw":{"a":1,"a":2}}}"#,
            r#"{"value":{"pair":[1,2,3]},"kind":"valid"}"#,
            r#"{"kind":"valid","value":{"pair":[1,2,3]}}"#,
            r#"{"value":{"choice":{"One":1,"One":2}},"kind":"valid"}"#,
            r#"{"kind":"valid","value":{"choice":{"One":1,"One":2}}}"#,
            r#"{"value":{"pair":[1,2],"pair":[1,2]},"kind":"valid"}"#,
            r#"{"kind":"valid","value":{"pair":[1,2],"pair":[1,2]}}"#,
            r#"{"value":{"unknown":1,"unknown":2},"kind":"valid"}"#,
            r#"{"kind":"valid","value":{"unknown":1,"unknown":2}}"#,
        ];

        for json in structured_cases {
            let actual = deserialize_json_str::<Recovered<StructuredPayload, String>>(json);
            let expected =
                deserialize_json_str::<MainDerivedRecovered<StructuredPayload, String>>(json)
                    .map(into_recovered);
            assert_eq!(
                actual.as_ref().ok(),
                expected.as_ref().ok(),
                "Recovered<StructuredPayload, String> diverged from main derived serde on {json}: actual={actual:?} expected={expected:?}"
            );
        }
    }
}
