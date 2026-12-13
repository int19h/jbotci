//! Server-only allocation ownership and cooperative memory cancellation.
//!
//! The binary installs [`CountingAllocator`]. The library owns scopes and
//! accounts so one admission can span several blocking jobs and helper threads.
//! Installing the allocator in the library would change every other host.
//!
//! A payload is supported when its layout can be extended by the owner prefix
//! without exceeding [`Layout`]'s `isize::MAX` size bound. An unsupported layout
//! or a null result from the system allocator is an actual allocation failure.
//! A cooperative memory refusal only latches cancellation; storage allocation
//! still proceeds so ordinary Rust allocation-failure behavior is preserved.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::marker::PhantomData;
use std::num::{NonZeroU64, NonZeroUsize};
use std::ptr;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock, RwLockReadGuard};

#[allow(unused_imports)]
use bityzba::{ensures, invariant, new, requires};

use crate::stop::{AdmissionStop, AdmissionStopState};
use crate::work::{WorkError, WorkLane};

thread_local! {
    static ACTIVE_ACCOUNT: Cell<*const BudgetAccount> = const { Cell::new(ptr::null()) };
}

#[invariant(true)]
#[derive(Debug, Clone, Copy)]
pub struct CountingAllocator;

#[invariant(true)]
#[derive(Debug, Clone, Copy)]
struct AllocationPrefix {
    owner: *const BudgetAccount,
}

#[invariant(true)]
#[derive(Debug)]
pub struct BudgetAccount {
    limit: NonZeroUsize,
    live: AtomicUsize,
    peak: AtomicUsize,
    version: AtomicUsize,
    snapshot: RwLock<()>,
    stop: Arc<AdmissionStopState>,
    cancellation: jbotci_interrupt::CancellationSource,
}

impl BudgetAccount {
    #[requires(true)]
    #[ensures(ret.limit() == limit)]
    pub(crate) fn for_admission(
        limit: NonZeroUsize,
        stop: Arc<AdmissionStopState>,
        cancellation: jbotci_interrupt::CancellationSource,
    ) -> Self {
        Self {
            limit,
            live: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            version: AtomicUsize::new(0),
            snapshot: RwLock::new(()),
            stop,
            cancellation,
        }
    }

    #[doc(hidden)]
    #[requires(true)]
    #[ensures(ret.limit() == limit)]
    pub fn standalone(limit: NonZeroUsize) -> Self {
        Self::for_admission(
            limit,
            Arc::new(AdmissionStopState::new(NonZeroU64::MIN)),
            jbotci_interrupt::CancellationSource::new(),
        )
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn stop(&self) -> &Arc<AdmissionStopState> {
        &self.stop
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn limit(&self) -> NonZeroUsize {
        self.limit
    }

    #[doc(hidden)]
    #[requires(true)]
    #[ensures(true)]
    pub fn cancellation_token(&self) -> jbotci_interrupt::CancellationToken {
        self.cancellation.token()
    }

    #[doc(hidden)]
    #[requires(true)]
    #[ensures(true)]
    pub fn memory_limit_exceeded(&self) -> bool {
        self.stop.reason() == AdmissionStop::Memory
    }

    #[doc(hidden)]
    #[requires(true)]
    #[ensures(true)]
    pub fn charge_for_test(&self, bytes: usize) {
        self.reserve(bytes);
    }

    #[requires(true)]
    #[ensures(ret.is_some_and(|usage| usage.live <= usage.peak))]
    pub fn snapshot(&self) -> Option<MemoryUsage> {
        let _quiescent = self.snapshot.try_write().ok()?;
        Some(self.snapshot_unchecked())
    }

    #[doc(hidden)]
    #[requires(true)]
    #[ensures(ret.live <= ret.peak)]
    pub fn snapshot_for_test(&self) -> MemoryUsage {
        self.snapshot_unchecked()
    }

    #[requires(true)]
    #[ensures(ret.live <= ret.peak)]
    fn snapshot_unchecked(&self) -> MemoryUsage {
        loop {
            let before = self.version.load(Ordering::Acquire);
            if before % 2 == 1 {
                std::hint::spin_loop();
                continue;
            }
            let live = self.live.load(Ordering::Acquire);
            let peak = self.peak.load(Ordering::Acquire);
            std::sync::atomic::fence(Ordering::Acquire);
            let after = self.version.load(Ordering::Relaxed);
            if before == after {
                return new!(MemoryUsage {
                    live,
                    peak,
                    limit: self.limit,
                });
            }
            std::hint::spin_loop();
        }
    }

    #[requires(matches!(self.stop.reason(), AdmissionStop::Memory | AdmissionStop::Deadline))]
    #[ensures(true)]
    pub(crate) fn stop_error(&self, lane: WorkLane) -> WorkError {
        self.stop.reason().cancellation_work_error(lane)
    }

    #[requires(true)]
    #[ensures(true)]
    fn cross_memory_limit(&self) {
        let _ = self
            .stop
            .try_stop(self.stop.admission_id(), AdmissionStop::Memory);
        self.cancellation.cancel();
    }

    #[requires(true)]
    #[ensures(true)]
    fn reserve(&self, bytes: usize) {
        self.version.fetch_add(1, Ordering::AcqRel);
        let previous = self
            .live
            .try_update(Ordering::AcqRel, Ordering::Acquire, |live| {
                Some(live.saturating_add(bytes))
            })
            .unwrap_or_else(|previous| previous);
        let total = previous.saturating_add(bytes);
        self.peak.fetch_max(total, Ordering::AcqRel);
        if total > self.limit.get() {
            self.cross_memory_limit();
        }
        self.version.fetch_add(1, Ordering::AcqRel);
    }

    #[requires(bytes <= self.live.load(Ordering::Acquire))]
    #[ensures(true)]
    fn release(&self, bytes: usize) {
        self.version.fetch_add(1, Ordering::AcqRel);
        self.live.fetch_sub(bytes, Ordering::AcqRel);
        self.version.fetch_add(1, Ordering::AcqRel);
    }
}

#[invariant(*live <= *peak)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryUsage {
    pub live: usize,
    pub peak: usize,
    pub limit: NonZeroUsize,
}

#[invariant(true)]
#[derive(Debug)]
struct ScopeRestore<'a> {
    previous: *const BudgetAccount,
    _read: RwLockReadGuard<'a, ()>,
    not_send: PhantomData<Rc<()>>,
}

