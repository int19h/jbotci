use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::Arc;

use base64::display::Base64Display;
#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_invariant, invariant, new, requires};
use jbotci_interrupt::CancellationToken;
#[cfg(test)]
use jbotci_morphology::WordKind;
use jbotci_output::budget::{BudgetedWriter, ByteLimit, OutputBudget};
use std::io::Write;
use thiserror::Error;

use crate::{
    GentufaBlock, GentufaBlocksLayout, GentufaScript, ReferenceLabel, ReferenceMarker,
    ReferenceMarkerRole, math_alphanumeric_stem, reference_slot_display_text,
};
#[cfg(test)]
use crate::{GentufaBlockRole, ReferenceMarkerKind, ReferenceSlotLabel};

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const OUTER_PADDING: f32 = 12.0;
const BLOCK_GAP: f32 = 1.0;
const BLOCK_PADDING: f32 = 11.2;
const BLOCK_LABEL_BOTTOM_PADDING: f32 = 15.2;
const NONLEAF_LABEL_BOTTOM_PADDING: f32 = 7.1;
const REF_PAD_X: f32 = 4.0;
const REF_PAD_Y: f32 = 1.0;
const REF_LINE_GAP: f32 = 1.3;
const BLOCK_REFERENCE_LABEL_GAP: f32 = 8.0;
const ROW_COMPACT_HEIGHT: f32 = 32.0;
const GLOSS_ROW_HEIGHT: f32 = 55.2;
const MIN_COLUMN_WIDTH: f32 = 44.0;
const INK: &str = "#231b15";
const ERROR_INK: &str = "#991b1b";
const ERROR_FILL: &str = "#fee2e2";
const ERROR_STROKE: &str = "#dc2626";
const ERROR_STROKE_WIDTH: f32 = 2.4;
const GLOSS_INK: &str = "#6f6257";
const GLOSS_BG: &str = "#ece3d7";
pub const DEFAULT_GENTUFA_PNG_SCALE: f32 = 2.0;

/// Resource bounds for one diagram export.
#[invariant(*max_blocks > 0 && *max_columns > 0 && *max_pixels > 0 && *max_bytes > 0)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GentufaRenderLimits {
    pub max_blocks: usize,
    pub max_columns: usize,
    pub max_pixels: u64,
    pub max_bytes: usize,
}

impl GentufaRenderLimits {
    #[requires(true)]
    #[ensures(ret.is_ok() -> layout.blocks.len() <= self.max_blocks && layout.max_col <= self.max_columns)]
    fn check_layout<T, R>(
        &self,
        layout: &GentufaBlocksLayout<T, R>,
    ) -> Result<(), GentufaExportError> {
        if layout.blocks.len() > self.max_blocks || layout.max_col > self.max_columns {
            Err(GentufaExportError::Limit(new!(GentufaLimit::Layout {
                blocks: layout.blocks.len(),
                columns: layout.max_col
            })))
        } else {
            Ok(())
        }
    }
}

/// Raster dimensions that pass the pixel limit before allocation.
#[invariant(*width > 0 && *height > 0)]
#[invariant(u64::from(*width) * u64::from(*height) <= *max_pixels)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GentufaRasterPlan {
    pub width: u32,
    pub height: u32,
    max_pixels: u64,
}
impl GentufaRasterPlan {
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|plan| u64::from(plan.width) * u64::from(plan.height) <= max_pixels) || ret.is_err())]
    pub fn from_dimensions(
        width: f32,
        height: f32,
        scale: f32,
        max_pixels: u64,
    ) -> Result<Self, GentufaExportError> {
        let width = (width * scale).ceil();
        let height = (height * scale).ceil();
        if !scale.is_finite()
            || scale <= 0.0
            || !width.is_finite()
            || !height.is_finite()
            || width <= 0.0
            || height <= 0.0
            || f64::from(width) > f64::from(u32::MAX)
            || f64::from(height) > f64::from(u32::MAX)
        {
            return Err(GentufaExportError::InvalidSize);
        }
        let width = width as u32;
        let height = height as u32;
        if u64::from(width) * u64::from(height) > max_pixels {
            return Err(GentufaExportError::Limit(new!(GentufaLimit::Pixels {
                width,
                height
            })));
        }
        Ok(new!(GentufaRasterPlan {
            width,
            height,
            max_pixels
        }))
    }
}

#[invariant(true)]
#[derive(Debug)]
struct SvgBudget {
    output: OutputBudget,
    failed: std::sync::atomic::AtomicBool,
}
impl SvgBudget {
    #[requires(true)]
    #[ensures(true)]
    fn new(limit: ByteLimit) -> Arc<Self> {
        Arc::new(Self {
            output: OutputBudget::new(limit),
            failed: std::sync::atomic::AtomicBool::new(false),
        })
    }
    #[requires(true)]
    #[ensures(true)]
    fn charge(&self, bytes: Option<usize>) -> bool {
        use std::sync::atomic::Ordering;
        if self.failed.load(Ordering::Relaxed) {
            return false;
        }
        if bytes.is_some_and(|bytes| self.output.charge(bytes).is_ok()) {
            true
        } else {
            self.failed.store(true, Ordering::Relaxed);
            false
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn charge_svg(budget: &Option<Arc<SvgBudget>>, bytes: Option<usize>) -> bool {
    budget.as_ref().is_none_or(|budget| budget.charge(bytes))
}

#[requires(true)]
#[ensures(true)]
fn escaped_xml_len(text: &str, attribute: bool) -> Option<usize> {
    text.chars().try_fold(0usize, |len, character| {
        len.checked_add(match character {
            '&' => 5,
            '<' | '>' => 4,
            '"' if attribute => 6,
            '\'' if attribute => 6,
            character => character.len_utf8(),
        })
    })
}

#[requires(true)]
#[ensures(true)]
fn write_escaped_xml(
    output: &mut BudgetedWriter,
    text: &str,
    attribute: bool,
) -> std::io::Result<()> {
    for character in text.chars() {
        match character {
            '&' => output.write_all(b"&amp;")?,
            '<' => output.write_all(b"&lt;")?,
            '>' => output.write_all(b"&gt;")?,
            '"' if attribute => output.write_all(b"&quot;")?,
            '\'' if attribute => output.write_all(b"&apos;")?,
            character => {
                let mut bytes = [0; 4];
                output.write_all(character.encode_utf8(&mut bytes).as_bytes())?;
            }
        }
    }
    Ok(())
}

/// The diagram resource that exhausted its configured budget.
#[invariant(::Layout { blocks, columns } => *blocks > 0 || *columns > 0)]
#[invariant(::Pixels { width, height } => *width > 0 && *height > 0)]
#[invariant(::Bytes { .. } => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GentufaLimit {
    Layout { blocks: usize, columns: usize },
    Pixels { width: u32, height: u32 },
    Bytes { limit: ByteLimit },
}
impl std::fmt::Display for GentufaLimit {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.as_data() {
            data!(GentufaLimit::Layout { blocks, columns }) => {
                write!(formatter, "{blocks} blocks across {columns} columns")
            }
            data!(GentufaLimit::Pixels { width, height }) => {
                write!(formatter, "{width} by {height} raster pixels")
            }
            data!(GentufaLimit::Bytes { limit }) => {
                write!(formatter, "{} encoded bytes", limit.get())
            }
        }
    }
}

#[derive(Debug, Error)]
#[invariant(::Xml(_) => true)]
#[invariant(::Svg(_) => true)]
#[invariant(::Png(_) => true)]
#[invariant(::InvalidSize => true)]
#[invariant(::Limit(_) => true)]
#[invariant(::Interrupted => true)]
pub enum GentufaExportError {
    #[error("diagram exceeds the server limit: {0}")]
    Limit(GentufaLimit),
    #[error("failed to parse generated SVG XML: {0}")]
    Xml(String),
    #[error("failed to parse generated SVG for rendering: {0}")]
    Svg(String),
    #[error("failed to encode PNG: {0}")]
    Png(String),
    #[error("generated SVG has an invalid raster size")]
    InvalidSize,
    /// The cancellation flag stopped layout or encoding. No partial image is returned.
    #[error("computation interrupted")]
    Interrupted,
}

#[cfg(any(test, feature = "render_poll_counter"))]
thread_local! {
    static RENDER_POLLS: jbotci_budget::WorkCounter =
        const { jbotci_budget::WorkCounter::new("render poll") };
}

/// Run one test with a limit on the number of diagram checkpoints it visits.
/// Return the result and the number of visits. Every render loop reaches a
/// checkpoint, so a loop that stops loading the flag walks past the limit
/// and panics instead of finishing. Outside a budget scope the counter is
/// uncapped and unread; a normal build leaves this hook off.
#[cfg(any(test, feature = "render_poll_counter"))]
#[requires(true)]
#[ensures(ret.1 <= limit)]
pub fn with_render_poll_budget<R>(limit: usize, run: impl FnOnce() -> R) -> (R, usize) {
    jbotci_budget::WorkCounter::with_usize_budget(&RENDER_POLLS, limit, run)
}

#[cfg(any(test, feature = "render_poll_counter"))]
#[requires(true)]
#[ensures(true)]
fn note_render_poll() {
    RENDER_POLLS.with(jbotci_budget::WorkCounter::charge);
}

#[cfg(not(any(test, feature = "render_poll_counter")))]
#[requires(true)]
#[ensures(true)]
fn note_render_poll() {}

/// One acquire load at a diagram checkpoint.
#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn ensure_diagram_running(cancellation: &CancellationToken) -> Result<(), GentufaExportError> {
    if cancellation.is_cancelled() {
        Err(GentufaExportError::Interrupted)
    } else {
        note_render_poll();
        Ok(())
    }
}

/// The entry form of [`ensure_diagram_running`]: the load is an entry
/// poll, so it never fires a work trigger and never records work.
#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn ensure_diagram_running_entry(
    cancellation: &CancellationToken,
) -> Result<(), GentufaExportError> {
    if cancellation.is_cancelled_entry() {
        Err(GentufaExportError::Interrupted)
    } else {
        Ok(())
    }
}

