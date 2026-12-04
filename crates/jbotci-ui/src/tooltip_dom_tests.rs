use super::*;

#[invariant(true)]
#[invariant(::TooltipCardsPage => true)]
#[derive(Clone, PartialEq, Routable)]
enum TooltipCardsRoute {
    #[route("/")]
    TooltipCardsPage {},
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn TooltipCardsDomApp() -> Element {
    rsx! { Router::<TooltipCardsRoute> {} }
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn TooltipCardsPage() -> Element {
    let missing = dictionary_tooltip_for_word("", "klabajra").unwrap();
    let known = dictionary_tooltip_for_word("", "brivla").unwrap();
    let reference = new!(ReferenceTooltip {
        card: Some(missing.clone()),
        missing_word: None,
        highlighted_places: Vec::new(),
        definition: Vec::new(),
        notes: Vec::new(),
        rows: vec![new!(ReferenceTooltipRow {
            label: ReferenceLabel::new("k", None, None),
            target_text: "mi".to_owned(),
        })],
    });
    rsx! {
        div { id: "missing", { render_dictionary_tooltip(&missing, false, "", GentufaScript::Latin) } }
        div { id: "known", { render_dictionary_tooltip(&known, false, "", GentufaScript::Latin) } }
        div { id: "reference", { render_reference_tooltip(&reference, "", GentufaScript::Latin) } }
    }
}

#[invariant(true)]
#[invariant(::NoteLinkPage => true)]
#[derive(Clone, PartialEq, Routable)]
enum NoteLinkRoute {
    #[route("/")]
    NoteLinkPage {},
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn NoteLinkApp() -> Element {
    rsx! { Router::<NoteLinkRoute> {} }
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn NoteLinkPage() -> Element {
    let source = dictionary_tooltip_for_word("", "a'a").expect("a'a card");
    let card = source.clone().with_data(data! {
        definition: vec![new!(VlackuInline::WordRef {
            label: "kurji".to_owned(),
            href: "/vlacku/kurji".to_owned(),
            can_add_to_jvozba: false,
        })],
    });
    let reference = new!(ReferenceTooltip {
        card: Some(source),
        missing_word: None,
        highlighted_places: Vec::new(),
        definition: vec![new!(ReferenceTooltipInline::WordRef {
            label: "jundi".to_owned(),
            href: "/vlacku/jundi".to_owned(),
            can_add_to_jvozba: false,
        })],
        notes: vec![new!(ReferenceTooltipInline::WordRef {
            label: "rivbi".to_owned(),
            href: "/vlacku/rivbi".to_owned(),
            can_add_to_jvozba: false,
        })],
        rows: Vec::new(),
    });
    rsx! {
        div { id: "hover-card", { render_dictionary_tooltip(&card, false, "", GentufaScript::Latin) } }
        div { id: "reference-card", { render_reference_tooltip(&reference, "", GentufaScript::Latin) } }
    }
}

#[invariant(true)]
#[invariant(::CopyBlockPage => true)]
#[derive(Clone, PartialEq, Routable)]
enum CopyBlockRoute {
    #[route("/")]
    CopyBlockPage {},
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn CopyBlockApp() -> Element {
    rsx! { Router::<CopyBlockRoute> {} }
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn CopyBlockPage() -> Element {
    let jvozba_pane = use_signal(VlackuJvozbaPaneState::default);
    let pending_cukta_scroll = use_signal(|| None);
    let page_find = PageFindContext::new(
        &build_page_find_index("", &[]),
        &PageFindRouteState::default(),
    );
    let card = new!(VlackuWebCard {
        entry_index: None,
        rank: 1,
        word: "broda".to_owned(),
        display_word: "broda".to_owned(),
        word_type: "gismu".to_owned(),
        word_type_key: "gismu".to_owned(),
        invalid_lojban_word: true,
        selmaho: None,
        author: None,
        ipa: None,
        similarity: None,
        votes: VlackuVoteDisplay::Hidden,
        rafsi: Vec::new(),
        glosses: vec!["predicate".to_owned()],
        definition_source: String::new(),
        definition: Vec::new(),
        notes: vec![new!(VlackuInline::Text("note body".to_owned()))],
        etymology: vec![new!(VlackuInline::Text("source language".to_owned()))],
        decomposition: Vec::new(),
        can_add_to_jvozba: false,
    });
    rsx! {
        { render_vlacku_card(&card, jvozba_pane, false, pending_cukta_scroll, "", GentufaScript::Latin, &page_find) }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn shared_hover_renderer_adds_ordered_components_only_for_missing_lujvo() {
    let mut dom = VirtualDom::new(TooltipCardsDomApp);
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    let missing_start = html.find("id=\"missing\"").unwrap();
    let known_start = html.find("id=\"known\"").unwrap();
    let reference_start = html.find("id=\"reference\"").unwrap();
    let missing = &html[missing_start..known_start];
    let known = &html[known_start..reference_start];
    let reference = &html[reference_start..];
    assert!(missing.contains("dictionary-tooltip-stack"));
    assert!(!known.contains("dictionary-tooltip-stack"));
    assert_eq!(known.matches("class=\"tooltip-word\"").count(), 1);
    assert_eq!(
        reference
            .matches("id=\"reference-tooltip-overlay\"")
            .count(),
        1
    );
    assert!(
        reference.find("reference-component-card").unwrap()
            < reference.find("reference-resolution-tooltip").unwrap()
    );
    assert!(reference.contains("class=\"reference-row-target\">mi</span>"));
    for stack in [missing, reference] {
        let positions = ["klabajra", "klama", "bajra"].map(|word| {
            stack
                .find(&format!("class=\"tooltip-word\">{word}</span>"))
                .unwrap()
        });
        assert!(
            positions.windows(2).all(|pair| pair[0] < pair[1]),
            "{stack}"
        );
        assert_eq!(stack.matches("class=\"tooltip-word\"").count(), 3);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_dictionary_link_helpers_keep_component_cards() {
    let direct = dictionary_tooltip_for_word("/tools", "klabajra").unwrap();
    let link =
        cll_dictionary_tooltip_for_link("/tools", CllLinkKind::Dictionary, "klabajra").unwrap();
    let href = cll_dictionary_tooltip_for_href("/tools", "../vlacku/klabajra").unwrap();
    assert_eq!(direct, link);
    assert_eq!(direct, href);
    assert_eq!(direct.components.len(), 2);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn hover_card_text_word_refs_are_anchors_when_the_headword_is_not() {
    let mut dom = VirtualDom::new(NoteLinkApp);
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    let hover_start = html.find("id=\"hover-card\"").expect("hover card");
    let reference_start = html.find("id=\"reference-card\"").expect("reference card");
    let hover = &html[hover_start..reference_start];
    let reference = &html[reference_start..];

    assert!(
        hover.contains("class=\"tooltip-word\">"),
        "the headword stays plain text: {hover}"
    );
    assert!(
        !hover.contains("<a class=\"tooltip-word\""),
        "the headword is not a link: {hover}"
    );
    assert!(
        hover.contains("class=\"tooltip-inline-link\""),
        "note and definition words are links: {hover}"
    );
    assert!(hover.contains("href=\"/vlacku/kurji\""), "{hover}");
    assert!(hover.contains("href=\"/vlacku/jundi\""), "{hover}");
    assert!(hover.contains("href=\"/vlacku/rivbi\""), "{hover}");
    assert!(!hover.contains("data-href"), "{hover}");

    assert!(
        !reference.contains("<a class=\"tooltip-word\""),
        "{reference}"
    );
    assert!(reference.contains("href=\"/vlacku/jundi\""), "{reference}");
    assert!(reference.contains("href=\"/vlacku/rivbi\""), "{reference}");
    assert!(!reference.contains("data-href"), "{reference}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn dictionary_copy_blocks_have_no_whole_block_titles() {
    let mut dom = VirtualDom::new(CopyBlockApp);
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);

    assert!(html.contains("class=\"dictionary-note-copy\""));
    assert!(html.contains("class=\"dictionary-etymology-copy\""));
    assert!(html.contains("title=\"Gloss word\""));
    assert!(!html.contains("data-note-tooltip"), "{html}");
    assert!(!html.contains("title=\"Morphology\""), "{html}");
    assert!(!html.contains("title=\"Etymology\""), "{html}");
    assert!(!html.contains("Dictionary notes"), "{html}");
}
