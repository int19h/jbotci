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

use std::{fmt, ops::ControlFlow, sync::Arc};

#[allow(unused_imports)]
use bityzba::{contract_trait, data, ensures, expensive_invariant, invariant, new, requires};
use serde::{Deserialize, Serialize};
use vec1::Vec1;

pub use jbotci_tree_macros::{PrettyDebug, tree_model};
pub mod pretty_debug;
mod serde_support;
pub mod view;

pub use serde_support::{
    deserialize_recovered_newtype, deserialize_recovered_with_free_modifiers,
    serialize_recovered_newtype, serialize_recovered_with_free_modifiers,
};

/// Reserve for one recursive tree edge in debug builds (see [`with_tree_stack`]).
///
/// The 128 KiB reserve gives headroom over measured debug node frames, leaf
/// helpers, allocator calls, and contracts.
#[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
const TREE_STACK_RED_ZONE: usize = 128 * 1024;

/// Reserve for one recursive tree edge in release builds (see [`with_tree_stack`]).
///
/// This 64 KiB reserve matches the release syntax parser reserve.
#[cfg(all(not(debug_assertions), not(target_arch = "wasm32")))]
const TREE_STACK_RED_ZONE: usize = 64 * 1024;

/// Fresh stack size when a recursive tree edge reaches [`TREE_STACK_RED_ZONE`].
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
/// at least [`TREE_STACK_RED_ZONE`] bytes remain (128 KiB in debug builds,
/// 64 KiB in release builds). Otherwise it grows into a 1 MiB auxiliary stack
/// segment through `stacker::grow`. On `wasm32`, `body` runs directly on the
/// host stack.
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

/// Run one tree step on the host stack on `wasm32`.
#[cfg(target_arch = "wasm32")]
#[inline(always)]
#[requires(true)]
#[ensures(true)]
pub fn with_tree_stack<R>(body: impl FnOnce() -> R) -> R {
    body()
}

/// Run one unit-returning tree step on a stack that can hold the next frame.
///
/// The cold path passes `body` as `&mut dyn FnMut()` so unit traversals do not
/// allocate `Option` storage or an adapter closure.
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
#[derive(Debug, PrettyDebug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chain<E, Links> {
    pub first: E,
    pub links: Links,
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

/// Single-pass count of total and missing recovery error slots in a subtree.
#[invariant(*missing <= *total, "missing recovery slots cannot exceed total recovery slots")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecoverySlotCounts {
    pub total: usize,
    pub missing: usize,
}

impl RecoverySlotCounts {
    #[requires(true)]
    #[ensures(ret.total == 0 && ret.missing == 0)]
    pub fn zero() -> Self {
        new!(RecoverySlotCounts {
            total: 0,
            missing: 0,
        })
    }

    #[requires(missing <= total)]
    #[ensures(ret.total == total && ret.missing == missing)]
    pub fn new(total: usize, missing: usize) -> Self {
        new!(RecoverySlotCounts { total, missing })
    }

    #[requires(true)]
    #[ensures(ret + self.missing == self.total)]
    pub fn invalid(&self) -> usize {
        self.total - self.missing
    }
}

impl std::ops::Add for RecoverySlotCounts {
    type Output = Self;

    #[requires(true)]
    #[ensures(ret.total == self.total + rhs.total && ret.missing == self.missing + rhs.missing)]
    fn add(self, rhs: Self) -> Self::Output {
        new!(RecoverySlotCounts {
            total: self.total + rhs.total,
            missing: self.missing + rhs.missing,
        })
    }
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
    #[ensures(true)]
    fn recovery_slot_counts(&self) -> RecoverySlotCounts {
        let missing = self.missing_error_slots();
        let total = self.recovery_error_slots();
        RecoverySlotCounts::new(total, missing)
    }

    #[requires(true)]
    #[ensures(true)]
    fn invalid_error_slots(&self) -> usize {
        self.recovery_slot_counts().invalid()
    }

    #[requires(true)]
    #[ensures(true)]
    fn unconsumed_missing_error_slots(&self) -> usize {
        self.missing_error_slots()
    }

    #[requires(true)]
    #[ensures(true)]
    fn is_unconsumed_missing_error(&self) -> bool {
        let counts = self.recovery_slot_counts();
        counts.total > 0 && counts.total == counts.missing
    }
}

