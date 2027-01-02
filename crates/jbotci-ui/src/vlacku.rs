use super::*;

/// Draw a book title inside a single section link, without its original links.
#[requires(true)]
#[ensures(true)]
fn explanation_title(
    inlines: &[CllInline],
    orthography: GentufaOrthography,
    scope: CllLanguageScope,
) -> PageFindNode {
    page_find_seq(
        inlines
            .iter()
            .map(|inline| {
                let children =
                    |inlines: &[CllInline], scope| explanation_title(inlines, orthography, scope);
                match inline {
                    CllInline::Text(text) => {
                        page_find_text(scope.display_text(orthography, text).into_owned())
                    }
                    CllInline::Emphasis { inlines } => {
                        page_find_wrap(children(inlines, scope), |c| rsx! { em { {c} } })
                    }
                    CllInline::Quote { inlines } => {
                        page_find_wrap(children(inlines, scope), |c| rsx! { q { {c} } })
                    }
                    CllInline::CiteTitle { inlines } => {
                        page_find_wrap(children(inlines, scope), |c| rsx! { cite { {c} } })
                    }
                    CllInline::Subscript { inlines } => {
                        page_find_wrap(children(inlines, scope), |c| rsx! { sub { {c} } })
                    }
                    CllInline::Superscript { inlines } => {
                        page_find_wrap(children(inlines, scope), |c| rsx! { sup { {c} } })
                    }
                    CllInline::LanguageSpan {
                        kind,
                        language,
                        inlines,
                    } => {
                        let child = children(inlines, scope.in_span(kind, language.as_ref()));
                        let class = cll_language_span_classes(kind).into_owned();
                        page_find_wrap(child, move |c| rsx! { span { class: "{class}", {c} } })
                    }
                    CllInline::Link { kind, inlines, .. } => {
                        let child = children(inlines, scope.in_link(*kind));
                        if matches!(kind, CllLinkKind::Dictionary | CllLinkKind::Rafsi) {
                            page_find_wrap(
                                child,
                                |c| rsx! { span { class: "spa-cll-jbophrase", {c} } },
                            )
                        } else {
                            child
                        }
                    }
                    CllInline::Code(text) => {
                        page_find_wrap(page_find_text(text.as_str()), |c| rsx! { code { {c} } })
                    }
                    CllInline::Elidable { shown, inlines, .. } => {
                        if inlines.is_empty() {
                            page_find_text(scope.display_text(orthography, shown).into_owned())
                        } else {
                            children(inlines, scope)
                        }
                    }
                    CllInline::InlineMath { text, .. } => page_find_text(text.as_str()),
                    CllInline::Anchor { .. } => page_find_text(""),
                    CllInline::Place { place } => page_find_text(place.plain_text()),
                }
            })
            .collect(),
    )
}

/// A compact index supplies these links without loading the book.
#[requires(true)]
#[ensures(true)]
fn dictionary_explanations(
    word: &str,
    base_path: &str,
    orthography: GentufaOrthography,
) -> PageFindNode {
    let key = jbotci_dictionary::LookupKey::from_stored(word);
    let links = jbotci_cll::cll_explanations(&key)
        .iter()
        .map(|section| {
            let href = jbotci_web_core::cukta_web_url(
                base_path,
                &CuktaWebState {
                    view: CuktaWebView::Section {
                        reference: section.section_id.clone(),
                    },
                },
            );
            let prefix = section
                .number
                .map_or_else(|| "CLL: ".to_owned(), |number| format!("CLL {number}: "));
            let label = page_find_seq(vec![
                page_find_text(prefix),
                explanation_title(&section.title, orthography, CllLanguageScope::OUTSIDE),
            ]);
            page_find_wrap(
                page_find_route_link(label, "dictionary-cll-link", href, base_path),
                |c| rsx! { span { class: "dictionary-cll-line", {c} } },
            )
        })
        .collect::<Vec<_>>();
    if links.is_empty() {
        page_find_seq(links)
    } else {
        page_find_wrap(
            page_find_seq(links),
            |c| rsx! { span { class: "dictionary-cll-links", {c} } },
        )
    }
}

/// The draft owns one input per mode. Searches and URLs use its active input.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct VlackuDraftState {
    mode: VlackuWebMode,
    word_query: String,
    rafsi_query: String,
    sound_query: String,
    meaning_query: String,
    count: usize,
    min_votes: VlackuVoteFilter,
    word_types: Vec<String>,
}

impl VlackuDraftState {
    #[requires(true)]
    #[ensures(ret.mode == old(state.mode))]
    #[ensures(ret.count == old(state.count))]
    #[ensures(ret.min_votes == old(state.min_votes))]
    #[expensive_ensures(ret.web_state() == old(state.clone()))]
    pub(super) fn from_state(state: VlackuWebState) -> Self {
        let mut draft = Self {
            mode: state.mode,
            word_query: String::new(),
            rafsi_query: String::new(),
            sound_query: String::new(),
            meaning_query: String::new(),
            count: state.count,
            min_votes: state.min_votes,
            word_types: Vec::new(),
        };
        draft.apply_state(state);
        draft
    }

    #[requires(true)]
    #[ensures(true)]
    fn query_for(&self, mode: VlackuWebMode) -> &str {
        match mode {
            VlackuWebMode::Word => &self.word_query,
            VlackuWebMode::Rafsi => &self.rafsi_query,
            VlackuWebMode::Sound => &self.sound_query,
            VlackuWebMode::Meaning => &self.meaning_query,
        }
    }

    #[requires(true)]
    #[ensures(ret.mode == self.mode)]
    #[ensures(ret.min_votes == self.min_votes)]
    #[ensures(ret.query == self.query_for(self.mode))]
    pub(super) fn web_state(&self) -> VlackuWebState {
        VlackuWebState {
            mode: self.mode,
            query: self.query_for(self.mode).to_owned(),
            count: self.count,
            min_votes: self.min_votes,
            word_types: self.word_types.clone(),
        }
    }

    /// Navigation replaces the active input and retains the other inputs.
    #[requires(true)]
    #[ensures(self.mode == old(state.mode))]
    #[ensures(self.count == old(state.count))]
    #[ensures(self.min_votes == old(state.min_votes))]
    #[expensive_ensures(self.web_state() == old(state.clone()))]
    pub(super) fn apply_state(&mut self, state: VlackuWebState) {
        self.mode = state.mode;
        let query = match state.mode {
            VlackuWebMode::Word => &mut self.word_query,
            VlackuWebMode::Rafsi => &mut self.rafsi_query,
            VlackuWebMode::Sound => &mut self.sound_query,
            VlackuWebMode::Meaning => &mut self.meaning_query,
        };
        *query = state.query;
        self.count = state.count;
        self.min_votes = state.min_votes;
        self.word_types = state.word_types;
    }

    #[requires(true)]
    #[ensures(ret.mode == mode)]
    #[ensures(ret.query == self.query_for(mode))]
    #[ensures(ret.count == VLACKU_WEB_DEFAULT_COUNT)]
    #[ensures(ret.min_votes == self.min_votes)]
    #[ensures(ret.word_types == self.word_types)]
    pub(super) fn select_mode(&self, mode: VlackuWebMode) -> VlackuWebState {
        VlackuWebState {
            mode,
            query: self.query_for(mode).to_owned(),
            count: VLACKU_WEB_DEFAULT_COUNT,
            min_votes: self.min_votes,
            word_types: self.word_types.clone(),
        }
    }
}

/// How the dictionary filter controls are arranged.
///
/// The arrangement is chosen by measuring what each one needs against the room
/// the controls have (see `vlacku_controls_layout_from_probe_fits`), never by a
/// width written down here. `SingleRow` and `SplitRows` keep every control on
/// screen; `Compact` is the arrangement that needs no more than the mode
/// selector and one button, and is what remains when neither of the others fits.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum VlackuControlsLayout {
    /// Mode selector, min-votes stepper and word types on one row.
    SingleRow,
    /// Mode selector and stepper on one row, word types on the next.
    SplitRows,
    /// Mode selector and a Filters button; the other controls are in a dropdown.
    Compact,
}

impl VlackuControlsLayout {
    /// The class the stylesheet arranges the controls by.
    #[requires(true)]
    #[ensures(ret.starts_with("is-"))]
    pub(super) fn class(self) -> &'static str {
        match self {
            Self::SingleRow => "is-single-row",
            Self::SplitRows => "is-split-rows",
            Self::Compact => "is-compact",
        }
    }

    #[requires(true)]
    #[ensures(ret == (self == Self::Compact))]
    pub(super) fn is_compact(self) -> bool {
        self == Self::Compact
    }
}

/// The controls state that outlives the dictionary page.
///
/// It lives in the shell, like the top bar's layout, so that coming back to the
/// page starts from the layout that was last measured instead of from a guess
/// that is corrected one frame later.
#[invariant(true)]
#[derive(Clone, Copy, PartialEq)]
pub(super) struct VlackuControlsState {
    pub(super) layout: Signal<VlackuControlsLayout>,
    /// Whether the dropdown is open. Only meaningful in `Compact`: it is closed
    /// by the transition out of `Compact`.
    pub(super) filters_open: Signal<bool>,
}

impl VlackuControlsState {
    /// The state the shell holds. A new shell starts from the widest arrangement,
    /// with the dropdown closed, until the first measurement says otherwise. This
    /// is a hook, so every later render of the shell gets the same signals back
    /// with whatever they hold by then; it can promise nothing about their values.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn use_new() -> Self {
        Self {
            layout: use_signal(|| VlackuControlsLayout::SingleRow),
            filters_open: use_signal(|| false),
        }
    }

    /// Whether the dropdown is on screen: only the compact layout has one, and a
    /// flag left set in another layout does not open anything. Reads both signals,
    /// so a caller that runs in an effect is re-run when either changes.
    #[requires(true)]
    #[ensures(ret == (self.layout.peek().is_compact() && *self.filters_open.peek()))]
    pub(super) fn dropdown_is_open(&self) -> bool {
        self.layout.read().is_compact() && *self.filters_open.read()
    }

    /// Close the dropdown.
    #[requires(true)]
    #[ensures(!*self.filters_open.peek())]
    pub(super) fn close_filters(&self) {
        let mut open = self.filters_open;
        if *open.peek() {
            open.set(false);
        }
    }
}

/// Whether the controls serve the user or only measure for them.
///
/// The fit probes are hidden copies of the controls, so the same markup is
/// rendered twice; only the live copy may own the ids that other elements point
/// at, and ids must stay unique.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum VlackuControlsRole {
    Live,
    Probe,
}

#[requires(true)]
#[ensures(true)]
#[component]
pub(super) fn VlackuPage(
    vlacku_draft_state: Signal<VlackuDraftState>,
    vlacku_committed_state: Signal<VlackuWebState>,
    jvozba_pane: Signal<VlackuJvozbaPaneState>,
    jvozba_available: Signal<bool>,
    vlacku_controls: VlackuControlsState,
    find: PageFindPresentation,
) -> Element {
    // The layout is decided from boxes the browser has laid out, so it is
    // re-decided whenever those boxes change shape, and once now that there are
    // boxes to measure.
    #[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
    let desktop_mount = use_desktop_mount_id();
    #[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
    let desktop_mount_attr = Some(desktop_mount.to_string());
    #[cfg(not(all(not(target_arch = "wasm32"), feature = "desktop")))]
    let desktop_mount_attr: Option<String> = None;
    #[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
    let desktop_mounted = Some(use_vlacku_controls_observer(desktop_mount, vlacku_controls));
    #[cfg(not(all(not(target_arch = "wasm32"), feature = "desktop")))]
    let desktop_mounted: Option<Callback<()>> = None;
    #[cfg(target_arch = "wasm32")]
    let observe_controls = use_vlacku_controls_observer(vlacku_controls);
    use_effect(move || {
        #[cfg(target_arch = "wasm32")]
        observe_controls();
        schedule_vlacku_controls_layout_measure(vlacku_controls);
    });
    use_vlacku_filters_dismissal(
        vlacku_controls,
        #[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
        desktop_mount,
    );
    // The dropdown belongs to this page: it must not still be open when the
    // page is entered again.
    use_drop(move || vlacku_controls.close_filters());
    let draft_state = vlacku_draft_state.read().web_state();
    let word_type_options = vlacku_word_type_options(&draft_state.word_types);
    let jvozba_available_value = *jvozba_available.read();
    let jvozba_open = jvozba_available_value && jvozba_pane.read().open;
    let shell_class = class_names(
        "dictionary-shell",
        &[
            ("dictionary-jvozba-available", jvozba_available_value),
            ("dictionary-jvozba-hints-active", jvozba_open),
        ],
    );
    rsx! {
        section { class: "spa-page dictionary-page vlacku-page",
            "data-jbotci-mount": desktop_mount_attr,
            onmounted: move |_| {
                if let Some(mounted) = desktop_mounted {
                    mounted.call(());
                }
            },
            h1 { class: "sr-only", "jbotci vlacku" }
            div { class: "{shell_class}",
                { render_vlacku_controls(vlacku_draft_state, vlacku_committed_state, vlacku_controls, &draft_state, &word_type_options) }
                { render_page_find_presentation(&find) }
            }
        }
    }
}

