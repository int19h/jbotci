use dioxus::core::{ElementId, Mutation};
use dioxus::html::PlatformEventData;
use std::collections::HashSet;
use std::num::NonZeroUsize;

use super::*;
use jbotci_gentufa::WordKind;

#[cfg(not(target_arch = "wasm32"))]
#[path = "../../../tests/support/test_child_deadline.rs"]
mod test_child_deadline;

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
            label: ReferenceLabel::new("k", WordKind::Gismu, None, None),
            target_text: "mi".to_owned(),
        })],
    });
    rsx! {
        div { id: "missing", { render_dictionary_tooltip(&missing, TooltipHeadwordTrigger::for_link("", &missing.href, &missing), "", GentufaOrthography::Latin) } }
        div { id: "known", { render_dictionary_tooltip(&known, TooltipHeadwordTrigger::for_link("", &known.href, &known), "", GentufaOrthography::Latin) } }
        div { id: "reference", { render_reference_tooltip(&reference, "", GentufaOrthography::Latin) } }
    }
}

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
        div { id: "hover-card", { render_dictionary_tooltip(&card, TooltipHeadwordTrigger::for_link("", &card.href, &card), "", GentufaOrthography::Latin) } }
        div { id: "reference-card", { render_reference_tooltip(&reference, "", GentufaOrthography::Latin) } }
    }
}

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
    let signals = VlackuCardSignals {
        jvozba_pane: use_signal(VlackuJvozbaPaneState::default),
        jvozba_available: use_signal(|| false),
        pending_cukta_scroll: use_signal(|| None),
    };
    let card = new!(VlackuWebCard {
        entry_index: None,
        rank: 1,
        word: "broda".to_owned(),
        display_word: "broda".to_owned(),
        word_type: Some("gismu".to_owned()),
        word_type_key: Some("gismu".to_owned()),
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
        { render_page_find_node(&vlacku_card_view(&card, signals, "", GentufaOrthography::Latin), &PageFindPaint::default()) }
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
    assert!(
        known.contains("class=\"tooltip-word\">brivla</span>"),
        "{known}"
    );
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
    let card = dictionary_tooltip_for_word("", "klabajra").unwrap();
    assert!(
        missing.contains("class=\"tooltip-word\">klabajra</span>"),
        "{missing}"
    );
    assert!(anchor_open_with(missing, "tooltip-word", &card.href).is_none());
    let mut previous = missing
        .find("class=\"tooltip-word\">klabajra</span>")
        .unwrap();
    for component in &card.components {
        let at = anchor_open_with(missing, "tooltip-word", &component.card.href)
            .unwrap_or_else(|| panic!("{} headword is not a link: {missing}", component.card.word));
        assert!(previous < at, "{}", component.card.word);
        previous = at;
    }
    let reference_head = anchor_open_with(reference, "tooltip-word", &card.href)
        .unwrap_or_else(|| panic!("reference headword is not a link: {reference}"));
    assert!(!reference.contains("class=\"tooltip-word\">klabajra</span>"));
    previous = reference_head;
    for component in &card.components {
        let at = anchor_open_with(reference, "tooltip-word", &component.card.href).unwrap_or_else(
            || {
                panic!(
                    "{} headword is not a link: {reference}",
                    component.card.word
                )
            },
        );
        assert!(previous < at, "{}", component.card.word);
        previous = at;
    }
    assert_no_nested_activators(&html);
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

    let source = dictionary_tooltip_for_word("", "a'a").expect("a'a card");
    let display_word = source.display_word.replace('\'', "&#39;");
    assert!(
        hover.contains(&format!("class=\"tooltip-word\">{display_word}</span>")),
        "the headword stays plain text: {hover}"
    );
    assert!(
        anchor_open_with(hover, "tooltip-word", &source.href).is_none(),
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
        anchor_open_with(reference, "tooltip-word", &source.href).is_some(),
        "the reference headword is a link: {reference}"
    );
    assert!(
        !reference.contains(&format!("class=\"tooltip-word\">{display_word}</span>")),
        "the reference headword is not plain text: {reference}"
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

#[invariant(::CardLinkPage => true)]
#[derive(Clone, PartialEq, Routable)]
enum CardLinkRoute {
    #[route("/")]
    CardLinkPage {},
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn CardLinkApp() -> Element {
    rsx! { Router::<CardLinkRoute> {} }
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn CardLinkPage() -> Element {
    let jbobau = dictionary_tooltip_for_word("", "jbobau").expect("jbobau");
    let tavlyzdani = dictionary_tooltip_for_word("", "tavlyzdani").expect("tavlyzdani");
    let xamgu = dictionary_tooltip_for_word("", "xamgu").expect("xamgu");
    let reference = new!(ReferenceTooltip {
        card: Some(xamgu),
        missing_word: None,
        highlighted_places: Vec::new(),
        definition: Vec::new(),
        notes: Vec::new(),
        rows: Vec::new(),
    });
    let missing_reference = new!(ReferenceTooltip {
        card: None,
        missing_word: Some("klama".to_owned()),
        highlighted_places: Vec::new(),
        definition: Vec::new(),
        notes: Vec::new(),
        rows: Vec::new(),
    });
    let request = GentufaWebRequest {
        text: "mi klama".to_owned(),
        options: GentufaWebOptions::default(),
    };
    let GentufaWebResult::Success(success) = jbotci_web_core::parse_gentufa_indexed_for_web(
        &jbotci_source::IndexedSource::borrowed(&request.text),
        &request.options,
    ) else {
        panic!("mi klama parses");
    };
    let hover = use_signal(ReferenceInteractionState::default);
    let activity = use_signal(AsyncActivityState::default);
    let export_task = use_signal(|| None);
    let pending_cukta_scroll = use_signal(|| None);
    let references = jbotci_cll::CllPageReferences::default();
    let cll_context = CllViewContext {
        references: &references,
        pending_cukta_scroll,
        base_path: "",
        orthography: GentufaOrthography::Latin,
        language: CllLanguageScope::OUTSIDE,
    };
    let jvozba_pane = use_signal(VlackuJvozbaPaneState::default);
    let card_signals = VlackuCardSignals {
        jvozba_pane,
        jvozba_available: use_signal(|| false),
        pending_cukta_scroll,
    };
    rsx! {
        div { id: "jbobau-link-trigger",
            { render_dictionary_tooltip(&jbobau, TooltipHeadwordTrigger::for_link("", &jbobau.href, &jbobau), "", GentufaOrthography::Latin) }
        }
        div { id: "jbobau-other-trigger",
            { render_dictionary_tooltip(&jbobau, TooltipHeadwordTrigger::not_link_to_headword(), "", GentufaOrthography::Latin) }
        }
        div { id: "tavlyzdani",
            { render_dictionary_tooltip(&tavlyzdani, TooltipHeadwordTrigger::for_link("", &tavlyzdani.href, &tavlyzdani), "", GentufaOrthography::Latin) }
        }
        div { id: "reference-xamgu",
            { render_reference_tooltip(&reference, "", GentufaOrthography::Latin) }
        }
        div { id: "reference-missing",
            { render_reference_tooltip(&missing_reference, "", GentufaOrthography::Latin) }
        }
        div { id: "block-title",
            { render_page_find_node(&gentufa::gentufa_blocks_view(&success, false, GentufaOrthography::Latin, hover, activity, export_task, use_signal(|| None), gentufa::GentufaResultSerial::fresh(), None), &PageFindPaint::default()) }
        }
        div { id: "rafsi-zma",
            { render_cll_link_with_child("zma", CllLinkKind::Rafsi, &cll_spa_inline_href("", CllLinkKind::Rafsi, "zma", &references), pending_cukta_scroll, "", GentufaOrthography::Latin, rsx! { "zma" }) }
        }
        div { id: "ebnf-rafsi",
            { render_page_find_node(&cll_ebnf_link_view(cll_context, "cll-ebnf-rafsi", page_find_text("kla"), Some("../vlacku?mode=rafsi&q=kla")), &PageFindPaint::default()) }
        }
        div { id: "ebnf-elidable-rafsi",
            { render_page_find_node(&cll_ebnf_token_view(cll_context, &CllEbnfToken::ElidableTerminator { body: "kla".to_owned(), href: Some("../vlacku?mode=rafsi&q=kla".to_owned()) }), &PageFindPaint::default()) }
        }
        div { id: "dictionary-aa",
            { render_cll_link_with_child("a'a", CllLinkKind::Dictionary, &cll_spa_inline_href("", CllLinkKind::Dictionary, "a'a", &references), pending_cukta_scroll, "", GentufaOrthography::Latin, rsx! { "a'a" }) }
        }
        div { id: "canonical-ie",
            { render_page_find_node(&vlacku_inline_word_ref_view(card_signals, false, "ie", "/vlacku/.ie", "", GentufaOrthography::Latin), &PageFindPaint::default()) }
        }
        div { id: "compound-cmavo",
            { render_page_find_node(&vlacku_inline_word_ref_view(card_signals, false, "ma'uci'i", "/vlacku/ma'uci'i", "", GentufaOrthography::Latin), &PageFindPaint::default()) }
        }
        div { id: "base-vlacku-word",
            { render_cll_link_with_child("klama", CllLinkKind::Dictionary, &cll_spa_inline_href("/vlacku", CllLinkKind::Dictionary, "klama", &references), pending_cukta_scroll, "/vlacku", GentufaOrthography::Latin, rsx! { "klama" }) }
        }
        div { id: "base-vlacku-rafsi",
            { render_cll_link_with_child("zma", CllLinkKind::Rafsi, &cll_spa_inline_href("/vlacku", CllLinkKind::Rafsi, "zma", &references), pending_cukta_scroll, "/vlacku", GentufaOrthography::Latin, rsx! { "zma" }) }
        }
        div { id: "outside-base",
            { render_page_find_node(&vlacku_inline_word_ref_view(card_signals, false, "klama", "/foo/vlacku/klama", "", GentufaOrthography::Latin), &PageFindPaint::default()) }
        }
        div { id: "gimfihi-klama",
            { render_page_find_node(&dictionary_word_link_view("dictionary-tooltip-host", "klama", "/vlacku", GentufaOrthography::Latin), &PageFindPaint::default()) }
        }
        div { id: "bracket-klama",
            { render_page_find_node(&gentufa::gentufa_surface_output_view(&success, GentufaTextOutput::Groups, GentufaOrthography::Latin, gentufa::GentufaResultSerial::fresh(), ""), &PageFindPaint::default()) }
        }
        div { id: "card-link-end" }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn jbobau_decomposition_chips_are_links() {
    let html = card_link_html();
    let card = dictionary_tooltip_for_word("", "jbobau").expect("jbobau");
    let slice = slice_between(
        &html,
        "id=\"jbobau-link-trigger\"",
        "id=\"jbobau-other-trigger\"",
    );
    let words = card
        .decomposition
        .iter()
        .flat_map(|piece| piece.sources.iter().map(|source| source.word.as_str()))
        .collect::<Vec<_>>();
    assert!(words.contains(&"lojbo"), "{words:?}");
    assert!(words.contains(&"bangu"), "{words:?}");
    for piece in &card.decomposition {
        for source in &piece.sources {
            assert!(
                anchor_open_with(&slice, "tooltip-rafsi-piece", &source.href).is_some()
                    || anchor_open_with(&slice, "tooltip-rafsi-source", &source.href).is_some(),
                "{} is not a chip link: {slice}",
                source.word
            );
        }
    }
    assert!(
        slice.contains(&format!(
            "class=\"tooltip-word\">{}</span>",
            card.display_word
        )),
        "the top headword stays plain under a link trigger: {slice}"
    );
    assert!(anchor_open_with(&slice, "tooltip-word", &card.href).is_none());
    assert_no_nested_activators(&slice);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn top_headword_is_a_link_when_the_trigger_is_not() {
    let html = card_link_html();
    let card = dictionary_tooltip_for_word("", "jbobau").expect("jbobau");
    let slice = slice_between(&html, "id=\"jbobau-other-trigger\"", "id=\"tavlyzdani\"");
    assert!(
        anchor_open_with(&slice, "tooltip-word", &card.href).is_some(),
        "{slice}"
    );
    assert!(!slice.contains(&format!(
        "class=\"tooltip-word\">{}</span>",
        card.display_word
    )));
    assert_no_nested_activators(&slice);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn tavlyzdani_component_headwords_are_links() {
    let html = card_link_html();
    let card = dictionary_tooltip_for_word("", "tavlyzdani").expect("tavlyzdani");
    let words = card
        .components
        .iter()
        .map(|component| component.card.word.as_str())
        .collect::<Vec<_>>();
    assert!(words.contains(&"tavla"), "{words:?}");
    assert!(words.contains(&"zdani"), "{words:?}");
    let slice = slice_between(&html, "id=\"tavlyzdani\"", "id=\"reference-xamgu\"");
    assert!(
        slice.contains(&format!(
            "class=\"tooltip-word\">{}</span>",
            card.display_word
        )),
        "the top headword stays plain: {slice}"
    );
    for component in &card.components {
        assert!(
            anchor_open_with(&slice, "tooltip-word", &component.card.href).is_some(),
            "{} is not a link: {slice}",
            component.card.word
        );
    }
    for piece in &card.decomposition {
        for source in &piece.sources {
            assert!(
                anchor_open_with(&slice, "tooltip-rafsi-piece", &source.href).is_some()
                    || anchor_open_with(&slice, "tooltip-rafsi-source", &source.href).is_some(),
                "{} chip is not a link: {slice}",
                source.word
            );
        }
    }
    assert_no_nested_activators(&slice);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn reference_card_headword_is_a_link() {
    let html = card_link_html();
    let card = dictionary_tooltip_for_word("", "xamgu").expect("xamgu");
    let slice = slice_between(&html, "id=\"reference-xamgu\"", "id=\"reference-missing\"");
    assert!(
        anchor_open_with(&slice, "tooltip-word", &card.href).is_some(),
        "{slice}"
    );
    assert!(!slice.contains(&format!(
        "class=\"tooltip-word\">{}</span>",
        card.display_word
    )));
    let missing = slice_between(&html, "id=\"reference-missing\"", "id=\"block-title\"");
    assert!(
        anchor_open_with(missing, "tooltip-word", "/vlacku/klama").is_some(),
        "{missing}"
    );
    assert_no_nested_activators(&html);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_block_title_does_not_cover_the_card() {
    let html = card_link_html();
    let slice = &html[html.find("id=\"block-title\"").expect("block title")..];
    let mut hosts = 0;
    let mut search_from = 0;
    while let Some(rel) = slice[search_from..].find("block-label-tooltip dictionary-tooltip-host") {
        let at = search_from + rel;
        let tag_start = slice[..at].rfind('<').expect("host tag");
        let tag_end = slice[at..].find('>').expect("host tag end") + at;
        let open = &slice[tag_start..=tag_end];
        assert!(
            !open.contains("title="),
            "the host carries the title: {open}"
        );
        let link_rel = slice[tag_end..]
            .find("block-label-link")
            .expect("label link");
        let link_at = tag_end + link_rel;
        let link_tag_start = slice[..link_at].rfind('<').expect("link tag");
        let link_tag_end = slice[link_at..].find('>').expect("link tag end") + link_at;
        let link_open = &slice[link_tag_start..=link_tag_end];
        assert!(
            link_open.contains("title="),
            "the label link has no title: {link_open}"
        );
        let link_close = slice[link_tag_end..].find("</a>").expect("link close") + link_tag_end;
        let tooltip_at = slice[tag_end..]
            .find("rich-dictionary-tooltip")
            .expect("card")
            + tag_end;
        assert!(
            link_close < tooltip_at,
            "the card sits inside the titled link"
        );
        hosts += 1;
        search_from = tag_end;
    }
    assert!(hosts > 0, "no block label host in {slice}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn rafsi_trigger_links_the_source_headword() {
    let html = card_link_html();
    let zmadu = dictionary_tooltip_for_rafsi("", "zma").expect("zma");
    assert_eq!(zmadu.word, "zmadu");
    let slice = slice_between(&html, "id=\"rafsi-zma\"", "id=\"ebnf-rafsi\"");
    let anchor = first_anchor_open(&slice);
    assert!(
        anchor.contains("mode=rafsi") && anchor.contains("q=zma") && !anchor.contains("../vlacku"),
        "the trigger keeps the rafsi search: {anchor}"
    );
    assert!(
        anchor_open_with(&slice, "tooltip-word", &zmadu.href).is_some(),
        "zmadu is not a link: {slice}"
    );
    assert!(
        !slice.contains("class=\"tooltip-word\">zmadu</span>"),
        "the zmadu headword is plain text: {slice}"
    );
    assert_no_nested_activators(&slice);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn ebnf_rafsi_trigger_links_the_source_headword() {
    let html = card_link_html();
    let klama = dictionary_tooltip_for_rafsi("", "kla").expect("kla");
    assert_eq!(klama.word, "klama");
    for (start, end) in [
        ("id=\"ebnf-rafsi\"", "id=\"ebnf-elidable-rafsi\""),
        ("id=\"ebnf-elidable-rafsi\"", "id=\"dictionary-aa\""),
    ] {
        let slice = slice_between(&html, start, end);
        let anchor = first_anchor_open(slice);
        assert!(
            anchor.contains("mode=rafsi")
                && anchor.contains("q=kla")
                && !anchor.contains("../vlacku"),
            "the trigger keeps the rewritten rafsi search: {anchor}"
        );
        assert!(
            anchor_open_with(&slice, "tooltip-word", &klama.href).is_some(),
            "klama is not a link: {slice}"
        );
        assert!(
            !slice.contains("class=\"tooltip-word\">klama</span>"),
            "the klama headword is plain text: {slice}"
        );
        assert_no_nested_activators(&slice);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn dictionary_trigger_keeps_a_plain_headword_when_the_word_page_matches() {
    let html = card_link_html();
    let card = dictionary_tooltip_for_word("", "a'a").expect("a'a");
    assert_ne!(
        cll_spa_inline_href(
            "",
            CllLinkKind::Dictionary,
            "a'a",
            &jbotci_cll::CllPageReferences::default()
        ),
        card.href,
        "the dictionary link and the card href differ by encoding"
    );
    let slice = slice_between(&html, "id=\"dictionary-aa\"", "id=\"canonical-ie\"");
    let display_word = card.display_word.replace('\'', "&#39;");
    assert!(
        slice.contains("/vlacku/a'a")
            || slice.contains("/vlacku/a%27a")
            || slice.contains("/vlacku/a&#39;a"),
        "the trigger stays a word link: {slice}"
    );
    assert!(
        slice.contains(&format!("class=\"tooltip-word\">{display_word}</span>")),
        "the matching headword is not plain: {slice}"
    );
    assert!(anchor_open_with(&slice, "tooltip-word", &card.href).is_none());
    assert_no_nested_activators(&slice);

    let ie = dictionary_tooltip_for_word("", "ie").expect("ie");
    assert_eq!(ie.word, "ie");
    let canonical = slice_between(&html, "id=\"canonical-ie\"", "id=\"compound-cmavo\"");
    assert!(
        canonical.contains(&format!(
            "class=\"tooltip-word\">{}</span>",
            ie.display_word
        )),
        "`.ie` does not keep the ie headword plain: {canonical}"
    );
    assert!(anchor_open_with(&canonical, "tooltip-word", &ie.href).is_none());

    let compound = dictionary_tooltip_for_word("", "ma'uci'i").expect("compound");
    assert_ne!(compound.word, "ma'uci'i");
    let compound_slice = slice_between(&html, "id=\"compound-cmavo\"", "id=\"base-vlacku-word\"");
    assert!(
        anchor_open_with(&compound_slice, "tooltip-word", &compound.href).is_some(),
        "the first cmavo headword is not a link: {compound_slice}"
    );
    assert_no_nested_activators(&compound_slice);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn base_path_with_vlacku_keeps_the_word_page_headword_plain() {
    let html = card_link_html();
    let klama = dictionary_tooltip_for_word("", "klama").expect("klama");
    let word = slice_between(&html, "id=\"base-vlacku-word\"", "id=\"base-vlacku-rafsi\"");
    let anchor = first_anchor_open(word);
    assert!(
        anchor.contains("/vlacku/klama"),
        "the trigger opens the word page: {anchor}"
    );
    let display_word = klama.display_word.replace('\'', "&#39;");
    assert!(
        word.contains(&format!("class=\"tooltip-word\">{display_word}</span>")),
        "the word page under /vlacku is not plain: {word}"
    );
    assert!(anchor_open_with(word, "tooltip-word", &klama.href).is_none());
    assert_no_nested_activators(word);

    let zmadu = dictionary_tooltip_for_rafsi("", "zma").expect("zma");
    let rafsi = slice_between(&html, "id=\"base-vlacku-rafsi\"", "id=\"outside-base\"");
    let rafsi_anchor = first_anchor_open(rafsi);
    assert!(
        rafsi_anchor.contains("mode=rafsi") && rafsi_anchor.contains("q=zma"),
        "the rafsi trigger keeps the rafsi search: {rafsi_anchor}"
    );
    assert!(
        anchor_open_with(rafsi, "tooltip-word", &zmadu.href).is_some(),
        "zmadu is not a link under base /vlacku: {rafsi}"
    );
    assert_no_nested_activators(rafsi);

    let gimfihi = slice_between(&html, "id=\"gimfihi-klama\"", "id=\"bracket-klama\"");
    let gimfihi_anchor = first_anchor_open(gimfihi);
    assert!(
        gimfihi_anchor.contains("/vlacku/klama"),
        "the gimfihi trigger opens the word page: {gimfihi_anchor}"
    );
    assert!(
        gimfihi.contains(&format!("class=\"tooltip-word\">{display_word}</span>")),
        "the gimfihi word page is not plain: {gimfihi}"
    );
    assert_no_nested_activators(gimfihi);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn href_outside_the_base_path_links_the_headword() {
    let html = card_link_html();
    let klama = dictionary_tooltip_for_word("", "klama").expect("klama");
    let slice = slice_between(&html, "id=\"outside-base\"", "id=\"gimfihi-klama\"");
    let anchor = first_anchor_open(slice);
    assert!(
        anchor.contains("/foo/vlacku/klama"),
        "the trigger keeps the outside href: {anchor}"
    );
    assert!(
        anchor_open_with(slice, "tooltip-word", &klama.href).is_some(),
        "the headword is not a link: {slice}"
    );
    assert!(
        !slice.contains(&format!(
            "class=\"tooltip-word\">{}</span>",
            klama.display_word.replace('\'', "&#39;")
        )),
        "the outside href keeps a plain headword: {slice}"
    );
    assert_no_nested_activators(slice);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_bracket_keeps_a_plain_headword_for_its_word_page() {
    let html = card_link_html();
    let klama = dictionary_tooltip_for_word("", "klama").expect("klama");
    let slice = slice_between(&html, "id=\"bracket-klama\"", "id=\"card-link-end\"");
    assert!(
        anchor_open_with(slice, "bracket-word-link", &klama.href).is_some(),
        "the bracket trigger is not the word page: {slice}"
    );
    assert!(
        slice.contains(&format!(
            "class=\"tooltip-word\">{}</span>",
            klama.display_word.replace('\'', "&#39;")
        )),
        "the bracket headword is not plain: {slice}"
    );
    assert!(
        slice.contains("data-dictionary-tooltip-target=\"gentufa-bracket-tooltip-1\""),
        "the word does not name its external card: {slice}"
    );
    assert!(
        slice.contains("data-dictionary-tooltip-preference=\"below\""),
        "the word does not prefer a card below it: {slice}"
    );
    assert!(
        slice.contains("id=\"gentufa-bracket-tooltip-1\""),
        "the external card is missing: {slice}"
    );
    assert_no_nested_activators(slice);
}

#[invariant(::LabelCardsPage => true)]
#[derive(Clone, PartialEq, Routable)]
enum LabelCardsRoute {
    #[route("/")]
    LabelCardsPage {},
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn LabelCardsDomApp() -> Element {
    rsx! { Router::<LabelCardsRoute> {} }
}

const LABEL_CARDS_TEXT: &str = "lo sampli lifri cu sepi'o pindi";

/// `ricpurdi` and `ri` both refer to `ti`.
const REFERENCE_IDENTITY_TEXT: &str = "ti ricpurdi .i ri raktu do";

/// The text that [`LabelCardsPage`] shows.
#[invariant(true)]
#[derive(Clone, Copy)]
struct LabelCardsText(&'static str);

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn LabelCardsPage() -> Element {
    let LabelCardsText(text) = consume_context();
    let state = consume_context::<Signal<ReferenceInteractionState>>();
    let activity = use_signal(AsyncActivityState::default);
    let export_task = use_signal(|| None);
    let success = parsed_reference_fixture(text);
    let hover_state = state.read().clone();
    rsx! {
        div { id: "label-blocks",
            { gentufa::render_reference_overlay(&hover_state) }
            { render_page_find_node(&gentufa::gentufa_blocks_view(&success, false, GentufaOrthography::Latin, state, activity, export_task, use_signal(|| None), gentufa::GentufaResultSerial::fresh(), None), &PageFindPaint::default()) }
        }
        div { id: "label-tree",
            { render_page_find_node(&gentufa::gentufa_tree_view(&success, GentufaOrthography::Latin, state), &PageFindPaint::default()) }
        }
        div { id: "label-end" }
        ReferenceTooltipLayer { state, route: AppRoute::Gentufa, orthography: GentufaOrthography::Latin }
    }
}

#[requires(true)]
#[ensures(true)]
fn label_cards_dom() -> (
    VirtualDom,
    Signal<ReferenceInteractionState>,
    Vec<ElementId>,
) {
    label_cards_dom_for(LABEL_CARDS_TEXT)
}

#[requires(!text.is_empty())]
#[ensures(true)]
fn label_cards_dom_for(
    text: &'static str,
) -> (
    VirtualDom,
    Signal<ReferenceInteractionState>,
    Vec<ElementId>,
) {
    static CONVERTER: std::sync::Once = std::sync::Once::new();
    CONVERTER.call_once(|| {
        dioxus::html::set_event_converter(Box::new(dioxus::html::SerializedHtmlEventConverter));
    });
    let mut dom = VirtualDom::new(LabelCardsDomApp);
    let active =
        dom.in_runtime(|| Signal::new_in_scope(None::<ActiveReferenceTooltip>, ScopeId::ROOT));
    let state = dom
        .in_runtime(|| Signal::new_in_scope(ReferenceInteractionState::default(), ScopeId::ROOT));
    dom.insert_any_root_context(Box::new(active));
    dom.insert_any_root_context(Box::new(state));
    dom.insert_any_root_context(Box::new(LabelCardsText(text)));
    let mutations = dom.rebuild_to_vec();
    // Every label host carries a pointerenter listener, in render order.
    let hosts = mutations
        .edits
        .iter()
        .filter_map(|mutation| match mutation {
            Mutation::NewEventListener { name, id } if name == "pointerenter" => Some(*id),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(!hosts.is_empty());
    (dom, state, hosts)
}

#[requires(true)]
#[ensures(true)]
fn pointer_event(pointer_type: &str) -> Rc<dyn std::any::Any> {
    let data: dioxus::html::SerializedPointerData = serde_json::from_value(serde_json::json!({
        "alt_key": false, "button": 0, "buttons": 0,
        "client_x": 0.0, "client_y": 0.0, "ctrl_key": false, "meta_key": false,
        "offset_x": 0.0, "offset_y": 0.0, "page_x": 0.0, "page_y": 0.0,
        "screen_x": 0.0, "screen_y": 0.0, "shift_key": false,
        "pointer_id": 1, "width": 1.0, "height": 1.0, "pressure": 0.0,
        "tangential_pressure": 0.0, "tilt_x": 0, "tilt_y": 0, "twist": 0,
        "pointer_type": pointer_type, "is_primary": true
    }))
    .expect("pointer event data");
    Rc::new(PlatformEventData::new(Box::new(data)))
}

#[requires(true)]
#[ensures(true)]
fn mouse_click_event() -> Rc<dyn std::any::Any> {
    Rc::new(PlatformEventData::new(Box::<
        dioxus::html::SerializedMouseData,
    >::default()))
}

#[requires(true)]
#[ensures(true)]
fn escape_key_event() -> Rc<dyn std::any::Any> {
    let data = dioxus::html::SerializedKeyboardData::new(
        Key::Escape,
        Code::Escape,
        Location::Standard,
        false,
        Modifiers::empty(),
        false,
    );
    Rc::new(PlatformEventData::new(Box::new(data)))
}

#[allow(deprecated)]
#[requires(true)]
#[ensures(true)]
fn fire_label_event(
    dom: &mut VirtualDom,
    name: &str,
    event: Rc<dyn std::any::Any>,
    element: ElementId,
) {
    // Match the dispatch other Dioxus runtime tests use:
    // runtime().handle_event with an Event built from the same
    // platform event data, not the deprecated VirtualDom shim.
    let event = dioxus::core::Event::new(event, true);
    dom.runtime().handle_event(name, event, element);
    dom.render_immediate_to_vec();
}

/// Ask each label host in render order which marker it is, by
/// firing its real pointerenter and reading the pointer state.
/// The pointer is left clear at the end.
#[requires(true)]
#[ensures(true)]
fn identify_label_hosts(
    dom: &mut VirtualDom,
    state: Signal<ReferenceInteractionState>,
    hosts: &[ElementId],
) -> Vec<(ElementId, HoveredReference)> {
    let mut found = Vec::new();
    for host in hosts {
        fire_label_event(dom, "pointerenter", pointer_event("mouse"), *host);
        if let Some(marker) = state.peek().pointer_hovered.clone()
            && !found.iter().any(|(_, known)| *known == marker)
        {
            found.push((*host, marker));
        }
    }
    for host in hosts {
        fire_label_event(dom, "pointerleave", pointer_event("mouse"), *host);
    }
    assert!(state.peek().pointer_hovered.is_none());
    found
}

/// Click one label through its rendered button. The button and
/// the span inside it are the elements just after the host, and a
/// click on either reaches the button handler, so try them in
/// order until the cards move for this marker.
#[requires(true)]
#[ensures(true)]
fn click_label(
    dom: &mut VirtualDom,
    state: Signal<ReferenceInteractionState>,
    host: ElementId,
    want: &HoveredReference,
) -> ElementId {
    let was_open = state.peek().cards_open.is_label_click_for(want);
    for raw in host.0..host.0 + 4 {
        let element = ElementId(raw);
        fire_label_event(dom, "click", mouse_click_event(), element);
        if state.peek().cards_open.is_label_click_for(want) != was_open {
            return element;
        }
    }
    panic!("no click near {host:?} toggled the cards for {want:?}");
}

#[requires(true)]
#[ensures(true)]
fn parsed_reference_fixture(text: &str) -> GentufaSuccess {
    let GentufaWebResult::Success(success) = jbotci_web_core::parse_gentufa_indexed_for_web(
        &jbotci_source::IndexedSource::borrowed(text),
        &GentufaWebOptions::default(),
    ) else {
        panic!("the reference fixture parses: {text}");
    };
    success
}

#[requires(true)]
#[ensures(true)]
fn hovered_marker(marker: &ReferenceMarker) -> HoveredReference {
    HoveredReference {
        key: marker.key().expect("a generated marker has a source"),
    }
}

/// The markers with `role` on the one leaf block of the word `raw_text`.
#[requires(true)]
#[ensures(ret.iter().all(|marker| marker.role == role))]
fn word_markers<'a>(
    success: &'a GentufaSuccess,
    raw_text: &str,
    role: ReferenceMarkerRole,
) -> Vec<&'a ReferenceMarker> {
    let blocks = success
        .blocks_layout
        .blocks
        .iter()
        .filter(|block| block.is_leaf && block.raw_text == raw_text)
        .collect::<Vec<_>>();
    let [block] = blocks.as_slice() else {
        panic!("{} blocks have the word {raw_text}", blocks.len());
    };
    block
        .ref_markers
        .iter()
        .filter(|marker| marker.role == role)
        .collect()
}

#[requires(true)]
#[ensures(ret.role == ReferenceMarkerRole::Reference)]
fn outgoing_marker<'a>(success: &'a GentufaSuccess, raw_text: &str) -> &'a ReferenceMarker {
    let markers = word_markers(success, raw_text, ReferenceMarkerRole::Reference);
    let [marker] = markers.as_slice() else {
        panic!("{raw_text} has {} outgoing markers", markers.len());
    };
    marker
}

#[requires(true)]
#[ensures(true)]
fn label_fixture_markers() -> (HoveredReference, HoveredReference) {
    let success = parsed_reference_fixture(LABEL_CARDS_TEXT);
    let with_cards = success
        .blocks_layout
        .blocks
        .iter()
        .flat_map(|block| block.ref_markers.iter())
        .filter(|marker| marker.tooltip.is_some())
        .map(hovered_marker)
        .collect::<Vec<_>>();
    let first = with_cards.first().expect("a label with a card").clone();
    let second = with_cards
        .iter()
        .find(|marker| **marker != first)
        .expect("a second label with a card")
        .clone();
    (first, second)
}

#[test]
#[requires(true)]
#[ensures(true)]
fn label_events_hover_shows_arrows_without_cards_and_click_shows_cards() {
    let (first, _second) = label_fixture_markers();
    let (mut dom, state, hosts) = label_cards_dom();
    let identified = identify_label_hosts(&mut dom, state, &hosts);
    let host = identified
        .iter()
        .find(|(_, marker)| *marker == first)
        .map(|(host, _)| *host)
        .expect("the first label host");

    // Start: no cards, and the label is a focusable button.
    let html = dioxus::ssr::render(&dom);
    assert!(!html.contains("id=\"reference-tooltip-overlay\""), "{html}");
    assert!(
        html.contains("class=\"reference-tooltip-trigger\""),
        "{html}"
    );
    // A word still carries its dictionary card for word hover.
    assert!(html.contains("dictionary-tooltip-host"), "{html}");
    assert!(html.contains("rich-dictionary-tooltip"), "{html}");

    // Real pointerenter (mouse) on the label: arrows, no cards.
    fire_label_event(&mut dom, "pointerenter", pointer_event("mouse"), host);
    assert_eq!(state.peek().pointer_hovered.as_ref(), Some(&first));
    assert_eq!(state.peek().cards_open, ReferenceCardsOpen::Closed);
    let html = dioxus::ssr::render(&dom);
    assert!(!html.contains("id=\"reference-tooltip-overlay\""), "{html}");
    assert!(html.contains("ref-highlight"), "{html}");
    assert!(!html.contains("reference-tooltip-host is-open"), "{html}");

    // Real click on the rendered button: cards open, arrows stay.
    let button = click_label(&mut dom, state, host, &first);
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("id=\"reference-tooltip-overlay\""), "{html}");
    assert!(
        html.contains("data-reference-tooltip-mode=\"label-click\""),
        "{html}"
    );
    assert!(html.contains("reference-tooltip-host is-open"), "{html}");
    assert!(html.contains("ref-highlight"), "{html}");
    assert_eq!(state.peek().arrow_target(), Some(&first));

    // Real pointerleave: the click-open cards keep their arrows.
    fire_label_event(&mut dom, "pointerleave", pointer_event("mouse"), host);
    assert_eq!(state.peek().arrow_target(), Some(&first));
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("id=\"reference-tooltip-overlay\""), "{html}");
    assert!(html.contains("ref-highlight"), "{html}");

    // A second real click on the button closes the cards. The
    // pointer is off the label now, so no arrows are left either.
    fire_label_event(&mut dom, "click", mouse_click_event(), button);
    assert_eq!(state.peek().cards_open, ReferenceCardsOpen::Closed);
    assert_eq!(state.peek().arrow_target(), None);
    let html = dioxus::ssr::render(&dom);
    assert!(!html.contains("id=\"reference-tooltip-overlay\""), "{html}");
    assert!(!html.contains("ref-highlight"), "{html}");

    // Escape on the button closes reopened cards through the real
    // keydown handler, and releases the arrows with them.
    fire_label_event(&mut dom, "click", mouse_click_event(), button);
    assert_eq!(state.peek().arrow_target(), Some(&first));
    fire_label_event(&mut dom, "keydown", escape_key_event(), button);
    assert_eq!(state.peek().cards_open, ReferenceCardsOpen::Closed);
    assert_eq!(state.peek().arrow_target(), None);
    let html = dioxus::ssr::render(&dom);
    assert!(!html.contains("id=\"reference-tooltip-overlay\""), "{html}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn hovering_another_label_keeps_the_open_labels_arrows() {
    let (first, second) = label_fixture_markers();
    let (mut dom, state, hosts) = label_cards_dom();
    let identified = identify_label_hosts(&mut dom, state, &hosts);
    let host_of = |want: &HoveredReference| {
        identified
            .iter()
            .find(|(_, marker)| marker == want)
            .map(|(host, _)| *host)
            .expect("label host")
    };

    // Open the first label's cards by a real click on its button.
    let first_host = host_of(&first);
    click_label(&mut dom, state, first_host, &first);
    assert_eq!(state.peek().arrow_target(), Some(&first));

    // Hover the second label, then leave it. The open label keeps
    // its arrows the whole time, by derivation.
    let second_host = host_of(&second);
    fire_label_event(
        &mut dom,
        "pointerenter",
        pointer_event("mouse"),
        second_host,
    );
    assert_eq!(state.peek().pointer_hovered.as_ref(), Some(&second));
    assert_eq!(state.peek().arrow_target(), Some(&first));
    fire_label_event(
        &mut dom,
        "pointerleave",
        pointer_event("mouse"),
        second_host,
    );
    assert_eq!(state.peek().arrow_target(), Some(&first));
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("id=\"reference-tooltip-overlay\""), "{html}");
    assert!(html.contains("ref-highlight"), "{html}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn second_click_without_pointer_and_touch_leave_no_arrows() {
    let (first, _second) = label_fixture_markers();
    let (mut dom, state, hosts) = label_cards_dom();
    let identified = identify_label_hosts(&mut dom, state, &hosts);
    let host = identified
        .iter()
        .find(|(_, marker)| *marker == first)
        .map(|(host, _)| *host)
        .expect("the first label host");

    // A touch pointerenter writes no hover at all.
    fire_label_event(&mut dom, "pointerenter", pointer_event("touch"), host);
    assert!(state.peek().pointer_hovered.is_none());
    assert_eq!(state.peek().arrow_target(), None);

    // Two clicks with no pointer hover, as from Enter or Space on
    // a focused label, or from two taps. The second one closes
    // the cards and leaves no arrows behind.
    let button = click_label(&mut dom, state, host, &first);
    assert_eq!(state.peek().arrow_target(), Some(&first));
    fire_label_event(&mut dom, "click", mouse_click_event(), button);
    assert_eq!(state.peek().cards_open, ReferenceCardsOpen::Closed);
    assert_eq!(state.peek().arrow_target(), None);
    assert!(state.peek().pointer_hovered.is_none());
    let html = dioxus::ssr::render(&dom);
    assert!(!html.contains("id=\"reference-tooltip-overlay\""), "{html}");
    assert!(!html.contains("ref-highlight"), "{html}");
}

/// The markers of a layout with the text of each source word replaced by
/// `text`, so that only their identity can tell them apart.
#[requires(!text.is_empty())]
#[ensures(ret.len() == old(markers.len()))]
fn with_equal_stems(markers: Vec<ReferenceMarker>, text: &str) -> Vec<ReferenceMarker> {
    markers
        .into_iter()
        .map(|marker| ReferenceMarker {
            label: ReferenceLabel::new(
                text,
                WordKind::Gismu,
                NonZeroUsize::new(1),
                marker.label.slot.clone(),
            ),
            ..marker
        })
        .collect()
}

/// The keys of the markers that a view highlights while the pointer is on
/// `hovered`.
#[requires(true)]
#[ensures(true)]
fn highlighted_keys(
    markers: &[ReferenceMarker],
    hovered: &ReferenceMarker,
) -> Vec<ReferenceMarkerKey> {
    let state = new!(ReferenceInteractionState {
        pointer_hovered: Some(hovered_marker(hovered)),
        cards_open: ReferenceCardsOpen::Closed,
        overlay: None,
        measurement_id: 1,
    });
    markers
        .iter()
        .filter(|marker| gentufa::reference_marker_class(marker, &state).contains("ref-highlight"))
        .map(|marker| marker.key().expect("a generated marker has a source"))
        .collect()
}

/// The rect of the marker at `index`. No two markers share a row or a column.
#[requires(index < 1000)]
#[ensures(true)]
fn marker_test_rect(index: usize) -> ReferenceRect {
    let left = index as f64 * 40.0;
    let top = index as f64 * 100.0;
    new!(ReferenceRect {
        left,
        top,
        right: left + 10.0,
        bottom: top + 10.0,
    })
}

/// The arrows that the desktop measurement draws for `hovered`. The browser
/// measurement uses the same selection and the same pairs.
#[requires(true)]
#[ensures(true)]
fn measured_arrow_paths(markers: &[ReferenceMarker], hovered: &ReferenceMarker) -> Vec<String> {
    let metrics = gentufa::DesktopReferenceOverlayMetrics {
        width: 1000.0,
        height: 1000.0,
        overlay_left: 0.0,
        overlay_top: 0.0,
        markers: markers
            .iter()
            .enumerate()
            .map(|(index, marker)| gentufa::DesktopReferenceMarkerMetrics {
                key: marker
                    .key()
                    .expect("a generated marker has a source")
                    .to_string(),
                rect: marker_test_rect(index),
            })
            .collect(),
    };
    gentufa::reference_overlay_from_marker_metrics(&hovered_marker(hovered), metrics)
        .map(|overlay| overlay.paths.clone())
        .unwrap_or_default()
}

#[requires(source < markers.len() && target < markers.len())]
#[ensures(!ret.is_empty())]
fn arrow_between(markers: &[ReferenceMarker], source: usize, target: usize) -> String {
    let _ = markers;
    gentufa::reference_arrow_path(marker_test_rect(source), marker_test_rect(target))
}

#[requires(true)]
#[ensures(ret < markers.len())]
fn marker_index(markers: &[ReferenceMarker], wanted: &ReferenceMarker) -> usize {
    markers
        .iter()
        .position(|marker| marker.key() == wanted.key())
        .expect("the marker is in the layout")
}

/// The text of a label takes no part in the selection of markers. The two
/// sources of the first sentence end refer to the same word `ti`, and each
/// one has its own marker there.
#[test]
#[requires(true)]
#[ensures(true)]
fn reference_selection_follows_the_source_and_not_the_label() {
    let success = parsed_reference_fixture(REFERENCE_IDENTITY_TEXT);
    let ricpurdi = outgoing_marker(&success, "ricpurdi").clone();
    let ri = outgoing_marker(&success, "ri").clone();
    let on_ti = word_markers(&success, "ti", ReferenceMarkerRole::Referent);
    assert_eq!(on_ti.len(), 2);
    let target_of = |source: &ReferenceMarker| {
        let targets = on_ti
            .iter()
            .filter(|target| {
                source
                    .key()
                    .zip(target.key())
                    .is_some_and(|(source, target)| source.points_to(&target))
            })
            .copied()
            .collect::<Vec<_>>();
        let [target] = targets.as_slice() else {
            panic!("{} markers of ti belong to {source:?}", targets.len());
        };
        (*target).clone()
    };
    let pairs = [
        (ricpurdi.clone(), target_of(&ricpurdi)),
        (ri.clone(), target_of(&ri)),
    ];
    assert_ne!(pairs[0].1.key(), pairs[1].1.key());

    let generated = success
        .blocks_layout
        .blocks
        .iter()
        .flat_map(|block| block.ref_markers.iter().cloned())
        .collect::<Vec<_>>();
    let equal = with_equal_stems(generated.clone(), "ri");
    // One end of a reference can also show another text than the other end.
    let mut one_changed = equal.clone();
    let changed = marker_index(&equal, &pairs[0].1);
    one_changed[changed].label = ReferenceLabel::new("x", WordKind::Gismu, None, None);

    for markers in [&generated, &equal, &one_changed] {
        for (source, target) in &pairs {
            let pair = [source.key().unwrap(), target.key().unwrap()];
            let arrow = arrow_between(
                markers,
                marker_index(markers, source),
                marker_index(markers, target),
            );
            for hovered in [source, target] {
                let highlighted = highlighted_keys(markers, hovered);
                assert_eq!(highlighted.len(), 2, "{highlighted:?}");
                assert!(pair.iter().all(|key| highlighted.contains(key)));
                assert_eq!(measured_arrow_paths(markers, hovered), [arrow.clone()]);
            }
        }
    }
}

/// A source with two slots has one real target for each slot, so its family
/// has two arrows and not all four combinations.
#[test]
#[requires(true)]
#[ensures(true)]
fn reference_arrows_join_only_the_ends_of_one_link() {
    let success = parsed_reference_fixture("mi pe do klama");
    let markers = success
        .blocks_layout
        .blocks
        .iter()
        .flat_map(|block| block.ref_markers.iter().cloned())
        .filter(|marker| marker.label.stem == "pe")
        .collect::<Vec<_>>();
    let sources = markers
        .iter()
        .filter(|marker| marker.role == ReferenceMarkerRole::Reference)
        .collect::<Vec<_>>();
    assert_eq!(sources.len(), 2);
    assert_eq!(markers.len(), 4);
    let real_arrows = sources
        .iter()
        .map(|source| {
            let target = markers
                .iter()
                .find(|marker| source.key().unwrap().points_to(&marker.key().unwrap()))
                .expect("each edge has a target");
            assert_eq!(source.label, target.label);
            arrow_between(
                &markers,
                marker_index(&markers, source),
                marker_index(&markers, target),
            )
        })
        .collect::<BTreeSet<_>>();
    assert_eq!(real_arrows.len(), 2);
    for source in sources {
        assert_eq!(highlighted_keys(&markers, source).len(), 4);
        let arrows = measured_arrow_paths(&markers, source)
            .into_iter()
            .collect::<BTreeSet<_>>();
        assert_eq!(arrows, real_arrows);
    }

    // The two targets of the modal places have equal labels. The pointer on
    // the second one selects that one only, with its source.
    let success = parsed_reference_fixture("mi klama bau do bau ti");
    let markers = success
        .blocks_layout
        .blocks
        .iter()
        .flat_map(|block| block.ref_markers.iter().cloned())
        .collect::<Vec<_>>();
    let klama = outgoing_marker(&success, "klama");
    let first = word_markers(&success, "do", ReferenceMarkerRole::Referent);
    let second = word_markers(&success, "ti", ReferenceMarkerRole::Referent);
    let ([first], [second]) = (first.as_slice(), second.as_slice()) else {
        panic!("each modal target has one marker");
    };
    assert_eq!(first.label, second.label);
    let highlighted = highlighted_keys(&markers, second);
    assert_eq!(highlighted.len(), 2, "{highlighted:?}");
    assert!(highlighted.contains(&klama.key().unwrap()));
    assert!(highlighted.contains(&second.key().unwrap()));
    assert_eq!(
        measured_arrow_paths(&markers, second),
        [arrow_between(
            &markers,
            marker_index(&markers, klama),
            marker_index(&markers, second),
        )]
    );
}

/// A word can have several references with the same label. Its box shows that
/// label once, and the label carries every link.
#[test]
#[requires(true)]
#[ensures(true)]
fn one_label_carries_all_the_links_of_its_source_and_slot() {
    for (text, word, targets) in [
        // Both links of `ri` go to `lo zarci`.
        (
            "la .alis. klama lo zarci .i ri goi ko'a blanu",
            "ri",
            vec!["lo zarci"],
        ),
        // The second `ko'a` names `le mlatu` and refers to `le gerku`.
        (
            "le gerku goi ko'a cu jersi le mlatu goi ko'a .i ko'a cu tatpi binxo",
            "ko'a",
            vec!["le gerku goi ko'a", "le mlatu goi ko'a"],
        ),
    ] {
        let success = parsed_reference_fixture(text);
        for boxes in [
            success
                .blocks_layout
                .blocks
                .iter()
                .map(|block| block.ref_markers.clone())
                .collect::<Vec<_>>(),
            success
                .tree_rows
                .iter()
                .map(|row| row.ref_markers.clone())
                .collect::<Vec<_>>(),
        ] {
            for markers in &boxes {
                let labels = markers
                    .iter()
                    .map(|marker| (marker.role == ReferenceMarkerRole::Reference, &marker.label))
                    .collect::<BTreeSet<_>>();
                assert_eq!(labels.len(), markers.len(), "{text}: {markers:?}");
            }
            let markers = boxes.concat();
            let sources = markers
                .iter()
                .filter(|marker| {
                    marker.role == ReferenceMarkerRole::Reference && marker.sources.len() > 1
                })
                .collect::<Vec<_>>();
            let [source] = sources.as_slice() else {
                panic!("{text}: {} labels carry several links", sources.len());
            };
            assert_eq!(source.label.stem, word);
            assert_eq!(source.sources.len(), 2);
            let source_key = source.key().unwrap();
            let ends = markers
                .iter()
                .filter(|marker| source_key.points_to(&marker.key().unwrap()))
                .collect::<Vec<_>>();
            assert_eq!(ends.len(), targets.len(), "{text}");
            assert!(ends.iter().all(|end| end.label == source.label));
            let arrow_to = |end: &ReferenceMarker| {
                arrow_between(
                    &markers,
                    marker_index(&markers, source),
                    marker_index(&markers, end),
                )
            };

            // The source shows one arrow for each target box.
            assert_eq!(highlighted_keys(&markers, source).len(), 1 + ends.len());
            assert_eq!(
                measured_arrow_paths(&markers, source)
                    .into_iter()
                    .collect::<BTreeSet<_>>(),
                ends.iter()
                    .map(|end| arrow_to(end))
                    .collect::<BTreeSet<_>>()
            );
            // Each target box shows its own links only.
            for end in &ends {
                let highlighted = highlighted_keys(&markers, end);
                assert_eq!(highlighted.len(), 2, "{highlighted:?}");
                assert!(highlighted.contains(&source_key));
                assert!(highlighted.contains(&end.key().unwrap()));
                assert_eq!(measured_arrow_paths(&markers, end), [arrow_to(end)]);
            }

            let rows = &source.tooltip.as_ref().expect("a source has a card").rows;
            assert!(rows.iter().all(|row| row.label == source.label));
            let mut row_targets = rows
                .iter()
                .map(|row| row.target_text.as_str())
                .collect::<Vec<_>>();
            row_targets.sort_unstable();
            assert_eq!(row_targets, targets, "{text}");
        }
    }
}

/// The keys of the labels in `html` that `selected` accepts. The argument is
/// the start tag of the element that carries the key.
#[requires(true)]
#[ensures(true)]
fn rendered_keys(html: &str, selected: impl Fn(&str) -> bool) -> Vec<ReferenceMarkerKey> {
    html.split('<')
        .filter_map(|element| {
            let tag = element.split_once('>')?.0;
            let key = tag.split_once("data-ref-key=\"")?.1.split_once('"')?.0;
            selected(tag).then(|| key.parse().expect("the page writes a valid key"))
        })
        .collect()
}

/// The keys of the labels whose button is expanded.
#[requires(true)]
#[ensures(true)]
fn expanded_keys(html: &str) -> Vec<ReferenceMarkerKey> {
    html.split("<button")
        .skip(1)
        .filter(|button| {
            button.split_once('>').is_some_and(|(tag, _)| {
                tag.contains("aria-expanded=true") || tag.contains("aria-expanded=\"true\"")
            })
        })
        .flat_map(|button| rendered_keys(slice_between(button, "", "</button>"), |_| true))
        .collect()
}

/// The page writes the identity of each label in the blocks and in the tree.
/// While the cards of one label are open, the pointer on another label
/// changes neither the arrows nor the open button. A click moves both.
#[test]
#[requires(true)]
#[ensures(true)]
fn open_cards_belong_to_one_label_in_the_blocks_and_in_the_tree() {
    let success = parsed_reference_fixture(REFERENCE_IDENTITY_TEXT);
    let ricpurdi = hovered_marker(outgoing_marker(&success, "ricpurdi"));
    let ri = hovered_marker(outgoing_marker(&success, "ri"));
    let (mut dom, state, hosts) = label_cards_dom_for(REFERENCE_IDENTITY_TEXT);
    let identified = identify_label_hosts(&mut dom, state, &hosts);
    let host_of = |want: &HoveredReference| {
        identified
            .iter()
            .find(|(_, marker)| marker == want)
            .map(|(host, _)| *host)
            .expect("label host")
    };
    let views = |dom: &VirtualDom| {
        let html = dioxus::ssr::render(dom);
        [
            slice_between(&html, "id=\"label-blocks\"", "id=\"label-tree\"").to_owned(),
            slice_between(&html, "id=\"label-tree\"", "id=\"label-end\"").to_owned(),
        ]
    };
    let all = success
        .blocks_layout
        .blocks
        .iter()
        .flat_map(|block| block.ref_markers.iter())
        .map(|marker| marker.key().unwrap())
        .collect::<HashSet<_>>();
    for view in views(&dom) {
        let rendered = rendered_keys(&view, |_| true);
        assert_eq!(rendered.len(), all.len());
        assert_eq!(rendered.into_iter().collect::<HashSet<_>>(), all);
    }

    click_label(&mut dom, state, host_of(&ricpurdi), &ricpurdi);
    fire_label_event(
        &mut dom,
        "pointerenter",
        pointer_event("mouse"),
        host_of(&ri),
    );
    for (step, open) in [&ricpurdi, &ri].into_iter().enumerate() {
        if step == 1 {
            click_label(&mut dom, state, host_of(&ri), &ri);
        }
        for view in views(&dom) {
            assert_eq!(
                expanded_keys(&view),
                std::slice::from_ref(&open.key),
                "{view}"
            );
            let highlighted = rendered_keys(&view, |tag| tag.contains("ref-highlight"));
            assert_eq!(highlighted.len(), 2, "{highlighted:?}");
            assert!(highlighted.iter().all(|key| open.key.selects(key)));
        }
    }
}

/// The formula of a label has a subscript only for an occurrence number, and
/// the row of a card repeats the stem of its label.
#[test]
#[requires(true)]
#[ensures(true)]
fn lengthened_stems_appear_in_the_labels_and_in_the_card_rows() {
    let success = parsed_reference_fixture(REFERENCE_IDENTITY_TEXT);
    let (mut dom, state, hosts) = label_cards_dom_for(REFERENCE_IDENTITY_TEXT);
    let identified = identify_label_hosts(&mut dom, state, &hosts);
    let ricpurdi_stem = "<mi>𝑟𝑖𝑐</mi>";
    let ri_stem = "<msub><mi>𝑟𝑖</mi><mtext>1</mtext></msub>";
    let html = dioxus::ssr::render(&dom);
    for (start, end) in [
        ("id=\"label-blocks\"", "id=\"label-tree\""),
        ("id=\"label-tree\"", "id=\"label-end\""),
    ] {
        let view = slice_between(&html, start, end);
        // Each reference shows its stem at the source and at `ti`.
        assert_eq!(view.matches(ricpurdi_stem).count(), 2, "{view}");
        assert_eq!(view.matches(ri_stem).count(), 2, "{view}");
        assert!(!view.contains("<msub><mi>𝑟𝑖𝑐"), "{view}");
    }
    for (word, stem) in [("ricpurdi", ricpurdi_stem), ("ri", ri_stem)] {
        let source = hovered_marker(outgoing_marker(&success, word));
        let host = identified
            .iter()
            .find(|(_, marker)| *marker == source)
            .map(|(host, _)| *host)
            .expect("label host");
        click_label(&mut dom, state, host, &source);
        let html = dioxus::ssr::render(&dom);
        let row = html
            .split("class=\"reference-resolution-tooltip\"")
            .nth(1)
            .expect("the card has a row");
        assert!(row.contains(stem), "{word}: {row}");
    }
}

#[invariant(::ReferenceLabelPage => true)]
#[derive(Clone, PartialEq, Routable)]
enum ReferenceLabelRoute {
    #[route("/")]
    ReferenceLabelPage {},
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn ReferenceLabelApp() -> Element {
    rsx! { Router::<ReferenceLabelRoute> {} }
}

/// The blocks and the tree of `mi klama fi'o tavla do bau la lojban` in
/// Cyrillic and in Zbalermorna. A label with a tooltip reads the router
/// base path, so the page runs inside a router.
#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn ReferenceLabelPage() -> Element {
    rsx! {
        div { id: "probe-cyrillic", { reference_label_probe(GentufaOrthography::Cyrillic) } }
        div { id: "probe-zbalermorna", { reference_label_probe(GentufaOrthography::Zbalermorna) } }
        div { id: "probe-done" }
    }
}

/// The blocks and the tree of the probe text, parsed and drawn in `orthography`.
#[requires(true)]
#[ensures(true)]
fn reference_label_probe(orthography: GentufaOrthography) -> Element {
    let options = GentufaWebOptions {
        orthography,
        ..GentufaWebOptions::default()
    };
    let GentufaWebResult::Success(success) = jbotci_web_core::parse_gentufa_indexed_for_web(
        &jbotci_source::IndexedSource::borrowed("mi klama fi'o tavla do bau la lojban"),
        &options,
    ) else {
        panic!("the probe text parses");
    };
    let hover = use_signal(ReferenceInteractionState::default);
    let activity = use_signal(AsyncActivityState::default);
    let export_task = use_signal(|| None);
    rsx! {
        div { class: "probe-blocks",
            { render_page_find_node(&gentufa::gentufa_blocks_view(&success, false, orthography, hover, activity, export_task, use_signal(|| None), gentufa::GentufaResultSerial::fresh(), None), &PageFindPaint::default()) }
        }
        div { class: "probe-tree",
            { render_page_find_node(&gentufa::gentufa_tree_view(&success, orthography, hover), &PageFindPaint::default()) }
        }
        div { class: "probe-end" }
    }
}

/// The web blocks and tree write the Lojban words of a reference label in
/// the page orthography: the selbri abbreviation and the words of a modal
/// tag. Place numbers keep the math digits.
#[test]
#[requires(true)]
#[ensures(true)]
fn web_reference_labels_use_the_page_orthography() {
    let mut dom = VirtualDom::new(ReferenceLabelApp);
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    for (section, next, stem, modal, bau) in [
        (
            "id=\"probe-cyrillic\"",
            "id=\"probe-zbalermorna\"",
            "к",
            "⟨фио тавла⟩",
            "⟨баў⟩",
        ),
        (
            "id=\"probe-zbalermorna\"",
            "id=\"probe-done\"",
            "\u{ED82}",
            "⟨\u{ED83}\u{EDA2}\u{ED8A}\u{EDA3} \u{ED81}\u{EDA0}\u{ED93}\u{ED84}\u{EDA0}⟩",
            "⟨\u{ED90}\u{EDA9}⟩",
        ),
    ] {
        let section_html = slice_between(&html, section, next);
        for (start, end) in [
            ("class=\"probe-blocks\"", "class=\"probe-tree\""),
            ("class=\"probe-tree\"", "class=\"probe-end\""),
        ] {
            let view = slice_between(section_html, start, end);
            for expected in [format!("<mi>{stem}</mi>"), modal.to_owned(), bau.to_owned()] {
                assert!(
                    view.contains(&expected),
                    "{section} {start}: {expected}: {view}"
                );
            }
            assert!(view.contains("⟨𝟣⟩"), "{section} {start}: {view}");
            assert!(
                !view.contains('𝑘') && !view.contains('𝖿'),
                "{section} {start}: {view}"
            );
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn card_link_html() -> String {
    let mut dom = VirtualDom::new(CardLinkApp);
    dom.rebuild_in_place();
    dioxus::ssr::render(&dom)
}

#[requires(true)]
#[bityzba::expensive_requires(html.contains(start) && html.contains(end))]
#[ensures(ret.starts_with(start))]
fn slice_between<'a>(html: &'a str, start: &str, end: &str) -> &'a str {
    let from = html
        .find(start)
        .unwrap_or_else(|| panic!("missing {start}"));
    let to = html[from + start.len()..]
        .find(end)
        .unwrap_or_else(|| panic!("missing {end}"))
        + from
        + start.len();
    &html[from..to]
}

#[requires(true)]
#[bityzba::expensive_requires(html.contains("<a "))]
#[ensures(ret.starts_with("<a ") && ret.ends_with('>'))]
fn first_anchor_open(html: &str) -> &str {
    let at = html
        .find("<a ")
        .unwrap_or_else(|| panic!("missing anchor in {html}"));
    let end = html[at..]
        .find('>')
        .unwrap_or_else(|| panic!("anchor has no end in {html}"))
        + at;
    &html[at..=end]
}

#[requires(true)]
#[ensures(true)]
fn anchor_open_with(html: &str, class_name: &str, href: &str) -> Option<usize> {
    let class_attr = format!("class=\"{class_name}\"");
    let href_attr = format!("href=\"{href}\"");
    let mut offset = 0;
    while let Some(rel) = html[offset..].find("<a ") {
        let at = offset + rel;
        let end = html[at..].find('>')? + at;
        let open = &html[at..=end];
        if open.contains(&class_attr) && open.contains(&href_attr) {
            return Some(at);
        }
        offset = end + 1;
    }
    None
}

#[requires(true)]
#[ensures(true)]
fn assert_no_nested_activators(html: &str) {
    let mut link_depth = 0_i32;
    let mut button_depth = 0_i32;
    let mut offset = 0;
    while let Some(rel) = html[offset..].find('<') {
        let at = offset + rel;
        let rest = &html[at..];
        if rest.starts_with("</a>") {
            link_depth -= 1;
            assert!(link_depth >= 0, "extra link close");
            offset = at + 4;
            continue;
        }
        if rest.starts_with("</button>") {
            button_depth -= 1;
            assert!(button_depth >= 0, "extra button close");
            offset = at + 9;
            continue;
        }
        if rest.starts_with("<a ") || rest.starts_with("<a>") {
            assert_eq!(link_depth, 0, "a link sits inside a link at {at}");
            assert_eq!(button_depth, 0, "a link sits inside a button at {at}");
            link_depth += 1;
        } else if rest.starts_with("<button ") || rest.starts_with("<button>") {
            assert_eq!(link_depth, 0, "a button sits inside a link at {at}");
            assert_eq!(button_depth, 0, "a button sits inside a button at {at}");
            button_depth += 1;
        }
        offset = at + 1;
    }
    assert_eq!(link_depth, 0);
    assert_eq!(button_depth, 0);
}

#[requires(true)]
#[ensures(true)]
fn gentufa_app_dom(initial_path: &str) -> AppTestDom {
    static CONVERTER: std::sync::Once = std::sync::Once::new();
    CONVERTER.call_once(|| {
        dioxus::html::set_event_converter(Box::new(dioxus::html::SerializedHtmlEventConverter));
    });
    let navigator_slot = Rc::new(std::cell::Cell::new(None::<Navigator>));
    let interaction_slot = Rc::new(std::cell::Cell::new(
        None::<Signal<ReferenceInteractionState>>,
    ));
    let gimfihi_slot = Rc::new(std::cell::Cell::new(GimfihiTestSlot::default()));
    let history: Rc<dyn dioxus::history::History> = Rc::new(
        dioxus::history::MemoryHistory::with_initial_path(initial_path),
    );
    let mut dom = VirtualDom::new(App)
        .with_root_context(history)
        .with_root_context(navigator_slot.clone())
        .with_root_context(interaction_slot.clone())
        .with_root_context(gimfihi_slot.clone());
    dom.rebuild_in_place();
    for _ in 0..8 {
        dom.render_immediate_to_vec();
    }
    AppTestDom {
        dom,
        navigator_slot,
        interaction_slot,
        gimfihi_slot,
    }
}

#[invariant(true)]
struct AppTestDom {
    dom: VirtualDom,
    navigator_slot: Rc<std::cell::Cell<Option<Navigator>>>,
    interaction_slot: Rc<std::cell::Cell<Option<Signal<ReferenceInteractionState>>>>,
    gimfihi_slot: Rc<std::cell::Cell<GimfihiTestSlot>>,
}

impl AppTestDom {
    #[requires(true)]
    #[ensures(true)]
    fn flush(&mut self) {
        for _ in 0..6 {
            self.dom.render_immediate_to_vec();
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn state(&self) -> Signal<ReferenceInteractionState> {
        self.interaction_slot
            .get()
            .expect("mounted app interaction state")
    }

    #[requires(true)]
    #[ensures(true)]
    fn gimfihi(&self) -> (Signal<GimfihiWebState>, Signal<GimfihiAsyncResultState>) {
        let slot = self.gimfihi_slot.take();
        let pair = (
            slot.committed.expect("mounted app gimfihi committed state"),
            slot.result.expect("mounted app gimfihi result state"),
        );
        self.gimfihi_slot.set(GimfihiTestSlot {
            committed: Some(pair.0),
            result: Some(pair.1),
        });
        pair
    }

    #[requires(true)]
    #[ensures(true)]
    fn navigator(&self) -> Navigator {
        self.navigator_slot.get().expect("mounted app navigator")
    }

    #[requires(true)]
    #[ensures(true)]
    fn html(&self) -> String {
        dioxus::ssr::render(&self.dom)
    }
}

#[requires(true)]
#[ensures(true)]
fn gentufa_route(path: &str) -> JbotciRoute {
    jbotci_route_from_href("", path).expect("test route should parse")
}

#[requires(true)]
#[ensures(true)]
fn arrow_marker() -> HoveredReference {
    // The outgoing reference of klama in the fixture text, with the
    // rendered label `->k`.
    let success = parsed_reference_fixture("lo prenu cu klama");
    hovered_marker(outgoing_marker(&success, "klama"))
}

/// Collect the label hosts that the latest renders created,
/// as recorded in the mutations. Each host is paired with the
/// click target of its button, which the mutations list right
/// after the host's own listeners.
#[requires(true)]
#[ensures(true)]
fn record_label_hosts(app: &mut AppTestDom) -> Vec<(ElementId, ElementId)> {
    let mut hosts: Vec<(ElementId, ElementId)> = Vec::new();
    let mut current_host: Option<ElementId> = None;
    for _ in 0..12 {
        let mutations = app.dom.render_immediate_to_vec();
        for mutation in &mutations.edits {
            if let Mutation::NewEventListener { name, id } = mutation {
                if name == "pointerenter" {
                    current_host = Some(*id);
                    if !hosts.iter().any(|(host, _)| host == id) {
                        hosts.push((*id, *id));
                    }
                } else if name == "click"
                    && let Some(host) = current_host
                    && let Some(pair) = hosts.iter_mut().find(|(known, _)| *known == host)
                    && pair.0 == pair.1
                {
                    pair.1 = *id;
                }
            }
        }
    }
    hosts
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[requires(true)]
#[ensures(true)]
fn real_settings_file_value_does_not_reach_mounted_app() {
    const CHILD_FLAG: &str = "JBOTCI_UI_SETTINGS_CHILD";
    if std::env::var_os(CHILD_FLAG).is_some() {
        // The child mounts the App with the test settings path in its own
        // environment. No parent thread takes part in that mount.
        let app = gentufa_app_dom("/gentufa?text=mi+klama");
        let html = app.html();
        assert!(html.contains("orthography-latin"), "{html}");
        assert!(!html.contains("orthography-zbalermorna"), "{html}");
        std::process::exit(test_child_deadline::TEST_CHILD_PASSED);
    }
    // The parent owns the temporary directory and passes the
    // configuration root to the child. Its own environment stays as it
    // is on every path, and no other test thread can see a change.
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time after the epoch")
        .as_nanos();
    let config_root = std::env::temp_dir().join(format!(
        "jbotci-ui-settings-test-{}-{unique}",
        std::process::id()
    ));
    let settings_dir = config_root.join("jbotci");
    std::fs::create_dir_all(&settings_dir).expect("create the test configuration directory");
    std::fs::write(
        settings_dir.join("ui-settings.json"),
        "{\"jbotci.script\": \"zbalermorna\"}",
    )
    .expect("write the test settings file");
    let mut child = std::process::Command::new(std::env::current_exe().expect("test executable"))
        .args([
            "--exact",
            "tooltip_dom_tests::real_settings_file_value_does_not_reach_mounted_app",
            "--nocapture",
        ])
        .env(CHILD_FLAG, "1")
        .env("XDG_CONFIG_HOME", &config_root)
        .spawn()
        .expect("start the settings proof child");
    let status =
        test_child_deadline::wait_for_test_child(&mut child, std::time::Duration::from_secs(120))
            .expect("the settings proof child exits before its deadline");
    let _ = std::fs::remove_dir_all(&config_root);
    assert_eq!(
        status.code(),
        Some(test_child_deadline::TEST_CHILD_PASSED),
        "the settings proof child failed: {status}"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn reference_labels_show_one_card_per_dictionary_entry() {
    let mut app = gentufa_app_dom("/gentufa?text=");
    let navigator = app.navigator();
    let state = app.state();
    let target = gentufa_route("/gentufa?text=mi+klaklama&dialect=%28%29&glosses=true");
    app.dom.in_scope(ScopeId::ROOT, || navigator.push(target));
    let hosts = record_label_hosts(&mut app);

    for role in [
        ReferenceMarkerRole::Reference,
        ReferenceMarkerRole::Referent,
    ] {
        let click_target = hosts
            .iter()
            .find_map(|&(host, click_target)| {
                fire_label_event(&mut app.dom, "pointerenter", pointer_event("mouse"), host);
                let hover = state.peek();
                hover
                    .pointer_hovered
                    .as_ref()
                    .filter(|marker| marker.key.role() == role)
                    .map(|_| click_target)
            })
            .expect("the sentence has a label for each reference role");
        fire_label_event(&mut app.dom, "click", mouse_click_event(), click_target);
        app.flush();
        assert_eq!(
            state
                .peek()
                .cards_open
                .marker()
                .map(|marker| marker.key.role()),
            Some(role)
        );

        let html = app.html();
        let (_, overlay) = html
            .split_once("id=\"reference-tooltip-overlay\"")
            .expect("clicking the label opens its cards");
        assert_eq!(
            overlay.matches("class=\"tooltip-word\"").count(),
            2,
            "{role:?}"
        );
        let compound = anchor_open_with(overlay, "tooltip-word", "/vlacku/klaklama")
            .expect("the compound card has a dictionary link");
        let component = anchor_open_with(overlay, "tooltip-word", "/vlacku/klama")
            .expect("the component card has a dictionary link");
        assert!(compound < component, "{role:?}");
    }
}

/// Shared body of the shell reset cases. Start on `mi klama`,
/// push `lo prenu cu klama`, then hover its rendered `->k`
/// label with a real mouse `pointerenter`. With
/// `hover_and_click`, also click that label. Each event and
/// each navigation is flushed. Then go back in history to
/// `mi klama` and assert that nothing of the label remains:
/// no arrow target, no open cards, no overlay.
#[requires(true)]
#[ensures(true)]
fn shell_reset_case(hover_and_click: bool) {
    let mut app = gentufa_app_dom("/gentufa?text=mi+klama");
    let navigator = app.navigator();
    let state = app.state();
    let marker = arrow_marker();
    assert!(app.html().contains("klama"), "{}", app.html());

    let target = gentufa_route("/gentufa?text=lo+prenu+cu+klama");
    app.dom.in_scope(ScopeId::ROOT, || navigator.push(target));
    let hosts = record_label_hosts(&mut app);
    assert!(app.html().contains("prenu"), "{}", app.html());
    assert!(!hosts.is_empty(), "the pushed page rendered labels");

    let mut arrow_host = None;
    for (host, click_target) in &hosts {
        fire_label_event(&mut app.dom, "pointerenter", pointer_event("mouse"), *host);
        app.flush();
        if state.peek().pointer_hovered.as_ref() == Some(&marker) {
            arrow_host = Some((*host, *click_target));
            break;
        }
    }
    let (_, click_target) = arrow_host.expect("the ->k label took the mouse hover");
    assert_eq!(state.peek().arrow_target(), Some(&marker));
    assert_eq!(state.peek().cards_open, ReferenceCardsOpen::Closed);
    assert!(state.peek().overlay.is_none());

    if hover_and_click {
        fire_label_event(&mut app.dom, "click", mouse_click_event(), click_target);
        app.flush();
        assert!(state.peek().cards_open.is_label_click_for(&marker));
        assert_eq!(state.peek().arrow_target(), Some(&marker));
        let html = app.html();
        assert!(html.contains("id=\"reference-tooltip-overlay\""), "{html}");
        assert!(
            html.contains("data-reference-tooltip-mode=\"label-click\""),
            "{html}"
        );
    }

    assert!(app.dom.in_scope(ScopeId::ROOT, || navigator.can_go_back()));
    app.dom.in_scope(ScopeId::ROOT, || navigator.go_back());
    app.flush();
    assert!(app.html().contains("klama"), "{}", app.html());
    assert_eq!(state.peek().arrow_target(), None);
    assert_eq!(state.peek().cards_open, ReferenceCardsOpen::Closed);
    assert!(state.peek().pointer_hovered.is_none());
    assert!(state.peek().overlay.is_none());
    let html = app.html();
    assert!(!html.contains("id=\"reference-tooltip-overlay\""), "{html}");
    assert!(!html.contains("ref-highlight"), "{html}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn shell_reset_after_mouse_hover_clears_stale_arrows() {
    shell_reset_case(false);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn shell_reset_after_mouse_click_clears_stale_arrows() {
    shell_reset_case(true);
}

/// Drive a gimfihi page through the real `App` and bound the
/// number of render ticks, so a compute loop or a stuck loading
/// state fails fast instead of hanging. Return the gimfihi
/// compute requests that the page made and the final result.
#[requires(true)]
#[ensures(true)]
fn run_gimfihi_page(path: &str) -> (usize, GimfihiAsyncResultState, GimfihiWebState) {
    const MAX_TICKS: usize = 100;
    start_recording_compute_channels();
    let mut app = gentufa_app_dom(path);
    let mut ticks = 0;
    loop {
        ticks += 1;
        app.dom.render_immediate_to_vec();
        let (_, result) = app.gimfihi();
        if result.peek().result.output.is_some() && !result.peek().loading {
            // Settle: effects queued behind the compute finish on
            // later ticks (a re-triggered compute launches there),
            // so run a few more before counting anything.
            for _ in 0..8 {
                app.dom.render_immediate_to_vec();
            }
            break;
        }
        if ticks >= MAX_TICKS {
            // Stop here so the caller's assertions fail on the
            // loop or the stuck state instead of this test
            // hanging on a page that never settles.
            break;
        }
    }
    let computes = recorded_compute_channels()
        .iter()
        .filter(|channel| channel.as_str() == COMPUTE_CHANNEL_GIMFIHI)
        .count();
    stop_recording_compute_channels();
    let (committed_signal, result_signal) = app.gimfihi();
    let committed = committed_signal.peek().clone();
    let result = result_signal.peek().clone();
    (computes, result, committed)
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_highlight_outside_winner_does_not_loop_the_compute() {
    let (computes, result, committed) = run_gimfihi_page(
        "/gimfihi?preset=1995&source=cmn%3A%3Auan&source=hin%3A%3Arakan&source=eng%3A%3Aekspekt&source=spa%3A%3Aesper&source=rus%3A%3Apredpologa&source=ara%3A%3Amulud&count=1&highlight=kanpe",
    );
    assert_eq!(
        computes, 1,
        "the highlight case launched {computes} gimfihi computes instead of one"
    );
    assert!(result.result.output.is_some());
    assert!(
        !gimfihi_result_panel_is_loading(&committed, &result),
        "the highlight case is stuck loading"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_plain_source_does_not_stay_stuck_on_loading() {
    let (computes, result, committed) = run_gimfihi_page(
        "/gimfihi?preset=1995&source=cmn%3A%3Auan&source=hin%3A%3Arakan&source=eng%3A%3Aekspekt&source=spa%3A%3Aesper&source=rus%3A%3Apredpologa&source=ara%3A%3Amulud&count=1",
    );
    assert_eq!(
        computes, 1,
        "the plain case launched {computes} gimfihi computes instead of one"
    );
    assert!(result.result.output.is_some());
    assert!(
        !gimfihi_result_panel_is_loading(&committed, &result),
        "the plain case is stuck loading"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn reference_refresh_after_dom_drop_does_not_panic() {
    let (first, _second) = label_fixture_markers();
    let (mut dom, state, hosts) = label_cards_dom();
    let identified = identify_label_hosts(&mut dom, state, &hosts);
    let host = identified
        .iter()
        .find(|(_, marker)| *marker == first)
        .map(|(host, _)| *host)
        .expect("the first label host");

    // Show the arrows, so a frame of the loop is conceptually
    // pending, then drop the whole VirtualDom under it.
    fire_label_event(&mut dom, "pointerenter", pointer_event("mouse"), host);
    assert_eq!(state.peek().arrow_target(), Some(&first));
    drop(dom);

    // The next frame's step reads the dropped state: it must end
    // the refresh quietly instead of panicking on the box. The
    // host harness has no frame loop, so the stop itself is not
    // shown here; it follows from the Dioxus spawn registration.
    refresh_reference_hover(state);
    assert!(state.try_peek().is_err());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn label_pointermove_restores_hover_that_a_reset_cleared() {
    let (first, second) = label_fixture_markers();
    let (mut dom, state, hosts) = label_cards_dom();
    let identified = identify_label_hosts(&mut dom, state, &hosts);
    let host_of = |want: &HoveredReference| {
        identified
            .iter()
            .find(|(_, marker)| marker == want)
            .map(|(host, _)| *host)
            .expect("label host")
    };
    let first_host = host_of(&first);
    let second_host = host_of(&second);

    // Hover the first label: arrows show.
    fire_label_event(&mut dom, "pointerenter", pointer_event("mouse"), first_host);
    assert_eq!(state.peek().arrow_target(), Some(&first));

    // A reset clears the hover while the pointer still rests on
    // the label: no arrows, and no event will re-enter it.
    dom.in_scope(ScopeId::ROOT, || reset_reference_interaction(state));
    assert_eq!(state.peek().arrow_target(), None);
    assert!(state.peek().pointer_hovered.is_none());

    // A move on the label restores the hover and its arrows.
    fire_label_event(&mut dom, "pointermove", pointer_event("mouse"), first_host);
    assert_eq!(state.peek().pointer_hovered.as_ref(), Some(&first));
    assert_eq!(state.peek().arrow_target(), Some(&first));

    // Reset again, then move over the OTHER label: the move
    // states that label's hover, not the first one's arrows.
    dom.in_scope(ScopeId::ROOT, || reset_reference_interaction(state));
    assert_eq!(state.peek().arrow_target(), None);
    fire_label_event(&mut dom, "pointermove", pointer_event("mouse"), second_host);
    assert_eq!(state.peek().pointer_hovered.as_ref(), Some(&second));

    // A second move on the same label writes nothing new: the
    // hover was already stated.
    fire_label_event(&mut dom, "pointermove", pointer_event("mouse"), second_host);
    assert_eq!(state.peek().pointer_hovered.as_ref(), Some(&second));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pen_hover_shows_arrows_tap_opens_cards_and_pen_leave_clears() {
    let (first, _second) = label_fixture_markers();
    let (mut dom, state, hosts) = label_cards_dom();
    let identified = identify_label_hosts(&mut dom, state, &hosts);
    let host = identified
        .iter()
        .find(|(_, marker)| *marker == first)
        .map(|(host, _)| *host)
        .expect("the first label host");

    // A hovering pen behaves like a mouse: arrows, no cards.
    // (A pen that cannot hover sends this enter just before its
    // contact, so the same sequence is also its tap's start.)
    fire_label_event(&mut dom, "pointerenter", pointer_event("pen"), host);
    assert_eq!(state.peek().pointer_hovered.as_ref(), Some(&first));
    assert_eq!(state.peek().arrow_target(), Some(&first));
    assert_eq!(state.peek().cards_open, ReferenceCardsOpen::Closed);

    // The pen's tap opens the cards, as a finger tap does, and
    // the arrows stay while they are open.
    click_label(&mut dom, state, host, &first);
    assert!(state.peek().cards_open.is_label_click_for(&first));
    assert_eq!(state.peek().arrow_target(), Some(&first));

    // A second tap closes the cards. The pen is still down (no
    // leave yet), so its hover alone legitimately shows the
    // arrows, exactly like a resting mouse would.
    click_label(&mut dom, state, host, &first);
    assert_eq!(state.peek().cards_open, ReferenceCardsOpen::Closed);
    assert_eq!(state.peek().arrow_target(), Some(&first));

    // The pen leaves: no stuck hover and no stuck arrows remain.
    fire_label_event(&mut dom, "pointerleave", pointer_event("pen"), host);
    assert!(state.peek().pointer_hovered.is_none());
    assert_eq!(state.peek().arrow_target(), None);
    assert_eq!(state.peek().cards_open, ReferenceCardsOpen::Closed);
    assert!(state.peek().overlay.is_none());
}
