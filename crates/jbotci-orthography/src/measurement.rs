//! Work counters for the tests of this crate.

#[allow(unused_imports)]
use bityzba::{ensures, requires};

thread_local! {
    static SURFACE_SPAN_VISITS: jbotci_budget::WorkCounter =
        const { jbotci_budget::WorkCounter::new("surface span visits") };
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn surface_span_visit() {
    SURFACE_SPAN_VISITS.with(jbotci_budget::WorkCounter::charge);
}

/// Count the word spans that `SourceSurface::render_range` visits in `run`.
#[requires(true)]
#[ensures(true)]
pub(crate) fn measure_surface_span_visits<R>(run: impl FnOnce() -> R) -> (R, usize) {
    let visits = jbotci_budget::WorkCounterGuard::begin(&SURFACE_SPAN_VISITS, None);
    let result = run();
    (result, visits.count() as usize)
}
