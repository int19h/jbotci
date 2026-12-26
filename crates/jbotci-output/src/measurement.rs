#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};

thread_local! {
    static PHONEME_CONVERSIONS: jbotci_budget::WorkCounter =
        const { jbotci_budget::WorkCounter::new("phoneme conversions") };
    static QUOTE_BODY_COPIES: jbotci_budget::WorkCounter =
        const { jbotci_budget::WorkCounter::new("quote body copies") };
    static ERROR_BODY_COPIES: jbotci_budget::WorkCounter =
        const { jbotci_budget::WorkCounter::new("error body copies") };
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProjectionCounts {
    pub(crate) phoneme_conversions: usize,
    pub(crate) quote_copies: usize,
    pub(crate) error_copies: usize,
    pub(crate) sink_events: usize,
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn measure<R>(run: impl FnOnce() -> R) -> (R, ProjectionCounts) {
    let phonemes = jbotci_budget::WorkCounterGuard::begin(&PHONEME_CONVERSIONS, None);
    let quotes = jbotci_budget::WorkCounterGuard::begin(&QUOTE_BODY_COPIES, None);
    let errors = jbotci_budget::WorkCounterGuard::begin(&ERROR_BODY_COPIES, None);
    let (result, sink_events) = jbotci_budget::measure_sink_events(run);
    (
        result,
        ProjectionCounts {
            phoneme_conversions: phonemes.count() as usize,
            quote_copies: quotes.count() as usize,
            error_copies: errors.count() as usize,
            sink_events,
        },
    )
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn phoneme_conversion() {
    PHONEME_CONVERSIONS.with(jbotci_budget::WorkCounter::charge);
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn quote_copy() {
    QUOTE_BODY_COPIES.with(jbotci_budget::WorkCounter::charge);
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn error_copy() {
    ERROR_BODY_COPIES.with(jbotci_budget::WorkCounter::charge);
}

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
