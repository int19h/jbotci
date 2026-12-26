//! Test-only accounting for allocations held by recognition owners.

use bityzba::{invariant, requires};
use std::cell::Cell;

#[invariant(true)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PayloadCounts {
    pub(crate) normalized_bytes: usize,
    pub(crate) endpoint_slots: usize,
    pub(crate) witness_slots: usize,
    pub(crate) index_slots: usize,
}

impl PayloadCounts {
    /// No payload. A `thread_local!` initialiser must be `const` (#1335), and
    /// `Default::default` is not a `const fn`.
    const ZERO: Self = Self {
        normalized_bytes: 0,
        endpoint_slots: 0,
        witness_slots: 0,
        index_slots: 0,
    };

    #[requires(true)]
    #[ensures(true)]
    fn add(self, right: Self) -> Self {
        Self {
            normalized_bytes: self.normalized_bytes + right.normalized_bytes,
            endpoint_slots: self.endpoint_slots + right.endpoint_slots,
            witness_slots: self.witness_slots + right.witness_slots,
            index_slots: self.index_slots + right.index_slots,
        }
    }

    #[requires(self.normalized_bytes >= right.normalized_bytes)]
    #[requires(self.endpoint_slots >= right.endpoint_slots)]
    #[requires(self.witness_slots >= right.witness_slots)]
    #[requires(self.index_slots >= right.index_slots)]
    #[ensures(true)]
    fn subtract(self, right: Self) -> Self {
        Self {
            normalized_bytes: self.normalized_bytes - right.normalized_bytes,
            endpoint_slots: self.endpoint_slots - right.endpoint_slots,
            witness_slots: self.witness_slots - right.witness_slots,
            index_slots: self.index_slots - right.index_slots,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn component_max(self, right: Self) -> Self {
        Self {
            normalized_bytes: self.normalized_bytes.max(right.normalized_bytes),
            endpoint_slots: self.endpoint_slots.max(right.endpoint_slots),
            witness_slots: self.witness_slots.max(right.witness_slots),
            index_slots: self.index_slots.max(right.index_slots),
        }
    }
}

thread_local! {
    static LIVE: Cell<PayloadCounts> = const { Cell::new(PayloadCounts::ZERO) };
    static PEAK: Cell<PayloadCounts> = const { Cell::new(PayloadCounts::ZERO) };
}

#[invariant(true)]
#[derive(Debug)]
pub(crate) struct PayloadAllocation(Cell<PayloadCounts>);

impl PayloadAllocation {
    #[requires(true)]
    #[ensures(ret.0.get() == counts)]
    pub(crate) fn new(counts: PayloadCounts) -> Self {
        let allocation = Self(Cell::new(PayloadCounts::default()));
        allocation.resize(counts);
        allocation
    }

    #[requires(true)]
    #[ensures(self.0.get() == counts)]
    pub(crate) fn resize(&self, counts: PayloadCounts) {
        let old = self.0.replace(counts);
        let next = LIVE.get().subtract(old).add(counts);
        LIVE.set(next);
        PEAK.set(PEAK.get().component_max(next));
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn extend(&self, counts: PayloadCounts) {
        self.resize(self.0.get().add(counts));
    }
}

impl Drop for PayloadAllocation {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        LIVE.set(LIVE.get().subtract(self.0.get()));
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn live() -> PayloadCounts {
    LIVE.get()
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn reset_peak() -> PayloadCounts {
    PEAK.replace(LIVE.get())
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn peak() -> PayloadCounts {
    PEAK.get()
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn restore_peak(previous: PayloadCounts) {
    PEAK.set(previous);
}
