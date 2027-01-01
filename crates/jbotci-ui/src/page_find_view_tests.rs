// Tests for page views: each page draws exactly the leaves that page find
// indexes, in the same order.
use super::*;
use crate::page_find_fixtures::*;
use std::cell::RefCell;

thread_local! {
    static VIEW_CASE: RefCell<Option<Rc<dyn Fn() -> PageFindView>>> = const { RefCell::new(None) };
    static VIEW_CASE_QUERY: RefCell<String> = const { RefCell::new(String::new()) };
}

#[invariant(::ViewCasePage => true)]
#[derive(Clone, PartialEq, Routable)]
enum ViewCaseRoute {
    #[route("/")]
    ViewCasePage {},
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn ViewCaseApp() -> Element {
    rsx! { Router::<ViewCaseRoute> {} }
}

/// Build the view of the current case inside a component, so it can own
/// signals, and draw it under the current query. The page also prints the
/// number of results in the index.
#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn ViewCasePage() -> Element {
    let build = VIEW_CASE.with(|case| case.borrow().clone().expect("a view case"));
    let query = VIEW_CASE_QUERY.with(|query| query.borrow().clone());
    let view = build();
    let route_state = new!(PageFindRouteState {
        query,
        active: None,
        result_content: None,
        scroll_request: 0,
    });
    let presentation = present_page_find_view(view, &route_state);
    let count = presentation.paint().match_count();
    rsx! {
        span { "data-index-matches": "{count}" }
        { render_page_find_presentation(&presentation) }
    }
}

/// The drawn page of a view case under `query`, and its result count.
#[requires(true)]
#[ensures(true)]
pub(crate) fn render_page_find_view_case(
    query: &str,
    build: impl Fn() -> PageFindView + 'static,
) -> (String, usize) {
    VIEW_CASE.with(|case| *case.borrow_mut() = Some(Rc::new(build)));
    VIEW_CASE_QUERY.with(|slot| *slot.borrow_mut() = query.to_owned());
    let mut dom = VirtualDom::new(ViewCaseApp);
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    let count = html
        .split("data-index-matches=\"")
        .nth(1)
        .and_then(|rest| rest[..rest.find('"')?].parse().ok())
        .expect("the case prints its result count");
    (html, count)
}

/// The result index of every mark, in document order.
#[requires(true)]
#[ensures(true)]
pub(crate) fn page_find_mark_indexes(html: &str) -> Vec<usize> {
    html.split("data-page-find-match-index=\"")
        .skip(1)
        .map(|rest| {
            rest[..rest.find('"').expect("closed attribute")]
                .parse()
                .expect("match index")
        })
        .collect()
}

/// The marked text of every mark, in document order. A mark around markup
/// gives its markup.
#[requires(true)]
#[ensures(true)]
pub(crate) fn page_find_marked_texts(html: &str) -> Vec<String> {
    html.split("data-page-find-match-index=\"")
        .skip(1)
        .map(|rest| {
            let body = &rest[rest.find('>').expect("closed mark tag") + 1..];
            body[..body.find("</mark>").expect("closed mark")].to_owned()
        })
        .collect()
}

/// Every result of the index has its marks on the page, and the marks
/// follow the index order. A result that crosses leaves has several marks
/// in a row with one index.
#[requires(true)]
#[ensures(true)]
pub(crate) fn assert_marks_follow_index(html: &str, count: usize) {
    let mut marks = page_find_mark_indexes(html);
    marks.dedup();
    assert_eq!(marks, (0..count).collect::<Vec<_>>(), "{html}");
}

