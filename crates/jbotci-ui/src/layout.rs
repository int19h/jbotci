use super::*;
use std::rc::Rc;

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn vlacku_jvozba_available() -> bool {
    web_sys::window()
        .and_then(|window| window.inner_width().ok())
        .and_then(|width| width.as_f64())
        .map_or(true, |width| width >= VLACKU_JVOZBA_MIN_WIDTH_PX)
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(ret)]
pub(super) fn vlacku_jvozba_available() -> bool {
    true
}

#[cfg(any(target_arch = "wasm32", feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn update_vlacku_jvozba_availability(mut available: Signal<bool>) {
    let next = vlacku_jvozba_available();
    if *available.peek() != next {
        available.set(next);
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn cukta_toc_forced_autohide_active() -> bool {
    web_sys::window()
        .and_then(|window| window.inner_width().ok())
        .and_then(|width| width.as_f64())
        .map_or(false, |width| width <= CUKTA_TOC_FORCED_AUTOHIDE_WIDTH_PX)
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(!ret)]
pub(super) fn cukta_toc_forced_autohide_active() -> bool {
    false
}

#[cfg(any(target_arch = "wasm32", feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn update_cukta_toc_forced_autohide(mut forced_autohide: Signal<bool>) {
    let next = cukta_toc_forced_autohide_active();
    if *forced_autohide.peek() != next {
        forced_autohide.set(next);
    }
}

/// The facts about the cukta sidebar that decide which stylesheet rules size
/// the edition row, and so which box a fit verdict was measured against.
///
/// The dragged sidebar width is deliberately not here. It moves a pixel at a
/// time, and invalidating on every step would blink the tag out for the whole
/// of a drag; a box that changes continuously is what the resize observer
/// answers for, inside the same frame. What this key holds is the state whose
/// change swaps the rules that size the row at all - pinned column versus
/// viewport-clamped overlay, shown versus not - where a verdict taken under the
/// old rules says nothing about the new ones.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CuktaEditionLayoutKey {
    pub(super) uses_autohide: bool,
    pub(super) visible: bool,
}

/// A release-tag fit verdict that cannot outlive the layout it was taken in.
///
/// The renderer shows the tag only for a verdict whose key is the key it is
/// rendering under, so a verdict can never be reused for a different layout,
/// and `key: None` - which is what leaving the cukta page leaves behind - can
/// never show anything at all.
#[invariant(key.is_some() || !*fits, "a verdict measured in no layout is never a fit")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CuktaEditionReleaseFit {
    pub(super) key: Option<CuktaEditionLayoutKey>,
    pub(super) fits: bool,
}

impl CuktaEditionReleaseFit {
    /// Whether a row rendering under `key` may show the release tag.
    #[requires(true)]
    #[ensures(ret -> self.fits && self.key == Some(key))]
    pub(super) fn shows_release_tag(&self, key: CuktaEditionLayoutKey) -> bool {
        self.fits && self.key == Some(key)
    }
}

/// The verdict to carry into a render under `key`.
///
/// Reaching a layout no verdict has been taken in clears the verdict rather
/// than carrying one over, so the first render of a changed row never paints a
/// tag on the strength of an older row's measurement.
#[requires(true)]
#[ensures(ret.key == Some(key))]
#[ensures(previous.key == Some(key) -> ret.fits == previous.fits)]
#[ensures(previous.key != Some(key) -> !ret.fits)]
pub(super) fn cukta_edition_release_fit_for_layout(
    previous: CuktaEditionReleaseFit,
    key: CuktaEditionLayoutKey,
) -> CuktaEditionReleaseFit {
    new!(CuktaEditionReleaseFit {
        key: Some(key),
        fits: previous.key == Some(key) && previous.fits,
    })
}

#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
/// The verdict after measuring the row that is laid out right now.
///
/// `measured` is `None` when the row could not be measured - no box yet, styles
/// not applied - and that is not evidence that the tag fits, so it clears the
/// verdict instead of leaving the previous one in place to be reused.
#[requires(true)]
#[ensures(ret.key == previous.key)]
#[ensures(ret.fits == (measured == Some(true) && previous.key.is_some()))]
pub(super) fn cukta_edition_release_fit_after_measure(
    previous: CuktaEditionReleaseFit,
    measured: Option<bool>,
) -> CuktaEditionReleaseFit {
    new!(CuktaEditionReleaseFit {
        key: previous.key,
        fits: measured == Some(true) && previous.key.is_some(),
    })
}

/// The verdict once the cukta page is gone.
///
/// The row it was measured in no longer exists, and while it is gone nothing
/// can notice the sidebar or the window changing shape, so the verdict must not
/// survive to be reused when the page is entered again.
#[requires(true)]
#[ensures(ret.key.is_none() && !ret.fits)]
pub(super) fn cukta_edition_release_fit_unmounted() -> CuktaEditionReleaseFit {
    new!(CuktaEditionReleaseFit {
        key: None,
        fits: false,
    })
}

/// One measurement's claim on the verdict.
///
/// It is an identity rather than a number. The state holds the claim that may
/// still write, every measurement carries its own, and two claims are the same
/// claim only when they are the same allocation. A measurement keeps its claim
/// alive for as long as it is in flight, so the allocation behind a claim that
/// is still being compared cannot be released and cannot be recycled into a
/// second claim that would compare equal to the first. There is therefore no
/// counter to exhaust, no value that can come round again, and no assumption
/// about how long a document lives.
#[invariant(true)]
#[derive(Debug, Clone)]
pub(super) struct CuktaEditionFitClaim(Rc<()>);

impl CuktaEditionFitClaim {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn new() -> Self {
        Self(Rc::new(()))
    }
}

impl PartialEq for CuktaEditionFitClaim {
    /// Claims are compared as identities, never as values: every claim wraps
    /// the same empty value, and it is which allocation it is that carries the
    /// meaning.
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for CuktaEditionFitClaim {}

/// The verdict the renderer reads, together with the claim that decides which
/// measurement is still allowed to write it.
///
/// Measurements are asked for from several places and, on the desktop webview,
/// answer over an asynchronous bridge, so two of them can be outstanding at
/// once and can finish in either order. Each one takes a fresh claim as it is
/// issued, and only a result whose claim is still the state's may write, so a
/// slower measurement can never overwrite a faster newer one. Leaving the page
/// takes a claim too, which is what keeps a measurement issued before an
/// unmount from writing into the identical layout after a remount.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct CuktaEditionReleaseFitState {
    pub(super) verdict: Signal<CuktaEditionReleaseFit>,
    pub(super) claim: Signal<CuktaEditionFitClaim>,
}

impl CuktaEditionReleaseFitState {
    /// Take a fresh claim, which invalidates every measurement already in
    /// flight.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn claim_measurement(&self) -> CuktaEditionFitClaim {
        let mut held = self.claim;
        let claimed = CuktaEditionFitClaim::new();
        held.set(claimed.clone());
        claimed
    }

    /// Give up whatever is in flight without issuing a measurement, which is
    /// what leaving the page does.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn abandon_measurements(&self) {
        let _ = self.claim_measurement();
    }

    #[cfg(any(target_arch = "wasm32", feature = "desktop"))]
    /// Write the result of the measurement that took `claim`, if that
    /// measurement is still the one being waited for.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn apply_measurement(
        &self,
        measured_for: Option<CuktaEditionLayoutKey>,
        claim: &CuktaEditionFitClaim,
        measured: Option<bool>,
    ) {
        let mut verdict = self.verdict;
        let current = *verdict.peek();
        if !cukta_edition_release_fit_accepts_result(
            current,
            measured_for,
            claim,
            &self.claim.peek(),
        ) {
            return;
        }
        let next = cukta_edition_release_fit_after_measure(current, measured);
        if current != next {
            verdict.set(next);
        }
    }
}

#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
/// Whether the measurement that took `claim`, for the layout `measured_for`,
/// may still be written into `current`.
///
/// Both halves matter and neither implies the other. The claim rejects a result
/// that some later measurement has already superseded, including one issued
/// before an unmount that comes back after a remount into the very same layout,
/// which a layout comparison alone cannot tell apart. The layout comparison
/// rejects a result that describes a row sized by rules that are no longer in
/// force.
#[requires(true)]
#[ensures(ret == (claim == held_claim && current.key == measured_for))]
pub(super) fn cukta_edition_release_fit_accepts_result(
    current: CuktaEditionReleaseFit,
    measured_for: Option<CuktaEditionLayoutKey>,
    claim: &CuktaEditionFitClaim,
    held_claim: &CuktaEditionFitClaim,
) -> bool {
    claim == held_claim && current.key == measured_for
}

#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
/// Whether the cukta edition row can show the release tag beside the title.
///
/// `available_width` is the row's own content box; `required_width` is the
/// width of the row's hidden fit probe, which lays the same title and the same
/// tag out on one unbroken line with the row's own column gap. Comparing those
/// two decides the tag's fit from the boxes the reader actually has, so a
/// dragged sidebar, a browser zoom, a font that has just finished loading, or a
/// re-vendored book with a longer title each move the answer by themselves and
/// no width threshold is written down anywhere.
///
/// The comparison is exact rather than tolerant: a row that needs even a
/// fraction of a pixel more than it has cannot show the tag whole, and showing
/// it anyway is what a tolerance would do. Both widths are read as the
/// fractional layout widths the browser computed, so neither side is rounded
/// before they are compared.
#[requires(available_width >= 0.0)]
#[requires(required_width >= 0.0)]
#[ensures(required_width <= available_width -> ret)]
#[ensures(required_width > available_width -> !ret)]
pub(super) fn cukta_edition_release_fits(available_width: f64, required_width: f64) -> bool {
    required_width <= available_width
}

/// The attribute the fit observer marks the edition row with, and the value it
/// marks it with, while the row cannot hold the release tag. The renderer never
/// writes either, which is what lets the mark outlive a render.
#[cfg(target_arch = "wasm32")]
const CUKTA_EDITION_FIT_ATTRIBUTE: &str = "data-cukta-edition-fit";
#[cfg(target_arch = "wasm32")]
const CUKTA_EDITION_FIT_UNFIT: &str = "unfit";

/// The edition row of the cukta sidebar header.
///
/// Scoped to the header rather than matched document-wide, and everything else
/// is then looked up inside the row itself, so that a measurement can only ever
/// pair a row with its own probe.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn cukta_edition_row() -> Option<web_sys::Element> {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| {
            document
                .query_selector(".cll-toc-head .cll-edition")
                .ok()
                .flatten()
        })
}

/// The width a box has for its own content, with padding and borders removed.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret >= 0.0)]
pub(super) fn element_content_box_width(element: &web_sys::Element) -> f64 {
    let width = element.get_bounding_client_rect().width();
    let Some(style) =
        web_sys::window().and_then(|window| window.get_computed_style(element).ok().flatten())
    else {
        return width.max(0.0);
    };
    let inset: f64 = [
        "padding-left",
        "padding-right",
        "border-left-width",
        "border-right-width",
    ]
    .iter()
    .map(|property| {
        style
            .get_property_value(property)
            .ok()
            .and_then(|value| value.trim_end_matches("px").parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value >= 0.0)
            .unwrap_or(0.0)
    })
    .sum();
    (width - inset).max(0.0)
}

/// `None` when the row cannot be measured yet, which is not the same answer as
/// "the tag does not fit": before the stylesheet has applied, or while the
/// sidebar has no box, both measure as nothing, and the caller must not read
/// that as a fit.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn measure_cukta_edition_release_fit_in(row: &web_sys::Element) -> Option<bool> {
    let probe = row
        .query_selector(":scope > .cll-edition-fit-probe")
        .ok()
        .flatten()?;
    let available_width = element_content_box_width(row);
    // The probe's own border box rather than `element_layout_width`: the latter
    // also takes `scrollWidth`, which is an integer, and rounding the
    // requirement up would drop the tag on a row that has room for it by part
    // of a pixel. The probe is sized to `max-content` and cannot overflow
    // itself, so its fractional rect width is the exact requirement.
    let required_width = probe.get_bounding_client_rect().width();
    if available_width <= 0.0 || required_width <= 0.0 {
        return None;
    }
    Some(cukta_edition_release_fits(available_width, required_width))
}

/// Take the tag out of the row being painted, or put it back, to match a
/// measurement just taken.
///
/// Which element exists is the renderer's decision, but the renderer cannot run
/// before the browser paints a box that changed underneath it: an overlay
/// clamped to the viewport, a dragged splitter, or a zoom relays the row out
/// with no render of its own. This runs from the resize observer, inside that
/// same frame and before the paint, and the render that follows then adds or
/// removes the element itself. The stylesheet hides the slot from this
/// attribute with `display: none` rather than a visual hide, because even for
/// that one frame a tag that is not shown must not be announced or tabbed to.
///
/// The mark goes on the row and not on the slot, and is an attribute the
/// renderer never writes. The slot is the element the renderer creates and
/// destroys as the verdict moves, so a mark on it is erased by any render that
/// replaces it, leaving the tag painted in a row that does not fit it until
/// something else happens to look. The row is rendered unconditionally and kept
/// across renders, so a mark there survives every slot replacement, and nothing
/// in the renderer's own attributes can clear it. If the row itself is replaced
/// the page has been remounted, and the verdict was cleared on the way out, so
/// there is no tag to guard until a fresh measurement says there is.
///
/// It is cleared here as soon as a measurement says the tag fits again, so it
/// cannot strand a tag that has room for it.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn apply_cukta_edition_release_fit_to_dom(row: &web_sys::Element, fits: bool) {
    // Only written when it actually changes. This runs from inside a resize
    // observer, and a write that re-dirties an observed box would have the
    // browser deliver the observation again for no reason.
    match (fits, row.has_attribute(CUKTA_EDITION_FIT_ATTRIBUTE)) {
        (true, true) => {
            let _ = row.remove_attribute(CUKTA_EDITION_FIT_ATTRIBUTE);
        }
        (false, false) => {
            let _ = row.set_attribute(CUKTA_EDITION_FIT_ATTRIBUTE, CUKTA_EDITION_FIT_UNFIT);
        }
        _ => {}
    }
}

/// Measure the row as it stands and record what was found, hiding or restoring
/// the tag in the same breath.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn update_cukta_edition_release_fit_now(
    fit: CuktaEditionReleaseFitState,
    claim: &CuktaEditionFitClaim,
) {
    let Some(row) = cukta_edition_row() else {
        // No row means the cukta page is not on screen; its teardown owns the
        // verdict in that case, and there is nothing here to measure.
        return;
    };
    let measured_for = fit.verdict.peek().key;
    let measured = measure_cukta_edition_release_fit_in(&row);
    // The row in front of us is the one being painted, so the guard is applied
    // whatever the claim says. Only the verdict is subject to ownership.
    apply_cukta_edition_release_fit_to_dom(&row, measured == Some(true));
    fit.apply_measurement(measured_for, claim, measured);
}

/// A resize observer watching one root element and whatever else it was asked
/// to watch, kept alive for as long as its owner is mounted.
///
/// Both fit decisions that rest on hidden probes (the cukta edition row and the
/// vlacku filter controls) need the same thing: a re-decision in the frame in
/// which the box, or a probe's width, changes, whatever caused the change and
/// whether or not anything re-rendered. A window `resize` event misses a
/// sidebar being dragged, a pane opening and a font arriving, so the element
/// boxes themselves are watched.
#[cfg(target_arch = "wasm32")]
#[invariant(true)]
pub(super) struct ElementResizeObserver {
    observer: web_sys::ResizeObserver,
    /// The element this observer was attached for, kept so that a root the
    /// renderer has replaced can be recognised rather than silently watched
    /// forever.
    root: web_sys::Element,
    // Dropping the closure would leave the observer calling into freed memory,
    // so it is owned here and released with the observer.
    _callback: Closure<dyn FnMut(js_sys::Array, web_sys::ResizeObserver)>,
}

#[cfg(target_arch = "wasm32")]
impl ElementResizeObserver {
    /// Watch every element of `watched` and call `on_resize` after layout and
    /// before paint whenever any of them changes size. The observation that the
    /// browser delivers when an element starts being watched makes `on_resize`
    /// run once for the state the elements are in now.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn attach(
        root: web_sys::Element,
        watched: &[&web_sys::Element],
        on_resize: Callback<()>,
    ) -> Option<Self> {
        let callback = Closure::<dyn FnMut(js_sys::Array, web_sys::ResizeObserver)>::new(
            move |_entries: js_sys::Array, _observer: web_sys::ResizeObserver| on_resize.call(()),
        );
        let observer = web_sys::ResizeObserver::new(callback.as_ref().unchecked_ref()).ok()?;
        let registration = Self {
            observer,
            root,
            _callback: callback,
        };
        for element in watched {
            registration.observer.observe(element);
        }
        Some(registration)
    }

    /// Whether this observer is still watching the root that is in the document.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn watches(&self, root: &web_sys::Element) -> bool {
        self.root.is_same_node(Some(root))
    }
}

#[cfg(target_arch = "wasm32")]
impl Drop for ElementResizeObserver {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        self.observer.disconnect();
    }
}

/// Watch the edition row and its fit probe, and re-decide the fit inside the
/// frame either of them changes shape.
///
/// A resize observer runs after layout and before paint, so the tag is taken
/// out of a row that has just become too narrow in the very frame that
/// narrowed it, whatever narrowed it and whether or not anything re-rendered.
/// The probe is watched as well, because a font arriving or a zoom changes what
/// the row needs without changing what it has.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn observe_cukta_edition_row(
    row: web_sys::Element,
    on_resize: Callback<()>,
) -> Option<ElementResizeObserver> {
    let probe = row
        .query_selector(":scope > .cll-edition-fit-probe")
        .ok()
        .flatten()?;
    ElementResizeObserver::attach(row.clone(), &[&row, &probe], on_resize)
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub(super) struct CuktaEditionFitMetrics {
    pub(super) available_width: f64,
    pub(super) required_width: f64,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn measure_cukta_edition_release_fit_desktop() -> Option<bool> {
    let script = format!(
        "{}\nreturn measureEdition(...editionBoxes(jbotciShell));",
        include_str!("desktop/edition-boxes.js"),
    );
    let metrics: CuktaEditionFitMetrics = eval_in_app_shell(&script).join().await.ok()?;
    Some(cukta_edition_release_fits(
        metrics.available_width.max(0.0),
        metrics.required_width.max(0.0),
    ))
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) async fn update_cukta_edition_release_fit_scheduled(
    fit: CuktaEditionReleaseFitState,
    claim: CuktaEditionFitClaim,
) {
    update_cukta_edition_release_fit_now(fit, &claim);
}

/// Unlike the browser path, this one awaits - retry frames, and then the bridge
/// round-trip itself - so by the time it has an answer the layout may have
/// moved on and other measurements may have been issued and even finished. It
/// carries the claim it was issued with and the layout it set out to measure,
/// and `apply_measurement` writes only if both still hold, so neither a
/// superseded measurement nor one that outlived its layout can land.
#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn update_cukta_edition_release_fit_scheduled(
    fit: CuktaEditionReleaseFitState,
    claim: CuktaEditionFitClaim,
) {
    let measured_for = fit.verdict.peek().key;
    // The desktop webview can still report an unlaid-out row on the frame a
    // resize lands on, so give it the same few frames the topbar probes get.
    let mut measured = None;
    for delay_ms in [0, 16, 64] {
        platform::sleep_ms(delay_ms).await;
        measured = measure_cukta_edition_release_fit_desktop().await;
        if measured.is_some() {
            break;
        }
    }
    fit.apply_measurement(measured_for, &claim, measured);
}

/// This build has no rendered document to measure - it is the headless target
/// the crate's own tests and server-side rendering use - so there is nothing to
/// decide and the verdict is left as it is. Because that verdict starts, and on
/// leaving the page returns to, "measured in no layout", the tag is simply never
/// shown here rather than shown on an unmeasured row.
#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn update_cukta_edition_release_fit_scheduled(
    fit: CuktaEditionReleaseFitState,
    claim: CuktaEditionFitClaim,
) {
    let _ = (fit, claim);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_cukta_edition_release_fit_measure(fit: CuktaEditionReleaseFitState) {
    // The claim is taken here, when the measurement is asked for, rather than
    // when it eventually runs: that is what makes a later request supersede an
    // earlier one even though both are still waiting to start.
    let claim = fit.claim_measurement();
    platform::schedule_visual_measure_task(move || async move {
        update_cukta_edition_release_fit_scheduled(fit, claim).await;
    });
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_cukta_edition_release_fit_after_fonts_ready(
    document: &web_sys::Document,
    fit: CuktaEditionReleaseFitState,
) {
    platform::schedule_after_fonts_ready(document, move || async move {
        schedule_cukta_edition_release_fit_measure(fit);
    });
}

#[requires(true)]
#[ensures(true)]
pub(super) fn update_topbar_layout(
    mut settings_layout: Signal<TopbarSettingsLayout>,
    mut settings_open: Signal<bool>,
    mut nav_layout: Signal<TopbarNavLayout>,
    next_layout: TopbarLayout,
) {
    if *settings_layout.peek() != next_layout.settings {
        settings_layout.set(next_layout.settings);
    }
    if *nav_layout.peek() != next_layout.nav {
        nav_layout.set(next_layout.nav);
    }
    if next_layout.settings == TopbarSettingsLayout::BothInline && *settings_open.peek() {
        settings_open.set(false);
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_topbar_settings_layout_measure(
    settings_layout: Signal<TopbarSettingsLayout>,
    settings_open: Signal<bool>,
    nav_layout: Signal<TopbarNavLayout>,
) {
    platform::schedule_visual_measure_task(move || async move {
        update_topbar_layout(
            settings_layout,
            settings_open,
            nav_layout,
            measure_topbar_settings_layout_scheduled().await,
        );
    });
}

#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_topbar_active_nav_sync() {
    platform::schedule_visual_measure_task(|| async {
        scroll_active_topbar_nav_into_view_scheduled().await;
    });
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) async fn scroll_active_topbar_nav_into_view_scheduled() {
    scroll_active_topbar_nav_into_view();
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn scroll_active_topbar_nav_into_view_scheduled() {
    let _ = eval_in_app_shell(
        r#"
        const active = jbotciShell.querySelector('.app-topbar-nav-carousel-track [data-topbar-nav-active="true"]');
        if (active) {
            active.scrollIntoView({ block: "nearest", inline: "center" });
        }
        return null;
        "#,
    )
    .await;
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn scroll_active_topbar_nav_into_view_scheduled() {}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) async fn measure_topbar_settings_layout_scheduled() -> TopbarLayout {
    measure_topbar_settings_layout()
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn measure_topbar_settings_layout_scheduled() -> TopbarLayout {
    let mut layout = None;
    for delay_ms in [0, 16, 64] {
        platform::sleep_ms(delay_ms).await;
        layout = measure_topbar_settings_layout_desktop().await;
        if layout.is_some() {
            break;
        }
    }
    layout.unwrap_or(new!(TopbarLayout {
        settings: TopbarSettingsLayout::BothInline,
        nav: TopbarNavLayout::Full,
    }))
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn measure_topbar_settings_layout_scheduled() -> TopbarLayout {
    new!(TopbarLayout {
        settings: TopbarSettingsLayout::BothInline,
        nav: TopbarNavLayout::Full,
    })
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_topbar_settings_layout_after_fonts_ready(
    document: &web_sys::Document,
    settings_layout: Signal<TopbarSettingsLayout>,
    settings_open: Signal<bool>,
    nav_layout: Signal<TopbarNavLayout>,
) {
    platform::schedule_after_fonts_ready(document, move || async move {
        schedule_topbar_settings_layout_measure(settings_layout, settings_open, nav_layout);
    });
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn measure_topbar_settings_layout() -> TopbarLayout {
    topbar_layout_from_probe_fits(|selector| topbar_probe_fits(selector))
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[invariant(true)]
pub(super) struct TopbarLayoutMetrics {
    pub(super) available_width: f64,
    pub(super) both_full_required_width: f64,
    pub(super) theme_full_required_width: f64,
    pub(super) none_full_required_width: f64,
    pub(super) both_carousel_required_width: f64,
    pub(super) theme_carousel_required_width: f64,
    pub(super) none_carousel_required_width: f64,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn measure_topbar_settings_layout_desktop() -> Option<TopbarLayout> {
    let metrics: TopbarLayoutMetrics = eval_in_app_shell(
        r#"
        const inner = jbotciShell.querySelector(".app-topbar-inner");
        const stylesReady = () => {
            const shell = jbotciShell;
            if (!shell) {
                return false;
            }
            const shellStyle = window.getComputedStyle(shell);
            return String(shellStyle.getPropertyValue("--topbar-bg") || "").trim().length > 0;
        };
        if (!stylesReady()) {
            return null;
        }
        const widthFor = (parent, selector) => {
            const element = parent && parent.querySelector(selector);
            if (!element) {
                return 0;
            }
            const style = window.getComputedStyle(element);
            if (style.display === "none" || style.visibility === "hidden") {
                return 0;
            }
            const rect = element.getBoundingClientRect();
            return Math.max(Number(element.scrollWidth || 0), rect.width);
        };
        const centerWidthFor = (parent) => {
            const center = parent && parent.querySelector(".app-topbar-center");
            if (!center) {
                return 0;
            }
            const style = window.getComputedStyle(center);
            if (style.display === "none" || style.visibility === "hidden") {
                return 0;
            }
            const dots = center.querySelector(".app-topbar-activity-dots");
            if (!dots) {
                return 0;
            }
            const rect = dots.getBoundingClientRect();
            return Math.max(Number(dots.scrollWidth || 0), rect.width);
        };
        const columnGapFor = (element) => {
            if (!element) {
                return 0;
            }
            const value = Number.parseFloat(window.getComputedStyle(element).columnGap || "0");
            return Number.isFinite(value) && value >= 0 ? value : 0;
        };
        const requiredFor = (selector) => {
            if (!inner) {
                return 0;
            }
            const probe = jbotciShell.querySelector(selector);
            if (!probe) {
                return 0;
            }
            const probeRect = probe.getBoundingClientRect();
            const probeWidth = Math.max(Number(probe.scrollWidth || 0), probeRect.width);
            const centerWidth = centerWidthFor(inner);
            const rightWidth = widthFor(inner, ".app-topbar-right");
            const visibleColumns = 1 + (centerWidth > 0 ? 1 : 0) + (rightWidth > 0 ? 1 : 0);
            return probeWidth + centerWidth + rightWidth + (visibleColumns - 1) * columnGapFor(inner);
        };
        const availableWidth = inner ? inner.getBoundingClientRect().width : 0;
        const bothFullRequiredWidth = requiredFor(".app-topbar-fit-probe-both-full");
        const rightWidth = widthFor(inner, ".app-topbar-right");
        if (!inner || availableWidth <= 0 || bothFullRequiredWidth <= 0 || rightWidth <= 0) {
            return null;
        }
        return {
            available_width: availableWidth,
            both_full_required_width: bothFullRequiredWidth,
            theme_full_required_width: requiredFor(".app-topbar-fit-probe-theme-full"),
            none_full_required_width: requiredFor(".app-topbar-fit-probe-none-full"),
            both_carousel_required_width: requiredFor(".app-topbar-fit-probe-both-carousel"),
            theme_carousel_required_width: requiredFor(".app-topbar-fit-probe-theme-carousel"),
            none_carousel_required_width: requiredFor(".app-topbar-fit-probe-none-carousel"),
        };
        "#,
    )
    .join()
    .await
    .ok()?;
    Some(topbar_layout_from_metrics(metrics))
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn topbar_layout_from_metrics(metrics: TopbarLayoutMetrics) -> TopbarLayout {
    topbar_layout_from_probe_fits(|selector| {
        let required_width = match selector {
            ".app-topbar-fit-probe-both-full" => metrics.both_full_required_width,
            ".app-topbar-fit-probe-theme-full" => metrics.theme_full_required_width,
            ".app-topbar-fit-probe-none-full" => metrics.none_full_required_width,
            ".app-topbar-fit-probe-both-carousel" => metrics.both_carousel_required_width,
            ".app-topbar-fit-probe-theme-carousel" => metrics.theme_carousel_required_width,
            ".app-topbar-fit-probe-none-carousel" => metrics.none_carousel_required_width,
            _ => metrics.none_carousel_required_width,
        };
        required_width <= metrics.available_width + 1.0
    })
}

#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn topbar_layout_from_probe_fits(fits: impl Fn(&str) -> bool) -> TopbarLayout {
    let candidates = [
        new!(TopbarLayout {
            settings: TopbarSettingsLayout::BothInline,
            nav: TopbarNavLayout::Full,
        }),
        new!(TopbarLayout {
            settings: TopbarSettingsLayout::ThemeInline,
            nav: TopbarNavLayout::Full,
        }),
        new!(TopbarLayout {
            settings: TopbarSettingsLayout::NoneInline,
            nav: TopbarNavLayout::Full,
        }),
        new!(TopbarLayout {
            settings: TopbarSettingsLayout::BothInline,
            nav: TopbarNavLayout::Carousel,
        }),
        new!(TopbarLayout {
            settings: TopbarSettingsLayout::ThemeInline,
            nav: TopbarNavLayout::Carousel,
        }),
        new!(TopbarLayout {
            settings: TopbarSettingsLayout::NoneInline,
            nav: TopbarNavLayout::Carousel,
        }),
    ];
    for candidate in candidates {
        if fits(topbar_layout_probe_selector(candidate)) {
            return candidate;
        }
    }
    new!(TopbarLayout {
        settings: TopbarSettingsLayout::NoneInline,
        nav: TopbarNavLayout::Carousel,
    })
}

#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn topbar_layout_probe_selector(layout: TopbarLayout) -> &'static str {
    match (layout.settings, layout.nav) {
        (TopbarSettingsLayout::BothInline, TopbarNavLayout::Full) => {
            ".app-topbar-fit-probe-both-full"
        }
        (TopbarSettingsLayout::ThemeInline, TopbarNavLayout::Full) => {
            ".app-topbar-fit-probe-theme-full"
        }
        (TopbarSettingsLayout::NoneInline, TopbarNavLayout::Full) => {
            ".app-topbar-fit-probe-none-full"
        }
        (TopbarSettingsLayout::BothInline, TopbarNavLayout::Carousel) => {
            ".app-topbar-fit-probe-both-carousel"
        }
        (TopbarSettingsLayout::ThemeInline, TopbarNavLayout::Carousel) => {
            ".app-topbar-fit-probe-theme-carousel"
        }
        (TopbarSettingsLayout::NoneInline, TopbarNavLayout::Carousel) => {
            ".app-topbar-fit-probe-none-carousel"
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(!selector.is_empty())]
#[ensures(true)]
pub(super) fn topbar_probe_fits(selector: &str) -> bool {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return true;
    };
    if !topbar_styles_ready(&document) {
        return true;
    }
    let Some(inner) = document.query_selector(".app-topbar-inner").ok().flatten() else {
        return true;
    };
    let Some(probe) = document.query_selector(selector).ok().flatten() else {
        return true;
    };
    let available_width = inner.get_bounding_client_rect().width();
    let center_width = topbar_center_content_width(&inner);
    let right_width = topbar_visible_width(&inner, ".app-topbar-right");
    let visible_columns = 1.0
        + if center_width > 0.0 { 1.0 } else { 0.0 }
        + if right_width > 0.0 { 1.0 } else { 0.0 };
    let required_width = element_layout_width(&probe)
        + center_width
        + right_width
        + (visible_columns - 1.0) * topbar_column_gap(&inner);
    required_width <= available_width + 1.0
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn topbar_styles_ready(document: &web_sys::Document) -> bool {
    let Some(shell) = document
        .query_selector(".spa-shell.app-page")
        .ok()
        .flatten()
    else {
        return false;
    };
    let Some(window) = web_sys::window() else {
        return false;
    };
    let Some(style) = window.get_computed_style(&shell).ok().flatten() else {
        return false;
    };
    style
        .get_property_value("--topbar-bg")
        .ok()
        .is_some_and(|value| !value.trim().is_empty())
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret >= 0.0)]
pub(super) fn topbar_center_content_width(parent: &web_sys::Element) -> f64 {
    let Some(center) = parent.query_selector(".app-topbar-center").ok().flatten() else {
        return 0.0;
    };
    let Some(window) = web_sys::window() else {
        return 0.0;
    };
    let Some(style) = window.get_computed_style(&center).ok().flatten() else {
        return 0.0;
    };
    if style.get_property_value("display").ok().as_deref() == Some("none")
        || style.get_property_value("visibility").ok().as_deref() == Some("hidden")
    {
        return 0.0;
    }
    center
        .query_selector(".app-topbar-activity-dots")
        .ok()
        .flatten()
        .map_or(0.0, |dots| element_layout_width(&dots))
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret >= 0.0)]
pub(super) fn topbar_visible_width(parent: &web_sys::Element, selector: &str) -> f64 {
    let Some(element) = parent.query_selector(selector).ok().flatten() else {
        return 0.0;
    };
    let Some(window) = web_sys::window() else {
        return 0.0;
    };
    let Some(style) = window.get_computed_style(&element).ok().flatten() else {
        return 0.0;
    };
    if style.get_property_value("display").ok().as_deref() == Some("none")
        || style.get_property_value("visibility").ok().as_deref() == Some("hidden")
    {
        return 0.0;
    }
    element_layout_width(&element)
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret >= 0.0)]
pub(super) fn element_layout_width(element: &web_sys::Element) -> f64 {
    f64::from(element.scroll_width()).max(element.get_bounding_client_rect().width())
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret >= 0.0)]
pub(super) fn topbar_column_gap(element: &web_sys::Element) -> f64 {
    web_sys::window()
        .and_then(|window| window.get_computed_style(element).ok().flatten())
        .and_then(|style| style.get_property_value("column-gap").ok())
        .and_then(|value| value.trim_end_matches("px").parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value >= 0.0)
        .unwrap_or(0.0)
}

/// The room the vlacku controls have, and the room each arrangement needs, in
/// CSS pixels.
///
/// These are read from boxes the browser laid out, never computed: the required
/// widths are the widths of the hidden probes (the controls in one candidate
/// arrangement, sized to `max-content`), so they follow the real font, the text
/// zoom and the platform. A box that has no width yet is not a measurement, which
/// is why every field must be positive.
#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
#[invariant(available_width.is_finite() && *available_width > 0.0)]
#[invariant(single_row_required_width.is_finite() && *single_row_required_width > 0.0)]
#[invariant(split_rows_required_width.is_finite() && *split_rows_required_width > 0.0)]
#[derive(Debug, Clone, Copy, PartialEq)]
// Only the desktop webview reports its measurements as JSON.
#[cfg_attr(
    all(not(target_arch = "wasm32"), feature = "desktop"),
    derive(Deserialize)
)]
pub(super) struct VlackuControlsMetrics {
    pub(super) available_width: f64,
    pub(super) single_row_required_width: f64,
    pub(super) split_rows_required_width: f64,
}

#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
impl VlackuControlsMetrics {
    /// What `layout` needs, or `None` for the layout that needs no more than
    /// there is.
    #[requires(true)]
    #[ensures(ret.is_some() == !layout.is_compact())]
    #[ensures(ret.is_none_or(|width| width > 0.0))]
    pub(super) fn required_width(&self, layout: VlackuControlsLayout) -> Option<f64> {
        match layout {
            VlackuControlsLayout::SingleRow => Some(self.single_row_required_width),
            VlackuControlsLayout::SplitRows => Some(self.split_rows_required_width),
            VlackuControlsLayout::Compact => None,
        }
    }
}

/// The widest arrangement whose probe fits.
///
/// The candidates are tried from the widest to the narrowest and the first that
/// fits is taken, as the top bar does with its own probes. `Compact` is the last
/// candidate and has no probe: it is what is left when nothing wider fits, so it
/// is never asked. The postconditions state that order in full, so a resolver
/// that returned a narrower arrangement than one that fits would break them;
/// they call `fits` again, which is why it must be a pure function of the
/// arrangement.
#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
#[requires(true)]
#[ensures(fits(VlackuControlsLayout::SingleRow) -> ret == VlackuControlsLayout::SingleRow)]
#[ensures(!fits(VlackuControlsLayout::SingleRow) && fits(VlackuControlsLayout::SplitRows) -> ret == VlackuControlsLayout::SplitRows)]
#[ensures(!fits(VlackuControlsLayout::SingleRow) && !fits(VlackuControlsLayout::SplitRows) -> ret == VlackuControlsLayout::Compact)]
pub(super) fn vlacku_controls_layout_from_probe_fits(
    fits: impl Fn(VlackuControlsLayout) -> bool,
) -> VlackuControlsLayout {
    [
        VlackuControlsLayout::SingleRow,
        VlackuControlsLayout::SplitRows,
    ]
    .into_iter()
    .find(|candidate| fits(*candidate))
    .unwrap_or(VlackuControlsLayout::Compact)
}

/// The arrangement the measured boxes call for.
///
/// The comparison is exact rather than tolerant: a probe that needs even a
/// fraction of a pixel more than the controls have cannot be laid out on one
/// line there, and a tolerance would only move the point at which it wraps.
#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
#[requires(true)]
#[ensures(metrics.single_row_required_width <= metrics.available_width -> ret == VlackuControlsLayout::SingleRow)]
#[ensures(metrics.single_row_required_width > metrics.available_width && metrics.split_rows_required_width <= metrics.available_width -> ret == VlackuControlsLayout::SplitRows)]
#[ensures(metrics.single_row_required_width > metrics.available_width && metrics.split_rows_required_width > metrics.available_width -> ret == VlackuControlsLayout::Compact)]
pub(super) fn vlacku_controls_layout_from_metrics(
    metrics: VlackuControlsMetrics,
) -> VlackuControlsLayout {
    vlacku_controls_layout_from_probe_fits(|layout| {
        metrics
            .required_width(layout)
            .is_none_or(|required| required <= metrics.available_width)
    })
}

/// Make `next` the layout, and close the dropdown if `next` has none.
///
/// The dropdown is a `Compact` thing: in the other layouts the same panel is part
/// of the row, so an open flag left over would reopen the dropdown the next time
/// the window narrows, with no user action. The top bar closes its settings menu
/// in the same way when it leaves its popout layout.
#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
#[requires(true)]
#[ensures(*controls.layout.peek() == next)]
#[ensures(!next.is_compact() -> !*controls.filters_open.peek())]
pub(super) fn update_vlacku_controls_layout(
    controls: VlackuControlsState,
    next: VlackuControlsLayout,
) {
    let mut layout = controls.layout;
    if *layout.peek() != next {
        layout.set(next);
    }
    if !next.is_compact() {
        controls.close_filters();
    }
}

/// The dictionary form that holds the live controls and their probes.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn vlacku_controls_form() -> Option<web_sys::Element> {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| {
            document
                .query_selector(".vlacku-page .dictionary-form")
                .ok()
                .flatten()
        })
}

/// `None` when the controls cannot be measured yet, which is not the same answer
/// as "nothing fits": before the stylesheet has applied, or while the page has no
/// box, everything measures as nothing, and the layout must stay as it is.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn measure_vlacku_controls_metrics() -> Option<VlackuControlsMetrics> {
    let form = vlacku_controls_form()?;
    let controls = form
        .query_selector(":scope > .dictionary-controls")
        .ok()
        .flatten()?;
    let probe_width = |selector: &str| -> Option<f64> {
        // The probe's own border box rather than `element_layout_width`: that
        // takes `scrollWidth`, which is an integer, and rounding a requirement
        // up would drop an arrangement that has room by part of a pixel.
        form.query_selector(selector)
            .ok()
            .flatten()
            .map(|probe| probe.get_bounding_client_rect().width())
    };
    let single_row_required_width =
        probe_width(":scope > .vlacku-controls-probes > .is-single-row")?;
    let split_rows_required_width =
        probe_width(":scope > .vlacku-controls-probes > .is-split-rows")?;
    try_new!(VlackuControlsMetrics {
        available_width: element_content_box_width(&controls),
        single_row_required_width: single_row_required_width,
        split_rows_required_width: split_rows_required_width,
    })
    .ok()
}

/// Measure now and apply the answer in the same breath, which is what a resize
/// observer needs: it runs after layout and before paint.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn update_vlacku_controls_layout_now(controls: VlackuControlsState) {
    if let Some(metrics) = measure_vlacku_controls_metrics() {
        update_vlacku_controls_layout(controls, vlacku_controls_layout_from_metrics(metrics));
    }
}

