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
/// are open after the call.
#[requires(true)]
#[ensures(true)]
pub(super) fn toggle_reference_cards(
    event: &MouseEvent,
    open: Signal<ReferenceCardsOpen>,
    marker: &HoveredReference,
    tooltip: Rc<ReferenceTooltip>,
    base_path: &str,
) -> bool {
    if toggle_reference_cards_state(open, marker, tooltip, base_path) {
        mark_reference_tooltip_anchor(event);
        focus_reference_tooltip_anchor();
        true
    } else {
        false
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn toggle_reference_cards_state(
    open: Signal<ReferenceCardsOpen>,
    marker: &HoveredReference,
    tooltip: Rc<ReferenceTooltip>,
    base_path: &str,
) -> bool {
    let Some(mut active) = try_consume_context::<Signal<Option<ActiveReferenceTooltip>>>() else {
        return false;
    };
    if open.peek().is_label_click_for(marker) {
        close_reference_tooltip(open, true);
        return false;
    }
    active.set(Some(ActiveReferenceTooltip {
        marker: marker.clone(),
        tooltip,
        base_path: base_path.to_owned(),
    }));
    set_reference_tooltip_open(open, marker.role, marker.label.clone());
    true
}

#[requires(true)]
#[ensures(true)]
pub(super) fn close_reference_tooltip(open: Signal<ReferenceCardsOpen>, restore_focus: bool) {
    let was_open = open.peek().marker().is_some();
    if restore_focus && was_open {
        focus_reference_tooltip_anchor();
    }
    if was_open {
        clear_reference_tooltip_open(open);
    }
    if let Some(mut active) = try_consume_context::<Signal<Option<ActiveReferenceTooltip>>>()
        && active.peek().is_some()
    {
        active.set(None);
    }
}

/// Close the cards from a click elsewhere or Escape, and release
/// the arrows that a label click kept visible for that label.
#[requires(true)]
#[ensures(true)]
pub(super) fn dismiss_reference_cards(
    open: Signal<ReferenceCardsOpen>,
    reference_hover: Signal<ReferenceHoverState>,
    restore_focus: bool,
) {
    let closed_marker = open.peek().marker().cloned();
    close_reference_tooltip(open, restore_focus);
    if let Some(marker) = closed_marker
        && reference_hover.peek().hovered.as_ref() == Some(&marker)
    {
        clear_reference_hover(reference_hover);
    }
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
    open: Signal<ReferenceCardsOpen>,
    route: AppRoute,
    script: GentufaScript,
) -> Element {
    let active = use_context::<Signal<Option<ActiveReferenceTooltip>>>();
    use_effect(move || {
        let _ = active.read();
        let _ = open.read();
        schedule_reference_tooltip_position();
    });
    let active = active.read();
    let open = open.read();
    if route != AppRoute::Gentufa {
        return rsx! {};
    }
    match active.as_ref() {
        Some(active) if open.is_label_click_for(&active.marker) => rsx! {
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
        let open =
            dom.in_runtime(|| Signal::new_in_scope(ReferenceCardsOpen::Closed, ScopeId::ROOT));
        let mut hover =
            dom.in_runtime(|| Signal::new_in_scope(ReferenceHoverState::default(), ScopeId::ROOT));
        dom.insert_any_root_context(Box::new(active));
        dom.insert_any_root_context(Box::new(open));
        dom.insert_any_root_context(Box::new(hover));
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
            // Closed is the start: label hover never writes this state.
            assert_eq!(*open.peek(), ReferenceCardsOpen::Closed);
            assert!(toggle_reference_cards_state(
                open,
                &marker,
                Rc::clone(&tooltip),
                ""
            ));
            assert!(open.peek().is_label_click_for(&marker));
            assert!(!focus_reference_tooltip_card(&other));
            assert!(focus_reference_tooltip_card(&marker));
            // A click on another label moves the cards to that label.
            assert!(toggle_reference_cards_state(
                open,
                &other,
                Rc::clone(&tooltip),
                ""
            ));
            assert!(open.peek().is_label_click_for(&other));
            // A second click on the same label closes the cards.
            assert!(!toggle_reference_cards_state(
                open,
                &other,
                Rc::clone(&tooltip),
                ""
            ));
            assert_eq!(*open.peek(), ReferenceCardsOpen::Closed);
            assert!(active.peek().is_none());
            // Dismiss closes the cards and releases the kept arrows.
            assert!(toggle_reference_cards_state(
                open,
                &marker,
                Rc::clone(&tooltip),
                ""
            ));
            hover.set(ReferenceHoverState {
                hovered: Some(marker.clone()),
                overlay: None,
                measurement_id: 1,
            });
            dismiss_reference_cards(open, hover, false);
            assert_eq!(*open.peek(), ReferenceCardsOpen::Closed);
            assert!(hover.peek().hovered.is_none());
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
        let open = consume_context::<Signal<ReferenceCardsOpen>>();
        rsx! {
            div { id: "shell",
                div { id: "panel", "reference label" }
                ReferenceTooltipLayer { open, route: AppRoute::Gentufa, script: GentufaScript::Latin }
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
        let mut open =
            dom.in_runtime(|| Signal::new_in_scope(ReferenceCardsOpen::Closed, ScopeId::ROOT));
        dom.insert_any_root_context(Box::new(active));
        dom.insert_any_root_context(Box::new(open));
        dom.rebuild_in_place();
        for state in [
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
            let visible = state.marker() == Some(&marker);
            dom.in_runtime(|| open.set(state));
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
