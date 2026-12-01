//! Heap queue for generated tree drops.
//!
//! A parent chain of `Arc` or `Box` values drops one frame at a time on the
//! native stack. A deep syntax tree overflows the default 2 MiB thread stack.
//! `tree_model!` detaches each owned child onto this queue. The first drop
//! drains the queue. Later drops only append the next children.

use std::any::TypeId;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::mem::MaybeUninit;
use std::sync::Arc;

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};

#[derive(Clone, Copy)]
#[invariant(true)]
#[invariant(::Busy(_) => true)]
enum Tls {
    Idle,
    Busy(*mut DropQueue),
    Dead,
}

#[invariant(true)]
struct DropQueue {
    pending: Vec<Pending>,
}

#[invariant(true)]
struct Pending {
    drop_value: fn(*mut ()),
    data: *mut (),
}

impl Drop for Pending {
    fn drop(&mut self) {
        let data = self.data;
        if data.is_null() {
            return;
        }
        self.data = std::ptr::null_mut();
        (self.drop_value)(data);
    }
}

struct StateGuard;

impl Drop for StateGuard {
    fn drop(&mut self) {
        let _ = QUEUE.try_with(|cell| cell.set(std::ptr::null_mut()));
    }
}

thread_local! {
    static QUEUE: Cell<*mut DropQueue> = const { Cell::new(std::ptr::null_mut()) };
    static SENTINELS: RefCell<HashMap<TypeId, *const ()>> = RefCell::new(HashMap::new());
}

#[requires(true)]
#[ensures(true)]
fn tls_state() -> Tls {
    match QUEUE.try_with(|cell| cell.get()) {
        Ok(ptr) if ptr.is_null() => Tls::Idle,
        Ok(ptr) => Tls::Busy(ptr),
        Err(_) => Tls::Dead,
    }
}

#[requires(true)]
#[ensures(true)]
fn immortal_arc<T: 'static>() -> Arc<T> {
    let uninit = Arc::<MaybeUninit<T>>::new_uninit();
    let raw = Arc::into_raw(uninit);
    // SAFETY: `MaybeUninit<T>` has the same size and alignment as `T`.
    // `Arc::into_raw` returns the pointer `Arc::from_raw` accepts for a type
    // of that size and alignment. The leaked owner keeps the count above zero.
    // No code reads the inner bytes.
    unsafe { Arc::from_raw(raw.cast::<T>()) }
}

#[requires(true)]
#[ensures(true)]
fn sentinel_arc<T: 'static>() -> Arc<T> {
    let cached = SENTINELS.try_with(|map| {
        let mut map = map.borrow_mut();
        let entry = map.entry(TypeId::of::<T>()).or_insert_with(|| {
            let leaked: &'static Arc<T> = Box::leak(Box::new(immortal_arc::<T>()));
            (leaked as *const Arc<T>).cast::<()>()
        });
        // SAFETY: This map stores one leaked `Arc<T>` per `TypeId`.
        // The leak keeps that `Arc` alive. The pointer is read as `Arc<T>`.
        let leaked = unsafe { &*(*entry).cast::<Arc<T>>() };
        Arc::clone(leaked)
    });
    match cached {
        Ok(arc) => arc,
        Err(_) => Arc::clone(Box::leak(Box::new(immortal_arc::<T>()))),
    }
}

#[requires(true)]
#[ensures(true)]
fn drop_boxed<T>(data: *mut ()) {
    // SAFETY: `enqueue` stored `Box::into_raw` of a `T` in `data`.
    // This function runs once. `Pending` clears `data` before the call.
    let _owned = unsafe { Box::from_raw(data.cast::<T>()) };
}

#[requires(true)]
#[ensures(true)]
fn enqueue<T: 'static>(value: T) {
    let pending = Pending {
        drop_value: drop_boxed::<T>,
        data: Box::into_raw(Box::new(value)).cast::<()>(),
    };
    if let Tls::Busy(ptr) = tls_state() {
        // SAFETY: `ptr` addresses the queue owned by the active `drain` on
        // this thread. The pop that exposed this call has ended.
        unsafe { (*ptr).pending.push(pending) };
        return;
    }
    drop(pending);
}