impl Drop for ScopeRestore<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        ACTIVE_ACCOUNT.with(|active| active.set(self.previous));
    }
}

#[requires(true)]
#[ensures(true)]
pub fn with_budget_scope<T>(account: Arc<BudgetAccount>, job: impl FnOnce() -> T) -> T {
    let read = account.snapshot.read().unwrap();
    let current = Arc::as_ptr(&account);
    let restore = ScopeRestore {
        previous: ACTIVE_ACCOUNT.with(|active| active.replace(current)),
        _read: read,
        not_send: PhantomData,
    };
    let result = job();
    drop(restore);
    result
}

#[requires(layout.size() > 0)]
#[ensures(ret.as_ref().is_some_and(|(charged, offset)| {
    *offset >= std::mem::size_of::<AllocationPrefix>()
        && charged.size() >= layout.size() + *offset
        && charged.align() >= layout.align()
}) || ret.is_none())]
fn charged_layout(layout: Layout) -> Option<(Layout, usize)> {
    Layout::new::<AllocationPrefix>().extend(layout).ok()
}

#[requires(true)]
#[ensures(ret.is_null() || (ret.addr() % align_of::<AllocationPrefix>()) == 0)]
fn active_account() -> *const BudgetAccount {
    ACTIVE_ACCOUNT.try_with(Cell::get).unwrap_or(ptr::null())
}

impl CountingAllocator {
    #[requires(layout.size() > 0)]
    #[ensures(ret.is_null() || ret.addr() % layout.align() == 0)]
    unsafe fn allocate_with_owner(&self, layout: Layout, owner: *const BudgetAccount) -> *mut u8 {
        let Some((charged, offset)) = charged_layout(layout) else {
            return ptr::null_mut();
        };
        let base = unsafe { System.alloc(charged) };
        if base.is_null() {
            return base;
        }
        unsafe {
            base.cast::<AllocationPrefix>()
                .write(AllocationPrefix { owner });
            if let Some(account) = owner.as_ref() {
                Arc::increment_strong_count(owner);
                account.reserve(charged.size());
            }
            base.add(offset)
        }
    }
}

unsafe impl GlobalAlloc for CountingAllocator {
    #[requires(layout.size() > 0)]
    #[ensures(ret.is_null() || ret.addr() % layout.align() == 0)]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { self.allocate_with_owner(layout, active_account()) }
    }

    #[requires(layout.size() > 0)]
    #[ensures(ret.is_null() || ret.addr() % layout.align() == 0)]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let Some((charged, offset)) = charged_layout(layout) else {
            return ptr::null_mut();
        };
        let owner = active_account();
        let base = unsafe { System.alloc_zeroed(charged) };
        if base.is_null() {
            return base;
        }
        unsafe {
            base.cast::<AllocationPrefix>()
                .write(AllocationPrefix { owner });
            if let Some(account) = owner.as_ref() {
                Arc::increment_strong_count(owner);
                account.reserve(charged.size());
            }
            base.add(offset)
        }
    }

    #[requires(layout.size() > 0)]
    #[ensures(true)]
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        let Some((charged, offset)) = charged_layout(layout) else {
            return;
        };
        unsafe {
            let base = pointer.sub(offset);
            let owner = base.cast::<AllocationPrefix>().read().owner;
            System.dealloc(base, charged);
            if let Some(account) = owner.as_ref() {
                account.release(charged.size());
                Arc::decrement_strong_count(owner);
            }
        }
    }

    #[requires(layout.size() > 0 && new_size > 0)]
    #[ensures(ret.is_null() || ret.addr() % layout.align() == 0)]
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let Ok(new_layout) = Layout::from_size_align(new_size, layout.align()) else {
            return ptr::null_mut();
        };
        let Some((old_charged, old_offset)) = charged_layout(layout) else {
            return ptr::null_mut();
        };
        let Some((new_charged, new_offset)) = charged_layout(new_layout) else {
            return ptr::null_mut();
        };
        let original = unsafe {
            pointer
                .sub(old_offset)
                .cast::<AllocationPrefix>()
                .read()
                .owner
        };
        let active = active_account();
        if original == active {
            let base = unsafe { pointer.sub(old_offset) };
            if let Some(account) = unsafe { original.as_ref() } {
                account.reserve(new_charged.size());
            }
            let replacement = unsafe { System.realloc(base, old_charged, new_charged.size()) };
            if replacement.is_null() {
                if let Some(account) = unsafe { original.as_ref() } {
                    account.release(new_charged.size());
                }
                return replacement;
            }
            if let Some(account) = unsafe { original.as_ref() } {
                account.release(old_charged.size());
            }
            return unsafe { replacement.add(new_offset) };
        }
        let owner = if active.is_null() { original } else { active };
        let replacement = unsafe { self.allocate_with_owner(new_layout, owner) };
        if replacement.is_null() {
            return replacement;
        }
        unsafe {
            ptr::copy_nonoverlapping(pointer, replacement, layout.size().min(new_size));
            self.dealloc(pointer, layout);
        }
        replacement
    }
}
