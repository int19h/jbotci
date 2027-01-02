// Test-only host for the page-find browser test.
//
// The host mounts the real find control and the real page component of one
// route with an injected page state, through the same view builder and the
// same find hook as the shell. The browser test types into the control and
// reads the marks on the page. The host is built only with the
// `web-page-find-tests` feature, so the shipping bundle has none of it.
//
// The test drives the renderer with `pump`, so it decides when timers and
// renders run. That lets it queue a scroll and act before the scroll runs.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Waker};

use wasm_bindgen::prelude::wasm_bindgen;
use web_sys::{Event as BrowserEvent, EventTarget};

use super::browser_dom::DomListener;
use super::page_find_fixtures::*;
use super::*;

type Renderer = Pin<Box<dyn Future<Output = ()>>>;

/// A change that the test asks the mounted host to make. The host applies it
/// in its own scope, so its signal writes reach the renderer.
#[invariant(::Orthography(_) => true)]
#[invariant(::GentufaView { .. } => true)]
#[invariant(::ReplaceGentufa => true)]
#[invariant(::RepaintRow(row) => *row < KEYED_ROWS.len())]
#[derive(Clone, Copy)]
enum HostRequest {
    ReplaceGentufa,
    Orthography(GentufaOrthography),
    /// Bump the local signal of one row of the `keyed-rows` case.
    RepaintRow(usize),
    GentufaView {
        mode: GentufaWebViewMode,
        output: GentufaTextOutput,
        glosses: bool,
    },
}

/// The case that the host mounts, and the channel for later requests.
#[invariant(!case.is_empty())]
struct HostSlot {
    case: String,
    target: EventTarget,
    request: Cell<Option<HostRequest>>,
}

thread_local! {
    static RENDERER: RefCell<Option<Renderer>> = const { RefCell::new(None) };
    static SLOT: RefCell<Option<Rc<HostSlot>>> = const { RefCell::new(None) };
    /// The indexed leaves of the last render, as `id|text`.
    static LEAVES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Renders of the host, the parent of every page.
    static HOST_RENDERS: Cell<u32> = const { Cell::new(0) };
    /// Builds of the find view. Each build assigns the leaf IDs again.
    static VIEW_BUILDS: Cell<u32> = const { Cell::new(0) };
    /// The local signals of the rows of the `keyed-rows` case.
    static ROW_SIGNALS: RefCell<Vec<Signal<u32>>> = const { RefCell::new(Vec::new()) };
}

/// The rows of the `keyed-rows` case. Each row has its own key and holds one
/// result for the query `ta`.
const KEYED_ROWS: [&str; 3] = ["cacta", "tamca", "zbata"];

#[invariant(::Host => true)]
#[derive(Clone, PartialEq, Routable)]
enum HostRoute {
    #[route("/")]
    Host {},
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn HostApp() -> Element {
    rsx! { Router::<HostRoute> {} }
}

/// Mount the host with the injected state of `case`.
#[requires(!case.is_empty())]
#[ensures(true)]
#[wasm_bindgen]
pub fn mount(case: String) {
    let slot = Rc::new(new!(HostSlot {
        case,
        target: EventTarget::new().expect("host event target"),
        request: Cell::new(None),
    }));
    SLOT.with_borrow_mut(|current| *current = Some(slot.clone()));
    let config =
        dioxus::web::Config::new().history(Rc::new(dioxus::history::MemoryHistory::default()));
    let dom = VirtualDom::new(HostApp).with_root_context(slot);
    RENDERER.with_borrow_mut(|renderer| {
        assert!(renderer.is_none(), "one host at a time");
        *renderer = Some(Box::pin(async { dioxus::web::run(dom, config).await }));
    });
    pump();
}

/// Run every render and task that is ready.
#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn pump() {
    RENDERER.with_borrow_mut(|renderer| {
        let renderer = renderer.as_mut().expect("mounted host");
        assert!(
            renderer
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
    });
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn unmount() {
    RENDERER.with_borrow_mut(|renderer| drop(renderer.take()));
    SLOT.with_borrow_mut(|slot| drop(slot.take()));
}

/// The leaves that the find index of the last render holds, in order, as
/// `id|text`. It is empty when the query is empty.
#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn leaf_ids() -> Vec<String> {
    LEAVES.with_borrow(Clone::clone)
}

/// The renders of the host and the builds of its find view so far.
#[requires(true)]
#[ensures(ret.len() == 2)]
#[wasm_bindgen]
pub fn render_counts() -> Vec<u32> {
    vec![HOST_RENDERS.with(Cell::get), VIEW_BUILDS.with(Cell::get)]
}

/// Repaint row `row` of the `keyed-rows` case through its own signal.
#[requires(row < KEYED_ROWS.len())]
#[ensures(true)]
#[wasm_bindgen]
pub fn repaint_row(row: usize) {
    request(new!(HostRequest::RepaintRow(row)));
}

/// Show Lojban text in `orthography`: `latin`, `cyrillic` or `zbalermorna`.
#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn set_orthography(orthography: String) {
    request(new!(HostRequest::Orthography(parse_orthography(
        &orthography
    ))));
}

