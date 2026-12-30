use super::*;

#[requires(true)]
#[ensures(true)]
fn candidate(word: &str, highlighted: bool) -> GimfihiCandidate {
    GimfihiCandidate {
        word: word.to_owned(),
        score: 1.0,
        source_scores: Vec::new(),
        collision: None,
        rafsi: None,
        highlighted,
    }
}

#[requires(true)]
#[ensures(true)]
fn cukta_card(href: &str, label: &str) -> CuktaSearchResultCard {
    new!(CuktaSearchResultCard {
        rank: 1,
        similarity_label: None,
        kind: jbotci_cll::CllSearchChunkKind::Paragraph,
        role: None,
        label: label.to_owned(),
        href: href.to_owned(),
        section_label: "Section".to_owned(),
        preview: "preview".to_owned(),
    })
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_expansion_rejects_a_swapped_prefix() {
    let old = vec![cukta_card("/a", "A"), cukta_card("/b", "B")];
    let grown = vec![
        cukta_card("/a", "A"),
        cukta_card("/b", "B"),
        cukta_card("/c", "C"),
    ];
    assert!(cukta_expansion_keeps_prefix(&old, &grown));
    let swapped = vec![
        cukta_card("/b", "B"),
        cukta_card("/a", "A"),
        cukta_card("/c", "C"),
    ];
    assert!(!cukta_expansion_keeps_prefix(&old, &swapped));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_expansion_keeps_the_highlighted_row_in_place() {
    let old = vec![
        candidate("alpha", false),
        candidate("beta", false),
        candidate("highlight", true),
    ];
    let larger = vec![
        candidate("alpha", false),
        candidate("beta", false),
        candidate("gamma", false),
        candidate("delta", false),
        candidate("highlight", true),
    ];
    let merged = gimfihi_expanded_candidates(&old, &larger).expect("merge");
    let words: Vec<&str> = merged.iter().map(|item| item.word.as_str()).collect();
    assert_eq!(words, ["alpha", "beta", "highlight", "gamma", "delta"]);
    let mut next = larger.clone();
    let highlight = next.pop().unwrap();
    next.insert(3, highlight);
    next.push(candidate("epsilon", false));
    let again = gimfihi_expanded_candidates(&merged, &next).unwrap();
    assert_eq!(
        again
            .iter()
            .map(|row| row.word.as_str())
            .collect::<Vec<_>>(),
        ["alpha", "beta", "highlight", "gamma", "delta", "epsilon"]
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_expansion_rejects_a_reordered_ranking() {
    let old = vec![candidate("alpha", false), candidate("beta", false)];
    let larger = vec![
        candidate("beta", false),
        candidate("alpha", false),
        candidate("gamma", false),
    ];
    assert_eq!(gimfihi_expanded_candidates(&old, &larger), None);
    let inserted = vec![
        candidate("gamma", false),
        candidate("alpha", false),
        candidate("beta", false),
    ];
    assert_eq!(gimfihi_expanded_candidates(&old, &inserted), None);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn only_the_current_stage_and_attempt_can_advance() {
    let mut state = VlackuWebState::default();
    state.mode = VlackuWebMode::Meaning;
    state.query = "test".to_owned();
    state.count = 10;
    let key = Rc::new(new!(ListKey {
        visit: 1,
        generation: 1,
        input: WebRoute::Vlacku(state),
        model: new!(SearchModel::Effective("330M".to_owned()))
    }));
    let next = Rc::new(
        key.as_ref()
            .clone()
            .with_data(data! {visit: 2, generation: 2}),
    );
    let fallback = key
        .as_ref()
        .clone()
        .with_data(data! {generation: 2, model: new!(SearchModel::Effective("80M".to_owned()))});
    for stage in [new!(ListStage::Hits), new!(ListStage::Page)] {
        let sent = new!(ListRequest {
            id: 1,
            key: key.clone(),
            expand: true,
            stage
        });
        assert!(sent.pending());
        assert!(sent.accepts(&key, &sent));
        assert!(!sent.accepts(&fallback, &sent));
        assert!(!sent.accepts(&next, &sent));
        let restart = sent.clone().with_data(data! {key:next.clone()});
        assert!(!restart.accepts(&next, &sent));
        let failed = sent
            .clone()
            .with_data(data! {stage:new!(ListStage::Failed("offline".to_owned()))});
        assert!(!failed.pending());
        assert!(!failed.accepts(&key, &sent));
        let retry = sent.clone().with_data(data! {id:2});
        assert!(!retry.accepts(&key, &sent));
        assert!(retry.accepts(&key, &retry));
        assert_eq!(
            larger_page(&failed.key.input),
            larger_page(&retry.key.input)
        );
        let other = sent.clone().with_data(data!{stage: if sent.stage == new!(ListStage::Page) {new!(ListStage::Hits)} else {new!(ListStage::Page)}});
        assert!(!other.accepts(&key, &sent));
    }
}