/// The exit form of [`ensure_diagram_running`]: the load is an exit
/// poll, so it never fires a work trigger and never records work.
#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn ensure_diagram_running_exit(cancellation: &CancellationToken) -> Result<(), GentufaExportError> {
    if cancellation.is_cancelled_exit() {
        Err(GentufaExportError::Interrupted)
    } else {
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
pub struct GentufaFontData<'a> {
    pub noto_sans: &'a [u8],
    pub noto_sans_italic: &'a [u8],
    pub stix_two_math: &'a [u8],
    pub stix_two_text: &'a [u8],
    pub stix_two_text_bold: &'a [u8],
    pub crisa: Option<&'a [u8]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
pub struct EmbeddedGentufaFonts;

impl EmbeddedGentufaFonts {
    #[requires(true)]
    #[ensures(!ret.noto_sans.is_empty())]
    pub fn get() -> GentufaFontData<'static> {
        GentufaFontData {
            noto_sans: include_bytes!(
                "../../../crates/jbotci-ui/assets/fonts/noto-sans-variable.ttf"
            ),
            noto_sans_italic: include_bytes!(
                "../../../crates/jbotci-ui/assets/fonts/noto-sans-italic-variable.ttf"
            ),
            stix_two_math: include_bytes!(
                "../../../crates/jbotci-ui/assets/fonts/stix-two-math-regular.ttf"
            ),
            stix_two_text: include_bytes!(
                "../../../crates/jbotci-ui/assets/fonts/stix-two-text-regular.ttf"
            ),
            stix_two_text_bold: include_bytes!(
                "../../../crates/jbotci-ui/assets/fonts/stix-two-text-bold.ttf"
            ),
            crisa: Some(include_bytes!(
                "../../../crates/jbotci-ui/assets/fonts/crisa-regular.otf"
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
pub struct GentufaSvgOptions {
    pub show_glosses: bool,
    pub script: GentufaScript,
    pub title: String,
}

impl Default for GentufaSvgOptions {
    #[requires(true)]
    #[ensures(ret.show_glosses)]
    fn default() -> Self {
        Self {
            show_glosses: true,
            script: GentufaScript::Latin,
            title: "jbotci gentufa blocks".to_owned(),
        }
    }
}

#[invariant(scale.is_finite() && *scale > 0.0, "PNG scale must be finite and positive")]
#[derive(Debug, Clone, PartialEq)]
pub struct GentufaPngOptions {
    pub svg: GentufaSvgOptions,
    pub scale: f32,
}

impl Default for GentufaPngOptions {
    #[requires(true)]
    #[ensures(ret.scale == DEFAULT_GENTUFA_PNG_SCALE)]
    fn default() -> Self {
        new!(GentufaPngOptions {
            svg: GentufaSvgOptions::default(),
            scale: DEFAULT_GENTUFA_PNG_SCALE,
        })
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|svg| svg.contains("<svg")) || ret.is_err())]
pub fn render_gentufa_blocks_svg<Tooltip, ReferenceTooltip>(
    layout: &GentufaBlocksLayout<Tooltip, ReferenceTooltip>,
    options: &GentufaSvgOptions,
    fonts: GentufaFontData<'static>,
) -> Result<String, GentufaExportError> {
    let usvg_options = usvg_options(fonts);
    render_gentufa_blocks_svg_with_options(
        layout,
        options,
        fonts,
        &usvg_options,
        None,
        &CancellationToken::never(),
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|svg| svg.contains("<svg")) || ret.is_err())]
fn render_gentufa_blocks_svg_with_options<Tooltip, ReferenceTooltip>(
    layout: &GentufaBlocksLayout<Tooltip, ReferenceTooltip>,
    options: &GentufaSvgOptions,
    fonts: GentufaFontData<'static>,
    usvg_options: &usvg::Options<'static>,
    byte_limit: Option<ByteLimit>,
    cancellation: &CancellationToken,
) -> Result<String, GentufaExportError> {
    ensure_diagram_running_entry(cancellation)?;
    let mut measurer = TextMeasurer::with_limit(usvg_options, byte_limit);
    let positioned = PositionedBlocks::new(layout, options, &mut measurer, cancellation)?;
    let document = svg_document(
        layout,
        options,
        fonts,
        &positioned,
        &mut measurer,
        byte_limit,
        cancellation,
    )?;
    document.to_xml_with_limit(
        byte_limit.unwrap_or(ByteLimit::new(usize::MAX).expect("positive limit")),
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|png| png.starts_with(b"\x89PNG\r\n\x1a\n")) || ret.is_err())]
pub fn render_gentufa_blocks_png<Tooltip, ReferenceTooltip>(
    layout: &GentufaBlocksLayout<Tooltip, ReferenceTooltip>,
    options: &GentufaPngOptions,
    fonts: GentufaFontData<'static>,
) -> Result<Vec<u8>, GentufaExportError> {
    let usvg_options = usvg_options(fonts);
    let svg = render_gentufa_blocks_svg_with_options(
        layout,
        &options.svg,
        fonts,
        &usvg_options,
        None,
        &CancellationToken::never(),
    )?;
    let xml = roxmltree::Document::parse(&svg)
        .map_err(|error| GentufaExportError::Xml(error.to_string()))?;
    let tree = usvg::Tree::from_xmltree(&xml, &usvg_options)
        .map_err(|error| GentufaExportError::Svg(error.to_string()))?;
    let size = tree.size();
    let width = (size.width() * options.scale).ceil() as u32;
    let height = (size.height() * options.scale).ceil() as u32;
    let mut pixmap =
        tiny_skia::Pixmap::new(width, height).ok_or(GentufaExportError::InvalidSize)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(options.scale, options.scale),
        &mut pixmap.as_mut(),
    );
    pixmap
        .encode_png()
        .map_err(|error| GentufaExportError::Png(error.to_string()))
}

/// Render SVG until `cancellation` is set.
///
/// `resvg` is not called on this path. The pixel plan still runs so a cancelled
/// layout does not return an SVG the raster cap would have refused.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|svg| svg.len() <= limits.max_bytes) || ret.is_err())]
pub fn render_gentufa_blocks_svg_with_limits<T, R>(
    layout: &GentufaBlocksLayout<T, R>,
    options: &GentufaSvgOptions,
    fonts: GentufaFontData<'static>,
    limits: GentufaRenderLimits,
    cancellation: &CancellationToken,
) -> Result<String, GentufaExportError> {
    ensure_diagram_running_entry(cancellation)?;
    limits.check_layout(layout)?;
    let options_usvg = usvg_options(fonts);
    let svg = render_gentufa_blocks_svg_with_options(
        layout,
        options,
        fonts,
        &options_usvg,
        Some(ByteLimit::new(limits.max_bytes).expect("validated diagram limit")),
        cancellation,
    )?;
    checked_svg_raster_plan(&svg, DEFAULT_GENTUFA_PNG_SCALE, limits.max_pixels)?;
    Ok(svg)
}

/// Render PNG until `cancellation` is set.
///
/// The flag is read again immediately before `resvg::render`. That rasterizer
/// cannot stop early; the pixel cap is what bounds the allocation, and a set
/// flag skips the raster entirely.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|png| png.len() <= limits.max_bytes) || ret.is_err())]
pub fn render_gentufa_blocks_png_with_limits<T, R>(
    layout: &GentufaBlocksLayout<T, R>,
    options: &GentufaPngOptions,
    fonts: GentufaFontData<'static>,
    limits: GentufaRenderLimits,
    cancellation: &CancellationToken,
) -> Result<Vec<u8>, GentufaExportError> {
    ensure_diagram_running_entry(cancellation)?;
    limits.check_layout(layout)?;
    let options_usvg = usvg_options(fonts);
    let svg = render_gentufa_blocks_svg_with_options(
        layout,
        &options.svg,
        fonts,
        &options_usvg,
        Some(ByteLimit::new(limits.max_bytes).expect("validated diagram limit")),
        cancellation,
    )?;
    let xml = roxmltree::Document::parse(&svg)
        .map_err(|error| GentufaExportError::Xml(error.to_string()))?;
    let tree = usvg::Tree::from_xmltree(&xml, &options_usvg)
        .map_err(|error| GentufaExportError::Svg(error.to_string()))?;
    let size = tree.size();
    let plan = GentufaRasterPlan::from_dimensions(
        size.width(),
        size.height(),
        options.scale,
        limits.max_pixels,
    )?;
    ensure_diagram_running_exit(cancellation)?;
    let mut pixmap =
        tiny_skia::Pixmap::new(plan.width, plan.height).ok_or(GentufaExportError::InvalidSize)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(options.scale, options.scale),
        &mut pixmap.as_mut(),
    );
    encode_png_with_limit(
        pixmap,
        ByteLimit::new(limits.max_bytes).expect("validated diagram limit"),
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|bytes| bytes.len() <= limit.get()) || ret.is_err())]
fn encode_png_with_limit(
    pixmap: tiny_skia::Pixmap,
    limit: ByteLimit,
) -> Result<Vec<u8>, GentufaExportError> {
    let width = pixmap.width();
    let height = pixmap.height();
    let data = pixmap.take_demultiplied();
    let mut output = OutputBudget::new(limit).writer();
    {
        let mut encoder = png::Encoder::new(&mut output, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(export_png_error)?;
        {
            let mut stream = writer.stream_writer().map_err(export_png_error)?;
            stream.write_all(&data).map_err(export_io_error)?;
            stream.finish().map_err(export_png_error)?;
        }
        writer.finish().map_err(export_png_error)?;
    }
    Ok(output.into_bytes())
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[invariant(true)]
struct TextSize {
    width: f32,
    height: f32,
    baseline_top: f32,
    baseline_bottom: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[invariant(true)]
struct ReferenceStackBottoms {
    stack: f32,
    overlapping_label: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[invariant(true)]
enum TextRole {
    LeafLabel,
    NonleafLabel,
    Reference,
    Gloss,
}

impl TextRole {
    #[requires(true)]
    #[ensures(ret > 0.0)]
    fn font_size(self) -> f32 {
        match self {
            Self::LeafLabel => 16.0,
            Self::NonleafLabel => 12.8,
            Self::Reference | Self::Gloss => 11.2,
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn font_weight(self) -> &'static str {
        match self {
            Self::LeafLabel | Self::Reference => "700",
            Self::NonleafLabel | Self::Gloss => "400",
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn font_style(self) -> &'static str {
        match self {
            Self::NonleafLabel => "italic",
            Self::LeafLabel | Self::Reference | Self::Gloss => "normal",
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn font_family(self, script: GentufaScript) -> &'static str {
        match (self, script) {
            (Self::LeafLabel | Self::NonleafLabel, GentufaScript::Zbalermorna) => "Crisa",
            (Self::Reference, _) => "STIX Two Text, STIX Two Math, serif",
            _ => "Noto Sans, STIX Two Math, sans-serif",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[invariant(true)]
struct TextMeasureStyleKey {
    role: TextRole,
    script: GentufaScript,
}

#[derive(Debug)]
#[invariant(true)]
struct TextMeasurer<'options> {
    options: &'options usvg::Options<'static>,
    byte_limit: Option<ByteLimit>,
    cache: HashMap<TextMeasureStyleKey, HashMap<String, TextSize>>,
}

impl<'options> TextMeasurer<'options> {
    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    fn new(options: &'options usvg::Options<'static>) -> Self {
        Self::with_limit(options, None)
    }

    #[requires(true)]
    #[ensures(true)]
    fn with_limit(
        options: &'options usvg::Options<'static>,
        byte_limit: Option<ByteLimit>,
    ) -> Self {
        Self {
            options,
            byte_limit,
            cache: HashMap::new(),
        }
    }

    #[requires(!text.is_empty())]
    #[ensures(ret.as_ref().is_ok_and(|size| size.width >= 0.0 && size.height >= 0.0) || ret.is_err())]
    fn measure(
        &mut self,
        text: &str,
        role: TextRole,
        script: GentufaScript,
    ) -> Result<TextSize, GentufaExportError> {
        let style_key = TextMeasureStyleKey { role, script };
        if let Some(size) = self
            .cache
            .get(&style_key)
            .and_then(|text_sizes| text_sizes.get(text))
        {
            return Ok(*size);
        }
        let size = measure_text_with_usvg(text, role, script, self.options, self.byte_limit)?;
        self.cache
            .entry(style_key)
            .or_default()
            .insert(text.to_owned(), size);
        Ok(size)
    }
}

#[requires(!text.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|size| size.width >= 0.0 && size.height >= 0.0) || ret.is_err())]
fn measure_text_with_usvg(
    text: &str,
    role: TextRole,
    script: GentufaScript,
    options: &usvg::Options<'_>,
    byte_limit: Option<ByteLimit>,
) -> Result<TextSize, GentufaExportError> {
    let budget = byte_limit.map(SvgBudget::new);
    let mut root = SvgElement::new_with_budget(SvgTag::Svg, budget.clone());
    root.attr("xmlns", SVG_NS);
    root.attr("width", "10000");
    root.attr("height", "1000");
    root.attr("viewBox", "0 0 10000 1000");
    let mut text_node = SvgElement::new_with_budget(SvgTag::Text, budget.clone());
    text_node.attr("id", "measure-text");
    text_node.attr("x", "0");
    text_node.attr("y", "200");
    text_node.attr("font-family", role.font_family(script));
    text_node.attr("font-size", &format_float(role.font_size()));
    text_node.attr("font-weight", role.font_weight());
    text_node.attr("font-style", role.font_style());
    text_node.text(text);
    root.child(text_node);
    let svg = SvgDocument { root }.to_xml_with_limit(
        byte_limit.unwrap_or(ByteLimit::new(usize::MAX).expect("positive limit")),
    )?;
    let xml = roxmltree::Document::parse(&svg)
        .map_err(|error| GentufaExportError::Xml(error.to_string()))?;
    let tree = usvg::Tree::from_xmltree(&xml, options)
        .map_err(|error| GentufaExportError::Svg(error.to_string()))?;
    let Some(bbox) = tree
        .node_by_id("measure-text")
        .and_then(usvg::Node::bounding_box)
    else {
        return Ok(TextSize {
            width: 0.0,
            height: role.font_size(),
            baseline_top: -role.font_size(),
            baseline_bottom: 0.0,
        });
    };
    Ok(TextSize {
        width: bbox.width(),
        height: bbox.height(),
        baseline_top: bbox.top() - 200.0,
        baseline_bottom: bbox.bottom() - 200.0,
    })
}

#[invariant(!column_widths.is_empty(), "positioned layouts must have at least one column")]
#[invariant(!row_heights.is_empty(), "positioned layouts must have at least one row")]
#[invariant(width.is_finite() && *width > 0.0, "positioned width must be finite and positive")]
#[invariant(height.is_finite() && *height > 0.0, "positioned height must be finite and positive")]
#[invariant(
    gloss_row_height.as_ref().is_none_or(|height| height.is_finite() && *height >= 0.0),
    "gloss row height must be finite and non-negative when present"
)]
#[expensive_invariant(
    column_widths.iter().all(|width| width.is_finite() && *width > 0.0),
    "column widths must be finite and positive"
)]
#[expensive_invariant(
    row_heights.iter().all(|height| height.is_finite() && *height > 0.0),
    "row heights must be finite and positive"
)]
#[derive(Debug, Clone, PartialEq)]
struct PositionedBlocks {
    column_widths: Vec<f32>,
    row_heights: Vec<f32>,
    gloss_row_height: Option<f32>,
    width: f32,
    height: f32,
}

impl PositionedBlocks {
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|layout| layout.width > 0.0 && layout.height > 0.0) || ret.is_err())]
    fn new<Tooltip, ReferenceTooltip>(
        layout: &GentufaBlocksLayout<Tooltip, ReferenceTooltip>,
        options: &GentufaSvgOptions,
        measurer: &mut TextMeasurer,
        cancellation: &CancellationToken,
    ) -> Result<Self, GentufaExportError> {
        let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "gentufa.layout",
        ));
        let column_count = layout.max_col.max(1);
        let row_count = layout.max_row.max(1);
        let mut column_widths = vec![MIN_COLUMN_WIDTH; column_count];
        grow_columns_for_blocks(
            &mut column_widths,
            &layout.blocks,
            options,
            measurer,
            cancellation,
        )?;
        let mut row_heights = vec![ROW_COMPACT_HEIGHT; row_count];
        grow_rows_for_leaf_labels(
            &mut row_heights,
            &layout.blocks,
            options,
            measurer,
            cancellation,
        )?;
        grow_rows_for_references(
            &mut row_heights,
            &column_widths,
            &layout.blocks,
            options,
            measurer,
            cancellation,
        )?;
        let gloss_row_height = if options.show_glosses {
            Some(gloss_row_height(
                &layout.blocks,
                options,
                measurer,
                cancellation,
            )?)
        } else {
            None
        };
        drop(_stage);
        let width = OUTER_PADDING * 2.0
            + column_widths.iter().sum::<f32>()
            + BLOCK_GAP * column_count.saturating_sub(1) as f32;
        let height = OUTER_PADDING * 2.0
            + row_heights.iter().sum::<f32>()
            + gloss_row_height.unwrap_or(0.0)
            + BLOCK_GAP
                * (row_count + usize::from(gloss_row_height.is_some())).saturating_sub(1) as f32;
        Ok(new!(PositionedBlocks {
            column_widths,
            row_heights,
            gloss_row_height,
            width,
            height,
        }))
    }

    #[requires(col < self.column_widths.len())]
    #[ensures(ret >= OUTER_PADDING)]
    fn col_x(&self, col: usize) -> f32 {
        OUTER_PADDING + self.column_widths[..col].iter().sum::<f32>() + BLOCK_GAP * col as f32
    }

    #[requires(row < self.row_heights.len())]
    #[ensures(ret >= OUTER_PADDING)]
    fn row_y(&self, row: usize) -> f32 {
        OUTER_PADDING + self.row_heights[..row].iter().sum::<f32>() + BLOCK_GAP * row as f32
    }

    #[requires(col < self.column_widths.len())]
    #[requires(col_span > 0)]
    #[ensures(ret > 0.0)]
    fn span_width(&self, col: usize, col_span: usize) -> f32 {
        block_span_width(&self.column_widths, col, col_span)
    }

    #[requires(row < self.row_heights.len())]
    #[requires(row_span > 0)]
    #[ensures(ret > 0.0)]
    fn span_height(&self, row: usize, row_span: usize) -> f32 {
        block_span_height(&self.row_heights, row, row_span)
    }

    #[requires(true)]
    #[ensures(ret >= OUTER_PADDING)]
    fn gloss_y(&self) -> f32 {
        OUTER_PADDING
            + self.row_heights.iter().sum::<f32>()
            + BLOCK_GAP * self.row_heights.len() as f32
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn grow_rows_for_leaf_labels<Tooltip, ReferenceTooltip>(
    row_heights: &mut [f32],
    blocks: &[GentufaBlock<Tooltip, ReferenceTooltip>],
    options: &GentufaSvgOptions,
    measurer: &mut TextMeasurer,
    cancellation: &CancellationToken,
) -> Result<(), GentufaExportError> {
    let mut sorted = blocks.iter().collect::<Vec<_>>();
    sorted.sort_by_key(|block| (block_bottom_row(block), block.row));
    for block in sorted {
        ensure_diagram_running(cancellation)?;
        let bottom_row = block_bottom_row(block);
        if bottom_row >= row_heights.len() {
            continue;
        }
        let deficit = block_leaf_label_height_growth(block, row_heights, options, measurer)?;
        if deficit > 0.0 {
            row_heights[bottom_row] += deficit;
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret >= block.row)]
fn block_bottom_row<Tooltip, ReferenceTooltip>(
    block: &GentufaBlock<Tooltip, ReferenceTooltip>,
) -> usize {
    block.row + block.row_span.saturating_sub(1)
}

#[requires(true)]
#[ensures(true)]
fn block_has_incoming_references<Tooltip, ReferenceTooltip>(
    block: &GentufaBlock<Tooltip, ReferenceTooltip>,
) -> bool {
    block
        .ref_markers
        .iter()
        .any(|marker| marker.role == ReferenceMarkerRole::Referent)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn grow_rows_for_references<Tooltip, ReferenceTooltip>(
    row_heights: &mut [f32],
    column_widths: &[f32],
    blocks: &[GentufaBlock<Tooltip, ReferenceTooltip>],
    options: &GentufaSvgOptions,
    measurer: &mut TextMeasurer,
    cancellation: &CancellationToken,
) -> Result<(), GentufaExportError> {
    let mut sorted = blocks.iter().collect::<Vec<_>>();
    sorted.sort_by_key(|block| (block_bottom_row(block), block.row));
    for block in sorted {
        ensure_diagram_running(cancellation)?;
        let bottom_row = block_bottom_row(block);
        if bottom_row >= row_heights.len() {
            continue;
        }
        let deficit =
            block_reference_height_growth(block, row_heights, column_widths, options, measurer)?;
        if deficit > 0.0 {
            row_heights[bottom_row] += deficit;
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|growth| *growth >= 0.0) || ret.is_err())]
fn block_leaf_label_height_growth<Tooltip, ReferenceTooltip>(
    block: &GentufaBlock<Tooltip, ReferenceTooltip>,
    row_heights: &[f32],
    options: &GentufaSvgOptions,
    measurer: &mut TextMeasurer,
) -> Result<f32, GentufaExportError> {
    if !block.is_leaf || block.label.is_empty() {
        return Ok(0.0);
    }
    let span_height = block_span_height(row_heights, block.row, block.row_span);
    if span_height <= 0.0 {
        return Ok(0.0);
    }
    let label_size = measurer.measure(&block.label, TextRole::LeafLabel, options.script)?;
    let label_top = leaf_label_baseline_y(span_height) + label_size.baseline_top;
    Ok((BLOCK_PADDING - label_top).max(0.0))
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|growth| *growth >= 0.0) || ret.is_err())]
fn block_reference_height_growth<Tooltip, ReferenceTooltip>(
    block: &GentufaBlock<Tooltip, ReferenceTooltip>,
    row_heights: &[f32],
    column_widths: &[f32],
    options: &GentufaSvgOptions,
    measurer: &mut TextMeasurer,
) -> Result<f32, GentufaExportError> {
    if !block_has_incoming_references(block) || block.label.is_empty() {
        return Ok(0.0);
    }
    let span_height = block_span_height(row_heights, block.row, block.row_span);
    if span_height <= 0.0 {
        return Ok(0.0);
    }
    let span_width = block_span_width(column_widths, block.col, block.col_span);
    if span_width <= 0.0 {
        return Ok(0.0);
    }
    let label_role = if block.is_leaf {
        TextRole::LeafLabel
    } else {
        TextRole::NonleafLabel
    };
    let label_size = measurer.measure(&block.label, label_role, options.script)?;
    let label_top = block_label_baseline_y(block.is_leaf, span_height) + label_size.baseline_top;
    let label_left = (span_width - label_size.width) / 2.0;
    let label_right = label_left + label_size.width;
    let Some(reference_bottoms) =
        reference_stack_bottoms(block, label_left, label_right, options, measurer)?
    else {
        return Ok(0.0);
    };
    let containment_deficit = reference_containment_deficit(reference_bottoms.stack, span_height);
    let label_deficit = reference_bottoms
        .overlapping_label
        .map(|reference_bottom| (reference_bottom + BLOCK_REFERENCE_LABEL_GAP - label_top).max(0.0))
        .unwrap_or(0.0);
    Ok(containment_deficit.max(label_deficit))
}

#[requires(span_height >= 0.0)]
#[ensures(ret <= span_height)]
fn leaf_label_baseline_y(span_height: f32) -> f32 {
    span_height - BLOCK_LABEL_BOTTOM_PADDING
}

#[requires(span_height >= 0.0)]
#[ensures(ret <= span_height)]
fn block_label_baseline_y(is_leaf: bool, span_height: f32) -> f32 {
    if is_leaf {
        leaf_label_baseline_y(span_height)
    } else {
        span_height - NONLEAF_LABEL_BOTTOM_PADDING
    }
}

#[requires(col_span > 0)]
#[ensures(ret >= 0.0)]
fn block_span_width(column_widths: &[f32], col: usize, col_span: usize) -> f32 {
    block_span_extent(column_widths, col, col_span)
}

#[requires(row_span > 0)]
#[ensures(ret >= 0.0)]
fn block_span_height(row_heights: &[f32], row: usize, row_span: usize) -> f32 {
    block_span_extent(row_heights, row, row_span)
}

// Sizing passes tolerate stale/out-of-grid blocks by returning zero extent,
// while PositionedBlocks methods keep stricter caller preconditions.
#[requires(span > 0)]
#[ensures(ret >= 0.0)]
fn block_span_extent(extents: &[f32], start: usize, span: usize) -> f32 {
    if start >= extents.len() {
        return 0.0;
    }
    let end = start.saturating_add(span).min(extents.len());
    extents[start..end].iter().sum::<f32>() + BLOCK_GAP * end.saturating_sub(start + 1) as f32
}

#[requires(true)]
#[ensures(ret >= 0.0)]
fn reference_containment_deficit(reference_bottom: f32, span_height: f32) -> f32 {
    (reference_bottom + REF_PAD_Y - span_height).max(0.0)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|bottoms| bottoms.is_none_or(|value| value.stack >= 0.0)) || ret.is_err())]
