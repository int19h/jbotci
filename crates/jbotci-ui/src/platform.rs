use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;

#[cfg(target_arch = "wasm32")]
use super::browser_dom::{BrowserWait, wait_for_fonts};
#[allow(unused_imports)]
use bityzba::{contract_trait, ensures, invariant, requires};
use dioxus::prelude::spawn;
use serde::{Deserialize, Serialize};

pub type PlatformFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
pub struct PlatformServiceError {
    pub message: String,
}

impl PlatformServiceError {
    #[requires(!message.is_empty())]
    #[ensures(!ret.message.is_empty())]
    pub fn new(message: String) -> Self {
        Self { message }
    }

    #[requires(!service_name.is_empty())]
    #[ensures(ret.message.contains(service_name))]
    pub fn unsupported(service_name: &str) -> Self {
        Self {
            message: format!("{service_name} is not available on this platform yet"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(::Available => true)]
#[invariant(::Unavailable { .. } => true)]
pub enum PlatformAvailability {
    Available,
    Unavailable { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct EmbeddingStatus {
    pub availability: PlatformAvailability,
    pub model_key: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct EmbeddingSetupProgress {
    pub model_key: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct EmbeddingSearchRequest {
    pub corpus: String,
    pub query: String,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct EmbeddingSearchResponse {
    pub json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub enum ExportFormat {
    Svg,
    Png,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct ExportRequest {
    pub suggested_name: String,
    pub format: ExportFormat,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[invariant(true)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[invariant(true)]
pub struct Rect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    #[requires(true)]
    #[ensures(ret == self.left + self.width)]
    pub fn right(&self) -> f64 {
        self.left + self.width
    }

    #[requires(true)]
    #[ensures(ret == self.top + self.height)]
    pub fn bottom(&self) -> f64 {
        self.top + self.height
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[invariant(true)]
pub struct Viewport {
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TooltipVerticalPreference {
    Above,
    Below,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[invariant(true)]
pub struct TooltipPlacement {
    pub left: f64,
    pub top: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[invariant(true)]
pub struct JvozbaPaneLayout {
    pub top: f64,
    pub bottom: f64,
    pub height: f64,
    pub scrollbar_gutter_width: i32,
    pub topbar_bottom: f64,
}

#[contract_trait]
pub trait ComputeService {
    #[requires(!request_json.is_empty())]
    #[ensures(true)]
    fn compute_json<'a>(
        &'a self,
        request_json: &'a str,
    ) -> PlatformFuture<'a, Result<String, PlatformServiceError>>;
}

#[contract_trait]
pub trait EmbeddingService {
    #[requires(true)]
    #[ensures(true)]
    fn status<'a>(&'a self) -> PlatformFuture<'a, Result<EmbeddingStatus, PlatformServiceError>>;

    #[requires(!model_key.is_empty())]
    #[ensures(true)]
    fn setup<'a>(
        &'a self,
        model_key: &'a str,
    ) -> PlatformFuture<'a, Result<EmbeddingSetupProgress, PlatformServiceError>>;

    #[requires(true)]
    #[ensures(true)]
    fn remove<'a>(&'a self) -> PlatformFuture<'a, Result<(), PlatformServiceError>>;

    #[requires(!request.query.is_empty())]
    #[ensures(true)]
    fn search<'a>(
        &'a self,
        request: EmbeddingSearchRequest,
    ) -> PlatformFuture<'a, Result<EmbeddingSearchResponse, PlatformServiceError>>;
}

#[contract_trait]
pub trait SettingsStore {
    #[requires(!key.is_empty())]
    #[ensures(true)]
    fn get(&self, key: &str) -> Option<String>;

    #[requires(!key.is_empty())]
    #[ensures(true)]
    fn set(&self, key: &str, value: &str) -> Result<(), PlatformServiceError>;
}

#[contract_trait]
pub trait ClipboardService {
    #[requires(true)]
    #[ensures(true)]
    fn copy_text<'a>(
        &'a self,
        text: &'a str,
    ) -> PlatformFuture<'a, Result<(), PlatformServiceError>>;
}

#[contract_trait]
pub trait ExportService {
    #[requires(!request.suggested_name.is_empty())]
    #[ensures(true)]
    fn export<'a>(
        &'a self,
        request: ExportRequest,
    ) -> PlatformFuture<'a, Result<(), PlatformServiceError>>;
}

#[derive(Debug, Default)]
#[invariant(true)]
pub struct NativeComputeService;

#[cfg(not(target_arch = "wasm32"))]
#[contract_trait]
impl ComputeService for NativeComputeService {
    fn compute_json<'a>(
        &'a self,
        request_json: &'a str,
    ) -> PlatformFuture<'a, Result<String, PlatformServiceError>> {
        Box::pin(async move {
            jbotci_web_core::run_web_compute_request_json(request_json)
                .map_err(|error| PlatformServiceError::new(error.to_string()))
        })
    }
}

#[derive(Debug, Clone)]
#[invariant(true)]
pub struct UnsupportedEmbeddingService {
    reason: String,
}

impl UnsupportedEmbeddingService {
    #[requires(!reason.is_empty())]
    #[ensures(!ret.reason.is_empty())]
    pub fn new(reason: String) -> Self {
        Self { reason }
    }
}

#[contract_trait]
impl EmbeddingService for UnsupportedEmbeddingService {
    fn status<'a>(&'a self) -> PlatformFuture<'a, Result<EmbeddingStatus, PlatformServiceError>> {
        Box::pin(async move {
            Ok(EmbeddingStatus {
                availability: PlatformAvailability::Unavailable {
                    reason: self.reason.clone(),
                },
                model_key: String::new(),
                detail: self.reason.clone(),
            })
        })
    }

    fn setup<'a>(
        &'a self,
        _model_key: &'a str,
    ) -> PlatformFuture<'a, Result<EmbeddingSetupProgress, PlatformServiceError>> {
        Box::pin(async move { Err(PlatformServiceError::unsupported("embedding setup")) })
    }

    fn remove<'a>(&'a self) -> PlatformFuture<'a, Result<(), PlatformServiceError>> {
        Box::pin(async move { Err(PlatformServiceError::unsupported("embedding removal")) })
    }

    fn search<'a>(
        &'a self,
        _request: EmbeddingSearchRequest,
    ) -> PlatformFuture<'a, Result<EmbeddingSearchResponse, PlatformServiceError>> {
        Box::pin(async move { Err(PlatformServiceError::unsupported("semantic search")) })
    }
}

