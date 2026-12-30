use jbotci_source::Utf16Offset;

use super::*;

mod overlay;
pub(super) use overlay::diagnostic_overlay_fragments;

#[invariant(self.errors <= usize::MAX - self.warnings)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DiagnosticCounts {
    pub(super) errors: usize,
    pub(super) warnings: usize,
}

#[invariant(::Primary { diagnostic_index } => true)]
#[invariant(::Context { diagnostic_index, label_index } => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ActiveDiagnosticTarget {
    Primary {
        diagnostic_index: usize,
    },
    Context {
        diagnostic_index: usize,
        label_index: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
pub(super) enum DiagnosticOverlayRole {
    Primary,
    ActivePrimary,
    ActivePrimaryWithContext,
    ActiveContextPrefix,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
pub(super) struct DiagnosticOverlayMark {
    pub(super) diagnostic_index: usize,
    pub(super) role: DiagnosticOverlayRole,
}

#[invariant(self.class_name.split_whitespace().next().is_some())]
#[invariant(self.diagnostic_index.is_none() || css_class_contains(&self.class_name, "has-diagnostic"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DiagnosticOverlayFragment {
    pub(super) text: String,
    pub(super) class_name: String,
    pub(super) source_start: Utf16Offset,
    pub(super) diagnostic_index: Option<usize>,
}

#[invariant(self.x.is_finite())]
#[invariant(self.y.is_finite())]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct DiagnosticInputTooltip {
    pub(super) diagnostic_index: usize,
    pub(super) x: f64,
    pub(super) y: f64,
}

#[invariant(!self.text.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DiagnosticTextRenderPart {
    pub(super) role: DiagnosticTextRole,
    pub(super) text: String,
    pub(super) link: Option<DiagnosticTextLink>,
}