#[contract_trait]
pub trait TreeModelNode: Copy {
    type RecoveryItem: RecoveryItemState + Serialize;
}

/// Visitor for the JSON representation of a recovery item payload.
#[contract_trait]
pub trait RecoveryItemJsonVisitor {
    type Handle;
    type Word;

    #[requires(true)]
    #[ensures(true)]
    fn serialize<T: Serialize>(&mut self, value: &T) -> Option<Self::Handle>;

    #[requires(true)]
    #[ensures(true)]
    fn word(&mut self, word: &Self::Word) -> Option<Self::Handle>;

    #[requires(true)]
    #[ensures(true)]
    fn array(&mut self, items: Vec<Self::Handle>) -> Self::Handle;

    #[requires(true)]
    #[ensures(true)]
    fn object(&mut self, fields: Vec<(String, Self::Handle)>) -> Self::Handle;
}

#[contract_trait]
pub trait RecoveryItemState {
    type JsonWord;

    #[requires(true)]
    #[ensures(true)]
    fn recovery_item_kind(&self) -> RecoveryItemKind;

    /// Visit the payload that needs a non-recursive JSON encoder.
    #[requires(true)]
    #[ensures(true)]
    fn visit_json_payload<V>(&self, _visitor: &mut V) -> Option<V::Handle>
    where
        V: RecoveryItemJsonVisitor<Word = Self::JsonWord>,
    {
        None
    }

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

#[invariant(::Valid(_) => true)]
#[invariant(::Error(_) => true)]
#[derive(Debug, PrettyDebug, Clone, PartialEq, Eq)]
pub enum Recovered<T, E> {
    Valid(Box<T>),
    Error(E),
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
        match self {
            Self::Valid(value) => value.recovery_error_slots(),
            Self::Error(_) => 1,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn missing_error_slots(&self) -> usize {
        match self {
            Self::Valid(value) => value.missing_error_slots(),
            Self::Error(item) => {
                usize::from(item.recovery_item_kind() == RecoveryItemKind::Missing)
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn recovery_slot_counts(&self) -> RecoverySlotCounts {
        match self {
            Self::Valid(value) => value.recovery_slot_counts(),
            Self::Error(item) => RecoverySlotCounts::new(
                1,
                usize::from(item.recovery_item_kind() == RecoveryItemKind::Missing),
            ),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn invalid_error_slots(&self) -> usize {
        self.recovery_slot_counts().invalid()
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
        self.as_ref().recovery_error_slots()
    }

    #[requires(true)]
    #[ensures(true)]
    fn missing_error_slots(&self) -> usize {
        self.as_ref().missing_error_slots()
    }

    #[requires(true)]
    #[ensures(true)]
    fn recovery_slot_counts(&self) -> RecoverySlotCounts {
        self.as_ref().recovery_slot_counts()
    }

    #[requires(true)]
    #[ensures(true)]
    fn invalid_error_slots(&self) -> usize {
        self.as_ref().invalid_error_slots()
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
        self.as_ref().recovery_error_slots()
    }

    #[requires(true)]
    #[ensures(true)]
    fn missing_error_slots(&self) -> usize {
        self.as_ref().missing_error_slots()
    }

    #[requires(true)]
    #[ensures(true)]
    fn recovery_slot_counts(&self) -> RecoverySlotCounts {
        self.as_ref().recovery_slot_counts()
    }

    #[requires(true)]
    #[ensures(true)]
    fn invalid_error_slots(&self) -> usize {
        self.as_ref().invalid_error_slots()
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
        self.as_ref()
            .map_or(0, RecoveredFieldState::recovery_error_slots)
    }

    #[requires(true)]
    #[ensures(true)]
    fn missing_error_slots(&self) -> usize {
        self.as_ref()
            .map_or(0, RecoveredFieldState::missing_error_slots)
    }

    #[requires(true)]
    #[ensures(true)]
    fn recovery_slot_counts(&self) -> RecoverySlotCounts {
        self.as_ref().map_or_else(
            RecoverySlotCounts::zero,
            RecoveredFieldState::recovery_slot_counts,
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn invalid_error_slots(&self) -> usize {
        self.as_ref()
            .map_or(0, RecoveredFieldState::invalid_error_slots)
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

    #[requires(true)]
    #[ensures(true)]
    fn recovery_slot_counts(&self) -> RecoverySlotCounts {
        self.iter().fold(RecoverySlotCounts::zero(), |acc, item| {
            acc + item.recovery_slot_counts()
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn invalid_error_slots(&self) -> usize {
        self.recovery_slot_counts().invalid()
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

    #[requires(true)]
    #[ensures(true)]
    fn recovery_slot_counts(&self) -> RecoverySlotCounts {
        self.iter().fold(RecoverySlotCounts::zero(), |acc, item| {
            acc + item.recovery_slot_counts()
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn invalid_error_slots(&self) -> usize {
        self.recovery_slot_counts().invalid()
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

    #[requires(true)]
    #[ensures(true)]
    fn recovery_slot_counts(&self) -> RecoverySlotCounts {
        self.iter().fold(RecoverySlotCounts::zero(), |acc, item| {
            acc + item.recovery_slot_counts()
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn invalid_error_slots(&self) -> usize {
        self.recovery_slot_counts().invalid()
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
        self.first.recovery_error_slots() + self.links.recovery_error_slots()
    }

    #[requires(true)]
    #[ensures(true)]
    fn missing_error_slots(&self) -> usize {
        self.first.missing_error_slots() + self.links.missing_error_slots()
    }

    #[requires(true)]
    #[ensures(true)]
    fn recovery_slot_counts(&self) -> RecoverySlotCounts {
        self.first.recovery_slot_counts() + self.links.recovery_slot_counts()
    }

    #[requires(true)]
    #[ensures(true)]
    fn invalid_error_slots(&self) -> usize {
        self.recovery_slot_counts().invalid()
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
                0usize $(+ self.$index.recovery_error_slots())+
            }

            #[requires(true)]
            #[ensures(true)]
            fn missing_error_slots(&self) -> usize {
                0usize $(+ self.$index.missing_error_slots())+
            }

            #[requires(true)]
            #[ensures(true)]
            fn recovery_slot_counts(&self) -> RecoverySlotCounts {
                RecoverySlotCounts::zero() $(+ self.$index.recovery_slot_counts())+
            }

            #[requires(true)]
            #[ensures(true)]
            fn unconsumed_missing_error_slots(&self) -> usize {
                0usize $(+ self.$index.unconsumed_missing_error_slots())+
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
    type JsonWord = ();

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

    #[requires(true)]
    #[ensures(true)]
    pub fn try_into_valid_with<V>(
        self,
        path: &mut TreePath,
        convert: impl FnOnce(T, &mut TreePath) -> Result<V, RecoveryConversionError<E>>,
    ) -> Result<V, RecoveryConversionError<E>> {
        match self {
            Self::Valid(value) => convert(*value, path),
            Self::Error(item) => Err(RecoveryConversionError::new(path.clone(), item)),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn try_into_valid_boxed_with<V>(
        self,
        path: &mut TreePath,
        convert: impl FnOnce(Box<T>, &mut TreePath) -> Result<V, RecoveryConversionError<E>>,
    ) -> Result<V, RecoveryConversionError<E>> {
        match self {
            Self::Valid(value) => convert(value, path),
            Self::Error(item) => Err(RecoveryConversionError::new(path.clone(), item)),
        }
    }
}

/// Shared AST error node carrying a single recovery item `E`.
///
/// Serializes in model JSON as `{"Error": item}`.
#[invariant(true)]
#[derive(Debug, PrettyDebug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryError<E> {
    pub item: E,
}

impl<E> RecoveryError<E> {
    #[requires(true)]
    #[ensures(true)]
    pub const fn new(item: E) -> Self {
        Self { item }
    }

    #[requires(true)]
    #[ensures(true)]
    pub const fn item(&self) -> &E {
        &self.item
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn into_item(self) -> E {
        self.item
    }
}

impl<E> From<E> for RecoveryError<E> {
    #[requires(true)]
    #[ensures(true)]
    fn from(item: E) -> Self {
        Self::new(item)
    }
}

#[contract_trait]
impl<E: RecoveryItemState> RecoveredFieldState for RecoveryError<E> {
    #[requires(true)]
    #[ensures(ret == 1)]
    fn recovery_error_slots(&self) -> usize {
        1
    }

    #[requires(true)]
    #[ensures(ret <= 1)]
    fn missing_error_slots(&self) -> usize {
        usize::from(self.item.recovery_item_kind() == RecoveryItemKind::Missing)
    }

    #[requires(true)]
    #[ensures(ret.total == 1 && ret.missing <= 1)]
    fn recovery_slot_counts(&self) -> RecoverySlotCounts {
        RecoverySlotCounts::new(
            1,
            usize::from(self.item.recovery_item_kind() == RecoveryItemKind::Missing),
        )
    }

    #[requires(true)]
    #[ensures(ret <= 1)]
    fn invalid_error_slots(&self) -> usize {
        usize::from(self.item.recovery_item_kind() == RecoveryItemKind::Invalid)
    }
}

/// Heap-allocated prefix errors paired with a completed field payload.
///
/// Non-emptiness of `prefix` is enforced by `Vec1`.
#[invariant(true)]
#[derive(Debug, PrettyDebug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrefixedField<T, E> {
    pub prefix: Vec1<RecoveryError<E>>,
    pub value: T,
}

/// Stored field value in a generated recovered product.
///
/// Clean fields add no heap allocation; prefixed fields allocate `prefix` and
/// `value` together on the heap.
#[invariant(::Clean(_) => true)]
#[invariant(::Prefixed(_) => true)]
#[derive(Debug, PrettyDebug, Clone, PartialEq, Eq)]
pub enum RecoveredField<T, E> {
    Clean(T),
    Prefixed(Box<PrefixedField<T, E>>),
}

impl<T, E> RecoveredField<T, E> {
    #[requires(true)]
    #[ensures(ret.is_clean())]
    pub fn clean(value: T) -> Self {
        Self::Clean(value)
    }

    #[requires(true)]
    #[ensures(ret.has_prefix())]
    pub fn prefixed(prefix: Vec1<RecoveryError<E>>, value: T) -> Self {
        Self::Prefixed(Box::new(PrefixedField { prefix, value }))
    }

    #[requires(true)]
    #[ensures(ret.has_prefix() == !old(prefix.is_empty()))]
    pub fn from_parts(prefix: Vec<RecoveryError<E>>, value: T) -> Self {
        match Vec1::try_from_vec(prefix) {
            Ok(prefix) => Self::prefixed(prefix, value),
            Err(_) => Self::clean(value),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn with_prepended_prefix(self, head: impl IntoIterator<Item = RecoveryError<E>>) -> Self {
        let mut combined: Vec<RecoveryError<E>> = head.into_iter().collect();
        if combined.is_empty() {
            return self;
        }
        match self {
            Self::Clean(value) => Self::from_parts(combined, value),
            Self::Prefixed(prefixed) => {
                let PrefixedField { prefix, value } = *prefixed;
                combined.extend(prefix);
                Self::from_parts(combined, value)
            }
        }
    }

    #[requires(true)]
    #[ensures(ret == matches!(self, Self::Clean(_)))]
    pub const fn is_clean(&self) -> bool {
        matches!(self, Self::Clean(_))
    }

    #[requires(true)]
    #[ensures(ret == matches!(self, Self::Prefixed(_)))]
    pub const fn has_prefix(&self) -> bool {
        matches!(self, Self::Prefixed(_))
    }

    #[requires(true)]
    #[ensures(ret.is_empty() == self.is_clean())]
    pub fn prefix(&self) -> &[RecoveryError<E>] {
        match self {
            Self::Clean(_) => &[],
            Self::Prefixed(prefixed) => prefixed.prefix.as_slice(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn payload(&self) -> &T {
        match self {
            Self::Clean(value) => value,
            Self::Prefixed(prefixed) => &prefixed.value,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn payload_mut(&mut self) -> &mut T {
        match self {
            Self::Clean(value) => value,
            Self::Prefixed(prefixed) => &mut prefixed.value,
        }
    }

    #[requires(true)]
    #[ensures(ret.is_some() == self.is_clean())]
    pub fn clean_payload(&self) -> Option<&T> {
        match self {
            Self::Clean(value) => Some(value),
            Self::Prefixed(_) => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn into_payload(self) -> T {
        match self {
            Self::Clean(value) => value,
            Self::Prefixed(prefixed) => prefixed.value,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn into_parts(self) -> (Option<Vec1<RecoveryError<E>>>, T) {
        match self {
            Self::Clean(value) => (None, value),
            Self::Prefixed(prefixed) => {
                let PrefixedField { prefix, value } = *prefixed;
                (Some(prefix), value)
            }
        }
    }

    #[requires(true)]
    #[ensures(ret.has_prefix() == old(self.has_prefix()))]
    pub fn map<U>(self, map_payload: impl FnOnce(T) -> U) -> RecoveredField<U, E> {
        match self {
            Self::Clean(value) => RecoveredField::Clean(map_payload(value)),
            Self::Prefixed(prefixed) => {
                let PrefixedField { prefix, value } = *prefixed;
                RecoveredField::Prefixed(Box::new(PrefixedField {
                    prefix,
                    value: map_payload(value),
                }))
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn try_into_valid_with<V>(
        self,
        path: &mut TreePath,
        convert: impl FnOnce(T, &mut TreePath) -> Result<V, RecoveryConversionError<E>>,
    ) -> Result<V, RecoveryConversionError<E>> {
        match self {
            Self::Clean(value) => convert(value, path),
            Self::Prefixed(prefixed) => {
                let mut errors = prefixed.prefix.into_vec();
                let first = errors.remove(0).into_item();
                let mut error_path = path.clone();
                error_path.push(TreePathStep::field_prefix(0));
                Err(RecoveryConversionError::new(error_path, first))
            }
        }
    }
}

#[contract_trait]
impl<T, E> RecoveredFieldState for RecoveredField<T, E>
where
    T: RecoveredFieldState,
    E: RecoveryItemState,
{
    #[requires(true)]
    #[ensures(true)]
    fn recovery_error_slots(&self) -> usize {
        self.prefix().len() + self.payload().recovery_error_slots()
    }

    #[requires(true)]
    #[ensures(true)]
    fn missing_error_slots(&self) -> usize {
        self.prefix()
            .iter()
            .filter(|err| err.item.recovery_item_kind() == RecoveryItemKind::Missing)
            .count()
            + self.payload().missing_error_slots()
    }

    #[requires(true)]
    #[ensures(true)]
    fn recovery_slot_counts(&self) -> RecoverySlotCounts {
        let prefix = self.prefix();
        let prefix_missing = prefix
            .iter()
            .filter(|err| err.item.recovery_item_kind() == RecoveryItemKind::Missing)
            .count();
        RecoverySlotCounts::new(prefix.len(), prefix_missing)
            + self.payload().recovery_slot_counts()
    }

    #[requires(true)]
    #[ensures(true)]
    fn invalid_error_slots(&self) -> usize {
        self.recovery_slot_counts().invalid()
    }
}

/// Product-level trailing recovery items owned by a rule with no following stored field.
///
/// Empty lists occupy one pointer word (`None`) and allocate only on damage.
#[invariant(true)]
#[derive(Clone, PartialEq, Eq)]
pub struct NodeTrailing<E>(Option<Box<Vec1<RecoveryError<E>>>>);

impl<E: fmt::Debug> fmt::Debug for NodeTrailing<E> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_list().entries(self.as_slice()).finish()
    }
}

impl<E> Default for NodeTrailing<E> {
    #[requires(true)]
    #[ensures(ret.is_empty())]
    fn default() -> Self {
        Self::empty()
    }
}

impl<E> NodeTrailing<E> {
    #[requires(true)]
    #[ensures(ret.is_empty())]
    pub const fn empty() -> Self {
        Self(None)
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn from_errors(errors: Vec1<RecoveryError<E>>) -> Self {
        Self(Some(Box::new(errors)))
    }

    #[requires(true)]
    #[ensures(ret.is_empty() == old(errors.is_empty()))]
    pub fn from_vec(errors: Vec<RecoveryError<E>>) -> Self {
        match Vec1::try_from_vec(errors) {
            Ok(errors) => Self::from_errors(errors),
            Err(_) => Self::empty(),
        }
    }

    #[requires(true)]
    #[ensures(ret == self.0.is_none())]
    pub const fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn len(&self) -> usize {
        self.0.as_ref().map_or(0, |errors| errors.len())
    }

    #[requires(true)]
    #[ensures(ret.len() == self.len())]
    pub fn as_slice(&self) -> &[RecoveryError<E>] {
        self.0.as_ref().map_or(&[], |errors| errors.as_slice())
    }

    #[requires(true)]
    #[ensures(!self.is_empty())]
    pub fn push(&mut self, error: RecoveryError<E>) {
        match &mut self.0 {
            Some(errors) => errors.push(error),
            None => self.0 = Some(Box::new(Vec1::new(error))),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn extend(&mut self, incoming: impl IntoIterator<Item = RecoveryError<E>>) {
        for error in incoming {
            self.push(error);
        }
    }

    #[requires(true)]
    #[ensures(ret.len() == old(self.len()))]
    pub fn into_vec(self) -> Vec<RecoveryError<E>> {
        self.0.map_or_else(Vec::new, |errors| (*errors).into_vec())
    }

    #[requires(true)]
    #[ensures(ret.is_ok() == old(self.is_empty()))]
    pub fn try_into_valid(self, path: &mut TreePath) -> Result<(), RecoveryConversionError<E>> {
        let Some(errors) = self.0 else {
            return Ok(());
        };
        let mut errors = (*errors).into_vec();
        let first = errors.remove(0).into_item();
        let mut error_path = path.clone();
        error_path.push(TreePathStep::node_trailing(0));
        Err(RecoveryConversionError::new(error_path, first))
    }
}

impl<E> std::ops::Deref for NodeTrailing<E> {
    type Target = [RecoveryError<E>];

    #[requires(true)]
    #[ensures(ret.len() == self.len())]
    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}

impl<'a, E> IntoIterator for &'a NodeTrailing<E> {
    type Item = &'a RecoveryError<E>;
    type IntoIter = std::slice::Iter<'a, RecoveryError<E>>;

    #[requires(true)]
    #[ensures(ret.len() == self.len())]
    fn into_iter(self) -> Self::IntoIter {
        self.as_slice().iter()
    }
}

impl<E> IntoIterator for NodeTrailing<E> {
    type Item = RecoveryError<E>;
    type IntoIter = std::vec::IntoIter<RecoveryError<E>>;

    #[requires(true)]
    #[ensures(ret.len() == old(self.len()))]
    fn into_iter(self) -> Self::IntoIter {
        self.into_vec().into_iter()
    }
}

#[contract_trait]
impl<E: pretty_debug::PrettyDebug> pretty_debug::PrettyDebug for NodeTrailing<E> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt_pretty(&self, out: &mut pretty_debug::PrettyDebugWriter<'_>) -> fmt::Result {
        self.as_slice().fmt_pretty(out)
    }
}

#[contract_trait]
impl<E: RecoveryItemState> RecoveredFieldState for NodeTrailing<E> {
    #[requires(true)]
    #[ensures(ret == self.len())]
    fn recovery_error_slots(&self) -> usize {
        self.len()
    }

    #[requires(true)]
    #[ensures(ret <= self.len())]
    fn missing_error_slots(&self) -> usize {
        self.as_slice()
            .iter()
            .filter(|err| err.item.recovery_item_kind() == RecoveryItemKind::Missing)
            .count()
    }

    #[requires(true)]
    #[ensures(ret.total == self.len() && ret.missing <= self.len())]
    fn recovery_slot_counts(&self) -> RecoverySlotCounts {
        RecoverySlotCounts::new(self.len(), self.missing_error_slots())
    }

    #[requires(true)]
    #[ensures(ret <= self.len())]
    fn invalid_error_slots(&self) -> usize {
        self.as_slice()
            .iter()
            .filter(|err| err.item.recovery_item_kind() == RecoveryItemKind::Invalid)
            .count()
    }
}

/// First recovery error encountered in walk order when converting a recovered tree to strict.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryConversionError<E> {
    pub path: TreePath,
    pub item: E,
}

impl<E> RecoveryConversionError<E> {
    #[requires(true)]
    #[ensures(ret.path.len() == old(path.len()))]
    pub fn new(path: TreePath, item: E) -> Self {
        Self { path, item }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn path(&self) -> &TreePath {
        &self.path
    }
}

impl<E> fmt::Display for RecoveryConversionError<E> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "recovered tree error item at {}", self.path)
    }
}

impl<E: fmt::Debug> std::error::Error for RecoveryConversionError<E> {}

#[invariant(::Field => name.as_ref().is_none_or(|name| !name.is_empty()))]
#[invariant(::SequenceIndex(_) => true)]
#[invariant(::FieldPrefix(_) => true)]
#[invariant(::NodeTrailing(_) => true)]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "kebab-case")]
pub enum TreePathStep {
    Field { name: Option<String>, index: usize },
    SequenceIndex(usize),
    FieldPrefix(usize),
    NodeTrailing(usize),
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

    #[requires(true)]
    #[ensures(ret.as_field_prefix() == Some(index))]
    pub fn field_prefix(index: usize) -> Self {
        new!(TreePathStep::FieldPrefix(index))
    }

    #[requires(true)]
    #[ensures(ret.as_node_trailing() == Some(index))]
    pub fn node_trailing(index: usize) -> Self {
        new!(TreePathStep::NodeTrailing(index))
    }

    #[requires(name.is_none_or(|name| !name.is_empty()))]
    #[ensures(true)]
    pub fn is_field(&self, name: Option<&str>, index: usize) -> bool {
        match self.as_data() {
            data!(TreePathStep::Field {
                name: field_name,
                index: field_index,
            }) => field_name.as_deref() == name && *field_index == index,
            data!(TreePathStep::SequenceIndex(_))
            | data!(TreePathStep::FieldPrefix(_))
            | data!(TreePathStep::NodeTrailing(_)) => false,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn as_sequence_index(&self) -> Option<usize> {
        match self.as_data() {
            data!(TreePathStep::SequenceIndex(index)) => Some(*index),
            data!(TreePathStep::Field { .. })
            | data!(TreePathStep::FieldPrefix(_))
            | data!(TreePathStep::NodeTrailing(_)) => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn as_field_prefix(&self) -> Option<usize> {
        match self.as_data() {
            data!(TreePathStep::FieldPrefix(index)) => Some(*index),
            data!(TreePathStep::Field { .. })
            | data!(TreePathStep::SequenceIndex(_))
            | data!(TreePathStep::NodeTrailing(_)) => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn as_node_trailing(&self) -> Option<usize> {
        match self.as_data() {
            data!(TreePathStep::NodeTrailing(index)) => Some(*index),
            data!(TreePathStep::Field { .. })
            | data!(TreePathStep::SequenceIndex(_))
            | data!(TreePathStep::FieldPrefix(_)) => None,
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
                data!(TreePathStep::FieldPrefix(index)) => write!(formatter, "<prefix:{index}>")?,
                data!(TreePathStep::NodeTrailing(index)) => {
                    if wrote_field {
                        formatter.write_str(".")?;
                    }
                    write!(formatter, "<trailing:{index}>")?;
                    wrote_field = true;
                }
            }
        }
        Ok(())
    }
}

#[invariant(
    name.is_none_or(|name| !name.is_empty())
        && positional_name.is_none_or(|name| !name.is_empty())
        && (name.is_none() || positional_name.is_none()),
    "a field has at most one non-empty name"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldRef {
    /// Label used in the tree, when the field is named.
    pub name: Option<&'static str>,
    positional_name: Option<&'static str>,
    pub index: usize,
    pub primary: bool,
}

impl FieldRef {
    #[requires(name.is_none_or(|name| !name.is_empty()))]
    #[ensures(ret.name == name && ret.positional_name.is_none())]
    #[ensures(ret.index == index)]
    #[ensures(ret.primary == primary)]
    pub fn new(name: Option<&'static str>, index: usize, primary: bool) -> Self {
        new!(FieldRef {
            name,
            positional_name: None,
            index,
            primary,
        })
    }

    #[requires(!name.is_empty())]
    #[ensures(ret.name.is_none() && ret.positional_name.is_some_and(|actual| std::ptr::eq(actual, name)))]
    #[ensures(ret.index == index && ret.primary == primary)]
    pub fn positional_with_name(name: &'static str, index: usize, primary: bool) -> Self {
        new!(FieldRef {
            name: None,
            positional_name: Some(name),
            index,
            primary,
        })
    }

    /// Model name, including for positional fields with an explicit name.
    #[requires(true)]
    #[ensures(ret.is_some() == (self.name.is_some() || self.positional_name.is_some()))]
    pub fn declared_name(&self) -> Option<&'static str> {
        self.name.or(self.positional_name)
    }
}

#[contract_trait]
pub trait TreeVisitor<'tree> {
    type Node: Copy + TreeModelNode;
    type Atom: Copy;

    /// A bounded visitor returns `Break` from its first rejected event onward.
    /// Generated walks check this after every node, field, sequence and atom event.
    /// After `Break`, the walk calls no further event, including no exit events for open frames.
    #[requires(true)]
    #[ensures(true)]
    fn visit_status(&self) -> ControlFlow<(), ()> {
        ControlFlow::Continue(())
    }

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
    fn enter_sequence_element(&mut self, _index: usize) {}

    #[requires(true)]
    #[ensures(true)]
    fn exit_sequence_element(&mut self, _index: usize) {}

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
    fn visit_recovered_error(&mut self, _item: &'tree <Self::Node as TreeModelNode>::RecoveryItem) {
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_field_prefix_error(
        &mut self,
        _index: usize,
        item: &'tree <Self::Node as TreeModelNode>::RecoveryItem,
    ) {
        self.visit_recovered_error(item);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_node_trailing_error(
        &mut self,
        _index: usize,
        item: &'tree <Self::Node as TreeModelNode>::RecoveryItem,
    ) {
        self.visit_recovered_error(item);
    }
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
        type JsonWord = ();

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
    pub enum RecoveryTreeItem {
        Missing,
        Invalid,
    }

    #[contract_trait]
    impl RecoveryItemState for RecoveryTreeItem {
        type JsonWord = ();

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
    struct StopAfterFirstAtom {
        atoms: usize,
    }

    impl<'tree> TreeVisitor<'tree> for StopAfterFirstAtom {
        type Node = NodeRef<'tree>;
        type Atom = AtomRef<'tree>;

        #[requires(true)]
        #[ensures(true)]
        fn visit_status(&self) -> ControlFlow<(), ()> {
            if self.atoms == 0 {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            }
        }

        #[requires(true)]
        #[ensures(true)]
        fn visit_atom(&mut self, _atom: Self::Atom) {
            self.atoms += 1;
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fallible_walk_stops_the_sequence_loop_at_the_first_break() {
        let mut visitor = StopAfterFirstAtom::default();
        assert_eq!(
            sample_pair_node().try_visit_in_order(&mut visitor),
            ControlFlow::Break(())
        );
        assert_eq!(visitor.atoms, 1);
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
            text: recovered::RecoveredField::clean(recovered::Recovered::valid(text.to_owned())),
            trailing: recovered::NodeTrailing::empty(),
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

    #[expensive_invariant(events.borrow().iter().all(|event| !event.is_empty()))]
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

    #[expensive_invariant(events.borrow().iter().all(|event| !event.is_empty()))]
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
    fn recursive_walker_visits_field_prefix_errors_before_value() {
        let tree = recovered::LeafNode {
            text: recovered::RecoveredField::prefixed(
                vec1::vec1![
                    recovered::RecoveryError::new(RecoveryTreeItem::Missing),
                    recovered::RecoveryError::new(RecoveryTreeItem::Invalid),
                ],
                recovered::Recovered::valid("leaf".to_owned()),
            ),
            trailing: recovered::NodeTrailing::empty(),
        };
        let mut walker = RecoveredRecordingWalker::default();
        recovered::TreeWalkable::walk_with(&tree, &mut walker);

        assert_eq!(
            walker.events.borrow().as_slice(),
            ["leaf", "error:Missing", "error:Invalid", "atom:leaf"].as_slice()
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
        let mut many = recovered.many.into_parts().1;
        many.push(recovered::Recovered::error(RecoveryTreeItem::Missing));
        recovered.many = recovered::RecoveredField::clean(many);
        let mut aliases = recovered.aliases.into_parts().1;
        aliases.push(recovered::Recovered::error(RecoveryTreeItem::Invalid));
        recovered.aliases = recovered::RecoveredField::clean(aliases);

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
            first: recovered::RecoveredField::clean(recovered_leaf("first")),
            ignored: recovered::RecoveredField::clean(recovered::Recovered::valid(
                "ignored".to_owned(),
            )),
            rest: recovered::RecoveredField::clean(None),
            many: recovered::RecoveredField::clean(vec![recovered_leaf("many")]),
            aliases: recovered::RecoveredField::clean(vec![recovered_leaf("aliases")]),
            alias: recovered::RecoveredField::clean(Some(recovered_leaf("alias"))),
            vec1: recovered::RecoveredField::clean(Vec1::new(recovered_leaf("vec1"))),
            small: recovered::RecoveredField::clean(SmallVec::from_vec(vec![recovered_leaf(
                "small",
            )])),
            trailing: recovered::NodeTrailing::empty(),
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

        let round_trip: TreePath = serde_json::from_value(value).expect("path deserializes");
        assert_eq!(round_trip, path);
    }
}
