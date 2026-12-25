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
use std::sync::{Arc, Mutex};

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};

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

#[cfg(not(feature = "memory_probe"))]
#[invariant(true)]
#[derive(Debug)]
struct ReservePause;

#[cfg(feature = "memory_probe")]
#[invariant(true)]
#[derive(Debug)]
struct ReservePause {
    /// How many reservations reached the pause. A test reads it to see that a
    /// reservation entered the pause without a wait on real time.
    entered: AtomicUsize,
    started: std::sync::Barrier,
    release: std::sync::Barrier,
}

#[invariant(*live <= *peak)]
#[derive(Debug)]
struct AccountCounters {
    live: usize,
    peak: usize,
}

#[invariant(true)]
#[derive(Debug)]
pub struct BudgetAccount {
    limit: NonZeroUsize,
    counter_limit: usize,
    counters: Mutex<AccountCountersData>,
    writers: AtomicUsize,
    #[cfg_attr(not(feature = "memory_probe"), allow(dead_code))]
    active_scopes: AtomicUsize,
    #[cfg_attr(not(feature = "memory_probe"), allow(dead_code))]
    pause: Mutex<Option<Arc<ReservePause>>>,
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
            counter_limit: usize::MAX,
            counters: Mutex::new(
                AccountCounters::from_data(data!(AccountCounters { live: 0, peak: 0 })).into_data(),
            ),
            writers: AtomicUsize::new(0),
            active_scopes: AtomicUsize::new(0),
            pause: Mutex::new(None),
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
    pub fn standalone_with_counter_limit_for_test(
        limit: NonZeroUsize,
        counter_limit: usize,
    ) -> Self {
        let mut account = Self::standalone(limit);
        account.counter_limit = counter_limit;
        account
    }

    #[doc(hidden)]
    #[requires(true)]
    #[ensures(true)]
    pub fn charge_for_test(&self, bytes: usize) -> bool {
        self.reserve(bytes)
    }

    #[doc(hidden)]
    #[requires(bytes <= self.counters.lock().unwrap().live)]
    #[ensures(true)]
    pub fn release_for_test(&self, bytes: usize) {
        self.release(bytes);
    }

    #[doc(hidden)]
    #[cfg(feature = "memory_probe")]
    #[requires(parties > 0)]
    #[ensures(true)]
    pub fn pause_next_reservations_for_test(&self, parties: usize) -> ReservePauseHandle<'_> {
        let pause = Arc::new(ReservePause {
            entered: AtomicUsize::new(0),
            started: std::sync::Barrier::new(parties),
            release: std::sync::Barrier::new(parties),
        });
        *self.pause.lock().unwrap() = Some(Arc::clone(&pause));
        ReservePauseHandle {
            account: self,
            pause,
        }
    }

    #[requires(true)]
    #[ensures(ret.is_none_or(|usage| usage.live <= usage.peak && usage.limit == self.limit))]
    pub fn snapshot(&self) -> Option<MemoryUsage> {
        let counters = self.counters.try_lock().ok()?;
        if self.writers.load(Ordering::Acquire) != 0 {
            return None;
        }
        Some(new!(MemoryUsage {
            live: counters.live,
            peak: counters.peak,
            limit: self.limit,
        }))
    }

    #[doc(hidden)]
    #[doc = "Call only while no writer on this account is active."]
    #[requires(true)]
    #[ensures(ret.live <= ret.peak && ret.limit == self.limit)]
    pub fn snapshot_for_test(&self) -> MemoryUsage {
        self.snapshot().expect("test snapshot overlaps a writer")
    }

    #[cfg(feature = "memory_probe")]
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn scope_is_active_for_probe(&self) -> bool {
        self.active_scopes.load(Ordering::Acquire) != 0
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
    fn reserve(&self, bytes: usize) -> bool {
        let mut counters = self.counters.lock().unwrap();
        let Some(total) = counters
            .live
            .checked_add(bytes)
            .filter(|total| *total <= self.counter_limit)
        else {
            self.cross_memory_limit();
            return false;
        };
        counters.live = total;
        self.writers.fetch_add(1, Ordering::AcqRel);
        drop(counters);
        #[cfg(feature = "memory_probe")]
        let pause = self.pause.lock().unwrap().clone();
        #[cfg(feature = "memory_probe")]
        if let Some(pause) = pause {
            pause.entered.fetch_add(1, Ordering::AcqRel);
            pause.started.wait();
            pause.release.wait();
        }
        let mut counters = self.counters.lock().unwrap();
        counters.peak = counters.peak.max(total);
        self.writers.fetch_sub(1, Ordering::AcqRel);
        if total > self.limit.get() {
            self.cross_memory_limit();
        }
        true
    }

    #[requires(bytes <= self.counters.lock().unwrap().live)]
    #[ensures(true)]
    fn release(&self, bytes: usize) {
        let mut counters = self.counters.lock().unwrap();
        counters.live -= bytes;
    }
}

