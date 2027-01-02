use super::*;
pub(crate) use crate::page_find_fixtures::{gentufa_outputs_success, test_diagnostic};
use jbotci_cll::CllCmavoListCellData;
use jbotci_gentufa::WordKind;
use std::num::NonZeroUsize;

const EMBEDDINGS_JS: &str = include_str!("../assets/embeddings.js");

#[test]
#[requires(true)]
#[ensures(true)]
fn dialect_actions_use_displayed_list_without_storage() {
    let mut displayed = DialectSettings::default();
    let mut next = dialect_settings_for_action(None, &displayed);
    append_custom_dialect(&mut next);
    displayed = next;
    let mut next = dialect_settings_for_action(None, &displayed);
    assert_eq!(
        change_custom_definition(&mut next, 0, "custom-1", "(cbm)"),
        Some(0)
    );
    displayed = next;
    let mut next = dialect_settings_for_action(None, &displayed);
    assert_eq!(
        change_custom_name(&mut next, 0, "custom-1", "personal")
            .unwrap()
            .unwrap(),
        (0, true)
    );
    displayed = next;
    let mut next = dialect_settings_for_action(None, &displayed);
    assert!(remove_custom_dialect(&mut next, 0, "personal"));
    assert!(next.custom_dialects.is_empty());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[requires(true)]
#[ensures(true)]
fn jvozba_mode_change_keeps_other_tabs_list() {
    const CHILD: &str = "JBOTCI_JVOZBA_TABS_CHILD";
    const TEST: &str = "tests::jvozba_mode_change_keeps_other_tabs_list";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        return;
    }
    let mut dom = VirtualDom::new(|| rsx! {});
    dom.rebuild_in_place();
    dom.in_scope(ScopeId::ROOT, || {
        let mut first = Signal::new(load_vlacku_jvozba_pane_state());
        let mut second = Signal::new(load_vlacku_jvozba_pane_state());
        add_vlacku_jvozba_word(&mut first, "klama".to_owned(), None);
        set_vlacku_jvozba_mode(&mut second, VlackuJvozbaMode::Cmevla);
        let saved = load_vlacku_jvozba_pane_state();
        assert_eq!(saved.items.len(), 1);
        assert_eq!(saved.items[0].value, "klama");
        assert_eq!(saved.mode, VlackuJvozbaMode::Cmevla);
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn custom_dialect_lookup_follows_rows_by_name() {
    let mut settings = DialectSettings::default();
    append_custom_dialect(&mut settings);
    append_custom_dialect(&mut settings);
    assert_eq!(
        find_custom_dialect(&settings.custom_dialects, 1, "custom-2"),
        Some(1)
    );
    settings.custom_dialects.remove(0);
    assert_eq!(
        find_custom_dialect(&settings.custom_dialects, 1, "custom-2"),
        Some(0)
    );
    assert_eq!(
        find_custom_dialect(&settings.custom_dialects, 0, "custom-1"),
        None
    );
    settings
        .custom_dialects
        .push(settings.custom_dialects[0].clone());
    assert_eq!(
        find_custom_dialect(&settings.custom_dialects, 1, "custom-2"),
        Some(1)
    );
    assert_eq!(
        find_custom_dialect(&settings.custom_dialects, 9, "custom-2"),
        Some(0)
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn dialect_changes_follow_the_saved_rows() {
    let mut saved = DialectSettings::default();
    append_custom_dialect(&mut saved);
    append_custom_dialect(&mut saved);
    assert!(remove_custom_dialect(&mut saved, 0, "custom-1"));
    assert_eq!(
        change_custom_definition(&mut saved, 0, "custom-1", "(cbm)"),
        None
    );
    assert_eq!(
        change_custom_definition(&mut saved, 1, "custom-2", "(cbm)"),
        Some(0)
    );
    assert_eq!(
        change_custom_visibility(&mut saved, 1, "custom-2", false),
        Some(0)
    );
    assert_eq!(
        change_custom_name(&mut saved, 1, "custom-2", "personal")
            .unwrap()
            .unwrap(),
        (0, true)
    );
    assert_eq!(
        change_custom_definition(&mut saved, 0, "custom-2", "()"),
        None
    );
    assert_eq!(saved.custom_dialects[0].definition, "(cbm)");
    assert!(!saved.custom_dialects[0].show_in_gentufa);
    change_builtin_visibility(&mut saved, "cbm", false);
    assert!(saved.hidden_builtin_gentufa_dialects.contains("cbm"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn adding_dialect_uses_current_saved_list() {
    let mut saved = DialectSettings::default();
    let first = append_custom_dialect(&mut saved);
    saved.custom_dialects[first].definition = "(cbm)".to_owned();
    let second = append_custom_dialect(&mut saved);
    assert_eq!(second, 1);
    assert_eq!(saved.custom_dialects[0].definition, "(cbm)");
    assert_eq!(saved.custom_dialects[1].name, "custom-2");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[requires(true)]
#[ensures(true)]
fn dialect_add_and_builtin_toggle_preserve_other_tab_changes() {
    const CHILD: &str = "JBOTCI_DIALECT_TABS_CHILD";
    const TEST: &str = "tests::dialect_add_and_builtin_toggle_preserve_other_tab_changes";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        return;
    }
    let mut dom = VirtualDom::new(|| rsx! {});
    dom.rebuild_in_place();
    dom.in_scope(ScopeId::ROOT, || {
        let stale = Signal::new(DialectSettings::default());
        let selection = Signal::new(initial_dialect_settings_selection(
            &DialectSettings::default(),
        ));
        let mut saved = DialectSettings::default();
        append_custom_dialect(&mut saved);
        saved.custom_dialects[0].definition = "(cbm)".to_owned();
        save_dialect_settings(&saved);
        add_custom_dialect(stale, selection, Signal::new(false));
        assert_eq!(load_dialect_settings().custom_dialects.len(), 2);
        let mut newer = load_dialect_settings();
        append_custom_dialect(&mut newer);
        save_dialect_settings(&newer);
        toggle_builtin_dialect_gentufa_visibility(stale, "cbm", true);
        let result = load_dialect_settings();
        assert_eq!(result.custom_dialects.len(), 3);
        assert_eq!(result.custom_dialects[0].definition, "(cbm)");
        assert!(result.hidden_builtin_gentufa_dialects.contains("cbm"));
        toggle_builtin_dialect_gentufa_visibility(stale, "cbm", true);
        assert!(
            load_dialect_settings()
                .hidden_builtin_gentufa_dialects
                .contains("cbm")
        );
    });
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[requires(true)]
#[ensures(true)]
fn settings_changes_keep_other_tabs_values() {
    const CHILD: &str = "JBOTCI_SETTINGS_TABS_CHILD";
    const TEST: &str = "tests::settings_changes_keep_other_tabs_values";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let mut dom = VirtualDom::new(|| rsx! {});
    dom.rebuild_in_place();
    dom.in_scope(ScopeId::ROOT, || {
        let mut first = Signal::new(UserSettings::default());
        let mut second = Signal::new(UserSettings::default());
        set_error_context_depth(&mut first, 7);
        set_stress_mark(&mut second, StressMark::None);
        assert_eq!(load_settings().error_context_depth, 7);
        assert_eq!(load_settings().stress, StressMark::None);
    });
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_applies_saved_dialect_to_stressed_cmavo() {
    const CHILD: &str = "JBOTCI_UI_DIALECT_SETTINGS_CHILD";
    const TEST: &str = "tests::gentufa_applies_saved_dialect_to_stressed_cmavo";
    // The child has its own settings store, so it can save a dialect while
    // other tests use settings in the parent.
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && stdout.contains(TEST),
            "Settings test child failed: {}\n{stdout}\n{stderr}",
            output.status
        );
        return;
    }

    let mut dom = VirtualDom::new(|| rsx! {});
    dom.rebuild_in_place();
    dom.in_scope(ScopeId::ROOT, || {
        let settings = Signal::new(DialectSettings {
            custom_dialects: vec![CustomDialect {
                name: "demo".to_owned(),
                definition: "()".to_owned(),
                show_in_gentufa: true,
            }],
            ..DialectSettings::default()
        });
        let selection = Signal::new(new!(DialectEditorSelection::Custom {
            index: 0,
            name: "demo".to_owned(),
            key: 0,
            draft: None,
        }));
        save_dialect_settings(&settings.read());
        update_custom_dialect_definition(settings, selection, Signal::new(false), "((mI -> dO))");
    });
    let saved = load_dialect_settings();
    assert_eq!(saved.custom_dialects[0].definition, "((mI -> dO))");
    assert!(
        gentufa_picker_dialect_names(&saved)
            .iter()
            .any(|name| name == "demo")
    );

    let options = web_options(
        UserSettings::default(),
        GentufaDisplayState::default(),
        GentufaWebViewMode::Blocks,
        "demo".to_owned(),
        &saved,
    );
    let analysis = jbotci_web_core::analyze_gentufa_morphology_indexed(
        &IndexedSource::borrowed("mí .klama"),
        &options,
        &jbotci_interrupt::CancellationToken::never(),
    )
    .unwrap();
    let morphology = analysis.morphology();
    assert!(morphology.errors.is_empty(), "{:?}", morphology.errors);
    let phonemes = morphology
        .words
        .iter()
        .map(|word| word.bare_word().unwrap().phonemes().into_string())
        .collect::<Vec<_>>();
    assert_eq!(phonemes, ["do", "kláma"]);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_picker_omits_unusable_names_and_builtin_aliases() {
    let settings = DialectSettings {
        custom_dialects: vec![
            CustomDialect {
                name: "A/b".to_owned(),
                definition: "(cbm)".to_owned(),
                show_in_gentufa: true,
            },
            CustomDialect {
                name: "my dialect".to_owned(),
                definition: "()".to_owned(),
                show_in_gentufa: true,
            },
            CustomDialect {
                name: "cbm".to_owned(),
                definition: "()".to_owned(),
                show_in_gentufa: true,
            },
            CustomDialect {
                name: "+CBM".to_owned(),
                definition: "()".to_owned(),
                show_in_gentufa: true,
            },
            CustomDialect {
                name: "personal".to_owned(),
                definition: "()".to_owned(),
                show_in_gentufa: true,
            },
            CustomDialect {
                name: String::new(),
                definition: "()".to_owned(),
                show_in_gentufa: true,
            },
        ],
        hidden_builtin_gentufa_dialects: BTreeSet::from(["cbm".to_owned()]),
    };
    let names = gentufa_picker_dialect_names(&settings);
    assert!(names.iter().any(|name| name == "personal"));
    assert!(!names.iter().any(|name| name == "cbm"));
    assert!(
        !names
            .iter()
            .any(|name| name == "A/b" || name == "my dialect" || name == "+CBM")
    );
    assert!(!names.iter().any(|name| name.is_empty()));
    assert_eq!(names.iter().filter(|name| *name == "personal").count(), 1);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_picker_reserves_the_first_duplicate_name() {
    let pair = |first_visible: bool, second_visible: bool| DialectSettings {
        custom_dialects: vec![
            CustomDialect {
                name: "a".to_owned(),
                definition: "(cbm)".to_owned(),
                show_in_gentufa: first_visible,
            },
            CustomDialect {
                name: "a".to_owned(),
                definition: "(case-insensitive)".to_owned(),
                show_in_gentufa: second_visible,
            },
        ],
        hidden_builtin_gentufa_dialects: BTreeSet::new(),
    };
    let hidden_first = gentufa_picker_dialect_names(&pair(false, true));
    assert_eq!(hidden_first.iter().filter(|name| *name == "a").count(), 0);
    let visible_first = gentufa_picker_dialect_names(&pair(true, false));
    assert_eq!(visible_first.iter().filter(|name| *name == "a").count(), 1);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn compounds_display_state_round_trips_disabled_and_explicit_empty_routes() {
    assert!(GentufaDisplayState::default().show_compounds);
    let current = parse_test_route("", "/gentufa?text=");
    for show_compounds in [false, true] {
        let display = GentufaDisplayState {
            show_compounds,
            ..GentufaDisplayState::default()
        };
        let state = gentufa_state_from_parts(
            "",
            "",
            GentufaWebViewMode::Blocks,
            GentufaTextOutput::Groups,
            display,
            true,
        );
        let target = gentufa_route_for_committed_state(&state, true);
        assert!(target.gentufa_text_explicit);
        assert!(target.to_string().contains("text="));
        assert_eq!(
            target.to_string().contains("compounds=false"),
            !show_compounds
        );
        let restored = parse_test_route("", &target.to_string());
        assert_eq!(restored, target);
        if !show_compounds {
            assert_eq!(
                gentufa_url_history_action(
                    &current,
                    &target,
                    GentufaUrlWriteIntent::ReplaceCurrent
                ),
                GentufaUrlHistoryAction::ReplaceCurrent
            );
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn compounds_page_find_and_client_export_use_the_same_wide_leaf() {
    let source = IndexedSource::borrowed("batke zei uidje");
    let result =
        jbotci_web_core::parse_gentufa_indexed_for_web(&source, &GentufaWebOptions::default());
    let GentufaWebResult::Success(success) = &result else {
        panic!("valid ZEI syntax");
    };
    let compound = success
        .blocks_layout
        .blocks
        .iter()
        .find(|block| block.compound_kind.is_some())
        .unwrap();
    assert_eq!(compound.col_span, 3);
    assert_eq!(compound.raw_text, source.text());
    let view_result = result.clone();
    let texts = page_find_view_tests::page_find_view_leaf_texts(move || {
        page_find_view_tests::gentufa_test_view(
            &view_result,
            "batke zei uidje",
            page_find_view_tests::gentufa_test_values(
                GentufaWebViewMode::Blocks,
                GentufaTextOutput::Groups,
                true,
                true,
            ),
        )
    });
    assert!(texts.contains(&compound.label));
    let export_request = WebComputeRequest::GentufaBlocksSvg {
        layout: success.blocks_layout.clone(),
        show_glosses: true,
        orthography: GentufaOrthography::Latin,
    };
    let encoded = serde_json::to_value(export_request).unwrap();
    let decoded: WebComputeRequest = serde_json::from_value(encoded).unwrap();
    let WebComputeRequest::GentufaBlocksSvg { layout, .. } = decoded else {
        unreachable!()
    };
    assert_eq!(layout, success.blocks_layout);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pwa_manifest_uses_root_routes_and_separate_maskable_icons() {
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../assets/manifest.webmanifest"))
            .expect("PWA manifest is valid JSON");

    assert_eq!(manifest["id"], "/");
    assert_eq!(manifest["start_url"], "/vlacku");
    assert_eq!(manifest["scope"], "/");
    assert_eq!(manifest["display"], "standalone");
    assert_eq!(
        manifest["display_override"],
        serde_json::json!(["tabbed", "minimal-ui", "standalone"])
    );

    let icons = manifest["icons"].as_array().expect("icons is an array");
    let has_icon = |src: &str, sizes: &str, content_type: &str, purpose: &str| {
        icons.iter().any(|icon| {
            icon.get("src").and_then(serde_json::Value::as_str) == Some(src)
                && icon.get("sizes").and_then(serde_json::Value::as_str) == Some(sizes)
                && icon.get("type").and_then(serde_json::Value::as_str) == Some(content_type)
                && icon.get("purpose").and_then(serde_json::Value::as_str) == Some(purpose)
        })
    };
    assert!(has_icon(
        "/assets/icons/jbotci-icon-192.png",
        "192x192",
        "image/png",
        "any"
    ));
    assert!(has_icon(
        "/assets/icons/jbotci-icon-512.png",
        "512x512",
        "image/png",
        "any"
    ));
    assert!(has_icon(
        "/assets/icons/jbotci-icon.svg",
        "any",
        "image/svg+xml",
        "any"
    ));
    assert!(has_icon(
        "/assets/icons/jbotci-icon-maskable-192.png",
        "192x192",
        "image/png",
        "maskable"
    ));
    assert!(has_icon(
        "/assets/icons/jbotci-icon-maskable-512.png",
        "512x512",
        "image/png",
        "maskable"
    ));
    assert_eq!(
        icons
            .iter()
            .filter(|icon| {
                icon.get("purpose").and_then(serde_json::Value::as_str) == Some("maskable")
            })
            .count(),
        2
    );
    assert!(!include_bytes!("../assets/icons/jbotci-icon-maskable-192.png").is_empty());
    assert!(!include_bytes!("../assets/icons/jbotci-icon-maskable-512.png").is_empty());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn topbar_carousel_routes_keep_all_primary_pages_in_display_order() {
    assert_eq!(topbar_carousel_routes(AppRoute::Cukta), TOPBAR_NAV_ROUTES);
    assert_eq!(topbar_carousel_routes(AppRoute::Vlacku), TOPBAR_NAV_ROUTES);
    assert_eq!(topbar_carousel_routes(AppRoute::Gimfihi), TOPBAR_NAV_ROUTES);
    assert_eq!(topbar_carousel_routes(AppRoute::Gentufa), TOPBAR_NAV_ROUTES);
    assert_eq!(
        topbar_carousel_routes(AppRoute::Settings),
        TOPBAR_NAV_ROUTES
    );
    assert_eq!(TOPBAR_NAV_ROUTES.last(), Some(&AppRoute::Gimfihi));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_sources_for_preset_populates_rows() {
    let sources = gimfihi_sources_for_preset(GimfihiPreset::Ilmen12);

    assert_eq!(sources.len(), 12);
    assert_eq!(sources[0].language, "cmn");
    assert_eq!(sources[11].language, "fra");
    assert!(sources.iter().all(|source| source.weight.is_none()));
    assert!(sources.iter().all(|source| source.word.is_empty()));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_ipa_help_examples_match_the_live_preview() {
    assert_eq!(
        gimfihi_source_word_preview(GIMFIHI_QUICK_REFERENCE_MAU_LOJBAN)
            .rendered_ipa
            .as_deref(),
        Some(GIMFIHI_QUICK_REFERENCE_MAU_IPA)
    );
    assert_eq!(
        gimfihi_source_word_preview(GIMFIHI_QUICK_REFERENCE_KLAMA_LOJBAN)
            .rendered_ipa
            .as_deref(),
        Some(GIMFIHI_QUICK_REFERENCE_KLAMA_IPA)
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_ipa_help_fine_print_distinguishes_scorers() {
    assert!(GIMFIHI_IPA_HELP_FINE_PRINT.contains("classic scorer"));
    assert!(GIMFIHI_IPA_HELP_FINE_PRINT.contains("nearest Lojban letter"));
    assert!(GIMFIHI_IPA_HELP_FINE_PRINT.contains("phonetic scorer"));
    assert!(GIMFIHI_IPA_HELP_FINE_PRINT.contains("without this reduction"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_language_edit_clears_preset_and_preserves_visible_weight() {
    let state = GimfihiWebState::default();

    let next = gimfihi_state_with_source_language(&state, 0, "jpn");

    assert_eq!(next.preset, None);
    assert_eq!(next.sources[0].language, "jpn");
    assert_eq!(next.sources[0].weight.as_deref(), Some("347"));
    assert_eq!(next.sources[1].weight.as_deref(), Some("196"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_selected_preset_preserves_matching_words() {
    let mut state = GimfihiWebState::default();
    state.sources[0].word = "uan".to_owned();
    state.sources[2].word = "ekspekt".to_owned();
    let memory = gimfihi_source_word_memory_from_state(&state);

    let next = gimfihi_state_for_selected_preset(&state, Some(GimfihiPreset::Ilmen6), &memory);

    assert_eq!(next.preset, Some(GimfihiPreset::Ilmen6));
    assert_eq!(next.sources[0].language, "eng");
    assert_eq!(next.sources[0].word, "ekspekt");
    assert_eq!(next.sources[1].language, "cmn");
    assert_eq!(next.sources[1].word, "uan");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_preset_switch_restores_words_for_returning_languages() {
    let mut state = GimfihiWebState::default();
    state.sources[4].word = "predpologa".to_owned();
    let mut memory = gimfihi_source_word_memory_from_state(&state);

    let ilmen6 = gimfihi_state_for_selected_preset(&state, Some(GimfihiPreset::Ilmen6), &memory);
    update_gimfihi_source_word_memory(&mut memory, &ilmen6);
    let restored =
        gimfihi_state_for_selected_preset(&ilmen6, Some(GimfihiPreset::Data1995), &memory);

    assert_eq!(restored.sources[4].language, "rus");
    assert_eq!(restored.sources[4].word, "predpologa");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_source_word_memory_tracks_explicit_language_edits() {
    let mut memory = BTreeMap::new();
    gimfihi_set_source_word_memory_entry(&mut memory, "rus", "predpologa");

    gimfihi_remove_source_word_memory_entry(&mut memory, "rus");
    gimfihi_set_source_word_memory_entry(&mut memory, "jpn", "dentou");

    assert!(!memory.contains_key("rus"));
    assert_eq!(memory.get("jpn").map(String::as_str), Some("dentou"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_source_word_memory_removes_empty_words() {
    let mut memory = BTreeMap::new();
    gimfihi_set_source_word_memory_entry(&mut memory, "rus", "predpologa");

    gimfihi_set_source_word_memory_entry(&mut memory, "rus", "   ");

    assert!(!memory.contains_key("rus"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_idle_result_state_is_current_and_not_loading() {
    let state = GimfihiWebState::default();

    let result = gimfihi_idle_result_state(&state);

    assert_eq!(result.state.as_ref(), Some(&state));
    assert!(!result.loading);
    assert!(result.result.output.is_none());
    assert!(!gimfihi_result_panel_is_loading(&state, &result));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_blank_committed_state_never_shows_loading() {
    let state = GimfihiWebState::default();
    let mut stale_result = GimfihiAsyncResultState::default();

    assert!(!gimfihi_result_panel_is_loading(&state, &stale_result));

    stale_result.loading = true;
    assert!(!gimfihi_result_panel_is_loading(&state, &stale_result));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_nonblank_committed_state_shows_loading_for_stale_result() {
    let mut state = GimfihiWebState::default();
    state.sources[0].word = "uan".to_owned();
    let stale_result = GimfihiAsyncResultState::default();

    assert!(gimfihi_result_panel_is_loading(&state, &stale_result));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_current_outputless_result_is_not_loading() {
    let mut state = GimfihiWebState::default();
    state.sources[0].word = "[əbaut]".to_owned();
    let result = GimfihiAsyncResultState {
        state: Some(state.clone()),
        result: gimfihi_empty_result(&state),
        meta: None,
        loading: false,
        error: None,
    };

    assert!(!gimfihi_result_panel_is_loading(&state, &result));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_load_more_state_doubles_and_clamps_count() {
    let mut state = GimfihiWebState {
        count: 20,
        ..GimfihiWebState::default()
    };

    state.highlight = Some("glato".to_owned());
    state.sources[0].word = "mlatu".to_owned();
    let doubled = gimfihi_load_more_state(&state);
    assert_eq!(doubled.count, 40);
    assert_eq!(doubled.highlight.as_deref(), Some("glato"));
    assert_eq!(doubled.sources[0].word, "mlatu");

    state.count = GIMFIHI_MAX_COUNT;
    let clamped = gimfihi_load_more_state(&state);
    assert_eq!(clamped.count, GIMFIHI_MAX_COUNT);
    assert_eq!(clamped.highlight.as_deref(), Some("glato"));
    assert_eq!(clamped.sources[0].word, "mlatu");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_score_format_preserves_small_phonetic_scores() {
    assert_eq!(format_gimfihi_score(0.031_25), "0.03125");
    assert_eq!(format_gimfihi_score(0.000_001), "0.000001");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_result_summary_reports_candidates_and_shown_count() {
    let output = GimfihiOutput {
        scorer: Default::default(),
        phonetic_parameters: None,
        resolved_sources: Vec::new(),
        candidate_count: 20_000,
        filtered_count: 12_222,
        winner: None,
        highlighted_word: None,
        candidates: vec![GimfihiCandidate {
            word: "traco".to_owned(),
            score: 0.0,
            source_scores: Vec::new(),
            collision: None,
            rafsi: None,
            highlighted: false,
        }],
    };

    assert_eq!(
        gimfihi_result_summary(&output),
        "12,222 candidates, 1 shown"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_initial_state_hydrates_from_route() {
    let mut state = GimfihiWebState::default();
    state.highlight = Some("nanpe".to_owned());
    let route = JbotciRoute::from_web_route(WebRoute::Gimfihi(state.clone()), false);

    assert_eq!(initial_gimfihi_state(&route), state);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_highlight_helper_preserves_row_selection_in_state() {
    let mut state = GimfihiWebState::default();
    state.shapes.clear();
    state.count = 40;
    state.sources[0].word = "mlatu".to_owned();

    let next = gimfihi_state_with_highlight(&state, "Nanpe");

    assert_eq!(next.highlight.as_deref(), Some("nanpe"));
    let mut expected = state;
    expected.highlight = Some("nanpe".to_owned());
    assert_eq!(next, expected);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_submission_resets_count_and_highlight() {
    let mut draft = GimfihiWebState::default();
    draft.count = 40;
    draft.highlight = Some("glato".to_owned());
    draft.sources[0].word = "  Cukta ".to_owned();

    let next = gimfihi_submission_state(&draft);

    assert_eq!(next.count, GIMFIHI_WEB_DEFAULT_COUNT);
    assert!(next.highlight.is_none());
    assert_eq!(next.sources[0].word, "  Cukta ");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_generation_cache_key_ignores_highlight() {
    let mut left = GimfihiWebState::default();
    left.highlight = Some("traco".to_owned());
    let mut right = left.clone();
    right.highlight = Some("kanpe".to_owned());

    assert_eq!(
        gimfihi_generation_cache_key(&left),
        gimfihi_generation_cache_key(&right)
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_result_cache_misses_highlight_outside_cached_rows() {
    let mut state = GimfihiWebState::default();
    state.highlight = Some("nanpe".to_owned());
    let output = GimfihiOutput {
        scorer: Default::default(),
        phonetic_parameters: None,
        resolved_sources: Vec::new(),
        candidate_count: 2,
        filtered_count: 2,
        winner: Some("traco".to_owned()),
        highlighted_word: Some("traco".to_owned()),
        candidates: vec![GimfihiCandidate {
            word: "traco".to_owned(),
            score: 0.0,
            source_scores: Vec::new(),
            collision: None,
            rafsi: None,
            highlighted: true,
        }],
    };
    let cached = GimfihiAsyncResultState {
        state: Some(state.clone()),
        result: GimfihiWebResult {
            state: state.clone(),
            output: Some(output),
            preset_options: Vec::new(),
            language_suggestions: Vec::new(),
            errors: Vec::new(),
        },
        meta: None,
        loading: false,
        error: None,
    };

    assert!(gimfihi_cached_result_for_state("", &state, cached).is_none());
}

/// Find content of standalone leaves with the given texts.
#[requires(true)]
#[ensures(ret.leaves.len() == texts.len())]
fn page_find_test_content(texts: &[&str]) -> PageFindContent {
    new!(PageFindContent {
        leaves: texts
            .iter()
            .enumerate()
            .map(|(position, text)| {
                new!(PageFindLeafEntry {
                    id: PageFindLeafId(position),
                    text: Rc::from(*text),
                    joins_previous: false,
                    crossing_only: false,
                })
            })
            .collect::<Vec<_>>()
            .into(),
    })
}

/// The source text of each page-find hit of `query` in `text`.
#[requires(true)]
#[ensures(true)]
fn page_find_test_hits<'text>(text: &'text str, query: &str) -> Vec<&'text str> {
    page_find_test_ranges(text, query)
        .into_iter()
        .map(|range| &text[range.byte_start..range.byte_end])
        .collect()
}

/// The page-find hits of `query` in `text`, with the query folded as the
/// index folds it. An empty query finds nothing.
#[requires(true)]
#[ensures(query.is_empty() -> ret.is_empty())]
fn page_find_test_ranges(text: &str, query: &str) -> Vec<PageFindTextRange> {
    fold_page_find_query(query).map_or_else(Vec::new, |query| page_find_match_ranges(text, &query))
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_matching_handles_empty_overlap_and_unicode_ranges() {
    assert!(page_find_test_ranges("banana", "").is_empty());
    assert!(page_find_test_ranges("", "ana").is_empty());

    let overlapping = page_find_test_ranges("banana", "ana");
    assert_eq!(overlapping.len(), 1);
    assert_eq!(overlapping[0].byte_start, 1);
    assert_eq!(overlapping[0].byte_end, 4);

    let unicode_text = "İS";
    let unicode = page_find_test_ranges(unicode_text, "i\u{307}s");
    assert_eq!(unicode.len(), 1);
    assert!(unicode_text.is_char_boundary(unicode[0].byte_start));
    assert!(unicode_text.is_char_boundary(unicode[0].byte_end));
    assert_eq!(
        &unicode_text[unicode[0].byte_start..unicode[0].byte_end],
        unicode_text
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_folds_mathematical_alphanumerics() {
    assert_eq!(page_find_test_hits("let 𝑥 = 𝐱 + x", "x"), ["𝑥", "𝐱", "x"]);
    assert_eq!(page_find_test_hits("let 𝑥 = 𝐱 + x", "X"), ["𝑥", "𝐱", "x"]);
    assert_eq!(page_find_test_hits("li x", "li 𝑥"), ["li x"]);
    assert_eq!(page_find_test_hits("𝑨𝒃", "ab"), ["𝑨𝒃"]);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_folds_superscripts_and_subscripts() {
    assert_eq!(page_find_test_hits("x² + y₂ = 2", "2"), ["²", "₂", "2"]);
    assert_eq!(page_find_test_hits("𝑥² + 1", "x2"), ["𝑥²"]);
    assert_eq!(page_find_test_hits("x2", "x²"), ["x2"]);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_folds_ligatures() {
    assert_eq!(page_find_test_hits("ﬁnd the ﬂow", "fi"), ["ﬁ"]);
    assert_eq!(page_find_test_hits("ﬁnd the ﬂow", "FLOW"), ["ﬂow"]);
    assert_eq!(page_find_test_hits("find", "ﬁ"), ["fi"]);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_folds_fullwidth_forms() {
    assert_eq!(
        page_find_test_hits("ＡＢＣ and abc", "abc"),
        ["ＡＢＣ", "abc"]
    );
    assert_eq!(
        page_find_test_hits("ＡＢＣ and abc", "ａｂｃ"),
        ["ＡＢＣ", "abc"]
    );
    assert_eq!(page_find_test_hits("１２３", "23"), ["２３"]);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_folds_case() {
    assert_eq!(
        page_find_test_hits("BRODA broda Broda", "bRoDa"),
        ["BRODA", "broda", "Broda"]
    );
    assert_eq!(page_find_test_hits("ĈU ĉu", "ĉu"), ["ĈU", "ĉu"]);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_keeps_composed_letters_whole() {
    // The text spells `á` as one code point and as `a` with a combining
    // acute. NFKC composes both, so a plain `a` finds neither.
    let text = "\u{e1} a\u{301}";
    assert!(page_find_test_hits(text, "a").is_empty());
    assert_eq!(page_find_test_hits(text, "\u{e1}"), ["\u{e1}", "a\u{301}"]);
    assert_eq!(
        page_find_test_hits(text, "a\u{301}"),
        ["\u{e1}", "a\u{301}"]
    );
    assert_eq!(page_find_test_hits(text, "Á"), ["\u{e1}", "a\u{301}"]);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_hits_cover_whole_source_characters_whose_fold_changes_length() {
    // `ﬁ` folds to two characters: a hit on either covers the ligature.
    let text = "xﬁy";
    assert_eq!(page_find_test_hits(text, "fi"), ["ﬁ"]);
    assert_eq!(page_find_test_hits(text, "i"), ["ﬁ"]);
    assert_eq!(page_find_test_hits(text, "xf"), ["xﬁ"]);
    assert_eq!(page_find_test_hits(text, "iy"), ["ﬁy"]);
    let ranges = page_find_test_ranges(text, "fi");
    assert_eq!((ranges[0].byte_start, ranges[0].byte_end), (1, 4));

    // `ﬃ` folds to three characters, `㎏` to two.
    assert_eq!(page_find_test_hits("aﬃx", "ix"), ["ﬃx"]);
    assert_eq!(page_find_test_hits("5㎏.", "g."), ["㎏."]);

    // `a` and a combining acute fold to one character, and so do two Hangul
    // jamo.
    assert_eq!(page_find_test_hits("ba\u{301}c", "\u{e1}c"), ["a\u{301}c"]);
    assert_eq!(
        page_find_test_hits("x\u{1100}\u{1161}y", "가"),
        ["\u{1100}\u{1161}"]
    );

    // The ranges of successive hits stay in source order and apart.
    let ranges = page_find_test_ranges("ﬁﬁﬁ", "if");
    assert_eq!(
        ranges
            .iter()
            .map(|range| (range.byte_start, range.byte_end))
            .collect::<Vec<_>>(),
        [(0, 6)]
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_hits_do_not_spread_over_starters_that_do_not_compose() {
    // `ㅠ` decomposes to a vowel jamo that can compose with a leading
    // consonant, but it composes with nothing here.
    let text = "mi cusku zoi gy. 안녕ㅠㅠ .gy.";
    let body = text.find('안').expect("the quote body");
    let ranges = |query| {
        page_find_test_ranges(text, query)
            .iter()
            .map(|range| (range.byte_start - body, range.byte_end - body))
            .collect::<Vec<_>>()
    };
    assert_eq!(ranges("안녕"), [(0, 6)]);
    assert_eq!(ranges("ㅠㅠ"), [(6, 12)]);
    assert_eq!(page_find_test_hits(text, "안녕"), ["안녕"]);
    assert_eq!(page_find_test_hits(text, "ㅠㅠ"), ["ㅠㅠ"]);
    assert_eq!(page_find_test_hits(text, "녕ㅠ"), ["녕ㅠ"]);

    let text = "mi cusku zoi gy. Hi!ㅠㅠ .gy.";
    assert_eq!(page_find_test_hits(text, "!"), ["!"]);
    assert_eq!(page_find_test_hits(text, "ㅠㅠ"), ["ㅠㅠ"]);
    assert_eq!(page_find_test_hits(text, "ㅠ"), ["ㅠ", "ㅠ"]);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_hits_cover_starters_that_compose() {
    // A leading consonant and a vowel jamo compose to `가`, in the
    // conjoining and in the compatibility spelling.
    assert_eq!(page_find_test_hits("x\u{1100}ㅏy", "가"), ["\u{1100}ㅏ"]);
    assert_eq!(page_find_test_hits("xㄱㅏy", "가"), ["ㄱㅏ"]);
    assert!(page_find_test_hits("xㄱㅏy", "ㄱ").is_empty());
    // An LV syllable and a trailing consonant jamo compose to `각`.
    assert_eq!(page_find_test_hits("x가\u{11a8}y", "각"), ["가\u{11a8}"]);
    assert!(page_find_test_hits("x가\u{11a8}y", "가").is_empty());
    // A halfwidth voiced sound mark composes with the kana before it.
    assert_eq!(page_find_test_hits("xｶﾞy", "ガ"), ["ｶﾞ"]);
    assert!(page_find_test_hits("xｶﾞy", "カ").is_empty());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_fold_maps_each_folded_character_to_its_source_segment() {
    let folded = normalized_page_find_text("Ａﬁa\u{301}𝑥");
    assert_eq!(folded.text, "afi\u{e1}x");
    assert_eq!(
        folded
            .spans
            .iter()
            .map(|span| (
                span.normalized_start,
                span.normalized_end,
                span.original_start,
                span.original_end
            ))
            .collect::<Vec<_>>(),
        [
            (0, 1, 0, 3),
            (1, 2, 3, 6),
            (2, 3, 3, 6),
            (3, 5, 6, 9),
            (5, 6, 9, 13)
        ]
    );
    assert_eq!(
        fold_page_find_query("Ａﬁa\u{301}𝑥")
            .as_ref()
            .map(|query| query.folded.as_str()),
        Some(folded.text.as_str())
    );
    assert!(fold_page_find_query("").is_none());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_fold_of_segments_equals_the_fold_of_the_whole_text() {
    use unicode_normalization::UnicodeNormalization;

    for text in [
        "",
        "\u{301}a",
        "a\u{323}\u{302}",
        "a\u{302}\u{323}",
        "\u{1100}\u{1161}\u{11a8}",
        "\u{b47}\u{b3e}",
        "\u{fb03}\u{301}",
        "İ\u{301}",
        "\u{212b}\u{301}",
        "𝑥²ﬁＡ",
    ] {
        let folded = normalized_page_find_text(text);
        assert_eq!(
            folded.text,
            text.nfkc().flat_map(char::to_lowercase).collect::<String>(),
            "{text:?}"
        );
        assert!(page_find_fold_segments_are_exact(text, &folded), "{text:?}");
    }
}

/// A fold segment may start before a character only if NFKC never joins it
/// to the text before it. Check this for every scalar value that starts a
/// segment, after text that ends in a character that composes with a
/// following starter (`a`, Hangul `ᄀ`, Oriya `େ`) or with a following mark,
/// and before a combining mark that could reorder or compose.
#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_fold_segment_starts_never_join_the_text_before() {
    use unicode_normalization::UnicodeNormalization;

    let contexts = [
        "a",
        "\u{1100}",
        "\u{b47}",
        "e\u{301}",
        "\u{301}",
        "\u{1100}\u{1161}",
    ];
    let mut starts = 0;
    let mut joined = String::new();
    let mut separate = String::new();
    for character in (0..=u32::from(char::MAX)).filter_map(char::from_u32) {
        if !matches!(
            page_find_fold_start(character).as_data(),
            data!(PageFindFoldStart::IndependentStarter)
        ) {
            continue;
        }
        starts += 1;
        for context in contexts {
            joined.clear();
            joined.extend(context.chars().chain([character, '\u{323}']).nfkc());
            separate.clear();
            separate.extend(context.nfkc());
            separate.extend([character, '\u{323}'].into_iter().nfkc());
            assert_eq!(joined, separate, "{context:?} before {character:?}");
        }
    }
    // Most scalar values start a segment; a predicate that rejected them
    // all would pass the loop above vacuously.
    assert!(starts > 1_000_000, "{starts}");
    for (character, start) in [
        ('𝑥', new!(PageFindFoldStart::IndependentStarter)),
        ('ﬁ', new!(PageFindFoldStart::IndependentStarter)),
        ('\u{301}', new!(PageFindFoldStart::NonStarter)),
        ('ﾞ', new!(PageFindFoldStart::NonStarter)),
        (
            '\u{1161}',
            new!(PageFindFoldStart::ComposableStarter { first: '\u{1161}' }),
        ),
        (
            'ㅠ',
            new!(PageFindFoldStart::ComposableStarter { first: '\u{1172}' }),
        ),
        (
            '\u{b3e}',
            new!(PageFindFoldStart::ComposableStarter { first: '\u{b3e}' }),
        ),
    ] {
        assert_eq!(page_find_fold_start(character), start, "{character:?}");
    }
}

/// A starter that can compose joins the text before it only when it does
/// compose. Check every such scalar value after text that ends in a
/// starter it may or may not compose with, and before a combining mark:
/// the fold must equal the fold of the whole text, and each segment must be
/// exact (`page_find_fold_segments_are_exact`).
#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_fold_joins_a_composable_starter_only_when_it_composes() {
    use unicode_normalization::UnicodeNormalization;

    let contexts = [
        "a", "!", "\u{1100}", "ㄱ", "가", "녕", "ㅠ", "\u{b47}", "\u{dd9}", "e\u{301}", "\u{301}",
    ];
    let mut composable = 0;
    let mut text = String::new();
    for character in (0..=u32::from(char::MAX)).filter_map(char::from_u32) {
        if !matches!(
            page_find_fold_start(character).as_data(),
            data!(PageFindFoldStart::ComposableStarter { .. })
        ) {
            continue;
        }
        composable += 1;
        for context in contexts {
            text.clear();
            text.push_str(context);
            text.push(character);
            text.push('\u{323}');
            let folded = normalized_page_find_text(&text);
            assert_eq!(
                folded.text,
                text.nfkc().flat_map(char::to_lowercase).collect::<String>(),
                "{text:?}"
            );
            assert!(
                page_find_fold_segments_are_exact(&text, &folded),
                "{text:?}"
            );
        }
    }
    assert!(composable > 100, "{composable}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_route_state_remembers_queries_and_resets_active_selection() {
    let mut state = PageFindState::default();

    set_page_find_query(
        &mut state,
        AppRoute::Cukta,
        "broda".to_owned(),
        PageFindRouteQueryUpdate::Replace,
    );
    let content = page_find_test_content(&["broda"]);
    state.cukta = state.cukta.clone().with_data(data! {
        active: Some(build_page_find_index("broda", content.clone()).matches[0].clone()),
        result_content: Some(content),
    });

    set_page_find_query(
        &mut state,
        AppRoute::Vlacku,
        "valsi".to_owned(),
        PageFindRouteQueryUpdate::Replace,
    );

    assert_eq!(state.cukta.query, "broda");
    assert_eq!(state.cukta.active.as_ref().map(|m| m.index), Some(0));
    assert_eq!(state.vlacku.query, "valsi");
    assert_eq!(state.vlacku.active.as_ref().map(|m| m.index), None);

    set_page_find_query(
        &mut state,
        AppRoute::Cukta,
        "brode".to_owned(),
        PageFindRouteQueryUpdate::Replace,
    );
    assert_eq!(state.cukta.query, "brode");
    assert_eq!(state.cukta.active.as_ref().map(|m| m.index), None);

    let first = page_find_test_content(&["brode"]);
    let second = page_find_test_content(&["brode brode"]);
    state.cukta = state.cukta.clone().with_data(data! {
        active: Some(build_page_find_index("brode", first.clone()).matches[0].clone()),
        result_content: Some(first.clone()),
    });
    sync_page_find_result_content(
        &mut state,
        AppRoute::Cukta,
        Some(second.clone()),
        &build_page_find_index("brode", second.clone()).matches,
    );
    assert_eq!(state.cukta.active.as_ref().map(|m| m.index), None);

    // Equal content in a new allocation keeps the active match.
    state.cukta = state.cukta.clone().with_data(
        data! { active: Some(build_page_find_index("brode", second.clone()).matches[1].clone()) },
    );
    let equal = page_find_test_content(&["brode brode"]);
    sync_page_find_result_content(
        &mut state,
        AppRoute::Cukta,
        Some(equal.clone()),
        &build_page_find_index("brode", equal).matches,
    );
    assert_eq!(state.cukta.active.as_ref().map(|m| m.index), Some(1));

    state.cukta = state
        .cukta
        .clone()
        .with_data(data! { active: Some(build_page_find_index("brode", second.clone()).matches[1].clone().with_data(data! { index: 5 })) });
    sync_page_find_result_content(
        &mut state,
        AppRoute::Cukta,
        Some(second.clone()),
        &build_page_find_index("brode", second).matches,
    );
    assert_eq!(state.cukta.active.as_ref().map(|m| m.index), None);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn a_replaced_list_clears_the_active_find_occurrence() {
    // The leaf at the active place now holds other text ("prami" in place
    // of "klama"), at the same byte range. That is a different occurrence,
    // so the active mark clears instead of moving onto it.
    let mut state = PageFindState::default();
    state.cukta = state.cukta.clone().with_data(data! {
        query: "a".to_owned(),
        active: Some(build_page_find_index("a", page_find_test_content(&["klama"])).matches[0].clone()),
        result_content: Some(page_find_test_content(&["klama"])),
    });
    let replaced = page_find_test_content(&["prami"]);
    sync_page_find_result_content(
        &mut state,
        AppRoute::Cukta,
        Some(replaced.clone()),
        &build_page_find_index("a", replaced).matches,
    );
    assert_eq!(state.cukta.active.as_ref().map(|m| m.index), None);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn a_shifted_summary_renumbers_the_active_find_occurrence() {
    // The summary leaf changes ("xa" to "xb"), so its match disappears,
    // but the active leaf keeps its text and range: the occurrence
    // survives with its new number.
    let mut state = PageFindState::default();
    state.cukta = state.cukta.clone().with_data(data! {
        query: "a".to_owned(),
        active: Some(build_page_find_index("a", page_find_test_content(&["xa", "ma"])).matches[1].clone()),
        result_content: Some(page_find_test_content(&["xa", "ma"])),
    });
    let grown = page_find_test_content(&["xb", "ma"]);
    sync_page_find_result_content(
        &mut state,
        AppRoute::Cukta,
        Some(grown.clone()),
        &build_page_find_index("a", grown).matches,
    );
    assert_eq!(state.cukta.active.as_ref().map(|m| m.index), Some(0));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn a_page_find_step_runs_only_in_the_current_result_set() {
    let view = freeze_page_find_view(page_find_text("broda broda"));
    let content = page_find_test_content(&["broda broda"]);
    let drawn = PageFindPresentation::new(view.clone(), "broda");
    assert_eq!(
        drawn.paint().index.as_ref().map(|index| &index.content),
        Some(&content)
    );
    let mut state = PageFindState::default();
    set_page_find_query(
        &mut state,
        AppRoute::Cukta,
        "broda".to_owned(),
        PageFindRouteQueryUpdate::Replace,
    );
    // The control can draw before the sync effect records the content.
    assert!(!step_page_find(
        &mut state,
        AppRoute::Cukta,
        PageFindDirection::Next,
        &drawn,
        &view,
    ));
    assert_eq!(state.cukta.active.as_ref().map(|m| m.index), None);

    sync_page_find_result_content(
        &mut state,
        AppRoute::Cukta,
        Some(content.clone()),
        &build_page_find_index("broda", content.clone()).matches,
    );
    assert!(step_page_find(
        &mut state,
        AppRoute::Cukta,
        PageFindDirection::Previous,
        &drawn,
        &view,
    ));
    assert_eq!(state.cukta.active.as_ref().map(|m| m.index), Some(1));

    // A new query keeps the content, so the new result set can step at once.
    set_page_find_query(
        &mut state,
        AppRoute::Cukta,
        "BRODA".to_owned(),
        PageFindRouteQueryUpdate::Replace,
    );
    assert_eq!(state.cukta.result_content, Some(content.clone()));
    // The control still holds the old index: the query no longer owns it.
    let before = state.clone();
    assert!(!step_page_find(
        &mut state,
        AppRoute::Cukta,
        PageFindDirection::Next,
        &drawn,
        &view,
    ));
    assert_eq!(state, before);
    let renamed = PageFindPresentation::new(view.clone(), "BRODA");
    assert!(step_page_find(
        &mut state,
        AppRoute::Cukta,
        PageFindDirection::Next,
        &renamed,
        &view,
    ));
    assert_eq!(state.cukta.active.as_ref().map(|m| m.index), Some(0));

    // A signal of the page changes before the page draws again, and the
    // view memo computes a new view. With other content the drawn result
    // set is stale. With the same content it is not, so the step runs.
    let other_view = freeze_page_find_view(page_find_text("broda"));
    let before = state.clone();
    assert!(!step_page_find(
        &mut state,
        AppRoute::Cukta,
        PageFindDirection::Next,
        &renamed,
        &other_view,
    ));
    assert_eq!(state, before);
    let rebuilt = freeze_page_find_view(page_find_text("broda broda"));
    assert_ne!(rebuilt, view);
    assert!(step_page_find(
        &mut state,
        AppRoute::Cukta,
        PageFindDirection::Next,
        &renamed,
        &rebuilt,
    ));
    assert_eq!(state.cukta.active.as_ref().map(|m| m.index), Some(1));

    // Escape or Clear, and then Enter before the page draws again. The old
    // count must not set an active result on the empty query.
    set_page_find_query(
        &mut state,
        AppRoute::Cukta,
        String::new(),
        PageFindRouteQueryUpdate::Clear,
    );
    assert_eq!(state.cukta.query, "");
    assert_eq!(state.cukta.active.as_ref().map(|m| m.index), None);
    assert_eq!(state.cukta.result_content, Some(content.clone()));
    let before = state.clone();
    assert!(!step_page_find(
        &mut state,
        AppRoute::Cukta,
        PageFindDirection::Next,
        &renamed,
        &view,
    ));
    assert_eq!(state, before);
    let empty = PageFindPresentation::new(view.clone(), "");
    assert!(!step_page_find(
        &mut state,
        AppRoute::Cukta,
        PageFindDirection::Next,
        &empty,
        &view,
    ));
    assert_eq!(state, before);

    // Then a new query before the page draws. The sync effect sees the same
    // route, content and count, so it does not run again. The clear kept
    // the content, so the result set of the new query can step.
    set_page_find_query(
        &mut state,
        AppRoute::Cukta,
        "BRODA".to_owned(),
        PageFindRouteQueryUpdate::Replace,
    );
    assert!(step_page_find(
        &mut state,
        AppRoute::Cukta,
        PageFindDirection::Next,
        &renamed,
        &view,
    ));
    assert_eq!(state.cukta.active.as_ref().map(|m| m.index), Some(0));

    // Other results under the same query own the route after the sync.
    set_page_find_query(
        &mut state,
        AppRoute::Cukta,
        "broda".to_owned(),
        PageFindRouteQueryUpdate::Replace,
    );
    let other = page_find_test_content(&["broda"]);
    sync_page_find_result_content(
        &mut state,
        AppRoute::Cukta,
        Some(other.clone()),
        &build_page_find_index("broda", other).matches,
    );
    let before = state.clone();
    assert!(!step_page_find(
        &mut state,
        AppRoute::Cukta,
        PageFindDirection::Next,
        &drawn,
        &view,
    ));
    assert_eq!(state, before);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn topbar_layout_uses_the_first_measured_fit() {
    for (index, expected) in [
        TopbarLayout::FullBoth,
        TopbarLayout::FullTheme,
        TopbarLayout::FullMenu,
        TopbarLayout::TightFull,
        TopbarLayout::TightCompact,
        TopbarLayout::TightNoLogo,
    ]
    .into_iter()
    .enumerate()
    {
        let mut measured = Vec::new();
        let layout = topbar_layout_from_probe_fits(|candidate| {
            measured.push(candidate);
            candidate == expected
        });
        assert_eq!(layout, expected);
        assert_eq!(measured, TopbarLayout::MEASURED[..=index]);
    }
    assert_eq!(
        topbar_layout_from_probe_fits(|_| false),
        TopbarLayout::Carousel
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_collects_cukta_content_but_not_toc() {
    let page = new!(CuktaPageData {
        toc: vec![CuktaTocNode {
            node_id: "toc-hidden".to_owned(),
            number_label: None,
            label: "TOC hidden label".to_owned(),
            href: "/cukta#toc-hidden".to_owned(),
            active: false,
            section_id: None,
            current: false,
            children: Vec::new(),
        }],
        current_section_id: None,
        page_kind: CuktaPageKind::Section {
            section_heading: new!(struct jbotci_web_core::CuktaSectionHeading {
                number: None,
                title_inlines: vec![CllInline::Text("Section heading".to_owned())],
            }),
            section_parse_href: None,
            chapter_title: None,
            previous_section: None,
            next_section: None,
            chapter_prelude_blocks: Vec::new(),
            blocks: vec![CllBlock::Paragraph {
                anchor_id: None,
                role: None,
                language: None,
                inlines: vec![CllInline::Text("Visible CLL body".to_owned())],
                text: "Visible CLL body".to_owned(),
            }],
        },
        references: CllPageReferences::default(),
    });
    let texts =
        crate::page_find_view_tests::cukta_test_page_texts(&page, GentufaOrthography::Latin);

    assert!(texts.contains(&"Section heading".to_owned()));
    assert!(texts.contains(&"Visible CLL body".to_owned()));
    assert!(!texts.contains(&"TOC hidden label".to_owned()));
}

/// The page thread draws each kind of cukta page from the reply of the compute
/// worker, and names the document before the reply, without a read of the
/// book. The first read imports the whole book and blocks the page (#1491).
#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_pages_and_their_metadata_need_no_book_on_the_page_thread() {
    let reads_of_the_book = jbotci_cll::embedded_site_access_count;
    let before = reads_of_the_book();
    embedded_cll_site().expect("embedded CLL should load");
    assert!(reads_of_the_book() > before, "the count sees a read");

    let mut pages = Vec::new();
    for path in [
        "/cukta/section/section-mi-series",
        "/cukta/section/section-sets",
        "/cukta/section/section-bridi",
        "/cukta/section/no-such-section",
        "/cukta/index",
        "/cukta/search?mode=valsi&q=klama",
    ] {
        let route = parse_test_route("", path);
        let WebRoute::Cukta(state) = route.web_route.clone() else {
            panic!("{path} is a cukta route");
        };
        let request = serde_json::to_string(&WebComputeRequest::CuktaPage {
            base_path: "/jbotci".to_owned(),
            state,
        })
        .expect("the request serializes");
        let reply =
            jbotci_web_core::run_web_compute_request_json(&request).expect("the worker answers");
        pages.push((path, route, reply));
    }

    let before = reads_of_the_book();
    let html = pages
        .iter()
        .map(|(path, route, reply)| {
            route_document_meta("/jbotci", route);
            let Ok(WebComputeResponse::CuktaPage { page, .. }) = serde_json::from_str(reply) else {
                panic!("{path}: expected a cukta page");
            };
            let html = crate::page_find_view_tests::cukta_test_page_html(
                &page,
                "/jbotci",
                GentufaOrthography::Latin,
            );
            (*path, html)
        })
        .collect::<BTreeMap<_, _>>();
    assert_eq!(
        reads_of_the_book(),
        before,
        "the page thread reads the book"
    );

    let examples = &html["/cukta/section/section-mi-series"];
    assert!(examples.contains("id=\"c7e2d1\""), "{examples}");
    assert!(examples.contains("Example 7.5"), "{examples}");
    // The link names the example by its old ID. The router of the test has no
    // base path, so the href has none.
    let aliases = &html["/cukta/section/section-sets"];
    assert!(
        aliases.contains("href=\"/cukta/section/section-sets#c6e4d5\""),
        "{aliases}"
    );
    assert!(html["/cukta/section/section-bridi"].contains("cll-chapter-prelude"));
    let missing = &html["/cukta/section/no-such-section"];
    assert!(missing.contains("CLL section not found."), "{missing}");
    assert!(missing.contains("Start of the book"), "{missing}");
    assert!(
        missing.contains("href=\"/cukta/section/section-what-is-lojban\""),
        "{missing}"
    );
    assert!(!missing.contains("cll-section-content"), "{missing}");
    assert!(!missing.contains("cll-section-pager"), "{missing}");
    assert!(html["/cukta/index"].contains("cll-index-see-target"));
    assert!(html["/cukta/search?mode=valsi&q=klama"].contains("cll-search-result-title"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_tables_render_in_scroll_wrappers_with_table_ids_and_find_order() {
    let section_page = |reference: &str| {
        jbotci_web_core::build_cukta_web_page(
            "",
            &CuktaWebState {
                view: CuktaWebView::Section {
                    reference: reference.to_owned(),
                },
            },
        )
    };

    let html_3_1 = crate::page_find_view_tests::cukta_test_page_html(
        &section_page("3.1"),
        "",
        GentufaOrthography::Latin,
    );
    assert!(
        html_3_1.contains("<div class=\"cll-table-scroll\"><table"),
        "simplelist table in 3.1 must sit inside .cll-table-scroll: {html_3_1}"
    );
    assert!(
        html_3_1.contains("class=\"cll-simplelist cll-simplelist-horizontal\""),
        "{html_3_1}"
    );

    let html_3_12 = crate::page_find_view_tests::cukta_test_page_html(
        &section_page("3.12"),
        "",
        GentufaOrthography::Latin,
    );
    assert!(!html_3_12.contains("id=\"\""), "{html_3_12}");
    assert!(
        !html_3_12.contains("data-cll-parse-group=\"\""),
        "{html_3_12}"
    );
    assert!(
        html_3_12.contains("<div class=\"cll-table-scroll\"><table id=\"cll-table-"),
        "outer chart table in 3.12 must sit inside .cll-table-scroll with its anchor ID on table: {html_3_12}"
    );
    assert!(
        html_3_12.contains("class=\"cll-table cll-table-simplelist-chart\""),
        "{html_3_12}"
    );
    assert!(
        html_3_12.contains("<div class=\"cll-table-scroll\"><table class=\"cll-simplelist cll-simplelist-vertical\""),
        "nested simplelist table in 3.12 must sit inside .cll-table-scroll: {html_3_12}"
    );

    let soft_rains = crate::page_find_view_tests::cukta_test_page_html(
        &section_page("section-soft-rains"),
        "",
        GentufaOrthography::Latin,
    );
    assert!(
        soft_rains.contains("data-cll-parse-group=\"section-soft-rains-body-7-8-9\""),
        "{soft_rains}"
    );
    assert!(
        !soft_rains.contains("data-cll-parse-group=\"\""),
        "{soft_rains}"
    );
    assert!(!soft_rains.contains("id=\"\""), "{soft_rains}");

    let page = crate::page_find_fixtures::cukta_test_section(vec![
        CllBlock::Table {
            id: Some("tbl-alpha".to_owned()),
            caption: None,
            header_rows: Vec::new(),
            body_rows: vec![vec![new!(struct jbotci_cll::CllTableCell {
                language: None,
                blocks: vec![CllBlock::SimpleListTable {
                    id: Some("sl-nested".to_owned()),
                    orientation: jbotci_cll::CllSimpleListOrientation::Vertical,
                    rows: vec![vec![Some(vec![CllInline::Text("first-cell".to_owned())])]],
                }],
                col_span: None,
                row_span: None,
                parse_href: None,
                parse_group: None,
            })]],
            classes: Vec::new(),
        },
        CllBlock::Lojbanization {
            id: Some("ljb-one".to_owned()),
            lines: vec![new!(struct jbotci_cll::CllLojbanizationLine {
                kind: jbotci_cll::CllLojbanizationLineKind::Jbo,
                body: vec![CllInline::Text("second-cell".to_owned())],
                comment: None,
            })],
        },
    ]);
    let html =
        crate::page_find_view_tests::cukta_test_page_html(&page, "", GentufaOrthography::Latin);
    assert!(
        html.contains("<div class=\"cll-table-scroll\"><table id=\"tbl-alpha\""),
        "{html}"
    );
    assert!(
        html.contains("<div class=\"cll-table-scroll\"><table id=\"sl-nested\""),
        "{html}"
    );
    assert!(
        html.contains("<div class=\"cll-table-scroll\"><table id=\"ljb-one\""),
        "{html}"
    );
    let first_pos = html.find("first-cell").expect("first-cell present");
    let second_pos = html.find("second-cell").expect("second-cell present");
    assert!(first_pos < second_pos);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn a_link_in_the_book_goes_to_the_place_that_the_page_data_holds() {
    let request = serde_json::to_string(&WebComputeRequest::CuktaPage {
        base_path: "/jbotci".to_owned(),
        state: CuktaWebState {
            view: CuktaWebView::Section {
                reference: "section-sets".to_owned(),
            },
        },
    })
    .expect("the request serializes");
    let reply =
        jbotci_web_core::run_web_compute_request_json(&request).expect("the worker answers");
    let Ok(WebComputeResponse::CuktaPage { page, .. }) = serde_json::from_str(&reply) else {
        panic!("expected a cukta page");
    };
    let href =
        |target| cll_spa_inline_href("/jbotci", CllLinkKind::Example, target, &page.references);
    assert_eq!(
        href("example-random-id-x6Ca"),
        "/jbotci/cukta/section/section-sets#c6e4d5"
    );
    assert_eq!(href("unknown-target"), "#unknown-target");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_indexes_a_cmavo_dictionary_link_in_zbalermorna() {
    let word = "basti";
    let rendered = display_lojban_text(GentufaOrthography::Zbalermorna, word).into_owned();
    assert_ne!(rendered, word);
    assert!(rendered.chars().all(|character| !character.is_ascii()));
    let block = CllBlock::CmavoList {
        id: None,
        titles: Vec::new(),
        headers: Vec::new(),
        rows: vec![vec![new!(CllCmavoListCell::Word {
            inlines: vec![CllInline::Link {
                target: word.to_owned(),
                inlines: vec![CllInline::Text(word.to_owned())],
                kind: CllLinkKind::Dictionary,
            }],
            valsi_words: Vec::new(),
        })]],
    };
    let entries =
        crate::page_find_view_tests::cll_test_block_texts(&block, GentufaOrthography::Zbalermorna);
    let entries_orthography = GentufaOrthography::Zbalermorna;
    assert_eq!(entries.clone(), vec![rendered.clone()]);
    assert!(
        crate::page_find_view_tests::cll_test_block_count(&rendered, &block, entries_orthography)
            > 0
    );
    assert!(
        crate::page_find_view_tests::cll_test_block_count(word, &block, entries_orthography) == 0
    );
}

#[invariant(::CmavoBracketFindPage => true)]
#[derive(Clone, PartialEq, Routable)]
enum CmavoBracketFindRoute {
    #[route("/")]
    CmavoBracketFindPage {},
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn CmavoBracketFindApp() -> Element {
    rsx! { Router::<CmavoBracketFindRoute> {} }
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn CmavoBracketFindPage() -> Element {
    let block = cmavo_list_of(vec![vec![bracketed_dictionary_cell("jundi")]]);
    crate::page_find_view_tests::render_cll_test_block(&block, "[jundi", GentufaOrthography::Latin)
}

#[requires(true)]
#[ensures(true)]
fn bracketed_dictionary_cell(word: &str) -> CllCmavoListCell {
    new!(CllCmavoListCell::Word {
        inlines: vec![
            CllInline::Text("[".to_owned()),
            CllInline::Link {
                target: word.to_owned(),
                inlines: vec![CllInline::Text(word.to_owned())],
                kind: CllLinkKind::Dictionary,
            },
            CllInline::Text("]".to_owned()),
        ],
        valsi_words: Vec::new(),
    })
}

#[requires(true)]
#[ensures(true)]
fn unlinked_lojban_word_cell(word: &str) -> CllCmavoListCell {
    new!(CllCmavoListCell::Word {
        inlines: vec![CllInline::LanguageSpan {
            kind: CllLanguageSpanKind::JboPhrase,
            language: Some(CllLanguage::lojban()),
            inlines: vec![CllInline::Text(word.to_owned())],
        }],
        valsi_words: Vec::new(),
    })
}

#[requires(!word.is_empty())]
#[ensures(matches!(ret, CllInline::Link { kind: CllLinkKind::Dictionary, .. }))]
fn dictionary_part(word: &str) -> CllInline {
    CllInline::Link {
        target: word.to_owned(),
        inlines: vec![CllInline::Text(word.to_owned())],
        kind: CllLinkKind::Dictionary,
    }
}

#[requires(!text.is_empty())]
#[ensures(matches!(ret, CllInline::LanguageSpan { kind: CllLanguageSpanKind::JboPhrase, .. }))]
fn lojban_part(text: &str) -> CllInline {
    CllInline::LanguageSpan {
        kind: CllLanguageSpanKind::JboPhrase,
        language: Some(CllLanguage::lojban()),
        inlines: vec![CllInline::Text(text.to_owned())],
    }
}

/// The first block of a book section whose Latin text holds `needle`.
#[requires(!needle.is_empty())]
#[ensures(true)]
fn embedded_cll_block_with(section_id: &str, needle: &str) -> CllBlock {
    let site = embedded_cll_site().expect("embedded CLL should load");
    let section = jbotci_cll::cll_lookup_section(site, section_id).expect("the section exists");
    section
        .blocks
        .iter()
        .find(|block| {
            crate::page_find_view_tests::cll_test_block_texts(block, GentufaOrthography::Latin)
                .concat()
                .contains(needle)
        })
        .expect("a block holds the text")
        .clone()
}

/// Each `<a>` element of `html` that holds only text: its `href` and its
/// text, with the entities that the renderer writes decoded.
#[requires(true)]
#[ensures(true)]
fn html_text_links(html: &str) -> Vec<(String, String)> {
    let decode = |text: &str| text.replace("&#39;", "'").replace("&amp;", "&");
    let mut links = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find("<a ") {
        rest = &rest[start..];
        let open_end = rest.find('>').expect("the tag closes");
        let open = &rest[..open_end];
        let after = &rest[open_end + 1..];
        let text_end = after.find('<').unwrap_or(after.len());
        if after[text_end..].starts_with("</a>") {
            let href = open
                .split("href=\"")
                .nth(1)
                .and_then(|value| value.split('"').next())
                .unwrap_or_default();
            links.push((decode(href), decode(&after[..text_end])));
        }
        rest = after;
    }
    links
}

/// The deepest nesting of `<a>` elements in `html`.
#[requires(true)]
#[ensures(true)]
fn html_link_depth(html: &str) -> usize {
    let (mut depth, mut deepest) = (0usize, 0usize);
    let mut rest = html;
    while let Some(at) = [rest.find("<a "), rest.find("</a>")]
        .into_iter()
        .flatten()
        .min()
    {
        if rest[at..].starts_with("</a>") {
            depth -= 1;
        } else {
            depth += 1;
            deepest = deepest.max(depth);
        }
        rest = &rest[at + 3..];
    }
    deepest
}

/// In the summary of constructs, the app draws the cited `pe'e` as a link to
/// the dictionary and the rest of the label as a link to the section, side
/// by side. The neighbouring `gek` cell stays one section link.
#[test]
#[requires(true)]
#[ensures(true)]
fn the_app_keeps_a_cited_form_and_its_section_link_apart() {
    let block = embedded_cll_block_with("section-constructs-summary", "pe'e + jek");
    let html = crate::page_find_view_tests::cll_test_block_html(&block, GentufaOrthography::Latin);
    assert_eq!(html_link_depth(&html), 1, "{html}");
    // Dictionary hover cards also contain CLL links; they are not table-cell links.
    let links = html_text_links(&html)
        .into_iter()
        .filter(|(_, text)| !text.starts_with("CLL "))
        .collect::<Vec<_>>();
    for (label, section_id) in [
        ("+ jek", "section-termsets"),
        ("+ joik", "section-non-logical-continued"),
    ] {
        let at = links
            .iter()
            .position(|(_, text)| text == label)
            .unwrap_or_else(|| panic!("a link with the text {label}: {links:?}"));
        assert!(
            links[at].0.ends_with(&format!("/{section_id}")),
            "{links:?}"
        );
        assert_eq!(links[at - 1].1, "pe'e", "{links:?}");
        assert!(links[at - 1].0.ends_with("/vlacku/pe%27e"), "{links:?}");
    }
    // The `gek` cell right after `pe'e + jek` stays one section link.
    let at = links
        .iter()
        .position(|(_, text)| text == "+ jek")
        .expect("the termsets row");
    assert_eq!(links[at + 1].1, "gek", "{links:?}");
    assert!(links[at + 1].0.ends_with("/section-termsets"), "{links:?}");
    let texts =
        crate::page_find_view_tests::cll_test_block_texts(&block, GentufaOrthography::Latin);
    let row = texts.concat();
    assert!(row.contains("pe'e + jek"), "{texts:?}");
    assert!(row.contains("pe'e + joik"), "{texts:?}");
}

/// A table cell marked as Lojban gives its language to the text inside it,
/// so the text is drawn in the reader's orthography, and Find indexes that text.
/// The English column and Latin mode stay as they are.
#[test]
#[requires(true)]
#[ensures(true)]
fn a_lojban_table_cell_draws_its_text_in_the_reader_orthography() {
    let heading = "la berti brife jo'u la solri";
    let body = "i ba bo la solri co'a glare dirce i ba zi bo le litru co'u dasni le kosta";
    let block = embedded_cll_block_with("section-north-wind", heading);
    let latin =
        crate::page_find_view_tests::cll_test_block_texts(&block, GentufaOrthography::Latin);
    assert!(latin.iter().any(|text| text == heading), "{latin:?}");
    assert!(latin.iter().any(|text| text == body), "{latin:?}");
    for orthography in [
        GentufaOrthography::Cyrillic,
        GentufaOrthography::Zbalermorna,
    ] {
        let texts = crate::page_find_view_tests::cll_test_block_texts(&block, orthography);
        for lojban in [heading, body] {
            let shown = display_lojban_text(orthography, lojban).into_owned();
            assert_ne!(shown, lojban);
            assert!(
                texts.contains(&shown),
                "{orthography:?} {lojban}: {texts:?}"
            );
            assert!(
                !texts.iter().any(|text| text == lojban),
                "{orthography:?}: {texts:?}"
            );
            // Find counts the shown text as often as Latin mode counts the
            // Latin text. The heading also opens the first row.
            assert_eq!(
                crate::page_find_view_tests::cll_test_block_count(&shown, &block, orthography),
                crate::page_find_view_tests::cll_test_block_count(
                    lojban,
                    &block,
                    GentufaOrthography::Latin
                ),
            );
        }
        assert!(
            texts
                .iter()
                .any(|text| text == "The North Wind and the Sun")
        );
        assert_eq!(texts.len(), latin.len());
    }
}

/// A section heading draws its number and the title as the book marks it
/// up: the cited `mi` keeps its role, its language and its dictionary link,
/// and it is drawn in the reader's orthography. Find reads the number and the
/// title as one run, so a query for the whole heading finds one result.
#[test]
#[requires(true)]
#[ensures(true)]
fn a_section_heading_keeps_its_cited_forms_in_the_app() {
    let site = embedded_cll_site().expect("embedded CLL should load");
    let section = jbotci_cll::cll_lookup_section(site, "section-mi-series").expect("7.2 exists");
    let heading = new!(struct jbotci_web_core::CuktaSectionHeading {
        number: section.number,
        title_inlines: section.title_inlines.clone(),
    });
    let (html, texts) =
        crate::page_find_view_tests::cll_test_heading(&heading, GentufaOrthography::Latin);
    assert_eq!(texts.concat(), "7.2. Personal pro-sumti: the mi-series");
    assert!(html.contains("cited-form"), "{html}");
    assert!(html.contains("lang=\"jbo\""), "{html}");
    let links = html_text_links(&html);
    assert!(
        links
            .iter()
            .any(|(href, text)| text == "mi" && href.ends_with("/vlacku/mi")),
        "{links:?}"
    );
    let (_, cyrillic) =
        crate::page_find_view_tests::cll_test_heading(&heading, GentufaOrthography::Cyrillic);
    let cyrillic_heading = format!(
        "7.2. Personal pro-sumti: the {}-series",
        display_cmavo_word(GentufaOrthography::Cyrillic, "mi")
    );
    assert_eq!(cyrillic.concat(), cyrillic_heading);

    // The heading has more than one leaf, so one result for the whole
    // heading shows that its leaves form one run. The marks of that result
    // cover the number, the cited word and the suffix.
    for (orthography, expected, leaves) in [
        (
            GentufaOrthography::Latin,
            "7.2. Personal pro-sumti: the mi-series".to_owned(),
            texts.len(),
        ),
        (
            GentufaOrthography::Cyrillic,
            cyrillic_heading,
            cyrillic.len(),
        ),
    ] {
        assert!(
            leaves > 2,
            "{orthography:?}: the heading has {leaves} leaves"
        );
        let (html, count) =
            crate::page_find_view_tests::cll_test_heading_find(&expected, &heading, orthography);
        assert_eq!(count, 1, "{orthography:?}: {html}");
        let indexes = crate::page_find_view_tests::page_find_mark_indexes(&html);
        assert!(indexes.len() > 1, "{orthography:?}: {indexes:?}");
        assert!(
            indexes.iter().all(|index| *index == 0),
            "{orthography:?}: {indexes:?}"
        );
        assert_eq!(
            crate::page_find_view_tests::page_find_marked_texts(&html).concat(),
            expected,
            "{orthography:?}"
        );
    }
}

#[requires(true)]
#[ensures(true)]
fn cmavo_list_of(rows: Vec<Vec<CllCmavoListCell>>) -> CllBlock {
    CllBlock::CmavoList {
        id: None,
        titles: Vec::new(),
        headers: Vec::new(),
        rows,
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_keeps_a_bracketed_cmavo_word_as_one_entry() {
    let block = cmavo_list_of(vec![vec![bracketed_dictionary_cell("jundi")]]);
    let latin =
        crate::page_find_view_tests::cll_test_block_texts(&block, GentufaOrthography::Latin);
    let latin_orthography = GentufaOrthography::Latin;
    assert_eq!(latin.clone(), vec!["[jundi]".to_owned()]);
    assert!(
        crate::page_find_view_tests::cll_test_block_count("[jundi", &block, latin_orthography) > 0
    );

    let shown = display_lojban_text(GentufaOrthography::Zbalermorna, "jundi").into_owned();
    assert_ne!(shown, "jundi");
    let zbalermorna =
        crate::page_find_view_tests::cll_test_block_texts(&block, GentufaOrthography::Zbalermorna);
    let zbalermorna_orthography = GentufaOrthography::Zbalermorna;
    let texts = zbalermorna.clone();
    assert_eq!(texts, vec![format!("[{shown}]")]);
    assert!(texts[0].starts_with('['));
    assert!(texts[0].ends_with(']'));
    assert!(
        crate::page_find_view_tests::cll_test_block_count(
            "[jundi",
            &block,
            zbalermorna_orthography
        ) == 0
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_converts_an_unlinked_cmavo_word_and_keeps_a_selmaho_in_latin() {
    let converted = [
        ("pino'o", "\u{ed80}\u{eda2}\u{ed97}\u{eda3}\u{ed8a}\u{eda3}"),
        ("pirau", "\u{ed80}\u{eda2}\u{ed94}\u{eda9}"),
        ("rere'u", "\u{ed94}\u{eda1}\u{ed94}\u{eda1}\u{ed8a}\u{eda4}"),
        ("roinai", "\u{ed94}\u{eda8}\u{ed97}\u{eda6}"),
    ];
    for (word, expected) in converted {
        let block = cmavo_list_of(vec![vec![
            unlinked_lojban_word_cell(word),
            new!(CllCmavoListCell::Other {
                inlines: vec![CllInline::Text("COI".to_owned())],
                language: None,
            }),
        ]]);
        let texts = crate::page_find_view_tests::cll_test_block_texts(
            &block,
            GentufaOrthography::Zbalermorna,
        );
        assert_ne!(expected, word, "{word}");
        assert_eq!(texts, vec![expected.to_owned(), "COI".to_owned()], "{word}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_keeps_adjacent_valsi_parts_as_one_spelling() {
    let block = cmavo_list_of(vec![vec![new!(CllCmavoListCell::Adjacent {
        inlines: vec![dictionary_part("roi"), dictionary_part("nai")],
        valsi_words: Vec::new(),
    })]]);
    let latin =
        crate::page_find_view_tests::cll_test_block_texts(&block, GentufaOrthography::Latin);
    let latin_orthography = GentufaOrthography::Latin;
    assert_eq!(latin.clone(), vec!["roinai".to_owned()]);
    assert!(
        crate::page_find_view_tests::cll_test_block_count("roinai", &block, latin_orthography) > 0
    );

    let roi = display_cmavo_word(GentufaOrthography::Zbalermorna, "roi").into_owned();
    let nai = display_cmavo_word(GentufaOrthography::Zbalermorna, "nai").into_owned();
    let whole = format!("{roi}{nai}");
    assert_ne!(roi, "roi");
    assert_ne!(nai, "nai");
    let zbalermorna =
        crate::page_find_view_tests::cll_test_block_texts(&block, GentufaOrthography::Zbalermorna);
    let zbalermorna_orthography = GentufaOrthography::Zbalermorna;
    assert_eq!(zbalermorna.clone(), vec![whole.clone()]);
    assert!(
        crate::page_find_view_tests::cll_test_block_count(&whole, &block, zbalermorna_orthography)
            > 0
    );
    assert!(
        crate::page_find_view_tests::cll_test_block_count(
            "roinai",
            &block,
            zbalermorna_orthography
        ) == 0
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_joins_every_rule_twelve_shape_without_a_space() {
    let shapes = [
        (
            "all linked",
            vec![dictionary_part("roi"), dictionary_part("nai")],
            "roinai",
        ),
        (
            "all unlinked",
            vec![lojban_part("roi"), lojban_part("nai")],
            "roinai",
        ),
        (
            "mixed",
            vec![dictionary_part("roi"), lojban_part("nai")],
            "roinai",
        ),
        (
            "non-token",
            vec![
                dictionary_part("roi"),
                dictionary_part("nai"),
                lojban_part("mi,o"),
            ],
            "roinaimi,o",
        ),
        (
            "one linked part",
            vec![dictionary_part("roi"), lojban_part("mi,o")],
            "roimi,o",
        ),
        (
            "marked",
            vec![dictionary_part("roi"), lojban_part("nai")],
            "roinai",
        ),
        (
            "markup",
            vec![
                dictionary_part("roi"),
                lojban_part("[x](https://example.invalid)"),
            ],
            "roi[x](https://example.invalid)",
        ),
    ];
    for (name, inlines, latin_text) in shapes {
        let parts: Vec<&str> = match name {
            "non-token" => vec!["roi", "nai", "mi,o"],
            "one linked part" => vec!["roi", "mi,o"],
            "markup" => vec!["roi", "[x](https://example.invalid)"],
            _ => vec!["roi", "nai"],
        };
        let block = cmavo_list_of(vec![vec![new!(CllCmavoListCell::Adjacent {
            inlines,
            valsi_words: Vec::new(),
        })]]);
        for orthography in [GentufaOrthography::Latin, GentufaOrthography::Zbalermorna] {
            let entries = crate::page_find_view_tests::cll_test_block_texts(&block, orthography);
            let expected: String = parts
                .iter()
                .map(|part| display_cmavo_word(orthography, part))
                .collect();
            assert_eq!(
                entries.clone(),
                vec![expected.clone()],
                "{name} {orthography:?}"
            );
            assert!(!expected.contains(' '), "{name} {orthography:?} {expected}");
            if orthography == GentufaOrthography::Latin {
                assert_eq!(expected, latin_text, "{name}");
            }
        }
    }
}

#[invariant(::CmavoPartsFindPage => true)]
#[derive(Clone, PartialEq, Routable)]
enum CmavoPartsFindRoute {
    #[route("/")]
    CmavoPartsFindPage {},
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn CmavoPartsFindApp() -> Element {
    rsx! { Router::<CmavoPartsFindRoute> {} }
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn CmavoPartsFindPage() -> Element {
    let rows = vec![
        vec![new!(CllCmavoListCell::Adjacent {
            inlines: vec![dictionary_part("roi"), lojban_part("zzzz")],
            valsi_words: Vec::new(),
        })],
        vec![new!(CllCmavoListCell::Adjacent {
            inlines: vec![dictionary_part("roi"), dictionary_part("nai")],
            valsi_words: Vec::new(),
        })],
        vec![new!(CllCmavoListCell::Adjacent {
            inlines: vec![dictionary_part("roi"), lojban_part("mi,o")],
            valsi_words: Vec::new(),
        })],
    ];
    let roi = display_cmavo_word(GentufaOrthography::Zbalermorna, "roi").into_owned();
    let missing = display_cmavo_word(GentufaOrthography::Zbalermorna, "zzzz").into_owned();
    crate::page_find_view_tests::render_cll_test_block(
        &cmavo_list_of(rows),
        &format!("{roi}{missing}"),
        GentufaOrthography::Zbalermorna,
    )
}

#[test]
#[requires(true)]
#[ensures(true)]
fn adjacent_valsi_parts_render_side_by_side_in_the_reader() {
    let mut dom = VirtualDom::new(CmavoPartsFindApp);
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    let roi = display_cmavo_word(GentufaOrthography::Zbalermorna, "roi").into_owned();
    let nai = display_cmavo_word(GentufaOrthography::Zbalermorna, "nai").into_owned();
    let missing = display_cmavo_word(GentufaOrthography::Zbalermorna, "zzzz").into_owned();
    let comma = display_cmavo_word(GentufaOrthography::Zbalermorna, "mi,o").into_owned();
    assert!(html.contains("spa-cll-link-dictionary"), "{html}");
    assert!(html.contains("spa-cll-jbophrase"), "{html}");
    assert!(html.contains(&roi), "{html}");
    assert!(html.contains(&nai), "{html}");
    assert!(html.contains(&missing), "{html}");
    assert!(html.contains(&comma), "{html}");
    assert!(
        html.contains("</span><span class=\"spa-cll-jbophrase\""),
        "the unlinked part follows the link host with no space: {html}"
    );
    assert!(
        html.contains("</span><span class=\"dictionary-tooltip-host\""),
        "two linked parts meet with no space: {html}"
    );
    assert!(
        html.contains(&format!(
            "<span class=\"spa-cll-jbophrase\" lang=\"jbo\">{comma}</span>"
        )),
        "{html}"
    );
    assert!(
        !html.contains("</span> <span class=\"spa-cll-jbophrase\""),
        "{html}"
    );
    assert!(
        !html.contains("</span> <span class=\"dictionary-tooltip-host\""),
        "{html}"
    );
}

#[requires(true)]
#[ensures(true)]
fn cll_zbalermorna_span() -> CllInline {
    CllInline::LanguageSpan {
        kind: CllLanguageSpanKind::ForeignPhrase {
            role: Some(CllPhraseRole::Zbalermorna),
        },
        language: Some(CllLanguage::lojban()),
        inlines: vec![CllInline::Text("\u{eda0}\u{ed86}\u{eda2}".to_owned())],
    }
}

#[requires(true)]
#[ensures(true)]
fn cll_role_render_probe(orthography: GentufaOrthography) -> Element {
    let zbalermorna = cll_zbalermorna_span();
    let hangul = CllInline::LanguageSpan {
        kind: CllLanguageSpanKind::Phrase {
            role: Some(CllPhraseRole::Hangul),
        },
        language: CllLanguage::parse("ko"),
        inlines: vec![CllInline::Text("자모".to_owned())],
    };
    let block = CllBlock::Paragraph {
        anchor_id: None,
        role: None,
        language: None,
        inlines: vec![zbalermorna, hangul],
        text: String::new(),
    };
    crate::page_find_view_tests::render_cll_test_block(&block, "", orthography)
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cll_reader_renders_phrase_role_classes() {
    for orthography in [
        GentufaOrthography::Latin,
        GentufaOrthography::Cyrillic,
        GentufaOrthography::Zbalermorna,
    ] {
        let mut dom = VirtualDom::new_with_props(cll_role_render_probe, orthography);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(
            html.contains("class=\"spa-cll-foreignphrase zbalermorna\" lang=\"jbo\""),
            "{html}"
        );
        assert!(
            html.contains("\u{eda0}\u{ed86}\u{eda2}"),
            "{orthography:?}: {html}"
        );
        assert!(
            html.contains("class=\"cll-phrase hangul\" lang=\"ko\""),
            "{html}"
        );
        assert!(html.contains("자모"), "{html}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cll_find_preserves_zbalermorna_spans_under_cyrillic() {
    assert_eq!(
        crate::page_find_view_tests::cll_test_inline_texts(
            &[cll_zbalermorna_span()],
            GentufaOrthography::Cyrillic,
            true
        ),
        ["\u{eda0}\u{ed86}\u{eda2}"]
    );
}

#[requires(true)]
#[ensures(true)]
fn render_cll_find_probe(props: (Vec<CllInline>, String)) -> Element {
    let (inlines, query) = props;
    let block = CllBlock::Paragraph {
        anchor_id: None,
        role: None,
        language: None,
        inlines,
        text: String::new(),
    };
    crate::page_find_view_tests::render_cll_test_block(&block, &query, GentufaOrthography::Latin)
}

#[requires(true)]
#[ensures(true)]
fn cll_find_probe(inlines: Vec<CllInline>, query: &str) -> String {
    let mut dom = VirtualDom::new_with_props(render_cll_find_probe, (inlines, query.to_owned()));
    dom.rebuild_in_place();
    dioxus::ssr::render(&dom)
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cll_find_marks_a_match_across_a_role_span() {
    let html = cll_find_probe(
        vec![
            CllInline::Text("apostrophe, ".to_owned()),
            CllInline::LanguageSpan {
                kind: CllLanguageSpanKind::Phrase {
                    role: Some(CllPhraseRole::Ipa),
                },
                language: None,
                inlines: vec![CllInline::Text("[h]".to_owned())],
            },
            CllInline::Text(". But".to_owned()),
        ],
        "apostrophe, [h].",
    );
    assert!(html.contains("data-match-count=\"1\""), "{html}");
    assert_eq!(html.matches("data-page-find-match-index=\"0\"").count(), 3);
    assert_eq!(html.matches("aria-current=\"true\"").count(), 3);
    assert!(html.contains(">[h]</mark></span>"), "{html}");
    assert!(html.contains(">.</mark> But"), "{html}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cll_find_marks_across_emphasis_and_links() {
    let html = cll_find_probe(
        vec![
            CllInline::Text("Only ".to_owned()),
            CllInline::Emphasis {
                inlines: vec![CllInline::Text("describes".to_owned())],
            },
            CllInline::Text(" ".to_owned()),
            CllInline::Link {
                target: "https://example.org/".to_owned(),
                inlines: vec![CllInline::Text("them".to_owned())],
                kind: CllLinkKind::External,
            },
        ],
        "only describes them",
    );
    assert!(html.contains("data-match-count=\"1\""), "{html}");
    assert_eq!(html.matches("data-page-find-match-index=\"0\"").count(), 4);
    assert!(html.contains(">describes</mark></em>"), "{html}");
    assert!(html.contains(">them</mark></a>"), "{html}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cll_find_preserves_matches_inside_elements() {
    let html = cll_find_probe(
        vec![
            CllInline::Text("a".to_owned()),
            CllInline::Emphasis {
                inlines: vec![CllInline::Text("aa".to_owned())],
            },
            CllInline::Text(" aa".to_owned()),
        ],
        "aa",
    );
    // The crossing match starting at the first "a" overlaps the old match.
    assert!(html.contains("data-match-count=\"2\""), "{html}");
    assert!(
        html.contains("data-page-find-match-index=\"0\" aria-current=\"true\">aa</mark></em>"),
        "{html}"
    );
    assert!(
        html.contains("data-page-find-match-index=\"1\" aria-current=\"false\">aa</mark>"),
        "{html}"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cll_find_keeps_inline_boundaries_within_their_block() {
    let block = CllBlock::BlockQuote {
        id: None,
        blocks: ["one block ", "another block"]
            .into_iter()
            .map(|text| CllBlock::Paragraph {
                anchor_id: None,
                role: None,
                language: None,
                inlines: vec![CllInline::Text(text.to_owned())],
                text: text.to_owned(),
            })
            .collect(),
    };
    assert_eq!(
        crate::page_find_view_tests::cll_test_block_count(
            "block another",
            &block,
            GentufaOrthography::Latin
        ),
        0
    );
    assert_eq!(
        crate::page_find_view_tests::cll_test_block_count(
            "block",
            &block,
            GentufaOrthography::Latin
        ),
        2
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cll_find_keeps_aligned_gloss_cells_separate() {
    for (aligned, count) in [(true, 0), (false, 1)] {
        let block = CllBlock::InterlinearGloss {
            id: None,
            aligned,
            itemized: false,
            parse_href: None,
            lines: vec![CllInterlinearLine::Row {
                row: new!(struct jbotci_cll::CllInterlinearRow {
                    kind: jbotci_cll::CllInterlinearRowKind::Jbo,
                    cells: vec![
                        vec![CllInline::Text("mi".to_owned())],
                        vec![CllInline::Text("klama".to_owned())],
                    ],
                }),
            }],
        };
        assert_eq!(
            crate::page_find_view_tests::cll_test_block_count(
                "miklama",
                &block,
                GentufaOrthography::Latin
            ),
            count,
            "{aligned}"
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cll_find_keeps_ebnf_choice_lines_separate() {
    let tokens = [
        CllEbnfToken::Text {
            body: "mi".to_owned(),
        },
        CllEbnfToken::Operator {
            body: "|".to_owned(),
        },
        CllEbnfToken::Text {
            body: "klama".to_owned(),
        },
    ];
    let block = CllBlock::Ebnf {
        id: None,
        entries: vec![new!(CllEbnfEntry {
            rule_name: "test-rule".to_owned(),
            anchor_id: "cll-ebnf-test".to_owned(),
            rule_href: None,
            rhs: tokens.to_vec(),
            source_anchor_ids: Vec::new(),
        })],
    };
    let latin = GentufaOrthography::Latin;
    assert_eq!(
        crate::page_find_view_tests::cll_test_block_count("mi|", &block, latin),
        1
    );
    assert_eq!(
        crate::page_find_view_tests::cll_test_block_count("klama", &block, latin),
        1
    );
    assert_eq!(
        crate::page_find_view_tests::cll_test_block_count("|klama", &block, latin),
        0
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cll_find_keeps_the_leftmost_match_when_lowercase_ranges_overlap() {
    let ranges = page_find_test_ranges("İİİ", "\u{307}i");
    assert_eq!(ranges.len(), 1);
    assert_eq!((ranges[0].byte_start, ranges[0].byte_end), (0, 4));

    let html = cll_find_probe(vec![CllInline::Text("İİİ".to_owned())], "\u{307}i");
    assert!(html.contains("data-match-count=\"1\""), "{html}");
    assert_eq!(html.matches("data-page-find-match-index=\"0\"").count(), 1);
    assert!(html.contains(">İİ</mark>İ"), "{html}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cll_find_marks_compatibility_variants_as_whole_source_characters() {
    let html = cll_find_probe(vec![CllInline::Text("li 𝑥² ﬁ".to_owned())], "X2");
    assert!(html.contains("data-match-count=\"1\""), "{html}");
    assert!(html.contains(">𝑥²</mark> ﬁ"), "{html}");

    let html = cll_find_probe(vec![CllInline::Text("li 𝑥² ﬁ".to_owned())], "i");
    assert!(html.contains("data-match-count=\"2\""), "{html}");
    assert!(html.contains(">ﬁ</mark>"), "{html}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cll_find_does_not_match_inside_inline_math() {
    let html = cll_find_probe(
        vec![
            CllInline::Text("the ".to_owned()),
            CllInline::InlineMath {
                text: "L".to_owned(),
                latex: "L".to_owned(),
                markup: "<math><mi>L</mi></math>".to_owned(),
            },
            CllInline::Text(" score".to_owned()),
        ],
        "L",
    );
    assert!(html.contains("data-match-count=\"0\""), "{html}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cll_find_does_not_match_a_lone_inline_math() {
    let html = cll_find_probe(
        vec![CllInline::InlineMath {
            text: "L".to_owned(),
            latex: "L".to_owned(),
            markup: "<math><mi>L</mi></math>".to_owned(),
        }],
        "L",
    );
    assert!(html.contains("data-match-count=\"0\""), "{html}");
}

#[requires(true)]
#[ensures(true)]
fn render_cll_english_in_lojban_probe(orthography: GentufaOrthography) -> Element {
    // `mi cusku zoi .ku'ot. <phrase xml:lang="en">John</phrase> .ku'ot.`
    let block = CllBlock::InterlinearGloss {
        id: None,
        aligned: false,
        itemized: false,
        parse_href: None,
        lines: vec![CllInterlinearLine::Row {
            row: new!(struct jbotci_cll::CllInterlinearRow {
                kind: jbotci_cll::CllInterlinearRowKind::Jbo,
                cells: vec![vec![
                    // A whole utterance: the orthography converter keeps a text
                    // that does not parse (such as `zoi` with no quote) in
                    // Latin letters.
                    CllInline::Text("do cusku ".to_owned()),
                    CllInline::LanguageSpan {
                        kind: CllLanguageSpanKind::Phrase { role: None },
                        language: CllLanguage::parse("en"),
                        inlines: vec![CllInline::Text("John".to_owned())],
                    },
                ]],
            }),
        }],
    };
    crate::page_find_view_tests::render_cll_test_block(&block, "", orthography)
}

/// An English phrase inside a Lojban line keeps its Latin letters when the
/// reader shows Lojban in another orthography, while the Lojban words around it
/// change orthography.
#[test]
#[requires(true)]
#[ensures(true)]
fn cll_english_phrase_in_a_lojban_line_keeps_its_letters() {
    for orthography in [
        GentufaOrthography::Cyrillic,
        GentufaOrthography::Zbalermorna,
    ] {
        let mut dom = VirtualDom::new_with_props(render_cll_english_in_lojban_probe, orthography);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(
            html.contains("<span class=\"cll-phrase\" lang=\"en\">John</span>"),
            "{orthography:?}: {html}"
        );
        assert!(!html.contains("cusku"), "{orthography:?}: {html}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cll_find_retries_after_a_candidate_inside_inline_math() {
    let html = cll_find_probe(
        vec![
            CllInline::Text("y".to_owned()),
            CllInline::InlineMath {
                text: "xx".to_owned(),
                latex: "xx".to_owned(),
                markup: "<math><mi>xx</mi></math>".to_owned(),
            },
            CllInline::Text("x".to_owned()),
        ],
        "xx",
    );
    assert!(html.contains("data-match-count=\"1\""), "{html}");
    assert_eq!(html.matches("data-page-find-match-index=\"0\"").count(), 2);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cll_find_marks_inline_math_as_one_object_in_a_crossing_match() {
    let html = cll_find_probe(
        vec![
            CllInline::Text("the ".to_owned()),
            CllInline::InlineMath {
                text: "L".to_owned(),
                latex: "L".to_owned(),
                markup: "<math><mi>L</mi></math>".to_owned(),
            },
            CllInline::Text(" score".to_owned()),
        ],
        "L score",
    );
    assert!(html.contains("data-match-count=\"1\""), "{html}");
    assert_eq!(html.matches("data-page-find-match-index=\"0\"").count(), 2);
    assert!(
        html.contains("<math><mi>L</mi></math></span></mark>"),
        "{html}"
    );
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn MarkupPartApp() -> Element {
    let rows = vec![
        vec![new!(CllCmavoListCell::Adjacent {
            inlines: vec![
                dictionary_part("roi"),
                lojban_part("[x](https://example.invalid)"),
            ],
            valsi_words: Vec::new(),
        })],
        vec![new!(CllCmavoListCell::Adjacent {
            inlines: vec![
                dictionary_part("roi"),
                lojban_part("<a href=\"https://example.invalid\">"),
            ],
            valsi_words: Vec::new(),
        })],
    ];
    crate::page_find_view_tests::render_cll_test_block(
        &cmavo_list_of(rows),
        "",
        GentufaOrthography::Latin,
    )
}

#[test]
#[requires(true)]
#[ensures(true)]
fn markup_in_a_valsi_part_stays_text_in_the_reader() {
    let mut dom = VirtualDom::new(MarkupPartApp);
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    assert!(
        html.contains(
            "<span class=\"spa-cll-jbophrase\" lang=\"jbo\">[x](https://example.invalid)</span>"
        ),
        "{html}"
    );
    assert!(
        html.contains(
            "<span class=\"spa-cll-jbophrase\" lang=\"jbo\">&#60;a href=&#34;https://example.invalid&#34;&#62;</span>"
        ),
        "{html}"
    );
    assert!(!html.contains("href=\"https://example.invalid\""), "{html}");
    assert!(
        !html.contains("<a href=\"https://example.invalid\">"),
        "{html}"
    );
    assert!(
        !html.contains("</span> <span class=\"spa-cll-jbophrase\""),
        "{html}"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_keeps_an_english_bracket_in_latin() {
    let block = cmavo_list_of(vec![vec![new!(CllCmavoListCell::Other {
        inlines: vec![CllInline::Text("[idiom]".to_owned())],
        language: None,
    })]]);
    assert_eq!(
        crate::page_find_view_tests::cll_test_block_texts(&block, GentufaOrthography::Zbalermorna),
        vec!["[idiom]".to_owned()]
    );
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn UnlinkedCmavoBracketApp() -> Element {
    let rows = vec![vec![new!(CllCmavoListCell::Word {
        inlines: vec![CllInline::Text("[pino'o]".to_owned())],
        valsi_words: Vec::new(),
    })]];
    crate::page_find_view_tests::render_cll_test_block(
        &cmavo_list_of(rows),
        "",
        GentufaOrthography::Latin,
    )
}

#[test]
#[requires(true)]
#[ensures(true)]
fn an_unlinked_bracket_word_keeps_lojban_style_in_the_reader() {
    let mut dom = VirtualDom::new(UnlinkedCmavoBracketApp);
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("class=\"spa-cll-jbophrase\""), "{html}");
    assert!(html.contains("lang=\"jbo\""), "{html}");
    assert!(html.contains("pino&#39;o"), "{html}");
    assert!(!html.contains("spa-cll-link-dictionary"), "{html}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_marks_a_bracketed_cmavo_word_outside_the_brackets() {
    let mut dom = VirtualDom::new(CmavoBracketFindApp);
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    let open_at = html.find("[</mark>").unwrap_or_else(|| panic!("{html}"));
    let anchor_at = html
        .find("spa-cll-link-dictionary")
        .unwrap_or_else(|| panic!("{html}"));
    assert!(open_at < anchor_at, "{html}");
    let anchor_end = html[anchor_at..]
        .find("</a>")
        .unwrap_or_else(|| panic!("{html}"));
    let anchor_html = &html[anchor_at..anchor_at + anchor_end];
    assert!(anchor_html.contains("jundi</mark>"), "{anchor_html}");
    assert!(!anchor_html.contains("[</mark>"), "{anchor_html}");
    let after_anchor = &html[anchor_at + anchor_end..];
    assert!(
        after_anchor.contains(']'),
        "the closing bracket follows the link: {after_anchor}"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn dictionary_tooltip_renders_the_missing_morphology_notice() {
    let card = dictionary_tooltip_for_word("", "fa'onai").expect("fallback tooltip");
    for orthography in [
        GentufaOrthography::Latin,
        GentufaOrthography::Cyrillic,
        GentufaOrthography::Zbalermorna,
    ] {
        let converted = display_lojban_text(orthography, "fa'onai").into_owned();
        let mut dom = VirtualDom::new(|| {
            let card = consume_context::<DictionaryTooltipCard>();
            let orthography = consume_context::<GentufaOrthography>();
            render_dictionary_tooltip_card(
                &card,
                TooltipHeadwordTrigger::for_link("", &card.href, &card),
                "",
                orthography,
                "rich-dictionary-tooltip",
            )
        })
        .with_root_context(card.clone())
        .with_root_context(orthography);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(html.contains(jbotci_search::vlacku::INVALID_LOJBAN_WORD_CARD_MESSAGE));
        assert!(html.contains("fa&#39;onai"), "{orthography:?}: {html}");
        if orthography != GentufaOrthography::Latin {
            assert_ne!(converted, "fa'onai", "{orthography:?}");
            assert!(!html.contains(&converted), "{orthography:?}: {html}");
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn page_find_collects_gentufa_outputs_and_excludes_edge_labels() {
    let success = gentufa_outputs_success();
    let tree_result = GentufaWebResult::Success(success.clone());
    let tree_texts = page_find_view_tests::page_find_view_leaf_texts(move || {
        page_find_view_tests::gentufa_test_view(
            &tree_result,
            "",
            page_find_view_tests::gentufa_test_values(
                GentufaWebViewMode::Tree,
                GentufaTextOutput::Groups,
                true,
                true,
            ),
        )
    });
    assert!(tree_texts.contains(&"bracket visible".to_owned()));
    assert!(tree_texts.contains(&"tree category".to_owned()));
    assert!(tree_texts.contains(&"tree token".to_owned()));
    assert!(!tree_texts.contains(&"edgeonly".to_owned()));
    assert!(!tree_texts.contains(&"edge-only-kind".to_owned()));
    assert!(!tree_texts.contains(&"ipa-visible".to_owned()));

    let block_result = GentufaWebResult::Success(success.clone());
    let block_texts = page_find_view_tests::page_find_view_leaf_texts(move || {
        page_find_view_tests::gentufa_test_view(
            &block_result,
            "",
            page_find_view_tests::gentufa_test_values(
                GentufaWebViewMode::Blocks,
                GentufaTextOutput::Groups,
                true,
                true,
            ),
        )
    });
    assert!(block_texts.contains(&"block label".to_owned()));
    assert!(block_texts.contains(&"block gloss".to_owned()));

    let ipa_result = GentufaWebResult::Success(success.clone());
    let ipa_texts = page_find_view_tests::page_find_view_leaf_texts(move || {
        page_find_view_tests::gentufa_test_view(
            &ipa_result,
            "",
            page_find_view_tests::gentufa_test_values(
                GentufaWebViewMode::Blocks,
                GentufaTextOutput::Ipa,
                true,
                true,
            ),
        )
    });
    assert!(ipa_texts.contains(&"ipa-visible".to_owned()));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn async_activity_tracks_overlapping_tasks_by_id() {
    let mut activity = AsyncActivityState::default();

    let gentufa_id = activity.begin(AsyncTaskKind::Gentufa);
    let cukta_id = activity.begin(AsyncTaskKind::Cukta);

    assert_ne!(gentufa_id, cukta_id);
    assert!(activity.is_active());
    assert!(activity.has_kind(AsyncTaskKind::Gentufa));
    assert!(activity.has_kind(AsyncTaskKind::Cukta));

    assert!(activity.finish(gentufa_id));
    assert!(activity.is_active());
    assert!(!activity.has_kind(AsyncTaskKind::Gentufa));
    assert!(activity.has_kind(AsyncTaskKind::Cukta));

    assert!(activity.finish(cukta_id));
    assert!(!activity.is_active());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn async_activity_finish_is_idempotent_for_cleanup_paths() {
    let mut activity = AsyncActivityState::default();
    let task_id = activity.begin(AsyncTaskKind::Export);

    assert!(activity.finish(task_id));
    assert!(!activity.finish(task_id));
    assert!(!activity.finish(task_id + 1));
    assert!(!activity.is_active());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn embedding_settings_parse_native_progress_payload() {
    let json = serde_json::json!({
        "selectedModelKey": F2LLM_NATIVE_330M_MODEL_KEY,
        "effectiveModelKey": F2LLM_NATIVE_330M_MODEL_KEY,
        "status": "preparing",
        "detail": "Indexing dictionary.",
        "progress": {
            "kind": "index",
            "label": "Indexing dictionary",
            "loaded": 3,
            "total": 10,
            "percent": 30
        }
    });

    let state = embedding_settings_from_json(
        &json.to_string(),
        "fallback",
        preferred_embedding_model_key().as_str(),
    );

    assert_eq!(state.progress_kind.as_deref(), Some("index"));
    assert_eq!(state.progress_loaded, Some(3));
    assert_eq!(state.progress_total, Some(10));
    assert_eq!(state.progress_percent, Some(30));
    assert_eq!(
        embedding_progress_display_label(&state),
        "Indexing dictionary 3/10 rows (30%)"
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
fn embedding_run_owner_accepts_one_phase_and_rejects_stale_replies() {
    let mut state = EmbeddingSettingsState::default();
    let refresh =
        begin_embedding_run(&mut state, EmbeddingSettingsPhase::Refresh).expect("refresh starts");
    assert_eq!(refresh.generation, 1);
    assert_eq!(state.phase, EmbeddingSettingsPhase::Refresh);
    assert!(!state.is_busy());

    state.remove_confirmation_open = true;
    let manual = begin_embedding_run(&mut state, EmbeddingSettingsPhase::ManualSetup)
        .expect("a user action replaces refresh");
    assert_eq!(manual.generation, 2);
    assert!(state.is_busy());
    assert!(!state.remove_confirmation_open);
    let busy = state.clone();
    assert!(begin_embedding_run(&mut state, EmbeddingSettingsPhase::Remove).is_none());
    assert_eq!(state, busy);

    let json = embedding_owner_status_json(
        "ready",
        "setup finished",
        "verified-current",
        "verified-current",
        true,
    );
    assert!(!accept_embedding_final(&mut state, refresh, &json, None));
    assert_eq!(state, busy);

    let mut progress = state.clone();
    let late = embedding_owner_status_json("ready", "late poll", "absent", "absent", false);
    assert!(accept_embedding_progress(&mut progress, manual, &late));
    assert_eq!(progress.phase, EmbeddingSettingsPhase::ManualSetup);
    assert_eq!(progress.generation, manual.generation);
    assert_eq!(progress.detail, busy.detail);
    assert_eq!(progress.selected_model_key, busy.selected_model_key);
    assert_eq!(progress.status, busy.status);
    assert_eq!(progress.corpora, busy.corpora);
    assert!(!accept_embedding_progress(&mut progress, refresh, &late));

    assert!(accept_embedding_final(&mut state, manual, &json, None));
    assert_eq!(state.phase, EmbeddingSettingsPhase::Idle);
    assert_eq!(state.generation, manual.generation);
    assert_eq!(state.detail, "setup finished");
    assert_eq!(state.status, "ready");
    assert!(!state.is_busy());

    let mut failed = EmbeddingSettingsState {
        model_files: Some(ModelFileState::Unavailable),
        last_setup_model_files: Some(ModelFileState::Unavailable),
        generation: 3,
        phase: EmbeddingSettingsPhase::ManualSetup,
        corpora: state.corpora.clone(),
        ..EmbeddingSettingsState::default()
    };
    let failed_token = new!(EmbeddingRunToken {
        generation: 3,
        phase: EmbeddingSettingsPhase::ManualSetup,
    });
    assert!(accept_embedding_error(
        &mut failed,
        failed_token,
        "error",
        "offline".to_owned(),
    ));
    assert!(failed.corpora.is_empty());
    assert_eq!(failed.model_files, None);
    assert_eq!(failed.last_setup_model_files, None);
    assert_eq!(failed.status, "error");
    assert_eq!(failed.detail, "offline");
    assert_eq!(failed.phase, EmbeddingSettingsPhase::Idle);
    assert_eq!(failed.generation, 3);
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
fn embedding_status_json_does_not_save_the_webgpu_fallback() {
    let key = F2LLM_NATIVE_330M_MODEL_KEY;
    native_storage_set(EMBEDDING_MODEL_STORAGE_KEY, key).expect("store the selected model");
    let json = embedding_owner_status_json("ready", "kept", "verified-current", "stale", false);
    let state = embedding_settings_from_json(&json, "fallback", key);
    assert_eq!(state.selected_model_key, key);
    assert_eq!(state.effective_model_key, key);
    assert_eq!(state.generation, 0);
    assert_eq!(state.phase, EmbeddingSettingsPhase::Idle);
    assert_eq!(
        native_storage_get(EMBEDDING_MODEL_STORAGE_KEY).as_deref(),
        Some(key)
    );

    let mut owned = EmbeddingSettingsState {
        generation: 4,
        phase: EmbeddingSettingsPhase::Refresh,
        ..state
    };
    let token = new!(EmbeddingRunToken {
        generation: 4,
        phase: EmbeddingSettingsPhase::Refresh,
    });
    assert!(accept_embedding_final(&mut owned, token, &json, None));
    assert_eq!(owned.selected_model_key, key);
    assert_eq!(owned.effective_model_key, key);
    assert_eq!(owned.phase, EmbeddingSettingsPhase::Idle);
    assert_eq!(owned.generation, 4);
    assert_eq!(
        native_storage_get(EMBEDDING_MODEL_STORAGE_KEY).as_deref(),
        Some(key)
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
fn removal_shows_the_model_the_worker_kept() {
    let selected = F2LLM_NATIVE_330M_MODEL_KEY;
    let active = F2LLM_NATIVE_80M_MODEL_KEY;
    native_storage_set(EMBEDDING_MODEL_STORAGE_KEY, selected).expect("store the selected model");
    let mut state = EmbeddingSettingsState {
        generation: 2,
        phase: EmbeddingSettingsPhase::Remove,
        selected_model_key: selected.to_owned(),
        selected_model_label: embedding_model_label(selected).to_owned(),
        effective_model_key: selected.to_owned(),
        status: "ready".to_owned(),
        detail: "initial status".to_owned(),
        webgpu_available: Some(true),
        ..EmbeddingSettingsState::default()
    };
    let token = new!(EmbeddingRunToken {
        generation: 2,
        phase: EmbeddingSettingsPhase::Remove,
    });
    let json = serde_json::json!({
        "selectedModelKey": selected,
        "effectiveModelKey": active,
        "webGpuAvailable": true,
        "status": "ready",
        "detail": "small model",
        "corpora": {
            "vlacku-en": "verified-current",
            "cukta-cll": "verified-current",
        },
    })
    .to_string();
    assert!(accept_embedding_final(&mut state, token, &json, None));
    assert_eq!(state.selected_model_key, active);
    assert_eq!(state.selected_model_label, embedding_model_label(active));
    assert_eq!(state.effective_model_key, active);
    assert_eq!(state.status, "ready");
    assert_eq!(state.detail, "small model");
    assert_eq!(state.webgpu_available, Some(true));
    assert_eq!(state.phase, EmbeddingSettingsPhase::Idle);
    assert!(!state.remove_confirmation_open);
    assert_eq!(
        state.corpora[EMBEDDING_CORPUS_VLACKU],
        EmbeddingCorpusState::VerifiedCurrent
    );
    assert_eq!(
        native_storage_get(EMBEDDING_MODEL_STORAGE_KEY).as_deref(),
        Some(active)
    );
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn embedding_owner_status_json(
    status: &str,
    detail: &str,
    dictionary: &str,
    cll: &str,
    webgpu_available: bool,
) -> String {
    let key = F2LLM_NATIVE_330M_MODEL_KEY;
    serde_json::json!({
        "selectedModelKey": key,
        "effectiveModelKey": key,
        "webGpuAvailable": webgpu_available,
        "status": status,
        "detail": detail,
        "corpora": {
            "vlacku-en": dictionary,
            "cukta-cll": cll,
        },
    })
    .to_string()
}

#[test]
#[requires(true)]
#[ensures(true)]
fn native_embedding_model_options_cover_f2llm_size_family() {
    let keys = NATIVE_EMBEDDING_MODEL_OPTIONS
        .iter()
        .map(|option| option.key)
        .collect::<Vec<_>>();
    assert_eq!(
        keys,
        vec![
            F2LLM_NATIVE_80M_MODEL_KEY,
            F2LLM_NATIVE_160M_MODEL_KEY,
            F2LLM_NATIVE_330M_MODEL_KEY,
            F2LLM_NATIVE_0_6B_MODEL_KEY,
        ]
    );
}

#[test]
#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
fn browser_embedding_catalog_serializes_runtime_specs() {
    let catalog: serde_json::Value =
        serde_json::from_str(&browser_embedding_model_catalog_json()).unwrap();
    assert_eq!(catalog["defaultMobileModelKey"], F2LLM_80M_MODEL_KEY);
    assert_eq!(catalog["defaultDesktopModelKey"], F2LLM_330M_MODEL_KEY);
    assert_eq!(catalog["wasmFallbackModelKey"], F2LLM_80M_MODEL_KEY);
    let models = catalog["models"].as_object().unwrap();
    assert_eq!(models.len(), 4);
    let default_model = &models[F2LLM_330M_MODEL_KEY];
    assert_eq!(
        default_model["customRuntime"]["artifactBaseUrl"],
        "https://assets.jbotci.app/models/f2llm-v2-330m-webgpu/v1"
    );
    assert_eq!(default_model["dimensions"], 896);
    assert!(default_model["wasmRuntime"].is_null());
    let fallback_model = &models[F2LLM_80M_MODEL_KEY];
    assert_eq!(
        fallback_model["wasmRuntime"]["onnxUrl"],
        "https://assets.jbotci.app/models/f2llm-v2-80m-onnx-q4/v1/model_q4.onnx"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn browser_embedding_js_default_model_keys_match_rust_catalog() {
    assert!(EMBEDDINGS_JS.contains(&format!(
        r#"const DEFAULT_MOBILE_MODEL_KEY = "{F2LLM_80M_MODEL_KEY}""#
    )));
    assert!(EMBEDDINGS_JS.contains(&format!(
        r#"const DEFAULT_DESKTOP_MODEL_KEY = "{F2LLM_330M_MODEL_KEY}""#
    )));
    assert!(EMBEDDINGS_JS.contains("if (configuredCatalog === null)"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn embedding_corpus_identity_is_compact_and_complete() {
    let corpus = serde_json::json!({
        "inputHash": "aggregate",
        "inputFormatVersion": "format-v1",
        "dictionaryHash": "dictionary",
        "cllHash": "cll",
        "dictionary": [{ "input": "one" }, { "input": "two" }],
        "cll": [{ "input": "three" }],
    });

    let identity_json = embedding_corpus_identity_json(&corpus.to_string()).unwrap();
    let identity: serde_json::Value = serde_json::from_str(&identity_json).unwrap();

    assert_eq!(identity["inputHash"], "aggregate");
    assert_eq!(identity["inputFormatVersion"], "format-v1");
    assert_eq!(identity["corpora"]["vlacku-en"]["inputHash"], "dictionary");
    assert_eq!(identity["corpora"]["vlacku-en"]["rowCount"], 2);
    assert_eq!(identity["corpora"]["cukta-cll"]["inputHash"], "cll");
    assert_eq!(identity["corpora"]["cukta-cll"]["rowCount"], 1);
    assert!(identity.get("dictionary").is_none());
    assert!(identity.get("cll").is_none());
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
fn non_browser_ui_node_tests_pass() {
    let tests_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut test_paths = Vec::new();
    for entry in
        std::fs::read_dir(&tests_dir).expect("the UI Node tests directory must be readable")
    {
        let entry = entry.expect("a UI Node test directory entry must be readable");
        let file_type = entry
            .file_type()
            .expect("a UI Node test entry must have a file type");
        if !file_type.is_file() {
            continue;
        }
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .expect("a UI Node test file name must be Unicode");
        if name.ends_with(".test.mjs") && !name.ends_with(".browser.test.mjs") {
            test_paths.push(path);
        }
    }
    test_paths.sort();
    assert!(
        !test_paths.is_empty(),
        "the UI tests directory must contain at least one non-browser Node test"
    );

    let output = std::process::Command::new("node")
        .arg("--test")
        .args(&test_paths)
        .output()
        .expect("Node.js must run the UI regression tests");
    assert!(
        output.status.success(),
        "UI node tests failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    println!("{}", String::from_utf8_lossy(&output.stdout));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn semantic_search_surfaces_typed_worker_error_message() {
    let json = serde_json::json!({
        "hits": [],
        "message": "fallback",
        "error": {
            "code": "embedding-index-needs-update",
            "message": "old",
        },
    })
    .to_string();

    let (vlacku_hits, vlacku_message, vlacku_failed) =
        parse_vlacku_semantic_search_json(&json, false);
    let (cukta_hits, cukta_message, cukta_failed) = parse_cukta_semantic_search_json(&json, false);

    assert!(vlacku_failed && cukta_failed);
    assert!(vlacku_hits.is_empty());
    assert!(cukta_hits.is_empty());
    assert_eq!(
        vlacku_message.as_deref(),
        Some("Semantic search data is out of date. Open Settings and press Update.")
    );
    assert_eq!(cukta_message, vlacku_message);

    for message in ["No matches found.", SEMANTIC_SEARCH_SETUP_MESSAGE] {
        let empty = serde_json::json!({ "hits": [], "message": message }).to_string();
        assert!(!parse_cukta_semantic_search_json(&empty, false).2);
        assert!(!parse_vlacku_semantic_search_json(&empty, false).2);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn embedding_progress_display_formats_byte_progress() {
    let state = EmbeddingSettingsState {
        progress_kind: Some("download".to_owned()),
        progress_label: Some("Downloading model".to_owned()),
        progress_loaded: Some(1024),
        progress_total: Some(2048),
        progress_percent: Some(50),
        ..EmbeddingSettingsState::default()
    };

    assert_eq!(
        embedding_progress_display_label(&state),
        "Downloading model 1024 B / 2048 B (50%)"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn reference_hover_measurement_id_is_monotonic_and_saturating() {
    let state = ReferenceInteractionState::default();
    assert_eq!(next_reference_hover_measurement_id(&state), 1);
    let state = new!(ReferenceInteractionState {
        pointer_hovered: None,
        cards_open: ReferenceCardsOpen::Closed,
        overlay: None,
        measurement_id: 41,
    });
    assert_eq!(next_reference_hover_measurement_id(&state), 42);
    let state = new!(ReferenceInteractionState {
        pointer_hovered: None,
        cards_open: ReferenceCardsOpen::Closed,
        overlay: None,
        measurement_id: u64::MAX,
    });
    assert_eq!(next_reference_hover_measurement_id(&state), u64::MAX);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn reference_hover_keeps_overlay_during_same_target_async_measurement() {
    let hovered = HoveredReference {
        key: "edge-source:1:0".parse().expect("a valid key"),
    };
    let overlay = new!(ArrowOverlay {
        width: 100.0,
        height: 80.0,
        paths: vec!["M 1.00 2.00 L 3.00 4.00".to_owned()],
    });
    let state = new!(ReferenceInteractionState {
        pointer_hovered: Some(hovered.clone()),
        cards_open: ReferenceCardsOpen::Closed,
        overlay: Some(overlay.clone()),
        measurement_id: 7,
    });
    assert_eq!(
        reference_overlay_for_measurement_request(&state, &hovered, &None, true),
        Some(overlay.clone())
    );

    let other_hovered = HoveredReference {
        key: "edge-target:1:0".parse().expect("a valid key"),
    };
    assert_eq!(
        reference_overlay_for_measurement_request(&state, &other_hovered, &None, true),
        None
    );

    let measured_overlay = Some(new!(ArrowOverlay {
        width: 120.0,
        height: 90.0,
        paths: vec!["M 5.00 6.00 L 7.00 8.00".to_owned()],
    }));
    assert_eq!(
        reference_overlay_for_measurement_request(&state, &hovered, &measured_overlay, true),
        measured_overlay
    );
    assert_eq!(
        reference_overlay_for_measurement_request(&state, &hovered, &None, false),
        None
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn diagnostic_location_uses_one_indexed_line_column() {
    let source = "coi\nmi broda";
    let diagnostic = test_diagnostic(
        source,
        DiagnosticSeverity::Error,
        "syntax.unexpected-cmavo",
        "unexpected cmavo",
        4,
        6,
        "expected selbri",
    );

    let location =
        diagnostic_label_location(&IndexedSource::borrowed(source), diagnostic.primary_label());

    assert_eq!(location.line, 2);
    assert_eq!(location.column, 1);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn diagnostic_location_uses_character_offsets_for_unicode() {
    let source = "coi\nzo'é mi";
    let diagnostic = test_diagnostic(
        source,
        DiagnosticSeverity::Error,
        "morphology.invalid",
        "invalid morphology",
        7,
        8,
        "invalid character",
    );

    let location =
        diagnostic_label_location(&IndexedSource::borrowed(source), diagnostic.primary_label());

    assert_eq!(location.line, 2);
    assert_eq!(location.column, 4);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn overlay_sweep_preserves_unicode_carets_and_coverage_precedence() {
    let text = "a😀bc";
    let source = IndexedSource::borrowed(text);
    let warning = test_diagnostic(
        text,
        DiagnosticSeverity::Warning,
        "warning",
        "warning",
        0,
        3,
        "L",
    );
    let error = test_diagnostic(text, DiagnosticSeverity::Error, "error", "error", 1, 2, "L");
    let caret = test_diagnostic(text, DiagnosticSeverity::Error, "caret", "caret", 2, 2, "L");
    let eof = test_diagnostic(text, DiagnosticSeverity::Error, "eof", "eof", 4, 4, "L");
    let diagnostics = [warning, error, caret, eof];
    let fragments = diagnostic_overlay_fragments(&source, &diagnostics, None);
    let observed = fragments
        .iter()
        .map(|fragment| {
            (
                fragment.text.as_str(),
                fragment.source_start.0,
                fragment.diagnostic_index,
                css_class_contains(&fragment.class_name, "gentufa-diagnostic-overlay-caret"),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        observed,
        [
            ("a", 0, Some(0), false),
            ("😀", 1, Some(1), false),
            ("", 3, Some(2), true),
            ("b", 3, Some(0), false),
            ("c", 4, None, false),
            ("", 5, Some(3), true),
        ],
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn diagnostic_pane_title_counts_errors_and_warning_like_diagnostics() {
    let source = "coi";
    let diagnostics = vec![
        test_diagnostic(
            source,
            DiagnosticSeverity::Error,
            "syntax.unexpected-cmavo",
            "unexpected cmavo",
            0,
            1,
            "expected text",
        ),
        test_diagnostic(
            source,
            DiagnosticSeverity::Warning,
            "syntax.warning.experimental",
            "experimental syntax",
            1,
            2,
            "experimental",
        ),
        test_diagnostic(
            source,
            DiagnosticSeverity::Advice,
            "syntax.advice",
            "syntax advice",
            2,
            3,
            "advice",
        ),
    ];

    let title = diagnostic_pane_title(diagnostic_counts(&diagnostics, None));

    assert_eq!(title, "Diagnostics: 1 error, 2 warnings");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn recovered_two_error_result_drives_blocks_cards_tooltips_and_overlay_spans() {
    let source = "mi ku i do ku i mi klama";
    let request = GentufaWebRequest {
        text: source.to_owned(),
        options: GentufaWebOptions::default(),
    };
    let GentufaWebResult::Success(success) = jbotci_web_core::parse_gentufa_indexed_for_web(
        &jbotci_source::IndexedSource::borrowed(&request.text),
        &request.options,
    ) else {
        panic!("syntax recovery must produce a success-shaped web result");
    };
    let mut error_blocks = success
        .blocks_layout
        .blocks
        .iter()
        .filter(|block| block.role == GentufaBlockRole::Error)
        .collect::<Vec<_>>();
    error_blocks.sort_by_key(|block| block.span.map(|span| span.byte_start));

    assert_eq!(error_blocks.len(), 2, "{error_blocks:#?}");
    assert_eq!(success.diagnostics.len(), 2, "{:#?}", success.diagnostics);
    assert_eq!(
        diagnostic_pane_title(diagnostic_counts(&success.diagnostics, None)),
        "Diagnostics: 2 errors, 0 warnings"
    );
    let card_classes = success
        .diagnostics
        .iter()
        .map(diagnostic_card_class)
        .collect::<Vec<_>>();
    assert_eq!(card_classes.len(), 2);
    assert!(
        card_classes
            .iter()
            .all(|class| css_class_contains(class, "is-error"))
    );

    let overlay =
        diagnostic_overlay_fragments(&IndexedSource::borrowed(source), &success.diagnostics, None);
    for block in error_blocks {
        let error_index = block.error_index.expect("error block diagnostic index");
        let diagnostic = success
            .diagnostics
            .get(error_index)
            .expect("error block resolves against diagnostics");
        let block_span = block.span.expect("error block source span");
        let diagnostic_span = &diagnostic.primary_label().span;
        assert_eq!(
            (block_span.byte_start, block_span.byte_end),
            (diagnostic_span.byte_start, diagnostic_span.byte_end)
        );
        assert_eq!(
            block_native_title(block, &success.diagnostics, GentufaOrthography::Latin),
            diagnostic.message
        );
        assert!(css_class_contains(&block_class(block), "block-error"));
        let overlay_text = overlay
            .iter()
            .filter(|fragment| fragment.diagnostic_index == Some(error_index))
            .map(|fragment| fragment.text.as_str())
            .collect::<String>();
        assert_eq!(
            overlay_text,
            &source[diagnostic_span.byte_start..diagnostic_span.byte_end]
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn recovered_error_blocks_have_light_and_dark_theme_styles() {
    let css = include_str!("../assets/main.css");
    let error_rule = css_rule(css, ".parse-page .block-error");

    assert!(error_rule.contains(".theme-night .parse-page .block.block-error"));
    assert!(error_rule.contains(".theme-auto .parse-page .block.block-error"));
    assert!(error_rule.contains("var(--blocks-error-emphasis-bg)"));
    assert!(error_rule.contains("var(--blocks-error-emphasis-border)"));
    assert!(error_rule.contains("var(--blocks-error-emphasis-text)"));
    assert_eq!(
        css.matches("--blocks-error-emphasis-bg: #d92d20;").count(),
        1
    );
    assert_eq!(
        css.matches("--blocks-error-emphasis-border: #fff;").count(),
        1
    );
    assert_eq!(
        css.matches("--blocks-error-emphasis-text: #fff;").count(),
        1
    );
    assert_eq!(css.matches("--blocks-error-bg:").count(), 3);
    assert_eq!(css.matches("--blocks-error-border:").count(), 3);
    assert_eq!(css.matches("--blocks-error-text:").count(), 3);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn stale_gentufa_input_disables_decorations() {
    let source = "coi";
    let diagnostic = test_diagnostic(
        source,
        DiagnosticSeverity::Error,
        "syntax.unexpected-cmavo",
        "unexpected cmavo",
        0,
        1,
        "expected text",
    );
    let indexed = IndexedSource::borrowed(source);
    let result = GentufaWebResult::Error(GentufaError {
        phase: None,
        message: "unexpected cmavo".to_owned(),
        diagnostics: vec![diagnostic],
    });

    assert_eq!(
        current_gentufa_input_diagnostics(source, &result, Some(&indexed)).len(),
        1
    );
    assert!(current_gentufa_input_diagnostics("coi mi", &result, Some(&indexed)).is_empty());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn primary_overlay_target_does_not_activate_context_span() {
    let source = "mi broda";
    let diagnostic = test_diagnostic(
        source,
        DiagnosticSeverity::Error,
        "syntax.unexpected-cmavo",
        "unexpected cmavo",
        3,
        8,
        "expected selbri",
    );
    let context_span = jbotci_source::IndexedSource::borrowed(source)
        .span_from_scalars(
            None,
            jbotci_source::ScalarOffset(0),
            jbotci_source::ScalarOffset(2),
        )
        .expect("test context span is valid");
    let mut labels = diagnostic.labels.clone();
    labels.push(DiagnosticLabel::new(
        context_span,
        "while parsing sumti".to_owned(),
        false,
    ));
    let diagnostic = diagnostic.with_data(data! { labels: labels });
    let diagnostics = vec![diagnostic];

    let fragments = diagnostic_overlay_fragments(
        &IndexedSource::borrowed(source),
        &diagnostics,
        Some(ActiveDiagnosticTarget::Primary {
            diagnostic_index: 0,
        }),
    );
    let context_prefix = fragments
        .iter()
        .find(|fragment| fragment.text == "mi ")
        .expect("context prefix should still be present as plain text");
    let primary = fragments
        .iter()
        .find(|fragment| fragment.text == "broda")
        .expect("primary span should be present");

    assert!(!has_css_class(
        &context_prefix.class_name,
        "is-active-context"
    ));
    assert!(!has_css_class(
        &context_prefix.class_name,
        "is-active-context-start"
    ));
    assert!(has_css_class(&primary.class_name, "is-active-primary"));
    assert!(!has_css_class(
        &primary.class_name,
        "is-active-context-token"
    ));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn active_overlay_context_prefix_extends_to_primary_span() {
    let source = "mi broda";
    let diagnostic = test_diagnostic(
        source,
        DiagnosticSeverity::Error,
        "syntax.unexpected-cmavo",
        "unexpected cmavo",
        3,
        8,
        "expected selbri",
    );
    let context_span = jbotci_source::IndexedSource::borrowed(source)
        .span_from_scalars(
            None,
            jbotci_source::ScalarOffset(0),
            jbotci_source::ScalarOffset(2),
        )
        .expect("test context span is valid");
    let mut labels = diagnostic.labels.clone();
    labels.push(DiagnosticLabel::new(
        context_span,
        "while parsing sumti".to_owned(),
        false,
    ));
    let diagnostic = diagnostic.with_data(data! { labels: labels });
    let diagnostics = vec![diagnostic];

    let fragments = diagnostic_overlay_fragments(
        &IndexedSource::borrowed(source),
        &diagnostics,
        Some(ActiveDiagnosticTarget::Context {
            diagnostic_index: 0,
            label_index: 1,
        }),
    );
    let context_prefix = fragments
        .iter()
        .find(|fragment| fragment.text == "mi ")
        .expect("context prefix should include text up to the primary span");
    let primary = fragments
        .iter()
        .find(|fragment| fragment.text == "broda")
        .expect("primary span should be a separate fragment");

    assert!(has_css_class(
        &context_prefix.class_name,
        "is-active-context"
    ));
    assert!(has_css_class(
        &context_prefix.class_name,
        "is-active-context-start"
    ));
    assert!(!has_css_class(
        &context_prefix.class_name,
        "is-active-context-end"
    ));
    assert!(!has_css_class(
        &context_prefix.class_name,
        "is-active-primary"
    ));
    assert!(has_css_class(&primary.class_name, "is-active-primary"));
    assert!(has_css_class(
        &primary.class_name,
        "is-active-context-token"
    ));
    assert!(!has_css_class(
        &primary.class_name,
        "is-active-context-start"
    ));
    assert!(has_css_class(&primary.class_name, "is-active-context-end"));
    assert!(!has_css_class(&primary.class_name, "is-active-context"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn selected_overlay_context_does_not_activate_outer_context_span() {
    let source = "mi do broda";
    let diagnostic = test_diagnostic(
        source,
        DiagnosticSeverity::Error,
        "syntax.unexpected-cmavo",
        "unexpected cmavo",
        6,
        11,
        "expected selbri",
    );
    let inner_context_span = jbotci_source::IndexedSource::borrowed(source)
        .span_from_scalars(
            None,
            jbotci_source::ScalarOffset(3),
            jbotci_source::ScalarOffset(5),
        )
        .expect("test inner context span is valid");
    let outer_context_span = jbotci_source::IndexedSource::borrowed(source)
        .span_from_scalars(
            None,
            jbotci_source::ScalarOffset(0),
            jbotci_source::ScalarOffset(5),
        )
        .expect("test outer context span is valid");
    let mut labels = diagnostic.labels.clone();
    labels.push(DiagnosticLabel::new(
        inner_context_span,
        "while parsing term".to_owned(),
        false,
    ));
    labels.push(DiagnosticLabel::new(
        outer_context_span,
        "while parsing bridi".to_owned(),
        false,
    ));
    let diagnostic = diagnostic.with_data(data! { labels: labels });
    let diagnostics = vec![diagnostic];

    let fragments = diagnostic_overlay_fragments(
        &IndexedSource::borrowed(source),
        &diagnostics,
        Some(ActiveDiagnosticTarget::Context {
            diagnostic_index: 0,
            label_index: 1,
        }),
    );
    let outer_only_prefix = fragments
        .iter()
        .find(|fragment| fragment.text == "mi ")
        .expect("outer-only context prefix should be present");
    let selected_context_prefix = fragments
        .iter()
        .find(|fragment| fragment.text == "do ")
        .expect("selected context prefix should be present");
    let primary = fragments
        .iter()
        .find(|fragment| fragment.text == "broda")
        .expect("primary span should be present");

    assert!(!has_css_class(
        &outer_only_prefix.class_name,
        "is-active-context"
    ));
    assert!(has_css_class(
        &selected_context_prefix.class_name,
        "is-active-context"
    ));
    assert!(has_css_class(
        &selected_context_prefix.class_name,
        "is-active-context-start"
    ));
    assert!(has_css_class(&primary.class_name, "is-active-primary"));
    assert!(has_css_class(
        &primary.class_name,
        "is-active-context-token"
    ));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn diagnostic_overlay_source_offsets_are_utf16_offsets() {
    let source = "a 😀 broda";
    let diagnostic = test_diagnostic(
        source,
        DiagnosticSeverity::Error,
        "syntax.unexpected-cmavo",
        "unexpected cmavo",
        4,
        9,
        "expected selbri",
    );
    let context_span = jbotci_source::IndexedSource::borrowed(source)
        .span_from_scalars(
            None,
            jbotci_source::ScalarOffset(0),
            jbotci_source::ScalarOffset(1),
        )
        .expect("test context span is valid");
    let mut labels = diagnostic.labels.clone();
    labels.push(DiagnosticLabel::new(
        context_span,
        "while parsing sumti".to_owned(),
        false,
    ));
    let diagnostic = diagnostic.with_data(data! { labels: labels });
    let diagnostics = vec![diagnostic];

    let fragments = diagnostic_overlay_fragments(
        &IndexedSource::borrowed(source),
        &diagnostics,
        Some(ActiveDiagnosticTarget::Context {
            diagnostic_index: 0,
            label_index: 1,
        }),
    );
    let primary = fragments
        .iter()
        .find(|fragment| fragment.text == "broda")
        .expect("primary span should be present");

    assert_eq!(primary.source_start.0, "a 😀 ".encode_utf16().count());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn styled_diagnostic_notes_include_detailed_needs_one_of() {
    let source = "coi";
    let diagnostic = test_diagnostic(
        source,
        DiagnosticSeverity::Error,
        "syntax.unexpected-cmavo",
        "unexpected cmavo",
        0,
        1,
        "expected text",
    )
    .with_styled_notes(vec![DiagnosticStyledNote::new(
        jbotci_diagnostics::DiagnosticNoteMode::Detailed,
        vec![
            DiagnosticTextSegment::new(DiagnosticTextRole::Keyword, "needs one of".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, ":\n".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, "- ".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Construct, "selbri".to_owned()),
        ],
    )]);

    let notes = diagnostic_styled_notes_for_web(&diagnostic);
    let note_text = notes[0]
        .segments
        .iter()
        .fold(String::new(), |mut text, segment| {
            text.push_str(&segment.text);
            text
        });

    assert_eq!(notes.len(), 1);
    assert!(note_text.contains("needs one of:"));
    assert!(note_text.contains("selbri"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn web_diagnostics_hide_redundant_expected_summary_notes() {
    let source = "coi";
    let diagnostic = test_diagnostic(
        source,
        DiagnosticSeverity::Error,
        "syntax.unexpected-cmavo",
        "unexpected cmavo",
        0,
        1,
        "expected text",
    )
    .with_data(data! {
        notes: vec![
            "expected one of: BRIVLA, SE".to_owned(),
            "another note".to_owned(),
        ],
    })
    .with_styled_notes(vec![
        DiagnosticStyledNote::new(
            jbotci_diagnostics::DiagnosticNoteMode::Summary,
            vec![
                DiagnosticTextSegment::new(
                    DiagnosticTextRole::Keyword,
                    "expected one of".to_owned(),
                ),
                DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, ": ".to_owned()),
                DiagnosticTextSegment::new(DiagnosticTextRole::Selmaho, "SE".to_owned()),
            ],
        ),
        DiagnosticStyledNote::new(
            jbotci_diagnostics::DiagnosticNoteMode::Detailed,
            vec![
                DiagnosticTextSegment::new(DiagnosticTextRole::Keyword, "needs one of".to_owned()),
                DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, ":\n".to_owned()),
                DiagnosticTextSegment::new(DiagnosticTextRole::Construct, "sumti".to_owned()),
            ],
        ),
    ]);

    let plain_notes = diagnostic_plain_note_segments_for_web(&diagnostic);
    let styled_notes = diagnostic_styled_notes_for_web(&diagnostic);

    assert_eq!(plain_notes.len(), 1);
    assert_eq!(
        plain_notes[0]
            .iter()
            .map(|part| part.text.as_str())
            .collect::<String>(),
        "another note"
    );
    assert_eq!(styled_notes.len(), 1);
    assert_eq!(
        diagnostic_styled_note_text(styled_notes[0]),
        "needs one of:\nsumti"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn diagnostic_model_segments_style_expectation_terms() {
    let segments = jbotci_diagnostics::diagnostic_text_segments(
        "expected forethought selbri connection, linked arguments, FIhO modal, VUhU operator, statement, SE, LERFU, fe'e",
    );
    let parts = diagnostic_text_segment_render_parts(&segments);

    assert!(
        parts
            .iter()
            .any(|part| { part.role == DiagnosticTextRole::Keyword && part.text == "expected" })
    );
    assert!(parts.iter().any(|part| {
        part.role == DiagnosticTextRole::Construct && part.text == "forethought selbri connection"
    }));
    assert!(parts.iter().any(|part| {
        part.role == DiagnosticTextRole::Construct && part.text == "linked arguments"
    }));
    assert!(
        parts.iter().any(|part| {
            part.role == DiagnosticTextRole::Construct && part.text == "FIhO modal"
        })
    );
    assert!(parts.iter().any(|part| {
        part.role == DiagnosticTextRole::Construct && part.text == "VUhU operator"
    }));
    assert!(
        parts
            .iter()
            .any(|part| { part.role == DiagnosticTextRole::Construct && part.text == "statement" })
    );
    assert!(
        parts
            .iter()
            .any(|part| { part.role == DiagnosticTextRole::Selmaho && part.text == "SE" })
    );
    assert!(
        parts
            .iter()
            .any(|part| { part.role == DiagnosticTextRole::WordCategory && part.text == "LERFU" })
    );
    assert!(
        parts
            .iter()
            .any(|part| { part.role == DiagnosticTextRole::SpecificWord && part.text == "fe'e" })
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn selected_orthography_renders_visible_lojban_text_only() {
    assert_eq!(
        display_lojban_text(GentufaOrthography::Cyrillic, "mi klama le zarci"),
        "ми клама ле зарши"
    );
    assert_eq!(
        display_lojban_text(GentufaOrthography::Cyrillic, "coi"),
        "шой"
    );
    assert_eq!(
        display_lojban_text(GentufaOrthography::Zbalermorna, "coi"),
        "\u{ed86}\u{eda8}"
    );
    assert_eq!(
        display_lojban_text(GentufaOrthography::Cyrillic, "hello!"),
        "hello!"
    );
    assert_eq!(
        display_lojban_text_if(GentufaOrthography::Cyrillic, "mi klama", false),
        "mi klama"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn fragment_display_surfaces_typed_failure_visibly() {
    let rendered = display_lujvo_fragment(
        GentufaOrthography::Cyrillic,
        "not-a-rafsi",
        LujvoFragmentKind::Rafsi,
    );

    assert!(rendered.starts_with("⟨invalid rafsi:"));
    assert!(rendered.contains("not-a-rafsi"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn dictionary_tooltip_position_keeps_normal_above_host_placement() {
    let position = platform::place_tooltip(
        platform::Rect {
            left: 240.0,
            top: 300.0,
            width: 20.0,
            height: 20.0,
        },
        platform::Size {
            width: 160.0,
            height: 120.0,
        },
        platform::Viewport {
            top: 40.0,
            width: 640.0,
            height: 480.0,
        },
        DICTIONARY_TOOLTIP_VIEWPORT_MARGIN_PX,
        DICTIONARY_TOOLTIP_HOST_GAP_PX,
        platform::TooltipVerticalPreference::Above,
    );

    assert_eq!(position.top, 172.0);
    assert_eq!(position.left, 170.0);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn dictionary_tooltip_position_prefers_below_and_falls_back_above() {
    let host = platform::Rect {
        left: 240.0,
        top: 300.0,
        width: 20.0,
        height: 20.0,
    };
    let tooltip = platform::Size {
        width: 160.0,
        height: 120.0,
    };
    let viewport = platform::Viewport {
        top: 40.0,
        width: 640.0,
        height: 480.0,
    };
    let below = platform::place_tooltip(
        host,
        tooltip,
        viewport,
        DICTIONARY_TOOLTIP_VIEWPORT_MARGIN_PX,
        DICTIONARY_TOOLTIP_HOST_GAP_PX,
        platform::TooltipVerticalPreference::Below,
    );
    assert_eq!(below.top, 328.0);
    assert_eq!(below.left, 170.0);

    let above = platform::place_tooltip(
        host,
        tooltip,
        platform::Viewport {
            height: 360.0,
            ..viewport
        },
        DICTIONARY_TOOLTIP_VIEWPORT_MARGIN_PX,
        DICTIONARY_TOOLTIP_HOST_GAP_PX,
        platform::TooltipVerticalPreference::Below,
    );
    assert_eq!(above.top, 172.0);
    assert_eq!(above.left, 170.0);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn dictionary_tooltip_position_clamps_oversized_stack_below_visible_top() {
    let position = platform::place_tooltip(
        platform::Rect {
            left: 240.0,
            top: 300.0,
            width: 20.0,
            height: 20.0,
        },
        platform::Size {
            width: 160.0,
            height: 460.0,
        },
        platform::Viewport {
            top: 56.0,
            width: 640.0,
            height: 480.0,
        },
        DICTIONARY_TOOLTIP_VIEWPORT_MARGIN_PX,
        DICTIONARY_TOOLTIP_HOST_GAP_PX,
        platform::TooltipVerticalPreference::Above,
    );

    // The stack fits on neither side. It keeps the side with more room, and
    // the visible top of the viewport holds it.
    assert_eq!(position.top, 56.0);
    assert_eq!(position.left, 170.0);
}

#[requires(!selector.is_empty())]
#[ensures(!ret.is_empty())]
fn css_rule<'a>(css: &'a str, selector: &str) -> &'a str {
    let selector_start = css.find(selector).expect("CSS selector");
    let rule_tail = &css[selector_start..];
    let rule_end = rule_tail.find('}').expect("CSS rule end");
    &rule_tail[..rule_end]
}

// The app loads the CLL book's own build of Crisa, so that the bare
// Zbalermorna vowel marks of CLL section 3.12 sit on its dotted circle. A pin
// move that changes the book's font must bring the new file along.
#[test]
#[requires(true)]
#[ensures(true)]
fn the_app_crisa_font_is_the_cll_books_build() {
    let app_font: &[u8] = include_bytes!("../assets/fonts/crisa-cll.otf");
    let book_font: &[u8] = include_bytes!("../../../vendor/cll/assets/fonts/crisa-cll.otf");
    assert!(
        app_font == book_font,
        "crisa-cll.otf differs from the pinned CLL book's file"
    );

    // The face that the font stacks name must load the book's build. The
    // expected URL comes from a separate asset of the same file, so it does
    // not depend on `CRISA` and holds no build hash. In a native test an
    // asset URL is the path of its source file, so the test can also read
    // the bytes that the face loads.
    let css = font_face_css();
    let face = css
        .split("@font-face")
        .find(|face| face.contains("font-family: \"Crisa\";"))
        .expect("the font stacks name the family \"Crisa\"");
    let src = face
        .split_once("src: url(\"")
        .and_then(|(_, rest)| rest.split_once("\")"))
        .map(|(url, _)| url)
        .expect("the Crisa face has a source URL");
    let book_asset = asset!("/assets/fonts/crisa-cll.otf").to_string();
    assert_eq!(src, book_asset, "the Crisa face loads another file");
    let loaded = std::fs::read(src).expect("a native asset URL is a readable path");
    assert!(
        loaded == book_font,
        "the Crisa face loads a file that differs from the pinned CLL book's file"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn css_font_stacks_cover_ui_controls_and_lojban_fallbacks() {
    let css = include_str!("../assets/main.css");
    let root_rule = css_rule(css, ":root");
    assert!(
        root_rule.contains(
            "--ui-font: \"Noto Sans\", \"STIX Two Math\", \"Crisa\", Verdana, sans-serif;"
        )
    );
    assert!(root_rule.contains(
        "--lojban-font: \"Crisa\", \"Noto Sans\", \"STIX Two Math\", Verdana, sans-serif;"
    ));
    assert!(root_rule.contains(
        "--math-font: \"STIX Two Math\", \"Noto Sans Hebrew\", \"STIX Two Text\", \"Noto Sans\", \"Crisa\", math, serif;"
    ));
    assert!(root_rule.contains(
        "--diagnostic-code-font: \"STIX Two Text\", \"STIX Two Math\", \"Noto Sans\", \"Crisa\", math, serif;"
    ));
    assert!(root_rule.contains(
        "--math-symbol-font: \"STIX Two Math\", \"Noto Sans\", \"Crisa\", Verdana, sans-serif;"
    ));
    assert!(
        root_rule.contains("--code-font: \"Noto Sans\", \"STIX Two Math\", \"Crisa\", monospace;")
    );
    assert!(root_rule.contains("font-family: var(--ui-font);"));
    let form_controls_rule = css_rule(css, "button,");
    assert!(form_controls_rule.contains("input,"));
    assert!(form_controls_rule.contains("textarea"));
    assert!(form_controls_rule.contains("font: inherit;"));

    let diagnostic_code_rule = css_rule(css, ".parse-page .gentufa-diagnostic-code {");
    assert!(diagnostic_code_rule.contains("font-family: var(--diagnostic-code-font);"));

    let blocks_rule = css_rule(css, ".spa-shell.app-page");
    assert!(blocks_rule.contains("--blocks-font: var(--ui-font);"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn tooltip_stack_cards_follow_the_stack_visibility() {
    let css = include_str!("../assets/main.css");
    let rule = css_rule(css, ".tooltip-stack-card {\n  position: static;");
    assert!(rule.contains("visibility: inherit;"));
    assert!(rule.contains("transition: none;"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn zbalermorna_linked_lojban_css_uses_lojban_font() {
    let css = include_str!("../assets/main.css");
    let selectors = [
        ".app-page.orthography-zbalermorna .parse-page .brackets-output",
        ".app-page.orthography-zbalermorna .parse-page .diagnostic-text-specific-word",
        ".app-page.orthography-zbalermorna .dictionary-page .dictionary-word-link",
        ".app-page.orthography-zbalermorna .dictionary-page .rafsi-split-surface",
        ".app-page.orthography-zbalermorna .reference-resolution-tooltip .reference-row-target",
        ".app-page.orthography-zbalermorna .rich-dictionary-tooltip .tooltip-inline-link",
        ".app-page.orthography-zbalermorna .cll-page .spa-cll-link-dictionary",
        ".app-page.orthography-zbalermorna .cll-page .spa-cll-link-parse",
        ".app-page.orthography-zbalermorna .cll-page .spa-cll-jbophrase",
    ];

    for selector in selectors {
        let rule = css_rule(css, selector);
        assert!(
            rule.contains("font-family: var(--lojban-font);"),
            "{selector}"
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cll_zbalermorna_role_uses_the_lojban_font() {
    let css = include_str!("../assets/main.css");
    let role = css_rule(css, ".cll-page .zbalermorna");
    let (_, role_style) = role.split_once('{').expect("role style");
    assert!(role_style.contains("font-family: var(--lojban-font);"));
    assert!(role_style.contains("font-style: normal;"));
    assert!(role_style.contains("font-size: 1.1em;"));
    assert!(role_style.contains("font-weight: 400;"));
    // The edition writes Zbalermorna as `xml:lang="jbo"` with the role, so
    // no style hangs on the old private language tag.
    assert!(!css.contains("[lang=\"zlm\"]"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn zbalermorna_block_native_titles_are_suppressed() {
    let block = test_gentufa_block(0, 1, &[]);

    assert_eq!(
        block_native_title(&block, &[], GentufaOrthography::Latin),
        "test"
    );
    assert_eq!(
        block_native_title(&block, &[], GentufaOrthography::Cyrillic),
        "test"
    );
    assert_eq!(
        block_native_title(&block, &[], GentufaOrthography::Zbalermorna),
        ""
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn diagnostic_specific_words_render_with_selected_orthography() {
    let word = diagnostic_test_part(DiagnosticTextRole::SpecificWord, "fe'e");
    let selmaho = diagnostic_test_part(DiagnosticTextRole::Selmaho, "FAhA");

    let rendered_word =
        diagnostic_display_text_part_for_orthography(&word, GentufaOrthography::Cyrillic);

    assert_ne!(rendered_word, "fe'e");
    assert!(rendered_word.contains('ф'));
    assert_eq!(
        diagnostic_display_text_part_for_orthography(&selmaho, GentufaOrthography::Cyrillic),
        "FAhA"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn dictionary_prose_blocks_keep_the_text_cursor() {
    let css = include_str!("../assets/main.css");
    let note = css_rule(css, ".dictionary-page .dictionary-note-copy {");
    let etymology = css_rule(css, ".dictionary-page .dictionary-etymology-copy {");
    let gloss = css_rule(css, ".dictionary-page .dictionary-gloss-pill {");
    let meta = css_rule(css, ".dictionary-page .dictionary-meta-tooltip {");

    assert!(!note.contains("cursor:"), "{note}");
    assert!(!etymology.contains("cursor:"), "{etymology}");
    assert!(!css.contains("data-note-tooltip"));
    assert!(!css.contains(".dictionary-note-copy:hover::after"));
    assert_eq!(css.matches("cursor: help").count(), 2);
    assert!(gloss.contains("cursor: help;"));
    assert!(meta.contains("cursor: help;"));
    let chip_link = css_rule(css, ".rich-dictionary-tooltip a.tooltip-rafsi-piece,");
    assert!(chip_link.contains("a.tooltip-rafsi-source"));
    assert!(chip_link.contains("a.tooltip-word"));
    assert!(chip_link.contains("cursor: pointer;"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn diagnostic_input_tooltip_card_uses_opaque_background_variable() {
    let css = include_str!("../assets/main.css");
    let selector = ".parse-page .gentufa-diagnostic-input-tooltip .gentufa-diagnostic-card";
    let selector_start = css.find(selector).expect("tooltip card selector");
    let rule_tail = &css[selector_start..];
    let rule_end = rule_tail.find('}').expect("tooltip card rule end");
    let rule = &rule_tail[..rule_end];

    assert!(css.contains("--diagnostic-tooltip-card-bg: var(--app-surface-0);"));
    assert!(css.contains("--diagnostic-tooltip-card-bg: var(--app-surface-2);"));
    assert!(rule.contains("background: var(--diagnostic-tooltip-card-bg);"));
    let background_line = rule
        .lines()
        .find(|line| line.trim_start().starts_with("background:"))
        .expect("tooltip card background declaration");
    assert!(!background_line.contains("transparent"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn free_modifier_app_link_opens_section_21_3_12_at_the_rule() {
    let before_reads = jbotci_cll::embedded_site_access_count();
    let part = diagnostic_test_part(DiagnosticTextRole::Construct, "free modifier");
    let href = diagnostic_text_part_href(&part, "/jbotci");
    assert_eq!(
        jbotci_cll::embedded_site_access_count(),
        before_reads,
        "building an EBNF rule link must not read the embedded book"
    );
    assert_eq!(
        href.as_deref(),
        Some("/jbotci/cukta/section/ebnf-free#ebnf-rule-free")
    );

    let site = jbotci_cll::embedded_cll_site().expect("embedded CLL loads");
    let section =
        jbotci_cll::cll_lookup_section(site, "ebnf-free").expect("ebnf-free section exists");
    assert_eq!(
        section.number.map(|number| number.to_string()).as_deref(),
        Some("21.3.12")
    );
    let matches = section
        .blocks
        .iter()
        .filter_map(|block| match block {
            jbotci_cll::CllBlock::Ebnf { entries, .. } => Some(entries),
            _ => None,
        })
        .flatten()
        .filter(|entry| entry.anchor_id == "ebnf-rule-free")
        .count();
    assert_eq!(matches, 1);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn every_diagnostic_ebnf_rule_app_link_matches_an_imported_anchor_or_omits_link() {
    let before_reads = jbotci_cll::embedded_site_access_count();
    let resolved = jbotci_diagnostics::diagnostic_ebnf_rule_mappings()
        .map(|mapping| {
            let part = diagnostic_test_part(mapping.role, mapping.text);
            let href = diagnostic_text_part_href(&part, "/jbotci");
            (mapping, href)
        })
        .collect::<Vec<_>>();
    let missing_part = diagnostic_text_render_part(
        DiagnosticTextRole::Construct,
        "missing rule".to_owned(),
        Some(new!(jbotci_diagnostics::DiagnosticTextLink::EbnfRule {
            rule_name: "not-a-book-rule".to_owned(),
        })),
    );
    let missing_href = diagnostic_text_part_href(&missing_part, "/jbotci");
    assert_eq!(
        jbotci_cll::embedded_site_access_count(),
        before_reads,
        "building EBNF rule links must not read the embedded book"
    );
    assert_eq!(missing_href, None);
    assert!(!resolved.is_empty());

    let site = jbotci_cll::embedded_cll_site().expect("embedded CLL loads");
    for (mapping, href) in resolved {
        let Some(href) = href else {
            continue;
        };
        let target = href
            .strip_prefix("/jbotci/cukta/section/")
            .unwrap_or_else(|| {
                panic!(
                    "unexpected app link for {:?} ({}): {href}",
                    mapping.text, mapping.rule_name
                )
            });
        let (section_id, anchor_id) = target
            .split_once('#')
            .unwrap_or_else(|| panic!("link missing anchor for {}: {target}", mapping.rule_name));
        let section = jbotci_cll::cll_lookup_section(site, section_id).unwrap_or_else(|| {
            panic!(
                "section {section_id:?} not found in imported book for rule {:?}",
                mapping.rule_name
            )
        });
        let anchor_matches = section
            .blocks
            .iter()
            .filter_map(|block| match block {
                jbotci_cll::CllBlock::Ebnf { entries, .. } => Some(entries),
                _ => None,
            })
            .flatten()
            .filter(|entry| entry.anchor_id == anchor_id)
            .count();
        assert_eq!(
            anchor_matches, 1,
            "section {section_id:?} must contain exactly one anchor {anchor_id:?} for rule {:?}",
            mapping.rule_name
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn diagnostic_token_links_follow_cukta_and_vlacku_conventions() {
    let word = diagnostic_test_part(DiagnosticTextRole::SpecificWord, "fe'e");
    let selmaho = diagnostic_test_part(DiagnosticTextRole::Selmaho, "BAI");
    let category = diagnostic_test_part(DiagnosticTextRole::WordCategory, "BRIVLA");
    let construct = diagnostic_test_part(DiagnosticTextRole::Construct, "sumti");
    let statement = diagnostic_test_part(DiagnosticTextRole::Construct, "statement");

    assert_eq!(
        diagnostic_text_part_href(&word, "/jbotci").as_deref(),
        Some("/jbotci/vlacku/fe'e")
    );
    assert_eq!(
        diagnostic_text_part_href(&selmaho, "/jbotci").as_deref(),
        Some("/jbotci/cukta/section/section-index#BAI")
    );
    assert_eq!(
        diagnostic_text_part_href(&category, "/jbotci").as_deref(),
        Some("/jbotci/cukta/section/section-morphology-brivla")
    );
    assert_eq!(
        diagnostic_text_part_href(&construct, "/jbotci").as_deref(),
        Some("/jbotci/cukta/section/ebnf-sumti#ebnf-rule-sumti")
    );
    assert_eq!(
        diagnostic_text_part_href(&statement, "/jbotci").as_deref(),
        Some("/jbotci/cukta/section/ebnf-statements#ebnf-rule-statement")
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn diagnostic_construct_links_cover_new_syntax_constructs() {
    for (construct, rule) in [
        ("forethought bridi connection", "gek-sentence"),
        ("forethought sumti connection", "sumti-4"),
        ("forethought selbri connection", "selbri-6"),
        ("forethought mex", "mex"),
        ("termset", "termset"),
        ("place tag", "term"),
        ("quantifier", "quantifier"),
        ("linked arguments", "linkargs"),
        ("operator", "operator"),
        ("word-sequence quote", "sumti-6"),
        ("FIhO modal", "tense-modal"),
        ("VUhU operator", "mex-operator"),
    ] {
        let part = diagnostic_test_part(DiagnosticTextRole::Construct, construct);
        let expected_href = diagnostic_ebnf_rule_href("/jbotci", rule);

        assert!(
            expected_href.is_some(),
            "expected defined EBNF rule link for {construct:?} ({rule:?})"
        );
        assert_eq!(
            diagnostic_text_part_href(&part, "/jbotci"),
            expected_href,
            "unexpected link for diagnostic construct {construct:?}",
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_search_debounce_is_longer_than_url_debounce() {
    assert_eq!(VLACKU_SEARCH_DEBOUNCE_MS, 900);
    assert_eq!(CUKTA_SEARCH_DEBOUNCE_MS, VLACKU_SEARCH_DEBOUNCE_MS);
    assert!(VLACKU_SEARCH_DEBOUNCE_MS > VLACKU_URL_DEBOUNCE_MS);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pending_local_route_writes_consume_exact_route_once() {
    let route = parse_test_route("", "/vlacku/klama");
    let mut pending = PendingLocalRouteWrites::default();

    pending.record(&route);

    assert!(pending.consume(&route));
    assert!(!pending.consume(&route));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pending_local_route_writes_do_not_consume_nonmatching_routes() {
    let route = parse_test_route("", "/vlacku/klama");
    let other = parse_test_route("", "/vlacku/ciska");
    let mut pending = PendingLocalRouteWrites::default();

    pending.record(&route);

    assert!(!pending.consume(&other));
    assert!(pending.consume(&route));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pending_local_route_writes_consume_duplicate_targets_together() {
    let route = parse_test_route("", "/gentufa?text=coi");
    let mut pending = PendingLocalRouteWrites::default();

    pending.record(&route);
    pending.record(&route);

    assert!(pending.consume(&route));
    assert!(!pending.consume(&route));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pending_local_gentufa_writes_survive_the_router_round_trip() {
    let target = JbotciRoute::from_web_route(
        WebRoute::Gentufa(GentufaWebState {
            text: " coi ".to_owned(),
            dialect: Some(String::new()),
            view_mode: GentufaWebViewMode::Blocks,
            output: GentufaTextOutput::Groups,
            show_elided: false,
            show_glosses: false,
            show_compounds: true,
        }),
        true,
    );
    // The router reports back the URL the app wrote. Route state travels
    // exactly, so the reported route is the recorded one, down to the input's
    // surrounding whitespace and an explicitly cleared dialect.
    let reported = parse_test_route("", &target.to_string());
    let mut pending = PendingLocalRouteWrites::default();

    pending.record(&target);

    assert_eq!(reported.web_route, target.web_route);
    assert!(pending.consume(&reported));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn document_title_uses_route_default_meta() {
    let route = parse_test_route("", "/settings");
    let meta = route_document_meta("", &route);

    assert_eq!(document_title_from_meta(&meta), "Settings");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn route_metadata_defers_gentufa_parse_derived_fields() {
    // Route metadata is rebuilt on the UI thread for every navigation, so it
    // stops short of the parser (issue #913). What a parse contributes - the
    // bracket preview description and the social image - reaches the document
    // only through the compute worker's result.
    let route = parse_test_route("", "/gentufa?text=mi+klama");
    let WebRoute::Gentufa(state) = route.web_route.clone() else {
        panic!("expected a gentufa route");
    };

    let meta = route_document_meta("", &route);
    let parsed =
        jbotci_web_core::blocking::build_computed_page_meta("", &WebRoute::Gentufa(state.clone()));

    // The title restates the submitted text, so navigation still titles the page
    // correctly with no parse behind it, and both sides name the same URL.
    assert_eq!(meta.title, "mi klama - jbotci gentufa");
    assert_eq!(meta.title, parsed.title);
    assert_eq!(meta.canonical_url, parsed.canonical_url);
    // "mi klama" parses, so the parsed metadata carries both parse-derived
    // fields while the route metadata carries neither.
    assert!(
        parsed.image.is_some(),
        "a successful parse yields a social image"
    );
    assert!(meta.image.is_none());
    assert_eq!(
        meta.description,
        "Parse Lojban text into bracketed blocks, table rows, and reference arrows."
    );
    assert_ne!(meta.description, parsed.description);

    // With no text to parse there is nothing for a parse to add, and the two
    // agree exactly.
    let blank = parse_test_route("", "/gentufa");
    let WebRoute::Gentufa(blank_state) = blank.web_route.clone() else {
        panic!("expected a gentufa route");
    };
    assert_eq!(
        route_document_meta("", &blank),
        jbotci_web_core::blocking::build_computed_page_meta("", &WebRoute::Gentufa(blank_state))
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn document_meta_prefers_the_result_metadata_of_the_displayed_route() {
    // A gimfi'i candidate click is served from the result cache and only then
    // pushes the highlight URL. Document metadata is derived from the result
    // whose canonical URL is the one being displayed, so the location change
    // that follows adopts the candidate metadata instead of overwriting it with
    // the route's generic metadata (issue #913).
    let route = parse_test_route("", "/gimfihi?lang=cmn&word=uan&highlight=nanpe");
    let route_meta = route_document_meta("", &route);
    assert_eq!(route_meta.title, "jbotci gimfi'i");
    let result_meta = new!(PageMeta {
        title: "nanpe - jbotci gimfi'i".to_owned(),
        description: "nanpe = cmn:uan \u{d7}1".to_owned(),
        canonical_url: route_meta.canonical_url.clone(),
        image: None,
    });

    assert_eq!(
        document_meta_for_route("", &route, Some(&result_meta)),
        result_meta
    );

    // A result for a route the browser has left no longer describes the
    // document, so the route it moved to speaks for itself.
    let elsewhere = parse_test_route("", "/vlacku/klama");
    assert_eq!(
        document_meta_for_route("", &elsewhere, Some(&result_meta)),
        route_document_meta("", &elsewhere)
    );
    // The same holds before any result exists.
    assert_eq!(document_meta_for_route("", &route, None), route_meta);
}

/// The page shows the title of the section that it shows or loads. The answer
/// for another section and a failed request leave no title behind.
#[test]
#[requires(true)]
#[ensures(true)]
fn a_stale_or_failed_cukta_answer_leaves_no_title() {
    let first = parse_test_route("/jbotci", "/jbotci/cukta/section/section-what-is-lojban");
    let second = parse_test_route("/jbotci", "/jbotci/cukta/section/section-bridi");
    let WebRoute::Cukta(state) = first.web_route.clone() else {
        panic!("expected a cukta route");
    };
    let answer = jbotci_web_core::build_route_page_meta("/jbotci", &first.web_route);
    let mut page = CuktaAsyncPageState {
        state: Some(state.clone()),
        meta: Some(answer.clone()),
        ..CuktaAsyncPageState::default()
    };
    let title_for = |location: &JbotciRoute, page: &CuktaAsyncPageState| {
        document_title_from_meta(&document_meta_for_route(
            "/jbotci",
            location,
            page.meta.as_ref(),
        ))
    };
    assert!(answer.title.contains("Chapter 1."), "{}", answer.title);
    assert_eq!(title_for(&first, &page), answer.title);
    assert_eq!(title_for(&second, &page), "jbotci CLL");

    page = cukta_async_error_state(state, "compute worker failed");
    assert_eq!(page.error.as_deref(), Some("compute worker failed"));
    assert_eq!(title_for(&first, &page), "jbotci CLL");
}

/// On a direct visit, the head that the server sent stands until the worker
/// answers or fails.
#[test]
#[requires(true)]
#[ensures(true)]
fn the_head_of_a_direct_visit_to_a_section_stands_until_the_answer() {
    let location = parse_test_route("/jbotci", "/jbotci/cukta/section/section-bridi");
    let WebRoute::Cukta(state) = location.web_route.clone() else {
        panic!("expected a cukta route");
    };
    let waiting = CuktaAsyncPageState::default();
    let canonical_url = route_document_meta("/jbotci", &location)
        .into_data()
        .canonical_url;
    let stands = |location: &JbotciRoute, page: &CuktaAsyncPageState, head: Option<&str>| {
        section_head_stands("/jbotci", location, page, head)
    };
    assert!(stands(&location, &waiting, Some(&canonical_url)));
    // The head came with another route, or it names no route.
    assert!(!stands(&location, &waiting, Some("/jbotci/gentufa")));
    assert!(!stands(&location, &waiting, None));
    // The answer and a failure both replace the head.
    let answered = CuktaAsyncPageState {
        meta: Some(route_document_meta("/jbotci", &location)),
        ..waiting.clone()
    };
    assert!(!stands(&location, &answered, Some(&canonical_url)));
    let failed = cukta_async_error_state(state, "compute worker failed");
    assert!(!stands(&location, &failed, Some(&canonical_url)));
    // The metadata of the index is final before any answer.
    let index = parse_test_route("/jbotci", "/jbotci/cukta/index");
    assert!(!stands(&index, &waiting, Some("/jbotci/cukta/index")));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn active_page_meta_reads_only_the_displayed_page() {
    let gentufa_meta = new!(PageMeta {
        title: "coi - jbotci gentufa".to_owned(),
        description: "Gentufa parse result.".to_owned(),
        canonical_url: "/gentufa?text=coi".to_owned(),
        image: None,
    });
    let gentufa = GentufaAsyncPageState {
        meta: Some(gentufa_meta.clone()),
        ..GentufaAsyncPageState::default()
    };
    let cukta = CuktaAsyncPageState::default();
    let vlacku = VlackuAsyncResultState::default();
    let gimfihi = GimfihiAsyncResultState::default();

    assert_eq!(
        active_page_meta(AppRoute::Gentufa, &gentufa, &cukta, &vlacku, &gimfihi),
        Some(gentufa_meta)
    );
    assert_eq!(
        active_page_meta(AppRoute::Vlacku, &gentufa, &cukta, &vlacku, &gimfihi),
        None
    );
    assert_eq!(
        active_page_meta(AppRoute::Settings, &gentufa, &cukta, &vlacku, &gimfihi),
        None
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn document_title_uses_result_meta_when_available() {
    let meta = new!(PageMeta {
        title: "coi - jbotci gentufa".to_owned(),
        description: "Gentufa parse result.".to_owned(),
        canonical_url: "/gentufa?text=coi".to_owned(),
        image: None,
    });

    assert_eq!(document_title_from_meta(&meta), "coi - jbotci gentufa");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_url_target_uses_committed_parse_state() {
    let draft_text = "mi klama";
    let committed_state = gentufa_state_from_parts(
        "coi",
        "",
        GentufaWebViewMode::Blocks,
        GentufaTextOutput::Groups,
        GentufaDisplayState {
            show_elided: false,
            show_glosses: false,
            show_compounds: true,
        },
        true,
    );

    let target = gentufa_route_for_committed_state(&committed_state, true);

    assert_eq!(target.to_string(), "/gentufa?text=coi");
    assert!(!target.to_string().contains(draft_text));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_url_sync_requires_gentufa_browser_location() {
    let gentufa_route = parse_test_route("", "/gentufa?text=coi");
    let vlacku_route = parse_test_route("", "/vlacku/klama");
    let cukta_route = parse_test_route("", "/cukta/search?q=klama");

    assert!(gentufa_url_sync_allowed(AppRoute::Gentufa, &gentufa_route));
    assert!(!gentufa_url_sync_allowed(AppRoute::Gentufa, &vlacku_route));
    assert!(!gentufa_url_sync_allowed(AppRoute::Gentufa, &cukta_route));
    assert!(!gentufa_url_sync_allowed(AppRoute::Vlacku, &gentufa_route));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_parse_intent_pushes_changed_route() {
    let current = parse_test_route("", "/gentufa?text=coi");
    let target_state = gentufa_state_from_parts(
        "mi klama",
        "",
        GentufaWebViewMode::Blocks,
        GentufaTextOutput::Groups,
        GentufaDisplayState {
            show_elided: false,
            show_glosses: false,
            show_compounds: true,
        },
        true,
    );
    let target = gentufa_route_for_committed_state(&target_state, true);

    assert_eq!(
        gentufa_url_history_action(&current, &target, GentufaUrlWriteIntent::PushParse),
        GentufaUrlHistoryAction::PushParse
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_display_changes_replace_current_route() {
    let current = parse_test_route("", "/gentufa?text=coi");
    let target_state = gentufa_state_from_parts(
        "coi",
        "",
        GentufaWebViewMode::Tree,
        GentufaTextOutput::Groups,
        GentufaDisplayState {
            show_elided: false,
            show_glosses: false,
            show_compounds: true,
        },
        true,
    );
    let target = gentufa_route_for_committed_state(&target_state, true);

    assert_eq!(
        gentufa_url_history_action(&current, &target, GentufaUrlWriteIntent::ReplaceCurrent),
        GentufaUrlHistoryAction::ReplaceCurrent
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_matching_route_has_no_url_write() {
    let current = parse_test_route("", "/gentufa?text=coi&view=tree");
    let target_state = gentufa_state_from_parts(
        "coi",
        "",
        GentufaWebViewMode::Tree,
        GentufaTextOutput::Groups,
        GentufaDisplayState {
            show_elided: false,
            show_glosses: false,
            show_compounds: true,
        },
        true,
    );
    let target = gentufa_route_for_committed_state(&target_state, true);

    assert_eq!(
        gentufa_url_history_action(&current, &target, GentufaUrlWriteIntent::PushParse),
        GentufaUrlHistoryAction::NoWrite
    );
    assert_eq!(
        gentufa_url_history_action(&current, &target, GentufaUrlWriteIntent::ReplaceCurrent),
        GentufaUrlHistoryAction::NoWrite
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_noop_sync_clears_pending_parse_intent() {
    assert_eq!(
        gentufa_url_intent_after_sync_action(
            GentufaUrlWriteIntent::PushParse,
            GentufaUrlHistoryAction::NoWrite,
        ),
        GentufaUrlWriteIntent::ReplaceCurrent
    );
    assert_eq!(
        gentufa_url_intent_after_sync_action(
            GentufaUrlWriteIntent::ReplaceCurrent,
            GentufaUrlHistoryAction::NoWrite,
        ),
        GentufaUrlWriteIntent::ReplaceCurrent
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_changed_parse_intent_survives_until_route_matches() {
    assert_eq!(
        gentufa_url_intent_after_sync_action(
            GentufaUrlWriteIntent::PushParse,
            GentufaUrlHistoryAction::PushParse,
        ),
        GentufaUrlWriteIntent::PushParse
    );
    assert_eq!(
        gentufa_url_intent_after_sync_action(
            GentufaUrlWriteIntent::ReplaceCurrent,
            GentufaUrlHistoryAction::ReplaceCurrent,
        ),
        GentufaUrlWriteIntent::ReplaceCurrent
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn local_route_writes_still_update_active_page_selection() {
    let route = parse_test_route("", "/gentufa?text=coi");

    let action = route_location_sync_action(&route, true);

    assert_eq!(action.app_route, AppRoute::Gentufa);
    assert!(!action.hydrate_route_bound_state);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn same_app_route_does_not_need_signal_update() {
    assert!(!app_route_update_needed(
        AppRoute::Gentufa,
        AppRoute::Gentufa
    ));
    assert!(app_route_update_needed(AppRoute::Gentufa, AppRoute::Vlacku));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn browser_route_changes_update_page_selection_and_hydrate_state() {
    let route = parse_test_route("", "/vlacku?mode=smuni&q=nonsense");

    let action = route_location_sync_action(&route, false);

    assert_eq!(action.app_route, AppRoute::Vlacku);
    assert!(action.hydrate_route_bound_state);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_search_query_draft_resets_count_and_preserves_controls() {
    let state = CuktaWebSearchState {
        mode: CuktaWebMode::Word,
        query: "klama".to_owned(),
        count: 80,
        targets: vec![CuktaSearchTarget::Example],
    };

    let next = cukta_search_state_with_query(&state, "ciska");

    assert_eq!(next.mode, CuktaWebMode::Word);
    assert_eq!(next.query, "ciska");
    assert_eq!(next.count, CUKTA_WEB_DEFAULT_COUNT);
    assert_eq!(next.targets, vec![CuktaSearchTarget::Example]);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn output_settings_parse_cli_mark_names() {
    assert_eq!(parse_stress_mark("none"), Some(StressMark::None));
    assert_eq!(parse_stress_mark("acute"), Some(StressMark::Acute));
    assert_eq!(parse_stress_mark("caps"), Some(StressMark::Caps));
    assert_eq!(parse_stress_mark("uppercase"), None);
    assert_eq!(stress_mark_storage_value(StressMark::Caps), "caps");

    assert_eq!(parse_glide_mark("none"), Some(GlideMark::None));
    assert_eq!(parse_glide_mark("breve"), Some(GlideMark::Breve));
    assert_eq!(parse_glide_mark("acute"), None);
    assert_eq!(glide_mark_storage_value(GlideMark::Breve), "breve");
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
fn vlacku_jvozba_is_available_without_browser_width() {
    assert!(vlacku_jvozba_available());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_dictionary_tooltip_helpers_cover_inline_and_ebnf_links() {
    let inline_card = cll_dictionary_tooltip_for_link("", CllLinkKind::Dictionary, "klama")
        .expect("dictionary CLL links should have tooltips");
    assert_eq!(inline_card.display_word, "klama");

    let ebnf_card = cll_dictionary_tooltip_for_href("", "../vlacku/klama")
        .expect("EBNF vlacku links should have tooltips");
    assert_eq!(ebnf_card.display_word, "klama");

    assert!(cll_dictionary_tooltip_for_link("", CllLinkKind::Rafsi, "kla").is_some());
    assert!(cll_dictionary_tooltip_for_href("", "../vlacku?mode=rafsi&q=kla").is_some());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_ebnf_section_links_use_v1_routes() {
    let href = cll_ebnf_href("/jbotci", "section/section-index#BAI");

    assert_eq!(href, "/jbotci/cukta/section/section-index#BAI");
    assert_eq!(cukta_anchor_from_href(&href), Some("BAI".to_owned()));
    assert_eq!(
        cll_ebnf_href("/jbotci", "../vlacku/klama"),
        "/jbotci/vlacku/klama"
    );
    assert_eq!(
        cll_ebnf_href("/jbotci", "../vlacku?mode=rafsi&q=kla"),
        "/jbotci/vlacku?mode=rafsi&q=kla"
    );
    assert_eq!(
        cll_ebnf_href("", "../vlacku?mode=rafsi&q=zma"),
        "/vlacku?mode=rafsi&q=zma"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_visits_choose_anchor_storage_or_top() {
    use CuktaScrollChoice::{Anchor, Stored, Top};
    use CuktaScrollVisit::{AnchorLink, History, Initial, PlainLink};
    for (visit, found, missing) in [
        (Initial, Anchor, Stored),
        (AnchorLink, Anchor, Top),
        (PlainLink, Top, Top),
        (History, Stored, Stored),
    ] {
        assert_eq!(cukta_scroll_choice(visit, true), found);
        assert_eq!(cukta_scroll_choice(visit, false), missing);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_route_links_preserve_the_exact_destination() {
    for href in [
        "/jbotci/cukta/section/section-index#KE",
        "/jbotci/cukta/section/section-index",
    ] {
        let route = parse_test_route("/jbotci", href);
        let scroll = cukta_pending_scroll_for_explicit_route_link("/jbotci", &route).unwrap();
        assert_eq!(scroll.destination, route);
        assert_eq!(
            scroll.visit,
            if route.hash.is_some() {
                CuktaScrollVisit::AnchorLink
            } else {
                CuktaScrollVisit::PlainLink
            },
        );
    }
    for href in ["/gentufa", "/vlacku/klama"] {
        let route = parse_test_route("", href);
        assert_eq!(
            cukta_pending_scroll_for_explicit_route_link("", &route),
            None
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_navigation_replaces_an_unmatched_action() {
    let a = parse_test_route("", "/cukta/section/section-index#KE");
    let b = parse_test_route("", "/cukta/section/section-index#BAI");
    let settings = parse_test_route("", "/settings");
    let link = cukta_pending_scroll_for_route_link("", &a);
    assert_eq!(
        cukta_scroll_after_navigation(Some(&link), &a, false),
        Some(link.clone())
    );

    let back = cukta_scroll_after_navigation(Some(&link), &b, false).unwrap();
    assert_eq!(back.destination, b);
    assert_eq!(back.visit, CuktaScrollVisit::History);

    assert_eq!(cukta_scroll_after_navigation(Some(&link), &b, true), None);
    assert_eq!(
        cukta_scroll_after_navigation(Some(&back), &b, true),
        Some(back.clone()),
    );

    let again = cukta_scroll_after_navigation(Some(&back), &a, false).unwrap();
    assert_eq!(again.destination, a);
    assert_eq!(again.visit, CuktaScrollVisit::History);
    assert_eq!(
        cukta_scroll_after_navigation(Some(&again), &settings, false),
        None
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_reader_scroll_cancels_only_the_displayed_destination() {
    let a = parse_test_route("", "/cukta/section/section-index#KE");
    let b = parse_test_route("", "/cukta/section/section-index#BAI");
    let pending = cukta_visit(&a, CuktaScrollVisit::History).unwrap();
    assert!(pane_scroll_moved(1500, 400, 2000));
    assert!(!pane_scroll_moved(1500, 400, 400));
    assert!(!pane_scroll_moved(400, 400, 2000));
    assert!(!cukta_reader_owns_restore(&pending, &b));
    assert!(cukta_reader_owns_restore(&pending, &a));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_scroll_waits_for_matching_rendered_page() {
    let state = CuktaWebState {
        view: CuktaWebView::Index,
    };
    let ready_page = CuktaAsyncPageState {
        state: Some(state.clone()),
        page: cukta_loading_page_data("Loaded CLL page."),
        meta: None,
        loading: false,
        semantic_loading: false,
        semantic_failed: false,
        semantic_reportable: false,
        error: None,
    };
    assert!(cukta_page_ready_for_scroll(&ready_page, &state));

    let mut loading_page = ready_page.clone();
    loading_page.loading = true;
    assert!(!cukta_page_ready_for_scroll(&loading_page, &state));

    let mut waiting_controls = ready_page.clone();
    waiting_controls.semantic_loading = true;
    assert!(!cukta_page_ready_for_scroll(&waiting_controls, &state));

    let mut semantic_error = ready_page.clone();
    semantic_error.semantic_failed = true;
    assert!(!cukta_page_ready_for_scroll(&semantic_error, &state));

    let mut error_page = ready_page.clone();
    error_page.error = Some("failed".to_owned());
    assert!(!cukta_page_ready_for_scroll(&error_page, &state));

    let other_state = CuktaWebState {
        view: CuktaWebView::Search(CuktaWebSearchState::default()),
    };
    assert!(!cukta_page_ready_for_scroll(&ready_page, &other_state));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn block_bottom_row_uses_leaf_span_bottom() {
    let tall_leaf = test_gentufa_block(0, 3, &[ReferenceMarkerRole::Referent]);

    assert_eq!(block_bottom_row(&tall_leaf), 2);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn reference_height_sizer_requires_incoming_reference() {
    let outgoing = test_gentufa_block(0, 1, &[ReferenceMarkerRole::Reference]);
    let incoming = test_gentufa_block(0, 1, &[ReferenceMarkerRole::Referent]);
    let plain = test_gentufa_block(0, 1, &[]);

    assert!(!block_needs_reference_height_sizer(&outgoing));
    assert!(block_needs_reference_height_sizer(&incoming));
    assert!(!block_needs_reference_height_sizer(&plain));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn reference_marker_view_model_omits_native_title() {
    let hover_state = ReferenceInteractionState::default();
    let plain = test_reference_marker(ReferenceMarkerRole::Reference, 0);
    let plain_view = reference_marker_view_model(&plain, &hover_state);
    assert_eq!(plain_view.native_title, None);
    assert!(!plain_view.has_tooltip);
    assert_eq!(plain_view.key, plain.key());

    let mut rich = test_reference_marker(ReferenceMarkerRole::Reference, 0);
    rich.tooltip = Some(test_reference_tooltip());
    let rich_view = reference_marker_view_model(&rich, &hover_state);
    assert_eq!(rich_view.native_title, None);
    assert!(rich_view.has_tooltip);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn reference_tooltip_host_class_opens_only_for_clicked_marker() {
    let marker = test_reference_marker(ReferenceMarkerRole::Reference, 0);
    assert_eq!(
        reference_tooltip_host_class(&marker, &ReferenceCardsOpen::Closed),
        "reference-tooltip-host"
    );

    let opened = ReferenceCardsOpen::LabelClick {
        marker: HoveredReference {
            key: marker.key().expect("the test marker has a source"),
        },
    };
    assert_eq!(
        reference_tooltip_host_class(&marker, &opened),
        "reference-tooltip-host is-open"
    );

    let other_role = ReferenceCardsOpen::LabelClick {
        marker: HoveredReference {
            key: test_reference_marker(ReferenceMarkerRole::Referent, 0)
                .key()
                .expect("the test marker has a source"),
        },
    };
    assert_eq!(
        reference_tooltip_host_class(&marker, &other_role),
        "reference-tooltip-host"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn reference_tooltip_row_view_model_separates_slot_and_target_text() {
    let row = new!(ReferenceTooltipRow {
        label: ReferenceLabel::new(
            "k",
            WordKind::Gismu,
            None,
            Some(ReferenceSlotLabel::Numbered(1))
        ),
        target_text: "lo mlatu be mi".to_owned(),
    });
    let view = reference_tooltip_row_view_model(&row, GentufaOrthography::Latin);
    assert_eq!(view.slot_text.as_deref(), Some("𝟣"));
    assert_eq!(view.target_text, "lo mlatu be mi");

    let discourse_row = new!(ReferenceTooltipRow {
        label: ReferenceLabel::new("ko'a", WordKind::Cmavo, occurrence(1), None),
        target_text: "mi".to_owned(),
    });
    let discourse_view =
        reference_tooltip_row_view_model(&discourse_row, GentufaOrthography::Latin);
    assert_eq!(discourse_view.slot_text, None);
    assert_eq!(discourse_view.target_text, "mi");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn blocks_grid_row_template_uses_compact_rows() {
    assert_eq!(
        blocks_grid_row_template(3, true),
        "minmax(var(--blocks-compact-min-height), auto) minmax(var(--blocks-compact-min-height), auto) minmax(var(--blocks-compact-min-height), auto) auto"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn reference_clearance_deficit_only_reports_needed_growth() {
    assert_eq!(reference_clearance_deficit(20.0, 40.0, 0.0), 0.0);
    assert_eq!(
        reference_clearance_deficit(20.0, 24.0, 0.0),
        BLOCK_REFERENCE_LABEL_GAP_PX - 4.0
    );
    assert_eq!(reference_clearance_deficit(20.0, 24.0, 4.0), 0.0);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn reference_containment_deficit_only_reports_block_overflow() {
    assert_eq!(reference_containment_deficit(20.0, 32.0, 0.0), 0.0);
    assert_eq!(
        reference_containment_deficit(36.0, 32.0, 0.0),
        4.0 + BLOCK_REFERENCE_CONTAINMENT_GAP_PX
    );
    assert_eq!(reference_containment_deficit(36.0, 32.0, 5.0), 0.0);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn horizontal_ranges_overlap_requires_shared_interior() {
    assert!(horizontal_ranges_overlap(0.0, 10.0, 5.0, 15.0));
    assert!(!horizontal_ranges_overlap(0.0, 10.0, 10.0, 15.0));
    assert!(!horizontal_ranges_overlap(0.0, 10.0, 11.0, 15.0));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_semantic_worker_limit_bounds_unfiltered_results() {
    let state = VlackuWebState {
        min_votes: Default::default(),
        mode: VlackuWebMode::Meaning,
        query: "klama".to_owned(),
        count: 20,
        word_types: Vec::new(),
    };
    assert_eq!(vlacku_semantic_worker_limit(&state), 21);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_semantic_worker_limit_bounds_filtered_results() {
    let state = VlackuWebState {
        min_votes: Default::default(),
        mode: VlackuWebMode::Meaning,
        query: "klama".to_owned(),
        count: 20,
        word_types: vec!["gismu".to_owned()],
    };
    assert_eq!(vlacku_semantic_worker_limit(&state), 21);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_semantic_worker_limit_clamps_unfiltered_results() {
    let state = VlackuWebState {
        min_votes: Default::default(),
        mode: VlackuWebMode::Meaning,
        query: "klama".to_owned(),
        count: usize::MAX,
        word_types: Vec::new(),
    };
    assert_eq!(vlacku_semantic_worker_limit(&state), VLACKU_WEB_MAX_COUNT);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_load_more_state_only_expands_count() {
    let state = VlackuWebState {
        min_votes: Default::default(),
        mode: VlackuWebMode::Rafsi,
        query: "kla".to_owned(),
        count: 20,
        word_types: vec!["gismu".to_owned()],
    };

    let next = vlacku_load_more_state(&state);

    assert_eq!(next.mode, state.mode);
    assert_eq!(next.query, state.query);
    assert_eq!(next.word_types, state.word_types);
    assert_eq!(next.count, 40);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_load_more_state_clamps_count() {
    let state = VlackuWebState {
        min_votes: Default::default(),
        mode: VlackuWebMode::Word,
        query: "klama".to_owned(),
        count: VLACKU_WEB_MAX_COUNT,
        word_types: Vec::new(),
    };

    let next = vlacku_load_more_state(&state);

    assert_eq!(next.count, VLACKU_WEB_MAX_COUNT);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn stable_jvozba_pane_top_uses_anchor_at_unscrolled_position() {
    let top_at_page_top = platform::stable_jvozba_pane_top(Some(242.0), 0, 46.0, 34.0);
    let top_after_scroll = platform::stable_jvozba_pane_top(Some(-658.0), 900, 46.0, 34.0);

    assert_eq!(top_at_page_top, 242.0);
    assert_eq!(top_after_scroll, top_at_page_top);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn stable_jvozba_pane_top_uses_fallback_until_results_render() {
    let top = platform::stable_jvozba_pane_top(None, 900, 46.0, 34.0);

    assert_eq!(top, 46.0);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_semantic_result_is_pending_for_stale_or_loading_results() {
    let state = VlackuWebState {
        min_votes: Default::default(),
        mode: VlackuWebMode::Meaning,
        query: "klama".to_owned(),
        count: 20,
        word_types: Vec::new(),
    };
    let semantic = VlackuSemanticResultState::default();

    assert!(vlacku_semantic_result_is_pending(&state, &semantic));

    let loading = VlackuSemanticResultState {
        state: Some(state.clone()),
        hits: Vec::new(),
        message: Some("Loading semantic search model.".to_owned()),
        failed: false,
        reportable: false,
        loading: true,
    };
    assert!(vlacku_semantic_result_is_pending(&state, &loading));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_semantic_pending_page_clears_previous_notice() {
    let previous_state = VlackuWebState {
        min_votes: Default::default(),
        mode: VlackuWebMode::Meaning,
        query: "klama".to_owned(),
        count: 20,
        word_types: Vec::new(),
    };
    let state = VlackuWebState {
        min_votes: Default::default(),
        mode: VlackuWebMode::Meaning,
        query: "klama!".to_owned(),
        count: 20,
        word_types: Vec::new(),
    };
    let mut page = VlackuAsyncResultState {
        state: Some(previous_state.clone()),
        result: vlacku_loading_result(&previous_state, SEMANTIC_SEARCH_SETUP_MESSAGE),
        meta: None,
        semantic_failed: false,
        semantic_reportable: false,
        loading: false,
        error: None,
    };
    let semantic = VlackuSemanticResultState::default();

    apply_vlacku_semantic_pending_page(&mut page, "/jbotci", &state, &semantic);

    assert_eq!(page.state.as_ref(), Some(&state));
    assert!(page.loading);
    assert!(page.error.is_none());
    assert_eq!(page.result.message, None);
    assert_eq!(
        page.meta.as_ref().map(|meta| meta.title.as_str()),
        Some("klama! - jbotci vlacku")
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_semantic_result_ready_uses_compute_worker_path() {
    let state = VlackuWebState {
        min_votes: Default::default(),
        mode: VlackuWebMode::Meaning,
        query: "klama".to_owned(),
        count: 20,
        word_types: Vec::new(),
    };
    let semantic = VlackuSemanticResultState {
        state: Some(state.clone()),
        hits: Vec::new(),
        message: None,
        failed: false,
        reportable: false,
        loading: false,
    };

    assert!(!vlacku_semantic_result_is_pending(&state, &semantic));

    let request = vlacku_compute_request("/jbotci", &state, &semantic);
    assert!(matches!(
        request,
        WebComputeRequest::VlackuSemanticPage { loading: false, .. }
    ));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn top_level_routes_accept_trailing_slashes() {
    assert_eq!(
        parse_test_route("/jbotci", "/jbotci/cukta/").app_route(),
        AppRoute::Cukta
    );
    assert_eq!(
        parse_test_route("/jbotci", "/jbotci/vlacku/").app_route(),
        AppRoute::Vlacku
    );
    assert_eq!(
        parse_test_route("/jbotci", "/jbotci/gimfihi/").app_route(),
        AppRoute::Gimfihi
    );
    assert_eq!(
        parse_test_route("/jbotci", "/jbotci/settings/").app_route(),
        AppRoute::Settings
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn typed_routes_preserve_canonical_url_contract() {
    assert_eq!(parse_test_route("", "/").to_string(), "/vlacku");

    let gentufa = parse_test_route("/jbotci", "/jbotci/gentufa?text=coi&view=tree&glosses=true");
    assert_eq!(
        gentufa.to_string(),
        "/gentufa?text=coi&view=tree&glosses=true"
    );
    assert!(gentufa.gentufa_text_explicit);

    let settings = parse_test_route("", "/settings");
    assert_eq!(settings.app_route(), AppRoute::Settings);
    assert_eq!(settings.to_string(), "/settings");

    let cukta_search = parse_test_route("", "/cukta/search?q=klama&target=example&count=40");
    assert_eq!(
        cukta_search.to_string(),
        "/cukta/search?q=klama&count=40&target=example"
    );

    let cukta_section = parse_test_route("", "/cukta/section/chapter-abstractions#section-example");
    assert_eq!(
        cukta_section.to_string(),
        "/cukta/section/chapter-abstractions#section-example"
    );

    assert_eq!(parse_test_route("", "/vlacku").to_string(), "/vlacku");
    assert_eq!(
        parse_test_route("", "/vlacku/klama").to_string(),
        "/vlacku/klama"
    );
    assert_eq!(
        parse_test_route("/jbotci", "/vlacku/klama").to_string(),
        "/vlacku/klama"
    );
    assert_eq!(
        parse_test_route("/jbotci", "/jbotci/vlacku/klama").to_string(),
        "/vlacku/klama"
    );
    assert_eq!(
        parse_test_route("", "/vlacku/%2Fma.*%2F").to_string(),
        "/vlacku/%2Fma.%2A%2F"
    );

    let gimfihi = parse_test_route(
        "",
        "/gimfihi?preset=1995&source=cmn%3A%3A&source=hin%3A%3A&source=eng%3A%3A&source=spa%3A%3A&source=rus%3A%3A&source=ara%3A%3A&shape=ccvcv&shape=cvccv&letters=source&check-collisions=all&require-free-short-rafsi=false&count=20",
    );
    assert_eq!(gimfihi.app_route(), AppRoute::Gimfihi);
    assert!(gimfihi.to_string().starts_with("/gimfihi?"));

    for alias in ["/gimfi'i", "/gimfi%27i"] {
        let route = parse_test_route("", alias);
        assert_eq!(route.app_route(), AppRoute::Gimfihi);
        assert!(route.to_string().starts_with("/gimfihi?"));
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn typed_routes_accept_dioxus_route_strings() {
    assert_eq!(JbotciRoute::from_str("").unwrap().to_string(), "/vlacku");
    assert_eq!(
        JbotciRoute::from_str("gentufa?text=coi")
            .unwrap()
            .to_string(),
        "/gentufa?text=coi"
    );
    assert_eq!(
        JbotciRoute::from_str("settings").unwrap().to_string(),
        "/settings"
    );
    assert_eq!(
        JbotciRoute::from_str("cukta/section/chapter-abstractions#section-example")
            .unwrap()
            .to_string(),
        "/cukta/section/chapter-abstractions#section-example"
    );
    assert_eq!(
        JbotciRoute::from_str("vlacku/klama").unwrap().to_string(),
        "/vlacku/klama"
    );
    assert_eq!(
        JbotciRoute::from_str("vlacku/%2Fma.*%2F")
            .unwrap()
            .to_string(),
        "/vlacku/%2Fma.%2A%2F"
    );
    assert_eq!(
            JbotciRoute::from_str(
                "gimfihi?preset=1995&source=cmn%3A%3A&source=hin%3A%3A&source=eng%3A%3A&source=spa%3A%3A&source=rus%3A%3A&source=ara%3A%3A&shape=ccvcv&shape=cvccv&letters=source&check-collisions=all&require-free-short-rafsi=false&count=20",
            )
            .unwrap()
            .app_route(),
            AppRoute::Gimfihi
        );
    assert!(JbotciRoute::from_str("assets/compute-worker.js").is_err());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn deployment_root_href_targets_router_prefix_root() {
    assert_eq!(deployment_root_href(""), "/");
    assert_eq!(deployment_root_href("/"), "/");
    assert_eq!(deployment_root_href("/jbotci"), "/jbotci/");
    assert_eq!(deployment_root_href("/jbotci/"), "/jbotci/");
}

#[requires(true)]
#[ensures(true)]
fn parse_test_route(base_path: &str, href: &str) -> JbotciRoute {
    jbotci_route_from_href(base_path, href).expect("test route should parse")
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_edition_release_fit_is_exact_at_the_boundary() {
    // Exactly filling the row still fits: the tag is shown whole, with nothing
    // left over and nothing missing.
    assert!(cukta_edition_release_fits(268.0, 268.0));
    assert!(cukta_edition_release_fits(268.5, 268.5));
    assert!(cukta_edition_release_fits(268.0, 267.99));

    // Any excess at all, however small, means the tag would not fit on the row,
    // so it is not shown. There is no tolerance to round it back in.
    assert!(!cukta_edition_release_fits(268.0, 268.01));
    assert!(!cukta_edition_release_fits(268.0, 268.5));
    assert!(!cukta_edition_release_fits(268.0, 269.0));
    assert!(!cukta_edition_release_fits(268.0, 300.0));

    // A row with no room cannot hold a tag that needs any.
    assert!(!cukta_edition_release_fits(0.0, 1.0));

    // Two zeros satisfy the comparison, but they are never a shown tag: a row
    // or a probe that measures as nothing has not been laid out yet, and both
    // measurers refuse that case before the predicate is ever consulted. The
    // refusal is asserted by
    // `cukta_edition_release_fit_after_measure_never_reuses_an_old_verdict`,
    // which owns the policy for an unmeasurable row.
    assert!(cukta_edition_release_fits(0.0, 0.0));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_edition_release_fit_never_shows_a_tag_measured_in_another_layout() {
    let pinned = CuktaEditionLayoutKey {
        uses_autohide: false,
        visible: true,
    };
    let overlay = CuktaEditionLayoutKey {
        uses_autohide: true,
        visible: true,
    };

    let measured = new!(CuktaEditionReleaseFit {
        key: Some(pinned),
        fits: true,
    });
    assert!(measured.shows_release_tag(pinned));

    // The same verdict says nothing about a row the overlay rules size, so it
    // must not be honoured there.
    assert!(!measured.shows_release_tag(overlay));

    // Rendering into that other layout clears it rather than carrying it over,
    // so the first painted frame of the changed row has no tag in it.
    let carried = cukta_edition_release_fit_for_layout(measured, overlay);
    assert_eq!(carried.key, Some(overlay));
    assert!(!carried.fits);
    assert!(!carried.shows_release_tag(overlay));

    // Re-rendering the layout it was measured in keeps it.
    assert_eq!(
        cukta_edition_release_fit_for_layout(measured, pinned),
        measured
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_edition_release_fit_after_measure_never_reuses_an_old_verdict() {
    let key = CuktaEditionLayoutKey {
        uses_autohide: false,
        visible: true,
    };
    let fitted = new!(CuktaEditionReleaseFit {
        key: Some(key),
        fits: true,
    });

    // A row that cannot be measured is not evidence that the tag still fits.
    let unmeasurable = cukta_edition_release_fit_after_measure(fitted, None);
    assert_eq!(unmeasurable.key, Some(key));
    assert!(!unmeasurable.fits);
    assert!(!unmeasurable.shows_release_tag(key));

    // Nor is a measurement that says it does not.
    assert!(!cukta_edition_release_fit_after_measure(fitted, Some(false)).fits);

    // A measurement taken while no layout is current cannot produce a fit, so
    // a measure racing the page's teardown cannot leave a reusable verdict.
    let unmounted = cukta_edition_release_fit_unmounted();
    assert!(unmounted.key.is_none());
    assert!(!unmounted.fits);
    assert!(!cukta_edition_release_fit_after_measure(unmounted, Some(true)).fits);
    assert!(!unmounted.shows_release_tag(key));

    // And a genuine fit in the current layout is recorded.
    let refitted = cukta_edition_release_fit_after_measure(unmeasurable, Some(true));
    assert!(refitted.shows_release_tag(key));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_edition_release_fit_only_the_newest_measurement_may_write() {
    let key = CuktaEditionLayoutKey {
        uses_autohide: false,
        visible: true,
    };
    let current = new!(CuktaEditionReleaseFit {
        key: Some(key),
        fits: false,
    });
    let held = CuktaEditionFitClaim::new();
    let superseded = CuktaEditionFitClaim::new();

    // A claim is the claim it was issued as, however it is carried around.
    assert_eq!(held, held.clone());
    // Two claims taken separately are never the same claim, which is what a
    // measurement's result is judged on.
    assert_ne!(held, superseded);

    // The measurement the state is waiting for may write.
    assert!(cukta_edition_release_fit_accepts_result(
        current,
        Some(key),
        &held,
        &held
    ));

    // One that a later measurement has superseded may not, in either direction:
    // neither an older narrow verdict landing after a newer wide one, nor an
    // older wide verdict landing after a newer narrow one. The layout key is
    // identical in both, so the claim is demonstrably what separates them.
    assert!(!cukta_edition_release_fit_accepts_result(
        current,
        Some(key),
        &superseded,
        &held
    ));
    assert!(!cukta_edition_release_fit_accepts_result(
        current,
        Some(key),
        &held,
        &superseded
    ));

    // Leaving the page takes a claim of its own, so a measurement issued before
    // it cannot write afterwards even though the layout it measured and the
    // layout entered again are indistinguishable.
    let after_unmount = cukta_edition_release_fit_unmounted();
    let after_abandon = CuktaEditionFitClaim::new();
    assert!(!cukta_edition_release_fit_accepts_result(
        after_unmount,
        Some(key),
        &held,
        &after_abandon
    ));
    let entered_again = cukta_edition_release_fit_for_layout(after_unmount, key);
    assert!(!cukta_edition_release_fit_accepts_result(
        entered_again,
        Some(key),
        &held,
        &after_abandon
    ));

    // No run of later claims can produce one that an earlier, still-held claim
    // is mistaken for, so there is no length of session after which a stale
    // result would start being accepted.
    let mut latest = held.clone();
    for _ in 0..1_000 {
        latest = CuktaEditionFitClaim::new();
        assert_ne!(held, latest);
        assert!(!cukta_edition_release_fit_accepts_result(
            current,
            Some(key),
            &held,
            &latest
        ));
    }

    // A result that still holds the state's claim but describes a layout that
    // has since been left is refused as well, so neither check stands alone.
    let overlay = CuktaEditionLayoutKey {
        uses_autohide: true,
        visible: true,
    };
    assert!(!cukta_edition_release_fit_accepts_result(
        current,
        Some(overlay),
        &latest,
        &latest
    ));
    assert!(!cukta_edition_release_fit_accepts_result(
        current, None, &latest, &latest
    ));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_edition_header_link_points_at_the_vendored_commit() {
    let edition = jbotci_cll::cll_edition();

    // The header shows the release tag and nothing else, so the link and its
    // hover text are the only things tying that tag back to the exact vendored
    // commit and to the edition version the tag does not spell out.
    assert_eq!(
        cll_edition_commit_href(edition),
        format!("{}/commit/{}", edition.upstream_url, edition.commit)
    );

    let hover = cll_edition_commit_title(edition);
    for named in [
        &edition.title,
        &edition.version,
        &edition.upstream_url,
        &edition.release_tag,
        &edition.commit,
    ] {
        assert!(
            hover.contains(named.as_str()),
            "edition hover text {hover:?} should name {named:?}"
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_edition_header_link_tolerates_a_trailing_upstream_slash() {
    // `upstream_url` is copied verbatim out of `vendor/cll.VENDORED_FROM`, so a
    // re-vendor may well write it with a trailing slash.
    let edition = jbotci_cll::cll_edition()
        .clone()
        .with_data(data! { upstream_url: "https://example.test/cll/".to_owned() });

    assert_eq!(
        cll_edition_commit_href(&edition),
        format!("https://example.test/cll/commit/{}", edition.commit)
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_toc_hidden_button_opens_overlay_without_pinning() {
    let state = CuktaTocInteractionState {
        pinned: false,
        overlay_visible: false,
    };
    let button_state = cukta_toc_button_state(state.pinned, false, state.overlay_visible);

    assert_eq!(button_state, CuktaTocButtonState::Hidden);
    assert_eq!(
        cukta_toc_button_action(button_state),
        CuktaTocButtonAction::ShowOverlay
    );
    assert_eq!(
        cukta_toc_interaction_after_button_action(state, cukta_toc_button_action(button_state)),
        CuktaTocInteractionState {
            pinned: false,
            overlay_visible: true,
        }
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_toc_forced_visible_button_hides_overlay_without_changing_pin() {
    let state = CuktaTocInteractionState {
        pinned: true,
        overlay_visible: true,
    };
    let button_state = cukta_toc_button_state(state.pinned, true, state.overlay_visible);

    assert_eq!(button_state, CuktaTocButtonState::ForcedAutoHideVisible);
    assert_eq!(
        cukta_toc_button_action(button_state),
        CuktaTocButtonAction::HideOverlay
    );
    assert_eq!(
        cukta_toc_interaction_after_button_action(state, cukta_toc_button_action(button_state)),
        CuktaTocInteractionState {
            pinned: true,
            overlay_visible: false,
        }
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_toc_pinned_visible_button_unpins_and_keeps_overlay_visible() {
    let state = CuktaTocInteractionState {
        pinned: true,
        overlay_visible: false,
    };
    let button_state = cukta_toc_button_state(state.pinned, false, state.overlay_visible);

    assert_eq!(button_state, CuktaTocButtonState::PinnedVisible);
    assert_eq!(
        cukta_toc_button_action(button_state),
        CuktaTocButtonAction::Unpin
    );
    assert_eq!(
        cukta_toc_interaction_after_button_action(state, cukta_toc_button_action(button_state)),
        CuktaTocInteractionState {
            pinned: false,
            overlay_visible: true,
        }
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_toc_unpinned_visible_button_pins_and_returns_to_pinned_layout() {
    let state = CuktaTocInteractionState {
        pinned: false,
        overlay_visible: true,
    };
    let button_state = cukta_toc_button_state(state.pinned, false, state.overlay_visible);

    assert_eq!(button_state, CuktaTocButtonState::UnpinnedVisible);
    assert_eq!(
        cukta_toc_button_action(button_state),
        CuktaTocButtonAction::Pin
    );
    assert_eq!(
        cukta_toc_interaction_after_button_action(state, cukta_toc_button_action(button_state)),
        CuktaTocInteractionState {
            pinned: true,
            overlay_visible: false,
        }
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_toc_manual_expansion_survives_active_default_changes() {
    let state = CuktaTocExpansionState::default();
    assert!(!cukta_toc_node_expanded_with_default(
        "chapter-tour",
        false,
        &state
    ));

    let state = cukta_toc_expansion_with_node_state(&state, "chapter-tour", false, true);

    assert!(cukta_toc_node_expanded_with_default(
        "chapter-tour",
        false,
        &state
    ));
    assert!(cukta_toc_node_expanded_with_default(
        "chapter-tour",
        true,
        &state
    ));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_toc_default_matching_toggle_prunes_override() {
    let state = CuktaTocExpansionState::default();
    let state = cukta_toc_expansion_with_node_state(&state, "chapter-tour", false, true);
    let state = cukta_toc_expansion_with_node_state(&state, "chapter-tour", false, false);

    assert!(state.expanded.is_empty());
    assert!(state.collapsed.is_empty());
    assert!(!cukta_toc_node_expanded_with_default(
        "chapter-tour",
        false,
        &state
    ));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_jvozba_storage_reads_v0_json_items() {
    let raw = r#"
            [
              {"kind":"word","value":"cmene","indentLevel":2},
              {"kind":"rafsi","value":"vla","source":"valsi"}
            ]
        "#;

    let items = parse_vlacku_jvozba_items(raw);
    assert_eq!(
        items,
        vec![
            VlackuJvozbaItem {
                entry_index: None,
                kind: VlackuJvozbaItemKind::Word,
                value: "cmene".to_owned(),
                source: None,
                indent_level: 2,
            },
            VlackuJvozbaItem {
                entry_index: None,
                kind: VlackuJvozbaItemKind::FixedRafsi,
                value: "vla".to_owned(),
                source: Some("valsi".to_owned()),
                indent_level: 0,
            },
        ]
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_jvozba_storage_migrates_legacy_newline_items() {
    let items = parse_vlacku_jvozba_items("word\tcmene\nrafsi\tvla\nbad\tno\nword\t");

    assert_eq!(
        items,
        vec![
            VlackuJvozbaItem {
                entry_index: None,
                kind: VlackuJvozbaItemKind::Word,
                value: "cmene".to_owned(),
                source: None,
                indent_level: 0,
            },
            VlackuJvozbaItem {
                entry_index: None,
                kind: VlackuJvozbaItemKind::FixedRafsi,
                value: "vla".to_owned(),
                source: None,
                indent_level: 0,
            },
        ]
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_jvozba_storage_writes_v0_json_shape() {
    let raw = format_vlacku_jvozba_items(&[VlackuJvozbaItem {
        entry_index: None,
        kind: VlackuJvozbaItemKind::FixedRafsi,
        value: "vla".to_owned(),
        source: Some("valsi".to_owned()),
        indent_level: 1,
    }]);

    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&raw).expect("valid json"),
        serde_json::json!([
            {"kind":"rafsi","value":"vla","source":"valsi","indentLevel":1}
        ])
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_jvozba_storage_keeps_entry_selection_for_the_same_snapshot() {
    let item = VlackuJvozbaItem {
        entry_index: Some(EntryIndex(42)),
        kind: VlackuJvozbaItemKind::Word,
        value: ".onji".to_owned(),
        source: None,
        indent_level: 0,
    };
    let raw = format_vlacku_jvozba_items(std::slice::from_ref(&item));
    assert_eq!(parse_vlacku_jvozba_items(&raw), [item.clone()]);

    let mut old: serde_json::Value = serde_json::from_str(&raw).unwrap();
    old[0]["dictionarySnapshot"] = serde_json::json!("older snapshot");
    let raw = serde_json::to_string(&old).unwrap();
    assert_eq!(
        parse_vlacku_jvozba_items(&raw),
        [VlackuJvozbaItem {
            entry_index: None,
            ..item
        }]
    );
}

#[requires(true)]
#[ensures(true)]
fn render_vlacku_jvozba_pane_probe(open: bool) -> Element {
    let pane = use_signal(move || VlackuJvozbaPaneState {
        open,
        mode: VlackuJvozbaMode::Lujvo,
        items: vec![
            VlackuJvozbaItem {
                entry_index: None,
                kind: VlackuJvozbaItemKind::Word,
                value: "klama".to_owned(),
                source: None,
                indent_level: 0,
            },
            VlackuJvozbaItem {
                entry_index: None,
                kind: VlackuJvozbaItemKind::FixedRafsi,
                value: "kla".to_owned(),
                source: Some("klama".to_owned()),
                indent_level: 0,
            },
        ],
    });
    render_vlacku_jvozba_pane(pane, GentufaOrthography::Latin)
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_jvozba_closed_pane_renders_no_body_controls() {
    let mut closed = VirtualDom::new_with_props(render_vlacku_jvozba_pane_probe, false);
    closed.rebuild_in_place();
    let closed_html = dioxus::ssr::render(&closed);
    assert!(
        closed_html.contains("data-jvozba-toggle=\"1\""),
        "{closed_html}"
    );
    assert!(
        closed_html.contains("id=\"dictionary-jvozba-body\""),
        "{closed_html}"
    );
    assert!(
        !closed_html.contains("dictionary-jvozba-output"),
        "{closed_html}"
    );
    assert!(
        !closed_html.contains("dictionary-jvozba-clear"),
        "{closed_html}"
    );
    assert!(
        !closed_html.contains("dictionary-jvozba-list"),
        "{closed_html}"
    );
    assert!(!closed_html.contains("lujvo"), "{closed_html}");

    let mut open = VirtualDom::new_with_props(render_vlacku_jvozba_pane_probe, true);
    open.rebuild_in_place();
    let open_html = dioxus::ssr::render(&open);
    assert!(
        open_html.contains("dictionary-jvozba-output"),
        "{open_html}"
    );
    assert!(open_html.contains("dictionary-jvozba-clear"), "{open_html}");
    assert!(open_html.contains("dictionary-jvozba-list"), "{open_html}");
    assert!(
        open_html.contains("dictionary-jvozba-pane-item-row"),
        "{open_html}"
    );
    assert!(open_html.contains("lujvo"), "{open_html}");
    assert!(open_html.contains("klama"), "{open_html}");
}

#[requires(true)]
#[ensures(true)]
fn run_vlacku_jvozba_drag_probe() -> Element {
    let mut pane = use_signal(|| VlackuJvozbaPaneState {
        open: true,
        mode: VlackuJvozbaMode::Lujvo,
        items: vec![
            VlackuJvozbaItem {
                entry_index: None,
                kind: VlackuJvozbaItemKind::Word,
                value: "klama".to_owned(),
                source: None,
                indent_level: 0,
            },
            VlackuJvozbaItem {
                entry_index: None,
                kind: VlackuJvozbaItemKind::FixedRafsi,
                value: "kla".to_owned(),
                source: Some("klama".to_owned()),
                indent_level: 0,
            },
        ],
    });
    let mut drag = use_signal(|| None);

    // Drag 0 over 1 then cancel via dragend: preview clears and order stays.
    start_vlacku_jvozba_drag(&mut drag, 0);
    set_vlacku_jvozba_drag_target(&mut drag, 1);
    assert_eq!((*drag.read()).map(|state| state.target_index), Some(1));
    finish_vlacku_jvozba_drag(&mut drag);
    assert!(drag.read().is_none());
    assert_eq!(
        pane.read()
            .items
            .iter()
            .map(|item| item.value.as_str())
            .collect::<Vec<_>>(),
        vec!["klama", "kla"]
    );

    // Drop on the same index clears drag without changing order.
    start_vlacku_jvozba_drag(&mut drag, 0);
    commit_vlacku_jvozba_drag(&mut pane, &mut drag, 0);
    assert!(drag.read().is_none());
    assert_eq!(
        pane.read()
            .items
            .iter()
            .map(|item| item.value.as_str())
            .collect::<Vec<_>>(),
        vec!["klama", "kla"]
    );

    // Drop on a distinct receiving index moves the item and clears drag.
    start_vlacku_jvozba_drag(&mut drag, 0);
    commit_vlacku_jvozba_drag(&mut pane, &mut drag, 1);
    assert!(drag.read().is_none());
    assert_eq!(
        pane.read()
            .items
            .iter()
            .map(|item| item.value.as_str())
            .collect::<Vec<_>>(),
        vec!["kla", "klama"]
    );

    // Subsequent dragend after drop is a no-op.
    finish_vlacku_jvozba_drag(&mut drag);
    assert!(drag.read().is_none());
    assert_eq!(
        pane.read()
            .items
            .iter()
            .map(|item| item.value.as_str())
            .collect::<Vec<_>>(),
        vec!["kla", "klama"]
    );

    rsx! {}
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_jvozba_drag_commits_only_on_drop_and_clears_on_dragend() {
    let mut dom = VirtualDom::new(run_vlacku_jvozba_drag_probe);
    dom.rebuild_in_place();
}

#[requires(row_span > 0)]
#[ensures(ret.row == row)]
fn test_gentufa_block(
    row: usize,
    row_span: usize,
    marker_roles: &[ReferenceMarkerRole],
) -> GentufaBlock {
    new!(GentufaBlock {
        compound_kind: None,
        block_id: format!("test-{row}"),
        parent_block_id: None,
        node_ids: Vec::new(),
        label: "test".to_owned(),
        is_leaf: true,
        role: GentufaBlockRole::Normal,
        error_index: None,
        token_kind: None,
        ref_markers: marker_roles
            .iter()
            .enumerate()
            .map(|(index, role)| test_reference_marker(*role, index))
            .collect(),
        span: None,
        node_types: Vec::new(),
        ancestors: Vec::new(),
        col: 0,
        col_span: 1,
        row,
        row_span,
        color: "#ffffff".to_owned(),
        word_key: None,
        raw_text: "test".to_owned(),
        display_text: "test".to_owned(),
        glosses: Vec::new(),
        definition: None,
        tooltip: None,
    })
}

#[requires(true)]
#[ensures(ret.role == role)]
fn test_reference_marker(role: ReferenceMarkerRole, index: usize) -> ReferenceMarker {
    ReferenceMarker {
        role,
        kind: ReferenceMarkerKind::Reference,
        label: ReferenceLabel::new("b", WordKind::Gismu, occurrence(index + 1), None),
        sources: vec![new!(ReferenceMarkerSource::DiscourseEdge {
            edge: index,
            source_node: index,
            target_node: index + 1,
            display_word: "broda".to_owned(),
            lookup_word: "broda".to_owned(),
        })],
        tooltip: None,
    }
}

#[requires(value > 0)]
#[ensures(ret.is_some())]
fn occurrence(value: usize) -> Option<NonZeroUsize> {
    NonZeroUsize::new(value)
}

#[requires(true)]
#[ensures(true)]
fn test_reference_tooltip() -> ReferenceTooltip {
    new!(ReferenceTooltip {
        card: None,
        missing_word: Some("b".to_owned()),
        highlighted_places: Vec::new(),
        definition: Vec::new(),
        notes: Vec::new(),
        rows: Vec::new(),
    })
}

#[requires(!text.is_empty())]
#[ensures(ret.role == role)]
fn diagnostic_test_part(role: DiagnosticTextRole, text: &str) -> DiagnosticTextRenderPart {
    diagnostic_text_segment_render_parts(&[DiagnosticTextSegment::new(role, text.to_owned())])
        .into_iter()
        .next()
        .expect("single diagnostic segment renders to a part")
}

#[requires(true)]
#[ensures(true)]
fn has_css_class(class_name: &str, expected: &str) -> bool {
    class_name
        .split_whitespace()
        .any(|class_name| class_name == expected)
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_inputs_are_independent_for_every_mode() {
    let modes = [
        VlackuWebMode::Word,
        VlackuWebMode::Rafsi,
        VlackuWebMode::Sound,
        VlackuWebMode::Meaning,
    ];
    for initial_mode in modes {
        let initial = VlackuWebState {
            min_votes: Default::default(),
            mode: initial_mode,
            query: "initial input".to_owned(),
            count: 80,
            word_types: vec!["gismu".to_owned()],
        };
        let mut draft = VlackuDraftState::from_state(initial.clone());
        assert_eq!(draft.web_state(), initial);
        for mode in modes {
            let mut next = draft.select_mode(mode);
            assert_eq!(
                next.query,
                if mode == initial_mode {
                    "initial input"
                } else {
                    ""
                }
            );
            assert_eq!(next.count, VLACKU_WEB_DEFAULT_COUNT);
            assert_eq!(next.word_types, initial.word_types);
            next.query = format!("{mode:?} input");
            draft.apply_state(next);
        }
        for mode in modes {
            let next = draft.select_mode(mode);
            assert_eq!(next.query, format!("{mode:?} input"));
            draft.apply_state(next.clone());
            assert_eq!(draft.web_state(), next);
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_navigation_restores_only_the_active_input() {
    let mut draft = VlackuDraftState::from_state(VlackuWebState {
        query: "klama".to_owned(),
        ..VlackuWebState::default()
    });
    let mut rafsi = draft.select_mode(VlackuWebMode::Rafsi);
    rafsi.query = "kla".to_owned();
    draft.apply_state(rafsi.clone());
    let word_url = vlacku_web_url(
        "",
        &VlackuWebState {
            query: "blanu".to_owned(),
            count: 40,
            word_types: vec!["gismu".to_owned()],
            ..VlackuWebState::default()
        },
    );
    let location = jbotci_route_from_href("", &word_url).expect("word route");
    let WebRoute::Vlacku(word) = location.web_route.clone() else {
        panic!("expected a dictionary route");
    };
    draft.apply_state(word.clone());
    assert_eq!(draft.web_state(), word);
    assert_eq!(draft.select_mode(VlackuWebMode::Rafsi).query, "kla");
    draft.apply_state(rafsi);
    assert_eq!(draft.web_state().query, "kla");
    assert_eq!(draft.select_mode(VlackuWebMode::Word).query, "blanu");
    draft.apply_state(word.clone());
    assert_eq!(draft.web_state(), word);

    let mut cleared = draft.web_state();
    cleared.query.clear();
    draft.apply_state(cleared);
    draft.apply_state(draft.select_mode(VlackuWebMode::Rafsi));
    assert!(draft.select_mode(VlackuWebMode::Word).query.is_empty());

    let reloaded = VlackuDraftState::from_state(word.clone());
    assert_eq!(reloaded.web_state(), word);
    assert!(reloaded.select_mode(VlackuWebMode::Rafsi).query.is_empty());
}

/// The router test uses the real route model and mounts only its notification probe.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct VlackuHistoryTestRoute {
    location: JbotciRoute,
}

impl FromStr for VlackuHistoryTestRoute {
    type Err = JbotciRouteParseError;

    #[requires(true)]
    #[ensures(true)]
    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        raw.parse().map(|location| Self { location })
    }
}

impl fmt::Display for VlackuHistoryTestRoute {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.location, formatter)
    }
}

impl Routable for VlackuHistoryTestRoute {
    const SITE_MAP: &'static [dioxus::router::SiteMapSegment] = JbotciRoute::SITE_MAP;

    #[requires(true)]
    #[ensures(true)]
    fn render(&self, level: usize) -> Element {
        if level == 0 {
            rsx! { VlackuHistoryProbe { route: self.clone() } }
        } else {
            rsx! {}
        }
    }
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
#[component]
fn VlackuHistoryProbe(route: VlackuHistoryTestRoute) -> Element {
    let pending = use_signal(PendingLocalRouteWrites::default);
    let navigator_slot = consume_context::<Rc<Cell<Option<Navigator>>>>();
    let pending_slot = consume_context::<Rc<Cell<Option<Signal<PendingLocalRouteWrites>>>>>();
    let route_navigator = navigator();
    let push_route = use_callback(move |target| {
        push_vlacku_route(route_navigator, pending, target);
    });
    let push_slot = consume_context::<Rc<Cell<Option<Callback<JbotciRoute>>>>>();
    navigator_slot.set(Some(route_navigator));
    pending_slot.set(Some(pending));
    push_slot.set(Some(push_route));
    rsx! { "{route}" }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_url_push_notifies_the_router_before_history_navigation() {
    let navigator_slot = Rc::new(Cell::new(None::<Navigator>));
    let pending_slot = Rc::new(Cell::new(None::<Signal<PendingLocalRouteWrites>>));
    let push_slot = Rc::new(Cell::new(None::<Callback<JbotciRoute>>));
    let history: Rc<dyn History> = Rc::new(dioxus::history::MemoryHistory::with_initial_path(
        "/vlacku/klama",
    ));
    let mut dom = VirtualDom::new(|| rsx! { Router::<VlackuHistoryTestRoute> {} })
        .with_root_context(history.clone())
        .with_root_context(navigator_slot.clone())
        .with_root_context(pending_slot.clone())
        .with_root_context(push_slot.clone());
    dom.rebuild_in_place();
    assert_eq!(dioxus::ssr::render(&dom), "/vlacku/klama");
    let navigator = navigator_slot.get().expect("mounted router");
    let mut pending = pending_slot.get().expect("mounted pending writes");
    let push_route = push_slot.get().expect("mounted route callback");
    let mut current = parse_test_route("", "/vlacku/klama");

    for query in ["melbi", "blanu"] {
        let target = JbotciRoute::from_web_route(
            WebRoute::Vlacku(VlackuWebState {
                query: query.to_owned(),
                ..VlackuWebState::default()
            }),
            false,
        );
        let WebRoute::Vlacku(state) = &target.web_route else {
            panic!("expected a dictionary route");
        };
        schedule_vlacku_url_push(push_route, &current, state, None);
        dom.render_immediate_to_vec();
        assert_eq!(dioxus::ssr::render(&dom), target.to_string());
        assert_eq!(history.current_route(), target.to_string());
        assert!(dom.in_scope(ScopeId::ROOT, || {
            pending.with_mut(|pending| pending.consume(&target))
        }));
        current = target;
    }

    dom.in_scope(ScopeId::ROOT, || navigator.go_back());
    dom.render_immediate_to_vec();
    assert_eq!(dioxus::ssr::render(&dom), "/vlacku/melbi");
    assert_eq!(history.current_route(), "/vlacku/melbi");
    assert!(pending.peek().routes.is_empty());

    dom.in_scope(ScopeId::ROOT, || navigator.go_forward());
    dom.render_immediate_to_vec();
    assert_eq!(dioxus::ssr::render(&dom), "/vlacku/blanu");
    assert_eq!(history.current_route(), "/vlacku/blanu");
    assert!(pending.peek().routes.is_empty());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_vote_filter_keyboard_has_bounded_stops_and_leaves_other_keys_alone() {
    let filter = VlackuVoteFilter::default();
    for (key, expected) in [
        (Key::ArrowUp, Some(2)),
        (Key::ArrowDown, Some(0)),
        (Key::PageUp, Some(6)),
        (Key::PageDown, Some(-4)),
        (Key::Home, None),
        (Key::End, Some(20)),
    ] {
        assert_eq!(
            vote_filter_key(filter, key)
                .expect("handled key")
                .as_search_min_votes(),
            expected
        );
    }
    for key in [
        Key::Tab,
        Key::ArrowLeft,
        Key::ArrowRight,
        Key::Character("5".to_owned()),
    ] {
        assert!(vote_filter_key(filter, key).is_none());
    }
    assert_eq!(vote_filter_value_text(filter), "at least +1 vote");
    assert_eq!(vote_filter_display_text(filter), "+1");
    assert_eq!(
        vote_filter_value_text(new!(jbotci_web_core::VlackuVoteFilter::Any)),
        "any number of votes"
    );
    assert_eq!(
        vote_filter_aria_now(new!(jbotci_web_core::VlackuVoteFilter::Any)),
        -11
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_vote_filter_control_and_state_share_one_value() {
    let draft_slot = Rc::new(Cell::new(None::<Signal<VlackuDraftState>>));
    let committed_slot = Rc::new(Cell::new(None::<Signal<VlackuWebState>>));
    let mut dom = VirtualDom::new(|| {
        let draft_slot = consume_context::<Rc<Cell<Option<Signal<VlackuDraftState>>>>>();
        let committed_slot = consume_context::<Rc<Cell<Option<Signal<VlackuWebState>>>>>();
        let committed = use_signal(|| VlackuWebState {
            query: "lojbangirzu".to_owned(),
            count: 80,
            ..VlackuWebState::default()
        });
        let draft = use_signal(|| VlackuDraftState::from_state(committed.read().clone()));
        draft_slot.set(Some(draft));
        committed_slot.set(Some(committed));
        let state = draft.read().web_state();
        let controls = VlackuControlsState::use_new();
        render_vlacku_controls(
            draft,
            committed,
            controls,
            &state,
            &vlacku_word_type_options(&state.word_types),
        )
    })
    .with_root_context(draft_slot.clone())
    .with_root_context(committed_slot.clone());
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    assert!(
        html.find("class=\"vote-filter\"").unwrap()
            < html.find("class=\"word-type-grid\"").unwrap()
    );
    for text in [
        "role=\"spinbutton\"",
        "aria-valuemin=\"-11\"",
        "aria-valuemax=\"20\"",
        "aria-valuenow=\"1\"",
        "aria-valuetext=\"at least +1 vote\"",
        "aria-labelledby=\"vlacku-vote-filter-caption\"",
    ] {
        assert!(html.contains(text), "{text}: {html}");
    }
    let mut draft = draft_slot.get().expect("mounted draft");
    let mut committed = committed_slot.get().expect("mounted committed state");
    dom.in_scope(ScopeId::ROOT, || {
        set_vlacku_vote_filter(&mut draft, &mut committed, VlackuVoteFilter::default())
    });
    dom.render_immediate_to_vec();
    assert_eq!(committed.read().count, 80);
    assert_eq!(draft.read().web_state(), *committed.read());
    for filter in [
        new!(jbotci_web_core::VlackuVoteFilter::Any),
        new!(jbotci_web_core::VlackuVoteFilter::AtLeast { votes: 20 }),
    ] {
        dom.in_scope(ScopeId::ROOT, || {
            set_vlacku_vote_filter(&mut draft, &mut committed, filter)
        });
        dom.render_immediate_to_vec();
        assert_eq!(draft.read().web_state(), *committed.read());
        assert_eq!(committed.read().count, VLACKU_WEB_DEFAULT_COUNT);
        assert_eq!(committed.read().query, "lojbangirzu");
        assert_eq!(committed.read().min_votes, filter);
        assert_eq!(
            draft.read().select_mode(VlackuWebMode::Sound).min_votes,
            filter
        );
        let html = dioxus::ssr::render(&dom);
        let class = if filter.as_search_min_votes().is_none() {
            "is-decrease"
        } else {
            "is-increase"
        };
        let button = html
            .split(&format!("class=\"vote-filter-step {class}\""))
            .nth(1)
            .expect("step button")
            .split('>')
            .next()
            .unwrap();
        assert!(button.contains("disabled"), "{button}");
    }
}

/// What a rendered controls test starts from.
#[invariant(true)]
#[derive(Clone)]
struct VlackuControlsFixture {
    layout: VlackuControlsLayout,
    filters_open: bool,
    state: VlackuWebState,
}

/// The HTML of the vlacku controls in the given layout.
#[requires(true)]
#[ensures(ret.contains("class=\"dictionary-form\""))]
fn render_vlacku_controls_fixture(fixture: VlackuControlsFixture) -> String {
    let mut dom = VirtualDom::new(|| {
        let fixture = consume_context::<VlackuControlsFixture>();
        let committed = use_signal({
            let state = fixture.state.clone();
            move || state
        });
        let draft = use_signal(|| VlackuDraftState::from_state(committed.read().clone()));
        let controls = VlackuControlsState {
            layout: use_signal(move || fixture.layout),
            filters_open: use_signal(move || fixture.filters_open),
        };
        let state = draft.read().web_state();
        render_vlacku_controls(
            draft,
            committed,
            controls,
            &state,
            &vlacku_word_type_options(&state.word_types),
        )
    })
    .with_root_context(fixture);
    dom.rebuild_in_place();
    dioxus::ssr::render(&dom)
}

/// The live controls and the hidden probes, which come after them in the form.
#[requires(true)]
#[ensures(true)]
fn split_vlacku_controls_html(html: &str) -> (&str, &str) {
    html.split_once("<div class=\"vlacku-controls-probes\"")
        .expect("the form renders its fit probes")
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_controls_layout_resolver_prefers_single_row_then_split_rows_then_compact() {
    use VlackuControlsLayout::{Compact, SingleRow, SplitRows};
    assert_eq!(
        vlacku_controls_layout_from_probe_fits(|layout| layout == SingleRow),
        SingleRow
    );
    // The widest candidate that fits wins, even when a narrower one fits too.
    assert_eq!(vlacku_controls_layout_from_probe_fits(|_| true), SingleRow);
    assert_eq!(
        vlacku_controls_layout_from_probe_fits(|layout| layout == SplitRows),
        SplitRows
    );
    assert_eq!(vlacku_controls_layout_from_probe_fits(|_| false), Compact);
    // `Compact` has no probe and is what is left, so it is never what is asked.
    assert_eq!(
        vlacku_controls_layout_from_probe_fits(|layout| layout == Compact),
        Compact
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_controls_layout_from_metrics_compares_exactly() {
    use VlackuControlsLayout::{Compact, SingleRow, SplitRows};
    let metrics = |available_width, single_row, split_rows| {
        try_new!(VlackuControlsMetrics {
            available_width: available_width,
            single_row_required_width: single_row,
            split_rows_required_width: split_rows,
        })
        .expect("positive finite widths")
    };
    // A probe that needs exactly what there is fits.
    assert_eq!(
        vlacku_controls_layout_from_metrics(metrics(688.0, 688.0, 340.0)),
        SingleRow
    );
    // Part of a pixel short is not a fit: nothing is rounded or tolerated.
    assert_eq!(
        vlacku_controls_layout_from_metrics(metrics(687.99, 688.0, 340.0)),
        SplitRows
    );
    assert_eq!(
        vlacku_controls_layout_from_metrics(metrics(340.0, 688.0, 340.0)),
        SplitRows
    );
    assert_eq!(
        vlacku_controls_layout_from_metrics(metrics(339.99, 688.0, 340.0)),
        Compact
    );
    // A layout is never chosen because a width is missing: widths that are not
    // measurements are not metrics at all.
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(
            try_new!(VlackuControlsMetrics {
                available_width: bad,
                single_row_required_width: 688.0,
                split_rows_required_width: 340.0,
            })
            .is_err()
        );
        assert!(
            try_new!(VlackuControlsMetrics {
                available_width: 340.0,
                single_row_required_width: bad,
                split_rows_required_width: 340.0,
            })
            .is_err()
        );
        assert!(
            try_new!(VlackuControlsMetrics {
                available_width: 340.0,
                single_row_required_width: 688.0,
                split_rows_required_width: bad,
            })
            .is_err()
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_controls_layout_change_closes_the_dropdown_when_compact_is_left() {
    use VlackuControlsLayout::{Compact, SingleRow, SplitRows};
    let slot = Rc::new(Cell::new(None::<VlackuControlsState>));
    let mut dom = VirtualDom::new(|| {
        let slot = consume_context::<Rc<Cell<Option<VlackuControlsState>>>>();
        slot.set(Some(VlackuControlsState::use_new()));
        rsx! {}
    })
    .with_root_context(slot.clone());
    dom.rebuild_in_place();
    let controls = slot.get().expect("mounted controls state");
    dom.in_scope(ScopeId::ROOT, || {
        update_vlacku_controls_layout(controls, Compact);
        let mut open = controls.filters_open;
        open.set(true);
        // Measuring again and finding the same layout leaves the dropdown alone.
        update_vlacku_controls_layout(controls, Compact);
        assert!(*controls.filters_open.peek());
        update_vlacku_controls_layout(controls, SplitRows);
        assert_eq!(*controls.layout.peek(), SplitRows);
        assert!(!*controls.filters_open.peek());
        open.set(true);
        update_vlacku_controls_layout(controls, SingleRow);
        assert!(!*controls.filters_open.peek());
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_dropdown_is_open_only_in_the_compact_layout() {
    let slot = Rc::new(Cell::new(None::<VlackuControlsState>));
    let mut dom = VirtualDom::new(|| {
        let slot = consume_context::<Rc<Cell<Option<VlackuControlsState>>>>();
        slot.set(Some(VlackuControlsState::use_new()));
        rsx! {}
    })
    .with_root_context(slot.clone());
    dom.rebuild_in_place();
    let controls = slot.get().expect("mounted controls state");
    dom.in_scope(ScopeId::ROOT, || {
        let mut open = controls.filters_open;
        let mut layout = controls.layout;
        assert!(!controls.dropdown_is_open());
        // A flag left set in a layout that has no dropdown opens nothing.
        open.set(true);
        for other in [
            VlackuControlsLayout::SingleRow,
            VlackuControlsLayout::SplitRows,
        ] {
            layout.set(other);
            assert!(!controls.dropdown_is_open());
        }
        layout.set(VlackuControlsLayout::Compact);
        assert!(controls.dropdown_is_open());
        controls.close_filters();
        assert!(!controls.dropdown_is_open());
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_filters_changed_follows_the_defaults() {
    let default = VlackuWebState::default();
    assert!(!vlacku_filters_changed(&default));
    assert!(vlacku_filters_changed(&VlackuWebState {
        min_votes: new!(jbotci_web_core::VlackuVoteFilter::Any),
        ..default.clone()
    }));
    assert!(vlacku_filters_changed(&VlackuWebState {
        word_types: vec!["gismu".to_owned()],
        ..default
    }));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_controls_render_one_live_copy_and_probes_without_ids() {
    for layout in [
        VlackuControlsLayout::SingleRow,
        VlackuControlsLayout::SplitRows,
        VlackuControlsLayout::Compact,
    ] {
        let html = render_vlacku_controls_fixture(VlackuControlsFixture {
            layout,
            filters_open: false,
            state: VlackuWebState::default(),
        });
        let (live, probes) = split_vlacku_controls_html(&html);
        assert!(
            live.contains(&format!("class=\"dictionary-controls {}\"", layout.class())),
            "{layout:?}: {live}"
        );
        // The mode selector is one labelled group of four pressed-state buttons.
        assert_eq!(
            live.matches("role=\"group\" aria-label=\"Dictionary search mode\"")
                .count(),
            1
        );
        assert_eq!(live.matches("aria-pressed=").count(), 4);
        assert_eq!(live.matches("aria-pressed=\"true\"").count(), 1);
        assert_eq!(live.matches("data-label=").count(), 4);
        // The two bracket groups.
        assert!(live.contains("mode-toggle-subgroup is-similar"));
        assert!(live.contains("mode-toggle-subgroup is-exact"));
        // Ids stay unique: only the live copy has any.
        assert_eq!(live.matches("id=\"vlacku-vote-filter-caption\"").count(), 1);
        assert_eq!(live.matches("id=\"vlacku-filter-panel\"").count(), 1);
        assert_eq!(live.matches("aria-labelledby=").count(), 1);
        assert!(!probes.contains(" id=\""), "{probes}");
        assert!(!probes.contains("aria-labelledby"), "{probes}");
        assert!(probes.contains("aria-hidden=\"true\""));
        // Both measured candidates have a probe, and the layout that needs no
        // width has none.
        assert!(probes.contains("vlacku-controls-probe is-single-row"));
        assert!(probes.contains("vlacku-controls-probe is-split-rows"));
        assert!(!probes.contains("is-compact"));
        // The elements are in the order they are shown in, so that tabbing
        // follows what is on screen: the stepper first in the row layouts, the
        // word types first in the dropdown. The Filters button is there for the
        // compact layout only.
        assert_eq!(
            live.find("class=\"vote-filter\"").unwrap()
                < live.find("class=\"word-type-grid\"").unwrap(),
            !layout.is_compact()
        );
        assert_eq!(
            live.contains("class=\"vote-filter-divider\""),
            !layout.is_compact()
        );
        assert_eq!(
            live.contains("class=\"filters-button\""),
            layout.is_compact()
        );
        // Closed, the panel has no open mark.
        assert!(!live.contains("is-open"));
        // Dismissal is by listeners on the document, not by an element laid over
        // the page.
        assert!(!live.contains("scrim"));
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_filters_button_reports_state_and_hidden_changes() {
    let render = |filters_open, state| {
        let html = render_vlacku_controls_fixture(VlackuControlsFixture {
            layout: VlackuControlsLayout::Compact,
            filters_open,
            state,
        });
        split_vlacku_controls_html(&html).0.to_owned()
    };
    let default = VlackuWebState::default();
    let closed = render(false, default.clone());
    assert!(closed.contains("aria-label=\"Filters\""), "{closed}");
    assert!(closed.contains("aria-expanded=\"false\""));
    assert!(closed.contains("aria-controls=\"vlacku-filter-panel\""));
    assert!(!closed.contains("filters-badge"));
    assert!(!closed.contains("is-open"));

    let open = render(true, default.clone());
    assert!(open.contains("aria-expanded=\"true\""));
    assert!(open.contains("dictionary-filter-panel is-open"));
    assert!(!open.contains("scrim"));

    // A filter that is not at its default is hidden in the dropdown, so the
    // button says so, by a badge and by its accessible name.
    for changed in [
        VlackuWebState {
            min_votes: new!(jbotci_web_core::VlackuVoteFilter::Any),
            ..default.clone()
        },
        VlackuWebState {
            word_types: vec!["lujvo".to_owned()],
            ..default.clone()
        },
    ] {
        let html = render(false, changed);
        assert!(html.contains("aria-label=\"Filters (changed)\""), "{html}");
        assert!(html.contains("filters-badge"));
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_open_flag_does_not_open_the_panel_outside_compact() {
    for layout in [
        VlackuControlsLayout::SingleRow,
        VlackuControlsLayout::SplitRows,
    ] {
        let html = render_vlacku_controls_fixture(VlackuControlsFixture {
            layout,
            filters_open: true,
            state: VlackuWebState::default(),
        });
        let live = split_vlacku_controls_html(&html).0;
        assert!(!live.contains("is-open"), "{live}");
        // Dismissal is by listeners on the document, not by an element laid over
        // the page.
        assert!(!live.contains("scrim"));
        assert!(!live.contains("filters-button"));
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_empty_vote_filter_probe_reaches_the_typed_notice() {
    let eligibility = vlacku_semantic_entry_eligibility(&VlackuWebState::default());
    let index = eligibility
        .without_vote_filter
        .difference(&eligibility.eligible)
        .next()
        .copied()
        .expect("entry hidden by votes");
    let json = serde_json::json!({ "hits": [], "voteFilterProbe": { "id": index, "score": 0.9 }, "message": null }).to_string();
    let (hits, message, failed) = parse_vlacku_semantic_search_json(&json, false);
    assert!(!failed);
    assert_eq!(hits.len(), 1);
    let result = jbotci_web_core::build_vlacku_semantic_web_result_with_loading(
        &VlackuWebState {
            mode: VlackuWebMode::Meaning,
            query: "test".to_owned(),
            ..VlackuWebState::default()
        },
        &hits,
        message,
        false,
    );
    assert!(result.cards.is_empty());
    assert!(result.hidden_by_vote_filter);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[requires(true)]
#[ensures(true)]
fn native_vlacku_wrapper_filters_before_the_ranking_limit() {
    use jbotci_embeddings::DictionarySemanticHit;
    let count = 20;
    for state in [
        VlackuWebState {
            mode: VlackuWebMode::Meaning,
            min_votes: new!(jbotci_web_core::VlackuVoteFilter::AtLeast { votes: 20 }),
            ..VlackuWebState::default()
        },
        VlackuWebState {
            mode: VlackuWebMode::Meaning,
            min_votes: new!(jbotci_web_core::VlackuVoteFilter::Any),
            word_types: vec!["gismu".to_owned()],
            ..VlackuWebState::default()
        },
    ] {
        let eligibility = jbotci_web_core::vlacku_semantic_entry_eligibility(&state);
        let rejected = (0..)
            .filter(|id| !eligibility.eligible.contains(id))
            .take(count + 1);
        let admitted = eligibility
            .eligible
            .iter()
            .copied()
            .take(count + 1)
            .collect::<Vec<_>>();
        assert_eq!(admitted.len(), count + 1);
        let ranked = rejected.chain(admitted.iter().copied()).collect::<Vec<_>>();
        let mut calls = 0;
        let json = native_embedding_vlacku_search_json(
            |query, limit, allowed| {
                calls += 1;
                assert_eq!(query, "deterministic query");
                Ok(ranked
                    .iter()
                    .copied()
                    .filter(|id| allowed(*id))
                    .take(limit)
                    .map(|entry_index| DictionarySemanticHit {
                        entry_index,
                        score: 0.5,
                    })
                    .collect())
            },
            "deterministic query",
            count + 1,
            Some(&eligibility),
        )
        .expect("native wrapper result");
        assert_eq!(calls, 1);
        let response: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(
            response["hits"]
                .as_array()
                .unwrap()
                .iter()
                .map(|hit| hit["id"].as_u64().unwrap() as usize)
                .collect::<Vec<_>>(),
            admitted
        );
        assert!(response["voteFilterProbe"].is_null());
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn embedding_corpus_states_remain_independent_in_status() {
    let state = embedding_settings_from_json(
        r#"{"status":"needs-update","corpora":{"vlacku-en":"stale","cukta-cll":"verified-current"}}"#,
        "",
        &preferred_embedding_model_key(),
    );
    assert_eq!(state.corpora["vlacku-en"], EmbeddingCorpusState::Stale);
    assert_eq!(
        state.corpora["cukta-cll"],
        EmbeddingCorpusState::VerifiedCurrent
    );
    let state = embedding_settings_from_json(
        r#"{"status":"needs-update","corpora":{"vlacku-en":"unknown","cukta-cll":"verified-current"}}"#,
        "",
        &preferred_embedding_model_key(),
    );
    assert_eq!(state.corpora["vlacku-en"], EmbeddingCorpusState::Stale);
    assert_eq!(
        state.corpora["cukta-cll"],
        EmbeddingCorpusState::VerifiedCurrent
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn embedding_partial_success_uses_one_ready_sentence() {
    let sentence = |dictionary: &str, cll: &str| {
        let state = embedding_settings_from_json(
            &embedding_owner_status_json("ready", "outdated", dictionary, cll, true),
            "",
            &preferred_embedding_model_key(),
        );
        embedding_partial_ready_detail(&state.corpora)
    };
    assert_eq!(
        sentence("verified-current", "absent"),
        Some(EMBEDDING_DICTIONARY_READY_DETAIL)
    );
    assert_eq!(
        sentence("verified-current", "stale"),
        Some(EMBEDDING_DICTIONARY_READY_DETAIL)
    );
    assert_eq!(
        sentence("absent", "verified-current"),
        Some(EMBEDDING_CLL_READY_DETAIL)
    );
    assert_eq!(
        sentence("stale", "verified-current"),
        Some(EMBEDDING_CLL_READY_DETAIL)
    );
    assert_eq!(sentence("verified-current", "verified-current"), None);
    assert_eq!(sentence("verified-current", "downloading"), None);
    assert_eq!(sentence("downloading", "verified-current"), None);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn embedding_partial_failure_keeps_the_advice_and_reason() {
    let error = "interrupted download";
    #[cfg(not(target_arch = "wasm32"))]
    let model = F2LLM_NATIVE_0_6B_MODEL_KEY;
    #[cfg(target_arch = "wasm32")]
    let model = F2LLM_330M_MODEL_KEY;
    #[cfg(not(target_arch = "wasm32"))]
    let key = format!("jbotci.embedding-setup-failure.{model}");
    #[cfg(not(target_arch = "wasm32"))]
    storage_set(&key, error);
    let json = serde_json::json!({
        "selectedModelKey": model,
        "effectiveModelKey": model,
        "status": "needs-update",
        "detail": "old detail",
        "lastSetupFailure": error,
        "corpora": {
            "vlacku-en": "verified-current",
            "cukta-cll": "stale"
        }
    });
    let mut state = EmbeddingSettingsState {
        generation: 5,
        phase: EmbeddingSettingsPhase::ManualSetup,
        corpora: std::collections::BTreeMap::from([(
            EMBEDDING_CORPUS_VLACKU.to_owned(),
            EmbeddingCorpusState::Stale,
        )]),
        ..EmbeddingSettingsState::default()
    };
    let token = new!(EmbeddingRunToken {
        generation: 5,
        phase: EmbeddingSettingsPhase::ManualSetup,
    });
    assert!(accept_embedding_final(
        &mut state,
        token,
        &json.to_string(),
        Some(error),
    ));
    #[cfg(not(target_arch = "wasm32"))]
    storage_set(&key, "");
    assert_eq!(state.detail, "Dictionary ready. Press Update for the CLL.");
    assert_eq!(state.last_setup_failure.as_deref(), Some(error));
    assert_eq!(
        state.corpora.get(EMBEDDING_CORPUS_VLACKU),
        Some(&EmbeddingCorpusState::VerifiedCurrent)
    );
    assert_eq!(
        state.corpora.get(EMBEDDING_CORPUS_CUKTA),
        Some(&EmbeddingCorpusState::Stale)
    );
    assert_ne!(
        state.corpora.get(EMBEDDING_CORPUS_VLACKU),
        Some(&EmbeddingCorpusState::Stale)
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[requires(true)]
#[ensures(true)]
fn desktop_embedding_refresh_keeps_the_failure_for_the_same_model() {
    let model = F2LLM_NATIVE_160M_MODEL_KEY;
    let key = format!("jbotci.embedding-setup-failure.{model}");
    let reason = "Could not read remote catalog: HTTP 503.";
    let mut json = serde_json::json!({
        "selectedModelKey": model,
        "effectiveModelKey": model,
        "status": "ready",
        "detail": "Native embeddings are ready for semantic search.",
        "corpora": {
            "vlacku-en": "verified-current",
            "cukta-cll": "verified-current"
        }
    });
    storage_set(&key, reason);
    let mut state = EmbeddingSettingsState::default();
    let refresh = begin_embedding_run(&mut state, EmbeddingSettingsPhase::Refresh).unwrap();
    assert!(accept_embedding_final(
        &mut state,
        refresh,
        &json.to_string(),
        None
    ));
    storage_set(&key, "");
    assert_eq!(state.effective_model_key, model);
    assert_eq!(state.status, "ready");
    assert_eq!(
        state.detail,
        "Native embeddings are ready for semantic search."
    );
    assert_eq!(state.last_setup_failure.as_deref(), Some(reason));
    json["status"] = serde_json::json!("needs-update");
    json["corpora"]["cukta-cll"] = serde_json::json!("stale");
    let failed_setup =
        begin_embedding_run(&mut state, EmbeddingSettingsPhase::ManualSetup).unwrap();
    assert!(accept_embedding_final(
        &mut state,
        failed_setup,
        &json.to_string(),
        Some(reason)
    ));
    assert_eq!(state.last_setup_failure, None);
    assert_eq!(state.detail, "Dictionary ready. Press Update for the CLL.");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[requires(true)]
#[ensures(true)]
fn desktop_catalog_503_keeps_availability_and_shows_retry_guidance() {
    use jbotci_embeddings::{EmbeddingError, SetupProgressPhase};

    let model = F2LLM_NATIVE_80M_MODEL_KEY;
    let error = EmbeddingError::Http {
        message: "failed to fetch `http://127.0.0.1:8080/catalog.json`: http status: 503"
            .to_owned(),
    };
    let cause = error.to_string();
    let mut in_index_download = false;
    for phase in [
        SetupProgressPhase::ResolvingPaths,
        SetupProgressPhase::ValidatingModel,
        SetupProgressPhase::ValidatingIndex,
        SetupProgressPhase::DownloadingIndex,
        SetupProgressPhase::Error,
    ] {
        update_native_index_download_phase(&mut in_index_download, phase);
    }
    assert!(in_index_download);

    let key = format!("jbotci.embedding-setup-failure.{model}");
    let saved = native_embedding_record_setup_failure(model, &cause, in_index_download);
    let availability = "Native embeddings are ready for semantic search.";
    let status_json = serde_json::json!({
        "selectedModelKey": model,
        "effectiveModelKey": model,
        "status": "ready",
        "detail": availability,
        "corpora": {
            "vlacku-en": "verified-current",
            "cukta-cll": "verified-current"
        }
    });
    let mut state = EmbeddingSettingsState::default();
    let setup = begin_embedding_run(&mut state, EmbeddingSettingsPhase::ManualSetup).unwrap();
    assert!(accept_embedding_final(
        &mut state,
        setup,
        &status_json.to_string(),
        Some(&saved),
    ));
    let (html, _) = super::page_find_view_tests::settings_view_case(
        "",
        DialectSettings::default(),
        super::page_find_view_tests::default_dialect_editor(),
        state.clone(),
    );
    let mut refreshed = EmbeddingSettingsState::default();
    let refresh = begin_embedding_run(&mut refreshed, EmbeddingSettingsPhase::Refresh).unwrap();
    assert!(accept_embedding_final(
        &mut refreshed,
        refresh,
        &status_json.to_string(),
        None,
    ));

    let mut fallback_download = false;
    for phase in [
        SetupProgressPhase::ResolvingPaths,
        SetupProgressPhase::DownloadingIndex,
        SetupProgressPhase::Indexing,
        SetupProgressPhase::ValidatingModel,
        SetupProgressPhase::Error,
    ] {
        update_native_index_download_phase(&mut fallback_download, phase);
    }
    assert!(!fallback_download);

    let mut download_validation = false;
    for phase in [
        SetupProgressPhase::DownloadingIndex,
        SetupProgressPhase::ValidatingIndex,
        SetupProgressPhase::Error,
    ] {
        update_native_index_download_phase(&mut download_validation, phase);
    }
    assert!(download_validation);

    let other_cause = EmbeddingError::UnsupportedModel {
        model_key: "unknown-model".to_owned(),
    }
    .to_string();
    let non_download = native_embedding_record_setup_failure(model, &other_cause, false);
    storage_set(&key, "");

    assert_eq!(state.detail, availability);
    let failure = state
        .last_setup_failure
        .as_deref()
        .expect("saved failure is present");
    assert_eq!(failure.matches(&cause).count(), 1, "{failure}");
    assert_eq!(
        failure.matches("Press Update to try again.").count(),
        1,
        "{failure}"
    );
    assert_eq!(refreshed.detail, availability);
    assert_eq!(refreshed.last_setup_failure.as_deref(), Some(failure));
    assert!(html.contains(availability), "{html}");
    assert_eq!(
        html.matches("The last download failed:").count(),
        1,
        "{html}"
    );
    assert_eq!(html.matches(&cause).count(), 1, "{html}");
    assert_eq!(
        html.matches("Press Update to try again.").count(),
        1,
        "{html}"
    );
    assert_eq!(non_download, other_cause);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[requires(true)]
#[ensures(true)]
fn desktop_settings_remote_miss_and_outdated_manifests_omit_local_advice() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let model = F2LLM_NATIVE_80M_MODEL_KEY;
    let spec = jbotci_embeddings::model_spec(model).expect("80M native model spec");
    let dictionary = jbotci_dictionary_data::english();
    let cll_site = jbotci_cll::embedded_cll_site().expect("embedded CLL site");
    let cll_chunks = jbotci_cll::cll_search_all_chunks(cll_site);

    let make_manifest = |vector_space: &str, model_sha256: &str, window_scheme: &str| {
        serde_json::json!({
            "vector_space": vector_space,
            "model_sha256": model_sha256,
            "vector_parameters": {
                "window_size": 2048,
                "window_scheme": window_scheme,
                "pooling": "token_weighted_mean_normalized_windows"
            },
            "schema_version": jbotci_embeddings::INDEX_SCHEMA_VERSION,
            "model_key": spec.model_key,
            "model_revision": spec.model_revision,
            "pack_id": "test-pack-id",
            "input_format_version": spec.input_format_version,
            "built_by": { "runtime": "fixture", "version": "test" },
            "dimensions": spec.dimensions,
            "element_type": "f32le",
            "normalized": true,
            "distance": "dot",
            "compatible_query_runtimes": [],
            "corpora": []
        })
        .to_string()
        .into_bytes()
    };

    let catalog_with_model = serde_json::json!({
        "schema_version": jbotci_embeddings::INDEX_SCHEMA_VERSION,
        "models": [{
            "model_key": spec.model_key,
            "latest_pack_id": "test-pack-id",
            "manifest_url": "manifest.json"
        }]
    })
    .to_string()
    .into_bytes();

    let cases: [(&str, Vec<u8>, Option<Vec<u8>>, String); 4] = [
        (
            "catalog-without-model",
            br#"{"schema_version":1,"models":[]}"#.to_vec(),
            None,
            format!("no compatible embedding vector pack found for `{model}` in remote catalog"),
        ),
        (
            "manifest-vector-space",
            catalog_with_model.clone(),
            Some(make_manifest(
                "jbotci-native-f2llm-q4-k-m-windowed-2048-v2",
                &spec.native_sha256,
                "nfc-content-windows-with-eos-single-sequence-v3",
            )),
            format!(
                "native vector space `jbotci-native-f2llm-q4-k-m-windowed-2048-v2` differs from `{}`",
                jbotci_embeddings::F2LLM_NATIVE_VECTOR_SPACE_KEY
            ),
        ),
        (
            "manifest-model-hash",
            catalog_with_model.clone(),
            Some(make_manifest(
                jbotci_embeddings::F2LLM_NATIVE_VECTOR_SPACE_KEY,
                &"0".repeat(64),
                "nfc-content-windows-with-eos-single-sequence-v3",
            )),
            "embedding pack GGUF SHA-256 mismatch".to_owned(),
        ),
        (
            "manifest-preprocessing",
            catalog_with_model,
            Some(make_manifest(
                jbotci_embeddings::F2LLM_NATIVE_VECTOR_SPACE_KEY,
                &spec.native_sha256,
                "nfc-content-windows-with-eos-single-sequence-v2",
            )),
            "embedding pack preprocessing, window, or pooling differs".to_owned(),
        ),
    ];

    let key = format!("jbotci.embedding-setup-failure.{model}");
    let availability = "Native embeddings are ready for semantic search.";
    let status_json = serde_json::json!({
        "selectedModelKey": model,
        "effectiveModelKey": model,
        "status": "ready",
        "detail": availability,
        "corpora": {
            "vlacku-en": "verified-current",
            "cukta-cll": "verified-current"
        }
    });

    for (index_case, (label, catalog_body, manifest_body, expected_cause)) in
        cases.into_iter().enumerate()
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback server");
        let address = listener.local_addr().expect("loopback address");
        let expected_requests = if manifest_body.is_some() { 2 } else { 1 };
        let worker = std::thread::spawn(move || {
            for step in 0..expected_requests {
                let (mut stream, _) = listener.accept().expect("accept request");
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                    .expect("read timeout");
                stream
                    .set_write_timeout(Some(std::time::Duration::from_secs(5)))
                    .expect("write timeout");
                let mut buf = [0_u8; 1024];
                let _ = stream.read(&mut buf);
                let body = if step == 0 {
                    &catalog_body
                } else {
                    manifest_body.as_ref().expect("manifest body")
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).expect("write header");
                stream.write_all(body).expect("write body");
            }
        });

        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let index_root = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(format!(
                "jbotci-ui-remote-advice-{}-{index_case}-{unique}",
                std::process::id()
            ));
        std::fs::create_dir_all(&index_root).expect("create temp index dir");

        let mut in_index_download = false;
        let mut progress = |update: jbotci_embeddings::SetupProgress| {
            update_native_index_download_phase(&mut in_index_download, update.phase);
        };
        let error = jbotci_embeddings::download_precomputed_embedding_pack_with_progress(
            dictionary,
            cll_chunks,
            &index_root,
            &spec,
            &format!("http://{address}"),
            &mut progress,
        )
        .expect_err("remote failure");
        worker.join().expect("server thread finishes");
        let _ = std::fs::remove_dir_all(&index_root);

        assert!(in_index_download, "{label}");
        let cause = error.to_string();
        let saved = native_embedding_record_setup_failure(model, &cause, in_index_download);
        let mut state = EmbeddingSettingsState::default();
        let setup = begin_embedding_run(&mut state, EmbeddingSettingsPhase::ManualSetup).unwrap();
        assert!(accept_embedding_final(
            &mut state,
            setup,
            &status_json.to_string(),
            Some(&saved),
        ));
        let (html, _) = super::page_find_view_tests::settings_view_case(
            "",
            DialectSettings::default(),
            super::page_find_view_tests::default_dialect_editor(),
            state.clone(),
        );
        storage_set(&key, "");

        let expected_saved = format!("{expected_cause}. Press Update to try again.");
        let expected_paragraph = format!("The last download failed: {expected_saved}");
        assert_eq!(state.detail, availability, "{label}");
        assert_eq!(
            state.last_setup_failure.as_deref(),
            Some(expected_saved.as_str()),
            "{label}"
        );
        assert!(html.contains(availability), "{label}: {html}");
        assert!(html.contains(&expected_paragraph), "{label}: {html}");
        for forbidden in [
            "jbotci setup --embedding",
            "Rebuild with --force",
            "--force",
            "--adopt-legacy-pack",
            "--reuse-index-dir",
        ] {
            assert!(
                !html.contains(forbidden),
                "{label} Settings HTML contains `{forbidden}`: {html}"
            );
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_text_tabs_use_roving_tabindex_and_arrow_navigation() {
    for (current, right, left) in [
        (
            GentufaTextOutput::Groups,
            GentufaTextOutput::Plain,
            GentufaTextOutput::Ipa,
        ),
        (
            GentufaTextOutput::Plain,
            GentufaTextOutput::Mekso,
            GentufaTextOutput::Groups,
        ),
        (
            GentufaTextOutput::Mekso,
            GentufaTextOutput::Ipa,
            GentufaTextOutput::Plain,
        ),
        (
            GentufaTextOutput::Ipa,
            GentufaTextOutput::Groups,
            GentufaTextOutput::Mekso,
        ),
    ] {
        assert_eq!(
            next_text_output_for_arrow(current, &Key::ArrowRight),
            Some(right)
        );
        assert_eq!(
            next_text_output_for_arrow(current, &Key::ArrowLeft),
            Some(left)
        );
        assert_eq!(next_text_output_for_arrow(current, &Key::Enter), None);

        let mut dom = VirtualDom::new(|| {
            let current = consume_context::<GentufaTextOutput>();
            let output = use_signal(|| current);
            render_text_output_tabs(output, current)
        })
        .with_root_context(current);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        for mode in [
            GentufaTextOutput::Groups,
            GentufaTextOutput::Plain,
            GentufaTextOutput::Mekso,
            GentufaTextOutput::Ipa,
        ] {
            let id = mode.tab_id();
            let expected_tabindex = if mode == current { "0" } else { "-1" };
            let tab = html
                .split(&format!("id=\"{id}\""))
                .nth(1)
                .and_then(|tail| tail.split('>').next())
                .expect("text tab");
            assert!(
                tab.contains(&format!("tabindex=\"{expected_tabindex}\"")),
                "{tab}"
            );
            assert!(tab.contains("role=\"tab\""), "{tab}");
            assert!(
                tab.contains("aria-controls=\"gentufa-text-output\""),
                "{tab}"
            );
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_toolbar_fit_comparison_is_exact() {
    for (available_width, expected) in [
        (688.0, GentufaToolbarLayout::OneRow),
        (687.99, GentufaToolbarLayout::IconsInline),
        (500.0, GentufaToolbarLayout::IconsInline),
        (499.99, GentufaToolbarLayout::IconsControlsBelow),
        (300.0, GentufaToolbarLayout::IconsControlsBelow),
        (299.99, GentufaToolbarLayout::IconsStacked),
    ] {
        let metrics = new!(GentufaToolbarMetrics {
            available_width,
            one_row_required_width: 688.0,
            icons_inline_required_width: 500.0,
            icons_min_required_width: 300.0,
        });
        assert_eq!(gentufa_toolbar_layout_from_metrics(metrics), expected);
    }
}

/// Opens `/cukta/section/section-what-is-lojban` in the application and gives
/// `body` two functions. The first one opens a path, does all work of the
/// page, and returns the channels of the compute requests that it sent. The
/// second one returns the HTML.
#[requires(true)]
#[ensures(true)]
fn with_recorded_compute_steps(
    body: impl FnOnce(&mut dyn FnMut(&str) -> Vec<String>, &dyn Fn() -> String),
) {
    start_recording_compute_channels();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let navigator_slot = Rc::new(Cell::new(None::<Navigator>));
        let history: Rc<dyn History> = Rc::new(dioxus::history::MemoryHistory::with_initial_path(
            "/cukta/section/section-what-is-lojban",
        ));
        let dom = std::cell::RefCell::new(
            VirtualDom::new(App)
                .with_root_context(history)
                .with_root_context(navigator_slot.clone()),
        );
        let settle = || {
            for _ in 0..12 {
                dom.borrow_mut().render_immediate_to_vec();
            }
        };
        dom.borrow_mut().rebuild_in_place();
        settle();
        assert_eq!(recorded_compute_channels(), [COMPUTE_CHANNEL_CUKTA]);
        let mut open = |path: &str| {
            let sent_before = recorded_compute_channels().len();
            let navigator = navigator_slot.get().expect("mounted navigator");
            let target = parse_test_route("", path);
            dom.borrow()
                .in_scope(ScopeId::ROOT, || navigator.push(target));
            settle();
            recorded_compute_channels().split_off(sent_before)
        };
        body(&mut open, &|| dioxus::ssr::render(&dom.borrow()));
    }));
    stop_recording_compute_channels();
    if let Err(payload) = result {
        std::panic::resume_unwind(payload);
    }
}

/// A second request for a page cancels the first one and ends its worker. The
/// next worker then imports the whole book again (#1498).
#[test]
#[requires(true)]
#[ensures(true)]
fn a_step_to_another_page_sends_one_compute_request() {
    with_recorded_compute_steps(|open, html| {
        for step in 1..=6 {
            let page = html();
            let href = page
                .split("<a ")
                .find(|tag| tag.contains("cll-section-pager-link-next"))
                .and_then(|tag| tag.split("href=\"").nth(1))
                .and_then(|tail| tail.split('"').next())
                .expect("a link to the next section");
            assert_eq!(open(href), [COMPUTE_CHANNEL_CUKTA], "step {step}: {href}");
        }
        for (path, channel) in [
            ("/cukta/index", COMPUTE_CHANNEL_CUKTA),
            ("/cukta/search?mode=valsi&q=klama", COMPUTE_CHANNEL_CUKTA),
            ("/vlacku?q=klama", COMPUTE_CHANNEL_VLACKU),
            ("/vlacku?q=gerku", COMPUTE_CHANNEL_VLACKU),
            ("/cukta/section/section-bridi", COMPUTE_CHANNEL_CUKTA),
        ] {
            assert_eq!(open(path), [channel], "{path}");
        }
    });
}

/// A meaning search sends a request for the waiting page and one for the
/// result. In this build the result is always the message about the setup.
/// The desktop build would start a real search on another thread.
///
/// Dioxus wakes the effects of a change in a random order. The rounds make it
/// very likely that both orders of the two search effects occur.
#[cfg(not(feature = "desktop"))]
#[test]
#[requires(true)]
#[ensures(true)]
fn a_meaning_search_does_not_repeat_an_open_compute_request() {
    with_recorded_compute_steps(|open, _| {
        leave_compute_requests_open();
        for round in 1..=12 {
            for (path, channels) in [
                (
                    "/cukta/search?q=first",
                    [COMPUTE_CHANNEL_CUKTA; 2].as_slice(),
                ),
                ("/cukta/search?q=second", &[COMPUTE_CHANNEL_CUKTA; 2]),
                ("/cukta/section/section-bridi", &[COMPUTE_CHANNEL_CUKTA]),
                ("/vlacku?mode=smuni&q=gerku", &[COMPUTE_CHANNEL_VLACKU]),
                ("/vlacku?q=gerku", &[COMPUTE_CHANNEL_VLACKU]),
            ] {
                assert_eq!(open(path), channels, "round {round}: {path}");
            }
        }
    });
    with_recorded_compute_steps(|open, html| {
        for query in ["first", "second"] {
            open(&format!("/cukta/search?q={query}"));
            let html = html();
            assert!(
                html.contains(SEMANTIC_SEARCH_SETUP_LINK_SUFFIX),
                "{query}: {html}"
            );
        }
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn switching_gentufa_output_alone_sends_no_compute_request_and_keeps_meta_in_step() {
    start_recording_compute_channels();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let navigator_slot = Rc::new(Cell::new(None::<Navigator>));
        let history: Rc<dyn History> = Rc::new(dioxus::history::MemoryHistory::with_initial_path(
            "/gentufa?text=coi",
        ));
        let mut dom = VirtualDom::new(App)
            .with_root_context(history.clone())
            .with_root_context(navigator_slot.clone());
        let flush_dom = |dom: &mut VirtualDom| {
            for _ in 0..4 {
                dom.render_immediate_to_vec();
            }
        };
        dom.rebuild_in_place();
        flush_dom(&mut dom);

        let navigator = navigator_slot.get().expect("mounted gentufa navigator");
        let gentufa_requests = || {
            recorded_compute_channels()
                .into_iter()
                .filter(|channel| channel == COMPUTE_CHANNEL_GENTUFA)
                .count()
        };
        assert_eq!(gentufa_requests(), 1, "initial gentufa load computes once");

        for (path, tab_id) in [
            ("/gentufa?text=coi&output=plain", "gentufa-text-tab-plain"),
            ("/gentufa?text=coi&output=ipa", "gentufa-text-tab-ipa"),
            ("/gentufa?text=coi", "gentufa-text-tab-groups"),
        ] {
            let target = parse_test_route("", path);
            dom.in_scope(ScopeId::ROOT, || navigator.push(target));
            flush_dom(&mut dom);
            let html = dioxus::ssr::render(&dom);
            let tab = html
                .split(&format!("id=\"{tab_id}\""))
                .nth(1)
                .and_then(|tail| tail.split('>').next())
                .expect("rendered gentufa text output tab");
            assert!(tab.contains("aria-selected=\"true\""), "{path}: {tab}");
            assert_eq!(
                gentufa_requests(),
                1,
                "switching output to {path} must not send a compute request"
            );
        }

        let changed_text = parse_test_route("", "/gentufa?text=mi+klama&output=ipa");
        dom.in_scope(ScopeId::ROOT, || navigator.push(changed_text));
        flush_dom(&mut dom);
        assert_eq!(
            gentufa_requests(),
            2,
            "changing gentufa text still triggers a compute request"
        );

        // Page metadata keeps the parsed description and social image while
        // updating the canonical URL for every text-output tab.
        let base_route = parse_test_route("", "/gentufa?text=coi");
        let WebRoute::Gentufa(base_state) = &base_route.web_route else {
            panic!("expected gentufa route");
        };
        let source = IndexedSource::borrowed(&base_state.text);
        let parsed =
            jbotci_web_core::parse_gentufa_indexed_for_web(&source, &GentufaWebOptions::default());
        let computed_meta = build_gentufa_page_meta_from_result("", base_state, &parsed, &source);
        for path in [
            "/gentufa?text=coi",
            "/gentufa?text=coi&output=plain",
            "/gentufa?text=coi&output=ipa",
        ] {
            let route = parse_test_route("", path);
            let resolved = document_meta_for_route("", &route, Some(&computed_meta));
            assert_eq!(resolved.title, computed_meta.title);
            assert_eq!(resolved.description, computed_meta.description);
            assert_eq!(resolved.image, computed_meta.image);
            assert_eq!(resolved.canonical_url, path);
        }
        let other_route = parse_test_route("", "/gentufa?text=mi+klama&output=plain");
        assert_eq!(
            document_meta_for_route("", &other_route, Some(&computed_meta)),
            route_document_meta("", &other_route)
        );
    }));
    stop_recording_compute_channels();
    if let Err(payload) = result {
        std::panic::resume_unwind(payload);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn native_semantic_search_distinguishes_stale_indexes_from_other_failures() {
    use jbotci_embeddings::EmbeddingError;
    for corpus in [EMBEDDING_CORPUS_VLACKU, EMBEDDING_CORPUS_CUKTA] {
        let stale = || EmbeddingError::InvalidIndex {
            message: format!("corpus `{corpus}` fingerprint mismatch"),
        };
        let book = native_embedding_search_error_response(stale()).unwrap();
        let dictionary =
            native_embedding_vlacku_search_json(|_, _, _| Err(stale()), "test", 1, None).unwrap();
        for (during_setup, expected) in [
            (false, SEMANTIC_SEARCH_UPDATE_MESSAGE),
            (true, SEMANTIC_SEARCH_DURING_SETUP_MESSAGE),
        ] {
            let (book_hits, book_message, book_failed) =
                parse_cukta_semantic_search_json(&book, during_setup);
            let (dictionary_hits, dictionary_message, dictionary_failed) =
                parse_vlacku_semantic_search_json(&dictionary, during_setup);
            assert!(book_failed && dictionary_failed);
            assert!(book_hits.is_empty());
            assert!(dictionary_hits.is_empty());
            assert_eq!(book_message.as_deref(), Some(expected));
            assert_eq!(dictionary_message.as_deref(), Some(expected));
        }
    }
    let json = native_embedding_search_error_response(EmbeddingError::MissingCompatiblePack {
        model_key: "test".to_owned(),
    })
    .unwrap();
    assert_eq!(
        parse_cukta_semantic_search_json(&json, false).1.as_deref(),
        Some(SEMANTIC_SEARCH_SETUP_MESSAGE),
    );
    let error = EmbeddingError::DimensionMismatch {
        expected: 4,
        actual: 2,
    };
    let cause = error.to_string();
    assert_eq!(native_embedding_search_error_response(error), Err(cause));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn dialect_editors_render_native_scroll_overlay_and_trailing_newline_sizer() {
    let mut dom = VirtualDom::new(|| {
        let dialect = use_signal(|| "(jboponei)\n".to_owned());
        let picker_open = use_signal(|| false);
        render_dialect_control(dialect, DialectSettings::default(), picker_open)
    });
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    assert!(
        html.contains(
            "<div class=\"gentufa-dialect-formula-wrap\" data-dialect-editor=\"true\"><pre"
        ),
        "{html}"
    );
    assert!(html.contains("</pre><textarea"), "{html}");
    assert!(
        html.contains("<span class=\"dialect-token-space\"> </span></pre>"),
        "{html}"
    );
    assert!(!html.contains("gentufa-dialect-formula-grid"), "{html}");
    assert!(!html.contains("translateX("), "{html}");

    let mut settings_dom = VirtualDom::new(|| {
        let view = settings_dialect_definition_view(
            "settings-dialect-definition-wrap",
            page_find_excluded(PageFindExclusion::Control, || {
                rsx! {
                    pre { class: "settings-dialect-definition-highlight", aria_hidden: "true",
                        { render_dialect_highlight("(cbm)\n") }
                    }
                    textarea {
                        class: "settings-text-input settings-dialect-definition",
                        value: "(cbm)\n",
                    }
                }
            }),
        );
        render_page_find_node(&view, &PageFindPaint::default())
    });
    settings_dom.rebuild_in_place();
    let settings_html = dioxus::ssr::render(&settings_dom);
    assert!(
        settings_html.contains(
            "<div class=\"settings-dialect-definition-wrap\" data-dialect-editor=\"true\"><pre"
        ),
        "{settings_html}"
    );
    assert!(
        settings_html.contains("<span class=\"dialect-token-space\"> </span></pre>"),
        "{settings_html}"
    );
    assert!(
        !settings_html.contains("settings-dialect-definition-grid"),
        "{settings_html}"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_fields_preset_weight() {
    for weight in [None, Some("400")] {
        let mut state = GimfihiWebState::default();
        for row in &mut state.sources {
            row.word = "klama".into();
        }
        state.sources[0].weight = weight.map(str::to_owned);
        let edited = gimfihi_state_with_source_language(&state, 0, " CMN ");
        assert_eq!(edited.preset, Some(GimfihiPreset::Data1995));
        let expected = weight.unwrap_or("347");
        let output = jbotci_web_core::build_gimfihi_web_result(&edited)
            .output
            .unwrap();
        assert_eq!(output.resolved_sources[0].weight.to_string(), expected);
        let custom = gimfihi_state_with_explicit_custom_weights(&edited);
        assert_eq!(custom.sources[0].weight.as_deref(), Some(expected));
        assert_eq!(custom.sources[0].language, " CMN ");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_fields_missing_weight() {
    let state = jbotci_web_core::parse_gimfihi_web_route("", "preset=&source=eng::kat");
    let custom = gimfihi_state_with_explicit_custom_weights(&state);
    assert_eq!(custom.sources[0].weight, None);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_fields_shape_defaults() {
    let state = jbotci_web_core::parse_gimfihi_web_route(
        "",
        "preset=&source=eng:500:kat&source=spa:500:gato",
    );
    let next = gimfihi_state_with_shape_toggled(&state, GismuShape::Ccvcv);
    assert_eq!(next.shapes, [GismuShape::Cvccv]);
    assert!(gimfihi_load_more_state(&state).shapes.is_empty());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_fields_last_shape() {
    let state = jbotci_web_core::parse_gimfihi_web_route("", "shape=cvccv");
    assert_eq!(
        gimfihi_state_with_shape_toggled(&state, GismuShape::Cvccv),
        state
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_fields_cache() {
    let mut state = jbotci_web_core::parse_gimfihi_web_route(
        "",
        "preset=&source=eng:500:%5Bk%C3%A6t%5D&source=spa:500:gato",
    );
    let key = gimfihi_generation_cache_key(&state);
    state.sources[0].language = " ENG ".into();
    assert_eq!(gimfihi_generation_cache_key(&state), key);
    for word in ["[kat]", "[Kæt]"] {
        state.sources[0].word = word.into();
        assert_ne!(gimfihi_generation_cache_key(&state), key);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_url_history_action_replaces_only_filled_preset_rows() {
    for path in [
        "/gimfihi",
        "/gimfihi?preset=1995",
        "/gimfihi?preset=1987",
        "/gimfihi?preset=1995&shape=cvccv&scorer=phonetic",
    ] {
        let current = parse_test_route("", path);
        let filled = initial_gimfihi_state(&current);
        let target = JbotciRoute::from_web_route(WebRoute::Gimfihi(filled.clone()), false);
        assert_eq!(
            gimfihi_url_history_action(&current, &target),
            GimfihiUrlHistoryAction::ReplaceCurrent,
            "{path}"
        );
        if !path.contains("shape=") {
            assert!(
                filled.shapes.is_empty(),
                "keep omitted shapes omitted for {path}"
            );
        }
    }

    for path in [
        "/gimfihi?preset=",
        "/gimfihi?preset=1995&source=cmn::mlatu",
        "/gimfihi?preset=1995&source=cmn::&source=hin::&source=eng::&source=spa::&source=rus::&source=ara::",
    ] {
        let current = parse_test_route("", path);
        let state = initial_gimfihi_state(&current);
        let target = JbotciRoute::from_web_route(WebRoute::Gimfihi(state), false);
        assert_eq!(
            gimfihi_url_history_action(&current, &target),
            GimfihiUrlHistoryAction::NoWrite,
            "{path}"
        );
    }

    let blank = parse_test_route("", "/gimfihi?preset=1995");
    let blank_filled = initial_gimfihi_state(&blank);
    let blank_filled_route =
        JbotciRoute::from_web_route(WebRoute::Gimfihi(blank_filled.clone()), false);

    let mut submitted = blank_filled;
    submitted.sources[0].word = "mlatu".to_owned();
    let submitted_route = JbotciRoute::from_web_route(WebRoute::Gimfihi(submitted.clone()), false);
    assert_eq!(
        gimfihi_url_history_action(&blank_filled_route, &submitted_route),
        GimfihiUrlHistoryAction::Push
    );

    let highlighted = gimfihi_state_with_highlight(&submitted, "klato");
    let highlighted_route = JbotciRoute::from_web_route(WebRoute::Gimfihi(highlighted), false);
    assert_eq!(
        gimfihi_url_history_action(&submitted_route, &highlighted_route),
        GimfihiUrlHistoryAction::Push
    );

    let expanded = gimfihi_load_more_state(&submitted);
    let expanded_route = JbotciRoute::from_web_route(WebRoute::Gimfihi(expanded), false);
    assert_eq!(
        gimfihi_url_history_action(&submitted_route, &expanded_route),
        GimfihiUrlHistoryAction::Push
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_bare_preset_replaces_entry_and_keeps_back_forward_history() {
    let navigator_slot = Rc::new(Cell::new(None::<Navigator>));
    let gimfihi_slot = Rc::new(Cell::new(GimfihiTestSlot::default()));
    let history: Rc<dyn History> = Rc::new(dioxus::history::MemoryHistory::with_initial_path(
        "/settings",
    ));
    let mut dom = VirtualDom::new(App)
        .with_root_context(history.clone())
        .with_root_context(navigator_slot.clone())
        .with_root_context(gimfihi_slot.clone());
    let settle = |dom: &mut VirtualDom| {
        for _ in 0..12 {
            dom.render_immediate_to_vec();
        }
    };
    dom.rebuild_in_place();
    settle(&mut dom);

    let navigator = navigator_slot.get().expect("mounted navigator");
    let mut committed = gimfihi_slot
        .take()
        .committed
        .expect("mounted gimfihi committed state");

    // Bare preset replaces the current visit with six blank rows and keeps shapes omitted.
    for path in ["/gimfihi", "/gimfihi?preset=1995"] {
        let target = parse_test_route("", path);
        dom.in_scope(ScopeId::ROOT, || navigator.push(target));
        settle(&mut dom);
        let replaced_url = history.current_route();
        assert!(
            replaced_url.contains("preset=1995"),
            "{path}: {replaced_url}"
        );
        assert!(
            replaced_url.contains("source=cmn%3A%3A"),
            "{path}: {replaced_url}"
        );
        assert!(!replaced_url.contains("shape="), "{path}: {replaced_url}");

        dom.in_scope(ScopeId::ROOT, || navigator.go_back());
        settle(&mut dom);
        assert_eq!(
            history.current_route(),
            "/settings",
            "one Back must leave {path}"
        );

        dom.in_scope(ScopeId::ROOT, || navigator.go_forward());
        settle(&mut dom);
        assert_eq!(history.current_route(), replaced_url);
        let restored = committed.peek().clone();
        assert_eq!(restored.sources.len(), 6);
        assert!(restored.sources.iter().all(|row| row.word.is_empty()));
        assert!(restored.shapes.is_empty());

        // Return to /settings before the next case.
        dom.in_scope(ScopeId::ROOT, || navigator.go_back());
        settle(&mut dom);
        assert_eq!(history.current_route(), "/settings");
    }

    // Generate, Back twice, Forward twice preserves words, then highlight and Load more still push.
    let target = parse_test_route("", "/gimfihi?preset=1995");
    dom.in_scope(ScopeId::ROOT, || navigator.push(target));
    settle(&mut dom);
    let blank_url = history.current_route();

    let mut submitted = committed.peek().clone();
    for (row, word) in submitted
        .sources
        .iter_mut()
        .zip(["mlatu", "gato", "kat", "gato", "kot", "kat"])
    {
        row.word = word.to_owned();
    }
    let submitted = gimfihi_submission_state(&submitted);
    dom.in_scope(ScopeId::ROOT, || committed.set(submitted.clone()));
    settle(&mut dom);
    let submitted_url = history.current_route();
    assert!(
        submitted_url.contains("source=cmn%3A%3Amlatu"),
        "{submitted_url}"
    );

    dom.in_scope(ScopeId::ROOT, || navigator.go_back());
    settle(&mut dom);
    assert_eq!(history.current_route(), blank_url);
    assert!(
        committed
            .peek()
            .sources
            .iter()
            .all(|row| row.word.is_empty())
    );

    dom.in_scope(ScopeId::ROOT, || navigator.go_back());
    settle(&mut dom);
    assert_eq!(history.current_route(), "/settings");

    dom.in_scope(ScopeId::ROOT, || navigator.go_forward());
    settle(&mut dom);
    assert_eq!(history.current_route(), blank_url);
    assert!(
        committed
            .peek()
            .sources
            .iter()
            .all(|row| row.word.is_empty())
    );

    dom.in_scope(ScopeId::ROOT, || navigator.go_forward());
    settle(&mut dom);
    assert_eq!(history.current_route(), submitted_url);
    assert_eq!(committed.peek().sources[0].word, "mlatu");
    assert_eq!(committed.peek().sources[5].word, "kat");

    // Candidate selection and Load more still push history entries.
    let highlighted = gimfihi_state_with_highlight(&committed.peek(), "klato");
    dom.in_scope(ScopeId::ROOT, || committed.set(highlighted));
    settle(&mut dom);
    let highlighted_url = history.current_route();
    assert!(
        highlighted_url.contains("highlight=klato"),
        "{highlighted_url}"
    );

    let expanded = gimfihi_load_more_state(&committed.peek());
    dom.in_scope(ScopeId::ROOT, || committed.set(expanded));
    settle(&mut dom);
    let expanded_url = history.current_route();
    assert!(expanded_url.contains("count=40"), "{expanded_url}");

    dom.in_scope(ScopeId::ROOT, || navigator.go_back());
    settle(&mut dom);
    assert_eq!(history.current_route(), highlighted_url);
    assert_eq!(committed.peek().count, GIMFIHI_WEB_DEFAULT_COUNT);
    assert_eq!(committed.peek().highlight.as_deref(), Some("klato"));

    dom.in_scope(ScopeId::ROOT, || navigator.go_back());
    settle(&mut dom);
    assert_eq!(history.current_route(), submitted_url);
    assert_eq!(committed.peek().highlight, None);

    dom.in_scope(ScopeId::ROOT, || navigator.go_forward());
    settle(&mut dom);
    assert_eq!(history.current_route(), highlighted_url);
    assert_eq!(committed.peek().highlight.as_deref(), Some("klato"));

    dom.in_scope(ScopeId::ROOT, || navigator.go_forward());
    settle(&mut dom);
    assert_eq!(history.current_route(), expanded_url);
    assert_eq!(committed.peek().count, 40);

    // Custom empty preset and single-source partial preset add no visit.
    for (path, expected_rows) in [
        ("/gimfihi?preset=", 0usize),
        ("/gimfihi?preset=1995&source=cmn::mlatu", 1usize),
    ] {
        let back_to = history.current_route();
        let target = parse_test_route("", path);
        dom.in_scope(ScopeId::ROOT, || navigator.push(target));
        settle(&mut dom);
        assert_eq!(committed.peek().sources.len(), expected_rows, "{path}");
        dom.in_scope(ScopeId::ROOT, || navigator.go_back());
        settle(&mut dom);
        assert_eq!(
            history.current_route(),
            back_to,
            "one Back must leave {path}"
        );
    }
}

#[requires(true)]
#[ensures(true)]
fn parse_vlacku_semantic_search_json(
    json: &str,
    during_setup: bool,
) -> (Vec<VlackuSemanticSearchHit>, Option<String>, bool) {
    let value = serde_json::from_str::<serde_json::Value>(json).unwrap_or(serde_json::Value::Null);
    super::layout::parse_vlacku_semantic_search_value(&value, during_setup)
}

#[requires(true)]
#[ensures(true)]
fn parse_cukta_semantic_search_json(
    json: &str,
    during_setup: bool,
) -> (Vec<CuktaSemanticSearchHit>, Option<String>, bool) {
    let value = serde_json::from_str::<serde_json::Value>(json).unwrap_or(serde_json::Value::Null);
    super::layout::parse_cukta_semantic_search_value(&value, during_setup)
}