/// Show the gentufa result as `blocks` or `tree`, with the text output
/// `groups`, `plain`, `mekso` or `ipa`, and with or without glosses.
#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn set_gentufa_view(mode: String, output: String, glosses: bool) {
    let mode = match mode.as_str() {
        "blocks" => GentufaWebViewMode::Blocks,
        "tree" => GentufaWebViewMode::Tree,
        other => panic!("unknown gentufa view {other}"),
    };
    let output = match output.as_str() {
        "groups" => GentufaTextOutput::Groups,
        "plain" => GentufaTextOutput::Plain,
        "mekso" => GentufaTextOutput::Mekso,
        "ipa" => GentufaTextOutput::Ipa,
        other => panic!("unknown gentufa output {other}"),
    };
    request(new!(HostRequest::GentufaView {
        mode: mode,
        output: output,
        glosses: glosses,
    }));
}

/// Replace the displayed result for the export regression test.
#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn replace_gentufa() {
    request(new!(HostRequest::ReplaceGentufa));
}

/// `text` as the page shows Lojban text in `orthography`.
#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn lojban_text(orthography: String, text: String) -> String {
    display_lojban_text(parse_orthography(&orthography), &text).into_owned()
}

/// The warning text of a card for a word that is not valid Lojban.
#[requires(true)]
#[ensures(!ret.is_empty())]
#[wasm_bindgen]
pub fn invalid_card_message() -> String {
    jbotci_search::vlacku::INVALID_LOJBAN_WORD_CARD_MESSAGE.to_owned()
}

/// The validation message of the custom dialect in the `settings-stale`
/// case.
#[requires(true)]
#[ensures(!ret.is_empty())]
#[wasm_bindgen]
pub fn stale_dialect_message() -> String {
    let dialects = broken_dialect_settings();
    custom_dialect_is_valid(&dialects.custom_dialects, 0)
        .expect_err("an unclosed formula is invalid")
        .message()
        .to_owned()
}

#[requires(true)]
#[ensures(true)]
fn parse_orthography(orthography: &str) -> GentufaOrthography {
    match orthography {
        "latin" => GentufaOrthography::Latin,
        "cyrillic" => GentufaOrthography::Cyrillic,
        "zbalermorna" => GentufaOrthography::Zbalermorna,
        other => panic!("unknown orthography {other}"),
    }
}

#[requires(true)]
#[ensures(true)]
fn request(request: HostRequest) {
    SLOT.with_borrow(|slot| {
        let slot = slot.as_ref().expect("mounted host");
        slot.request.set(Some(request));
        slot.target
            .dispatch_event(&BrowserEvent::new("request").expect("host event"))
            .expect("dispatch host request");
    });
}

