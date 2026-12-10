use std::cell::Cell;
use std::hash::Hash;
#[cfg(feature = "expensive_contracts")]
use std::{cell::RefCell, collections::HashSet};

use bityzba::{invariant, requires};

thread_local! {
    static CHECKING: Cell<bool> = const { Cell::new(false) };
}

#[invariant(true)]
struct ReferenceCheck;

impl Drop for ReferenceCheck {
    #[requires(true)]
    #[ensures(!checking())]
    fn drop(&mut self) {
        CHECKING.set(false);
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn checking() -> bool {
    CHECKING.get()
}

/// Validate the outer result against the old recognizer. Its dependency
/// checks already run on the ordinary path and must not start another comparison.
#[requires(true)]
#[ensures(checking() == old(checking()))]
pub(crate) fn compare(check: impl FnOnce() -> bool) -> bool {
    if checking() {
        return true;
    }
    CHECKING.set(true);
    let _scope = ReferenceCheck;
    check()
}

#[cfg(feature = "expensive_contracts")]
pub(super) type Checked<Key> = RefCell<HashSet<Key>>;

// The disabled contracts still type-check without storing any keys.
#[cfg(not(feature = "expensive_contracts"))]
pub(super) type Checked<Key> = std::marker::PhantomData<fn() -> Key>;

/// Remember successful comparisons by query key. Each new comparison
/// obtains its own answer from the reference recognizer.
#[requires(true)]
#[ensures(true)]
pub(super) fn once<Key: Eq + Hash>(
    cache: &super::MorphologyRecognitionCache,
    checked: &Checked<Key>,
    key: Key,
    check: impl FnOnce() -> bool,
) -> bool {
    #[cfg(feature = "expensive_contracts")]
    {
        if checking() || checked.borrow().contains(&key) || cache.is_cancelled_uninstrumented() {
            return true;
        }
        let matches = compare(check);
        if cache.is_cancelled_uninstrumented() {
            return true;
        }
        if matches {
            checked.borrow_mut().insert(key);
        }
        matches
    }
    #[cfg(not(feature = "expensive_contracts"))]
    {
        let _ = (cache, checked, key, check);
        true
    }
}
