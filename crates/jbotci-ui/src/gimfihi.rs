use super::*;

pub(super) const GIMFIHI_QUICK_REFERENCE_MAU_LOJBAN: &str = "mau";
pub(super) const GIMFIHI_QUICK_REFERENCE_MAU_IPA: &str = "maw";
pub(super) const GIMFIHI_QUICK_REFERENCE_KLAMA_LOJBAN: &str = "klama";
pub(super) const GIMFIHI_QUICK_REFERENCE_KLAMA_IPA: &str = "ˈkla.ma";
pub(super) const GIMFIHI_IPA_HELP_TRIGGER_ID: &str = "gimfihi-ipa-help-trigger";
pub(super) const GIMFIHI_IPA_HELP_CLOSE_ID: &str = "gimfihi-ipa-help-close";
pub(super) const GIMFIHI_IPA_HELP_DIALOG_ID: &str = "gimfihi-ipa-help-dialog";
pub(super) const GIMFIHI_IPA_HELP_FINE_PRINT: &str = "Under the classic scorer, sounds are reduced to the nearest Lojban letter before comparison; the phonetic scorer (when available) compares sounds directly without this reduction.";

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
#[component]
pub(super) fn GimfihiPage(
    gimfihi_draft_state: Signal<GimfihiWebState>,
    gimfihi_committed_state: Signal<GimfihiWebState>,
    gimfihi_source_word_memory: Signal<BTreeMap<String, String>>,
    find: PageFindPresentation,
) -> Element {
    rsx! {
        section { class: "spa-page dictionary-page gimfihi-page",
            h1 { class: "sr-only", "jbotci gimfi'i" }
            div { class: "gimfihi-shell",
                GimfihiControlsPanel {
                    gimfihi_draft_state,
                    gimfihi_committed_state,
                    gimfihi_source_word_memory,
                }
                { render_page_find_presentation(&find) }
            }
        }
    }
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
#[component]
pub(super) fn GimfihiControlsPanel(
    gimfihi_draft_state: Signal<GimfihiWebState>,
    gimfihi_committed_state: Signal<GimfihiWebState>,
    gimfihi_source_word_memory: Signal<BTreeMap<String, String>>,
) -> Element {
    let draft_state = gimfihi_draft_state.read().clone();
    let ipa_help_open = use_signal(|| false);
    let row_alert = use_signal(|| None);
    render_gimfihi_controls(
        gimfihi_draft_state,
        gimfihi_committed_state,
        gimfihi_source_word_memory,
        ipa_help_open,
        row_alert,
        &draft_state,
    )
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_gimfihi_controls(
    mut gimfihi_draft_state: Signal<GimfihiWebState>,
    mut gimfihi_committed_state: Signal<GimfihiWebState>,
    mut gimfihi_source_word_memory: Signal<BTreeMap<String, String>>,
    ipa_help_open: Signal<bool>,
    mut row_alert: Signal<Option<GimfihiRowAlert>>,
    state: &GimfihiWebState,
) -> Element {
    let current_preset = state
        .preset
        .map(|preset| preset.as_str().to_owned())
        .unwrap_or_default();
    let scorer = state.scorer.as_str();
    let collision_scope = state.check_collisions.as_str();
    let preset_options = gimfihi_preset_options_for_state(state);
    let language_suggestions = gimfihi_language_suggestions();
    let ipa_help_is_open = *ipa_help_open.read();
    rsx! {
        div { class: "gimfihi-form",
            div { class: "gimfihi-preset-row",
                label { class: "gimfihi-control gimfihi-preset-control",
                    span { class: "gimfihi-control-label", "Preset" }
                    select {
                        class: "gimfihi-select",
                        value: "{current_preset}",
                        onchange: move |event| {
                            let value = event.value();
                            let current = gimfihi_draft_state.read().clone();
                            let source_words = gimfihi_source_word_memory.with_mut(|memory| {
                                update_gimfihi_source_word_memory(memory, &current);
                                memory.clone()
                            });
                            let next = match value.parse::<GimfihiPreset>() {
                                Ok(preset) => gimfihi_state_for_selected_preset(&current, Some(preset), &source_words),
                                Err(_) => gimfihi_state_with_explicit_custom_weights(&current),
                            };
                            refresh_gimfihi_row_alert(&next, row_alert);
                            gimfihi_draft_state.set(next);
                        },
                        option { value: "", "custom" }
                        for option in preset_options.iter() {
                            option {
                                value: "{option.value}",
                                "{option.label}"
                            }
                        }
                    }
                }
                label { class: "gimfihi-control gimfihi-scorer-control",
                    span { class: "gimfihi-control-label", "Scorer" }
                    select {
                        class: "gimfihi-select",
                        value: "{scorer}",
                        onchange: move |event| {
                            let mut next = gimfihi_draft_state.read().clone();
                            next.scorer = if event.value() == GimfihiScorer::Phonetic.as_str() {
                                GimfihiScorer::Phonetic
                            } else {
                                GimfihiScorer::Classic
                            };
                            gimfihi_draft_state.set(next);
                        },
                        option { value: "classic", "Classic" }
                        option { value: "phonetic", "Phonetic" }
                    }
                }
            }
            div { class: "gimfihi-source-table-wrap",
                datalist { id: "gimfihi-language-options",
                    for language in language_suggestions.iter() {
                        option { value: "{language}" }
                    }
                }
                table { class: "gimfihi-source-table",
                    thead {
                        tr {
                            th { class: "gimfihi-language-column", "Language" }
                            th { "Weight" }
                            th {
                                span { class: "gimfihi-word-column-heading",
                                    span { "Word" }
                                    button {
                                        id: GIMFIHI_IPA_HELP_TRIGGER_ID,
                                        class: "gimfihi-ipa-help-button",
                                        r#type: "button",
                                        aria_label: "Open IPA input quick reference",
                                        aria_haspopup: "dialog",
                                        aria_controls: GIMFIHI_IPA_HELP_DIALOG_ID,
                                        aria_expanded: if ipa_help_is_open { "true" } else { "false" },
                                        title: "IPA input help",
                                        onclick: move |_| set_gimfihi_ipa_help_open(ipa_help_open, true),
                                        span { aria_hidden: "true", "?" }
                                    }
                                }
                            }
                            th { class: "gimfihi-actions-column", "Actions" }
                        }
                    }
                    tbody {
                        for (index, source) in state.sources.iter().enumerate() {
                            { render_gimfihi_source_row(gimfihi_draft_state, gimfihi_source_word_memory, row_alert, state, index, source) }
                        }
                        { render_gimfihi_add_source_row(gimfihi_draft_state) }
                    }
                }
            }
            if ipa_help_is_open {
                { render_gimfihi_ipa_help_modal(ipa_help_open) }
            }
            div { class: "gimfihi-option-row",
                div { class: "gimfihi-shape-group", role: "group", aria_label: "Gismu shapes",
                    { render_gimfihi_shape_toggle(gimfihi_draft_state, state, GismuShape::Ccvcv) }
                    { render_gimfihi_shape_toggle(gimfihi_draft_state, state, GismuShape::Cvccv) }
                }
                label { class: "compact-check gimfihi-checkbox",
                    input {
                        r#type: "checkbox",
                        checked: state.all_letters,
                        onchange: move |_| {
                            let mut next = gimfihi_draft_state.read().clone();
                            next.all_letters = !next.all_letters;
                            gimfihi_draft_state.set(next);
                        },
                    }
                    span { "use all letters" }
                }
                label { class: "gimfihi-inline-select gimfihi-collision-control",
                    span { "collisions" }
                    select {
                        class: "gimfihi-select",
                        value: "{collision_scope}",
                        onchange: move |event| {
                            let mut next = gimfihi_draft_state.read().clone();
                            if let Ok(scope) = event.value().parse::<CollisionScope>() {
                                next.check_collisions = scope;
                            }
                            gimfihi_draft_state.set(next);
                        },
                        option { value: "all", "all" }
                        option { value: "official", "official" }
                        option { value: "none", "none" }
                    }
                }
                label { class: "compact-check gimfihi-checkbox",
                    input {
                        r#type: "checkbox",
                        checked: state.show_collisions,
                        onchange: move |_| {
                            let mut next = gimfihi_draft_state.read().clone();
                            next.show_collisions = !next.show_collisions;
                            gimfihi_draft_state.set(next);
                        },
                    }
                    span { "show collisions" }
                }
                label { class: "compact-check gimfihi-checkbox",
                    input {
                        r#type: "checkbox",
                        checked: state.require_free_short_rafsi,
                        onchange: move |_| {
                            let mut next = gimfihi_draft_state.read().clone();
                            next.require_free_short_rafsi = !next.require_free_short_rafsi;
                            gimfihi_draft_state.set(next);
                        },
                    }
                    span { "require free rafsi" }
                }
                button {
                    class: "btn-parse gimfihi-generate-button",
                    r#type: "button",
                    onclick: move |_| {
                        let normalized = normalize_gimfihi_state(&gimfihi_draft_state.read());
                        // Judge the draft before either signal write. A bad row
                        // keeps the typed draft, the last result, and the URL.
                        if let Some(alert) = first_gimfihi_row_alert(&normalized) {
                            row_alert.set(Some(alert));
                            return;
                        }
                        row_alert.set(None);
                        let submitted = gimfihi_submission_state(&normalized);
                        gimfihi_draft_state.set(submitted.clone());
                        gimfihi_committed_state.set(submitted);
                    },
                    "Generate"
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_gimfihi_ipa_help_modal(ipa_help_open: Signal<bool>) -> Element {
    rsx! {
        div { class: "gimfihi-ipa-help-overlay",
            div {
                class: "gimfihi-ipa-help-backdrop",
                aria_hidden: "true",
                onclick: move |_| set_gimfihi_ipa_help_open(ipa_help_open, false),
            }
            section {
                id: GIMFIHI_IPA_HELP_DIALOG_ID,
                class: "gimfihi-ipa-help-dialog",
                role: "dialog",
                aria_modal: "true",
                aria_labelledby: "gimfihi-ipa-help-title",
                aria_describedby: "gimfihi-ipa-help-fine-print",
                onkeydown: move |event| {
                    let key = event.data().key();
                    if key == Key::Escape {
                        event.prevent_default();
                        set_gimfihi_ipa_help_open(ipa_help_open, false);
                    } else if key == Key::Tab {
                        event.prevent_default();
                        schedule_gimfihi_ipa_help_focus(GIMFIHI_IPA_HELP_CLOSE_ID);
                    }
                },
                header { class: "gimfihi-ipa-help-header",
                    div {
                        h2 { id: "gimfihi-ipa-help-title", "IPA input quick reference" }
                        p { "Accepted symbols and classic-scoring reductions" }
                    }
                    button {
                        id: GIMFIHI_IPA_HELP_CLOSE_ID,
                        class: "gimfihi-ipa-help-close",
                        r#type: "button",
                        aria_label: "Close IPA input quick reference",
                        title: "Close",
                        autofocus: true,
                        onclick: move |_| set_gimfihi_ipa_help_open(ipa_help_open, false),
                        span { aria_hidden: "true", "×" }
                    }
                }
                div { class: "gimfihi-ipa-help-body",
                    section { class: "gimfihi-ipa-help-section",
                        h3 { "Input forms" }
                        p {
                            "Enter Lojban scoring letters directly, or put narrow phonetic IPA from the supported inventory in square brackets, such as "
                            code { "[kæt]" }
                            ". Transcribe the actual sounds within that inventory. Apply positional allophones and omit grammatical endings."
                        }
                    }

                    div { class: "gimfihi-ipa-help-facts",
                        section { class: "gimfihi-ipa-help-fact inventory",
                            h3 { "1. Accepted symbol inventory" }
                            p {
                                "Every IPA symbol listed in the chart is accepted input independently of scorer choice."
                            }
                        }
                        section { class: "gimfihi-ipa-help-fact classic",
                            h3 { "2. Classic-scorer mapping" }
                            p {
                                "The Classic result column shows how the classic scorer treats each accepted sound before comparison."
                            }
                        }
                    }
                    p {
                        id: "gimfihi-ipa-help-fine-print",
                        class: "gimfihi-ipa-help-fine-print",
                        "{GIMFIHI_IPA_HELP_FINE_PRINT}"
                    }

                    section { class: "gimfihi-ipa-help-section",
                        h3 { "Consonants and glides" }
                        div { class: "gimfihi-ipa-help-table-scroll",
                            table { class: "gimfihi-ipa-help-table",
                                thead {
                                    tr {
                                        th { scope: "col", "Classic result" }
                                        th { scope: "col", "Accepted IPA symbols" }
                                    }
                                }
                                tbody {
                                    { render_gimfihi_ipa_mapping_row("p", "p") }
                                    { render_gimfihi_ipa_mapping_row("b", "b") }
                                    { render_gimfihi_ipa_mapping_row("t", "t ʈ") }
                                    { render_gimfihi_ipa_mapping_row("d", "d ɖ") }
                                    { render_gimfihi_ipa_mapping_row("k", "k q") }
                                    { render_gimfihi_ipa_mapping_row("g", "g ɡ") }
                                    { render_gimfihi_ipa_mapping_row("f", "f ɸ pf") }
                                    { render_gimfihi_ipa_mapping_row("v", "v ʋ") }
                                    { render_gimfihi_ipa_mapping_row("s", "s θ ts") }
                                    { render_gimfihi_ipa_mapping_row("z", "z ð dz") }
                                    { render_gimfihi_ipa_mapping_row("c", "ʃ ɕ ʂ tʃ tɕ ʈʂ") }
                                    { render_gimfihi_ipa_mapping_row("j", "ʒ ʑ ʐ dʒ dʑ ɖʐ") }
                                    { render_gimfihi_ipa_mapping_row("x", "x ɣ χ ħ h ɦ ç") }
                                    { render_gimfihi_ipa_mapping_row("m", "m ɱ") }
                                    { render_gimfihi_ipa_mapping_row("n", "n ŋ ɳ ɴ") }
                                    { render_gimfihi_ipa_mapping_row("l", "l ɫ ɭ") }
                                    { render_gimfihi_ipa_mapping_row("r", "r ɾ ɹ ɻ ʀ ʁ ɽ") }
                                    { render_gimfihi_ipa_mapping_row("i glide", "j ʝ ɥ") }
                                    { render_gimfihi_ipa_mapping_row("u glide", "w") }
                                    { render_gimfihi_ipa_mapping_row("ni", "ɲ") }
                                    { render_gimfihi_ipa_mapping_row("li", "ʎ") }
                                    { render_gimfihi_ipa_mapping_row("dropped", "ʔ ʕ") }
                                }
                            }
                        }
                    }

                    section { class: "gimfihi-ipa-help-section",
                        h3 { "Vowels" }
                        div { class: "gimfihi-ipa-help-table-scroll",
                            table { class: "gimfihi-ipa-help-table",
                                thead {
                                    tr {
                                        th { scope: "col", "Classic result" }
                                        th { scope: "col", "Accepted IPA symbols" }
                                    }
                                }
                                tbody {
                                    { render_gimfihi_ipa_mapping_row("i", "i ɪ ɨ y ʏ") }
                                    { render_gimfihi_ipa_mapping_row("u", "u ʊ ɯ ʉ") }
                                    { render_gimfihi_ipa_mapping_row("e", "e ɛ ø œ ɘ ɜ") }
                                    { render_gimfihi_ipa_mapping_row("o", "o ɔ ɒ ɤ ɵ") }
                                    { render_gimfihi_ipa_mapping_row("a", "a æ ɐ ɑ ʌ") }
                                }
                            }
                        }
                    }

                    div { class: "gimfihi-ipa-modifier-columns",
                        section { class: "gimfihi-ipa-help-section",
                            h3 { "Meaningful modifiers" }
                            p { class: "gimfihi-ipa-help-section-intro", "Accepted input; classic result:" }
                            ul {
                                li { code { "ʲ" } " adds an " code { "i" } "-glide" }
                                li { code { "ʷ" } " adds a " code { "u" } "-glide" }
                                li { code { "◌̃" } " adds " code { "m" } " before a labial, otherwise " code { "n" } }
                                li { code { "˞" } " adds " code { "r" } }
                            }
                        }
                        section { class: "gimfihi-ipa-help-section",
                            h3 { "Ignored detail" }
                            p { class: "gimfihi-ipa-help-section-intro", "Accepted input; ignored by classic scoring:" }
                            p {
                                "Length " code { "ː" }
                                ", aspiration " code { "ʰ" }
                                ", emphasis " code { "ˤ" }
                                ", tone, and stress " code { "ˈ ˌ" }
                                ". The base segment still maps normally."
                            }
                        }
                    }

                    p { class: "gimfihi-ipa-schwa-note",
                        strong { "Bare " code { "ə" } " is rejected." }
                        " It has no unambiguous Lojban vowel. Transcribe the full vowel nearest the sound actually pronounced in that word."
                    }

                    section { class: "gimfihi-ipa-help-section",
                        h3 { "Live Lojban preview" }
                        p { class: "gimfihi-ipa-examples",
                            span {
                                code { "{GIMFIHI_QUICK_REFERENCE_MAU_LOJBAN}" }
                                " → " code { "[{GIMFIHI_QUICK_REFERENCE_MAU_IPA}]" }
                            }
                            span {
                                code { "{GIMFIHI_QUICK_REFERENCE_KLAMA_LOJBAN}" }
                                " → " code { "[{GIMFIHI_QUICK_REFERENCE_KLAMA_IPA}]" }
                            }
                        }
                        p { class: "gimfihi-ipa-help-section-intro",
                            "Plain Lojban source inputs show their deterministic IPA rendering beneath the input before you select Generate. Bracketed IPA inputs show no redundant preview."
                        }
                    }
                }
            }
        }
    }
}

#[requires(!classic_result.is_empty())]
#[requires(!accepted_symbols.is_empty())]
#[ensures(true)]
pub(super) fn render_gimfihi_ipa_mapping_row(
    classic_result: &'static str,
    accepted_symbols: &'static str,
) -> Element {
    rsx! {
        tr {
            th { scope: "row", code { "{classic_result}" } }
            td { "{accepted_symbols}" }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn set_gimfihi_ipa_help_open(mut ipa_help_open: Signal<bool>, open: bool) {
    ipa_help_open.set(open);
    let focus_target = if open {
        GIMFIHI_IPA_HELP_CLOSE_ID
    } else {
        GIMFIHI_IPA_HELP_TRIGGER_ID
    };
    schedule_gimfihi_ipa_help_focus(focus_target);
}

#[requires(element_id == GIMFIHI_IPA_HELP_TRIGGER_ID || element_id == GIMFIHI_IPA_HELP_CLOSE_ID)]
#[ensures(true)]
pub(super) fn schedule_gimfihi_ipa_help_focus(element_id: &'static str) {
    platform::schedule_visual_measure_task(move || async move {
        focus_gimfihi_ipa_help_element_scheduled(element_id).await;
    });
}

#[cfg(target_arch = "wasm32")]
#[requires(element_id == GIMFIHI_IPA_HELP_TRIGGER_ID || element_id == GIMFIHI_IPA_HELP_CLOSE_ID)]
#[ensures(true)]
pub(super) async fn focus_gimfihi_ipa_help_element_scheduled(element_id: &'static str) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Some(element) = document
        .get_element_by_id(element_id)
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
    else {
        return;
    };
    let _ = element.focus();
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(element_id == GIMFIHI_IPA_HELP_TRIGGER_ID || element_id == GIMFIHI_IPA_HELP_CLOSE_ID)]
#[ensures(true)]
pub(super) async fn focus_gimfihi_ipa_help_element_scheduled(element_id: &'static str) {
    let script = if element_id == GIMFIHI_IPA_HELP_TRIGGER_ID {
        r##"jbotciShell.querySelector("#gimfihi-ipa-help-trigger")?.focus(); return null;"##
    } else {
        r##"jbotciShell.querySelector("#gimfihi-ipa-help-close")?.focus(); return null;"##
    };
    let _ = eval_in_app_shell(script).await;
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(element_id == GIMFIHI_IPA_HELP_TRIGGER_ID || element_id == GIMFIHI_IPA_HELP_CLOSE_ID)]
#[ensures(true)]
pub(super) async fn focus_gimfihi_ipa_help_element_scheduled(element_id: &'static str) {
    let _ = element_id;
}

/// The row Generate refused, and the field it named.
#[invariant(!message.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GimfihiRowAlert {
    index: usize,
    field: GimfihiSourceField,
    message: String,
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|alert| !alert.message.is_empty()))]
fn first_gimfihi_row_alert(state: &GimfihiWebState) -> Option<GimfihiRowAlert> {
    for (index, source) in state.sources.iter().enumerate() {
        if let Err(error) = check_gimfihi_source_row(source, state.preset) {
            let error = error.into_data();
            return Some(new!(GimfihiRowAlert {
                index,
                field: error.field,
                message: error.message,
            }));
        }
    }
    None
}

/// After an edit, a removal, or a preset change, the open alert follows the
/// draft. A draft that has not been refused stays quiet.
#[requires(true)]
#[ensures(true)]
fn refresh_gimfihi_row_alert(state: &GimfihiWebState, mut alert: Signal<Option<GimfihiRowAlert>>) {
    if alert.read().is_some() {
        let normalized = normalize_gimfihi_state(state);
        alert.set(first_gimfihi_row_alert(&normalized));
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_gimfihi_source_row(
    mut gimfihi_draft_state: Signal<GimfihiWebState>,
    mut gimfihi_source_word_memory: Signal<BTreeMap<String, String>>,
    row_alert: Signal<Option<GimfihiRowAlert>>,
    state: &GimfihiWebState,
    index: usize,
    source: &GimfihiWebSource,
) -> Element {
    let row_count = state.sources.len();
    let weight_value = gimfihi_source_weight_value(state, source);
    let min_weight = GIMFIHI_MIN_WEIGHT.to_string();
    let max_weight = GIMFIHI_MAX_WEIGHT.to_string();
    let language = source.language.clone();
    let word = source.word.clone();
    let preview = gimfihi_source_word_preview(&source.word);
    let alert = row_alert.read().clone();
    let field_message = |field: GimfihiSourceField| {
        alert
            .as_ref()
            .filter(|alert| alert.index == index && alert.field == field)
            .map(|alert| alert.message.clone())
    };
    let language_message = field_message(GimfihiSourceField::Language);
    let weight_message = field_message(GimfihiSourceField::Weight);
    let word_message = field_message(GimfihiSourceField::Word)
        .filter(|message| preview.error.as_deref() != Some(message.as_str()));
    let language_invalid = if language_message.is_some() {
        "true"
    } else {
        "false"
    };
    rsx! {
        tr { class: "gimfihi-source-row",
            td { class: "gimfihi-language-column",
                input {
                    class: "gimfihi-lang-input",
                    r#type: "text",
                    list: "gimfihi-language-options",
                    spellcheck: "false",
                    value: "{language}",
                    aria_invalid: "{language_invalid}",
                    oninput: move |event| {
                        let next_language = event.value();
                        let current = gimfihi_draft_state.read().clone();
                        if let Some(source) = current.sources.get(index) {
                            gimfihi_source_word_memory.with_mut(|memory| {
                                if gimfihi_source_language_key(&source.language)
                                    != gimfihi_source_language_key(&next_language)
                                {
                                    gimfihi_remove_source_word_memory_entry(memory, &source.language);
                                }
                                gimfihi_set_source_word_memory_entry(
                                    memory,
                                    &next_language,
                                    &source.word,
                                );
                            });
                        }
                        let next = gimfihi_state_with_source_language(&current, index, &next_language);
                        refresh_gimfihi_row_alert(&next, row_alert);
                        gimfihi_draft_state.set(next);
                    },
                }
                if let Some(message) = language_message {
                    div { class: "gimfihi-source-error", role: "alert", "{message}" }
                }
            }
            td {
                div { class: "gimfihi-weight-cell",
                    input {
                        class: "gimfihi-weight-slider",
                        r#type: "range",
                        min: "{min_weight}",
                        max: "{max_weight}",
                        step: "1",
                        value: "{weight_value}",
                        onchange: move |event| {
                            let next = gimfihi_state_with_source_weight(&gimfihi_draft_state.read(), index, &event.value());
                            refresh_gimfihi_row_alert(&next, row_alert);
                            gimfihi_draft_state.set(next);
                        },
                    }
                    input {
                        class: "gimfihi-weight-number",
                        r#type: "number",
                        min: "{min_weight}",
                        max: "{max_weight}",
                        step: "1",
                        value: "{weight_value}",
                        onchange: move |event| {
                            let next = gimfihi_state_with_source_weight(&gimfihi_draft_state.read(), index, &event.value());
                            refresh_gimfihi_row_alert(&next, row_alert);
                            gimfihi_draft_state.set(next);
                        },
                    }
                    if let Some(message) = weight_message {
                        div { class: "gimfihi-source-error", role: "alert", "{message}" }
                    }
                }
            }
            td {
                div { class: "gimfihi-word-cell",
                    input {
                        class: "gimfihi-word-input",
                        r#type: "text",
                        spellcheck: "false",
                        placeholder: "Lojban or [aj piː ej]",
                        value: "{word}",
                        oninput: move |event| {
                            let next_word = event.value();
                            let current = gimfihi_draft_state.read().clone();
                            if let Some(source) = current.sources.get(index) {
                                gimfihi_source_word_memory.with_mut(|memory| {
                                    gimfihi_set_source_word_memory_entry(
                                        memory,
                                        &source.language,
                                        &next_word,
                                    );
                                });
                            }
                            let next = gimfihi_state_with_source_word(&current, index, &next_word);
                            refresh_gimfihi_row_alert(&next, row_alert);
                            gimfihi_draft_state.set(next);
                        },
                    }
                    div { class: "gimfihi-source-preview", aria_live: "polite",
                        if let Some(rendered_ipa) = &preview.rendered_ipa {
                            code { "[{rendered_ipa}]" }
                        }
                    }
                    if let Some(error) = &preview.error {
                        div { class: "gimfihi-source-error", role: "alert",
                            "{error}"
                        }
                    } else if let Some(message) = word_message {
                        div { class: "gimfihi-source-error", role: "alert", "{message}" }
                    }
                }
            }
            td { class: "gimfihi-actions-column",
                button {
                    class: "gimfihi-row-button gimfihi-delete-button",
                    r#type: "button",
                    disabled: row_count <= 1,
                    onclick: move |_| {
                        let current = gimfihi_draft_state.read().clone();
                        if let Some(source) = current.sources.get(index) {
                            gimfihi_source_word_memory.with_mut(|memory| {
                                gimfihi_remove_source_word_memory_entry(memory, &source.language);
                            });
                        }
                        let next = gimfihi_state_without_source(&current, index);
                        refresh_gimfihi_row_alert(&next, row_alert);
                        gimfihi_draft_state.set(next);
                    },
                    "Delete"
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_gimfihi_add_source_row(
    mut gimfihi_draft_state: Signal<GimfihiWebState>,
) -> Element {
    rsx! {
        tr { class: "gimfihi-source-row gimfihi-add-row",
            td { class: "gimfihi-language-column" }
            td {}
            td {}
            td { class: "gimfihi-actions-column",
                button {
                    class: "gimfihi-row-button gimfihi-add-button",
                    r#type: "button",
                    onclick: move |_| {
                        let mut next = gimfihi_state_with_explicit_custom_weights(&gimfihi_draft_state.read());
                        next.sources.push(GimfihiWebSource {
                            language: String::new(),
                            weight: Some("1".to_owned()),
                            word: String::new(),
                        });
                        gimfihi_draft_state.set(next);
                    },
                    "Add"
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_gimfihi_shape_toggle(
    mut gimfihi_draft_state: Signal<GimfihiWebState>,
    state: &GimfihiWebState,
    shape: GismuShape,
) -> Element {
    let selected = state.shapes.iter().any(|current| *current == shape);
    let label = shape.as_str().to_ascii_uppercase();
    rsx! {
        label { class: class_names("compact-check gimfihi-shape-toggle", &[("is-selected", selected)]),
            input {
                r#type: "checkbox",
                checked: selected,
                onchange: move |_| {
                    let next = gimfihi_state_with_shape_toggled(&gimfihi_draft_state.read(), shape);
                    gimfihi_draft_state.set(next);
                },
            }
            span { "{label}" }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_preset_options_for_state(
    state: &GimfihiWebState,
) -> Vec<GimfihiPresetOption> {
    all_presets()
        .iter()
        .map(|preset| GimfihiPresetOption {
            value: preset.as_str().to_owned(),
            label: preset.as_str().to_owned(),
            selected: state.preset == Some(*preset),
        })
        .collect()
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn gimfihi_language_suggestions() -> Vec<String> {
    let mut languages = BTreeSet::new();
    for preset in all_presets() {
        for entry in preset.entries() {
            languages.insert(entry.language.to_owned());
        }
    }
    languages.into_iter().collect()
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_sources_for_preset(preset: GimfihiPreset) -> Vec<GimfihiWebSource> {
    preset
        .entries()
        .iter()
        .map(|entry| GimfihiWebSource {
            language: entry.language.to_owned(),
            weight: None,
            word: String::new(),
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_state_for_selected_preset(
    state: &GimfihiWebState,
    preset: Option<GimfihiPreset>,
    source_words: &BTreeMap<String, String>,
) -> GimfihiWebState {
    let Some(preset) = preset else {
        return gimfihi_state_with_explicit_custom_weights(state);
    };
    let mut words_by_language = source_words.clone();
    words_by_language.extend(state.sources.iter().filter_map(|source| {
        let language = gimfihi_source_language_key(&source.language)?;
        Some((language, source.word.clone()))
    }));
    let mut next = state.clone();
    next.preset = Some(preset);
    next.sources = gimfihi_sources_for_preset(preset)
        .into_iter()
        .map(|mut source| {
            if let Some(word) = gimfihi_source_language_key(&source.language)
                .and_then(|language| words_by_language.get(&language))
            {
                source.word = word.clone();
            }
            source
        })
        .collect();
    next
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_source_word_memory_from_state(
    state: &GimfihiWebState,
) -> BTreeMap<String, String> {
    let mut memory = BTreeMap::new();
    update_gimfihi_source_word_memory(&mut memory, state);
    memory
}

#[requires(true)]
#[ensures(true)]
pub(super) fn update_gimfihi_source_word_memory(
    memory: &mut BTreeMap<String, String>,
    state: &GimfihiWebState,
) {
    for source in &state.sources {
        gimfihi_set_source_word_memory_entry(memory, &source.language, &source.word);
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_set_source_word_memory_entry(
    memory: &mut BTreeMap<String, String>,
    language: &str,
    word: &str,
) {
    let Some(language) = gimfihi_source_language_key(language) else {
        return;
    };
    let word = word.trim();
    if word.is_empty() {
        memory.remove(&language);
    } else {
        memory.insert(language, word.to_owned());
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_remove_source_word_memory_entry(
    memory: &mut BTreeMap<String, String>,
    language: &str,
) {
    if let Some(language) = gimfihi_source_language_key(language) {
        memory.remove(&language);
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|value| !value.is_empty()))]
pub(super) fn gimfihi_source_language_key(language: &str) -> Option<String> {
    let language = language.trim().to_ascii_lowercase();
    (!language.is_empty()).then_some(language)
}

#[requires(true)]
#[ensures(ret.preset.is_none())]
pub(super) fn gimfihi_state_with_explicit_custom_weights(
    state: &GimfihiWebState,
) -> GimfihiWebState {
    let preset = state.preset;
    let mut next = state.clone();
    next.preset = None;
    for source in &mut next.sources {
        if source.weight.is_none() {
            source.weight = Some(gimfihi_preset_weight_text(preset, &source.language));
        }
    }
    next
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_state_with_source_language(
    state: &GimfihiWebState,
    index: usize,
    language: &str,
) -> GimfihiWebState {
    let mut next = state.clone();
    if let Some(source) = next.sources.get_mut(index) {
        source.language = language.to_owned();
    }
    let Some(preset) = state.preset else {
        return next;
    };
    if gimfihi_language_multiset(&next.sources) == gimfihi_preset_language_multiset(preset) {
        next
    } else {
        let mut custom = gimfihi_state_with_explicit_custom_weights(state);
        if let Some(source) = custom.sources.get_mut(index) {
            source.language = language.to_owned();
        }
        custom
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_state_with_source_weight(
    state: &GimfihiWebState,
    index: usize,
    weight: &str,
) -> GimfihiWebState {
    let mut next = state.clone();
    if let Some(source) = next.sources.get_mut(index) {
        source.weight = gimfihi_optional_text(weight);
    }
    next
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_state_with_source_word(
    state: &GimfihiWebState,
    index: usize,
    word: &str,
) -> GimfihiWebState {
    let mut next = state.clone();
    if let Some(source) = next.sources.get_mut(index) {
        source.word = word.to_owned();
    }
    next
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_state_without_source(
    state: &GimfihiWebState,
    index: usize,
) -> GimfihiWebState {
    let mut next = gimfihi_state_with_explicit_custom_weights(state);
    if index < next.sources.len() {
        next.sources.remove(index);
    }
    next
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_state_with_shape_toggled(
    state: &GimfihiWebState,
    shape: GismuShape,
) -> GimfihiWebState {
    let mut next = state.clone();
    if let Some(index) = next.shapes.iter().position(|current| *current == shape) {
        next.shapes.remove(index);
    } else {
        next.shapes.push(shape);
    }
    next
}

#[requires(true)]
#[ensures(ret.count == GIMFIHI_WEB_DEFAULT_COUNT && ret.highlight.is_none())]
#[expensive_ensures({
    let mut expected = draft.clone();
    expected.count = GIMFIHI_WEB_DEFAULT_COUNT;
    expected.highlight = None;
    ret == expected
})]
pub(super) fn gimfihi_submission_state(draft: &GimfihiWebState) -> GimfihiWebState {
    let mut next = draft.clone();
    next.count = GIMFIHI_WEB_DEFAULT_COUNT;
    next.highlight = None;
    next
}

#[requires(!highlight.trim().is_empty())]
#[ensures(ret.highlight.as_ref().is_some_and(|value| value == &highlight.trim().to_ascii_lowercase()))]
#[expensive_ensures({
    let mut expected = state.clone();
    expected.highlight = Some(highlight.trim().to_ascii_lowercase());
    ret == expected
})]
pub(super) fn gimfihi_state_with_highlight(
    state: &GimfihiWebState,
    highlight: &str,
) -> GimfihiWebState {
    let mut next = state.clone();
    next.highlight = Some(highlight.trim().to_ascii_lowercase());
    next
}

#[requires(true)]
#[ensures(ret.count == state.count.saturating_mul(2).clamp(1, GIMFIHI_MAX_COUNT))]
#[expensive_ensures({
    let mut expected = state.clone();
    expected.count = state.count.saturating_mul(2).clamp(1, GIMFIHI_MAX_COUNT);
    ret == expected
})]
pub(super) fn gimfihi_load_more_state(state: &GimfihiWebState) -> GimfihiWebState {
    let mut next = state.clone();
    next.count = state.count.saturating_mul(2).clamp(1, GIMFIHI_MAX_COUNT);
    next
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_language_multiset(sources: &[GimfihiWebSource]) -> Vec<String> {
    let mut languages = sources
        .iter()
        .map(|source| source.language.trim().to_ascii_lowercase())
        .collect::<Vec<_>>();
    languages.sort();
    languages
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_preset_language_multiset(preset: GimfihiPreset) -> Vec<String> {
    let mut languages = preset
        .entries()
        .iter()
        .map(|entry| entry.language.to_owned())
        .collect::<Vec<_>>();
    languages.sort();
    languages
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_source_weight_value(
    state: &GimfihiWebState,
    source: &GimfihiWebSource,
) -> String {
    source
        .weight
        .clone()
        .unwrap_or_else(|| gimfihi_preset_weight_text(state.preset, &source.language))
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn gimfihi_preset_weight_text(preset: Option<GimfihiPreset>, language: &str) -> String {
    preset
        .and_then(|preset| {
            preset
                .entries()
                .iter()
                .find(|entry| entry.language == language.trim())
                .map(|entry| entry.weight.to_string())
        })
        .unwrap_or_else(|| "1".to_owned())
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_optional_text(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_state_has_any_source_word(state: &GimfihiWebState) -> bool {
    state
        .sources
        .iter()
        .any(|source| !source.word.trim().is_empty())
}

#[requires(true)]
#[ensures(!gimfihi_state_has_any_source_word(committed_state) -> !ret)]
pub(super) fn gimfihi_result_panel_is_loading(
    committed_state: &GimfihiWebState,
    result_state: &GimfihiAsyncResultState,
) -> bool {
    let result_current = result_state.state.as_ref() == Some(committed_state);
    gimfihi_state_has_any_source_word(committed_state) && (result_state.loading || !result_current)
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn gimfihi_result_summary(output: &GimfihiOutput) -> String {
    format!(
        "{} candidates, {} shown",
        format_integer_count(output.filtered_count),
        format_integer_count(output.candidates.len())
    )
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn format_integer_count(value: usize) -> String {
    let digits = value.to_string();
    let mut output = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            output.push(',');
        }
        output.push(ch);
    }
    output
}

#[requires(value.is_finite())]
#[ensures(!ret.is_empty())]
pub(super) fn format_gimfihi_score(value: f64) -> String {
    trim_gimfihi_float(&format!("{value:.6}"))
}

#[requires(!value.is_empty())]
#[ensures(!ret.is_empty())]
pub(super) fn trim_gimfihi_float(value: &str) -> String {
    let trimmed = value.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() {
        "0".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// The result panel of gimfi'i, as one page view.
///
/// The view decides here what the panel shows: the loading notice, the
/// worker error, the result errors, the summary, the rows and the paging
/// button. Find indexes the same view, so it sees exactly those texts.
#[allow(clippy::too_many_arguments)]
#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_results_view(
    committed_state: &GimfihiWebState,
    result_state: &GimfihiAsyncResultState,
    gimfihi_committed_state: Signal<GimfihiWebState>,
    gimfihi_result: Signal<GimfihiAsyncResultState>,
    base_path: &str,
    orthography: GentufaOrthography,
) -> PageFindView {
    // Only a finished result for this request can offer a candidate or Load more.
    let finished_match =
        result_state.state.as_ref() == Some(committed_state) && !result_state.loading;
    let result = if finished_match {
        result_state.result.clone()
    } else {
        gimfihi_empty_result(committed_state)
    };
    let mut children = Vec::new();
    if gimfihi_result_panel_is_loading(committed_state, result_state) {
        children.push(page_find_wrap(
            page_find_text("Loading gismu candidates."),
            |children| rsx! { p { class: "gimfihi-status", {children} } },
        ));
    }
    if let Some(error) = &result_state.error {
        children.push(gimfihi_error_view(error));
    }
    if gimfihi_state_has_any_source_word(committed_state) {
        children.extend(result.errors.iter().map(|error| gimfihi_error_view(error)));
    }
    children.push(gimfihi_output_view(
        &result,
        gimfihi_committed_state,
        gimfihi_result,
        base_path,
        orthography,
    ));
    freeze_page_find_view(page_find_seq(children))
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_error_view(error: &str) -> PageFindNode {
    page_find_wrap(page_find_text(error), |children| {
        rsx! { div { class: "spa-error dictionary-error", {children} } }
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_output_view(
    result: &GimfihiWebResult,
    mut gimfihi_committed_state: Signal<GimfihiWebState>,
    gimfihi_result: Signal<GimfihiAsyncResultState>,
    base_path: &str,
    orthography: GentufaOrthography,
) -> PageFindNode {
    let Some(output) = &result.output else {
        return page_find_empty();
    };
    if output.candidates.is_empty() {
        return page_find_wrap(page_find_text("No candidates found."), |children| {
            rsx! { p { class: "dictionary-empty", {children} } }
        });
    }
    let show_collisions = result.state.show_collisions;
    let has_more =
        result.state.count < output.filtered_count && result.state.count < GIMFIHI_MAX_COUNT;
    let rows = output
        .candidates
        .iter()
        .map(|candidate| {
            page_find_keyed(
                candidate.word.clone(),
                gimfihi_candidate_row_view(
                    candidate,
                    show_collisions,
                    gimfihi_committed_state,
                    gimfihi_result,
                    base_path,
                    orthography,
                ),
            )
        })
        .collect();
    let mut children = vec![
        page_find_wrap(
            page_find_text(gimfihi_result_summary(output)),
            |children| rsx! { div { class: "gimfihi-result-summary", {children} } },
        ),
        page_find_wrap(
            page_find_seq(vec![
                page_find_excluded(PageFindExclusion::Chrome, move || {
                    rsx! {
                        thead {
                            tr {
                                th { "Candidate" }
                                th { "Score" }
                                if show_collisions {
                                    th { "Existing" }
                                }
                                th { "possible rafsi" }
                            }
                        }
                    }
                }),
                page_find_wrap(
                    page_find_seq(rows),
                    |children| rsx! { tbody { {children} } },
                ),
            ]),
            |children| {
                rsx! {
                    div { class: "gimfihi-results-table-wrap",
                        table { class: "gimfihi-results-table", {children} }
                    }
                }
            },
        ),
    ];
    if has_more {
        children.push(page_find_wrap(
            page_find_text("Load more"),
            move |children| {
                rsx! {
                    div { class: "load-more-wrap",
                        button {
                            class: "btn-parse load-more-link",
                            r#type: "button",
                            onclick: move |_| {
                                let next = gimfihi_load_more_state(&gimfihi_committed_state.read());
                                gimfihi_committed_state.set(next);
                            },
                            {children}
                        }
                    }
                }
            },
        ));
    }
    page_find_wrap(page_find_seq(children), |children| {
        rsx! { div { class: "gimfihi-results", {children} } }
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_candidate_row_view(
    candidate: &GimfihiCandidate,
    show_collisions: bool,
    mut gimfihi_committed_state: Signal<GimfihiWebState>,
    mut gimfihi_result: Signal<GimfihiAsyncResultState>,
    base_path: &str,
    orthography: GentufaOrthography,
) -> PageFindNode {
    let word = candidate.word.clone();
    let highlighted = candidate.highlighted;
    let row_class = class_names("gimfihi-candidate-row", &[("is-highlighted", highlighted)]);
    let base_path_for_highlight = base_path.to_owned();
    let td = |child: PageFindNode| page_find_wrap(child, |children| rsx! { td { {children} } });
    let mut cells = vec![
        td(page_find_wrap(
            page_find_text(candidate.word.as_str()),
            move |children| {
                let word = word.clone();
                let base_path_for_highlight = base_path_for_highlight.clone();
                rsx! {
                    button {
                        class: "gimfihi-candidate-button",
                        r#type: "button",
                        aria_pressed: pressed_attr(highlighted),
                        onclick: move |_| {
                            let next = gimfihi_state_with_highlight(
                                &gimfihi_committed_state.read(),
                                &word,
                            );
                            let current_result = gimfihi_result.read().clone();
                            if let Some(highlighted_result) = gimfihi_result_state_with_highlight(
                                &base_path_for_highlight,
                                &next,
                                &current_result,
                            ) {
                                gimfihi_result.set(highlighted_result);
                            }
                            gimfihi_committed_state.set(next);
                        },
                        {children}
                    }
                }
            },
        )),
        td(page_find_text(format_gimfihi_score(candidate.score))),
    ];
    if show_collisions {
        let existing = candidate
            .collision
            .as_ref()
            .map(|collision| collision.existing_word.as_str())
            .filter(|word| !word.is_empty());
        cells.push(td(existing.map_or_else(page_find_empty, |word| {
            dictionary_word_link_view("dictionary-tooltip-host", word, base_path, orthography)
        })));
    }
    cells.push(td(gimfihi_rafsis_view(
        candidate.rafsi(),
        base_path,
        orthography,
    )));
    page_find_wrap(page_find_seq(cells), move |children| {
        rsx! { tr { class: "{row_class}", {children} } }
    })
}

/// The rafsi cell of a candidate. A taken rafsi shows one pill for each
/// word that claims it, and each pill repeats the rafsi.
#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_rafsis_view(
    rafsis: &[RafsiCandidate],
    base_path: &str,
    orthography: GentufaOrthography,
) -> PageFindNode {
    if rafsis.is_empty() {
        return page_find_wrap(page_find_text("none"), |children| {
            rsx! { span { class: "gimfihi-rafsi-empty", {children} } }
        });
    }
    let mut pills = Vec::new();
    for rafsi in rafsis {
        match rafsi.availability.as_data() {
            data!(RafsiAvailability::Free) => {
                pills.push(page_find_wrap(page_find_text(rafsi.form.as_str()), |children| {
                    rsx! { span { class: "chip rafsi-chip gimfihi-rafsi-pill is-free", {children} } }
                }));
            }
            data!(RafsiAvailability::Taken { kind, words }) => {
                let tone_class = match kind {
                    RafsiClaimKind::Official => "is-official-taken",
                    RafsiClaimKind::Experimental => "is-experimental-taken",
                };
                for source in words.iter() {
                    pills.push(page_find_wrap(
                        page_find_seq(vec![
                            page_find_wrap(page_find_text(rafsi.form.as_str()), |children| {
                                rsx! { span { class: "rafsi-split-left", {children} } }
                            }),
                            dictionary_word_link_view(
                                "rafsi-split-right dictionary-tooltip-host",
                                source,
                                base_path,
                                orthography,
                            ),
                        ]),
                        move |children| {
                            rsx! { span { class: "rafsi-split-pill gimfihi-rafsi-pill {tone_class}", {children} } }
                        },
                    ));
                }
            }
        }
    }
    page_find_wrap(page_find_seq(pills), |children| {
        rsx! { div { class: "gimfihi-rafsi-list", {children} } }
    })
}