/// Route page signals with the initial values of a fresh shell and the real
/// list owner seeded from `case`.
#[requires(!case.is_empty())]
#[ensures(true)]
fn use_host_route_page_signals(case: &str) -> (Signal<AppRoute>, RoutePageSignals) {
    let gentufa = GentufaWebState::default();
    let embedding_settings = use_signal(EmbeddingSettingsState::default);
    let activity = use_signal(AsyncActivityState::default);
    // Forward only `CancelRemove` to the app dispatcher.
    // `Select`, `Download`, `Update`, and `ConfirmRemove` write browser storage
    // or start worker tasks.
    // This isolated host does not configure the embedding worker.
    let embedding_action = use_callback(move |action: EmbeddingSettingsAction| {
        if matches!(
            action.as_data(),
            data!(EmbeddingSettingsAction::CancelRemove)
        ) {
            dispatch_embedding_settings_action(embedding_settings, activity, action);
        }
    });
    let cukta_page = use_signal(CuktaAsyncPageState::default);
    let cukta_draft_state = use_signal(CuktaWebState::default);
    let cukta_committed_state = use_signal(CuktaWebState::default);
    let vlacku_draft_state = use_signal(|| VlackuDraftState::from_state(VlackuWebState::default()));
    let vlacku_committed_state = use_signal(VlackuWebState::default);
    let vlacku_result = use_signal(VlackuAsyncResultState::default);
    let gimfihi_draft_state = use_signal(GimfihiWebState::default);
    let gimfihi_committed_state = use_signal(GimfihiWebState::default);
    let gimfihi_result = use_signal(GimfihiAsyncResultState::default);
    let route = use_signal(|| AppRoute::Settings);
    let lists = use_list_owner(
        route,
        "",
        embedding_settings,
        activity,
        vlacku_committed_state,
        vlacku_draft_state,
        vlacku_result,
        cukta_committed_state,
        cukta_draft_state,
        cukta_page,
        gimfihi_committed_state,
        gimfihi_result,
    );
    let pages = RoutePageSignals {
        settings: use_signal(UserSettings::default),
        dialect_settings: use_signal(DialectSettings::default),
        settings_dialect_selection: use_signal(|| {
            initial_dialect_settings_selection(&DialectSettings::default())
        }),
        dialect_removed_notice: use_signal(|| false),
        embedding_settings,
        activity,
        embedding_action,
        input_text: use_signal(String::new),
        dialect: use_signal(String::new),
        gentufa_dialect_picker_open: use_signal(|| false),
        parsed_text_explicit: use_signal(|| true),
        parsed_text: use_signal(String::new),
        parsed_dialect: use_signal(String::new),
        gentufa_url_write_intent: use_signal(|| GentufaUrlWriteIntent::ReplaceCurrent),
        gentufa_page: use_signal(GentufaAsyncPageState::default),
        gentufa_diagnostics_open: use_signal(|| true),
        gentufa_active_diagnostic: use_signal(|| None),
        gentufa_input_diagnostic_tooltip: use_signal(|| None),
        view_mode: use_signal(move || gentufa.view_mode),
        gentufa_output: use_signal(move || gentufa.output),
        toolbar_layout: use_signal(|| GentufaToolbarLayout::OneRow),
        gentufa_display: use_signal(move || GentufaDisplayState {
            show_elided: gentufa.show_elided,
            show_glosses: gentufa.show_glosses,
            show_compounds: gentufa.show_compounds,
        }),
        reference_hover: use_signal(ReferenceInteractionState::default),
        export_task: use_signal(|| None),
        export_failure: use_signal(|| None),
        cukta_page,
        cukta_draft_state,
        cukta_committed_state,
        cukta_toc_filter: use_signal(String::new),
        cukta_toc_pinned: use_signal(|| false),
        cukta_toc_expansion: use_signal(load_cukta_toc_expansion),
        cukta_toc_width: use_signal(load_cukta_toc_width),
        cukta_toc_resize: use_signal(|| None),
        cukta_toc_overlay_visible: use_signal(|| false),
        cukta_toc_forced_autohide: use_signal(cukta_toc_forced_autohide_active),
        cukta_edition_release_fits: CuktaEditionReleaseFitState {
            verdict: use_signal(cukta_edition_release_fit_unmounted),
            claim: use_signal(CuktaEditionFitClaim::new),
        },
        pending_cukta_scroll: use_signal(|| None),
        vlacku_draft_state,
        vlacku_committed_state,
        vlacku_result,
        vlacku_controls: VlackuControlsState::use_new(),
        jvozba_pane: use_signal(VlackuJvozbaPaneState::default),
        jvozba_available: use_signal(|| false),
        gimfihi_draft_state,
        gimfihi_committed_state,
        gimfihi_result,
        gimfihi_source_word_memory: use_signal(BTreeMap::new),
        gimfihi_show_row_errors: use_signal(|| false),
        load_more: use_callback(move |()| lists.control()),
    };
    let case = case.to_owned();
    let mut route_init = route;
    use_hook(move || {
        let injected = inject_case(&case, pages);
        route_init.set(injected);
        lists.seed_injected();
    });
    (route, pages)
}