#[invariant(!label.primary)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DiagnosticContextLabel<'a> {
    pub(super) label_index: usize,
    pub(super) label: &'a DiagnosticLabel,
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_gentufa_diagnostic_overlay(
    source: &IndexedSource<'static>,
    diagnostics: &[Diagnostic],
    active_diagnostic: Option<ActiveDiagnosticTarget>,
    diagnostic_tooltip: Signal<Option<DiagnosticInputTooltip>>,
) -> Element {
    if diagnostics.is_empty() {
        return rsx! {};
    }
    let fragments = diagnostic_overlay_fragments(source, diagnostics, active_diagnostic);
    let source = source.clone();
    rsx! {
        div {
            class: "gentufa-text-overlay",
            aria_hidden: "true",
            onmousedown: move |event| {
                event.prevent_default();
                let coordinates = event.data().client_coordinates();
                place_gentufa_textarea_caret_from_overlay_click(&source, coordinates.x, coordinates.y);
            },
            for fragment in fragments.iter() {
                { render_gentufa_diagnostic_overlay_fragment(
                    fragment,
                    diagnostic_tooltip,
                ) }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_gentufa_diagnostic_overlay_fragment(
    fragment: &DiagnosticOverlayFragment,
    diagnostic_tooltip: Signal<Option<DiagnosticInputTooltip>>,
) -> Element {
    let diagnostic_index = fragment.diagnostic_index;
    let source_start = fragment.source_start.0;
    let mut over_tooltip = diagnostic_tooltip;
    let mut enter_tooltip = diagnostic_tooltip;
    let mut move_tooltip = diagnostic_tooltip;
    let mut out_tooltip = diagnostic_tooltip;
    let mut leave_tooltip = diagnostic_tooltip;
    rsx! {
        span {
            class: "{fragment.class_name}",
            "data-selection-start": "{source_start}",
            onmouseover: move |event| {
                if let Some(diagnostic_index) = diagnostic_index {
                    let coordinates = event.data().client_coordinates();
                    over_tooltip.set(Some(new!(DiagnosticInputTooltip {
                        diagnostic_index,
                        x: coordinates.x,
                        y: coordinates.y,
                    })));
                }
            },
            onmouseenter: move |event| {
                if let Some(diagnostic_index) = diagnostic_index {
                    let coordinates = event.data().client_coordinates();
                    enter_tooltip.set(Some(new!(DiagnosticInputTooltip {
                        diagnostic_index,
                        x: coordinates.x,
                        y: coordinates.y,
                    })));
                }
            },
            onmousemove: move |event| {
                if let Some(diagnostic_index) = diagnostic_index {
                    let coordinates = event.data().client_coordinates();
                    move_tooltip.set(Some(new!(DiagnosticInputTooltip {
                        diagnostic_index,
                        x: coordinates.x,
                        y: coordinates.y,
                    })));
                }
            },
            onmouseout: move |_| {
                if diagnostic_index.is_some() {
                    out_tooltip.set(None);
                }
            },
            onmouseleave: move |_| {
                if diagnostic_index.is_some() {
                    leave_tooltip.set(None);
                }
            },
            "{fragment.text}"
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_gentufa_diagnostic_input_tooltip(
    tooltip: Option<DiagnosticInputTooltip>,
    diagnostics: &[Diagnostic],
    source: &IndexedSource<'_>,
    active_diagnostic: Signal<Option<ActiveDiagnosticTarget>>,
    pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
    base_path: &str,
    orthography: GentufaOrthography,
) -> Element {
    let Some(tooltip) = tooltip else {
        return rsx! {};
    };
    let Some(diagnostic) = diagnostics.get(tooltip.diagnostic_index) else {
        return rsx! {};
    };
    let style = format!(
        "--diagnostic-tooltip-x: {:.2}px; --diagnostic-tooltip-y: {:.2}px;",
        tooltip.x, tooltip.y
    );
    rsx! {
        div { class: "gentufa-diagnostic-input-tooltip", style: "{style}",
            { render_page_find_node(
                &diagnostic_card_view(
                    tooltip.diagnostic_index,
                    diagnostic,
                    source,
                    active_diagnostic,
                    pending_cukta_scroll,
                    base_path,
                    orthography,
                ),
                &PageFindPaint::default(),
            ) }
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[invariant(true)]
struct TextareaOffset(u32);

#[cfg(target_arch = "wasm32")]
impl TextareaOffset {
    #[requires(true)]
    #[ensures(ret.0 as usize <= offset.0)]
    fn from_source(source: &IndexedSource<'_>, offset: Utf16Offset) -> Self {
        let byte_end = source.clamp_utf16(offset).byte.0;
        let crlf_count = source.text()[..byte_end].matches("\r\n").count();
        // Count complete pairs in the prefix. Keep the exact UTF-16 position
        // if the browser supplies an offset inside a surrogate pair.
        let units = offset.0.min(source.utf16_count()) - crlf_count;
        Self(u32::try_from(units).unwrap_or(u32::MAX))
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
fn place_gentufa_textarea_caret_from_overlay_click(source: &IndexedSource<'_>, x: f64, y: f64) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Some(source_offset) = diagnostic_overlay_source_offset_from_point(&document, x, y) else {
        return;
    };
    let Some(textarea) = document
        .get_element_by_id("gentufa-text")
        .and_then(|element| element.dyn_into::<web_sys::HtmlTextAreaElement>().ok())
    else {
        return;
    };
    let selection = TextareaOffset::from_source(source, source_offset);
    let _ = textarea.focus();
    let _ = textarea.set_selection_range(selection.0, selection.0);
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
fn place_gentufa_textarea_caret_from_overlay_click(_source: &IndexedSource<'_>, _x: f64, _y: f64) {}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
fn diagnostic_overlay_source_offset_from_point(
    document: &web_sys::Document,
    x: f64,
    y: f64,
) -> Option<Utf16Offset> {
    diagnostic_overlay_caret_position_offset_from_point(document, x, y)
        .or_else(|| diagnostic_overlay_caret_range_offset_from_point(document, x, y))
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
fn diagnostic_overlay_caret_position_offset_from_point(
    document: &web_sys::Document,
    x: f64,
    y: f64,
) -> Option<Utf16Offset> {
    let document_value = document.as_ref();
    let function = js_sys::Reflect::get(
        document_value,
        &wasm_bindgen::JsValue::from_str("caretPositionFromPoint"),
    )
    .ok()?
    .dyn_into::<js_sys::Function>()
    .ok()?;
    let position = function
        .call2(
            document_value,
            &wasm_bindgen::JsValue::from_f64(x),
            &wasm_bindgen::JsValue::from_f64(y),
        )
        .ok()?;
    if position.is_null() || position.is_undefined() {
        return None;
    }
    let node = js_sys::Reflect::get(&position, &wasm_bindgen::JsValue::from_str("offsetNode"))
        .ok()?
        .dyn_into::<web_sys::Node>()
        .ok()?;
    let offset = js_sys::Reflect::get(&position, &wasm_bindgen::JsValue::from_str("offset"))
        .ok()?
        .as_f64()? as u32;
    diagnostic_overlay_source_offset_from_node_offset(node, offset)
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
fn diagnostic_overlay_caret_range_offset_from_point(
    document: &web_sys::Document,
    x: f64,
    y: f64,
) -> Option<Utf16Offset> {
    let document_value = document.as_ref();
    let function = js_sys::Reflect::get(
        document_value,
        &wasm_bindgen::JsValue::from_str("caretRangeFromPoint"),
    )
    .ok()?
    .dyn_into::<js_sys::Function>()
    .ok()?;
    let range = function
        .call2(
            document_value,
            &wasm_bindgen::JsValue::from_f64(x),
            &wasm_bindgen::JsValue::from_f64(y),
        )
        .ok()?;
    if range.is_null() || range.is_undefined() {
        return None;
    }
    let node = js_sys::Reflect::get(&range, &wasm_bindgen::JsValue::from_str("startContainer"))
        .ok()?
        .dyn_into::<web_sys::Node>()
        .ok()?;
    let offset = js_sys::Reflect::get(&range, &wasm_bindgen::JsValue::from_str("startOffset"))
        .ok()?
        .as_f64()? as u32;
    diagnostic_overlay_source_offset_from_node_offset(node, offset)
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
fn diagnostic_overlay_source_offset_from_node_offset(
    node: web_sys::Node,
    offset: u32,
) -> Option<Utf16Offset> {
    let mut element = node
        .dyn_ref::<web_sys::Element>()
        .cloned()
        .or_else(|| node.parent_element());
    while let Some(current) = element {
        if let Some(start) = current
            .get_attribute("data-selection-start")
            .and_then(|value| value.parse::<usize>().ok())
        {
            let local_offset = if node.node_type() == web_sys::Node::ELEMENT_NODE {
                // An element hit counts child nodes. A text hit counts UTF-16 units.
                let children = node.child_nodes();
                (0..offset.min(children.length()))
                    .filter_map(|index| children.item(index))
                    .filter(|child| child.node_type() != web_sys::Node::COMMENT_NODE)
                    .filter_map(|child| child.text_content())
                    .map(|text| text.encode_utf16().count())
                    .sum()
            } else {
                offset as usize
            };
            return Some(Utf16Offset(start.saturating_add(local_offset)));
        }
        element = current.parent_element();
    }
    None
}

#[requires(true)]
#[ensures(true)]
pub(super) fn current_gentufa_input_diagnostics<'a>(
    input_text: &str,
    result: &'a GentufaWebResult,
    source: Option<&IndexedSource<'_>>,
) -> &'a [Diagnostic] {
    if diagnostics_decorate_current_input(input_text, source) {
        gentufa_result_diagnostics(result)
    } else {
        &[]
    }
}

#[requires(true)]
#[ensures(ret -> source.is_some())]
pub(super) fn diagnostics_decorate_current_input(
    input_text: &str,
    source: Option<&IndexedSource<'_>>,
) -> bool {
    source.is_some_and(|source| source.text() == input_text)
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gentufa_result_diagnostics(result: &GentufaWebResult) -> &[Diagnostic] {
    match result {
        GentufaWebResult::Blank => &[],
        GentufaWebResult::Success(success) => &success.diagnostics,
        GentufaWebResult::Error(error) => &error.diagnostics,
    }
}

#[requires(true)]
#[ensures(ret.errors + ret.warnings >= diagnostics.len() || fallback_error.is_some())]
pub(super) fn diagnostic_counts(
    diagnostics: &[Diagnostic],
    fallback_error: Option<&str>,
) -> DiagnosticCounts {
    if diagnostics.is_empty() && fallback_error.is_some() {
        return new!(DiagnosticCounts {
            errors: 1,
            warnings: 0,
        });
    }
    let mut errors = 0;
    let mut warnings = 0;
    for diagnostic in diagnostics {
        match diagnostic.severity {
            DiagnosticSeverity::Error => errors += 1,
            DiagnosticSeverity::Warning | DiagnosticSeverity::Advice => warnings += 1,
        }
    }
    new!(DiagnosticCounts { errors, warnings })
}

#[requires(true)]
#[ensures(ret.contains("Diagnostics"))]
pub(super) fn diagnostic_pane_title(counts: DiagnosticCounts) -> String {
    format!(
        "Diagnostics: {}, {}",
        plural_count(counts.errors, "error", "errors"),
        plural_count(counts.warnings, "warning", "warnings")
    )
}

#[requires(!singular.is_empty())]
#[requires(!plural.is_empty())]
#[ensures(!ret.is_empty())]
pub(super) fn plural_count(count: usize, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {plural}")
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn diagnostics_toggle_label(open: bool) -> &'static str {
    if open { "Hide" } else { "Show" }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn diagnostic_card_class(diagnostic: &Diagnostic) -> String {
    class_names(
        "gentufa-diagnostic-card",
        &[
            ("is-error", diagnostic.severity == DiagnosticSeverity::Error),
            (
                "is-warning",
                diagnostic.severity != DiagnosticSeverity::Error,
            ),
        ],
    )
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn diagnostic_severity_text(severity: DiagnosticSeverity) -> &'static str {
    match severity {
        DiagnosticSeverity::Error => "error",
        DiagnosticSeverity::Warning => "warning",
        DiagnosticSeverity::Advice => "advice",
    }
}

#[requires(true)]
#[ensures(ret.line > 0)]
#[ensures(ret.column > 0)]
pub(super) fn diagnostic_label_location(
    source: &IndexedSource<'_>,
    label: &DiagnosticLabel,
) -> LineColumn {
    source.lf_location(ScalarOffset(label.span.char_start))
}

#[requires(true)]
#[ensures(true)]
pub(super) fn diagnostic_primary_detail_parts(
    diagnostic: &Diagnostic,
) -> Vec<DiagnosticTextRenderPart> {
    let label = diagnostic.primary_label();
    if label.message != diagnostic.message && label.message.starts_with("expected:") {
        return diagnostic_text_segment_render_parts(&label.message_segments);
    }
    diagnostic_expected_detail_parts_from_detailed_note(diagnostic).unwrap_or_else(|| {
        if label.message != diagnostic.message {
            diagnostic_text_segment_render_parts(&label.message_segments)
        } else {
            Vec::new()
        }
    })
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|parts| !parts.is_empty()))]
pub(super) fn diagnostic_expected_detail_parts_from_detailed_note(
    diagnostic: &Diagnostic,
) -> Option<Vec<DiagnosticTextRenderPart>> {
    let note = diagnostic.styled_notes.iter().find(|note| {
        matches!(note.mode, jbotci_diagnostics::DiagnosticNoteMode::Detailed)
            && diagnostic_styled_note_text(note)
                .trim_start()
                .starts_with("needs one of:")
    })?;
    let mut output = vec![
        diagnostic_text_render_part(DiagnosticTextRole::Keyword, "expected".to_owned(), None),
        diagnostic_text_render_part(DiagnosticTextRole::Plain, " ".to_owned(), None),
    ];
    let mut heading_seen = false;
    let mut skipping_heading_tail = false;
    let mut at_line_start = true;
    let mut pending_separator = false;
    let mut content_started = false;

    for segment in &note.segments {
        for part in diagnostic_text_segment_render_parts(std::slice::from_ref(segment)) {
            let mut index = 0usize;
            if !heading_seen {
                if part.role == DiagnosticTextRole::Keyword && part.text == "needs one of" {
                    heading_seen = true;
                    skipping_heading_tail = true;
                }
                continue;
            }
            while index < part.text.len() {
                let Some(character) = part.text[index..].chars().next() else {
                    break;
                };
                if skipping_heading_tail {
                    index += character.len_utf8();
                    if character == '\n' {
                        skipping_heading_tail = false;
                        at_line_start = true;
                    }
                    continue;
                }
                if character == '\n' {
                    index += character.len_utf8();
                    if content_started {
                        pending_separator = true;
                    }
                    at_line_start = true;
                    continue;
                }
                if at_line_start {
                    if character.is_whitespace() {
                        index += character.len_utf8();
                        continue;
                    }
                    if character == '-' {
                        index += character.len_utf8();
                        if index < part.text.len()
                            && part.text[index..]
                                .chars()
                                .next()
                                .is_some_and(char::is_whitespace)
                        {
                            let next = part.text[index..]
                                .chars()
                                .next()
                                .expect("checked above that a character is present");
                            index += next.len_utf8();
                        }
                        continue;
                    }
                    if pending_separator {
                        output.push(diagnostic_text_render_part(
                            DiagnosticTextRole::Punctuation,
                            ", ".to_owned(),
                            None,
                        ));
                        pending_separator = false;
                    }
                    at_line_start = false;
                }
                let start = index;
                index += character.len_utf8();
                while index < part.text.len() {
                    let next = part.text[index..]
                        .chars()
                        .next()
                        .expect("index is inside the current text part");
                    if next == '\n' {
                        break;
                    }
                    index += next.len_utf8();
                }
                output.push(diagnostic_text_render_part(
                    part.role,
                    part.text[start..index].to_owned(),
                    part.link.clone(),
                ));
                content_started = true;
            }
        }
    }

    if heading_seen && content_started {
        Some(merge_diagnostic_text_parts(output))
    } else {
        None
    }
}

#[requires(true)]
#[ensures(ret.iter().all(|entry| !entry.label.primary))]
pub(super) fn diagnostic_context_label_entries(
    diagnostic: &Diagnostic,
) -> Vec<DiagnosticContextLabel<'_>> {
    diagnostic
        .labels
        .iter()
        .enumerate()
        .filter(|(_, label)| !label.primary)
        .map(|(label_index, label)| new!(DiagnosticContextLabel { label_index, label }))
        .collect()
}

#[requires(true)]
#[ensures(true)]
pub(super) fn diagnostic_context_descriptor(message: &str) -> Option<&str> {
    message.strip_prefix("while parsing ")
}

#[requires(true)]
#[ensures(true)]
pub(super) fn diagnostic_plain_note_segments_for_web(
    diagnostic: &Diagnostic,
) -> Vec<Vec<DiagnosticTextRenderPart>> {
    diagnostic
        .notes
        .iter()
        .enumerate()
        .filter(|(_, note)| !note.is_empty() && !diagnostic_plain_note_is_hidden(note))
        .map(|(index, note)| {
            let segments = diagnostic
                .note_segments
                .get(index)
                .filter(|segments| !segments.is_empty())
                .cloned()
                .unwrap_or_else(|| {
                    vec![DiagnosticTextSegment::new(
                        DiagnosticTextRole::Plain,
                        note.clone(),
                    )]
                });
            diagnostic_text_segment_render_parts(&segments)
        })
        .collect()
}

#[requires(true)]
#[ensures(text.starts_with("expected one of:") -> ret)]
pub(super) fn diagnostic_plain_note_is_hidden(text: &str) -> bool {
    text.trim_start().starts_with("expected one of:")
}

#[requires(true)]
#[ensures(true)]
pub(super) fn diagnostic_styled_notes_for_web(
    diagnostic: &Diagnostic,
) -> Vec<&DiagnosticStyledNote> {
    diagnostic
        .styled_notes
        .iter()
        .filter(|note| !diagnostic_styled_note_is_hidden(note))
        .collect()
}

#[requires(true)]
#[ensures(matches!(note.mode, jbotci_diagnostics::DiagnosticNoteMode::Summary) && diagnostic_styled_note_text(note).trim_start().starts_with("expected one of:") -> ret)]
pub(super) fn diagnostic_styled_note_is_hidden(note: &DiagnosticStyledNote) -> bool {
    matches!(note.mode, jbotci_diagnostics::DiagnosticNoteMode::Summary)
        && diagnostic_styled_note_text(note)
            .trim_start()
            .starts_with("expected one of:")
}

#[requires(true)]
#[ensures(true)]
pub(super) fn diagnostic_styled_note_text(note: &DiagnosticStyledNote) -> String {
    diagnostic_text_segments_text(&note.segments)
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn diagnostic_styled_note_class(note: &DiagnosticStyledNote) -> String {
    class_names(
        "gentufa-diagnostic-note gentufa-diagnostic-styled-note",
        &[
            (
                "is-always",
                matches!(note.mode, jbotci_diagnostics::DiagnosticNoteMode::Always),
            ),
            (
                "is-summary",
                matches!(note.mode, jbotci_diagnostics::DiagnosticNoteMode::Summary),
            ),
            (
                "is-detailed",
                matches!(note.mode, jbotci_diagnostics::DiagnosticNoteMode::Detailed),
            ),
        ],
    )
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn diagnostic_text_role_class(role: DiagnosticTextRole) -> &'static str {
    match role {
        DiagnosticTextRole::Construct => "diagnostic-text diagnostic-text-construct",
        DiagnosticTextRole::SpecificWord => "diagnostic-text diagnostic-text-specific-word",
        DiagnosticTextRole::Selmaho => "diagnostic-text diagnostic-text-selmaho",
        DiagnosticTextRole::WordCategory => "diagnostic-text diagnostic-text-word-category",
        DiagnosticTextRole::Keyword => "diagnostic-text diagnostic-text-keyword",
        DiagnosticTextRole::Punctuation => "diagnostic-text diagnostic-text-punctuation",
        DiagnosticTextRole::Plain => "diagnostic-text diagnostic-text-plain",
    }
}

#[requires(segments.iter().all(|segment| !segment.text.is_empty()))]
#[ensures(!ret.is_empty())]
pub(super) fn diagnostic_text_segment_render_parts(
    segments: &[DiagnosticTextSegment],
) -> Vec<DiagnosticTextRenderPart> {
    merge_diagnostic_text_parts(
        segments
            .iter()
            .map(|segment| {
                diagnostic_text_render_part(
                    segment.role,
                    segment.text.clone(),
                    segment.link.clone(),
                )
            })
            .collect(),
    )
}

#[requires(!text.is_empty())]
#[ensures(!ret.text.is_empty())]
pub(super) fn diagnostic_text_render_part(
    role: DiagnosticTextRole,
    text: String,
    link: Option<DiagnosticTextLink>,
) -> DiagnosticTextRenderPart {
    new!(DiagnosticTextRenderPart { role, text, link })
}

#[requires(true)]
#[ensures(ret.iter().all(|part| !part.text.is_empty()))]
pub(super) fn merge_diagnostic_text_parts(
    parts: Vec<DiagnosticTextRenderPart>,
) -> Vec<DiagnosticTextRenderPart> {
    let mut merged = Vec::<DiagnosticTextRenderPart>::new();
    for part in parts {
        if let Some(previous) = merged.last()
            && previous.role == part.role
            && previous.link == part.link
        {
            let mut previous_data = merged
                .pop()
                .expect("last text part was checked above")
                .into_data();
            previous_data.text.push_str(&part.text);
            merged.push(DiagnosticTextRenderPart::from_data(previous_data));
            continue;
        }
        merged.push(part);
    }
    merged
}

#[requires(!part.text.is_empty())]
#[ensures(!ret.is_empty())]
pub(super) fn diagnostic_display_text_part_for_orthography(
    part: &DiagnosticTextRenderPart,
    orthography: GentufaOrthography,
) -> String {
    if part.role == DiagnosticTextRole::SpecificWord {
        display_lojban_text(orthography, &part.text).into_owned()
    } else {
        part.text.clone()
    }
}

#[requires(!part.text.is_empty())]
#[ensures(ret.as_ref().is_none_or(|href| !href.is_empty()))]
pub(super) fn diagnostic_text_part_href(
    part: &DiagnosticTextRenderPart,
    base_path: &str,
) -> Option<String> {
    part.link
        .as_ref()
        .and_then(|link| diagnostic_text_link_href(base_path, link))
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|href| !href.is_empty()))]
pub(super) fn diagnostic_text_link_href(
    base_path: &str,
    link: &DiagnosticTextLink,
) -> Option<String> {
    if let Some(word) = link.vlacku_word() {
        Some(diagnostic_vlacku_href(base_path, word))
    } else if let Some((section_id, anchor)) = link.cll_section() {
        Some(diagnostic_cukta_section_href(base_path, section_id, anchor))
    } else if let Some(rule_name) = link.ebnf_rule() {
        diagnostic_ebnf_rule_href(base_path, rule_name)
    } else {
        unreachable!("diagnostic text link variants are exhaustive")
    }
}

#[requires(!word.is_empty())]
#[ensures(!ret.is_empty())]
pub(super) fn diagnostic_vlacku_href(base_path: &str, word: &str) -> String {
    format!("{}/vlacku/{word}", base_path.trim_end_matches('/'))
}

#[requires(!section_id.is_empty())]
#[ensures(!ret.is_empty())]
pub(super) fn diagnostic_cukta_section_href(
    base_path: &str,
    section_id: &str,
    anchor: Option<&str>,
) -> String {
    let mut href = format!(
        "{}/cukta/section/{section_id}",
        base_path.trim_end_matches('/')
    );
    if let Some(anchor) = anchor.filter(|anchor| !anchor.is_empty()) {
        href.push('#');
        href.push_str(anchor.trim_start_matches('#'));
    }
    href
}

#[requires(!rule_name.is_empty())]
#[ensures(ret.as_ref().is_none_or(|href| !href.is_empty()))]
pub(super) fn diagnostic_ebnf_rule_href(base_path: &str, rule_name: &str) -> Option<String> {
    let location = jbotci_cll::ebnf_rule_location(rule_name)?;
    Some(diagnostic_cukta_section_href(
        base_path,
        location.section_id,
        Some(location.anchor_id),
    ))
}

#[requires(true)]
#[ensures(true)]
pub(super) fn mark_active_context_overlay_groups(fragments: &mut [DiagnosticOverlayFragment]) {
    let mut group_start = None;
    for index in 0..=fragments.len() {
        let in_group = fragments
            .get(index)
            .is_some_and(|fragment| diagnostic_overlay_fragment_is_active_context(fragment));
        match (group_start, in_group) {
            (None, true) => group_start = Some(index),
            (Some(start), false) => {
                mark_active_context_overlay_group(fragments, start, index);
                group_start = None;
            }
            _ => {}
        }
    }
}

#[requires(start < end)]
#[requires(end <= fragments.len())]
#[ensures(true)]
pub(super) fn mark_active_context_overlay_group(
    fragments: &mut [DiagnosticOverlayFragment],
    start: usize,
    end: usize,
) {
    if let Some(first) = fragments.get_mut(start) {
        append_diagnostic_overlay_fragment_css_class(first, "is-active-context-start");
    }
    if let Some(last) = fragments.get_mut(end - 1) {
        append_diagnostic_overlay_fragment_css_class(last, "is-active-context-end");
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn diagnostic_overlay_fragment_is_active_context(
    fragment: &DiagnosticOverlayFragment,
) -> bool {
    css_class_contains(&fragment.class_name, "is-active-context")
        || css_class_contains(&fragment.class_name, "is-active-context-token")
}

#[requires(!class_to_add.is_empty())]
#[ensures(css_class_contains(&fragment.class_name, class_to_add))]
pub(super) fn append_diagnostic_overlay_fragment_css_class(
    fragment: &mut DiagnosticOverlayFragment,
    class_to_add: &str,
) {
    if css_class_contains(&fragment.class_name, class_to_add) {
        return;
    }
    let mut data = fragment.clone().into_data();
    append_css_class(&mut data.class_name, class_to_add);
    *fragment = DiagnosticOverlayFragment::from_data(data);
}

#[requires(!class_name.is_empty())]
#[requires(!class_to_add.is_empty())]
#[ensures(css_class_contains(class_name, class_to_add))]
pub(super) fn append_css_class(class_name: &mut String, class_to_add: &str) {
    if css_class_contains(class_name, class_to_add) {
        return;
    }
    class_name.push(' ');
    class_name.push_str(class_to_add);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn css_class_contains(class_name: &str, expected: &str) -> bool {
    class_name
        .split_whitespace()
        .any(|class_name| class_name == expected)
}

#[requires(true)]
#[ensures(true)]
pub(super) fn diagnostic_label_is_visible_in_overlay(
    diagnostic_index: usize,
    label_index: usize,
    label: &DiagnosticLabel,
    active_diagnostic: Option<ActiveDiagnosticTarget>,
) -> bool {
    if label.primary {
        return true;
    }
    matches!(
        active_diagnostic,
        Some(ActiveDiagnosticTarget::Context {
            diagnostic_index: active_index,
            label_index: active_label_index,
        }) if active_index == diagnostic_index && active_label_index == label_index
    )
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn diagnostic_overlay_class(
    mark: Option<DiagnosticOverlayMark>,
    diagnostics: &[Diagnostic],
) -> String {
    let Some(mark) = mark else {
        return "gentufa-diagnostic-overlay-fragment".to_owned();
    };
    diagnostic_overlay_mark_class("gentufa-diagnostic-overlay-fragment", mark, diagnostics)
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn diagnostic_overlay_caret_class(
    mark: Option<DiagnosticOverlayMark>,
    diagnostics: &[Diagnostic],
) -> String {
    let Some(mark) = mark else {
        return "gentufa-diagnostic-overlay-caret".to_owned();
    };
    diagnostic_overlay_mark_class("gentufa-diagnostic-overlay-caret", mark, diagnostics)
}

#[requires(!base.is_empty())]
#[ensures(!ret.is_empty())]
pub(super) fn diagnostic_overlay_mark_class(
    base: &str,
    mark: DiagnosticOverlayMark,
    diagnostics: &[Diagnostic],
) -> String {
    let severity = diagnostics
        .get(mark.diagnostic_index)
        .map(|diagnostic| diagnostic.severity)
        .unwrap_or(DiagnosticSeverity::Warning);
    class_names(
        base,
        &[
            ("has-diagnostic", true),
            ("is-error", severity == DiagnosticSeverity::Error),
            ("is-warning", severity != DiagnosticSeverity::Error),
            (
                "is-active-primary",
                matches!(
                    mark.role,
                    DiagnosticOverlayRole::ActivePrimary
                        | DiagnosticOverlayRole::ActivePrimaryWithContext
                ),
            ),
            (
                "is-active-context",
                mark.role == DiagnosticOverlayRole::ActiveContextPrefix,
            ),
            (
                "is-active-context-token",
                mark.role == DiagnosticOverlayRole::ActivePrimaryWithContext,
            ),
        ],
    )
}

/// The diagnostics pane as part of a page view.
///
/// The pane reads whether it is open from the value that it draws, so a
/// collapsed pane gives page find its title and its "Show" button only.
#[allow(clippy::too_many_arguments)]
#[requires(true)]
#[ensures(true)]
pub(super) fn diagnostics_pane_view(
    diagnostics: &[Diagnostic],
    source: &IndexedSource<'_>,
    fallback_error: Option<&str>,
    mut diagnostics_open: Signal<bool>,
    diagnostics_open_value: bool,
    active_diagnostic: Signal<Option<ActiveDiagnosticTarget>>,
    pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
    base_path: &str,
    orthography: GentufaOrthography,
) -> PageFindNode {
    let fallback_error = fallback_error.filter(|message| !message.is_empty());
    if diagnostics.is_empty() && fallback_error.is_none() {
        return page_find_empty();
    }
    let title = diagnostic_pane_title(diagnostic_counts(diagnostics, fallback_error));
    let toggle_label = diagnostics_toggle_label(diagnostics_open_value);
    let header = page_find_wrap(
        page_find_seq(vec![
            page_find_wrap(page_find_text(title), |children| {
                rsx! { h2 { class: "gentufa-diagnostics-title", {children} } }
            }),
            page_find_wrap(page_find_text(toggle_label), move |children| {
                rsx! {
                    button {
                        class: "gentufa-diagnostics-toggle",
                        r#type: "button",
                        aria_expanded: if diagnostics_open_value { "true" } else { "false" },
                        onclick: move |_| diagnostics_open.set(!diagnostics_open_value),
                        {children}
                    }
                }
            }),
        ]),
        |children| rsx! { div { class: "gentufa-diagnostics-header", {children} } },
    );
    let mut children = vec![header];
    if diagnostics_open_value {
        let list = if diagnostics.is_empty() {
            let message = fallback_error.expect("an empty pane was left out above");
            page_find_wrap(
                page_find_seq(vec![
                    page_find_wrap(page_find_text("error"), |children| {
                        rsx! { span { class: "gentufa-diagnostic-severity", {children} } }
                    }),
                    page_find_wrap(page_find_text(message), |children| {
                        rsx! { span { class: "gentufa-diagnostic-message", {children} } }
                    }),
                ]),
                |children| {
                    rsx! {
                        article { class: "gentufa-diagnostic-card is-error",
                            div { class: "gentufa-diagnostic-main", {children} }
                        }
                    }
                },
            )
        } else {
            page_find_seq(
                diagnostics
                    .iter()
                    .enumerate()
                    .map(|(index, diagnostic)| {
                        diagnostic_card_view(
                            index,
                            diagnostic,
                            source,
                            active_diagnostic,
                            pending_cukta_scroll,
                            base_path,
                            orthography,
                        )
                    })
                    .collect(),
            )
        };
        children.push(page_find_wrap(list, |children| {
            rsx! { div { class: "gentufa-diagnostics-list", {children} } }
        }));
    }
    page_find_wrap(page_find_seq(children), |children| {
        rsx! {
            section { class: "gentufa-diagnostics-pane", role: "alert", aria_live: "polite", {children} }
        }
    })
}

/// One diagnostic card. The pane and the input tooltip draw the same view;
/// only the pane is part of a page view that page find indexes.
#[requires(true)]
#[ensures(true)]
pub(super) fn diagnostic_card_view(
    index: usize,
    diagnostic: &Diagnostic,
    source: &IndexedSource<'_>,
    active_diagnostic: Signal<Option<ActiveDiagnosticTarget>>,
    pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
    base_path: &str,
    orthography: GentufaOrthography,
) -> PageFindNode {
    let card_class = diagnostic_card_class(diagnostic);
    let location = diagnostic_label_location(source, diagnostic.primary_label());
    let location_text = format!(
        "{}:{}: {}",
        location.line, location.column, diagnostic.message
    );
    let part_view = |part: &DiagnosticTextRenderPart| {
        diagnostic_text_part_view(part, pending_cukta_scroll, base_path, orthography)
    };
    let mut children = vec![page_find_wrap(
        page_find_seq(vec![
            page_find_wrap(
                page_find_text(diagnostic_severity_text(diagnostic.severity)),
                |children| rsx! { span { class: "gentufa-diagnostic-severity", {children} } },
            ),
            page_find_wrap(page_find_text(diagnostic.code.as_str()), |children| {
                rsx! { code { class: "gentufa-diagnostic-code", {children} } }
            }),
            page_find_wrap(page_find_text(location_text), |children| {
                rsx! { span { class: "gentufa-diagnostic-message", {children} } }
            }),
        ]),
        |children| rsx! { div { class: "gentufa-diagnostic-main", {children} } },
    )];
    children.extend(
        diagnostic_context_label_entries(diagnostic)
            .into_iter()
            .map(|entry| {
                diagnostic_context_label_view(
                    index,
                    entry.label_index,
                    entry.label,
                    active_diagnostic,
                )
            }),
    );
    let primary_detail = diagnostic_primary_detail_parts(diagnostic);
    if !primary_detail.is_empty() {
        children.push(page_find_wrap(
            page_find_seq(primary_detail.iter().map(part_view).collect()),
            |children| rsx! { div { class: "gentufa-diagnostic-primary-detail", {children} } },
        ));
    }
    let plain_notes = diagnostic_plain_note_segments_for_web(diagnostic);
    let styled_notes = diagnostic_styled_notes_for_web(diagnostic);
    if !plain_notes.is_empty() || !styled_notes.is_empty() {
        let mut notes = plain_notes
            .iter()
            .map(|note| {
                page_find_wrap(
                    page_find_seq(note.iter().map(part_view).collect()),
                    |children| rsx! { div { class: "gentufa-diagnostic-note", {children} } },
                )
            })
            .collect::<Vec<_>>();
        notes.extend(styled_notes.into_iter().map(|note| {
            // Each segment keeps its own parts, so two segments with the
            // same role and link stay two drawn texts.
            let parts = note
                .segments
                .iter()
                .flat_map(|segment| {
                    diagnostic_text_segment_render_parts(std::slice::from_ref(segment))
                })
                .map(|part| part_view(&part))
                .collect();
            let class_name = diagnostic_styled_note_class(note);
            page_find_wrap(page_find_seq(parts), move |children| {
                rsx! { div { class: "{class_name}", {children} } }
            })
        }));
        children.push(page_find_wrap(page_find_seq(notes), |children| {
            rsx! { div { class: "gentufa-diagnostic-notes", {children} } }
        }));
    }
    page_find_wrap(page_find_seq(children), move |children| {
        let mut enter_active = active_diagnostic;
        let mut leave_active = active_diagnostic;
        rsx! {
            article {
                class: "{card_class}",
                onmouseenter: move |_| {
                    enter_active.set(Some(ActiveDiagnosticTarget::Primary {
                        diagnostic_index: index,
                    }))
                },
                onmouseleave: move |_| leave_active.set(None),
                {children}
            }
        }
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn diagnostic_context_label_view(
    diagnostic_index: usize,
    label_index: usize,
    label: &DiagnosticLabel,
    active_diagnostic: Signal<Option<ActiveDiagnosticTarget>>,
) -> PageFindNode {
    let content = match diagnostic_context_descriptor(&label.message) {
        Some(descriptor) => page_find_seq(vec![
            page_find_text("while parsing "),
            page_find_wrap(page_find_text(descriptor), |children| {
                rsx! { span { class: "gentufa-diagnostic-context-descriptor", {children} } }
            }),
        ]),
        None => page_find_text(label.message.as_str()),
    };
    page_find_wrap(content, move |children| {
        let mut enter_active = active_diagnostic;
        let mut leave_active = active_diagnostic;
        rsx! {
            div {
                class: "gentufa-diagnostic-context",
                onmouseenter: move |_| {
                    enter_active.set(Some(ActiveDiagnosticTarget::Context {
                        diagnostic_index,
                        label_index,
                    }))
                },
                onmouseleave: move |_| {
                    leave_active.set(Some(ActiveDiagnosticTarget::Primary { diagnostic_index }))
                },
                em { {children} }
            }
        }
    })
}

/// One text part of a diagnostic: a link when the part names a word or a
/// grammar rule that the app can show, plain text otherwise.
#[requires(!part.text.is_empty())]
#[ensures(true)]
pub(super) fn diagnostic_text_part_view(
    part: &DiagnosticTextRenderPart,
    pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
    base_path: &str,
    orthography: GentufaOrthography,
) -> PageFindNode {
    let class_name = diagnostic_text_role_class(part.role);
    let label = page_find_text(diagnostic_display_text_part_for_orthography(
        part,
        orthography,
    ));
    let Some(href) = diagnostic_text_part_href(part, base_path) else {
        return page_find_wrap(label, move |children| {
            rsx! { span { class: "{class_name}", {children} } }
        });
    };
    let class_name = format!("{class_name} diagnostic-text-link");
    match jbotci_route_from_href(base_path, &href) {
        Some(route) => {
            let pending_scroll = cukta_pending_scroll_for_explicit_route_link(base_path, &route);
            page_find_wrap(label, move |children| {
                let pending_scroll = pending_scroll.clone();
                let click_route = route.clone();
                rsx! {
                    Link {
                        class: "{class_name}",
                        to: route.clone(),
                        onclick_only: true,
                        onclick: move |_| {
                            push_route_with_cukta_scroll_intent(
                                pending_cukta_scroll,
                                pending_scroll.clone(),
                                click_route.clone(),
                            );
                        },
                        {children}
                    }
                }
            })
        }
        None => page_find_wrap(label, move |children| {
            rsx! { a { class: "{class_name}", href: "{href}", {children} } }
        }),
    }
}
