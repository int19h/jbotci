use super::*;
use bityzba::data;
use jbotci_output::Indentation;
use jbotci_web_core::{GentufaIpaTextData, GentufaMeksoRunData};

#[derive(Debug, Clone, PartialEq)]
#[invariant(true)]
pub(super) struct GentufaPageSnapshot {
    pub(super) active_diagnostic: Option<ActiveDiagnosticTarget>,
    pub(super) input_diagnostic_tooltip: Option<DiagnosticInputTooltip>,
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gentufa_page_snapshot(
    active_diagnostic: Signal<Option<ActiveDiagnosticTarget>>,
    input_diagnostic_tooltip: Signal<Option<DiagnosticInputTooltip>>,
) -> GentufaPageSnapshot {
    GentufaPageSnapshot {
        active_diagnostic: *active_diagnostic.read(),
        input_diagnostic_tooltip: input_diagnostic_tooltip.read().clone(),
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GentufaToolbarLayout {
    OneRow,
    #[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
    IconsInline,
    #[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
    IconsControlsBelow,
    #[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
    IconsStacked,
}

impl GentufaToolbarLayout {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn class(self) -> &'static str {
        match self {
            Self::OneRow => "is-one-row",
            #[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
            Self::IconsInline => "is-one-row is-icons",
            #[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
            Self::IconsControlsBelow => "is-two-rows is-icons",
            #[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
            Self::IconsStacked => "is-three-rows is-icons",
        }
    }
}

#[invariant(
    available_width.is_finite() && *available_width > 0.0
        && one_row_required_width.is_finite() && *one_row_required_width > 0.0
        && icons_inline_required_width.is_finite() && *icons_inline_required_width > 0.0
        && icons_min_required_width.is_finite() && *icons_min_required_width > 0.0
)]
#[cfg_attr(
    all(not(target_arch = "wasm32"), feature = "desktop"),
    derive(Deserialize)
)]
#[derive(Debug, Clone, Copy, PartialEq)]
// The metrics are only produced by the platform measurement functions,
// which exist only on wasm32 and desktop; tests construct them directly.
#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
pub(super) struct GentufaToolbarMetrics {
    available_width: f64,
    one_row_required_width: f64,
    icons_inline_required_width: f64,
    icons_min_required_width: f64,
}

#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
#[requires(true)]
#[ensures(ret == GentufaToolbarLayout::OneRow -> metrics.one_row_required_width <= metrics.available_width)]
pub(super) fn gentufa_toolbar_layout_from_metrics(
    metrics: GentufaToolbarMetrics,
) -> GentufaToolbarLayout {
    if metrics.one_row_required_width <= metrics.available_width {
        GentufaToolbarLayout::OneRow
    } else if metrics.icons_inline_required_width <= metrics.available_width {
        GentufaToolbarLayout::IconsInline
    } else if metrics.icons_min_required_width <= metrics.available_width {
        GentufaToolbarLayout::IconsControlsBelow
    } else {
        GentufaToolbarLayout::IconsStacked
    }
}