/// The custom dialect of the `settings-stale` case: its definition does
/// not parse.
#[requires(true)]
#[ensures(ret.custom_dialects.len() == 1)]
fn broken_dialect_settings() -> DialectSettings {
    DialectSettings {
        custom_dialects: vec![CustomDialect {
            name: "broken".to_owned(),
            definition: "(".to_owned(),
            show_in_gentufa: true,
        }],
        hidden_builtin_gentufa_dialects: Default::default(),
    }
}

/// Write the page state of `case` into the host signals, and give its
/// route.
#[requires(!case.is_empty())]
#[ensures(true)]
fn inject_case(case: &str, mut pages: RoutePageSignals) -> AppRoute {
    match case {
        "dictionary-card-denpa" | "dictionary-card-semau" => AppRoute::Settings,
        "settings-default" => AppRoute::Settings,
        "settings-remove" => {
            pages.embedding_settings.set(EmbeddingSettingsState {
                webgpu_available: Some(true),
                remove_confirmation_open: true,
                selected_model_label: "Parsing".to_owned(),
                ..EmbeddingSettingsState::default()
            });
            AppRoute::Settings
        }
        "settings-stale" => {
            pages.dialect_settings.set(broken_dialect_settings());
            pages
                .settings_dialect_selection
                .set(new!(DialectEditorSelection::Custom {
                    index: usize::MAX,
                    name: "missing".to_owned(),
                    key: 0,
                    draft: None,
                }));
            AppRoute::Settings
        }
        "settings-mirror" => {
            pages.dialect_settings.set(DialectSettings {
                custom_dialects: vec![CustomDialect {
                    name: "mirror".to_owned(),
                    definition: "((po ↦ lo su'u))".to_owned(),
                    show_in_gentufa: true,
                }],
                hidden_builtin_gentufa_dialects: Default::default(),
            });
            pages
                .settings_dialect_selection
                .set(new!(DialectEditorSelection::Custom {
                    index: 0,
                    name: "mirror".to_owned(),
                    key: 0,
                    draft: None,
                }));
            AppRoute::Settings
        }
        "cukta-them" => {
            inject_cukta(
                pages,
                cukta_test_section(vec![cukta_test_paragraph(vec![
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
                ])]),
            );
            AppRoute::Cukta
        }
        "cukta-ebnf" => {
            let rule = |name: &str, token: CllEbnfToken| {
                new!(CllEbnfEntry {
                    rule_name: name.to_owned(),
                    anchor_id: format!("rule-{name}"),
                    rule_href: None,
                    rhs: vec![token],
                    source_anchor_ids: Vec::new(),
                })
            };
            inject_cukta(
                pages,
                cukta_test_section(vec![CllBlock::Ebnf {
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
                }]),
            );
            AppRoute::Cukta
        }
        "cukta-index" => {
            inject_cukta(
                pages,
                cukta_test_page(CuktaPageKind::Index {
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
                }),
            );
            AppRoute::Cukta
        }
        "cukta-search" => {
            inject_cukta(
                pages,
                cukta_test_page(CuktaPageKind::Search {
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
                }),
            );
            AppRoute::Cukta
        }
        "cukta-report-loading" => AppRoute::Cukta,
        "cukta-report-failure" => {
            pages.cukta_page.set(cukta_async_error_state(
                CuktaWebState::default(),
                "The worker failed.",
            ));
            AppRoute::Cukta
        }
        "cukta-error" => {
            inject_cukta(
                pages,
                cukta_test_page(CuktaPageKind::Error {
                    message: "needle".to_owned(),
                }),
            );
            AppRoute::Cukta
        }
        "cukta-math" => {
            inject_cukta(
                pages,
                cukta_test_section(vec![cukta_test_paragraph(vec![
                    CllInline::InlineMath {
                        text: "L".to_owned(),
                        latex: "L".to_owned(),
                        markup: "<math><mi>L</mi></math>".to_owned(),
                    },
                    CllInline::Text(" score".to_owned()),
                ])]),
            );
            AppRoute::Cukta
        }
        // Compatibility variants that find folds: a mathematical italic
        // letter, a superscript digit, a ligature and fullwidth letters,
        // and a composed letter that it keeps whole. Then Hangul vowel
        // letters that compose with nothing before them, and a consonant
        // and a vowel letter that compose to `가`.
        "cukta-compatibility" => {
            inject_cukta(
                pages,
                cukta_test_section(vec![cukta_test_paragraph(vec![CllInline::Text(
                    "li 𝑥² ﬁ ＡＢ á li x 안녕ㅠㅠ Hi!ㅠㅠ ㄱㅏ".to_owned(),
                )])]),
            );
            AppRoute::Cukta
        }
        "vlacku-hidden-y" => {
            use VlackuCompositionPieceKind::Rafsi;
            inject_vlacku(
                pages,
                vec![page_find_vlacku_card(
                    "bau",
                    vec![page_find_hyphen("y"), page_find_piece(Rafsi, "y", "y")],
                )],
                None,
            );
            AppRoute::Vlacku
        }
        "vlacku-matrix" => {
            inject_vlacku(
                pages,
                page_find_composition_cards(),
                Some(SEMANTIC_SEARCH_SETUP_MESSAGE.to_owned()),
            );
            AppRoute::Vlacku
        }
        "vlacku-card" => {
            pages.jvozba_pane.set(VlackuJvozbaPaneState {
                open: true,
                ..VlackuJvozbaPaneState::default()
            });
            pages.jvozba_available.set(true);
            let result = vlacku_card_test_result();
            pages.vlacku_result.set(vlacku_test_result_state(&result));
            AppRoute::Vlacku
        }
        "vlacku-vote-filter" => {
            let result = vlacku_card_test_result().with_data(data! {
                hidden_by_vote_filter: true,
                cards: Vec::new(),
            });
            pages.vlacku_result.set(vlacku_test_result_state(&result));
            AppRoute::Vlacku
        }
        "vlacku-loading" => {
            // An empty result from another query waits with the loading notice.
            let result = vlacku_card_test_result().with_data(data! {
                cards: Vec::new(),
            });
            let mut stale = vlacku_test_result_state(&result);
            stale.state = Some(VlackuWebState {
                query: "other".to_owned(),
                ..VlackuWebState::default()
            });
            pages.vlacku_result.set(stale);
            AppRoute::Vlacku
        }
        "vlacku-stale" => {
            // A result with cards from another query keeps its cards while waiting.
            let result = vlacku_card_test_result();
            let mut stale = vlacku_test_result_state(&result);
            stale.state = Some(VlackuWebState {
                query: "other".to_owned(),
                ..VlackuWebState::default()
            });
            pages.vlacku_result.set(stale);
            AppRoute::Vlacku
        }
        "gimfihi-cat" => {
            let state = gimfihi_test_state(3, false);
            let candidates = ["cacta", "cakta", "canta"]
                .into_iter()
                .map(|word| gimfihi_test_candidate(word, serde_json::json!([])))
                .collect();
            let result = gimfihi_test_result(&state, 4, candidates);
            inject_gimfihi(pages, state, result);
            AppRoute::Gimfihi
        }
        "gimfihi-empty" => {
            let state = gimfihi_test_state(3, false);
            let result = gimfihi_test_result(&state, 0, Vec::new());
            inject_gimfihi(pages, state, result);
            AppRoute::Gimfihi
        }
        "gimfihi-loading" => {
            let state = gimfihi_test_state(3, false);
            let mut result = gimfihi_test_result(&state, 0, Vec::new());
            result.state = Some(GimfihiWebState::default());
            inject_gimfihi(pages, state, result);
            AppRoute::Gimfihi
        }
        "gimfihi-error" => {
            let state = gimfihi_test_state(3, false);
            let mut result = gimfihi_test_result(&state, 0, Vec::new());
            result.error = Some("the worker failed".to_owned());
            inject_gimfihi(pages, state, result);
            AppRoute::Gimfihi
        }
        "gimfihi-blank" => {
            let state = GimfihiWebState::default();
            let mut result = gimfihi_test_result(&state, 0, Vec::new());
            result.loading = true;
            inject_gimfihi(pages, state, result);
            AppRoute::Gimfihi
        }
        "gimfihi-collisions" | "gimfihi-collisions-hidden" => {
            let state = gimfihi_test_state(3, case == "gimfihi-collisions");
            let result = gimfihi_test_result(&state, 2, gimfihi_collision_candidates());
            inject_gimfihi(pages, state, result);
            AppRoute::Gimfihi
        }
        "gentufa-styled-note" => {
            let note = DiagnosticStyledNote::new(
                jbotci_diagnostics::DiagnosticNoteMode::Always,
                vec![
                    DiagnosticTextSegment::new(DiagnosticTextRole::Plain, "red".to_owned()),
                    DiagnosticTextSegment::new(DiagnosticTextRole::Plain, "red".to_owned()),
                ],
            );
            inject_gentufa(pages, "zoi", gentufa_diagnostic_result(vec![note]));
            AppRoute::Gentufa
        }
        "gentufa-outputs" => {
            inject_gentufa(
                pages,
                "lo mlatu",
                GentufaWebResult::Success(gentufa_outputs_success()),
            );
            AppRoute::Gentufa
        }
        "gentufa-mekso-quadratic"
        | "gentufa-mekso-long"
        | "gentufa-mekso-division"
        | "gentufa-mekso-division-named"
        | "gentufa-mekso-named-division" => {
            let source = match case {
                "gentufa-mekso-quadratic" => "go li .abu bi'e pi'i vei xy. te'a re ve'o su'i by. bi'e pi'i xy. su'i cy. du li no gi li xy. du li vei va'a by. ku'e su'i ja vu'u fe'a vei by. bi'e te'a re vu'u vo bi'e pi'i .abu bi'e pi'i cy. ve'o ku'e ve'o fe'i re bi'e pi'i .abu".to_owned(),
                "gentufa-mekso-division" => "li pa fe'i re".to_owned(),
                "gentufa-mekso-division-named" => "li re fe'i ci gei vo".to_owned(),
                "gentufa-mekso-named-division" => "li re fe'i ci bi'e gei vo".to_owned(),
                _ => format!("li {}", vec!["pa"; 64].join(" su'i ")),
            };
            let result = jbotci_web_core::parse_gentufa_indexed_for_web(
                &IndexedSource::borrowed(&source),
                &GentufaWebOptions::default(),
            );
            assert!(matches!(&result, GentufaWebResult::Success(_)));
            inject_gentufa(pages, &source, result);
            AppRoute::Gentufa
        }
        "gentufa-export-report" => {
            let text = "mi klama le zarci";
            let result = jbotci_web_core::parse_gentufa_indexed_for_web(
                &IndexedSource::borrowed(text),
                &GentufaWebOptions::default(),
            );
            inject_gentufa(pages, text, result);
            pages.gentufa_page.write().state = Some(GentufaWebState {
                text: text.to_owned(),
                ..GentufaWebState::default()
            });
            AppRoute::Gentufa
        }
        "gentufa-blank" => {
            inject_gentufa(pages, "", GentufaWebResult::Blank);
            AppRoute::Gentufa
        }
        "gentufa-report-failure" => {
            let text = "mi klama le zarci";
            inject_gentufa(
                pages,
                text,
                GentufaWebResult::Error(GentufaError {
                    phase: None,
                    message: "The worker failed.".to_owned(),
                    diagnostics: Vec::new(),
                }),
            );
            pages.gentufa_page.write().error = Some("The worker failed.".to_owned());
            pages.gentufa_page.write().state = Some(GentufaWebState {
                text: text.to_owned(),
                ..GentufaWebState::default()
            });
            AppRoute::Gentufa
        }
        "gentufa-error-fallback" => {
            inject_gentufa(
                pages,
                "zoi",
                GentufaWebResult::Error(GentufaError {
                    phase: None,
                    message: "fallback needle".to_owned(),
                    diagnostics: Vec::new(),
                }),
            );
            AppRoute::Gentufa
        }
        // The page is `keyed_rows_view`, not a route page. It is found on
        // the gimfi'i route, whose results are keyed rows too.
        "keyed-rows" => AppRoute::Gimfihi,
        other => panic!("unknown page-find case {other}"),
    }
}