#[derive(Debug, Default)]
#[invariant(true)]
pub struct MemorySettingsStore {
    values: RefCell<HashMap<String, String>>,
}

#[contract_trait]
impl SettingsStore for MemorySettingsStore {
    fn get(&self, key: &str) -> Option<String> {
        self.values.borrow().get(key).cloned()
    }

    fn set(&self, key: &str, value: &str) -> Result<(), PlatformServiceError> {
        self.values
            .borrow_mut()
            .insert(key.to_owned(), value.to_owned());
        Ok(())
    }
}

#[derive(Debug, Default)]
#[invariant(true)]
pub struct UnsupportedClipboardService;

#[contract_trait]
impl ClipboardService for UnsupportedClipboardService {
    fn copy_text<'a>(
        &'a self,
        _text: &'a str,
    ) -> PlatformFuture<'a, Result<(), PlatformServiceError>> {
        Box::pin(async move { Err(PlatformServiceError::unsupported("clipboard")) })
    }
}

#[derive(Debug, Default)]
#[invariant(true)]
pub struct UnsupportedExportService;

#[contract_trait]
impl ExportService for UnsupportedExportService {
    fn export<'a>(
        &'a self,
        _request: ExportRequest,
    ) -> PlatformFuture<'a, Result<(), PlatformServiceError>> {
        Box::pin(async move { Err(PlatformServiceError::unsupported("export")) })
    }
}

#[requires(viewport.top.is_finite() && viewport.top >= 0.0)]
#[requires(viewport.height.is_finite() && viewport.height >= 0.0)]
#[requires(margin.is_finite())]
#[ensures(ret.is_finite() && ret >= 1.0)]
#[ensures(ret <= (viewport.height - viewport.top).max(1.0))]
pub fn tooltip_height_limit(viewport: Viewport, margin: f64) -> f64 {
    (viewport.height - viewport.top - 2.0 * margin.max(0.0)).max(1.0)
}