thread_local! {
    static VIEW_CASE_TEXTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// The leaf texts of a view, in page order. The view is built inside a
/// component, so it can own signals.
#[requires(true)]
#[ensures(true)]
pub(crate) fn page_find_view_leaf_texts(build: impl Fn() -> PageFindView + 'static) -> Vec<String> {
    render_page_find_view_case("", move || {
        let view = build();
        let texts = page_find_view_content(&view)
            .leaves
            .iter()
            .map(|leaf| leaf.text.to_string())
            .collect();
        VIEW_CASE_TEXTS.with(|slot| *slot.borrow_mut() = texts);
        view
    });
    VIEW_CASE_TEXTS.with(|slot| slot.take())
}

/// The gentufa result region for `result`, built inside a component.
#[requires(true)]
#[ensures(true)]
pub(crate) fn gentufa_test_view(
    result: &GentufaWebResult,
    source: &str,
    values: GentufaResultValues,
) -> PageFindView {
    let source = IndexedSource::borrowed(source);
    gentufa_result_view(
        result,
        &source,
        GentufaResultSignals {
            diagnostics_open: use_signal(move || values.diagnostics_open),
            active_diagnostic: use_signal(|| None),
            pending_cukta_scroll: use_signal(|| None),
            view_mode: use_signal(move || values.view_mode),
            output: use_signal(move || values.output),
            toolbar_layout: use_signal(|| GentufaToolbarLayout::OneRow),
            display: use_signal(move || values.display),
            reference_hover: use_signal(ReferenceInteractionState::default),
            activity: use_signal(AsyncActivityState::default),
            export_task: use_signal(|| None),
            export_failure: use_signal(|| None),
        },
        values,
        "",
        None,
        None,
    )
}

/// The values of a gentufa test page.
#[requires(true)]
#[ensures(true)]
pub(crate) fn gentufa_test_values(
    view_mode: GentufaWebViewMode,
    output: GentufaTextOutput,
    show_glosses: bool,
    diagnostics_open: bool,
) -> GentufaResultValues {
    GentufaResultValues {
        diagnostics_open,
        view_mode,
        output,
        display: GentufaDisplayState {
            show_glosses,
            ..GentufaDisplayState::default()
        },
        orthography: GentufaOrthography::Latin,
        result_serial: GentufaResultSerial::fresh(),
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn settings_view_case(
    query: &str,
    dialects: DialectSettings,
    selection: DialectEditorSelection,
    embedding: EmbeddingSettingsState,
) -> (String, usize) {
    let selection = selection.clone();
    render_page_find_view_case(query, move || {
        let settings = use_signal(UserSettings::default);
        let dialect_settings = use_signal(|| dialects.clone());
        let selection = selection.clone();
        let selected_dialect = use_signal(move || selection.clone());
        let removed_notice = use_signal(|| false);
        let embedding_settings = use_signal(|| embedding.clone());
        let embedding_action = use_callback(|_action: EmbeddingSettingsAction| {});
        settings_page_view(
            settings,
            dialect_settings,
            selected_dialect,
            removed_notice,
            embedding_settings,
            embedding_action,
        )
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn default_dialect_editor() -> DialectEditorSelection {
    initial_dialect_settings_selection(&DialectSettings::default())
}

#[requires(true)]
#[ensures(true)]
fn custom_dialect_editor(index: usize, name: &str) -> DialectEditorSelection {
    new!(DialectEditorSelection::Custom {
        index,
        name: name.to_owned(),
        key: 0,
        draft: None
    })
}

#[test]
#[requires(true)]
#[ensures(true)]
fn settings_find_uses_the_resolved_dialect_editor() {
    // An empty request with no custom dialects falls back to the first
    // builtin dialect. The page draws its editor, so find must index it and
    // not the prompt for an unselected dialect.
    let (html, count) = settings_view_case(
        "Definition is valid.",
        DialectSettings::default(),
        default_dialect_editor(),
        EmbeddingSettingsState::default(),
    );
    assert_eq!(count, 1, "{html}");
    assert_marks_follow_index(&html, count);
    let (html, count) = settings_view_case(
        "Select a dialect",
        DialectSettings::default(),
        default_dialect_editor(),
        EmbeddingSettingsState::default(),
    );
    assert_eq!((count, page_find_mark_indexes(&html)), (0, Vec::new()));

    // An out-of-range custom index falls back to the first custom dialect,
    // so the page shows that dialect's own validation message.
    let dialects = DialectSettings {
        custom_dialects: vec![CustomDialect {
            name: "broken".to_owned(),
            definition: "(".to_owned(),
            show_in_gentufa: true,
        }],
        hidden_builtin_gentufa_dialects: BTreeSet::new(),
    };
    let message = custom_dialect_is_valid(&dialects.custom_dialects, 0)
        .expect_err("an unclosed formula is invalid")
        .message()
        .to_owned();
    let (html, count) = settings_view_case(
        &message,
        dialects.clone(),
        custom_dialect_editor(usize::MAX, "missing"),
        EmbeddingSettingsState::default(),
    );
    assert_eq!(count, 1, "{html}");
    assert_marks_follow_index(&html, count);
    let (_, count) = settings_view_case(
        "Definition is valid.",
        dialects,
        custom_dialect_editor(usize::MAX, "missing"),
        EmbeddingSettingsState::default(),
    );
    assert_eq!(count, 0);
}

/// Issue #1468: a cleared dialect field, and characters inserted inside `()`,
/// stay on the settings page. Gentufa can retry a finished formula after `+`.
#[test]
#[requires(true)]
#[ensures(true)]
fn settings_and_gentufa_accept_an_unfinished_dialect_edit() {
    let cleared = [
        ("", "Expected a dialect list."),
        ("(", "Unclosed dialect list."),
        ("(+", "Expected a feature name after + or -."),
        ("(+c", "Unknown dialect feature: C"),
        ("(+cb", "Unknown dialect feature: CB"),
        ("(+cbm", "Unclosed dialect list."),
        ("(+cbm)", "Definition is valid."),
    ];
    for (definition, message) in cleared {
        assert_dialect_editor_message(definition, message);
    }

    let inserted = [
        ("()", "Definition is valid."),
        ("(+)", "Expected a feature name after + or -."),
        ("(+c)", "Unknown dialect feature: C"),
        ("(+cb)", "Unknown dialect feature: CB"),
        ("(+cbm)", "Definition is valid."),
    ];
    for (definition, message) in inserted {
        assert_dialect_editor_message(definition, message);
    }

    let settings = DialectSettings::default();
    assert_eq!(
        resolved_dialect_formula_for_request(&settings, "(+)"),
        "(+)"
    );
    assert_eq!(
        resolved_dialect_formula_for_request(&settings, "(cbm)"),
        "(+CBM)"
    );
}

#[requires(true)]
#[ensures(true)]
fn assert_dialect_editor_message(definition: &str, message: &str) {
    let dialects = DialectSettings {
        custom_dialects: vec![CustomDialect {
            name: "draft".to_owned(),
            definition: definition.to_owned(),
            show_in_gentufa: true,
        }],
        hidden_builtin_gentufa_dialects: BTreeSet::new(),
    };
    let (html, _) = settings_view_case(
        "",
        dialects,
        custom_dialect_editor(0, "draft"),
        EmbeddingSettingsState::default(),
    );
    assert!(
        html.contains(message),
        "definition {definition:?} missing {message:?}\n{html}"
    );
    assert!(
        html.contains(&format!("value=\"{definition}\"")),
        "definition {definition:?} is not in the field\n{html}"
    );
    if message == "Definition is valid." {
        assert!(html.contains("settings-dialect-validation is-ok"), "{html}");
        assert!(!html.contains("is-invalid"), "{html}");
    } else {
        assert!(
            html.contains("settings-dialect-validation is-error"),
            "{html}"
        );
        assert!(html.contains("is-invalid"), "{html}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn settings_find_counts_the_remove_dialog_before_parsing() {
    // The confirmation dialog is drawn inside the semantic search section,
    // before the Parsing section.
    let embedding = EmbeddingSettingsState {
        remove_confirmation_open: true,
        selected_model_label: "Parsing".to_owned(),
        ..EmbeddingSettingsState::default()
    };
    let (html, count) = settings_view_case(
        "Parsing",
        DialectSettings::default(),
        default_dialect_editor(),
        embedding.clone(),
    );
    assert_eq!(count, 2, "{html}");
    assert_eq!(page_find_mark_indexes(&html), vec![0, 1]);
    let dialog = html
        .find("settings-confirmation-card")
        .expect("the dialog is open");
    let first_mark = html
        .find("data-page-find-match-index=\"0\"")
        .expect("first mark");
    let heading = html.find("settings-parsing").expect("the parsing section");
    let second_mark = html
        .find("data-page-find-match-index=\"1\"")
        .expect("second mark");
    assert!(dialog < first_mark && first_mark < heading && heading < second_mark);

    let closed = EmbeddingSettingsState {
        remove_confirmation_open: false,
        ..embedding
    };
    let (html, count) = settings_view_case(
        "Parsing",
        DialectSettings::default(),
        default_dialect_editor(),
        closed,
    );
    assert_eq!(count, 1);
    assert_marks_follow_index(&html, count);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn settings_find_indexes_static_text_without_editable_values() {
    let dialect_settings = DialectSettings {
        custom_dialects: vec![CustomDialect {
            name: "custom-visible".to_owned(),
            definition: "()".to_owned(),
            show_in_gentufa: true,
        }],
        hidden_builtin_gentufa_dialects: BTreeSet::new(),
    };
    for label in [
        "Settings",
        "Semantic search",
        "Embedding model",
        "Status",
        "Download",
        "Parsing",
        "Error context depth",
        "Output",
        "Stress",
        "Glides",
        "Lojban dialects",
        "Builtins",
        "Custom",
        "Add dialect",
        "custom-visible",
        "Show in gentufa",
        "Definition is valid.",
    ] {
        let (html, count) = settings_view_case(
            label,
            dialect_settings.clone(),
            custom_dialect_editor(0, "custom-visible"),
            EmbeddingSettingsState::default(),
        );
        assert!(count >= 1, "missing {label}");
        assert_marks_follow_index(&html, count);
    }
    // The definition is an editable value. It appears only in its text area
    // and in the highlighted copy behind it.
    let (html, count) = settings_view_case(
        "()",
        dialect_settings,
        custom_dialect_editor(0, "custom-visible"),
        EmbeddingSettingsState::default(),
    );
    assert_eq!(count, 0, "{html}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn settings_marks_follow_the_index_in_document_order() {
    let embedding = EmbeddingSettingsState {
        remove_confirmation_open: true,
        generation: 1,
        phase: EmbeddingSettingsPhase::ManualSetup,
        progress_percent: Some(40),
        ..EmbeddingSettingsState::default()
    };
    for query in ["e", "n", "o", "Remove", "none"] {
        let (html, count) = settings_view_case(
            query,
            DialectSettings::default(),
            default_dialect_editor(),
            embedding.clone(),
        );
        assert!(count > 0, "{query}");
        assert_marks_follow_index(&html, count);
    }
}

#[requires(true)]
#[ensures(true)]
fn gimfihi_view_case(
    query: &str,
    committed: GimfihiWebState,
    result_state: GimfihiAsyncResultState,
    orthography: GentufaOrthography,
) -> (String, usize) {
    render_page_find_view_case(query, move || {
        gimfihi_results_view(
            &committed,
            &result_state,
            "",
            orthography,
            LoadMore::test_control(),
        )
    })
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_find_indexes_the_summary_status_and_paging() {
    let state = gimfihi_test_state(3, false);
    let candidates = ["cacta", "cakta", "canta"]
        .into_iter()
        .map(|word| gimfihi_test_candidate(word, serde_json::json!([])))
        .collect();
    let result = gimfihi_test_result(&state, 4, candidates);
    for query in ["cacta", "4 candidates, 3 shown", "Load more"] {
        let (html, count) = gimfihi_view_case(
            query,
            state.clone(),
            result.clone(),
            GentufaOrthography::Latin,
        );
        assert_eq!(count, 1, "{query}: {html}");
        assert_marks_follow_index(&html, count);
    }

    let empty = gimfihi_test_result(&state, 0, Vec::new());
    let (html, count) = gimfihi_view_case(
        "No candidates found.",
        state.clone(),
        empty,
        GentufaOrthography::Latin,
    );
    assert_eq!(count, 1, "{html}");
    assert_marks_follow_index(&html, count);

    // A result for another state is still loading.
    let mut stale = result.clone();
    stale.state = Some(GimfihiWebState::default());
    let (html, count) = gimfihi_view_case(
        "Loading gismu candidates.",
        state.clone(),
        stale,
        GentufaOrthography::Latin,
    );
    assert_eq!(count, 1, "{html}");
    assert_marks_follow_index(&html, count);

    let mut failed = result.clone();
    failed.error = Some("the worker failed".to_owned());
    let (html, count) = gimfihi_view_case(
        "the worker failed",
        state.clone(),
        failed,
        GentufaOrthography::Latin,
    );
    assert_eq!(count, 1, "{html}");

    // Without a source word, the panel shows no loading notice.
    let blank = GimfihiWebState::default();
    let mut loading = gimfihi_test_result(&blank, 0, Vec::new());
    loading.loading = true;
    let (_, count) = gimfihi_view_case(
        "Loading gismu candidates.",
        blank,
        loading,
        GentufaOrthography::Latin,
    );
    assert_eq!(count, 0);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_find_indexes_each_claimant_pill_and_the_empty_rafsi_cell() {
    let state = gimfihi_test_state(3, true);
    let result = gimfihi_test_result(&state, 2, gimfihi_collision_candidates());

    let (html, count) = gimfihi_view_case(
        "bro",
        state.clone(),
        result.clone(),
        GentufaOrthography::Latin,
    );
    assert_eq!(count, 2, "{html}");
    assert_eq!(page_find_mark_indexes(&html), vec![0, 1]);
    let (html, count) = gimfihi_view_case(
        "none",
        state.clone(),
        result.clone(),
        GentufaOrthography::Latin,
    );
    assert_eq!(count, 1, "{html}");
    assert!(html.contains("gimfihi-rafsi-empty\"><mark"), "{html}");

    // The claimants and the collision link show in the page orthography.
    for orthography in [
        GentufaOrthography::Latin,
        GentufaOrthography::Cyrillic,
        GentufaOrthography::Zbalermorna,
    ] {
        for word in ["klama", "bangu", "zmadu"] {
            let shown = display_lojban_text(orthography, word).into_owned();
            let (html, count) =
                gimfihi_view_case(&shown, state.clone(), result.clone(), orthography);
            assert_eq!(count, 1, "{orthography:?} {word}: {html}");
            assert_marks_follow_index(&html, count);
        }
    }

    // A hidden collision column has no link to find.
    let hidden = gimfihi_test_state(3, false);
    let mut hidden_result = result;
    hidden_result.state = Some(hidden.clone());
    hidden_result.result.state = hidden.clone();
    let (_, count) = gimfihi_view_case("zmadu", hidden, hidden_result, GentufaOrthography::Latin);
    assert_eq!(count, 0);
}
#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_find_indexes_card_text_without_controls() {
    let result = vlacku_card_test_result();
    let texts = vlacku_view_leaf_texts(&result, GentufaOrthography::Latin);

    for expected in [
        "semantic message",
        "visible error",
        "broda",
        "/bɾoda/",
        "bro",
        "by alice (Alice A.)",
        "gismu",
        "BRIVLA",
        "42%",
        "+7",
        "definition body ",
        "klama",
        "predicate",
        "note body",
        "etymology: ",
        "etymology body",
        jbotci_search::vlacku::INVALID_LOJBAN_WORD_CARD_MESSAGE,
        "Load more",
    ] {
        assert!(texts.contains(&expected.to_owned()), "missing {expected}");
    }
    let vote_index = texts
        .iter()
        .rposition(|text| text == "+7")
        .expect("vote index");
    let warning_index = texts
        .iter()
        .position(|text| text == jbotci_search::vlacku::INVALID_LOJBAN_WORD_CARD_MESSAGE)
        .expect("warning index");
    let definition_index = texts
        .iter()
        .rposition(|text| text == "definition body ")
        .expect("definition index");
    assert!(vote_index < warning_index && warning_index < definition_index);
    assert!(!texts.contains(&"Dictionary query".to_owned()));
    assert!(!texts.contains(&"jvozba".to_owned()));

    for orthography in [
        GentufaOrthography::Cyrillic,
        GentufaOrthography::Zbalermorna,
    ] {
        let converted = display_lojban_text(orthography, "fa'onai").into_owned();
        assert_ne!(converted, "fa'onai", "{orthography:?}");
        let texts = vlacku_view_leaf_texts(&result, orthography);
        assert!(texts.contains(&"fa'onai".to_owned()), "{orthography:?}");
        assert!(!texts.contains(&converted), "{orthography:?}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn completed_dictionary_notices_survive_normalization() {
    let mut lost = Vec::new();
    for query in [
        "q=%2Fzzzzzzzzz%2F+",
        "q=fa%27onai+",
        "q=%2F%5Elojbangirzu%24%2F+&minVotes=20",
        "mode=rafsi&q=zzzzzzzzz+",
        "mode=sound&q=zzzzzzzzz+",
        "q=%2Fzzzzzzzzz%2F&wordType=brivla",
        "q=%2Fzzzzzzzzz%2F&wordType=gismu&wordType=gismu",
        "q=%2Fzzzzzzzzz%2F&count=2049",
    ] {
        let state = jbotci_web_core::parse_vlacku_web_route("/vlacku", query);
        let result = jbotci_web_core::build_vlacku_web_result(&state);
        let control = vlacku_view_leaf_texts(&result, GentufaOrthography::Latin);
        assert!(!control.is_empty(), "{query}");
        let shown = submitted_dictionary_texts(state, &result, GentufaOrthography::Latin);
        if shown != control {
            lost.push(query);
        }
    }
    assert!(lost.is_empty(), "lost dictionary text for {lost:?}");
}

/// The leaf texts of the dictionary page for `result`, in page order.
#[requires(true)]
#[ensures(true)]
fn vlacku_view_leaf_texts(
    result: &VlackuWebResult,
    orthography: GentufaOrthography,
) -> Vec<String> {
    submitted_dictionary_texts(result.state.clone(), result, orthography)
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_waiting_with_empty_result_shows_loading_and_hides_stale_notices() {
    let stale_empty = vlacku_card_test_result().with_data(data! {
        hidden_by_vote_filter: true,
        cards: Vec::new(),
    });
    let texts = vlacku_view_texts_with_control(
        VlackuWebState::default(),
        &stale_empty,
        GentufaOrthography::Latin,
        LoadMore::default(),
    );
    assert_eq!(texts, vec!["Loading dictionary results.".to_owned()]);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_waiting_with_old_cards_keeps_cards_and_hides_notices_and_load_more() {
    let stale_cards = vlacku_card_test_result();
    let texts = vlacku_view_texts_with_control(
        VlackuWebState::default(),
        &stale_cards,
        GentufaOrthography::Latin,
        LoadMore::default(),
    );
    assert!(texts.iter().any(|text| text == "broda"), "{texts:?}");
    assert!(texts.iter().any(|text| text == "fa'onai"), "{texts:?}");
    for hidden in [
        "Loading dictionary results.",
        "Load more",
        "semantic message",
        "visible error",
        "Show all entries",
    ] {
        assert!(
            !texts.iter().any(|text| text == hidden),
            "{hidden}: {texts:?}"
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_current_result_shows_cards_notices_and_load_more() {
    let current = vlacku_card_test_result();
    let texts = vlacku_view_texts_with_control(
        current.state.clone(),
        &current,
        GentufaOrthography::Latin,
        LoadMore::test_control(),
    );
    for expected in [
        "broda",
        "fa'onai",
        "Load more",
        "semantic message",
        "visible error",
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "{expected}: {texts:?}"
        );
    }
    assert!(
        !texts
            .iter()
            .any(|text| text == "Loading dictionary results."),
        "{texts:?}"
    );

    let vote_filtered = current.with_data(data! {
        hidden_by_vote_filter: true,
        cards: Vec::new(),
    });
    let filtered_texts = vlacku_view_texts_with_control(
        vote_filtered.state.clone(),
        &vote_filtered,
        GentufaOrthography::Latin,
        LoadMore::test_control(),
    );
    assert!(
        filtered_texts.iter().any(|text| text == "Show all entries"),
        "{filtered_texts:?}"
    );
    assert!(
        !filtered_texts
            .iter()
            .any(|text| text == "Loading dictionary results."),
        "{filtered_texts:?}"
    );
}

#[requires(true)]
#[ensures(true)]
fn submitted_dictionary_texts(
    state: VlackuWebState,
    result: &VlackuWebResult,
    orthography: GentufaOrthography,
) -> Vec<String> {
    vlacku_view_texts_with_control(state, result, orthography, LoadMore::test_control())
}

#[requires(true)]
#[ensures(true)]
fn vlacku_view_texts_with_control(
    state: VlackuWebState,
    result: &VlackuWebResult,
    orthography: GentufaOrthography,
    load_more: LoadMore,
) -> Vec<String> {
    let mut page = vlacku_test_result_state(result);
    page.state = Some(state);
    page_find_view_leaf_texts(move || {
        vlacku_page_view(
            &page,
            use_signal(|| VlackuDraftState::from_state(VlackuWebState::default())),
            use_signal(VlackuWebState::default),
            vlacku_test_signals(false),
            "",
            orthography,
            load_more.clone(),
        )
    })
}

/// The card signals of a test component. Call it only while a component
/// renders.
#[requires(true)]
#[ensures(true)]
fn vlacku_test_signals(jvozba_open: bool) -> VlackuCardSignals {
    VlackuCardSignals {
        jvozba_pane: use_signal(|| VlackuJvozbaPaneState {
            open: jvozba_open,
            ..VlackuJvozbaPaneState::default()
        }),
        jvozba_available: use_signal(move || jvozba_open),
        pending_cukta_scroll: use_signal(|| None),
    }
}

/// The setup message for semantic search and the composition cards, as
/// one page view.
#[requires(true)]
#[ensures(true)]
fn composition_find_view(orthography: GentufaOrthography) -> PageFindView {
    let signals = vlacku_test_signals(false);
    let mut children = vec![semantic_search_message_view(
        "dictionary-empty",
        SEMANTIC_SEARCH_SETUP_MESSAGE,
    )];
    children.extend(
        page_find_composition_cards()
            .iter()
            .map(|card| vlacku_card_view(card, signals, "", orthography)),
    );
    freeze_page_find_view(page_find_seq(children))
}

#[test]
#[requires(true)]
#[ensures(true)]
fn outdated_search_notice_links_settings_and_has_one_find_match() {
    let message = "Semantic search data is out of date. Open Settings and press Update.";
    for class_name in ["dictionary-empty", "dictionary-empty cll-search-message"] {
        let texts = page_find_view_leaf_texts(move || {
            freeze_page_find_view(semantic_search_message_view(class_name, message))
        });
        assert_eq!(texts.concat(), message);
        let (html, count) = render_page_find_view_case("Settings", move || {
            freeze_page_find_view(semantic_search_message_view(class_name, message))
        });
        assert_eq!(count, 1, "{html}");
        assert_eq!(html.matches("href=").count(), 1, "{html}");
        assert!(html.contains("href=\"/settings\""), "{html}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_marks_every_composition_and_message_label_in_index_order() {
    // Each case is a page query and the number of labels on the page that
    // contain it. `spageti`: the headword `spageti'ykukte`, its fu'ivla
    // rafsi pill (surface and source), the headword `spageti`, the headword
    // `spageti'yspageti` (twice), its pill (twice), and its last part, a
    // whole word that shows one combined label. `actce`: the headword, the
    // pill surface and the source `actce'o`. `kukte`: one headword and one
    // combined label. The setup message renders its link label and the
    // rest as two texts, in English in every orthography: `Download` and `model`
    // each match once.
    //
    // Zbalermorna writes a word from its morphology, with stress, so a
    // query word matches only where the page writes the same glyphs. A
    // fu'ivla rafsi before `'y` has other glyphs than the word alone. For
    // `spageti` that leaves the headword `spageti` and the two pill source
    // labels, which are the labels that the old collector missed. `actce`
    // matches the start of the source label `actce'o`. `kukte` ends each
    // compound with its own glyphs, so it matches as in Latin.
    assert_eq!(
        format!("{SEMANTIC_SEARCH_SETUP_LINK_LABEL}{SEMANTIC_SEARCH_SETUP_LINK_SUFFIX}"),
        SEMANTIC_SEARCH_SETUP_MESSAGE
    );
    for orthography in [
        GentufaOrthography::Latin,
        GentufaOrthography::Cyrillic,
        GentufaOrthography::Zbalermorna,
    ] {
        let zbalermorna = orthography == GentufaOrthography::Zbalermorna;
        for (query, expected) in [
            (
                display_lojban_text(orthography, "spageti").into_owned(),
                if zbalermorna { 3 } else { 9 },
            ),
            (
                display_lojban_text(orthography, "actce").into_owned(),
                if zbalermorna { 1 } else { 3 },
            ),
            (display_lojban_text(orthography, "kukte").into_owned(), 2),
            ("Download".to_owned(), 1),
            ("model".to_owned(), 1),
        ] {
            let (html, count) =
                render_page_find_view_case(&query, move || composition_find_view(orthography));
            assert_eq!(count, expected, "{orthography:?} {query}: {html}");
            assert_eq!(
                page_find_mark_indexes(&html),
                (0..expected).collect::<Vec<_>>(),
                "{orthography:?} {query}: {html}"
            );
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn rafsi_pills_respect_the_jvozba_guard() {
    for can_add_to_jvozba in [false, true] {
        let (html, _) = render_page_find_view_case("", move || {
            freeze_page_find_view(vlacku_rafsi_pill_view(
                vlacku_test_signals(true),
                can_add_to_jvozba,
                "fa'onai",
                "fa",
                GentufaOrthography::Latin,
            ))
        });
        assert_eq!(
            html.contains("dictionary-jvozba-add-pill"),
            can_add_to_jvozba,
            "{html}"
        );
        assert!(html.contains("rafsi-chip"), "{html}");
    }
}

#[requires(true)]
#[ensures(true)]
fn gentufa_view_case(
    query: &str,
    result: GentufaWebResult,
    values: GentufaResultValues,
) -> (String, usize) {
    render_page_find_view_case(query, move || gentufa_test_view(&result, "zoi", values))
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_find_follows_the_open_state_of_the_diagnostics_pane() {
    let result = gentufa_diagnostic_result(Vec::new());
    for (open, label, other) in [(false, "Show", "Hide"), (true, "Hide", "Show")] {
        let values = gentufa_test_values(
            GentufaWebViewMode::Blocks,
            GentufaTextOutput::Groups,
            true,
            open,
        );
        let (html, count) = gentufa_view_case(label, result.clone(), values);
        assert_eq!(count, 1, "{label}: {html}");
        assert_marks_follow_index(&html, count);
        let (_, count) = gentufa_view_case(other, result.clone(), values);
        assert_eq!(count, 0, "{other}");
        // A collapsed pane draws no card, so its message is not found.
        let (html, count) = gentufa_view_case("1:1: invalid", result.clone(), values);
        assert_eq!(count, usize::from(open), "{html}");
        assert_marks_follow_index(&html, count);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_find_indexes_each_segment_of_a_styled_note() {
    // Two plain segments with the same text are drawn as two texts, so
    // find must have two results in the order of the page.
    let note = DiagnosticStyledNote::new(
        jbotci_diagnostics::DiagnosticNoteMode::Always,
        vec![
            DiagnosticTextSegment::new(DiagnosticTextRole::Plain, "red".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Plain, "red".to_owned()),
        ],
    );
    let values = gentufa_test_values(
        GentufaWebViewMode::Blocks,
        GentufaTextOutput::Groups,
        true,
        true,
    );
    let (html, count) = gentufa_view_case("red", gentufa_diagnostic_result(vec![note]), values);
    assert_eq!(count, 2, "{html}");
    assert_eq!(page_find_mark_indexes(&html), vec![0, 1]);
    assert_eq!(page_find_marked_texts(&html), vec!["red", "red"]);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_marks_follow_the_index_in_document_order() {
    let source = "lo mlatu cu klama .i mi klama";
    let result = jbotci_web_core::parse_gentufa_indexed_for_web(
        &IndexedSource::borrowed(source),
        &GentufaWebOptions::default(),
    );
    for view_mode in [GentufaWebViewMode::Blocks, GentufaWebViewMode::Tree] {
        for output in [
            GentufaTextOutput::Groups,
            GentufaTextOutput::Plain,
            GentufaTextOutput::Mekso,
            GentufaTextOutput::Ipa,
        ] {
            for show_glosses in [false, true] {
                let values = gentufa_test_values(view_mode, output, show_glosses, true);
                // The outputs mark stress, as in `mlátu`, so the queries
                // avoid stressed syllables.
                for query in ["lo", "tu", "cu", "i", "mi"] {
                    let result = result.clone();
                    let (html, count) = render_page_find_view_case(query, move || {
                        gentufa_test_view(&result, source, values)
                    });
                    assert!(count > 0, "{view_mode:?} {output:?} {query}");
                    assert_marks_follow_index(&html, count);
                }
            }
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_mekso_formula_is_searchable_as_one_object() {
    let values = gentufa_test_values(
        GentufaWebViewMode::Blocks,
        GentufaTextOutput::Mekso,
        false,
        true,
    );
    let result = GentufaWebResult::Success(gentufa_outputs_success());
    let (html, count) = gentufa_view_case("2", result, values);
    assert_eq!(count, 1, "{html}");
    assert!(html.contains("mekso-formula"), "{html}");
    assert!(html.contains("<math"), "{html}");
}

/// The words and formulas of the mekso output form one search run. In
/// `li 2 + 2 du li 4`, `2` gives two hits in the first formula, and a query
/// that crosses either edge of a formula gives one hit.
#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_mekso_hits_cross_formula_edges() {
    let source = "li re su'i re du li vo";
    let result = jbotci_web_core::parse_gentufa_indexed_for_web(
        &IndexedSource::borrowed(source),
        &GentufaWebOptions::default(),
    );
    let values = gentufa_test_values(
        GentufaWebViewMode::Blocks,
        GentufaTextOutput::Mekso,
        false,
        true,
    );
    for (query, expected) in [("2", 2), ("2 du", 1), ("li 2", 1), ("du li 4", 1)] {
        let result = result.clone();
        let (html, count) =
            render_page_find_view_case(query, move || gentufa_test_view(&result, source, values));
        assert_eq!(count, expected, "{query}: {html}");
        assert_marks_follow_index(&html, count);
    }
}

/// The view of a CLL block, built inside a component. The block draws the
/// examples and the links that it has on a page of the book.
#[requires(true)]
#[ensures(true)]
fn cll_test_block_view(block: &CllBlock, orthography: GentufaOrthography) -> PageFindView {
    let page = cukta_test_section(vec![block.clone()]);
    let context = CllViewContext {
        references: &page.references,
        pending_cukta_scroll: use_signal(|| None),
        base_path: "",
        orthography,
        language: CllLanguageScope::OUTSIDE,
    };
    freeze_page_find_view(cll_block_view(context, block))
}

/// The leaf texts of a CLL block, in page order.
#[requires(true)]
#[ensures(true)]
pub(crate) fn cll_test_block_texts(
    block: &CllBlock,
    orthography: GentufaOrthography,
) -> Vec<String> {
    let block = block.clone();
    page_find_view_leaf_texts(move || cll_test_block_view(&block, orthography))
}

/// The HTML of a CLL block, drawn with no search.
#[requires(true)]
#[ensures(true)]
pub(crate) fn cll_test_block_html(block: &CllBlock, orthography: GentufaOrthography) -> String {
    let block = block.clone();
    render_page_find_view_case("", move || cll_test_block_view(&block, orthography)).0
}

/// The view of a section page with only a heading, built inside a component.
#[requires(true)]
#[ensures(true)]
fn cll_test_heading_view(
    heading: &jbotci_web_core::CuktaSectionHeading,
    orthography: GentufaOrthography,
) -> PageFindView {
    let references = jbotci_cll::CllPageReferences::default();
    let context = CllViewContext {
        references: &references,
        pending_cukta_scroll: use_signal(|| None),
        base_path: "",
        orthography,
        language: CllLanguageScope::OUTSIDE,
    };
    freeze_page_find_view(cukta_section_view(
        context,
        heading,
        None,
        None,
        None,
        &[],
        &[],
    ))
}

/// The HTML and the leaf texts of a section heading, in page order.
#[requires(true)]
#[ensures(true)]
pub(crate) fn cll_test_heading(
    heading: &jbotci_web_core::CuktaSectionHeading,
    orthography: GentufaOrthography,
) -> (String, Vec<String>) {
    let heading = heading.clone();
    let texts_heading = heading.clone();
    let texts =
        page_find_view_leaf_texts(move || cll_test_heading_view(&texts_heading, orthography));
    let html =
        render_page_find_view_case("", move || cll_test_heading_view(&heading, orthography)).0;
    (html, texts)
}

/// The HTML and the result count of a section heading under `query`.
#[requires(true)]
#[ensures(true)]
pub(crate) fn cll_test_heading_find(
    query: &str,
    heading: &jbotci_web_core::CuktaSectionHeading,
    orthography: GentufaOrthography,
) -> (String, usize) {
    let heading = heading.clone();
    render_page_find_view_case(query, move || cll_test_heading_view(&heading, orthography))
}

/// The leaf texts of a list of inlines, in page order.
#[requires(true)]
#[ensures(true)]
pub(crate) fn cll_test_inline_texts(
    inlines: &[CllInline],
    orthography: GentufaOrthography,
    lojban_context: bool,
) -> Vec<String> {
    let inlines = inlines.to_vec();
    page_find_view_leaf_texts(move || {
        let references = jbotci_cll::CllPageReferences::default();
        let context = CllViewContext {
            references: &references,
            pending_cukta_scroll: use_signal(|| None),
            base_path: "",
            orthography,
            language: CllLanguageScope::OUTSIDE,
        };
        freeze_page_find_view(cll_inlines_view(
            context,
            &inlines,
            CllLanguageScope::lojban_if(lojban_context),
        ))
    })
}

/// The number of results for `query` in a CLL block.
#[requires(true)]
#[ensures(true)]
pub(crate) fn cll_test_block_count(
    query: &str,
    block: &CllBlock,
    orthography: GentufaOrthography,
) -> usize {
    let block = block.clone();
    let (html, count) =
        render_page_find_view_case(query, move || cll_test_block_view(&block, orthography));
    assert_marks_follow_index(&html, count);
    count
}

/// Draw a CLL block under `query` with its first result active. Call it
/// only while a component renders. The page prints its result count.
#[requires(true)]
#[ensures(true)]
pub(crate) fn render_cll_test_block(
    block: &CllBlock,
    query: &str,
    orthography: GentufaOrthography,
) -> Element {
    let view = cll_test_block_view(block, orthography);
    let mut route_state = new!(PageFindRouteState {
        query: query.to_owned(),
        active: None,
        result_content: None,
        scroll_request: 0,
    });
    let drawn = present_page_find_view(view.clone(), &route_state);
    if let Some(index) = &drawn.paint().index
        && let Some(first) = index.matches.first()
    {
        route_state = route_state.with_data(data! {
            active: Some(first.clone()),
            result_content: Some(index.content.clone()),
        });
    }
    let presentation = present_page_find_view(view, &route_state);
    let count = presentation.paint().match_count();
    rsx! {
        div { "data-match-count": "{count}",
            { render_page_find_presentation(&presentation) }
        }
    }
}

/// The leaf texts of a cukta page, in page order.
#[requires(true)]
#[ensures(true)]
pub(crate) fn cukta_test_page_texts(
    page: &CuktaPageData,
    orthography: GentufaOrthography,
) -> Vec<String> {
    let page = page.clone();
    page_find_view_leaf_texts(move || {
        cukta_main_view(
            &page,
            use_signal(|| CuktaWebState::default()),
            use_signal(|| CuktaWebState::default()),
            use_signal(|| None),
            "",
            orthography,
            LoadMore::test_control(),
            None,
        )
    })
}

/// The HTML of a cukta page, drawn with no search.
#[requires(base_path.is_empty() || base_path.starts_with('/'))]
#[ensures(true)]
pub(crate) fn cukta_test_page_html(
    page: &CuktaPageData,
    base_path: &'static str,
    orthography: GentufaOrthography,
) -> String {
    let page = page.clone();
    render_page_find_view_case("", move || {
        cukta_main_view(
            &page,
            use_signal(CuktaWebState::default),
            use_signal(CuktaWebState::default),
            use_signal(|| None),
            base_path,
            orthography,
            LoadMore::test_control(),
            None,
        )
    })
    .0
}

#[requires(true)]
#[ensures(true)]
fn cukta_view_case(query: &str, page: &CuktaPageData) -> (String, usize) {
    let page = page.clone();
    let (html, count) = render_page_find_view_case(query, move || {
        cukta_main_view(
            &page,
            use_signal(CuktaWebState::default),
            use_signal(CuktaWebState::default),
            use_signal(|| None),
            "",
            GentufaOrthography::Latin,
            LoadMore::test_control(),
            None,
        )
    });
    assert_marks_follow_index(&html, count);
    (html, count)
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_find_crosses_inlines_and_skips_the_toc() {
    let page = cukta_test_section(vec![cukta_test_paragraph(vec![
        CllInline::Text("Only ".to_owned()),
        CllInline::Emphasis {
            inlines: vec![CllInline::Text("describes".to_owned())],
        },
        CllInline::Text(" ".to_owned()),
        CllInline::Link {
            target: "#them".to_owned(),
            inlines: vec![CllInline::Text("them".to_owned())],
            kind: CllLinkKind::Section,
        },
    ])]);
    let (html, count) = cukta_view_case("only describes them", &page);
    assert_eq!(
        (count, page_find_mark_indexes(&html)),
        (1, vec![0, 0, 0, 0])
    );
    assert_eq!(
        page_find_marked_texts(&html),
        ["Only ", "describes", " ", "them"]
    );
    let (html, count) = cukta_view_case("them", &page);
    assert_eq!((count, page_find_mark_indexes(&html)), (1, vec![0]));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_find_splits_only_the_elidable_terminator() {
    let rule = |name: &str, token: CllEbnfToken| {
        new!(CllEbnfEntry {
            rule_name: name.to_owned(),
            anchor_id: format!("rule-{name}"),
            rule_href: None,
            rhs: vec![token],
            source_anchor_ids: Vec::new(),
        })
    };
    let block = CllBlock::Ebnf {
        id: None,
        entries: vec![
            rule(
                "a",
                CllEbnfToken::Text {
                    body: "/KU#/".to_owned(),
                },
            ),
            rule(
                "b",
                CllEbnfToken::ElidableTerminator {
                    body: "/KU#/".to_owned(),
                    href: None,
                },
            ),
        ],
    };
    assert_eq!(
        cll_test_block_texts(&block, GentufaOrthography::Latin),
        ["a", "/KU#/", "b", "/KU", "#", "/"]
    );
    let page = cukta_test_section(vec![block]);
    let (html, count) = cukta_view_case("#", &page);
    assert_eq!((count, page_find_mark_indexes(&html)), (2, vec![0, 1]));
    let (html, count) = cukta_view_case("/KU#/", &page);
    assert_eq!(
        (count, page_find_mark_indexes(&html)),
        (2, vec![0, 1, 1, 1])
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_find_covers_the_index_search_and_error_pages() {
    let index = cukta_test_page(CuktaPageKind::Index {
        entries: vec![new!(struct jbotci_web_core::CuktaIndexEntry {
            anchor_id: None,
            path: new!(struct jbotci_cll::CllIndexPath {
                terms: vec![new!(struct jbotci_cll::CllIndexTerm {
                    inlines: vec![CllInline::Text("needle".to_owned())],
                    language: None,
                    sort_text: "needle".to_owned(),
                })],
            }),
            target: new!(jbotci_web_core::CuktaIndexTarget::References {
                references: vec![jbotci_web_core::CuktaSectionLink {
                    label: "needle".to_owned(),
                    href: "/cukta/needle".to_owned(),
                }],
            }),
        })],
    });
    assert_eq!(cukta_view_case("needle", &index).1, 2);

    let search = cukta_test_page(CuktaPageKind::Search {
        state: CuktaWebSearchState::default(),
        mode_options: Vec::new(),
        target_options: Vec::new(),
        results: vec![new!(CuktaSearchResultCard {
            rank: 1,
            similarity_label: None,
            kind: jbotci_cll::CllSearchChunkKind::Paragraph,
            role: None,
            label: "Label".to_owned(),
            href: "/cukta/label".to_owned(),
            section_label: "Section".to_owned(),
            preview: "needle".to_owned(),
        })],
        message: Some(SEMANTIC_SEARCH_SETUP_MESSAGE.to_owned()),
        has_more: true,
        load_more_href: None,
    });
    for query in ["needle", "Download", "Load more"] {
        assert_eq!(cukta_view_case(query, &search).1, 1, "{query}");
    }

    let missing = cukta_test_page(CuktaPageKind::MissingSection);
    for query in ["CLL section not found.", "Start of the book"] {
        assert_eq!(cukta_view_case(query, &missing).1, 1, "{query}");
    }

    let error = cukta_test_page(CuktaPageKind::Error {
        message: "needle".to_owned(),
    });
    assert_eq!(cukta_view_case("needle", &error).1, 1);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_find_matches_inline_math_only_as_a_whole() {
    let page = cukta_test_section(vec![cukta_test_paragraph(vec![
        CllInline::InlineMath {
            text: "L".to_owned(),
            latex: "L".to_owned(),
            markup: "<math><mi>L</mi></math>".to_owned(),
        },
        CllInline::Text(" score".to_owned()),
    ])]);
    assert_eq!(cukta_view_case("L", &page).1, 0);
    let (html, count) = cukta_view_case("L score", &page);
    assert_eq!((count, page_find_mark_indexes(&html)), (1, vec![0, 0]));
}

/// The signals of a find host: the route, the find state, and the inputs of
/// its view.
#[invariant(true)]
#[derive(Clone, Copy)]
struct FindHostSignals {
    route: Signal<AppRoute>,
    state: Signal<PageFindState>,
    leaves: Signal<usize>,
    repaint: Signal<u32>,
}

thread_local! {
    static FIND_HOST_RENDERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A page of `leaves` independent one-byte leaves `x`, drawn through the
/// same hook as the shell. The last leaf is drawn by a child component, so
/// a test can repaint that child alone.
#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn FindHost() -> Element {
    FIND_HOST_RENDERS.with(|renders| renders.set(renders.get() + 1));
    let signals = consume_context::<FindHostSignals>();
    let find = use_page_find_presentation(signals.route, signals.state, move || {
        let count = *signals.leaves.read();
        let mut leaves: Vec<PageFindNode> = (0..count).map(|_| page_find_text("x")).collect();
        if let Some(last) = leaves.pop() {
            leaves.push(page_find_wrap(last, |children| {
                rsx! { RepaintProbe { children } }
            }));
        }
        freeze_page_find_view(page_find_seq(leaves))
    });
    let count = find.paint().match_count();
    rsx! {
        span { "data-index-matches": "{count}" }
        { render_page_find_presentation(find.presentation()) }
    }
}

/// A child that repaints on its own signal. Its children were drawn by the
/// page, so its repaint must keep their marks.
#[allow(non_snake_case)]
#[component]
#[requires(true)]
#[ensures(true)]
fn RepaintProbe(children: Element) -> Element {
    let signals = consume_context::<FindHostSignals>();
    let repaint = *signals.repaint.read();
    rsx! {
        span { "data-repaint": "{repaint}", {children} }
    }
}

/// A find host with `leaves` leaves under `query` on the settings route.
#[requires(true)]
#[ensures(true)]
fn find_host(leaves: usize, query: &str) -> (VirtualDom, FindHostSignals) {
    let mut dom = VirtualDom::new(FindHost);
    let signals = dom.in_runtime(|| {
        let mut state = PageFindState::default();
        set_page_find_query(
            &mut state,
            AppRoute::Settings,
            query.to_owned(),
            PageFindRouteQueryUpdate::Replace,
        );
        FindHostSignals {
            route: Signal::new_in_scope(AppRoute::Settings, ScopeId::ROOT),
            state: Signal::new_in_scope(state, ScopeId::ROOT),
            leaves: Signal::new_in_scope(leaves, ScopeId::ROOT),
            repaint: Signal::new_in_scope(0, ScopeId::ROOT),
        }
    });
    dom.insert_any_root_context(Box::new(signals));
    dom.rebuild_in_place();
    settle_find_host(&mut dom);
    (dom, signals)
}

/// Render, run the effects, and render again until the host is idle. The
/// find hook records the result content in an effect, and the active mark
/// shows only after that.
#[requires(true)]
#[ensures(true)]
fn settle_find_host(dom: &mut VirtualDom) {
    for _ in 0..8 {
        dom.render_immediate_to_vec();
        dom.process_events();
    }
    dom.render_immediate_to_vec();
}

/// The active mark indexes of a drawn page.
#[requires(true)]
#[ensures(true)]
fn active_mark_indexes(html: &str) -> Vec<usize> {
    html.split("<mark ")
        .skip(1)
        .filter(|mark| mark[..mark.find('>').expect("closed mark tag")].contains("is-active"))
        .map(|mark| {
            let rest = &mark[mark
                .find("data-page-find-match-index=\"")
                .expect("an index")
                + 28..];
            rest[..rest.find('"').expect("closed attribute")]
                .parse()
                .expect("match index")
        })
        .collect()
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_work_grows_linearly_and_a_highlight_keeps_the_view() {
    // The page find of the base scanned every earlier entry for each new
    // leaf: 0, 120, 2,016 and 32,640 visits for these sizes. The counters
    // show that each leaf is now read once to project it and once to index
    // it, and that each result piece is pushed once. They count reads and
    // pushes only. A search for the piece list of a leaf before the push is
    // not counted, so a scan there would not show. The index takes that list
    // by the leaf ID instead.
    for count in [1_usize, 16, 64, 256] {
        take_page_find_work();
        let (mut dom, signals) = find_host(count, "");
        let work = take_page_find_work();
        assert_eq!(
            work,
            PageFindWork {
                id_assignments: count,
                ..PageFindWork::default()
            },
            "an empty query projects nothing and calls no matcher, N = {count}"
        );

        let mut state = signals.state;
        dom.in_runtime(|| {
            state.with_mut(|state| {
                set_page_find_query(
                    state,
                    AppRoute::Settings,
                    "x".to_owned(),
                    PageFindRouteQueryUpdate::Replace,
                );
            })
        });
        settle_find_host(&mut dom);
        let html = dioxus::ssr::render(&dom);
        let work = take_page_find_work();
        assert_eq!(
            work,
            PageFindWork {
                id_assignments: 0,
                projections: 1,
                projected_leaves: count,
                indexed_leaves: count,
                piece_insertions: count,
                matcher_calls: count,
            },
            "a new query keeps the view and visits no leaf twice, N = {count}"
        );
        assert_eq!(
            page_find_mark_indexes(&html),
            (0..count).collect::<Vec<_>>(),
            "N = {count}"
        );

        // A navigation step is a highlight-only rerender.
        for expected in [0, 1 % count] {
            dom.in_runtime(|| {
                state.with_mut(|state| {
                    step_find_host(state, AppRoute::Settings, PageFindDirection::Next, count);
                })
            });
            settle_find_host(&mut dom);
            let html = dioxus::ssr::render(&dom);
            assert_eq!(
                take_page_find_work(),
                PageFindWork::default(),
                "a highlight assigns no ID and projects nothing, N = {count}"
            );
            assert_eq!(page_find_mark_indexes(&html).len(), count);
            assert_eq!(active_mark_indexes(&html), vec![expected], "N = {count}");
        }

        dom.in_runtime(|| {
            state.with_mut(|state| {
                set_page_find_query(
                    state,
                    AppRoute::Settings,
                    String::new(),
                    PageFindRouteQueryUpdate::Clear,
                );
            })
        });
        settle_find_host(&mut dom);
        let html = dioxus::ssr::render(&dom);
        assert_eq!(
            take_page_find_work(),
            PageFindWork::default(),
            "N = {count}"
        );
        assert!(page_find_mark_indexes(&html).is_empty());
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn a_child_only_rerender_keeps_the_ids_and_the_active_mark() {
    // Two equal leaves: the first is drawn by the page, the second inside a
    // child that repaints alone.
    let (mut dom, signals) = find_host(2, "x");
    let mut state = signals.state;
    for _ in 0..2 {
        dom.in_runtime(|| {
            state.with_mut(|state| {
                step_find_host(state, AppRoute::Settings, PageFindDirection::Previous, 2)
            })
        });
    }
    settle_find_host(&mut dom);
    let html = dioxus::ssr::render(&dom);
    assert_eq!(page_find_mark_indexes(&html), vec![0, 1]);
    assert_eq!(active_mark_indexes(&html), vec![0]);
    dom.in_runtime(|| {
        state
            .with_mut(|state| step_find_host(state, AppRoute::Settings, PageFindDirection::Next, 2))
    });
    settle_find_host(&mut dom);

    let page_renders = FIND_HOST_RENDERS.with(|renders| renders.get());
    let mut repaint = signals.repaint;
    for generation in 1..=2 {
        take_page_find_work();
        dom.in_runtime(|| repaint.set(generation));
        settle_find_host(&mut dom);
        let html = dioxus::ssr::render(&dom);
        assert_eq!(
            FIND_HOST_RENDERS.with(|renders| renders.get()),
            page_renders
        );
        assert!(
            html.contains(&format!("data-repaint=\"{generation}\"")),
            "{html}"
        );
        assert_eq!(take_page_find_work(), PageFindWork::default());
        assert_eq!(page_find_mark_indexes(&html), vec![0, 1], "{html}");
        assert_eq!(active_mark_indexes(&html), vec![1], "{html}");
        // The repainted child holds the second result.
        let child = &html[html.find("data-repaint").expect("the child")..];
        assert_eq!(page_find_mark_indexes(child), vec![1]);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn a_new_query_with_the_same_results_still_steps() {
    let (mut dom, signals) = find_host(2, "x");
    let mut state = signals.state;
    dom.in_runtime(|| {
        state.with_mut(|state| {
            set_page_find_query(
                state,
                AppRoute::Settings,
                "X".to_owned(),
                PageFindRouteQueryUpdate::Replace,
            );
        })
    });
    settle_find_host(&mut dom);
    dom.in_runtime(|| {
        state
            .with_mut(|state| step_find_host(state, AppRoute::Settings, PageFindDirection::Next, 2))
    });
    settle_find_host(&mut dom);
    let html = dioxus::ssr::render(&dom);
    assert_eq!(page_find_mark_indexes(&html), vec![0, 1], "{html}");
    assert_eq!(active_mark_indexes(&html), vec![0], "{html}");
}

/// Each leaf in FindHost has one match on its single byte.
#[requires(count > 0)]
#[ensures(true)]
fn step_find_host(
    state: &mut PageFindState,
    route: AppRoute,
    direction: PageFindDirection,
    count: usize,
) {
    let matches: Vec<_> = (0..count)
        .map(|index| {
            new!(PageFindMatch {
                leaf: PageFindLeafId(index),
                index,
                range: new!(PageFindTextRange {
                    byte_start: 0,
                    byte_end: 1
                }),
            })
        })
        .collect();
    update_page_find_active(state, route, direction, &matches);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn report_button_label_in_error_pane_is_indexed() {
    let report = new!(struct super::problem_report::ProblemReport {
        version: "1".into(), browser: "test".into(), page: None,
        error: Some("worker failed".into()), text: None,
    });
    let view = freeze_page_find_view(page_find_wrap(
        page_find_seq(vec![
            page_find_text("worker failed"),
            super::problem_report::problem_report_button(report),
        ]),
        |children| rsx! { div { class: "spa-error", {children} } },
    ));
    let texts = page_find_view_content(&view)
        .leaves
        .iter()
        .map(|leaf| leaf.text.to_string())
        .collect::<Vec<_>>();
    assert_eq!(texts, ["worker failed", "Report this problem"]);
}
