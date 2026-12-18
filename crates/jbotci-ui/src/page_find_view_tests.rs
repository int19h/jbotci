// Tests for page views: each page draws exactly the leaves that page find
// indexes, in the same order.
use super::*;
use std::cell::RefCell;

thread_local! {
    static VIEW_CASE: RefCell<Option<Rc<dyn Fn() -> PageFindView>>> = RefCell::new(None);
    static VIEW_CASE_QUERY: RefCell<String> = RefCell::new(String::new());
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
        active_index: None,
        result_content: None,
        scroll_request: 0,
    });
    let presentation = present_page_find_view(view, &route_state);
    let count = presentation.paint.match_count();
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
        },
        values,
        "",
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
        script: GentufaScript::Latin,
    }
}

#[requires(true)]
#[ensures(true)]
fn settings_view_case(
    query: &str,
    dialects: DialectSettings,
    requested_dialect: &str,
    embedding: EmbeddingSettingsState,
) -> (String, usize) {
    let requested_dialect = requested_dialect.to_owned();
    render_page_find_view_case(query, move || {
        let settings = use_signal(UserSettings::default);
        let dialect_settings = use_signal(|| dialects.clone());
        let requested = requested_dialect.clone();
        let selected_dialect = use_signal(move || requested.clone());
        let embedding_settings = use_signal(|| embedding.clone());
        let activity = use_signal(AsyncActivityState::default);
        settings_page_view(
            settings,
            dialect_settings,
            selected_dialect,
            embedding_settings,
            activity,
        )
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
        "",
        EmbeddingSettingsState::default(),
    );
    assert_eq!(count, 1, "{html}");
    assert_marks_follow_index(&html, count);
    let (html, count) = settings_view_case(
        "Select a dialect",
        DialectSettings::default(),
        "",
        EmbeddingSettingsState::default(),
    );
    assert_eq!((count, page_find_mark_indexes(&html)), (0, Vec::new()));

    // A stale request falls back to the first custom dialect, so the page
    // shows that dialect's own validation message.
    let dialects = DialectSettings {
        custom_dialects: vec![CustomDialect {
            name: "broken".to_owned(),
            definition: "(".to_owned(),
            show_in_gentufa: true,
        }],
        hidden_builtin_gentufa_dialects: BTreeSet::new(),
    };
    let message = custom_dialect_is_valid(&dialects.custom_dialects, &dialects.custom_dialects[0])
        .expect_err("an unclosed formula is invalid")
        .message()
        .to_owned();
    let (html, count) = settings_view_case(
        &message,
        dialects.clone(),
        "gone",
        EmbeddingSettingsState::default(),
    );
    assert_eq!(count, 1, "{html}");
    assert_marks_follow_index(&html, count);
    let (_, count) = settings_view_case(
        "Definition is valid.",
        dialects,
        "gone",
        EmbeddingSettingsState::default(),
    );
    assert_eq!(count, 0);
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
    let (html, count) =
        settings_view_case("Parsing", DialectSettings::default(), "", embedding.clone());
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
    let (html, count) = settings_view_case("Parsing", DialectSettings::default(), "", closed);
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
        "custom-visible",
        "Show in gentufa",
        "Definition is valid.",
    ] {
        let (html, count) = settings_view_case(
            label,
            dialect_settings.clone(),
            "custom-visible",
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
        "custom-visible",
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
        busy: true,
        progress_percent: Some(40),
        ..EmbeddingSettingsState::default()
    };
    for query in ["e", "n", "o", "Remove", "none"] {
        let (html, count) =
            settings_view_case(query, DialectSettings::default(), "", embedding.clone());
        assert!(count > 0, "{query}");
        assert_marks_follow_index(&html, count);
    }
}

#[requires(true)]
#[ensures(true)]
fn gimfihi_test_state(count: usize, show_collisions: bool) -> GimfihiWebState {
    let mut state = GimfihiWebState::default();
    state.count = count;
    state.show_collisions = show_collisions;
    state.sources[0].word = "cat".to_owned();
    state
}

#[requires(true)]
#[ensures(true)]
fn gimfihi_test_candidate(word: &str, rafsi: serde_json::Value) -> GimfihiCandidate {
    GimfihiCandidate {
        word: word.to_owned(),
        score: 0.5,
        source_scores: Vec::new(),
        collision: None,
        rafsi: Some(serde_json::from_value(rafsi).expect("test rafsi")),
        highlighted: false,
    }
}

#[requires(true)]
#[ensures(true)]
fn gimfihi_test_result(
    state: &GimfihiWebState,
    filtered_count: usize,
    candidates: Vec<GimfihiCandidate>,
) -> GimfihiAsyncResultState {
    GimfihiAsyncResultState {
        state: Some(state.clone()),
        result: GimfihiWebResult {
            state: state.clone(),
            output: Some(GimfihiOutput {
                scorer: Default::default(),
                phonetic_parameters: None,
                resolved_sources: Vec::new(),
                candidate_count: filtered_count,
                filtered_count,
                winner: None,
                highlighted_word: None,
                candidates,
            }),
            preset_options: Vec::new(),
            language_suggestions: Vec::new(),
            errors: Vec::new(),
        },
        meta: None,
        loading: false,
        error: None,
    }
}

#[requires(true)]
#[ensures(true)]
fn gimfihi_view_case(
    query: &str,
    committed: GimfihiWebState,
    result_state: GimfihiAsyncResultState,
    script: GentufaScript,
) -> (String, usize) {
    render_page_find_view_case(query, move || {
        let draft = use_signal(GimfihiWebState::default);
        let committed_signal = use_signal(GimfihiWebState::default);
        let result_signal = use_signal(GimfihiAsyncResultState::default);
        gimfihi_results_view(
            &committed,
            &result_state,
            draft,
            committed_signal,
            result_signal,
            "",
            script,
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
        let (html, count) =
            gimfihi_view_case(query, state.clone(), result.clone(), GentufaScript::Latin);
        assert_eq!(count, 1, "{query}: {html}");
        assert_marks_follow_index(&html, count);
    }

    let empty = gimfihi_test_result(&state, 0, Vec::new());
    let (html, count) = gimfihi_view_case(
        "No candidates found.",
        state.clone(),
        empty,
        GentufaScript::Latin,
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
        GentufaScript::Latin,
    );
    assert_eq!(count, 1, "{html}");
    assert_marks_follow_index(&html, count);

    let mut failed = result.clone();
    failed.error = Some("the worker failed".to_owned());
    let (html, count) = gimfihi_view_case(
        "the worker failed",
        state.clone(),
        failed,
        GentufaScript::Latin,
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
        GentufaScript::Latin,
    );
    assert_eq!(count, 0);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_find_indexes_each_claimant_pill_and_the_empty_rafsi_cell() {
    let state = gimfihi_test_state(3, true);
    let mut taken = gimfihi_test_candidate(
        "cacta",
        serde_json::json!([{
            "form": "bro",
            "shape": "ccv",
            "availability": {"taken": {"kind": "official", "words": ["klama", "bangu"]}},
        }]),
    );
    taken.collision = Some(
        serde_json::from_value(serde_json::json!({
            "kind": "identical",
            "existing-word": "zmadu",
            "existing-word-type": "gismu",
        }))
        .expect("test collision"),
    );
    let empty = gimfihi_test_candidate("cakta", serde_json::json!([]));
    let result = gimfihi_test_result(&state, 2, vec![taken, empty]);

    let (html, count) =
        gimfihi_view_case("bro", state.clone(), result.clone(), GentufaScript::Latin);
    assert_eq!(count, 2, "{html}");
    assert_eq!(page_find_mark_indexes(&html), vec![0, 1]);
    let (html, count) =
        gimfihi_view_case("none", state.clone(), result.clone(), GentufaScript::Latin);
    assert_eq!(count, 1, "{html}");
    assert!(html.contains("gimfihi-rafsi-empty\"><mark"), "{html}");

    // The claimants and the collision link show in the page script.
    for script in [
        GentufaScript::Latin,
        GentufaScript::Cyrillic,
        GentufaScript::Zbalermorna,
    ] {
        for word in ["klama", "bangu", "zmadu"] {
            let shown = display_lojban_text(script, word);
            let (html, count) = gimfihi_view_case(&shown, state.clone(), result.clone(), script);
            assert_eq!(count, 1, "{script:?} {word}: {html}");
            assert_marks_follow_index(&html, count);
        }
    }

    // A hidden collision column has no link to find.
    let hidden = gimfihi_test_state(3, false);
    let mut hidden_result = result;
    hidden_result.state = Some(hidden.clone());
    hidden_result.result.state = hidden.clone();
    let (_, count) = gimfihi_view_case("zmadu", hidden, hidden_result, GentufaScript::Latin);
    assert_eq!(count, 0);
}
#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_find_indexes_card_text_without_controls() {
    let result = new!(VlackuWebResult {
        hidden_by_vote_filter: false,
        state: VlackuWebState::default(),
        cards: vec![new!(VlackuWebCard {
            entry_index: None,
            rank: 1,
            word: "broda".to_owned(),
            display_word: "broda".to_owned(),
            word_type: "gismu".to_owned(),
            word_type_key: "gismu".to_owned(),
            invalid_lojban_word: false,
            selmaho: Some("BRIVLA".to_owned()),
            author: Some(new!(VlackuWebAuthor {
                username: "alice".to_owned(),
                realname: Some("Alice A.".to_owned()),
            })),
            ipa: Some("bɾoda".to_owned()),
            similarity: Some(0.42),
            votes: VlackuVoteDisplay::Known("+7".to_owned()),
            rafsi: vec!["bro".to_owned()],
            glosses: vec!["predicate".to_owned()],
            definition_source: "definition source".to_owned(),
            definition: vec![
                new!(VlackuInline::Text("definition body ".to_owned())),
                new!(VlackuInline::WordRef {
                    label: "klama".to_owned(),
                    href: "/vlacku?mode=word&q=klama".to_owned(),
                    can_add_to_jvozba: true,
                }),
            ],
            notes: vec![new!(VlackuInline::Text("note body".to_owned()))],
            etymology: vec![new!(VlackuInline::Text("etymology body".to_owned()))],
            decomposition: vec![VlackuCompositionPiece {
                kind: VlackuCompositionPieceKind::Rafsi,
                surface: "bro".to_owned(),
                display_surface: "bro".to_owned(),
                sources: vec![new!(jbotci_web_core::VlackuCompositionSource {
                    entry_index: None,
                    word: "broda".to_owned(),
                    href: "/vlacku/broda".to_owned(),
                    is_surface: false,
                })],
            }],
            can_add_to_jvozba: true,
        })],
        word_type_options: Vec::new(),
        dictionary_info: None,
        has_more: true,
        message: Some("semantic message".to_owned()),
        errors: vec!["visible error".to_owned()],
    });
    let fallback_card = result.cards[0].clone().with_data(data! {
        rank: 2,
        word: "fa'onai".to_owned(),
        display_word: "fa'onai".to_owned(),
        invalid_lojban_word: true,
        ipa: None,
        decomposition: Vec::new(),
        can_add_to_jvozba: false,
    });
    let cards = vec![result.cards[0].clone(), fallback_card];
    let result = result.with_data(data! { cards: cards });
    let texts = vlacku_view_leaf_texts(&result, GentufaScript::Latin);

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

    for script in [GentufaScript::Cyrillic, GentufaScript::Zbalermorna] {
        let converted = display_lojban_text(script, "fa'onai");
        assert_ne!(converted, "fa'onai", "{script:?}");
        let texts = vlacku_view_leaf_texts(&result, script);
        assert!(texts.contains(&"fa'onai".to_owned()), "{script:?}");
        assert!(!texts.contains(&converted), "{script:?}");
    }
}

/// A vlacku card for the page-find tests, with no text outside the headword
/// and the decomposition.
#[requires(!word.is_empty())]
#[ensures(ret.word == word)]
fn page_find_vlacku_card(word: &str, decomposition: Vec<VlackuCompositionPiece>) -> VlackuWebCard {
    new!(VlackuWebCard {
        entry_index: None,
        rank: 1,
        word: word.to_owned(),
        display_word: word.to_owned(),
        word_type: "lujvo".to_owned(),
        word_type_key: "lujvo".to_owned(),
        invalid_lojban_word: false,
        selmaho: None,
        author: None,
        ipa: None,
        similarity: None,
        votes: VlackuVoteDisplay::Hidden,
        rafsi: Vec::new(),
        glosses: Vec::new(),
        definition_source: String::new(),
        definition: Vec::new(),
        notes: Vec::new(),
        etymology: Vec::new(),
        decomposition,
        can_add_to_jvozba: false,
    })
}

/// A decomposition piece with one source for the page-find tests.
#[requires(!surface.is_empty() && !source.is_empty())]
#[ensures(ret.kind == kind && ret.sources.len() == 1)]
fn page_find_piece(
    kind: VlackuCompositionPieceKind,
    surface: &str,
    source: &str,
) -> VlackuCompositionPiece {
    VlackuCompositionPiece {
        kind,
        surface: surface.to_owned(),
        display_surface: surface.to_owned(),
        sources: vec![new!(jbotci_web_core::VlackuCompositionSource {
            entry_index: None,
            word: source.to_owned(),
            href: format!("/vlacku/{source}"),
            is_surface: surface == source,
        })],
    }
}

/// A hyphen piece, which has no source.
#[requires(!surface.is_empty())]
#[ensures(ret.kind == VlackuCompositionPieceKind::Hyphen && ret.sources.is_empty())]
fn page_find_hyphen(surface: &str) -> VlackuCompositionPiece {
    VlackuCompositionPiece {
        kind: VlackuCompositionPieceKind::Hyphen,
        surface: surface.to_owned(),
        display_surface: surface.to_owned(),
        sources: Vec::new(),
    }
}

/// The cards of `spageti'ykukte`, of its source `spageti`, of the short form
/// `actce'ybau`, and of `spageti'yspageti`, which repeats the full form and
/// ends in a whole-word part with the same spelling.
#[requires(true)]
#[ensures(ret.len() == 4)]
fn page_find_composition_cards() -> Vec<VlackuWebCard> {
    use VlackuCompositionPieceKind::{FuivlaRafsi, Rafsi};
    vec![
        page_find_vlacku_card(
            "spageti'ykukte",
            vec![
                page_find_piece(FuivlaRafsi, "spageti", "spageti"),
                page_find_hyphen("'y"),
                page_find_piece(Rafsi, "kukte", "kukte"),
            ],
        ),
        page_find_vlacku_card("spageti", Vec::new()),
        page_find_vlacku_card(
            "actce'ybau",
            vec![
                page_find_piece(FuivlaRafsi, "actce", "actce'o"),
                page_find_hyphen("'y"),
                page_find_piece(Rafsi, "bau", "bangu"),
            ],
        ),
        page_find_vlacku_card(
            "spageti'yspageti",
            vec![
                page_find_piece(FuivlaRafsi, "spageti", "spageti"),
                page_find_hyphen("'y"),
                page_find_piece(Rafsi, "spageti", "spageti"),
            ],
        ),
    ]
}

/// The leaf texts of the dictionary page for `result`, in page order.
#[requires(true)]
#[ensures(true)]
fn vlacku_view_leaf_texts(result: &VlackuWebResult, script: GentufaScript) -> Vec<String> {
    let result = result.clone();
    page_find_view_leaf_texts(move || {
        let state = result.state.clone();
        vlacku_page_view(
            &state,
            &vlacku_test_result_state(&result),
            use_signal(|| VlackuDraftState::from_state(VlackuWebState::default())),
            use_signal(VlackuWebState::default),
            vlacku_test_signals(false),
            use_signal(|| None),
            use_signal(|| None),
            "",
            script,
        )
    })
}

/// A ready result for the committed state of `result`.
#[requires(true)]
#[ensures(ret.state.as_ref() == Some(&result.state))]
fn vlacku_test_result_state(result: &VlackuWebResult) -> VlackuAsyncResultState {
    VlackuAsyncResultState {
        state: Some(result.state.clone()),
        result: result.clone(),
        ..VlackuAsyncResultState::default()
    }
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
fn composition_find_view(script: GentufaScript) -> PageFindView {
    let signals = vlacku_test_signals(false);
    let mut children = vec![semantic_search_message_view(
        "dictionary-empty",
        SEMANTIC_SEARCH_SETUP_MESSAGE,
    )];
    children.extend(
        page_find_composition_cards()
            .iter()
            .map(|card| vlacku_card_view(card, signals, "", script)),
    );
    freeze_page_find_view(page_find_seq(children))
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
    // rest as two texts, in English in every script: `Download` and `model`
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
    for script in [
        GentufaScript::Latin,
        GentufaScript::Cyrillic,
        GentufaScript::Zbalermorna,
    ] {
        let zbalermorna = script == GentufaScript::Zbalermorna;
        for (query, expected) in [
            (
                display_lojban_text(script, "spageti"),
                if zbalermorna { 3 } else { 9 },
            ),
            (
                display_lojban_text(script, "actce"),
                if zbalermorna { 1 } else { 3 },
            ),
            (display_lojban_text(script, "kukte"), 2),
            ("Download".to_owned(), 1),
            ("model".to_owned(), 1),
        ] {
            let (html, count) =
                render_page_find_view_case(&query, move || composition_find_view(script));
            assert_eq!(count, expected, "{script:?} {query}: {html}");
            assert_eq!(
                page_find_mark_indexes(&html),
                (0..expected).collect::<Vec<_>>(),
                "{script:?} {query}: {html}"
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
                GentufaScript::Latin,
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

/// A gentufa error result with one diagnostic on `zoi`.
#[requires(true)]
#[ensures(true)]
fn gentufa_diagnostic_result(styled_notes: Vec<DiagnosticStyledNote>) -> GentufaWebResult {
    let diagnostic = crate::tests::test_diagnostic(
        "zoi",
        DiagnosticSeverity::Error,
        "morphology.invalid-zoi-delimiter",
        "invalid",
        0,
        3,
        "here",
    )
    .with_data(data! { styled_notes: styled_notes });
    GentufaWebResult::Error(GentufaError {
        phase: None,
        message: "invalid".to_owned(),
        diagnostics: vec![diagnostic],
    })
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

/// The view of a CLL block, built inside a component.
#[requires(true)]
#[ensures(true)]
fn cll_test_block_view(block: &CllBlock, script: GentufaScript) -> PageFindView {
    let context = CllViewContext {
        site: None,
        pending_cukta_scroll: use_signal(|| None),
        base_path: "",
        script,
    };
    freeze_page_find_view(cll_block_view(context, block))
}

/// The leaf texts of a CLL block, in page order.
#[requires(true)]
#[ensures(true)]
pub(crate) fn cll_test_block_texts(block: &CllBlock, script: GentufaScript) -> Vec<String> {
    let block = block.clone();
    page_find_view_leaf_texts(move || cll_test_block_view(&block, script))
}

/// The leaf texts of a list of inlines, in page order.
#[requires(true)]
#[ensures(true)]
pub(crate) fn cll_test_inline_texts(
    inlines: &[CllInline],
    script: GentufaScript,
    lojban_context: bool,
) -> Vec<String> {
    let inlines = inlines.to_vec();
    page_find_view_leaf_texts(move || {
        let context = CllViewContext {
            site: None,
            pending_cukta_scroll: use_signal(|| None),
            base_path: "",
            script,
        };
        freeze_page_find_view(cll_inlines_view(context, &inlines, lojban_context))
    })
}

/// The number of results for `query` in a CLL block.
#[requires(true)]
#[ensures(true)]
pub(crate) fn cll_test_block_count(query: &str, block: &CllBlock, script: GentufaScript) -> usize {
    let block = block.clone();
    let (html, count) =
        render_page_find_view_case(query, move || cll_test_block_view(&block, script));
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
    script: GentufaScript,
) -> Element {
    let view = cll_test_block_view(block, script);
    let mut route_state = new!(PageFindRouteState {
        query: query.to_owned(),
        active_index: None,
        result_content: None,
        scroll_request: 0,
    });
    if present_page_find_view(view.clone(), &route_state)
        .paint
        .match_count()
        > 0
    {
        // The shell keeps the active result only for the content it was
        // chosen in.
        route_state = route_state.with_data(data! {
            active_index: Some(0),
            result_content: Some(page_find_view_content(&view)),
        });
    }
    let presentation = present_page_find_view(view, &route_state);
    let count = presentation.paint.match_count();
    rsx! {
        div { "data-match-count": "{count}",
            { render_page_find_presentation(&presentation) }
        }
    }
}

/// The leaf texts of a cukta page, in page order.
#[requires(true)]
#[ensures(true)]
pub(crate) fn cukta_test_page_texts(page: &CuktaPageData, script: GentufaScript) -> Vec<String> {
    let page = page.clone();
    page_find_view_leaf_texts(move || {
        cukta_main_view(
            &page,
            use_signal(|| CuktaWebState::default()),
            use_signal(|| CuktaWebState::default()),
            use_signal(|| None),
            "",
            script,
        )
    })
}

/// A cukta page of the given kind with one TOC entry.
#[requires(true)]
#[ensures(true)]
fn cukta_test_page(page_kind: CuktaPageKind) -> CuktaPageData {
    CuktaPageData {
        toc: vec![CuktaTocNode {
            node_id: "toc-them".to_owned(),
            number_label: None,
            label: "them".to_owned(),
            href: "/cukta#toc-them".to_owned(),
            active: false,
            section_id: None,
            current: false,
            children: Vec::new(),
        }],
        current_section_id: None,
        page_kind,
    }
}

/// A section page whose body is the given blocks.
#[requires(true)]
#[ensures(true)]
fn cukta_test_section(blocks: Vec<CllBlock>) -> CuktaPageData {
    cukta_test_page(CuktaPageKind::Section {
        section_heading: "Section heading".to_owned(),
        section_parse_href: None,
        chapter_title: None,
        previous_section: None,
        next_section: None,
        chapter_prelude_blocks: Vec::new(),
        blocks,
    })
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
            GentufaScript::Latin,
        )
    });
    assert_marks_follow_index(&html, count);
    (html, count)
}

#[requires(true)]
#[ensures(true)]
fn cukta_test_paragraph(inlines: Vec<CllInline>) -> CllBlock {
    CllBlock::Paragraph {
        anchor_id: None,
        role: None,
        inlines,
        text: String::new(),
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_find_crosses_inlines_and_skips_the_toc() {
    let page = cukta_test_section(vec![cukta_test_paragraph(vec![
        CllInline::Text("Only ".to_owned()),
        CllInline::Emphasis {
            language: None,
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
        cll_test_block_texts(&block, GentufaScript::Latin),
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
        entries: vec![jbotci_web_core::CuktaIndexEntry {
            key: "needle".to_owned(),
            references: vec![jbotci_web_core::CuktaSectionLink {
                label: "needle".to_owned(),
                href: "/cukta/needle".to_owned(),
            }],
        }],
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