// Keep the source label outside the card so that it remains clickable.
#[requires(viewport.top.is_finite() && viewport.top >= 0.0)]
#[requires(viewport.height.is_finite() && viewport.height >= 0.0)]
#[requires(host.top.is_finite() && host.height.is_finite() && host.height >= 0.0)]
#[requires(margin.is_finite() && gap.is_finite())]
#[ensures(ret.is_finite() && ret >= 1.0)]
#[ensures(ret <= tooltip_height_limit(viewport, margin))]
pub fn tooltip_height_limit_for_host(host: Rect, viewport: Viewport, margin: f64, gap: f64) -> f64 {
    let limit = tooltip_height_limit(viewport, margin);
    let above = (host.top - gap.max(0.0) - viewport.top - margin.max(0.0)).clamp(0.0, limit);
    let below =
        (viewport.height - margin.max(0.0) - host.bottom() - gap.max(0.0)).clamp(0.0, limit);
    above.max(below).max(1.0)
}

#[requires(host.left.is_finite() && host.top.is_finite())]
#[requires(host.width.is_finite() && host.width >= 0.0)]
#[requires(host.height.is_finite() && host.height >= 0.0)]
#[requires(tooltip.width.is_finite() && tooltip.width >= 0.0)]
#[requires(tooltip.height.is_finite() && tooltip.height >= 0.0)]
#[requires(viewport.top.is_finite() && viewport.top >= 0.0)]
#[requires(viewport.width.is_finite() && viewport.width >= 0.0)]
#[requires(viewport.height.is_finite() && viewport.height >= 0.0)]
#[requires(margin.is_finite() && gap.is_finite())]
#[ensures(ret.left.is_finite() && ret.top.is_finite())]
#[ensures(ret.left >= margin.max(0.0))]
#[ensures(ret.left <= (viewport.width - tooltip.width.max(1.0) - margin.max(0.0)).max(margin.max(0.0)))]
#[ensures(ret.top >= viewport.top)]
#[ensures(ret.top <= (viewport.height - tooltip.height.max(1.0)).max(viewport.top + margin.max(0.0)))]
#[ensures({
    let min_top = viewport.top + margin.max(0.0);
    let max_top = (viewport.height - tooltip.height.max(1.0) - margin.max(0.0)).max(min_top);
    let above_top = host.top - tooltip.height.max(1.0) - gap.max(0.0);
    let below_top = host.bottom() + gap.max(0.0);
    let fits = above_top >= min_top || below_top <= max_top;
    !fits || (min_top <= ret.top && ret.top <= max_top && (ret.top <= above_top || ret.top >= below_top))
}, "a card that fits on one side keeps the viewport margins and does not cover its host")]
#[ensures({
    let min_top = viewport.top + margin.max(0.0);
    let max_top = (viewport.height - tooltip.height.max(1.0) - margin.max(0.0)).max(min_top);
    let above_top = host.top - tooltip.height.max(1.0) - gap.max(0.0);
    let below_top = host.bottom() + gap.max(0.0);
    let fits = above_top >= min_top || below_top <= max_top;
    fits
        || ret.top <= above_top
        || ret.top >= below_top
        || ret.top == viewport.top
        || ret.top == (viewport.height - tooltip.height.max(1.0)).max(viewport.top)
}, "a card that fits on neither side stays next to its host unless a viewport edge holds it")]
#[ensures({
    let min_top = viewport.top + margin.max(0.0);
    let max_top = (viewport.height - tooltip.height.max(1.0) - margin.max(0.0)).max(min_top);
    let above_top = host.top - tooltip.height.max(1.0) - gap.max(0.0);
    let below_top = host.bottom() + gap.max(0.0);
    match vertical_preference {
        TooltipVerticalPreference::Above => !(min_top <= above_top && above_top <= max_top) || ret.top == above_top,
        TooltipVerticalPreference::Below => !(min_top <= below_top && below_top <= max_top) || ret.top == below_top,
    }
}, "a card that fits on the preferred side takes that side")]
pub fn place_tooltip(
    host: Rect,
    tooltip: Size,
    viewport: Viewport,
    margin: f64,
    gap: f64,
    vertical_preference: TooltipVerticalPreference,
) -> TooltipPlacement {
    let margin = margin.max(0.0);
    let gap = gap.max(0.0);
    let tooltip_width = tooltip.width.max(1.0);
    let tooltip_height = tooltip.height.max(1.0);
    let max_left = (viewport.width - tooltip_width - margin).max(margin);
    let centered_left = host.left + host.width / 2.0 - tooltip_width / 2.0;
    let left = centered_left.clamp(margin, max_left);
    let min_top = viewport.top + margin;
    let max_top = (viewport.height - tooltip_height - margin).max(min_top);
    let above_top = host.top - tooltip_height - gap;
    let below_top = host.bottom() + gap;
    let fits_above = above_top >= min_top;
    let fits_below = below_top <= max_top;
    let top = match vertical_preference {
        TooltipVerticalPreference::Above if fits_above => above_top.min(max_top),
        TooltipVerticalPreference::Below if fits_below => below_top.max(min_top),
        _ if fits_above => above_top.min(max_top),
        _ if fits_below => below_top.max(min_top),
        // Neither side fits. A card within `tooltip_height_limit_for_host`
        // misses only by the rounding of the browser layout. Clamping it into
        // the margins would move it over the host and take the host's clicks.
        // It therefore stays next to the host on the side with more room and
        // may use the viewport margin. A larger card is held at the viewport
        // edge.
        _ => {
            let above_room = host.top - gap - min_top;
            let below_room = viewport.height - margin - host.bottom() - gap;
            let next_to_host = if below_room >= above_room {
                below_top
            } else {
                above_top
            };
            next_to_host.clamp(
                viewport.top,
                (viewport.height - tooltip_height).max(viewport.top),
            )
        }
    };
    TooltipPlacement { left, top }
}

