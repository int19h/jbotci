#![recursion_limit = "1024"]

use std::cell::RefCell;

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};
use jbotci_dialect::parse_dialect_definition;
use jbotci_morphology::{
    Cmavo, MorphologyOptions, segment_words_with_modifiers,
    segment_words_with_modifiers_with_options_and_source_id,
};
use jbotci_syntax::{
    ParseOptions, SyntaxRecoveryItem, Token, generated_model,
    parse_syntax_tree_recovered_with_source_and_options, parse_syntax_tree_with_source_and_options,
};
use vec1::Vec1;

const JBOPONEI: &str = "(jboponei)";

#[requires(true)]
#[ensures(true)]
fn prepared_expansion(
    formula: &str,
    source: &str,
) -> (Vec<jbotci_morphology::WordLike>, ParseOptions) {
    let dialect = parse_dialect_definition(formula).unwrap();
    let cancellation = jbotci_interrupt::CancellationToken::trip_after_checks(1_000_000);
    let morphology = MorphologyOptions::default()
        .with_dialect_definition(&dialect)
        .with_cancellation(&cancellation);
    let words = segment_words_with_modifiers_with_options_and_source_id(source, &morphology, None)
        .expect("valid morphology");
    let syntax = ParseOptions::default()
        .with_dialect_definition(&dialect)
        .with_cancellation(&cancellation);
    (words, syntax)
}