fn reference_stack_bottoms<Tooltip, ReferenceTooltip>(
    block: &GentufaBlock<Tooltip, ReferenceTooltip>,
    label_left: f32,
    label_right: f32,
    options: &GentufaSvgOptions,
    measurer: &mut TextMeasurer,
) -> Result<Option<ReferenceStackBottoms>, GentufaExportError> {
    let mut line_sizes = Vec::new();
    let line_advance = TextRole::Reference.font_size() + REF_LINE_GAP;
    for marker in block
        .ref_markers
        .iter()
        .filter(|marker| marker.role == ReferenceMarkerRole::Referent)
    {
        let measured = measurer.measure(
            &reference_label_text(&marker.label),
            TextRole::Reference,
            options.script,
        )?;
        line_sizes.push(measured);
    }
    let mut stack = None;
    let mut overlapping_label = None;
    for (line, size) in line_sizes.iter().enumerate() {
        let line_bottom = reference_line_bottom(line, line_advance, size.baseline_bottom);
        stack = Some(stack.unwrap_or(f32::NEG_INFINITY).max(line_bottom));
        if horizontal_ranges_overlap(REF_PAD_X, REF_PAD_X + size.width, label_left, label_right) {
            overlapping_label = Some(
                overlapping_label
                    .unwrap_or(f32::NEG_INFINITY)
                    .max(line_bottom),
            );
        }
    }
    Ok(stack.map(|stack| ReferenceStackBottoms {
        stack,
        overlapping_label,
    }))
}