#[requires(true)]
#[ensures(true)]
fn inject_cukta(mut pages: RoutePageSignals, page: CuktaPageData) {
    let state = match &page.page_kind {
        CuktaPageKind::Index { .. } => CuktaWebState {
            view: CuktaWebView::Index,
        },
        CuktaPageKind::Search { state, .. } => CuktaWebState {
            view: CuktaWebView::Search(state.clone()),
        },
        _ => CuktaWebState::default(),
    };
    pages.cukta_draft_state.set(state.clone());
    pages.cukta_committed_state.set(state.clone());
    pages.cukta_page.set(CuktaAsyncPageState {
        state: Some(state),
        page,
        meta: None,
        loading: false,
        semantic_loading: false,
        semantic_failed: false,
        semantic_reportable: false,
        error: None,
    });
}

#[requires(true)]
#[ensures(true)]
fn inject_vlacku(mut pages: RoutePageSignals, cards: Vec<VlackuWebCard>, message: Option<String>) {
    let result = new!(VlackuWebResult {
        hidden_by_vote_filter: false,
        state: VlackuWebState::default(),
        cards,
        word_type_options: Vec::new(),
        dictionary_info: None,
        has_more: false,
        message,
        errors: Vec::new(),
    });
    pages.vlacku_result.set(vlacku_test_result_state(&result));
}