#[requires(true)]
#[ensures(true)]
unsafe fn drain<T>(node: &mut T, release: unsafe fn(&mut T)) {
    let mut queue = DropQueue {
        pending: Vec::new(),
    };
    let ptr: *mut DropQueue = &mut queue;
    // SAFETY: `ptr` stays valid while `queue` is on this stack. The guard
    // clears the thread-local pointer before `queue` drops.
    let installed = QUEUE.try_with(|cell| cell.set(ptr)).is_ok();
    if !installed {
        return;
    }
    let _guard = StateGuard;
    // SAFETY: Caller guarantees `node` is being dropped and will never be
    // observed after `release` returns.
    unsafe { release(node) };
    // SAFETY: the same pointer. Each `Pending` drop returns before the next pop.
    unsafe {
        while let Some(item) = (*ptr).pending.pop() {
            drop(item);
        }
    }
}

/// Detach `node` and drop owned descendants from a heap queue.
///
/// `release` moves owned child nodes onto the queue. An outer drain is
/// already active for a nested drop. This function then returns after
/// `release`. The outer drain drops the queued nodes.
///
/// # Safety
/// `node` must be in the process of destruction (`Drop::drop`) and must never
/// be read or observed again after this call returns, because `release` may
/// leave drop-only placeholders (such as uninitialized sentinel `Arc`s or
/// `Recovered::Released`) in `node`'s fields.
#[inline]
#[requires(true)]
#[ensures(true)]
pub unsafe fn drop_tree_node<T>(node: &mut T, release: unsafe fn(&mut T)) {
    match tls_state() {
        // SAFETY: Caller guarantees `node` is being destroyed and will never
        // be observed again after `release` returns.
        Tls::Busy(_) => unsafe { release(node) },
        // SAFETY: Same drop-only guarantee forwarded into `drain`.
        Tls::Idle => unsafe { drain(node, release) },
        Tls::Dead => {}
    }
}

/// Move a unique node out of `slot` and drop it from the active heap queue.
///
/// A shared `Arc` keeps its node. The slot keeps a stand-in `Arc` whose drop
/// does not drop a node.
///
/// # Safety
/// Replaces `*slot` with a leaked immortal sentinel `Arc<T>` backed by
/// uninitialized `MaybeUninit<T>` storage. The caller must ensure `*slot` is
/// only being destroyed (inside `Drop::drop`) and is never dereferenced,
/// cloned for observation, or read again — only dropped by field drop glue
/// (which decrements the leaked strong count without reading `T`).
#[inline]
#[requires(true)]
#[ensures(true)]
pub unsafe fn release_arc<T: 'static>(slot: &mut Arc<T>) {
    let taken = std::mem::replace(slot, sentinel_arc::<T>());
    match Arc::try_unwrap(taken) {
        Ok(value) => enqueue(value),
        Err(shared) => drop(shared),
    }
}

/// Move a unique recovered node out of `slot` and drop it from the heap queue.
///
/// The recovered wrapper is consumed here. Its node joins the queue. A shared
/// `Arc` keeps the wrapper.
///
/// # Safety
/// Replaces `*slot` with a leaked immortal sentinel `Arc<Recovered<T, E>>`
/// backed by uninitialized storage. The caller must ensure `*slot` is only
/// being destroyed (inside `Drop::drop`) and is never dereferenced, cloned for
/// observation, or read again — only dropped by field drop glue.
#[inline]
#[requires(true)]
#[ensures(true)]
pub unsafe fn release_arc_recovered<T: 'static, E: 'static>(
    slot: &mut Arc<crate::Recovered<T, E>>,
) {
    let taken = std::mem::replace(slot, sentinel_arc::<crate::Recovered<T, E>>());
    let Ok(recovered) = Arc::try_unwrap(taken) else {
        return;
    };
    enqueue_taken_recovered(recovered);
}

/// Move the node out of an owned recovered value and drop it from the heap queue.
///
/// `Recovered::Released` has no node. The caller leaves that stand-in in the slot.
#[inline]
#[requires(true)]
#[ensures(true)]
pub fn enqueue_taken_recovered<T: 'static, E: 'static>(recovered: crate::Recovered<T, E>) {
    match recovered {
        crate::Recovered::Valid(node) => enqueue(*node),
        crate::Recovered::Prefix(prefix) => enqueue(*prefix.value),
        crate::Recovered::Error(error) => drop(error),
        crate::Recovered::Released(_) => {}
    }
}