#[requires(line_advance >= 0.0)]
#[ensures(ret >= 0.0)]
fn reference_line_bottom(line: usize, line_advance: f32, baseline_bottom: f32) -> f32 {
    REF_PAD_Y + TextRole::Reference.font_size() + line as f32 * line_advance + baseline_bottom
}

#[requires(left_start <= left_end)]
#[requires(right_start <= right_end)]
#[ensures(true)]
fn horizontal_ranges_overlap(
    left_start: f32,
    left_end: f32,
    right_start: f32,
    right_end: f32,
) -> bool {
    left_start < right_end && right_start < left_end
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|height| *height > 0.0) || ret.is_err())]
fn gloss_row_height<Tooltip, ReferenceTooltip>(
    blocks: &[GentufaBlock<Tooltip, ReferenceTooltip>],
    options: &GentufaSvgOptions,
    measurer: &mut TextMeasurer,
    cancellation: &CancellationToken,
) -> Result<f32, GentufaExportError> {
    let mut height = GLOSS_ROW_HEIGHT;
    for block in blocks.iter().filter(|block| block.is_leaf) {
        ensure_diagram_running(cancellation)?;
        if let Some(gloss) = block_gloss_text(block) {
            let measured = measurer.measure(gloss, TextRole::Gloss, options.script)?;
            height = height.max(measured.height + BLOCK_PADDING * 2.0);
        }
    }
    Ok(height)
}

#[requires(!column_widths.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn grow_columns_for_blocks<Tooltip, ReferenceTooltip>(
    column_widths: &mut [f32],
    blocks: &[GentufaBlock<Tooltip, ReferenceTooltip>],
    options: &GentufaSvgOptions,
    measurer: &mut TextMeasurer,
    cancellation: &CancellationToken,
) -> Result<(), GentufaExportError> {
    let mut sorted = blocks.iter().collect::<Vec<_>>();
    sorted.sort_by_key(|block| block.col_span);
    for block in sorted {
        ensure_diagram_running(cancellation)?;
        if block.col >= column_widths.len() {
            continue;
        }
        let required = required_block_width(block, options, measurer)?;
        let span_end = (block.col + block.col_span).min(column_widths.len());
        let current = column_widths[block.col..span_end].iter().sum::<f32>()
            + BLOCK_GAP * span_end.saturating_sub(block.col + 1) as f32;
        if required > current {
            let deficit = required - current;
            let add = deficit / span_end.saturating_sub(block.col).max(1) as f32;
            for width in &mut column_widths[block.col..span_end] {
                *width += add;
            }
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|width| *width > 0.0) || ret.is_err())]
fn required_block_width<Tooltip, ReferenceTooltip>(
    block: &GentufaBlock<Tooltip, ReferenceTooltip>,
    options: &GentufaSvgOptions,
    measurer: &mut TextMeasurer,
) -> Result<f32, GentufaExportError> {
    let label_role = if block.is_leaf {
        TextRole::LeafLabel
    } else {
        TextRole::NonleafLabel
    };
    let mut width = measure_if_not_empty(measurer, &block.label, label_role, options.script)?
        + BLOCK_PADDING * 2.0;
    let referent_width = markers_width(
        measurer,
        block
            .ref_markers
            .iter()
            .filter(|marker| marker.role == ReferenceMarkerRole::Referent),
        options.script,
    )?;
    width = width.max(referent_width + REF_PAD_X * 2.0);
    let reference_text = reference_source_text(block.ref_markers.iter());
    width = width.max(
        measure_if_not_empty(
            measurer,
            &reference_text,
            TextRole::Reference,
            options.script,
        )? + REF_PAD_X * 2.0,
    );
    if options.show_glosses
        && block.is_leaf
        && let Some(gloss) = block_gloss_text(block)
    {
        width = width.max(
            measure_if_not_empty(measurer, gloss, TextRole::Gloss, options.script)?
                + BLOCK_PADDING * 2.0,
        );
    }
    Ok(width.max(MIN_COLUMN_WIDTH))
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|width| *width >= 0.0) || ret.is_err())]
fn measure_if_not_empty(
    measurer: &mut TextMeasurer,
    text: &str,
    role: TextRole,
    script: GentufaScript,
) -> Result<f32, GentufaExportError> {
    if text.is_empty() {
        Ok(0.0)
    } else {
        Ok(measurer.measure(text, role, script)?.width)
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|width| *width >= 0.0) || ret.is_err())]
fn markers_width<'a, ReferenceTooltip: 'a>(
    measurer: &mut TextMeasurer,
    markers: impl Iterator<Item = &'a ReferenceMarker<ReferenceTooltip>>,
    script: GentufaScript,
) -> Result<f32, GentufaExportError> {
    let mut width: f32 = 0.0;
    for marker in markers {
        width = width.max(
            measurer
                .measure(
                    &reference_label_text(&marker.label),
                    TextRole::Reference,
                    script,
                )?
                .width,
        );
    }
    Ok(width)
}

#[requires(true)]
#[ensures(true)]
fn block_gloss_text<Tooltip, ReferenceTooltip>(
    block: &GentufaBlock<Tooltip, ReferenceTooltip>,
) -> Option<&str> {
    block
        .computed_gloss
        .as_deref()
        .or_else(|| block.glosses.first().map(String::as_str))
        .filter(|text| !text.is_empty())
}

#[requires(true)]
#[ensures(true)]
fn reference_source_text<'a, Tooltip: 'a>(
    markers: impl Iterator<Item = &'a ReferenceMarker<Tooltip>>,
) -> String {
    let mut parts = Vec::new();
    for marker in markers.filter(|marker| marker.role == ReferenceMarkerRole::Reference) {
        parts.push("→".to_owned());
        parts.push(reference_label_text(&marker.label));
    }
    parts.join(" ")
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn reference_label_text(label: &ReferenceLabel) -> String {
    let mut output = math_alphanumeric_stem(&label.stem);
    if let Some(occurrence) = label.occurrence {
        output.push_str(&subscript_number(occurrence));
    }
    if let Some(slot) = &label.slot {
        output.push('⟨');
        output.push_str(&reference_slot_display_text(slot));
        output.push('⟩');
    }
    output
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn subscript_number(value: NonZeroUsize) -> String {
    value
        .get()
        .to_string()
        .chars()
        .map(subscript_digit)
        .collect()
}

#[requires(character.is_ascii_digit())]
#[ensures(true)]
fn subscript_digit(character: char) -> char {
    match character {
        '0' => '₀',
        '1' => '₁',
        '2' => '₂',
        '3' => '₃',
        '4' => '₄',
        '5' => '₅',
        '6' => '₆',
        '7' => '₇',
        '8' => '₈',
        '9' => '₉',
        _ => unreachable!("requires ASCII digit"),
    }
}

#[requires(true)]
#[ensures(true)]
fn svg_document<Tooltip, ReferenceTooltip>(
    layout: &GentufaBlocksLayout<Tooltip, ReferenceTooltip>,
    options: &GentufaSvgOptions,
    fonts: GentufaFontData<'_>,
    positioned: &PositionedBlocks,
    measurer: &mut TextMeasurer,
    byte_limit: Option<ByteLimit>,
    cancellation: &CancellationToken,
) -> Result<SvgDocument, GentufaExportError> {
    let budget = byte_limit.map(SvgBudget::new);
    let mut root = SvgElement::new_with_budget(SvgTag::Svg, budget.clone());
    root.attr("xmlns", SVG_NS);
    root.attr("width", &format_float(positioned.width));
    root.attr("height", &format_float(positioned.height));
    root.attr(
        "viewBox",
        &format!(
            "0 0 {} {}",
            format_float(positioned.width),
            format_float(positioned.height)
        ),
    );
    root.attr("role", "img");
    let mut title = SvgElement::new_with_budget(SvgTag::Title, budget.clone());
    title.text(&options.title);
    root.child(title);
    let mut style = SvgElement::new_with_budget(SvgTag::Style, budget.clone());
    style.text(&svg_css(
        options.script,
        fonts,
        byte_limit.unwrap_or(ByteLimit::new(usize::MAX).expect("positive limit")),
    )?);
    root.child(style);
    let mut background = SvgElement::new_with_budget(SvgTag::Rect, budget.clone());
    background.attr("x", "0");
    background.attr("y", "0");
    background.attr("width", &format_float(positioned.width));
    background.attr("height", &format_float(positioned.height));
    background.attr("fill", "#ffffff");
    root.child(background);
    {
        let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "gentufa.document",
        ));
        for block in &layout.blocks {
            ensure_diagram_running(cancellation)?;
            root.child(block_element(
                block,
                options,
                positioned,
                measurer,
                budget.clone(),
            )?);
        }
    }
    if options.show_glosses {
        let _gloss_stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "gentufa.gloss",
        ));
        for block in layout.blocks.iter().filter(|block| block.is_leaf) {
            ensure_diagram_running(cancellation)?;
            if block_gloss_text(block).is_some() {
                root.child(gloss_element(block, options, positioned, budget.clone()));
            }
        }
    }
    Ok(SvgDocument { root })
}