/// Keep the layout decision current for as long as the dictionary page is
/// mounted, and hand back a closure that starts watching the controls once they
/// are in the document.
///
/// The browser build watches the live controls and the probes with a resize
/// observer, so the layout is re-decided in the frame in which any of them changes
/// size.
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn use_vlacku_controls_observer(controls: VlackuControlsState) -> impl Fn() + Copy {
    let mut observer = use_signal(|| None::<ElementResizeObserver>);
    use_drop(move || drop(observer.write().take()));
    let on_resize = use_callback(move |()| update_vlacku_controls_layout_now(controls));
    move || {
        let mut observer = observer;
        let Some(form) = vlacku_controls_form() else {
            drop(observer.write().take());
            return;
        };
        if observer
            .peek()
            .as_ref()
            .is_some_and(|attached| attached.watches(&form))
        {
            return;
        }
        drop(observer.write().take());
        if let Some(attached) = observe_vlacku_controls(form, on_resize) {
            observer.set(Some(attached));
            schedule_vlacku_controls_layout_after_fonts_ready(controls);
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
fn use_vlacku_controls_observer(
    mount: DesktopMountId,
    controls: VlackuControlsState,
) -> Callback<()> {
    use_desktop_page_observer(
        "vlacku-controls",
        mount,
        r#"
        observePageBoxes(bridge, (root) => [
            root.querySelector(".dictionary-form > .dictionary-controls"),
            root.querySelector(".dictionary-form > .vlacku-controls-probes > .is-single-row"),
            root.querySelector(".dictionary-form > .vlacku-controls-probes > .is-split-rows"),
        ]);
        "#,
        move || schedule_vlacku_controls_layout_measure(controls),
    )
}

/// Dismiss the dropdown on what happens elsewhere on the page, for as long as it
/// is open.
///
/// The listeners (see `VlackuFiltersDismissal`) exist only while the dropdown is
/// on screen: they are installed when it opens and removed when it closes, when
/// the layout leaves `Compact` (which closes it), and when the page goes away.
#[requires(true)]
#[ensures(true)]
#[cfg(any(target_arch = "wasm32", not(feature = "desktop")))]
pub(super) fn use_vlacku_filters_dismissal(controls: VlackuControlsState) {
    let mut dismissal = use_signal(|| None::<VlackuFiltersDismissal>);
    #[cfg(target_arch = "wasm32")]
    let install = use_vlacku_filter_handlers(controls);
    #[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
    let install = move || install_vlacku_filters_dismissal(controls);
    use_effect(move || {
        let open = controls.dropdown_is_open();
        let installed = dismissal.peek().is_some();
        if open && !installed {
            dismissal.set(install());
        } else if !open && installed {
            // Dropping the value removes the listeners.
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
pub(super) fn use_vlacku_filters_dismissal(controls: VlackuControlsState, mount: DesktopMountId) {
    let slot = use_desktop_bridge_slot();
    use_effect(move || {
        if controls.dropdown_is_open() {
            mount_vlacku_filters_dismissal(slot, mount, controls);
        } else {
            clear_desktop_bridge(slot);
        }
    });
}

/// Whether any dictionary filter differs from what a fresh page starts with.
///
/// The Filters button hides the filters, and a hidden filter still changes the
/// results, so the button has to say so.
#[requires(true)]
#[ensures(ret == (state.min_votes != VlackuVoteFilter::default() || !state.word_types.is_empty()))]
pub(super) fn vlacku_filters_changed(state: &VlackuWebState) -> bool {
    state.min_votes != VlackuVoteFilter::default() || !state.word_types.is_empty()
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_vlacku_controls(
    mut vlacku_draft_state: Signal<VlackuDraftState>,
    vlacku_committed_state: Signal<VlackuWebState>,
    controls: VlackuControlsState,
    state: &VlackuWebState,
    word_type_options: &[VlackuWordTypeOption],
) -> Element {
    let layout = *controls.layout.read();
    // The dropdown only exists in `Compact`; the state is also cleared when the
    // layout leaves `Compact`, but a stale flag must never open a panel in the
    // other layouts, where the panel is part of the row.
    let filters_open = controls.dropdown_is_open();
    let controls_class = format!("dictionary-controls {}", layout.class());
    rsx! {
        div { class: "dictionary-form",
            div { class: "{controls_class}",
                { render_vlacku_mode_selector(vlacku_draft_state, vlacku_committed_state, state.mode) }
                if layout.is_compact() {
                    { render_vlacku_filters_button(controls, filters_open, vlacku_filters_changed(state)) }
                }
                { render_vlacku_filter_panel(vlacku_draft_state, vlacku_committed_state, state, word_type_options, layout, VlackuControlsRole::Live, filters_open) }
            }
            div { class: "dictionary-query-row",
                input {
                    class: "query-input",
                    r#type: "search",
                    aria_label: "Dictionary query",
                    placeholder: vlacku_query_placeholder(state.mode),
                    spellcheck: "false",
                    value: "{state.query}",
                    oninput: move |event| {
                        let mut next = vlacku_draft_state.read().web_state();
                        next.query = event.value();
                        next.count = VLACKU_WEB_DEFAULT_COUNT;
                        vlacku_draft_state.write().apply_state(next.clone());
                        schedule_vlacku_search_commit(
                            vlacku_committed_state,
                            next,
                            VLACKU_SEARCH_DEBOUNCE_MS,
                        );
                    },
                }
            }
            { render_vlacku_controls_probes(vlacku_draft_state, vlacku_committed_state, state, word_type_options) }
        }
    }
}

/// The hidden copies of the controls that the layout is measured with.
///
/// Each probe is the controls laid out in one candidate arrangement and sized to
/// what they need (`max-content`), so comparing a probe's width with the room the
/// live controls have decides the arrangement from the real font, text zoom and
/// platform with no width written down anywhere. `Compact` needs no probe: it is
/// the arrangement that is used when neither of the others fits.
#[requires(true)]
#[ensures(true)]
pub(super) fn render_vlacku_controls_probes(
    vlacku_draft_state: Signal<VlackuDraftState>,
    vlacku_committed_state: Signal<VlackuWebState>,
    state: &VlackuWebState,
    word_type_options: &[VlackuWordTypeOption],
) -> Element {
    rsx! {
        div { class: "vlacku-controls-probes", aria_hidden: "true",
            for layout in [VlackuControlsLayout::SingleRow, VlackuControlsLayout::SplitRows] {
                div { key: "{layout.class()}", class: "dictionary-controls vlacku-controls-probe {layout.class()}",
                    { render_vlacku_mode_selector(vlacku_draft_state, vlacku_committed_state, state.mode) }
                    { render_vlacku_filter_panel(vlacku_draft_state, vlacku_committed_state, state, word_type_options, layout, VlackuControlsRole::Probe, false) }
                }
            }
        }
    }
}

/// The search mode selector: two bracket groups of two buttons.
///
/// Each bracket label shares a group box with its pair of buttons, so the
/// selector can wrap between the two groups while keeping each label centered
/// over its pair. Both buttons in a pair reserve the bold width of both labels,
/// so they keep equal widths on one row and wrap inside the group only when the
/// group alone is wider than the available space.
#[requires(true)]
#[ensures(true)]
pub(super) fn render_vlacku_mode_selector(
    vlacku_draft_state: Signal<VlackuDraftState>,
    vlacku_committed_state: Signal<VlackuWebState>,
    current: VlackuWebMode,
) -> Element {
    rsx! {
        div { class: "dictionary-mode-control",
            div { class: "mode-toggle-row",
                div { class: "mode-selector-wrap vlacku-mode-selector", role: "group", aria_label: "Dictionary search mode",
                    div { class: "mode-bracket-group is-similar",
                        span { class: "mode-bracket-label is-similar", aria_hidden: "true", "similar" }
                        div { class: "mode-toggle-subgroup is-similar",
                            { render_vlacku_mode_button(vlacku_draft_state, vlacku_committed_state, current, VlackuWebMode::Meaning, "meaning", "sound", false) }
                            { render_vlacku_mode_button(vlacku_draft_state, vlacku_committed_state, current, VlackuWebMode::Sound, "sound", "meaning", false) }
                        }
                    }
                    div { class: "mode-bracket-group is-exact",
                        span { class: "mode-bracket-label is-exact", aria_hidden: "true", "exact" }
                        div { class: "mode-toggle-subgroup is-exact",
                            { render_vlacku_mode_button(vlacku_draft_state, vlacku_committed_state, current, VlackuWebMode::Word, "word", "rafsi", false) }
                            { render_vlacku_mode_button(vlacku_draft_state, vlacku_committed_state, current, VlackuWebMode::Rafsi, "rafsi", "word", false) }
                        }
                    }
                }
            }
        }
    }
}

/// The one copy of the min-votes stepper and the word-type grid.
///
/// Outside `Compact` the stylesheet makes the panel `display: contents`, so its
/// children are laid out as part of the controls row; in `Compact` it is the
/// dropdown. Keeping one element for both means the controls exist once, with
/// unique ids and one tab order.
///
/// The dropdown shows the word types first and the stepper below them, so that
/// is also the order of the elements: tabbing must visit the controls in the
/// order they are shown in.
#[requires(true)]
#[ensures(true)]
pub(super) fn render_vlacku_filter_panel(
    vlacku_draft_state: Signal<VlackuDraftState>,
    vlacku_committed_state: Signal<VlackuWebState>,
    state: &VlackuWebState,
    word_type_options: &[VlackuWordTypeOption],
    layout: VlackuControlsLayout,
    role: VlackuControlsRole,
    open: bool,
) -> Element {
    let panel_class = if open {
        "dictionary-filter-panel is-open"
    } else {
        "dictionary-filter-panel"
    };
    let panel_id = (role == VlackuControlsRole::Live).then_some(VLACKU_FILTER_PANEL_ID);
    rsx! {
        div {
            class: "{panel_class}",
            id: panel_id,
            role: "group",
            aria_label: "Dictionary filters",
            if layout.is_compact() {
                { render_vlacku_word_type_controls(vlacku_draft_state, vlacku_committed_state, word_type_options) }
                { render_vlacku_vote_filter(vlacku_draft_state, vlacku_committed_state, state.min_votes, role) }
            } else {
                { render_vlacku_vote_filter(vlacku_draft_state, vlacku_committed_state, state.min_votes, role) }
                div { class: "vote-filter-divider", aria_hidden: "true" }
                { render_vlacku_word_type_controls(vlacku_draft_state, vlacku_committed_state, word_type_options) }
            }
        }
    }
}

/// The id of the live filter panel, which the Filters button controls.
pub(super) const VLACKU_FILTER_PANEL_ID: &str = "vlacku-filter-panel";

#[requires(true)]
#[ensures(true)]
pub(super) fn render_vlacku_filters_button(
    controls: VlackuControlsState,
    open: bool,
    changed: bool,
) -> Element {
    let label = if changed {
        "Filters (changed)"
    } else {
        "Filters"
    };
    let mut filters_open = controls.filters_open;
    rsx! {
        button {
            class: "filters-button",
            r#type: "button",
            aria_label: "{label}",
            aria_expanded: if open { "true" } else { "false" },
            aria_controls: VLACKU_FILTER_PANEL_ID,
            title: "{label}",
            onclick: move |_| filters_open.set(!open),
            svg {
                class: "filters-icon",
                "viewBox": "0 0 16 16",
                "aria-hidden": "true",
                fill: "none",
                stroke: "currentColor",
                stroke_width: "1.5",
                stroke_linecap: "round",
                path { d: "M2 4h7M13 4h1M2 8h2M8 8h6M2 12h8M14 12h0" }
                circle { cx: "11", cy: "4", r: "1.6" }
                circle { cx: "6", cy: "8", r: "1.6" }
                circle { cx: "12", cy: "12", r: "1.6" }
            }
            if changed {
                span { class: "filters-badge", aria_hidden: "true" }
            }
        }
    }
}

#[requires(!label.is_empty() && !peer_label.is_empty())]
#[ensures(true)]
pub(super) fn render_vlacku_mode_button(
    mut vlacku_draft_state: Signal<VlackuDraftState>,
    mut vlacku_committed_state: Signal<VlackuWebState>,
    current: VlackuWebMode,
    mode: VlackuWebMode,
    label: &'static str,
    peer_label: &'static str,
    disabled: bool,
) -> Element {
    rsx! {
        button {
            class: vlacku_mode_class(current == mode),
            r#type: "button",
            disabled,
            title: vlacku_mode_title(mode, disabled),
            aria_pressed: pressed_attr(current == mode),
            // The stylesheet reserves the bold width of both labels in the pair,
            // so selecting a mode never changes width and a flex-wrapping pair
            // keeps equal button widths on one row.
            "data-label": label,
            "data-peer-label": peer_label,
            onclick: move |_| {
                if !disabled {
                    let next = vlacku_draft_state.read().select_mode(mode);
                    set_vlacku_state_immediate(
                        &mut vlacku_draft_state,
                        &mut vlacku_committed_state,
                        next,
                    );
                }
            },
            "{label}"
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_vlacku_word_type_controls(
    vlacku_draft_state: Signal<VlackuDraftState>,
    vlacku_committed_state: Signal<VlackuWebState>,
    options: &[VlackuWordTypeOption],
) -> Element {
    rsx! {
        div { class: "word-type-grid", aria_label: "Word type filters",
            div { class: "word-type-divider", aria_hidden: "true" }
            div { class: "word-type-cell word-type-cell-brivla",
                { render_word_type_filter_value(vlacku_draft_state, vlacku_committed_state, options, "brivla") }
            }
            div { class: "word-type-cell word-type-cell-gismu",
                { render_word_type_filter_value(vlacku_draft_state, vlacku_committed_state, options, "gismu") }
            }
            div { class: "word-type-cell word-type-cell-cmavo",
                { render_word_type_filter_value(vlacku_draft_state, vlacku_committed_state, options, "cmavo") }
            }
            div { class: "word-type-cell word-type-cell-letteral",
                { render_word_type_filter_value(vlacku_draft_state, vlacku_committed_state, options, "letteral") }
            }
            div { class: "word-type-cell word-type-cell-fuhivla",
                { render_word_type_filter_value(vlacku_draft_state, vlacku_committed_state, options, "fu'ivla") }
            }
            div { class: "word-type-cell word-type-cell-lujvo",
                { render_word_type_filter_value(vlacku_draft_state, vlacku_committed_state, options, "lujvo") }
            }
            div { class: "word-type-cell word-type-cell-cmevla",
                { render_word_type_filter_value(vlacku_draft_state, vlacku_committed_state, options, "cmevla") }
            }
            div { class: "word-type-cell word-type-cell-phrase",
                { render_word_type_filter_value(vlacku_draft_state, vlacku_committed_state, options, "phrase") }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_word_type_filter_value(
    vlacku_draft_state: Signal<VlackuDraftState>,
    vlacku_committed_state: Signal<VlackuWebState>,
    options: &[VlackuWordTypeOption],
    value: &'static str,
) -> Element {
    if let Some(option) = options.iter().find(|option| option.value == value) {
        render_word_type_filter(vlacku_draft_state, vlacku_committed_state, option)
    } else {
        rsx! {}
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_word_type_filter(
    mut vlacku_draft_state: Signal<VlackuDraftState>,
    mut vlacku_committed_state: Signal<VlackuWebState>,
    option: &VlackuWordTypeOption,
) -> Element {
    let value = option.value.clone();
    let is_parent = value == "brivla";
    let filter_class = class_names(
        "compact-check",
        &[
            ("is-selected", option.selected),
            ("is-indeterminate", option.indeterminate),
        ],
    );
    rsx! {
        label {
            class: "{filter_class}",
            input {
                r#type: "checkbox",
                checked: option.selected,
                "data-brivla-toggle": if is_parent { "1" } else { "0" },
                "data-brivla-member": if option.section == VlackuWordTypeSection::Brivla && !is_parent { "1" } else { "0" },
                onchange: move |_| toggle_vlacku_word_type(
                    &mut vlacku_draft_state,
                    &mut vlacku_committed_state,
                    &value,
                ),
            }
            span { class: "vlacku-filter-label", "{option.label}" }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_dictionary_info(info: &VlackuDictionaryInfo) -> Element {
    rsx! {
        section { class: "dictionary-info-report",
            p { class: "dictionary-info-lede",
                "Serving dictionary entries from "
                a {
                    href: "https://lensisku.lojban.org",
                    title: "Open Lensisku",
                    "Lensisku"
                }
                " as of "
                time {
                    datetime: "{info.lensisku_created_at}",
                    "{info.lensisku_created_date}"
                }
                "."
            }
            ul { class: "dictionary-info-list",
                for node in info.count_tree.iter() {
                    { render_dictionary_count_node(node) }
                }
            }
            div { class: "dictionary-info-total",
                span { class: "dictionary-info-count-label", "total" }
                span { class: "dictionary-info-count-leader", aria_hidden: "true" }
                span { class: "dictionary-info-count-value", "{info.total_count}" }
            }
        }
    }
}

#[requires(!class_name.is_empty())]
#[ensures(true)]
pub(super) fn render_text_route_link(
    class_name: &str,
    href: &str,
    base_path: &str,
    label: &str,
) -> Element {
    if let Some(route) = jbotci_route_from_href(base_path, href) {
        rsx! {
            Link {
                class: "{class_name}",
                to: route,
                "{label}"
            }
        }
    } else {
        rsx! {
            a {
                class: "{class_name}",
                href: "{href}",
                "{label}"
            }
        }
    }
}

/// A searchable label that links to an app route, or to `href` when it is
/// not one.
#[requires(!class_name.is_empty())]
#[ensures(true)]
pub(super) fn page_find_route_link(
    child: PageFindNode,
    class_name: &str,
    href: impl Into<String>,
    base_path: &str,
) -> PageFindNode {
    let class_name = class_name.to_owned();
    let href = href.into();
    match jbotci_route_from_href(base_path, &href) {
        Some(route) => page_find_wrap(child, move |children| {
            rsx! {
                Link { class: "{class_name}", to: route.clone(), {children} }
            }
        }),
        None => page_find_wrap(child, move |children| {
            rsx! {
                a { class: "{class_name}", href: "{href}", {children} }
            }
        }),
    }
}

/// A dictionary word in its orthography, linked to its dictionary entry, with
/// its tooltip card. The card copies text that find does not search.
#[requires(!host_class.is_empty())]
#[ensures(true)]
pub(super) fn dictionary_word_link_view(
    host_class: &'static str,
    word: &str,
    base_path: &str,
    orthography: GentufaOrthography,
) -> PageFindNode {
    if word.is_empty() {
        return page_find_empty();
    }
    let href = vlacku_word_href(base_path, word);
    let tooltip = dictionary_tooltip_for_word(base_path, word);
    let tooltip_base_path = base_path.to_owned();
    let tooltip_href = href.clone();
    page_find_wrap(
        page_find_seq(vec![
            page_find_route_link(
                page_find_text(display_lojban_text(orthography, word)),
                "dictionary-word-link",
                href,
                base_path,
            ),
            page_find_excluded(PageFindExclusion::Tooltip, move || match &tooltip {
                Some(card) => render_dictionary_tooltip(
                    card,
                    TooltipHeadwordTrigger::for_link(&tooltip_base_path, &tooltip_href, card),
                    &tooltip_base_path,
                    orthography,
                ),
                None => rsx! {},
            }),
        ]),
        move |children| rsx! { span { class: host_class, {children} } },
    )
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_dictionary_count_node(node: &VlackuDictionaryCountNode) -> Element {
    rsx! {
        li { class: "dictionary-info-count-item",
            div { class: "dictionary-info-count-row",
                span { class: "dictionary-info-count-label", "{node.label}" }
                span { class: "dictionary-info-count-leader", aria_hidden: "true" }
                span { class: "dictionary-info-count-value", "{node.count}" }
            }
            if !node.children.is_empty() {
                ul { class: "dictionary-info-list dictionary-info-sublist",
                    for child in node.children.iter() {
                        { render_dictionary_count_node(child) }
                    }
                }
            }
        }
    }
}

mod headword_trigger {
    use bityzba::{invariant, requires};

    use super::{DictionaryTooltipCard, WebRoute, jbotci_route_from_href};

    /// How the control that opened a card relates to the top headword.
    ///
    /// The flag is private. Rust gives every enum variant the enum's visibility,
    /// so a visible enum lets a caller claim a link to the headword with no
    /// check. `for_link` sets the flag only when the router reads `trigger_href`
    /// as this card's own word page. The headword then stays plain. Every other
    /// control uses `not_link_to_headword`, and the headword is a link.
    #[invariant(true)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct TooltipHeadwordTrigger {
        link_to_headword: bool,
    }

    impl TooltipHeadwordTrigger {
        /// A link to this card's word page when the router reads `trigger_href` as that page.
        #[requires(true)]
        #[ensures(true)]
        pub(crate) fn for_link(
            base_path: &str,
            trigger_href: &str,
            card: &DictionaryTooltipCard,
        ) -> Self {
            Self {
                link_to_headword: jbotci_route_from_href(base_path, trigger_href).is_some_and(
                    |route| match &route.web_route {
                        WebRoute::Vlacku(state) => {
                            jbotci_web_core::vlacku_state_is_unfiltered_word_page(state, &card.word)
                        }
                        _ => false,
                    },
                ),
            }
        }

        /// The control does not open this card's word page.
        #[requires(true)]
        #[ensures(!ret.link_to_headword)]
        pub(crate) fn not_link_to_headword() -> Self {
            Self {
                link_to_headword: false,
            }
        }

        /// True when the control opens this card's own word page.
        #[requires(true)]
        #[ensures(ret == self.link_to_headword)]
        pub(crate) fn is_link_to_headword(&self) -> bool {
            self.link_to_headword
        }
    }
}

pub(super) use headword_trigger::TooltipHeadwordTrigger;

/// Render one dictionary hover card.
///
/// `trigger` applies only to the top headword.
/// Decomposition chips and component headwords are links for either value.
#[requires(true)]
#[ensures(true)]
pub(super) fn render_dictionary_tooltip(
    card: &DictionaryTooltipCard,
    trigger: TooltipHeadwordTrigger,
    base_path: &str,
    orthography: GentufaOrthography,
) -> Element {
    if card.components.is_empty() {
        return render_dictionary_tooltip_card(
            card,
            trigger,
            base_path,
            orthography,
            "rich-dictionary-tooltip",
        );
    }
    rsx! {
        span { class: "rich-dictionary-tooltip dictionary-tooltip-stack", role: "tooltip",
            { render_dictionary_tooltip_card(card, trigger, base_path, orthography, "tooltip-stack-card") }
            for component in &card.components {
                { render_dictionary_tooltip_card(&component.card, TooltipHeadwordTrigger::not_link_to_headword(), base_path, orthography, "tooltip-stack-card") }
            }
        }
    }
}

/// Render one card in a hover stack.
///
/// The top headword stays plain only when `trigger` is a link to this card's word page.
/// Decomposition chips are always links. A chip keeps its border and shows the rafsi and the source word.
#[requires(!class_name.is_empty())]
#[ensures(true)]
pub(super) fn render_dictionary_tooltip_card(
    card: &DictionaryTooltipCard,
    trigger: TooltipHeadwordTrigger,
    base_path: &str,
    orthography: GentufaOrthography,
    class_name: &str,
) -> Element {
    let plain_headword = trigger.is_link_to_headword();
    let display_word =
        display_lojban_text_if(orthography, &card.display_word, !card.invalid_lojban_word);
    rsx! {
        span { class: "{class_name}", role: "tooltip",
            span { class: "tooltip-word-line",
                span { class: "tooltip-headword",
                    if plain_headword {
                        span { class: "tooltip-word", "{display_word}" }
                    } else {
                        { render_text_route_link("tooltip-word", &card.href, base_path, &display_word) }
                    }
                    if let Some(ipa) = &card.ipa {
                        span { class: "tooltip-ipa", "/{ipa}/" }
                    }
                }
                span { class: "tooltip-head-tags",
                    if let Some((word_type, word_type_key)) = card.word_type.as_deref().zip(card.word_type_key.as_deref()) {
                        span { class: word_type_tag_class(word_type_key), "{word_type}" }
                    }
                    if let Some(selmaho) = &card.selmaho {
                        span { class: "dictionary-meta-segment dictionary-selmaho-tag",
                            em { "{selmaho}" }
                        }
                    }
                }
            }
            if card.invalid_lojban_word {
                span { class: "tooltip-notes", "{jbotci_search::vlacku::INVALID_LOJBAN_WORD_CARD_MESSAGE}" }
            }
            if !card.decomposition.is_empty() {
                span { class: "tooltip-row tooltip-decomposition",
                    span { class: "tooltip-label", "decomposition" }
                    span { class: "tooltip-decomposition-pieces",
                        for piece in card.decomposition.iter().filter(|piece| piece.kind != VlackuCompositionPieceKind::Hyphen) {
                            { render_tooltip_composition_piece(piece, base_path, orthography) }
                        }
                    }
                }
            }
            if !card.definition.is_empty() {
                span { class: "tooltip-copy",
                    { render_tooltip_inline_spans(&card.definition, base_path, orthography) }
                }
            }
            if !card.glosses.is_empty() {
                span { class: "tooltip-chip-row tooltip-glosses",
                    for gloss in card.glosses.iter() {
                        span { class: "tooltip-chip", "{gloss}" }
                    }
                }
            }
            if !card.notes.is_empty() {
                span { class: "tooltip-notes",
                    { render_tooltip_inline_spans(&card.notes, base_path, orthography) }
                }
            }
            { render_page_find_node(&dictionary_explanations(&card.word, base_path, orthography), &PageFindPaint::default()) }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_reference_tooltip(
    tooltip: &ReferenceTooltip,
    base_path: &str,
    orthography: GentufaOrthography,
) -> Element {
    rsx! {
        span { id: "reference-tooltip-overlay", class: "rich-reference-tooltip-stack reference-tooltip-overlay", role: "dialog",
            aria_label: "Reference card",
            tabindex: "0",
            onclick: move |event| event.stop_propagation(),
            if let Some(card) = &tooltip.card {
                { render_reference_dictionary_card(card, tooltip, base_path, orthography) }
                for component in &card.components {
                    { render_dictionary_tooltip_card(&component.card, TooltipHeadwordTrigger::not_link_to_headword(), base_path, orthography, "rich-dictionary-tooltip reference-component-card") }
                }
            } else if let Some(word) = &tooltip.missing_word {
                {
                    let display_word = display_lojban_text(orthography, word);
                    let href = vlacku_word_href(base_path, word);
                    rsx! {
                        span { class: "rich-dictionary-tooltip reference-missing-card",
                            span { class: "tooltip-word-line",
                                span { class: "tooltip-headword",
                                    { render_text_route_link("tooltip-word", &href, base_path, &display_word) }
                                }
                            }
                            span { class: "tooltip-copy",
                                "No dictionary card available."
                            }
                        }
                    }
                }
            }
            for row in tooltip.rows.iter() {
                { render_reference_tooltip_row(row, orthography) }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_reference_dictionary_card(
    card: &DictionaryTooltipCard,
    tooltip: &ReferenceTooltip,
    base_path: &str,
    orthography: GentufaOrthography,
) -> Element {
    let display_word =
        display_lojban_text_if(orthography, &card.display_word, !card.invalid_lojban_word);
    rsx! {
        span { class: "rich-dictionary-tooltip reference-definition-card",
            span { class: "tooltip-word-line",
                span { class: "tooltip-headword",
                    { render_text_route_link("tooltip-word", &card.href, base_path, &display_word) }
                    if let Some(ipa) = &card.ipa {
                        span { class: "tooltip-ipa", "/{ipa}/" }
                    }
                }
                span { class: "tooltip-head-tags",
                    if let Some((word_type, word_type_key)) = card.word_type.as_deref().zip(card.word_type_key.as_deref()) {
                        span { class: word_type_tag_class(word_type_key), "{word_type}" }
                    }
                    if let Some(selmaho) = &card.selmaho {
                        span { class: "dictionary-meta-segment dictionary-selmaho-tag",
                            em { "{selmaho}" }
                        }
                    }
                }
            }
            if card.invalid_lojban_word {
                span { class: "tooltip-notes", "{jbotci_search::vlacku::INVALID_LOJBAN_WORD_CARD_MESSAGE}" }
            }
            if !card.decomposition.is_empty() {
                span { class: "tooltip-row tooltip-decomposition",
                    span { class: "tooltip-label", "decomposition" }
                    span { class: "tooltip-decomposition-pieces",
                        for piece in card.decomposition.iter().filter(|piece| piece.kind != VlackuCompositionPieceKind::Hyphen) {
                            { render_tooltip_composition_piece(piece, base_path, orthography) }
                        }
                    }
                }
            }
            if !tooltip.definition.is_empty() {
                span { class: "tooltip-copy",
                    { render_reference_tooltip_inline_spans(&tooltip.definition, base_path, orthography) }
                }
            }
            if !card.glosses.is_empty() {
                span { class: "tooltip-chip-row tooltip-glosses",
                    for gloss in card.glosses.iter() {
                        span { class: "tooltip-chip", "{gloss}" }
                    }
                }
            }
            if !tooltip.notes.is_empty() {
                span { class: "tooltip-notes",
                    { render_reference_tooltip_inline_spans(&tooltip.notes, base_path, orthography) }
                }
            }
            { render_page_find_node(&dictionary_explanations(&card.word, base_path, orthography), &PageFindPaint::default()) }
        }
    }
}

/// A word inside reference-card text is a real link.
/// A span that only stores `data-href` has no click handler, so the word cannot be opened.
#[requires(true)]
#[ensures(true)]
pub(super) fn render_reference_tooltip_inline_spans(
    spans: &[ReferenceTooltipInline],
    base_path: &str,
    orthography: GentufaOrthography,
) -> Element {
    rsx! {
        for span in spans.iter() {
            {
                match span.as_data() {
                    data!(ReferenceTooltipInline::Text(text)) => rsx! { "{text}" },
                    data!(ReferenceTooltipInline::Math(math)) => render_vlacku_math(math),
                    data!(ReferenceTooltipInline::WordRef { label, href, .. }) => {
                        let resolved_href = resolved_href_with_base_path(base_path, href);
                        let display_label = display_lojban_text(orthography, label);
                        rsx! {
                            { render_text_route_link("tooltip-inline-link", &resolved_href, base_path, &display_label) }
                        }
                    }
                    data!(ReferenceTooltipInline::IndexedPlace { text, highlighted, .. }) => {
                        let class = if *highlighted {
                            "tooltip-indexed-place is-highlighted"
                        } else {
                            "tooltip-indexed-place"
                        };
                        rsx! {
                            span { class: "{class}", "{text}" }
                        }
                    }
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_reference_tooltip_row(
    row: &ReferenceTooltipRow,
    orthography: GentufaOrthography,
) -> Element {
    let view = reference_tooltip_row_view_model(row, orthography);
    rsx! {
        span { class: "reference-resolution-tooltip",
            span { class: "reference-row-symbol reference-row-base",
                { render_reference_base_label(&row.label, orthography) }
            }
            if let Some(slot) = view.slot_text.as_deref() {
                span { class: "reference-row-symbol", "⟨" }
                span { class: "reference-row-slot", "{slot}" }
                span { class: "reference-row-symbol", "⟩" }
            }
            span { class: "reference-row-symbol reference-row-arrow", "→" }
            span { class: "reference-row-target", "{view.target_text}" }
        }
    }
}

#[invariant(self.slot_text.as_ref().map_or(true, |slot| !slot.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ReferenceTooltipRowViewModel {
    pub(super) slot_text: Option<String>,
    pub(super) target_text: String,
}

#[requires(true)]
#[ensures(ret.target_text == row.target_text)]
pub(super) fn reference_tooltip_row_view_model(
    row: &ReferenceTooltipRow,
    orthography: GentufaOrthography,
) -> ReferenceTooltipRowViewModel {
    new!(ReferenceTooltipRowViewModel {
        slot_text: row
            .label
            .slot
            .as_ref()
            .map(|slot| reference_slot_display_text(slot, orthography)),
        target_text: row.target_text.clone(),
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_reference_base_label(
    label: &ReferenceLabel,
    orthography: GentufaOrthography,
) -> Element {
    let stem = reference_stem_display_text(label, orthography);
    rsx! {
        span { class: "spa-cll-math reference-row-base-math",
            math { class: "math-var", display: "inline",
                if let Some(occurrence) = label.occurrence {
                    msub {
                        mi { "{stem}" }
                        mtext { "{occurrence}" }
                    }
                } else {
                    mi { "{stem}" }
                }
            }
        }
    }
}

/// A word inside tooltip text is always a link.
/// The headword and the decomposition chips are drawn by the card renderer.
#[requires(true)]
#[ensures(true)]
pub(super) fn render_tooltip_inline_spans(
    spans: &[VlackuInline],
    base_path: &str,
    orthography: GentufaOrthography,
) -> Element {
    rsx! {
        for span in spans.iter() {
            {
                match span.as_data() {
                    data!(VlackuInline::Text(text)) => rsx! { "{text}" },
                    data!(VlackuInline::Math(math)) => render_vlacku_math(math),
                    data!(VlackuInline::WordRef { label, href, .. }) => {
                        let resolved_href = resolved_href_with_base_path(base_path, href);
                        let display_label = display_lojban_text(orthography, label);
                        rsx! {
                            { render_text_route_link("tooltip-inline-link", &resolved_href, base_path, &display_label) }
                        }
                    }
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_copy_icon() -> Element {
    rsx! {
        svg {
            class: "dictionary-copy-icon",
            "viewBox": "0 0 24 24",
            "aria-hidden": "true",
            path {
                d: "M8 7h9a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V9a2 2 0 0 1 2-2zM5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1",
                fill: "none",
                stroke: "currentColor",
                stroke_width: "2",
                stroke_linecap: "round",
                stroke_linejoin: "round",
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(inline_js = r#"
export function jbotciCopyTextToClipboard(text) {
  const value = String(text ?? "");
  const fallback = () => {
    // Selecting the text area takes the focus. It goes back afterwards, so
    // a copy leaves the keyboard where it was, for example inside a popup.
    const focused = document.activeElement;
    const textarea = document.createElement("textarea");
    textarea.value = value;
    textarea.setAttribute("readonly", "");
    textarea.style.position = "fixed";
    textarea.style.left = "-10000px";
    textarea.style.top = "0";
    document.body.appendChild(textarea);
    textarea.select();
    try {
      document.execCommand("copy");
    } finally {
      textarea.remove();
      if (focused instanceof HTMLElement || focused instanceof SVGElement) {
        focused.focus({ preventScroll: true });
      }
    }
  };

  if (navigator.clipboard?.writeText) {
    navigator.clipboard.writeText(value).catch(fallback);
  } else {
    fallback();
  }
}
"#)]
extern "C" {
    #[wasm_bindgen(js_name = jbotciCopyTextToClipboard)]
    fn js_copy_text_to_clipboard(text: &str);
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn copy_text_to_clipboard(text: &str) {
    js_copy_text_to_clipboard(text);
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn copy_text_to_clipboard(text: &str) {
    let _ = copy_text_to_clipboard_result(text);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) fn copy_text_to_clipboard_result(text: &str) -> Result<(), String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|error| error.to_string())?;
    clipboard
        .set_text(text.to_owned())
        .map_err(|error| error.to_string())
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_some())]
pub(super) fn copy_text_to_clipboard_result(_text: &str) -> Result<(), String> {
    Err("Native clipboard is not available for this platform yet.".to_owned())
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn vlacku_author_credit_text(author: &VlackuWebAuthor) -> String {
    match author.realname.as_deref() {
        Some(realname) if !realname.trim().is_empty() => {
            format!("by {} ({realname})", author.username)
        }
        _ => format!("by {}", author.username),
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn word_type_tag_class(word_type_key: &str) -> String {
    format!(
        "dictionary-meta-segment dictionary-word-type-tag {}",
        vlacku_word_type_tag_class(word_type_key)
    )
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn vlacku_word_type_tag_class(word_type_key: &str) -> &'static str {
    match word_type_key {
        "gismu" | "experimental-gismu" => "is-gismu",
        "lujvo" | "zei-lujvo" | "obsolete-zei-lujvo" => "is-lujvo",
        "cmevla" | "obsolete-cmevla" => "is-cmevla",
        "fu'ivla" | "obsolete-fu'ivla" => "is-fuhivla",
        "cmavo" | "cmavo-compound" | "experimental-cmavo" | "obsolete-cmavo" => "is-cmavo",
        "letteral" | "bu-letteral" => "is-letteral",
        _ => "is-other",
    }
}

/// A decomposition chip is a link to the source word of the rafsi.
///
/// One ordinary source makes the whole chip the link. The chip keeps its border.
/// A fu'ivla piece, or a piece with several sources, links each source word.
#[requires(true)]
#[ensures(true)]
fn render_tooltip_composition_piece(
    piece: &VlackuCompositionPiece,
    base_path: &str,
    orthography: GentufaOrthography,
) -> Element {
    let display_surface = display_lujvo_fragment(
        orthography,
        &piece.display_surface,
        LujvoFragmentKind::Rafsi,
    );
    let is_fuivla = piece.kind == VlackuCompositionPieceKind::FuivlaRafsi;
    if !is_fuivla && let [source] = piece.sources.as_slice() {
        let display_source = display_lojban_text(orthography, &source.word);
        return if let Some(route) = jbotci_route_from_href(base_path, &source.href) {
            rsx! {
                Link { class: "tooltip-rafsi-piece", to: route,
                    span { class: "tooltip-rafsi-surface", "{display_surface}" }
                    span { class: "tooltip-rafsi-source", "{display_source}" }
                }
            }
        } else {
            rsx! {
                a { class: "tooltip-rafsi-piece", href: "{source.href}",
                    span { class: "tooltip-rafsi-surface", "{display_surface}" }
                    span { class: "tooltip-rafsi-source", "{display_source}" }
                }
            }
        };
    }
    rsx! {
        span { class: "tooltip-rafsi-piece",
            span { class: "tooltip-rafsi-surface", "{display_surface}" }
            if is_fuivla {
                small { "fu'ivla rafsi" }
            }
            for source in &piece.sources {
                {
                    let display_source = display_lojban_text(orthography, &source.word);
                    rsx! { { render_text_route_link("tooltip-rafsi-source", &source.href, base_path, &display_source) } }
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(!ret.is_empty() || href.is_empty())]
pub(super) fn resolved_href_with_base_path(base_path: &str, href: &str) -> String {
    if href.starts_with('/') {
        format!("{}{}", base_path.trim_end_matches('/'), href)
    } else {
        href.to_owned()
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_vlacku_math(math: &VlackuMath) -> Element {
    rsx! {
        span { class: "spa-cll-math", dangerous_inner_html: "{math.markup}" }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_vlacku_jvozba_pane(
    mut jvozba_pane: Signal<VlackuJvozbaPaneState>,
    orthography: GentufaOrthography,
) -> Element {
    let pane = jvozba_pane.read().clone();
    rsx! {
        aside {
            class: "dictionary-jvozba-pane",
            "data-jvozba-open": if pane.open { "1" } else { "0" },
            "data-jvozba-pane": "1",
            button {
                class: "dictionary-jvozba-tab",
                r#type: "button",
                aria_expanded: if pane.open { "true" } else { "false" },
                aria_controls: "dictionary-jvozba-body",
                "data-jvozba-toggle": "1",
                onclick: move |_| {
                    let mut next = jvozba_pane.read().clone();
                    next.open = !next.open;
                    set_vlacku_jvozba_pane(&mut jvozba_pane, next);
                },
                "jvozba"
            }
            section {
                class: "dictionary-jvozba-body",
                id: "dictionary-jvozba-body",
                "data-jvozba-body": "1",
                if pane.open {
                    {
                        let output = build_vlacku_jvozba_output(pane.mode, &pane.items);
                        rsx! {
                            div { class: "dictionary-jvozba-output",
                                div { class: "dictionary-jvozba-output-row",
                                    div { class: "dictionary-jvozba-output-controls",
                                        div { class: "dictionary-jvozba-mode-toggle-group", role: "group", aria_label: "jvozba output mode",
                                            button {
                                                class: vlacku_jvozba_mode_class(pane.mode == VlackuJvozbaMode::Lujvo),
                                                r#type: "button",
                                                aria_pressed: pressed_attr(pane.mode == VlackuJvozbaMode::Lujvo),
                                                onclick: move |_| set_vlacku_jvozba_mode(&mut jvozba_pane, VlackuJvozbaMode::Lujvo),
                                                "lujvo"
                                            }
                                            button {
                                                class: vlacku_jvozba_mode_class(pane.mode == VlackuJvozbaMode::Cmevla),
                                                r#type: "button",
                                                aria_pressed: pressed_attr(pane.mode == VlackuJvozbaMode::Cmevla),
                                                onclick: move |_| set_vlacku_jvozba_mode(&mut jvozba_pane, VlackuJvozbaMode::Cmevla),
                                                "cmevla"
                                            }
                                        }
                                        button {
                                            class: "dictionary-jvozba-clear",
                                            r#type: "button",
                                            disabled: pane.items.is_empty(),
                                            "data-jvozba-clear": "1",
                                            onclick: move |_| clear_vlacku_jvozba_items(&mut jvozba_pane),
                                            "Clear"
                                        }
                                    }
                                    { render_jvozba_output(&output, orthography) }
                                }
                            }
                            if pane.items.is_empty() {
                                div { class: "dictionary-jvozba-empty", "data-jvozba-empty": "1",
                                    p {
                                        "Click on "
                                        span { class: "dictionary-jvozba-highlighted-word", "highlighted items" }
                                        " to add them here."
                                    }
                                    p { "Added words are represented by their best scoring rafsi." }
                                    p { em { "Added rafsi are used as-is regardless of their score." } }
                                }
                            } else {
                                JvozbaDragList { jvozba_pane, orthography }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The drag state belongs to the list. Removing the list cancels its preview,
/// even when the browser cannot send dragend to the removed source element.
#[requires(true)]
#[ensures(true)]
#[component]
fn JvozbaDragList(
    jvozba_pane: Signal<VlackuJvozbaPaneState>,
    orthography: GentufaOrthography,
) -> Element {
    let jvozba_drag = use_signal(|| None::<VlackuJvozbaDragState>);
    let pane = jvozba_pane.read();
    rsx! {
        ol { class: "dictionary-jvozba-list", "data-jvozba-list": "1",
            for (index, item) in pane.items.iter().enumerate() {
                { render_jvozba_item(jvozba_pane, jvozba_drag, index, item, orthography) }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_jvozba_item(
    mut jvozba_pane: Signal<VlackuJvozbaPaneState>,
    mut jvozba_drag: Signal<Option<VlackuJvozbaDragState>>,
    index: usize,
    item: &VlackuJvozbaItem,
    orthography: GentufaOrthography,
) -> Element {
    let drag = *jvozba_drag.read();
    let is_dragging = drag.is_some_and(|state| state.preview_visible && state.start_index == index);
    let is_drop_before = drag.is_some_and(|state| {
        state.preview_visible
            && state.target_index < state.start_index
            && state.target_index == index
    });
    let is_drop_after = drag.is_some_and(|state| {
        state.preview_visible
            && state.target_index > state.start_index
            && state.target_index == index
    });
    let item_class = class_names(
        "dictionary-jvozba-pane-item",
        &[
            ("is-dragging", is_dragging),
            ("is-drop-before", is_drop_before),
            ("is-drop-after", is_drop_after),
        ],
    );
    let item_height = drag.map(|state| state.item_height).unwrap_or(32);
    let item_style = if is_drop_before {
        format!("--jvozba-drop-gap-before:{item_height}px;")
    } else if is_drop_after {
        format!("--jvozba-drop-gap-after:{item_height}px;")
    } else {
        String::new()
    };
    rsx! {
        li {
            class: "{item_class}",
            style: "{item_style}",
            draggable: "true",
            "data-jvozba-item-index": "{index}",
            ondragstart: move |_| start_vlacku_jvozba_drag(&mut jvozba_drag, index),
            ondragenter: move |event| {
                event.prevent_default();
                set_vlacku_jvozba_drag_target(&mut jvozba_drag, index);
            },
            ondragover: move |event| {
                event.prevent_default();
                set_vlacku_jvozba_drag_target(&mut jvozba_drag, index);
            },
            ondrop: move |event| {
                event.prevent_default();
                commit_vlacku_jvozba_drag(&mut jvozba_pane, &mut jvozba_drag, index);
            },
            ondragend: move |_| finish_vlacku_jvozba_drag(&mut jvozba_drag),
            div { class: "dictionary-jvozba-pane-item-row",
                div { class: "dictionary-jvozba-item-reorder",
                    div {
                        class: "dictionary-jvozba-drag-handle",
                        role: "button",
                        aria_label: "Drag to reorder",
                        "data-jvozba-drag-handle": "1",
                        "::"
                    }
                    button {
                        class: "sr-only",
                        r#type: "button",
                        aria_label: "Move item later",
                        onclick: move |_| move_vlacku_jvozba_item(&mut jvozba_pane, index, 1),
                        "Move later"
                    }
                    button {
                        class: "sr-only",
                        r#type: "button",
                        aria_label: "Move item earlier",
                        onclick: move |_| move_vlacku_jvozba_item(&mut jvozba_pane, index, -1),
                        "Move earlier"
                    }
                }
                div {
                    class: "dictionary-jvozba-pane-item-content",
                    style: "--rafsi-indent-level:{item.indent_level};",
                    if item.indent_level > 0 {
                        span { class: "dictionary-jvozba-indent-markers", aria_hidden: "true",
                            for _ in 0..item.indent_level.min(4) {
                                span { class: "dictionary-jvozba-indent-marker-step", "⇥" }
                            }
                        }
                    }
                    { render_jvozba_item_chip(item, orthography) }
                }
                button {
                    class: "dictionary-jvozba-item-remove",
                    r#type: "button",
                    aria_label: "Remove",
                    onclick: move |_| remove_vlacku_jvozba_item(&mut jvozba_pane, index),
                    "×"
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_jvozba_item_chip(
    item: &VlackuJvozbaItem,
    orthography: GentufaOrthography,
) -> Element {
    match item.kind {
        VlackuJvozbaItemKind::FixedRafsi => {
            let source_label = item.source.as_deref().unwrap_or("rafsi");
            let display_value = display_lojban_text(orthography, &item.value);
            let display_source_label = display_lojban_text(orthography, source_label);
            rsx! {
                span { class: "rafsi-split-pill dictionary-jvozba-pane-rafsi-pill",
                    span { class: "rafsi-split-left", "{display_value}" }
                    span { class: "rafsi-split-right", "{display_source_label}" }
                }
            }
        }
        VlackuJvozbaItemKind::Word => {
            let display_value = display_lojban_text(orthography, &item.value);
            rsx! {
                span { class: "chip dictionary-jvozba-pane-word-chip", "{display_value}" }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_jvozba_output(
    output: &VlackuJvozbaOutput,
    orthography: GentufaOrthography,
) -> Element {
    match output {
        VlackuJvozbaOutput::Empty => rsx! {},
        VlackuJvozbaOutput::NeedsMore => rsx! {
            p { class: "dictionary-jvozba-output-line is-pending", "Add at least two words or rafsi." }
        },
        VlackuJvozbaOutput::Error { message } => rsx! {
            p { class: "dictionary-jvozba-output-line is-error", "{message}" }
        },
        VlackuJvozbaOutput::Success { word: _, segments } => rsx! {
            p { class: "dictionary-jvozba-output-line",
                for segment in segments.iter() {
                    span { class: jvozba_segment_class(segment.tone), "{display_lojban_text(orthography, &segment.text)}" }
                }
            }
        },
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn vlacku_mode_class(active: bool) -> &'static str {
    if active {
        "dictionary-mode-toggle active"
    } else {
        "dictionary-mode-toggle"
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn vlacku_mode_title(mode: VlackuWebMode, disabled: bool) -> &'static str {
    if disabled {
        "Semantic search is unavailable in this browser"
    } else {
        match mode {
            VlackuWebMode::Word => "Find the word with exact spelling",
            VlackuWebMode::Rafsi => "Find the word by rafsi",
            VlackuWebMode::Sound => {
                "Find words with similar pronunciation; use [IPA] for IPA input"
            }
            VlackuWebMode::Meaning => "Find words with similar meaning",
        }
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn vlacku_query_placeholder(mode: VlackuWebMode) -> &'static str {
    match mode {
        VlackuWebMode::Word | VlackuWebMode::Rafsi => {
            "/regex/ or glob (@ = any vowel, $ = any consonant, ? = any character)"
        }
        VlackuWebMode::Sound => "Lojban or [aj piː ej]",
        VlackuWebMode::Meaning => "semantic search",
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn toggle_vlacku_word_type(
    vlacku_draft_state: &mut Signal<VlackuDraftState>,
    vlacku_committed_state: &mut Signal<VlackuWebState>,
    value: &str,
) {
    let mut next = vlacku_draft_state.read().web_state();
    next.word_types = toggle_vlacku_word_type_selection(&next.word_types, value);
    next.count = VLACKU_WEB_DEFAULT_COUNT;
    set_vlacku_state_immediate(vlacku_draft_state, vlacku_committed_state, next);
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn format_similarity(value: f32) -> String {
    format!("{:.0}%", value * 100.0)
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn vote_class(value: &str) -> &'static str {
    if value == "∞" {
        "dictionary-meta-segment dictionary-meta-tooltip dictionary-vote-tag is-official"
    } else if parsed_vote_value(value).is_some_and(|count| count >= 5) {
        "dictionary-meta-segment dictionary-meta-tooltip dictionary-vote-tag is-high"
    } else if parsed_vote_value(value).is_some_and(|count| count >= 2) {
        "dictionary-meta-segment dictionary-meta-tooltip dictionary-vote-tag is-medium"
    } else {
        "dictionary-meta-segment dictionary-meta-tooltip dictionary-vote-tag is-low"
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn vote_title(value: &str) -> &'static str {
    if value == "∞" {
        "Official baseline lexicon word. The infinity marker replaces the raw Lensisku community tally for officialdata entries."
    } else {
        "Community upvote/downvote tally from Lensisku contributors."
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn parsed_vote_value(value: &str) -> Option<i32> {
    value.trim_start_matches('+').parse().ok()
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn vlacku_jvozba_mode_class(active: bool) -> &'static str {
    if active {
        "dictionary-jvozba-mode-toggle active"
    } else {
        "dictionary-jvozba-mode-toggle"
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn jvozba_segment_class(tone: VlackuJvozbaSegmentTone) -> &'static str {
    match tone {
        VlackuJvozbaSegmentTone::RafsiA => "dictionary-jvozba-output-segment is-rafsi-a",
        VlackuJvozbaSegmentTone::RafsiB => "dictionary-jvozba-output-segment is-rafsi-b",
        VlackuJvozbaSegmentTone::Hyphen => "dictionary-jvozba-output-segment is-hyphen",
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn add_vlacku_jvozba_word(
    jvozba_pane: &mut Signal<VlackuJvozbaPaneState>,
    value: String,
    entry_index: Option<EntryIndex>,
) {
    if value.trim().is_empty() {
        return;
    }
    let mut next = jvozba_pane.read().clone();
    next.open = true;
    next.items.push(VlackuJvozbaItem {
        entry_index,
        kind: VlackuJvozbaItemKind::Word,
        value: value.trim().to_owned(),
        source: None,
        indent_level: 0,
    });
    set_vlacku_jvozba_pane(jvozba_pane, next);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn add_vlacku_jvozba_rafsi(
    jvozba_pane: &mut Signal<VlackuJvozbaPaneState>,
    value: String,
    source: Option<String>,
) {
    if value.trim().is_empty() {
        return;
    }
    let mut next = jvozba_pane.read().clone();
    next.open = true;
    next.items.push(VlackuJvozbaItem {
        entry_index: None,
        kind: VlackuJvozbaItemKind::FixedRafsi,
        value: value.trim().to_owned(),
        source: source.map(|value| value.trim().to_owned()),
        indent_level: 0,
    });
    set_vlacku_jvozba_pane(jvozba_pane, next);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn set_vlacku_jvozba_mode(
    jvozba_pane: &mut Signal<VlackuJvozbaPaneState>,
    mode: VlackuJvozbaMode,
) {
    let mut next = jvozba_pane.read().clone();
    next.mode = mode;
    set_vlacku_jvozba_pane(jvozba_pane, next);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn move_vlacku_jvozba_item(
    jvozba_pane: &mut Signal<VlackuJvozbaPaneState>,
    index: usize,
    delta: isize,
) {
    let mut next = jvozba_pane.read().clone();
    let Some(target) = index.checked_add_signed(delta) else {
        return;
    };
    if index < next.items.len() && target < next.items.len() {
        next.items.swap(index, target);
        set_vlacku_jvozba_pane(jvozba_pane, next);
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn remove_vlacku_jvozba_item(
    jvozba_pane: &mut Signal<VlackuJvozbaPaneState>,
    index: usize,
) {
    let mut next = jvozba_pane.read().clone();
    if index < next.items.len() {
        next.items.remove(index);
        set_vlacku_jvozba_pane(jvozba_pane, next);
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn clear_vlacku_jvozba_items(jvozba_pane: &mut Signal<VlackuJvozbaPaneState>) {
    let mut next = jvozba_pane.read().clone();
    next.items.clear();
    set_vlacku_jvozba_pane(jvozba_pane, next);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn start_vlacku_jvozba_drag(
    jvozba_drag: &mut Signal<Option<VlackuJvozbaDragState>>,
    index: usize,
) {
    let state = VlackuJvozbaDragState {
        start_index: index,
        target_index: index,
        item_height: measure_vlacku_jvozba_item_height(index)
            .filter(|height| *height > 0)
            .unwrap_or(32),
        preview_visible: true,
    };
    jvozba_drag.set(Some(state));
}

#[requires(true)]
#[ensures(true)]
pub(super) fn set_vlacku_jvozba_drag_target(
    jvozba_drag: &mut Signal<Option<VlackuJvozbaDragState>>,
    index: usize,
) {
    let current = *jvozba_drag.read();
    if let Some(mut state) = current
        && state.target_index != index
    {
        state.target_index = index;
        jvozba_drag.set(Some(state));
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn commit_vlacku_jvozba_drag(
    jvozba_pane: &mut Signal<VlackuJvozbaPaneState>,
    jvozba_drag: &mut Signal<Option<VlackuJvozbaDragState>>,
    target_index: usize,
) {
    let Some(state) = *jvozba_drag.read() else {
        return;
    };
    jvozba_drag.set(None);
    let mut next = jvozba_pane.read().clone();
    if state.start_index != target_index
        && state.start_index < next.items.len()
        && target_index < next.items.len()
    {
        let item = next.items.remove(state.start_index);
        next.items.insert(target_index, item);
        set_vlacku_jvozba_pane(jvozba_pane, next);
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn finish_vlacku_jvozba_drag(jvozba_drag: &mut Signal<Option<VlackuJvozbaDragState>>) {
    if jvozba_drag.read().is_some() {
        jvozba_drag.set(None);
    }
}

#[requires(!base.is_empty())]
#[ensures(!ret.is_empty())]
pub(super) fn class_names(base: &str, conditional: &[(&str, bool)]) -> String {
    let mut classes = vec![base.to_owned()];
    classes.extend(
        conditional
            .iter()
            .filter_map(|(class, enabled)| enabled.then_some((*class).to_owned())),
    );
    classes.join(" ")
}

#[requires(true)]
#[ensures(true)]
pub(super) fn set_vlacku_jvozba_pane(
    jvozba_pane: &mut Signal<VlackuJvozbaPaneState>,
    state: VlackuJvozbaPaneState,
) {
    save_vlacku_jvozba_pane_state(&jvozba_pane.read(), &state);
    jvozba_pane.set(state);
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn vote_filter_display_text(filter: VlackuVoteFilter) -> String {
    filter
        .as_search_min_votes()
        .map_or_else(|| "any".to_owned(), jbotci_search::vlacku::format_votes)
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn vote_filter_value_text(filter: VlackuVoteFilter) -> String {
    match filter.as_search_min_votes() {
        None => "any number of votes".to_owned(),
        Some(votes) => format!(
            "at least {} {}",
            jbotci_search::vlacku::format_votes(votes),
            if votes == 1 { "vote" } else { "votes" }
        ),
    }
}

#[requires(true)]
#[ensures((-11..=20).contains(&ret))]
pub(super) fn vote_filter_aria_now(filter: VlackuVoteFilter) -> i32 {
    filter.as_search_min_votes().unwrap_or(-11)
}

#[requires(true)]
#[ensures(true)]
pub(super) fn vote_filter_key(filter: VlackuVoteFilter, key: Key) -> Option<VlackuVoteFilter> {
    match key {
        Key::ArrowUp => Some(filter.step_up()),
        Key::ArrowDown => Some(filter.step_down()),
        Key::PageUp => Some(filter.step_by(5)),
        Key::PageDown => Some(filter.step_by(-5)),
        Key::Home => Some(new!(jbotci_web_core::VlackuVoteFilter::Any)),
        Key::End => Some(filter.step_by(i32::MAX)),
        _ => None,
    }
}

#[requires(true)]
#[ensures(committed.peek().min_votes == filter)]
#[ensures(old(draft.peek().min_votes != filter || committed.peek().min_votes != filter) -> committed.peek().count == VLACKU_WEB_DEFAULT_COUNT)]
#[ensures(old(draft.peek().min_votes == filter && committed.peek().min_votes == filter) -> committed.peek().count == old(committed.peek().count))]
pub(super) fn set_vlacku_vote_filter(
    draft: &mut Signal<VlackuDraftState>,
    committed: &mut Signal<VlackuWebState>,
    filter: VlackuVoteFilter,
) {
    if draft.peek().min_votes == filter && committed.peek().min_votes == filter {
        return;
    }
    let mut next = draft.read().web_state();
    next.min_votes = filter;
    next.count = VLACKU_WEB_DEFAULT_COUNT;
    set_vlacku_state_immediate(draft, committed, next);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_vlacku_vote_filter(
    mut draft: Signal<VlackuDraftState>,
    mut committed: Signal<VlackuWebState>,
    filter: VlackuVoteFilter,
    role: VlackuControlsRole,
) -> Element {
    let any = filter.as_search_min_votes().is_none();
    // Only the live stepper is named by, and referenced as, this caption.
    let live = role == VlackuControlsRole::Live;
    let caption_id = live.then_some("vlacku-vote-filter-caption");
    rsx! {
        div { class: "vote-filter", title: "Hide dictionary entries with fewer community votes. Official words always show.",
            span { class: "vote-filter-caption", id: caption_id, "min votes" }
            div { class: "vote-filter-stepper",
                button { class: "vote-filter-step is-decrease", r#type: "button", tabindex: "-1",
                    aria_label: "Require fewer votes", title: "Require fewer votes", disabled: any,
                    onclick: move |_| {
                        let next = draft.read().min_votes.step_down();
                        set_vlacku_vote_filter(&mut draft, &mut committed, next);
                    },
                    "−"
                }
                span { class: if any { "vote-filter-value is-any" } else { "vote-filter-value" },
                    role: "spinbutton", tabindex: "0", aria_labelledby: caption_id,
                    aria_valuemin: "-11", aria_valuemax: "20", aria_valuenow: "{vote_filter_aria_now(filter)}",
                    aria_valuetext: vote_filter_value_text(filter),
                    onkeydown: move |event| {
                        let current = draft.read().min_votes;
                        if let Some(next) = vote_filter_key(current, event.key()) {
                            event.prevent_default();
                            set_vlacku_vote_filter(&mut draft, &mut committed, next);
                        }
                    },
                    "{vote_filter_display_text(filter)}"
                }
                button { class: "vote-filter-step is-increase", r#type: "button", tabindex: "-1",
                    aria_label: "Require more votes", title: "Require more votes",
                    disabled: filter.as_search_min_votes() == Some(20),
                    onclick: move |_| {
                        let next = draft.read().min_votes.step_up();
                        set_vlacku_vote_filter(&mut draft, &mut committed, next);
                    },
                    "+"
                }
            }
        }
    }
}

#[requires(filter.as_search_min_votes().is_some())]
#[ensures(ret.starts_with("No matches with at least "))]
pub(super) fn vote_filter_empty_text(filter: VlackuVoteFilter) -> String {
    format!("No matches with {}.", vote_filter_value_text(filter))
}

/// The signals that the controls on dictionary cards act on.
#[invariant(true)]
#[derive(Clone, Copy)]
pub(super) struct VlackuCardSignals {
    pub(super) jvozba_pane: Signal<VlackuJvozbaPaneState>,
    pub(super) jvozba_available: Signal<bool>,
    pub(super) pending_cukta_scroll: Signal<Option<CuktaPendingScroll>>,
}

impl VlackuCardSignals {
    /// Whether the jvozba pane is open. Card controls read it when they are
    /// drawn, so the pane changes their action without changing their text.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn jvozba_open(self) -> bool {
        *self.jvozba_available.read() && self.jvozba_pane.read().open
    }
}

/// The searchable region of the dictionary page, as one page view.
///
/// The view decides here whether the committed result is ready, and what
/// the page shows for it: the vote filter notice or the message, the
/// errors, the cards and the paging button. The dictionary report and the
/// jvozba pane are drawn inside the region but are not searched.
#[allow(clippy::too_many_arguments)]
#[requires(true)]
#[ensures(true)]
pub(super) fn vlacku_page_view(
    result_state: &VlackuAsyncResultState,
    mut vlacku_draft_state: Signal<VlackuDraftState>,
    mut vlacku_committed_state: Signal<VlackuWebState>,
    cards: VlackuCardSignals,
    base_path: &str,
    orthography: GentufaOrthography,
    load_more: LoadMore,
) -> PageFindView {
    // The search normalizes the input. Only the owner knows whether
    // these cards belong to a previous submission.
    let result = &result_state.result;
    let mut children = Vec::new();
    let mut show_cards = false;
    match (load_more.waiting_for_replacement(), result.cards.is_empty()) {
        // Loading with no old cards: show only the loading notice.
        (true, true) => {
            children.push(semantic_search_message_view(
                "dictionary-empty",
                "Loading dictionary results.",
            ));
        }
        // Old cards while waiting: keep the cards without stale notices,
        // errors, or Load more until the replacement arrives.
        (true, false) => {
            show_cards = true;
        }
        // Current result: show all notices, errors, cards, and Load more.
        (false, _) => {
            if let Some(info) = result.dictionary_info.clone() {
                children.push(page_find_excluded(PageFindExclusion::Chrome, move || {
                    render_dictionary_info(&info)
                }));
            }
            if result.hidden_by_vote_filter {
                children.push(page_find_wrap(
                    page_find_seq(vec![
                        page_find_text(vote_filter_empty_text(result.state.min_votes)),
                        page_find_excluded(PageFindExclusion::Chrome, || rsx! { " " }),
                        page_find_wrap(page_find_text("Show all entries"), move |children| {
                            rsx! {
                                button { class: "dictionary-empty-action", r#type: "button",
                                    onclick: move |_| set_vlacku_vote_filter(&mut vlacku_draft_state, &mut vlacku_committed_state, new!(jbotci_web_core::VlackuVoteFilter::Any)),
                                    {children}
                                }
                            }
                        }),
                    ]),
                    |children| rsx! { p { class: "dictionary-empty", {children} } },
                ));
            } else if let Some(message) = &result.message {
                let notice = semantic_search_message_view("dictionary-empty", message);
                if result_state.error.is_some() || result_state.semantic_reportable {
                    let report = super::problem_report::ProblemReport::failure(
                        base_path,
                        &WebRoute::Vlacku(result.state.clone()),
                        result_state
                            .error
                            .clone()
                            .unwrap_or_else(|| message.clone()),
                    );
                    children.push(super::problem_report::problem_report_notice(
                        notice,
                        Some(report),
                    ));
                } else {
                    children.push(notice);
                }
            }
            children.extend(result.errors.iter().map(|error| {
                page_find_wrap(page_find_text(error.as_str()), |children| {
                    rsx! { div { class: "spa-error dictionary-error", {children} } }
                })
            }));
            show_cards = !result.cards.is_empty();
        }
    }
    let mut body = Vec::new();
    if show_cards {
        body.push(page_find_wrap(
            page_find_seq(
                result
                    .cards
                    .iter()
                    .map(|card| vlacku_card_view(card, cards, base_path, orthography))
                    .collect(),
            ),
            |children| {
                rsx! {
                    div { class: "dictionary-results-grid", "data-jvozba-pane-anchor": "1", {children} }
                }
            },
        ));
    }
    load_more.append(&mut body, result.has_more);
    let notices = page_find_seq(children);
    let layout = page_find_wrap(
        page_find_seq(vec![
            page_find_wrap(page_find_seq(body), |children| {
                rsx! {
                    div { class: "dictionary-main-column",
                        div { class: "dictionary-results", {children} }
                    }
                }
            }),
            page_find_excluded(PageFindExclusion::Control, move || {
                if *cards.jvozba_available.read() {
                    render_vlacku_jvozba_pane(cards.jvozba_pane, orthography)
                } else {
                    rsx! {}
                }
            }),
        ]),
        |children| rsx! { div { class: "dictionary-layout", {children} } },
    );
    freeze_page_find_view(page_find_seq(vec![notices, layout]))
}

#[requires(true)]
#[ensures(ret.is_none_or(|label| !label.is_empty() && message.contains(label)))]
pub(super) fn semantic_notice_link(message: &str) -> Option<&'static str> {
    match message {
        SEMANTIC_SEARCH_SETUP_MESSAGE => Some(SEMANTIC_SEARCH_SETUP_LINK_LABEL),
        SEMANTIC_SEARCH_UPDATE_MESSAGE
        | SEMANTIC_SEARCH_DURING_SETUP_MESSAGE
        | SEMANTIC_SEARCH_STORAGE_MESSAGE => Some("Settings"),
        _ => None,
    }
}

/// Link the recovery action and keep the whole notice available to Page Find.
#[requires(!class_name.is_empty())]
#[ensures(true)]
pub(super) fn semantic_search_message_view(
    class_name: &'static str,
    message: &str,
) -> PageFindNode {
    let link = semantic_notice_link(message);
    let content = if let Some((label, (before, after))) =
        link.and_then(|label| message.split_once(label).map(|parts| (label, parts)))
    {
        page_find_seq(vec![
            page_find_text(before),
            page_find_wrap(page_find_text(label), |children| {
                let settings_route = JbotciRoute::from_web_route(WebRoute::Settings, false);
                rsx! { Link { to: settings_route, {children} } }
            }),
            page_find_text(after),
        ])
    } else {
        page_find_text(message)
    };
    page_find_wrap(
        content,
        move |children| rsx! { p { class: class_name, {children} } },
    )
}

#[requires(!word.is_empty())]
#[ensures(true)]
pub(super) fn vlacku_word_href(base_path: &str, word: &str) -> String {
    vlacku_web_url(
        base_path,
        &VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: word.to_owned(),
            count: VLACKU_WEB_DEFAULT_COUNT,
            word_types: Vec::new(),
        },
    )
}

#[requires(true)]
#[ensures(true)]
pub(super) fn vlacku_card_view(
    card: &VlackuWebCard,
    signals: VlackuCardSignals,
    base_path: &str,
    orthography: GentufaOrthography,
) -> PageFindNode {
    let mut tags = Vec::new();
    if let Some(author) = &card.author {
        tags.push(page_find_wrap(
            page_find_text(vlacku_author_credit_text(author)),
            |children| rsx! { span { class: "dictionary-author-credit", {children} } },
        ));
    }
    tags.push(vlacku_metadata_pill_view(card, signals, base_path));
    let mut children = vec![page_find_wrap(
        page_find_seq(vec![
            vlacku_headword_line_view(card, signals, base_path, orthography),
            page_find_wrap(page_find_seq(tags), |children| {
                rsx! { div { class: "tag-row", {children} } }
            }),
        ]),
        |children| rsx! { header { class: "result-header", {children} } },
    )];
    if card.invalid_lojban_word {
        children.push(page_find_wrap(
            page_find_text(jbotci_search::vlacku::INVALID_LOJBAN_WORD_CARD_MESSAGE),
            |children| rsx! { p { class: "dictionary-note-copy", {children} } },
        ));
    }
    if !card.definition.is_empty() {
        let definition_source = card.definition_source.clone();
        let mut definition = vlacku_inline_views(&card.definition, signals, base_path, orthography);
        definition.push(page_find_excluded(PageFindExclusion::Icon, move || {
            let definition_source = definition_source.clone();
            rsx! {
                button {
                    class: "dictionary-definition-copy-button",
                    r#type: "button",
                    aria_label: "Copy definition",
                    title: "Copy definition",
                    onclick: move |_| copy_text_to_clipboard(&definition_source),
                    { render_copy_icon() }
                }
            }
        }));
        children.push(page_find_wrap(page_find_seq(definition), |children| {
            rsx! { p { class: "dictionary-definition-copy", {children} } }
        }));
    }
    if !card.glosses.is_empty() {
        children.push(page_find_wrap(
            page_find_seq(
                card.glosses
                    .iter()
                    .map(|gloss| {
                        page_find_wrap(page_find_text(gloss.as_str()), |children| {
                            rsx! { span { class: "chip dictionary-gloss-pill", title: "Gloss word", {children} } }
                        })
                    })
                    .collect(),
            ),
            |children| rsx! { div { class: "chip-row dictionary-gloss-row", {children} } },
        ));
    }
    if !card.notes.is_empty() {
        children.push(page_find_wrap(
            page_find_seq(vlacku_inline_views(
                &card.notes,
                signals,
                base_path,
                orthography,
            )),
            |children| rsx! { p { class: "dictionary-note-copy", {children} } },
        ));
    }
    children.push(dictionary_explanations(&card.word, base_path, orthography));
    if !card.etymology.is_empty() {
        let mut etymology = vec![page_find_wrap(page_find_text("etymology: "), |children| {
            rsx! { span { class: "dictionary-detail-label", {children} } }
        })];
        etymology.extend(vlacku_inline_views(
            &card.etymology,
            signals,
            base_path,
            orthography,
        ));
        children.push(page_find_wrap(page_find_seq(etymology), |children| {
            rsx! { p { class: "dictionary-etymology-copy", {children} } }
        }));
    }
    page_find_wrap(page_find_seq(children), |children| {
        rsx! { section { class: "result-card", {children} } }
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn vlacku_headword_line_view(
    card: &VlackuWebCard,
    signals: VlackuCardSignals,
    base_path: &str,
    orthography: GentufaOrthography,
) -> PageFindNode {
    let display_word =
        display_lojban_text_if(orthography, &card.display_word, !card.invalid_lojban_word)
            .into_owned();
    let mut children = vec![page_find_wrap(
        vlacku_headword_action_view(card, display_word, signals, base_path),
        |children| rsx! { h2 { class: "word dictionary-headword-title", {children} } },
    )];
    if let Some(ipa) = &card.ipa {
        children.push(page_find_wrap(
            page_find_text(format!("/{ipa}/")),
            |children| {
                rsx! { span { class: "dictionary-headword-ipa", {children} } }
            },
        ));
    }
    // Bonding hyphens are part of the word, not pieces of its composition,
    // so the card draws neither them nor a separator for them.
    let pieces = card
        .decomposition
        .iter()
        .filter(|piece| piece.kind != VlackuCompositionPieceKind::Hyphen)
        .collect::<Vec<_>>();
    if !pieces.is_empty() {
        let mut group = vec![vlacku_inline_separator_view("=")];
        for (index, piece) in pieces.into_iter().enumerate() {
            if index > 0 {
                group.push(vlacku_inline_separator_view("+"));
            }
            group.push(vlacku_composition_piece_view(
                piece,
                signals,
                base_path,
                orthography,
            ));
        }
        children.push(page_find_wrap(page_find_seq(group), |children| {
            rsx! {
                span { class: "dictionary-word-composition-group dictionary-word-decomposition-group", {children} }
            }
        }));
    } else if !card.rafsi.is_empty() {
        let pills = card
            .rafsi
            .iter()
            .map(|rafsi| {
                vlacku_rafsi_pill_view(
                    signals,
                    card.can_add_to_jvozba,
                    &card.word,
                    rafsi,
                    orthography,
                )
            })
            .collect();
        children.push(page_find_wrap(
            page_find_seq(vec![
                vlacku_inline_separator_view("≘"),
                page_find_wrap(page_find_seq(pills), |children| {
                    rsx! { span { class: "dictionary-inline-pill-row", {children} } }
                }),
            ]),
            |children| {
                rsx! { span { class: "dictionary-word-composition-group dictionary-word-rafsi-group", {children} } }
            },
        ));
    }
    page_find_wrap(page_find_seq(children), |children| {
        rsx! { div { class: "dictionary-word-cluster", {children} } }
    })
}

/// A separator between composition pieces. It is part of the card's
/// layout, and page find has never searched it.
#[requires(!text.is_empty())]
#[ensures(true)]
pub(super) fn vlacku_inline_separator_view(text: &'static str) -> PageFindNode {
    page_find_excluded(PageFindExclusion::Chrome, move || {
        rsx! { span { class: "dictionary-word-inline-separator", "{text}" } }
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn vlacku_headword_action_view(
    card: &VlackuWebCard,
    display_word: String,
    signals: VlackuCardSignals,
    base_path: &str,
) -> PageFindNode {
    let mut jvozba_pane = signals.jvozba_pane;
    let can_add_to_jvozba = card.can_add_to_jvozba;
    let entry_index = card.entry_index;
    let word = card.word.clone();
    let href = vlacku_word_href(base_path, &card.word);
    let route = jbotci_route_from_href(base_path, &href);
    page_find_wrap(page_find_text(display_word), move |children| {
        let pane_open = signals.jvozba_open();
        let word = word.clone();
        if pane_open && can_add_to_jvozba {
            rsx! {
                button {
                    class: "dictionary-headword-link dictionary-jvozba-highlighted-word",
                    r#type: "button",
                    title: "Add to jvozba",
                    onclick: move |_| add_vlacku_jvozba_word(&mut jvozba_pane, word.clone(), entry_index),
                    {children}
                }
            }
        } else if pane_open {
            rsx! { span { class: "dictionary-headword-link", {children} } }
        } else {
            render_route_link_with_child("dictionary-headword-link", &href, route.clone(), children)
        }
    })
}

/// A link to an app route, or to `href` when it is not one.
#[requires(!class_name.is_empty())]
#[ensures(true)]
pub(super) fn render_route_link_with_child(
    class_name: &str,
    href: &str,
    route: Option<JbotciRoute>,
    child: Element,
) -> Element {
    match route {
        Some(route) => rsx! { Link { class: "{class_name}", to: route, {child} } },
        None => rsx! { a { class: "{class_name}", href: "{href}", {child} } },
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn vlacku_metadata_pill_view(
    card: &VlackuWebCard,
    signals: VlackuCardSignals,
    base_path: &str,
) -> PageFindNode {
    let mut children = Vec::new();
    if let Some((word_type, word_type_key)) =
        card.word_type.as_deref().zip(card.word_type_key.as_deref())
    {
        let word_type_class = word_type_tag_class(word_type_key);
        children.push(page_find_wrap(
            page_find_text(word_type),
            move |children| rsx! { span { class: "{word_type_class}", {children} } },
        ));
    }
    if let Some(selmaho) = &card.selmaho {
        children.push(vlacku_selmaho_segment_view(
            card, selmaho, signals, base_path,
        ));
    }
    if let Some(similarity) = card.similarity {
        children.push(page_find_wrap(
            page_find_text(format_similarity(similarity)),
            |children| {
                rsx! {
                    span { class: "dictionary-meta-segment dictionary-meta-tooltip", title: "Phonetic similarity to the current query.", {children} }
                }
            },
        ));
    }
    children.push(vlacku_vote_view(&card.votes));
    page_find_wrap(page_find_seq(children), |children| {
        rsx! { div { class: "dictionary-meta-pill", {children} } }
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn vlacku_selmaho_segment_view(
    card: &VlackuWebCard,
    selmaho: &str,
    signals: VlackuCardSignals,
    base_path: &str,
) -> PageFindNode {
    let label = page_find_wrap(
        page_find_text(selmaho),
        |children| rsx! { em { {children} } },
    );
    if card.word_type_key.as_deref() != Some("gismu") {
        return page_find_wrap(label, |children| {
            rsx! {
                span { class: "dictionary-meta-segment dictionary-selmaho-tag", title: "selma'o classification", {children} }
            }
        });
    }
    let href = format!("{}/cukta", base_path.trim_end_matches('/'));
    let pending_cukta_scroll = signals.pending_cukta_scroll;
    match jbotci_route_from_href(base_path, &href) {
        Some(route) => {
            let pending_scroll = cukta_pending_scroll_for_explicit_route_link(base_path, &route);
            page_find_wrap(label, move |children| {
                let pending_scroll = pending_scroll.clone();
                let click_route = route.clone();
                rsx! {
                    Link {
                        class: "dictionary-meta-segment dictionary-selmaho-tag",
                        to: route.clone(),
                        title: "CLL gismu section",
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
            rsx! {
                a { class: "dictionary-meta-segment dictionary-selmaho-tag", href: "{href}", title: "CLL gismu section", {children} }
            }
        }),
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn vlacku_vote_view(votes: &VlackuVoteDisplay) -> PageFindNode {
    match votes {
        VlackuVoteDisplay::Known(value) => {
            let value = value.to_string();
            let class_name = vote_class(&value);
            let title = vote_title(&value);
            page_find_wrap(page_find_text(value), move |children| {
                rsx! { span { class: class_name, title, {children} } }
            })
        }
        VlackuVoteDisplay::Unknown => page_find_wrap(page_find_text("?"), |children| {
            rsx! {
                span { class: "dictionary-meta-segment dictionary-meta-tooltip dictionary-vote-tag is-unknown", title: "This parses as a valid Lojban word, but it is not present in the embedded dictionary, so no Lensisku vote tally is available.",
                    {children}
                }
            }
        }),
        VlackuVoteDisplay::Hidden => page_find_empty(),
    }
}

/// A dictionary word that the jvozba pane can take. With the pane open it
/// is a button that adds the word; otherwise it links to the word. Its
/// tooltip card is decoration, not searched text.
#[allow(clippy::too_many_arguments)]
#[requires(true)]
#[ensures(true)]
pub(super) fn vlacku_word_action_view(
    signals: VlackuCardSignals,
    entry_index: Option<EntryIndex>,
    word: &str,
    display_word: String,
    href: String,
    class_name: &str,
    base_path: &str,
    orthography: GentufaOrthography,
) -> PageFindNode {
    let mut jvozba_pane = signals.jvozba_pane;
    let word_value = word.to_owned();
    let tooltip = match entry_index {
        Some(index) => dictionary_tooltip_for_entry(base_path, index),
        None => dictionary_tooltip_for_word(base_path, word),
    };
    let class_name = class_name.to_owned();
    let static_class_name = class_name
        .split_whitespace()
        .filter(|class| {
            *class != "dictionary-jvozba-add-link-hint"
                && *class != "dictionary-jvozba-highlighted-word"
        })
        .collect::<Vec<_>>()
        .join(" ");
    let base_path = base_path.to_owned();
    let route = jbotci_route_from_href(&base_path, &href);
    page_find_wrap(page_find_text(display_word), move |children| {
        let pane_open = signals.jvozba_open();
        let word_value = word_value.clone();
        if pane_open && let Some(card) = tooltip.as_ref().filter(|card| card.can_add_to_jvozba) {
            rsx! {
                span { class: "dictionary-tooltip-host",
                    button {
                        class: "{class_name}",
                        r#type: "button",
                        title: "Add to jvozba",
                        onclick: move |_| add_vlacku_jvozba_word(&mut jvozba_pane, word_value.clone(), entry_index),
                        {children}
                    }
                    { render_dictionary_tooltip(card, TooltipHeadwordTrigger::not_link_to_headword(), &base_path, orthography) }
                }
            }
        } else if pane_open {
            rsx! { span { class: "{static_class_name}", {children} } }
        } else if let Some(card) = &tooltip {
            let trigger = TooltipHeadwordTrigger::for_link(&base_path, &href, card);
            rsx! {
                span { class: "dictionary-tooltip-host",
                    { render_route_link_with_child(&static_class_name, &href, route.clone(), children) }
                    { render_dictionary_tooltip(card, trigger, &base_path, orthography) }
                }
            }
        } else {
            render_route_link_with_child(&static_class_name, &href, route.clone(), children)
        }
    })
}

/// One piece of a word's composition, as the card shows it.
///
/// The piece shows its surface and, beside it, the sources that
/// `separately_shown_sources` names. Hyphens never reach this view.
#[requires(piece.kind != VlackuCompositionPieceKind::Hyphen)]
#[ensures(true)]
pub(super) fn vlacku_composition_piece_view(
    piece: &VlackuCompositionPiece,
    signals: VlackuCardSignals,
    base_path: &str,
    orthography: GentufaOrthography,
) -> PageFindNode {
    let display_surface = display_lujvo_fragment(
        orthography,
        &piece.display_surface,
        LujvoFragmentKind::Rafsi,
    );
    let source_views = piece
        .separately_shown_sources()
        .iter()
        .map(|source| {
            page_find_wrap(
                vlacku_word_action_view(
                    signals,
                    source.entry_index,
                    &source.word,
                    display_lojban_text(orthography, &source.word).into_owned(),
                    vlacku_word_href(base_path, &source.word),
                    "dictionary-word-link rafsi-source-link dictionary-jvozba-add-link-hint",
                    base_path,
                    orthography,
                ),
                |children| rsx! { span { class: "rafsi-split-right", {children} } },
            )
        })
        .collect::<Vec<_>>();
    if piece.kind == VlackuCompositionPieceKind::FuivlaRafsi {
        let mut children = vec![page_find_wrap(
            page_find_seq(vec![
                page_find_wrap(page_find_text(display_surface), |children| {
                    rsx! { span { class: "rafsi-split-surface", {children} } }
                }),
                page_find_wrap(page_find_text("fu'ivla rafsi"), |children| {
                    rsx! { small { {children} } }
                }),
            ]),
            |children| rsx! { span { class: "rafsi-split-left", {children} } },
        )];
        children.extend(source_views);
        return page_find_wrap(page_find_seq(children), |children| {
            rsx! { span { class: "rafsi-split-pill", {children} } }
        });
    }
    let Some(origin) = piece.sources.first() else {
        return page_find_wrap(page_find_text(display_surface), |children| {
            rsx! { span { class: "chip rafsi-chip", {children} } }
        });
    };
    if source_views.is_empty() {
        return vlacku_word_action_view(
            signals,
            origin.entry_index,
            &origin.word,
            display_surface,
            vlacku_word_href(base_path, &origin.word),
            "chip rafsi-chip dictionary-word-link rafsi-source-link dictionary-jvozba-add-link-hint",
            base_path,
            orthography,
        );
    }
    let mut children = vec![vlacku_rafsi_add_piece_view(
        signals,
        &piece.surface,
        &origin.word,
        display_surface,
    )];
    children.extend(source_views);
    page_find_wrap(page_find_seq(children), |children| {
        rsx! { span { class: "rafsi-split-pill", {children} } }
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn vlacku_rafsi_add_piece_view(
    signals: VlackuCardSignals,
    rafsi: &str,
    source_word: &str,
    display_rafsi: String,
) -> PageFindNode {
    let mut jvozba_pane = signals.jvozba_pane;
    let rafsi_value = rafsi.to_owned();
    let source_value = source_word.to_owned();
    page_find_wrap(page_find_text(display_rafsi), move |children| {
        if signals.jvozba_open() {
            let rafsi_value = rafsi_value.clone();
            let source_value = source_value.clone();
            let label = format!("Add rafsi {rafsi_value} from {source_value}");
            rsx! {
                button {
                    class: "rafsi-split-left dictionary-jvozba-add-pill dictionary-jvozba-add-pill-hint",
                    r#type: "button",
                    aria_label: "{label}",
                    onclick: move |_| add_vlacku_jvozba_rafsi(
                        &mut jvozba_pane,
                        rafsi_value.clone(),
                        Some(source_value.clone()),
                    ),
                    span { {children} }
                }
            }
        } else {
            rsx! { span { class: "rafsi-split-left", span { {children} } } }
        }
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn vlacku_rafsi_pill_view(
    signals: VlackuCardSignals,
    can_add_to_jvozba: bool,
    source_word: &str,
    rafsi: &str,
    orthography: GentufaOrthography,
) -> PageFindNode {
    let mut jvozba_pane = signals.jvozba_pane;
    let rafsi_value = rafsi.to_owned();
    let source_value = source_word.to_owned();
    let display_rafsi = display_lujvo_fragment(orthography, rafsi, LujvoFragmentKind::Rafsi);
    // A card can list a rafsi with no reading. The add action would only
    // give the pane an input that fails, so such a rafsi stays a plain chip.
    let can_add_rafsi = can_add_to_jvozba && vlacku_rafsi_allows_jvozba(rafsi);
    page_find_wrap(page_find_text(display_rafsi), move |children| {
        if signals.jvozba_open() && can_add_rafsi {
            let rafsi_value = rafsi_value.clone();
            let source_value = source_value.clone();
            let label = format!("Add rafsi {rafsi_value} from {source_value}");
            rsx! {
                button {
                    class: "chip rafsi-chip dictionary-jvozba-add-pill dictionary-jvozba-add-pill-hint",
                    r#type: "button",
                    aria_label: "{label}",
                    onclick: move |_| add_vlacku_jvozba_rafsi(
                        &mut jvozba_pane,
                        rafsi_value.clone(),
                        Some(source_value.clone()),
                    ),
                    {children}
                }
            }
        } else {
            rsx! { span { class: "chip rafsi-chip", {children} } }
        }
    })
}

/// The inline content of a definition, a note or an etymology. Math is
/// drawn but not searched.
#[requires(true)]
#[ensures(ret.len() == spans.len())]
pub(super) fn vlacku_inline_views(
    spans: &[VlackuInline],
    signals: VlackuCardSignals,
    base_path: &str,
    orthography: GentufaOrthography,
) -> Vec<PageFindNode> {
    spans
        .iter()
        .map(|span| match span.as_data() {
            data!(VlackuInline::Text(text)) => page_find_text(text.as_str()),
            data!(VlackuInline::Math(math)) => {
                let math = math.clone();
                page_find_excluded(PageFindExclusion::Math, move || render_vlacku_math(&math))
            }
            data!(VlackuInline::WordRef {
                label,
                href,
                can_add_to_jvozba
            }) => vlacku_inline_word_ref_view(
                signals,
                *can_add_to_jvozba,
                label,
                href,
                base_path,
                orthography,
            ),
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
pub(super) fn vlacku_inline_word_ref_view(
    signals: VlackuCardSignals,
    can_add_to_jvozba: bool,
    label: &str,
    href: &str,
    base_path: &str,
    orthography: GentufaOrthography,
) -> PageFindNode {
    let mut jvozba_pane = signals.jvozba_pane;
    let word_value = label.to_owned();
    let resolved_href = resolved_href_with_base_path(base_path, href);
    let tooltip = dictionary_tooltip_for_word(base_path, label);
    let base_path = base_path.to_owned();
    let route = jbotci_route_from_href(&base_path, &resolved_href);
    page_find_wrap(
        page_find_text(display_lojban_text(orthography, label)),
        move |children| {
            let pane_open = signals.jvozba_open();
            let word_value = word_value.clone();
            if pane_open && can_add_to_jvozba {
                let button = rsx! {
                    button {
                        class: "dictionary-word-link dictionary-jvozba-add-link-hint",
                        r#type: "button",
                        title: "Add to jvozba",
                        onclick: move |_| add_vlacku_jvozba_word(&mut jvozba_pane, word_value.clone(), None),
                        {children}
                    }
                };
                match &tooltip {
                    Some(card) => rsx! {
                        span { class: "dictionary-tooltip-host",
                            {button}
                            { render_dictionary_tooltip(card, TooltipHeadwordTrigger::not_link_to_headword(), &base_path, orthography) }
                        }
                    },
                    None => button,
                }
            } else if pane_open {
                rsx! { span { class: "dictionary-word-link", {children} } }
            } else if let Some(card) = &tooltip {
                let trigger = TooltipHeadwordTrigger::for_link(&base_path, &resolved_href, card);
                rsx! {
                    span { class: "dictionary-tooltip-host",
                        { render_route_link_with_child("dictionary-word-link", &resolved_href, route.clone(), children) }
                        { render_dictionary_tooltip(card, trigger, &base_path, orthography) }
                    }
                }
            } else {
                render_route_link_with_child(
                    "dictionary-word-link",
                    &resolved_href,
                    route.clone(),
                    children,
                )
            }
        },
    )
}