/// Watch the live controls and both probes. The controls change when the window,
/// the jvozba pane or the page zoom changes the room; a probe changes when a font
/// arrives or the text size changes what the controls need.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn observe_vlacku_controls(
    form: web_sys::Element,
    on_resize: Callback<()>,
) -> Option<ElementResizeObserver> {
    let live = form
        .query_selector(":scope > .dictionary-controls")
        .ok()
        .flatten()?;
    let probes = form
        .query_selector_all(":scope > .vlacku-controls-probes > .vlacku-controls-probe")
        .ok()?;
    let mut watched = vec![live];
    for index in 0..probes.length() {
        watched.push(probes.item(index)?.dyn_into::<web_sys::Element>().ok()?);
    }
    let watched_refs: Vec<&web_sys::Element> = watched.iter().collect();
    ElementResizeObserver::attach(form, &watched_refs, on_resize)
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) async fn measure_vlacku_controls_layout_scheduled() -> Option<VlackuControlsLayout> {
    measure_vlacku_controls_metrics().map(vlacku_controls_layout_from_metrics)
}

/// The same measurement through the webview's own script engine. It retries a few
/// frames, as the top bar does, because the webview can report an unlaid-out page
/// on the frame a resize lands on.
#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn measure_vlacku_controls_layout_scheduled() -> Option<VlackuControlsLayout> {
    for delay_ms in [0, 16, 64] {
        platform::sleep_ms(delay_ms).await;
        if let Some(metrics) = measure_vlacku_controls_metrics_desktop().await {
            return Some(vlacku_controls_layout_from_metrics(metrics));
        }
    }
    None
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn measure_vlacku_controls_metrics_desktop() -> Option<VlackuControlsMetrics> {
    // The page reports `null` for anything it cannot measure; numbers that
    // break the metrics' invariant are rejected when they are deserialized.
    let metrics: Option<VlackuControlsMetrics> = eval_in_app_shell(
        r#"
        const form = jbotciShell.querySelector(".vlacku-page .dictionary-form");
        const controls = form && form.querySelector(":scope > .dictionary-controls");
        const single = form && form.querySelector(":scope > .vlacku-controls-probes > .is-single-row");
        const split = form && form.querySelector(":scope > .vlacku-controls-probes > .is-split-rows");
        if (!controls || !single || !split) {
            return null;
        }
        const style = window.getComputedStyle(controls);
        const inset = ["paddingLeft", "paddingRight", "borderLeftWidth", "borderRightWidth"]
            .reduce((sum, property) => {
                const value = Number.parseFloat(style[property]);
                return sum + (Number.isFinite(value) && value >= 0 ? value : 0);
            }, 0);
        const widths = {
            available_width: controls.getBoundingClientRect().width - inset,
            single_row_required_width: single.getBoundingClientRect().width,
            split_rows_required_width: split.getBoundingClientRect().width,
        };
        return Object.values(widths).every((width) => width > 0) ? widths : null;
        "#,
    )
    .join()
    .await
    .ok()?;
    metrics
}

#[cfg(any(target_arch = "wasm32", feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_vlacku_controls_layout_measure(controls: VlackuControlsState) {
    platform::schedule_visual_measure_task(move || async move {
        if let Some(next) = measure_vlacku_controls_layout_scheduled().await {
            update_vlacku_controls_layout(controls, next);
        }
    });
}

/// The headless build has no document to measure, so it never has a layout to
/// apply.
#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_vlacku_controls_layout_measure(controls: VlackuControlsState) {
    let _ = controls;
}

/// A font that arrives after the first measurement changes what the probes need;
/// the probe observer sees that too, and this makes the first answer already
/// account for the fonts the page is waiting for.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_vlacku_controls_layout_after_fonts_ready(controls: VlackuControlsState) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    platform::schedule_after_fonts_ready(&document, move || async move {
        schedule_vlacku_controls_layout_measure(controls);
    });
}

/// The Filters button, which is part of the dropdown as far as dismissal goes: a
/// press on it is the button's own toggle, not a press outside.
#[cfg(target_arch = "wasm32")]
const VLACKU_FILTERS_BUTTON_SELECTOR: &str =
    ".vlacku-page .dictionary-form > .dictionary-controls > .filters-button";

/// Listeners on the document that dismiss the open dropdown, held for as long as
/// it is open.
///
/// They are on the document, in the capture phase, because the controls cannot
/// know what a user does elsewhere on the page: a press on the top bar, the
/// settings menu or the jvozba pane is above anything this page could lay over
/// them, focus can move out of the dropdown by keyboard into what it covers, and
/// the page-find field handles Escape before it could reach the dropdown. They
/// are removed when this is dropped, which is when the dropdown closes, the
/// layout leaves `Compact`, or the page goes away.
#[cfg(target_arch = "wasm32")]
#[invariant(true)]
pub(super) struct VlackuFiltersDismissal {
    _listeners: [super::browser_dom::DomListener; 3],
}

/// Whether `event` happened outside the dropdown and its button.
///
/// An event with no node as its target is outside: nothing in the dropdown is it.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn event_is_outside_vlacku_filters(event: &web_sys::Event) -> bool {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return true;
    };
    let Some(target) = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Node>().ok())
    else {
        return true;
    };
    let inside = |element: Option<web_sys::Element>| {
        element.is_some_and(|element| element.contains(Some(&target)))
    };
    !inside(document.get_element_by_id(VLACKU_FILTER_PANEL_ID))
        && !inside(
            document
                .query_selector(VLACKU_FILTERS_BUTTON_SELECTOR)
                .ok()
                .flatten(),
        )
}

