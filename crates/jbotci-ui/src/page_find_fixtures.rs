// Page models for the page-find tests. The SSR tests and the browser
// page-find harness inject the same states, so both build them here.
use super::*;
use jbotci_gentufa::ReferenceMarkerKind;
use jbotci_gentufa::WordKind;
use jbotci_output::mekso::{MeksoExpr, MeksoExprData, NotationOrigin, WordSpan};
use jbotci_web_core::{
    GentufaCell, GentufaIpaText, GentufaIpaTextData, GentufaMeksoRun, GentufaMeksoRunData,
};

#[requires(true)]
#[ensures(true)]
pub(crate) fn gimfihi_test_state(count: usize, show_collisions: bool) -> GimfihiWebState {
    let mut state = GimfihiWebState::default();
    state.count = count;
    state.show_collisions = show_collisions;
    state.sources[0].word = "cat".to_owned();
    state
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn gimfihi_test_candidate(word: &str, rafsi: serde_json::Value) -> GimfihiCandidate {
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
pub(crate) fn gimfihi_test_result(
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

/// A vlacku card for the page-find tests, with no text outside the headword
/// and the decomposition.
#[requires(!word.is_empty())]
#[ensures(ret.word == word)]
pub(crate) fn page_find_vlacku_card(
    word: &str,
    decomposition: Vec<VlackuCompositionPiece>,
) -> VlackuWebCard {
    new!(VlackuWebCard {
        entry_index: None,
        rank: 1,
        word: word.to_owned(),
        display_word: word.to_owned(),
        word_type: Some("lujvo".to_owned()),
        word_type_key: Some("lujvo".to_owned()),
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
pub(crate) fn page_find_piece(
    kind: VlackuCompositionPieceKind,
    surface: &str,
    source: &str,
) -> VlackuCompositionPiece {
    VlackuCompositionPiece {
        kind,
        surface: surface.to_owned(),
        display_surface: surface.to_owned(),
        sources: vec![new!(struct jbotci_web_core::VlackuCompositionSource {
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
pub(crate) fn page_find_hyphen(surface: &str) -> VlackuCompositionPiece {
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
pub(crate) fn page_find_composition_cards() -> Vec<VlackuWebCard> {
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

/// A ready result for the committed state of `result`.
#[requires(true)]
#[ensures(ret.state.as_ref() == Some(&result.state))]
pub(crate) fn vlacku_test_result_state(result: &VlackuWebResult) -> VlackuAsyncResultState {
    VlackuAsyncResultState {
        state: Some(result.state.clone()),
        result: result.clone(),
        ..VlackuAsyncResultState::default()
    }
}

/// A gentufa error result with one diagnostic on `zoi`.
#[requires(true)]
#[ensures(true)]
pub(crate) fn gentufa_diagnostic_result(
    styled_notes: Vec<DiagnosticStyledNote>,
) -> GentufaWebResult {
    let diagnostic = test_diagnostic(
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

/// A cukta page of the given kind with one TOC entry. Its references come
/// from the embedded book, as in a page of the compute worker.
#[requires(true)]
#[ensures(true)]
pub(crate) fn cukta_test_page(page_kind: CuktaPageKind) -> CuktaPageData {
    CuktaPageData::from_site(
        jbotci_cll::embedded_cll_site().expect("embedded CLL should load"),
        vec![CuktaTocNode {
            node_id: "toc-them".to_owned(),
            number_label: None,
            label: "them".to_owned(),
            href: "/cukta#toc-them".to_owned(),
            active: false,
            section_id: None,
            current: false,
            children: Vec::new(),
        }],
        None,
        page_kind,
    )
    .expect("the book has every name on the page")
}

/// A section page whose body is the given blocks.
#[requires(true)]
#[ensures(true)]
pub(crate) fn cukta_test_section(blocks: Vec<CllBlock>) -> CuktaPageData {
    cukta_test_page(CuktaPageKind::Section {
        section_heading: new!(struct jbotci_web_core::CuktaSectionHeading {
            number: None,
            title_inlines: vec![CllInline::Text("Section heading".to_owned())],
        }),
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
pub(crate) fn cukta_test_paragraph(inlines: Vec<CllInline>) -> CllBlock {
    CllBlock::Paragraph {
        anchor_id: None,
        role: None,
        language: None,
        inlines,
        text: String::new(),
    }
}

#[requires(char_start <= char_end)]
#[requires(!code.is_empty())]
#[requires(!message.is_empty())]
#[requires(!label.is_empty())]
#[ensures(!ret.labels.is_empty())]
pub(crate) fn test_diagnostic(
    source: &str,
    severity: DiagnosticSeverity,
    code: &str,
    message: &str,
    char_start: usize,
    char_end: usize,
    label: &str,
) -> Diagnostic {
    let span = jbotci_source::IndexedSource::borrowed(source)
        .span_from_scalars(
            None,
            jbotci_source::ScalarOffset(char_start),
            jbotci_source::ScalarOffset(char_end),
        )
        .expect("test span is valid");
    Diagnostic::new(
        severity,
        jbotci_diagnostics::DiagnosticPhase::Syntax,
        code.to_owned(),
        message.to_owned(),
        vec![DiagnosticLabel::new(span, label.to_owned(), true)],
        Vec::new(),
        None,
    )
}

/// A gentufa success with one visible label in each output and an edge
/// label that only the tree draws, inside its excluded edge marker.
#[requires(true)]
#[ensures(true)]
pub(crate) fn gentufa_outputs_success() -> GentufaSuccess {
    let edge_marker = ReferenceMarker {
        role: ReferenceMarkerRole::Reference,
        kind: ReferenceMarkerKind::Reference,
        label: ReferenceLabel::new("edgeonly", WordKind::Gismu, None, None),
        sources: Vec::new(),
        tooltip: None,
    };
    GentufaSuccess {
        ipa_text: new!(GentufaIpaText::Pronunciation("ipa-visible".to_owned())),
        surface_text: String::new(),
        brackets_text: "bracket visible".to_owned(),
        bracket_fragments: vec![GentufaBracketFragment::Text {
            text: "bracket visible".to_owned(),
            role: GentufaBlockRole::Normal,
        }],
        plain_fragments: Vec::new(),
        mekso_presentation: Some(GentufaMeksoPresentation {
            runs: vec![new!(GentufaMeksoRun::Formula {
                space_before: false,
                original: vec![GentufaBracketFragment::Text {
                    text: "re".to_owned(),
                    role: GentufaBlockRole::Normal,
                }],
                // The formula is the first word of its text.
                expression: new!(MeksoExpr::Numeral {
                    text: "2".to_owned(),
                    origin: NotationOrigin::Written {
                        words: new!(WordSpan { start: 0, end: 1 }),
                    },
                }),
                linear: "2".to_owned(),
                markdown: "$2$".to_owned(),
            })],
        }),
        mekso_error: None,
        blocks_layout: new!(GentufaBlocksLayout {
            blocks: vec![new!(GentufaBlock {
                compound_kind: None,
                block_id: "block-1".to_owned(),
                parent_block_id: None,
                node_ids: vec![1],
                label: "block label".to_owned(),
                is_leaf: true,
                role: GentufaBlockRole::Normal,
                error_index: None,
                token_kind: None,
                ref_markers: Vec::new(),
                span: None,
                node_types: Vec::new(),
                ancestors: Vec::new(),
                col: 0,
                col_span: 1,
                row: 0,
                row_span: 1,
                color: "#cccccc".to_owned(),
                word_key: None,
                raw_text: "block label".to_owned(),
                display_text: "block label".to_owned(),
                glosses: vec!["block gloss".to_owned()],
                definition: None,
                tooltip: None,
            })],
            max_col: 1,
            max_row: 1,
        }),
        tree_rows: vec![GentufaTreeRow {
            node_id: 1,
            parent_id: None,
            depth: 0,
            label: "tree category".to_owned(),
            color: "#cccccc".to_owned(),
            guides: Vec::new(),
            has_children: false,
            cells: vec![GentufaCell {
                text: "tree token".to_owned(),
                is_word: true,
                quoted: false,
                tooltip: None,
                role: GentufaBlockRole::Normal,
            }],
            ref_markers: vec![edge_marker],
            glosses: Vec::new(),
            definition: None,
            rafsi_breakdown: Vec::new(),
        }],
        diagnostics: Vec::new(),
        features: WebFeatureAvailability::default(),
    }
}

/// A dictionary result with one full card, a card for a word that is not
/// valid Lojban, a message, an error, and more results to load.
#[requires(true)]
#[ensures(ret.cards.len() == 2)]
pub(crate) fn vlacku_card_test_result() -> VlackuWebResult {
    let result = new!(VlackuWebResult {
        hidden_by_vote_filter: false,
        state: VlackuWebState::default(),
        cards: vec![new!(VlackuWebCard {
            entry_index: None,
            rank: 1,
            word: "broda".to_owned(),
            display_word: "broda".to_owned(),
            word_type: Some("gismu".to_owned()),
            word_type_key: Some("gismu".to_owned()),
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
                sources: vec![new!(struct jbotci_web_core::VlackuCompositionSource {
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
    result.with_data(data! { cards: cards })
}

/// Two gimfi'i candidates: one whose rafsi `bro` is taken by two words and
/// which collides with `zmadu`, and one without rafsi.
#[requires(true)]
#[ensures(ret.len() == 2)]
pub(crate) fn gimfihi_collision_candidates() -> Vec<GimfihiCandidate> {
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
    vec![taken, empty]
}