#[cfg(target_arch = "wasm32")]
#[requires(milliseconds >= 0)]
#[ensures(true)]
pub(super) async fn sleep_ms(milliseconds: i32) {
    if let Some(window) = web_sys::window()
        && let Ok(wait) = BrowserWait::timeout(window, milliseconds)
    {
        wait.wait().await;
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(milliseconds >= 0)]
#[ensures(true)]
pub(super) async fn sleep_ms(milliseconds: i32) {
    let delay = std::time::Duration::from_millis(milliseconds as u64);
    futures_timer::Delay::new(delay).await;
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) async fn wait_animation_frame() {
    if let Some(window) = web_sys::window()
        && let Ok(wait) = BrowserWait::frame(window)
    {
        wait.wait().await;
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
async fn wait_animation_frame() {
    sleep_ms(16).await;
}

#[requires(delay_ms >= 0)]
#[ensures(true)]
pub(super) fn schedule_layout_task_after_delay<F, Fut>(delay_ms: i32, task: F)
where
    F: FnOnce() -> Fut + 'static,
    Fut: Future<Output = ()> + 'static,
{
    #[cfg(any(target_arch = "wasm32", feature = "desktop"))]
    spawn(async move {
        sleep_ms(delay_ms).await;
        task().await;
    });
    #[cfg(not(any(target_arch = "wasm32", feature = "desktop")))]
    let _ = (delay_ms, task);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_visual_measure_task<F, Fut>(task: F)
where
    F: FnOnce() -> Fut + 'static,
    Fut: Future<Output = ()> + 'static,
{
    spawn(async move {
        #[cfg(target_arch = "wasm32")]
        wait_animation_frame().await;
        #[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
        sleep_ms(0).await;
        task().await;
    });
}

#[requires(initial_delay_ms >= 0)]
#[ensures(true)]
pub(super) fn schedule_layout_passes<F, Fut>(initial_delay_ms: i32, frame_passes: u8, task: F)
where
    F: FnMut() -> Fut + 'static,
    Fut: Future<Output = ()> + 'static,
{
    #[cfg(any(target_arch = "wasm32", feature = "desktop"))]
    spawn(run_layout_passes(initial_delay_ms, frame_passes, task));
    #[cfg(not(any(target_arch = "wasm32", feature = "desktop")))]
    let _ = (initial_delay_ms, frame_passes, task);
}

#[cfg(any(target_arch = "wasm32", feature = "desktop"))]
#[requires(initial_delay_ms >= 0)]
#[ensures(true)]
async fn run_layout_passes<F, Fut>(initial_delay_ms: i32, frame_passes: u8, mut task: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = ()>,
{
    sleep_ms(initial_delay_ms).await;
    task().await;
    for _ in 0..frame_passes {
        wait_animation_frame().await;
        task().await;
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_after_fonts_ready<F, Fut>(document: &web_sys::Document, task: F)
where
    F: FnOnce() -> Fut + 'static,
    Fut: Future<Output = ()> + 'static,
{
    let document = document.clone();
    spawn(async move {
        if wait_for_fonts(document).await.is_ok() {
            task().await;
        }
    });
}

#[requires(scroll_top >= 0)]
#[requires(fallback_top.is_finite())]
#[requires(topbar_bottom.is_finite())]
#[ensures(ret.is_finite())]
#[ensures(ret >= topbar_bottom)]
pub fn stable_jvozba_pane_top(
    anchor_viewport_top: Option<f64>,
    scroll_top: i32,
    fallback_top: f64,
    topbar_bottom: f64,
) -> f64 {
    anchor_viewport_top
        .map(|top| top + f64::from(scroll_top))
        .unwrap_or(fallback_top)
        .max(topbar_bottom)
}

#[requires(viewport_height >= 0.0)]
#[requires(scroll_top >= 0)]
#[requires(scrollbar_gutter_width >= 0)]
#[ensures(ret.height >= 0.0)]
pub fn compute_jvozba_pane_layout(
    anchor_viewport_top: Option<f64>,
    scroll_top: i32,
    fallback_top: f64,
    topbar_bottom: f64,
    viewport_height: f64,
    scrollbar_gutter_width: i32,
    height_scale: f64,
) -> JvozbaPaneLayout {
    let top = stable_jvozba_pane_top(anchor_viewport_top, scroll_top, fallback_top, topbar_bottom);
    let bottom = 12.0;
    let height = (viewport_height - top - bottom).max(280.0) * height_scale.max(0.0);
    JvozbaPaneLayout {
        top,
        bottom,
        height,
        scrollbar_gutter_width,
        topbar_bottom,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn card_within_host_height_limit_never_covers_its_host() {
        for height in [240.0, 430.0, 540.0, 844.0] {
            let viewport = Viewport {
                top: 34.0,
                width: 390.0,
                height,
            };
            for top in [42.0, 177.64, height / 2.0, height - 20.0] {
                let host = Rect {
                    left: 180.0,
                    top,
                    width: 20.0,
                    height: 22.8,
                };
                let limit = tooltip_height_limit_for_host(host, viewport, 8.0, 8.0);
                for natural_height in [40.0_f64, 217.16, 900.0] {
                    let size = Size {
                        width: 352.0,
                        height: natural_height.min(limit),
                    };
                    for preference in [
                        TooltipVerticalPreference::Above,
                        TooltipVerticalPreference::Below,
                    ] {
                        let placement = place_tooltip(host, size, viewport, 8.0, 8.0, preference);
                        assert!(placement.top >= viewport.top);
                        assert!(placement.top + size.height <= height);
                        assert!(
                            placement.top + size.height <= host.top
                                || placement.top >= host.bottom(),
                            "{height} {top} {natural_height} {preference:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn constrained_tooltips_fit_at_every_viewport_edge() {
        for width in [320.0, 650.0, 1280.0] {
            for height in [240.0, 540.0, 844.0] {
                let viewport = Viewport {
                    top: 34.0,
                    width,
                    height,
                };
                for natural_height in [80.0_f64, 260.0, 900.0] {
                    let tooltip = Size {
                        width: 352.0_f64.min(width - 16.0),
                        height: natural_height.min(tooltip_height_limit(viewport, 8.0)),
                    };
                    for left in [0.0, width / 2.0, width - 10.0] {
                        for top in [34.0, height / 2.0, height - 10.0] {
                            let position = place_tooltip(
                                Rect {
                                    left,
                                    top,
                                    width: 10.0,
                                    height: 10.0,
                                },
                                tooltip,
                                viewport,
                                8.0,
                                8.0,
                                TooltipVerticalPreference::Above,
                            );
                            assert!(position.left >= 0.0);
                            assert!(position.top >= viewport.top);
                            assert!(position.left + tooltip.width <= width);
                            assert!(position.top + tooltip.height <= height);
                        }
                    }
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tooltip_placement_clamps_to_viewport() {
        let placement = place_tooltip(
            Rect {
                left: 2.0,
                top: 4.0,
                width: 10.0,
                height: 8.0,
            },
            Size {
                width: 40.0,
                height: 20.0,
            },
            Viewport {
                top: 0.0,
                width: 50.0,
                height: 50.0,
            },
            8.0,
            8.0,
            TooltipVerticalPreference::Above,
        );
        assert_eq!(placement.left, 8.0);
        assert_eq!(placement.top, 20.0);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn jvozba_layout_uses_stable_unscrolled_anchor() {
        let layout = compute_jvozba_pane_layout(Some(-658.0), 900, 46.0, 34.0, 900.0, 15, 0.72);
        assert_eq!(layout.top, 242.0);
        assert_eq!(layout.scrollbar_gutter_width, 15);
        assert!(layout.height > 0.0);
    }
}