/// Put focus back on the Filters button, which is where a keyboard user opened
/// the dropdown from. Focus is moved in the document rather than remembered from
/// when the button was drawn, because a tap on the button does not focus it on
/// every host.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn focus_vlacku_filters_button() {
    if let Some(button) = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| {
            document
                .query_selector(VLACKU_FILTERS_BUTTON_SELECTOR)
                .ok()
                .flatten()
        })
        .and_then(|button| button.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let _ = button.focus();
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn use_vlacku_filter_handlers(
    controls: VlackuControlsState,
) -> impl Fn() -> Option<VlackuFiltersDismissal> {
    use super::browser_dom::DomListener;

    let dismiss_outside = use_callback(move |event: web_sys::Event| {
        if event_is_outside_vlacku_filters(&event) {
            controls.close_filters();
        }
    });
    let escape = use_callback(move |event: web_sys::Event| {
        let Some(key) = event.dyn_ref::<web_sys::KeyboardEvent>() else {
            return;
        };
        if key.key() != "Escape" {
            return;
        }
        // Keep Escape from clearing the page-find query or the search field.
        event.stop_propagation();
        event.prevent_default();
        controls.close_filters();
        focus_vlacku_filters_button();
    });
    move || {
        let document = web_sys::window()?.document()?;
        Some(VlackuFiltersDismissal {
            _listeners: [
                DomListener::attach(
                    document.as_ref(),
                    "pointerdown",
                    true,
                    dismiss_outside.into_closure(),
                )
                .ok()?,
                DomListener::attach(
                    document.as_ref(),
                    "focusin",
                    true,
                    dismiss_outside.into_closure(),
                )
                .ok()?,
                DomListener::attach(document.as_ref(), "keydown", true, escape.into_closure())
                    .ok()?,
            ],
        })
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn mount_vlacku_filters_dismissal(
    slot: DesktopBridgeSlot,
    mount: DesktopMountId,
    controls: VlackuControlsState,
) {
    mount_bridge(
        slot,
        "vlacku-filters",
        mount,
        include_str!("desktop/filters.js"),
        move |(): (), _| controls.close_filters(),
    );
}

/// The headless build has no document to listen on, and so never has anything to
/// dismiss: this type has no values.
#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
pub(super) type VlackuFiltersDismissal = std::convert::Infallible;

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(ret.is_none())]
pub(super) fn install_vlacku_filters_dismissal(
    controls: VlackuControlsState,
) -> Option<VlackuFiltersDismissal> {
    let _ = controls;
    None
}

#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_page_find_match_scroll(
    match_index: usize,
    is_current: impl FnOnce() -> bool + 'static,
) {
    platform::schedule_layout_task_after_delay(0, move || async move {
        if is_current() {
            scroll_page_find_match_scheduled(match_index).await;
        }
    });
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) async fn scroll_page_find_match_scheduled(match_index: usize) {
    scroll_page_find_match(match_index);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn scroll_page_find_match_scheduled(match_index: usize) {
    scroll_page_find_match_desktop(match_index).await;
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn scroll_page_find_match_scheduled(_match_index: usize) {}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn scroll_page_find_match(match_index: usize) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let selector = format!(r#"[data-page-find-match-index="{match_index}"]"#);
    if let Ok(Some(element)) = document.query_selector(&selector) {
        element.scroll_into_view();
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn event_is_page_find_shortcut(event: &web_sys::Event) -> bool {
    let key = js_event_string_property(event, "key")
        .unwrap_or_default()
        .to_lowercase();
    let ctrl_key = js_event_bool_property(event, "ctrlKey");
    let meta_key = js_event_bool_property(event, "metaKey");
    let alt_key = js_event_bool_property(event, "altKey");
    (ctrl_key || meta_key) && !alt_key && key == "f"
}

#[cfg(target_arch = "wasm32")]
#[requires(!name.is_empty())]
#[ensures(true)]
pub(super) fn js_event_string_property(event: &web_sys::Event, name: &str) -> Option<String> {
    js_sys::Reflect::get(event.as_ref(), &JsValue::from_str(name))
        .ok()
        .and_then(|value| value.as_string())
}

#[cfg(target_arch = "wasm32")]
#[requires(!name.is_empty())]
#[ensures(true)]
pub(super) fn js_event_bool_property(event: &web_sys::Event, name: &str) -> bool {
    js_sys::Reflect::get(event.as_ref(), &JsValue::from_str(name))
        .ok()
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn focus_page_find_input() {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Some(element) = document.get_element_by_id(PAGE_FIND_INPUT_ID) else {
        return;
    };
    if let Ok(input) = element.dyn_into::<web_sys::HtmlInputElement>() {
        let _ = input.focus();
        input.select();
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn scroll_active_topbar_nav_into_view() {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Ok(Some(element)) = document
        .query_selector(r#".app-topbar-nav-carousel-track [data-topbar-nav-active="true"]"#)
    else {
        return;
    };
    let options = js_sys::Object::new();
    let _ = js_sys::Reflect::set(
        options.as_ref(),
        &JsValue::from_str("block"),
        &JsValue::from_str("nearest"),
    );
    let _ = js_sys::Reflect::set(
        options.as_ref(),
        &JsValue::from_str("inline"),
        &JsValue::from_str("center"),
    );
    if let Ok(function) =
        js_sys::Reflect::get(element.as_ref(), &JsValue::from_str("scrollIntoView"))
            .and_then(|value| value.dyn_into::<js_sys::Function>())
    {
        let _ = function.call1(element.as_ref(), options.as_ref());
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn scroll_page_find_match_desktop(match_index: usize) {
    let script = format!(
        r#"
        const element = jbotciShell.querySelector('[data-page-find-match-index="{match_index}"]');
        if (element) {{
            element.scrollIntoView({{ block: "center", inline: "nearest" }});
        }}
        return null;
        "#
    );
    let _ = eval_in_app_shell(&script).await;
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_theme_switch(
    mut settings: Signal<UserSettings>,
    current: ThemeMode,
) -> Element {
    rsx! {
        div { class: "theme-switch", aria_label: "Theme mode", role: "group",
            button {
                class: theme_button_class(current == ThemeMode::Auto),
                r#type: "button",
                aria_label: "Use system theme",
                aria_pressed: pressed_attr(current == ThemeMode::Auto),
                onclick: move |_| set_theme(&mut settings, ThemeMode::Auto),
                "◐"
            }
            button {
                class: theme_button_class(current == ThemeMode::Day),
                r#type: "button",
                aria_label: "Use light theme",
                aria_pressed: pressed_attr(current == ThemeMode::Day),
                onclick: move |_| set_theme(&mut settings, ThemeMode::Day),
                "☀"
            }
            button {
                class: theme_button_class(current == ThemeMode::Night),
                r#type: "button",
                aria_label: "Use dark theme",
                aria_pressed: pressed_attr(current == ThemeMode::Night),
                onclick: move |_| set_theme(&mut settings, ThemeMode::Night),
                "☾"
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_orthography_switch(
    mut settings: Signal<UserSettings>,
    current: GentufaOrthography,
) -> Element {
    rsx! {
        div {
            class: "theme-switch orthography-switch",
            aria_label: "Orthography",
            role: "group",
            title: "Orthography icons: j = latin, ж = cyrillic,  = zbalermorna",
            button {
                class: orthography_button_class(current == GentufaOrthography::Latin, false),
                r#type: "button",
                aria_label: "Latin orthography",
                aria_pressed: pressed_attr(current == GentufaOrthography::Latin),
                onclick: move |_| set_orthography(&mut settings, GentufaOrthography::Latin),
                span { class: "orthography-btn-icon", "j" }
            }
            button {
                class: orthography_button_class(current == GentufaOrthography::Cyrillic, false),
                r#type: "button",
                aria_label: "Cyrillic orthography",
                aria_pressed: pressed_attr(current == GentufaOrthography::Cyrillic),
                onclick: move |_| set_orthography(&mut settings, GentufaOrthography::Cyrillic),
                span { class: "orthography-btn-icon", "ж" }
            }
            button {
                class: orthography_button_class(current == GentufaOrthography::Zbalermorna, true),
                r#type: "button",
                aria_label: "Zbalermorna orthography",
                aria_pressed: pressed_attr(current == GentufaOrthography::Zbalermorna),
                onclick: move |_| set_orthography(&mut settings, GentufaOrthography::Zbalermorna),
                span { class: "orthography-btn-icon", "" }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_dialect_control(
    mut dialect: Signal<String>,
    dialect_settings: DialectSettings,
    mut picker_open: Signal<bool>,
) -> Element {
    let formula_text = dialect.read().clone();
    let picker_is_open = *picker_open.read();
    let picker_names = gentufa_picker_dialect_names(&dialect_settings);
    let selected_references = dialect_formula_top_level_references(&formula_text)
        .into_iter()
        .collect::<BTreeSet<_>>();
    rsx! {
        div { class: "gentufa-dialect-control",
            button {
                class: "gentufa-dialect-label",
                r#type: "button",
                aria_expanded: if picker_is_open { "true" } else { "false" },
                onclick: move |_| {
                    let next = !*picker_open.read();
                    picker_open.set(next);
                },
                "Dialect:"
            }
            div { class: "gentufa-dialect-input-shell",
                div { class: "gentufa-dialect-formula-wrap",
                    pre {
                        class: "settings-dialect-definition-highlight gentufa-dialect-formula-highlight",
                        aria_hidden: "true",
                        { render_dialect_highlight(&formula_text) }
                    }
                    textarea {
                        class: "settings-text-input settings-dialect-definition gentufa-dialect-formula-input",
                        rows: "1",
                        value: "{formula_text}",
                        placeholder: "baseline (CLL + xorlo + LTR-magic)",
                        spellcheck: "false",
                        aria_label: "Dialect formula",
                        oninput: move |event| {
                            dialect.set(event.value());
                        },
                    }
                }
                if picker_is_open {
                    div { class: "gentufa-dialect-picker",
                        for name in picker_names.iter() {
                            {
                                let item_name = name.clone();
                                let checked = selected_references.contains(name);
                                rsx! {
                                    label { class: "gentufa-dialect-picker-row",
                                        input {
                                            r#type: "checkbox",
                                            checked,
                                            onchange: move |_| {
                                                let current = dialect.read().clone();
                                                let next = if checked {
                                                    remove_dialect_formula_reference(&item_name, &current)
                                                } else {
                                                    add_dialect_formula_reference(&item_name, &current)
                                                };
                                                dialect.set(next);
                                            },
                                        }
                                        span { "{name}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gentufa_picker_dialect_names(settings: &DialectSettings) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut names = Vec::new();
    for name in builtin_dialect_names() {
        if builtin_dialect_shows_in_gentufa(settings, name) && seen.insert(name.to_owned()) {
            names.push(name.to_owned());
        }
    }
    // The first stored row owns its trimmed name. A later copy cannot
    // take its place in the picker, even when the first row is hidden.
    for custom in &settings.custom_dialects {
        let name = custom.name.trim();
        if !seen.insert(name.to_owned()) {
            continue;
        }
        // A slash stays out of the picker, and so does a name that cannot be
        // stored: an empty name, a shape the scanner rejects, or a built-in.
        if custom.show_in_gentufa
            && dialect_name_shows_in_gentufa_picker(name)
            && custom_dialect_name(&[], None, name).is_ok()
        {
            names.push(name.to_owned());
        }
    }
    names
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_dialect_highlight(text: &str) -> Element {
    let tokens = dialect_highlight_tokens(text);
    rsx! {
        for token in tokens.iter() {
            span { class: "{token.class_name}", "{token.text}" }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn dialect_highlight_tokens(text: &str) -> Vec<DialectHighlightToken> {
    let mut tokens = Vec::new();
    let chars = text.chars().collect::<Vec<_>>();
    let mut index = 0;
    while index < chars.len() {
        let character = chars[index];
        if character.is_whitespace() {
            let start = index;
            while chars.get(index).is_some_and(|value| value.is_whitespace()) {
                index += 1;
            }
            tokens.push(dialect_highlight_token(
                "dialect-token-space",
                chars[start..index].iter().collect(),
            ));
        } else if matches!(character, '(' | ')') {
            tokens.push(dialect_highlight_token(
                "dialect-token-paren",
                character.to_string(),
            ));
            index += 1;
        } else {
            let start = index;
            while chars
                .get(index)
                .is_some_and(|value| !value.is_whitespace() && !matches!(*value, '(' | ')'))
            {
                index += 1;
            }
            let token_text = chars[start..index].iter().collect::<String>();
            let class_name = dialect_highlight_class(&token_text);
            tokens.push(dialect_highlight_token(class_name, token_text));
        }
    }
    if tokens.is_empty() {
        tokens.push(dialect_highlight_token(
            "dialect-token-empty",
            String::new(),
        ));
    }
    tokens
}

#[requires(!class_name.is_empty())]
#[ensures(ret.class_name == class_name)]
pub(super) fn dialect_highlight_token(class_name: &str, text: String) -> DialectHighlightToken {
    DialectHighlightToken {
        class_name: class_name.to_owned(),
        text,
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn dialect_highlight_class(token: &str) -> &'static str {
    if token.starts_with('+') || token.starts_with('-') {
        "dialect-token-feature"
    } else if token == "↦" || token == "->" || token == "↔" || token == "<->" || token == "🣐"
    {
        "dialect-token-operator"
    } else if find_builtin_dialect(token).is_some() {
        "dialect-token-reference"
    } else {
        "dialect-token-word"
    }
}

#[cfg(target_arch = "wasm32")]
#[invariant(!corpus_json.is_empty() && !identity_json.is_empty())]
#[derive(Debug, Clone)]
struct BrowserEmbeddingCorpus {
    corpus_json: Rc<str>,
    identity_json: Rc<str>,
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static BROWSER_EMBEDDING_CORPUS: std::cell::RefCell<Option<BrowserEmbeddingCorpus>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(module = "/assets/embeddings.js")]
extern "C" {
    #[wasm_bindgen(js_name = jbotciEmbeddingConfigureWorker)]
    fn js_embedding_configure_worker(worker_url: &str);

    #[wasm_bindgen(js_name = jbotciEmbeddingConfigureOrtAssets)]
    fn js_embedding_configure_ort_assets(module_url: &str, wasm_mjs_url: &str, wasm_url: &str);

    #[wasm_bindgen(js_name = jbotciEmbeddingConfigureRemoteBase)]
    fn js_embedding_configure_remote_base(remote_base_url: &str);

    #[wasm_bindgen(js_name = jbotciEmbeddingConfigureCatalog)]
    fn js_embedding_configure_catalog(catalog_json: &str);

    #[wasm_bindgen(js_name = jbotciEmbeddingConfigureModel)]
    fn js_embedding_configure_model(model_key: &str);

    #[wasm_bindgen(js_name = jbotciEmbeddingPreferredModelKey)]
    fn js_embedding_preferred_model_key() -> String;

    #[wasm_bindgen(js_name = jbotciEmbeddingWebGpuAvailable)]
    fn js_embedding_webgpu_available() -> js_sys::Promise;

    #[wasm_bindgen(js_name = jbotciEmbeddingStatus)]
    fn js_embedding_status(corpus_identity_json: &str) -> js_sys::Promise;

    #[wasm_bindgen(js_name = jbotciEmbeddingSetup)]
    fn js_embedding_setup(
        corpus_json: &str,
        remote_base_url: &str,
        allow_browser_local_build: bool,
    ) -> js_sys::Promise;

    #[wasm_bindgen(js_name = jbotciEmbeddingAutomaticSetup)]
    fn js_embedding_automatic_setup(corpus_json: &str, remote_base_url: &str) -> js_sys::Promise;

    #[wasm_bindgen(js_name = jbotciEmbeddingRemove)]
    fn js_embedding_remove(corpus_identity_json: &str) -> js_sys::Promise;

    #[wasm_bindgen(js_name = jbotciEmbeddingCancel)]
    fn js_embedding_cancel(channel: &str);

    #[wasm_bindgen(js_name = jbotciEmbeddingSearch)]
    fn js_embedding_search(
        channel: &str,
        corpus_id: &str,
        query: &str,
        limit: usize,
        kind_filters_json: &str,
        corpus_identity_json: &str,
        entry_eligibility_json: &str,
    ) -> js_sys::Promise;
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(module = "/assets/worker-client.js")]
extern "C" {
    #[wasm_bindgen(js_name = jbotciWorkerClientAssetPin)]
    fn js_worker_client_asset_pin();
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(module = "/assets/model-catalog.js")]
extern "C" {
    #[wasm_bindgen(js_name = jbotciModelCatalogAssetPin)]
    fn js_model_catalog_asset_pin();
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(module = "/assets/compute.js")]
extern "C" {
    #[wasm_bindgen(js_name = jbotciComputeConfigureWorker)]
    fn js_compute_configure_worker(worker_url: &str);

    #[wasm_bindgen(js_name = jbotciComputeCancel)]
    fn js_compute_cancel(channel: &str);

    #[wasm_bindgen(js_name = jbotciComputeRequest)]
    fn js_compute_request(channel: &str, request_json: &str) -> js_sys::Promise;
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(js_name = jbotciComputeHandle)]
#[requires(true)]
#[ensures(true)]
pub fn jbotci_compute_handle(request_json: &str) -> Result<String, JsValue> {
    web_compute_handle(request_json).map_err(|error| JsValue::from_str(&error))
}

/// How many times this Wasm instance read or imported the embedded book. The
/// page and each compute worker have their own instance.
#[cfg(all(target_arch = "wasm32", feature = "web-cll-site-probe-tests"))]
#[wasm_bindgen(js_name = jbotciCllSiteAccessCount)]
#[requires(true)]
#[ensures(true)]
pub fn jbotci_cll_site_access_count() -> usize {
    jbotci_cll::embedded_site_access_count()
}

#[cfg(target_arch = "wasm32")]
#[requires(!request_json.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|json| !json.is_empty()) || ret.is_err())]
pub(super) fn web_compute_handle(request_json: &str) -> Result<String, String> {
    jbotci_web_core::run_web_compute_request_json(request_json).map_err(|error| error.to_string())
}

#[cfg(target_arch = "wasm32")]
#[requires(!worker_url.is_empty())]
#[ensures(true)]
pub(super) fn configure_embedding_worker_url(worker_url: &str) {
    js_embedding_configure_worker(worker_url);
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(!worker_url.is_empty())]
#[ensures(true)]
pub(super) fn configure_embedding_worker_url(worker_url: &str) {
    let _ = worker_url;
}

#[cfg(target_arch = "wasm32")]
#[requires(!module_url.is_empty())]
#[requires(!wasm_mjs_url.is_empty())]
#[requires(!wasm_url.is_empty())]
#[ensures(true)]
pub(super) fn configure_embedding_ort_assets(module_url: &str, wasm_mjs_url: &str, wasm_url: &str) {
    js_embedding_configure_ort_assets(module_url, wasm_mjs_url, wasm_url);
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(!module_url.is_empty())]
#[requires(!wasm_mjs_url.is_empty())]
#[requires(!wasm_url.is_empty())]
#[ensures(true)]
pub(super) fn configure_embedding_ort_assets(module_url: &str, wasm_mjs_url: &str, wasm_url: &str) {
    let _ = (module_url, wasm_mjs_url, wasm_url);
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn web_embeddings_base_url() -> &'static str {
    match BUILD_WEB_EMBEDDINGS_BASE_URL {
        Some(base_url) if !base_url.trim().is_empty() => base_url.trim(),
        _ => DEFAULT_WEB_EMBEDDINGS_BASE_URL,
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(!remote_base_url.is_empty())]
#[ensures(true)]
pub(super) fn configure_embedding_remote_base_url(remote_base_url: &str) {
    js_embedding_configure_remote_base(remote_base_url);
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(!remote_base_url.is_empty())]
#[ensures(true)]
pub(super) fn configure_embedding_remote_base_url(remote_base_url: &str) {
    let _ = remote_base_url;
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn configure_embedding_model_catalog() {
    js_embedding_configure_catalog(&browser_embedding_model_catalog_json());
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn configure_embedding_model_catalog() {}

#[cfg(target_arch = "wasm32")]
#[requires(is_supported_embedding_model_key(model_key))]
#[ensures(true)]
pub(super) fn configure_embedding_model_key(model_key: &str) {
    js_embedding_configure_model(model_key);
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(is_supported_embedding_model_key(model_key))]
#[ensures(true)]
pub(super) fn configure_embedding_model_key(model_key: &str) {
    let _ = model_key;
}

/// Learn whether this browser can run a model larger than the small one.
///
/// The worker already falls back when WebGPU is missing. This check uses the
/// same rule, and it runs before the first search.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) async fn embedding_webgpu_available() -> bool {
    let result = wasm_bindgen_futures::JsFuture::from(js_embedding_webgpu_available()).await;
    result
        .ok()
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(ret)]
pub(super) async fn embedding_webgpu_available() -> bool {
    true
}

/// Record the WebGPU discovery on the settings state.
///
/// Missing WebGPU selects the small model. That is not a user choice, so this
/// does not configure the worker and does not close over an in-progress setup.
#[requires(true)]
#[ensures(state.webgpu_available.is_some())]
pub(super) fn record_embedding_webgpu(state: &mut EmbeddingSettingsState, available: bool) {
    if state.phase.is_busy() {
        if state.webgpu_available.is_none() {
            state.webgpu_available = Some(available);
        }
        return;
    }
    state.webgpu_available = Some(available);
    if available
        || state.selected_model_key == F2LLM_80M_MODEL_KEY
        || !is_supported_embedding_model_key(F2LLM_80M_MODEL_KEY)
    {
        return;
    }
    state.selected_model_key = F2LLM_80M_MODEL_KEY.to_owned();
    state.selected_model_label = embedding_model_label(F2LLM_80M_MODEL_KEY).to_owned();
    state.effective_model_key = F2LLM_80M_MODEL_KEY.to_owned();
    state.remove_confirmation_open = false;
    save_embedding_model_key(F2LLM_80M_MODEL_KEY);
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn pin_worker_client_asset() {
    js_worker_client_asset_pin();
    js_model_catalog_asset_pin();
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn pin_worker_client_asset() {}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(is_supported_embedding_model_key(&ret))]
pub(super) fn preferred_embedding_model_key() -> String {
    let key = js_embedding_preferred_model_key();
    if is_supported_embedding_model_key(&key) {
        key
    } else {
        F2LLM_330M_MODEL_KEY.to_owned()
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(is_supported_embedding_model_key(&ret))]
pub(super) fn preferred_embedding_model_key() -> String {
    F2LLM_NATIVE_330M_MODEL_KEY.to_owned()
}

#[cfg(target_arch = "wasm32")]
#[requires(!worker_url.is_empty())]
#[ensures(true)]
pub(super) fn configure_compute_worker_url(worker_url: &str) {
    js_compute_configure_worker(worker_url);
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(!worker_url.is_empty())]
#[ensures(true)]
pub(super) fn configure_compute_worker_url(worker_url: &str) {
    let _ = worker_url;
}

#[requires(token.generation > 0)]
#[ensures(true)]
pub(super) async fn refresh_embedding_settings(
    settings: Signal<EmbeddingSettingsState>,
    runs: EmbeddingRunLedger,
    token: EmbeddingRunToken,
    activity: Signal<AsyncActivityState>,
) {
    let model_key = settings.peek().selected_model_key.clone();
    configure_embedding_model_key(&model_key);
    let json = match embedding_status_json(&model_key).await {
        Ok(json) => json,
        Err(error) => {
            fail_embedding_run(&settings, &runs, token, "unavailable", error);
            return;
        }
    };
    let value = serde_json::from_str::<serde_json::Value>(&json).unwrap_or(serde_json::Value::Null);
    if !embedding_status_should_auto_update(&value) {
        finish_embedding_run(&settings, &runs, token, &json, None, false);
        return;
    }
    // Accept the snapshot and start the update in one turn. A user action
    // that replaced this refresh while status was in flight starts nothing.
    let started = {
        let mut settings = settings;
        let runs = runs.clone();
        settings.with_mut(|state| {
            if !embedding_run_owns(state, token) {
                return None;
            }
            if !accept_embedding_final(state, token, &json, None, false) {
                return None;
            }
            begin_automatic_setup(state, &runs)
        })
    };
    if let Some(next) = started {
        spawn_automatic_setup(settings, runs, activity, next);
    }
}

#[requires(token.generation > 0)]
#[ensures(true)]
pub(super) async fn setup_embeddings(
    settings: Signal<EmbeddingSettingsState>,
    runs: EmbeddingRunLedger,
    token: EmbeddingRunToken,
    allow_browser_local_build: bool,
) {
    let model_key = settings.peek().effective_model_key.clone();
    configure_embedding_model_key(&model_key);
    let corpus_json = match embedding_setup_corpus_json().await {
        Ok(json) => json,
        Err(error) => {
            fail_embedding_run(&settings, &runs, token, "error", error);
            return;
        }
    };
    match embedding_setup_json(&model_key, &corpus_json, allow_browser_local_build).await {
        Ok(json) => finish_embedding_run(
            &settings,
            &runs,
            token,
            &json,
            None,
            allow_browser_local_build,
        ),
        Err(error) => {
            if !allow_browser_local_build {
                fail_embedding_run(&settings, &runs, token, "error", error);
                return;
            }
            // One status read, with no automatic setup. A split result keeps
            // the fresh corpora and appends the worker error. A failed read
            // keeps the original error and does not copy the previous corpora.
            match embedding_status_json(&model_key).await {
                Ok(json) => {
                    let decoded = embedding_settings_from_json(&json, "", &model_key);
                    let detail = embedding_manual_failure_detail(&decoded.corpora, &error);
                    finish_embedding_run(&settings, &runs, token, &json, Some(detail), false);
                }
                Err(_) => fail_embedding_run(&settings, &runs, token, "error", error),
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) async fn embedding_setup_corpus_json() -> Result<String, String> {
    browser_embedding_corpus()
        .await
        .map(|corpus| corpus.corpus_json.to_string())
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|json| json.is_empty()) || ret.is_err())]
pub(super) async fn embedding_setup_corpus_json() -> Result<String, String> {
    Ok(String::new())
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) async fn embedding_corpus_json_from_compute_worker() -> Result<String, String> {
    let response = compute_request(
        COMPUTE_CHANNEL_EMBEDDINGS,
        WebComputeRequest::EmbeddingCorpusJson,
    )
    .await?;
    let WebComputeResponse::EmbeddingCorpusJson { json } = response else {
        return Err("compute worker returned the wrong embedding corpus response".to_owned());
    };
    Ok(json)
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
async fn browser_embedding_corpus() -> Result<BrowserEmbeddingCorpus, String> {
    if let Some(corpus) = BROWSER_EMBEDDING_CORPUS.with(|cache| cache.borrow().clone()) {
        return Ok(corpus);
    }
    let corpus_json = embedding_corpus_json_from_compute_worker().await?;
    let identity_json = embedding_corpus_identity_json(&corpus_json)?;
    let corpus = new!(BrowserEmbeddingCorpus {
        corpus_json: Rc::<str>::from(corpus_json),
        identity_json: Rc::<str>::from(identity_json),
    });
    BROWSER_EMBEDDING_CORPUS.with(|cache| {
        cache.replace(Some(corpus.clone()));
    });
    Ok(corpus)
}

#[cfg(any(test, target_arch = "wasm32"))]
#[requires(!corpus_json.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|json| !json.is_empty()) || ret.is_err())]
pub(super) fn embedding_corpus_identity_json(corpus_json: &str) -> Result<String, String> {
    let corpus: serde_json::Value =
        serde_json::from_str(corpus_json).map_err(|error| error.to_string())?;
    let string_field = |camel_case: &str, snake_case: &str| {
        corpus
            .get(camel_case)
            .or_else(|| corpus.get(snake_case))
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| format!("embedding corpus is missing {camel_case}"))
    };
    let input_hash = string_field("inputHash", "input_hash")?;
    let input_format_version = string_field("inputFormatVersion", "input_format_version")?;
    let dictionary_hash = string_field("dictionaryHash", "dictionary_hash")?;
    let cll_hash = string_field("cllHash", "cll_hash")?;
    let dictionary_rows = corpus
        .get("dictionary")
        .and_then(serde_json::Value::as_array)
        .map(Vec::len)
        .ok_or_else(|| "embedding corpus dictionary must be an array".to_owned())?;
    let cll_rows = corpus
        .get("cll")
        .and_then(serde_json::Value::as_array)
        .map(Vec::len)
        .ok_or_else(|| "embedding corpus CLL must be an array".to_owned())?;
    serde_json::to_string(&serde_json::json!({
        "inputHash": input_hash,
        "inputFormatVersion": input_format_version,
        "corpora": {
            "vlacku-en": {
                "inputHash": dictionary_hash,
                "rowCount": dictionary_rows,
            },
            "cukta-cll": {
                "inputHash": cll_hash,
                "rowCount": cll_rows,
            },
        },
    }))
    .map_err(|error| error.to_string())
}

#[requires(token.generation > 0 && token.phase.is_setup())]
#[ensures(true)]
pub(super) async fn poll_embedding_settings_while_busy(
    mut settings: Signal<EmbeddingSettingsState>,
    runs: EmbeddingRunLedger,
    token: EmbeddingRunToken,
) {
    let model_key = settings.peek().effective_model_key.clone();
    loop {
        platform::sleep_ms(350).await;
        if !embedding_run_owns(&settings.peek(), token) {
            return;
        }
        let status = embedding_status_json(&model_key).await;
        if !embedding_run_owns(&settings.peek(), token) {
            return;
        }
        let Ok(json) = status else {
            continue;
        };
        let accepted = settings.with_mut(|state| accept_embedding_progress(state, token, &json));
        if accepted {
            note_verified_corpora(&runs, token.generation, &json);
        }
    }
}

#[requires(token.generation > 0)]
#[ensures(true)]
pub(super) async fn remove_embeddings(
    settings: Signal<EmbeddingSettingsState>,
    runs: EmbeddingRunLedger,
    token: EmbeddingRunToken,
) {
    let model_key = settings.peek().selected_model_key.clone();
    match embedding_remove_json(&model_key).await {
        Ok(json) => {
            finish_embedding_run(&settings, &runs, token, &json, None, false);
            let selected = settings.peek().selected_model_key.clone();
            configure_embedding_model_key(&selected);
        }
        Err(error) => fail_embedding_run(&settings, &runs, token, "error", error),
    }
}

#[requires(state.mode == VlackuWebMode::Meaning && !state.query.trim().is_empty())]
#[ensures(!ret.loading)]
pub(super) async fn load_vlacku_semantic_result(
    state: VlackuWebState,
    result_signal: Signal<VlackuSemanticResultState>,
    settings: Signal<EmbeddingSettingsState>,
    runs: EmbeddingRunLedger,
    activity: Signal<AsyncActivityState>,
) -> VlackuSemanticResultState {
    let limit = vlacku_semantic_worker_limit(&state);
    let eligibility = vlacku_semantic_entry_eligibility(&state);
    let surface = new!(SemanticWaitSurface::Vlacku {
        signal: result_signal,
        state: state.clone(),
    });
    match resolve_embedding_search(
        EMBEDDING_CHANNEL_VLACKU_SEMANTIC,
        EMBEDDING_CORPUS_VLACKU,
        &state.query,
        limit,
        Vec::new(),
        Some(eligibility),
        settings,
        runs,
        activity,
        surface,
    )
    .await
    {
        Ok(json) => {
            let (hits, message) = parse_vlacku_semantic_search_json(&json);
            VlackuSemanticResultState {
                state: Some(state),
                hits,
                message,
                loading: false,
            }
        }
        Err(error) => VlackuSemanticResultState {
            state: Some(state),
            hits: Vec::new(),
            message: Some(error),
            loading: false,
        },
    }
}

#[requires(true)]
#[ensures(ret >= 1 && ret <= VLACKU_WEB_MAX_COUNT)]
pub(super) fn vlacku_semantic_worker_limit(state: &VlackuWebState) -> usize {
    let normalized_state = normalize_vlacku_state(state);
    normalized_state
        .count
        .saturating_add(1)
        .min(VLACKU_WEB_MAX_COUNT)
}

#[requires(state.mode == CuktaWebMode::Meaning && !state.query.trim().is_empty())]
#[ensures(!ret.loading)]
pub(super) async fn load_cukta_semantic_result(
    state: CuktaWebSearchState,
    result_signal: Signal<CuktaSemanticResultState>,
    settings: Signal<EmbeddingSettingsState>,
    runs: EmbeddingRunLedger,
    activity: Signal<AsyncActivityState>,
) -> CuktaSemanticResultState {
    let limit = cukta_semantic_worker_limit(&state);
    let kind_filters = cukta_semantic_worker_kind_filters(&state);
    let surface = new!(SemanticWaitSurface::Cukta {
        signal: result_signal,
        state: state.clone(),
    });
    match resolve_embedding_search(
        EMBEDDING_CHANNEL_CUKTA_SEMANTIC,
        EMBEDDING_CORPUS_CUKTA,
        &state.query,
        limit,
        kind_filters,
        None,
        settings,
        runs,
        activity,
        surface,
    )
    .await
    {
        Ok(json) => {
            let (hits, message) = parse_cukta_semantic_search_json(&json);
            CuktaSemanticResultState {
                state: Some(state),
                hits,
                message,
                loading: false,
            }
        }
        Err(error) => CuktaSemanticResultState {
            state: Some(state),
            hits: Vec::new(),
            message: Some(error),
            loading: false,
        },
    }
}

#[requires(true)]
#[ensures(ret >= 1 && ret <= CUKTA_WEB_MAX_COUNT)]
pub(super) fn cukta_semantic_worker_limit(state: &CuktaWebSearchState) -> usize {
    state
        .count
        .clamp(1, CUKTA_WEB_MAX_COUNT)
        .saturating_add(1)
        .min(CUKTA_WEB_MAX_COUNT)
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn cukta_semantic_worker_kind_filters(state: &CuktaWebSearchState) -> Vec<String> {
    let mut filters = Vec::new();
    for target in &state.targets {
        match target {
            CuktaSearchTarget::Section => push_unique_filter(&mut filters, "section"),
            CuktaSearchTarget::Paragraph => push_unique_filter(&mut filters, "paragraph"),
            CuktaSearchTarget::Example => push_unique_filter(&mut filters, "example"),
        }
    }
    if filters.is_empty() {
        filters.extend(
            ["section", "paragraph", "example"]
                .into_iter()
                .map(str::to_owned),
        );
    }
    filters
}

#[requires(!filter.is_empty())]
#[ensures(filters.iter().any(|candidate| candidate == filter))]
pub(super) fn push_unique_filter(filters: &mut Vec<String>, filter: &str) {
    if !filters.iter().any(|candidate| candidate == filter) {
        filters.push(filter.to_owned());
    }
}

#[requires(!message.is_empty())]
#[ensures(matches!(ret.page_kind, CuktaPageKind::Error { .. }))]
pub(super) fn cukta_loading_page_data(message: &str) -> CuktaPageData {
    CuktaPageData::message(Vec::new(), message.to_owned())
}

#[requires(!message.is_empty())]
#[ensures(ret.message.as_ref().is_some_and(|value| value == message))]
pub(super) fn vlacku_loading_result(state: &VlackuWebState, message: &str) -> VlackuWebResult {
    new!(VlackuWebResult {
        hidden_by_vote_filter: false,
        state: state.clone(),
        cards: Vec::new(),
        word_type_options: vlacku_word_type_options(&state.word_types),
        dictionary_info: None,
        has_more: false,
        message: Some(message.to_owned()),
        errors: Vec::new(),
    })
}

#[requires(true)]
#[ensures(ret.errors.is_empty())]
pub(super) fn gimfihi_empty_result(state: &GimfihiWebState) -> GimfihiWebResult {
    let state = normalize_gimfihi_state(state);
    GimfihiWebResult {
        preset_options: gimfihi_preset_options_for_state(&state),
        language_suggestions: gimfihi_language_suggestions(),
        state,
        output: None,
        errors: Vec::new(),
    }
}

#[requires(true)]
#[ensures(ret.state.as_ref().is_some_and(|current| current == state))]
#[ensures(!ret.loading)]
pub(super) fn gimfihi_idle_result_state(state: &GimfihiWebState) -> GimfihiAsyncResultState {
    GimfihiAsyncResultState {
        state: Some(state.clone()),
        result: gimfihi_empty_result(state),
        meta: None,
        loading: false,
        error: None,
    }
}

#[requires(!message.is_empty())]
#[ensures(ret.error.as_ref().is_some_and(|error| error == message))]
pub(super) fn gentufa_async_error_state(
    base_path: &str,
    state: GentufaWebState,
    request: GentufaWebRequest,
    message: &str,
) -> GentufaAsyncPageState {
    let result = GentufaWebResult::Error(GentufaError {
        phase: None,
        message: message.to_owned(),
        diagnostics: Vec::new(),
    });
    // A failed round trip to the compute worker still yields a result - the
    // failure itself - so the page describes itself the same way a parse error
    // does rather than falling back to the route's generic description. The
    // other pages have no such result: their descriptions come from search or
    // generation output that a failed run never produced, so their error states
    // leave the route's own metadata standing.
    let source = IndexedSource::owned(request.text.into());
    let meta = Some(build_gentufa_page_meta_from_result(
        base_path, &state, &result, &source,
    ));
    GentufaAsyncPageState {
        state: Some(state),
        source: Some(source),
        result,
        result_serial: GentufaResultSerial::fresh(),
        meta,
        loading: false,
        error: Some(message.to_owned()),
    }
}

#[requires(!message.is_empty())]
#[ensures(ret.error.as_ref().is_some_and(|error| error == message))]
pub(super) fn cukta_async_error_state(state: CuktaWebState, message: &str) -> CuktaAsyncPageState {
    CuktaAsyncPageState {
        state: Some(state),
        page: cukta_loading_page_data(message),
        meta: None,
        loading: false,
        error: Some(message.to_owned()),
    }
}

#[requires(!message.is_empty())]
#[ensures(ret.error.as_ref().is_some_and(|error| error == message))]
pub(super) fn vlacku_async_error_state(
    state: &VlackuWebState,
    message: &str,
) -> VlackuAsyncResultState {
    VlackuAsyncResultState {
        state: Some(state.clone()),
        result: vlacku_loading_result(state, message),
        meta: None,
        loading: false,
        error: Some(message.to_owned()),
    }
}

#[requires(!message.is_empty())]
#[ensures(ret.error.as_ref().is_some_and(|error| error == message))]
pub(super) fn gimfihi_async_error_state(
    state: &GimfihiWebState,
    message: &str,
) -> GimfihiAsyncResultState {
    GimfihiAsyncResultState {
        state: Some(state.clone()),
        result: gimfihi_empty_result(state),
        meta: None,
        loading: false,
        error: Some(message.to_owned()),
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn gimfihi_generation_cache_key(state: &GimfihiWebState) -> String {
    let mut key_state = normalize_gimfihi_state(state);
    key_state.highlight = None;
    gimfihi_web_url("", &key_state)
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_cached_result_for_state(
    base_path: &str,
    state: &GimfihiWebState,
    cached: GimfihiAsyncResultState,
) -> Option<GimfihiAsyncResultState> {
    let normalized = normalize_gimfihi_state(state);
    let output = cached.result.output.as_ref()?;
    if let Some(highlight) = normalized.highlight.as_deref()
        && output.winner.as_deref() != Some(highlight)
        && !output
            .candidates
            .iter()
            .any(|candidate| candidate.word == highlight)
    {
        return None;
    }
    let highlighted_output = gimfihi_output_with_highlight(output, normalized.highlight.as_deref());
    let result = GimfihiWebResult {
        state: normalized.clone(),
        output: Some(highlighted_output.clone()),
        preset_options: gimfihi_preset_options_for_state(&normalized),
        language_suggestions: gimfihi_language_suggestions(),
        errors: cached.result.errors.clone(),
    };
    Some(GimfihiAsyncResultState {
        state: Some(state.clone()),
        result,
        meta: Some(build_gimfihi_page_meta_from_output(
            base_path,
            &normalized,
            &highlighted_output,
        )),
        loading: false,
        error: None,
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_result_state_with_highlight(
    base_path: &str,
    state: &GimfihiWebState,
    current: &GimfihiAsyncResultState,
) -> Option<GimfihiAsyncResultState> {
    let normalized = normalize_gimfihi_state(state);
    let output = current.result.output.as_ref()?;
    let highlight = normalized.highlight.as_deref()?;
    if output.winner.as_deref() != Some(highlight)
        && !output
            .candidates
            .iter()
            .any(|candidate| candidate.word == highlight)
    {
        return None;
    }
    let highlighted_output = gimfihi_output_with_highlight(output, Some(highlight));
    let result = GimfihiWebResult {
        state: normalized.clone(),
        output: Some(highlighted_output.clone()),
        preset_options: gimfihi_preset_options_for_state(&normalized),
        language_suggestions: gimfihi_language_suggestions(),
        errors: current.result.errors.clone(),
    };
    Some(GimfihiAsyncResultState {
        state: Some(state.clone()),
        result,
        meta: Some(build_gimfihi_page_meta_from_output(
            base_path,
            &normalized,
            &highlighted_output,
        )),
        loading: false,
        error: None,
    })
}

#[requires(true)]
#[ensures(ret.candidates.len() == output.candidates.len())]
pub(super) fn gimfihi_output_with_highlight(
    output: &GimfihiOutput,
    highlight: Option<&str>,
) -> GimfihiOutput {
    let requested = highlight
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_lowercase);
    let selected = requested
        .filter(|value| {
            output
                .candidates
                .iter()
                .any(|candidate| &candidate.word == value)
        })
        .or_else(|| output.winner.clone());
    let mut next = output.clone();
    next.highlighted_word = selected.clone();
    for candidate in &mut next.candidates {
        candidate.highlighted = selected
            .as_ref()
            .is_some_and(|highlighted| highlighted == &candidate.word);
    }
    next
}

#[requires(true)]
#[ensures(!ret || state.mode == VlackuWebMode::Meaning)]
pub(super) fn vlacku_semantic_result_is_pending(
    state: &VlackuWebState,
    semantic: &VlackuSemanticResultState,
) -> bool {
    state.mode == VlackuWebMode::Meaning
        && !state.query.trim().is_empty()
        && (semantic.state.as_ref() != Some(state) || semantic.loading)
}

#[requires(vlacku_semantic_result_is_pending(state, semantic))]
#[ensures(page.state.as_ref() == Some(state))]
#[ensures(page.meta.is_some())]
#[ensures(page.loading)]
#[ensures(page.error.is_none())]
#[ensures(semantic.state.as_ref() != Some(state) || page.result.message == semantic.message)]
pub(super) fn apply_vlacku_semantic_pending_page(
    page: &mut VlackuAsyncResultState,
    base_path: &str,
    state: &VlackuWebState,
    semantic: &VlackuSemanticResultState,
) {
    page.state = Some(state.clone());
    page.meta = Some(build_route_page_meta(
        base_path,
        &WebRoute::Vlacku(state.clone()),
    ));
    page.loading = true;
    page.error = None;
    // The page keeps the last sentence until this copy changes.
    // A cleared wait has to drop that sentence.
    if semantic.state.as_ref() == Some(state) {
        page.result = match &semantic.message {
            Some(message) => vlacku_loading_result(state, message),
            None => page.result.clone().with_data(data! { message: None }),
        };
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn vlacku_compute_request(
    base_path: &str,
    state: &VlackuWebState,
    semantic: &VlackuSemanticResultState,
) -> WebComputeRequest {
    if state.mode != VlackuWebMode::Meaning {
        return WebComputeRequest::VlackuPage {
            base_path: base_path.to_owned(),
            state: state.clone(),
        };
    }
    let loading = vlacku_semantic_result_is_pending(state, semantic);
    let message = if semantic.state.as_ref() == Some(state) {
        semantic.message.clone()
    } else {
        None
    };
    let hits = if !loading && semantic.state.as_ref() == Some(state) {
        semantic.hits.clone()
    } else {
        Vec::new()
    };
    WebComputeRequest::VlackuSemanticPage {
        base_path: base_path.to_owned(),
        state: state.clone(),
        hits,
        message,
        loading,
    }
}

/// Build the request for the CLL page of `state`.
///
/// Only a meaning search reads `semantic`, so an effect that calls this
/// function runs again for a new value only if its page shows that value. A
/// run without need cancels a request and ends the worker that holds the
/// imported book (#1498).
#[requires(true)]
#[ensures(true)]
pub(super) fn cukta_compute_request(
    base_path: &str,
    state: &CuktaWebState,
    semantic: Signal<CuktaSemanticResultState>,
) -> WebComputeRequest {
    let CuktaWebView::Search(search_state) = &state.view else {
        return WebComputeRequest::CuktaPage {
            base_path: base_path.to_owned(),
            state: state.clone(),
        };
    };
    if search_state.mode != CuktaWebMode::Meaning {
        return WebComputeRequest::CuktaPage {
            base_path: base_path.to_owned(),
            state: state.clone(),
        };
    }
    let semantic = semantic.read();
    let loading = !search_state.query.trim().is_empty()
        && (semantic.state.as_ref() != Some(search_state) || semantic.loading);
    let message = if semantic.state.as_ref() == Some(search_state) {
        semantic.message.clone()
    } else {
        None
    };
    let hits = if !loading && semantic.state.as_ref() == Some(search_state) {
        semantic.hits.clone()
    } else {
        Vec::new()
    };
    WebComputeRequest::CuktaSemanticPage {
        base_path: base_path.to_owned(),
        state: state.clone(),
        hits,
        message,
        loading,
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) async fn embedding_status_json(model_key: &str) -> Result<String, String> {
    let _ = model_key;
    let corpus = browser_embedding_corpus().await?;
    promise_to_string(js_embedding_status(&corpus.identity_json)).await
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
async fn run_native_embedding_task<T>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String>
where
    T: Send + 'static,
{
    let (sender, receiver) = futures_channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = sender.send(task());
    });
    receiver
        .await
        .map_err(|_| "native task was cancelled before it completed".to_owned())?
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) async fn embedding_status_json(model_key: &str) -> Result<String, String> {
    let model_key = model_key.to_owned();
    run_native_embedding_task(move || native_embedding_status_json_result(model_key)).await
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_some())]
pub(super) async fn embedding_status_json(model_key: &str) -> Result<String, String> {
    let _ = model_key;
    Err("Native embeddings are not available for this platform yet.".to_owned())
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) async fn embedding_setup_json(
    model_key: &str,
    corpus_json: &str,
    allow_browser_local_build: bool,
) -> Result<String, String> {
    let _ = model_key;
    let promise = if allow_browser_local_build {
        js_embedding_setup(corpus_json, web_embeddings_base_url(), true)
    } else {
        js_embedding_automatic_setup(corpus_json, web_embeddings_base_url())
    };
    promise_to_string(promise).await
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) async fn embedding_setup_json(
    model_key: &str,
    corpus_json: &str,
    allow_browser_local_build: bool,
) -> Result<String, String> {
    let _ = (corpus_json, allow_browser_local_build);
    let model_key = model_key.to_owned();
    run_native_embedding_task(move || native_embedding_setup_json_result(model_key)).await
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_some())]
pub(super) async fn embedding_setup_json(
    _model_key: &str,
    _corpus_json: &str,
    _allow_browser_local_build: bool,
) -> Result<String, String> {
    Err("Native embeddings are not available for this platform yet.".to_owned())
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) async fn embedding_remove_json(model_key: &str) -> Result<String, String> {
    let corpus = browser_embedding_corpus().await?;
    // The dialog named this key. Bind it before the request.
    configure_embedding_model_key(model_key);
    promise_to_string(js_embedding_remove(&corpus.identity_json)).await
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) async fn embedding_remove_json(model_key: &str) -> Result<String, String> {
    let model_key = model_key.to_owned();
    run_native_embedding_task(move || native_embedding_remove_json_result(model_key)).await
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_some())]
pub(super) async fn embedding_remove_json(model_key: &str) -> Result<String, String> {
    let _ = model_key;
    Err("Native embeddings are not available for this platform yet.".to_owned())
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) async fn embedding_search_json(
    model_key: &str,
    channel: &str,
    corpus_id: &str,
    query: &str,
    limit: usize,
    kind_filters: &[String],
    entry_eligibility: Option<VlackuSemanticEligibility>,
) -> Result<String, String> {
    configure_embedding_model_key(model_key);
    let kind_filters_json = serde_json::to_string(kind_filters).unwrap_or_else(|_| "[]".to_owned());
    let corpus = browser_embedding_corpus().await?;
    let entry_eligibility_json =
        serde_json::to_string(&entry_eligibility).map_err(|error| error.to_string())?;
    promise_to_string(js_embedding_search(
        channel,
        corpus_id,
        query,
        limit,
        &kind_filters_json,
        &corpus.identity_json,
        &entry_eligibility_json,
    ))
    .await
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) async fn embedding_search_json(
    model_key: &str,
    channel: &str,
    corpus_id: &str,
    query: &str,
    limit: usize,
    kind_filters: &[String],
    entry_eligibility: Option<VlackuSemanticEligibility>,
) -> Result<String, String> {
    let _ = channel;
    let model_key = model_key.to_owned();
    let corpus_id = corpus_id.to_owned();
    let query = query.to_owned();
    let kind_filters = kind_filters.to_owned();
    run_native_embedding_task(move || {
        native_embedding_search_json_result(
            &model_key,
            &corpus_id,
            &query,
            limit,
            &kind_filters,
            entry_eligibility,
        )
    })
    .await
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_some())]
pub(super) async fn embedding_search_json(
    _model_key: &str,
    _channel: &str,
    _corpus_id: &str,
    _query: &str,
    _limit: usize,
    _kind_filters: &[String],
    _entry_eligibility: Option<VlackuSemanticEligibility>,
) -> Result<String, String> {
    Err(SEMANTIC_SEARCH_SETUP_MESSAGE.to_owned())
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
static NATIVE_EMBEDDING_SEARCH_WORKER: jbotci_process_table::ProcessTable<
    Mutex<Option<NativeEmbeddingSearchWorkerHandle>>,
> = jbotci_process_table::ProcessTable::new(|| Mutex::new(None));

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
static NATIVE_EMBEDDING_SETUP_PROGRESS: jbotci_process_table::ProcessTable<
    Mutex<Option<jbotci_embeddings::SetupProgress>>,
> = jbotci_process_table::ProcessTable::new(|| Mutex::new(None));

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|progress| !progress.kind.is_empty()))]
pub(super) fn native_embedding_setup_progress() -> Option<jbotci_embeddings::SetupProgress> {
    NATIVE_EMBEDDING_SETUP_PROGRESS
        .lock()
        .ok()
        .and_then(|progress| progress.clone())
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(!progress.kind.is_empty())]
#[ensures(true)]
pub(super) fn set_native_embedding_setup_progress(progress: jbotci_embeddings::SetupProgress) {
    if let Ok(mut stored) = NATIVE_EMBEDDING_SETUP_PROGRESS.lock() {
        *stored = Some(progress);
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn clear_native_embedding_setup_progress() {
    if let Ok(mut stored) = NATIVE_EMBEDDING_SETUP_PROGRESS.lock() {
        *stored = None;
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[derive(Debug, Clone)]
#[invariant(true)]
pub(super) struct NativeEmbeddingSearchWorkerHandle {
    pub(super) sender: std::sync::mpsc::Sender<NativeEmbeddingSearchCommand>,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[derive(Debug)]
#[invariant(::Search { .. } => true)]
#[invariant(::Clear { .. } => true)]
pub(super) enum NativeEmbeddingSearchCommand {
    Search {
        model_key: String,
        corpus_id: String,
        query: String,
        count: usize,
        kind_filters: Vec<String>,
        entry_eligibility: Option<VlackuSemanticEligibility>,
        response: std::sync::mpsc::Sender<Result<String, String>>,
    },
    Clear {
        response: std::sync::mpsc::Sender<Result<(), String>>,
    },
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
impl NativeEmbeddingSearchWorkerHandle {
    #[requires(!model_key.is_empty())]
    #[requires(!corpus_id.is_empty())]
    #[requires(count > 0)]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
    fn search(
        &self,
        model_key: &str,
        corpus_id: &str,
        query: &str,
        count: usize,
        kind_filters: &[String],
        entry_eligibility: Option<VlackuSemanticEligibility>,
    ) -> Result<String, String> {
        let (sender, receiver) = std::sync::mpsc::channel();
        self.sender
            .send(NativeEmbeddingSearchCommand::Search {
                model_key: model_key.to_owned(),
                corpus_id: corpus_id.to_owned(),
                query: query.to_owned(),
                count,
                kind_filters: kind_filters.to_owned(),
                entry_eligibility,
                response: sender,
            })
            .map_err(|_| "native embedding search worker is unavailable".to_owned())?;
        receiver
            .recv()
            .map_err(|_| "native embedding search worker stopped before replying".to_owned())?
    }

    #[requires(true)]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
    fn clear(&self) -> Result<(), String> {
        let (sender, receiver) = std::sync::mpsc::channel();
        self.sender
            .send(NativeEmbeddingSearchCommand::Clear { response: sender })
            .map_err(|_| "native embedding search worker is unavailable".to_owned())?;
        receiver
            .recv()
            .map_err(|_| "native embedding search worker stopped before replying".to_owned())?
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) fn native_embedding_status_json_result(model_key: String) -> Result<String, String> {
    let spec = jbotci_embeddings::model_spec(&model_key)
        .ok_or_else(|| format!("unsupported native embedding model `{model_key}`"))?;
    let model_root = jbotci_embeddings::default_model_root().map_err(|error| error.to_string())?;
    let index_root = jbotci_embeddings::default_index_root().map_err(|error| error.to_string())?;
    let model_path = jbotci_embeddings::model_file_path(&model_root, &spec);
    let model_bytes = std::fs::metadata(&model_path)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    let model_present = model_path.is_file() && model_bytes == spec.native_size_bytes;
    let pack_result = jbotci_embeddings::read_latest_pack_manifest(&index_root, &model_key);
    let corpora = jbotci_embeddings::corpus_availability(&index_root, &model_key)
        .map_err(|error| error.to_string())?;
    let index_bytes = pack_result
        .as_ref()
        .ok()
        .and_then(|(pack_dir, _)| directory_size(pack_dir).ok())
        .unwrap_or(0);
    let setup_progress = native_embedding_setup_progress();
    let (status, detail) = if let Some(progress) = &setup_progress {
        ("preparing", progress.detail.clone())
    } else if !model_path.is_file() {
        (
            "missing-model",
            format!(
                "No native embedding model is installed at `{}`.",
                model_path.display()
            ),
        )
    } else if !model_present {
        (
            "invalid-model",
            format!(
                "The installed native embedding model has {} bytes; expected {}. Remove the invalid model file and retry.",
                model_bytes, spec.native_size_bytes
            ),
        )
    } else if !corpora
        .values()
        .any(|state| *state == jbotci_embeddings::CorpusAvailability::VerifiedCurrent)
    {
        (
            "missing-index",
            "Update the embedding corpora before searching.".to_owned(),
        )
    } else {
        (
            "ready",
            "Native embeddings are ready for semantic search.".to_owned(),
        )
    };
    let mut json = serde_json::json!({
        "selectedModelKey": model_key,
        "effectiveModelKey": spec.model_key,
        "modelKey": spec.model_key,
        "modelLabel": embedding_model_label(&model_key),
        "modelBytes": model_bytes,
        "modelDtype": "Q4_K_M",
        "modelDevice": "llama.cpp",
        "indexBytes": index_bytes,
        "corpora": corpora,
        "status": status,
        "detail": detail,
    });
    if let Some(progress) = setup_progress
        && let Ok(progress_value) = serde_json::to_value(progress)
    {
        json["progress"] = progress_value;
    }
    Ok(json.to_string())
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(!model_key.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) fn native_embedding_setup_json_result(model_key: String) -> Result<String, String> {
    let options = jbotci_embeddings::SetupOptions {
        model_key,
        force: false,
        index_dir: None,
        model_dir: None,
        ..jbotci_embeddings::SetupOptions::default()
    };
    clear_native_embedding_setup_progress();
    let mut progress = |progress| {
        set_native_embedding_setup_progress(progress);
    };
    let setup_result =
        jbotci_embeddings::native::setup_embeddings_with_progress(&options, &mut progress);
    clear_native_embedding_setup_progress();
    setup_result.map_err(|error| error.to_string())?;
    native_clear_embedding_search_service()?;
    native_embedding_status_json_result(options.model_key)
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(!model_key.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) fn native_embedding_remove_json_result(model_key: String) -> Result<String, String> {
    native_clear_embedding_search_service()?;
    let Some(spec) = jbotci_embeddings::model_spec(&model_key) else {
        return Err(format!("unsupported native embedding model `{model_key}`"));
    };
    let model_root = jbotci_embeddings::default_model_root().map_err(|error| error.to_string())?;
    let index_root = jbotci_embeddings::default_index_root().map_err(|error| error.to_string())?;
    jbotci_embeddings::remove_cached_embedding_setup(&index_root, Some(&model_root), &spec)
        .map_err(|error| error.to_string())?;
    native_embedding_status_json_result(model_key)
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(!model_key.is_empty())]
#[requires(!corpus_id.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) fn native_embedding_search_json_result(
    model_key: &str,
    corpus_id: &str,
    query: &str,
    limit: usize,
    kind_filters: &[String],
    entry_eligibility: Option<VlackuSemanticEligibility>,
) -> Result<String, String> {
    if query.trim().is_empty() {
        return Ok(serde_json::json!({ "hits": [] }).to_string());
    }
    let count = limit.max(1);
    native_embedding_search_worker_handle()?.search(
        model_key,
        corpus_id,
        query,
        count,
        kind_filters,
        entry_eligibility,
    )
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(service.model_key() == model_key)]
#[requires(!model_key.is_empty())]
#[requires(!corpus_id.is_empty())]
#[requires(!query.trim().is_empty())]
#[requires(count > 0)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) fn native_embedding_worker_search_json(
    service: &mut jbotci_embeddings::native::NativeEmbeddingSearchService,
    model_key: &str,
    corpus_id: &str,
    query: &str,
    count: usize,
    kind_filters: &[String],
    entry_eligibility: Option<&VlackuSemanticEligibility>,
) -> Result<String, String> {
    match corpus_id {
        jbotci_embeddings::VLACKU_CORPUS_ID => native_embedding_vlacku_search_json(
            |query, count, allowed| service.semantic_vlacku_hits_filtered(query, count, allowed),
            query,
            count,
            entry_eligibility,
        ),
        jbotci_embeddings::CUKTA_CORPUS_ID => {
            native_embedding_cukta_search_json(service, query, count, kind_filters)
        }
        _ => Err(format!("unsupported semantic corpus `{corpus_id}`")),
    }
}

#[cfg(all(not(target_arch = "wasm32"), any(test, feature = "desktop")))]
#[requires(!query.trim().is_empty())]
#[requires(count > 0)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) fn native_embedding_vlacku_search_json(
    mut rank: impl FnMut(
        &str,
        usize,
        &mut dyn FnMut(usize) -> bool,
    ) -> Result<
        Vec<jbotci_embeddings::DictionarySemanticHit>,
        jbotci_embeddings::EmbeddingError,
    >,
    query: &str,
    count: usize,
    entry_eligibility: Option<&VlackuSemanticEligibility>,
) -> Result<String, String> {
    let hits = rank(query, count, &mut |index| {
        entry_eligibility.is_none_or(|filter| filter.eligible.contains(&index))
    })
    .map_err(native_embedding_search_setup_error)?;
    let probe = if hits.is_empty() {
        if let Some(filter) =
            entry_eligibility.filter(|filter| !filter.without_vote_filter.is_empty())
        {
            rank(query, 1, &mut |index| {
                filter.without_vote_filter.contains(&index)
            })
            .map_err(native_embedding_search_setup_error)?
            .into_iter()
            .next()
        } else {
            None
        }
    } else {
        None
    };
    let hits = hits
        .into_iter()
        .map(|hit| serde_json::json!({ "id": hit.entry_index, "score": hit.score }))
        .collect::<Vec<_>>();
    let probe = probe.map(|hit| serde_json::json!({ "id": hit.entry_index, "score": hit.score }));
    Ok(serde_json::json!({ "hits": hits, "voteFilterProbe": probe }).to_string())
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(!query.trim().is_empty())]
#[requires(count > 0)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) fn native_embedding_cukta_search_json(
    service: &mut jbotci_embeddings::native::NativeEmbeddingSearchService,
    query: &str,
    count: usize,
    kind_filters: &[String],
) -> Result<String, String> {
    let site = embedded_cll_site().map_err(|error| error.to_string())?;
    let chunks = jbotci_cll::cll_search_all_chunks(site);
    let targets = native_cukta_target_filter(kind_filters);
    let output = service
        .semantic_cukta_output(
            chunks,
            query,
            jbotci_cll::CuktaSearchWindow::first(count),
            targets,
        )
        .map_err(native_embedding_search_setup_error)?;
    let hits = output
        .matches
        .into_iter()
        .map(|hit| {
            let score = hit.similarity.ok_or_else(|| {
                "native CLL semantic search returned a hit without similarity".to_owned()
            })?;
            Ok(serde_json::json!({
                "id": hit.chunk_index,
                "score": score,
            }))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(serde_json::json!({
        "hits": hits,
        "message": output.message,
    })
    .to_string())
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn native_embedding_search_worker_cell()
-> &'static Mutex<Option<NativeEmbeddingSearchWorkerHandle>> {
    &*NATIVE_EMBEDDING_SEARCH_WORKER
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) fn native_embedding_search_worker_handle()
-> Result<NativeEmbeddingSearchWorkerHandle, String> {
    let mut guard = native_embedding_search_worker_cell()
        .lock()
        .map_err(|_| "native embedding search worker lock was poisoned".to_owned())?;
    if let Some(handle) = guard.as_ref() {
        return Ok(handle.clone());
    }
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("jbotci-native-embedding-search".to_owned())
        .spawn(move || native_embedding_search_worker_loop(receiver))
        .map_err(|error| format!("failed to spawn native embedding search worker: {error}"))?;
    let handle = NativeEmbeddingSearchWorkerHandle { sender };
    *guard = Some(handle.clone());
    Ok(handle)
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) fn native_clear_embedding_search_service() -> Result<(), String> {
    native_embedding_search_worker_handle()?.clear()
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn native_embedding_search_worker_loop(
    receiver: std::sync::mpsc::Receiver<NativeEmbeddingSearchCommand>,
) {
    let mut service: Option<jbotci_embeddings::native::NativeEmbeddingSearchService> = None;
    while let Ok(command) = receiver.recv() {
        match command {
            NativeEmbeddingSearchCommand::Search {
                model_key,
                corpus_id,
                query,
                count,
                kind_filters,
                entry_eligibility,
                response,
            } => {
                let result = native_embedding_search_worker_command(
                    &mut service,
                    &model_key,
                    &corpus_id,
                    &query,
                    count,
                    &kind_filters,
                    entry_eligibility.as_ref(),
                );
                let _ = response.send(result);
            }
            NativeEmbeddingSearchCommand::Clear { response } => {
                service = None;
                let _ = response.send(Ok(()));
            }
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(!model_key.is_empty())]
#[requires(!corpus_id.is_empty())]
#[requires(count > 0)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) fn native_embedding_search_worker_command(
    service: &mut Option<jbotci_embeddings::native::NativeEmbeddingSearchService>,
    model_key: &str,
    corpus_id: &str,
    query: &str,
    count: usize,
    kind_filters: &[String],
    entry_eligibility: Option<&VlackuSemanticEligibility>,
) -> Result<String, String> {
    if service
        .as_ref()
        .is_none_or(|service| service.model_key() != model_key)
    {
        *service = Some(
            jbotci_embeddings::native::NativeEmbeddingSearchService::load(model_key, None, None)
                .map_err(native_embedding_search_setup_error)?,
        );
    }
    let service = service
        .as_mut()
        .ok_or_else(|| "native embedding search service was not initialized".to_owned())?;
    native_embedding_worker_search_json(
        service,
        model_key,
        corpus_id,
        query,
        count,
        kind_filters,
        entry_eligibility,
    )
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn native_cukta_target_filter(kind_filters: &[String]) -> jbotci_cll::CuktaTargetFilter {
    if kind_filters.is_empty() {
        return jbotci_cll::CuktaTargetFilter::default();
    }
    let sections = kind_filters
        .iter()
        .any(|filter| matches!(filter.trim(), "section" | "sections"));
    let paragraphs = kind_filters
        .iter()
        .any(|filter| matches!(filter.trim(), "paragraph" | "paragraphs"));
    let examples = kind_filters
        .iter()
        .any(|filter| matches!(filter.trim(), "example" | "examples"));
    if !sections && !paragraphs && !examples {
        return jbotci_cll::CuktaTargetFilter::default();
    }
    jbotci_cll::CuktaTargetFilter {
        sections,
        paragraphs,
        examples,
    }
}

#[cfg(all(not(target_arch = "wasm32"), any(test, feature = "desktop")))]
#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn native_embedding_search_setup_error(
    error: jbotci_embeddings::EmbeddingError,
) -> String {
    match error {
        jbotci_embeddings::EmbeddingError::MissingCompatiblePack { .. }
        | jbotci_embeddings::EmbeddingError::InvalidModel { .. } => {
            SEMANTIC_SEARCH_SETUP_MESSAGE.to_owned()
        }
        other => other.to_string(),
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn directory_size(path: &Path) -> Result<u64, String> {
    if !path.exists() {
        return Ok(0);
    }
    let metadata = std::fs::metadata(path)
        .map_err(|error| format!("failed to inspect `{}`: {error}", path.display()))?;
    if metadata.is_file() {
        return Ok(metadata.len());
    }
    let mut total = 0u64;
    for entry in std::fs::read_dir(path)
        .map_err(|error| format!("failed to list `{}`: {error}", path.display()))?
    {
        let entry =
            entry.map_err(|error| format!("failed to read `{}` entry: {error}", path.display()))?;
        total = total.saturating_add(directory_size(&entry.path())?);
    }
    Ok(total)
}

#[cfg(target_arch = "wasm32")]
#[requires(!channel.is_empty())]
#[requires(!request_json.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) async fn compute_request_json(
    channel: &str,
    request_json: &str,
) -> Result<String, String> {
    promise_to_string(js_compute_request(channel, request_json)).await
}

#[cfg(all(test, not(target_arch = "wasm32")))]
thread_local! {
    static RECORDED_COMPUTE_CHANNELS: std::cell::RefCell<Option<Vec<String>>> =
        const { std::cell::RefCell::new(None) };
    static COMPUTE_REQUESTS_STAY_OPEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[requires(true)]
#[ensures(true)]
pub(super) fn start_recording_compute_channels() {
    RECORDED_COMPUTE_CHANNELS.with(|channels| {
        *channels.borrow_mut() = Some(Vec::new());
    });
}

/// Until the end of the recording, no request gets an answer. A request is
/// then open until the application cancels it.
#[cfg(all(test, not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(true)]
pub(super) fn leave_compute_requests_open() {
    COMPUTE_REQUESTS_STAY_OPEN.set(true);
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[requires(true)]
#[ensures(true)]
pub(super) fn recorded_compute_channels() -> Vec<String> {
    RECORDED_COMPUTE_CHANNELS.with(|channels| channels.borrow().clone().unwrap_or_default())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[requires(true)]
#[ensures(true)]
pub(super) fn stop_recording_compute_channels() {
    COMPUTE_REQUESTS_STAY_OPEN.set(false);
    RECORDED_COMPUTE_CHANNELS.with(|channels| {
        *channels.borrow_mut() = None;
    });
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(!channel.is_empty())]
#[requires(!request_json.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) async fn compute_request_json(
    channel: &str,
    request_json: &str,
) -> Result<String, String> {
    #[cfg(test)]
    RECORDED_COMPUTE_CHANNELS.with(|channels| {
        if let Some(channels) = channels.borrow_mut().as_mut() {
            channels.push(channel.to_owned());
        }
    });
    #[cfg(test)]
    if COMPUTE_REQUESTS_STAY_OPEN.get() {
        std::future::pending::<()>().await;
    }
    let _ = channel;
    jbotci_web_core::run_web_compute_request_json(request_json).map_err(|error| error.to_string())
}

#[cfg(target_arch = "wasm32")]
#[requires(!channel.is_empty())]
#[ensures(true)]
pub(super) fn cancel_compute_channel(channel: &str) {
    js_compute_cancel(channel);
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(!channel.is_empty())]
#[ensures(true)]
pub(super) fn cancel_compute_channel(channel: &str) {
    let _ = channel;
}

#[cfg(target_arch = "wasm32")]
#[requires(!channel.is_empty())]
#[ensures(true)]
pub(super) fn cancel_embedding_channel(channel: &str) {
    js_embedding_cancel(channel);
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(!channel.is_empty())]
#[ensures(true)]
pub(super) fn cancel_embedding_channel(channel: &str) {
    let _ = channel;
}

#[requires(!channel.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) async fn compute_request(
    channel: &str,
    request: WebComputeRequest,
) -> Result<WebComputeResponse, String> {
    let request_json = serde_json::to_string(&request).map_err(|error| error.to_string())?;
    let response_json = compute_request_json(channel, &request_json).await?;
    serde_json::from_str(&response_json).map_err(|error| error.to_string())
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) async fn promise_to_string(promise: js_sys::Promise) -> Result<String, String> {
    let value = wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .map_err(js_value_to_string)?;
    value
        .as_string()
        .ok_or_else(|| "embedding worker returned a non-string response".to_owned())
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn js_value_to_string(value: JsValue) -> String {
    value.as_string().unwrap_or_else(|| {
        js_sys::JSON::stringify(&value)
            .ok()
            .and_then(|text| text.as_string())
            .unwrap_or_else(|| "embedding worker request failed".to_owned())
    })
}

#[requires(true)]
#[ensures(!ret.status.is_empty())]
#[ensures(ret.generation == 0 && ret.phase == EmbeddingSettingsPhase::Idle)]
#[ensures(!ret.remove_confirmation_open)]
pub(super) fn embedding_settings_from_json(
    json: &str,
    fallback_detail: &str,
    fallback_model_key: &str,
) -> EmbeddingSettingsState {
    let value = serde_json::from_str::<serde_json::Value>(json).unwrap_or(serde_json::Value::Null);
    let selected_model_key = json_string(&value, "selectedModelKey")
        .filter(|key| is_supported_embedding_model_key(key))
        .unwrap_or_else(|| {
            if is_supported_embedding_model_key(fallback_model_key) {
                fallback_model_key.to_owned()
            } else {
                preferred_embedding_model_key()
            }
        });
    let effective_model_key = json_string(&value, "effectiveModelKey")
        .or_else(|| json_string(&value, "modelKey"))
        .filter(|key| is_supported_embedding_model_key(key))
        .unwrap_or_else(|| selected_model_key.clone());
    let webgpu_available = value
        .get("webGpuAvailable")
        .and_then(serde_json::Value::as_bool);
    let selected_model_label = embedding_model_label(&selected_model_key).to_owned();
    let status = json_string(&value, "status").unwrap_or_else(|| "unknown".to_owned());
    let detail = json_string(&value, "detail")
        .or_else(|| json_string(&value, "message"))
        .unwrap_or_else(|| fallback_detail.to_owned());
    let model_size = value
        .get("modelBytes")
        .and_then(serde_json::Value::as_u64)
        .map(human_bytes)
        .unwrap_or_else(|| "unknown".to_owned());
    let model_runtime = match (
        json_string(&value, "modelDtype"),
        json_string(&value, "modelDevice"),
    ) {
        (Some(dtype), Some(device)) => Some(format!("{dtype}/{device}")),
        (Some(dtype), None) => Some(dtype),
        _ => None,
    };
    let model_size = match model_runtime {
        Some(runtime) if model_size != "unknown" => format!("{model_size} ({runtime})"),
        Some(runtime) => runtime,
        None => model_size,
    };
    let model_size = json_string(&value, "modelLabel")
        .filter(|label| !label.is_empty())
        .map(|label| format!("{label}, {model_size}"))
        .unwrap_or(model_size);
    let index_size = value
        .get("indexBytes")
        .and_then(serde_json::Value::as_u64)
        .map(human_bytes)
        .unwrap_or_else(|| "unknown".to_owned());
    let progress = value.get("progress");
    let progress_kind = progress
        .and_then(|progress| json_string(progress, "kind"))
        .filter(|kind| !kind.is_empty());
    let progress_label = progress
        .and_then(|progress| json_string(progress, "label"))
        .filter(|label| !label.is_empty());
    let progress_loaded = progress
        .and_then(|progress| progress.get("loaded"))
        .and_then(serde_json::Value::as_u64);
    let progress_total = progress
        .and_then(|progress| progress.get("total"))
        .and_then(serde_json::Value::as_u64);
    let progress_percent = progress
        .and_then(|progress| progress.get("percent"))
        .and_then(serde_json::Value::as_u64)
        .map(|percent| percent.min(100) as u8);
    EmbeddingSettingsState {
        corpora: ["vlacku-en", "cukta-cll"]
            .into_iter()
            .map(|id| {
                let state = value
                    .get("corpora")
                    .and_then(|states| states.get(id))
                    .map_or(EmbeddingCorpusState::Absent, |state| {
                        serde_json::from_value(state.clone()).unwrap_or(EmbeddingCorpusState::Stale)
                    });
                (id.to_owned(), state)
            })
            .collect(),
        selected_model_key,
        selected_model_label,
        effective_model_key,
        webgpu_available,
        status,
        detail,
        model_size,
        index_size,
        progress_kind,
        progress_label,
        progress_loaded,
        progress_total,
        progress_percent,
        generation: 0,
        phase: EmbeddingSettingsPhase::Idle,
        remove_confirmation_open: false,
    }
}

#[requires(true)]
#[ensures(is_supported_embedding_model_key(&ret))]
pub(super) fn load_embedding_model_key() -> String {
    storage_get(EMBEDDING_MODEL_STORAGE_KEY)
        .filter(|key| is_supported_embedding_model_key(key))
        .unwrap_or_else(preferred_embedding_model_key)
}

#[requires(is_supported_embedding_model_key(model_key))]
#[ensures(true)]
pub(super) fn save_embedding_model_key(model_key: &str) {
    storage_set(EMBEDDING_MODEL_STORAGE_KEY, model_key);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn is_supported_embedding_model_key(model_key: &str) -> bool {
    embedding_model_options()
        .iter()
        .any(|option| option.key == model_key)
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn embedding_model_label(model_key: &str) -> &'static str {
    embedding_model_options()
        .iter()
        .find(|option| option.key == model_key)
        .map(|option| option.label)
        .unwrap_or("F2LLM v2 330M")
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn embedding_model_options() -> &'static [EmbeddingModelOption] {
    WEB_EMBEDDING_MODEL_OPTIONS
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn embedding_model_options() -> &'static [EmbeddingModelOption] {
    NATIVE_EMBEDDING_MODEL_OPTIONS
}

#[requires(true)]
#[ensures(ret == (state.generation == token.generation && state.phase == token.phase))]
fn embedding_run_owns(state: &EmbeddingSettingsState, token: EmbeddingRunToken) -> bool {
    state.generation == token.generation && state.phase == token.phase
}

#[requires(true)]
#[ensures(!ret -> *state == old(state.clone()))]
#[ensures(ret -> state.phase == EmbeddingSettingsPhase::Idle && state.generation == old(state.generation))]
pub(super) fn accept_embedding_final(
    state: &mut EmbeddingSettingsState,
    token: EmbeddingRunToken,
    json: &str,
    detail_override: Option<&str>,
    manual_partial: bool,
) -> bool {
    if !embedding_run_owns(state, token) {
        return false;
    }
    let generation = state.generation;
    let confirmation_open = state.remove_confirmation_open;
    let previous_selected = state.selected_model_key.clone();
    let previous_webgpu = state.webgpu_available;
    let fallback_model_key = state.selected_model_key.clone();
    let mut decoded =
        embedding_settings_from_json(json, "Embeddings are ready.", &fallback_model_key);
    decoded.generation = generation;
    decoded.remove_confirmation_open = confirmation_open;
    // A reply that does not mention WebGPU is not a new discovery.
    if decoded.webgpu_available.is_none() {
        decoded.webgpu_available = previous_webgpu;
    }
    if let Some(detail) = detail_override {
        if !detail.is_empty() {
            decoded.detail = detail.to_owned();
        }
    } else if manual_partial
        && let Some(sentence) = embedding_partial_ready_detail(&decoded.corpora)
    {
        decoded.detail = sentence.to_owned();
    }
    if decoded.webgpu_available == Some(false)
        && decoded.selected_model_key != F2LLM_80M_MODEL_KEY
        && is_supported_embedding_model_key(F2LLM_80M_MODEL_KEY)
    {
        decoded.selected_model_key = F2LLM_80M_MODEL_KEY.to_owned();
        decoded.selected_model_label =
            embedding_model_label(&decoded.selected_model_key).to_owned();
        // The worker already runs the small model. Configuring here would
        // terminate that worker, so the saved key is applied on the next start.
        save_embedding_model_key(&decoded.selected_model_key);
    }
    // Removal shows the model the worker kept, with that model's full status.
    if token.phase == EmbeddingSettingsPhase::Remove
        && decoded.effective_model_key != previous_selected
    {
        decoded.selected_model_key = decoded.effective_model_key.clone();
        decoded.selected_model_label =
            embedding_model_label(&decoded.selected_model_key).to_owned();
        decoded.remove_confirmation_open = false;
        save_embedding_model_key(&decoded.selected_model_key);
    }
    if decoded.selected_model_key != previous_selected {
        decoded.remove_confirmation_open = false;
    }
    decoded.phase = EmbeddingSettingsPhase::Idle;
    *state = decoded;
    true
}

#[requires(true)]
#[ensures(!ret -> *state == old(state.clone()))]
#[ensures(ret -> {
    state.generation == old(state.generation)
        && state.phase == old(state.phase)
        && state.selected_model_key == old(state.selected_model_key.clone())
        && state.corpora == old(state.corpora.clone())
        && state.detail == old(state.detail.clone())
        && state.status == old(state.status.clone())
})]
pub(super) fn accept_embedding_progress(
    state: &mut EmbeddingSettingsState,
    token: EmbeddingRunToken,
    json: &str,
) -> bool {
    if !embedding_run_owns(state, token) || !token.phase.is_setup() {
        return false;
    }
    let fallback_model_key = state.selected_model_key.clone();
    let decoded = embedding_settings_from_json(json, "", &fallback_model_key);
    state.progress_kind = decoded.progress_kind;
    state.progress_label = decoded.progress_label;
    state.progress_loaded = decoded.progress_loaded;
    state.progress_total = decoded.progress_total;
    state.progress_percent = decoded.progress_percent;
    true
}

#[requires(!status.is_empty())]
#[ensures(!ret -> *state == old(state.clone()))]
#[ensures(ret -> {
    state.phase == EmbeddingSettingsPhase::Idle
        && state.generation == old(state.generation)
        && state.corpora.is_empty()
        && state.selected_model_key == old(state.selected_model_key.clone())
        && state.status == status
})]
pub(super) fn accept_embedding_error(
    state: &mut EmbeddingSettingsState,
    token: EmbeddingRunToken,
    status: &str,
    detail: String,
) -> bool {
    if !embedding_run_owns(state, token) {
        return false;
    }
    state.corpora.clear();
    state.status = status.to_owned();
    state.detail = if detail.is_empty() {
        "Embedding request failed.".to_owned()
    } else {
        detail
    };
    state.model_size = "unknown".to_owned();
    state.index_size = "unknown".to_owned();
    state.progress_kind = None;
    state.progress_label = None;
    state.progress_loaded = None;
    state.progress_total = None;
    state.progress_percent = None;
    state.phase = EmbeddingSettingsPhase::Idle;
    state.remove_confirmation_open = false;
    true
}

#[requires(true)]
#[ensures(true)]
fn finish_embedding_run(
    settings: &Signal<EmbeddingSettingsState>,
    runs: &EmbeddingRunLedger,
    token: EmbeddingRunToken,
    json: &str,
    detail_override: Option<String>,
    manual_partial: bool,
) {
    let mut settings = *settings;
    let finished = settings.with_mut(|state| {
        if !accept_embedding_final(
            state,
            token,
            json,
            detail_override.as_deref(),
            manual_partial,
        ) || !token.phase.is_setup()
        {
            return None;
        }
        Some((
            state.corpora.get(EMBEDDING_CORPUS_VLACKU).copied()
                == Some(EmbeddingCorpusState::VerifiedCurrent),
            state.corpora.get(EMBEDDING_CORPUS_CUKTA).copied()
                == Some(EmbeddingCorpusState::VerifiedCurrent),
        ))
    });
    if let Some((vlacku, cukta)) = finished {
        runs.finish_setup(token.generation, vlacku, cukta, true);
    }
}

#[requires(!status.is_empty())]
#[ensures(true)]
fn fail_embedding_run(
    settings: &Signal<EmbeddingSettingsState>,
    runs: &EmbeddingRunLedger,
    token: EmbeddingRunToken,
    status: &str,
    detail: String,
) {
    let mut settings = *settings;
    let finished = settings.with_mut(|state| {
        accept_embedding_error(state, token, status, detail) && token.phase.is_setup()
    });
    if finished {
        runs.finish_setup(token.generation, false, false, false);
    }
}

#[requires(!error.is_empty())]
#[ensures(!ret.is_empty())]
#[ensures(embedding_partial_ready_detail(corpora).is_some_and(|sentence| ret.starts_with(sentence) && ret.ends_with(error)) || ret == error)]
pub(super) fn embedding_manual_failure_detail(
    corpora: &std::collections::BTreeMap<String, EmbeddingCorpusState>,
    error: &str,
) -> String {
    match embedding_partial_ready_detail(corpora) {
        Some(sentence) => format!("{sentence} {error}"),
        None => error.to_owned(),
    }
}

#[requires(true)]
#[ensures(ret.is_none_or(|sentence| !sentence.is_empty()))]
pub(super) fn embedding_partial_ready_detail(
    corpora: &std::collections::BTreeMap<String, EmbeddingCorpusState>,
) -> Option<&'static str> {
    let dictionary = corpora
        .get(EMBEDDING_CORPUS_VLACKU)
        .copied()
        .unwrap_or(EmbeddingCorpusState::Absent);
    let cll = corpora
        .get(EMBEDDING_CORPUS_CUKTA)
        .copied()
        .unwrap_or(EmbeddingCorpusState::Absent);
    let ready = |state| state == EmbeddingCorpusState::VerifiedCurrent;
    let unavailable = |state| {
        matches!(
            state,
            EmbeddingCorpusState::Absent | EmbeddingCorpusState::Stale
        )
    };
    match (
        ready(dictionary),
        ready(cll),
        unavailable(dictionary),
        unavailable(cll),
    ) {
        (true, false, _, true) => Some(EMBEDDING_DICTIONARY_READY_DETAIL),
        (false, true, true, _) => Some(EMBEDDING_CLL_READY_DETAIL),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn embedding_corpus_verified(
    corpora: &std::collections::BTreeMap<String, EmbeddingCorpusState>,
    corpus_id: &str,
) -> bool {
    corpora.get(corpus_id).copied() == Some(EmbeddingCorpusState::VerifiedCurrent)
}

#[requires(true)]
#[ensures(true)]
pub(super) fn embedding_status_should_auto_update(value: &serde_json::Value) -> bool {
    json_string(value, "status").as_deref() == Some("needs-update")
        && json_string(value, "source").as_deref() == Some("remote")
}

#[invariant(::Join(generation) => *generation > 0)]
#[invariant(::NoSetup { .. } => true)]
#[derive(Clone)]
enum SemanticUpdatePlan {
    Join(u64),
    AlreadyCurrent,
    NoSetup { loading_model: bool },
}

#[invariant(plan.is_none() || (*leader && waiters.is_empty()))]
#[derive(Clone)]
struct SemanticUpdateShared {
    leader: bool,
    plan: Option<SemanticUpdatePlan>,
    waiters: Vec<std::task::Waker>,
}

#[invariant(true)]
#[derive(Clone)]
struct SemanticUpdateDecision {
    inner: Rc<std::cell::RefCell<SemanticUpdateShared>>,
}

impl SemanticUpdateDecision {
    #[requires(true)]
    #[ensures(!ret.inner.borrow().leader && ret.inner.borrow().plan.is_none())]
    fn new() -> Self {
        Self {
            inner: Rc::new(std::cell::RefCell::new(new!(SemanticUpdateShared {
                leader: false,
                plan: None,
                waiters: Vec::new(),
            }))),
        }
    }

    #[requires(true)]
    #[ensures(ret -> self.inner.borrow().leader)]
    fn try_lead(&self) -> bool {
        let mut inner = self.inner.borrow_mut();
        if inner.leader {
            return false;
        }
        *inner = inner.clone().with_data(data! { leader: true });
        true
    }

    #[requires(true)]
    #[ensures(self.inner.borrow().plan.is_some())]
    fn set_plan(&self, plan: SemanticUpdatePlan) {
        let waiters = {
            let mut inner = self.inner.borrow_mut();
            let mut data = inner.clone().into_data();
            let waiters = std::mem::take(&mut data.waiters);
            *inner = SemanticUpdateShared::from_data(data!(SemanticUpdateShared {
                leader: true,
                plan: Some(plan),
                waiters: Vec::new(),
            }));
            waiters
        };
        for waker in waiters {
            waker.wake();
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn wait(&self) -> impl Future<Output = SemanticUpdatePlan> + '_ {
        let decision = self.clone();
        std::future::poll_fn(move |context| {
            let mut inner = decision.inner.borrow_mut();
            if let Some(plan) = inner.plan.clone() {
                return std::task::Poll::Ready(plan);
            }
            let mut data = inner.clone().into_data();
            data.waiters.push(context.waker().clone());
            *inner = SemanticUpdateShared::from_data(data);
            if let Some(plan) = inner.plan.clone() {
                return std::task::Poll::Ready(plan);
            }
            std::task::Poll::Pending
        })
    }
}

#[invariant(::Vlacku { state, .. } => state.mode == VlackuWebMode::Meaning && !state.query.trim().is_empty())]
#[invariant(::Cukta { state, .. } => state.mode == CuktaWebMode::Meaning && !state.query.trim().is_empty())]
#[derive(Clone)]
enum SemanticWaitSurface {
    Vlacku {
        signal: Signal<VlackuSemanticResultState>,
        state: VlackuWebState,
    },
    Cukta {
        signal: Signal<CuktaSemanticResultState>,
        state: CuktaWebSearchState,
    },
}

#[invariant(true)]
struct CancelSearchProbe {
    cancelled: Rc<std::cell::Cell<bool>>,
    probe: Task,
}

impl CancelSearchProbe {
    #[requires(true)]
    #[ensures(self.cancelled.get())]
    fn cancel_now(&self) {
        self.cancelled.set(true);
        self.probe.cancel();
    }
}

impl Drop for CancelSearchProbe {
    #[requires(true)]
    #[ensures(self.cancelled.get())]
    fn drop(&mut self) {
        self.cancel_now();
    }
}

#[requires(true)]
#[ensures(true)]
fn clear_semantic_wait(surface: &SemanticWaitSurface) {
    match surface.as_data() {
        data!(SemanticWaitSurface::Vlacku { signal, state }) => {
            let mut signal = *signal;
            signal.with_mut(|current| {
                if current.loading && current.state.as_ref() == Some(state) {
                    current.message = None;
                }
            });
        }
        data!(SemanticWaitSurface::Cukta { signal, state }) => {
            let mut signal = *signal;
            signal.with_mut(|current| {
                if current.loading && current.state.as_ref() == Some(state) {
                    current.message = None;
                }
            });
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn publish_plan(surface: &SemanticWaitSurface, plan: &SemanticUpdatePlan) {
    match plan.as_data() {
        data!(SemanticUpdatePlan::Join(_)) => {
            publish_semantic_wait(surface, SEMANTIC_UPDATE_RUNNING_MESSAGE);
        }
        data!(SemanticUpdatePlan::NoSetup { loading_model }) if *loading_model => {
            publish_semantic_wait(surface, "Loading semantic search model.");
        }
        _ => clear_semantic_wait(surface),
    }
}

#[requires(true)]
#[ensures(true)]
fn publish_semantic_wait(surface: &SemanticWaitSurface, message: &str) {
    match surface.as_data() {
        data!(SemanticWaitSurface::Vlacku { signal, state }) => {
            let mut signal = *signal;
            signal.with_mut(|current| {
                if current.loading && current.state.as_ref() == Some(state) {
                    current.message = Some(message.to_owned());
                }
            });
        }
        data!(SemanticWaitSurface::Cukta { signal, state }) => {
            let mut signal = *signal;
            signal.with_mut(|current| {
                if current.loading && current.state.as_ref() == Some(state) {
                    current.message = Some(message.to_owned());
                }
            });
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn semantic_wait_still_loading(surface: &SemanticWaitSurface) -> bool {
    match surface.as_data() {
        data!(SemanticWaitSurface::Vlacku { signal, state }) => {
            let current = signal.peek();
            current.loading && current.state.as_ref() == Some(state)
        }
        data!(SemanticWaitSurface::Cukta { signal, state }) => {
            let current = signal.peek();
            current.loading && current.state.as_ref() == Some(state)
        }
    }
}

#[requires(!json.is_empty())]
#[ensures(true)]
fn semantic_search_needs_update(json: &str) -> bool {
    let value = serde_json::from_str::<serde_json::Value>(json).unwrap_or(serde_json::Value::Null);
    value
        .get("error")
        .and_then(|error| json_string(error, "code"))
        .as_deref()
        == Some(EMBEDDING_INDEX_NEEDS_UPDATE_CODE)
}

#[requires(true)]
#[ensures(true)]
fn semantic_plan_has_no_setup(plan: &SemanticUpdatePlan) -> bool {
    match plan.as_data() {
        data!(SemanticUpdatePlan::NoSetup { .. }) => true,
        _ => false,
    }
}

#[requires(!json.is_empty())]
#[ensures(true)]
fn semantic_search_pack_absent(json: &str) -> bool {
    let value = serde_json::from_str::<serde_json::Value>(json).unwrap_or(serde_json::Value::Null);
    value
        .get("error")
        .and_then(|error| json_string(error, "code"))
        .as_deref()
        == Some(EMBEDDING_PACK_ABSENT_CODE)
}

#[requires(corpus_id == EMBEDDING_CORPUS_VLACKU || corpus_id == EMBEDDING_CORPUS_CUKTA)]
#[ensures(true)]
fn setup_corpus_verified(record: &EmbeddingSetupRecord, corpus_id: &str) -> bool {
    match corpus_id {
        EMBEDDING_CORPUS_VLACKU => record.vlacku_verified,
        EMBEDDING_CORPUS_CUKTA => record.cukta_verified,
        _ => false,
    }
}

/// The setup this search can see. A setup that ended before the search started is ignored.
#[requires(corpus_id == EMBEDDING_CORPUS_VLACKU || corpus_id == EMBEDDING_CORPUS_CUKTA)]
#[ensures(true)]
fn observe_setup(
    runs: &EmbeddingRunLedger,
    model_key: &str,
    corpus_id: &str,
    ignored_generation: u64,
) -> Option<SemanticUpdatePlan> {
    let Some(record) = runs.latest() else {
        return None;
    };
    if record.generation == ignored_generation || record.model_key != model_key {
        return None;
    }
    if setup_corpus_verified(&record, corpus_id) {
        return Some(new!(SemanticUpdatePlan::AlreadyCurrent));
    }
    if record.outcome == EmbeddingSetupOutcome::Running {
        return Some(new!(SemanticUpdatePlan::Join(record.generation)));
    }
    Some(new!(SemanticUpdatePlan::NoSetup {
        loading_model: false,
    }))
}

#[requires(generation > 0)]
#[ensures(true)]
fn note_verified_corpora(runs: &EmbeddingRunLedger, generation: u64, json: &str) {
    let value = serde_json::from_str::<serde_json::Value>(json).unwrap_or(serde_json::Value::Null);
    for corpus_id in [EMBEDDING_CORPUS_VLACKU, EMBEDDING_CORPUS_CUKTA] {
        let verified = value
            .get("corpora")
            .and_then(|corpora| corpora.get(corpus_id))
            .and_then(|state| serde_json::from_value::<EmbeddingCorpusState>(state.clone()).ok())
            == Some(EmbeddingCorpusState::VerifiedCurrent);
        if verified {
            runs.note_verified(generation, corpus_id);
        }
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|token| {
    token.phase == EmbeddingSettingsPhase::AutomaticSetup && token.generation > 0
}))]
fn begin_automatic_setup(
    state: &mut EmbeddingSettingsState,
    runs: &EmbeddingRunLedger,
) -> Option<EmbeddingRunToken> {
    let token = begin_embedding_run(state, runs, EmbeddingSettingsPhase::AutomaticSetup)?;
    state.detail = SEMANTIC_UPDATE_RUNNING_MESSAGE.to_owned();
    state.progress_kind = Some("setup".to_owned());
    state.progress_label = Some(SEMANTIC_UPDATE_RUNNING_MESSAGE.to_owned());
    state.progress_loaded = None;
    state.progress_total = None;
    state.progress_percent = None;
    Some(token)
}

#[requires(token.phase == EmbeddingSettingsPhase::AutomaticSetup)]
#[ensures(true)]
fn spawn_automatic_setup(
    settings: Signal<EmbeddingSettingsState>,
    runs: EmbeddingRunLedger,
    activity: Signal<AsyncActivityState>,
    token: EmbeddingRunToken,
) {
    let settings_for_setup = settings;
    let runs_for_setup = runs.clone();
    spawn_tracked(activity, AsyncTaskKind::Settings, async move {
        setup_embeddings(settings_for_setup, runs_for_setup, token, false).await;
    });
    spawn_tracked(activity, AsyncTaskKind::Settings, async move {
        poll_embedding_settings_while_busy(settings, runs, token).await;
    });
}

#[requires(corpus_id == EMBEDDING_CORPUS_VLACKU || corpus_id == EMBEDDING_CORPUS_CUKTA)]
#[ensures(true)]
async fn choose_semantic_update_plan(
    cancelled: &std::cell::Cell<bool>,
    settings: Signal<EmbeddingSettingsState>,
    runs: &EmbeddingRunLedger,
    activity: Signal<AsyncActivityState>,
    model_key: &str,
    corpus_id: &str,
    ignored_generation: u64,
    surface: &SemanticWaitSurface,
) -> SemanticUpdatePlan {
    let plan = async {
        // Look before the status read, and look again after it.
        // A running setup, or one that finishes during the read, wins over that reply.
        if let Some(plan) = observe_setup(runs, model_key, corpus_id, ignored_generation) {
            return plan;
        }
        if cancelled.get() {
            return new!(SemanticUpdatePlan::NoSetup {
                loading_model: false,
            });
        }
        publish_semantic_wait(surface, SEMANTIC_UPDATE_CHECKING_MESSAGE);
        let status_json = embedding_status_json(model_key).await;
        if let Some(plan) = observe_setup(runs, model_key, corpus_id, ignored_generation) {
            return plan;
        }
        if cancelled.get() {
            return new!(SemanticUpdatePlan::NoSetup {
                loading_model: false,
            });
        }
        let Ok(json) = status_json else {
            return new!(SemanticUpdatePlan::NoSetup {
                loading_model: false,
            });
        };
        let decoded = embedding_settings_from_json(&json, "", model_key);
        if embedding_corpus_verified(&decoded.corpora, corpus_id) {
            return new!(SemanticUpdatePlan::AlreadyCurrent);
        }
        let value =
            serde_json::from_str::<serde_json::Value>(&json).unwrap_or(serde_json::Value::Null);
        let loading_model = json_string(&value, "status").as_deref() == Some("loading-model");
        let phase = settings.peek().phase;
        if phase.is_busy() || cancelled.get() || !embedding_status_should_auto_update(&value) {
            return new!(SemanticUpdatePlan::NoSetup { loading_model });
        }
        let token = {
            let mut settings = settings;
            let runs = runs.clone();
            settings.with_mut(|state| begin_automatic_setup(state, &runs))
        };
        let Some(token) = token else {
            if let Some(plan) = observe_setup(runs, model_key, corpus_id, ignored_generation) {
                return plan;
            }
            return new!(SemanticUpdatePlan::NoSetup {
                loading_model: false,
            });
        };
        spawn_automatic_setup(settings, runs.clone(), activity, token);
        new!(SemanticUpdatePlan::Join(token.generation))
    }
    .await;
    publish_plan(surface, &plan);
    plan
}

#[requires(true)]
#[ensures(true)]
async fn probe_semantic_update(
    cancelled: Rc<std::cell::Cell<bool>>,
    decision: SemanticUpdateDecision,
    settings: Signal<EmbeddingSettingsState>,
    runs: EmbeddingRunLedger,
    activity: Signal<AsyncActivityState>,
    model_key: String,
    corpus_id: String,
    ignored_generation: u64,
    surface: SemanticWaitSurface,
) {
    platform::sleep_ms(SEMANTIC_LOADING_MESSAGE_DELAY_MS).await;
    if cancelled.get() || !semantic_wait_still_loading(&surface) {
        return;
    }
    if !decision.try_lead() {
        // The leader published the plan. This probe discards that result.
        return;
    }
    if !semantic_wait_still_loading(&surface) {
        decision.set_plan(new!(SemanticUpdatePlan::NoSetup {
            loading_model: false,
        }));
        return;
    }
    let plan = choose_semantic_update_plan(
        &cancelled,
        settings,
        &runs,
        activity,
        &model_key,
        &corpus_id,
        ignored_generation,
        &surface,
    )
    .await;
    decision.set_plan(plan);
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
async fn prepare_embedding_search_corpus() -> Result<(), String> {
    browser_embedding_corpus().await.map(|_| ())
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(ret.is_ok())]
async fn prepare_embedding_search_corpus() -> Result<(), String> {
    Ok(())
}

#[requires(
    corpus_id == EMBEDDING_CORPUS_VLACKU || corpus_id == EMBEDDING_CORPUS_CUKTA
)]
#[requires(!query.trim().is_empty())]
#[requires(!channel.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
async fn resolve_embedding_search(
    channel: &str,
    corpus_id: &str,
    query: &str,
    limit: usize,
    kind_filters: Vec<String>,
    entry_eligibility: Option<VlackuSemanticEligibility>,
    settings: Signal<EmbeddingSettingsState>,
    runs: EmbeddingRunLedger,
    activity: Signal<AsyncActivityState>,
    surface: SemanticWaitSurface,
) -> Result<String, String> {
    let model_key = settings.peek().effective_model_key.clone();
    let ignored_generation = runs.ignored_generation();
    // The first corpus fetch is slower than the probe delay. Fill the cache
    // before the probe starts, so the search is posted on a cache hit and a
    // fast success still finds the probe asleep.
    prepare_embedding_search_corpus().await?;
    let cancelled = Rc::new(std::cell::Cell::new(false));
    let decision = SemanticUpdateDecision::new();
    let probe = spawn(probe_semantic_update(
        cancelled.clone(),
        decision.clone(),
        settings,
        runs.clone(),
        activity,
        model_key.clone(),
        corpus_id.to_owned(),
        ignored_generation,
        surface.clone(),
    ));
    let guard = CancelSearchProbe {
        cancelled: cancelled.clone(),
        probe,
    };
    let first = embedding_search_json(
        &model_key,
        channel,
        corpus_id,
        query,
        limit,
        &kind_filters,
        entry_eligibility.clone(),
    )
    .await;
    let pack_absent = first
        .as_ref()
        .is_ok_and(|json| semantic_search_pack_absent(json));
    let needs_update = first
        .as_ref()
        .is_ok_and(|json| semantic_search_needs_update(json));
    let plan = if pack_absent {
        guard.cancel_now();
        let Some(plan) = observe_setup(&runs, &model_key, corpus_id, ignored_generation) else {
            return first;
        };
        if semantic_plan_has_no_setup(&plan) {
            return first;
        }
        publish_plan(&surface, &plan);
        plan
    } else if !needs_update {
        guard.cancel_now();
        return first;
    } else if decision.try_lead() {
        let plan = choose_semantic_update_plan(
            &cancelled,
            settings,
            &runs,
            activity,
            &model_key,
            corpus_id,
            ignored_generation,
            &surface,
        )
        .await;
        decision.set_plan(plan.clone());
        plan
    } else {
        decision.wait().await
    };
    let retry = match plan.as_data() {
        data!(SemanticUpdatePlan::AlreadyCurrent) => true,
        data!(SemanticUpdatePlan::NoSetup { .. }) => false,
        data!(SemanticUpdatePlan::Join(generation)) => {
            runs.corpus_becomes_current(*generation, &model_key, corpus_id)
                .await
        }
    };
    if !retry {
        return first;
    }
    clear_semantic_wait(&surface);
    embedding_search_json(
        &model_key,
        channel,
        corpus_id,
        query,
        limit,
        &kind_filters,
        entry_eligibility,
    )
    .await
}

#[requires(true)]
#[ensures(true)]
pub(super) fn parse_vlacku_semantic_search_json(
    json: &str,
) -> (Vec<VlackuSemanticSearchHit>, Option<String>) {
    let value = serde_json::from_str::<serde_json::Value>(json).unwrap_or(serde_json::Value::Null);
    let message = semantic_search_response_message(&value);
    let probe = value.get("voteFilterProbe").filter(|_| {
        value
            .get("hits")
            .and_then(serde_json::Value::as_array)
            .is_none_or(Vec::is_empty)
    });
    let hits = value
        .get("hits")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .chain(probe)
        .filter_map(|hit| {
            Some(VlackuSemanticSearchHit {
                entry_index: hit.get("id")?.as_u64()? as usize,
                score: hit.get("score")?.as_f64()? as f32,
            })
        })
        .collect();
    (hits, message)
}

#[requires(true)]
#[ensures(true)]
pub(super) fn parse_cukta_semantic_search_json(
    json: &str,
) -> (Vec<CuktaSemanticSearchHit>, Option<String>) {
    let value = serde_json::from_str::<serde_json::Value>(json).unwrap_or(serde_json::Value::Null);
    let message = semantic_search_response_message(&value);
    let hits = value
        .get("hits")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|hit| {
            Some(CuktaSemanticSearchHit {
                chunk_index: hit.get("id")?.as_u64()? as usize,
                score: hit.get("score")?.as_f64()? as f32,
            })
        })
        .collect();
    (hits, message)
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|message| !message.is_empty()))]
fn semantic_search_response_message(value: &serde_json::Value) -> Option<String> {
    value
        .get("error")
        .and_then(|error| json_string(error, "message"))
        .or_else(|| json_string(value, "message"))
}

#[requires(true)]
#[ensures(true)]
pub(super) fn json_string(value: &serde_json::Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn human_bytes(bytes: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes < 1024 * 1024 {
        format!("{bytes} B")
    } else {
        format!("{:.1} MiB", bytes as f64 / MIB)
    }
}

#[requires(count > 0)]
#[ensures(!ret.is_empty())]
pub(super) fn repeated_parse_tree_template(count: usize) -> String {
    format!("repeat({count}, max-content)")
}

#[requires(true)]
#[ensures(true)]
pub(super) fn tree_row_is_elided(row: &GentufaTreeRow) -> bool {
    !row.cells.is_empty() && row.cells.iter().all(|cell| cell.role.is_elided())
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn block_class(block: &GentufaBlock) -> String {
    let mut class = if block.is_leaf {
        "block block-leaf".to_owned()
    } else {
        "block block-nonleaf".to_owned()
    };
    if block.role.is_elided() {
        class.push_str(" block-elided");
    }
    if block.role.is_error() {
        class.push_str(" block-error");
    }
    class
}

#[requires(true)]
#[ensures(true)]
pub(super) fn web_options(
    settings: UserSettings,
    display: GentufaDisplayState,
    view_mode: GentufaWebViewMode,
    dialect: String,
    dialect_settings: &DialectSettings,
) -> GentufaWebOptions {
    let dialect = resolved_dialect_formula_for_request(dialect_settings, &dialect);
    GentufaWebOptions {
        dialect: if dialect.trim().is_empty() {
            None
        } else {
            Some(dialect)
        },
        view_mode,
        orthography: settings.orthography,
        show_elided: display.show_elided,
        show_glosses: display.show_glosses,
        show_compounds: display.show_compounds,
        show_definitions: false,
        error_context_depth: settings.error_context_depth,
        phonemes: PhonemeRenderOptions {
            mark_stress: settings.stress,
            mark_glides: settings.glides,
        },
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn resolved_dialect_formula_for_request(
    settings: &DialectSettings,
    dialect: &str,
) -> String {
    if dialect.trim().is_empty() {
        return String::new();
    }
    parse_dialect_selection_formula(settings, dialect)
        .map(|definition| dialect_definition_to_text(&definition))
        .unwrap_or_else(|_| dialect.to_owned())
}

#[requires(true)]
#[ensures(true)]
pub(super) fn set_theme(settings: &mut Signal<UserSettings>, theme: ThemeMode) {
    let mut next = *settings.read();
    next.theme = theme;
    settings.set(next);
    save_settings(&next);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn set_orthography(
    settings: &mut Signal<UserSettings>,
    orthography: GentufaOrthography,
) {
    let mut next = *settings.read();
    next.orthography = orthography;
    settings.set(next);
    save_settings(&next);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn set_stress_mark(settings: &mut Signal<UserSettings>, stress: StressMark) {
    let mut next = *settings.read();
    next.stress = stress;
    settings.set(next);
    save_settings(&next);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn set_glide_mark(settings: &mut Signal<UserSettings>, glides: GlideMark) {
    let mut next = *settings.read();
    next.glides = glides;
    settings.set(next);
    save_settings(&next);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn set_error_context_depth(settings: &mut Signal<UserSettings>, depth: usize) {
    let mut next = *settings.read();
    next.error_context_depth = depth;
    settings.set(next);
    save_settings(&next);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn toggle_elided(display: &mut Signal<GentufaDisplayState>) {
    let mut next = *display.read();
    next.show_elided = !next.show_elided;
    display.set(next);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn toggle_glosses(display: &mut Signal<GentufaDisplayState>) {
    let mut next = *display.read();
    next.show_glosses = !next.show_glosses;
    display.set(next);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn toggle_compounds(display: &mut Signal<GentufaDisplayState>) {
    let mut next = *display.read();
    next.show_compounds = !next.show_compounds;
    display.set(next);
}

#[requires(true)]
#[ensures(active -> ret.contains("active"))]
#[ensures(loading -> ret.contains("is-loading"))]
pub(super) fn topbar_link_class(active: bool, loading: bool) -> String {
    class_names(
        "app-topbar-link",
        &[("active", active), ("is-loading", loading)],
    )
}

#[requires(true)]
#[ensures(active -> ret.contains("is-active"))]
pub(super) fn topbar_activity_class(active: bool) -> String {
    class_names(
        "app-topbar-center app-topbar-activity",
        &[("is-active", active)],
    )
}

#[requires(true)]
#[ensures(active -> ret.contains("active"))]
pub(super) fn view_tab_class(active: bool) -> &'static str {
    if active {
        "view-tab active"
    } else {
        "view-tab"
    }
}

#[requires(true)]
#[ensures(active -> ret.contains("is-active"))]
pub(super) fn theme_button_class(active: bool) -> &'static str {
    if active {
        "theme-btn is-active"
    } else {
        "theme-btn"
    }
}

#[requires(true)]
#[ensures(active -> ret.contains("is-active"))]
pub(super) fn orthography_button_class(active: bool, zbalermorna: bool) -> &'static str {
    match (active, zbalermorna) {
        (true, true) => "theme-btn orthography-btn is-zbalermorna is-active",
        (true, false) => "theme-btn orthography-btn is-active",
        (false, true) => "theme-btn orthography-btn is-zbalermorna",
        (false, false) => "theme-btn orthography-btn",
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn pressed_attr(active: bool) -> &'static str {
    if active { "true" } else { "false" }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn theme_class(theme: ThemeMode) -> &'static str {
    match theme {
        ThemeMode::Auto => "auto",
        ThemeMode::Day => "day",
        ThemeMode::Night => "night",
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn orthography_class(orthography: GentufaOrthography) -> &'static str {
    match orthography {
        GentufaOrthography::Latin => "latin",
        GentufaOrthography::Cyrillic => "cyrillic",
        GentufaOrthography::Zbalermorna => "zbalermorna",
    }
}

#[cfg(target_arch = "wasm32")]
#[invariant(true)]
struct ShellDomHandlers {
    _listeners: [super::browser_dom::DomListener; 12],
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn use_shell_dom_handlers(
    jvozba_available: Signal<bool>,
    topbar_settings_layout: Signal<TopbarSettingsLayout>,
    topbar_settings_open: Signal<bool>,
    topbar_nav_layout: Signal<TopbarNavLayout>,
    cukta_toc_forced_autohide: Signal<bool>,
    cukta_edition_release_fits: CuktaEditionReleaseFitState,
    gentufa_toolbar_layout: Signal<GentufaToolbarLayout>,
) -> impl FnMut() {
    use super::browser_dom::DomListener;

    let handlers = use_hook(|| Rc::new(std::cell::RefCell::new(None::<ShellDomHandlers>)));
    use_drop({
        let handlers = handlers.clone();
        move || drop(handlers.borrow_mut().take())
    });

    let tooltip_pointer = use_callback(|event| position_dictionary_tooltip_from_event(&event));
    let tooltip_focus = use_callback(|event| position_dictionary_tooltip_from_event(&event));
    let tooltip_deactivate = use_callback(|event| deactivate_dictionary_tooltip_from_event(&event));
    let keydown = use_callback(|event: web_sys::Event| {
        if event_is_page_find_shortcut(&event) {
            event.prevent_default();
            focus_page_find_input();
        }
    });
    let card_keydown =
        use_callback(|event: web_sys::Event| move_focus_between_word_and_card(&event));

    let update_layout = move || {
        schedule_gentufa_block_reference_layout();
        schedule_gentufa_tree_layout();
        schedule_topbar_settings_layout_measure(
            topbar_settings_layout,
            topbar_settings_open,
            topbar_nav_layout,
        );
        update_vlacku_jvozba_availability(jvozba_available);
        update_cukta_toc_forced_autohide(cukta_toc_forced_autohide);
        schedule_cukta_edition_release_fit_measure(cukta_edition_release_fits);
        schedule_vlacku_jvozba_pane_metrics_sync();
    };
    let resize = use_callback(move |_: web_sys::Event| {
        update_layout();
        reposition_active_dictionary_tooltip();
    });
    let page_load = use_callback(move |_: web_sys::Event| update_layout());
    let stylesheet_load = use_callback(move |event| {
        if event_target_is_stylesheet_link(&event) {
            schedule_gentufa_toolbar_layout_measure(gentufa_toolbar_layout);
            schedule_gentufa_block_reference_layout();
            schedule_gentufa_tree_layout();
            schedule_topbar_settings_layout_measure(
                topbar_settings_layout,
                topbar_settings_open,
                topbar_nav_layout,
            );
            schedule_cukta_edition_release_fit_measure(cukta_edition_release_fits);
            schedule_vlacku_jvozba_pane_metrics_sync();
        }
    });
    let scroll = use_callback(|_: web_sys::Event| {
        reposition_active_dictionary_tooltip();
        save_current_scroll_position();
    });

    move || {
        if handlers.borrow().is_some() {
            return;
        }
        let Some(window) = web_sys::window() else {
            return;
        };
        let Some(document) = window.document() else {
            return;
        };

        let install = || -> Result<ShellDomHandlers, JsValue> {
            Ok(ShellDomHandlers {
                _listeners: [
                    DomListener::attach(
                        document.as_ref(),
                        "mouseover",
                        false,
                        tooltip_pointer.into_closure(),
                    )?,
                    DomListener::attach(
                        document.as_ref(),
                        "mouseout",
                        false,
                        tooltip_deactivate.into_closure(),
                    )?,
                    DomListener::attach(
                        document.as_ref(),
                        "click",
                        false,
                        tooltip_pointer.into_closure(),
                    )?,
                    DomListener::attach(
                        document.as_ref(),
                        "focusin",
                        false,
                        tooltip_focus.into_closure(),
                    )?,
                    DomListener::attach(
                        document.as_ref(),
                        "focusout",
                        false,
                        tooltip_deactivate.into_closure(),
                    )?,
                    DomListener::attach(
                        document.as_ref(),
                        "keydown",
                        true,
                        keydown.into_closure(),
                    )?,
                    DomListener::attach(
                        document.as_ref(),
                        "keydown",
                        false,
                        card_keydown.into_closure(),
                    )?,
                    DomListener::attach(window.as_ref(), "resize", false, resize.into_closure())?,
                    DomListener::attach(window.as_ref(), "load", false, page_load.into_closure())?,
                    DomListener::attach(
                        document.as_ref(),
                        "load",
                        true,
                        stylesheet_load.into_closure(),
                    )?,
                    DomListener::attach(document.as_ref(), "scroll", true, scroll.into_closure())?,
                    DomListener::attach(window.as_ref(), "scroll", false, scroll.into_closure())?,
                ],
            })
        };
        let Ok(installed) = install() else {
            return;
        };
        handlers.replace(Some(installed));

        schedule_gentufa_block_reference_layout_after_fonts_ready(&document);
        schedule_gentufa_tree_layout_after_fonts_ready(&document);
        schedule_topbar_settings_layout_after_fonts_ready(
            &document,
            topbar_settings_layout,
            topbar_settings_open,
            topbar_nav_layout,
        );
        schedule_cukta_edition_release_fit_after_fonts_ready(&document, cukta_edition_release_fits);
        schedule_vlacku_jvozba_pane_metrics_after_fonts_ready(&document);
        restore_scroll_for_current_url();
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[invariant(true)]
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum DesktopLayoutEvent {
    Layout,
    ReferenceOverlay,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn use_shell_dom_handlers(
    mount: DesktopMountId,
    jvozba_available: Signal<bool>,
    topbar_settings_layout: Signal<TopbarSettingsLayout>,
    topbar_settings_open: Signal<bool>,
    topbar_nav_layout: Signal<TopbarNavLayout>,
    cukta_toc_forced_autohide: Signal<bool>,
    cukta_edition_release_fits: CuktaEditionReleaseFitState,
    vlacku_controls: VlackuControlsState,
    gentufa_toolbar_layout: Signal<GentufaToolbarLayout>,
    reference_hover: Signal<ReferenceInteractionState>,
) -> impl FnMut() {
    let layout_slot = use_desktop_bridge_slot();
    let tooltip_slot = use_desktop_bridge_slot();
    let overlay_pending = use_hook(|| Rc::new(Cell::new(false)));
    move || {
        let overlay_pending = overlay_pending.clone();
        mount_bridge(
            layout_slot,
            "shell-layout",
            mount,
            include_str!("desktop/shell.js"),
            move |message: DesktopLayoutEvent, _eval| {
                schedule_reference_overlay_remeasure(reference_hover, overlay_pending.clone());
                if matches!(message, DesktopLayoutEvent::Layout) {
                    schedule_gentufa_toolbar_layout_measure(gentufa_toolbar_layout);
                    schedule_gentufa_block_reference_layout();
                    schedule_gentufa_tree_layout();
                    schedule_topbar_settings_layout_measure(
                        topbar_settings_layout,
                        topbar_settings_open,
                        topbar_nav_layout,
                    );
                    update_vlacku_jvozba_availability(jvozba_available);
                    update_cukta_toc_forced_autohide(cukta_toc_forced_autohide);
                    schedule_cukta_edition_release_fit_measure(cukta_edition_release_fits);
                    schedule_vlacku_controls_layout_measure(vlacku_controls);
                    schedule_vlacku_jvozba_pane_metrics_sync();
                }
            },
        );
        mount_desktop_tooltip_bridge(tooltip_slot, mount);
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_gentufa_textarea_resize() {
    platform::schedule_layout_task_after_delay(0, || async {
        resize_gentufa_textarea();
    });
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn resize_gentufa_textarea() {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Some(element) = document.get_element_by_id("gentufa-text") else {
        return;
    };
    let Some(textarea) = element.dyn_ref::<web_sys::HtmlTextAreaElement>() else {
        return;
    };
    let textarea_html: &web_sys::HtmlElement = textarea.unchecked_ref();
    let style = textarea_html.style();
    let _ = style.remove_property("height");
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn resize_gentufa_textarea() {}

#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_gentufa_block_reference_layout() {
    platform::schedule_layout_passes(
        GENTUFA_BLOCK_REFERENCE_LAYOUT_DELAY_MS,
        GENTUFA_BLOCK_REFERENCE_LAYOUT_FRAME_PASSES,
        || async {
            adjust_gentufa_block_reference_layout_scheduled().await;
        },
    );
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) async fn adjust_gentufa_block_reference_layout_scheduled() {
    adjust_gentufa_block_reference_layout();
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn adjust_gentufa_block_reference_layout_scheduled() {
    adjust_gentufa_block_reference_layout_desktop().await;
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn adjust_gentufa_block_reference_layout_scheduled() {}

#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_gentufa_tree_layout() {
    platform::schedule_layout_passes(
        GENTUFA_TREE_LAYOUT_DELAY_MS,
        GENTUFA_TREE_LAYOUT_FRAME_PASSES,
        || async {
            layout_gentufa_tree_lines_scheduled().await;
        },
    );
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) async fn layout_gentufa_tree_lines_scheduled() {
    layout_gentufa_tree_lines();
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn layout_gentufa_tree_lines_scheduled() {
    layout_gentufa_tree_lines_desktop().await;
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn layout_gentufa_tree_lines_scheduled() {}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_gentufa_block_reference_layout_after_fonts_ready(
    document: &web_sys::Document,
) {
    platform::schedule_after_fonts_ready(document, || async {
        adjust_gentufa_block_reference_layout();
    });
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_gentufa_tree_layout_after_fonts_ready(document: &web_sys::Document) {
    platform::schedule_after_fonts_ready(document, || async {
        layout_gentufa_tree_lines();
    });
}

#[cfg(any(target_arch = "wasm32", feature = "desktop"))]
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[invariant(true)]
pub(super) struct GentufaTreeLineAnchor {
    pub(super) parent_id: Option<usize>,
    pub(super) depth: usize,
    pub(super) label_left: f64,
    pub(super) label_center_y: f64,
    pub(super) row_top: f64,
    pub(super) row_bottom: f64,
}

#[cfg(any(target_arch = "wasm32", feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn gentufa_tree_line_paths(
    ordered_anchors: &[(usize, GentufaTreeLineAnchor)],
    table_bottom: f64,
) -> Vec<String> {
    let mut parents_with_children = BTreeSet::new();
    for (_, anchor) in ordered_anchors {
        if let Some(parent_id) = anchor.parent_id {
            parents_with_children.insert(parent_id);
        }
    }
    let mut paths = Vec::new();
    for (index, (node_id, anchor)) in ordered_anchors.iter().enumerate() {
        if !parents_with_children.contains(node_id) {
            continue;
        }
        let end_y = ordered_anchors
            .iter()
            .skip(index + 1)
            .find_map(|(_, candidate)| {
                (candidate.depth <= anchor.depth).then_some(candidate.row_top)
            })
            .unwrap_or(table_bottom.max(anchor.row_bottom));
        if end_y <= anchor.label_center_y {
            continue;
        }
        paths.push(gentufa_tree_line_path_data(
            anchor.label_left,
            anchor.label_center_y,
            end_y,
        ));
    }
    paths
}

#[cfg(any(target_arch = "wasm32", feature = "desktop"))]
#[requires(end_y >= start_y)]
#[ensures(!ret.is_empty())]
pub(super) fn gentufa_tree_line_path_data(x: f64, start_y: f64, end_y: f64) -> String {
    format!("M {x:.3} {start_y:.3} V {end_y:.3}")
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn layout_gentufa_tree_lines() {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Ok(Some(wrap)) = document.query_selector(".parse-page .table-wrap") else {
        return;
    };
    let Ok(Some(svg)) = wrap.query_selector(".tree-lines") else {
        return;
    };
    let Ok(Some(table)) = wrap.query_selector(".parse-table") else {
        clear_svg_children(&svg);
        return;
    };
    let Some(wrap_html) = wrap.dyn_ref::<web_sys::HtmlElement>() else {
        return;
    };
    let Some(table_html) = table.dyn_ref::<web_sys::HtmlElement>() else {
        return;
    };
    clear_svg_children(&svg);
    let wrap_rect = wrap.get_bounding_client_rect();
    let table_rect = table.get_bounding_client_rect();
    let scroll_left = f64::from(wrap_html.scroll_left());
    let scroll_top = f64::from(wrap_html.scroll_top());
    let width = f64::from(wrap_html.scroll_width())
        .max(f64::from(table_html.scroll_width()))
        .max(table_rect.right() - wrap_rect.left() + scroll_left);
    let height = f64::from(wrap_html.scroll_height())
        .max(f64::from(table_html.scroll_height()))
        .max(table_rect.bottom() - wrap_rect.top() + scroll_top);
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let _ = svg.set_attribute("width", &format!("{width:.3}"));
    let _ = svg.set_attribute("height", &format!("{height:.3}"));
    let _ = svg.set_attribute("viewBox", &format!("0 0 {width:.3} {height:.3}"));
    let Ok(row_nodes) = table.query_selector_all("tbody tr.tree-row") else {
        return;
    };
    let mut ordered_anchors = Vec::new();
    for index in 0..row_nodes.length() {
        let Some(node) = row_nodes.item(index) else {
            continue;
        };
        let Ok(row) = node.dyn_into::<web_sys::Element>() else {
            continue;
        };
        let Some(node_id) = element_usize_attr(&row, "data-node-id") else {
            continue;
        };
        let Some(anchor) = tree_line_anchor_for_row(&row, &wrap, wrap_html) else {
            continue;
        };
        ordered_anchors.push((node_id, anchor));
    }
    let table_bottom = table_rect.bottom() - wrap_rect.top() + scroll_top;
    for path_data in gentufa_tree_line_paths(&ordered_anchors, table_bottom) {
        append_gentufa_tree_line_path(&document, &svg, &path_data);
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[invariant(true)]
pub(super) struct DesktopGentufaTreeMetrics {
    pub(super) width: f64,
    pub(super) height: f64,
    pub(super) table_bottom: f64,
    pub(super) anchors: Vec<DesktopGentufaTreeAnchorMetrics>,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[invariant(true)]
pub(super) struct DesktopGentufaTreeAnchorMetrics {
    pub(super) node_id: usize,
    pub(super) parent_id: Option<usize>,
    pub(super) depth: usize,
    pub(super) label_left: f64,
    pub(super) label_center_y: f64,
    pub(super) row_top: f64,
    pub(super) row_bottom: f64,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[derive(Debug, Clone, PartialEq, Serialize)]
#[invariant(true)]
pub(super) struct DesktopGentufaTreeLayout {
    pub(super) width: f64,
    pub(super) height: f64,
    pub(super) paths: Vec<String>,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn layout_gentufa_tree_lines_desktop() {
    let Some(metrics) = measure_gentufa_tree_layout_desktop().await else {
        return;
    };
    let layout = gentufa_tree_layout_from_metrics(metrics);
    apply_gentufa_tree_layout_desktop(layout).await;
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn gentufa_tree_layout_from_metrics(
    metrics: DesktopGentufaTreeMetrics,
) -> DesktopGentufaTreeLayout {
    let ordered_anchors = metrics
        .anchors
        .into_iter()
        .map(|anchor| {
            (
                anchor.node_id,
                GentufaTreeLineAnchor {
                    parent_id: anchor.parent_id,
                    depth: anchor.depth,
                    label_left: anchor.label_left,
                    label_center_y: anchor.label_center_y,
                    row_top: anchor.row_top,
                    row_bottom: anchor.row_bottom,
                },
            )
        })
        .collect::<Vec<_>>();
    DesktopGentufaTreeLayout {
        width: metrics.width,
        height: metrics.height,
        paths: gentufa_tree_line_paths(&ordered_anchors, metrics.table_bottom),
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn measure_gentufa_tree_layout_desktop() -> Option<DesktopGentufaTreeMetrics> {
    eval_in_app_shell(
        r#"
        const wrap = jbotciShell.querySelector(".parse-page .table-wrap");
        const svg = wrap && wrap.querySelector(".tree-lines");
        if (!wrap || !svg) {
            return null;
        }
        const table = wrap.querySelector(".parse-table");
        if (!table) {
            return {
                width: 0,
                height: 0,
                table_bottom: 0,
                anchors: [],
            };
        }
        const wrapRect = wrap.getBoundingClientRect();
        const tableRect = table.getBoundingClientRect();
        const scrollLeft = Number(wrap.scrollLeft || 0);
        const scrollTop = Number(wrap.scrollTop || 0);
        const width = Math.max(
            Number(wrap.scrollWidth || 0),
            Number(table.scrollWidth || 0),
            tableRect.right - wrapRect.left + scrollLeft,
        );
        const height = Math.max(
            Number(wrap.scrollHeight || 0),
            Number(table.scrollHeight || 0),
            tableRect.bottom - wrapRect.top + scrollTop,
        );
        const parseOptionalInt = (value) => {
            if (value === null || value === undefined || value === "") {
                return null;
            }
            const parsed = Number.parseInt(value, 10);
            return Number.isFinite(parsed) ? parsed : null;
        };
        const anchors = [];
        for (const row of Array.from(table.querySelectorAll("tbody tr.tree-row"))) {
            const nodeId = parseOptionalInt(row.getAttribute("data-node-id"));
            const depth = parseOptionalInt(row.getAttribute("data-depth"));
            const label = row.querySelector(".node-label");
            if (nodeId === null || depth === null || !label) {
                continue;
            }
            const labelRect = label.getBoundingClientRect();
            const rowRect = row.getBoundingClientRect();
            anchors.push({
                node_id: nodeId,
                parent_id: parseOptionalInt(row.getAttribute("data-parent-id")),
                depth,
                label_left: labelRect.left - wrapRect.left + scrollLeft,
                label_center_y: labelRect.top - wrapRect.top + scrollTop + labelRect.height / 2,
                row_top: rowRect.top - wrapRect.top + scrollTop,
                row_bottom: rowRect.bottom - wrapRect.top + scrollTop,
            });
        }
        return {
            width,
            height,
            table_bottom: tableRect.bottom - wrapRect.top + scrollTop,
            anchors,
        };
        "#,
    )
    .join()
    .await
    .ok()
    .flatten()
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn apply_gentufa_tree_layout_desktop(layout: DesktopGentufaTreeLayout) {
    let Ok(layout_json) = serde_json::to_string(&layout) else {
        return;
    };
    let script = format!(
        r#"
        const layout = {layout_json};
        const svg = jbotciShell.querySelector(".parse-page .table-wrap .tree-lines");
        if (svg) {{
            while (svg.firstChild) {{
                svg.removeChild(svg.firstChild);
            }}
            if (Number(layout.width) > 0 && Number(layout.height) > 0) {{
                svg.setAttribute("width", Number(layout.width).toFixed(3));
                svg.setAttribute("height", Number(layout.height).toFixed(3));
                svg.setAttribute("viewBox", `0 0 ${{Number(layout.width).toFixed(3)}} ${{Number(layout.height).toFixed(3)}}`);
                for (const d of layout.paths) {{
                    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
                    path.setAttribute("class", "tree-line");
                    path.setAttribute("d", d);
                    svg.appendChild(path);
                }}
            }}
        }}
        return null;
        "#
    );
    let _ = eval_in_app_shell(&script).await;
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn clear_svg_children(svg: &web_sys::Element) {
    while let Some(child) = svg.first_child() {
        let _ = svg.remove_child(&child);
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn tree_line_anchor_for_row(
    row: &web_sys::Element,
    wrap: &web_sys::Element,
    wrap_html: &web_sys::HtmlElement,
) -> Option<GentufaTreeLineAnchor> {
    let label = row.query_selector(".node-label").ok().flatten()?;
    let label_rect = label.get_bounding_client_rect();
    let row_rect = row.get_bounding_client_rect();
    let wrap_rect = wrap.get_bounding_client_rect();
    let scroll_left = f64::from(wrap_html.scroll_left());
    let scroll_top = f64::from(wrap_html.scroll_top());
    Some(GentufaTreeLineAnchor {
        parent_id: element_usize_attr(row, "data-parent-id"),
        depth: element_usize_attr(row, "data-depth")?,
        label_left: label_rect.left() - wrap_rect.left() + scroll_left,
        label_center_y: label_rect.top() - wrap_rect.top() + scroll_top + label_rect.height() / 2.0,
        row_top: row_rect.top() - wrap_rect.top() + scroll_top,
        row_bottom: row_rect.bottom() - wrap_rect.top() + scroll_top,
    })
}

#[cfg(target_arch = "wasm32")]
#[requires(!d.is_empty())]
#[ensures(true)]
pub(super) fn append_gentufa_tree_line_path(
    document: &web_sys::Document,
    svg: &web_sys::Element,
    d: &str,
) {
    let Ok(path) = document.create_element_ns(Some("http://www.w3.org/2000/svg"), "path") else {
        return;
    };
    let _ = path.set_attribute("class", "tree-line");
    let _ = path.set_attribute("d", d);
    let _ = svg.append_child(&path);
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn event_target_is_stylesheet_link(event: &web_sys::Event) -> bool {
    let Some(element) = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
    else {
        return false;
    };
    if !element.tag_name().eq_ignore_ascii_case("link") {
        return false;
    }
    element.get_attribute("rel").is_some_and(|rel| {
        rel.split_ascii_whitespace()
            .any(|part| part.eq_ignore_ascii_case("stylesheet"))
    })
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn adjust_gentufa_block_reference_layout() {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Ok(nodes) = document.query_selector_all(".parse-page .block") else {
        return;
    };
    let mut blocks = Vec::new();
    for index in 0..nodes.length() {
        let Some(node) = nodes.item(index) else {
            continue;
        };
        let Ok(block) = node.dyn_into::<web_sys::Element>() else {
            continue;
        };
        reset_block_reference_fit_width(&block);
        blocks.push(block);
    }
    reset_block_reference_height_sizers(&document);
    for block in &blocks {
        adjust_block_reference_fit_width(block);
    }
    let row_heights = measured_block_row_heights(&document);
    if row_heights.is_empty() {
        return;
    }
    let mut row_growths = vec![0.0; row_heights.len()];
    let mut indexed_blocks = blocks
        .into_iter()
        .filter_map(|block| {
            let (row, row_span, bottom_row) = block_row_range_for_element(&block)?;
            Some((bottom_row, row, row_span, block))
        })
        .collect::<Vec<_>>();
    indexed_blocks.sort_by_key(|(bottom_row, row, _, _)| (*bottom_row, *row));
    for (_, row, row_span, block) in indexed_blocks {
        if let Some((bottom_row, deficit)) =
            block_reference_height_growth(&block, row, row_span, &row_growths)
            && bottom_row < row_growths.len()
        {
            row_growths[bottom_row] += deficit;
        }
    }
    apply_block_reference_height_sizers(&document, &row_heights, &row_growths);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn adjust_gentufa_block_reference_layout_desktop() {
    let Some(fit_metrics) = measure_block_reference_fit_metrics_desktop().await else {
        return;
    };
    let fit_updates = block_reference_fit_updates(fit_metrics);
    apply_block_reference_fit_updates_desktop(&fit_updates).await;
    let Some(height_metrics) = measure_block_reference_height_metrics_desktop().await else {
        return;
    };
    if height_metrics.row_heights.is_empty() {
        return;
    }
    let row_growths = block_reference_row_growths(&height_metrics);
    apply_block_reference_height_updates_desktop(BlockReferenceHeightUpdates {
        row_heights: height_metrics.row_heights,
        row_growths,
    })
    .await;
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn measure_block_reference_fit_metrics_desktop()
-> Option<Vec<BlockReferenceFitMetrics>> {
    eval_in_app_shell(
        r#"
        const parseMetrics = [];
        const rectFor = (element) => {
            const rect = element.getBoundingClientRect();
            return {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            };
        };
        for (const block of Array.from(jbotciShell.querySelectorAll(".parse-page .block"))) {
            block.style.removeProperty("--block-reference-fit-width");
        }
        for (const sizer of Array.from(jbotciShell.querySelectorAll(".parse-page .block-row-height-sizer"))) {
            sizer.style.removeProperty("height");
            sizer.style.removeProperty("min-height");
        }
        for (const block of Array.from(jbotciShell.querySelectorAll(".parse-page .block"))) {
            const blockId = block.getAttribute("data-block-id") || "";
            const label = block.querySelector(".block-label-text");
            const referenceTarget = block.querySelector(".block-ref-target");
            if (!blockId || !label || !referenceTarget) {
                continue;
            }
            const blockRect = block.getBoundingClientRect();
            const labelRect = label.getBoundingClientRect();
            let referenceRight = null;
            let referenceBottom = null;
            for (const element of Array.from(referenceTarget.querySelectorAll(".ref-var, .ref-var *"))) {
                const rect = element.getBoundingClientRect();
                referenceRight = referenceRight === null ? rect.right : Math.max(referenceRight, rect.right);
                referenceBottom = referenceBottom === null ? rect.bottom : Math.max(referenceBottom, rect.bottom);
            }
            parseMetrics.push({
                block_id: blockId,
                current_width: blockRect.width,
                block_left: blockRect.left,
                label_left: labelRect.left,
                label_top: labelRect.top,
                label_width: labelRect.width,
                reference_right: referenceRight,
                reference_bottom: referenceBottom,
            });
        }
        return parseMetrics;
        "#,
    )
    .join()
    .await
    .ok()
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn apply_block_reference_fit_updates_desktop(updates: &[BlockReferenceFitUpdate]) {
    if updates.is_empty() {
        return;
    }
    let Ok(updates_json) = serde_json::to_string(updates) else {
        return;
    };
    let script = format!(
        r#"
        const updates = {updates_json};
        const blocks = new Map(Array.from(jbotciShell.querySelectorAll(".parse-page .block")).map(
            (block) => [block.getAttribute("data-block-id") || "", block],
        ));
        for (const update of updates) {{
            const block = blocks.get(String(update.block_id));
            if (!block) {{
                continue;
            }}
            block.style.setProperty("--block-reference-fit-width", `${{Number(update.fit_width).toFixed(2)}}px`);
        }}
        return null;
        "#
    );
    let _ = eval_in_app_shell(&script).await;
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn measure_block_reference_height_metrics_desktop()
-> Option<BlockReferenceHeightLayoutMetrics> {
    eval_in_app_shell(
        r#"
        const rectFor = (element) => {
            const rect = element.getBoundingClientRect();
            return {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            };
        };
        const parseRequiredInt = (value) => {
            const parsed = Number.parseInt(value || "", 10);
            return Number.isFinite(parsed) && parsed >= 0 ? parsed : null;
        };
        const rowHeights = [];
        for (const probe of Array.from(jbotciShell.querySelectorAll(".parse-page .block-row-height-probe"))) {
            const row = parseRequiredInt(probe.getAttribute("data-block-row"));
            if (row === null) {
                continue;
            }
            while (rowHeights.length <= row) {
                rowHeights.push(0);
            }
            rowHeights[row] = probe.getBoundingClientRect().height;
        }
        const blocks = [];
        for (const block of Array.from(jbotciShell.querySelectorAll(".parse-page .block"))) {
            const blockId = block.getAttribute("data-block-id") || "";
            const row = parseRequiredInt(block.getAttribute("data-row"));
            const rowSpanRaw = parseRequiredInt(block.getAttribute("data-rowspan"));
            const label = block.querySelector(".block-label-text");
            const referenceTarget = block.querySelector(".block-ref-target");
            if (!blockId || row === null || !label || !referenceTarget) {
                continue;
            }
            const rowSpan = Math.max(1, rowSpanRaw === null ? 1 : rowSpanRaw);
            const blockRect = block.getBoundingClientRect();
            const labelRect = label.getBoundingClientRect();
            blocks.push({
                block_id: blockId,
                row,
                row_span: rowSpan,
                block_top: blockRect.top,
                block_height: blockRect.height,
                label_top: labelRect.top,
                label_left: labelRect.left,
                label_right: labelRect.right,
                reference_target_rect: rectFor(referenceTarget),
                reference_line_rects: Array.from(referenceTarget.querySelectorAll(".ref-line")).map(rectFor),
            });
        }
        return {
            row_heights: rowHeights,
            blocks,
        };
        "#,
    )
    .join()
    .await
    .ok()
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn apply_block_reference_height_updates_desktop(
    updates: BlockReferenceHeightUpdates,
) {
    let Ok(updates_json) = serde_json::to_string(&updates) else {
        return;
    };
    let script = format!(
        r#"
        const updates = {updates_json};
        for (const sizer of Array.from(jbotciShell.querySelectorAll(".parse-page .block-row-height-sizer"))) {{
            const row = Number.parseInt(sizer.getAttribute("data-block-row") || "", 10);
            if (!Number.isFinite(row)) {{
                continue;
            }}
            const growth = Number(updates.row_growths[row] || 0);
            const baseHeight = Number(updates.row_heights[row] || 0);
            if (!(growth > 0) || !(baseHeight >= 0)) {{
                continue;
            }}
            const targetHeight = baseHeight + growth;
            const value = `${{targetHeight.toFixed(2)}}px`;
            sizer.style.setProperty("height", value);
            sizer.style.setProperty("min-height", value);
        }}
        return null;
        "#
    );
    let _ = eval_in_app_shell(&script).await;
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn reset_block_reference_fit_width(block: &web_sys::Element) {
    let Some(block) = block.dyn_ref::<web_sys::HtmlElement>() else {
        return;
    };
    let _ = block.style().remove_property("--block-reference-fit-width");
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn reset_block_reference_height_sizers(document: &web_sys::Document) {
    let Ok(nodes) = document.query_selector_all(".parse-page .block-row-height-sizer") else {
        return;
    };
    for index in 0..nodes.length() {
        let Some(node) = nodes.item(index) else {
            continue;
        };
        let Ok(element) = node.dyn_into::<web_sys::Element>() else {
            continue;
        };
        let Some(html) = element.dyn_ref::<web_sys::HtmlElement>() else {
            continue;
        };
        let style = html.style();
        let _ = style.remove_property("height");
        let _ = style.remove_property("min-height");
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn measured_block_row_heights(document: &web_sys::Document) -> Vec<f64> {
    let Ok(nodes) = document.query_selector_all(".parse-page .block-row-height-probe") else {
        return Vec::new();
    };
    let mut row_heights = Vec::new();
    for index in 0..nodes.length() {
        let Some(node) = nodes.item(index) else {
            continue;
        };
        let Ok(element) = node.dyn_into::<web_sys::Element>() else {
            continue;
        };
        let Some(row) = element_usize_attr(&element, "data-block-row") else {
            continue;
        };
        if row >= row_heights.len() {
            row_heights.resize(row + 1, 0.0);
        }
        row_heights[row] = element.get_bounding_client_rect().height();
    }
    row_heights
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn block_row_range_for_element(
    block: &web_sys::Element,
) -> Option<(usize, usize, usize)> {
    let row = element_usize_attr(block, "data-row")?;
    let row_span = element_usize_attr(block, "data-rowspan")?.max(1);
    Some((row, row_span, row + row_span.saturating_sub(1)))
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn element_usize_attr(element: &web_sys::Element, name: &str) -> Option<usize> {
    element.get_attribute(name)?.parse::<usize>().ok()
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn block_reference_height_growth(
    block: &web_sys::Element,
    row: usize,
    row_span: usize,
    row_growths: &[f64],
) -> Option<(usize, f64)> {
    let bottom_row = row + row_span.saturating_sub(1);
    if bottom_row >= row_growths.len() {
        return None;
    }
    let label_text = block_label_text_for_block(block)?;
    let block_rect = block.get_bounding_client_rect();
    let label_rect = label_text.get_bounding_client_rect();
    let reference_bottoms = reference_bottoms_for_block(block, &label_rect, block_rect.top())?;
    let existing_growth = row_growths[row..=bottom_row].iter().sum::<f64>();
    let containment_deficit = reference_containment_deficit(
        reference_bottoms.stack_bottom,
        block_rect.height(),
        existing_growth,
    );
    let label_deficit = reference_bottoms
        .overlapping_label_bottom
        .map(|reference_bottom| {
            reference_clearance_deficit(
                reference_bottom,
                label_rect.top() - block_rect.top(),
                existing_growth,
            )
        })
        .unwrap_or(0.0);
    let deficit = containment_deficit.max(label_deficit);
    if deficit > 0.0 {
        Some((bottom_row, deficit))
    } else {
        None
    }
}

#[cfg(any(target_arch = "wasm32", feature = "desktop"))]
#[derive(Debug, Clone, Copy, PartialEq)]
#[invariant(true)]
pub(super) struct ReferenceBottoms {
    pub(super) stack_bottom: f64,
    pub(super) overlapping_label_bottom: Option<f64>,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[invariant(true)]
pub(super) struct BlockReferenceFitMetrics {
    pub(super) block_id: String,
    pub(super) current_width: f64,
    pub(super) block_left: f64,
    pub(super) label_left: f64,
    pub(super) label_top: f64,
    pub(super) label_width: f64,
    pub(super) reference_right: Option<f64>,
    pub(super) reference_bottom: Option<f64>,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[derive(Debug, Clone, PartialEq, Serialize)]
#[invariant(true)]
pub(super) struct BlockReferenceFitUpdate {
    pub(super) block_id: String,
    pub(super) fit_width: f64,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[invariant(true)]
pub(super) struct BlockReferenceHeightLayoutMetrics {
    pub(super) row_heights: Vec<f64>,
    pub(super) blocks: Vec<BlockReferenceHeightMetrics>,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[invariant(true)]
pub(super) struct BlockReferenceHeightMetrics {
    pub(super) block_id: String,
    pub(super) row: usize,
    pub(super) row_span: usize,
    pub(super) block_top: f64,
    pub(super) block_height: f64,
    pub(super) label_top: f64,
    pub(super) label_left: f64,
    pub(super) label_right: f64,
    pub(super) reference_target_rect: Option<ReferenceRect>,
    pub(super) reference_line_rects: Vec<ReferenceRect>,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[derive(Debug, Clone, PartialEq, Serialize)]
#[invariant(true)]
pub(super) struct BlockReferenceHeightUpdates {
    pub(super) row_heights: Vec<f64>,
    pub(super) row_growths: Vec<f64>,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn block_reference_fit_updates(
    metrics: Vec<BlockReferenceFitMetrics>,
) -> Vec<BlockReferenceFitUpdate> {
    metrics
        .into_iter()
        .filter_map(|metric| {
            block_reference_fit_width_from_metrics(&metric).map(|fit_width| {
                BlockReferenceFitUpdate {
                    block_id: metric.block_id,
                    fit_width,
                }
            })
        })
        .collect()
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(ret.is_none_or(|width| width.is_finite() && width > metric.current_width))]
pub(super) fn block_reference_fit_width_from_metrics(
    metric: &BlockReferenceFitMetrics,
) -> Option<f64> {
    let reference_right = metric.reference_right?;
    let reference_bottom = metric.reference_bottom?;
    let reference_right_in_block = reference_right - metric.block_left;
    if reference_right_in_block <= 0.0 {
        return None;
    }
    let reference_fit_width = reference_right_in_block + BLOCK_REFERENCE_LABEL_GAP_PX;
    let overlap_fit_width = if reference_bottom > metric.label_top {
        let desired_text_left = reference_right + BLOCK_REFERENCE_LABEL_GAP_PX;
        if desired_text_left > metric.label_left {
            (reference_right_in_block + BLOCK_REFERENCE_LABEL_GAP_PX) * 2.0 + metric.label_width
        } else {
            0.0
        }
    } else {
        0.0
    };
    let fit_width = metric
        .current_width
        .max(reference_fit_width)
        .max(overlap_fit_width);
    (fit_width.is_finite() && fit_width > metric.current_width).then_some(fit_width)
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(ret.len() == metrics.row_heights.len())]
#[ensures(ret.iter().all(|growth| growth.is_finite() && *growth >= 0.0))]
pub(super) fn block_reference_row_growths(metrics: &BlockReferenceHeightLayoutMetrics) -> Vec<f64> {
    let mut row_growths = vec![0.0; metrics.row_heights.len()];
    let mut indexed_blocks = metrics
        .blocks
        .iter()
        .filter_map(|block| {
            let bottom_row = block.row + block.row_span.saturating_sub(1);
            Some((bottom_row, block.row, block.row_span, block))
        })
        .collect::<Vec<_>>();
    indexed_blocks.sort_by_key(|(bottom_row, row, _, _)| (*bottom_row, *row));
    for (_, _, _, block) in indexed_blocks {
        if let Some((bottom_row, deficit)) =
            block_reference_height_growth_from_metrics(block, &row_growths)
            && bottom_row < row_growths.len()
        {
            row_growths[bottom_row] += deficit;
        }
    }
    row_growths
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn block_reference_height_growth_from_metrics(
    block: &BlockReferenceHeightMetrics,
    row_growths: &[f64],
) -> Option<(usize, f64)> {
    let bottom_row = block.row + block.row_span.saturating_sub(1);
    if bottom_row >= row_growths.len() {
        return None;
    }
    let reference_bottoms = reference_bottoms_for_block_metrics(block)?;
    let existing_growth = row_growths[block.row..=bottom_row].iter().sum::<f64>();
    let containment_deficit = reference_containment_deficit(
        reference_bottoms.stack_bottom,
        block.block_height,
        existing_growth,
    );
    let label_deficit = reference_bottoms
        .overlapping_label_bottom
        .map(|reference_bottom| {
            reference_clearance_deficit(
                reference_bottom,
                block.label_top - block.block_top,
                existing_growth,
            )
        })
        .unwrap_or(0.0);
    let deficit = containment_deficit.max(label_deficit);
    (deficit > 0.0).then_some((bottom_row, deficit))
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn reference_bottoms_for_block_metrics(
    block: &BlockReferenceHeightMetrics,
) -> Option<ReferenceBottoms> {
    if block.reference_line_rects.is_empty() {
        return block
            .reference_target_rect
            .map(|rect| reference_bottoms_for_rect(rect, block));
    }
    let mut stack_bottom = None;
    let mut overlapping_label_bottom = None;
    for rect in &block.reference_line_rects {
        let line_bottom = rect.bottom - block.block_top;
        stack_bottom = Some(stack_bottom.unwrap_or(f64::NEG_INFINITY).max(line_bottom));
        if horizontal_ranges_overlap(rect.left, rect.right, block.label_left, block.label_right) {
            overlapping_label_bottom = Some(
                overlapping_label_bottom
                    .unwrap_or(f64::NEG_INFINITY)
                    .max(line_bottom),
            );
        }
    }
    stack_bottom.map(|stack_bottom| ReferenceBottoms {
        stack_bottom,
        overlapping_label_bottom,
    })
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn reference_bottoms_for_rect(
    rect: ReferenceRect,
    block: &BlockReferenceHeightMetrics,
) -> ReferenceBottoms {
    let stack_bottom = rect.bottom - block.block_top;
    let overlapping_label_bottom =
        horizontal_ranges_overlap(rect.left, rect.right, block.label_left, block.label_right)
            .then_some(stack_bottom);
    ReferenceBottoms {
        stack_bottom,
        overlapping_label_bottom,
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn reference_bottoms_for_block(
    block: &web_sys::Element,
    label_rect: &web_sys::DomRect,
    block_top: f64,
) -> Option<ReferenceBottoms> {
    let reference_target = block_reference_target_for_block(block)?;
    let Ok(line_nodes) = reference_target.query_selector_all(".ref-line") else {
        return reference_bottoms_for_element(&reference_target, label_rect, block_top);
    };
    if line_nodes.length() == 0 {
        return reference_bottoms_for_element(&reference_target, label_rect, block_top);
    }
    let mut stack_bottom = None;
    let mut overlapping_label_bottom = None;
    for index in 0..line_nodes.length() {
        let Some(node) = line_nodes.item(index) else {
            continue;
        };
        let Ok(element) = node.dyn_into::<web_sys::Element>() else {
            continue;
        };
        let rect = element.get_bounding_client_rect();
        let line_bottom = rect.bottom() - block_top;
        stack_bottom = Some(stack_bottom.unwrap_or(f64::NEG_INFINITY).max(line_bottom));
        if horizontal_ranges_overlap(
            rect.left(),
            rect.right(),
            label_rect.left(),
            label_rect.right(),
        ) {
            overlapping_label_bottom = Some(
                overlapping_label_bottom
                    .unwrap_or(f64::NEG_INFINITY)
                    .max(line_bottom),
            );
        }
    }
    stack_bottom.map(|stack_bottom| ReferenceBottoms {
        stack_bottom,
        overlapping_label_bottom,
    })
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn reference_bottoms_for_element(
    element: &web_sys::Element,
    label_rect: &web_sys::DomRect,
    block_top: f64,
) -> Option<ReferenceBottoms> {
    let rect = element.get_bounding_client_rect();
    let stack_bottom = rect.bottom() - block_top;
    let overlapping_label_bottom = horizontal_ranges_overlap(
        rect.left(),
        rect.right(),
        label_rect.left(),
        label_rect.right(),
    )
    .then_some(stack_bottom);
    Some(ReferenceBottoms {
        stack_bottom,
        overlapping_label_bottom,
    })
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn apply_block_reference_height_sizers(
    document: &web_sys::Document,
    row_heights: &[f64],
    row_growths: &[f64],
) {
    let Ok(nodes) = document.query_selector_all(".parse-page .block-row-height-sizer") else {
        return;
    };
    for index in 0..nodes.length() {
        let Some(node) = nodes.item(index) else {
            continue;
        };
        let Ok(element) = node.dyn_into::<web_sys::Element>() else {
            continue;
        };
        let Some(row) = element_usize_attr(&element, "data-block-row") else {
            continue;
        };
        let Some(growth) = row_growths.get(row).copied() else {
            continue;
        };
        if growth <= 0.0 {
            continue;
        }
        let Some(base_height) = row_heights.get(row).copied() else {
            continue;
        };
        let Some(html) = element.dyn_ref::<web_sys::HtmlElement>() else {
            continue;
        };
        let target_height = base_height + growth;
        let value = format!("{target_height:.2}px");
        let style = html.style();
        let _ = style.set_property("height", &value);
        let _ = style.set_property("min-height", &value);
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn adjust_block_reference_fit_width(block: &web_sys::Element) {
    let Some(block_html) = block.dyn_ref::<web_sys::HtmlElement>() else {
        return;
    };
    let Some(label_text) = block_label_text_for_block(block) else {
        return;
    };
    let Some(reference_target) = block_reference_target_for_block(block) else {
        return;
    };
    let Ok(reference_nodes) = reference_target.query_selector_all(".ref-var, .ref-var *") else {
        return;
    };
    let text_rect = label_text.get_bounding_client_rect();
    let block_rect = block.get_bounding_client_rect();
    let mut reference_right = f64::NEG_INFINITY;
    let mut reference_bottom = f64::NEG_INFINITY;
    for index in 0..reference_nodes.length() {
        let Some(node) = reference_nodes.item(index) else {
            continue;
        };
        let Ok(element) = node.dyn_into::<web_sys::Element>() else {
            continue;
        };
        let rect = element.get_bounding_client_rect();
        reference_right = reference_right.max(rect.right());
        reference_bottom = reference_bottom.max(rect.bottom());
    }
    if !reference_right.is_finite() || !reference_bottom.is_finite() {
        return;
    }
    let reference_right_in_block = reference_right - block_rect.left();
    if reference_right_in_block <= 0.0 {
        return;
    }
    let reference_fit_width = reference_right_in_block + BLOCK_REFERENCE_LABEL_GAP_PX;
    let overlap_fit_width = if reference_bottom > text_rect.top() {
        let desired_text_left = reference_right + BLOCK_REFERENCE_LABEL_GAP_PX;
        if desired_text_left > text_rect.left() {
            (reference_right_in_block + BLOCK_REFERENCE_LABEL_GAP_PX) * 2.0 + text_rect.width()
        } else {
            0.0
        }
    } else {
        0.0
    };
    let current_width = block_rect.width();
    let fit_width = current_width
        .max(reference_fit_width)
        .max(overlap_fit_width);
    if !fit_width.is_finite() || fit_width <= current_width {
        return;
    }
    let _ = block_html
        .style()
        .set_property("--block-reference-fit-width", &format!("{fit_width:.2}px"));
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn block_label_text_for_block(block: &web_sys::Element) -> Option<web_sys::Element> {
    block.query_selector(".block-label-text").ok().flatten()
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn block_reference_target_for_block(
    block: &web_sys::Element,
) -> Option<web_sys::Element> {
    block.query_selector(".block-ref-target").ok().flatten()
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn reposition_active_dictionary_tooltip() {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Ok(targets) = document.query_selector_all(
        ".dictionary-tooltip-host:hover, .dictionary-tooltip-host:focus-within, .reference-tooltip-host.is-open, .bracket-dictionary-tooltip-external > .rich-dictionary-tooltip[data-dictionary-tooltip-active='true']",
    ) else {
        return;
    };
    for index in 0..targets.length() {
        let Some(target) = targets
            .item(index)
            .and_then(|node| node.dyn_into::<web_sys::Element>().ok())
        else {
            continue;
        };
        let Some(host) = dictionary_tooltip_host_for_target(&target) else {
            continue;
        };
        if dictionary_tooltip_element_for_host(&host)
            .is_some_and(|tooltip| tooltip.has_attribute("data-jbotci-position-ready"))
        {
            position_dictionary_tooltip(&host);
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn position_dictionary_tooltip_from_event(event: &web_sys::Event) {
    // While a mouse button is down, the user drags a text selection. A card
    // that opened under the pointer would enter the selection and the copied
    // text.
    if event.type_() == "mouseover"
        && event
            .dyn_ref::<web_sys::MouseEvent>()
            .is_some_and(|event| event.buttons() != 0)
    {
        return;
    }
    if event.type_() == "focusin" && RESTORING_TOOLTIP_FOCUS.get() {
        return;
    }
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    if !topbar_styles_ready(&document) {
        return;
    }
    let Some(target) = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
    else {
        return;
    };
    let Some(host) = dictionary_tooltip_host_for_target(&target) else {
        return;
    };
    activate_dictionary_tooltip_host(&host);
    position_dictionary_tooltip(&host);
}

/// Elements that take keyboard focus in the default Tab order.
#[cfg(target_arch = "wasm32")]
const FOCUSABLE_SELECTOR: &str = "a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex='-1'])";

#[cfg(target_arch = "wasm32")]
thread_local! {
    /// True while `hide_dictionary_tooltip_immediately` moves focus back to a
    /// word. That focus change must not open the word's card again.
    static RESTORING_TOOLTIP_FOCUS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The element of a host that takes focus for its word: the host itself or
/// its first focusable element outside the card.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|trigger| !tooltip.contains(Some(trigger.as_ref()))))]
fn dictionary_tooltip_trigger(
    host: &web_sys::Element,
    tooltip: &web_sys::HtmlElement,
) -> Option<web_sys::HtmlElement> {
    if host.matches(FOCUSABLE_SELECTOR).unwrap_or(false) {
        return host.clone().dyn_into::<web_sys::HtmlElement>().ok();
    }
    let candidates = host.query_selector_all(FOCUSABLE_SELECTOR).ok()?;
    (0..candidates.length())
        .filter_map(|index| candidates.item(index))
        .find(|candidate| !tooltip.contains(Some(candidate)))
        .and_then(|node| node.dyn_into::<web_sys::HtmlElement>().ok())
}

/// The elements of a card that Tab reaches: its focusable elements, or the
/// card itself when its content overflows and it has none. A card that
/// scrolls must be a focus target, because otherwise the keyboard cannot
/// scroll it to its clipped content. A card that fits and has no focusable
/// element gets no Tab stop.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret.iter().all(|element| tooltip.contains(Some(element.as_ref()))))]
fn dictionary_tooltip_focus_targets(tooltip: &web_sys::HtmlElement) -> Vec<web_sys::HtmlElement> {
    let inside: Vec<web_sys::HtmlElement> = tooltip
        .query_selector_all(FOCUSABLE_SELECTOR)
        .map(|list| {
            (0..list.length())
                .filter_map(|index| list.item(index))
                .filter_map(|node| node.dyn_into::<web_sys::HtmlElement>().ok())
                .collect()
        })
        .unwrap_or_default();
    if !inside.is_empty() {
        return inside;
    }
    let overflows = tooltip.scroll_height() > tooltip.client_height()
        || tooltip.scroll_width() > tooltip.client_width();
    if overflows {
        vec![tooltip.clone()]
    } else {
        Vec::new()
    }
}

/// The words of a text output and their external cards are in separate
/// regions, so the document order of Tab does not lead from a word into its
/// card. Tab on a word with an open card moves into the card. Tab on the last
/// focus target of the card moves to the next focusable element of the output
/// after the word, and Shift+Tab on the first one moves back to the word. An
/// inline card is inside its word, so the document order already works for
/// its focusable elements. It needs the routing only when the card itself is
/// the focus target, because the card is not in the Tab order. Other keys and
/// other positions keep the default order.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn move_focus_between_word_and_card(event: &web_sys::Event) {
    let Some(key_event) = event.dyn_ref::<web_sys::KeyboardEvent>() else {
        return;
    };
    if key_event.key() != "Tab"
        || key_event.alt_key()
        || key_event.ctrl_key()
        || key_event.meta_key()
    {
        return;
    }
    let Some(target) = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
    else {
        return;
    };
    let Some(host) = dictionary_tooltip_host_for_target(&target) else {
        return;
    };
    // The click-opened reference card is a dialog in the Tab order.
    if host.matches(".reference-tooltip-host").unwrap_or(false) {
        return;
    }
    let Some(tooltip) = dictionary_tooltip_element_for_host(&host) else {
        return;
    };
    let target_node: &web_sys::Node = target.as_ref();
    let on_word = host.contains(Some(target_node)) && !tooltip.contains(Some(target_node));
    // From the word, Tab enters only a card that shows. Focus inside a card
    // means that the card shows, so routing out of it never waits for a
    // placement.
    if on_word
        && (tooltip
            .get_attribute("data-dictionary-tooltip-active")
            .as_deref()
            != Some("true")
            || !tooltip.has_attribute("data-jbotci-position-ready"))
    {
        return;
    }
    let in_card = dictionary_tooltip_focus_targets(&tooltip);
    let (Some(first), Some(last)) = (in_card.first(), in_card.last()) else {
        return;
    };
    let external = host.has_attribute("data-dictionary-tooltip-target");
    let card_is_target = first.is_same_node(Some(tooltip.as_ref()));
    if !external && !card_is_target {
        return;
    }
    let next = if on_word {
        (!key_event.shift_key()).then(|| first.clone())
    } else if key_event.shift_key() {
        if target_node.is_same_node(Some(first.as_ref())) {
            dictionary_tooltip_trigger(&host, &tooltip)
        } else {
            None
        }
    } else if external && target_node.is_same_node(Some(last.as_ref())) {
        next_focusable_in_scope_after(&host)
    } else {
        None
    };
    if let Some(next) = next {
        event.prevent_default();
        // The card takes focus only through this routing, so it stays out of
        // the Tab order.
        if card_is_target && next.is_same_node(Some(tooltip.as_ref())) {
            let _ = tooltip.set_attribute("tabindex", "-1");
        }
        let _ = next.focus();
    }
}

/// The first focusable element of the host's output scope that follows the
/// host in document order and is not inside it.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
fn next_focusable_in_scope_after(host: &web_sys::Element) -> Option<web_sys::HtmlElement> {
    let scope = host
        .closest("[data-dictionary-tooltip-scope]")
        .ok()
        .flatten()?;
    let candidates = scope.query_selector_all(FOCUSABLE_SELECTOR).ok()?;
    (0..candidates.length())
        .filter_map(|index| candidates.item(index))
        .find(|candidate| {
            !host.contains(Some(candidate))
                && host.compare_document_position(candidate)
                    & web_sys::Node::DOCUMENT_POSITION_FOLLOWING
                    != 0
        })
        .and_then(|node| node.dyn_into::<web_sys::HtmlElement>().ok())
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn deactivate_dictionary_tooltip_from_event(event: &web_sys::Event) {
    let Some(target) = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
    else {
        return;
    };
    let Some(host) = dictionary_tooltip_host_for_target(&target) else {
        return;
    };
    if host
        .get_attribute("data-dictionary-tooltip-target")
        .is_none()
    {
        return;
    }
    let Some(tooltip) = dictionary_tooltip_element_for_host(&host) else {
        return;
    };
    let related_target = if event.type_() == "focusout" {
        event
            .dyn_ref::<web_sys::FocusEvent>()
            .and_then(|event| event.related_target())
    } else {
        event
            .dyn_ref::<web_sys::MouseEvent>()
            .and_then(|event| event.related_target())
    };
    let stays_active = related_target
        .and_then(|target| target.dyn_into::<web_sys::Node>().ok())
        .is_some_and(|target| host.contains(Some(&target)) || tooltip.contains(Some(&target)));
    // The card stays open while focus or hover stays on the word or the card.
    // A leaving event closes it only when the other kind of engagement is
    // also gone. Another card that opens closes it through
    // `activate_dictionary_tooltip_host`.
    let remaining = if event.type_() == "focusout" {
        ":hover"
    } else {
        ":focus-within"
    };
    let still_engaged =
        host.matches(remaining).unwrap_or(false) || tooltip.matches(remaining).unwrap_or(false);
    if !stays_active && !still_engaged {
        let _ = tooltip.remove_attribute("data-dictionary-tooltip-active");
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn activate_dictionary_tooltip_host(active_host: &web_sys::Element) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Ok(hosts) =
        document.query_selector_all(".dictionary-tooltip-host, .reference-tooltip-host")
    else {
        return;
    };
    for index in 0..hosts.length() {
        let Some(node) = hosts.item(index) else {
            continue;
        };
        let Ok(host) = node.dyn_into::<web_sys::Element>() else {
            continue;
        };
        if js_sys::Object::is(host.as_ref(), active_host.as_ref()) {
            clear_dictionary_tooltip_immediate_hide(&host);
        } else {
            hide_dictionary_tooltip_immediately(&host);
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn hide_dictionary_tooltip_immediately(host: &web_sys::Element) {
    let Some(tooltip) = dictionary_tooltip_element_for_host(host) else {
        return;
    };
    if tooltip
        .closest("[data-reference-tooltip-mode='label-click']")
        .ok()
        .flatten()
        .is_some()
    {
        return;
    }
    // A hidden element cannot keep focus, so the browser would move focus to
    // the body and Tab would leave the output order. Focus goes back to the
    // card's word first, and that focus change does not open the card again.
    let active_element = host
        .owner_document()
        .and_then(|document| document.active_element());
    if let Some(active_element) = active_element
        && tooltip.contains(Some(active_element.as_ref()))
        && let Some(trigger) = dictionary_tooltip_trigger(host, &tooltip)
    {
        RESTORING_TOOLTIP_FOCUS.set(true);
        let options = web_sys::FocusOptions::new();
        options.set_prevent_scroll(true);
        let _ = trigger.focus_with_options(&options);
        RESTORING_TOOLTIP_FOCUS.set(false);
    }
    let style = tooltip.style();
    let _ = tooltip.remove_attribute("data-dictionary-tooltip-active");
    let _ = tooltip.remove_attribute("data-jbotci-position-ready");
    let _ = style.set_property("visibility", "hidden");
    let _ = style.set_property("pointer-events", "none");
    let _ = style.set_property("transition", "none");
    let _ = style.remove_property("transform");
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn clear_dictionary_tooltip_immediate_hide(host: &web_sys::Element) {
    let Some(tooltip) = dictionary_tooltip_element_for_host(host) else {
        return;
    };
    // A card that is already open and placed stays ready while it is placed
    // again, so Tab keeps working. The shared click-opened reference card
    // changes its anchor, so it always waits for a new placement.
    let keep_ready = tooltip
        .get_attribute("data-dictionary-tooltip-active")
        .as_deref()
        == Some("true")
        && tooltip.has_attribute("data-jbotci-position-ready")
        && tooltip
            .closest("[data-reference-tooltip-mode='label-click']")
            .ok()
            .flatten()
            .is_none();
    let style = tooltip.style();
    let _ = tooltip.set_attribute("data-dictionary-tooltip-active", "true");
    if !keep_ready {
        let _ = tooltip.remove_attribute("data-jbotci-position-ready");
    }
    let _ = style.remove_property("visibility");
    let _ = style.remove_property("pointer-events");
    let _ = style.remove_property("transform");
    let _ = style.remove_property("transition");
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn dictionary_tooltip_element_for_host(
    host: &web_sys::Element,
) -> Option<web_sys::HtmlElement> {
    if host.matches(".reference-tooltip-host").unwrap_or(false) {
        return host
            .has_attribute("data-reference-tooltip-anchor")
            .then(|| {
                host.owner_document()?
                    .get_element_by_id("reference-tooltip-overlay")
            })
            .flatten()
            .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok());
    }
    if let Some(target) = host.get_attribute("data-dictionary-tooltip-target") {
        return host
            .owner_document()?
            .get_element_by_id(&target)?
            .query_selector(".rich-dictionary-tooltip")
            .ok()
            .flatten()
            .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok());
    }
    host.query_selector(".rich-dictionary-tooltip")
        .ok()
        .flatten()
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
fn dictionary_tooltip_host_for_target(target: &web_sys::Element) -> Option<web_sys::Element> {
    if let Ok(Some(host)) = target.closest(".dictionary-tooltip-host, .reference-tooltip-host") {
        return Some(host);
    }
    let external = target
        .closest(".bracket-dictionary-tooltip-external")
        .ok()
        .flatten()?;
    let id = external.id();
    let document = external.owner_document()?;
    let hosts = document
        .query_selector_all("[data-dictionary-tooltip-target]")
        .ok()?;
    for index in 0..hosts.length() {
        if let Some(host) = hosts
            .item(index)
            .and_then(|node| node.dyn_into::<web_sys::Element>().ok())
            && host
                .get_attribute("data-dictionary-tooltip-target")
                .as_deref()
                == Some(id.as_str())
        {
            return Some(host);
        }
    }
    None
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn position_dictionary_tooltip(host: &web_sys::Element) {
    let Some(tooltip_html) = dictionary_tooltip_element_for_host(host) else {
        return;
    };
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let _ = tooltip_html.remove_attribute("data-jbotci-position-ready");
    let host_rect = host.get_bounding_client_rect();
    let viewport_width = window
        .inner_width()
        .ok()
        .and_then(|width| width.as_f64())
        .unwrap_or(1.0);
    let viewport_height = window
        .inner_height()
        .ok()
        .and_then(|height| height.as_f64())
        .unwrap_or(1.0);
    let viewport = platform::Viewport {
        top: dictionary_tooltip_visible_top(&document),
        width: viewport_width,
        height: viewport_height,
    };
    let reference_stack = tooltip_html
        .matches(".rich-reference-tooltip-stack")
        .unwrap_or(false);
    // Every card, a single card or a stack, gets the larger of the spaces
    // above and below its host as its height limit. The card content scrolls
    // when it needs more. A card within this limit fits on one side, so its
    // placement never covers the host word and takes its clicks.
    let height_limit = platform::tooltip_height_limit_for_host(
        platform::Rect {
            left: host_rect.left(),
            top: host_rect.top(),
            width: host_rect.width().max(0.0),
            height: host_rect.height().max(0.0),
        },
        viewport,
        DICTIONARY_TOOLTIP_VIEWPORT_MARGIN_PX,
        DICTIONARY_TOOLTIP_HOST_GAP_PX,
    );
    let style = tooltip_html.style();
    let _ = style.set_property(
        "--dictionary-tooltip-max-height",
        &format!("{}px", height_limit),
    );
    if reference_stack {
        let overflow = if tooltip_html.scroll_height() > tooltip_html.client_height()
            || tooltip_html.scroll_width() > tooltip_html.client_width()
        {
            "auto"
        } else {
            "visible"
        };
        let _ = style.set_property("overflow", overflow);
    }
    let tooltip_rect = tooltip_html.get_bounding_client_rect();
    let vertical_preference = if host
        .get_attribute("data-dictionary-tooltip-preference")
        .as_deref()
        == Some("below")
    {
        platform::TooltipVerticalPreference::Below
    } else {
        platform::TooltipVerticalPreference::Above
    };
    let position = platform::place_tooltip(
        platform::Rect {
            left: host_rect.left(),
            top: host_rect.top(),
            width: host_rect.width().max(0.0),
            height: host_rect.height().max(0.0),
        },
        platform::Size {
            width: tooltip_rect.width(),
            height: tooltip_rect.height(),
        },
        viewport,
        DICTIONARY_TOOLTIP_VIEWPORT_MARGIN_PX,
        DICTIONARY_TOOLTIP_HOST_GAP_PX,
        vertical_preference,
    );
    let _ = style.set_property(
        "--dictionary-tooltip-left",
        &format!("{:.2}px", position.left),
    );
    let _ = style.set_property(
        "--dictionary-tooltip-top",
        &format!("{:.2}px", position.top),
    );
    let _ = style.set_property("left", &format!("{:.2}px", position.left));
    let _ = style.set_property("top", &format!("{:.2}px", position.top));
    let _ = tooltip_html.set_attribute("data-jbotci-position-ready", "true");
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret >= 0.0)]
pub(super) fn dictionary_tooltip_visible_top(document: &web_sys::Document) -> f64 {
    let topbar_bottom = document
        .query_selector(".app-topbar")
        .ok()
        .flatten()
        .map(|element| element.get_bounding_client_rect().bottom())
        .unwrap_or(0.0);
    let app_scroll_top = document
        .query_selector("[data-app-scroll='main']")
        .ok()
        .flatten()
        .map(|element| element.get_bounding_client_rect().top())
        .unwrap_or(0.0);
    topbar_bottom.max(app_scroll_top).max(0.0)
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[invariant(true)]
pub(super) struct DesktopTooltipMeasure {
    pub(super) id: String,
    /// The bridge's number for this measurement. The placement echoes it, so
    /// the bridge can discard a reply that a later measurement replaced.
    pub(super) request: u64,
    pub(super) host_rect: ReferenceRect,
    pub(super) tooltip_size: platform::Size,
    pub(super) viewport: platform::Viewport,
    pub(super) vertical_preference: platform::TooltipVerticalPreference,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[derive(Debug, Clone, PartialEq, Serialize)]
#[invariant(true)]
pub(super) struct DesktopTooltipPlacement {
    pub(super) id: String,
    pub(super) request: u64,
    pub(super) left: f64,
    pub(super) top: f64,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
fn mount_desktop_tooltip_bridge(slot: DesktopBridgeSlot, mount: DesktopMountId) {
    let handler = format!(
        "({{ root, listen, frame, send }}) => {{ const tooltipViewportMargin = {}; const tooltipHostGap = {}; {} }}",
        DICTIONARY_TOOLTIP_VIEWPORT_MARGIN_PX,
        DICTIONARY_TOOLTIP_HOST_GAP_PX,
        include_str!("desktop/tooltip.js"),
    );
    mount_bridge(
        slot,
        "shell-tooltip",
        mount,
        &handler,
        |measure: DesktopTooltipMeasure, eval| {
            let position = platform::place_tooltip(
                platform_rect_from_reference_rect(measure.host_rect),
                measure.tooltip_size,
                measure.viewport,
                DICTIONARY_TOOLTIP_VIEWPORT_MARGIN_PX,
                DICTIONARY_TOOLTIP_HOST_GAP_PX,
                measure.vertical_preference,
            );
            if let Err(error) =
                eval.send(DesktopBridgeCommand::Placement(DesktopTooltipPlacement {
                    id: measure.id,
                    request: measure.request,
                    left: position.left,
                    top: position.top,
                }))
            {
                eprintln!("Desktop tooltip placement: {error}");
            }
        },
    );
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn sync_document_head(meta: &PageMeta) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let head_model = build_page_head(meta);
    if let Ok(nodes) = document.query_selector_all(&format!("[{PAGE_HEAD_MARK_ATTRIBUTE}]")) {
        for index in 0..nodes.length() {
            if let Some(node) = nodes.item(index)
                && let Some(parent) = node.parent_node()
            {
                let _ = parent.remove_child(&node);
            }
        }
    }
    let Ok(Some(head)) = document.query_selector("head") else {
        return;
    };
    let canonical_url = absolute_href_for_client(&head_model.canonical_url);
    let manifest_href = absolute_href_for_client(&head_model.manifest_href);
    let icon_href = absolute_href_for_client(&head_model.icon_href);
    let apple_touch_icon_href = absolute_href_for_client(&head_model.apple_touch_icon_href);
    append_meta_name(&document, &head, "application-name", "jbotci");
    append_meta_name(&document, &head, "apple-mobile-web-app-capable", "yes");
    append_meta_name(&document, &head, "apple-mobile-web-app-title", "jbotci");
    append_meta_name(&document, &head, "mobile-web-app-capable", "yes");
    append_meta_name_with_extra(
        &document,
        &head,
        "theme-color",
        &head_model.light_theme_color,
        &[("media", "(prefers-color-scheme: light)")],
    );
    append_meta_name_with_extra(
        &document,
        &head,
        "theme-color",
        &head_model.dark_theme_color,
        &[("media", "(prefers-color-scheme: dark)")],
    );
    append_link(&document, &head, "manifest", &manifest_href);
    append_link(&document, &head, "icon", &icon_href);
    append_link(&document, &head, "shortcut icon", &icon_href);
    append_link(&document, &head, "apple-touch-icon", &apple_touch_icon_href);
    append_meta_name(&document, &head, "description", &head_model.description);
    append_link(&document, &head, "canonical", &canonical_url);
    append_meta_property(&document, &head, "og:title", &head_model.title);
    append_meta_property(&document, &head, "og:description", &head_model.description);
    append_meta_property(&document, &head, "og:type", "website");
    append_meta_property(&document, &head, "og:url", &canonical_url);
    append_meta_name(&document, &head, "twitter:title", &head_model.title);
    append_meta_name(
        &document,
        &head,
        "twitter:description",
        &head_model.description,
    );
    append_meta_name(&document, &head, "twitter:card", &head_model.twitter_card);
    if let Some(image) = &head_model.image {
        let image_url = absolute_href_for_client(&image.href);
        append_meta_property(&document, &head, "og:image", &image_url);
        append_meta_name(&document, &head, "twitter:image", &image_url);
        append_meta_property(&document, &head, "og:image:width", &image.width.to_string());
        append_meta_property(
            &document,
            &head,
            "og:image:height",
            &image.height.to_string(),
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn sync_document_head(meta: &PageMeta) {
    let _ = meta;
}

/// The absolute canonical URL in the metadata of the document head. The
/// server and `sync_document_head` both write that metadata. The server writes
/// a URL without an origin if the request names no host.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn document_head_canonical_url() -> Option<String> {
    web_sys::window()?
        .document()?
        .query_selector(&format!(
            "link[{PAGE_HEAD_MARK_ATTRIBUTE}][rel='canonical']"
        ))
        .ok()??
        .get_attribute("href")
        .map(|href| absolute_href_for_client(&href))
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(ret.is_none())]
pub(super) fn document_head_canonical_url() -> Option<String> {
    None
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn append_meta_name(
    document: &web_sys::Document,
    head: &web_sys::Element,
    name: &str,
    content: &str,
) {
    append_meta_name_with_extra(document, head, name, content, &[]);
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn append_meta_name_with_extra(
    document: &web_sys::Document,
    head: &web_sys::Element,
    name: &str,
    content: &str,
    extra: &[(&str, &str)],
) {
    if let Ok(element) = document.create_element("meta") {
        let _ = element.set_attribute(PAGE_HEAD_MARK_ATTRIBUTE, "");
        let _ = element.set_attribute("name", name);
        let _ = element.set_attribute("content", content);
        for (key, value) in extra {
            let _ = element.set_attribute(key, value);
        }
        let _ = head.append_child(&element);
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn append_meta_property(
    document: &web_sys::Document,
    head: &web_sys::Element,
    property: &str,
    content: &str,
) {
    if let Ok(element) = document.create_element("meta") {
        let _ = element.set_attribute(PAGE_HEAD_MARK_ATTRIBUTE, "");
        let _ = element.set_attribute("property", property);
        let _ = element.set_attribute("content", content);
        let _ = head.append_child(&element);
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn append_link(
    document: &web_sys::Document,
    head: &web_sys::Element,
    rel: &str,
    href: &str,
) {
    if let Ok(element) = document.create_element("link") {
        let _ = element.set_attribute(PAGE_HEAD_MARK_ATTRIBUTE, "");
        let _ = element.set_attribute("rel", rel);
        let _ = element.set_attribute("href", href);
        let _ = head.append_child(&element);
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn absolute_href_for_client(href: &str) -> String {
    if href.starts_with('/') {
        if let Some(window) = web_sys::window()
            && let Ok(origin) = window.location().origin()
        {
            return format!("{}{}", origin.trim_end_matches('/'), href);
        }
    }
    href.to_owned()
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(ret == href)]
pub(super) fn absolute_href_for_client(href: &str) -> String {
    href.to_owned()
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret.starts_with('/'))]
pub(super) fn current_path() -> String {
    web_sys::window()
        .and_then(|window| window.location().pathname().ok())
        .filter(|path| path.starts_with('/'))
        .unwrap_or_else(|| "/vlacku".to_owned())
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(ret.starts_with('/'))]
pub(super) fn current_path() -> String {
    "/vlacku".to_owned()
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn set_brivla_toggle_indeterminate(indeterminate: bool) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Ok(Some(element)) = document.query_selector("input[data-brivla-toggle='1']") else {
        return;
    };
    if let Some(input) = element.dyn_ref::<web_sys::HtmlInputElement>() {
        input.set_indeterminate(indeterminate);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn set_brivla_toggle_indeterminate(_indeterminate: bool) {}

#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_vlacku_jvozba_pane_metrics_sync() {
    platform::schedule_layout_passes(0, VLACKU_JVOZBA_LAYOUT_FRAME_PASSES, || async {
        sync_vlacku_jvozba_pane_metrics_scheduled().await;
    });
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) async fn sync_vlacku_jvozba_pane_metrics_scheduled() {
    sync_vlacku_jvozba_pane_metrics();
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn sync_vlacku_jvozba_pane_metrics_scheduled() {
    sync_vlacku_jvozba_pane_metrics_desktop().await;
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn sync_vlacku_jvozba_pane_metrics_scheduled() {}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_vlacku_jvozba_pane_metrics_after_fonts_ready(document: &web_sys::Document) {
    platform::schedule_after_fonts_ready(document, || async {
        schedule_vlacku_jvozba_pane_metrics_sync();
    });
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn sync_vlacku_jvozba_pane_metrics() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let Ok(Some(pane)) = document.query_selector("[data-jvozba-pane='1']") else {
        return;
    };
    let Some(pane) = pane.dyn_ref::<web_sys::HtmlElement>() else {
        return;
    };
    let topbar_bottom = document
        .query_selector(".app-topbar")
        .ok()
        .flatten()
        .map(|element| element.get_bounding_client_rect().bottom())
        .unwrap_or(0.0);
    let form_bottom = document
        .query_selector(".vlacku-page .dictionary-form .dictionary-query-row")
        .ok()
        .flatten()
        .map(|element| element.get_bounding_client_rect().bottom());
    let anchor_top = document
        .query_selector("[data-jvozba-pane-anchor='1']")
        .ok()
        .flatten()
        .map(|element| element.get_bounding_client_rect().top());
    let viewport_height = window
        .inner_height()
        .ok()
        .and_then(|value| value.as_f64())
        .unwrap_or(720.0);
    let app_scroll_container = document
        .query_selector("[data-app-scroll='main']")
        .ok()
        .flatten()
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok());
    let app_scroll_top = app_scroll_container
        .as_ref()
        .map(|main| main.scroll_top().max(0))
        .unwrap_or(0);
    let app_scrollbar_gutter_width = app_scroll_container
        .as_ref()
        .map(|main| (main.offset_width() - main.client_width()).max(0))
        .unwrap_or(0);
    let fallback_top = form_bottom.unwrap_or(topbar_bottom).max(topbar_bottom) + 12.0;
    let layout = platform::compute_jvozba_pane_layout(
        anchor_top,
        app_scroll_top,
        fallback_top,
        topbar_bottom,
        viewport_height,
        app_scrollbar_gutter_width,
        VLACKU_JVOZBA_HEIGHT_SCALE,
    );
    let style = pane.style();
    let _ = style.set_property("--jvozba-pane-top", &format!("{}px", layout.top));
    let _ = style.set_property("--jvozba-pane-bottom", &format!("{}px", layout.bottom));
    let _ = style.set_property("--jvozba-pane-height", &format!("{}px", layout.height));
    let _ = style.set_property(
        "--app-scrollbar-gutter-width",
        &format!("{}px", layout.scrollbar_gutter_width),
    );
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[invariant(true)]
pub(super) struct JvozbaPaneMetrics {
    pub(super) topbar_bottom: f64,
    pub(super) form_bottom: Option<f64>,
    pub(super) anchor_top: Option<f64>,
    pub(super) viewport_height: f64,
    pub(super) app_scroll_top: i32,
    pub(super) app_scrollbar_gutter_width: i32,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(ret.top >= metrics.topbar_bottom)]
pub(super) fn jvozba_pane_layout_from_metrics(
    metrics: JvozbaPaneMetrics,
) -> platform::JvozbaPaneLayout {
    let fallback_top = metrics
        .form_bottom
        .unwrap_or(metrics.topbar_bottom)
        .max(metrics.topbar_bottom)
        + 12.0;
    platform::compute_jvozba_pane_layout(
        metrics.anchor_top,
        metrics.app_scroll_top,
        fallback_top,
        metrics.topbar_bottom,
        metrics.viewport_height,
        metrics.app_scrollbar_gutter_width,
        VLACKU_JVOZBA_HEIGHT_SCALE,
    )
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn sync_vlacku_jvozba_pane_metrics_desktop() {
    let Some(metrics) = measure_vlacku_jvozba_pane_metrics_desktop().await else {
        return;
    };
    let layout = jvozba_pane_layout_from_metrics(metrics);
    apply_vlacku_jvozba_pane_layout_desktop(layout).await;
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn measure_vlacku_jvozba_pane_metrics_desktop() -> Option<JvozbaPaneMetrics> {
    eval_in_app_shell(
        r#"
        if (!jbotciShell.querySelector("[data-jvozba-pane='1']")) {
            return null;
        }
        const rectBottom = (selector) => {
            const element = jbotciShell.querySelector(selector);
            return element ? element.getBoundingClientRect().bottom : null;
        };
        const rectTop = (selector) => {
            const element = jbotciShell.querySelector(selector);
            return element ? element.getBoundingClientRect().top : null;
        };
        const appScroll = jbotciShell.querySelector("[data-app-scroll='main']");
        return {
            topbar_bottom: rectBottom(".app-topbar") ?? 0,
            form_bottom: rectBottom(".vlacku-page .dictionary-form .dictionary-query-row"),
            anchor_top: rectTop("[data-jvozba-pane-anchor='1']"),
            viewport_height: Number(window.innerHeight || 720),
            app_scroll_top: appScroll ? Math.max(0, Number(appScroll.scrollTop || 0)) : 0,
            app_scrollbar_gutter_width: appScroll ? Math.max(0, Number(appScroll.offsetWidth || 0) - Number(appScroll.clientWidth || 0)) : 0,
        };
        "#,
    )
    .join()
    .await
    .ok()
    .flatten()
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn apply_vlacku_jvozba_pane_layout_desktop(layout: platform::JvozbaPaneLayout) {
    let Ok(layout_json) = serde_json::to_string(&layout) else {
        return;
    };
    let script = format!(
        r#"
        const layout = {layout_json};
        const pane = jbotciShell.querySelector("[data-jvozba-pane='1']");
        if (pane) {{
            pane.style.setProperty("--jvozba-pane-top", `${{Number(layout.top).toFixed(2)}}px`);
            pane.style.setProperty("--jvozba-pane-bottom", `${{Number(layout.bottom).toFixed(2)}}px`);
            pane.style.setProperty("--jvozba-pane-height", `${{Number(layout.height).toFixed(2)}}px`);
            pane.style.setProperty("--app-scrollbar-gutter-width", `${{Number(layout.scrollbar_gutter_width)}}px`);
        }}
        return null;
        "#
    );
    let _ = eval_in_app_shell(&script).await;
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn measure_vlacku_jvozba_item_height(index: usize) -> Option<usize> {
    let document = web_sys::window()?.document()?;
    let selector = format!("[data-jvozba-item-index='{index}']");
    let element = document.query_selector(&selector).ok().flatten()?;
    Some(element.get_bounding_client_rect().height().round().max(1.0) as usize)
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn measure_vlacku_jvozba_item_height(_index: usize) -> Option<usize> {
    None
}
