//! Live output-capacity accounting. Capacity is tracked without refusing it.
#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};
use std::alloc::Layout;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use thiserror::Error;

#[invariant(true)]
#[derive(Debug)]
pub(crate) struct CapacityRoot {
    current: AtomicUsize,
    peak: AtomicUsize,
}

impl CapacityRoot {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            current: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn reserve(
        self: &Arc<Self>,
        layout: Layout,
    ) -> Result<CapacityReservation, CapacityReservationError> {
        let bytes = layout.size();
        let previous = self
            .current
            .try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                current.checked_add(bytes)
            })
            .map_err(|_| CapacityReservationError)?;
        self.peak.fetch_max(previous + bytes, Ordering::AcqRel);
        Ok(CapacityReservation {
            root: Arc::clone(self),
            bytes,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn snapshot(&self) -> CapacitySnapshot {
        CapacitySnapshot {
            current: self.current.load(Ordering::Acquire),
            peak: self.peak.load(Ordering::Acquire),
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("output capacity accounting overflowed")]
pub struct CapacityReservationError;

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CapacitySnapshot {
    pub current: usize,
    pub peak: usize,
}

/// A non-cloneable claim on one live allocation in one request.
#[invariant(true)]
#[derive(Debug)]
pub struct CapacityReservation {
    root: Arc<CapacityRoot>,
    bytes: usize,
}

impl CapacityReservation {
    #[requires(true)]
    #[ensures(ret == self.bytes)]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn duplicate(
        &self,
        layout: Layout,
    ) -> Result<CapacityReservation, CapacityReservationError> {
        self.root.reserve(layout)
    }

    #[requires(true)]
    #[ensures(ret.is_ok() -> self.bytes >= old(self.bytes))]
    pub(crate) fn grow(&mut self, additional: usize) -> Result<(), CapacityReservationError> {
        let previous = self
            .root
            .current
            .try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                current.checked_add(additional)
            })
            .map_err(|_| CapacityReservationError)?;
        self.bytes += additional;
        self.root
            .peak
            .fetch_max(previous + additional, Ordering::AcqRel);
        Ok(())
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn belongs_to(&self, root: &CapacityRoot) -> bool {
        std::ptr::eq(Arc::as_ptr(&self.root), root)
    }
}

impl Drop for CapacityReservation {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        self.root.current.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reservations_conserve_capacity_across_threads_and_reject_overflow() {
        let root = CapacityRoot::new();
        let first = root.reserve(Layout::new::<[u8; 64]>()).unwrap();
        {
            let _second = root.reserve(Layout::new::<[u8; 32]>()).unwrap();
            assert_eq!(
                root.snapshot(),
                CapacitySnapshot {
                    current: 96,
                    peak: 96
                }
            );
        }
        assert_eq!(root.snapshot().current, 64);
        let thread_root = Arc::clone(&root);
        let moved = std::thread::spawn(move || {
            assert_eq!(first.bytes(), 64);
            assert!(first.belongs_to(&thread_root));
            first
        })
        .join()
        .unwrap();
        assert_eq!(root.snapshot().current, 64);
        let full = root.reserve(Layout::new::<u8>()).unwrap();
        assert!(root.reserve(Layout::new::<[u8; 2]>()).is_ok());
        drop(moved);
        drop(full);
        let all = root.reserve(Layout::new::<u8>()).unwrap();
        drop(all);
        assert_eq!(root.snapshot().current, 0);
        let layout = Layout::from_size_align(isize::MAX as usize, 1).unwrap();
        let first_maximum = root.reserve(layout).unwrap();
        let second_maximum = root.reserve(layout).unwrap();
        assert!(root.reserve(Layout::new::<[u8; 2]>()).is_err());
        assert_eq!(root.snapshot().current, usize::MAX - 1);
        drop(first_maximum);
        drop(second_maximum);
        assert_eq!(root.snapshot().current, 0);
    }
}
