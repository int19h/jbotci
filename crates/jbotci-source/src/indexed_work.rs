use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

use bityzba::{invariant, new, requires};

/// Work recorded on the current thread during a test.
#[invariant(*table_builds > 0 || *indexed_scalars == 0)]
#[derive(Debug, Clone, Copy)]
pub struct SourceIndexWork {
    pub table_builds: usize,
    pub indexed_scalars: usize,
    pub coordinates: usize,
}

thread_local! {
    static WORK: Cell<Option<SourceIndexWorkData>> = const { Cell::new(None) };
}

/// Measure all source indexes used by one operation on this thread.
#[requires(true)]
#[bityzba::ensures(true)]
pub fn measure_source_index_work<R>(operation: impl FnOnce() -> R) -> (R, SourceIndexWork) {
    let counts = new!(SourceIndexWork {
        table_builds: 0,
        indexed_scalars: 0,
        coordinates: 0,
    });
    let previous = WORK.replace(Some(counts.into_data()));
    let result = catch_unwind(AssertUnwindSafe(operation));
    let counts = WORK.replace(previous).expect("work measurement is active");
    match result {
        Ok(result) => (result, SourceIndexWork::from_data(counts)),
        Err(payload) => resume_unwind(payload),
    }
}

#[requires(true)]
#[bityzba::ensures(true)]
pub(super) fn record_table_build(scalars: usize) {
    WORK.with(|cell| {
        if let Some(mut counts) = cell.get() {
            counts.table_builds += 1;
            counts.indexed_scalars += scalars;
            cell.set(Some(counts));
        }
    });
}

#[requires(true)]
#[bityzba::ensures(true)]
pub(super) fn record_coordinate() {
    WORK.with(|cell| {
        if let Some(mut counts) = cell.get() {
            counts.coordinates += 1;
            cell.set(Some(counts));
        }
    });
}
