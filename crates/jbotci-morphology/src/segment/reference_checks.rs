use std::cell::Cell;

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
pub(super) fn checking() -> bool {
    CHECKING.get()
}

/// Validate the outer result against the old recognizer. Its dependency
/// checks already run on the ordinary path and must not start another comparison.
#[requires(true)]
#[ensures(checking() == old(checking()))]
pub(super) fn compare(check: impl FnOnce() -> bool) -> bool {
    if checking() {
        return true;
    }
    CHECKING.set(true);
    let _scope = ReferenceCheck;
    check()
}

#[requires(true)]
#[ensures(true)]
pub(super) fn unless_cancelled(
    cache: &super::MorphologyRecognitionCache,
    check: impl FnOnce() -> bool,
) -> bool {
    checking() || cache.is_cancelled() || compare(check) || cache.is_cancelled()
}
