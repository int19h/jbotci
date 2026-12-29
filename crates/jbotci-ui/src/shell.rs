use super::*;

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
pub(super) fn App() -> Element {
    #[cfg(all(target_arch = "wasm32", feature = "web"))]
    super::browser_history::use_browser_history();
    rsx! {
        Router::<JbotciRoute> {}
    }
}

/// The metadata that `route` has before the compute worker answers.
#[requires(true)]
#[ensures(!ret.title.is_empty())]
pub(super) fn route_document_meta(base_path: &str, route: &JbotciRoute) -> PageMeta {
    build_provisional_page_meta(base_path, &route.web_route)
}

/// Whether the head of the document already describes the CLL section of
/// `location`, so that it stands until the worker answers.
///
/// On a direct visit the server sends the finished title of the section. The
/// metadata of the route names no section, so it would replace that title with
/// a less exact one. `head_canonical_url` is the canonical URL in the head. It
/// tells whose metadata the head holds, because an offline page can come with
/// the head of another route. A failed request clears the head.
#[requires(true)]
#[ensures(ret -> page.meta.is_none() && page.error.is_none() && head_canonical_url.is_some())]
pub(super) fn section_head_stands(
    base_path: &str,
    location: &JbotciRoute,
    page: &CuktaAsyncPageState,
    head_canonical_url: Option<&str>,
) -> bool {
    matches!(
        &location.web_route,
        WebRoute::Cukta(CuktaWebState {
            view: CuktaWebView::Section { .. }
        })
    ) && page.meta.is_none()
        && page.error.is_none()
        && head_canonical_url.is_some_and(|url| {
            url == absolute_href_for_client(
                &route_document_meta(base_path, location)
                    .into_data()
                    .canonical_url,
            )
        })
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn document_title_from_meta(meta: &PageMeta) -> String {
    meta.title.clone()
}

#[requires(true)]
#[ensures(true)]
pub(super) fn apply_document_meta(mut document_meta: Signal<Option<PageMeta>>, meta: PageMeta) {
    sync_document_head(&meta);
    document_meta.set(Some(meta));
}

/// The metadata describing the document the browser is currently showing.
///
/// A page result carries the metadata its compute run derived from it, and that
/// metadata describes the document only while the browser is still on the route
/// it was computed for - which its canonical URL records. Gentufa text-output
/// tabs (`groups`, `plain`, `ipa`) share one parsed result, so their canonical
/// URL is updated from the current route without re-running the parser.
/// Deriving the document metadata rather than letting whichever effect ran last
/// write it keeps the title and the social tags independent of effect ordering,
/// so a result served synchronously from a cache and one awaited from the
/// compute worker land the same way, and a route change that outruns its result
/// falls back to the route's own metadata instead of keeping a stale page's.
#[requires(true)]
#[ensures(!ret.canonical_url.is_empty())]
#[expensive_ensures(ret.canonical_url == route_document_meta(base_path, location).canonical_url)]
pub(super) fn document_meta_for_route(
    base_path: &str,
    location: &JbotciRoute,
    page_meta: Option<&PageMeta>,
) -> PageMeta {
    let route_meta = route_document_meta(base_path, location);
    let Some(meta) = page_meta else {
        return route_meta;
    };
    if meta.canonical_url == route_meta.canonical_url {
        return meta.clone();
    }
    if let WebRoute::Gentufa(state) = &location.web_route
        && state.output != GentufaTextOutput::Groups
    {
        let mut compute_state = state.clone();
        compute_state.output = GentufaTextOutput::Groups;
        let compute_route = JbotciRoute::from_web_route(
            WebRoute::Gentufa(compute_state),
            location.gentufa_text_explicit,
        );
        if meta.canonical_url == route_document_meta(base_path, &compute_route).canonical_url {
            return meta.clone().with_data(data! {
                canonical_url: route_meta.into_data().canonical_url,
            });
        }
    }
    route_meta
}

/// The metadata of the page result belonging to `route`, if that page has one.
/// Only the route being displayed can describe the document, so the other
/// pages' results are not consulted at all.
#[requires(true)]
#[ensures(true)]
pub(super) fn active_page_meta(
    route: AppRoute,
    gentufa: &GentufaAsyncPageState,
    cukta: &CuktaAsyncPageState,
    vlacku: &VlackuAsyncResultState,
    gimfihi: &GimfihiAsyncResultState,
) -> Option<PageMeta> {
    match route {
        AppRoute::Gentufa => gentufa.meta.clone(),
        AppRoute::Cukta => cukta.meta.clone(),
        AppRoute::Vlacku => vlacku.meta.clone(),
        AppRoute::Gimfihi => gimfihi.meta.clone(),
        AppRoute::Settings => None,
    }
}

#[requires(true)]
#[ensures(ret.contains("STIX Two Math"))]
#[ensures(ret.contains("STIX Two Text"))]
pub(super) fn font_face_css() -> String {
    format!(
        r#"
@font-face {{
  font-family: "Noto Sans";
  src: url("{noto_sans}") format("truetype");
  font-weight: 100 900;
  font-stretch: 62.5% 100%;
  font-style: normal;
  font-display: swap;
}}

@font-face {{
  font-family: "Noto Sans";
  src: url("{noto_sans_italic}") format("truetype");
  font-weight: 100 900;
  font-stretch: 62.5% 100%;
  font-style: italic;
  font-display: swap;
}}

@font-face {{
  font-family: "STIX Two Math";
  src: url("{stix_two_math}") format("truetype");
  font-weight: 400;
  font-style: normal;
  font-display: swap;
}}

@font-face {{
  font-family: "STIX Two Text";
  src: url("{stix_two_text}") format("truetype");
  font-weight: 400;
  font-style: normal;
  font-display: swap;
}}

@font-face {{
  font-family: "STIX Two Text";
  src: url("{stix_two_text_bold}") format("truetype");
  font-weight: 700;
  font-style: normal;
  font-display: swap;
}}

@font-face {{
  font-family: "Crisa";
  src: url("{crisa}") format("opentype");
  font-weight: 400;
  font-style: normal;
  font-display: swap;
}}
"#,
        noto_sans = NOTO_SANS,
        noto_sans_italic = NOTO_SANS_ITALIC,
        stix_two_math = STIX_TWO_MATH,
        stix_two_text = STIX_TWO_TEXT,
        stix_two_text_bold = STIX_TWO_TEXT_BOLD,
        crisa = CRISA,
    )
}

#[requires(true)]
#[ensures(ret.contains(".app-topbar-brand-logo"))]
#[ensures(ret.contains(".rich-dictionary-tooltip"))]
pub(super) fn critical_startup_css() -> &'static str {
    r#"
.app-topbar-brand-logo {
  display: block;
  height: min(1.9rem, 11vw);
  width: auto;
}

.rich-dictionary-tooltip,
.rich-reference-tooltip-stack {
  position: fixed;
  left: 0;
  top: 0;
  visibility: hidden;
  pointer-events: none;
}
"#
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
pub(super) fn AppShell() -> Element {
    #[cfg(target_arch = "wasm32")]
    use_route_timers();
    use_context_provider(|| Signal::new(None::<ActiveReferenceTooltip>));
    let current_route_location = use_route::<JbotciRoute>();
    #[cfg(test)]
    if let Some(slot) = try_consume_context::<std::rc::Rc<std::cell::Cell<Option<Navigator>>>>() {
        slot.set(Some(navigator()));
    }
    let route = use_signal(|| current_route_location.app_route());
    let base_path = router_base_path();
    let initial_meta_base_path = base_path.clone();
    let initial_meta_location = current_route_location.clone();
    // `use_signal` runs its initializer on the first render only. Building the
    // route's metadata inside it keeps that work off every later render, where
    // the signal already holds what `document_meta_for_route` derived.
    // It holds nothing while the head that came with the document stands.
    let document_meta = use_signal(move || {
        let head_stands = section_head_stands(
            &initial_meta_base_path,
            &initial_meta_location,
            &CuktaAsyncPageState::default(),
            document_head_canonical_url().as_deref(),
        );
        (!head_stands).then(|| route_document_meta(&initial_meta_base_path, &initial_meta_location))
    });
    let app_history = history();
    let settings = use_signal(load_settings);
    let initial_dialect_settings = load_dialect_settings();
    let initial_settings_dialect_selection =
        initial_dialect_settings_selection(&initial_dialect_settings);
    let dialect_settings = use_signal(move || initial_dialect_settings.clone());
    let settings_dialect_selection = use_signal(move || initial_settings_dialect_selection.clone());
    let gentufa_dialect_picker_open = use_signal(|| false);
    let embedding_settings = use_signal(EmbeddingSettingsState::default);
    let embedding_runs = use_signal(EmbeddingRunLedger::default);
    let activity = use_signal(AsyncActivityState::default);
    // The callback is created here, so its tasks stay with the shell after Settings unmounts.
    let embedding_action = use_callback(move |action: EmbeddingSettingsAction| {
        dispatch_embedding_settings_action(embedding_settings, embedding_runs, activity, action);
    });
    let activity_indicator_visible = use_signal(|| false);
    let activity_indicator_delay_task = use_signal(|| None::<Task>);
    let topbar_settings_layout = use_signal(|| TopbarSettingsLayout::BothInline);
    let topbar_settings_open = use_signal(|| false);
    let topbar_nav_layout = use_signal(|| TopbarNavLayout::Full);
    let mut page_find_state = use_signal(PageFindState::default);
    let initial_gentufa = initial_gentufa_state(&current_route_location);
    let initial_gentufa_has_text = initial_gentufa_text_explicit(&current_route_location);
    let initial_gentufa_input_text = if initial_gentufa_has_text {
        initial_gentufa.text.clone()
    } else {
        String::new()
    };
    let initial_gentufa_parsed_text =
        if initial_gentufa.text.is_empty() && !initial_gentufa_has_text {
            DEFAULT_GENTUFA_TEXT.to_owned()
        } else {
            initial_gentufa.text.clone()
        };
    let initial_gentufa_dialect = initial_gentufa.dialect.clone().unwrap_or_default();
    let initial_gentufa_view_mode = initial_gentufa.view_mode;
    let initial_gentufa_display = GentufaDisplayState {
        show_elided: initial_gentufa.show_elided,
        show_glosses: initial_gentufa.show_glosses,
        show_compounds: initial_gentufa.show_compounds,
    };
    let view_mode = use_signal(move || initial_gentufa_view_mode);
    let toolbar_layout = use_signal(|| GentufaToolbarLayout::OneRow);
    let gentufa_output = use_signal(move || initial_gentufa.output);
    let gentufa_display = use_signal(move || initial_gentufa_display);
    let parsed_text_explicit = use_signal(move || initial_gentufa_has_text);
    let gentufa_url_write_intent = use_signal(|| GentufaUrlWriteIntent::ReplaceCurrent);
    let initial_cukta = initial_cukta_state(&current_route_location);
    let cukta_draft_state = use_signal(|| initial_cukta.clone());
    let cukta_committed_state = use_signal(|| initial_cukta);
    let cukta_toc_filter = use_signal(String::new);
    let cukta_toc_pinned = use_signal(load_cukta_toc_pinned);
    let cukta_toc_expansion = use_signal(load_cukta_toc_expansion);
    let cukta_toc_width = use_signal(load_cukta_toc_width);
    let cukta_toc_resize = use_signal(|| None::<CuktaTocResizeState>);
    let cukta_toc_overlay_visible = use_signal(|| false);
    let cukta_toc_forced_autohide = use_signal(cukta_toc_forced_autohide_active);
    // The release tag starts with no verdict at all, and a verdict only ever
    // shows the tag for the exact layout it was measured in, so the tag is
    // never painted on a row no measurement has vouched for. The claim beside
    // it decides which of several outstanding measurements may write.
    let cukta_edition_release_fits = CuktaEditionReleaseFitState {
        verdict: use_signal(cukta_edition_release_fit_unmounted),
        claim: use_signal(CuktaEditionFitClaim::new),
    };
    let vlacku_controls = VlackuControlsState::use_new();
    let initial_vlacku = initial_vlacku_state(&current_route_location);
    let vlacku_draft_state = use_signal(|| VlackuDraftState::from_state(initial_vlacku.clone()));
    let vlacku_committed_state = use_signal(|| initial_vlacku);
    let pending_vlacku_scroll_restore = use_signal(|| None::<i32>);
    let vlacku_semantic_result = use_signal(VlackuSemanticResultState::default);
    let vlacku_result = use_signal(VlackuAsyncResultState::default);
    let vlacku_result_task = use_signal(|| None::<LatestAsyncTask>);
    let mut vlacku_result_request = use_signal(|| None::<WebComputeRequest>);
    let vlacku_semantic_task = use_signal(|| None::<LatestAsyncTask>);
    let initial_gimfihi = initial_gimfihi_state(&current_route_location);
    let initial_gimfihi_source_words = initial_gimfihi.clone();
    let gimfihi_source_word_memory =
        use_signal(move || gimfihi_source_word_memory_from_state(&initial_gimfihi_source_words));
    let gimfihi_draft_state = use_signal(|| initial_gimfihi.clone());
    let gimfihi_committed_state = use_signal(|| initial_gimfihi);
    let gimfihi_show_row_errors = use_signal(|| false);
    let gimfihi_result = use_signal(GimfihiAsyncResultState::default);
    #[cfg(test)]
    if let Some(slot) = try_consume_context::<std::rc::Rc<std::cell::Cell<GimfihiTestSlot>>>() {
        slot.set(GimfihiTestSlot {
            committed: Some(gimfihi_committed_state),
            result: Some(gimfihi_result),
        });
    }
    let gimfihi_result_cache = use_signal(BTreeMap::<String, GimfihiAsyncResultState>::new);
    let gimfihi_result_task = use_signal(|| None::<LatestAsyncTask>);
    let cukta_semantic_result = use_signal(CuktaSemanticResultState::default);
    let cukta_page = use_signal(CuktaAsyncPageState::default);
    let cukta_page_task = use_signal(|| None::<LatestAsyncTask>);
    let mut cukta_page_request = use_signal(|| None::<WebComputeRequest>);
    let cukta_semantic_task = use_signal(|| None::<LatestAsyncTask>);
    let initial_pending_cukta_scroll = current_cukta_pending_scroll(&current_route_location);
    let pending_cukta_scroll = use_signal(move || initial_pending_cukta_scroll.clone());
    let initial_last_route_for_scroll = current_route_location.clone();
    let mut last_route_for_scroll = use_signal(move || initial_last_route_for_scroll.clone());
    let initial_last_page_find_route = current_route_location.app_route();
    let mut last_page_find_route = use_signal(move || initial_last_page_find_route);
    let jvozba_pane = use_signal(load_vlacku_jvozba_pane_state);
    let jvozba_available = use_signal(vlacku_jvozba_available);
    let jvozba_drag = use_signal(|| None::<VlackuJvozbaDragState>);
    let initial_input_text = initial_gentufa_input_text;
    let initial_parsed_text = initial_gentufa_parsed_text;
    let initial_dialect = initial_gentufa_dialect.clone();
    let initial_parsed_dialect = initial_gentufa_dialect;
    let input_text = use_signal(move || initial_input_text.clone());
    let parsed_text = use_signal(move || initial_parsed_text.clone());
    let dialect = use_signal(move || initial_dialect.clone());
    let parsed_dialect = use_signal(move || initial_parsed_dialect.clone());
    let reference_hover = use_signal(ReferenceInteractionState::default);
    // Tests capture the real shell state through the same slot
    // pattern as the navigator, so App-level DOM tests can drive
    // the interaction the shell actually owns.
    #[cfg(test)]
    if let Some(slot) = try_consume_context::<
        std::rc::Rc<std::cell::Cell<Option<Signal<ReferenceInteractionState>>>>,
    >() {
        slot.set(Some(reference_hover));
    }
    let gentufa_page = use_signal(GentufaAsyncPageState::default);
    let gentufa_page_task = use_signal(|| None::<LatestAsyncTask>);
    let gentufa_diagnostics_open = use_signal(|| true);
    let gentufa_active_diagnostic = use_signal(|| None::<ActiveDiagnosticTarget>);
    let gentufa_input_diagnostic_tooltip = use_signal(|| None::<DiagnosticInputTooltip>);
    let export_task = use_signal(|| None::<LatestAsyncTask>);
    let mut pending_local_route_writes = use_signal(PendingLocalRouteWrites::default);

    let settings_value = *settings.read();
    let dialect_settings_value = dialect_settings.read().clone();
    let activity_value = activity.read().clone();
    let activity_indicator_visible_value = *activity_indicator_visible.read();
    let route_value = *route.read();
    let view_mode_value = *view_mode.read();
    let gentufa_output_value = *gentufa_output.read();
    let gentufa_display_value = *gentufa_display.read();
    let parsed_text_value = parsed_text.read().clone();
    let parsed_dialect_value = parsed_dialect.read().clone();
    let parsed_text_explicit_value = *parsed_text_explicit.read();
    let gentufa_url_write_intent_value = *gentufa_url_write_intent.read();
    let gentufa_page_value = gentufa_page.read().clone();
    use_effect(use_reactive(
        (&gentufa_page_value, &view_mode_value, &route_value),
        move |_| {
            // A new page, view, or route can unmount the labels, so
            // this is a full reset, not a card dismissal. Depend
            // only on these three values, so interaction writes do
            // not re-trigger it.
            reset_reference_interaction(reference_hover);
        },
    ));
    let document_meta_value = document_meta.read().clone();
    let document_title = document_meta_value.as_ref().map(document_title_from_meta);
    let cukta_committed_state_value = cukta_committed_state.read().clone();
    let cukta_page_value = cukta_page.read().clone();
    let vlacku_committed_state_value = vlacku_committed_state.read().clone();
    let vlacku_result_value = vlacku_result.read().clone();
    let gimfihi_committed_state_value = gimfihi_committed_state.read().clone();
    let gimfihi_result_value = gimfihi_result.read().clone();
    let active_document_page_meta = active_page_meta(
        current_route_location.app_route(),
        &gentufa_page_value,
        &cukta_page_value,
        &vlacku_result_value,
        &gimfihi_result_value,
    );
    let route_pages = RoutePageSignals {
        settings,
        dialect_settings,
        settings_dialect_selection,
        embedding_settings,
        activity,
        embedding_action,
        input_text,
        dialect,
        gentufa_dialect_picker_open,
        parsed_text_explicit,
        parsed_text,
        parsed_dialect,
        gentufa_url_write_intent,
        gentufa_page,
        gentufa_diagnostics_open,
        gentufa_active_diagnostic,
        gentufa_input_diagnostic_tooltip,
        view_mode,
        gentufa_output,
        toolbar_layout,
        gentufa_display,
        reference_hover,
        export_task,
        cukta_page,
        cukta_draft_state,
        cukta_committed_state,
        cukta_toc_filter,
        cukta_toc_pinned,
        cukta_toc_expansion,
        cukta_toc_width,
        cukta_toc_resize,
        cukta_toc_overlay_visible,
        cukta_toc_forced_autohide,
        cukta_edition_release_fits,
        pending_cukta_scroll,
        vlacku_draft_state,
        vlacku_committed_state,
        vlacku_result,
        vlacku_controls,
        jvozba_pane,
        jvozba_available,
        jvozba_drag,
        pending_vlacku_scroll_restore,
        gimfihi_draft_state,
        gimfihi_committed_state,
        gimfihi_result,
        gimfihi_source_word_memory,
        gimfihi_show_row_errors,
    };
    let route_view_base_path = base_path.clone();
    let route_find = use_page_find_presentation(route, page_find_state, move || {
        route_find_view(*route.read(), route_pages, &route_view_base_path)
    });
    let committed_gentufa_state = gentufa_state_from_parts(
        &parsed_text_value,
        &parsed_dialect_value,
        view_mode_value,
        gentufa_output_value,
        gentufa_display_value,
        parsed_text_explicit_value,
    );
    let gentufa_url_inputs = new!(GentufaUrlInputs {
        active_route: route_value,
        current_route: current_route_location.clone(),
        state: committed_gentufa_state.clone(),
        text_explicit: parsed_text_explicit_value,
        intent: gentufa_url_write_intent_value,
    });
    let gentufa_compute_inputs = GentufaComputeInputs {
        route: route_value,
        settings: settings_value,
        dialect_settings: dialect_settings_value.clone(),
        display: gentufa_display_value,
        view_mode: view_mode_value,
        text: parsed_text_value.clone(),
        dialect_text: parsed_dialect_value.clone(),
        text_explicit: parsed_text_explicit_value,
    };
    let gentufa_layout_inputs = GentufaLayoutInputs {
        route: route_value,
        parsed_text_len: parsed_text_value.len(),
        parsed_dialect_len: parsed_dialect_value.len(),
        display: gentufa_display_value,
        view_mode: view_mode_value,
    };
    let topbar_cukta_route =
        JbotciRoute::from_web_route(WebRoute::Cukta(cukta_committed_state_value.clone()), false);
    let topbar_vlacku_route = JbotciRoute::from_web_route(
        WebRoute::Vlacku(vlacku_committed_state_value.clone()),
        false,
    );
    let topbar_gimfihi_route = JbotciRoute::from_web_route(
        WebRoute::Gimfihi(gimfihi_committed_state_value.clone()),
        false,
    );
    let topbar_gentufa_route =
        gentufa_route_for_committed_state(&committed_gentufa_state, parsed_text_explicit_value);
    let topbar_settings_route = JbotciRoute::from_web_route(WebRoute::Settings, false);
    #[cfg(target_arch = "wasm32")]
    let mut mount_shell_dom_handlers = use_shell_dom_handlers(
        jvozba_available,
        topbar_settings_layout,
        topbar_settings_open,
        topbar_nav_layout,
        cukta_toc_forced_autohide,
        cukta_edition_release_fits,
        toolbar_layout,
    );
    #[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
    let desktop_mount = use_desktop_mount_id();
    #[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
    use_context_provider(move || DesktopShellMount(desktop_mount));
    #[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
    let desktop_mount_attr = Some(desktop_mount.to_string());
    #[cfg(not(all(not(target_arch = "wasm32"), feature = "desktop")))]
    let desktop_mount_attr: Option<String> = None;
    #[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
    let mut mount_shell_dom_handlers = use_shell_dom_handlers(
        desktop_mount,
        jvozba_available,
        topbar_settings_layout,
        topbar_settings_open,
        topbar_nav_layout,
        cukta_toc_forced_autohide,
        cukta_edition_release_fits,
        vlacku_controls,
        toolbar_layout,
        reference_hover,
    );
    let scroll_base_path = base_path.clone();
    let scroll_route_location = current_route_location.clone();
    use_effect(use_reactive(
        (&scroll_route_location,),
        move |(location,)| {
            let previous = last_route_for_scroll.peek().clone();
            if previous == location {
                return;
            }
            let scroll_already_pending = pending_cukta_scroll.peek().is_some();
            if !scroll_already_pending {
                if let Some(scroll) =
                    cukta_pending_scroll_for_route_change(&scroll_base_path, &location)
                {
                    let mut pending = pending_cukta_scroll;
                    pending.set(Some(scroll));
                }
            }
            last_route_for_scroll.set(location);
        },
    ));
    let document_meta_route_location = current_route_location.clone();
    let document_meta_base_path = base_path.clone();
    let cukta_failed = cukta_page_value.error.is_some();
    use_effect(use_reactive(
        (
            &document_meta_route_location,
            &active_document_page_meta,
            &cukta_failed,
        ),
        move |(location, page_meta, _)| {
            if section_head_stands(
                &document_meta_base_path,
                &location,
                &cukta_page.peek(),
                document_head_canonical_url().as_deref(),
            ) {
                return;
            }
            apply_document_meta(
                document_meta,
                document_meta_for_route(&document_meta_base_path, &location, page_meta.as_ref()),
            );
        },
    ));
    let sync_route_location = current_route_location.clone();
    use_effect(use_reactive((&sync_route_location,), move |(location,)| {
        let is_local_route_write =
            pending_local_route_writes.with_mut(|pending| pending.consume(&location));
        apply_web_route_to_client_state(
            &location,
            is_local_route_write,
            route,
            cukta_draft_state,
            cukta_committed_state,
            vlacku_draft_state,
            vlacku_committed_state,
            gimfihi_draft_state,
            gimfihi_committed_state,
            gimfihi_source_word_memory,
            gimfihi_show_row_errors,
            input_text,
            parsed_text,
            parsed_text_explicit,
            dialect,
            parsed_dialect,
            view_mode,
            gentufa_output,
            gentufa_display,
        );
    }));
    use_effect(use_reactive((&route_value,), move |(current,)| {
        let previous = *last_page_find_route.peek();
        if previous == current {
            return;
        }
        page_find_state.with_mut(|state| {
            reset_page_find_active(state.route_state_mut(previous));
            reset_page_find_active(state.route_state_mut(current));
        });
        last_page_find_route.set(current);
    }));
    use_effect(move || {
        pin_worker_client_asset();
        configure_embedding_worker_url(&format!("{EMBEDDING_WORKER_JS}"));
        configure_embedding_ort_assets(
            &format!("{ORT_WASM_MIN_MJS}"),
            &format!("{ORT_WASM_SIMD_THREADED_MJS}"),
            &format!("{ORT_WASM_SIMD_THREADED_WASM}"),
        );
        configure_embedding_remote_base_url(web_embeddings_base_url());
        configure_embedding_model_catalog();
        configure_compute_worker_url(&format!("{COMPUTE_WORKER_JS}"));
    });
    // Learn WebGPU once, before the first search or settings refresh.
    // Missing WebGPU selects the small model. That discovery starts no worker.
    use_effect(move || {
        let mut embedding_settings = embedding_settings;
        spawn(async move {
            let available = embedding_webgpu_available().await;
            embedding_settings.with_mut(|state| record_embedding_webgpu(state, available));
        });
    });
    let embedding_webgpu_known =
        use_memo(move || embedding_settings.read().webgpu_available.is_some());
    use_effect(move || {
        if !*embedding_webgpu_known.read() {
            return;
        }
        configure_embedding_model_key(&embedding_settings.peek().selected_model_key);
    });
    use_effect(move || {
        let active = activity.read().is_active();
        let mut visible = activity_indicator_visible;
        let mut delay_task = activity_indicator_delay_task;
        if !active {
            if let Some(task) = delay_task.write().take() {
                task.cancel();
            }
            visible.set(false);
            return;
        }
        if *visible.peek() || delay_task.peek().is_some() {
            return;
        }
        let activity_for_delay = activity;
        let mut visible_for_delay = visible;
        let mut delay_task_for_delay = delay_task;
        let task = spawn(async move {
            platform::sleep_ms(ASYNC_ACTIVITY_INDICATOR_DELAY_MS).await;
            if activity_for_delay.peek().is_active() {
                visible_for_delay.set(true);
            }
            delay_task_for_delay.set(None);
        });
        delay_task.set(Some(task));
    });
    use_effect(move || {
        if !*embedding_webgpu_known.read() || *route.read() != AppRoute::Settings {
            return;
        }
        let mut embedding_settings = embedding_settings;
        let phase = embedding_settings.peek().phase;
        if phase.is_busy() || phase == EmbeddingSettingsPhase::Refresh {
            return;
        }
        let runs = embedding_runs.peek().clone();
        let Some(token) = embedding_settings
            .with_mut(|state| begin_embedding_run(state, &runs, EmbeddingSettingsPhase::Refresh))
        else {
            return;
        };
        spawn_tracked(activity, AsyncTaskKind::Settings, async move {
            refresh_embedding_settings(embedding_settings, runs, token, activity).await;
        });
    });
    // The search follows the model the worker is using. WebGPU discovery
    // writes that key before the first search, so the search does not restart.
    let embedding_model_key =
        use_memo(move || embedding_settings.read().effective_model_key.clone());
    let gentufa_base_path = base_path.clone();
    use_effect(use_reactive((&gentufa_compute_inputs,), move |(inputs,)| {
        if inputs.route != AppRoute::Gentufa {
            cancel_compute_channel(COMPUTE_CHANNEL_GENTUFA);
            cancel_latest_task(gentufa_page_task);
            return;
        }
        let state = gentufa_state_from_parts(
            &inputs.text,
            &inputs.dialect_text,
            inputs.view_mode,
            GentufaTextOutput::Groups,
            inputs.display,
            inputs.text_explicit,
        );
        let request = GentufaWebRequest {
            text: inputs.text.clone(),
            options: web_options(
                inputs.settings,
                inputs.display,
                inputs.view_mode,
                inputs.dialect_text.clone(),
                &inputs.dialect_settings,
            ),
        };
        let mut page_signal = gentufa_page;
        page_signal.with_mut(|page| {
            // Keep the shown result and its source together until the reply arrives.
            page.state = Some(state.clone());
            page.loading = true;
            page.error = None;
        });
        let base_path = gentufa_base_path.clone();
        let error_base_path = gentufa_base_path.clone();
        let mut result_signal = gentufa_page;
        cancel_compute_channel(COMPUTE_CHANNEL_GENTUFA);
        spawn_latest_tracked(
            gentufa_page_task,
            activity,
            AsyncTaskKind::Gentufa,
            async move {
                let response = compute_request(
                    COMPUTE_CHANNEL_GENTUFA,
                    WebComputeRequest::GentufaPage {
                        base_path,
                        state: state.clone(),
                        request: request.clone(),
                    },
                )
                .await;
                match response {
                    Ok(WebComputeResponse::GentufaPage { result, meta }) => {
                        result_signal.set(GentufaAsyncPageState {
                            state: Some(state),
                            source: Some(IndexedSource::owned(request.text.into())),
                            result,
                            result_serial: GentufaResultSerial::fresh(),
                            meta: Some(meta),
                            loading: false,
                            error: None,
                        });
                        schedule_gentufa_block_reference_layout();
                        schedule_gentufa_tree_layout();
                    }
                    Ok(_) => {
                        result_signal.set(gentufa_async_error_state(
                            &error_base_path,
                            state,
                            request,
                            "compute worker returned the wrong gentufa response",
                        ));
                    }
                    Err(error) => {
                        result_signal.set(gentufa_async_error_state(
                            &error_base_path,
                            state,
                            request,
                            &error,
                        ));
                    }
                }
            },
        );
    }));
    use_effect(move || {
        if !*embedding_webgpu_known.read() {
            return;
        }
        let _selected_model = embedding_model_key.read().clone();
        let state = vlacku_committed_state.read().clone();
        let mut result_signal = vlacku_semantic_result;
        if *route.read() != AppRoute::Vlacku
            || state.mode != VlackuWebMode::Meaning
            || state.query.trim().is_empty()
        {
            cancel_embedding_channel(EMBEDDING_CHANNEL_VLACKU_SEMANTIC);
            cancel_latest_task(vlacku_semantic_task);
            result_signal.set(VlackuSemanticResultState::default());
            return;
        }
        result_signal.set(VlackuSemanticResultState {
            state: Some(state.clone()),
            hits: Vec::new(),
            message: None,
            loading: true,
        });
        cancel_embedding_channel(EMBEDDING_CHANNEL_VLACKU_SEMANTIC);
        let runs = embedding_runs.peek().clone();
        spawn_latest_tracked(
            vlacku_semantic_task,
            activity,
            AsyncTaskKind::Vlacku,
            async move {
                let result = load_vlacku_semantic_result(
                    state,
                    result_signal,
                    embedding_settings,
                    runs,
                    activity,
                )
                .await;
                result_signal.set(result);
            },
        );
    });
    let vlacku_page_base_path = base_path.clone();
    use_effect(move || {
        if *route.read() != AppRoute::Vlacku {
            cancel_compute_channel(COMPUTE_CHANNEL_VLACKU);
            cancel_latest_task(vlacku_result_task);
            return;
        }
        let state = vlacku_committed_state.read().clone();
        // Only a meaning search depends on the search result. The effect above
        // writes that result for the other pages too. A second run would then
        // cancel the request and end its worker, which can hold the imported
        // book (#1498).
        let semantic = if state.mode == VlackuWebMode::Meaning {
            vlacku_semantic_result.read().clone()
        } else {
            VlackuSemanticResultState::default()
        };
        let mut page_signal = vlacku_result;
        if vlacku_semantic_result_is_pending(&state, &semantic) {
            cancel_compute_channel(COMPUTE_CHANNEL_VLACKU);
            cancel_latest_task(vlacku_result_task);
            page_signal.with_mut(|page| {
                apply_vlacku_semantic_pending_page(page, &vlacku_page_base_path, &state, &semantic);
            });
            return;
        }
        let request = vlacku_compute_request(&vlacku_page_base_path, &state, &semantic);
        if compute_request_is_open(vlacku_result_task, vlacku_result_request, &request) {
            return;
        }
        vlacku_result_request.set(Some(request.clone()));
        page_signal.with_mut(|page| {
            page.state = Some(state.clone());
            page.loading = true;
            page.error = None;
        });
        let mut result_signal = vlacku_result;
        cancel_compute_channel(COMPUTE_CHANNEL_VLACKU);
        spawn_latest_tracked(
            vlacku_result_task,
            activity,
            AsyncTaskKind::Vlacku,
            async move {
                let response = compute_request(COMPUTE_CHANNEL_VLACKU, request).await;
                match response {
                    Ok(WebComputeResponse::VlackuPage { result, meta }) => {
                        result_signal.set(VlackuAsyncResultState {
                            state: Some(state),
                            result,
                            meta: Some(meta),
                            loading: false,
                            error: None,
                        });
                    }
                    Ok(_) => {
                        result_signal.set(vlacku_async_error_state(
                            &state,
                            "compute worker returned the wrong vlacku response",
                        ));
                    }
                    Err(error) => {
                        result_signal.set(vlacku_async_error_state(&state, &error));
                    }
                }
                schedule_vlacku_jvozba_pane_metrics_sync();
            },
        );
    });
    let gimfihi_page_base_path = base_path.clone();
    use_effect(move || {
        if *route.read() != AppRoute::Gimfihi {
            cancel_compute_channel(COMPUTE_CHANNEL_GIMFIHI);
            cancel_latest_task(gimfihi_result_task);
            return;
        }
        let state = gimfihi_committed_state.read().clone();
        if !gimfihi_state_has_any_source_word(&state) {
            cancel_compute_channel(COMPUTE_CHANNEL_GIMFIHI);
            cancel_latest_task(gimfihi_result_task);
            let mut idle_result_signal = gimfihi_result;
            idle_result_signal.set(gimfihi_idle_result_state(&state));
            return;
        }
        let cache_key = gimfihi_generation_cache_key(&state);
        if let Some(cached) = gimfihi_result_cache.peek().get(&cache_key).cloned()
            && let Some(cached_result) =
                gimfihi_cached_result_for_state(&gimfihi_page_base_path, &state, cached)
        {
            cancel_compute_channel(COMPUTE_CHANNEL_GIMFIHI);
            cancel_latest_task(gimfihi_result_task);
            let mut cached_result_signal = gimfihi_result;
            cached_result_signal.set(cached_result);
            return;
        }
        let mut page_signal = gimfihi_result;
        // A cache miss starts from an empty result for this request. The
        // previous candidates stay out of the pending view, so their buttons
        // cannot start another request.
        let mut pending = gimfihi_idle_result_state(&state);
        pending.loading = true;
        page_signal.set(pending);
        let mut result_signal = gimfihi_result;
        let mut cache_signal = gimfihi_result_cache;
        let request = WebComputeRequest::GimfihiPage {
            base_path: gimfihi_page_base_path.clone(),
            state: state.clone(),
        };
        cancel_compute_channel(COMPUTE_CHANNEL_GIMFIHI);
        spawn_latest_tracked(
            gimfihi_result_task,
            activity,
            AsyncTaskKind::Gimfihi,
            async move {
                let response = compute_request(COMPUTE_CHANNEL_GIMFIHI, request).await;
                match response {
                    Ok(WebComputeResponse::GimfihiPage { result, meta }) => {
                        let next = GimfihiAsyncResultState {
                            state: Some(state),
                            result,
                            meta: Some(meta),
                            loading: false,
                            error: None,
                        };
                        // The cache projection requires a candidate output so it
                        // can reapply highlights. Caching an output-less error
                        // response would miss that projection and immediately
                        // relaunch this effect for the same committed state.
                        if next.result.output.is_some() {
                            cache_signal.with_mut(|cache| {
                                cache.insert(cache_key, next.clone());
                                while cache.len() > 16 {
                                    if let Some(first_key) = cache.keys().next().cloned() {
                                        cache.remove(&first_key);
                                    } else {
                                        break;
                                    }
                                }
                            });
                        }
                        result_signal.set(next);
                    }
                    Ok(_) => {
                        result_signal.set(gimfihi_async_error_state(
                            &state,
                            "compute worker returned the wrong gimfihi response",
                        ));
                    }
                    Err(error) => {
                        result_signal.set(gimfihi_async_error_state(&state, &error));
                    }
                }
            },
        );
    });
    use_effect(move || {
        if !*embedding_webgpu_known.read() {
            return;
        }
        let _selected_model = embedding_model_key.read().clone();
        let mut result_signal = cukta_semantic_result;
        let state = cukta_committed_state.read().clone();
        let search_state = match state.view {
            CuktaWebView::Search(search_state)
                if search_state.mode == CuktaWebMode::Meaning
                    && !search_state.query.trim().is_empty() =>
            {
                search_state
            }
            _ => {
                cancel_embedding_channel(EMBEDDING_CHANNEL_CUKTA_SEMANTIC);
                cancel_latest_task(cukta_semantic_task);
                result_signal.set(CuktaSemanticResultState::default());
                return;
            }
        };
        if *route.read() != AppRoute::Cukta {
            cancel_embedding_channel(EMBEDDING_CHANNEL_CUKTA_SEMANTIC);
            cancel_latest_task(cukta_semantic_task);
            result_signal.set(CuktaSemanticResultState::default());
            return;
        }
        result_signal.set(CuktaSemanticResultState {
            state: Some(search_state.clone()),
            hits: Vec::new(),
            message: None,
            loading: true,
        });
        cancel_embedding_channel(EMBEDDING_CHANNEL_CUKTA_SEMANTIC);
        let runs = embedding_runs.peek().clone();
        spawn_latest_tracked(
            cukta_semantic_task,
            activity,
            AsyncTaskKind::Cukta,
            async move {
                let result = load_cukta_semantic_result(
                    search_state,
                    result_signal,
                    embedding_settings,
                    runs,
                    activity,
                )
                .await;
                result_signal.set(result);
            },
        );
    });
    let cukta_page_base_path = base_path.clone();
    use_effect(move || {
        if *route.read() != AppRoute::Cukta {
            cancel_compute_channel(COMPUTE_CHANNEL_CUKTA);
            cancel_latest_task(cukta_page_task);
            return;
        }
        let state = cukta_committed_state.read().clone();
        let request = cukta_compute_request(&cukta_page_base_path, &state, cukta_semantic_result);
        if compute_request_is_open(cukta_page_task, cukta_page_request, &request) {
            return;
        }
        cukta_page_request.set(Some(request.clone()));
        let mut page_signal = cukta_page;
        page_signal.with_mut(|page| {
            page.state = Some(state.clone());
            page.loading = true;
            page.error = None;
        });
        let mut result_signal = cukta_page;
        cancel_compute_channel(COMPUTE_CHANNEL_CUKTA);
        spawn_latest_tracked(
            cukta_page_task,
            activity,
            AsyncTaskKind::Cukta,
            async move {
                let response = compute_request(COMPUTE_CHANNEL_CUKTA, request).await;
                match response {
                    Ok(WebComputeResponse::CuktaPage { page, meta }) => {
                        result_signal.set(CuktaAsyncPageState {
                            state: Some(state),
                            page,
                            meta: Some(meta),
                            loading: false,
                            error: None,
                        });
                    }
                    Ok(_) => {
                        result_signal.set(cukta_async_error_state(
                            state,
                            "compute worker returned the wrong cukta response",
                        ));
                    }
                    Err(error) => {
                        result_signal.set(cukta_async_error_state(state, &error));
                    }
                }
            },
        );
    });
    let cukta_scroll_route = route;
    let cukta_scroll_state = cukta_committed_state;
    let cukta_scroll_page = cukta_page;
    let mut cukta_scroll_pending = pending_cukta_scroll;
    use_effect(move || {
        if cukta_scroll_pending.read().is_none() {
            return;
        }
        if *cukta_scroll_route.read() != AppRoute::Cukta {
            return;
        }
        let page_ready = {
            let state = cukta_scroll_state.read();
            let page = cukta_scroll_page.read();
            cukta_page_ready_for_scroll(&page, &state)
        };
        if !page_ready {
            return;
        }
        if let Some(scroll) = cukta_scroll_pending.write().take() {
            apply_cukta_pending_scroll(scroll);
        }
    });
    let vlacku_url_navigator = navigator();
    // The timeout runs outside Dioxus. In 0.7.10, navigation still needs a component context.
    // The callback restores that context before navigation.
    let vlacku_push_route = use_callback(move |target| {
        push_vlacku_route(vlacku_url_navigator, pending_local_route_writes, target);
    });
    let vlacku_url_route_location = current_route_location.clone();
    let mut vlacku_url_scroll_restore = pending_vlacku_scroll_restore;
    use_effect(move || {
        if *route.read() == AppRoute::Vlacku {
            let state = vlacku_committed_state.read().clone();
            let restore_scroll_y = vlacku_url_scroll_restore.write().take();
            schedule_vlacku_url_push(
                vlacku_push_route,
                &vlacku_url_route_location,
                &state,
                restore_scroll_y,
            );
        }
    });
    let gimfihi_url_route_location = current_route_location.clone();
    let gimfihi_url_history = app_history.clone();
    use_effect(move || {
        if *route.read() == AppRoute::Gimfihi {
            let state = gimfihi_committed_state.read().clone();
            push_gimfihi_url(
                gimfihi_url_history.clone(),
                pending_local_route_writes,
                &gimfihi_url_route_location,
                &state,
            );
        }
    });
    let cukta_url_route_location = current_route_location.clone();
    let cukta_url_history = app_history.clone();
    use_effect(move || {
        if *route.read() == AppRoute::Cukta {
            let state = cukta_committed_state.read().clone();
            push_cukta_url(
                cukta_url_history.clone(),
                pending_local_route_writes,
                &cukta_url_route_location,
                &state,
            );
        }
    });
    let gentufa_url_history = app_history.clone();
    let mut gentufa_url_intent_for_effect = gentufa_url_write_intent;
    use_effect(use_reactive((&gentufa_url_inputs,), move |(inputs,)| {
        if !gentufa_url_sync_allowed(inputs.active_route, &inputs.current_route) {
            set_gentufa_url_write_intent_if_changed(
                &mut gentufa_url_intent_for_effect,
                inputs.intent,
                GentufaUrlWriteIntent::ReplaceCurrent,
            );
            return;
        }
        sync_gentufa_committed_url(
            gentufa_url_history.clone(),
            pending_local_route_writes,
            &inputs.current_route,
            &inputs.state,
            inputs.text_explicit,
            inputs.intent,
            gentufa_url_intent_for_effect,
        );
    }));
    use_effect(move || {
        if *route.read() == AppRoute::Vlacku {
            let state = vlacku_draft_state.read().web_state();
            let pane_open = jvozba_pane.read().open;
            let pane_available = *jvozba_available.read();
            set_brivla_toggle_indeterminate(vlacku_brivla_filter_indeterminate(&state.word_types));
            let _ = (pane_open, pane_available);
            schedule_vlacku_jvozba_pane_metrics_sync();
        }
    });
    use_effect(move || {
        if *route.read() == AppRoute::Cukta {
            restore_cukta_toc_scroll();
        }
    });
    use_effect(move || {
        let _ = (
            *route.read(),
            settings.read().theme,
            settings.read().orthography,
            activity.read().is_active(),
        );
        schedule_topbar_settings_layout_measure(
            topbar_settings_layout,
            topbar_settings_open,
            topbar_nav_layout,
        );
    });
    use_effect(move || {
        let _ = (*route.read(), *topbar_nav_layout.read());
        schedule_topbar_active_nav_sync();
        if *route.read() == AppRoute::Vlacku {
            schedule_vlacku_jvozba_pane_metrics_sync();
        }
    });
    use_effect(use_reactive((&gentufa_layout_inputs,), move |(inputs,)| {
        if inputs.route == AppRoute::Gentufa {
            schedule_gentufa_block_reference_layout();
            schedule_gentufa_tree_layout();
        }
    }));
    use_effect(move || {
        if *route.read() == AppRoute::Gentufa {
            let _ = input_text.read().len();
            schedule_gentufa_textarea_resize();
        }
    });
    let app_class = format!(
        "spa-shell app-page theme-{} orthography-{}",
        theme_class(settings_value.theme),
        orthography_class(settings_value.orthography)
    );
    let manifest_href = static_asset_href_with_base_path(&base_path, MANIFEST_ASSET_PATH);
    let favicon_href = static_asset_href_with_base_path(&base_path, FAVICON_ASSET_PATH);
    let apple_touch_icon_href =
        static_asset_href_with_base_path(&base_path, APPLE_TOUCH_ICON_ASSET_PATH);

    rsx! {
        if let Some(document_title) = document_title {
            document::Title { "{document_title}" }
        }
        style { "{font_face_css()}\n{critical_startup_css()}" }
        document::Stylesheet { href: MAIN_CSS }
        if cfg!(target_arch = "wasm32") {
            document::Link { rel: "modulepreload", href: COMPUTE_WORKER_JS }
            document::Link { rel: "modulepreload", href: EMBEDDING_WORKER_JS }
            document::Link { rel: "manifest", href: "{manifest_href}" }
        }
        document::Link { rel: "icon", r#type: "image/png", href: "{favicon_href}" }
        document::Link { rel: "shortcut icon", r#type: "image/png", href: "{favicon_href}" }
        document::Link { rel: "apple-touch-icon", href: "{apple_touch_icon_href}" }
        div { class: "{app_class}",
            "data-jbotci-mount": desktop_mount_attr,
            onmounted: move |_| {
                #[cfg(any(target_arch = "wasm32", feature = "desktop"))]
                mount_shell_dom_handlers();
            },
            onclick: move |_| close_reference_cards(reference_hover, false),
            onkeydown: move |event| {
                if event.key() == Key::Escape {
                    close_reference_cards(reference_hover, true);
                }
            },
            { render_topbar(
                route_value,
                settings,
                settings_value,
                topbar_cukta_route,
                topbar_vlacku_route,
                topbar_gimfihi_route,
                topbar_gentufa_route,
                topbar_settings_route,
                &base_path,
                pending_cukta_scroll,
                *topbar_settings_layout.read(),
                topbar_settings_open,
                *topbar_nav_layout.read(),
                page_find_state,
                &route_find,
                &activity_value,
                activity_indicator_visible_value,
            ) }
            main { class: "spa-main", "data-app-scroll": "main",
                div { class: "spa-stack",
                    { render_route_page(route_value, route_pages, &base_path, route_find.into_presentation()) }
                }
            }
            ReferenceTooltipLayer { state: reference_hover, route: route_value, orthography: settings_value.orthography }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_topbar(
    route: AppRoute,
    settings: Signal<UserSettings>,
    current: UserSettings,
    cukta_route: JbotciRoute,
    vlacku_route: JbotciRoute,
    gimfihi_route: JbotciRoute,
    gentufa_route: JbotciRoute,
    settings_route: JbotciRoute,
    base_path: &str,
    pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
    settings_layout: TopbarSettingsLayout,
    settings_open: Signal<bool>,
    nav_layout: TopbarNavLayout,
    page_find_state: Signal<PageFindState>,
    page_find: &DrawnPageFind,
    activity: &AsyncActivityState,
    activity_visible: bool,
) -> Element {
    let cukta_loading = activity_visible && activity.has_kind(AsyncTaskKind::Cukta);
    let vlacku_loading = activity_visible && activity.has_kind(AsyncTaskKind::Vlacku);
    let gimfihi_loading = activity_visible && activity.has_kind(AsyncTaskKind::Gimfihi);
    let gentufa_loading = activity_visible && activity.has_kind(AsyncTaskKind::Gentufa);
    let activity_class = topbar_activity_class(activity_visible);
    let header_class = topbar_header_class(settings_layout, *settings_open.read(), nav_layout);
    let show_theme_inline = settings_layout.shows_theme_inline();
    let show_orthography_inline = settings_layout.shows_orthography_inline();
    let topbar_home_href = deployment_root_href(base_path);
    let logo_title = logo_title_text();
    rsx! {
        header { class: "{header_class}",
            div { class: "app-topbar-inner spa-topbar-inner",
                div { class: "app-topbar-left",
                    a {
                        class: "app-topbar-brand",
                        href: "{topbar_home_href}",
                        aria_label: "jbotci home",
                        title: "{logo_title}",
                        img { class: "app-topbar-brand-logo", src: LOGO, alt: "jbotci" }
                    }
                    { render_topbar_settings_button(settings, current, settings_route.clone(), settings_layout, settings_open) }
                    if show_theme_inline {
                        span { class: "app-topbar-theme app-topbar-theme-mode",
                            { render_theme_switch(settings, current.theme) }
                        }
                    }
                    if show_orthography_inline {
                        span { class: "app-topbar-theme app-topbar-orthography",
                            { render_orthography_switch(settings, current.orthography) }
                        }
                    }
                    match nav_layout {
                        TopbarNavLayout::Full => {
                            { render_topbar_nav(route, cukta_loading, vlacku_loading, gimfihi_loading, gentufa_loading, cukta_route.clone(), vlacku_route.clone(), gimfihi_route.clone(), gentufa_route.clone(), base_path, pending_cukta_scroll) }
                        }
                        #[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
                        TopbarNavLayout::Carousel => {
                            { render_topbar_nav_carousel(route, cukta_loading, vlacku_loading, gimfihi_loading, gentufa_loading, cukta_route.clone(), vlacku_route.clone(), gimfihi_route.clone(), gentufa_route.clone(), base_path, pending_cukta_scroll) }
                        }
                    }
                }
                { render_topbar_fit_probes(
                    settings,
                    current,
                    route,
                    cukta_loading,
                    vlacku_loading,
                    gimfihi_loading,
                    gentufa_loading,
                    cukta_route,
                    vlacku_route,
                    gimfihi_route,
                    gentufa_route,
                    base_path,
                    pending_cukta_scroll,
                ) }
                div { class: "{activity_class}", role: "status", aria_live: "polite",
                    span { class: "sr-only",
                        if activity_visible {
                            "Working"
                        }
                    }
                    span { class: "app-topbar-activity-dots", aria_hidden: "true",
                        span { class: "app-topbar-activity-dot" }
                        span { class: "app-topbar-activity-dot" }
                        span { class: "app-topbar-activity-dot" }
                    }
                }
                div { class: "app-topbar-right",
                    { render_page_find_control(route, page_find_state, page_find) }
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_topbar_nav(
    route: AppRoute,
    cukta_loading: bool,
    vlacku_loading: bool,
    gimfihi_loading: bool,
    gentufa_loading: bool,
    cukta_route: JbotciRoute,
    vlacku_route: JbotciRoute,
    gimfihi_route: JbotciRoute,
    gentufa_route: JbotciRoute,
    base_path: &str,
    pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
) -> Element {
    let topbar_cukta_scroll_target = route_href_with_base_path(base_path, &cukta_route);
    let topbar_cukta_click_route = cukta_route.clone();
    rsx! {
        nav { class: "spa-nav", aria_label: "Primary navigation",
            Link {
                class: topbar_link_class(route == AppRoute::Cukta, cukta_loading),
                to: cukta_route,
                aria_current: if route == AppRoute::Cukta { "page" } else { "false" },
                onclick_only: true,
                onclick: move |_| {
                    push_route_with_cukta_scroll_intent(
                        pending_cukta_scroll,
                        Some(cukta_stored_pending_scroll(topbar_cukta_scroll_target.clone())),
                        topbar_cukta_click_route.clone(),
                    );
                },
                span { class: "app-topbar-link-label", "cukta" }
            }
            Link {
                class: topbar_link_class(route == AppRoute::Vlacku, vlacku_loading),
                to: vlacku_route,
                aria_current: if route == AppRoute::Vlacku { "page" } else { "false" },
                span { class: "app-topbar-link-label", "vlacku" }
            }
            Link {
                class: topbar_link_class(route == AppRoute::Gentufa, gentufa_loading),
                to: gentufa_route,
                aria_current: if route == AppRoute::Gentufa { "page" } else { "false" },
                span { class: "app-topbar-link-label", "gentufa" }
                span { class: "app-topbar-link-dots", aria_hidden: "true",
                    span { class: "app-topbar-link-dot" }
                    span { class: "app-topbar-link-dot" }
                    span { class: "app-topbar-link-dot" }
                }
            }
            Link {
                class: topbar_link_class(route == AppRoute::Gimfihi, gimfihi_loading),
                to: gimfihi_route,
                aria_current: if route == AppRoute::Gimfihi { "page" } else { "false" },
                span { class: "app-topbar-link-label", "gimfi'i" }
            }
        }
    }
}

#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
#[allow(clippy::too_many_arguments)]
#[requires(true)]
#[ensures(true)]
pub(super) fn render_topbar_nav_carousel(
    route: AppRoute,
    cukta_loading: bool,
    vlacku_loading: bool,
    gimfihi_loading: bool,
    gentufa_loading: bool,
    cukta_route: JbotciRoute,
    vlacku_route: JbotciRoute,
    gimfihi_route: JbotciRoute,
    gentufa_route: JbotciRoute,
    base_path: &str,
    pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
) -> Element {
    let [first_route, second_route, third_route, fourth_route] = topbar_carousel_routes(route);
    rsx! {
        nav { class: "spa-nav app-topbar-nav-carousel", aria_label: "Primary navigation",
            div { class: "app-topbar-nav-carousel-track",
                { render_topbar_nav_carousel_link(
                    first_route,
                    route,
                    topbar_carousel_route_slot_class(first_route, route),
                    cukta_loading,
                    vlacku_loading,
                    gimfihi_loading,
                    gentufa_loading,
                    cukta_route.clone(),
                    vlacku_route.clone(),
                    gimfihi_route.clone(),
                    gentufa_route.clone(),
                    base_path,
                    pending_cukta_scroll,
                ) }
                { render_topbar_nav_carousel_link(
                    second_route,
                    route,
                    topbar_carousel_route_slot_class(second_route, route),
                    cukta_loading,
                    vlacku_loading,
                    gimfihi_loading,
                    gentufa_loading,
                    cukta_route.clone(),
                    vlacku_route.clone(),
                    gimfihi_route.clone(),
                    gentufa_route.clone(),
                    base_path,
                    pending_cukta_scroll,
                ) }
                { render_topbar_nav_carousel_link(
                    third_route,
                    route,
                    topbar_carousel_route_slot_class(third_route, route),
                    cukta_loading,
                    vlacku_loading,
                    gimfihi_loading,
                    gentufa_loading,
                    cukta_route.clone(),
                    vlacku_route.clone(),
                    gimfihi_route.clone(),
                    gentufa_route.clone(),
                    base_path,
                    pending_cukta_scroll,
                ) }
                { render_topbar_nav_carousel_link(
                    fourth_route,
                    route,
                    topbar_carousel_route_slot_class(fourth_route, route),
                    cukta_loading,
                    vlacku_loading,
                    gimfihi_loading,
                    gentufa_loading,
                    cukta_route,
                    vlacku_route,
                    gimfihi_route,
                    gentufa_route,
                    base_path,
                    pending_cukta_scroll,
                ) }
            }
        }
    }
}

#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
#[allow(clippy::too_many_arguments)]
#[requires(target != AppRoute::Settings)]
#[requires(!slot_class.is_empty())]
#[ensures(true)]
pub(super) fn render_topbar_nav_carousel_link(
    target: AppRoute,
    active_route: AppRoute,
    slot_class: &'static str,
    cukta_loading: bool,
    vlacku_loading: bool,
    gimfihi_loading: bool,
    gentufa_loading: bool,
    cukta_route: JbotciRoute,
    vlacku_route: JbotciRoute,
    gimfihi_route: JbotciRoute,
    gentufa_route: JbotciRoute,
    base_path: &str,
    pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
) -> Element {
    let active = target == active_route;
    let loading = topbar_carousel_route_loading(
        target,
        cukta_loading,
        vlacku_loading,
        gimfihi_loading,
        gentufa_loading,
    );
    let class = topbar_carousel_link_class(active, loading, slot_class);
    let aria_current = if active { "page" } else { "false" };
    let data_active = if active { "true" } else { "false" };
    let label = topbar_carousel_route_label(target);
    let target_route = match target {
        AppRoute::Cukta => cukta_route,
        AppRoute::Vlacku => vlacku_route,
        AppRoute::Gimfihi => gimfihi_route,
        AppRoute::Gentufa => gentufa_route,
        AppRoute::Settings => return rsx! {},
    };
    let href = route_href_with_base_path(base_path, &target_route);
    let pending_scroll = if target == AppRoute::Cukta {
        Some(cukta_stored_pending_scroll(href.clone()))
    } else {
        None
    };
    let click_route = target_route.clone();
    rsx! {
        a {
            key: "{label}",
            class: "{class}",
            href: "{href}",
            aria_current,
            "data-topbar-nav-active": data_active,
            onclick: move |event| {
                if !event.modifiers().is_empty() {
                    return;
                }
                event.prevent_default();
                push_route_with_cukta_scroll_intent(
                    pending_cukta_scroll,
                    pending_scroll.clone(),
                    click_route.clone(),
                );
            },
            span { class: "app-topbar-link-label", "{label}" }
            if target == AppRoute::Gentufa {
                span { class: "app-topbar-link-dots", aria_hidden: "true",
                    span { class: "app-topbar-link-dot" }
                    span { class: "app-topbar-link-dot" }
                    span { class: "app-topbar-link-dot" }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[requires(true)]
#[ensures(true)]
pub(super) fn render_topbar_nav_carousel_probe(
    route: AppRoute,
    cukta_loading: bool,
    vlacku_loading: bool,
    gimfihi_loading: bool,
    gentufa_loading: bool,
) -> Element {
    let [first_route, second_route, third_route, fourth_route] = topbar_carousel_routes(route);
    let first_label = topbar_carousel_route_label(first_route);
    let second_label = topbar_carousel_route_label(second_route);
    let third_label = topbar_carousel_route_label(third_route);
    let fourth_label = topbar_carousel_route_label(fourth_route);
    rsx! {
        nav { class: "spa-nav app-topbar-nav-carousel", aria_label: "Primary navigation",
            div { class: "app-topbar-nav-carousel-track",
                span {
                    class: topbar_carousel_link_class(
                        first_route == route,
                        topbar_carousel_route_loading(first_route, cukta_loading, vlacku_loading, gimfihi_loading, gentufa_loading),
                        topbar_carousel_route_slot_class(first_route, route),
                    ),
                    "data-topbar-nav-active": if first_route == route { "true" } else { "false" },
                    span { class: "app-topbar-link-label", "{first_label}" }
                }
                span {
                    class: topbar_carousel_link_class(
                        second_route == route,
                        topbar_carousel_route_loading(second_route, cukta_loading, vlacku_loading, gimfihi_loading, gentufa_loading),
                        topbar_carousel_route_slot_class(second_route, route),
                    ),
                    "data-topbar-nav-active": if second_route == route { "true" } else { "false" },
                    span { class: "app-topbar-link-label", "{second_label}" }
                }
                span {
                    class: topbar_carousel_link_class(
                        third_route == route,
                        topbar_carousel_route_loading(third_route, cukta_loading, vlacku_loading, gimfihi_loading, gentufa_loading),
                        topbar_carousel_route_slot_class(third_route, route),
                    ),
                    "data-topbar-nav-active": if third_route == route { "true" } else { "false" },
                    span { class: "app-topbar-link-label", "{third_label}" }
                }
                span {
                    class: topbar_carousel_link_class(
                        fourth_route == route,
                        topbar_carousel_route_loading(fourth_route, cukta_loading, vlacku_loading, gimfihi_loading, gentufa_loading),
                        topbar_carousel_route_slot_class(fourth_route, route),
                    ),
                    "data-topbar-nav-active": if fourth_route == route { "true" } else { "false" },
                    span { class: "app-topbar-link-label", "{fourth_label}" }
                }
            }
        }
    }
}

#[requires(!slot_class.is_empty())]
#[ensures(!ret.is_empty())]
pub(super) fn topbar_carousel_link_class(
    active: bool,
    loading: bool,
    slot_class: &'static str,
) -> String {
    let base = format!("app-topbar-link app-topbar-carousel-link {slot_class}");
    class_names(&base, &[("active", active), ("is-loading", loading)])
}

#[requires(true)]
#[ensures(!ret.contains(&AppRoute::Settings))]
#[ensures(route == AppRoute::Settings || ret.contains(&route))]
#[ensures(ret[0] == AppRoute::Cukta)]
#[ensures(ret[3] == AppRoute::Gimfihi)]
pub(super) fn topbar_carousel_routes(route: AppRoute) -> [AppRoute; 4] {
    let _ = route;
    TOPBAR_NAV_ROUTES
}

#[requires(target != AppRoute::Settings)]
#[ensures(!ret.is_empty())]
pub(super) fn topbar_carousel_route_slot_class(
    target: AppRoute,
    active_route: AppRoute,
) -> &'static str {
    if target == active_route {
        "is-current-slot"
    } else {
        "is-adjacent"
    }
}

#[requires(route != AppRoute::Settings)]
#[ensures(true)]
pub(super) fn topbar_carousel_route_loading(
    route: AppRoute,
    cukta_loading: bool,
    vlacku_loading: bool,
    gimfihi_loading: bool,
    gentufa_loading: bool,
) -> bool {
    match route {
        AppRoute::Cukta => cukta_loading,
        AppRoute::Vlacku => vlacku_loading,
        AppRoute::Gimfihi => gimfihi_loading,
        AppRoute::Gentufa => gentufa_loading,
        AppRoute::Settings => false,
    }
}

#[requires(route != AppRoute::Settings)]
#[ensures(!ret.is_empty())]
pub(super) fn topbar_carousel_route_label(route: AppRoute) -> &'static str {
    match route {
        AppRoute::Cukta => "cukta",
        AppRoute::Vlacku => "vlacku",
        AppRoute::Gimfihi => "gimfi'i",
        AppRoute::Gentufa => "gentufa",
        AppRoute::Settings => "",
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_page_find_control(
    route: AppRoute,
    mut page_find_state: Signal<PageFindState>,
    page_find: &DrawnPageFind,
) -> Element {
    let paint = page_find.paint();
    let query = paint.query().to_owned();
    let placeholder = page_find_placeholder(route);
    let match_count = paint.match_count();
    let counter = page_find_counter_text(paint.active_index, match_count, !query.is_empty());
    let controls_disabled = match_count == 0;
    let query_for_keydown = query.clone();
    // Each handler steps in the result set that this control drew. The
    // shared boundary rejects the step if that set is no longer current.
    let find_for_keydown = page_find.clone();
    let find_for_previous = page_find.clone();
    let find_for_next = page_find.clone();
    rsx! {
        div { class: "page-find-control", role: "search",
            span { class: "page-find-icon", aria_hidden: "true",
                svg { view_box: "0 0 20 20",
                    circle { cx: "8.5", cy: "8.5", r: "5.5" }
                    path { d: "M12.5 12.5L17 17" }
                }
            }
            input {
                id: PAGE_FIND_INPUT_ID,
                class: "page-find-input",
                r#type: "search",
                aria_label: "Find on this page",
                placeholder,
                spellcheck: "false",
                value: "{query}",
                oninput: move |event| {
                    let next_query = event.value();
                    page_find_state.with_mut(|state| {
                        set_page_find_query(
                            state,
                            route,
                            next_query,
                            PageFindRouteQueryUpdate::Replace,
                        );
                    });
                },
                onkeydown: move |event| {
                    let key = event.data().key();
                    if key == Key::Enter {
                        event.prevent_default();
                        let direction = if event.data().modifiers().contains(Modifiers::SHIFT) {
                            PageFindDirection::Previous
                        } else {
                            PageFindDirection::Next
                        };
                        // Read the view outside `with_mut`. After a change
                        // to the page, the read runs the build of the page.
                        let current_view = find_for_keydown.current_view();
                        page_find_state.with_mut(|state| {
                            step_page_find(
                                state,
                                route,
                                direction,
                                find_for_keydown.presentation(),
                                &current_view,
                            );
                        });
                    } else if key == Key::Escape && !query_for_keydown.is_empty() {
                        event.prevent_default();
                        page_find_state.with_mut(|state| {
                            set_page_find_query(
                                state,
                                route,
                                String::new(),
                                PageFindRouteQueryUpdate::Clear,
                            );
                        });
                    }
                },
            }
            span { class: "page-find-actions",
                if !query.is_empty() {
                    button {
                        class: "page-find-button page-find-clear",
                        r#type: "button",
                        aria_label: "Clear page find",
                        title: "Clear",
                        onclick: move |_| {
                            page_find_state.with_mut(|state| {
                                set_page_find_query(
                                    state,
                                    route,
                                    String::new(),
                                    PageFindRouteQueryUpdate::Clear,
                                );
                            });
                        },
                        svg {
                            class: "page-find-button-icon",
                            view_box: "0 0 20 20",
                            "aria-hidden": "true",
                            path {
                                d: "M5 5L15 15M15 5L5 15",
                                fill: "none",
                                stroke: "currentColor",
                                stroke_width: "2.2",
                                stroke_linecap: "round",
                            }
                        }
                    }
                }
                button {
                    class: "page-find-button page-find-prev",
                    r#type: "button",
                    aria_label: "Previous page find match",
                    title: "Previous",
                    disabled: controls_disabled,
                    onclick: move |_| {
                        let current_view = find_for_previous.current_view();
                        page_find_state.with_mut(|state| {
                            step_page_find(
                                state,
                                route,
                                PageFindDirection::Previous,
                                find_for_previous.presentation(),
                                &current_view,
                            );
                        });
                    },
                    svg {
                        class: "page-find-button-icon",
                        view_box: "0 0 20 20",
                        "aria-hidden": "true",
                        path {
                            d: "M12.5 5L7.5 10L12.5 15",
                            fill: "none",
                            stroke: "currentColor",
                            stroke_width: "2.2",
                            stroke_linecap: "round",
                            stroke_linejoin: "round",
                        }
                    }
                }
                if !counter.is_empty() {
                    span { class: "page-find-count", aria_live: "polite", "{counter}" }
                }
                button {
                    class: "page-find-button page-find-next",
                    r#type: "button",
                    aria_label: "Next page find match",
                    title: "Next",
                    disabled: controls_disabled,
                    onclick: move |_| {
                        let current_view = find_for_next.current_view();
                        page_find_state.with_mut(|state| {
                            step_page_find(
                                state,
                                route,
                                PageFindDirection::Next,
                                find_for_next.presentation(),
                                &current_view,
                            );
                        });
                    },
                    svg {
                        class: "page-find-button-icon",
                        view_box: "0 0 20 20",
                        "aria-hidden": "true",
                        path {
                            d: "M7.5 5L12.5 10L7.5 15",
                            fill: "none",
                            stroke: "currentColor",
                            stroke_width: "2.2",
                            stroke_linecap: "round",
                            stroke_linejoin: "round",
                        }
                    }
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn page_find_placeholder(route: AppRoute) -> &'static str {
    match route {
        AppRoute::Cukta => "Find in section",
        AppRoute::Vlacku => "Find in cards",
        AppRoute::Gimfihi => "Find in candidates",
        AppRoute::Gentufa => "Find in output",
        AppRoute::Settings => "Find in settings",
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn page_find_counter_text(
    active_index: Option<usize>,
    match_count: usize,
    query_present: bool,
) -> String {
    if !query_present {
        String::new()
    } else if match_count == 0 {
        "0/0".to_owned()
    } else {
        let current = active_index.map_or(1, |index| index + 1);
        format!("{current}/{match_count}")
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_topbar_settings_button(
    settings: Signal<UserSettings>,
    current: UserSettings,
    settings_route: JbotciRoute,
    settings_layout: TopbarSettingsLayout,
    mut settings_open: Signal<bool>,
) -> Element {
    let menu_open = *settings_open.read() && settings_layout.uses_popout();
    let button_class = topbar_settings_button_class(menu_open);
    rsx! {
        div { class: "app-topbar-settings",
            if settings_layout.uses_popout() {
                button {
                    class: "{button_class}",
                    r#type: "button",
                    aria_label: "Settings",
                    aria_expanded: if menu_open { "true" } else { "false" },
                    aria_controls: "app-topbar-settings-menu",
                    title: "Settings",
                    onclick: move |_| settings_open.set(!menu_open),
                    span { class: "app-topbar-settings-icon", aria_hidden: "true", "⚙" }
                }
                if menu_open {
                    { render_topbar_settings_menu(settings, current, settings_route, settings_layout) }
                }
            } else {
                Link {
                    class: "{button_class}",
                    to: settings_route,
                    aria_label: "Settings",
                    title: "Settings",
                    span { class: "app-topbar-settings-icon", aria_hidden: "true", "⚙" }
                }
            }
        }
    }
}

#[requires(settings_layout.uses_popout())]
#[ensures(true)]
pub(super) fn render_topbar_settings_menu(
    settings: Signal<UserSettings>,
    current: UserSettings,
    settings_route: JbotciRoute,
    settings_layout: TopbarSettingsLayout,
) -> Element {
    rsx! {
        div {
            id: "app-topbar-settings-menu",
            class: "app-topbar-settings-menu",
            role: "dialog",
            aria_label: "Settings",
            if !settings_layout.shows_theme_inline() {
                div { class: "app-topbar-settings-menu-row",
                    { render_theme_switch(settings, current.theme) }
                }
            }
            if !settings_layout.shows_orthography_inline() {
                div { class: "app-topbar-settings-menu-row",
                    { render_orthography_switch(settings, current.orthography) }
                }
            }
            div { class: "app-topbar-settings-menu-row",
                Link {
                    class: "app-topbar-settings-all",
                    to: settings_route,
                    "All settings"
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[requires(true)]
#[ensures(true)]
pub(super) fn render_topbar_fit_probes(
    settings: Signal<UserSettings>,
    current: UserSettings,
    route: AppRoute,
    cukta_loading: bool,
    vlacku_loading: bool,
    gimfihi_loading: bool,
    gentufa_loading: bool,
    cukta_route: JbotciRoute,
    vlacku_route: JbotciRoute,
    gimfihi_route: JbotciRoute,
    gentufa_route: JbotciRoute,
    base_path: &str,
    pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
) -> Element {
    rsx! {
        div {
            class: "app-topbar-fit-probes",
            aria_hidden: "true",
            div { class: "app-topbar-fit-probe app-topbar-fit-probe-both-full",
                { render_topbar_probe_brand() }
                { render_topbar_probe_settings_button() }
                span { class: "app-topbar-theme app-topbar-theme-mode",
                    { render_theme_switch(settings, current.theme) }
                }
                span { class: "app-topbar-theme app-topbar-orthography",
                    { render_orthography_switch(settings, current.orthography) }
                }
                { render_topbar_nav(route, cukta_loading, vlacku_loading, gimfihi_loading, gentufa_loading, cukta_route.clone(), vlacku_route.clone(), gimfihi_route.clone(), gentufa_route.clone(), base_path, pending_cukta_scroll) }
            }
            div { class: "app-topbar-fit-probe app-topbar-fit-probe-theme-full",
                { render_topbar_probe_brand() }
                { render_topbar_probe_settings_button() }
                span { class: "app-topbar-theme app-topbar-theme-mode",
                    { render_theme_switch(settings, current.theme) }
                }
                { render_topbar_nav(route, cukta_loading, vlacku_loading, gimfihi_loading, gentufa_loading, cukta_route.clone(), vlacku_route.clone(), gimfihi_route.clone(), gentufa_route.clone(), base_path, pending_cukta_scroll) }
            }
            div { class: "app-topbar-fit-probe app-topbar-fit-probe-none-full",
                { render_topbar_probe_brand() }
                { render_topbar_probe_settings_button() }
                { render_topbar_nav(route, cukta_loading, vlacku_loading, gimfihi_loading, gentufa_loading, cukta_route.clone(), vlacku_route.clone(), gimfihi_route.clone(), gentufa_route.clone(), base_path, pending_cukta_scroll) }
            }
            div { class: "app-topbar-fit-probe app-topbar-fit-probe-both-carousel",
                { render_topbar_probe_brand() }
                { render_topbar_probe_settings_button() }
                span { class: "app-topbar-theme app-topbar-theme-mode",
                    { render_theme_switch(settings, current.theme) }
                }
                span { class: "app-topbar-theme app-topbar-orthography",
                    { render_orthography_switch(settings, current.orthography) }
                }
                { render_topbar_nav_carousel_probe(route, cukta_loading, vlacku_loading, gimfihi_loading, gentufa_loading) }
            }
            div { class: "app-topbar-fit-probe app-topbar-fit-probe-theme-carousel",
                { render_topbar_probe_brand() }
                { render_topbar_probe_settings_button() }
                span { class: "app-topbar-theme app-topbar-theme-mode",
                    { render_theme_switch(settings, current.theme) }
                }
                { render_topbar_nav_carousel_probe(route, cukta_loading, vlacku_loading, gimfihi_loading, gentufa_loading) }
            }
            div { class: "app-topbar-fit-probe app-topbar-fit-probe-none-carousel",
                { render_topbar_probe_brand() }
                { render_topbar_probe_settings_button() }
                { render_topbar_nav_carousel_probe(route, cukta_loading, vlacku_loading, gimfihi_loading, gentufa_loading) }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_topbar_probe_brand() -> Element {
    rsx! {
        span { class: "app-topbar-brand app-topbar-brand-probe",
            img { class: "app-topbar-brand-logo", src: LOGO, alt: "" }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_topbar_probe_settings_button() -> Element {
    rsx! {
        span { class: "app-topbar-settings",
            span { class: "app-topbar-settings-toggle", aria_hidden: "true",
                span { class: "app-topbar-settings-icon", "⚙" }
            }
        }
    }
}

#[invariant(!short.is_empty())]
#[invariant(!href.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BuildCommitInfo {
    pub(super) short: String,
    pub(super) href: String,
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|commit| !commit.href.is_empty()))]
pub(super) fn build_commit_info() -> Option<BuildCommitInfo> {
    let Some(full_commit) = BUILD_GIT_COMMIT else {
        return None;
    };
    let Some(short_commit) = BUILD_GIT_COMMIT_SHORT else {
        return None;
    };
    Some(new!(BuildCommitInfo {
        short: short_commit.to_owned(),
        href: format!("https://github.com/int19h/jbotci/commit/{full_commit}"),
    }))
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn logo_title_text() -> String {
    build_commit_info()
        .map(|commit| format!("jbotci #{}", commit.short))
        .unwrap_or_else(|| "jbotci".to_owned())
}

#[requires(true)]
#[ensures(true)]
pub(super) fn settings_commit_link_view() -> Option<PageFindNode> {
    let commit = build_commit_info()?;
    let label = format!("commit {}", commit.short);
    Some(page_find_wrap(page_find_text(label), move |children| {
        rsx! {
            a {
                class: "settings-commit-link",
                href: "{commit.href}",
                title: "Git commit from which this version of jbotci was built.",
                aria_label: "Build commit {commit.short}",
                {children}
            }
        }
    }))
}

impl TopbarSettingsLayout {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn shows_theme_inline(self) -> bool {
        match self {
            Self::BothInline => true,
            #[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
            Self::ThemeInline => true,
            #[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
            Self::NoneInline => false,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn shows_orthography_inline(self) -> bool {
        matches!(self, Self::BothInline)
    }

    #[requires(true)]
    #[ensures(ret == !self.shows_orthography_inline())]
    pub(super) fn uses_popout(self) -> bool {
        !self.shows_orthography_inline()
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn topbar_header_class(
    settings_layout: TopbarSettingsLayout,
    settings_open: bool,
    nav_layout: TopbarNavLayout,
) -> String {
    format!(
        "app-topbar spa-topbar {} {}{}",
        match settings_layout {
            TopbarSettingsLayout::BothInline => "topbar-settings-both-inline",
            #[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
            TopbarSettingsLayout::ThemeInline => "topbar-settings-theme-inline",
            #[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
            TopbarSettingsLayout::NoneInline => "topbar-settings-none-inline",
        },
        match nav_layout {
            TopbarNavLayout::Full => "topbar-nav-full",
            #[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
            TopbarNavLayout::Carousel => "topbar-nav-carousel",
        },
        if settings_open && settings_layout.uses_popout() {
            " topbar-settings-open"
        } else {
            ""
        }
    )
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn topbar_settings_button_class(open: bool) -> &'static str {
    if open {
        "app-topbar-settings-toggle is-open"
    } else {
        "app-topbar-settings-toggle"
    }
}

/// The signals that the route pages and their page-find views read. The
/// shell owns them. A test host can make its own, so it draws the same
/// pages with injected states.
#[invariant(true)]
#[derive(Clone, Copy)]
pub(super) struct RoutePageSignals {
    pub(super) settings: Signal<UserSettings>,
    pub(super) dialect_settings: Signal<DialectSettings>,
    pub(super) settings_dialect_selection: Signal<DialectEditorSelection>,
    pub(super) embedding_settings: Signal<EmbeddingSettingsState>,
    pub(super) activity: Signal<AsyncActivityState>,
    pub(super) embedding_action: Callback<EmbeddingSettingsAction>,
    pub(super) input_text: Signal<String>,
    pub(super) dialect: Signal<String>,
    pub(super) gentufa_dialect_picker_open: Signal<bool>,
    pub(super) parsed_text_explicit: Signal<bool>,
    pub(super) parsed_text: Signal<String>,
    pub(super) parsed_dialect: Signal<String>,
    pub(super) gentufa_url_write_intent: Signal<GentufaUrlWriteIntent>,
    pub(super) gentufa_page: Signal<GentufaAsyncPageState>,
    pub(super) gentufa_diagnostics_open: Signal<bool>,
    pub(super) gentufa_active_diagnostic: Signal<Option<ActiveDiagnosticTarget>>,
    pub(super) gentufa_input_diagnostic_tooltip: Signal<Option<DiagnosticInputTooltip>>,
    pub(super) view_mode: Signal<GentufaWebViewMode>,
    pub(super) gentufa_output: Signal<GentufaTextOutput>,
    pub(super) toolbar_layout: Signal<GentufaToolbarLayout>,
    pub(super) gentufa_display: Signal<GentufaDisplayState>,
    pub(super) reference_hover: Signal<ReferenceInteractionState>,
    pub(super) export_task: Signal<Option<LatestAsyncTask>>,
    pub(super) cukta_page: Signal<CuktaAsyncPageState>,
    pub(super) cukta_draft_state: Signal<CuktaWebState>,
    pub(super) cukta_committed_state: Signal<CuktaWebState>,
    pub(super) cukta_toc_filter: Signal<String>,
    pub(super) cukta_toc_pinned: Signal<bool>,
    pub(super) cukta_toc_expansion: Signal<CuktaTocExpansionState>,
    pub(super) cukta_toc_width: Signal<f64>,
    pub(super) cukta_toc_resize: Signal<Option<CuktaTocResizeState>>,
    pub(super) cukta_toc_overlay_visible: Signal<bool>,
    pub(super) cukta_toc_forced_autohide: Signal<bool>,
    pub(super) cukta_edition_release_fits: CuktaEditionReleaseFitState,
    pub(super) pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
    pub(super) vlacku_draft_state: Signal<VlackuDraftState>,
    pub(super) vlacku_committed_state: Signal<VlackuWebState>,
    pub(super) vlacku_result: Signal<VlackuAsyncResultState>,
    pub(super) vlacku_controls: VlackuControlsState,
    pub(super) jvozba_pane: Signal<VlackuJvozbaPaneState>,
    pub(super) jvozba_available: Signal<bool>,
    pub(super) jvozba_drag: Signal<Option<VlackuJvozbaDragState>>,
    pub(super) pending_vlacku_scroll_restore: Signal<Option<i32>>,
    pub(super) gimfihi_draft_state: Signal<GimfihiWebState>,
    pub(super) gimfihi_committed_state: Signal<GimfihiWebState>,
    pub(super) gimfihi_result: Signal<GimfihiAsyncResultState>,
    pub(super) gimfihi_source_word_memory: Signal<BTreeMap<String, String>>,
    pub(super) gimfihi_show_row_errors: Signal<bool>,
}

/// The page view of `route`: the one description of the searchable
/// content that the route's page draws. Call it in a memo, so it is
/// rebuilt only when a signal that it reads changes.
#[requires(true)]
#[ensures(true)]
pub(super) fn route_find_view(
    route: AppRoute,
    pages: RoutePageSignals,
    base_path: &str,
) -> PageFindView {
    let orthography = pages.settings.read().orthography;
    match route {
        AppRoute::Settings => settings_page_view(
            pages.settings,
            pages.dialect_settings,
            pages.settings_dialect_selection,
            pages.embedding_settings,
            pages.embedding_action,
        ),
        AppRoute::Gimfihi => gimfihi_results_view(
            &pages.gimfihi_committed_state.read(),
            &pages.gimfihi_result.read(),
            pages.gimfihi_committed_state,
            pages.gimfihi_result,
            base_path,
            orthography,
        ),
        AppRoute::Vlacku => vlacku_page_view(
            &pages.vlacku_committed_state.read(),
            &pages.vlacku_result.read(),
            pages.vlacku_draft_state,
            pages.vlacku_committed_state,
            VlackuCardSignals {
                jvozba_pane: pages.jvozba_pane,
                jvozba_available: pages.jvozba_available,
                pending_cukta_scroll: pages.pending_cukta_scroll,
            },
            pages.jvozba_drag,
            pages.pending_vlacku_scroll_restore,
            base_path,
            orthography,
        ),
        AppRoute::Gentufa => {
            let page = pages.gentufa_page.read();
            let empty_source = IndexedSource::borrowed("");
            gentufa_result_view(
                &page.result,
                page.source.as_ref().unwrap_or(&empty_source),
                GentufaResultSignals {
                    diagnostics_open: pages.gentufa_diagnostics_open,
                    active_diagnostic: pages.gentufa_active_diagnostic,
                    pending_cukta_scroll: pages.pending_cukta_scroll,
                    view_mode: pages.view_mode,
                    output: pages.gentufa_output,
                    toolbar_layout: pages.toolbar_layout,
                    display: pages.gentufa_display,
                    reference_hover: pages.reference_hover,
                    activity: pages.activity,
                    export_task: pages.export_task,
                },
                GentufaResultValues {
                    diagnostics_open: *pages.gentufa_diagnostics_open.read(),
                    view_mode: *pages.view_mode.read(),
                    output: *pages.gentufa_output.read(),
                    display: *pages.gentufa_display.read(),
                    orthography,
                    result_serial: page.result_serial,
                },
                base_path,
            )
        }
        AppRoute::Cukta => cukta_main_view(
            &pages.cukta_page.read().page,
            pages.cukta_draft_state,
            pages.cukta_committed_state,
            pages.pending_cukta_scroll,
            base_path,
            orthography,
        ),
    }
}

/// The page component of `route`, which draws `find` in its searchable
/// region.
#[requires(true)]
#[ensures(true)]
pub(super) fn render_route_page(
    route: AppRoute,
    pages: RoutePageSignals,
    base_path: &str,
    find: PageFindPresentation,
) -> Element {
    match route {
        AppRoute::Gentufa => {
            let page = pages.gentufa_page.read();
            rsx! {
                GentufaPage {
                    input_text: pages.input_text,
                    dialect: pages.dialect,
                    dialect_settings: pages.dialect_settings.read().clone(),
                    dialect_picker_open: pages.gentufa_dialect_picker_open,
                    parsed_text_explicit: pages.parsed_text_explicit,
                    parsed_text: pages.parsed_text,
                    parsed_dialect: pages.parsed_dialect,
                    url_write_intent: pages.gentufa_url_write_intent,
                    result: page.result.clone(),
                    source: page.source.clone(),
                    active_diagnostic: pages.gentufa_active_diagnostic,
                    input_diagnostic_tooltip: pages.gentufa_input_diagnostic_tooltip,
                    pending_cukta_scroll: pages.pending_cukta_scroll,
                    base_path: base_path.to_owned(),
                    settings: *pages.settings.read(),
                    reference_hover: pages.reference_hover,
                    activity: pages.activity,
                    toolbar_layout: pages.toolbar_layout,
                    find,
                }
            }
        }
        AppRoute::Settings => rsx! {
            SettingsPage { find }
        },
        AppRoute::Cukta => rsx! {
            CuktaPage {
                cukta_page: pages.cukta_page,
                toc_filter: pages.cukta_toc_filter,
                toc_pinned: pages.cukta_toc_pinned,
                toc_expansion: pages.cukta_toc_expansion,
                toc_width: pages.cukta_toc_width,
                toc_resize: pages.cukta_toc_resize,
                toc_overlay_visible: pages.cukta_toc_overlay_visible,
                toc_forced_autohide: pages.cukta_toc_forced_autohide,
                edition_release_fits: pages.cukta_edition_release_fits,
                pending_cukta_scroll: pages.pending_cukta_scroll,
                base_path: base_path.to_owned(),
                find,
            }
        },
        AppRoute::Vlacku => rsx! {
            VlackuPage {
                vlacku_draft_state: pages.vlacku_draft_state,
                vlacku_committed_state: pages.vlacku_committed_state,
                jvozba_pane: pages.jvozba_pane,
                jvozba_available: pages.jvozba_available,
                vlacku_controls: pages.vlacku_controls,
                find,
            }
        },
        AppRoute::Gimfihi => rsx! {
            GimfihiPage {
                gimfihi_draft_state: pages.gimfihi_draft_state,
                gimfihi_committed_state: pages.gimfihi_committed_state,
                gimfihi_source_word_memory: pages.gimfihi_source_word_memory,
                gimfihi_show_row_errors: pages.gimfihi_show_row_errors,
                find,
            }
        },
    }
}