// Only the wasm32 and desktop measurement paths call this; on other
// targets the layout never changes after construction.
#[cfg(any(target_arch = "wasm32", feature = "desktop"))]
#[requires(true)]
#[ensures(*layout.peek() == next)]
fn update_gentufa_toolbar_layout(
    mut layout: Signal<GentufaToolbarLayout>,
    next: GentufaToolbarLayout,
) {
    if *layout.peek() != next {
        layout.set(next);
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
fn measure_gentufa_toolbar_metrics() -> Option<GentufaToolbarMetrics> {
    let document = web_sys::window()?.document()?;
    let live = document.get_element_by_id("gentufa-view-toolbar")?;
    let probe = document.get_element_by_id("gentufa-toolbar-fit-probe")?;
    let icons_inline = document.get_element_by_id("gentufa-toolbar-icons-inline-probe")?;
    let icons_min = document.get_element_by_id("gentufa-toolbar-icons-min-probe")?;
    try_new!(GentufaToolbarMetrics {
        available_width: element_content_box_width(&live),
        one_row_required_width: element_content_box_width(&probe),
        icons_inline_required_width: element_content_box_width(&icons_inline),
        icons_min_required_width: element_content_box_width(&icons_min),
    })
    .ok()
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
async fn measure_gentufa_toolbar_metrics() -> Option<GentufaToolbarMetrics> {
    eval_in_app_shell(
        r##"
        const live = jbotciShell.querySelector("#gentufa-view-toolbar");
        const probe = jbotciShell.querySelector("#gentufa-toolbar-fit-probe");
        const iconsInline = jbotciShell.querySelector("#gentufa-toolbar-icons-inline-probe");
        const iconsMin = jbotciShell.querySelector("#gentufa-toolbar-icons-min-probe");
        if (!live || !probe || !iconsInline || !iconsMin) {
            return null;
        }
        return {
            available_width: live.getBoundingClientRect().width,
            one_row_required_width: probe.getBoundingClientRect().width,
            icons_inline_required_width: iconsInline.getBoundingClientRect().width,
            icons_min_required_width: iconsMin.getBoundingClientRect().width,
        };
        "##,
    )
    .join()
    .await
    .ok()?
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
fn observe_gentufa_toolbar(
    document: &web_sys::Document,
    live: web_sys::Element,
    on_resize: Callback<()>,
) -> Option<ElementResizeObserver> {
    let probe = document.get_element_by_id("gentufa-toolbar-fit-probe")?;
    let icons_inline = document.get_element_by_id("gentufa-toolbar-icons-inline-probe")?;
    let icons_min = document.get_element_by_id("gentufa-toolbar-icons-min-probe")?;
    ElementResizeObserver::attach(
        live.clone(),
        &[&live, &probe, &icons_inline, &icons_min],
        on_resize,
    )
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
fn measure_and_update_gentufa_toolbar_layout(layout: Signal<GentufaToolbarLayout>) {
    if let Some(metrics) = measure_gentufa_toolbar_metrics() {
        update_gentufa_toolbar_layout(layout, gentufa_toolbar_layout_from_metrics(metrics));
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn use_gentufa_toolbar_observer(
    layout: Signal<GentufaToolbarLayout>,
) -> impl Fn() + Copy {
    let mut observer = use_signal(|| None::<ElementResizeObserver>);
    use_drop(move || drop(observer.write().take()));
    let on_resize = use_callback(move |()| measure_and_update_gentufa_toolbar_layout(layout));
    move || {
        let mut observer = observer;
        let Some(document) = web_sys::window().and_then(|window| window.document()) else {
            drop(observer.write().take());
            return;
        };
        let Some(live) = document.get_element_by_id("gentufa-view-toolbar") else {
            drop(observer.write().take());
            return;
        };
        if observer
            .peek()
            .as_ref()
            .is_some_and(|attached| attached.watches(&live))
        {
            return;
        }
        drop(observer.write().take());
        if let Some(attached) = observe_gentufa_toolbar(&document, live, on_resize) {
            observer.set(Some(attached));
            platform::schedule_after_fonts_ready(&document, move || async move {
                schedule_gentufa_toolbar_layout_measure(layout);
            });
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
fn use_gentufa_toolbar_observer(
    mount: DesktopMountId,
    layout: Signal<GentufaToolbarLayout>,
) -> Callback<()> {
    use_desktop_page_observer(
        "gentufa-toolbar",
        mount,
        r##"
        observePageBoxes(bridge, (root) => [
            root.querySelector("#gentufa-view-toolbar"),
            root.querySelector("#gentufa-toolbar-fit-probe"),
            root.querySelector("#gentufa-toolbar-icons-inline-probe"),
            root.querySelector("#gentufa-toolbar-icons-min-probe"),
        ]);
        "##,
        move || schedule_gentufa_toolbar_layout_measure(layout),
    )
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_gentufa_toolbar_layout_measure(layout: Signal<GentufaToolbarLayout>) {
    platform::schedule_visual_measure_task(move || async move {
        measure_and_update_gentufa_toolbar_layout(layout);
    });
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_gentufa_toolbar_layout_measure(layout: Signal<GentufaToolbarLayout>) {
    platform::schedule_visual_measure_task(move || async move {
        for delay_ms in [0, 16, 64] {
            platform::sleep_ms(delay_ms).await;
            if let Some(metrics) = measure_gentufa_toolbar_metrics().await {
                update_gentufa_toolbar_layout(layout, gentufa_toolbar_layout_from_metrics(metrics));
                return;
            }
        }
    });
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_gentufa_toolbar_layout_measure(layout: Signal<GentufaToolbarLayout>) {
    let _ = layout;
}

/// Close the open Gentufa dialect picker when focus arrives on an element
/// outside `.gentufa-dialect-control`.
///
/// The listener exists only while the picker is open. Dropping it when the
/// picker closes or the page unmounts removes it from the document.
#[requires(true)]
#[ensures(true)]
#[cfg(any(target_arch = "wasm32", not(feature = "desktop")))]
pub(super) fn use_gentufa_dialect_picker_dismissal(picker_open: Signal<bool>) {
    let mut dismissal = use_signal(|| None::<GentufaDialectPickerDismissal>);
    #[cfg(target_arch = "wasm32")]
    let install = use_gentufa_dialect_picker_handlers(picker_open);
    #[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
    let install = move || install_gentufa_dialect_picker_dismissal(picker_open);
    use_effect(move || {
        let open = *picker_open.read();
        let installed = dismissal.peek().is_some();
        if open && !installed {
            dismissal.set(install());
        } else if !open && installed {
            dismissal.set(None);
        }
    });
    use_drop(move || {
        let _ = dismissal.write().take();
    });
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn use_gentufa_dialect_picker_dismissal(
    picker_open: Signal<bool>,
    mount: DesktopMountId,
) {
    let slot = use_desktop_bridge_slot();
    use_effect(move || {
        if *picker_open.read() {
            mount_gentufa_dialect_picker_dismissal(slot, mount, picker_open);
        } else {
            clear_desktop_bridge(slot);
        }
    });
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
#[component]
pub(super) fn GentufaPage(
    input_text: Signal<String>,
    dialect: Signal<String>,
    dialect_settings: DialectSettings,
    dialect_picker_open: Signal<bool>,
    parsed_text_explicit: Signal<bool>,
    parsed_text: Signal<String>,
    parsed_dialect: Signal<String>,
    url_write_intent: Signal<GentufaUrlWriteIntent>,
    result: GentufaWebResult,
    source: Option<IndexedSource<'static>>,
    active_diagnostic: Signal<Option<ActiveDiagnosticTarget>>,
    input_diagnostic_tooltip: Signal<Option<DiagnosticInputTooltip>>,
    pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
    base_path: String,
    settings: UserSettings,
    reference_hover: Signal<ReferenceInteractionState>,
    activity: Signal<AsyncActivityState>,
    toolbar_layout: Signal<GentufaToolbarLayout>,
    find: PageFindPresentation,
) -> Element {
    let snapshot =
        use_memo(move || gentufa_page_snapshot(active_diagnostic, input_diagnostic_tooltip));
    let snapshot = snapshot.read().clone();
    #[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
    let desktop_mount = use_desktop_mount_id();
    #[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
    let desktop_mount_attr = Some(desktop_mount.to_string());
    #[cfg(not(all(not(target_arch = "wasm32"), feature = "desktop")))]
    let desktop_mount_attr: Option<String> = None;
    #[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
    let desktop_mounted = Some(use_gentufa_toolbar_observer(desktop_mount, toolbar_layout));
    #[cfg(not(all(not(target_arch = "wasm32"), feature = "desktop")))]
    let desktop_mounted: Option<Callback<()>> = None;
    #[cfg(target_arch = "wasm32")]
    let observe_toolbar = use_gentufa_toolbar_observer(toolbar_layout);
    use_effect(move || {
        let _ = parsed_text.read();
        let _ = parsed_dialect.read();
        let _ = activity.read();
        #[cfg(target_arch = "wasm32")]
        observe_toolbar();
        schedule_gentufa_toolbar_layout_measure(toolbar_layout);
    });
    use_gentufa_dialect_picker_dismissal(
        dialect_picker_open,
        #[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
        desktop_mount,
    );
    use_reference_overlay_frame_loop(reference_hover);
    rsx! {
        section {
            class: "spa-page parse-page spa-gentufa-page",
            "data-jbotci-mount": desktop_mount_attr,
            onmounted: move |_| {
                if let Some(mounted) = desktop_mounted {
                    mounted.call(());
                }
            },
            h1 { class: "sr-only", "jbotci gentufa" }
            div { class: "page-container",
                div { class: "input-form",
                    div { class: "form-group",
                        { render_gentufa_input(
                            input_text,
                            &result,
                            source.as_ref(),
                            snapshot.active_diagnostic,
                            active_diagnostic,
                            input_diagnostic_tooltip,
                            snapshot.input_diagnostic_tooltip.clone(),
                            pending_cukta_scroll,
                            &base_path,
                            settings.orthography,
                        ) }
                        div { class: "form-actions",
                            { render_dialect_control(dialect, dialect_settings.clone(), dialect_picker_open) }
                            button {
                                class: "btn-parse",
                                r#type: "button",
                                onclick: move |_| {
                                    let mut next_text = input_text.read().clone();
                                    let next_dialect = dialect.read().clone();
                                    if next_text.trim().is_empty() {
                                        next_text = DEFAULT_GENTUFA_TEXT.to_owned();
                                        input_text.set(next_text.clone());
                                        schedule_gentufa_textarea_resize();
                                    }
                                    parsed_text_explicit.set(true);
                                    parsed_text.set(next_text);
                                    parsed_dialect.set(next_dialect);
                                    url_write_intent.set(GentufaUrlWriteIntent::PushParse);
                                },
                                "Parse"
                            }
                        }
                    }
                }
                div { class: "gentufa-result-stack",
                    { render_page_find_presentation(&find) }
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_gentufa_input(
    mut input_text: Signal<String>,
    result: &GentufaWebResult,
    source: Option<&IndexedSource<'static>>,
    active_diagnostic: Option<ActiveDiagnosticTarget>,
    mut active_diagnostic_signal: Signal<Option<ActiveDiagnosticTarget>>,
    mut diagnostic_tooltip: Signal<Option<DiagnosticInputTooltip>>,
    diagnostic_tooltip_value: Option<DiagnosticInputTooltip>,
    pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
    base_path: &str,
    orthography: GentufaOrthography,
) -> Element {
    let text = input_text.read().clone();
    let content_sizer_text = gentufa_textarea_content_sizer_text(&text);
    let diagnostics = current_gentufa_input_diagnostics(&text, result, source);
    rsx! {
        div { class: "gentufa-input-editor",
            div { class: "gentufa-text-sizer", aria_hidden: "true", "{content_sizer_text}" }
            div { class: "gentufa-text-sizer", aria_hidden: "true", "{DEFAULT_GENTUFA_TEXT}" }
            if let Some(source) = source {
                { render_gentufa_diagnostic_overlay(
                    source,
                    diagnostics,
                    active_diagnostic,
                    diagnostic_tooltip,
                ) }
            }
            textarea {
                id: "gentufa-text",
                aria_label: "Lojban text",
                placeholder: "{DEFAULT_GENTUFA_TEXT}",
                value: "{text}",
                spellcheck: "false",
                oninput: move |event| {
                    input_text.set(event.value());
                    active_diagnostic_signal.set(None);
                    diagnostic_tooltip.set(None);
                    schedule_gentufa_textarea_resize();
                },
            }
            if let Some(source) = source {
                { render_gentufa_diagnostic_input_tooltip(
                    diagnostic_tooltip_value,
                    diagnostics,
                    source,
                    active_diagnostic_signal,
                    pending_cukta_scroll,
                    base_path,
                    orthography,
                ) }
            }
        }
    }
}

#[requires(true)]
#[ensures(!source.ends_with('\n') || ret.ends_with(' '))]
#[ensures(source.ends_with('\n') || ret == source)]
pub(super) fn gentufa_textarea_content_sizer_text(source: &str) -> String {
    if source.ends_with('\n') {
        format!("{source} ")
    } else {
        source.to_owned()
    }
}

#[requires(true)]
#[ensures(ret.is_some() == matches!(key, Key::ArrowLeft | Key::ArrowRight))]
#[ensures(ret != Some(current))]
pub(super) fn next_text_output_for_arrow(
    current: GentufaTextOutput,
    key: &Key,
) -> Option<GentufaTextOutput> {
    let forward = match key {
        Key::ArrowLeft => false,
        Key::ArrowRight => true,
        _ => return None,
    };
    let modes = [
        GentufaTextOutput::Groups,
        GentufaTextOutput::Plain,
        GentufaTextOutput::Mekso,
        GentufaTextOutput::Ipa,
    ];
    let index = modes.iter().position(|mode| *mode == current)?;
    let next = if forward {
        (index + 1) % modes.len()
    } else {
        (index + modes.len() - 1) % modes.len()
    };
    Some(modes[next])
}

#[cfg(any(target_arch = "wasm32", feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
fn focus_text_output_tab(output: GentufaTextOutput) {
    let id = output.tab_id();
    spawn(async move {
        let _ = eval_in_app_shell(&format!(
            "jbotciShell.querySelector('#{id}')?.focus({{preventScroll:true}});"
        ))
        .await;
    });
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(true)]
fn focus_text_output_tab(output: GentufaTextOutput) {
    let _ = output;
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_text_output_tabs(
    mut output: Signal<GentufaTextOutput>,
    current: GentufaTextOutput,
) -> Element {
    rsx! {
        div { class: "text-tabs", role: "tablist", aria_label: "Text output",
            for mode in [GentufaTextOutput::Groups, GentufaTextOutput::Plain, GentufaTextOutput::Mekso, GentufaTextOutput::Ipa] {
                button {
                    id: "{mode.tab_id()}",
                    class: "text-tab",
                    r#type: "button",
                    role: "tab",
                    aria_selected: if mode == current { "true" } else { "false" },
                    aria_controls: "gentufa-text-output",
                    tabindex: if mode == current { "0" } else { "-1" },
                    aria_label: "{mode.tab_label()}",
                    title: "{mode.tab_label()}: {mode.tab_title()}",
                    onclick: move |_| {
                        output.set(mode);
                        focus_text_output_tab(mode);
                    },
                    onkeydown: move |event| {
                        let current = *output.peek();
                        if let Some(next) = next_text_output_for_arrow(current, &event.key()) {
                            event.prevent_default();
                            output.set(next);
                            focus_text_output_tab(next);
                        }
                    },
                    { render_gentufa_tab_face(mode.into(), mode.tab_label()) }
                }
            }
        }
    }
}

#[invariant(true)]
#[derive(Clone, Copy)]
enum GentufaTabIcon {
    Blocks,
    Tree,
    Groups,
    Plain,
    Mekso,
    Ipa,
}

impl From<GentufaTextOutput> for GentufaTabIcon {
    #[requires(true)]
    #[ensures(true)]
    fn from(output: GentufaTextOutput) -> Self {
        match output {
            GentufaTextOutput::Groups => Self::Groups,
            GentufaTextOutput::Plain => Self::Plain,
            GentufaTextOutput::Mekso => Self::Mekso,
            GentufaTextOutput::Ipa => Self::Ipa,
        }
    }
}

#[requires(!label.is_empty())]
#[ensures(true)]
fn render_gentufa_tab_face(icon: GentufaTabIcon, label: &str) -> Element {
    let artwork = match icon {
        GentufaTabIcon::Blocks => rsx! {
            g { fill: "currentColor", rect { x: "1", y: "1.5", width: "14", height: "3"  } rect { x: "1", y: "5.5", width: "4", height: "9"  } rect { x: "6", y: "5.5", width: "9", height: "4"  } rect { x: "6", y: "10.5", width: "4", height: "4"  } rect { x: "11", y: "10.5", width: "4", height: "4"  } }
        },
        GentufaTabIcon::Tree => rsx! {
            path { d: "M3.5 5v7.5h4.5M3.5 7.5H8", fill: "none", stroke: "currentColor", stroke_width: "1.2"  }
            g { fill: "currentColor", rect { x: "1", y: "1.5", width: "7", height: "3.5", rx: ".6"  } rect { x: "8", y: "5.8", width: "7", height: "3.5", rx: ".6"  } rect { x: "8", y: "10.8", width: "7", height: "3.5", rx: ".6"  } }
        },
        GentufaTabIcon::Groups => rsx! {
            path { d: "M4.6 2C1.6 5.4 1.6 10.6 4.6 14M11.4 2c3 3.4 3 8.6 0 12", fill: "none", stroke: "currentColor", stroke_width: "1.5", stroke_linecap: "round"  }
            g { fill: "currentColor", circle { cx: "6.2", cy: "8", r: "1.15"  } circle { cx: "9.8", cy: "8", r: "1.15"  } }
        },
        GentufaTabIcon::Plain => rsx! {
            path { d: "M1.5 3.2h13M1.5 6.4h9.5M1.5 9.6h13M1.5 12.8h6.5", fill: "none", stroke: "currentColor", stroke_width: "1.5", stroke_linecap: "round"  }
        },
        GentufaTabIcon::Mekso => rsx! {
            path { d: "M1 8.8l1.8-.9L5.2 13.4 8 2.6h7M9.2 6.6l4.6 6M13.8 6.6l-4.6 6", fill: "none", stroke: "currentColor", stroke_width: "1.4", stroke_linecap: "round", stroke_linejoin: "round"  }
        },
        GentufaTabIcon::Ipa => rsx! {
            path { d: "M1 13.6 3.6 2.4M12.4 13.6 15 2.4", fill: "none", stroke: "currentColor", stroke_width: "1.2", stroke_linecap: "round"  }
            path { d: "M10.9 8.2H5.3a2.8 3 0 1 0 5.6 0C10.9 5.6 8.9 4.3 6 5.4", fill: "none", stroke: "currentColor", stroke_width: "1.4", stroke_linecap: "round", stroke_linejoin: "round"  }
        },
    };
    rsx! {
        span { class: "tab-face",
            svg { class: "tab-icon", view_box: "0 0 16 16", "aria-hidden": "true", {artwork} }
            span { class: "tab-label", "data-label": "{label}", "{label}" }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn render_text_output_tabs_probe(current: GentufaTextOutput) -> Element {
    rsx! {
        div { class: "text-tabs", aria_hidden: "true",
            for mode in [GentufaTextOutput::Groups, GentufaTextOutput::Plain, GentufaTextOutput::Mekso, GentufaTextOutput::Ipa] {
                button {
                    class: "text-tab",
                    r#type: "button",
                    disabled: true,
                    tabindex: "-1",
                    aria_label: "{mode.tab_label()}",
                    title: "{mode.tab_label()}: {mode.tab_title()}",
                    aria_selected: if mode == current { "true" } else { "false" },
                    { render_gentufa_tab_face(mode.into(), mode.tab_label()) }
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn render_gentufa_toolbar_fit_probe(
    view_mode: Signal<GentufaWebViewMode>,
    current_view: GentufaWebViewMode,
    display: Signal<GentufaDisplayState>,
    current_display: GentufaDisplayState,
    current_output: GentufaTextOutput,
) -> Element {
    rsx! {
        div { class: "gentufa-toolbar-probes", aria_hidden: "true", "inert": "",
            div { id: "gentufa-toolbar-fit-probe", class: "gentufa-toolbar-fit-probe",
                { render_view_tabs(view_mode, current_view, true) }
                { render_output_controls(display, current_display, true) }
                { render_text_output_tabs_probe(current_output) }
            }
            div { id: "gentufa-toolbar-icons-inline-probe", class: "gentufa-toolbar-fit-probe is-icons",
                { render_view_tabs(view_mode, current_view, true) }
                { render_output_controls(display, current_display, true) }
                { render_text_output_tabs_probe(current_output) }
            }
            div { id: "gentufa-toolbar-icons-min-probe", class: "gentufa-toolbar-fit-probe is-icons is-least",
                { render_view_tabs(view_mode, current_view, true) }
                { render_text_output_tabs_probe(current_output) }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_view_tabs(
    mut view_mode: Signal<GentufaWebViewMode>,
    current: GentufaWebViewMode,
    probe: bool,
) -> Element {
    rsx! {
        div { class: "view-tabs",
            button {
                class: view_tab_class(current == GentufaWebViewMode::Blocks),
                r#type: "button",
                disabled: probe,
                tabindex: if probe { "-1" } else { "0" },
                aria_label: "Blocks",
                title: "Blocks: Boxes for each grammatical group",
                aria_current: if current == GentufaWebViewMode::Blocks { "page" } else { "false" },
                onclick: move |_| {
                    view_mode.set(GentufaWebViewMode::Blocks);
                },
                { render_gentufa_tab_face(GentufaTabIcon::Blocks, "Blocks") }
            }
            button {
                class: view_tab_class(current == GentufaWebViewMode::Tree),
                r#type: "button",
                disabled: probe,
                tabindex: if probe { "-1" } else { "0" },
                aria_label: "Tree",
                title: "Tree: Grammatical tree",
                aria_current: if current == GentufaWebViewMode::Tree { "page" } else { "false" },
                onclick: move |_| {
                    view_mode.set(GentufaWebViewMode::Tree);
                },
                { render_gentufa_tab_face(GentufaTabIcon::Tree, "Tree") }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_output_controls(
    display: Signal<GentufaDisplayState>,
    current: GentufaDisplayState,
    probe: bool,
) -> Element {
    rsx! {
        div { class: "controls output-controls",
            { render_gloss_checkbox(display, current.show_glosses, probe) }
            { render_elided_checkbox(display, current.show_elided, probe) }
            { render_compounds_checkbox(display, current.show_compounds, probe) }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_gloss_checkbox(
    mut display: Signal<GentufaDisplayState>,
    checked: bool,
    probe: bool,
) -> Element {
    rsx! {
        label {
            input {
                r#type: "checkbox",
                checked,
                disabled: probe,
                tabindex: if probe { "-1" } else { "0" },
                onchange: move |_| toggle_glosses(&mut display),
            }
            " gloss"
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_compounds_checkbox(
    mut display: Signal<GentufaDisplayState>,
    checked: bool,
    probe: bool,
) -> Element {
    rsx! {
        label {
            input {
                r#type: "checkbox",
                checked,
                disabled: probe,
                tabindex: if probe { "-1" } else { "0" },
                onchange: move |_| toggle_compounds(&mut display),
            }
            " compounds"
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_elided_checkbox(
    mut display: Signal<GentufaDisplayState>,
    checked: bool,
    probe: bool,
) -> Element {
    rsx! {
        label {
            input {
                r#type: "checkbox",
                checked,
                disabled: probe,
                tabindex: if probe { "-1" } else { "0" },
                onchange: move |_| toggle_elided(&mut display),
            }
            " elided"
        }
    }
}

#[requires(true)]
#[ensures(ret >= block.row)]
pub(super) fn block_bottom_row(block: &GentufaBlock) -> usize {
    block.row + block.row_span.saturating_sub(1)
}

#[requires(true)]
#[ensures(true)]
pub(super) fn block_has_incoming_reference(block: &GentufaBlock) -> bool {
    block
        .ref_markers
        .iter()
        .any(|marker| matches!(marker.role, ReferenceMarkerRole::Referent))
}

#[requires(true)]
#[ensures(ret == block_has_incoming_reference(block))]
pub(super) fn block_needs_reference_height_sizer(block: &GentufaBlock) -> bool {
    block_has_incoming_reference(block)
}

#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
#[requires(true)]
#[ensures(ret >= 0.0)]
pub(super) fn reference_clearance_deficit(
    reference_bottom: f64,
    label_top: f64,
    existing_growth: f64,
) -> f64 {
    let clearance = label_top + existing_growth - reference_bottom;
    (BLOCK_REFERENCE_LABEL_GAP_PX - clearance).max(0.0)
}

#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
#[requires(true)]
#[ensures(ret >= 0.0)]
pub(super) fn reference_containment_deficit(
    reference_bottom: f64,
    block_height: f64,
    existing_growth: f64,
) -> f64 {
    (reference_bottom + BLOCK_REFERENCE_CONTAINMENT_GAP_PX - block_height - existing_growth)
        .max(0.0)
}

#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
#[requires(left_start <= left_end)]
#[requires(right_start <= right_end)]
#[ensures(true)]
pub(super) fn horizontal_ranges_overlap(
    left_start: f64,
    left_end: f64,
    right_start: f64,
    right_end: f64,
) -> bool {
    left_start < right_end && right_start < left_end
}

#[cfg(feature = "desktop")]
#[requires(true)]
#[ensures(ret.left == rect.left)]
pub(super) fn platform_rect_from_reference_rect(rect: ReferenceRect) -> platform::Rect {
    platform::Rect {
        left: rect.left,
        top: rect.top,
        width: (rect.right - rect.left).max(0.0),
        height: (rect.bottom - rect.top).max(0.0),
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn blocks_grid_row_template(row_count: usize, show_glosses: bool) -> String {
    let mut tracks = Vec::with_capacity(row_count + usize::from(show_glosses));
    for _ in 0..row_count {
        tracks.push("minmax(var(--blocks-compact-min-height), auto)");
    }
    if show_glosses {
        tracks.push("auto");
    }
    if tracks.is_empty() {
        "auto".to_owned()
    } else {
        tracks.join(" ")
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_block_row_height_probe(row: usize, column_count: usize) -> Element {
    let grid_row = row + 1;
    let style = format!("grid-row: {grid_row} / span 1; grid-column: 1 / span {column_count};");
    rsx! {
        span {
            key: "row-probe-{row}",
            class: "block-row-height-probe",
            style: "{style}",
            "data-block-row": "{row}",
            aria_hidden: "true",
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_block_reference_height_sizer(block: &GentufaBlock) -> Element {
    if !block_needs_reference_height_sizer(block) {
        return rsx! {};
    }

    let bottom_row = block_bottom_row(block);
    let row = bottom_row + 1;
    let col = block.col + 1;
    let style = format!(
        "grid-row: {row} / span 1; grid-column: {col} / span {};",
        block.col_span
    );
    rsx! {
        span {
            key: "edge-height-{block.block_id}",
            class: "block-row-height-sizer",
            style: "{style}",
            "data-block-row": "{bottom_row}",
            aria_hidden: "true",
        }
    }
}

pub(super) type ExportFailure = Option<(
    GentufaResultSerial,
    String,
    Option<super::problem_report::ProblemReport>,
)>;

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
#[component]
fn BlocksExportLinks(
    export_layout: GentufaBlocksLayout,
    export_show_glosses: bool,
    export_orthography: GentufaOrthography,
    activity: Signal<AsyncActivityState>,
    export_task: Signal<Option<LatestAsyncTask>>,
    report_template: Option<super::problem_report::ProblemReport>,
    result_serial: GentufaResultSerial,
    mut failure: Signal<ExportFailure>,
) -> Element {
    let svg_layout = export_layout.clone();
    let png_layout = export_layout.clone();
    let svg_report = report_template.clone();
    rsx! {
        span {
            button { class: "export-link", r#type: "button",
                onclick: move |_| {
                    let layout = svg_layout.clone();
                    let report = svg_report.clone();
                    failure.set(None);
                    cancel_compute_channel(COMPUTE_CHANNEL_EXPORT);
                    spawn_latest_tracked(export_task, activity, AsyncTaskKind::Export, async move {
                        if let Err(error) = download_gentufa_blocks_svg_result(layout, export_show_glosses, export_orthography).await {
                            failure.set(Some((result_serial, error.clone(), report.map(|report| report.with_data(data! { error: Some(error) })))));
                        }
                    });
                }, "SVG"
            }
            button { class: "export-link", r#type: "button",
                onclick: move |_| {
                    let layout = png_layout.clone();
                    let report = report_template.clone();
                    failure.set(None);
                    cancel_compute_channel(COMPUTE_CHANNEL_EXPORT);
                    spawn_latest_tracked(export_task, activity, AsyncTaskKind::Export, async move {
                        if let Err(error) = download_gentufa_blocks_png_result(layout, export_show_glosses, export_orthography).await {
                            failure.set(Some((result_serial, error.clone(), report.map(|report| report.with_data(data! { error: Some(error) })))));
                        }
                    });
                }, "PNG"
            }

        }
    }
}

#[requires(true)]
#[ensures(block.role.is_error() && block.error_index.is_some_and(|index| index < diagnostics.len()) -> !ret.is_empty())]
#[ensures(!block.role.is_error() && matches!(orthography, GentufaOrthography::Zbalermorna) -> ret.is_empty())]
pub(super) fn block_native_title<'a>(
    block: &'a GentufaBlock,
    diagnostics: &'a [Diagnostic],
    orthography: GentufaOrthography,
) -> &'a str {
    if block.role.is_error()
        && let Some(diagnostic) = block
            .error_index
            .and_then(|error_index| diagnostics.get(error_index))
    {
        return &diagnostic.message;
    }
    if matches!(orthography, GentufaOrthography::Zbalermorna) {
        ""
    } else {
        &block.label
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_ref_marker(
    marker: &ReferenceMarker,
    reference_hover: Signal<ReferenceInteractionState>,
    hover_state: &ReferenceInteractionState,
    orthography: GentufaOrthography,
) -> Element {
    let view = reference_marker_view_model(marker, hover_state).into_data();
    let class = view.class;
    let role = view.role_attr;
    let kind = view.kind;
    let Some(key) = view.key else {
        // Nothing can follow a marker without an identity, so it is only text.
        return rsx! {
            span {
                class: "{class}",
                "data-ref-role": "{role}",
                "data-ref-kind": "{kind}",
                { render_reference_label(&marker.label, orthography) }
            }
        };
    };
    let attribute = key.to_string();
    let hovered = HoveredReference { key };
    let enter_marker = hovered.clone();
    let leave_marker = hovered.clone();
    let move_marker = hovered.clone();
    let enter_hover = reference_hover;
    let leave_hover = reference_hover;
    let move_hover = reference_hover;
    if let Some(tooltip) = &marker.tooltip {
        let host_class = reference_tooltip_host_class(marker, &hover_state.cards_open);
        let base_path = router_base_path();
        let click_state = reference_hover;
        let key_state = reference_hover;
        let key_marker = hovered.clone();
        let click_tooltip = Rc::new(tooltip.clone());
        rsx! {
            span {
                class: "{host_class}",
                // Pointer hover shows only the arrows. It never opens the cards.
                onpointerenter: move |event| {
                    reference_label_pointer_enter(enter_hover, &enter_marker, &event.pointer_type());
                },
                onpointerleave: move |event| {
                    reference_label_pointer_leave(leave_hover, &leave_marker, &event.pointer_type());
                },
                onpointermove: move |event| {
                    reference_label_pointer_move(move_hover, &move_marker, &event.pointer_type());
                },
                button {
                    r#type: "button",
                    class: "reference-tooltip-trigger",
                    "data-reading": marker.label.choice.clone().or_else(||marker.label.alternative.as_ref().map(|a|a.hint.clone())).or_else(||marker.label.join.as_ref().map(|j|j.hint.clone())),
                    aria_expanded: reference_tooltip_matches_marker(marker, &hover_state.cards_open),
                    aria_controls: "reference-tooltip-overlay",
                    aria_haspopup: "dialog",
                    // The button is focusable. Enter and Space fire a
                    // button click, so they toggle the cards through
                    // `onclick` with no extra key handler.
                    onkeydown: move |event| {
                        if event.key() == Key::Escape {
                            event.prevent_default();
                            event.stop_propagation();
                            close_reference_cards(key_state, true);
                        } else if event.key() == Key::ArrowDown && focus_reference_tooltip_card(&key_marker) {
                            event.prevent_default();
                        }
                    },
                    onclick: move |event| {
                        event.stop_propagation();
                        toggle_reference_cards(&event, click_state, &hovered, Rc::clone(&click_tooltip), &base_path);
                    },
                    span {
                        class: "{class}",
                        "data-ref-role": "{role}",
                        "data-ref-kind": "{kind}",
                        "data-ref-key": "{attribute}",
                        { render_reference_label(&marker.label, orthography) }
                    }
                }
            }
        }
    } else {
        rsx! {
            span {
                class: "{class}",
                "data-ref-role": "{role}",
                "data-ref-kind": "{kind}",
                "data-ref-key": "{attribute}",
                onpointerenter: move |event| {
                    reference_label_pointer_enter(enter_hover, &enter_marker, &event.pointer_type());
                },
                onpointerleave: move |event| {
                    reference_label_pointer_leave(leave_hover, &leave_marker, &event.pointer_type());
                },
                onpointermove: move |event| {
                    reference_label_pointer_move(move_hover, &move_marker, &event.pointer_type());
                },
                { render_reference_label(&marker.label, orthography) }
            }
        }
    }
}

#[invariant(!self.class.is_empty())]
#[invariant(!self.role_attr.is_empty())]
#[invariant(!self.kind.is_empty())]
#[invariant(self.native_title.is_none())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ReferenceMarkerViewModel {
    class: String,
    role_attr: &'static str,
    kind: String,
    pub(super) key: Option<ReferenceMarkerKey>,
    pub(super) has_tooltip: bool,
    pub(super) native_title: Option<String>,
}

#[requires(true)]
#[ensures(ret.native_title.is_none())]
pub(super) fn reference_marker_view_model(
    marker: &ReferenceMarker,
    hover_state: &ReferenceInteractionState,
) -> ReferenceMarkerViewModel {
    new!(ReferenceMarkerViewModel {
        class: reference_marker_class(marker, hover_state),
        role_attr: reference_role_attr(marker.role),
        kind: marker.kind.as_str().to_owned(),
        key: marker.key(),
        has_tooltip: marker.tooltip.is_some(),
        native_title: None,
    })
}

#[requires(true)]
#[ensures(ret.contains("reference-tooltip-host"))]
pub(super) fn reference_tooltip_host_class(
    marker: &ReferenceMarker,
    tooltip_open_state: &ReferenceCardsOpen,
) -> String {
    class_names(
        "reference-tooltip-host",
        &[(
            "is-open",
            reference_tooltip_matches_marker(marker, tooltip_open_state),
        )],
    )
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) async fn download_gentufa_blocks_svg_result(
    layout: GentufaBlocksLayout,
    show_glosses: bool,
    orthography: GentufaOrthography,
) -> Result<(), String> {
    let response = compute_request(
        COMPUTE_CHANNEL_EXPORT,
        WebComputeRequest::GentufaBlocksSvg {
            layout,
            show_glosses,
            orthography,
        },
    )
    .await?;
    let WebComputeResponse::GentufaBlocksSvg { svg } = response else {
        return Err("compute worker returned the wrong SVG export response".to_owned());
    };
    download_browser_bytes(
        "jbotci-blocks.svg",
        "image/svg+xml;charset=utf-8",
        svg.as_bytes(),
    )
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) async fn download_gentufa_blocks_svg_result(
    layout: GentufaBlocksLayout,
    show_glosses: bool,
    orthography: GentufaOrthography,
) -> Result<(), String> {
    let response = compute_request(
        COMPUTE_CHANNEL_EXPORT,
        WebComputeRequest::GentufaBlocksSvg {
            layout,
            show_glosses,
            orthography,
        },
    )
    .await?;
    let WebComputeResponse::GentufaBlocksSvg { svg } = response else {
        return Err("compute worker returned the wrong SVG export response".to_owned());
    };
    save_native_bytes("jbotci-blocks.svg", svg.as_bytes())
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_some())]
pub(super) async fn download_gentufa_blocks_svg_result(
    _layout: GentufaBlocksLayout,
    _show_glosses: bool,
    _orthography: GentufaOrthography,
) -> Result<(), String> {
    Err("gentufa SVG export is not available for this platform yet".to_owned())
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) async fn download_gentufa_blocks_png_result(
    layout: GentufaBlocksLayout,
    show_glosses: bool,
    orthography: GentufaOrthography,
) -> Result<(), String> {
    let response = compute_request(
        COMPUTE_CHANNEL_EXPORT,
        WebComputeRequest::GentufaBlocksPng {
            layout,
            show_glosses,
            orthography,
        },
    )
    .await?;
    let WebComputeResponse::GentufaBlocksPng { bytes } = response else {
        return Err("compute worker returned the wrong PNG export response".to_owned());
    };
    download_browser_bytes("jbotci-blocks.png", "image/png", &bytes)
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) async fn download_gentufa_blocks_png_result(
    layout: GentufaBlocksLayout,
    show_glosses: bool,
    orthography: GentufaOrthography,
) -> Result<(), String> {
    let response = compute_request(
        COMPUTE_CHANNEL_EXPORT,
        WebComputeRequest::GentufaBlocksPng {
            layout,
            show_glosses,
            orthography,
        },
    )
    .await?;
    let WebComputeResponse::GentufaBlocksPng { bytes } = response else {
        return Err("compute worker returned the wrong PNG export response".to_owned());
    };
    save_native_bytes("jbotci-blocks.png", &bytes)
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_some())]
pub(super) async fn download_gentufa_blocks_png_result(
    _layout: GentufaBlocksLayout,
    _show_glosses: bool,
    _orthography: GentufaOrthography,
) -> Result<(), String> {
    Err("gentufa PNG export is not available for this platform yet".to_owned())
}

#[cfg(target_arch = "wasm32")]
#[requires(!file_name.is_empty())]
#[requires(!mime_type.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) fn download_browser_bytes(
    file_name: &str,
    mime_type: &str,
    bytes: &[u8],
) -> Result<(), String> {
    let Some(window) = web_sys::window() else {
        return Err("browser window is unavailable".to_owned());
    };
    let Some(document) = window.document() else {
        return Err("browser document is unavailable".to_owned());
    };
    let Some(body) = document.body() else {
        return Err("document body is unavailable".to_owned());
    };
    let parts = js_sys::Array::new();
    let bytes = js_sys::Uint8Array::from(bytes);
    parts.push(&bytes);
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime_type);
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(parts.as_ref(), &options)
        .map_err(js_value_to_string)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(js_value_to_string)?;
    let anchor = document
        .create_element("a")
        .map_err(js_value_to_string)?
        .dyn_into::<web_sys::HtmlAnchorElement>()
        .map_err(|_| "created anchor element had an unexpected DOM type".to_owned())?;
    anchor.set_href(&url);
    anchor.set_download(file_name);
    let anchor_html: &web_sys::HtmlElement = anchor.unchecked_ref();
    let _ = anchor_html.style().set_property("display", "none");
    body.append_child(anchor.unchecked_ref())
        .map_err(js_value_to_string)?;
    anchor_html.click();
    let _ = body.remove_child(anchor.unchecked_ref());
    let _ = web_sys::Url::revoke_object_url(&url);
    Ok(())
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(!file_name.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) fn save_native_bytes(file_name: &str, bytes: &[u8]) -> Result<(), String> {
    let Some(path) = rfd::FileDialog::new().set_file_name(file_name).save_file() else {
        return Ok(());
    };
    std::fs::write(&path, bytes)
        .map_err(|error| format!("failed to write `{}`: {error}", path.display()))
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_tree_guide(guide: &GentufaTreeGuide) -> Element {
    let class = class_names(
        "indent-block tree-guide",
        &[
            ("line-top", guide.line_top),
            ("line-bottom", guide.line_bottom),
        ],
    );
    rsx! {
        span { class: "{class}", style: "--block-color: {guide.color};" }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_tree_edge_cell(
    markers: Vec<&ReferenceMarker>,
    reference_hover: Signal<ReferenceInteractionState>,
    hover_state: &ReferenceInteractionState,
    orthography: GentufaOrthography,
) -> Element {
    let has_markers = !markers.is_empty();
    rsx! {
        td { class: "col-edge col-edge-in",
            div { class: "cell-pad edge-cell",
                for marker in markers {
                    { render_ref_marker(marker, reference_hover, hover_state, orthography) }
                }
                if has_markers {
                    span { class: "ref-arrow edge-arrow", "→" }
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_tree_outgoing_edges(
    markers: Vec<&ReferenceMarker>,
    reference_hover: Signal<ReferenceInteractionState>,
    hover_state: &ReferenceInteractionState,
    orthography: GentufaOrthography,
) -> Element {
    let has_markers = !markers.is_empty();
    rsx! {
        if has_markers {
            span { class: "tree-outgoing-edge edge-cell",
                span { class: "ref-arrow edge-arrow", "→" }
                for marker in markers {
                    { render_ref_marker(marker, reference_hover, hover_state, orthography) }
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_reference_label(
    label: &ReferenceLabel,
    orthography: GentufaOrthography,
) -> Element {
    // A label quotes Lojban words, so it uses the page orthography.
    let slot_text = label
        .slot
        .as_ref()
        .map(|slot| reference_slot_display_text(slot, orthography));
    let stem = reference_stem_display_text(label, orthography);
    rsx! {
        span { class: "spa-cll-math",
            math { class: "math-var", display: "inline",
                mrow {
                    if let Some(a)=&label.alternative {if a.index==0 {mtext { "{{" }} else {mtext { "/ " }} }
                    if label.join.as_ref().is_some_and(|j|j.open) {mtext { "[" }}
                    if let Some(occurrence) = label.occurrence {
                        msub {
                            mi { "{stem}" }
                            mtext { "{occurrence}" }
                        }
                    } else {
                        mi { "{stem}" }
                    }
                    if let Some(text) = slot_text.as_deref() {
                        mtext { "⟨{text}⟩" }
                    }
                    if label.choice.is_some() {mtext { "?" }}
                    if label.join.as_ref().is_some_and(|j|j.close) {mtext { "]" }}
                    if label.alternative.as_ref().is_some_and(|a|a.index==a.last) {mtext { "}}" }}
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_reference_overlay(state: &ReferenceInteractionState) -> Element {
    // The SVG is always in the page, even while no arrow is shown, so
    // its own box can be measured as the drawing's coordinate space.
    let (width, height, paths): (f64, f64, &[String]) = match state.overlay.as_ref() {
        Some(overlay) => (
            overlay.width.max(1.0),
            overlay.height.max(1.0),
            overlay.paths.as_slice(),
        ),
        None => (1.0, 1.0, &[]),
    };
    let view_box = format!("0 0 {width:.2} {height:.2}");
    rsx! {
        svg {
            class: "arrow-overlay",
            "viewBox": "{view_box}",
            "aria-hidden": "true",
            defs {
                marker {
                    id: "jbotci-ref-arrowhead",
                    "markerWidth": "7",
                    "markerHeight": "7",
                    "refX": "6",
                    "refY": "3.5",
                    orient: "auto",
                    "markerUnits": "strokeWidth",
                    path { class: "arrow-head", d: "M 0 0 L 7 3.5 L 0 7 z" }
                }
            }
            for path_data in paths.iter() {
                path {
                    class: "arrow-path",
                    d: "{path_data}",
                    "marker-end": "url(#jbotci-ref-arrowhead)"
                }
            }
        }
    }
}

/// Whether a pointer of this type hovers a label: a mouse, and
/// a hovering pen (the owner's decision of 2026-12-07: a hovering
/// pen shows arrows like a mouse). Touch never hovers, so a tap
/// cannot leave a stuck hover or stuck arrows behind.
#[requires(true)]
#[ensures(ret == (pointer_type == "mouse" || pointer_type == "pen"))]
pub(super) fn reference_pointer_hovers(pointer_type: &str) -> bool {
    pointer_type == "mouse" || pointer_type == "pen"
}

/// The pointer-enter handler for a reference label. Only a
/// hovering pointer writes pointer hover; touch leaves it alone.
#[requires(true)]
#[ensures(reference_pointer_hovers(pointer_type) -> state.peek().pointer_hovered.as_ref() == Some(marker))]
pub(super) fn reference_label_pointer_enter(
    state: Signal<ReferenceInteractionState>,
    marker: &HoveredReference,
    pointer_type: &str,
) {
    if reference_pointer_hovers(pointer_type) {
        set_reference_pointer_hover(state, marker.clone());
    }
}

/// The pointer-leave handler for a reference label. It only clears
/// pointer hover. The shown arrows are derived, so leaving a label
/// while its cards are open keeps that label's arrows.
#[requires(true)]
#[ensures(reference_pointer_hovers(pointer_type) -> state.peek().pointer_hovered.as_ref() != Some(marker))]
pub(super) fn reference_label_pointer_leave(
    state: Signal<ReferenceInteractionState>,
    marker: &HoveredReference,
    pointer_type: &str,
) {
    if reference_pointer_hovers(pointer_type) {
        clear_reference_pointer_hover(state, marker);
    }
}

/// The one write path for the interaction state. It measures
/// the overlay for the new derived target first, then writes all
/// four fields in one validated `new!`, so no transition can
/// leave an overlay with no target behind.
#[requires(true)]
#[ensures(state.peek().overlay.is_none() || state.peek().arrow_target().is_some())]
pub(super) fn commit_reference_interaction(
    mut state: Signal<ReferenceInteractionState>,
    pointer_hovered: Option<HoveredReference>,
    cards_open: ReferenceCardsOpen,
) {
    let current = state.peek().clone();
    let target = cards_open.marker().or(pointer_hovered.as_ref()).cloned();
    let measurement_id = next_reference_hover_measurement_id(&current);
    let overlay = match &target {
        Some(target) => {
            let measured_overlay = measure_reference_overlay(target);
            reference_overlay_for_measurement_request(
                &current,
                target,
                &measured_overlay,
                reference_overlay_measurement_is_async(),
            )
        }
        None => None,
    };
    state.set(new!(ReferenceInteractionState {
        pointer_hovered: pointer_hovered,
        cards_open: cards_open,
        overlay: overlay,
        measurement_id: measurement_id,
    }));
    if let Some(target) = target {
        schedule_reference_overlay_measure(state, target, measurement_id);
    }
}

#[requires(true)]
#[ensures(state.peek().pointer_hovered.as_ref() == Some(&old(hovered.clone())))]
pub(super) fn set_reference_pointer_hover(
    state: Signal<ReferenceInteractionState>,
    hovered: HoveredReference,
) {
    let cards_open = state.peek().cards_open.clone();
    commit_reference_interaction(state, Some(hovered), cards_open);
}

#[requires(true)]
#[ensures(state.peek().pointer_hovered.as_ref() != Some(marker))]
pub(super) fn clear_reference_pointer_hover(
    state: Signal<ReferenceInteractionState>,
    marker: &HoveredReference,
) {
    if state.peek().pointer_hovered.as_ref() != Some(marker) {
        return;
    }
    let cards_open = state.peek().cards_open.clone();
    commit_reference_interaction(state, None, cards_open);
}

/// The pointer-move handler for a reference label. A reset can
/// clear the hover while the pointer still rests on the label
/// (no `pointerleave` ever fires for it), so a move on the label
/// restates the hover. A move fires only on the element under the
/// pointer, so this cannot resurrect arrows for a label the
/// pointer has left. Only a hovering pointer writes pointer hover.
#[requires(true)]
#[ensures(reference_pointer_hovers(pointer_type) -> state.peek().pointer_hovered.as_ref() == Some(marker))]
pub(super) fn reference_label_pointer_move(
    state: Signal<ReferenceInteractionState>,
    marker: &HoveredReference,
    pointer_type: &str,
) {
    if !reference_pointer_hovers(pointer_type) {
        return;
    }
    if state.peek().pointer_hovered.as_ref() == Some(marker) {
        return;
    }
    set_reference_pointer_hover(state, marker.clone());
}

#[cfg(any(target_arch = "wasm32", feature = "desktop", test))]
#[requires(true)]
#[ensures(true)]
pub(super) fn refresh_reference_hover(mut state: Signal<ReferenceInteractionState>) {
    // A dropped owning scope (unmounted page, dropped VirtualDom)
    // ends the refresh quietly instead of panicking on the box.
    let Ok(current) = state.try_peek().map(|peeked| peeked.clone()) else {
        return;
    };
    let Some(target) = current.arrow_target().cloned() else {
        return;
    };
    if !reference_overlay_measurement_is_async() {
        let measured = measure_reference_overlay(&target);
        if measured == current.overlay {
            // Nothing moved since the arrows on screen were
            // measured, so there is nothing to redraw.
            return;
        }
        // Reuse the measurement just taken instead of measuring
        // a second time inside the commit.
        let measurement_id = next_reference_hover_measurement_id(&current);
        state.set(new!(ReferenceInteractionState {
            pointer_hovered: current.pointer_hovered.clone(),
            cards_open: current.cards_open.clone(),
            overlay: measured,
            measurement_id: measurement_id,
        }));
        return;
    }
    commit_reference_interaction(
        state,
        current.pointer_hovered.clone(),
        current.cards_open.clone(),
    );
}

#[cfg(any(target_arch = "wasm32", feature = "desktop"))]
#[invariant(true)]
struct ReferenceOverlayClaim {
    pending: Rc<Cell<bool>>,
}

#[cfg(any(target_arch = "wasm32", feature = "desktop"))]
impl Drop for ReferenceOverlayClaim {
    #[requires(true)]
    #[ensures(!self.pending.get())]
    fn drop(&mut self) {
        self.pending.set(false);
    }
}

/// While arrows show, re-measure them on every animation frame,
/// so a label moved by any means - a scroll of any ancestor, a
/// resize, block layout passes, the find bar, late fonts, visual
/// viewport changes - is followed within one frame without
/// naming its cause. While no arrow shows, no loop runs.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
fn start_reference_overlay_frame_loop(
    state: Signal<ReferenceInteractionState>,
    pending: Rc<Cell<bool>>,
) {
    if pending.replace(true) {
        return;
    }
    let claim = ReferenceOverlayClaim { pending };
    spawn(async move {
        let _claim = claim;
        loop {
            platform::wait_animation_frame().await;
            // A dropped box ends the loop quietly rather than
            // panicking on the next frame.
            let Ok(visible) = state
                .try_peek()
                .map(|peeked| peeked.arrow_target().is_some())
            else {
                break;
            };
            if !visible {
                break;
            }
            refresh_reference_hover(state);
        }
    });
}

/// Start the per-frame arrow loop whenever arrows show.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn use_reference_overlay_frame_loop(state: Signal<ReferenceInteractionState>) {
    let pending = use_hook(|| Rc::new(Cell::new(false)));
    use_effect(move || {
        if state.read().arrow_target().is_some() {
            start_reference_overlay_frame_loop(state, pending.clone());
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn use_reference_overlay_frame_loop(_state: Signal<ReferenceInteractionState>) {}

/// Ask for the overlay to be measured again on the next animation
/// frame. Invalidations from every label-moving change (a scroll
/// of any element, a window resize, a layout change) funnel here,
/// so the many events of one frame still cause one measurement.
#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_reference_overlay_remeasure(
    state: Signal<ReferenceInteractionState>,
    pending: Rc<Cell<bool>>,
) {
    // While no arrow shows there is nothing to re-measure, so no
    // task, message, or thread is started for it.
    if state.peek().arrow_target().is_none() {
        return;
    }
    if pending.replace(true) {
        return;
    }
    // The guard owns the clear, so a scope drop that cancels the
    // scheduled task cannot wedge the flag at `true`.
    let claim = ReferenceOverlayClaim { pending };
    platform::schedule_visual_measure_task(move || async move {
        let _claim = claim;
        refresh_reference_hover(state);
    });
}

#[requires(true)]
#[ensures(ret >= state.measurement_id)]
pub(super) fn next_reference_hover_measurement_id(state: &ReferenceInteractionState) -> u64 {
    state.measurement_id.saturating_add(1)
}

#[requires(true)]
#[ensures(measured_overlay.is_some() -> ret.as_ref() == measured_overlay.as_ref())]
#[ensures(!async_measurement && measured_overlay.is_none() -> ret.is_none())]
pub(super) fn reference_overlay_for_measurement_request(
    current: &ReferenceInteractionState,
    hovered: &HoveredReference,
    measured_overlay: &Option<ArrowOverlay>,
    async_measurement: bool,
) -> Option<ArrowOverlay> {
    if let Some(overlay) = measured_overlay {
        return Some(overlay.clone());
    }
    if async_measurement && current.arrow_target() == Some(hovered) {
        current.overlay.clone()
    } else {
        None
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(ret)]
pub(super) fn reference_overlay_measurement_is_async() -> bool {
    true
}

#[cfg(any(
    target_arch = "wasm32",
    all(not(target_arch = "wasm32"), not(feature = "desktop"))
))]
#[requires(true)]
#[ensures(!ret)]
pub(super) fn reference_overlay_measurement_is_async() -> bool {
    false
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_reference_overlay_measure(
    mut reference_hover: Signal<ReferenceInteractionState>,
    hovered: HoveredReference,
    measurement_id: u64,
) {
    spawn(async move {
        let overlay = measure_reference_overlay_desktop(&hovered).await;
        let current = reference_hover.peek().clone();
        if current.measurement_id == measurement_id
            && current.arrow_target() == Some(&hovered)
            && overlay != current.overlay
        {
            let measurement_id = current.measurement_id;
            reference_hover.set(new!(ReferenceInteractionState {
                pointer_hovered: current.pointer_hovered.clone(),
                cards_open: current.cards_open.clone(),
                overlay: overlay,
                measurement_id: measurement_id,
            }));
        }
    });
}

#[cfg(any(
    target_arch = "wasm32",
    all(not(target_arch = "wasm32"), not(feature = "desktop"))
))]
#[requires(true)]
#[ensures(true)]
pub(super) fn schedule_reference_overlay_measure(
    _reference_hover: Signal<ReferenceInteractionState>,
    _hovered: HoveredReference,
    _measurement_id: u64,
) {
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn reference_marker_class(
    marker: &ReferenceMarker,
    state: &ReferenceInteractionState,
) -> String {
    let mut class = match marker.role {
        ReferenceMarkerRole::Reference => "ref-var ref-source".to_owned(),
        ReferenceMarkerRole::Referent => "ref-var ref-target".to_owned(),
    };
    if marker.label.slot.is_some() {
        class.push_str(" place-var");
    }
    if reference_matches_hover(marker, state) {
        class.push_str(" ref-highlight");
        if marker.label.slot.is_some() {
            class.push_str(" place-highlight");
        }
    }
    class
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn reference_role_attr(role: ReferenceMarkerRole) -> &'static str {
    match role {
        ReferenceMarkerRole::Reference => "reference",
        ReferenceMarkerRole::Referent => "referent",
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn reference_matches_hover(
    marker: &ReferenceMarker,
    state: &ReferenceInteractionState,
) -> bool {
    state
        .arrow_target()
        .zip(marker.key())
        .is_some_and(|(hovered, key)| hovered.key.selects(&key))
}

#[requires(true)]
#[ensures(true)]
pub(super) fn reference_tooltip_matches_marker(
    marker: &ReferenceMarker,
    opened: &ReferenceCardsOpen,
) -> bool {
    opened
        .marker()
        .zip(marker.key())
        .is_some_and(|(opened, key)| opened.key == key)
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn measure_reference_overlay(hovered: &HoveredReference) -> Option<ArrowOverlay> {
    let window = web_sys::window()?;
    let document = window.document()?;
    // Measure in the overlay element's own box, so that the measured
    // rects and the viewBox describe the same space even when the
    // visible viewport and the layout viewport differ.
    let overlay_element = document
        .query_selector(".parse-page .arrow-overlay")
        .ok()
        .flatten()?;
    let overlay_rect = overlay_element.get_bounding_client_rect();
    let overlay_width = (overlay_rect.width()).max(1.0);
    let overlay_height = (overlay_rect.height()).max(1.0);
    let origin_left = overlay_rect.left();
    let origin_top = overlay_rect.top();
    let nodes = document
        .query_selector_all(".parse-page .ref-var[data-ref-key]")
        .ok()?;
    let mut markers = Vec::new();
    for index in 0..nodes.length() {
        let Some(node) = nodes.item(index) else {
            continue;
        };
        let Ok(element) = node.dyn_into::<web_sys::Element>() else {
            continue;
        };
        let Some(key) = element
            .get_attribute("data-ref-key")
            .and_then(|key| key.parse::<ReferenceMarkerKey>().ok())
            .filter(|key| hovered.key.selects(key))
        else {
            continue;
        };
        let Some(element_rect) = reference_rect_from_element(&element) else {
            continue;
        };
        let Some(rect) = reference_rect_relative_to(element_rect, origin_left, origin_top) else {
            continue;
        };
        markers.push(MeasuredReferenceMarker { key, rect });
    }
    let paths = reference_arrow_paths(&markers);
    if paths.is_empty() {
        return None;
    }
    try_new!(ArrowOverlay {
        width: overlay_width,
        height: overlay_height,
        paths,
    })
    .ok()
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(ret.is_none())]
pub(super) fn measure_reference_overlay(_hovered: &HoveredReference) -> Option<ArrowOverlay> {
    None
}

#[cfg(all(not(target_arch = "wasm32"), any(feature = "desktop", test)))]
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[invariant(true)]
pub(super) struct DesktopReferenceOverlayMetrics {
    pub(super) width: f64,
    pub(super) height: f64,
    pub(super) overlay_left: f64,
    pub(super) overlay_top: f64,
    pub(super) markers: Vec<DesktopReferenceMarkerMetrics>,
}

#[cfg(all(not(target_arch = "wasm32"), any(feature = "desktop", test)))]
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[invariant(true)]
pub(super) struct DesktopReferenceMarkerMetrics {
    pub(super) key: String,
    pub(super) rect: ReferenceRect,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub(super) async fn measure_reference_overlay_desktop(
    hovered: &HoveredReference,
) -> Option<ArrowOverlay> {
    let metrics: DesktopReferenceOverlayMetrics = eval_in_app_shell(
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
        const overlay = jbotciShell.querySelector(".parse-page .arrow-overlay");
        const overlayRect = overlay ? overlay.getBoundingClientRect() : { width: 1, height: 1, left: 0, top: 0 };
        return {
            width: Math.max(overlayRect.width || 1, 1),
            height: Math.max(overlayRect.height || 1, 1),
            overlay_left: overlayRect.left || 0,
            overlay_top: overlayRect.top || 0,
            markers: Array.from(jbotciShell.querySelectorAll(".parse-page .ref-var[data-ref-key]")).map((element) => ({
                key: element.getAttribute("data-ref-key") || "",
                rect: rectFor(element),
            })),
        };
        "#,
    )
    .join()
    .await
    .ok()?;
    reference_overlay_from_marker_metrics(hovered, metrics)
}

#[cfg(all(not(target_arch = "wasm32"), any(feature = "desktop", test)))]
#[requires(true)]
#[ensures(true)]
pub(super) fn reference_overlay_from_marker_metrics(
    hovered: &HoveredReference,
    metrics: DesktopReferenceOverlayMetrics,
) -> Option<ArrowOverlay> {
    let markers = metrics
        .markers
        .iter()
        .filter_map(|marker| {
            let key = marker
                .key
                .parse::<ReferenceMarkerKey>()
                .ok()
                .filter(|key| hovered.key.selects(key))?;
            let rect =
                reference_rect_relative_to(marker.rect, metrics.overlay_left, metrics.overlay_top)?;
            Some(MeasuredReferenceMarker { key, rect })
        })
        .collect::<Vec<_>>();
    let paths = reference_arrow_paths(&markers);
    if paths.is_empty() {
        None
    } else {
        try_new!(ArrowOverlay {
            width: metrics.width,
            height: metrics.height,
            paths: paths,
        })
        .ok()
    }
}

#[cfg(any(target_arch = "wasm32", feature = "desktop", test))]
/// Move a rect into the overlay element's own coordinate space, so
/// the drawing and the measurement share one space by construction.
/// Without this, browser chrome that changes the visible viewport
/// (the iOS Safari toolbar) shifts every arrow away from its label.
/// A non-finite input or an overflowing subtraction has no rect in
/// that space, so it is rejected instead of panicking.
#[requires(true)]
#[ensures(ret.is_some() -> ret.unwrap().left == rect.left - origin_left && ret.unwrap().top == rect.top - origin_top && ret.unwrap().right == rect.right - origin_left && ret.unwrap().bottom == rect.bottom - origin_top)]
#[ensures(ret.is_none() -> !(rect.left - origin_left).is_finite() || !(rect.top - origin_top).is_finite() || !(rect.right - origin_left).is_finite() || !(rect.bottom - origin_top).is_finite())]
pub(super) fn reference_rect_relative_to(
    rect: ReferenceRect,
    origin_left: f64,
    origin_top: f64,
) -> Option<ReferenceRect> {
    try_new!(ReferenceRect {
        left: rect.left - origin_left,
        top: rect.top - origin_top,
        right: rect.right - origin_left,
        bottom: rect.bottom - origin_top,
    })
    .ok()
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn reference_rect_from_element(element: &web_sys::Element) -> Option<ReferenceRect> {
    let rect = element.get_bounding_client_rect();
    try_new!(ReferenceRect {
        left: rect.left(),
        top: rect.top(),
        right: rect.right(),
        bottom: rect.bottom(),
    })
    .ok()
}

#[cfg(any(target_arch = "wasm32", feature = "desktop", test))]
/// A selected marker with its rect in the space of the overlay.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq)]
pub(super) struct MeasuredReferenceMarker {
    key: ReferenceMarkerKey,
    rect: ReferenceRect,
}

#[cfg(any(target_arch = "wasm32", feature = "desktop", test))]
/// One path for each pair of markers that a reference joins. The markers of
/// one family can belong to different references, so a source and a target of
/// the same family are not always a pair.
#[requires(true)]
#[ensures(ret.len() <= markers.len() * markers.len())]
pub(super) fn reference_arrow_paths(markers: &[MeasuredReferenceMarker]) -> Vec<String> {
    let mut paths = markers
        .iter()
        .flat_map(|source| {
            markers
                .iter()
                .filter(|target| source.key.points_to(&target.key))
                .map(|target| reference_arrow_path(source.rect, target.rect))
        })
        .collect::<Vec<_>>();
    paths.sort();
    paths.dedup();
    paths
}

#[cfg(any(target_arch = "wasm32", feature = "desktop", test))]
#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn reference_arrow_path(source: ReferenceRect, target: ReferenceRect) -> String {
    let (sx, sy) = rect_anchor_toward(source, target);
    let (tx, ty) = rect_anchor_toward(target, source);
    let dx = tx - sx;
    let dy = ty - sy;
    let distance = (dx * dx + dy * dy).sqrt();
    if distance <= f64::EPSILON {
        return format!("M {sx:.2} {sy:.2} L {tx:.2} {ty:.2}");
    }
    let curvature = (distance * 0.3).min(80.0);
    let normal_x = -dy / distance;
    let normal_y = dx / distance;
    let cx = (sx + tx) / 2.0 + normal_x * curvature;
    let cy = (sy + ty) / 2.0 + normal_y * curvature;
    format!("M {sx:.2} {sy:.2} Q {cx:.2} {cy:.2} {tx:.2} {ty:.2}")
}

#[cfg(any(target_arch = "wasm32", feature = "desktop", test))]
#[requires(true)]
#[ensures(true)]
pub(super) fn rect_anchor_toward(from: ReferenceRect, to: ReferenceRect) -> (f64, f64) {
    let from_center_x = (from.left + from.right) / 2.0;
    let from_center_y = (from.top + from.bottom) / 2.0;
    let to_center_x = (to.left + to.right) / 2.0;
    let to_center_y = (to.top + to.bottom) / 2.0;
    let dx = to_center_x - from_center_x;
    let dy = to_center_y - from_center_y;
    if dx.abs() >= dy.abs() {
        let x = if dx >= 0.0 { from.right } else { from.left };
        (x, from_center_y)
    } else {
        let y = if dy >= 0.0 { from.bottom } else { from.top };
        (from_center_x, y)
    }
}

/// The name of one result of the gentufa page. Each result that the page
/// stores takes a new serial. A new render of the same result keeps it. So
/// the page can tell a new parse from a new render, even when the two show
/// the same text.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct GentufaResultSerial(u64);

impl GentufaResultSerial {
    /// A serial that no other call returns. The counter cannot wrap: one
    /// new result each nanosecond takes centuries to reach `u64::MAX`.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn fresh() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Self(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

impl fmt::Display for GentufaResultSerial {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

/// The signals that the gentufa result region reads and changes.
#[invariant(true)]
#[derive(Clone, Copy)]
pub(super) struct GentufaResultSignals {
    pub(super) diagnostics_open: Signal<bool>,
    pub(super) active_diagnostic: Signal<Option<ActiveDiagnosticTarget>>,
    pub(super) pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
    pub(super) view_mode: Signal<GentufaWebViewMode>,
    pub(super) output: Signal<GentufaTextOutput>,
    pub(super) toolbar_layout: Signal<GentufaToolbarLayout>,
    pub(super) display: Signal<GentufaDisplayState>,
    pub(super) reference_hover: Signal<ReferenceInteractionState>,
    pub(super) activity: Signal<AsyncActivityState>,
    pub(super) export_task: Signal<Option<LatestAsyncTask>>,
    pub(super) export_failure: Signal<ExportFailure>,
}

/// The values of the gentufa result region that decide what it shows.
#[invariant(true)]
#[derive(Clone, Copy)]
pub(super) struct GentufaResultValues {
    pub(super) diagnostics_open: bool,
    pub(super) view_mode: GentufaWebViewMode,
    pub(super) output: GentufaTextOutput,
    pub(super) display: GentufaDisplayState,
    pub(super) orthography: GentufaOrthography,
    /// The result that the region shows.
    pub(super) result_serial: GentufaResultSerial,
}

/// The result region of the gentufa page as one page view: the text
/// output, the diagnostics pane and the blocks or the tree. The toolbar,
/// the reference overlay and the layout probes are drawn but not searched.
#[requires(true)]
#[ensures(true)]
pub(super) fn gentufa_result_view(
    result: &GentufaWebResult,
    source: &IndexedSource<'_>,
    signals: GentufaResultSignals,
    values: GentufaResultValues,
    base_path: &str,
    report: Option<super::problem_report::ProblemReport>,
    route: Option<WebRoute>,
) -> PageFindView {
    let content = match result {
        GentufaWebResult::Blank => page_find_empty(),
        GentufaWebResult::Error(error) => {
            let notice = diagnostics_pane_view(
                &error.diagnostics,
                source,
                Some(error.message.as_str()),
                signals.diagnostics_open,
                values.diagnostics_open,
                signals.active_diagnostic,
                signals.pending_cukta_scroll,
                base_path,
                values.orthography,
            );
            page_find_wrap(
                super::problem_report::problem_report_notice(notice, report),
                |children| rsx! { section { class: "result-section error-section", {children} } },
            )
        }
        GentufaWebResult::Success(success) => {
            gentufa_success_view(success, source, signals, values, base_path, route)
        }
    };
    freeze_page_find_view(content)
}

#[requires(true)]
#[ensures(true)]
fn gentufa_success_view(
    success: &GentufaSuccess,
    source: &IndexedSource<'_>,
    signals: GentufaResultSignals,
    values: GentufaResultValues,
    base_path: &str,
    route: Option<WebRoute>,
) -> PageFindNode {
    let reference_hover = signals.reference_hover;
    let output = signals.output;
    let view_mode = signals.view_mode;
    let display = signals.display;
    let toolbar_layout = signals.toolbar_layout;
    let output_frame = page_find_wrap(
        page_find_seq(vec![
            gentufa_surface_output_view(
                success,
                values.output,
                values.orthography,
                values.result_serial,
                base_path,
            ),
            page_find_excluded(PageFindExclusion::Control, move || {
                let toolbar_layout_value = *toolbar_layout.read();
                rsx! {
                    div {
                        id: "gentufa-view-toolbar",
                        class: "view-toolbar {toolbar_layout_value.class()}",
                        match toolbar_layout_value {
                            #[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
                            GentufaToolbarLayout::IconsStacked => rsx! {
                                { render_text_output_tabs(output, values.output) }
                                { render_view_tabs(view_mode, values.view_mode, false) }
                                { render_output_controls(display, values.display, false) }
                            },
                            #[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
                            GentufaToolbarLayout::IconsControlsBelow => rsx! {
                                { render_view_tabs(view_mode, values.view_mode, false) }
                                { render_text_output_tabs(output, values.output) }
                                { render_output_controls(display, values.display, false) }
                            },
                            _ => rsx! {
                                { render_view_tabs(view_mode, values.view_mode, false) }
                                { render_output_controls(display, values.display, false) }
                                { render_text_output_tabs(output, values.output) }
                            },
                        }
                        div { class: "view-toolbar-divider", aria_hidden: "true" }
                    }
                }
            }),
        ]),
        |children| rsx! { div { class: "gentufa-output-frame", {children} } },
    );
    let structure = match values.view_mode {
        GentufaWebViewMode::Blocks => gentufa_blocks_view(
            success,
            values.display.show_glosses,
            values.orthography,
            reference_hover,
            signals.activity,
            signals.export_task,
            signals.export_failure,
            values.result_serial,
            route.as_ref().map(|route| {
                super::problem_report::ProblemReport::failure(base_path, route, String::new())
            }),
        ),
        GentufaWebViewMode::Tree => gentufa_tree_view(success, values.orthography, reference_hover),
    };
    page_find_wrap(
        page_find_seq(vec![
            page_find_excluded(PageFindExclusion::Chrome, move || {
                render_reference_overlay(&reference_hover.read())
            }),
            output_frame,
            page_find_excluded(PageFindExclusion::LayoutProbe, move || {
                render_gentufa_toolbar_fit_probe(
                    view_mode,
                    values.view_mode,
                    display,
                    values.display,
                    values.output,
                )
            }),
            diagnostics_pane_view(
                &success.diagnostics,
                source,
                None,
                signals.diagnostics_open,
                values.diagnostics_open,
                signals.active_diagnostic,
                signals.pending_cukta_scroll,
                base_path,
                values.orthography,
            ),
            structure,
        ]),
        |children| rsx! { section { class: "result-section", {children} } },
    )
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gentufa_surface_output_view(
    success: &GentufaSuccess,
    output: GentufaTextOutput,
    orthography: GentufaOrthography,
    result_serial: GentufaResultSerial,
    base_path: &str,
) -> PageFindNode {
    let mut next_tooltip_id = 0;
    let mut tooltips = Vec::new();
    let content = match output {
        GentufaTextOutput::Groups => gentufa_bracket_fragments_content_view(
            &success.bracket_fragments,
            orthography,
            base_path,
            &mut next_tooltip_id,
            &mut tooltips,
        ),
        GentufaTextOutput::Plain => gentufa_bracket_fragments_content_view(
            &success.plain_fragments,
            orthography,
            base_path,
            &mut next_tooltip_id,
            &mut tooltips,
        ),
        // Every result holds a presentation or an error. The compute worker
        // imports the app module of its own page, and no result outlives the
        // page load, so the result and this view always come from one build.
        // The text below covers a result without either, which the type does
        // not exclude but no normal use produces.
        GentufaTextOutput::Mekso => match &success.mekso_presentation {
            Some(presentation) => gentufa_mekso_presentation_view(
                presentation,
                result_serial,
                orthography,
                base_path,
                &mut next_tooltip_id,
                &mut tooltips,
            ),
            None => page_find_text(
                success
                    .mekso_error
                    .as_deref()
                    .unwrap_or("Mekso output is unavailable for this result."),
            ),
        },
        GentufaTextOutput::Ipa => match success.ipa_text.as_data() {
            data!(GentufaIpaText::Pronunciation(text)) => page_find_text(text.as_str()),
            data!(GentufaIpaText::Absence) => page_find_empty(),
            data!(GentufaIpaText::Error { message }) => page_find_text(message.as_str()),
        },
    };
    let mode = output.query_value();
    let active_tab_id = output.tab_id();
    let content = page_find_wrap(content, move |children| {
        rsx! {
            pre {
                id: "gentufa-text-output",
                class: "brackets-output compact-output",
                role: "tabpanel",
                tabindex: "0",
                aria_labelledby: "{active_tab_id}",
                "data-mode": "{mode}",
                // Keyboard moves between a word and its external card stay
                // inside this output.
                "data-dictionary-tooltip-scope": "true",
                span { class: "brackets-output-markup", {children} }
            }
        }
    });
    let tooltips = page_find_wrap(page_find_seq(tooltips), |children| {
        rsx! { div { class: "bracket-tooltip-layer", {children} } }
    });
    page_find_wrap(page_find_seq(vec![content, tooltips]), |children| {
        rsx! {
            div { class: "brackets-section",
                div { class: "brackets-output-stack", {children} }
            }
        }
    })
}

#[requires(true)]
#[ensures(*next_tooltip_id >= old(*next_tooltip_id))]
#[ensures(
    *next_tooltip_id + old(tooltips.len()) == old(*next_tooltip_id) + tooltips.len(),
    "each new card takes the next identifier"
)]
fn gentufa_mekso_presentation_view(
    presentation: &GentufaMeksoPresentation,
    result_serial: GentufaResultSerial,
    orthography: GentufaOrthography,
    base_path: &str,
    next_tooltip_id: &mut usize,
    tooltips: &mut Vec<PageFindNode>,
) -> PageFindNode {
    // One search run holds the words and the formulas, so a hit can cross
    // the edge of a formula into the words beside it.
    page_find_run(
        presentation
            .runs
            .iter()
            .enumerate()
            .map(|(index, run)| match run.as_data() {
                data!(GentufaMeksoRun::Plain { fragments }) => {
                    gentufa_bracket_fragments_content_view(
                        fragments,
                        orthography,
                        base_path,
                        next_tooltip_id,
                        tooltips,
                    )
                }
                data!(GentufaMeksoRun::Formula {
                    space_before,
                    original,
                    expression,
                    linear,
                    markdown,
                }) => {
                    let mathml = mekso_mathml(expression, Indentation::compact());
                    let linear_data = linear.clone();
                    let popup_id = format!("mekso-popup-{index}");
                    let controls = popup_id.clone();
                    // The formula and its popup form one pair. The shell
                    // controller finds the pair by `data-mekso-pair` and owns
                    // its state, so neither element has handlers of its own.
                    // The key names the result as well as the run. A new
                    // parse can put another formula at the same run, and
                    // the open popup must then close, not show the new one.
                    let pair_key = format!("{result_serial}-{index}");
                    let formula_key = pair_key.clone();
                    // The direction marks separate Hebrew runs on screen.
                    // A search can cross either edge of a run.
                    let search = linear.replace('\u{200e}', "");
                    let formula = page_find_searchable_math(search, move || {
                        // A browser that lays out no MathML shows the linear
                        // spelling instead. Each mount asks the probe again.
                        let math = if MEKSO_MATHML_SUPPORT() == Some(false) {
                            rsx! { span { class: "mekso-math", "{linear_data}" } }
                        } else {
                            rsx! { span { class: "mekso-math", dangerous_inner_html: "{mathml}" } }
                        };
                        rsx! {
                            span {
                                class: "mekso-formula",
                                role: "button",
                                tabindex: "0",
                                aria_haspopup: "dialog",
                                aria_expanded: "false",
                                aria_label: "{linear_data}",
                                aria_controls: "{controls}",
                                "data-mekso-pair": "{formula_key}",
                                "data-mekso-linear": "{linear_data}",
                                onmounted: move |_| mekso_formula_mounted(),
                                {math}
                            }
                        }
                    });
                    // The cards of the words join the card layer of the
                    // output, like the cards of the plain words.
                    let words = gentufa_bracket_fragments_content_view(
                        original,
                        orthography,
                        base_path,
                        next_tooltip_id,
                        tooltips,
                    );
                    let texts = new!(MeksoPopupTexts {
                        lojban: gentufa_mekso_fragments_text(original),
                        linear: linear.clone(),
                        markdown: markdown.clone(),
                        mathml: mekso_mathml(expression, Indentation::default()),
                    });
                    // The popup repeats the formula, so find skips it: the
                    // formula itself is searchable by its linear text.
                    let popup = page_find_excluded(PageFindExclusion::Chrome, move || {
                        mekso_popup_view(&pair_key, &popup_id, &words, &texts)
                    });
                    // The space before the formula is the one that plain
                    // writes before its words, so a hit can cross it.
                    let mut parts = Vec::with_capacity(3);
                    if *space_before {
                        parts.push(page_find_text(" "));
                    }
                    parts.extend([formula, popup]);
                    page_find_seq(parts)
                }
            })
            .collect(),
    )
}

/// The MathML of a formula. The formula in the line uses the compact
/// markup, and the MathML tab of its popup shows indented source.
#[requires(true)]
#[ensures(ret.starts_with("<math"))]
fn mekso_mathml(expression: &jbotci_output::mekso::MeksoExpr, indent: Indentation) -> String {
    let mut mathml = Vec::new();
    jbotci_output::mekso::write_inline_mathml(expression, indent, &mut mathml)
        .expect("writing MathML to a byte vector cannot fail");
    String::from_utf8(mathml).expect("MathML is UTF-8")
}

/// A tab of the formula popup, in the order of the tab row.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MeksoTab {
    Lojban,
    Linear,
    Markdown,
    Mathml,
}

impl MeksoTab {
    const ALL: [MeksoTab; 4] = [
        MeksoTab::Lojban,
        MeksoTab::Linear,
        MeksoTab::Markdown,
        MeksoTab::Mathml,
    ];

    /// The name that the shell controller and the stylesheet use.
    #[requires(true)]
    #[ensures(!ret.is_empty() && ret.bytes().all(|byte| byte.is_ascii_lowercase()))]
    fn key(self) -> &'static str {
        match self {
            MeksoTab::Lojban => "lojban",
            MeksoTab::Linear => "linear",
            MeksoTab::Markdown => "markdown",
            MeksoTab::Mathml => "mathml",
        }
    }

    #[requires(true)]
    #[ensures(ret.eq_ignore_ascii_case(self.key()))]
    fn label(self) -> &'static str {
        match self {
            MeksoTab::Lojban => "Lojban",
            MeksoTab::Linear => "Linear",
            MeksoTab::Markdown => "Markdown",
            MeksoTab::Mathml => "MathML",
        }
    }
}

/// What Copy copies on each tab of a formula popup: the text of the tab as
/// it shows.
#[invariant(!linear.is_empty() && markdown.starts_with('$') && mathml.starts_with("<math"))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct MeksoPopupTexts {
    lojban: String,
    linear: String,
    markdown: String,
    mathml: String,
}

impl MeksoPopupTexts {
    #[requires(true)]
    #[ensures(true)]
    fn text(&self, tab: MeksoTab) -> &str {
        match tab {
            MeksoTab::Lojban => &self.lojban,
            MeksoTab::Linear => &self.linear,
            MeksoTab::Markdown => &self.markdown,
            MeksoTab::Mathml => &self.mathml,
        }
    }
}

/// The popup of the formula with pair key `pair_key`: a tab for each form
/// of the formula, and a Copy icon in each tab. It renders hidden on the
/// Lojban tab. The shell controller opens it, places it and switches its
/// tabs.
#[requires(!pair_key.is_empty() && !popup_id.is_empty())]
#[ensures(true)]
fn mekso_popup_view(
    pair_key: &str,
    popup_id: &str,
    words: &PageFindNode,
    texts: &MeksoPopupTexts,
) -> Element {
    rsx! {
        div {
            id: "{popup_id}",
            class: "mekso-popup",
            role: "dialog",
            aria_label: "Formula text",
            hidden: true,
            "data-mekso-pair": "{pair_key}",
            div { class: "mekso-tabs", role: "tablist", aria_label: "Form of the formula",
                for tab in MeksoTab::ALL {
                    button {
                        class: "mekso-tab",
                        r#type: "button",
                        role: "tab",
                        id: "{popup_id}-tab-{tab.key()}",
                        aria_controls: "{popup_id}-{tab.key()}",
                        aria_selected: if tab == MeksoTab::Lojban { "true" } else { "false" },
                        tabindex: if tab == MeksoTab::Lojban { "0" } else { "-1" },
                        "data-mekso-tab": tab.key(),
                        "data-label": tab.label(),
                        {tab.label()}
                    }
                }
            }
            for tab in MeksoTab::ALL {
                div {
                    class: "mekso-pane",
                    id: "{popup_id}-{tab.key()}",
                    role: "tabpanel",
                    aria_labelledby: "{popup_id}-tab-{tab.key()}",
                    hidden: tab != MeksoTab::Lojban,
                    "data-mekso-tab": tab.key(),
                    if tab == MeksoTab::Lojban {
                        { render_page_find_node(words, &PageFindPaint::default()) }
                    } else {
                        "{texts.text(tab)}"
                    }
                    // The tail is as wide as the icon. It stays on the last
                    // line when that line has room, and the icon takes that
                    // room. Otherwise it wraps and makes a line for the icon.
                    span { class: "mekso-tail" }
                    div { class: "mekso-dock",
                        {mekso_copy_button(texts.text(tab).to_owned())}
                    }
                }
            }
        }
    }
}

/// The Copy icon of a popup tab. The shell controller shows a check mark
/// for a moment after a copy.
#[requires(true)]
#[ensures(true)]
fn mekso_copy_button(text: String) -> Element {
    rsx! {
        button {
            class: "mekso-copy",
            r#type: "button",
            aria_label: "Copy",
            title: "Copy",
            onclick: move |_| copy_text_to_clipboard(&text),
            { render_copy_icon() }
            svg {
                class: "mekso-copied-icon",
                "viewBox": "0 0 24 24",
                "aria-hidden": "true",
                path {
                    d: "M4 13l5 5L20 6",
                    fill: "none",
                    stroke: "currentColor",
                    stroke_width: "2.6",
                    stroke_linecap: "round",
                    stroke_linejoin: "round",
                }
            }
        }
    }
}

/// Whether this browser lays out MathML: `None` until a formula mounts and
/// the probe answers. The formula view reads it, so a browser without MathML
/// layout gets the linear spelling from the view itself.
static MEKSO_MATHML_SUPPORT: GlobalSignal<Option<bool>> = Signal::global(|| None);

#[cfg(any(target_arch = "wasm32", feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
fn mekso_probe_mathml_support() {
    spawn(async move {
        // In the browser the shell is the document, which takes no second
        // element child, so the probe goes into its body.
        let supported = eval_in_app_shell(
            r#"return (() => {
                if (window.__jbotciMathmlSupport === true) { return true; }
                const namespace = 'http://www.w3.org/1998/Math/MathML';
                const math = document.createElementNS(namespace, 'math');
                const parts = ['mfrac', 'mroot', 'msup', 'msub'];
                for (const name of parts) {
                    const construct = document.createElementNS(namespace, name);
                    const number = document.createElementNS(namespace, 'mn');
                    number.textContent = '1';
                    construct.appendChild(number);
                    math.appendChild(construct);
                }
                math.style.position = 'absolute';
                math.style.visibility = 'hidden';
                math.style.pointerEvents = 'none';
                const host = jbotciShell instanceof Document ? jbotciShell.body : jbotciShell;
                host.appendChild(math);
                const supported = parts.every(name => math.querySelector(name).getBoundingClientRect().height > 0);
                math.remove();
                window.__jbotciMathmlSupport = supported;
                return supported;
            })();"#,
        )
        .join::<bool>()
        .await;
        // A host without a shell answers nothing, and the formulas keep their
        // MathML.
        if let Ok(supported) = supported
            && MEKSO_MATHML_SUPPORT() != Some(supported)
        {
            *MEKSO_MATHML_SUPPORT.write() = Some(supported);
        }
    });
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(true)]
fn mekso_probe_mathml_support() {}

/// A formula mounted: install the shell controller and probe MathML layout.
#[requires(true)]
#[ensures(true)]
fn mekso_formula_mounted() {
    mekso_install_controller();
    mekso_probe_mathml_support();
}

/// The shell controller for formulas, installed once per shell. Its native
/// listeners run synchronously, so the copy listener decides on the spot
/// whether the browser copies as usual.
///
/// Each formula and its popup form one pair, and one popup is open at a
/// time. A click on the formula, or Enter or Space on it, opens its popup
/// and the same action closes it. A click that ends a drag selection is not
/// a click on the formula. A click on another formula moves the popup there.
/// A press outside the pair closes the popup. The hover card of a word in
/// the popup counts as inside. Escape anywhere in the output, or with
/// nothing focused, closes the open popup and puts focus back on its
/// formula, unless another control used the key. Focus that leaves the pair
/// closes nothing. Hover and focus open nothing. When the popup opens or the
/// user picks another tab, the page scrolls once, just enough to show the
/// whole popup.
///
/// The popup opens on the tab used last, for any formula. The first popup
/// of a page load opens on the first tab, Lojban. The tab lives in this
/// script, so a new page load forgets it. Left and right arrows on a tab
/// switch tabs. After a copy, the icon shows a check mark for 1.4 seconds.
///
/// The open popup stands under its formula, left-aligned with it, and moves
/// left to keep a 16px gutter. Its anchor moves when lines wrap, the window
/// resizes, Find marks change the text, or fonts and MathML lay out late,
/// and none of these has one event. So the controller places the open popup
/// again on each animation frame while it is open. A pass writes only
/// offsets that changed, and it never moves the focus. A new render, such
/// as Find marks around a formula, can replace the formula or the popup
/// element. The pass finds the open pair again by its key and gives a new
/// element the open state back. If the pair is gone, the popup closes.
///
/// Copying a selection that meets a formula copies that whole formula once,
/// as its linear text, in document order with the selected prose around it.
/// Cards and popups are left out. A selection inside one popup, or one that
/// meets no formula, copies as usual. The rule reads the live selection
/// endpoints, so it is the same with MathML or the linear fallback and with
/// or without Find marks around a formula.
#[cfg(any(target_arch = "wasm32", feature = "desktop"))]
const MEKSO_CONTROLLER: &str = r#"(() => {
    const shells = window[Symbol.for('jbotci.shellControllers')] ??= new Map();
    let controllers = shells.get(jbotciShellKey);
    if (!controllers) {
        controllers = new Map();
        shells.set(jbotciShellKey, controllers);
    }
    if (jbotciShell.__jbotciMeksoController) { return; }
    let disposed = false;
    jbotciShell.__jbotciMeksoController = true;
    const margin = 16;
    const gap = 5;
    const elementOf = (node) => !node ? null : (node.nodeType === Node.ELEMENT_NODE ? node : node.parentElement);
    // The formula, its popup, or the card of a word inside that popup: the
    // card hangs in the card layer of the output, and the word names it by
    // `data-dictionary-tooltip-target`.
    const memberOf = (element) => {
        const member = element.closest('.mekso-formula, .mekso-popup');
        if (member) { return member; }
        const card = element.closest('.bracket-dictionary-tooltip-external');
        if (!card || !card.id) { return null; }
        const word = jbotciShell.querySelector(`[data-dictionary-tooltip-target="${CSS.escape(card.id)}"]`);
        return word ? word.closest('.mekso-popup') : null;
    };
    // A pair is found by its key in its output, never kept by element: a
    // new render, such as Find marks around a formula, can replace the
    // formula or the popup element while the pair stays the same.
    const find = (scope, key) => {
        if (!scope.isConnected) { return null; }
        const escaped = CSS.escape(key);
        const formula = scope.querySelector(`.mekso-formula[data-mekso-pair="${escaped}"]`);
        const popup = scope.querySelector(`.mekso-popup[data-mekso-pair="${escaped}"]`);
        return formula && popup ? { scope, key, formula, popup } : null;
    };
    const pairOf = (node) => {
        const element = elementOf(node);
        const member = element && memberOf(element);
        if (!member) { return null; }
        return find(member.closest('#gentufa-text-output') || jbotciShell, member.dataset.meksoPair ?? '');
    };
    const same = (pair, other) => !!pair && !!other && pair.scope === other.scope && pair.key === other.key;
    const tabsOf = (popup) => Array.from(popup.querySelectorAll(':scope > .mekso-tabs > .mekso-tab'));
    // The tab used last. `null` until the first switch: the first tab.
    let lastTab = null;
    const currentTab = (popup) => {
        const tabs = tabsOf(popup);
        return tabs.some((button) => button.dataset.meksoTab === lastTab) ? lastTab : tabs[0].dataset.meksoTab;
    };
    // A text that scrolls takes focus, so the keyboard can scroll it. Fonts
    // and MathML can lay out after the popup opens, so each placement pass
    // asks again.
    const focusable = (pane) => {
        const scrolls = pane.scrollHeight > pane.clientHeight;
        if (scrolls && pane.tabIndex !== 0) { pane.tabIndex = 0; }
        if (!scrolls && pane.hasAttribute('tabindex')) { pane.removeAttribute('tabindex'); }
    };
    const select = (pair, tab, focus) => {
        lastTab = tab;
        for (const button of tabsOf(pair.popup)) {
            const selected = button.dataset.meksoTab === tab;
            button.setAttribute('aria-selected', selected ? 'true' : 'false');
            button.tabIndex = selected ? 0 : -1;
            if (selected && focus) { button.focus(); }
        }
        for (const pane of pair.popup.querySelectorAll(':scope > .mekso-pane')) {
            pane.hidden = pane.dataset.meksoTab !== tab;
            if (pane.hidden) { continue; }
            pane.scrollTop = 0;
            focusable(pane);
        }
    };
    let open = null;
    // Finds the open pair again and brings a replaced element back to the
    // open state: a new formula element gets `aria-expanded`, and a new
    // popup element, which renders hidden on the first tab, shows the tab
    // used last. If the pair is gone, nothing is open. A new parse changes
    // the key, and the page can keep the old elements for the new pair, so
    // the old popup hides and the old formula is no longer expanded.
    const refresh = () => {
        if (!open) { return null; }
        const pair = find(open.scope, open.key);
        if (open.popup.isConnected && (!pair || pair.popup !== open.popup)) { open.popup.hidden = true; }
        if (!pair) {
            if (open.formula.isConnected) { open.formula.setAttribute('aria-expanded', 'false'); }
            open = null;
            return null;
        }
        if (pair.popup.hidden) {
            pair.popup.hidden = false;
            select(pair, currentTab(pair.popup), false);
        }
        if (pair.formula.getAttribute('aria-expanded') !== 'true') { pair.formula.setAttribute('aria-expanded', 'true'); }
        open = pair;
        return pair;
    };
    let frame = 0;
    const place = () => {
        frame = 0;
        const pair = refresh();
        if (!pair) { return; }
        const { formula, popup } = pair;
        const pane = popup.querySelector(':scope > .mekso-pane:not([hidden])');
        if (pane) { focusable(pane); }
        const host = popup.offsetParent;
        if (host) {
            // The offsets are from the padding box of the positioned
            // ancestor, so its border does not count.
            const origin = host.getBoundingClientRect();
            const anchor = formula.getBoundingClientRect();
            const limit = document.documentElement.clientWidth - margin;
            const left = Math.max(margin, Math.min(anchor.left, limit - popup.offsetWidth)) - origin.left - host.clientLeft;
            const top = anchor.bottom + gap - origin.top - host.clientTop;
            // Layout rounds positions to a fraction of a pixel, so a smaller
            // difference is the same place.
            const moved = (value, current) => current === '' || Math.abs(parseFloat(current) - value) > 0.5;
            if (moved(left, popup.style.left)) { popup.style.left = `${left}px`; }
            if (moved(top, popup.style.top)) { popup.style.top = `${top}px`; }
        }
        frame = requestAnimationFrame(place);
    };
    const close = (focus) => {
        const pair = refresh();
        if (!pair) { return; }
        const { formula, popup } = pair;
        open = null;
        cancelAnimationFrame(frame);
        frame = 0;
        popup.hidden = true;
        formula.setAttribute('aria-expanded', 'false');
        if (focus) { formula.focus(); }
    };
    // Places the popup at once and scrolls the page just enough to show it.
    // An open and a tab change by the user each call it once. The frame loop
    // never scrolls, because that would fight a scroll by the user.
    const reveal = (pair) => {
        cancelAnimationFrame(frame);
        place();
        pair.popup.scrollIntoView({ block: 'nearest' });
    };
    const show = (pair) => {
        close(false);
        open = pair;
        pair.popup.hidden = false;
        pair.formula.setAttribute('aria-expanded', 'true');
        select(pair, currentTab(pair.popup), false);
        // The first placement runs at once, so the popup never paints at its
        // old place.
        reveal(pair);
    };
    const toggle = (pair) => (same(refresh(), pair) ? close(false) : show(pair));
    const copiedTimers = new WeakMap();
    const activeCopiedTimers = new Set();
    const copied = (button) => {
        // Safari focuses no button on a click. The focus goes to the button,
        // so it stays in the popup and Escape still closes it. Safari counts
        // a focus by script as a focus by keyboard and draws the focus ring,
        // so the call asks for no ring. A click already focused the button
        // in the other browsers, so the call changes nothing there.
        if (document.activeElement !== button) { button.focus({ preventScroll: true, focusVisible: false }); }
        button.classList.add('is-done');
        button.setAttribute('aria-label', 'Copied');
        button.title = 'Copied';
        const existing = copiedTimers.get(button);
        if (existing !== undefined) {
            clearTimeout(existing);
            activeCopiedTimers.delete(existing);
        }
        const timerId = setTimeout(() => {
            activeCopiedTimers.delete(timerId);
            if (disposed) { return; }
            button.classList.remove('is-done');
            button.setAttribute('aria-label', 'Copy');
            button.title = 'Copy';
        }, 1400);
        activeCopiedTimers.add(timerId);
        copiedTimers.set(button, timerId);
    };
    const onClick = (event) => {
        if (disposed) { return; }
        const element = elementOf(event.target);
        const pair = element && pairOf(element);
        if (!pair) { return; }
        if (pair.formula.contains(element)) {
            // The end of a drag selection is not a click on the formula.
            const selection = window.getSelection();
            if (selection && !selection.isCollapsed) { return; }
            toggle(pair);
            return;
        }
        const tab = element.closest('.mekso-tab');
        if (tab && pair.popup.contains(tab)) {
            select(pair, tab.dataset.meksoTab, true);
            reveal(pair);
            return;
        }
        const copy = element.closest('.mekso-copy');
        if (copy && pair.popup.contains(copy)) { copied(copy); }
    };
    const onPointerDown = (event) => {
        if (disposed || !refresh()) { return; }
        if (!same(pairOf(event.target), open)) { close(false); }
    };
    const onKeyDown = (event) => {
        if (disposed) { return; }
        const element = elementOf(event.target);
        // A card handles its own keys.
        if (!element || element.closest('.bracket-dictionary-tooltip-external')) { return; }
        const pair = pairOf(element);
        // The open popup owns an Escape that no other control used, from
        // any item of its output, so focus that left the pair can still
        // close it. Find and other controls outside the output keep the key.
        if (event.key === 'Escape') {
            const current = refresh();
            if (!current || event.defaultPrevented) { return; }
            const unfocused = element === document.body || element === document.documentElement;
            if (unfocused || current.scope.contains(element)) {
                event.preventDefault();
                close(true);
            }
            return;
        }
        if (!pair) { return; }
        if (element === pair.formula && (event.key === 'Enter' || event.key === ' ')) {
            event.preventDefault();
            toggle(pair);
            return;
        }
        const tab = element.closest('.mekso-tab');
        if (tab && pair.popup.contains(tab) && (event.key === 'ArrowLeft' || event.key === 'ArrowRight')) {
            event.preventDefault();
            const tabs = tabsOf(pair.popup);
            const step = event.key === 'ArrowRight' ? 1 : tabs.length - 1;
            select(pair, tabs[(tabs.indexOf(tab) + step) % tabs.length].dataset.meksoTab, true);
            reveal(pair);
        }
    };
    const onCopy = (event) => {
        if (disposed) { return; }
        const selection = window.getSelection();
        if (!selection || selection.isCollapsed || selection.rangeCount === 0) { return; }
        const range = selection.getRangeAt(0);
        const common = elementOf(range.commonAncestorContainer);
        if (common && common.closest('.mekso-popup')) { return; }
        const scope = jbotciShell instanceof Document ? jbotciShell.body : jbotciShell;
        const meets = (formula) => {
            const whole = document.createRange();
            whole.selectNodeContents(formula);
            const part = range.cloneRange();
            if (part.compareBoundaryPoints(Range.START_TO_START, whole) < 0) {
                part.setStart(whole.startContainer, whole.startOffset);
            }
            if (part.compareBoundaryPoints(Range.END_TO_END, whole) > 0) {
                part.setEnd(whole.endContainer, whole.endOffset);
            }
            return !part.collapsed && part.toString().length > 0;
        };
        const formulas = Array.from(scope.querySelectorAll('.mekso-formula'))
            .filter((formula) => range.intersectsNode(formula) && meets(formula));
        if (formulas.length === 0) { return; }
        const expanded = range.cloneRange();
        for (const formula of formulas) {
            if (formula.contains(range.startContainer)) { expanded.setStartBefore(formula); }
            if (formula.contains(range.endContainer)) { expanded.setEndAfter(formula); }
        }
        const contents = expanded.cloneContents();
        contents.querySelectorAll('.mekso-popup, .dictionary-tooltip-card, .reference-tooltip-card').forEach((node) => node.remove());
        contents.querySelectorAll('.mekso-formula').forEach((formula) => {
            formula.replaceWith(document.createTextNode(formula.dataset.meksoLinear));
        });
        const value = String(contents.textContent ?? '');
        event.preventDefault();
        if (event.clipboardData) {
            event.clipboardData.setData('text/plain', value);
        } else if (navigator.clipboard?.writeText) {
            navigator.clipboard.writeText(value);
        }
    };
    jbotciShell.addEventListener('click', onClick);
    jbotciShell.addEventListener('pointerdown', onPointerDown);
    jbotciShell.addEventListener('keydown', onKeyDown);
    jbotciShell.addEventListener('copy', onCopy);
    const dispose = () => {
        if (disposed) { return; }
        disposed = true;
        open = null;
        cancelAnimationFrame(frame);
        frame = 0;
        for (const timerId of activeCopiedTimers) { clearTimeout(timerId); }
        activeCopiedTimers.clear();
        jbotciShell.removeEventListener('click', onClick);
        jbotciShell.removeEventListener('pointerdown', onPointerDown);
        jbotciShell.removeEventListener('keydown', onKeyDown);
        jbotciShell.removeEventListener('copy', onCopy);
        delete jbotciShell.__jbotciMeksoController;
        if (controllers.get('mekso') === dispose) {
            controllers.delete('mekso');
        }
    };
    controllers.set('mekso', dispose);
})();"#;

#[cfg(any(target_arch = "wasm32", feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
fn mekso_install_controller() {
    spawn(async move {
        let _ = eval_in_app_shell(MEKSO_CONTROLLER).await;
    });
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(true)]
fn mekso_install_controller() {
    // Hosts without a DOM have no formula to control.
}

#[requires(true)]
#[ensures(true)]
fn gentufa_mekso_fragments_text(fragments: &[GentufaBracketFragment]) -> String {
    fragments
        .iter()
        .map(gentufa_mekso_fragment_text)
        .collect::<Vec<_>>()
        .join("")
}

#[requires(true)]
#[ensures(true)]
fn gentufa_mekso_fragment_text(fragment: &GentufaBracketFragment) -> String {
    match fragment {
        GentufaBracketFragment::Text { text, .. } => text.clone(),
        GentufaBracketFragment::Span { children, .. } => gentufa_mekso_fragments_text(children),
    }
}

#[requires(true)]
#[ensures(*next_tooltip_id >= old(*next_tooltip_id))]
#[ensures(
    *next_tooltip_id + old(tooltips.len()) == old(*next_tooltip_id) + tooltips.len(),
    "each new card takes the next identifier"
)]
pub(super) fn gentufa_bracket_fragments_content_view(
    fragments: &[GentufaBracketFragment],
    orthography: GentufaOrthography,
    base_path: &str,
    next_tooltip_id: &mut usize,
    tooltips: &mut Vec<PageFindNode>,
) -> PageFindNode {
    page_find_seq(
        fragments
            .iter()
            .map(|fragment| {
                gentufa_bracket_fragment_content_view(
                    fragment,
                    orthography,
                    base_path,
                    next_tooltip_id,
                    tooltips,
                )
            })
            .collect(),
    )
}

/// One bracket fragment. A word links to its dictionary entry. Its card
/// lives outside the selectable text and is not searched.
#[requires(true)]
#[ensures(*next_tooltip_id >= old(*next_tooltip_id))]
#[ensures(
    *next_tooltip_id + old(tooltips.len()) == old(*next_tooltip_id) + tooltips.len(),
    "each new card takes the next identifier"
)]
pub(super) fn gentufa_bracket_fragment_content_view(
    fragment: &GentufaBracketFragment,
    orthography: GentufaOrthography,
    base_path: &str,
    next_tooltip_id: &mut usize,
    tooltips: &mut Vec<PageFindNode>,
) -> PageFindNode {
    match fragment {
        GentufaBracketFragment::Text { text, role } => {
            let leaf = page_find_text(text.as_str());
            match role {
                GentufaBlockRole::Normal => leaf,
                GentufaBlockRole::Elided => {
                    page_find_wrap(leaf, |children| rsx! { s { {children} } })
                }
                GentufaBlockRole::Error => page_find_wrap(leaf, |children| {
                    rsx! { span { class: "bracket-error", {children} } }
                }),
            }
        }
        GentufaBracketFragment::Span {
            color,
            href,
            tooltip,
            children,
        } => {
            let style = color
                .as_ref()
                .map(|color| format!("color: {color};"))
                .unwrap_or_default();
            let content = gentufa_bracket_fragments_content_view(
                children,
                orthography,
                base_path,
                next_tooltip_id,
                tooltips,
            );
            let Some(href) = href.clone() else {
                return page_find_wrap(content, move |children| {
                    rsx! { span { class: "bracket-fragment", style: "{style}", {children} } }
                });
            };
            let route = jbotci_route_from_href(base_path, &href);
            let Some(card) = tooltip.clone() else {
                return page_find_wrap(content, move |children| match route.clone() {
                    Some(route) => rsx! {
                        Link { class: "bracket-fragment bracket-word", style: "{style}", to: route, {children} }
                    },
                    None => rsx! {
                        a { class: "bracket-fragment bracket-word", style: "{style}", href: "{href}", {children} }
                    },
                });
            };
            let base_path = base_path.to_owned();
            let link_href = href.clone();
            let tooltip_id = format!("gentufa-bracket-tooltip-{next_tooltip_id}");
            *next_tooltip_id += 1;
            // The card is outside the copied text, so the word link names it
            // as its description for assistive technology.
            let described_by = tooltip_id.clone();
            let link = page_find_wrap(content, move |children| match route.clone() {
                Some(route) => rsx! {
                    Link { class: "bracket-word-link", to: route, aria_describedby: "{described_by}", {children} }
                },
                None => rsx! {
                    a { class: "bracket-word-link", href: "{link_href}", aria_describedby: "{described_by}", {children} }
                },
            });
            let tooltip_target = tooltip_id.clone();
            let tooltip = page_find_excluded(PageFindExclusion::Tooltip, move || {
                let trigger = TooltipHeadwordTrigger::for_link(&base_path, &href, &card);
                rsx! {
                    span {
                        id: "{tooltip_id}",
                        class: "bracket-dictionary-tooltip-external",
                        { render_dictionary_tooltip(&card, trigger, &base_path, orthography) }
                    }
                }
            });
            tooltips.push(tooltip);
            page_find_wrap(link, move |children| {
                rsx! {
                    span {
                        class: "bracket-fragment bracket-word dictionary-tooltip-host",
                        style: "{style}",
                        "data-dictionary-tooltip-target": "{tooltip_target}",
                        "data-dictionary-tooltip-preference": "below",
                        {children}
                    }
                }
            })
        }
    }
}

/// A label that the page strikes through when the parser supplied it.
#[requires(true)]
#[ensures(true)]
pub(super) fn gentufa_elidable_text_view(text: &str, elided: bool) -> PageFindNode {
    let leaf = page_find_text(text);
    if elided {
        page_find_wrap(leaf, |children| rsx! { s { {children} } })
    } else {
        leaf
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gentufa_blocks_view(
    success: &GentufaSuccess,
    show_glosses: bool,
    orthography: GentufaOrthography,
    reference_hover: Signal<ReferenceInteractionState>,
    activity: Signal<AsyncActivityState>,
    export_task: Signal<Option<LatestAsyncTask>>,
    export_failure: Signal<ExportFailure>,
    result_serial: GentufaResultSerial,
    report_template: Option<super::problem_report::ProblemReport>,
) -> PageFindNode {
    let layout = Rc::new(success.blocks_layout.clone());
    let column_count = layout.max_col.max(1);
    let column_template = repeated_parse_tree_template(column_count);
    let row_template = blocks_grid_row_template(layout.max_row, show_glosses);
    let container_class = if show_glosses {
        "blocks-container"
    } else {
        "blocks-container gloss-hidden"
    };
    let gloss_row = layout.max_row + 1;
    let max_row = layout.max_row;
    let mut grid = vec![page_find_excluded(
        PageFindExclusion::LayoutProbe,
        move || {
            rsx! {
                for row in 0..max_row {
                    { render_block_row_height_probe(row, column_count) }
                }
            }
        },
    )];
    for block in &layout.blocks {
        let sizer_block = block.clone();
        grid.push(page_find_excluded(
            PageFindExclusion::LayoutProbe,
            move || render_block_reference_height_sizer(&sizer_block),
        ));
        grid.push(gentufa_block_view(
            block,
            &success.diagnostics,
            reference_hover,
            orthography,
        ));
    }
    if show_glosses {
        grid.extend(
            layout
                .blocks
                .iter()
                .filter(|block| block.is_leaf)
                .map(|block| gentufa_gloss_block_view(block, gloss_row)),
        );
    }
    let export_layout = layout.clone();
    let export_notice = export_failure
        .read()
        .clone()
        .filter(|(serial, _, _)| *serial == result_serial)
        .map(|(_, error, report)| {
            page_find_wrap(
                super::problem_report::problem_report_notice(page_find_text(error), report),
                |children| rsx! { span { class: "spa-error", {children} } },
            )
        })
        .unwrap_or_else(page_find_empty);
    let export_controls = page_find_wrap(
        page_find_seq(vec![
            page_find_excluded(PageFindExclusion::Control, move || {
                rsx! { BlocksExportLinks {
                    export_layout: (*export_layout).clone(),
                    export_show_glosses: show_glosses,
                    export_orthography: orthography,
                    activity, export_task, report_template: report_template.clone(), result_serial, failure: export_failure,
                } }
            }),
            export_notice,
        ]),
        |children| rsx! { span { class: "blocks-svg-link", {children} } },
    );
    let content = page_find_seq(vec![
        export_controls,
        page_find_wrap(page_find_seq(grid), move |children| {
            rsx! {
                div {
                    class: "blocks-grid",
                    style: "grid-template-columns: {column_template}; grid-template-rows: {row_template};",
                    {children}
                }
            }
        }),
    ]);
    page_find_wrap(content, move |children| {
        rsx! {
            section { class: "blocks-view",
                div { class: "blocks-scroll-shell",
                    div {
                        class: "blocks-scroll-viewport",
                        "data-jbotci-blocks-scroll-viewport": "1",
                        div {
                            class: "{container_class}",
                            "data-elided": "0",
                            "data-col-count": "{column_count}",
                            {children}
                        }
                    }
                }
            }
        }
    })
}

/// One block of the blocks view. Its label is searched; its reference
/// markers and its tooltip card are not.
#[requires(true)]
#[ensures(true)]
pub(super) fn gentufa_block_view(
    block: &GentufaBlock,
    diagnostics: &[Diagnostic],
    reference_hover: Signal<ReferenceInteractionState>,
    orthography: GentufaOrthography,
) -> PageFindNode {
    let row = block.row + 1;
    let col = block.col + 1;
    let classes = block_class(block);
    let incoming = block
        .ref_markers
        .iter()
        .filter(|marker| marker.role == ReferenceMarkerRole::Referent)
        .cloned()
        .collect::<Vec<_>>();
    let outgoing = block
        .ref_markers
        .iter()
        .filter(|marker| marker.role == ReferenceMarkerRole::Reference)
        .cloned()
        .collect::<Vec<_>>();
    let incoming_class = if incoming.len() > 1 {
        "block-ref-target has-multiple"
    } else {
        "block-ref-target"
    };
    let style = format!(
        "grid-row: {row} / span {}; grid-column: {col} / span {}; --block-color: {}; background-color: {};",
        block.row_span, block.col_span, block.color, block.color
    );
    let native_title = block_native_title(block, diagnostics, orthography).to_owned();
    let token_kind = block
        .token_kind
        .map(|kind| kind.to_string())
        .unwrap_or_default();
    let label_text = page_find_wrap(
        gentufa_elidable_text_view(&block.label, block.role.is_elided()),
        |children| rsx! { span { class: "block-label-text", {children} } },
    );
    let label = match block.tooltip.clone() {
        Some(card) => {
            let base_path = router_base_path();
            let route = jbotci_route_from_href(&base_path, &card.href);
            let link_title = native_title.clone();
            let link_href = card.href.clone();
            let link = page_find_wrap(label_text, move |children| match route.clone() {
                Some(route) => rsx! {
                    Link { class: "block-label-link", to: route, title: "{link_title}", {children} }
                },
                None => rsx! {
                    a { class: "block-label-link", href: "{link_href}", title: "{link_title}", {children} }
                },
            });
            let tooltip = page_find_excluded(PageFindExclusion::Tooltip, move || {
                let trigger = TooltipHeadwordTrigger::for_link(&base_path, &card.href, &card);
                render_dictionary_tooltip(&card, trigger, &base_path, orthography)
            });
            page_find_wrap(page_find_seq(vec![link, tooltip]), |children| {
                rsx! {
                    span { class: "block-label",
                        span { class: "block-label-tooltip dictionary-tooltip-host", {children} }
                    }
                }
            })
        }
        None => {
            let title = native_title.clone();
            page_find_wrap(label_text, move |children| {
                rsx! { span { class: "block-label", title: "{title}", {children} } }
            })
        }
    };
    let content = page_find_seq(vec![
        page_find_excluded(PageFindExclusion::Chrome, move || {
            if incoming.is_empty() {
                return rsx! {};
            }
            let hover_state = reference_hover.read().clone();
            rsx! {
                span { class: "{incoming_class}",
                    for marker in incoming.iter() {
                        span { class: "ref-math ref-line",
                            { render_ref_marker(marker, reference_hover, &hover_state, orthography) }
                        }
                    }
                }
            }
        }),
        label,
        page_find_excluded(PageFindExclusion::Chrome, move || {
            if outgoing.is_empty() {
                return rsx! {};
            }
            let hover_state = reference_hover.read().clone();
            rsx! {
                span { class: "block-ref-source",
                    span { class: "ref-math",
                        for marker in outgoing.iter() {
                            span { class: "ref-arrow", "→" }
                            { render_ref_marker(marker, reference_hover, &hover_state, orthography) }
                        }
                    }
                }
            }
        }),
    ]);
    let block = block.clone();
    page_find_keyed(
        block.block_id.clone(),
        page_find_wrap(content, move |children| {
            rsx! {
                div {
                    class: "{classes}",
                    style: "{style}",
                    "data-block-id": "{block.block_id}",
                    "data-row": "{block.row}",
                    "data-rowspan": "{block.row_span}",
                    "data-col": "{block.col}",
                    "data-colspan": "{block.col_span}",
                    "data-color": "{block.color}",
                    "data-token-kind": "{token_kind}",
                    "data-raw-text": "{block.raw_text}",
                    "data-label": "{block.label}",
                    "data-error-index": block.error_index.map(|index| index.to_string()),
                    "data-node-type": "{block.node_types.join(\" \")}",
                    {children}
                }
            }
        }),
    )
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gentufa_gloss_block_view(block: &GentufaBlock, gloss_row: usize) -> PageFindNode {
    let col = block.col + 1;
    let text = block.glosses.first().map(String::as_str).unwrap_or("");
    let style = format!(
        "grid-row: {gloss_row}; grid-column: {col} / span {};",
        block.col_span
    );
    let block_id = block.block_id.clone();
    let block_col = block.col;
    let col_span = block.col_span;
    let color = block.color.clone();
    page_find_keyed(
        format!("gloss-{block_id}"),
        page_find_wrap(page_find_text(text), move |children| {
            rsx! {
                div {
                    class: "block block-gloss",
                    style: "{style}",
                    "data-block-id": "{block_id}",
                    "data-col": "{block_col}",
                    "data-colspan": "{col_span}",
                    "data-color": "{color}",
                    div { class: "gloss-list", {children} }
                }
            }
        }),
    )
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gentufa_tree_view(
    success: &GentufaSuccess,
    orthography: GentufaOrthography,
    reference_hover: Signal<ReferenceInteractionState>,
) -> PageFindNode {
    page_find_wrap(
        page_find_seq(
            success
                .tree_rows
                .iter()
                .map(|row| gentufa_tree_row_view(row, orthography, reference_hover))
                .collect(),
        ),
        |children| {
            rsx! {
                div { class: "table-view",
                    div { class: "table-wrap",
                        svg { class: "tree-lines", "aria-hidden": "true" }
                        table { class: "parse-table spa-gentufa-table",
                            tbody { {children} }
                        }
                    }
                }
            }
        },
    )
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gentufa_tree_row_view(
    row: &GentufaTreeRow,
    orthography: GentufaOrthography,
    reference_hover: Signal<ReferenceInteractionState>,
) -> PageFindNode {
    let row_class = class_names(
        "tree-row",
        &[
            ("elided-row", tree_row_is_elided(row)),
            ("tree-leaf", !row.has_children),
        ],
    );
    let parent_id = row
        .parent_id
        .map(|parent_id| parent_id.to_string())
        .unwrap_or_default();
    let indent_count = row.guides.len() + 1;
    let style = format!(
        "--row-color: {}; --block-color: {}; --indent-count: {};",
        row.color, row.color, indent_count
    );
    let incoming = row
        .ref_markers
        .iter()
        .filter(|marker| marker.role == ReferenceMarkerRole::Referent)
        .cloned()
        .collect::<Vec<_>>();
    let outgoing = row
        .ref_markers
        .iter()
        .filter(|marker| marker.role == ReferenceMarkerRole::Reference)
        .cloned()
        .collect::<Vec<_>>();
    let current_guide_class = class_names(
        "indent-block tree-current-guide",
        &[
            ("has-parent", !row.guides.is_empty()),
            ("line-bottom", row.has_children),
        ],
    );
    let guides = row.guides.clone();
    let guide_color = row.color.clone();
    let label_color = row.color.clone();
    let node_cell = page_find_wrap(
        page_find_seq(vec![
            page_find_excluded(PageFindExclusion::Chrome, move || {
                rsx! {
                    span { class: "indent-stack",
                        for guide in guides.iter() {
                            { render_tree_guide(guide) }
                        }
                        span { class: "{current_guide_class}", style: "--block-color: {guide_color};" }
                    }
                }
            }),
            page_find_wrap(page_find_text(row.label.as_str()), move |children| {
                rsx! {
                    div { class: "node-cell",
                        span { class: "node-content",
                            span { class: "node-label", style: "--block-color: {label_color};", {children} }
                        }
                    }
                }
            }),
        ]),
        |children| rsx! { td { class: "col-node", {children} } },
    );
    let mut text_cell = row
        .cells
        .iter()
        .map(|cell| {
            let class = match cell.role {
                GentufaBlockRole::Normal => "token",
                GentufaBlockRole::Elided => "token is-elided",
                GentufaBlockRole::Error => "token is-error",
            };
            page_find_wrap(
                gentufa_elidable_text_view(&cell.text, cell.role.is_elided()),
                move |children| {
                    rsx! {
                        span { class: "{class}",
                            span { class: "token-raw lojban-text", {children} }
                        }
                    }
                },
            )
        })
        .collect::<Vec<_>>();
    text_cell.push(page_find_excluded(PageFindExclusion::Chrome, move || {
        let hover_state = reference_hover.read().clone();
        render_tree_outgoing_edges(
            outgoing.iter().collect(),
            reference_hover,
            &hover_state,
            orthography,
        )
    }));
    let content = page_find_seq(vec![
        node_cell,
        page_find_excluded(PageFindExclusion::Chrome, move || {
            let hover_state = reference_hover.read().clone();
            render_tree_edge_cell(
                incoming.iter().collect(),
                reference_hover,
                &hover_state,
                orthography,
            )
        }),
        page_find_wrap(page_find_seq(text_cell), |children| {
            rsx! {
                td { class: "col-text",
                    div { class: "cell-pad tree-text-cell", {children} }
                }
            }
        }),
    ]);
    let node_id = row.node_id;
    let depth = row.depth;
    let color = row.color.clone();
    page_find_wrap(content, move |children| {
        rsx! {
            tr {
                class: "{row_class}",
                style: "{style}",
                "data-node-id": "{node_id}",
                "data-parent-id": "{parent_id}",
                "data-depth": "{depth}",
                "data-color": "{color}",
                {children}
            }
        }
    })
}
