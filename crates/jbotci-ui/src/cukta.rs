use super::*;

#[derive(Debug, Clone, PartialEq)]
#[invariant(true)]
pub(super) struct CuktaPageSnapshot {
    pub(super) page: CuktaPageData,
    pub(super) toc_is_pinned: bool,
    pub(super) toc_is_forced_autohide: bool,
    pub(super) toc_overlay_is_visible: bool,
    pub(super) is_resizing: bool,
    pub(super) current_toc_width: f64,
}

#[requires(true)]
#[ensures(true)]
pub(super) fn cukta_page_snapshot(
    cukta_page: Signal<CuktaAsyncPageState>,
    toc_pinned: Signal<bool>,
    toc_forced_autohide: Signal<bool>,
    toc_overlay_visible: Signal<bool>,
    toc_resize: Signal<Option<CuktaTocResizeState>>,
    toc_width: Signal<f64>,
) -> CuktaPageSnapshot {
    CuktaPageSnapshot {
        page: cukta_page.read().page.clone(),
        toc_is_pinned: *toc_pinned.read(),
        toc_is_forced_autohide: *toc_forced_autohide.read(),
        toc_overlay_is_visible: *toc_overlay_visible.read(),
        is_resizing: toc_resize.read().is_some(),
        current_toc_width: clamp_cukta_toc_width(*toc_width.read()),
    }
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
#[component]
pub(super) fn CuktaPage(
    cukta_page: Signal<CuktaAsyncPageState>,
    toc_filter: Signal<String>,
    toc_pinned: Signal<bool>,
    toc_expansion: Signal<CuktaTocExpansionState>,
    toc_width: Signal<f64>,
    toc_resize: Signal<Option<CuktaTocResizeState>>,
    toc_overlay_visible: Signal<bool>,
    toc_forced_autohide: Signal<bool>,
    edition_release_fits: CuktaEditionReleaseFitState,
    pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
    base_path: String,
    find: PageFindPresentation,
) -> Element {
    let snapshot = use_memo(move || {
        cukta_page_snapshot(
            cukta_page,
            toc_pinned,
            toc_forced_autohide,
            toc_overlay_visible,
            toc_resize,
            toc_width,
        )
    });
    // Entering a layout no verdict was taken in clears the verdict before
    // anything can be rendered from it, and then asks for a fresh measurement.
    // Leaving the page clears it outright: while the page is gone nothing can
    // notice the window or the sidebar changing shape, so a verdict kept across
    // that gap could be reused on a row that has since become too narrow.
    // The verdict is only ever as fresh as the last render plus the last
    // measurement, and a box can change with neither. Watching the row itself
    // is what closes that gap, inside the frame the change lands in.
    #[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
    let desktop_mount = use_desktop_mount_id();
    #[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
    let desktop_mount_attr = Some(desktop_mount.to_string());
    #[cfg(not(all(not(target_arch = "wasm32"), feature = "desktop")))]
    let desktop_mount_attr: Option<String> = None;
    #[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
    let desktop_mounted = Some(use_cukta_edition_row_observer(
        desktop_mount,
        edition_release_fits,
    ));
    #[cfg(not(all(not(target_arch = "wasm32"), feature = "desktop")))]
    let desktop_mounted: Option<Callback<()>> = None;
    #[cfg(target_arch = "wasm32")]
    let ensure_edition_row_observer = use_cukta_edition_row_observer(edition_release_fits);
    use_effect(move || {
        let key = cukta_edition_layout_key(&snapshot.read());
        // Re-checked here rather than only at mount, so that a row the renderer
        // has replaced cannot be left unwatched.
        #[cfg(target_arch = "wasm32")]
        ensure_edition_row_observer();
        let mut verdict = edition_release_fits.verdict;
        let next = cukta_edition_release_fit_for_layout(*verdict.peek(), key);
        if *verdict.peek() != next {
            verdict.set(next);
        }
        schedule_cukta_edition_release_fit_measure(edition_release_fits);
    });
    // While this page is gone nothing can notice the sidebar or the window
    // changing shape, so the verdict must not survive to be read again on the
    // way back in.
    use_drop(move || {
        // Abandon first: a measurement already in flight must not be able to
        // write after this, not even into an identical layout that entering the
        // page again recreates.
        edition_release_fits.abandon_measurements();
        edition_release_fits
            .verdict
            .clone()
            .set(cukta_edition_release_fit_unmounted());
    });
    let snapshot = snapshot.read().clone();
    let edition_layout_key = cukta_edition_layout_key(&snapshot);
    let show_edition_release = edition_release_fits
        .verdict
        .read()
        .shows_release_tag(edition_layout_key);
    render_cukta_page(
        desktop_mount_attr,
        desktop_mounted,
        &snapshot,
        toc_filter,
        toc_pinned,
        toc_expansion,
        toc_width,
        toc_resize,
        toc_overlay_visible,
        show_edition_release,
        pending_cukta_scroll,
        &base_path,
        &find,
    )
}

/// Which layout the edition row is being rendered in.
///
/// `visible` is what the sidebar's own visibility rules say, not whether the
/// sidebar is pinned, because an overlay that is on screen and a pinned column
/// that is on screen both give the row a box to measure while a hidden one
/// gives it none.
#[requires(true)]
#[ensures(ret.uses_autohide == (snapshot.toc_is_forced_autohide || !snapshot.toc_is_pinned))]
pub(super) fn cukta_edition_layout_key(snapshot: &CuktaPageSnapshot) -> CuktaEditionLayoutKey {
    // `#[invariant(true)]` marks this as a plain record with no cross-field
    // constraint, so it is built directly rather than through `new!`.
    CuktaEditionLayoutKey {
        uses_autohide: snapshot.toc_is_forced_autohide || !snapshot.toc_is_pinned,
        visible: cukta_toc_panel_visible(
            snapshot.toc_is_pinned,
            snapshot.toc_is_forced_autohide,
            snapshot.toc_overlay_is_visible,
        ),
    }
}

/// Hold a resize observer on the edition row for as long as this page is
/// mounted, and hand back a closure that makes sure it is watching the row that
/// is actually in the document.
///
/// The row is created once per mount and the renderer keeps it across renders,
/// so attaching once is the normal case. The identity check is what makes that
/// an observed fact rather than an assumption: whenever the caller runs the
/// returned closure, an observer left watching a row the renderer has replaced
/// is disconnected and a new one attached to the row that is there now.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn use_cukta_edition_row_observer(fit: CuktaEditionReleaseFitState) -> impl Fn() + Copy {
    let mut observer = use_signal(|| None::<ElementResizeObserver>);
    use_drop(move || drop(observer.write().take()));
    let on_resize =
        use_callback(move |()| update_cukta_edition_release_fit_now(fit, &fit.claim_measurement()));
    move || {
        // `Signal` is `Copy`, so taking a local copy keeps this callable more
        // than once rather than borrowing the captured handle mutably.
        let mut observer = observer;
        let Some(row) = cukta_edition_row() else {
            drop(observer.write().take());
            return;
        };
        if observer
            .peek()
            .as_ref()
            .is_some_and(|attached| attached.watches(&row))
        {
            return;
        }
        drop(observer.write().take());
        if let Some(attached) = observe_cukta_edition_row(row, on_resize) {
            observer.set(Some(attached));
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
fn use_cukta_edition_row_observer(
    mount: DesktopMountId,
    fit: CuktaEditionReleaseFitState,
) -> Callback<()> {
    use_desktop_page_observer(
        "cukta-edition",
        mount,
        concat!(
            include_str!("desktop/edition-boxes.js"),
            r#"
            observePageBoxes(bridge, editionBoxes, (row, probe) => {
                const metrics = measureEdition(row, probe);
                const fits = metrics && metrics.required_width <= metrics.available_width;
                if (fits) row.removeAttribute("data-cukta-edition-fit");
                else row.setAttribute("data-cukta-edition-fit", "unfit");
            });
            "#,
        ),
        move || schedule_cukta_edition_release_fit_measure(fit),
    )
}

/// Where the vendored book's pinned commit can be read upstream.
///
/// The repository is taken from the edition's own `upstream_url` instead of
/// being written out here, so that re-vendoring the book from a different
/// upstream cannot leave the reader pointing at a project it no longer comes
/// from. `upstream_url` is copied verbatim out of `vendor/cll.VENDORED_FROM`,
/// which is why a trailing slash has to be tolerated rather than assumed away.
#[requires(true)]
#[ensures(ret.starts_with(edition.upstream_url.trim_end_matches('/')))]
#[ensures(ret.ends_with(&edition.commit))]
pub(super) fn cll_edition_commit_href(edition: &CllEdition) -> String {
    format!(
        "{}/commit/{}",
        edition.upstream_url.trim_end_matches('/'),
        edition.commit
    )
}

/// The hover text for the release-tag link.
///
/// The header shows only the release tag, so the hover text carries the rest
/// of the pin the tag stands for, including the edition version that the tag
/// alone does not spell out.
#[requires(true)]
#[ensures(ret.contains(&edition.version))]
#[ensures(ret.contains(&edition.release_tag))]
#[ensures(ret.contains(&edition.commit))]
pub(super) fn cll_edition_commit_title(edition: &CllEdition) -> String {
    format!(
        "{} {} \u{2014} vendored from {} at {}, commit {}",
        edition.title, edition.version, edition.upstream_url, edition.release_tag, edition.commit
    )
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_cukta_page(
    desktop_mount_attr: Option<String>,
    desktop_mounted: Option<Callback<()>>,
    snapshot: &CuktaPageSnapshot,
    mut toc_filter: Signal<String>,
    mut toc_pinned: Signal<bool>,
    toc_expansion: Signal<CuktaTocExpansionState>,
    toc_width: Signal<f64>,
    mut toc_resize: Signal<Option<CuktaTocResizeState>>,
    mut toc_overlay_visible: Signal<bool>,
    edition_release_fits: bool,
    pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
    base_path: &str,
    find: &PageFindPresentation,
) -> Element {
    let toc_is_visible = cukta_toc_panel_visible(
        snapshot.toc_is_pinned,
        snapshot.toc_is_forced_autohide,
        snapshot.toc_overlay_is_visible,
    );
    let toc_uses_autohide = snapshot.toc_is_forced_autohide || !snapshot.toc_is_pinned;
    let toc_button_state = cukta_toc_button_state(
        snapshot.toc_is_pinned,
        snapshot.toc_is_forced_autohide,
        snapshot.toc_overlay_is_visible,
    );
    let toc_button_action = cukta_toc_button_action(toc_button_state);
    let toc_button_title = cukta_toc_button_title(toc_button_state);
    let toc_hides_on_leave = cukta_toc_hides_overlay_on_pointer_leave(
        snapshot.toc_is_pinned,
        snapshot.toc_is_forced_autohide,
    );
    let shell_class = class_names(
        "cll-shell",
        &[
            ("cll-toc-autohide", toc_uses_autohide),
            ("cll-toc-visible", toc_is_visible),
            ("cll-is-resizing", snapshot.is_resizing),
        ],
    );
    let shell_style = format!("--cll-sidebar-width:{:.0}px;", snapshot.current_toc_width);
    // The reader states which edition of the book it is showing; the sidebar
    // header is the one place present on every cukta view.
    let cll_edition = jbotci_cll::cll_edition();
    let cll_edition_href = cll_edition_commit_href(cll_edition);
    let cll_edition_link_title = cll_edition_commit_title(cll_edition);
    let cukta_index_route = JbotciRoute::from_web_route(
        WebRoute::Cukta(CuktaWebState {
            view: CuktaWebView::Index,
        }),
        false,
    );
    let cukta_search_route = JbotciRoute::from_web_route(
        WebRoute::Cukta(CuktaWebState {
            view: CuktaWebView::Search(CuktaWebSearchState::default()),
        }),
        false,
    );
    rsx! {
        section { class: "spa-page cll-page spa-cukta-page",
            "data-jbotci-mount": desktop_mount_attr,
            onmounted: move |_| {
                if let Some(mounted) = desktop_mounted {
                    mounted.call(());
                }
            },
            h1 { class: "sr-only", "jbotci cukta" }
            div {
                class: "{shell_class}",
                style: "{shell_style}",
                onmousemove: move |event| {
                    if let Some(resize) = toc_resize.read().clone() {
                        let x = event.data().client_coordinates().x;
                        set_cukta_toc_width(&mut toc_width.clone(), resize.start_width + x - resize.start_x);
                    }
                },
                onmouseup: move |_| toc_resize.set(None),
                onmouseleave: move |_| toc_resize.set(None),
                aside {
                    class: "cll-sidebar",
                    // A pen tap can send entry and exit around its click in either order.
                    // Only a mouse opens and closes these contents on hover.
                    onpointerleave: move |event| {
                        if event.pointer_type() == "mouse" && toc_hides_on_leave {
                            toc_overlay_visible.set(false);
                        }
                    },
                    button {
                        class: "cll-sidebar-toggle",
                        r#type: "button",
                        title: "{toc_button_title}",
                        aria_label: "{toc_button_title}",
                        aria_pressed: pressed_attr(toc_button_state == CuktaTocButtonState::PinnedVisible),
                        onpointerenter: move |event| {
                            if event.pointer_type() == "mouse" && toc_button_state == CuktaTocButtonState::Hidden {
                                toc_overlay_visible.set(true);
                            }
                        },
                        onclick: move |_| {
                            apply_cukta_toc_button_action(
                                &mut toc_pinned,
                                &mut toc_overlay_visible,
                                toc_button_action,
                            );
                        },
                        { render_cukta_toc_button_icon(toc_button_state) }
                    }
                    div {
                        class: "cll-toc-popup",
                        onpointerenter: move |event| {
                            if event.pointer_type() == "mouse" && toc_button_state == CuktaTocButtonState::Hidden {
                                toc_overlay_visible.set(true);
                            }
                        },
                        div { class: "cll-toc-head",
                            div {
                                class: "cll-edition",
                                title: "Lineage: {cll_edition.lineage()}",
                                span { class: "cll-edition-title", "{cll_edition.title}" }
                                if edition_release_fits {
                                    span { class: "cll-edition-release-slot",
                                        a {
                                            class: "cll-edition-release",
                                            href: "{cll_edition_href}",
                                            title: "{cll_edition_link_title}",
                                            "{cll_edition.release_tag}"
                                        }
                                    }
                                }
                                // The fit probe lays this same title and tag out on one
                                // unbroken line, so its width is exactly what the row
                                // needs to show both; `measure_cukta_edition_release_fit`
                                // compares it with the row's content box. It is rendered
                                // whether or not the tag is, because once the tag is gone
                                // the probe is the only thing left that can tell us when
                                // there is room for it again. It holds no link and is
                                // hidden from the accessibility tree, so nothing in it can
                                // be seen, read out, tabbed to, or followed.
                                span {
                                    class: "cll-edition-fit-probe",
                                    aria_hidden: "true",
                                    span { class: "cll-edition-title", "{cll_edition.title}" }
                                    span { class: "cll-edition-release-slot",
                                        span { class: "cll-edition-release", "{cll_edition.release_tag}" }
                                    }
                                }
                            }
                            label { class: "cll-toc-search",
                                input {
                                    class: "cll-toc-search-input",
                                    r#type: "search",
                                    placeholder: "Search sections",
                                    value: "{toc_filter.read()}",
                                    oninput: move |event| toc_filter.set(event.value()),
                                }
                            }
                            div { class: "cll-toc-search-meta",
                                Link {
                                    class: "cll-toc-header-link cll-toc-index-link",
                                    to: cukta_index_route.clone(),
                                    onclick_only: true,
                                    onclick: move |_| {
                                        push_route_with_cukta_scroll_intent(
                                            pending_cukta_scroll,
                                            Some(cukta_pending_scroll_for_route_link("", &cukta_index_route)),
                                            cukta_index_route.clone(),
                                        );
                                    },
                                    "index"
                                }
                                Link {
                                    class: "cll-toc-header-link cll-toc-advanced-link",
                                    to: cukta_search_route.clone(),
                                    onclick_only: true,
                                    onclick: move |_| {
                                        push_route_with_cukta_scroll_intent(
                                            pending_cukta_scroll,
                                            Some(cukta_pending_scroll_for_route_link("", &cukta_search_route)),
                                            cukta_search_route.clone(),
                                        );
                                    },
                                    "advanced search"
                                }
                            }
                        }
                        nav {
                            class: "cll-toc-scroll",
                            aria_label: "CLL table of contents",
                            "data-cukta-toc-scroll": "1",
                            onscroll: move |_| save_cukta_toc_scroll(),
                            ol { class: "cll-toc-tree",
                                for node in snapshot.page.toc.iter() {
                                    { render_cukta_toc_node(toc_expansion, node, &toc_filter.read(), pending_cukta_scroll, base_path) }
                                }
                            }
                        }
                    }
                }
                div {
                    class: "cll-splitter",
                    role: "separator",
                    aria_orientation: "vertical",
                    aria_label: "Resize table of contents",
                    onmousedown: move |event| {
                        event.prevent_default();
                        if !toc_uses_autohide {
                            let x = event.data().client_coordinates().x;
                            toc_resize.set(Some(new!(CuktaTocResizeState {
                                start_x: x,
                                start_width: *toc_width.read(),
                            })));
                        }
                    },
                    span { class: "cll-splitter-grip", aria_hidden: "true" }
                }
                main {
                    class: "cll-main",
                    "data-cukta-scroll": "main",
                    onclick: move |_| {
                        if toc_hides_on_leave {
                            toc_overlay_visible.set(false);
                        }
                    },
                    { render_page_find_presentation(find) }
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(ret >= cukta_toc_width_min())]
#[ensures(ret <= cukta_toc_width_max())]
pub(super) fn clamp_cukta_toc_width(width: f64) -> f64 {
    width.max(cukta_toc_width_min()).min(cukta_toc_width_max())
}

#[requires(true)]
#[ensures(ret > 0.0)]
pub(super) fn cukta_toc_width_min() -> f64 {
    300.0
}

#[requires(true)]
#[ensures(ret > cukta_toc_width_min())]
pub(super) fn cukta_toc_width_max() -> f64 {
    560.0
}

#[requires(true)]
#[ensures(ret >= cukta_toc_width_min())]
#[ensures(ret <= cukta_toc_width_max())]
pub(super) fn default_cukta_toc_width() -> f64 {
    390.0
}

#[requires(true)]
#[ensures(ret >= cukta_toc_width_min())]
#[ensures(ret <= cukta_toc_width_max())]
pub(super) fn load_cukta_toc_width() -> f64 {
    storage_get("jbotci.cukta.toc.width.v1")
        .and_then(|value| value.parse::<f64>().ok())
        .map(clamp_cukta_toc_width)
        .unwrap_or_else(default_cukta_toc_width)
}

#[requires(true)]
#[ensures(true)]
pub(super) fn load_cukta_toc_pinned() -> bool {
    storage_get("jbotci.cukta.toc.pinned.v1").as_deref() != Some("0")
}

#[requires(true)]
#[ensures(true)]
pub(super) fn load_cukta_toc_expansion() -> CuktaTocExpansionState {
    session_storage_get("jbotci.cukta.toc.expansion.v1")
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|value| {
            let object = value.as_object()?;
            let expanded = json_string_array(object.get("expanded"));
            let mut collapsed = json_string_array(object.get("collapsed"));
            collapsed.retain(|node_id| !expanded.iter().any(|expanded| expanded == node_id));
            Some(new!(CuktaTocExpansionState {
                expanded,
                collapsed,
            }))
        })
        .unwrap_or_default()
}

#[requires(true)]
#[ensures(true)]
pub(super) fn json_string_array(value: Option<&serde_json::Value>) -> Vec<String> {
    value
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[requires(true)]
#[ensures(true)]
pub(super) fn save_cukta_toc_expansion(state: &CuktaTocExpansionState) {
    let value = serde_json::json!({
        "expanded": &state.expanded,
        "collapsed": &state.collapsed,
    });
    session_storage_set("jbotci.cukta.toc.expansion.v1", &value.to_string());
}

#[requires(true)]
#[ensures(true)]
pub(super) fn set_cukta_toc_width(width: &mut Signal<f64>, next_width: f64) {
    let next_width = clamp_cukta_toc_width(next_width);
    storage_set("jbotci.cukta.toc.width.v1", &format!("{next_width:.0}"));
    width.set(next_width);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn set_cukta_toc_pinned(pinned: &mut Signal<bool>, value: bool) {
    storage_set("jbotci.cukta.toc.pinned.v1", if value { "1" } else { "0" });
    pinned.set(value);
}

#[requires(true)]
#[ensures(ret == ((!forced_autohide && pinned) || overlay_visible))]
pub(super) fn cukta_toc_panel_visible(
    pinned: bool,
    forced_autohide: bool,
    overlay_visible: bool,
) -> bool {
    (!forced_autohide && pinned) || overlay_visible
}

#[requires(true)]
#[ensures(cukta_toc_panel_visible(pinned, forced_autohide, overlay_visible) || ret == CuktaTocButtonState::Hidden)]
pub(super) fn cukta_toc_button_state(
    pinned: bool,
    forced_autohide: bool,
    overlay_visible: bool,
) -> CuktaTocButtonState {
    if !cukta_toc_panel_visible(pinned, forced_autohide, overlay_visible) {
        CuktaTocButtonState::Hidden
    } else if forced_autohide {
        CuktaTocButtonState::ForcedAutoHideVisible
    } else if pinned {
        CuktaTocButtonState::PinnedVisible
    } else {
        CuktaTocButtonState::UnpinnedVisible
    }
}

#[requires(true)]
#[ensures(state == CuktaTocButtonState::Hidden -> ret == CuktaTocButtonAction::ShowOverlay)]
#[ensures(state == CuktaTocButtonState::ForcedAutoHideVisible -> ret == CuktaTocButtonAction::HideOverlay)]
#[ensures(state == CuktaTocButtonState::PinnedVisible -> ret == CuktaTocButtonAction::Unpin)]
#[ensures(state == CuktaTocButtonState::UnpinnedVisible -> ret == CuktaTocButtonAction::Pin)]
pub(super) fn cukta_toc_button_action(state: CuktaTocButtonState) -> CuktaTocButtonAction {
    match state {
        CuktaTocButtonState::Hidden => CuktaTocButtonAction::ShowOverlay,
        CuktaTocButtonState::ForcedAutoHideVisible => CuktaTocButtonAction::HideOverlay,
        CuktaTocButtonState::PinnedVisible => CuktaTocButtonAction::Unpin,
        CuktaTocButtonState::UnpinnedVisible => CuktaTocButtonAction::Pin,
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn cukta_toc_button_title(state: CuktaTocButtonState) -> &'static str {
    match state {
        CuktaTocButtonState::Hidden => "Show table of contents",
        CuktaTocButtonState::ForcedAutoHideVisible => "Hide table of contents",
        CuktaTocButtonState::PinnedVisible => "Unpin table of contents",
        CuktaTocButtonState::UnpinnedVisible => "Pin table of contents",
    }
}

#[requires(true)]
#[ensures(ret == (forced_autohide || !pinned))]
pub(super) fn cukta_toc_hides_overlay_on_pointer_leave(
    pinned: bool,
    forced_autohide: bool,
) -> bool {
    forced_autohide || !pinned
}

#[requires(true)]
#[ensures(true)]
pub(super) fn cukta_toc_interaction_after_button_action(
    state: CuktaTocInteractionState,
    action: CuktaTocButtonAction,
) -> CuktaTocInteractionState {
    match action {
        CuktaTocButtonAction::ShowOverlay => CuktaTocInteractionState {
            pinned: state.pinned,
            overlay_visible: true,
        },
        CuktaTocButtonAction::HideOverlay => CuktaTocInteractionState {
            pinned: state.pinned,
            overlay_visible: false,
        },
        CuktaTocButtonAction::Pin => CuktaTocInteractionState {
            pinned: true,
            overlay_visible: false,
        },
        CuktaTocButtonAction::Unpin => CuktaTocInteractionState {
            pinned: false,
            overlay_visible: true,
        },
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn apply_cukta_toc_button_action(
    pinned: &mut Signal<bool>,
    overlay_visible: &mut Signal<bool>,
    action: CuktaTocButtonAction,
) {
    let current = CuktaTocInteractionState {
        pinned: *pinned.read(),
        overlay_visible: *overlay_visible.read(),
    };
    let next = cukta_toc_interaction_after_button_action(current, action);
    if current.pinned != next.pinned {
        set_cukta_toc_pinned(pinned, next.pinned);
    }
    if current.overlay_visible != next.overlay_visible {
        overlay_visible.set(next.overlay_visible);
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_cukta_toc_button_icon(state: CuktaTocButtonState) -> Element {
    match state {
        CuktaTocButtonState::Hidden => rsx! {
            svg {
                class: "cll-sidebar-toggle-icon",
                view_box: "0 0 24 24",
                path {
                    d: "M4.5 5.5H19.5 M4.5 11.5H7.5 M9.75 11.5H19.5 M7.5 17.5H10.5 M12.75 17.5H19.5",
                    fill: "none",
                    stroke: "currentColor",
                    stroke_width: "2",
                    stroke_linecap: "round",
                }
            }
        },
        CuktaTocButtonState::ForcedAutoHideVisible => rsx! {
            svg {
                class: "cll-sidebar-toggle-icon",
                view_box: "0 0 24 24",
                path {
                    d: "M7 7L17 17M17 7L7 17",
                    fill: "none",
                    stroke: "currentColor",
                    stroke_width: "2.2",
                    stroke_linecap: "round",
                }
            }
        },
        CuktaTocButtonState::PinnedVisible => rsx! {
            svg {
                class: "cll-sidebar-toggle-icon",
                view_box: "0 0 24 24",
                path {
                    d: "M8 4.5H16L14.75 10L18 13.25V15H12.7L12 20H10.8L11.3 15H6V13.25L9.25 10L8 4.5Z",
                    fill: "none",
                    stroke: "currentColor",
                    stroke_width: "1.7",
                    stroke_linejoin: "round",
                }
                path {
                    d: "M5 5L19 19",
                    fill: "none",
                    stroke: "currentColor",
                    stroke_width: "2",
                    stroke_linecap: "round",
                }
            }
        },
        CuktaTocButtonState::UnpinnedVisible => rsx! {
            svg {
                class: "cll-sidebar-toggle-icon",
                view_box: "0 0 24 24",
                path {
                    d: "M8 4.5H16L14.75 10L18 13.25V15H12.7L12 20H10.8L11.3 15H6V13.25L9.25 10L8 4.5Z",
                    fill: "none",
                    stroke: "currentColor",
                    stroke_width: "1.7",
                    stroke_linejoin: "round",
                }
                path {
                    d: "M9.25 10H14.75",
                    fill: "none",
                    stroke: "currentColor",
                    stroke_width: "1.5",
                    stroke_linecap: "round",
                }
            }
        },
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_cukta_toc_node(
    toc_expansion: Signal<CuktaTocExpansionState>,
    node: &CuktaTocNode,
    filter: &str,
    pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
    base_path: &str,
) -> Element {
    let filter = filter.trim().to_ascii_lowercase();
    let visible = filter.is_empty() || toc_subtree_matches(node, &filter);
    if !visible {
        return rsx! {};
    }
    let expanded = toc_node_expanded(node, &filter, &toc_expansion.read());
    let number_has_trailing_dot = node.section_id.is_none();
    let class = class_names(
        "cll-toc-node",
        &[
            ("active", node.active),
            ("is-active", node.active),
            ("current", node.current),
            ("is-current", node.current),
            ("cll-chapter-node", node.section_id.is_none()),
            ("is-chapter", node.section_id.is_none()),
            ("has-children", !node.children.is_empty()),
            ("is-expanded", expanded),
        ],
    );
    let route = jbotci_route_from_href(base_path, &node.href).map(|route| {
        let pending_scroll = cukta_pending_scroll_for_route_link(base_path, &route);
        let click_route = route.clone();
        (route, click_route, pending_scroll)
    });
    rsx! {
        li { key: "{node.node_id}", class: "{class}",
            div { class: "cll-toc-row",
                if !node.children.is_empty() {
                    button {
                        class: "cll-toc-toggle",
                        r#type: "button",
                        aria_expanded: if expanded { "true" } else { "false" },
                        title: if expanded { "Collapse" } else { "Expand" },
                        onclick: {
                            let node_id = node.node_id.clone();
                            let default_expanded = node.active;
                            move |_| {
                                toggle_cukta_toc_node(
                                    &mut toc_expansion.clone(),
                                    &node_id,
                                    default_expanded,
                                    expanded,
                                )
                            }
                        },
                        span { aria_hidden: "true",
                            if expanded { "▾" } else { "▸" }
                        }
                    }
                } else {
                    span { class: "cll-toc-spacer", aria_hidden: "true" }
                }
                if let Some((route, click_route, pending_scroll)) = route {
                    Link {
                        class: "cll-toc-link",
                        to: route,
                        onclick_only: true,
                        onclick: move |_| {
                            push_route_with_cukta_scroll_intent(
                                pending_cukta_scroll,
                                Some(pending_scroll.clone()),
                                click_route.clone(),
                            );
                        },
                        if let Some(number) = &node.number_label {
                            { render_cukta_toc_number(number, number_has_trailing_dot) }
                        }
                        { render_cukta_toc_title(&node.label) }
                    }
                } else {
                    a {
                        class: "cll-toc-link",
                        href: "{node.href}",
                        if let Some(number) = &node.number_label {
                            { render_cukta_toc_number(number, number_has_trailing_dot) }
                        }
                        { render_cukta_toc_title(&node.label) }
                    }
                }
            }
            if !node.children.is_empty() && expanded {
                ol { class: "cll-toc-children",
                    for child in node.children.iter() {
                        { render_cukta_toc_node(toc_expansion, child, &filter, pending_cukta_scroll, base_path) }
                    }
                }
            }
        }
    }
}

/// Whether `node` or any node below it matches the lowercase `filter`.
///
/// The whole subtree is searched, not just the node and its children, so a
/// subsection nested under a section (`21.2.3` under `21.2` under chapter 21)
/// keeps every ancestor visible and stays reachable through the filter.
#[requires(filter == filter.to_ascii_lowercase())]
#[ensures(
    !toc_node_label_matches(node, filter) || ret,
    "a node whose own label matches is always kept"
)]
pub(super) fn toc_subtree_matches(node: &CuktaTocNode, filter: &str) -> bool {
    toc_node_label_matches(node, filter)
        || node
            .children
            .iter()
            .any(|child| toc_subtree_matches(child, filter))
}

/// Whether `node`'s own label or number matches the lowercase `filter`.
#[requires(filter == filter.to_ascii_lowercase())]
#[ensures(true)]
fn toc_node_label_matches(node: &CuktaTocNode, filter: &str) -> bool {
    node.label.to_ascii_lowercase().contains(filter)
        || node
            .number_label
            .as_ref()
            .is_some_and(|number| number.contains(filter))
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_cukta_toc_number(number: &str, trailing_dot: bool) -> Element {
    if let Some((before_dot, after_dot)) = number.split_once('.') {
        return rsx! {
            span { class: "cll-toc-number",
                span { class: "cll-toc-number-before-dot", "{before_dot}" }
                span { class: "cll-toc-number-dot", "." }
                span { class: "cll-toc-number-after-dot", "{after_dot}" }
            }
        };
    }

    rsx! {
        span { class: "cll-toc-number",
            span { class: "cll-toc-number-before-dot", "{number}" }
            if trailing_dot {
                span { class: "cll-toc-number-dot", "." }
            } else {
                span { class: "cll-toc-number-dot" }
            }
            span { class: "cll-toc-number-after-dot" }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_cukta_toc_title(label: &str) -> Element {
    if let Some((prefix, suffix)) = label.split_once(':') {
        let prefix = format!("{prefix}:");
        let suffix = suffix.trim_start();
        return rsx! {
            span { class: "cll-toc-title cll-toc-title-has-colon",
                span { class: "cll-toc-title-before-colon", "{prefix}" }
                span { class: "cll-toc-title-after-colon", "{suffix}" }
            }
        };
    }
    rsx! {
        span { class: "cll-toc-title", "{label}" }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn toc_node_expanded(
    node: &CuktaTocNode,
    filter: &str,
    expansion: &CuktaTocExpansionState,
) -> bool {
    if !filter.trim().is_empty() {
        return true;
    }
    cukta_toc_node_expanded_with_default(&node.node_id, node.active, expansion)
}

#[requires(!node_id.is_empty())]
#[ensures(true)]
pub(super) fn cukta_toc_node_expanded_with_default(
    node_id: &str,
    default_expanded: bool,
    expansion: &CuktaTocExpansionState,
) -> bool {
    if expansion.expanded.iter().any(|id| id == node_id) {
        true
    } else if expansion.collapsed.iter().any(|id| id == node_id) {
        false
    } else {
        default_expanded
    }
}

#[requires(!node_id.is_empty())]
#[ensures(true)]
pub(super) fn toggle_cukta_toc_node(
    toc_expansion: &mut Signal<CuktaTocExpansionState>,
    node_id: &str,
    default_expanded: bool,
    currently_expanded: bool,
) {
    let current = toc_expansion.read().clone();
    let next = cukta_toc_expansion_with_node_state(
        &current,
        node_id,
        default_expanded,
        !currently_expanded,
    );
    save_cukta_toc_expansion(&next);
    toc_expansion.set(next);
}

#[requires(!node_id.is_empty())]
#[ensures(cukta_toc_node_expanded_with_default(node_id, default_expanded, &ret) == desired_expanded)]
pub(super) fn cukta_toc_expansion_with_node_state(
    expansion: &CuktaTocExpansionState,
    node_id: &str,
    default_expanded: bool,
    desired_expanded: bool,
) -> CuktaTocExpansionState {
    let data = expansion.clone().into_data();
    let mut expanded = data.expanded;
    let mut collapsed = data.collapsed;
    expanded.retain(|id| id != node_id);
    collapsed.retain(|id| id != node_id);
    if desired_expanded != default_expanded {
        if desired_expanded {
            expanded.push(node_id.to_owned());
        } else {
            collapsed.push(node_id.to_owned());
        }
    }
    new!(CuktaTocExpansionState {
        expanded,
        collapsed,
    })
}

/// The CLL search form. It is excluded from page find, and it draws the
/// live draft, not the frozen view: the view keeps only committed results,
/// so a find step that redraws the page must not draw an older draft. The
/// form reads the draft in its own render scope, so typing redraws only the
/// form. Each handler starts from the draft at the time of the event.
#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
#[component]
pub(super) fn CuktaSearchControls(
    cukta_draft_state: Signal<CuktaWebState>,
    cukta_committed_state: Signal<CuktaWebState>,
    committed: CuktaWebSearchState,
) -> Element {
    let state = cukta_search_draft_for_page(&cukta_draft_state.read(), &committed);
    let mode_options = cukta_draft_mode_options(state.mode);
    let target_options = cukta_draft_target_options(&state.targets);
    let committed_for_input = committed.clone();
    let mut draft_for_input = cukta_draft_state;
    rsx! {
        div { class: "dictionary-form cll-search-form",
            div { class: "dictionary-controls cll-search-controls",
                div { class: "dictionary-mode-control",
                    div { class: "mode-toggle-row",
                        div { class: "mode-selector-wrap cll-mode-selector", role: "group", aria_label: "CLL search mode",
                            for option in mode_options.iter() {
                                div {
                                    class: if option.value == "valsi" { "mode-bracket-group is-exact" } else { "mode-bracket-group is-similar" },
                                    span { class: "mode-bracket-label", aria_hidden: "true",
                                        if option.value == "valsi" { "contains" } else { "similar" }
                                    }
                                    div {
                                        class: if option.value == "valsi" { "mode-toggle-subgroup is-exact" } else { "mode-toggle-subgroup is-similar" },
                                        { render_cukta_mode_button(cukta_draft_state, cukta_committed_state, &committed, option) }
                                    }
                                }
                            }
                        }
                    }
                }
                div { class: "cll-target-control",
                    div { class: "cll-target-grid", aria_label: "CLL search targets",
                        for option in target_options.iter() {
                            { render_cukta_target_check(cukta_draft_state, cukta_committed_state, &committed, option) }
                        }
                    }
                }
            }
            div { class: "dictionary-query-row",
                input {
                    class: "query-input",
                    r#type: "search",
                    aria_label: "CLL search query",
                    placeholder: if state.mode == CuktaWebMode::Word { "valsi" } else { "semantic search" },
                    spellcheck: "false",
                    value: "{state.query}",
                    oninput: move |event| {
                        let query = event.value();
                        let current =
                            cukta_search_draft_for_page(&draft_for_input.peek(), &committed_for_input);
                        let next = cukta_search_state_with_query(&current, &query);
                        let next_state = CuktaWebState {
                            view: CuktaWebView::Search(next),
                        };
                        draft_for_input.set(next_state.clone());
                        schedule_cukta_search_commit(
                            cukta_committed_state,
                            next_state,
                            CUKTA_SEARCH_DEBOUNCE_MS,
                        );
                    },
                }
            }
        }
    }
}

/// A search mode button. The click starts from the draft at the time of the
/// click.
#[requires(true)]
#[ensures(true)]
pub(super) fn render_cukta_mode_button(
    cukta_draft_state: Signal<CuktaWebState>,
    cukta_committed_state: Signal<CuktaWebState>,
    committed: &CuktaWebSearchState,
    option: &CuktaModeOption,
) -> Element {
    let committed = committed.clone();
    let option_disabled = option.disabled;
    let option_selected = option.selected;
    let option_label = option.label.clone();
    let mode = if option.value == "valsi" {
        CuktaWebMode::Word
    } else {
        CuktaWebMode::Meaning
    };
    rsx! {
        button {
            class: vlacku_mode_class(option_selected),
            r#type: "button",
            disabled: option_disabled,
            title: if mode == CuktaWebMode::Meaning { "Find CLL passages with similar meaning" } else { "Find a term or consecutive Lojban words in this order" },
            aria_pressed: pressed_attr(option_selected),
            onclick: move |_| {
                if !option_disabled {
                    let mut next = cukta_search_draft_for_page(&cukta_draft_state.peek(), &committed);
                    next.mode = mode;
                    next.count = CUKTA_WEB_DEFAULT_COUNT;
                    set_cukta_state_immediate(
                        cukta_draft_state,
                        cukta_committed_state,
                        CuktaWebState {
                            view: CuktaWebView::Search(next),
                        },
                    );
                }
            },
            "{option_label}"
        }
    }
}

/// A search target checkbox. The change starts from the draft at the time
/// of the change.
#[requires(true)]
#[ensures(true)]
pub(super) fn render_cukta_target_check(
    cukta_draft_state: Signal<CuktaWebState>,
    cukta_committed_state: Signal<CuktaWebState>,
    committed: &CuktaWebSearchState,
    option: &CuktaTargetOption,
) -> Element {
    let committed = committed.clone();
    let class_name = if option.selected {
        "compact-check is-selected"
    } else {
        "compact-check"
    };
    let value = option.value.clone();
    rsx! {
        label { class: "{class_name}",
            input {
                r#type: "checkbox",
                checked: option.selected,
                onchange: move |_| {
                    let mut next = cukta_search_draft_for_page(&cukta_draft_state.peek(), &committed);
                    next.targets = toggle_cukta_target_selection(&next.targets, &value);
                    next.count = CUKTA_WEB_DEFAULT_COUNT;
                    set_cukta_state_immediate(
                        cukta_draft_state,
                        cukta_committed_state,
                        CuktaWebState {
                            view: CuktaWebView::Search(next),
                        },
                    );
                },
            }
            span { class: "vlacku-filter-label", "{option.label}" }
        }
    }
}

/// The meta line above a search hit: its kind and the section it came from.
/// Shared with page-find collection so the indexed text is what is displayed.
#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn cukta_search_card_meta(card: &CuktaSearchResultCard) -> String {
    format!(
        "{} · {}",
        jbotci_cll::search_chunk_kind_label(card.kind),
        card.section_label,
    )
}

/// One dictionary, rafsi or parse link around `child`.
///
/// The caller builds `child`. A bracketed cmavo word uses this so the link
/// wraps the word and the brackets stay outside it. `href` is the result of
/// `cll_spa_inline_href` for the same target.
#[requires(true)]
#[ensures(true)]
pub(super) fn render_cll_link_with_child(
    target: &str,
    kind: CllLinkKind,
    href: &str,
    pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
    base_path: &str,
    orthography: GentufaOrthography,
    child: Element,
) -> Element {
    let class_name = format!("spa-cll-link {}", cll_link_kind_class(kind));
    let tooltip = cll_dictionary_tooltip_for_link(base_path, kind, target);
    let trigger = tooltip
        .as_ref()
        .map(|card| TooltipHeadwordTrigger::for_link(base_path, href, card))
        .unwrap_or_else(TooltipHeadwordTrigger::not_link_to_headword);
    let route = jbotci_route_from_href(base_path, href).map(|route| {
        let pending_scroll = cukta_pending_scroll_for_explicit_route_link(base_path, &route);
        let click_route = route.clone();
        (route, click_route, pending_scroll)
    });
    match (tooltip, route) {
        (Some(card), Some((route, click_route, pending_scroll))) => rsx! {
            span { class: "dictionary-tooltip-host",
                Link {
                    class: "{class_name}",
                    to: route,
                    onclick_only: true,
                    onclick: move |_| {
                        push_route_with_cukta_scroll_intent(
                            pending_cukta_scroll,
                            pending_scroll.clone(),
                            click_route.clone(),
                        );
                    },
                    {child}
                }
                { render_dictionary_tooltip(&card, trigger, base_path, orthography) }
            }
        },
        (Some(card), None) => rsx! {
            span { class: "dictionary-tooltip-host",
                a {
                    class: "{class_name}",
                    href: "{href}",
                    {child}
                }
                { render_dictionary_tooltip(&card, trigger, base_path, orthography) }
            }
        },
        (None, Some((route, click_route, pending_scroll))) => rsx! {
            Link {
                class: "{class_name}",
                to: route,
                onclick_only: true,
                onclick: move |_| {
                    push_route_with_cukta_scroll_intent(
                        pending_cukta_scroll,
                        pending_scroll.clone(),
                        click_route.clone(),
                    );
                },
                {child}
            }
        },
        (None, None) => rsx! {
            a {
                class: "{class_name}",
                href: "{href}",
                {child}
            }
        },
    }
}

#[requires(!class_name.is_empty())]
#[ensures(true)]
pub(super) fn render_cll_parse_link(class_name: &str, href: &str, base_path: &str) -> Element {
    let href = cll_parse_href(base_path, href);
    if let Some(route) = jbotci_route_from_href(base_path, &href) {
        rsx! {
            Link {
                class: "{class_name}",
                to: route,
                "Parse"
            }
        }
    } else {
        rsx! {
            a {
                class: "{class_name}",
                href: "{href}",
                "Parse"
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn cll_dictionary_tooltip_for_link(
    base_path: &str,
    kind: CllLinkKind,
    target: &str,
) -> Option<DictionaryTooltipCard> {
    match kind {
        CllLinkKind::Dictionary => dictionary_tooltip_for_word(base_path, target),
        CllLinkKind::Rafsi => dictionary_tooltip_for_rafsi(base_path, target),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn cll_dictionary_tooltip_for_href(
    base_path: &str,
    href: &str,
) -> Option<DictionaryTooltipCard> {
    if let Some(target) = href.strip_prefix("../vlacku/") {
        return dictionary_tooltip_for_word(base_path, target);
    }
    let Some(query) = href.strip_prefix("../vlacku?") else {
        return None;
    };
    let mut mode_is_rafsi = false;
    let mut rafsi = None;
    for part in query.split('&') {
        if part == "mode=rafsi" {
            mode_is_rafsi = true;
        } else if let Some(value) = part.strip_prefix("q=") {
            rafsi = Some(value);
        }
    }
    if mode_is_rafsi {
        rafsi.and_then(|value| dictionary_tooltip_for_rafsi(base_path, value))
    } else {
        None
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn cll_ebnf_elidable_hash_pieces(body: &str) -> Option<(String, String)> {
    let inner = body.strip_prefix('/')?.strip_suffix('/')?;
    let inner_without_hash = inner.strip_suffix('#')?;
    Some((format!("/{inner_without_hash}"), "/".to_owned()))
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn cll_table_class(classes: &[String]) -> String {
    let mut class_name = String::from("cll-table");
    for class in classes {
        class_name.push(' ');
        class_name.push_str("cll-table-");
        class_name.push_str(class);
    }
    class_name
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn cll_link_kind_class(kind: CllLinkKind) -> &'static str {
    match kind {
        CllLinkKind::Section => "spa-cll-link-section",
        CllLinkKind::Example => "spa-cll-link-example",
        CllLinkKind::Dictionary => "spa-cll-link-dictionary",
        CllLinkKind::Rafsi => "spa-cll-link-rafsi",
        CllLinkKind::Parse => "spa-cll-link-parse",
        CllLinkKind::Asset => "spa-cll-link-asset",
        CllLinkKind::External => "spa-cll-link-external",
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn cll_table_row_parse_class(row: &[CllTableCell]) -> String {
    let Some(group) = cll_table_row_parse_group(row) else {
        return String::new();
    };
    let mut classes = vec!["cll-parse-group-row"];
    if group.row_count > 1 {
        classes.push("cll-parse-group-multi");
    }
    if group.row_index == 0 {
        classes.push("cll-parse-group-start");
    }
    if group.row_index + 1 == group.row_count {
        classes.push("cll-parse-group-end");
    }
    if group.row_index > 0 {
        classes.push("cll-parse-group-continuation");
    }
    classes.join(" ")
}

#[requires(true)]
#[ensures(true)]
pub(super) fn cll_table_row_parse_group_id(row: &[CllTableCell]) -> Option<String> {
    cll_table_row_parse_group(row).map(|group| group.group_id.clone())
}

#[requires(true)]
#[ensures(true)]
pub(super) fn cll_table_row_parse_group(
    row: &[CllTableCell],
) -> Option<&jbotci_cll::CllTableParseGroup> {
    row.first().and_then(|cell| cell.parse_group.as_ref())
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn cll_table_cell_parse_link_class(cell: &CllTableCell) -> String {
    let mut class_name =
        "cll-parse-example cll-parse-snippet spa-cll-link spa-cll-link-parse".to_owned();
    if cell
        .parse_group
        .as_ref()
        .is_some_and(|group| group.row_count > 1)
    {
        class_name.push_str(" cll-parse-group-link");
    }
    class_name
}

#[requires(true)]
#[ensures(true)]
pub(super) fn cll_parse_href(base_path: &str, href: &str) -> String {
    if let Some(query) = href.strip_prefix("../gentufa") {
        format!("{}/gentufa{query}", base_path.trim_end_matches('/'))
    } else {
        href.to_owned()
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn cll_ebnf_href(base_path: &str, href: &str) -> String {
    let prefix = base_path.trim_end_matches('/');
    if let Some(target) = href.strip_prefix("../vlacku/") {
        format!("{prefix}/vlacku/{target}")
    } else if let Some(query) = href.strip_prefix("../vlacku?") {
        format!("{prefix}/vlacku?{query}")
    } else if let Some(section) = href.strip_prefix("section/") {
        format!("{prefix}/cukta/section/{section}")
    } else {
        href.to_owned()
    }
}

/// The href of a link in the text of the book.
///
/// The page data holds the place in the book that a section or example link
/// names. If it holds none, the link stays a fragment of its target, as
/// `cll_link_href` writes a target that the book does not have. The invariant
/// of `CuktaPageData` rules that out for a page.
#[requires(base_path.is_empty() || base_path.starts_with('/'))]
#[ensures(kind == CllLinkKind::External -> ret == target)]
pub(super) fn cll_spa_inline_href(
    base_path: &str,
    kind: CllLinkKind,
    target: &str,
    references: &CllPageReferences,
) -> String {
    let prefix = base_path.trim_end_matches('/');
    match kind {
        CllLinkKind::Dictionary => format!("{prefix}/vlacku/{target}"),
        CllLinkKind::Rafsi => vlacku_web_url(
            base_path,
            &VlackuWebState {
                min_votes: Default::default(),
                mode: VlackuWebMode::Rafsi,
                query: target.to_owned(),
                count: VLACKU_WEB_DEFAULT_COUNT,
                word_types: Vec::new(),
            },
        ),
        CllLinkKind::Parse => gentufa_web_url(
            base_path,
            &GentufaWebState {
                text: target.to_owned(),
                dialect: None,
                view_mode: GentufaWebViewMode::Blocks,
                output: GentufaTextOutput::Groups,
                show_elided: false,
                show_glosses: false,
                show_compounds: true,
            },
        ),
        CllLinkKind::Asset => cll_asset_href(base_path, target),
        CllLinkKind::Section | CllLinkKind::Example => {
            match references.internal_hrefs().get(target) {
                Some(relative) => match relative.strip_prefix("section/") {
                    Some(section) => format!("{prefix}/cukta/section/{section}"),
                    None => relative.clone(),
                },
                None => format!("#{target}"),
            }
        }
        CllLinkKind::External => target.to_owned(),
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(super) fn cukta_anchor_from_href(href: &str) -> Option<String> {
    href.split_once('#')
        .map(|(_, anchor)| anchor)
        .filter(|anchor| !anchor.is_empty())
        .map(str::to_owned)
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn cukta_anchor_in_pane(
    pane: &web_sys::HtmlElement,
    anchor: &str,
) -> Option<web_sys::Element> {
    let target = pane.owner_document()?.get_element_by_id(anchor)?;
    pane.contains(Some(&target)).then_some(target)
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn save_cukta_toc_scroll() {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Ok(Some(element)) = document.query_selector("[data-cukta-toc-scroll='1']") else {
        return;
    };
    if let Some(element) = element.dyn_ref::<web_sys::HtmlElement>() {
        session_storage_set(
            "jbotci.cukta.toc.scroll.v1",
            &element.scroll_top().to_string(),
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn save_cukta_toc_scroll() {}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn restore_cukta_toc_scroll() {
    let Some(raw) = session_storage_get("jbotci.cukta.toc.scroll.v1") else {
        return;
    };
    let Ok(scroll_top) = raw.parse::<i32>() else {
        return;
    };
    super::browser_dom::spawn_after_timeout(30, move || {
        let Some(document) = web_sys::window().and_then(|window| window.document()) else {
            return;
        };
        let Ok(Some(element)) = document.query_selector("[data-cukta-toc-scroll='1']") else {
            return;
        };
        if let Some(element) = element.dyn_ref::<web_sys::HtmlElement>() {
            element.set_scroll_top(scroll_top);
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn restore_cukta_toc_scroll() {}

/// How a known CLL picture is drawn.
///
/// The CLL ships its chapter art as pure black ink on a transparent background:
/// every visible pixel is `(0, 0, 0)`, and only alpha varies. A night theme can
/// recolor such ink without touching its anti-aliasing. Other media, such as the
/// book's logo, are full-color pictures that must be shown unchanged. The test
/// `known_cll_media_art_matches_the_shipped_pixels` decodes every asset and
/// holds this classification to the pixels.
#[invariant(true)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CllMediaArt {
    Ink,
    Picture,
}

/// A media file that the app ships, with its bundled URL and its kind of art.
#[invariant(!href.is_empty())]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CllKnownMedia {
    pub(super) href: String,
    pub(super) art: CllMediaArt,
}

/// The file name that a CLL `imagedata` reference names, without its directory.
#[requires(true)]
#[ensures(ret.len() <= src.len())]
pub(super) fn cll_media_file_name(src: &str) -> &str {
    src.trim_start_matches("assets/media/")
        .trim_start_matches("media/")
        .trim_start_matches("assets/cll/media/")
        .trim_start_matches("cll/media/")
}

#[requires(true)]
#[ensures(true)]
pub(super) fn cll_asset_href(base_path: &str, src: &str) -> String {
    if let Some(media) = cll_known_media(cll_media_file_name(src)) {
        return media.href.clone();
    }
    format!(
        "{}/assets/cll/{}",
        base_path.trim_end_matches('/'),
        src.trim_start_matches("assets/")
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|media| !media.href.is_empty()))]
pub(super) fn cll_known_media(file_name: &str) -> Option<CllKnownMedia> {
    let (asset, art) = match file_name {
        "chapter-2-diagram.svg.png" => (CLL_MEDIA_CHAPTER_2_DIAGRAM, CllMediaArt::Ink),
        "chapter-about.png" => (CLL_MEDIA_CHAPTER_ABOUT, CllMediaArt::Ink),
        "chapter-abstractions.png" => (CLL_MEDIA_CHAPTER_ABSTRACTIONS, CllMediaArt::Ink),
        "chapter-anaphoric-cmavo.png" => (CLL_MEDIA_CHAPTER_ANAPHORIC_CMAVO, CllMediaArt::Ink),
        "chapter-attitudinals.png" => (CLL_MEDIA_CHAPTER_ATTITUDINALS, CllMediaArt::Ink),
        "chapter-catalogue.png" => (CLL_MEDIA_CHAPTER_CATALOGUE, CllMediaArt::Ink),
        "chapter-connectives.png" => (CLL_MEDIA_CHAPTER_CONNECTIVES, CllMediaArt::Ink),
        "chapter-grammars.png" => (CLL_MEDIA_CHAPTER_GRAMMARS, CllMediaArt::Ink),
        "chapter-letterals.png" => (CLL_MEDIA_CHAPTER_LETTERALS, CllMediaArt::Ink),
        "chapter-lujvo.png" => (CLL_MEDIA_CHAPTER_LUJVO, CllMediaArt::Ink),
        "chapter-mekso.png" => (CLL_MEDIA_CHAPTER_MEKSO, CllMediaArt::Ink),
        "chapter-morphology.png" => (CLL_MEDIA_CHAPTER_MORPHOLOGY, CllMediaArt::Ink),
        "chapter-negation.png" => (CLL_MEDIA_CHAPTER_NEGATION, CllMediaArt::Ink),
        "chapter-phonology.png" => (CLL_MEDIA_CHAPTER_PHONOLOGY, CllMediaArt::Ink),
        "chapter-quantifiers.png" => (CLL_MEDIA_CHAPTER_QUANTIFIERS, CllMediaArt::Ink),
        "chapter-relative-clauses.png" => (CLL_MEDIA_CHAPTER_RELATIVE_CLAUSES, CllMediaArt::Ink),
        "chapter-selbri.png" => (CLL_MEDIA_CHAPTER_SELBRI, CllMediaArt::Ink),
        "chapter-structure.png" => (CLL_MEDIA_CHAPTER_STRUCTURE, CllMediaArt::Ink),
        "chapter-sumti.png" => (CLL_MEDIA_CHAPTER_SUMTI, CllMediaArt::Ink),
        "chapter-sumti-tcita.png" => (CLL_MEDIA_CHAPTER_SUMTI_TCITA, CllMediaArt::Ink),
        "chapter-tenses.png" => (CLL_MEDIA_CHAPTER_TENSES, CllMediaArt::Ink),
        "chapter-tour.png" => (CLL_MEDIA_CHAPTER_TOUR, CllMediaArt::Ink),
        "logo.png" => (CLL_MEDIA_LOGO, CllMediaArt::Picture),
        _ => return None,
    };
    Some(new!(CllKnownMedia {
        href: format!("{asset}"),
        art: art,
    }))
}

#[requires(true)]
#[ensures(true)]
pub(super) fn cukta_search_draft_for_page(
    draft_state: &CuktaWebState,
    committed_search: &CuktaWebSearchState,
) -> CuktaWebSearchState {
    if let CuktaWebView::Search(search) = &draft_state.view {
        search.clone()
    } else {
        committed_search.clone()
    }
}

#[requires(true)]
#[ensures(ret.len() == 2)]
pub(super) fn cukta_draft_mode_options(selected: CuktaWebMode) -> Vec<CuktaModeOption> {
    vec![
        CuktaModeOption {
            value: "smuni".to_owned(),
            label: "meaning".to_owned(),
            selected: selected == CuktaWebMode::Meaning,
            disabled: false,
        },
        CuktaModeOption {
            value: "valsi".to_owned(),
            label: "word".to_owned(),
            selected: selected == CuktaWebMode::Word,
            disabled: false,
        },
    ]
}

#[requires(true)]
#[ensures(ret.len() == 3)]
pub(super) fn cukta_draft_target_options(
    selected_targets: &[CuktaSearchTarget],
) -> Vec<CuktaTargetOption> {
    [
        (CuktaSearchTarget::Section, "Sections"),
        (CuktaSearchTarget::Paragraph, "Paragraphs"),
        (CuktaSearchTarget::Example, "Examples"),
    ]
    .iter()
    .map(|(target, label)| CuktaTargetOption {
        value: target.as_str().to_owned(),
        label: (*label).to_owned(),
        selected: selected_targets.iter().any(|selected| selected == target),
    })
    .collect()
}

#[requires(true)]
#[ensures(ret.query == query)]
#[ensures(ret.count == CUKTA_WEB_DEFAULT_COUNT)]
pub(super) fn cukta_search_state_with_query(
    state: &CuktaWebSearchState,
    query: &str,
) -> CuktaWebSearchState {
    CuktaWebSearchState {
        mode: state.mode,
        query: query.to_owned(),
        count: CUKTA_WEB_DEFAULT_COUNT,
        targets: state.targets.clone(),
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn set_cukta_state_immediate(
    mut draft_state: Signal<CuktaWebState>,
    mut committed_state: Signal<CuktaWebState>,
    state: CuktaWebState,
) {
    clear_cukta_search_timer();
    draft_state.set(state.clone());
    committed_state.set(state);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// True when every visible pixel of a PNG is pure black, so that only alpha
    /// carries the drawing. That is the exact property `CllMediaArt::Ink` needs.
    ///
    /// Samples keep their full bit depth: a 16-bit sample counts as black only
    /// when both of its bytes are zero, so a value such as `0x0001` is not
    /// rounded down to black.
    #[requires(true)]
    #[ensures(true)]
    fn png_is_pure_black_ink(bytes: &[u8]) -> bool {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND);
        let mut reader = decoder.read_info().expect("CLL media is a readable PNG");
        let mut buffer = vec![0; reader.output_buffer_size().expect("bounded PNG size")];
        let frame = reader.next_frame(&mut buffer).expect("CLL media decodes");
        let pixels = &buffer[..frame.buffer_size()];
        let channels = match frame.color_type {
            png::ColorType::Rgba => 4,
            png::ColorType::GrayscaleAlpha => 2,
            // Without an alpha channel, the background is opaque, so the
            // picture cannot be recolored as ink.
            png::ColorType::Rgb | png::ColorType::Grayscale | png::ColorType::Indexed => {
                return false;
            }
        };
        let sample_bytes = match frame.bit_depth {
            png::BitDepth::Sixteen => 2,
            _ => 1,
        };
        pixels.chunks_exact(channels * sample_bytes).all(|pixel| {
            let (color, alpha) = pixel.split_at((channels - 1) * sample_bytes);
            alpha.iter().all(|byte| *byte == 0) || color.iter().all(|byte| *byte == 0)
        })
    }

    /// Encodes one-pixel 16-bit PNG fixtures for the ink classifier.
    #[requires(!samples.is_empty())]
    #[ensures(!ret.is_empty())]
    fn sixteen_bit_png(color_type: png::ColorType, samples: &[u16]) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
            encoder.set_color(color_type);
            encoder.set_depth(png::BitDepth::Sixteen);
            let mut writer = encoder.write_header().expect("PNG header");
            let data: Vec<u8> = samples
                .iter()
                .flat_map(|sample| sample.to_be_bytes())
                .collect();
            writer.write_image_data(&data).expect("PNG data");
        }
        bytes
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ink_classifier_keeps_the_low_byte_of_sixteen_bit_samples() {
        let rgba = png::ColorType::Rgba;
        let gray_alpha = png::ColorType::GrayscaleAlpha;
        assert!(png_is_pure_black_ink(&sixteen_bit_png(
            rgba,
            &[0, 0, 0, 0xffff]
        )));
        assert!(png_is_pure_black_ink(&sixteen_bit_png(
            gray_alpha,
            &[0, 0x8000]
        )));
        // A fully transparent pixel carries no ink, whatever its color.
        assert!(png_is_pure_black_ink(&sixteen_bit_png(
            rgba,
            &[0xffff, 0, 0, 0]
        )));
        assert!(!png_is_pure_black_ink(&sixteen_bit_png(
            rgba,
            &[0x0001, 0, 0, 0xffff]
        )));
        assert!(!png_is_pure_black_ink(&sixteen_bit_png(
            gray_alpha,
            &[0x0001, 0xffff]
        )));
        // Alpha with only its low byte set is still visible.
        assert!(!png_is_pure_black_ink(&sixteen_bit_png(
            rgba,
            &[0x0100, 0, 0, 0x0001]
        )));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn known_cll_media_art_matches_the_shipped_pixels() {
        let media_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/cll/media");
        let mut checked = 0;
        for entry in std::fs::read_dir(&media_dir).expect("CLL media directory") {
            let path = entry.expect("media entry").path();
            let file_name = path
                .file_name()
                .and_then(|name| name.to_str())
                .expect("UTF-8 media name");
            let media = cll_known_media(file_name).unwrap_or_else(|| {
                panic!("{file_name} ships with the app but has no entry in cll_known_media")
            });
            let ink = png_is_pure_black_ink(&std::fs::read(&path).expect("media bytes"));
            assert_eq!(
                media.art == CllMediaArt::Ink,
                ink,
                "{file_name}: classified as {:?}, but its pixels say ink = {ink}",
                media.art
            );
            checked += 1;
        }
        assert!(checked > 0, "no CLL media found in {}", media_dir.display());
    }

    #[requires(!label.is_empty())]
    #[ensures(ret.label == label)]
    fn toc_node(label: &str, number: Option<&str>, children: Vec<CuktaTocNode>) -> CuktaTocNode {
        CuktaTocNode {
            node_id: label.to_owned(),
            number_label: number.map(str::to_owned),
            label: label.to_owned(),
            href: String::new(),
            active: false,
            section_id: None,
            current: false,
            children,
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn toc_filter_reaches_subsections_below_their_section() {
        // Chapter 21 -> 21.2 -> 21.2.3: neither ancestor's label matches, so
        // only a search of the whole subtree keeps the path visible.
        let chapter = toc_node(
            "Formal grammars",
            Some("21"),
            vec![toc_node(
                "PEG word-form grammar",
                Some("21.2"),
                vec![toc_node("cmevla", Some("21.2.3"), Vec::new())],
            )],
        );
        assert!(toc_subtree_matches(&chapter, "cmevla"));
        assert!(toc_subtree_matches(&chapter, "21.2.3"));
        assert!(toc_subtree_matches(&chapter.children[0], "cmevla"));
        assert!(!toc_subtree_matches(&chapter, "gismu"));
    }
}

/// What every CLL view builder needs: the examples and the link hrefs that
/// the page takes from the book, the scroll intent that links set, the base
/// path, the page orthography and the language scope that the enclosing
/// elements give. The browser page has no book of its own (#1491).
#[invariant(true)]
#[derive(Clone, Copy)]
pub(super) struct CllViewContext<'a> {
    pub(super) references: &'a CllPageReferences,
    pub(super) pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
    pub(super) base_path: &'a str,
    pub(super) orthography: GentufaOrthography,
    /// The language scope of the enclosing elements, such as a table cell
    /// marked `jbo`. It decides for text that has no language of its own.
    pub(super) language: CllLanguageScope,
}

impl CllViewContext<'_> {
    /// The context inside an element whose own language is `language`, by
    /// the shared rule of `CllLanguageScope::within`.
    #[requires(true)]
    #[ensures(ret.language == self.language.within(language))]
    pub(super) fn within_language(self, language: Option<&CllLanguage>) -> Self {
        Self {
            language: self.language.within(language),
            ..self
        }
    }
}

/// The main column of the cukta page as one page view: a section, the
/// index, the search results or an error. The table of contents and the
/// search controls are not searched.
#[requires(true)]
#[ensures(true)]
pub(super) fn cukta_main_view(
    page: &CuktaPageData,
    cukta_draft_state: Signal<CuktaWebState>,
    cukta_committed_state: Signal<CuktaWebState>,
    pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
    base_path: &str,
    orthography: GentufaOrthography,
    load_more: LoadMore,
    report: Option<super::problem_report::ProblemReport>,
) -> PageFindView {
    let context = CllViewContext {
        references: &page.references,
        pending_cukta_scroll,
        base_path,
        orthography,
        language: CllLanguageScope::OUTSIDE,
    };
    let content = match &page.page_kind {
        CuktaPageKind::Section {
            section_heading,
            section_parse_href,
            previous_section,
            next_section,
            chapter_prelude_blocks,
            blocks,
            ..
        } => cukta_section_view(
            context,
            section_heading,
            section_parse_href.as_deref(),
            previous_section.as_ref(),
            next_section.as_ref(),
            chapter_prelude_blocks,
            blocks,
        ),
        CuktaPageKind::Index { entries } => cukta_index_view(context, entries),
        CuktaPageKind::Search {
            state,
            results,
            message,
            has_more,
            ..
        } => {
            // The view keeps only the committed search. The form reads the
            // live draft in its own scope, so the view never holds a draft.
            cukta_search_view(
                context,
                cukta_draft_state,
                cukta_committed_state,
                state.clone(),
                results,
                message.as_deref(),
                *has_more,
                load_more,
                report,
            )
        }
        CuktaPageKind::MissingSection => {
            let start_href = jbotci_web_core::cukta_web_url(base_path, &CuktaWebState::default());
            page_find_wrap(
                page_find_seq(vec![
                    page_find_wrap(page_find_text("CLL section not found."), |children| {
                        rsx! { p { {children} } }
                    }),
                    page_find_wrap(
                        cukta_route_link_view(
                            context,
                            Some("spa-cll-link spa-cll-link-section".to_owned()),
                            &start_href,
                            page_find_text("Start of the book"),
                        ),
                        |children| {
                            rsx! { p { {children} } }
                        },
                    ),
                ]),
                |children| {
                    rsx! { div { class: "spa-error", {children} } }
                },
            )
        }
        CuktaPageKind::Loading { message } => page_find_wrap(
            page_find_text(message.as_str()),
            |children| rsx! { div { class: "spa-error", {children} } },
        ),
        CuktaPageKind::Error { message } => page_find_wrap(
            super::problem_report::problem_report_notice(page_find_text(message.as_str()), report),
            |children| rsx! { div { class: "spa-error", {children} } },
        ),
    };
    freeze_page_find_view(content)
}

/// A link to a cukta route that records where the page must scroll, or a
/// plain link when `href` is not an app route.
#[requires(true)]
#[ensures(true)]
fn cukta_route_link_view(
    context: CllViewContext<'_>,
    class_name: Option<String>,
    href: &str,
    child: PageFindNode,
) -> PageFindNode {
    let pending_cukta_scroll = context.pending_cukta_scroll;
    match jbotci_route_from_href(context.base_path, href) {
        Some(route) => {
            let pending_scroll = cukta_pending_scroll_for_route_link(context.base_path, &route);
            page_find_wrap(child, move |children| {
                let pending_scroll = pending_scroll.clone();
                let click_route = route.clone();
                let onclick = move |_| {
                    push_route_with_cukta_scroll_intent(
                        pending_cukta_scroll,
                        Some(pending_scroll.clone()),
                        click_route.clone(),
                    );
                };
                match &class_name {
                    Some(class_name) => rsx! {
                        Link {
                            class: "{class_name}",
                            to: route.clone(),
                            onclick_only: true,
                            onclick,
                            {children}
                        }
                    },
                    None => rsx! {
                        Link { to: route.clone(), onclick_only: true, onclick, {children} }
                    },
                }
            })
        }
        None => {
            let href = href.to_owned();
            page_find_wrap(child, move |children| match &class_name {
                Some(class_name) => {
                    rsx! { a { class: "{class_name}", href: "{href}", {children} } }
                }
                None => rsx! { a { href: "{href}", {children} } },
            })
        }
    }
}

/// The "Parse" link of a section, an example or a table cell. Page find
/// has never searched it.
#[requires(!class_name.is_empty())]
#[ensures(true)]
fn cll_parse_link_view(class_name: String, href: &str, base_path: &str) -> PageFindNode {
    let href = href.to_owned();
    let base_path = base_path.to_owned();
    page_find_excluded(PageFindExclusion::Control, move || {
        render_cll_parse_link(&class_name, &href, &base_path)
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn cukta_section_view(
    context: CllViewContext<'_>,
    heading: &jbotci_web_core::CuktaSectionHeading,
    parse_href: Option<&str>,
    previous: Option<&jbotci_web_core::CuktaSectionLink>,
    next: Option<&jbotci_web_core::CuktaSectionLink>,
    prelude_blocks: &[CllBlock],
    blocks: &[CllBlock],
) -> PageFindNode {
    // The number and the title are one run, so Find matches across them,
    // and the title keeps its cited forms in the reader's orthography.
    let mut heading_inlines = Vec::with_capacity(2);
    if let Some(number) = heading.number {
        heading_inlines.push(page_find_text(format!("{number}. ")));
    }
    heading_inlines.extend(cll_inline_children(
        context,
        &heading.title_inlines,
        context.language,
    ));
    let mut heading_children = vec![page_find_wrap(
        page_find_run(heading_inlines),
        |children| rsx! { h1 { {children} } },
    )];
    if let Some(parse_href) = parse_href {
        heading_children.push(cll_parse_link_view(
            "cll-parse-example cll-parse-section spa-cll-link spa-cll-link-parse".to_owned(),
            parse_href,
            context.base_path,
        ));
    }
    let mut children = vec![page_find_wrap(
        page_find_seq(heading_children),
        |children| {
            rsx! { div { class: "cll-section-heading", {children} } }
        },
    )];
    if !prelude_blocks.is_empty() {
        children.push(page_find_wrap(
            cll_blocks_view(context, prelude_blocks),
            |children| {
                rsx! { div { class: "cll-chapter-prelude", {children} } }
            },
        ));
    }
    children.push(cll_blocks_view(context, blocks));
    if previous.is_some() || next.is_some() {
        let links = [(previous, "prev"), (next, "next")]
            .into_iter()
            .filter_map(|(section, direction)| {
                let section = section?;
                let label = page_find_wrap(page_find_text(section.label.as_str()), |children| {
                    rsx! { span { class: "cll-section-pager-link-label", {children} } }
                });
                Some(cukta_route_link_view(
                    context,
                    Some(format!(
                        "cll-section-pager-link cll-section-pager-link-{direction}"
                    )),
                    &section.href,
                    label,
                ))
            })
            .collect();
        children.push(page_find_wrap(page_find_seq(links), |children| {
            rsx! { nav { class: "cll-section-pager", {children} } }
        }));
    }
    page_find_wrap(page_find_seq(children), |children| {
        rsx! { article { class: "cll-section-content", {children} } }
    })
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|route| matches!(
    &route.web_route, WebRoute::Cukta(CuktaWebState { view: CuktaWebView::Index }),
)))]
#[ensures(ret.as_ref().is_none_or(|route| route.hash.as_deref() == href.strip_prefix('#')))]
fn cukta_index_anchor_route(href: &str) -> Option<JbotciRoute> {
    let id = href.strip_prefix('#')?;
    if id.is_empty() || id.starts_with('#') {
        return None;
    }
    Some(new!(JbotciRoute {
        web_route: WebRoute::Cukta(CuktaWebState {
            view: CuktaWebView::Index
        }),
        gentufa_text_explicit: false,
        hash: Some(id.to_owned()),
    }))
}

#[requires(true)]
#[ensures(true)]
fn cukta_index_view(
    context: CllViewContext<'_>,
    entries: &[jbotci_web_core::CuktaIndexEntry],
) -> PageFindNode {
    let entry_views = entries
        .iter()
        .map(|entry| {
            let target = match entry.target.as_data() {
                data!(jbotci_web_core::CuktaIndexTarget::References { references }) => {
                    page_find_seq(
                        references
                            .iter()
                            .map(|reference| {
                                cukta_route_link_view(
                                    context,
                                    None,
                                    &reference.href,
                                    page_find_text(reference.label.as_str()),
                                )
                            })
                            .collect(),
                    )
                }
                data!(jbotci_web_core::CuktaIndexTarget::See { path, href }) => {
                    let terms = cukta_index_path_view(context, path);
                    let terms = match href {
                        Some(href) => {
                            let href = href.clone();
                            #[cfg(target_arch = "wasm32")]
                            let action = cukta_index_anchor_route(&href)
                                .map(|route| cukta_pending_scroll_for_route_link(context.base_path, &route));
                            #[cfg(target_arch = "wasm32")]
                            let pending = context.pending_cukta_scroll;
                            page_find_wrap(terms, move |children| {
                                #[cfg(not(target_arch = "wasm32"))]
                                return rsx! {
                                    a { class: "cll-index-see-target", href: "{href}", {children} }
                                };
                                #[cfg(target_arch = "wasm32")]
                                {
                                    let action = action.clone();
                                    rsx! {
                                        a {
                                            class: "cll-index-see-target",
                                            href: "{href}",
                                            onclick: move |event: MouseEvent| {
                                                if event.modifiers().is_empty()
                                                    && event.trigger_button() == Some(dioxus::html::input_data::MouseButton::Primary)
                                                    && let Some(scroll) = &action
                                                {
                                                    event.prevent_default();
                                                    push_route_with_cukta_scroll_intent(
                                                        pending, Some(scroll.clone()), scroll.destination.clone(),
                                                    );
                                                }
                                            },
                                            {children}
                                        }
                                    }
                                }
                            })
                        }
                        None => page_find_wrap(terms, |children| rsx! { span { {children} } }),
                    };
                    page_find_seq(vec![
                        page_find_wrap(page_find_text("see "), |children| rsx! { span { {children} } }),
                        terms,
                    ])
                }
            };
            let anchor_id = entry.anchor_id.clone();
            page_find_wrap(
                page_find_seq(vec![
                    page_find_wrap(cukta_index_path_view(context, &entry.path), |children| {
                        rsx! { span { class: "cll-index-key", {children} } }
                    }),
                    page_find_wrap(target, |children| {
                        rsx! { span { class: "cll-index-refs", {children} } }
                    }),
                ]),
                move |children| rsx! { div { id: anchor_id.clone(), class: "cll-index-entry", {children} } },
            )
        })
        .collect();
    page_find_wrap(
        page_find_seq(vec![
            page_find_wrap(
                page_find_text("Index"),
                |children| rsx! { h1 { {children} } },
            ),
            page_find_wrap(page_find_seq(entry_views), |children| {
                rsx! { div { class: "cll-index-list", {children} } }
            }),
        ]),
        |children| rsx! { section { class: "cll-index-view", {children} } },
    )
}

/// The terms of an index path, each with its own language, joined by `; `.
#[requires(true)]
#[ensures(true)]
fn cukta_index_path_view(context: CllViewContext<'_>, path: &CllIndexPath) -> PageFindNode {
    let mut children = Vec::new();
    for (position, term) in path.terms.iter().enumerate() {
        if position > 0 {
            children.push(page_find_text("; "));
        }
        // A term is Lojban only by its own language.
        let scope = CllLanguageScope::OUTSIDE.within(term.language.as_ref());
        let view = cll_inlines_view(context, &term.inlines, scope);
        children.push(match &term.language {
            Some(language) => {
                let language = language.as_str().to_owned();
                page_find_wrap(view, move |children| {
                    rsx! { span { lang: "{language}", {children} } }
                })
            }
            None => view,
        });
    }
    page_find_run(children)
}

#[requires(true)]
#[ensures(true)]
fn cukta_search_view(
    context: CllViewContext<'_>,
    cukta_draft_state: Signal<CuktaWebState>,
    cukta_committed_state: Signal<CuktaWebState>,
    committed: CuktaWebSearchState,
    results: &[CuktaSearchResultCard],
    message: Option<&str>,
    has_more: bool,
    load_more: LoadMore,
    report: Option<super::problem_report::ProblemReport>,
) -> PageFindNode {
    let committed_for_controls = committed.clone();
    let mut children = vec![page_find_excluded(PageFindExclusion::Control, move || {
        rsx! {
            CuktaSearchControls {
                cukta_draft_state,
                cukta_committed_state,
                committed: committed_for_controls.clone(),
            }
        }
    })];
    if let Some(message) = message {
        let notice = semantic_search_message_view("dictionary-empty cll-search-message", message);
        children.push(super::problem_report::problem_report_notice(
            notice,
            report.clone(),
        ));
    }
    children.push(page_find_wrap(
        page_find_seq(
            results
                .iter()
                .map(|card| cukta_search_card_view(context, card))
                .collect(),
        ),
        |children| rsx! { div { class: "cll-search-results", {children} } },
    ));
    load_more.append(&mut children, has_more);
    page_find_wrap(page_find_seq(children), |children| {
        rsx! { section { class: "cll-search-view dictionary-page", {children} } }
    })
}

/// A rule-status note: the label is chrome, the body is searched.
///
/// Section rendering and search-result rendering both go through here, and
/// the classes and the label separator come from `jbotci_cll`, so the
/// reader cannot drift from the HTML that the CLI and the MCP tool emit.
/// The separator is a real text node: without it, the DOM text that a
/// reader copies would run the label into the first word of the note.
#[requires(!classes.is_empty())]
#[ensures(true)]
fn cll_status_note_view(
    anchor_id: Option<String>,
    classes: &'static str,
    body: PageFindNode,
) -> PageFindNode {
    page_find_wrap(
        page_find_seq(vec![
            page_find_excluded(PageFindExclusion::Chrome, || {
                rsx! {
                    span { class: "cll-status-note-label", {jbotci_cll::CLL_STATUS_NOTE_LABEL} }
                    {jbotci_cll::CLL_STATUS_NOTE_LABEL_SEPARATOR}
                }
            }),
            body,
        ]),
        move |children| {
            rsx! {
                aside { id: anchor_id.clone(), class: "{classes}", {children} }
            }
        },
    )
}

#[requires(true)]
#[ensures(true)]
fn cukta_search_card_view(
    context: CllViewContext<'_>,
    card: &CuktaSearchResultCard,
) -> PageFindNode {
    let title = cukta_route_link_view(
        context,
        None,
        &card.href,
        page_find_text(format!("{}. {}", card.rank, card.label)),
    );
    let mut head = vec![page_find_wrap(
        page_find_seq(vec![
            page_find_wrap(page_find_text(cukta_search_card_meta(card)), |children| {
                rsx! { p { class: "cll-search-result-meta", {children} } }
            }),
            page_find_wrap(title, |children| {
                rsx! { h2 { class: "cll-search-result-title", {children} } }
            }),
        ]),
        |children| rsx! { div { {children} } },
    )];
    if let Some(similarity) = &card.similarity_label {
        head.push(page_find_wrap(page_find_text(similarity.as_str()), |children| {
            rsx! { span { class: "dictionary-meta-segment dictionary-meta-tooltip", {children} } }
        }));
    }
    let preview = if card.is_status_note() {
        // A rule-status hit is set off exactly as it is when its own
        // section is read, so the designation survives the search path.
        cll_status_note_view(
            None,
            jbotci_cll::CLL_STATUS_NOTE_PREVIEW_CLASSES,
            page_find_text(card.preview.as_str()),
        )
    } else {
        page_find_wrap(page_find_text(card.preview.as_str()), |children| {
            rsx! { p { class: "cll-search-preview", {children} } }
        })
    };
    page_find_wrap(
        page_find_seq(vec![
            page_find_wrap(page_find_seq(head), |children| {
                rsx! { header { class: "cll-search-result-head result-header", {children} } }
            }),
            preview,
        ]),
        |children| rsx! { article { class: "cll-search-result-card result-card", {children} } },
    )
}

#[requires(true)]
#[ensures(true)]
fn cll_blocks_view(context: CllViewContext<'_>, blocks: &[CllBlock]) -> PageFindNode {
    page_find_seq(
        blocks
            .iter()
            .map(|block| cll_block_view(context, block))
            .collect(),
    )
}

/// Wrap `child` in an element with an optional anchor ID and a class.
#[requires(true)]
#[ensures(true)]
fn cll_anchored_view(
    child: PageFindNode,
    id: Option<String>,
    draw: impl Fn(Option<String>, Element) -> Element + 'static,
) -> PageFindNode {
    page_find_wrap(child, move |children| draw(id.clone(), children))
}

/// Wrap an anchored table in a horizontally scrollable block so wide tables
/// stay inside the reader column without clipping.
#[requires(true)]
#[ensures(true)]
fn cll_table_scroll_view(
    child: PageFindNode,
    id: Option<String>,
    draw: impl Fn(Option<String>, Element) -> Element + 'static,
) -> PageFindNode {
    page_find_wrap(cll_anchored_view(child, id, draw), |children| {
        rsx! { div { class: "cll-table-scroll", {children} } }
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn cll_block_view(context: CllViewContext<'_>, block: &CllBlock) -> PageFindNode {
    match block {
        CllBlock::Paragraph {
            anchor_id,
            role,
            language,
            inlines,
            text,
        } => {
            let scope = context.language.within(language.as_ref());
            let content = if inlines.is_empty() {
                page_find_text(scope.display_text(context.orthography, text))
            } else {
                cll_inlines_view(context, inlines, scope)
            };
            if role
                .as_ref()
                .is_some_and(jbotci_cll::CllParagraphRole::is_status_note)
            {
                // The edition's rule-status notes are annotations about the
                // standing of a rule rather than exposition, so they are set
                // off as a labelled aside instead of running as ordinary prose.
                return cll_status_note_view(
                    anchor_id.clone(),
                    jbotci_cll::CLL_STATUS_NOTE_BLOCK_CLASSES,
                    content,
                );
            }
            let class_name = role
                .as_ref()
                .and_then(jbotci_cll::CllParagraphRole::presentation_name)
                .map(|name| format!("cll-para cll-para-{name}"))
                .unwrap_or_else(|| "cll-para".to_owned());
            let language = language
                .as_ref()
                .map(|language| language.as_str().to_owned());
            cll_anchored_view(content, anchor_id.clone(), move |id, children| {
                let language = language.clone();
                rsx! { p { id: id.clone(), class: "{class_name}", lang: language, {children} } }
            })
        }
        CllBlock::List { ordered, items } => {
            let ordered = *ordered;
            let items = items
                .iter()
                .map(|item| {
                    page_find_wrap(cll_blocks_view(context, item), |children| {
                        rsx! { li { {children} } }
                    })
                })
                .collect();
            page_find_wrap(page_find_seq(items), move |children| {
                if ordered {
                    rsx! { ol { class: "cll-list", {children} } }
                } else {
                    rsx! { ul { class: "cll-list", {children} } }
                }
            })
        }
        CllBlock::Example { example_id } => {
            let Some(example) = context.references.examples().get(example_id) else {
                return page_find_empty();
            };
            let mut head = vec![page_find_wrap(
                page_find_text(example.label.as_str()),
                |children| {
                    rsx! { span { class: "cll-example-title", {children} } }
                },
            )];
            if let Some(parse_href) = &example.parse_href {
                head.push(cll_parse_link_view(
                    "cll-parse-example spa-cll-link spa-cll-link-parse".to_owned(),
                    parse_href,
                    context.base_path,
                ));
            }
            let body = if example.blocks.is_empty() {
                let lines = example
                    .lines
                    .iter()
                    .map(|line| {
                        let kind = line.kind.as_str();
                        let text = line.display_text_in(context.orthography);
                        page_find_wrap(page_find_text(text), move |children| {
                            rsx! { p { class: "cll-ig-line cll-ig-{kind}", {children} } }
                        })
                    })
                    .collect();
                page_find_wrap(page_find_seq(lines), |children| {
                    rsx! { div { class: "cll-interlinear", {children} } }
                })
            } else {
                cll_blocks_view(context, &example.blocks)
            };
            let anchor_id = example.anchor_id.clone();
            page_find_wrap(
                page_find_seq(vec![
                    page_find_wrap(page_find_seq(head), |children| {
                        rsx! { figcaption { class: "cll-example-head", {children} } }
                    }),
                    body,
                ]),
                move |children| rsx! { figure { id: "{anchor_id}", class: "cll-example", {children} } },
            )
        }
        CllBlock::Table {
            id,
            caption,
            header_rows,
            body_rows,
            classes,
        } => {
            let table_class = cll_table_class(classes);
            let mut children = Vec::new();
            if let Some(caption) = caption {
                children.push(page_find_wrap(
                    cll_inlines_view(context, caption, context.language),
                    |children| {
                        rsx! { caption { {children} } }
                    },
                ));
            }
            if !header_rows.is_empty() {
                children.push(page_find_wrap(
                    page_find_seq(
                        header_rows
                            .iter()
                            .map(|row| cll_table_row_view(context, row, true))
                            .collect(),
                    ),
                    |children| rsx! { thead { {children} } },
                ));
            }
            children.push(page_find_wrap(
                page_find_seq(
                    body_rows
                        .iter()
                        .map(|row| cll_table_row_view(context, row, false))
                        .collect(),
                ),
                |children| rsx! { tbody { {children} } },
            ));
            cll_table_scroll_view(page_find_seq(children), id.clone(), move |id, children| {
                rsx! { table { id: id.clone(), class: "{table_class}", {children} } }
            })
        }
        CllBlock::SimpleListTable {
            id,
            orientation,
            rows,
        } => {
            let orientation_class = match orientation {
                CllSimpleListOrientation::Horizontal => "horizontal",
                CllSimpleListOrientation::Vertical => "vertical",
            };
            let rows = rows
                .iter()
                .map(|row| {
                    let cells = row
                        .iter()
                        .map(|cell| {
                            let content = match cell {
                                Some(inlines) => {
                                    cll_inlines_view(context, inlines, context.language)
                                }
                                None => page_find_empty(),
                            };
                            page_find_wrap(content, |children| rsx! { td { {children} } })
                        })
                        .collect();
                    page_find_wrap(page_find_seq(cells), |children| rsx! { tr { {children} } })
                })
                .collect();
            cll_table_scroll_view(page_find_seq(rows), id.clone(), move |id, children| {
                rsx! {
                    table { id: id.clone(), class: "cll-simplelist cll-simplelist-{orientation_class}",
                        tbody { {children} }
                    }
                }
            })
        }
        CllBlock::VariableList { id, entries } => {
            let entries = entries
                .iter()
                .map(|entry| {
                    page_find_seq(vec![
                        page_find_wrap(
                            cll_inlines_view(context, &entry.term, context.language),
                            |children| {
                                rsx! { dt { {children} } }
                            },
                        ),
                        page_find_wrap(cll_blocks_view(context, &entry.blocks), |children| {
                            rsx! { dd { {children} } }
                        }),
                    ])
                })
                .collect();
            cll_anchored_view(page_find_seq(entries), id.clone(), |id, children| {
                rsx! { dl { id: id.clone(), class: "cll-variable-list", {children} } }
            })
        }
        // The web reader shows the image. Its alternative text describes the
        // picture, so the text diagram is left to the text outputs.
        CllBlock::Media {
            id,
            title,
            src,
            alt,
            text_diagram: _,
        } => {
            let asset_src = cll_asset_href(context.base_path, src);
            // Only art known to be pure black ink may be recolored by a theme;
            // an unknown file is shown as it is.
            let art = cll_known_media(cll_media_file_name(src))
                .map_or(CllMediaArt::Picture, |media| media.art);
            let img_class = match art {
                CllMediaArt::Ink => "cll-media-ink",
                CllMediaArt::Picture => "cll-media-picture",
            };
            let alt = alt.clone();
            let mut children = vec![page_find_excluded(PageFindExclusion::Icon, move || {
                rsx! { img { class: img_class, src: "{asset_src}", alt: "{alt}" } }
            })];
            if let Some(title) = title {
                children.push(page_find_wrap(
                    cll_inlines_view(context, title, context.language),
                    |children| {
                        rsx! { figcaption { {children} } }
                    },
                ));
            }
            cll_anchored_view(page_find_seq(children), id.clone(), |id, children| {
                rsx! { figure { id: id.clone(), class: "cll-media", {children} } }
            })
        }
        CllBlock::Rule { id, term, body } => cll_anchored_view(
            page_find_seq(vec![
                page_find_wrap(
                    page_find_text(term.as_str()),
                    |children| rsx! { dt { {children} } },
                ),
                page_find_wrap(
                    cll_blocks_view(context, body),
                    |children| rsx! { dd { {children} } },
                ),
            ]),
            id.clone(),
            |id, children| rsx! { div { id: id.clone(), class: "cll-rule", {children} } },
        ),
        CllBlock::Code { text, .. } => page_find_wrap(page_find_text(text.as_str()), |children| {
            rsx! { pre { class: "cll-code", code { {children} } } }
        }),
        CllBlock::DisplayMath { id, markup, .. } => {
            let id = id.clone();
            let markup = markup.clone();
            page_find_excluded(PageFindExclusion::Math, move || {
                rsx! {
                    div { id: id.clone(), class: "cll-math-block", dangerous_inner_html: "{markup}" }
                }
            })
        }
        CllBlock::Heading {
            id, level, inlines, ..
        } => {
            let class_name = format!("cll-heading cll-heading-{level}");
            cll_anchored_view(
                cll_inlines_view(context, inlines, context.language),
                id.clone(),
                move |id, children| {
                    rsx! { h2 { id: id.clone(), class: "{class_name}", {children} } }
                },
            )
        }
        CllBlock::BlockQuote { id, blocks } => cll_anchored_view(
            cll_blocks_view(context, blocks),
            id.clone(),
            |id, children| {
                rsx! { blockquote { id: id.clone(), class: "cll-blockquote", {children} } }
            },
        ),
        CllBlock::Definition { id, body } => cll_anchored_view(
            cll_inlines_view(context, body, context.language),
            id.clone(),
            |id, children| {
                rsx! { p { id: id.clone(), class: "cll-definition", {children} } }
            },
        ),
        CllBlock::InterlinearGloss {
            id,
            aligned,
            itemized,
            parse_href,
            lines,
        } => cll_interlinear_view(
            context,
            id.clone(),
            *aligned,
            *itemized,
            parse_href.as_deref(),
            lines,
        ),
        CllBlock::CmavoList {
            id,
            titles,
            headers,
            rows,
        } => cll_cmavo_list_view(context, id.clone(), titles, headers, rows),
        CllBlock::Lojbanization { id, lines } => {
            let lines = lines
                .iter()
                .map(|line| {
                    let kind = line.kind.as_str();
                    let comment_language = line
                        .comment
                        .as_ref()
                        .and_then(|comment| comment.language.as_ref())
                        .map(|language| language.as_str().to_owned());
                    let comment = match &line.comment {
                        Some(comment) => cll_line_comment_view(context, comment),
                        None => page_find_empty(),
                    };
                    page_find_wrap(
                        page_find_seq(vec![
                            page_find_wrap(page_find_text(kind), |children| rsx! { th { {children} } }),
                            page_find_wrap(
                                cll_inlines_view(
                                    context,
                                    &line.body,
                                    CllLanguageScope::lojban_if(line.kind.is_lojban()),
                                ),
                                |children| rsx! { td { {children} } },
                            ),
                            page_find_wrap(comment, move |children| {
                                let language = comment_language.clone();
                                rsx! { td { lang: language, {children} } }
                            }),
                        ]),
                        move |children| {
                            rsx! {
                                tr { class: "cll-lojbanization-row cll-lojbanization-line cll-lojbanization-line-{kind} cll-lojbanization-{kind}",
                                    {children}
                                }
                            }
                        },
                    )
                })
                .collect();
            cll_table_scroll_view(page_find_seq(lines), id.clone(), |id, children| {
                rsx! {
                    table { id: id.clone(), class: "cll-lojbanization cll-lojbanization-table",
                        tbody { {children} }
                    }
                }
            })
        }
        CllBlock::LujvoMaking { id, parts } => {
            let parts = parts
                .iter()
                .map(|part| {
                    let kind = part.kind.as_str();
                    page_find_wrap(
                        page_find_seq(vec![
                            page_find_wrap(page_find_text(kind), |children| {
                                rsx! { span { class: "cll-lujvo-part-kind", {children} } }
                            }),
                            cll_inlines_view(
                                context,
                                &part.body,
                                CllLanguageScope::lojban_if(part.kind.is_lojban()),
                            ),
                            match &part.comment {
                                Some(comment) => {
                                    let language = comment
                                        .language
                                        .as_ref()
                                        .map(|language| language.as_str().to_owned());
                                    page_find_seq(vec![
                                        page_find_text(" "),
                                        page_find_wrap(
                                            cll_line_comment_view(context, comment),
                                            move |children| {
                                                let language = language.clone();
                                                rsx! {
                                                    span { class: "cll-lujvo-part-comment", lang: language, {children} }
                                                }
                                            },
                                        ),
                                    ])
                                }
                                None => page_find_empty(),
                            },
                        ]),
                        move |children| {
                            rsx! { li { class: "cll-lujvo-part cll-lujvo-part-{kind}", {children} } }
                        },
                    )
                })
                .collect();
            cll_anchored_view(page_find_seq(parts), id.clone(), |id, children| {
                rsx! { ul { id: id.clone(), class: "cll-lujvo-making", {children} } }
            })
        }
        CllBlock::GrammarTemplate { id, body } => cll_anchored_view(
            cll_inlines_view(context, body, context.language),
            id.clone(),
            |id, children| {
                rsx! { p { id: id.clone(), class: "cll-grammar-template", {children} } }
            },
        ),
        CllBlock::Ebnf { id, entries } => cll_ebnf_view(context, id.clone(), entries),
    }
}

#[requires(true)]
#[ensures(true)]
fn cll_table_row_view(
    context: CllViewContext<'_>,
    row: &[CllTableCell],
    header: bool,
) -> PageFindNode {
    let row_class = cll_table_row_parse_class(row);
    let row_group_id = cll_table_row_parse_group_id(row);
    let cells = row
        .iter()
        .map(|cell| {
            let mut children = Vec::new();
            if let Some(parse_href) = &cell.parse_href {
                children.push(cll_parse_link_view(
                    cll_table_cell_parse_link_class(cell),
                    parse_href,
                    context.base_path,
                ));
            }
            children.push(cll_blocks_view(
                context.within_language(cell.language.as_ref()),
                &cell.blocks,
            ));
            let col_span = cell.col_span.unwrap_or(1);
            let row_span = cell.row_span.unwrap_or(1);
            let language = cell
                .language
                .as_ref()
                .map(|language| language.as_str().to_owned());
            page_find_wrap(page_find_seq(children), move |children| {
                let language = language.clone();
                if header {
                    rsx! { th { colspan: "{col_span}", rowspan: "{row_span}", lang: language, {children} } }
                } else {
                    rsx! { td { colspan: "{col_span}", rowspan: "{row_span}", lang: language, {children} } }
                }
            })
        })
        .collect();
    page_find_wrap(page_find_seq(cells), move |children| {
        rsx! { tr { class: "{row_class}", "data-cll-parse-group": row_group_id.clone(), {children} } }
    })
}

/// A list of inlines: one run, so a result can cross from one inline into
/// the next, as the text reads.
#[requires(true)]
#[ensures(true)]
pub(super) fn cll_inlines_view(
    context: CllViewContext<'_>,
    inlines: &[CllInline],
    scope: CllLanguageScope,
) -> PageFindNode {
    page_find_run(cll_inline_children(context, inlines, scope))
}

/// The view of a lojbanization or lujvo-making line comment.
///
/// A comment is not part of its line's Lojban, so it is read as Lojban only
/// when its own language says so.
#[requires(true)]
#[ensures(true)]
fn cll_line_comment_view(context: CllViewContext<'_>, comment: &CllLineComment) -> PageFindNode {
    cll_inlines_view(
        context,
        &comment.inlines,
        CllLanguageScope::of_line_comment(comment),
    )
}

/// The views of nested inlines, which stay in the run of their parent.
#[requires(true)]
#[ensures(ret.len() == inlines.len())]
fn cll_inline_children(
    context: CllViewContext<'_>,
    inlines: &[CllInline],
    scope: CllLanguageScope,
) -> Vec<PageFindNode> {
    inlines
        .iter()
        .map(|inline| cll_inline_view(context, inline, scope))
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn cll_inline_view(
    context: CllViewContext<'_>,
    inline: &CllInline,
    scope: CllLanguageScope,
) -> PageFindNode {
    let orthography = context.orthography;
    match inline {
        CllInline::Text(text) => page_find_text(scope.display_text(orthography, text)),
        CllInline::Emphasis { inlines } | CllInline::Quote { inlines } => {
            let quote = matches!(inline, CllInline::Quote { .. });
            page_find_wrap(
                page_find_seq(cll_inline_children(context, inlines, scope)),
                move |children| {
                    if quote {
                        rsx! { q { {children} } }
                    } else {
                        rsx! { em { {children} } }
                    }
                },
            )
        }
        CllInline::LanguageSpan {
            kind: jbotci_cll::CllLanguageSpanKind::WordGroup,
            inlines,
            ..
        } => page_find_seq(cll_inline_children(
            context,
            inlines,
            scope.in_link(CllLinkKind::Dictionary),
        )),
        CllInline::LanguageSpan {
            kind,
            language,
            inlines,
        } => {
            let class_name = cll_language_span_classes(kind);
            let child_scope = scope.in_span(kind, language.as_ref());
            let language = language
                .as_ref()
                .map(|language| language.as_str().to_owned())
                .unwrap_or_default();
            page_find_wrap(
                page_find_seq(cll_inline_children(context, inlines, child_scope)),
                move |children| rsx! { span { class: "{class_name}", lang: "{language}", {children} } },
            )
        }
        CllInline::CiteTitle { inlines } => page_find_wrap(
            page_find_seq(cll_inline_children(context, inlines, scope)),
            |children| rsx! { cite { {children} } },
        ),
        CllInline::Subscript { inlines } => page_find_wrap(
            page_find_seq(cll_inline_children(context, inlines, scope)),
            |children| rsx! { sub { {children} } },
        ),
        CllInline::Superscript { inlines } => page_find_wrap(
            page_find_seq(cll_inline_children(context, inlines, scope)),
            |children| rsx! { sup { {children} } },
        ),
        CllInline::Link {
            target,
            inlines,
            kind,
        } => cll_link_view(
            context,
            target,
            *kind,
            page_find_seq(cll_inline_children(context, inlines, scope.in_link(*kind))),
        ),
        CllInline::Code(text) => page_find_wrap(page_find_text(text.as_str()), |children| {
            rsx! { code { {children} } }
        }),
        CllInline::Elidable {
            shown,
            forced,
            inlines,
        } => {
            let class_name = class_names("cll-elidable", &[("cll-elidable-forced", *forced)]);
            let content = if inlines.is_empty() {
                page_find_text(scope.display_text(orthography, shown))
            } else {
                page_find_seq(cll_inline_children(context, inlines, scope))
            };
            page_find_wrap(content, move |children| {
                rsx! { span { class: "{class_name}", {children} } }
            })
        }
        CllInline::InlineMath { text, markup, .. } => {
            let markup = markup.clone();
            let draw = move || rsx! { span { class: "cll-inline-math", dangerous_inner_html: "{markup}" } };
            if text.is_empty() {
                page_find_excluded(PageFindExclusion::Math, draw)
            } else {
                page_find_math(text.as_str(), draw)
            }
        }
        CllInline::Anchor { id } => {
            let id = id.clone();
            page_find_excluded(
                PageFindExclusion::Chrome,
                move || rsx! { span { id: id.clone() } },
            )
        }
        // One leaf, so page find matches the plain form `x1` that people
        // type, while the index draws as a real subscript.
        CllInline::Place { place } => page_find_wrap(
            page_find_composite(vec![
                (place.variable.to_string(), None),
                (
                    place.index.to_string(),
                    Some(Rc::new(|children| rsx! { sub { {children} } })),
                ),
            ]),
            |children| rsx! { span { class: "cll-place", {children} } },
        ),
    }
}

/// A dictionary, rafsi or parse link around `child`, with its tooltip card.
#[requires(true)]
#[ensures(true)]
fn cll_link_view(
    context: CllViewContext<'_>,
    target: &str,
    kind: CllLinkKind,
    child: PageFindNode,
) -> PageFindNode {
    let href = cll_spa_inline_href(context.base_path, kind, target, context.references);
    let target = target.to_owned();
    let pending_cukta_scroll = context.pending_cukta_scroll;
    let base_path = context.base_path.to_owned();
    let orthography = context.orthography;
    page_find_wrap(child, move |children| {
        render_cll_link_with_child(
            &target,
            kind,
            &href,
            pending_cukta_scroll,
            &base_path,
            orthography,
            children,
        )
    })
}

/// An interlinear gloss, laid out the way the book's own HTML build lays it
/// out (`scripts/xml_preprocess.rb`): in an aligned gloss, every `jbo` and
/// `gloss` row is one row of one word-by-word table, and a `jbophrase` or
/// math row spans the whole table. The `natlang`, comment and `para` lines
/// follow the table.
#[requires(true)]
#[ensures(true)]
fn cll_interlinear_view(
    context: CllViewContext<'_>,
    id: Option<String>,
    aligned: bool,
    itemized: bool,
    parse_href: Option<&str>,
    lines: &[CllInterlinearLine],
) -> PageFindNode {
    let class_name = class_names("cll-interlinear", &[("cll-interlinear-aligned", aligned)]);
    let table_class = class_names(
        "cll-interlinear-table",
        &[("cll-interlinear-table-plain", aligned && !itemized)],
    );
    let mut children = Vec::new();
    if let Some(parse_href) = parse_href {
        children.push(cll_parse_link_view(
            "cll-parse-example spa-cll-link spa-cll-link-parse".to_owned(),
            parse_href,
            context.base_path,
        ));
    }
    let rows = lines
        .iter()
        .filter_map(CllInterlinearLine::as_row)
        .collect::<Vec<_>>();
    if !rows.is_empty() {
        let width = rows
            .iter()
            .filter(|row| row.kind.is_word_aligned())
            .map(|row| row.cells.len())
            .max()
            .unwrap_or(1);
        let row_views = rows
            .iter()
            .map(|row| {
                let converted = row.display_row(context.orthography);
                let context = if converted.is_some() {
                    CllViewContext { orthography: GentufaOrthography::Latin, ..context }
                } else {
                    context
                };
                let row = converted.as_ref().unwrap_or(row);
                let kind = row.kind.as_str();
                let row_scope = CllLanguageScope::lojban_if(row.kind.is_lojban());
                if aligned && row.kind.is_word_aligned() {
                    // Each aligned cell is its own run.
                    let cells = row
                        .cells
                        .iter()
                        .map(|cell| {
                            page_find_wrap(cll_inlines_view(context, cell, row_scope), |children| {
                                rsx! { td { class: "cll-ig-cell", {children} } }
                            })
                        })
                        .collect();
                    let row_class = format!(
                        "cll-ig-row cll-ig-{kind} cll-interlinear-row cll-interlinear-row-{kind}"
                    );
                    page_find_wrap(page_find_seq(cells), move |children| {
                        rsx! { tr { class: "{row_class}", {children} } }
                    })
                } else {
                    // A row that is not aligned word by word reads as one
                    // line, so it is one run.
                    let inlines = row
                        .cells
                        .iter()
                        .flat_map(|cell| cll_inline_children(context, cell, row_scope))
                        .collect();
                    if aligned {
                        page_find_wrap(page_find_run(inlines), move |children| {
                            rsx! {
                                tr { class: "cll-ig-row cll-ig-{kind} cll-interlinear-row cll-interlinear-row-{kind}",
                                    td { class: "cll-ig-cell cll-ig-full", colspan: "{width}", {children} }
                                }
                            }
                        })
                    } else {
                        page_find_wrap(page_find_run(inlines), move |children| {
                            rsx! {
                                div { class: "cll-ig-line-wrap",
                                    p { class: "cll-ig-line cll-ig-inline cll-ig-{kind}", {children} }
                                }
                            }
                        })
                    }
                }
            })
            .collect();
        children.push(page_find_wrap(page_find_seq(row_views), move |children| {
            if aligned {
                rsx! { table { class: "{table_class}", tbody { {children} } } }
            } else {
                rsx! { div { class: "cll-interlinear-itemized", {children} } }
            }
        }));
    }
    children.extend(
        lines
            .iter()
            .filter_map(CllInterlinearLine::as_note)
            .map(|note| {
                // A note is not Lojban.
                let content = cll_inlines_view(context, &note.inlines, CllLanguageScope::OUTSIDE);
                match note.kind {
                    CllInterlinearNoteKind::Natlang => page_find_wrap(content, |children| {
                        rsx! { p { class: "cll-ig-natlang-text cll-natlang", {children} } }
                    }),
                    CllInterlinearNoteKind::Comment => page_find_wrap(content, |children| {
                        rsx! { p { class: "cll-ig-comment cll-interlinear-comment", {children} } }
                    }),
                    CllInterlinearNoteKind::Para => page_find_wrap(content, |children| {
                        rsx! { p { class: "cll-interlinear-para", {children} } }
                    }),
                }
            }),
    );
    cll_anchored_view(page_find_seq(children), id, move |id, children| {
        rsx! { div { id: id.clone(), class: "{class_name}", {children} } }
    })
}

#[requires(true)]
#[ensures(true)]
fn cll_cmavo_list_view(
    context: CllViewContext<'_>,
    id: Option<String>,
    titles: &[Vec<CllInline>],
    headers: &[Vec<CllInline>],
    rows: &[Vec<CllCmavoListCell>],
) -> PageFindNode {
    let mut children = titles
        .iter()
        .map(|title| {
            page_find_wrap(
                cll_inlines_view(context, title, context.language),
                |children| {
                    rsx! { p { class: "cll-cmavo-list-title", {children} } }
                },
            )
        })
        .collect::<Vec<_>>();
    let mut table_rows = Vec::new();
    if !headers.is_empty() {
        let headers = headers
            .iter()
            .map(|header| {
                page_find_wrap(
                    cll_inlines_view(context, header, context.language),
                    |children| {
                        rsx! { th { {children} } }
                    },
                )
            })
            .collect();
        table_rows.push(page_find_wrap(
            page_find_seq(headers),
            |children| rsx! { tr { {children} } },
        ));
    }
    table_rows.extend(rows.iter().map(|row| {
        let cells = row
            .iter()
            .map(|cell| {
                let language = cell.language().map(|language| language.as_str().to_owned());
                page_find_wrap(cll_cmavo_cell_view(context, cell), move |children| {
                    let language = language.clone();
                    rsx! { td { lang: language, {children} } }
                })
            })
            .collect();
        page_find_wrap(page_find_seq(cells), |children| rsx! { tr { {children} } })
    }));
    children.push(page_find_wrap(page_find_seq(table_rows), |children| {
        rsx! { table { tbody { {children} } } }
    }));
    cll_anchored_view(page_find_seq(children), id, |id, children| {
        rsx! { div { id: id.clone(), class: "cll-cmavo-list", {children} } }
    })
}

/// The decoration of one cmavo word: its dictionary link, or a Lojban
/// span when the word has no link.
#[requires(true)]
#[ensures(true)]
fn cll_cmavo_word_wrap(context: CllViewContext<'_>, target: Option<&str>) -> PageFindWrap {
    match target {
        Some(target) => {
            let href = cll_spa_inline_href(
                context.base_path,
                CllLinkKind::Dictionary,
                target,
                context.references,
            );
            let target = target.to_owned();
            let pending_cukta_scroll = context.pending_cukta_scroll;
            let base_path = context.base_path.to_owned();
            let orthography = context.orthography;
            Rc::new(move |children| {
                render_cll_link_with_child(
                    &target,
                    CllLinkKind::Dictionary,
                    &href,
                    pending_cukta_scroll,
                    &base_path,
                    orthography,
                    children,
                )
            })
        }
        None => Rc::new(
            |children| rsx! { span { class: "spa-cll-jbophrase", lang: "jbo", {children} } },
        ),
    }
}

/// One cmavo-list body cell.
///
/// A bracket cell is one leaf, `[` plus the converted word plus `]`, and the
/// link wraps only the word. Adjacent valsi parts are one leaf too, so a
/// search for the whole spelling, such as `roinai`, matches the cell once;
/// each part keeps its own link or Lojban span. An unlinked dictionary
/// token is one converted leaf. Every other cell is a run of its inlines.
#[requires(true)]
#[ensures(true)]
fn cll_cmavo_cell_view(context: CllViewContext<'_>, cell: &CllCmavoListCell) -> PageFindNode {
    let orthography = context.orthography;
    if let Some(word_cell) = cell.word_cell() {
        if let Some((word, target)) = word_cell.bracket() {
            return page_find_composite(vec![
                ("[".to_owned(), None),
                (
                    display_cmavo_word(orthography, word).into_owned(),
                    Some(cll_cmavo_word_wrap(context, target)),
                ),
                ("]".to_owned(), None),
            ]);
        }
        if let Some(text) = word_cell.unlinked_token() {
            return page_find_wrap(
                page_find_text(display_cmavo_word(orthography, text)),
                |children| {
                    rsx! { span { class: "spa-cll-jbophrase", lang: "jbo", {children} } }
                },
            );
        }
    }
    if let Some(parts) = cell.word_parts() {
        return page_find_composite(
            parts
                .iter()
                .map(|part| {
                    (
                        display_cmavo_word(orthography, part.text).into_owned(),
                        Some(cll_cmavo_word_wrap(context, part.target)),
                    )
                })
                .collect(),
        );
    }
    cll_inlines_view(
        context,
        cell.inlines(),
        context.language.within(cell.language()),
    )
}

#[requires(true)]
#[ensures(true)]
fn cll_ebnf_view(
    context: CllViewContext<'_>,
    id: Option<String>,
    entries: &[CllEbnfEntry],
) -> PageFindNode {
    let entries = entries
        .iter()
        .map(|entry| {
            let anchor_id = entry.anchor_id.clone();
            page_find_wrap(
                page_find_seq(vec![
                    page_find_wrap(
                        page_find_seq(vec![
                            cll_ebnf_link_view(
                                context,
                                "cll-ebnf-rule",
                                page_find_text(entry.rule_name.as_str()),
                                entry.rule_href.as_deref(),
                            ),
                            page_find_excluded(PageFindExclusion::Chrome, || {
                                rsx! {
                                    " "
                                    span { class: "cll-ebnf-assign", "⩴" }
                                }
                            }),
                        ]),
                        |children| rsx! { div { class: "cll-ebnf-head", {children} } },
                    ),
                    page_find_wrap(cll_ebnf_rhs_view(context, &entry.rhs), |children| {
                        rsx! { pre { class: "cll-ebnf-rhs", {children} } }
                    }),
                ]),
                move |children| {
                    rsx! { section { id: "{anchor_id}", class: "cll-ebnf-entry", {children} } }
                },
            )
        })
        .collect();
    cll_anchored_view(page_find_seq(entries), id, |id, children| {
        rsx! { div { id: id.clone(), class: "cll-ebnf", {children} } }
    })
}

/// The right side of a rule. Each choice line is one run.
#[requires(true)]
#[ensures(true)]
pub(super) fn cll_ebnf_rhs_view(
    context: CllViewContext<'_>,
    tokens: &[CllEbnfToken],
) -> PageFindNode {
    let lines = wrap_ebnf_choice_lines(tokens);
    let single = lines.len() == 1;
    page_find_seq(
        lines
            .iter()
            .map(|line| {
                let run = page_find_run(
                    line.iter()
                        .map(|token| cll_ebnf_token_view(context, token))
                        .collect(),
                );
                if single {
                    run
                } else {
                    page_find_wrap(run, |children| {
                        rsx! { span { class: "cll-ebnf-choice-line", {children} } }
                    })
                }
            })
            .collect(),
    )
}

#[requires(true)]
#[ensures(true)]
pub(super) fn cll_ebnf_token_view(
    context: CllViewContext<'_>,
    token: &CllEbnfToken,
) -> PageFindNode {
    match token {
        CllEbnfToken::Text { body } => page_find_text(body.as_str()),
        CllEbnfToken::Operator { body } => {
            page_find_wrap(page_find_text(body.as_str()), |children| {
                rsx! { span { class: "cll-ebnf-op", {children} } }
            })
        }
        CllEbnfToken::Hash { body } => page_find_wrap(page_find_text(body.as_str()), |children| {
            rsx! { span { class: "cll-ebnf-hash", {children} } }
        }),
        CllEbnfToken::Terminal { body, href } => cll_ebnf_link_view(
            context,
            "cll-ebnf-terminal",
            page_find_text(body.as_str()),
            href.as_deref(),
        ),
        CllEbnfToken::ElidableTerminator { body, href } => {
            // Only an elidable terminator draws its `#` apart, so only its
            // view splits the body.
            let content = match cll_ebnf_elidable_hash_pieces(body) {
                Some((prefix, suffix)) => page_find_seq(vec![
                    page_find_text(prefix),
                    page_find_wrap(page_find_text("#"), |children| {
                        rsx! { span { class: "cll-ebnf-hash", {children} } }
                    }),
                    page_find_text(suffix),
                ]),
                None => page_find_text(body.as_str()),
            };
            cll_ebnf_link_view(context, "cll-ebnf-elidable", content, href.as_deref())
        }
        CllEbnfToken::Nonterminal { body, href } => cll_ebnf_link_view(
            context,
            "cll-ebnf-nonterminal",
            page_find_text(body.as_str()),
            href.as_deref(),
        ),
    }
}

/// An EBNF name or terminal: a link with its tooltip card when it has a
/// target, a classed span otherwise.
#[requires(!class_name.is_empty())]
#[ensures(true)]
pub(super) fn cll_ebnf_link_view(
    context: CllViewContext<'_>,
    class_name: &'static str,
    content: PageFindNode,
    href: Option<&str>,
) -> PageFindNode {
    let Some(href) = href else {
        return page_find_wrap(content, move |children| {
            rsx! { span { class: class_name, {children} } }
        });
    };
    let base_path = context.base_path;
    let pending_cukta_scroll = context.pending_cukta_scroll;
    let tooltip = cll_dictionary_tooltip_for_href(base_path, href);
    let href = cll_ebnf_href(base_path, href);
    let route = jbotci_route_from_href(base_path, &href).map(|route| {
        let pending_scroll = cukta_pending_scroll_for_explicit_route_link(base_path, &route);
        (route, pending_scroll)
    });
    let link_href = href.clone();
    let link = page_find_wrap(content, move |children| match route.clone() {
        Some((route, pending_scroll)) => {
            let click_route = route.clone();
            rsx! {
                Link {
                    class: class_name,
                    to: route,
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
        }
        None => rsx! { a { class: class_name, href: "{link_href}", {children} } },
    });
    let Some(card) = tooltip else {
        return link;
    };
    let base_path = base_path.to_owned();
    let orthography = context.orthography;
    page_find_wrap(
        page_find_seq(vec![
            link,
            page_find_excluded(PageFindExclusion::Tooltip, move || {
                let trigger = TooltipHeadwordTrigger::for_link(&base_path, &href, &card);
                render_dictionary_tooltip(&card, trigger, &base_path, orthography)
            }),
        ]),
        |children| rsx! { span { class: "dictionary-tooltip-host", {children} } },
    )
}

#[cfg(test)]
mod empty_id_tests {
    use super::*;

    #[allow(non_snake_case)]
    #[requires(true)]
    #[ensures(true)]
    fn IndexAndNotes() -> Element {
        let pending_cukta_scroll = use_signal(|| None);
        let references = jbotci_cll::CllPageReferences::default();
        let context = CllViewContext {
            references: &references,
            pending_cukta_scroll,
            base_path: "",
            orthography: GentufaOrthography::Latin,
            language: CllLanguageScope::OUTSIDE,
        };
        let path = new!(struct jbotci_cll::CllIndexPath {
            terms: vec![new!(struct jbotci_cll::CllIndexTerm {
                inlines: vec![jbotci_cll::CllInline::Text("term".to_owned())],
                language: None,
                sort_text: "term".to_owned(),
            })],
        });
        let entries = [None, Some("index-anchor".to_owned())].map(|anchor_id| {
            new!(struct jbotci_web_core::CuktaIndexEntry {
                anchor_id,
                path: path.clone(),
                target: new!(jbotci_web_core::CuktaIndexTarget::See {
                    path: path.clone(), href: None,
                }),
            })
        });
        rsx! {
            { render_page_find_node(&cukta_index_view(context, &entries), &PageFindPaint::default()) }
            { render_page_find_node(&cll_status_note_view(None, "cll-test-note", page_find_text("note")), &PageFindPaint::default()) }
            { render_page_find_node(&cll_status_note_view(Some("note-anchor".to_owned()), "cll-test-note", page_find_text("note")), &PageFindPaint::default()) }
        }
    }

    #[allow(non_snake_case)]
    #[requires(true)]
    #[ensures(true)]
    fn RealBookSection() -> Element {
        let site = jbotci_cll::embedded_cll_site().expect("embedded book");
        let section = jbotci_cll::cll_lookup_section(site, "section-nahe").expect("15.4");
        let mut collector = jbotci_cll::CllPageReferenceCollector::new(&site.examples_by_id);
        collector.add_blocks(&section.blocks);
        let references = collector.resolve(site).expect("book references");
        let context = CllViewContext {
            references: &references,
            pending_cukta_scroll: use_signal(|| None),
            base_path: "",
            orthography: GentufaOrthography::Latin,
            language: CllLanguageScope::OUTSIDE,
        };
        let math = CllBlock::DisplayMath {
            id: None,
            text: "x".into(),
            latex: "x".into(),
            markup: "<math><mi>x</mi></math>".into(),
        };
        rsx! {
            { render_page_find_node(&cll_blocks_view(context, &section.blocks), &PageFindPaint::default()) }
            { render_page_find_node(&cll_block_view(context, &math), &PageFindPaint::default()) }
            { render_page_find_node(&cll_table_row_view(context, &[], false), &PageFindPaint::default()) }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn real_book_section_and_unanchored_math_omit_empty_attributes() {
        let mut dom = VirtualDom::new(RealBookSection);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(
            html.contains("cll-example"),
            "real book section not rendered"
        );
        assert!(!html.contains("id=\"\""), "{html}");
        assert!(!html.contains("data-cll-parse-group=\"\""), "{html}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn index_and_status_notes_omit_absent_ids() {
        let mut dom = VirtualDom::new(IndexAndNotes);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(!html.contains("id=\"\""), "{html}");
        assert!(html.contains("id=\"index-anchor\""), "{html}");
        assert!(html.contains("id=\"note-anchor\""), "{html}");
    }
}