#[cfg(feature = "memory_probe")]
#[invariant(true)]
#[derive(Debug)]
pub struct ReservePauseHandle<'a> {
    account: &'a BudgetAccount,
    pause: Arc<ReservePause>,
}

#[cfg(feature = "memory_probe")]
impl ReservePauseHandle<'_> {
    #[requires(true)]
    #[ensures(true)]
    pub fn wait_started(&self) {
        self.pause.started.wait();
    }

    /// How many reservations on the account reached this pause so far.
    #[requires(true)]
    #[ensures(true)]
    pub fn entered(&self) -> usize {
        self.pause.entered.load(Ordering::Acquire)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn release(&self) {
        self.pause.release.wait();
    }
}

#[cfg(feature = "memory_probe")]
impl Drop for ReservePauseHandle<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        let mut installed = self.account.pause.lock().unwrap();
        if installed
            .as_ref()
            .is_some_and(|pause| Arc::ptr_eq(pause, &self.pause))
        {
            *installed = None;
        }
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
struct ScopeRestore {
    previous: *const BudgetAccount,
    not_send: PhantomData<Rc<()>>,
    #[cfg_attr(not(feature = "memory_probe"), allow(dead_code))]
    account: Arc<BudgetAccount>,
}

impl Drop for ScopeRestore {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        ACTIVE_ACCOUNT.with(|active| active.set(self.previous));
        #[cfg(feature = "memory_probe")]
        self.account.active_scopes.fetch_sub(1, Ordering::AcqRel);
    }
}

#[requires(true)]
#[ensures(true)]
pub fn with_budget_scope<T>(account: Arc<BudgetAccount>, job: impl FnOnce() -> T) -> T {
    let current = Arc::as_ptr(&account);
    #[cfg(feature = "memory_probe")]
    account.active_scopes.fetch_add(1, Ordering::AcqRel);
    let restore = ScopeRestore {
        previous: ACTIVE_ACCOUNT.with(|active| active.replace(current)),
        not_send: PhantomData,
        account,
    };
    let result = job();
    drop(restore);
    result
}

/// Puts the account that was active back on this thread, also on unwind.
#[invariant(true)]
#[derive(Debug)]
struct UnchargedRestore {
    previous: *const BudgetAccount,
    not_send: PhantomData<Rc<()>>,
}

impl Drop for UnchargedRestore {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        ACTIVE_ACCOUNT.with(|active| active.set(self.previous));
    }
}

/// Run `job` with no account active on this thread.
///
/// Use this only for an allocation that holds the admission itself. Such an
/// allocation is freed only after the admission ends, so the admission cannot
/// release it. If it is charged, the final sample of a finished request
/// shows live bytes (#1335). The values inside it stay charged when they
/// were allocated in the scope.
#[requires(true)]
#[ensures(active_account() == old(active_account()))]
pub(crate) fn outside_budget_scope<T>(job: impl FnOnce() -> T) -> T {
    let restore = UnchargedRestore {
        previous: ACTIVE_ACCOUNT.with(|active| active.replace(ptr::null())),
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

/// The account that a new allocation on this thread is charged to.
///
/// While this thread builds process state, such as a `ProcessTable`, no
/// account is charged. That state outlives every request, and its builder
/// must use only data that is the same for every request, so it belongs to
/// no request (#1335). A block that
/// an account owns keeps that owner when it grows during such a build: see
/// `realloc`.
#[requires(true)]
#[ensures(ret.is_null() || (ret.addr() % align_of::<AllocationPrefix>()) == 0)]
#[ensures(jbotci_process_table::building() -> ret.is_null())]
fn active_account() -> *const BudgetAccount {
    if jbotci_process_table::building() {
        return ptr::null();
    }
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
                if !account.reserve(charged.size()) {
                    Arc::decrement_strong_count(owner);
                    base.cast::<AllocationPrefix>()
                        .write(AllocationPrefix { owner: ptr::null() });
                }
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
                if !account.reserve(charged.size()) {
                    Arc::decrement_strong_count(owner);
                    base.cast::<AllocationPrefix>()
                        .write(AllocationPrefix { owner: ptr::null() });
                }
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
            let reserved = unsafe { original.as_ref() }
                .is_none_or(|account| account.reserve(new_charged.size()));
            if reserved {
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
        }
        let owner = if original == active {
            ptr::null()
        } else if active.is_null() {
            original
        } else {
            active
        };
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