#[test]
#[requires(true)]
#[ensures(true)]
fn strict_parse_keeps_generated_emphasis() {
    let source = "mi viska ko'oi";
    let formula = "((ko'oi -> lo ba'e mlatu ku))";
    let (words, syntax) = prepared_expansion(formula, source);
    let parse = parse_syntax_tree_with_source_and_options(&words, source, &syntax)
        .expect("the generated emphasis belongs to a valid description");
    let explicit = "mi viska lo ba'e mlatu ku";
    let (explicit_words, explicit_syntax) = prepared_expansion(formula, explicit);
    let explicit =
        parse_syntax_tree_with_source_and_options(&explicit_words, explicit, &explicit_syntax)
            .expect("valid explicit description");
    assert!(syntax_tree_eq_ignoring_spans(
        &parse.parse_tree,
        &explicit.parse_tree
    ));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn generated_emphasis_survives_both_recovery_limits() {
    let source = "mi viska ko'oi";
    let formula = "((ko'oi -> lo ba'e ku))";
    for limit in [1, 8] {
        let (words, syntax) = prepared_expansion(formula, source);
        let parse = parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &syntax.with_max_recovery_errors(limit),
        )
        .expect("the source attribution remains valid during recovery");
        assert_eq!(parse.errors.len(), 1);
        let mut collector = SkippedTokenCollector::default();
        generated_model::recovered::TreeWalkable::walk_with(
            parse.parse_tree.as_ref(),
            &mut collector,
        );
        let runs = collector.into_data().skipped_runs.into_inner();
        if limit == 1 {
            let [run] = runs.as_slice() else {
                panic!("expected one skipped run");
            };
            let [_, _, lo, ku] = run.as_slice() else {
                panic!("expected the full prepared stream");
            };
            assert_eq!(lo.cmavo(), Some(Cmavo::Lo));
            assert_eq!(ku.cmavo(), Some(Cmavo::Ku));
            assert_eq!(ku.source_spans(), vec![lo.source_spans()[0]; 2]);
            let item = bityzba::new!(jbotci_syntax::tree::SyntaxRecoveryItem::SkippedTokens {
                error_index: 0,
                tokens: Vec1::try_from_vec(run.clone()).unwrap(),
            });
            let json = serde_json::to_value(item).unwrap();
            let decoded: SyntaxRecoveryItem = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(serde_json::to_value(decoded).unwrap(), json);
        } else {
            assert!(runs.is_empty());
            let tree = serde_json::to_string(&parse.parse_tree).unwrap();
            assert!(tree.contains("\"kind\":\"missing-required-field\""));
            assert!(tree.contains("\"span\":[9,9]"));
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn assert_jboponei_strict_equivalent(dialect_source: &str, explicit_source: &str) {
    let dialect = parse_dialect_definition(JBOPONEI).expect("built-in jboponei dialect");
    let dialect_words = segment_words_with_modifiers_with_options_and_source_id(
        dialect_source,
        &MorphologyOptions::default().with_dialect_definition(&dialect),
        None,
    )
    .expect("valid jboponei morphology");
    let dialect_parse = parse_syntax_tree_with_source_and_options(
        &dialect_words,
        dialect_source,
        &ParseOptions::default().with_dialect_definition(&dialect),
    )
    .expect("the jboponei expansion is valid strict syntax");

    let explicit_words =
        segment_words_with_modifiers(explicit_source).expect("valid explicit morphology");
    let explicit_parse = parse_syntax_tree_with_source_and_options(
        &explicit_words,
        explicit_source,
        &ParseOptions::default(),
    )
    .expect("the explicit expansion is valid strict syntax");

    assert!(syntax_tree_eq_ignoring_spans(
        dialect_parse.parse_tree.as_ref(),
        explicit_parse.parse_tree.as_ref(),
    ));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn jboponei_po_expansion_matches_explicit_strict_parse() {
    assert_jboponei_strict_equivalent("mi cusku po do klama", "mi cusku lo su'u do klama");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn jboponei_po_expansion_with_ui_matches_explicit_strict_parse() {
    assert_jboponei_strict_equivalent("mi cusku po ui do klama", "mi cusku lo su'u ui do klama");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn jboponei_po_expansion_with_bahe_matches_explicit_strict_parse() {
    assert_jboponei_strict_equivalent(
        "mi cusku ba'e po do klama",
        "mi cusku ba'e lo su'u do klama",
    );
}

#[invariant(skipped_runs.borrow().iter().all(|run| !run.is_empty()))]
#[derive(Default)]
struct SkippedTokenCollector {
    skipped_runs: RefCell<Vec<Vec<Token>>>,
}

impl<'tree> generated_model::recovered::TreeWalker<'tree> for SkippedTokenCollector {
    #[requires(true)]
    #[ensures(self.skipped_runs.borrow().len() == old(self.skipped_runs.borrow().len()) + usize::from(item.skipped_tokens().is_some()))]
    fn walk_recovered_error(&mut self, item: &'tree SyntaxRecoveryItem) {
        if let Some(tokens) = item.skipped_tokens() {
            self.skipped_runs.borrow_mut().push(tokens.to_vec());
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn recovery_retains_both_co_spanned_po_expansion_tokens() {
    let dialect = parse_dialect_definition(JBOPONEI).expect("built-in jboponei dialect");
    let source = "mi cusku po li";
    let words = segment_words_with_modifiers_with_options_and_source_id(
        source,
        &MorphologyOptions::default().with_dialect_definition(&dialect),
        None,
    )
    .expect("valid jboponei morphology");
    let recovered = parse_syntax_tree_recovered_with_source_and_options(
        &words,
        source,
        &ParseOptions::default().with_dialect_definition(&dialect),
    )
    .expect("an uninterrupted recovered parse returns a tree");

    assert_eq!(recovered.errors.len(), 1);
    let mut collector = SkippedTokenCollector::default();
    generated_model::recovered::TreeWalkable::walk_with(
        recovered.parse_tree.as_ref(),
        &mut collector,
    );
    let skipped_runs = collector.skipped_runs.borrow();
    let siblings = skipped_runs
        .iter()
        .flat_map(|run| run.windows(2))
        .find(|pair| pair[0].cmavo() == Some(Cmavo::Lo) && pair[1].cmavo() == Some(Cmavo::Suhu))
        .expect("recovery must retain adjacent lo and su'u expansion tokens");
    let lo_spans = siblings[0].source_spans();
    let suhu_spans = siblings[1].source_spans();
    assert_eq!(lo_spans, suhu_spans);
    assert_eq!((lo_spans[0].byte_start, lo_spans[0].byte_end), (9, 11),);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn recovery_retains_co_spanned_expansion_cores_with_bahe_and_ui() {
    let dialect = parse_dialect_definition(JBOPONEI).expect("built-in jboponei dialect");
    let cases = [
        (
            "mi cusku ba'e po li",
            vec![(9, 13), (14, 16)],
            vec![(14, 16)],
        ),
        ("mi cusku po ui li", vec![(9, 11)], vec![(9, 11), (12, 14)]),
    ];

    for (source, expected_lo_spans, expected_suhu_spans) in cases {
        let words = segment_words_with_modifiers_with_options_and_source_id(
            source,
            &MorphologyOptions::default().with_dialect_definition(&dialect),
            None,
        )
        .expect("valid jboponei morphology");
        let recovered = parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &ParseOptions::default().with_dialect_definition(&dialect),
        )
        .expect("an uninterrupted recovered parse returns a tree");

        assert_eq!(
            recovered.errors.len(),
            1,
            "unexpected recovery for {source}"
        );
        let mut collector = SkippedTokenCollector::default();
        generated_model::recovered::TreeWalkable::walk_with(
            recovered.parse_tree.as_ref(),
            &mut collector,
        );
        let skipped_runs = collector.skipped_runs.borrow();
        let siblings = skipped_runs
            .iter()
            .flat_map(|run| run.windows(2))
            .find(|pair| pair[0].cmavo() == Some(Cmavo::Lo) && pair[1].cmavo() == Some(Cmavo::Suhu))
            .unwrap_or_else(|| panic!("recovery must retain expansion siblings for {source}"));
        let lo_spans = siblings[0]
            .source_spans()
            .into_iter()
            .map(|span| (span.byte_start, span.byte_end))
            .collect::<Vec<_>>();
        let suhu_spans = siblings[1]
            .source_spans()
            .into_iter()
            .map(|span| (span.byte_start, span.byte_end))
            .collect::<Vec<_>>();
        assert_eq!(
            lo_spans, expected_lo_spans,
            "unexpected lo spans for {source}"
        );
        assert_eq!(
            suhu_spans, expected_suhu_spans,
            "unexpected su'u spans for {source}"
        );
    }
}

#[requires(true)]
#[ensures(true)]
fn syntax_tree_eq_ignoring_spans(
    left: &generated_model::TextSyntax,
    right: &generated_model::TextSyntax,
) -> bool {
    let Ok(mut left) = serde_json::to_value(left) else {
        return false;
    };
    let Ok(mut right) = serde_json::to_value(right) else {
        return false;
    };
    remove_source_span_fields(&mut left);
    remove_source_span_fields(&mut right);
    left == right
}

#[requires(true)]
#[ensures(true)]
fn remove_source_span_fields(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(object) => {
            object.remove("span");
            object.remove("dialect_origin");
            for child in object.values_mut() {
                remove_source_span_fields(child);
            }
        }
        serde_json::Value::Array(items) => {
            for child in items {
                remove_source_span_fields(child);
            }
        }
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::String(_) => {}
    }
}