#[requires(true)]
#[ensures(true)]
fn inject_gimfihi(
    mut pages: RoutePageSignals,
    state: GimfihiWebState,
    result: GimfihiAsyncResultState,
) {
    pages.gimfihi_draft_state.set(state.clone());
    pages.gimfihi_committed_state.set(state);
    pages.gimfihi_result.set(result);
}

#[requires(true)]
#[ensures(true)]
fn inject_gentufa(mut pages: RoutePageSignals, text: &str, result: GentufaWebResult) {
    pages.input_text.set(text.to_owned());
    pages.parsed_text.set(text.to_owned());
    pages.gentufa_page.set(GentufaAsyncPageState {
        state: None,
        source: Some(IndexedSource::owned(text.into())),
        result,
        result_serial: GentufaResultSerial::fresh(),
        meta: None,
        loading: false,
        error: None,
    });
}

/// The host: the find control above the page component of the case's route.
#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn Host() -> Element {
    let slot = use_context::<Rc<HostSlot>>();
    let mut report_dialog = use_context_provider(|| Signal::new(None::<String>));
    let keyed_rows = slot.case == "keyed-rows";
    let dictionary_word = match slot.case.as_str() {
        "dictionary-card-denpa" => Some("denpa bu"),
        "dictionary-card-semau" => Some("semau"),
        _ => None,
    };
    let report_case = matches!(
        slot.case.as_str(),
        "gimfihi-error"
            | "gentufa-report-failure"
            | "cukta-report-loading"
            | "cukta-report-failure"
            | "settings-stale"
            | "settings-remove"
    );
    let (route, pages) = use_host_route_page_signals(&slot.case);
    let page_find_state = use_signal(PageFindState::default);

    let on_request = use_callback({
        let slot = slot.clone();
        let mut pages = pages;
        move |_: BrowserEvent| match slot.request.take().expect("a host request").into_data() {
            data!(HostRequest::ReplaceGentufa) => {
                let text = "do klama le zdani";
                let result = jbotci_web_core::parse_gentufa_indexed_for_web(
                    &IndexedSource::borrowed(text),
                    &GentufaWebOptions::default(),
                );
                inject_gentufa(pages, text, result);
                pages.gentufa_page.write().state = Some(GentufaWebState {
                    text: text.to_owned(),
                    ..GentufaWebState::default()
                });
            }
            data!(HostRequest::Orthography(orthography)) => pages.settings.with_mut(|settings| {
                settings.orthography = orthography;
            }),
            data!(HostRequest::GentufaView {
                mode,
                output,
                glosses,
            }) => {
                pages.view_mode.set(mode);
                pages.gentufa_output.set(output);
                pages
                    .gentufa_display
                    .with_mut(|display| display.show_glosses = glosses);
            }
            data!(HostRequest::RepaintRow(row)) => {
                let mut signal = ROW_SIGNALS.with_borrow(|signals| signals[row]);
                signal += 1;
            }
        }
    });
    let mut listener = use_hook(|| CopyValue::new(None::<DomListener>));
    use_drop(move || drop(listener.write().take()));
    use_hook(move || {
        listener.set(Some(
            DomListener::attach(&slot.target, "request", false, on_request.into_closure())
                .expect("host request listener"),
        ));
    });

    HOST_RENDERS.with(|renders| renders.set(renders.get() + 1));
    let find = use_page_find_presentation(route, page_find_state, move || {
        VIEW_BUILDS.with(|builds| builds.set(builds.get() + 1));
        if keyed_rows {
            keyed_rows_view()
        } else {
            route_find_view(*route.read(), pages, "")
        }
    });
    LEAVES.with_borrow_mut(|leaves| {
        leaves.clear();
        if let Some(index) = &find.paint().index {
            leaves.extend(
                index
                    .content
                    .leaves
                    .iter()
                    .map(|leaf| format!("{}|{}", leaf.id.0, leaf.text)),
            );
        }
    });
    let route_value = *route.read();
    rsx! {
        div { class: if report_case { "spa-shell app-page theme-day orthography-latin" } else { "spa-shell" },
            div { class: "app-topbar page-find-host-topbar",
                { render_page_find_control(route_value, page_find_state, &find) }
            }
            if let Some(initial) = report_dialog.read().clone() {
                super::problem_report::ProblemReportDialog { initial, on_dismiss: move |_| { report_dialog.set(None); #[cfg(target_arch = "wasm32")] super::problem_report::restore_report_focus(); } }
            }
            main { class: "spa-main", "data-app-scroll": "main",
                div { class: "spa-stack",
                    if let Some(word) = dictionary_word {
                        span { class: "dictionary-tooltip-host", tabindex: "0",
                            "{word}"
                            { render_dictionary_tooltip_card(
                                &dictionary_tooltip_for_word("", word).expect("dictionary entry"),
                                TooltipHeadwordTrigger::not_link_to_headword(),
                                "", GentufaOrthography::Latin, "rich-dictionary-tooltip") }
                        }
                    } else if keyed_rows {
                        { render_page_find_presentation(find.presentation()) }
                    } else {
                        { render_route_page(route_value, pages, "", find.into_presentation()) }

                    }
                }
            }
        }
    }
}

/// The page of the `keyed-rows` case: a table of keyed rows. Each row is
/// drawn by a `KeyedRow` component with its own signal, so a test can
/// repaint one row without a render of the host.
#[requires(true)]
#[ensures(ret.leaf_count == KEYED_ROWS.len())]
fn keyed_rows_view() -> PageFindView {
    let rows = KEYED_ROWS
        .iter()
        .enumerate()
        .map(|(row, word)| {
            page_find_keyed(
                (*word).to_owned(),
                page_find_wrap(page_find_text(*word), move |children| {
                    rsx! { KeyedRow { row, children } }
                }),
            )
        })
        .collect();
    freeze_page_find_view(page_find_wrap(page_find_seq(rows), |children| {
        rsx! {
            table { class: "gimfihi-results-table",
                tbody { {children} }
            }
        }
    }))
}

/// One row of the `keyed-rows` case. Only this row reads its signal. Its
/// children were drawn by the host, so a repaint of the row must keep their
/// marks.
#[allow(non_snake_case)]
#[requires(row < KEYED_ROWS.len())]
#[ensures(true)]
#[component]
fn KeyedRow(row: usize, children: Element) -> Element {
    let signal = use_hook(|| {
        let signal = Signal::new(0_u32);
        ROW_SIGNALS.with_borrow_mut(|signals| {
            if signals.len() <= row {
                signals.resize(row + 1, signal);
            }
            signals[row] = signal;
        });
        signal
    });
    let repaints = *signal.read();
    rsx! {
        tr { "data-row-repaints": "{repaints}",
            td { {children} }
        }
    }
}