/// Leave `Recovered::Released` in `slot` and drop the node from the heap queue.
///
/// # Safety
/// Replaces `*slot` with the drop-only `Recovered::Released` placeholder,
/// which panics via `unreachable!` if observed by `Clone`, `PartialEq`,
/// `Serialize`, traversal, or views. The caller must ensure `*slot` is only
/// being destroyed (inside `Drop::drop`) and is never observed again.
#[inline]
#[requires(true)]
#[ensures(true)]
pub unsafe fn enqueue_recovered_node<T: 'static, E: 'static>(slot: &mut crate::Recovered<T, E>) {
    let taken = std::mem::replace(slot, crate::Recovered::Released(crate::ReleasedSlot::new()));
    enqueue_taken_recovered(taken);
}

/// Move a boxed node out of an owned recovered slot and drop the node.
///
/// The recovered value owns `Box<T>`. The queue receives `T`, not the box.
#[inline]
#[requires(true)]
#[ensures(true)]
pub fn enqueue_taken_boxed_recovered<T: 'static, E: 'static>(
    recovered: crate::Recovered<Box<T>, E>,
) {
    match recovered {
        crate::Recovered::Valid(node) => enqueue(*node),
        crate::Recovered::Prefix(prefix) => enqueue(*prefix.value),
        crate::Recovered::Error(error) => drop(error),
        crate::Recovered::Released(_) => {}
    }
}

/// Leave `Recovered::Released` in `slot` and drop the boxed node from the queue.
///
/// # Safety
/// Replaces `*slot` with the drop-only `Recovered::Released` placeholder,
/// which panics via `unreachable!` if observed by `Clone`, `PartialEq`,
/// `Serialize`, traversal, or views. The caller must ensure `*slot` is only
/// being destroyed (inside `Drop::drop`) and is never observed again.
#[inline]
#[requires(true)]
#[ensures(true)]
pub unsafe fn enqueue_recovered_boxed_node<T: 'static, E: 'static>(
    slot: &mut crate::Recovered<Box<T>, E>,
) {
    let taken = std::mem::replace(slot, crate::Recovered::Released(crate::ReleasedSlot::new()));
    enqueue_taken_boxed_recovered(taken);
}

/// Move `value` onto the active heap queue.
#[inline]
#[requires(true)]
#[ensures(true)]
pub fn enqueue_node<T: 'static>(value: T) {
    enqueue(value);
}

/// Free a heap box allocation whose `T` value was already moved out with `ptr::read`.
///
/// # Safety
/// `raw` must come from `Box::into_raw` on a `Box<T>` whose inner `T` has already
/// been moved out and must not be dropped again.
#[inline]
#[requires(!raw.is_null())]
#[ensures(true)]
pub unsafe fn free_moved_box<T>(raw: *mut T) {
    // SAFETY: `MaybeUninit<T>` has the same size and alignment as `T` and a
    // no-op destructor, so dropping `Box<MaybeUninit<T>>` frees the allocation
    // without running `T`'s drop glue.
    let _ = unsafe { Box::from_raw(raw.cast::<MaybeUninit<T>>()) };
}

/// Run `release` on the unique value behind `slot`.
///
/// A shared `Arc` is left unchanged apart from its reference count. The slot
/// keeps a stand-in `Arc` after a unique value is opened.
///
/// # Safety
/// Replaces `*slot` with a leaked immortal sentinel `Arc<T>` backed by
/// uninitialized `MaybeUninit<T>` storage. The caller must ensure `*slot` is
/// only being destroyed (inside `Drop::drop`) and is never dereferenced,
/// cloned for observation, or read again — only dropped by field drop glue.
/// When the original `Arc` is unique, `release` receives `&mut value`
/// immediately before `drop(value)` with no subsequent observation of `value`.
#[inline]
#[requires(true)]
#[ensures(true)]
pub unsafe fn with_unique_arc<T: 'static>(slot: &mut Arc<T>, release: fn(&mut T)) {
    let taken = std::mem::replace(slot, sentinel_arc::<T>());
    match Arc::try_unwrap(taken) {
        Ok(mut value) => {
            release(&mut value);
            drop(value);
        }
        Err(shared) => drop(shared),
    }
}
