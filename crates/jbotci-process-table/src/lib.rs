//! Process-wide tables that are built outside every request account.
//!
//! A host can charge each allocation to the request that makes it. The
//! server does this, and it requires that a finished request owns no live
//! bytes (#1335). A lazy table that outlives every request breaks that rule
//! when the first request that reads it also builds it: the table stays
//! live, and it stays charged to that request.
//!
//! [`ProcessTable`] is the lazy static for this workspace. Its value comes
//! from a `fn` pointer that is fixed where the static is declared, and the
//! table is built once. While the table builds, [`building`] is true on that
//! thread. A host that charges allocations reads [`building`] and charges no
//! request while it is true.
//!
//! A builder must use only data that is the same for every request, such as
//! constants and other process tables. A `fn` pointer takes no arguments and
//! captures nothing, but it can still read a thread-local value or other
//! global state that a request set. The type does not prevent that, so each
//! builder must keep to this rule itself.
//!
//! [`build_outside_request`] marks other process state in the same way, for
//! example the initialiser of a `thread_local!` value.
//!
//! The rule is only for state that is the same for every request. A table
//! that holds a cache, such as a `Mutex<HashMap<..>>`, is exempt only for its
//! empty value. Each later insert is charged to the request that makes it.

use std::cell::Cell;
use std::ops::Deref;
use std::sync::OnceLock;

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};

thread_local! {
    /// How many builds of process state run on this thread now. Builds nest:
    /// one table can read another table while it builds. The value is a
    /// const-initialised `Cell` with no destructor, so reading it never
    /// allocates. An allocator can read it.
    static BUILD_DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// Whether this thread is building process state now.
///
/// An allocator calls this, so it never allocates.
#[requires(true)]
#[ensures(true)]
pub fn building() -> bool {
    BUILD_DEPTH
        .try_with(|depth| depth.get() > 0)
        .unwrap_or(false)
}

/// Run `build` with [`building`] set on this thread, and return its value.
///
/// Use this for process state that is not a [`ProcessTable`], for example
/// the initialiser of a `thread_local!` value that allocates. `build` is a
/// `fn` pointer, and a non-capturing closure coerces to it. It must use only
/// data that is the same for every request. A `fn` pointer captures nothing,
/// but it can still read a thread-local value that a request set.
#[requires(true)]
#[ensures(building() == old(building()), "the build depth is restored")]
pub fn build_outside_request<T>(build: fn() -> T) -> T {
    let _depth = BuildDepth::enter();
    build()
}

/// Raises the build depth of this thread while it lives.
///
/// The drop lowers the depth again, also when `build` panics.
#[invariant(true)]
struct BuildDepth;

impl BuildDepth {
    #[requires(true)]
    #[ensures(building())]
    fn enter() -> Self {
        BUILD_DEPTH.with(|depth| {
            depth.set(
                depth
                    .get()
                    .checked_add(1)
                    .expect("process table builds nest less than u32::MAX deep"),
            );
        });
        Self
    }
}

impl Drop for BuildDepth {
    #[requires(building())]
    #[ensures(true)]
    fn drop(&mut self) {
        BUILD_DEPTH.with(|depth| depth.set(depth.get() - 1));
    }
}

/// A process-wide value that is built once, on first use, outside every
/// request account.
///
/// Declare it as a `static`. The value comes from `build`, a `fn` pointer
/// that is fixed in the static initialiser. `build` must use only data that
/// is the same for every request, as the crate documentation explains:
///
/// ```
/// use jbotci_process_table::ProcessTable;
///
/// static SQUARES: ProcessTable<Vec<u32>> = ProcessTable::new(|| (0..8).map(|n| n * n).collect());
///
/// assert_eq!(SQUARES[3], 9);
/// ```
#[invariant(true)]
pub struct ProcessTable<T> {
    cell: OnceLock<T>,
    build: fn() -> T,
}

impl<T> ProcessTable<T> {
    /// Make a table whose value `build` makes on first use.
    #[requires(true)]
    #[ensures(true)]
    pub const fn new(build: fn() -> T) -> Self {
        Self {
            cell: OnceLock::new(),
            build,
        }
    }

    /// Read the table, and build it first if no call built it yet.
    ///
    /// If another thread is building the table, this call waits for it. This
    /// is an associated function, as `LazyLock::force` is, so that it does not
    /// hide a method of the same name on the value, such as `BTreeMap::get`.
    #[requires(true)]
    #[ensures(this.cell.get().is_some())]
    pub fn force(this: &Self) -> &T {
        this.cell.get_or_init(|| build_outside_request(this.build))
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for ProcessTable<T> {
    /// Show the value if a call built it, and do not build it to show it.
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut table = formatter.debug_tuple("ProcessTable");
        match self.cell.get() {
            Some(value) => table.field(value),
            None => table.field(&format_args!("<not built>")),
        };
        table.finish()
    }
}

impl<T> Deref for ProcessTable<T> {
    type Target = T;

    #[requires(true)]
    #[ensures(true)]
    fn deref(&self) -> &T {
        Self::force(self)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn building_is_set_only_inside_a_build() {
        assert!(!building());
        assert!(build_outside_request(building));
        assert!(!building());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_nested_build_keeps_the_outer_build_marked() {
        let (inner, after_inner) = build_outside_request(|| {
            let inner = build_outside_request(building);
            (inner, building())
        });
        assert!(inner);
        assert!(after_inner, "the outer build is still running");
        assert!(!building());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_panicking_build_clears_the_mark() {
        let result = std::panic::catch_unwind(|| {
            build_outside_request::<()>(|| panic!("this build fails on purpose"))
        });
        assert!(result.is_err());
        assert!(!building());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_table_builds_once_inside_a_marked_build() {
        static BUILDS: AtomicUsize = AtomicUsize::new(0);
        static TABLE: ProcessTable<(usize, bool)> = ProcessTable::new(|| {
            BUILDS.fetch_add(1, Ordering::Relaxed);
            (7, building())
        });
        assert_eq!(*TABLE, (7, true));
        assert_eq!(TABLE.0, 7);
        assert_eq!(BUILDS.load(Ordering::Relaxed), 1);
        assert!(!building());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn debug_output_does_not_build_the_table() {
        static TABLE: ProcessTable<u8> = ProcessTable::new(|| 5);
        assert_eq!(format!("{TABLE:?}"), "ProcessTable(<not built>)");
        assert_eq!(*ProcessTable::force(&TABLE), 5);
        assert_eq!(format!("{TABLE:?}"), "ProcessTable(5)");
    }
}
