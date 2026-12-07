use super::*;

// The shell owns the card so that scrolling panels cannot clip it.
// It exists only while the cards are open by label click.
#[invariant(true)]
#[derive(Clone)]
pub(super) struct ActiveReferenceTooltip {
    marker: HoveredReference,
    tooltip: Rc<ReferenceTooltip>,
    base_path: String,
}

/// Toggle the cards for one label. This is the only way to open
/// them: a click, a tap, or Enter or Space on the focused label all
/// arrive here as a button click. It returns true when the cards
/// are open after the call. Closing goes through
/// `close_reference_cards`, the one close function.
#[requires(true)]
#[ensures(ret == state.peek().cards_open.is_label_click_for(marker))]
pub(super) fn toggle_reference_cards(
    event: &MouseEvent,
    state: Signal<ReferenceInteractionState>,
    marker: &HoveredReference,
    tooltip: Rc<ReferenceTooltip>,
    base_path: &str,
) -> bool {
    if toggle_reference_cards_state(state, marker, tooltip, base_path) {
        mark_reference_tooltip_anchor(event);
        focus_reference_tooltip_anchor();
        true
    } else {
        false
    }
}

#[requires(true)]
#[ensures(ret == state.peek().cards_open.is_label_click_for(marker))]
pub(super) fn toggle_reference_cards_state(
    mut state: Signal<ReferenceInteractionState>,
    marker: &HoveredReference,
    tooltip: Rc<ReferenceTooltip>,
    base_path: &str,
) -> bool {
    let Some(mut active) = try_consume_context::<Signal<Option<ActiveReferenceTooltip>>>() else {
        return false;
    };
    if state.peek().cards_open.is_label_click_for(marker) {
        close_reference_cards(state, true);
        return false;
    }
    active.set(Some(ActiveReferenceTooltip {
        marker: marker.clone(),
        tooltip,
        base_path: base_path.to_owned(),
    }));
    let pointer_hovered = state.read().pointer_hovered.clone();
    commit_reference_interaction(
        state,
        pointer_hovered,
        ReferenceCardsOpen::LabelClick {
            marker: marker.clone(),
        },
    );
    true
}

/// The one close function for the reference cards, for
/// dismissals that happen while the labels stay mounted: a second
/// click, Enter, Space, or tap on the same label, a click
/// elsewhere in the page, and Escape. It closes the cards and
/// re-derives the arrows from pointer hover, so no dismissal can
/// leave arrows that only the cards were keeping. Changes that
/// can unmount labels (route, view, text, dialect, display, and
/// parse changes, including history navigation) do not call this
/// function; they run `reset_reference_interaction` instead.
#[requires(true)]
#[ensures(state.peek().cards_open == ReferenceCardsOpen::Closed)]
pub(super) fn close_reference_cards(
    mut state: Signal<ReferenceInteractionState>,
    restore_focus: bool,
) {
    let was_open = state.peek().cards_open.marker().is_some();
    if restore_focus && was_open {
        focus_reference_tooltip_anchor();
    }
    if let Some(mut active) = try_consume_context::<Signal<Option<ActiveReferenceTooltip>>>()
        && active.peek().is_some()
    {
        active.set(None);
    }
    if was_open {
        let pointer_hovered = state.read().pointer_hovered.clone();
        commit_reference_interaction(state, pointer_hovered, ReferenceCardsOpen::Closed);
    }
}