#[requires(true)]
#[ensures(true)]
fn block_element<Tooltip, ReferenceTooltip>(
    block: &GentufaBlock<Tooltip, ReferenceTooltip>,
    options: &GentufaSvgOptions,
    positioned: &PositionedBlocks,
    measurer: &mut TextMeasurer,
    budget: Option<Arc<SvgBudget>>,
) -> Result<SvgElement, GentufaExportError> {
    let x = positioned.col_x(block.col);
    let y = positioned.row_y(block.row);
    let width = positioned.span_width(block.col, block.col_span);
    let height = positioned.span_height(block.row, block.row_span);
    let mut group = SvgElement::new_with_budget(SvgTag::G, budget.clone());
    group.attr("id", &block.block_id);
    if block.role.is_error() {
        group.attr("data-role", "error");
        group.attr(
            "data-error-index",
            &block
                .error_index
                .expect("error blocks carry a diagnostic index")
                .to_string(),
        );
        if let Some(span) = block.span {
            group.attr("data-byte-start", &span.byte_start.to_string());
            group.attr("data-byte-end", &span.byte_end.to_string());
        }
    }
    let mut rect = SvgElement::new_with_budget(SvgTag::Rect, budget.clone());
    rect.attr("x", &format_float(x));
    rect.attr("y", &format_float(y));
    rect.attr("width", &format_float(width));
    rect.attr("height", &format_float(height));
    if block.role.is_error() {
        rect.attr("fill", ERROR_FILL);
        rect.attr("stroke", ERROR_STROKE);
        rect.attr("stroke-width", &format_float(ERROR_STROKE_WIDTH));
    } else {
        rect.attr("fill", &block.color);
    }
    group.child(rect);
    add_referent_text(block, options, &mut group, x, y);
    add_block_label(block, options, &mut group, x, y, width, height);
    add_reference_text(block, options, &mut group, x, y, width, height, measurer)?;
    Ok(group)
}

#[requires(true)]
#[ensures(true)]
fn add_block_label<Tooltip, ReferenceTooltip>(
    block: &GentufaBlock<Tooltip, ReferenceTooltip>,
    options: &GentufaSvgOptions,
    group: &mut SvgElement,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) {
    if block.label.is_empty() {
        return;
    }
    let role = if block.is_leaf {
        TextRole::LeafLabel
    } else {
        TextRole::NonleafLabel
    };
    let baseline_y = if block.is_leaf {
        y + leaf_label_baseline_y(height)
    } else {
        y + height - NONLEAF_LABEL_BOTTOM_PADDING
    };
    let mut text = text_element(role, options.script, &block.label, group.budget.clone());
    text.attr("x", &format_float(x + width / 2.0));
    text.attr("y", &format_float(baseline_y));
    text.attr("text-anchor", "middle");
    text.attr(
        "fill",
        if block.role.is_error() {
            ERROR_INK
        } else {
            INK
        },
    );
    if block.role.is_elided() || block.role.is_error() {
        text.attr("text-decoration", "line-through");
        text.attr("text-decoration-thickness", "0.12em");
    }
    group.child(text);
}

#[requires(true)]
#[ensures(true)]
fn add_referent_text<Tooltip, ReferenceTooltip>(
    block: &GentufaBlock<Tooltip, ReferenceTooltip>,
    options: &GentufaSvgOptions,
    group: &mut SvgElement,
    x: f32,
    y: f32,
) {
    let mut line = 0usize;
    for marker in block
        .ref_markers
        .iter()
        .filter(|marker| marker.role == ReferenceMarkerRole::Referent)
    {
        let mut text = text_element(
            TextRole::Reference,
            options.script,
            &reference_label_text(&marker.label),
            group.budget.clone(),
        );
        text.attr("x", &format_float(x + REF_PAD_X));
        text.attr(
            "y",
            &format_float(
                y + REF_PAD_Y
                    + TextRole::Reference.font_size()
                    + line as f32 * (TextRole::Reference.font_size() + REF_LINE_GAP),
            ),
        );
        text.attr("fill", INK);
        group.child(text);
        line += 1;
    }
}

#[requires(true)]
#[ensures(true)]
fn add_reference_text<Tooltip, ReferenceTooltip>(
    block: &GentufaBlock<Tooltip, ReferenceTooltip>,
    options: &GentufaSvgOptions,
    group: &mut SvgElement,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    measurer: &mut TextMeasurer,
) -> Result<(), GentufaExportError> {
    let text_value = reference_source_text(block.ref_markers.iter());
    if text_value.is_empty() {
        return Ok(());
    }
    let text_size = measurer.measure(&text_value, TextRole::Reference, options.script)?;
    let mut text = text_element(
        TextRole::Reference,
        options.script,
        &text_value,
        group.budget.clone(),
    );
    text.attr("x", &format_float(x + width - REF_PAD_X));
    text.attr(
        "y",
        &format_float(bottom_aligned_text_baseline_y(
            y + height,
            REF_PAD_Y,
            &text_size,
        )),
    );
    text.attr("text-anchor", "end");
    text.attr("fill", INK);
    group.child(text);
    Ok(())
}

#[requires(block_bottom.is_finite())]
#[requires(bottom_padding.is_finite() && bottom_padding >= 0.0)]
#[ensures(ret <= block_bottom)]
fn bottom_aligned_text_baseline_y(
    block_bottom: f32,
    bottom_padding: f32,
    text_size: &TextSize,
) -> f32 {
    block_bottom - bottom_padding - text_size.baseline_bottom
}

#[requires(true)]
#[ensures(true)]
fn gloss_element<Tooltip, ReferenceTooltip>(
    block: &GentufaBlock<Tooltip, ReferenceTooltip>,
    options: &GentufaSvgOptions,
    positioned: &PositionedBlocks,
    budget: Option<Arc<SvgBudget>>,
) -> SvgElement {
    let x = positioned.col_x(block.col);
    let y = positioned.gloss_y();
    let width = positioned.span_width(block.col, block.col_span);
    let height = positioned.gloss_row_height.unwrap_or(GLOSS_ROW_HEIGHT);
    let mut group = SvgElement::new_with_budget(SvgTag::G, budget.clone());
    let mut rect = SvgElement::new_with_budget(SvgTag::Rect, budget.clone());
    rect.attr("x", &format_float(x));
    rect.attr("y", &format_float(y));
    rect.attr("width", &format_float(width));
    rect.attr("height", &format_float(height));
    rect.attr("fill", GLOSS_BG);
    group.child(rect);
    if let Some(gloss) = block_gloss_text(block) {
        let mut text = text_element(TextRole::Gloss, options.script, gloss, group.budget.clone());
        text.attr("x", &format_float(x + BLOCK_PADDING));
        text.attr(
            "y",
            &format_float(y + BLOCK_PADDING + TextRole::Gloss.font_size()),
        );
        text.attr("fill", GLOSS_INK);
        group.child(text);
    }
    group
}

#[requires(!value.is_empty())]
#[ensures(true)]
fn text_element(
    role: TextRole,
    script: GentufaScript,
    value: &str,
    budget: Option<Arc<SvgBudget>>,
) -> SvgElement {
    let mut text = SvgElement::new_with_budget(SvgTag::Text, budget);
    text.attr("font-family", role.font_family(script));
    text.attr("font-size", &format_float(role.font_size()));
    text.attr("font-weight", role.font_weight());
    text.attr("font-style", role.font_style());
    text.attr("dominant-baseline", "alphabetic");
    text.text(value);
    text
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.contains("@font-face") && text.len() <= limit.get()) || ret.is_err())]
fn svg_css(
    script: GentufaScript,
    fonts: GentufaFontData<'_>,
    limit: ByteLimit,
) -> Result<String, GentufaExportError> {
    let crisa = if script == GentufaScript::Zbalermorna {
        crisa_font_face(fonts.crisa, limit)?
    } else {
        String::new()
    };
    // CDN font URLs are deliberate for exported SVGs: broad SVG viewer support
    // for data-URI font embedding is poor, while PNG export is the
    // self-contained output path.
    jbotci_output::budget::bounded_format(format_args!(
        r#"
@font-face {{
  font-family: "Noto Sans";
  src: url("https://cdn.jsdelivr.net/fontsource/fonts/noto-sans:vf@5.2.10/latin-wght-normal.woff2") format("woff2-variations");
  font-weight: 100 900;
  font-style: normal;
}}
@font-face {{
  font-family: "Noto Sans";
  src: url("https://cdn.jsdelivr.net/fontsource/fonts/noto-sans:vf@5.2.10/latin-wght-italic.woff2") format("woff2-variations");
  font-weight: 100 900;
  font-style: italic;
}}
@font-face {{
  font-family: "STIX Two Math";
  src: url("https://fonts.gstatic.com/s/stixtwomath/v12/pONg1hwwL_6M9EkZySr_yteUi1o.ttf") format("truetype");
  font-weight: 400;
  font-style: normal;
}}
@font-face {{
  font-family: "STIX Two Text";
  src: url("https://fonts.gstatic.com/s/stixtwotext/v18/YA9Gr02F12Xkf5whdwKf11l0jbKkeidMTtZ5Yihg2SOY.ttf") format("truetype");
  font-weight: 400;
  font-style: normal;
}}
@font-face {{
  font-family: "STIX Two Text";
  src: url("https://fonts.gstatic.com/s/stixtwotext/v18/YA9Gr02F12Xkf5whdwKf11l0jbKkeidMTtZ5YiiH3iOY.ttf") format("truetype");
  font-weight: 700;
  font-style: normal;
}}{}"#,
        crisa
    ), limit).map_err(|error| export_io_error(error))
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.contains("Crisa") && text.len() <= limit.get()) || ret.is_err())]
fn crisa_font_face(font: Option<&[u8]>, limit: ByteLimit) -> Result<String, GentufaExportError> {
    if let Some(font) = font {
        let encoded = Base64Display::new(font, &base64::engine::general_purpose::STANDARD);
        jbotci_output::budget::bounded_format(
            format_args!(
                r#"
@font-face {{
  font-family: "Crisa";
  src: url("data:font/otf;base64,{encoded}") format("opentype");
  font-weight: 400;
  font-style: normal;
}}"#
            ),
            limit,
        )
        .map_err(export_io_error)
    } else {
        jbotci_output::budget::bounded_format(
            format_args!(
                "{}",
                r#"
@font-face {
  font-family: "Crisa";
  src: local("Crisa");
  font-weight: 400;
  font-style: normal;
}"#
            ),
            limit,
        )
        .map_err(export_io_error)
    }
}