/// The full reset for changes that can unmount labels: a route,
/// view, text, or parse change. Unlike `close_reference_cards`,
/// which keeps pointer hover because its labels are still on the
/// page, this clears pointer hover, the open cards, the overlay,
/// and the active card data in one validated write (through the
/// commit helper, with a new measurement id). A hovered label
/// that is not in the new layout is dropped here, because no
/// `pointerleave` will ever fire for its removed node.
#[requires(true)]
#[ensures(state.peek().pointer_hovered.is_none() && state.peek().cards_open == ReferenceCardsOpen::Closed && state.peek().overlay.is_none())]
pub(super) fn reset_reference_interaction(state: Signal<ReferenceInteractionState>) {
    #[cfg(test)]
    if std::env::var("LABEL_PROBE").is_ok() {
        eprintln!(
            "RESET_CALLED\n{}",
            std::backtrace::Backtrace::force_capture()
        );
    }
    if let Some(mut active) = try_consume_context::<Signal<Option<ActiveReferenceTooltip>>>()
        && active.peek().is_some()
    {
        active.set(None);
    }
    commit_reference_interaction(state, None, ReferenceCardsOpen::Closed);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn focus_reference_tooltip_card(marker: &HoveredReference) -> bool {
    let Some(active) = try_consume_context::<Signal<Option<ActiveReferenceTooltip>>>() else {
        return false;
    };
    if active
        .peek()
        .as_ref()
        .is_none_or(|card| &card.marker != marker)
    {
        return false;
    }
    #[cfg(any(target_arch = "wasm32", feature = "desktop"))]
    spawn(async move {
        let _ = document::eval(
            "document.getElementById('reference-tooltip-overlay')?.focus({preventScroll:true});",
        )
        .await;
    });
    true
}

#[cfg(any(target_arch = "wasm32", feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
fn focus_reference_tooltip_anchor() {
    spawn(async move {
        let _ = document::eval(
            "document.querySelector('[data-reference-tooltip-anchor] .reference-tooltip-trigger')?.focus({preventScroll:true});",
        ).await;
    });
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(true)]
fn focus_reference_tooltip_anchor() {}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
fn mark_reference_tooltip_anchor(event: &MouseEvent) {
    let Some(target) = event
        .data
        .downcast::<web_sys::MouseEvent>()
        .and_then(|event| event.target())
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
    else {
        return;
    };
    let Ok(Some(host)) = target.closest(".reference-tooltip-host") else {
        return;
    };
    let Some(document) = host.owner_document() else {
        return;
    };
    if let Ok(anchors) = document.query_selector_all("[data-reference-tooltip-anchor]") {
        for index in 0..anchors.length() {
            if let Some(anchor) = anchors
                .item(index)
                .and_then(|node| node.dyn_into::<web_sys::Element>().ok())
            {
                let _ = anchor.remove_attribute("data-reference-tooltip-anchor");
            }
        }
    }
    let _ = host.set_attribute("data-reference-tooltip-anchor", "true");
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
fn mark_reference_tooltip_anchor(_event: &MouseEvent) {}

#[component]
#[requires(true)]
#[ensures(true)]
pub(super) fn ReferenceTooltipLayer(
    state: Signal<ReferenceInteractionState>,
    route: AppRoute,
    script: GentufaScript,
) -> Element {
    let active = use_context::<Signal<Option<ActiveReferenceTooltip>>>();
    use_effect(move || {
        let _ = active.read();
        let _ = state.read();
        schedule_reference_tooltip_position();
    });
    let active = active.read();
    let state = state.read();
    if route != AppRoute::Gentufa {
        return rsx! {};
    }
    match active.as_ref() {
        Some(active) if state.cards_open.is_label_click_for(&active.marker) => rsx! {
            div { class: "reference-tooltip-interaction", "data-reference-tooltip-mode": "label-click",
                { render_reference_tooltip(&active.tooltip, &active.base_path, script) }
            }
        },
        _ => rsx! {},
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
fn schedule_reference_tooltip_position() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let callback = Closure::once_into_js(move || {
        if let Some(document) = web_sys::window().and_then(|window| window.document())
            && let Ok(Some(host)) = document.query_selector("[data-reference-tooltip-anchor]")
        {
            activate_dictionary_tooltip_host(&host);
            position_dictionary_tooltip(&host);
        }
    });
    let _ = window.request_animation_frame(callback.unchecked_ref());
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
fn schedule_reference_tooltip_position() {
    spawn(async move {
        let _ = document::eval(
            "document.dispatchEvent(new Event('jbotci-position-reference-tooltip'));",
        )
        .await;
    });
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(true)]
fn schedule_reference_tooltip_position() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn label_click_opens_cards_and_a_second_click_or_dismiss_closes_them() {
        let mut dom = VirtualDom::new(ShellLayerTest);
        let active =
            dom.in_runtime(|| Signal::new_in_scope(None::<ActiveReferenceTooltip>, ScopeId::ROOT));
        let mut state = dom.in_runtime(|| {
            Signal::new_in_scope(ReferenceInteractionState::default(), ScopeId::ROOT)
        });
        dom.insert_any_root_context(Box::new(active));
        dom.insert_any_root_context(Box::new(state));
        let tooltip = Rc::new(new!(ReferenceTooltip {
            card: None,
            missing_word: Some("klama".to_owned()),
            highlighted_places: Vec::new(),
            definition: Vec::new(),
            notes: Vec::new(),
            rows: Vec::new(),
        }));
        let marker = HoveredReference {
            role: ReferenceMarkerRole::Reference,
            label: ReferenceLabel::new("k", None, None),
        };
        let other = HoveredReference {
            label: ReferenceLabel::new("b", None, None),
            ..marker.clone()
        };
        dom.in_scope(ScopeId::ROOT, || {
            // Closed is the start: pointer hover never writes cards.
            assert_eq!(state.peek().cards_open, ReferenceCardsOpen::Closed);
            assert!(toggle_reference_cards_state(
                state,
                &marker,
                Rc::clone(&tooltip),
                ""
            ));
            assert!(state.peek().cards_open.is_label_click_for(&marker));
            // The arrows follow the open cards, with no pointer hover.
            assert_eq!(state.peek().arrow_target(), Some(&marker));
            assert!(!focus_reference_tooltip_card(&other));
            assert!(focus_reference_tooltip_card(&marker));
            // A click on another label moves the cards to that label.
            assert!(toggle_reference_cards_state(
                state,
                &other,
                Rc::clone(&tooltip),
                ""
            ));
            assert!(state.peek().cards_open.is_label_click_for(&other));
            // A second click on the same label closes the cards, and
            // with no pointer hover there are no arrows left.
            assert!(!toggle_reference_cards_state(
                state,
                &other,
                Rc::clone(&tooltip),
                ""
            ));
            assert_eq!(state.peek().cards_open, ReferenceCardsOpen::Closed);
            assert_eq!(state.peek().arrow_target(), None);
            assert!(active.peek().is_none());
            // The one close function closes the cards and re-derives
            // the arrows from pointer hover alone.
            assert!(toggle_reference_cards_state(
                state,
                &marker,
                Rc::clone(&tooltip),
                ""
            ));
            let cards_open = state.peek().cards_open.clone();
            commit_reference_interaction(state, Some(other.clone()), cards_open);
            close_reference_cards(state, false);
            assert_eq!(state.peek().cards_open, ReferenceCardsOpen::Closed);
            assert_eq!(state.peek().arrow_target(), Some(&other));
            assert!(active.peek().is_none());
        });
    }

    #[invariant(::ShellLayerPage => true)]
    #[derive(Clone, PartialEq, Routable)]
    enum ShellLayerRoute {
        #[route("/")]
        ShellLayerPage {},
    }

    #[allow(non_snake_case)]
    #[requires(true)]
    #[ensures(true)]
    fn ShellLayerTest() -> Element {
        rsx! { Router::<ShellLayerRoute> {} }
    }

    #[allow(non_snake_case)]
    #[requires(true)]
    #[ensures(true)]
    fn ShellLayerPage() -> Element {
        let state = consume_context::<Signal<ReferenceInteractionState>>();
        rsx! {
            div { id: "shell",
                div { id: "panel", "reference label" }
                ReferenceTooltipLayer { state, route: AppRoute::Gentufa, script: GentufaScript::Latin }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_card_stays_outside_the_panel_and_follows_open_state() {
        let marker = HoveredReference {
            role: ReferenceMarkerRole::Reference,
            label: ReferenceLabel::new("k", None, None),
        };
        let presentation = ActiveReferenceTooltip {
            marker: marker.clone(),
            tooltip: Rc::new(new!(ReferenceTooltip {
                card: None,
                missing_word: Some("klama".to_owned()),
                highlighted_places: Vec::new(),
                definition: Vec::new(),
                notes: Vec::new(),
                rows: Vec::new(),
            })),
            base_path: String::new(),
        };
        let mut dom = VirtualDom::new(ShellLayerTest);
        let active = dom.in_runtime(|| Signal::new_in_scope(Some(presentation), ScopeId::ROOT));
        let mut state = dom.in_runtime(|| {
            Signal::new_in_scope(ReferenceInteractionState::default(), ScopeId::ROOT)
        });
        dom.insert_any_root_context(Box::new(active));
        dom.insert_any_root_context(Box::new(state));
        dom.rebuild_in_place();
        for cards_open in [
            ReferenceCardsOpen::LabelClick {
                marker: marker.clone(),
            },
            ReferenceCardsOpen::LabelClick {
                marker: HoveredReference {
                    role: ReferenceMarkerRole::Referent,
                    ..marker.clone()
                },
            },
            ReferenceCardsOpen::LabelClick {
                marker: marker.clone(),
            },
            ReferenceCardsOpen::Closed,
        ] {
            let visible = cards_open.marker() == Some(&marker);
            dom.in_runtime(|| {
                commit_reference_interaction(state, None, cards_open);
            });
            dom.render_immediate_to_vec();
            let html = dioxus::ssr::render(&dom);
            assert_eq!(
                html.contains("id=\"reference-tooltip-overlay\""),
                visible,
                "{html}"
            );
            assert!(!html.contains("popover="), "{html}");
            if visible {
                let panel_end = html.find("</div>").unwrap();
                let card = html.find("id=\"reference-tooltip-overlay\"").unwrap();
                assert!(panel_end < card, "{html}");
                assert!(html.contains("href=\"/vlacku/klama\""), "{html}");
                assert!(html.contains(">klama</a>"), "{html}");
                assert!(html.contains("role=\"dialog\""), "{html}");
                assert!(html.contains("aria-label=\"Reference card\""), "{html}");
            }
        }
    }
}