#[requires(true)]
#[ensures(true)]
fn usvg_options(fonts: GentufaFontData<'static>) -> usvg::Options<'static> {
    let mut options = usvg::Options::default();
    options
        .fontdb_mut()
        .load_font_source(fontdb::Source::Binary(Arc::new(fonts.noto_sans)));
    options
        .fontdb_mut()
        .load_font_source(fontdb::Source::Binary(Arc::new(fonts.noto_sans_italic)));
    options
        .fontdb_mut()
        .load_font_source(fontdb::Source::Binary(Arc::new(fonts.stix_two_math)));
    options
        .fontdb_mut()
        .load_font_source(fontdb::Source::Binary(Arc::new(fonts.stix_two_text)));
    options
        .fontdb_mut()
        .load_font_source(fontdb::Source::Binary(Arc::new(fonts.stix_two_text_bold)));
    if let Some(crisa) = fonts.crisa {
        options
            .fontdb_mut()
            .load_font_source(fontdb::Source::Binary(Arc::new(crisa)));
    }
    options.fontdb_mut().set_sans_serif_family("Noto Sans");
    options.font_family = "Noto Sans".to_owned();
    options
}

#[derive(Debug)]
#[invariant(true)]
struct SvgDocument {
    root: SvgElement,
}

impl SvgDocument {
    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret.starts_with("<svg"))]
    fn to_xml(&self) -> String {
        self.to_xml_with_limit(ByteLimit::new(usize::MAX).expect("positive limit"))
            .expect("unrestricted SVG output")
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
    fn to_xml_with_limit(&self, limit: ByteLimit) -> Result<String, GentufaExportError> {
        if self
            .root
            .budget
            .as_ref()
            .is_some_and(|budget| budget.failed.load(std::sync::atomic::Ordering::Relaxed))
        {
            return Err(GentufaExportError::Limit(new!(GentufaLimit::Bytes {
                limit
            })));
        }
        let mut output = OutputBudget::new(limit).writer();
        self.root.write(&mut output).map_err(export_io_error)?;
        Ok(output.into_string().expect("SVG output is UTF-8"))
    }
}

#[derive(Debug)]
#[invariant(true)]
struct SvgElement {
    budget: Option<Arc<SvgBudget>>,
    tag: SvgTag,
    attributes: Vec<SvgAttribute>,
    children: Vec<SvgNode>,
}

impl SvgElement {
    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret.tag == tag)]
    fn new(tag: SvgTag) -> Self {
        Self::new_with_budget(tag, None)
    }

    #[requires(true)]
    #[ensures(ret.tag == tag)]
    fn new_with_budget(tag: SvgTag, budget: Option<Arc<SvgBudget>>) -> Self {
        charge_svg(&budget, tag.name().len().checked_add(3));
        Self {
            budget,
            tag,
            attributes: Vec::new(),
            children: Vec::new(),
        }
    }

    #[requires(!name.is_empty())]
    #[ensures(true)]
    fn attr(&mut self, name: &'static str, value: &str) {
        let bytes = escaped_xml_len(value, true)
            .and_then(|len| len.checked_add(name.len()))
            .and_then(|len| len.checked_add(4));
        if !charge_svg(&self.budget, bytes) {
            return;
        }
        self.attributes.push(SvgAttribute {
            name,
            value: value.to_owned(),
        });
    }

    #[requires(match (&self.budget, &element.budget) { (Some(left), Some(right)) => Arc::ptr_eq(left, right), (None, None) => true, _ => false })]
    #[ensures(true)]
    fn child(&mut self, element: SvgElement) {
        if self.children.is_empty()
            && !charge_svg(&self.budget, self.tag.name().len().checked_add(2))
        {
            return;
        }
        if self
            .budget
            .as_ref()
            .is_some_and(|budget| budget.failed.load(std::sync::atomic::Ordering::Relaxed))
        {
            return;
        }
        self.children.push(SvgNode::Element(element));
    }

    #[requires(true)]
    #[ensures(true)]
    fn text(&mut self, text: &str) {
        let bytes = escaped_xml_len(text, false).and_then(|len| {
            if self.children.is_empty() {
                len.checked_add(self.tag.name().len() + 2)
            } else {
                Some(len)
            }
        });
        if !charge_svg(&self.budget, bytes) {
            return;
        }
        self.children.push(SvgNode::Text(text.to_owned()));
    }

    #[requires(true)]
    #[ensures(true)]
    fn write(&self, writer: &mut BudgetedWriter) -> std::io::Result<()> {
        write!(writer, "<{}", self.tag.name())?;
        for attribute in &self.attributes {
            write!(writer, " {}=\"", attribute.name)?;
            write_escaped_xml(writer, &attribute.value, true)?;
            writer.write_all(b"\"")?;
        }
        if self.children.is_empty() {
            return writer.write_all(b"/>");
        }
        writer.write_all(b">")?;
        for child in &self.children {
            child.write(writer)?;
        }
        write!(writer, "</{}>", self.tag.name())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
enum SvgTag {
    Svg,
    Style,
    Rect,
    Text,
    G,
    Title,
}

impl SvgTag {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn name(self) -> &'static str {
        match self {
            Self::Svg => "svg",
            Self::Style => "style",
            Self::Rect => "rect",
            Self::Text => "text",
            Self::G => "g",
            Self::Title => "title",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
struct SvgAttribute {
    name: &'static str,
    value: String,
}

#[derive(Debug)]
#[invariant(::Element(_) => true)]
#[invariant(::Text(_) => true)]
enum SvgNode {
    Element(SvgElement),
    Text(String),
}

impl SvgNode {
    #[requires(true)]
    #[ensures(true)]
    fn write(&self, writer: &mut BudgetedWriter) -> std::io::Result<()> {
        match self {
            Self::Element(element) => element.write(writer),
            Self::Text(text) => write_escaped_xml(writer, text, false),
        }
    }
}

#[requires(value.is_finite())]
#[ensures(!ret.is_empty())]
fn format_float(value: f32) -> String {
    let mut text = format!("{value:.2}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use jbotci_interrupt::assert_exit_check;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn raster_plan_counts_scaled_pixels_and_rejects_invalid_dimensions() {
        let plan = GentufaRasterPlan::from_dimensions(2.25, 1.25, 2.0, 15).unwrap();
        assert_eq!((plan.width, plan.height), (5, 3));
        assert!(GentufaRasterPlan::from_dimensions(2.25, 1.25, 2.0, 14).is_err());
        for value in [0.0, -1.0, f32::INFINITY, f32::NAN, f32::MAX] {
            assert!(GentufaRasterPlan::from_dimensions(value, 1.0, 2.0, u64::MAX).is_err());
        }
        assert!(GentufaRasterPlan::from_dimensions(1.0, 1.0, 1.0, 0).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn svg_model_and_serialization_have_the_same_exact_byte_boundary() {
        let expected = "<svg a=\"&lt;&amp;&quot;\">😀&lt;&amp;</svg>";
        let limit = ByteLimit::new(expected.len()).unwrap();
        let budget = SvgBudget::new(limit);
        let mut root = SvgElement::new_with_budget(SvgTag::Svg, Some(Arc::clone(&budget)));
        root.attr("a", "<&\"");
        root.text("😀<&");
        assert_eq!(budget.output.remaining(), 0);
        assert_eq!(
            SvgDocument { root }.to_xml_with_limit(limit).unwrap(),
            expected
        );
        let tiny = ByteLimit::new(1).unwrap();
        let mut root = SvgElement::new_with_budget(SvgTag::Svg, Some(SvgBudget::new(tiny)));
        root.attr("a", "this value cannot fit");
        root.text("this value cannot fit");
        assert_eq!(root.attributes.capacity(), 0);
        assert_eq!(root.children.capacity(), 0);
        assert!(SvgDocument { root }.to_xml_with_limit(tiny).is_err());
    }

    #[requires(true)]
    #[ensures(ret.width() == 2 && ret.height() == 1)]
    fn sample_raster() -> tiny_skia::Pixmap {
        let mut pixmap = tiny_skia::Pixmap::new(2, 1).unwrap();
        pixmap
            .data_mut()
            .copy_from_slice(&[128, 0, 0, 128, 0, 64, 0, 64]);
        pixmap
    }

    #[requires(true)]
    #[ensures(true)]
    fn decoded_png(bytes: &[u8]) -> Vec<u8> {
        let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut decoded = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut decoded).unwrap();
        decoded.truncate(info.buffer_size());
        decoded
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn png_stream_obeys_the_exact_limit_and_keeps_the_pixels() {
        let png = encode_png_with_limit(sample_raster(), ByteLimit::new(4096).unwrap()).unwrap();
        assert_eq!(
            encode_png_with_limit(sample_raster(), ByteLimit::new(png.len()).unwrap()).unwrap(),
            png
        );
        assert!(
            encode_png_with_limit(sample_raster(), ByteLimit::new(png.len() - 1).unwrap()).is_err()
        );
        assert_eq!(
            decoded_png(&png),
            decoded_png(&sample_raster().encode_png().unwrap())
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn svg_serialization_escapes_text() {
        let mut root = SvgElement::new(SvgTag::Svg);
        root.attr("xmlns", SVG_NS);
        root.attr("width", "120");
        root.attr("height", "40");
        root.attr("viewBox", "0 0 120 40");
        let mut text = SvgElement::new(SvgTag::Text);
        text.attr("x", "0");
        text.attr("y", "20");
        text.attr("data-test", "a&\"<b");
        text.text("mi <do> & ko");
        root.child(text);
        let svg = SvgDocument { root }.to_xml();
        assert!(svg.contains("data-test=\"a&amp;&quot;&lt;b\""));
        assert!(svg.contains("&lt;do&gt;"));
        assert!(svg.contains("&amp;"));
        let xml = roxmltree::Document::parse(&svg).expect("generated XML parses");
        let _tree = usvg::Tree::from_xmltree(&xml, &usvg_options(EmbeddedGentufaFonts::get()))
            .expect("generated SVG parses");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn text_measurement_returns_nonzero_size() {
        let usvg_options = usvg_options(EmbeddedGentufaFonts::get());
        let mut measurer = TextMeasurer::new(&usvg_options);
        let size = measurer
            .measure("mi klama", TextRole::LeafLabel, GentufaScript::Latin)
            .expect("measurement");
        assert!(size.width > 0.0);
        assert!(size.height > 0.0);
        let math_size = measurer
            .measure("𝑘₁⟨𝟣⟩", TextRole::Reference, GentufaScript::Latin)
            .expect("math reference measurement");
        assert!(math_size.width > 0.0);
        assert!(math_size.height > 0.0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn svg_reference_labels_use_font_cascade_and_styled_slot_text() {
        let block = test_gentufa_block(0, 1, 0).with_data(data! {
            ref_markers: vec![ReferenceMarker {
            role: ReferenceMarkerRole::Referent,
            kind: ReferenceMarkerKind::Sumti,
            label: ReferenceLabel::new(
                "b",
                occurrence(2),
                Some(ReferenceSlotLabel::Modal(vec![
                    "mléca".to_owned(),
                    "be\u{301}rvi".to_owned(),
                ])),
            ),
            source: None,
            tooltip: None,
            }],
        });
        let layout = new!(GentufaBlocksLayout {
            blocks: vec![block],
            max_col: 1,
            max_row: 1,
        });

        let svg = render_gentufa_blocks_svg(
            &layout,
            &GentufaSvgOptions::default(),
            EmbeddedGentufaFonts::get(),
        )
        .expect("svg");

        assert!(svg.contains("font-family=\"STIX Two Text, STIX Two Math, serif\""));
        assert!(svg.contains("font-family: \"STIX Two Math\""));
        assert!(svg.contains("font-family: \"STIX Two Text\""));
        assert!(svg.contains("𝑏₂⟨𝗆𝗅𝖾𝖼𝖺 𝖻𝖾𝗋𝗏𝗂⟩"));
        assert!(!svg.contains("mleca bervi"));
        assert!(!svg.contains("mléca"));
        assert!(!svg.contains('\u{0301}'));
        let xml = roxmltree::Document::parse(&svg).expect("generated XML parses");
        let _tree = usvg::Tree::from_xmltree(&xml, &usvg_options(EmbeddedGentufaFonts::get()))
            .expect("generated SVG parses");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn svg_reference_labels_style_numbered_slot_text_only() {
        let block = test_gentufa_block(0, 1, 0).with_data(data! {
            ref_markers: vec![ReferenceMarker {
            role: ReferenceMarkerRole::Referent,
            kind: ReferenceMarkerKind::Sumti,
            label: ReferenceLabel::new("b", occurrence(2), Some(ReferenceSlotLabel::Numbered(1))),
            source: None,
            tooltip: None,
            }],
        });
        let layout = new!(GentufaBlocksLayout {
            blocks: vec![block],
            max_col: 1,
            max_row: 1,
        });

        let svg = render_gentufa_blocks_svg(
            &layout,
            &GentufaSvgOptions::default(),
            EmbeddedGentufaFonts::get(),
        )
        .expect("svg");

        assert!(svg.contains("𝑏₂⟨𝟣⟩"));
        assert!(!svg.contains("𝑏₂⟨1⟩"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn leaf_label_height_reserves_top_padding_without_references() {
        let options = GentufaSvgOptions::default();
        let usvg_options = usvg_options(EmbeddedGentufaFonts::get());
        let mut measurer = TextMeasurer::new(&usvg_options);
        let mut row_heights = vec![ROW_COMPACT_HEIGHT];
        let blocks = vec![test_gentufa_block(0, 1, 0)];

        grow_rows_for_leaf_labels(
            &mut row_heights,
            &blocks,
            &options,
            &mut measurer,
            &CancellationToken::never(),
        )
        .expect("row growth");

        assert!(row_heights[0] > ROW_COMPACT_HEIGHT);
        let label_size = measurer
            .measure(&blocks[0].label, TextRole::LeafLabel, options.script)
            .expect("label measurement");
        let label_top = leaf_label_baseline_y(row_heights[0]) + label_size.baseline_top;
        assert!(label_top >= BLOCK_PADDING - 0.01);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn outgoing_reference_baseline_keeps_ink_inside_bottom_padding() {
        let usvg_options = usvg_options(EmbeddedGentufaFonts::get());
        let mut measurer = TextMeasurer::new(&usvg_options);
        let text_size = measurer
            .measure("→ 𝑏₃", TextRole::Reference, GentufaScript::Latin)
            .expect("reference measurement");

        let baseline = bottom_aligned_text_baseline_y(ROW_COMPACT_HEIGHT, REF_PAD_Y, &text_size);

        assert!(baseline < ROW_COMPACT_HEIGHT - REF_PAD_Y);
        assert!(baseline + text_size.baseline_bottom <= ROW_COMPACT_HEIGHT - REF_PAD_Y + 0.01);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn single_incoming_reference_grows_single_row_leaf() {
        let options = GentufaSvgOptions::default();
        let usvg_options = usvg_options(EmbeddedGentufaFonts::get());
        let mut measurer = TextMeasurer::new(&usvg_options);
        let mut row_heights = vec![ROW_COMPACT_HEIGHT];
        let column_widths = vec![MIN_COLUMN_WIDTH];
        let block = test_gentufa_block(0, 1, 0).with_data(data! {
            ref_markers: vec![ReferenceMarker {
            role: ReferenceMarkerRole::Referent,
            kind: ReferenceMarkerKind::Reference,
            label: ReferenceLabel::new(
                "b",
                occurrence(1),
                Some(ReferenceSlotLabel::Modal(vec![
                    "mleca".to_owned(),
                    "bervi".to_owned(),
                ])),
            ),
            source: None,
            tooltip: None,
            }],
        });
        let blocks = vec![block];

        grow_rows_for_references(
            &mut row_heights,
            &column_widths,
            &blocks,
            &options,
            &mut measurer,
            &CancellationToken::never(),
        )
        .expect("row growth");

        assert!(row_heights[0] > ROW_COMPACT_HEIGHT);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn single_incoming_reference_does_not_grow_spanning_leaf() {
        let options = GentufaSvgOptions::default();
        let usvg_options = usvg_options(EmbeddedGentufaFonts::get());
        let mut measurer = TextMeasurer::new(&usvg_options);
        let mut row_heights = vec![ROW_COMPACT_HEIGHT; 3];
        let column_widths = vec![MIN_COLUMN_WIDTH];
        let blocks = vec![test_gentufa_block(0, 3, 1)];

        grow_rows_for_references(
            &mut row_heights,
            &column_widths,
            &blocks,
            &options,
            &mut measurer,
            &CancellationToken::never(),
        )
        .expect("row growth");

        assert_eq!(row_heights, vec![ROW_COMPACT_HEIGHT; 3]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn horizontally_separate_incoming_references_do_not_grow_nonleaf_row() {
        let options = GentufaSvgOptions::default();
        let usvg_options = usvg_options(EmbeddedGentufaFonts::get());
        let mut measurer = TextMeasurer::new(&usvg_options);
        let mut row_heights = vec![ROW_COMPACT_HEIGHT];
        let column_widths = vec![MIN_COLUMN_WIDTH; 3];
        let blocks = vec![test_wide_nonleaf_block(0, 1, 3, 2)];

        grow_rows_for_references(
            &mut row_heights,
            &column_widths,
            &blocks,
            &options,
            &mut measurer,
            &CancellationToken::never(),
        )
        .expect("row growth");

        assert_eq!(row_heights, vec![ROW_COMPACT_HEIGHT]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn horizontally_separate_incoming_references_grow_to_stay_inside_nonleaf_block() {
        let options = GentufaSvgOptions::default();
        let usvg_options = usvg_options(EmbeddedGentufaFonts::get());
        let mut measurer = TextMeasurer::new(&usvg_options);
        let mut row_heights = vec![ROW_COMPACT_HEIGHT];
        let column_widths = vec![MIN_COLUMN_WIDTH; 3];
        let blocks = vec![test_wide_nonleaf_block(0, 1, 3, 3)];

        grow_rows_for_references(
            &mut row_heights,
            &column_widths,
            &blocks,
            &options,
            &mut measurer,
            &CancellationToken::never(),
        )
        .expect("row growth");

        assert!(row_heights[0] > ROW_COMPACT_HEIGHT);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn many_incoming_references_grow_only_spanning_leaf_bottom_row() {
        let options = GentufaSvgOptions::default();
        let usvg_options = usvg_options(EmbeddedGentufaFonts::get());
        let mut measurer = TextMeasurer::new(&usvg_options);
        let mut row_heights = vec![ROW_COMPACT_HEIGHT; 3];
        let column_widths = vec![MIN_COLUMN_WIDTH];
        let blocks = vec![test_gentufa_block(0, 3, 12)];

        grow_rows_for_references(
            &mut row_heights,
            &column_widths,
            &blocks,
            &options,
            &mut measurer,
            &CancellationToken::never(),
        )
        .expect("row growth");

        assert_eq!(row_heights[0], ROW_COMPACT_HEIGHT);
        assert_eq!(row_heights[1], ROW_COMPACT_HEIGHT);
        assert!(row_heights[2] > ROW_COMPACT_HEIGHT);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn png_render_has_magic_header() {
        let layout: GentufaBlocksLayout<(), ()> = new!(GentufaBlocksLayout {
            blocks: vec![new!(GentufaBlock {
                compound_kind: None,
                block_id: "n1".to_owned(),
                parent_block_id: None,
                node_ids: vec![1],
                label: "mi".to_owned(),
                is_leaf: true,
                role: GentufaBlockRole::Normal,
                error_index: None,
                token_kind: Some(WordKind::Cmavo),
                ref_markers: Vec::new(),
                span: None,
                node_types: Vec::new(),
                ancestors: Vec::new(),
                col: 0,
                col_span: 1,
                row: 0,
                row_span: 1,
                color: "#ffffff".to_owned(),
                word_key: None,
                raw_text: "mi".to_owned(),
                display_text: "mi".to_owned(),
                glosses: Vec::new(),
                definition: None,
                computed_gloss: None,
                tooltip: None::<()>,
            })],
            max_col: 1,
            max_row: 1,
        });
        let fonts = EmbeddedGentufaFonts::get();
        let svg =
            render_gentufa_blocks_svg(&layout, &GentufaSvgOptions::default(), fonts).expect("svg");
        let xml = roxmltree::Document::parse(&svg).expect("generated SVG XML");
        let svg_root = xml.root_element();
        let svg_width = svg_root
            .attribute("width")
            .expect("SVG width")
            .parse::<f32>()
            .expect("SVG width number");
        let svg_height = svg_root
            .attribute("height")
            .expect("SVG height")
            .parse::<f32>()
            .expect("SVG height number");
        let png =
            render_gentufa_blocks_png(&layout, &GentufaPngOptions::default(), fonts).expect("png");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let width = u32::from_be_bytes(png[16..20].try_into().expect("png width bytes"));
        let height = u32::from_be_bytes(png[20..24].try_into().expect("png height bytes"));
        assert_eq!(width, (svg_width * DEFAULT_GENTUFA_PNG_SCALE).ceil() as u32);
        assert_eq!(
            height,
            (svg_height * DEFAULT_GENTUFA_PNG_SCALE).ceil() as u32
        );
    }

    #[requires(row_span > 0)]
    #[ensures(ret.row == row)]
    fn test_gentufa_block(row: usize, row_span: usize, incoming_count: usize) -> GentufaBlock<()> {
        new!(GentufaBlock {
            compound_kind: None,
            block_id: format!("test-{row}"),
            parent_block_id: None,
            node_ids: Vec::new(),
            label: "ny".to_owned(),
            is_leaf: true,
            role: GentufaBlockRole::Normal,
            error_index: None,
            token_kind: Some(WordKind::Cmavo),
            ref_markers: (0..incoming_count).map(test_reference_marker).collect(),
            span: None,
            node_types: Vec::new(),
            ancestors: Vec::new(),
            col: 0,
            col_span: 1,
            row,
            row_span,
            color: "#ffffff".to_owned(),
            word_key: None,
            raw_text: "ny".to_owned(),
            display_text: "ny".to_owned(),
            glosses: Vec::new(),
            definition: None,
            computed_gloss: None,
            tooltip: None,
        })
    }

    #[requires(row_span > 0)]
    #[requires(col_span > 0)]
    #[ensures(ret.row == row)]
    fn test_wide_nonleaf_block(
        row: usize,
        row_span: usize,
        col_span: usize,
        incoming_count: usize,
    ) -> GentufaBlock<()> {
        new!(GentufaBlock {
            compound_kind: None,
            block_id: format!("wide-{row}"),
            parent_block_id: None,
            node_ids: Vec::new(),
            label: "Cei".to_owned(),
            is_leaf: false,
            role: GentufaBlockRole::Normal,
            error_index: None,
            token_kind: None,
            ref_markers: (0..incoming_count).map(test_reference_marker).collect(),
            span: None,
            node_types: Vec::new(),
            ancestors: Vec::new(),
            col: 0,
            col_span,
            row,
            row_span,
            color: "#ffffff".to_owned(),
            word_key: None,
            raw_text: "cei".to_owned(),
            display_text: String::new(),
            glosses: Vec::new(),
            definition: None,
            computed_gloss: None,
            tooltip: None,
        })
    }

    #[requires(true)]
    #[ensures(ret.role == ReferenceMarkerRole::Referent)]
    fn test_reference_marker(index: usize) -> ReferenceMarker {
        ReferenceMarker {
            role: ReferenceMarkerRole::Referent,
            kind: ReferenceMarkerKind::Reference,
            label: ReferenceLabel::new("b", occurrence(index + 1), None),
            source: None,
            tooltip: None,
        }
    }

    #[requires(value > 0)]
    #[ensures(ret.is_some())]
    fn occurrence(value: usize) -> Option<NonZeroUsize> {
        NonZeroUsize::new(value)
    }

    /// A flag set before layout must not return an SVG. The same block with a
    /// clear flag does. The pixel cap still bounds a raster that cannot stop
    /// inside `resvg`; this test is the flag, not that cap.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cancellation_stops_svg_export_before_it_returns_a_document() {
        let layout = new!(GentufaBlocksLayout {
            blocks: vec![test_gentufa_block(0, 1, 0)],
            max_col: 1,
            max_row: 1,
        });
        let limits = new!(GentufaRenderLimits {
            max_blocks: 8,
            max_columns: 8,
            max_pixels: 4_000_000,
            max_bytes: 4_000_000,
        });
        let options = GentufaSvgOptions::default();
        let fonts = EmbeddedGentufaFonts::get();
        let svg = render_gentufa_blocks_svg_with_limits(
            &layout,
            &options,
            fonts,
            limits,
            &CancellationToken::never(),
        )
        .expect("a clear flag renders svg");
        assert!(svg.contains("<svg"));

        let source = jbotci_interrupt::CancellationSource::new();
        source.cancel();
        let stopped = render_gentufa_blocks_svg_with_limits(
            &layout,
            &options,
            fonts,
            limits,
            &source.token(),
        );
        assert!(matches!(stopped, Err(GentufaExportError::Interrupted)));
    }

    /// A root above one leaf. Glosses stay on, so both gloss loops run.
    /// Two roots, or a leaf that stops short of the bottom row, violate the
    /// layout invariant.
    #[requires(true)]
    #[ensures(ret.max_row == 2 && ret.blocks.len() == 2)]
    fn two_row_layout() -> GentufaBlocksLayout<()> {
        let root = test_wide_nonleaf_block(0, 1, 1, 0);
        let leaf = test_gentufa_block(1, 1, 0).with_data(data! {
            parent_block_id: Some(root.block_id.clone()),
        });
        new!(GentufaBlocksLayout {
            blocks: vec![root, leaf],
            max_col: 1,
            max_row: 2,
        })
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_late_trip_stops_inside_svg_and_before_png_raster() {
        let layout = two_row_layout();
        let limits = new!(GentufaRenderLimits {
            max_blocks: 8,
            max_columns: 8,
            max_pixels: 4_000_000,
            max_bytes: 4_000_000,
        });
        let options = GentufaSvgOptions::default();
        assert!(options.show_glosses);
        let png_options = GentufaPngOptions::default();
        let fonts = EmbeddedGentufaFonts::get();
        let svg = assert_exit_check(
            |token| render_gentufa_blocks_svg_with_limits(&layout, &options, fonts, limits, token),
            |error| matches!(error, GentufaExportError::Interrupted),
        );
        assert!(svg.contains("<svg"));
        let png = assert_exit_check(
            |token| {
                render_gentufa_blocks_png_with_limits(&layout, &png_options, fonts, limits, token)
            },
            |error| matches!(error, GentufaExportError::Interrupted),
        );
        assert!(!png.is_empty());
    }

    /// One root over 48 leaf blocks in a 48 by 2 grid. Each leaf reaches a
    /// diagram checkpoint in layout and in the document walk.
    #[requires(true)]
    #[ensures(ret.blocks.len() == 49)]
    fn many_block_layout() -> GentufaBlocksLayout<()> {
        let root = test_wide_nonleaf_block(0, 1, 48, 0);
        let root_id = root.block_id.clone();
        let mut blocks = vec![root];
        blocks.extend((0..48).map(|col| {
            test_gentufa_block(1, 1, 0).with_data(data! {
                block_id: format!("test-{col}"),
                parent_block_id: Some(root_id.clone()),
                col: col,
            })
        }));
        new!(GentufaBlocksLayout {
            blocks,
            max_col: 48,
            max_row: 2,
        })
    }

    /// Cancellation inside each render stage, through the export entries.
    ///
    /// The stage observer cancels the real source inside a named stage.
    /// Each case asserts that the trigger fired, that a work checkpoint
    /// in that stage saw the root flag, and that the render returned its
    /// interrupted result instead of a finished document.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_inside_svg_and_png_rendering() {
        let layout = many_block_layout();
        let limits = new!(GentufaRenderLimits {
            max_blocks: 64,
            max_columns: 64,
            max_pixels: 4_000_000,
            max_bytes: 4_000_000,
        });
        let options = GentufaSvgOptions::default();
        let fonts = EmbeddedGentufaFonts::get();
        for stage_name in ["gentufa.layout", "gentufa.document", "gentufa.gloss"] {
            let stage = jbotci_interrupt::CancellationStage::new(stage_name);
            let source = jbotci_interrupt::CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            observer.arm_at_first_work(&source, stage);
            let svg =
                render_gentufa_blocks_svg_with_limits(&layout, &options, fonts, limits, &token);
            assert!(observer.trigger_fired(), "{stage_name} trigger must fire");
            assert!(
                observer.work_saw(stage, &token),
                "{stage_name} work must see the root flag"
            );
            assert!(
                matches!(svg, Err(GentufaExportError::Interrupted)),
                "{stage_name} must return the interrupted result"
            );
        }
        let png_options = GentufaPngOptions::default();
        for stage_name in ["gentufa.layout", "gentufa.document"] {
            let stage = jbotci_interrupt::CancellationStage::new(stage_name);
            let source = jbotci_interrupt::CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            observer.arm_at_first_work(&source, stage);
            let png =
                render_gentufa_blocks_png_with_limits(&layout, &png_options, fonts, limits, &token);
            assert!(observer.trigger_fired(), "{stage_name} trigger must fire");
            assert!(
                observer.work_saw(stage, &token),
                "{stage_name} work must see the root flag"
            );
            assert!(
                matches!(png, Err(GentufaExportError::Interrupted)),
                "{stage_name} must stop the png render before the raster"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn render_poll_budget_counts_exact_visits_and_panics_at_its_exact_cap() {
        let layout = two_row_layout();
        let limits = new!(GentufaRenderLimits {
            max_blocks: 8,
            max_columns: 8,
            max_pixels: 4_000_000,
            max_bytes: 4_000_000,
        });
        let options = GentufaSvgOptions::default();
        let fonts = EmbeddedGentufaFonts::get();
        let never = CancellationToken::never();

        let (svg, exact_visits) = with_render_poll_budget(usize::MAX, || {
            render_gentufa_blocks_svg_with_limits(&layout, &options, fonts, limits, &never)
        });
        assert!(svg.expect("uncapped render").contains("<svg"));
        assert!(
            exact_visits >= 2,
            "two-row layout must visit multiple render polls"
        );

        let (at_cap, capped_visits) = with_render_poll_budget(exact_visits, || {
            render_gentufa_blocks_svg_with_limits(&layout, &options, fonts, limits, &never)
        });
        assert!(at_cap.expect("render at exact cap").contains("<svg"));
        assert_eq!(capped_visits, exact_visits);

        let mut finished_past_cap = false;
        let below_cap = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = with_render_poll_budget(exact_visits - 1, || {
                let rendered =
                    render_gentufa_blocks_svg_with_limits(&layout, &options, fonts, limits, &never);
                finished_past_cap = true;
                rendered
            });
        }))
        .expect_err("one below exact cap must panic in flight");
        assert!(
            !finished_past_cap,
            "render poll cap must panic inside note_render_poll before finishing"
        );
        let below_cap_message =
            jbotci_interrupt::panic_message(below_cap.as_ref(), "render poll cap panic");
        assert_eq!(
            below_cap_message,
            format!(
                "render poll budget exceeded: {exact_visits} > {}",
                exact_visits - 1
            )
        );

        let zero_cap = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = with_render_poll_budget(0, || {
                render_gentufa_blocks_svg_with_limits(&layout, &options, fonts, limits, &never)
            });
        }))
        .expect_err("zero cap must panic on the first render poll");
        let zero_cap_message =
            jbotci_interrupt::panic_message(zero_cap.as_ref(), "zero render poll cap panic");
        assert_eq!(zero_cap_message, "render poll budget exceeded: 1 > 0");

        let (restored, restored_visits) = with_render_poll_budget(exact_visits, || {
            render_gentufa_blocks_svg_with_limits(&layout, &options, fonts, limits, &never)
        });
        assert!(restored.expect("restored render").contains("<svg"));
        assert_eq!(restored_visits, exact_visits);
        eprintln!(
            "RENDER_POLL_CAP_PROOF exact_visits={exact_visits} below_cap_panic=\"{below_cap_message}\" zero_cap_panic=\"{zero_cap_message}\""
        );
    }
}

#[requires(true)]
#[ensures(true)]
fn export_io_error(error: std::io::Error) -> GentufaExportError {
    match output_limit_cause(&error) {
        Some(limit) => GentufaExportError::Limit(new!(GentufaLimit::Bytes { limit })),
        None => GentufaExportError::Png(error.to_string()),
    }
}
#[requires(true)]
#[ensures(true)]
fn output_limit_cause(error: &(dyn std::error::Error + 'static)) -> Option<ByteLimit> {
    if let Some(error) = error.downcast_ref::<jbotci_output::budget::OutputLimitError>() {
        return Some(error.limit);
    }
    if let Some(inner) = error
        .downcast_ref::<std::io::Error>()
        .and_then(std::io::Error::get_ref)
    {
        return output_limit_cause(inner);
    }
    error.source().and_then(output_limit_cause)
}
#[requires(true)]
#[ensures(true)]
fn export_png_error(error: png::EncodingError) -> GentufaExportError {
    match output_limit_cause(&error) {
        Some(limit) => GentufaExportError::Limit(new!(GentufaLimit::Bytes { limit })),
        None => GentufaExportError::Png(error.to_string()),
    }
}

/// Use the encoded SVG dimensions so the plan matches the PNG renderer exactly.
#[requires(true)]
#[ensures(true)]
pub fn checked_svg_raster_plan(
    svg: &str,
    scale: f32,
    max_pixels: u64,
) -> Result<GentufaRasterPlan, GentufaExportError> {
    let xml = roxmltree::Document::parse(svg)
        .map_err(|error| GentufaExportError::Xml(error.to_string()))?;
    let root = xml.root_element();
    let width = root
        .attribute("width")
        .and_then(|width| width.parse::<f32>().ok())
        .ok_or(GentufaExportError::InvalidSize)?;
    let height = root
        .attribute("height")
        .and_then(|height| height.parse::<f32>().ok())
        .ok_or(GentufaExportError::InvalidSize)?;
    GentufaRasterPlan::from_dimensions(width, height, scale, max_pixels)
}
