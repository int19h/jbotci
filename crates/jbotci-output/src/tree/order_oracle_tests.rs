//! Grammar-order oracle, recovered syntax JSON (#1244, #1287), acceptance, and mutation tests (#1245, #1247).

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use jbotci_dialect::parse_dialect_definition;
use jbotci_morphology::{
    MorphologyOptions, WordLikeData, segment_words_with_modifiers,
    segment_words_with_modifiers_with_options_and_source_id,
};
use jbotci_source::SourceSpan;
use jbotci_syntax::generated_model::{
    GENERATED_MODEL_FIELD_SCHEMAS, TextSyntax as StrictTextSyntax, recovered,
};
use jbotci_syntax::{
    ParseOptions, RecoveredSyntaxParse, SyntaxError, SyntaxErrorKind, Token,
    parse_syntax_tree_recovered_with_source_and_options, parse_syntax_tree_with_source_and_options,
};
use serde_json::Value;

use super::fixture_test_support::{
    IndependentGrammarTrace,
    tree_oracle::{verify_rendered_and_traced_tree, verify_tree_value_against_trace},
    verify_direct_recovered_json_order, verify_direct_recovered_json_string,
    verify_recovered_json_and_tree_elided_leaves, verify_recovered_json_round_trip,
    verify_recovered_plain_and_show_elided_json_shapes, verify_rendered_pretty_tree_text_schema,
    verify_strict_and_recovered_json_parity, verify_strict_json_and_tree_elided_leaves,
    verify_strict_plain_and_show_elided_json_shapes, verify_strict_tree_grammar_order,
    verify_tree_grammar_order,
};
use super::provenance::TreeProvenanceTable;
use super::{
    TreeEntry, TreeNode, TreeValue, projected_generated_syntax_tree_value_with_provenance,
    projected_recovered_generated_model_tree_value_with_provenance,
    render_tree_value_with_writer_trace,
};
use crate::budget::OutputBudget;
use crate::json_document::JsonDocument;
use crate::{
    BracketRenderOptions, BracketSourceFragment, BracketSourceFragmentRole, BracketSourceRange,
    Indentation, JsonRenderOptions, TreeRenderOptions,
    compact_recovered_syntax_json_string_with_options,
    pretty_recovered_syntax_source_fragment_pair_with_options,
};

#[requires(true)]
#[ensures(true)]
fn on_large_stack<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("order-oracle-test".to_owned())
            .stack_size(32 * 1024 * 1024)
            .spawn_scoped(scope, f)
            .expect("spawn order-oracle test thread")
            .join()
            .expect("order-oracle test thread panicked")
    })
}

#[requires(true)]
#[ensures(true)]
fn parse_recovered_default(source: &str) -> RecoveredSyntaxParse {
    let words = segment_words_with_modifiers(source).expect("valid morphology");
    parse_syntax_tree_recovered_with_source_and_options(&words, source, &ParseOptions::default())
        .expect("recovered syntax parse")
}

#[requires(true)]
#[ensures(true)]
fn parse_strict_and_recovered_default(
    source: &str,
) -> (Box<StrictTextSyntax>, RecoveredSyntaxParse) {
    let words = segment_words_with_modifiers(source).expect("valid morphology");
    let strict =
        parse_syntax_tree_with_source_and_options(&words, source, &ParseOptions::default())
            .expect("strict syntax parse")
            .into_data()
            .parse_tree;
    let recovered = parse_syntax_tree_recovered_with_source_and_options(
        &words,
        source,
        &ParseOptions::default(),
    )
    .expect("recovered syntax parse");
    assert!(
        recovered.errors.is_empty(),
        "expected clean parse for {source:?}"
    );
    (strict, recovered)
}

#[requires(true)]
#[ensures(true)]
fn parse_recovered_with_dialect(source: &str, dialect_src: &str) -> RecoveredSyntaxParse {
    let dialect = parse_dialect_definition(dialect_src).expect("valid dialect definition");
    let morph_opts = MorphologyOptions::default().with_dialect_definition(&dialect);
    let words = segment_words_with_modifiers_with_options_and_source_id(source, &morph_opts, None)
        .expect("dialect morphology");
    let syntax_opts = ParseOptions::default().with_dialect_definition(&dialect);
    parse_syntax_tree_recovered_with_source_and_options(&words, source, &syntax_opts)
        .expect("dialect recovered parse")
}

/// Compaction reads a one-key object whose key names a generated variant as
/// that variant's wrapper, and keeps the key when the payload compacts away
/// (#1301). A named field with such a name would be read the same way.
#[test]
#[requires(true)]
#[ensures(true)]
fn no_generated_field_is_named_like_a_variant() {
    for schema in GENERATED_MODEL_FIELD_SCHEMAS {
        for field in schema.fields.iter().filter(|field| !field.positional) {
            assert!(
                crate::json::find_generated_variant_schema(field.name).is_none(),
                "field `{}` of `{}` has the name of a generated variant",
                field.name,
                schema.constructor
            );
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn dispatch_variant_schemas_sharing_constructor_name_have_identical_fields() {
    for (i, a) in GENERATED_MODEL_FIELD_SCHEMAS.iter().enumerate() {
        if a.enum_constructor.is_none() {
            continue;
        }
        for b in &GENERATED_MODEL_FIELD_SCHEMAS[i + 1..] {
            if b.enum_constructor.is_some() && a.constructor == b.constructor {
                assert_eq!(
                    a.fields, b.fields,
                    "shared variant constructor `{}` had divergent field schemas between {:?} and {:?}",
                    a.constructor, a.enum_constructor, b.enum_constructor
                );
            }
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn recovered_syntax_json_matches_exact_issue_1244_design_documents_and_round_trips() {
    on_large_stack(|| {
        let compact_opts = JsonRenderOptions {
            indent: Indentation::compact(),
            ..JsonRenderOptions::default()
        };

        // Control 1: `mi klama`
        let (strict_1, rec_1) = parse_strict_and_recovered_default("mi klama");
        verify_strict_and_recovered_json_parity(&strict_1, &rec_1, compact_opts)
            .expect("mi klama strict/recovered JSON parity");
        verify_recovered_json_round_trip(&rec_1, compact_opts).expect("mi klama round-trip");

        // Damaged 1: `mi klama toi` (exact document from design.md:111-122)
        let rec_1_damaged = parse_recovered_default("mi klama toi");
        assert_eq!(rec_1_damaged.errors.len(), 1);
        let actual_1 =
            compact_recovered_syntax_json_string_with_options(&rec_1_damaged, compact_opts)
                .expect("recovered syntax JSON for mi klama toi");
        let expected_1 = concat!(
            r#"{"paragraphs":{"TextParagraphWithAdditionalNiho":{"first":{"initial":{"StatementOrFragmentStatement":{"#,
            r#""StatementBase":{"BridiStatement":{"BridiWithLeadingTerms":{"leading_terms":[{"SumtiTerm":{"#,
            r#""base_sumti":{"leading_sumti":{"leading_sumti":{"leading_sumti":{"SimpleSumti":{"base_sumti":{"#,
            r#""SumtiBase":{"ProSumti":{"Plain":{"PlainWord":{"Cmavo":{"phonemes":"mi","span":[0,2]}}}}}}}}}}}}}],"#,
            r#""bridi_tail":{"BridiTailWithPossibleTailTerms":{"first":{"first":{"first":{"SelbriSimpleBridiTail":{"#,
            r#""selbri":{"UntaggedSelbri":{"CoSelbri":{"leading_selbri":{"first_selbri":{"leading_selbri":{"#,
            r#""leading_selbri":{"PlainBoTanruUnit":{"leading_unit":{"base":{"base":{"base":{"WordTanruUnit":{"#,
            r#""Plain":{"PlainWord":{"Gismu":{"phonemes":"kláma","span":[3,8]}}}}}}}}}}}}}}}},"terms":{"#,
            r#""prefix":[{"Error":{"kind":"skipped-tokens","error_index":0,"tokens":[{"Plain":{"PlainWord":{"#,
            r#""Cmavo":{"phonemes":"toĭ","span":[9,12]}}}}]}}],"value":[]}}}}}}}}}}}}}}}}"#,
        );
        assert_eq!(actual_1, expected_1);
        let stats_1 = verify_recovered_json_round_trip(&rec_1_damaged, compact_opts)
            .expect("verify recovered JSON order and round-trip on mi klama toi");
        assert_eq!(stats_1.error_objects_checked, 1);
        assert_eq!(stats_1.prefixed_fields_checked, 1);

        // Control 2: `lo mlatu ku`
        let (strict_2, rec_2) = parse_strict_and_recovered_default("lo mlatu ku");
        verify_strict_and_recovered_json_parity(&strict_2, &rec_2, compact_opts)
            .expect("lo mlatu ku strict/recovered JSON parity");
        verify_recovered_json_round_trip(&rec_2, compact_opts).expect("lo mlatu ku round-trip");

        // Damaged 2: `lo mlatu ku'o ku` (exact document from design.md:126-137)
        let rec_2_damaged = parse_recovered_default("lo mlatu ku'o ku");
        assert_eq!(rec_2_damaged.errors.len(), 1);
        let actual_2 =
            compact_recovered_syntax_json_string_with_options(&rec_2_damaged, compact_opts)
                .expect("recovered syntax JSON for lo mlatu ku'o ku");
        let expected_2 = concat!(
            r#"{"paragraphs":{"TextParagraphWithAdditionalNiho":{"first":{"initial":{"FragmentStatement":{"#,
            r#""TermsFragment":{"terms":[{"SumtiTerm":{"base_sumti":{"leading_sumti":{"leading_sumti":{"#,
            r#""leading_sumti":{"SimpleSumti":{"base_sumti":{"SumtiBase":{"DescriptorWithGadriSumti":{"#,
            r#""description":{"Plain":{"PlainWord":{"Cmavo":{"phonemes":"lo","span":[0,2]}}}},"tail":{"#,
            r#""leading_tail_elements":{},"tail":{"RelationDescriptionTail":{"selbri":{"UntaggedSelbri":{"#,
            r#""CoSelbri":{"leading_selbri":{"first_selbri":{"leading_selbri":{"leading_selbri":{"PlainBoTanruUnit":{"#,
            r#""leading_unit":{"base":{"base":{"base":{"WordTanruUnit":{"Plain":{"PlainWord":{"Gismu":{"#,
            r#""phonemes":"mlátu","span":[3,8]}}}}}}}}}}}}}}}}}}},"ku":{"prefix":[{"Error":{"kind":"skipped-tokens","#,
            r#""error_index":0,"tokens":[{"Plain":{"PlainWord":{"Cmavo":{"phonemes":"ku'o","span":[9,13]}}}}]}}],"#,
            r#""value":{"Plain":{"PlainWord":{"Cmavo":{"phonemes":"ku","span":[14,16]}}}}}}}}}}}}}}}]}}}}}}}"#,
        );
        assert_eq!(actual_2, expected_2);
        let stats_2 = verify_recovered_json_round_trip(&rec_2_damaged, compact_opts)
            .expect("verify recovered JSON order and round-trip on lo mlatu ku'o ku");
        assert_eq!(stats_2.error_objects_checked, 1);
        assert_eq!(stats_2.prefixed_fields_checked, 1);
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn clean_inputs_satisfy_tree_and_forced_direct_json_oracles_in_all_modes() {
    on_large_stack(|| {
        let cases = [
            "mi klama",
            "lo mlatu ku",
            "mi klama .ije do cadzu",
            "mi bi'i do klama",
            "mi ga'o bi'i ke'i do klama",
            "mi pu nai to broda toi klama",
            "mi klama .ije nai to broda toi do cadzu",
            "mi .e nai to broda toi do klama",
            "mi se bi'i nai do klama",
            "lo karce cu sexixa nunkla",
            "se xi xa te to coi toi nunkla",
            "zoi gy broda gy .e zoily lylyly ly",
            "mi djuno le nu do djuno le nu mi klama",
            "barda ma'i le meko'amoi",
            "i ui nai mi ba'e ba'e klama",
            "zo broda cu melbi",
            "lo'u mi klama le'u cu melbi",
            ".abu cu lerfu",
            "mi broda zei brode",
        ];

        for source in cases {
            let (strict, recovered) = parse_strict_and_recovered_default(source);
            for show_elided in [false, true] {
                for show_spans in [false, true] {
                    let tree_opts = TreeRenderOptions {
                        show_elided,
                        show_spans,
                        ..TreeRenderOptions::default()
                    };
                    let strict_stats = verify_strict_tree_grammar_order(&strict, source, tree_opts)
                        .unwrap_or_else(|e| panic!("strict tree failed on {source:?}: {e}"));
                    let rec_stats = verify_tree_grammar_order(&recovered, source, tree_opts)
                        .unwrap_or_else(|e| panic!("recovered tree failed on {source:?}: {e}"));
                    assert_eq!(strict_stats, rec_stats, "stats parity on {source:?}");
                }
                let json_opts = JsonRenderOptions {
                    show_elided,
                    indent: Indentation::compact(),
                    ..JsonRenderOptions::default()
                };
                verify_strict_and_recovered_json_parity(&strict, &recovered, json_opts)
                    .unwrap_or_else(|e| {
                        panic!("JSON parity failed on {source:?} (elided={show_elided}): {e}")
                    });
                verify_recovered_json_round_trip(&recovered, json_opts).unwrap_or_else(|e| {
                    panic!("JSON round-trip failed on {source:?} (elided={show_elided}): {e}")
                });
            }
        }
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn acceptance_and_dialect_cases_satisfy_tree_and_direct_json_oracles() {
    on_large_stack(|| {
        let cases = [
            "reverse it",
            "to be a stickler",
            "li pa sei broda se'u boi lo'o",
            "mi klama .e to broda toi nai",
            "mi klama .e to broda toi nai .i do cadzu",
            "lu toi li'u toi",
            "to lu toi li'u toi",
            "lu lu toi li'u toi",
            "lu lu mi klama li'u toi",
            "to to be a stickler",
            "lu do toi li.u toi",
            "je'e .io toi ni valsi toi",
            ".i le na mu'o se jdice cu cmalu pagbu le cukta",
            "mi broda be be'o",
            "mi tarti li ka broda",
            "mi klama toi",
            "mi klama fi lo pa moi .i ku",
            "ro da zo'u mi prami da .i je na ku zo'u do prami da",
            "mi broda na'e bo pa vu'u re mai",
            "mi broda na'e bo re mai .i ku",
            "le me mi moi cu broda .i ku",
            "le me lo me mi moi cu broda .i ku",
            "le me lo me mi moi",
            "li ro da broda",
            "li ro da broda .i ku",
            "li bi pi'i xa vo te'a re .i ku",
            "li bi pi'i xa so pi'i ze vo te'a re ro da broda .i ku",
            "lo ro da ku'o",
            "lo ro da ku'o broda",
            "mi viska lo ro da ku'o",
            "lo ro da be'o",
            "lo ro da ku'o ku",
            "be lo ro da kei",
            "le re lo ro da ku'o",
            "lo ro da pe mi ku'o",
            "li ro ro da ku'o",
            "zi ku'o zi",
            "zi ku'o zi klama",
        ];

        let mut total_trailing_mapped = 0usize;
        let mut total_no_primary = 0usize;

        for source in cases {
            let recovered = parse_recovered_default(source);
            for show_elided in [false, true] {
                let tree_opts = TreeRenderOptions {
                    show_elided,
                    show_spans: true,
                    ..TreeRenderOptions::default()
                };
                let stats = verify_tree_grammar_order(&recovered, source, tree_opts)
                    .unwrap_or_else(|e| {
                        panic!("tree order failed on {source:?} (elided={show_elided}): {e}")
                    });
                total_trailing_mapped += stats.node_trailing_entries_mapped;
                total_no_primary += stats.no_single_primary_nodes_checked;

                let json_opts = JsonRenderOptions {
                    show_elided,
                    indent: Indentation::compact(),
                    ..JsonRenderOptions::default()
                };
                verify_recovered_json_round_trip(&recovered, json_opts).unwrap_or_else(|e| {
                    panic!(
                        "recovered JSON round-trip failed on {source:?} (elided={show_elided}): {e}"
                    )
                });
            }
        }

        assert!(
            total_trailing_mapped > 0,
            "acceptance suite must exercise node_trailing mapping (e.g. `zi ku'o zi`)"
        );
        assert!(
            total_no_primary > 0,
            "acceptance suite must exercise nodes without a single primary"
        );

        // `xaceru` under c4e7d4.2.toml morphology options.
        let xaceru_morph = MorphologyOptions::default();
        let xaceru_words =
            segment_words_with_modifiers_with_options_and_source_id("xaceru", &xaceru_morph, None)
                .expect("xaceru morphology");
        let xaceru_rec = parse_syntax_tree_recovered_with_source_and_options(
            &xaceru_words,
            "xaceru",
            &ParseOptions::default(),
        )
        .expect("xaceru recovered syntax");
        for show_elided in [false, true] {
            verify_tree_grammar_order(
                &xaceru_rec,
                "xaceru",
                TreeRenderOptions {
                    show_elided,
                    show_spans: true,
                    ..TreeRenderOptions::default()
                },
            )
            .expect("xaceru tree order");
            verify_recovered_json_round_trip(
                &xaceru_rec,
                JsonRenderOptions {
                    show_elided,
                    indent: Indentation::compact(),
                    ..JsonRenderOptions::default()
                },
            )
            .expect("xaceru JSON order and round-trip");
        }

        // Dialect expansion cases (`design.md:275, 279`).
        let dialect_cases = [
            ("mi cusku ko'oi klama li'u .i ku", "((ko'oi -> lu mi))"),
            ("mi viska ko'oi", "((ko'oi -> lo ku lo ku))"),
            ("mi viska ko'oi", "((ko'oi -> lo mlatu ku))"),
            ("mi", "((mi -> do do))"),
        ];
        for (source, dialect_src) in dialect_cases {
            let recovered = parse_recovered_with_dialect(source, dialect_src);
            for show_elided in [false, true] {
                verify_tree_grammar_order(
                    &recovered,
                    source,
                    TreeRenderOptions {
                        show_elided,
                        show_spans: true,
                        ..TreeRenderOptions::default()
                    },
                )
                .unwrap_or_else(|e| panic!("dialect tree failed on {source:?} {dialect_src}: {e}"));
                verify_recovered_json_round_trip(
                    &recovered,
                    JsonRenderOptions {
                        show_elided,
                        indent: Indentation::compact(),
                        ..JsonRenderOptions::default()
                    },
                )
                .unwrap_or_else(|e| panic!("dialect JSON failed on {source:?} {dialect_src}: {e}"));
            }
        }

        // Check `RecoveredBracketBuilder` elided outer `vau` at byte 25..25 on `mi cusku ko'oi klama li'u .i ku`.
        let quote_dialect_src = "mi cusku ko'oi klama li'u .i ku";
        let quote_dialect_rec =
            parse_recovered_with_dialect(quote_dialect_src, "((ko'oi -> lu mi))");
        let (_, bracket_fragments) = pretty_recovered_syntax_source_fragment_pair_with_options(
            &quote_dialect_rec,
            quote_dialect_src,
            BracketRenderOptions {
                show_elided: true,
                ..BracketRenderOptions::default()
            },
        )
        .expect("recovered bracket fragments with elided");
        let mut elided_leaves = Vec::new();
        collect_elided_bracket_fragments(&bracket_fragments, &mut elided_leaves);
        assert!(
            elided_leaves.contains(&(
                "vaŭ".to_owned(),
                Some(new!(BracketSourceRange {
                    byte_start: 25,
                    byte_end: 25,
                }))
            )),
            "expected outer elided vau at 25..25 in recovered bracket fragments, got {elided_leaves:?}"
        );
    });
}

#[requires(true)]
#[ensures(true)]
fn collect_elided_bracket_fragments(
    fragments: &[BracketSourceFragment],
    out: &mut Vec<(String, Option<BracketSourceRange>)>,
) {
    for frag in fragments {
        match frag {
            BracketSourceFragment::Text {
                text,
                range,
                role: BracketSourceFragmentRole::Elided,
            } => out.push((text.clone(), *range)),
            BracketSourceFragment::Text { .. } => {}
            BracketSourceFragment::Span { children, .. } => {
                collect_elided_bracket_fragments(children, out);
            }
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn constructed_recovered_shapes_preserve_order_across_both_descents_tree_and_json() {
    on_large_stack(|| {
        // Build a synthetic recovered tree exercising (`design.md:281-282`):
        // 1. `TextQuote` with LU prefix, LU marker + two free modifiers, body (`text`) prefix +
        //    body, absent elidable LIhU with its own prefix, and a node-trailing item;
        // 2. A repetition (`terms`) with an interior replacement error;
        // 3. A twice-visited pointer-shared `Arc` child (`TextSyntax.free_modifiers` sharing the
        //    same `Arc<Recovered<TextSyntax>>` parenthetical payload across two visits!).
        let deep_source = format!("mi{}", " bu".repeat(5328));
        let source = deep_source.as_str();
        let marker_source = "toi lu to coi toi to do cadzu toi ku mi klama ku'o kei";
        let words = segment_words_with_modifiers(marker_source).expect("segment synthetic tokens");
        let deep_words = segment_words_with_modifiers(&deep_source).expect("segment deep token");
        let deep_token = Token::bare(deep_words[0].clone());
        let span_of = |idx: usize| -> SourceSpan {
            match words[idx].as_data() {
                data!(WordLike::PlainWord(w)) => (*w.span()).clone(),
                _ => panic!("expected plain word at {idx}"),
            }
        };

        let make_skip_err = |error_index: usize, word_idx: usize| -> (Value, SyntaxError) {
            // Each skip carries its own word. The comments below name the word
            // at each position, and the token must match that word.
            let token = Token::bare(words[word_idx].clone());
            let sp = span_of(word_idx);
            let err_json = serde_json::json!({
                "Error": {
                    "kind": "skipped-tokens",
                    "error_index": error_index,
                    "tokens": [token],
                }
            });
            let diag = SyntaxError::Parse {
                kind: SyntaxErrorKind::UnexpectedCmavo,
                byte_start: sp.byte_start,
                byte_end: sp.byte_end,
                reason: "synthetic skipped token".to_owned(),
                expected: vec!["construct".to_owned()],
                expectations: Vec::new(),
                contexts: Vec::new(),
            };
            (err_json, diag)
        };

        let base_rec = parse_recovered_default(
            "to ba'e coi toi mi cusku lu to coi toi to do cadzu toi mi klama do fu",
        );
        assert!(base_rec.errors.is_empty());

        let (err0, diag0) = make_skip_err(0, 0); // "toi" before lu
        let (err1, diag1) = make_skip_err(1, 9); // "ku" before text body
        let (err2, diag2) = make_skip_err(2, 12); // "ku'o" prefix on absent lihu
        let (err3, diag3) = make_skip_err(3, 13); // "kei" trailing on TextQuote
        let end_pos = source.len();
        let missing_span =
            SourceSpan::new(None, end_pos, end_pos, end_pos, end_pos).expect("zero-width span");
        let err4 = serde_json::json!({
            "Error": {
                "kind": "missing-required-field",
                "error_index": 4,
                "span": missing_span,
                "expected": "term",
            }
        });
        let diag4 = SyntaxError::Parse {
            kind: SyntaxErrorKind::IncompleteTerm,
            byte_start: end_pos,
            byte_end: end_pos,
            reason: "synthetic missing term".to_owned(),
            expected: vec!["term".to_owned()],
            expectations: Vec::new(),
            contexts: Vec::new(),
        };
        // A deep skipped token in the same ordinary slot. The token nests a
        // letter word more than five thousand levels deep.
        let err5 = serde_json::json!({
            "Error": {
                "kind": "skipped-tokens",
                "error_index": 5,
                "tokens": [deep_token.clone()],
            }
        });
        let diag5 = SyntaxError::Parse {
            kind: SyntaxErrorKind::UnexpectedCmavo,
            byte_start: end_pos,
            byte_end: end_pos,
            reason: "synthetic deep skipped token".to_owned(),
            expected: vec!["construct".to_owned()],
            expectations: Vec::new(),
            contexts: Vec::new(),
        };

        let mut raw_val =
            serde_json::to_value(base_rec.parse_tree.as_ref()).expect("serialize base tree");
        let mut mutated_quote = false;
        let mut mutated_terms = false;
        mutate_raw_recovered_json_for_synthetic_quote(
            &mut raw_val,
            &err0,
            &err1,
            &err2,
            &err3,
            &err4,
            &err5,
            &mut mutated_quote,
            &mut mutated_terms,
        );
        assert!(mutated_quote, "must locate and enrich TextQuote");
        assert!(
            mutated_terms,
            "must locate and enrich SelbriSimpleBridiTail.terms"
        );
        assert_synthetic_payload_kinds(&raw_val);

        let mut tree: recovered::TextSyntax =
            serde_json::from_value(raw_val).expect("deserialize synthetic recovered::TextSyntax");

        // Duplicate `tree.leading_free_modifiers[0]` in Rust so the `Arc<Recovered<FreeModifierSyntax>>`
        // is genuinely pointer-shared (`Arc::ptr_eq`) and visited twice!
        let mut top_mods = tree.leading_free_modifiers.payload().clone();
        assert_eq!(top_mods.len(), 1);
        top_mods.push(top_mods[0].clone());
        assert!(
            std::sync::Arc::ptr_eq(&top_mods[0], &top_mods[1]),
            "shared free modifier Arc must be pointer-identical across both visits"
        );
        tree.leading_free_modifiers = jbotci_tree::RecoveredField::clean(top_mods);

        let synthetic_parse = new!(RecoveredSyntaxParse {
            parse_tree: Box::new(tree),
            errors: vec![diag0, diag1, diag2, diag3, diag4, diag5],
            warnings: Vec::new(),
        });

        for show_elided in [false, true] {
            let trace = IndependentGrammarTrace::build_recovered(
                &synthetic_parse,
                source,
                TreeRenderOptions {
                    show_elided,
                    show_spans: true,
                    ..TreeRenderOptions::default()
                },
            )
            .expect("synthetic trace cross-check between TreeVisitor and TreeWalker");
            assert!(trace.has_recovery_errors);

            let tree_stats = verify_tree_grammar_order(
                &synthetic_parse,
                source,
                TreeRenderOptions {
                    show_elided,
                    show_spans: true,
                    ..TreeRenderOptions::default()
                },
            )
            .expect("synthetic tree grammar order");
            assert!(tree_stats.node_trailing_entries_mapped >= 1);
            assert!(tree_stats.free_modifier_entries_mapped >= 1);

            let json_opts = JsonRenderOptions {
                show_elided,
                indent: Indentation::compact(),
                ..JsonRenderOptions::default()
            };
            let json_str =
                compact_recovered_syntax_json_string_with_options(&synthetic_parse, json_opts)
                    .expect("synthetic recovered syntax JSON");
            if !show_elided {
                assert!(
                    json_str.contains(r#""lihu":{"prefix":[{"Error":"#)
                        && json_str.contains(r#""value":null}"#),
                    "absent elidable field with prefix must keep mandatory null value when show_elided=false: {json_str}"
                );
            } else {
                assert!(
                    json_str.contains(r#""lihu":{"prefix":[{"Error":"#)
                        && json_str.contains(r#""elided":true"#),
                    "absent elidable field with prefix must populate elided terminator inside value when show_elided=true: {json_str}"
                );
            }
            let json_stats = verify_recovered_json_round_trip(&synthetic_parse, json_opts)
                .expect("synthetic recovered JSON order and round-trip");
            assert!(json_stats.prefixed_fields_checked >= 3);
            assert!(json_stats.trailing_lists_checked >= 1);
        }

        for show_elided in [false, true] {
            let options = JsonRenderOptions {
                show_elided,
                indent: Indentation::compact(),
                ..JsonRenderOptions::default()
            };
            let unlimited = crate::budget::ByteLimit::new(usize::MAX).unwrap();
            let expected = crate::render_generated_json_document(
                JsonDocument::from_serde(synthetic_parse.parse_tree.as_ref())
                    .expect("deep recovery-item Serde reference"),
                options,
                unlimited,
            )
            .expect("deep recovery-item reference rendering");
            // The expensive Serde oracle shares this thread and needs more stack than the product path.
            let render_stack = if cfg!(feature = "expensive_contracts") {
                16 * 1024 * 1024
            } else {
                2 * 1024 * 1024
            };
            let actual = std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .name("deep-recovery-item-render".to_owned())
                    .stack_size(render_stack)
                    .spawn_scoped(scope, || {
                        crate::compact_recovered_syntax_json_string_with_limits(
                            &synthetic_parse,
                            options,
                            unlimited,
                            unlimited,
                        )
                        .expect("deep recovery-item JSON")
                    })
                    .expect("spawn deep recovery-item renderer")
                    .join()
                    .unwrap_or_else(|payload| std::panic::resume_unwind(payload))
            });
            assert_eq!(actual, expected);
        }

        // Also test synthetic leading spanless elision: a damaged parse whose first emitted leaf
        // is an elided terminator (e.g. construct a `TermsFragment` or `ParentheticalText` whose
        // opening marker was replaced or empty, or verify `assign_recovered_elided_spans` assigns
        // `None` rather than synthetic `(0, 0)` when no prior position exists).
        let mut leading_elided = TreeValue::Node(TreeNode {
            constructor: "SyntheticRoot",
            provenance_node: None,
            entries: vec![
                TreeEntry {
                    field: None,
                    provenance_item: None,
                    value: TreeValue::Word {
                        constructor: "Cmavo",
                        phonemes: "ku".to_owned(),
                        span: None,
                        elided: true,
                        provenance_leaf: None,
                    },
                },
                TreeEntry {
                    field: None,
                    provenance_item: None,
                    value: TreeValue::Word {
                        constructor: "Cmavo",
                        phonemes: "mi".to_owned(),
                        span: Some((3, 5)),
                        elided: false,
                        provenance_leaf: None,
                    },
                },
            ],
        });
        super::assign_recovered_elided_spans(&mut leading_elided);
        if let TreeValue::Node(node) = &leading_elided
            && let TreeValue::Word {
                span, elided: true, ..
            } = &node.entries[0].value
        {
            assert_eq!(
                *span, None,
                "leading elision with no prior leaf must stay spanless (never synthetic 0..0)"
            );
        } else {
            panic!("expected leading elided word");
        }
    });
}

#[requires(true)]
#[ensures(true)]
fn find_named_object<'a>(val: &'a Value, name: &str) -> Option<&'a serde_json::Map<String, Value>> {
    match val {
        Value::Object(map) => {
            if let Some(Value::Object(found)) = map.get(name) {
                return Some(found);
            }
            map.values()
                .find_map(|child| find_named_object(child, name))
        }
        Value::Array(items) => items.iter().find_map(|item| find_named_object(item, name)),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn find_mutated_terms<'a>(val: &'a Value) -> Option<&'a Vec<Value>> {
    match val {
        Value::Object(map) => {
            if let Some(Value::Object(tail)) = map.get("SelbriSimpleBridiTail")
                && let Some(Value::Array(terms)) = tail.get("terms")
                && terms
                    .iter()
                    .any(|item| item["Error"]["kind"].as_str() == Some("missing-required-field"))
            {
                return Some(terms);
            }
            map.values().find_map(|child| find_mutated_terms(child))
        }
        Value::Array(items) => items.iter().find_map(|item| find_mutated_terms(item)),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn error_kind(error: &Value) -> &str {
    error["Error"]["kind"]
        .as_str()
        .expect("synthetic error has a kind")
}

#[requires(true)]
#[ensures(true)]
fn skipped_token_phonemes(error: &Value) -> &str {
    error["Error"]["tokens"][0]["Plain"]["PlainWord"]["Cmavo"]["phonemes"]
        .as_str()
        .expect("synthetic skipped token has phonemes")
}

/// Assert the payload kind at each synthetic position before the deep
/// comparisons. Each skip must carry the word that its position names.
#[requires(true)]
#[ensures(true)]
fn assert_synthetic_payload_kinds(raw_val: &Value) {
    let quote = find_named_object(raw_val, "TextQuote").expect("synthetic TextQuote");
    let lu = &quote["lu"]["prefix"][0];
    assert_eq!(error_kind(lu), "skipped-tokens");
    assert_eq!(
        skipped_token_phonemes(lu),
        "toĭ",
        "the lu prefix skip is toi"
    );
    let body = &quote["text"]["prefix"][0];
    assert_eq!(error_kind(body), "skipped-tokens");
    assert_eq!(
        skipped_token_phonemes(body),
        "ku",
        "the text prefix skip is ku"
    );
    let lihu = &quote["lihu"]["prefix"][0];
    assert_eq!(error_kind(lihu), "skipped-tokens");
    assert_eq!(
        skipped_token_phonemes(lihu),
        "ku'o",
        "the lihu prefix skip is ku'o"
    );
    let trailing = &quote["trailing"][0];
    assert_eq!(error_kind(trailing), "skipped-tokens");
    assert_eq!(
        skipped_token_phonemes(trailing),
        "keĭ",
        "the quote trailing skip is kei"
    );
    let terms = find_mutated_terms(raw_val).expect("synthetic mutated terms");
    assert_eq!(
        error_kind(&terms[1]),
        "missing-required-field",
        "the first interior term item is the missing field"
    );
    assert_eq!(
        error_kind(&terms[2]),
        "skipped-tokens",
        "the second interior term item is the deep skip"
    );
    // Count the letter word depth without recursion. The deep source is mi
    // followed by 5328 bu words, and each bu adds one letter word level. A
    // shallow token must fail this count.
    let mut depth = 0usize;
    let mut current = &terms[2]["Error"]["tokens"][0]["Plain"];
    while let Some(lerfu) = current.get("LerfuWord") {
        depth += 1;
        current = &lerfu["base"];
    }
    assert_eq!(
        depth, 5328,
        "the deep skipped token nests 5328 letter words"
    );
    assert!(
        current.get("PlainWord").is_some(),
        "the deepest base of the deep skipped token is the plain word mi"
    );
}

#[allow(clippy::too_many_arguments)]
#[requires(true)]
#[ensures(true)]
fn mutate_raw_recovered_json_for_synthetic_quote(
    val: &mut Value,
    lu_prefix_err: &Value,
    body_prefix_err: &Value,
    lihu_prefix_err: &Value,
    quote_trailing_err: &Value,
    interior_term_err: &Value,
    deep_term_err: &Value,
    mutated_quote: &mut bool,
    mutated_terms: &mut bool,
) {
    match val {
        Value::Array(items) => {
            for item in items {
                mutate_raw_recovered_json_for_synthetic_quote(
                    item,
                    lu_prefix_err,
                    body_prefix_err,
                    lihu_prefix_err,
                    quote_trailing_err,
                    interior_term_err,
                    deep_term_err,
                    mutated_quote,
                    mutated_terms,
                );
            }
        }
        Value::Object(map) => {
            if let Some(Value::Object(quote_obj)) = map.get_mut("TextQuote") {
                let old_lu = quote_obj.remove("lu").expect("lu field");
                let old_text = quote_obj.remove("text").expect("text field");
                let _ = quote_obj.remove("lihu");
                quote_obj.insert(
                    "lu".to_owned(),
                    serde_json::json!({
                        "prefix": [lu_prefix_err],
                        "value": old_lu,
                    }),
                );
                quote_obj.insert(
                    "text".to_owned(),
                    serde_json::json!({
                        "prefix": [body_prefix_err],
                        "value": old_text,
                    }),
                );
                quote_obj.insert(
                    "lihu".to_owned(),
                    serde_json::json!({
                        "prefix": [lihu_prefix_err],
                        "value": Value::Null,
                    }),
                );
                quote_obj.insert(
                    "trailing".to_owned(),
                    serde_json::json!([quote_trailing_err]),
                );
                *mutated_quote = true;
            }
            if let Some(Value::Object(tail_obj)) = map.get_mut("SelbriSimpleBridiTail") {
                if let Some(Value::Array(terms_arr)) = tail_obj.get_mut("terms")
                    && terms_arr.len() >= 2
                {
                    terms_arr.insert(1, interior_term_err.clone());
                    terms_arr.insert(2, deep_term_err.clone());
                    *mutated_terms = true;
                }
            }
            for child in map.values_mut() {
                mutate_raw_recovered_json_for_synthetic_quote(
                    child,
                    lu_prefix_err,
                    body_prefix_err,
                    lihu_prefix_err,
                    quote_trailing_err,
                    interior_term_err,
                    deep_term_err,
                    mutated_quote,
                    mutated_terms,
                );
            }
        }
        _ => {}
    }
}

// ============================================================================
// Mutation tests (`design.md:171, 173, 175`).
// Every test logs its caught failure message so `cargo test mutation_ -- --nocapture`
// records concrete evidence that each injected defect makes its assertion fail.
// ============================================================================

#[requires(true)]
#[ensures(true)]
fn mutate_first_matching_node(
    value: &mut TreeValue,
    ctor: &str,
    f: &mut dyn FnMut(&mut TreeNode),
) -> bool {
    match value {
        TreeValue::Node(node) => {
            if node.constructor == ctor {
                f(node);
                return true;
            }
            for entry in &mut node.entries {
                if mutate_first_matching_node(&mut entry.value, ctor, f) {
                    return true;
                }
            }
            false
        }
        TreeValue::Collection(items) => {
            for item in items {
                if mutate_first_matching_node(item, ctor, f) {
                    return true;
                }
            }
            false
        }
        TreeValue::Syntax { value, .. } => mutate_first_matching_node(value, ctor, f),
        _ => false,
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn mutation_swap_two_unnamed_fields_of_no_primary_product_fails() {
    on_large_stack(|| {
        // `Interval` (`ExpSentenceClosedIntervalConnective` on `mi ga'o bi'i ke'i do klama`)
        // has three unlabeled `@[tree_child(primary)]` fields (`left_gaho`, `bihi`, `right_gaho`)
        // and NO single primary!
        let source = "mi ga'o bi'i ke'i do klama";
        let (strict, _) = parse_strict_and_recovered_default(source);
        let opts = TreeRenderOptions {
            show_spans: true,
            ..TreeRenderOptions::default()
        };
        let trace = IndependentGrammarTrace::build_strict(&strict, source, opts).expect("trace");
        let mut provenance = TreeProvenanceTable::new();
        let mut tree_val = projected_generated_syntax_tree_value_with_provenance(
            &strict,
            source,
            opts,
            &OutputBudget::unlimited(),
            &mut provenance,
        )
        .expect("project tree");

        let control = verify_tree_value_against_trace(&tree_val, &provenance, &trace, None, opts)
            .expect("unmutated control passes");
        assert!(control.no_single_primary_nodes_checked > 0);

        let swapped = mutate_first_matching_node(&mut tree_val, "Interval", &mut |node| {
            assert!(
                node.entries.len() >= 2
                    && node.entries[0].label().is_none()
                    && node.entries[1].label().is_none(),
                "expected at least 2 unlabeled fields on Interval, got {:?}",
                node.entries
            );
            node.entries.swap(0, 1);
        });
        assert!(swapped, "must locate Interval node");

        let err = verify_tree_value_against_trace(&tree_val, &provenance, &trace, None, opts)
            .expect_err("swapping two unnamed fields of a no-single-primary node must fail");
        println!("[MUTATION CAUGHT: swap_two_unnamed_fields_of_no_primary_product] {err}");
        assert!(err.contains("grammar order inversion"), "{err}");
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn mutation_swap_promoted_free_modifier_and_next_field_prefix_fails() {
    on_large_stack(|| {
        let source = "mi klama .e to broda toi nai .i do cadzu";
        let recovered = parse_recovered_default(source);
        let opts = TreeRenderOptions {
            show_elided: true,
            show_spans: true,
            ..TreeRenderOptions::default()
        };
        let trace =
            IndependentGrammarTrace::build_recovered(&recovered, source, opts).expect("trace");
        let mut provenance = TreeProvenanceTable::new();
        let mut tree_val = projected_recovered_generated_model_tree_value_with_provenance(
            &recovered,
            source,
            opts,
            &OutputBudget::unlimited(),
            &mut provenance,
        )
        .expect("project tree");

        verify_tree_value_against_trace(&tree_val, &provenance, &trace, None, opts)
            .expect("unmutated control passes");

        let swapped =
            mutate_first_matching_node(&mut tree_val, "ExpSentenceTrailer", &mut |node| {
                let fm_idx = node
                    .entries
                    .iter()
                    .position(|e| e.label() == Some("free_modifiers"))
                    .expect("free_modifiers entry");
                let tag_bo_idx = node
                    .entries
                    .iter()
                    .position(|e| e.label() == Some("tag_bo"))
                    .expect("tag_bo prefix entry");
                assert!(fm_idx < tag_bo_idx);
                node.entries.swap(fm_idx, tag_bo_idx);
            });
        assert!(swapped, "must locate ExpSentenceTrailer");

        let err = verify_tree_value_against_trace(&tree_val, &provenance, &trace, None, opts)
            .expect_err("swapping promoted free_modifier and next field prefix must fail");
        println!("[MUTATION CAUGHT: swap_promoted_free_modifier_and_next_field_prefix] {err}");
        assert!(
            err.contains("grammar order inversion")
                || err.contains("rendered field order inversion"),
            "{err}"
        );
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn mutation_move_following_field_prefix_inside_preceding_marker_fails() {
    on_large_stack(|| {
        // Move `tag_bo`'s prefix error inside the preceding `connective` marker BEFORE `free_modifiers`!
        let source = "mi klama .e to broda toi nai .i do cadzu";
        let recovered = parse_recovered_default(source);
        let opts = TreeRenderOptions {
            show_elided: true,
            show_spans: true,
            ..TreeRenderOptions::default()
        };
        let trace =
            IndependentGrammarTrace::build_recovered(&recovered, source, opts).expect("trace");
        let mut provenance = TreeProvenanceTable::new();
        let mut tree_val = projected_recovered_generated_model_tree_value_with_provenance(
            &recovered,
            source,
            opts,
            &OutputBudget::unlimited(),
            &mut provenance,
        )
        .expect("project tree");

        let moved = mutate_first_matching_node(&mut tree_val, "ExpSentenceTrailer", &mut |node| {
            let tag_bo_idx = node
                .entries
                .iter()
                .position(|e| e.label() == Some("tag_bo"))
                .expect("tag_bo entry");
            let tag_bo_entry = node.entries.remove(tag_bo_idx);
            let conn_idx = node
                .entries
                .iter()
                .position(|e| e.label() == Some("connective"))
                .expect("connective entry");
            let old_conn = std::mem::replace(
                &mut node.entries[conn_idx].value,
                TreeValue::Collection(Vec::new()),
            );
            node.entries[conn_idx].value =
                TreeValue::Collection(vec![old_conn, tag_bo_entry.value]);
        });
        assert!(moved);

        let err = verify_tree_value_against_trace(&tree_val, &provenance, &trace, None, opts)
            .expect_err("moving following field prefix inside preceding marker must fail");
        println!("[MUTATION CAUGHT: move_following_field_prefix_inside_preceding_marker] {err}");
        assert!(
            err.contains("mapped to slot") || err.contains("grammar order inversion"),
            "{err}"
        );
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn mutation_move_zi_guard_skip_into_following_term_fails_even_with_flat_words_unchanged() {
    on_large_stack(|| {
        // In `zi ku'o zi mi klama`, `leading_terms` has two `NonabsTaggedSumtiTerm` entries:
        // term 0 owns `[Cmavo "zi", Error "ku'o"]` (`ZiBeforeZiLeadingTermTagTenseSyntax.trailing`),
        // term 1 owns `[Cmavo "zi", Cmavo "mi"]`, followed by `bridi_tail: Gismu "kláma"`.
        // Moving `Error "ku'o"` out of term 0 into the front of term 1 leaves the flat leaf stream
        // `[zi, !{ku'o}, zi, mi, kláma]` 100% unchanged, yet violates ownership/provenance!
        let source = "zi ku'o zi mi klama";
        let recovered = parse_recovered_default(source);
        let opts = TreeRenderOptions {
            show_spans: true,
            ..TreeRenderOptions::default()
        };
        let trace =
            IndependentGrammarTrace::build_recovered(&recovered, source, opts).expect("trace");
        let mut provenance = TreeProvenanceTable::new();
        let mut tree_val = projected_recovered_generated_model_tree_value_with_provenance(
            &recovered,
            source,
            opts,
            &OutputBudget::unlimited(),
            &mut provenance,
        )
        .expect("project tree");

        verify_tree_value_against_trace(&tree_val, &provenance, &trace, None, opts)
            .expect("unmutated zi ku'o zi klama passes");

        let mutated =
            mutate_first_matching_node(&mut tree_val, "BridiWithLeadingTerms", &mut |node| {
                let lt_entry = node
                    .entries
                    .iter_mut()
                    .find(|e| e.label() == Some("leading_terms"))
                    .expect("leading_terms");
                let TreeValue::Collection(terms) = &mut lt_entry.value else {
                    panic!("expected leading_terms collection");
                };
                assert_eq!(terms.len(), 2);
                // Extract trailing Error "ku'o" (with its real `provenance_item` intact!) from term 0
                // and insert it at the front of term 1's existing `TreeNode` entries!
                let extracted_err = match &mut terms[0] {
                    TreeValue::Node(t0_node) => {
                        let err_pos = t0_node
                            .entries
                            .iter()
                            .position(|e| matches!(e.value, TreeValue::Error { .. }))
                            .expect("trailing error in term 0");
                        t0_node.entries.remove(err_pos)
                    }
                    other => panic!("expected term 0 node, found {other:?}"),
                };
                match &mut terms[1] {
                    TreeValue::Node(t1_node) => {
                        t1_node.entries.insert(0, extracted_err);
                    }
                    other => panic!("expected term 1 node, found {other:?}"),
                }
            });
        assert!(mutated);

        let err = verify_tree_value_against_trace(&tree_val, &provenance, &trace, None, opts)
            .expect_err("moving ZI guard skip into following term must fail even when flat words stay in order");
        println!("[MUTATION CAUGHT: move_zi_guard_skip_into_following_term] {err}");
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn mutation_number_sumti_swap_value_and_loho_fails_in_trace_and_text() {
    on_large_stack(|| {
        let source = "li pa lo'o klama";
        let (strict, _) = parse_strict_and_recovered_default(source);
        let opts = TreeRenderOptions {
            show_spans: true,
            ..TreeRenderOptions::default()
        };
        let trace = IndependentGrammarTrace::build_strict(&strict, source, opts).expect("trace");
        let mut provenance = TreeProvenanceTable::new();
        let mut tree_val = projected_generated_syntax_tree_value_with_provenance(
            &strict,
            source,
            opts,
            &OutputBudget::unlimited(),
            &mut provenance,
        )
        .expect("project tree");

        // Control render
        let mut control_writer_trace = Vec::new();
        let control_text =
            render_tree_value_with_writer_trace(&tree_val, opts, None, &mut control_writer_trace);
        verify_rendered_and_traced_tree(
            &control_text,
            &control_writer_trace,
            &provenance,
            &trace,
            opts,
        )
        .expect("control passes");

        // Part A: Mutate `NumberSumti` entries `li, value, loho -> li, loho, value` in `TreeValue`!
        let swapped = mutate_first_matching_node(&mut tree_val, "NumberSumti", &mut |node| {
            assert_eq!(node.entries.len(), 3);
            assert_eq!(node.entries[0].label(), Some("li"));
            assert_eq!(node.entries[1].label(), None);
            assert_eq!(node.entries[2].label(), Some("loho"));
            node.entries.swap(1, 2);
        });
        assert!(swapped, "must locate NumberSumti");

        let mut mutated_writer_trace = Vec::new();
        let mutated_text =
            render_tree_value_with_writer_trace(&tree_val, opts, None, &mut mutated_writer_trace);

        let err_traced = verify_rendered_and_traced_tree(
            &mutated_text,
            &mutated_writer_trace,
            &provenance,
            &trace,
            opts,
        )
        .expect_err("NumberSumti li, loho, value mutation must fail traced check");
        println!("[MUTATION CAUGHT: number_sumti_trace_swap] {err_traced}");

        // Part B: Pure rendered-text counterpart (`verify_rendered_pretty_tree_text_schema` on raw text alone)!
        let err_text_only = verify_rendered_pretty_tree_text_schema(&mutated_text, opts)
            .expect_err(
                "NumberSumti li, loho, value mutation must ALSO fail pure text schema check",
            );
        println!("[MUTATION CAUGHT: number_sumti_text_counterpart] {err_text_only}");
        assert!(
            err_text_only.contains("rendered primary field inversion in `NumberSumti`"),
            "{err_text_only}"
        );
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn mutation_swap_different_closers_at_same_position_fails() {
    on_large_stack(|| {
        // In `mi djuno le nu do klama` with `show_elided: true`, `~kei` (closing `AbstractionTanruUnit`)
        // and `~ku` (closing `DescriptorWithGadriSumti`) both sit at `@[23‥23)`.
        let source = "mi djuno le nu do klama";
        let (strict, _) = parse_strict_and_recovered_default(source);
        let opts = TreeRenderOptions {
            show_elided: true,
            show_spans: true,
            ..TreeRenderOptions::default()
        };
        let trace = IndependentGrammarTrace::build_strict(&strict, source, opts).expect("trace");
        let mut provenance = TreeProvenanceTable::new();
        let mut tree_val = projected_generated_syntax_tree_value_with_provenance(
            &strict,
            source,
            opts,
            &OutputBudget::unlimited(),
            &mut provenance,
        )
        .expect("project tree");

        let mut kei_leaf: Option<TreeValue> = None;
        let _ = mutate_first_matching_node(&mut tree_val, "AbstractionTanruUnit", &mut |node| {
            let entry = node
                .entries
                .iter_mut()
                .find(|e| e.label() == Some("kei"))
                .expect("kei entry");
            kei_leaf = Some(entry.value.clone());
        });
        let mut ku_leaf: Option<TreeValue> = None;
        let _ =
            mutate_first_matching_node(&mut tree_val, "DescriptorWithGadriSumti", &mut |node| {
                let entry = node
                    .entries
                    .iter_mut()
                    .find(|e| e.label() == Some("ku"))
                    .expect("ku entry");
                ku_leaf = Some(std::mem::replace(
                    &mut entry.value,
                    kei_leaf.clone().expect("kei"),
                ));
            });
        let _ = mutate_first_matching_node(&mut tree_val, "AbstractionTanruUnit", &mut |node| {
            let entry = node
                .entries
                .iter_mut()
                .find(|e| e.label() == Some("kei"))
                .expect("kei entry");
            entry.value = ku_leaf.take().expect("ku");
        });

        let err = verify_tree_value_against_trace(&tree_val, &provenance, &trace, None, opts)
            .expect_err("swapping ~kei and ~ku at @[23‥23) must fail");
        println!("[MUTATION CAUGHT: swap_different_closers_at_same_position] {err}");
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn mutation_exchange_equal_twins_at_same_position_fails() {
    on_large_stack(|| {
        // In `le re lo ro da ku'o` with `show_elided: true, show_spans: true`, inner `~ku@[19‥19)`
        // and outer `~ku@[19‥19)` have identical constructor `"Cmavo"`, identical spelling `"ku"`,
        // and identical span `@[19‥19)`! Exchanging them produces 100% byte-identical rendered text,
        // so ONLY the writer-site emission provenance trace can catch the inversion!
        let source = "le re lo ro da ku'o";
        let recovered = parse_recovered_default(source);
        let opts = TreeRenderOptions {
            show_elided: true,
            show_spans: true,
            ..TreeRenderOptions::default()
        };
        let trace =
            IndependentGrammarTrace::build_recovered(&recovered, source, opts).expect("trace");
        let mut provenance = TreeProvenanceTable::new();
        let mut tree_val = projected_recovered_generated_model_tree_value_with_provenance(
            &recovered,
            source,
            opts,
            &OutputBudget::unlimited(),
            &mut provenance,
        )
        .expect("project tree");

        let mut before_trace = Vec::new();
        let before_text =
            render_tree_value_with_writer_trace(&tree_val, opts, None, &mut before_trace);

        let mut ku_slots: Vec<*mut TreeValue> = Vec::new();
        collect_ku_entry_ptrs(&mut tree_val, &mut ku_slots);
        assert_eq!(
            ku_slots.len(),
            2,
            "expected two DescriptorWithGadriSumti `ku` entries"
        );
        // Swap the two `TreeValue::Word` leaves directly.
        // SAFETY: `ku_slots[0]` and `ku_slots[1]` point to distinct `TreeEntry.value` fields in `tree_val`.
        unsafe {
            std::ptr::swap(ku_slots[0], ku_slots[1]);
        }

        let mut after_trace = Vec::new();
        let after_text =
            render_tree_value_with_writer_trace(&tree_val, opts, None, &mut after_trace);
        assert_eq!(
            before_text, after_text,
            "exchanging equal ~ku@[19‥19) twins produces identical visible text"
        );

        let err =
            verify_rendered_and_traced_tree(&after_text, &after_trace, &provenance, &trace, opts)
                .expect_err("exchanging equal ~ku twins must fail writer-site provenance check");
        println!("[MUTATION CAUGHT: exchange_equal_twins_at_same_position] {err}");
    });
}

#[requires(true)]
#[ensures(true)]
fn collect_ku_entry_ptrs(value: &mut TreeValue, out: &mut Vec<*mut TreeValue>) {
    match value {
        TreeValue::Node(node) => {
            for entry in &mut node.entries {
                collect_ku_entry_ptrs(&mut entry.value, out);
            }
        }
        TreeValue::Collection(items) => {
            for item in items {
                collect_ku_entry_ptrs(item, out);
            }
        }
        TreeValue::Syntax { value, .. } => collect_ku_entry_ptrs(value, out),
        TreeValue::Word {
            phonemes,
            elided: true,
            ..
        } if phonemes == "ku" => {
            out.push(value as *mut TreeValue);
        }
        _ => {}
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn mutation_restore_placeholder_zero_on_spanless_elision_fails() {
    on_large_stack(|| {
        // Construct a damaged parse whose first leaf is an absent elidable field (`span == None`),
        // then mutate that leaf's span to synthetic `Some((0, 0))` and verify the oracle rejects it!
        let base_rec = parse_recovered_default("mi klama toi");
        let opts = TreeRenderOptions {
            show_elided: true,
            show_spans: true,
            ..TreeRenderOptions::default()
        };
        let trace = IndependentGrammarTrace::build_recovered(&base_rec, "mi klama toi", opts)
            .expect("trace");
        let mut provenance = TreeProvenanceTable::new();
        let mut tree_val = projected_recovered_generated_model_tree_value_with_provenance(
            &base_rec,
            "mi klama toi",
            opts,
            &OutputBudget::unlimited(),
            &mut provenance,
        )
        .expect("project tree");

        // Replace `vau` elided `@[12‥12)` with synthetic `@[0‥0)`!
        let mut changed = false;
        replace_first_elided_span_with_zero(&mut tree_val, &mut changed);
        assert!(changed, "must locate elided terminator leaf");

        let err = verify_tree_value_against_trace(&tree_val, &provenance, &trace, None, opts)
            .expect_err("synthetic @[0‥0) span on elided terminator must fail");
        println!("[MUTATION CAUGHT: restore_placeholder_zero_on_elision] {err}");
        assert!(err.contains("span mismatch"), "{err}");
    });
}

#[requires(true)]
#[ensures(true)]
fn replace_first_elided_span_with_zero(value: &mut TreeValue, changed: &mut bool) {
    if *changed {
        return;
    }
    match value {
        TreeValue::Node(node) => {
            for entry in &mut node.entries {
                replace_first_elided_span_with_zero(&mut entry.value, changed);
            }
        }
        TreeValue::Collection(items) => {
            for item in items {
                replace_first_elided_span_with_zero(item, changed);
            }
        }
        TreeValue::Syntax { value, .. } => replace_first_elided_span_with_zero(value, changed),
        TreeValue::Word {
            span, elided: true, ..
        } => {
            *span = Some((0, 0));
            *changed = true;
        }
        _ => {}
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn mutation_json_writer_order_and_duplicate_keys_fail() {
    on_large_stack(|| {
        let opts = JsonRenderOptions {
            indent: Indentation::compact(),
            ..JsonRenderOptions::default()
        };

        // 9a: Flip `"prefix"` and `"value"` order on `mi klama toi` (semantically identical JSON object!).
        let rec_1 = parse_recovered_default("mi klama toi");
        let valid_json_1 =
            compact_recovered_syntax_json_string_with_options(&rec_1, opts).expect("json 1");
        let target_pref = r#""terms":{"prefix":[{"Error":{"kind":"skipped-tokens","error_index":0,"tokens":[{"Plain":{"PlainWord":{"Cmavo":{"phonemes":"toĭ","span":[9,12]}}}}]}}],"value":[]}"#;
        let flipped_pref = r#""terms":{"value":[],"prefix":[{"Error":{"kind":"skipped-tokens","error_index":0,"tokens":[{"Plain":{"PlainWord":{"Cmavo":{"phonemes":"toĭ","span":[9,12]}}}}]}}]}"#;
        assert!(valid_json_1.contains(target_pref), "{valid_json_1}");
        let mutated_9a = valid_json_1.replacen(target_pref, flipped_pref, 1);
        let err_9a = verify_direct_recovered_json_string(&rec_1, &mutated_9a, opts)
            .expect_err("value-before-prefix key order must fail");
        println!("[MUTATION CAUGHT: json_value_before_prefix] {err_9a}");
        assert!(err_9a.contains("object key sequence mismatch"), "{err_9a}");

        // 9b: Move `"trailing"` before `"zi"` on `zi ku'o zi`!
        let rec_2 = parse_recovered_default("zi ku'o zi");
        let valid_json_2 =
            compact_recovered_syntax_json_string_with_options(&rec_2, opts).expect("json 2");
        let marker = r#""ZiBeforeZiLeadingTermTagTense":{"zi":"#;
        assert!(valid_json_2.contains(marker), "{valid_json_2}");
        // Parse the inner `ZiBeforeZiLeadingTermTagTense` object and reverse its two keys!
        let mut v2: Value = serde_json::from_str(&valid_json_2).expect("parse v2");
        let mut flipped_trailing = false;
        reverse_keys_of_constructor(
            &mut v2,
            "ZiBeforeZiLeadingTermTagTense",
            &mut flipped_trailing,
        );
        assert!(flipped_trailing);
        let mutated_9b = serde_json::to_string(&v2).expect("re-encode v2");
        let err_9b = verify_direct_recovered_json_string(&rec_2, &mutated_9b, opts)
            .expect_err("trailing-before-field key order must fail");
        println!("[MUTATION CAUGHT: json_trailing_before_field] {err_9b}");
        assert!(err_9b.contains("trailing"), "{err_9b}");

        // 9c: Move `"error_index"` before `"kind"` inside `"Error"`!
        let mutated_9c = valid_json_1.replacen(
            r#""Error":{"kind":"skipped-tokens","error_index":0,"#,
            r#""Error":{"error_index":0,"kind":"skipped-tokens","#,
            1,
        );
        let err_9c = verify_direct_recovered_json_string(&rec_1, &mutated_9c, opts)
            .expect_err("error_index-before-kind key order must fail");
        println!("[MUTATION CAUGHT: json_error_index_before_kind] {err_9c}");
        assert!(
            err_9c.contains("`Error` payload must serialize `kind` first"),
            "{err_9c}"
        );

        // 9d: Duplicate key in JSON object (`{"phonemes":"mi","phonemes":"mi","span":[0,2]}`),
        // which `serde_json::from_str::<Value>` silently accepts by overwriting!
        let mutated_9d = valid_json_1.replacen(
            r#""phonemes":"mi","span":[0,2]"#,
            r#""phonemes":"mi","phonemes":"mi","span":[0,2]"#,
            1,
        );
        assert!(
            serde_json::from_str::<Value>(&mutated_9d).is_ok(),
            "standard serde_json::Value silently drops duplicate keys"
        );
        let err_9d = verify_direct_recovered_json_string(&rec_1, &mutated_9d, opts)
            .expect_err("ordered streaming JSON reader must catch duplicate keys");
        println!("[MUTATION CAUGHT: json_duplicate_object_key] {err_9d}");
        assert!(
            err_9d.contains("duplicate JSON object key `phonemes`"),
            "{err_9d}"
        );
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn leading_indicators_follow_declared_order() {
    on_large_stack(|| {
        for source in [
            "bu si",
            "ui mi klama",
            "ui to coi toi mi klama",
            "lu ui mi klama li'u",
            "na'i .i mi na djuno",
            "do tolci'o doi paf uiliam sei le citnau cu cusku",
        ] {
            let (strict, recovered) = parse_strict_and_recovered_default(source);
            for show_elided in [false, true] {
                let tree_opts = TreeRenderOptions {
                    show_spans: true,
                    show_elided,
                    ..TreeRenderOptions::default()
                };
                verify_strict_tree_grammar_order(&strict, source, tree_opts)
                    .expect("strict tree oracle");
                let opts = JsonRenderOptions {
                    indent: Indentation::compact(),
                    show_elided,
                    ..JsonRenderOptions::default()
                };
                verify_strict_and_recovered_json_parity(&strict, &recovered, opts)
                    .expect("strict/recovered parity with leading_indicators");
                verify_recovered_json_round_trip(&recovered, opts)
                    .expect("round-trip with leading_indicators");
                if source == "ui mi klama" || source == "na'i .i mi na djuno" {
                    let strict_json =
                        crate::compact_generated_model_json_string_with_options(&strict, opts)
                            .expect("strict JSON");
                    let recovered_json =
                        compact_recovered_syntax_json_string_with_options(&recovered, opts)
                            .expect("recovered JSON");
                    for json in [strict_json, recovered_json] {
                        let indicator = json.find(r#""leading_indicators":"#).unwrap();
                        let paragraphs = json.find(r#""paragraphs":"#).unwrap();
                        assert!(indicator < paragraphs, "{json}");
                        if source.starts_with("na'i") {
                            let statements = json.find(r#""leading_i_statements":"#).unwrap();
                            assert!(indicator < statements && statements < paragraphs, "{json}");
                        }
                    }
                }
            }
        }

        // Regression test for `Map::remove("leading_indicators")` (`IndexMap::swap_remove`)
        // scrambling remaining `TextSyntax` field order when `leading_indicators` coexists
        // with >=2 other fields (such as `.iu is love` and `ui to coi toi mi klama`).
        let iu_is_love = parse_recovered_default(".iu is love");
        assert_eq!(iu_is_love.errors.len(), 2);
        let iu_json = compact_recovered_syntax_json_string_with_options(
            &iu_is_love,
            JsonRenderOptions {
                indent: Indentation::compact(),
                ..JsonRenderOptions::default()
            },
        )
        .expect(".iu is love JSON");
        let free_pos = iu_json
            .find(r#""leading_free_modifiers":"#)
            .expect("leading_free_modifiers key");
        let conn_pos = iu_json
            .find(r#""leading_connective":"#)
            .expect("leading_connective key");
        let ind_pos = iu_json
            .find(r#""leading_indicators":"#)
            .expect("leading_indicators key");
        assert!(
            ind_pos < free_pos && free_pos < conn_pos,
            "TextSyntax keys must preserve declared field order: {iu_json}"
        );
        verify_recovered_json_round_trip(
            &iu_is_love,
            JsonRenderOptions {
                indent: Indentation::compact(),
                ..JsonRenderOptions::default()
            },
        )
        .expect(".iu is love round-trip");

        // Also check skipped `LerfuWord` (`.abu`) inside `SyntaxRecoveryItem::SkippedTokens`:
        let skipped_lerfu = parse_recovered_default("mi klama cu .abu");
        assert!(!skipped_lerfu.errors.is_empty());
        verify_direct_recovered_json_order(
            &skipped_lerfu,
            JsonRenderOptions {
                indent: Indentation::compact(),
                ..JsonRenderOptions::default()
            },
        )
        .expect("skipped LerfuWord decodes and verifies cleanly");

        // Counterexample check: damaged `TextSyntax` with BOTH `leading_indicators` (+ `leading_i_statements`)
        // AND `trailing` (via `max_recovery_errors = 1` degraded recovery) MUST keep `"trailing"` strictly LAST!
        for degraded_src in [
            "ui gleki ku klama zei klama",
            "na'i .i gleki ku klama zei klama",
        ] {
            let words =
                jbotci_morphology::segment_words_with_modifiers(degraded_src).expect("segment");
            let degraded = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
                &words,
                degraded_src,
                &jbotci_syntax::ParseOptions::default().with_max_recovery_errors(1),
            )
            .expect("degraded parse");
            assert!(!degraded.parse_tree.trailing.is_empty());
            for show_elided in [false, true] {
                let opts = JsonRenderOptions {
                    indent: Indentation::compact(),
                    show_elided,
                    ..JsonRenderOptions::default()
                };
                verify_direct_recovered_json_order(&degraded, opts)
                    .expect("degraded TextSyntax with leading_indicators keeps trailing last");
            }
        }
    });
}

#[requires(true)]
#[ensures(true)]
fn reverse_keys_of_constructor(val: &mut Value, target_ctor: &str, done: &mut bool) {
    if *done {
        return;
    }
    match val {
        Value::Array(items) => {
            for item in items {
                reverse_keys_of_constructor(item, target_ctor, done);
            }
        }
        Value::Object(map) => {
            if let Some(Value::Object(inner)) = map.get_mut(target_ctor) {
                let pairs: Vec<(String, Value)> = std::mem::take(inner).into_iter().collect();
                for (k, v) in pairs.into_iter().rev() {
                    inner.insert(k, v);
                }
                *done = true;
                return;
            }
            for child in map.values_mut() {
                reverse_keys_of_constructor(child, target_ctor, done);
            }
        }
        _ => {}
    }
}

#[requires(true)]
#[ensures(true)]
fn replace_null_tagged_elided_sumti_in_raw_json(
    value: &mut Value,
    replacement: &Value,
    replaced: &mut bool,
) {
    if *replaced {
        return;
    }
    match value {
        Value::Array(items) => {
            for item in items {
                replace_null_tagged_elided_sumti_in_raw_json(item, replacement, replaced);
            }
        }
        Value::Object(map) => {
            if let Some(slot) = map.get_mut("TaggedElidedSumti")
                && slot.is_null()
            {
                *slot = replacement.clone();
                *replaced = true;
                return;
            }
            for child in map.values_mut() {
                replace_null_tagged_elided_sumti_in_raw_json(child, replacement, replaced);
            }
        }
        _ => {}
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn renders_bare_tag_ku_in_all_formats() {
    on_large_stack(|| {
        let elided_json_opts = JsonRenderOptions {
            indent: Indentation::compact(),
            show_elided: true,
            ..JsonRenderOptions::default()
        };
        let elided_tree_opts = TreeRenderOptions {
            show_spans: true,
            show_elided: true,
            ..TreeRenderOptions::default()
        };
        let elided_bracket_opts = BracketRenderOptions {
            show_elided: true,
            ..BracketRenderOptions::default()
        };

        let (ba_strict, ba_recovered) = parse_strict_and_recovered_default("mi klama ba");
        assert_eq!(
            crate::pretty_generated_model_brackets_with_options(
                &ba_strict,
                "mi klama ba",
                elided_bracket_opts,
            )
            .expect("strict brackets"),
            "(mi [kláma {ba ku} vaŭ])"
        );
        assert_eq!(
            crate::pretty_recovered_syntax_brackets_with_options(
                &ba_recovered,
                "mi klama ba",
                elided_bracket_opts,
            )
            .expect("recovered brackets"),
            "(mi [kláma {ba ku} vaŭ])"
        );
        let ba_strict_tree = crate::pretty_generated_model_tree_with_options(
            &ba_strict,
            "mi klama ba",
            elided_tree_opts,
        )
        .expect("strict tree");
        assert!(
            ba_strict_tree.contains("sumti: Cmavo @[11‥11) \"ku\""),
            "{ba_strict_tree}"
        );
        let ba_recovered_tree = crate::pretty_recovered_syntax_tree_with_options(
            &ba_recovered,
            "mi klama ba",
            elided_tree_opts,
        )
        .expect("recovered tree");
        assert_eq!(ba_recovered_tree, ba_strict_tree);
        let ba_plain_json = crate::compact_generated_model_json_string_with_options(
            &ba_strict,
            JsonRenderOptions {
                show_elided: false,
                ..elided_json_opts
            },
        )
        .expect("strict plain json");
        assert!(
            ba_plain_json.contains(r#""sumti":{"TaggedElidedSumti":null}"#),
            "{ba_plain_json}"
        );
        let ba_strict_json =
            crate::compact_generated_model_json_string_with_options(&ba_strict, elided_json_opts)
                .expect("strict json");
        assert!(
            ba_strict_json.contains(
                r#""sumti":{"TaggedElidedSumti":{"Plain":{"PlainWord":{"Cmavo":{"phonemes":"ku","span":[11,11],"elided":true}}}}}"#
            ),
            "{ba_strict_json}"
        );

        let damaged_ba = parse_recovered_default("mi klama ba toi");
        assert!(!damaged_ba.errors.is_empty());
        let damaged_ba_brackets = crate::pretty_recovered_syntax_brackets_with_options(
            &damaged_ba,
            "mi klama ba toi",
            elided_bracket_opts,
        )
        .expect("damaged brackets");
        assert_eq!(damaged_ba_brackets, "(mi [kláma {(ba ‼toi‼) ku} vaŭ])");
        verify_recovered_json_and_tree_elided_leaves(
            &damaged_ba,
            "mi klama ba toi",
            elided_json_opts,
        )
        .expect("damaged bare tag ku parity");

        let (explicit, _) = parse_strict_and_recovered_default("mi klama ba ku");
        let explicit_json =
            crate::compact_generated_model_json_string_with_options(&explicit, elided_json_opts)
                .expect("explicit ku JSON");
        assert_eq!(explicit_json.matches(r#""phonemes":"ku""#).count(), 1);
        assert!(
            explicit_json.contains(r#""phonemes":"ku","span":[12,14]"#),
            "{explicit_json}"
        );
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn one_field_products_preserve_elided_terminators() {
    on_large_stack(|| {
        let elided_json_opts = JsonRenderOptions {
            indent: Indentation::compact(),
            show_elided: true,
            ..JsonRenderOptions::default()
        };
        let plain_json_opts = JsonRenderOptions {
            indent: Indentation::compact(),
            show_elided: false,
            ..JsonRenderOptions::default()
        };
        // TaggedElidedSumti owns its terminator. The other cases cover
        // one-field products whose payload or chain links own a terminator.
        let cases: &[(&str, &str, &str)] = &[
            ("mi klama ba", "TaggedElidedSumti", "ku"),
            ("mi klama fa", "TaggedElidedSumti", "ku"),
            ("klama pu", "TaggedElidedSumti", "ku"),
            ("mi cu naku naku klama", "ExpPrefixedSimpleBridiTail", "vaŭ"),
            ("li pa", "NumberMekso", "boĭ"),
            ("mi broda xi pe'o su'i pa re", "ExpNumberMex", "boĭ"),
            ("be lo mlatu", "LinkedSumtiFragment", "be'o"),
            (
                "mi klama soi do cadzu je .i ti tavla",
                "ExpSoiAdverbialTerm",
                "se'u",
            ),
            (
                "mi klama gi'e bajra",
                "BridiTailWithPossibleTailTerms",
                "vaŭ",
            ),
        ];

        for &(source, expected_ctor, expected_elided) in cases {
            let (strict, recovered) = parse_strict_and_recovered_default(source);
            let plain_json =
                compact_recovered_syntax_json_string_with_options(&recovered, plain_json_opts)
                    .expect("plain json");
            let elided_json =
                compact_recovered_syntax_json_string_with_options(&recovered, elided_json_opts)
                    .expect("elided json");
            for json in [&plain_json, &elided_json] {
                assert!(
                    json.contains(&format!(r#""{expected_ctor}""#)),
                    "expected constructor `{expected_ctor}` in `{source}` JSON: {json}"
                );
            }
            assert!(
                elided_json.contains(&format!(r#""phonemes":"{expected_elided}""#)),
                "expected elided `{expected_elided}` in `{source}` JSON: {elided_json}"
            );
            let strict_removed =
                verify_strict_plain_and_show_elided_json_shapes(&strict, plain_json_opts)
                    .unwrap_or_else(|e| panic!("strict JSON shapes differ for `{source}`: {e}"));
            let recovered_removed =
                verify_recovered_plain_and_show_elided_json_shapes(&recovered, plain_json_opts)
                    .unwrap_or_else(|e| panic!("recovered JSON shapes differ for `{source}`: {e}"));
            assert!(strict_removed > 0, "`{source}` shows an elided terminator");
            assert_eq!(strict_removed, recovered_removed, "`{source}`");
            for opts in [plain_json_opts, elided_json_opts] {
                verify_strict_json_and_tree_elided_leaves(&strict, source, opts)
                    .unwrap_or_else(|e| panic!("strict elided parity failed for `{source}`: {e}"));
                verify_recovered_json_and_tree_elided_leaves(&recovered, source, opts)
                    .unwrap_or_else(|e| {
                        panic!("recovered elided parity failed for `{source}`: {e}")
                    });
                verify_strict_and_recovered_json_parity(&strict, &recovered, opts).unwrap_or_else(
                    |e| panic!("strict/recovered parity failed for `{source}`: {e}"),
                );
                verify_strict_tree_grammar_order(
                    &strict,
                    source,
                    TreeRenderOptions {
                        show_spans: true,
                        show_elided: opts.show_elided,
                        ..TreeRenderOptions::default()
                    },
                )
                .unwrap_or_else(|e| panic!("tree oracle failed for `{source}`: {e}"));
            }
        }
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn bare_tag_newtype_elision_keeps_recovery_order() {
    on_large_stack(|| {
        let elided_json_opts = JsonRenderOptions {
            indent: Indentation::compact(),
            show_elided: true,
            ..JsonRenderOptions::default()
        };
        let ba_recovered = parse_recovered_default("mi klama ba");
        // A prefix error precedes the absent field. A trailing error follows it.
        let ba_toi_words = segment_words_with_modifiers("mi klama ba toi").expect("ba toi");
        let toi_tok = Token::bare(ba_toi_words[3].clone());
        let toi_span = match ba_toi_words[3].as_data() {
            data!(WordLike::PlainWord(w)) => (*w.span()).clone(),
            _ => panic!("expected plain word toi"),
        };
        let err_json = serde_json::json!({
            "Error": {
                "kind": "skipped-tokens",
                "error_index": 0,
                "tokens": [toi_tok],
            }
        });
        let diag = SyntaxError::Parse {
            kind: SyntaxErrorKind::UnexpectedCmavo,
            byte_start: toi_span.byte_start,
            byte_end: toi_span.byte_end,
            reason: "synthetic skipped toi".to_owned(),
            expected: vec!["ku".to_owned()],
            expectations: Vec::new(),
            contexts: Vec::new(),
        };

        let mut raw_prefixed =
            serde_json::to_value(ba_recovered.parse_tree.as_ref()).expect("serialize ba tree");
        let mut did_replace_prefixed = false;
        replace_null_tagged_elided_sumti_in_raw_json(
            &mut raw_prefixed,
            &serde_json::json!({
                "prefix": [err_json],
                "value": null,
            }),
            &mut did_replace_prefixed,
        );
        assert!(did_replace_prefixed);
        let tree_prefixed: recovered::TextSyntax =
            serde_json::from_value(raw_prefixed).expect("deserialize prefixed TaggedElidedSumti");
        let rec_prefixed = new!(RecoveredSyntaxParse {
            parse_tree: Box::new(tree_prefixed),
            errors: vec![diag.clone()],
            warnings: Vec::new(),
        });

        let mut raw_trailing =
            serde_json::to_value(ba_recovered.parse_tree.as_ref()).expect("serialize ba tree");
        let mut did_replace_trailing = false;
        replace_null_tagged_elided_sumti_in_raw_json(
            &mut raw_trailing,
            &serde_json::json!({
                "maybe_ku": null,
                "trailing": [err_json],
            }),
            &mut did_replace_trailing,
        );
        assert!(did_replace_trailing);
        let tree_trailing: recovered::TextSyntax =
            serde_json::from_value(raw_trailing).expect("deserialize trailing TaggedElidedSumti");
        let rec_trailing = new!(RecoveredSyntaxParse {
            parse_tree: Box::new(tree_trailing),
            errors: vec![diag],
            warnings: Vec::new(),
        });

        for recovered in [&rec_prefixed, &rec_trailing] {
            verify_direct_recovered_json_order(recovered, elided_json_opts)
                .expect("elided ku and recovery item order");
            verify_recovered_json_and_tree_elided_leaves(
                recovered,
                "mi klama ba toi",
                elided_json_opts,
            )
            .expect("bare tag ku parity");
        }
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn json_oracle_rejects_elided_leaves_under_wrong_keys() {
    on_large_stack(|| {
        let elided_json_opts = JsonRenderOptions {
            indent: Indentation::compact(),
            show_elided: true,
            ..JsonRenderOptions::default()
        };
        let ba_recovered = parse_recovered_default("mi klama ba");
        // A changed key leaves the sequence of tokens and spans intact.
        let (_, li_pa_rec) = parse_strict_and_recovered_default("li pa");
        let li_pa_elided_json =
            compact_recovered_syntax_json_string_with_options(&li_pa_rec, elided_json_opts)
                .expect("li pa elided json");
        let wrong_boi_key_json = li_pa_elided_json.replacen(r#""boi":"#, r#""wrong_boi":"#, 1);
        assert_ne!(wrong_boi_key_json, li_pa_elided_json);
        let err_wrong_boi =
            verify_direct_recovered_json_string(&li_pa_rec, &wrong_boi_key_json, elided_json_opts)
                .expect_err("elided leaf under wrong field key must fail placement oracle");
        assert!(err_wrong_boi.contains("boi"), "{err_wrong_boi}");

        let ba_elided_rec_json =
            compact_recovered_syntax_json_string_with_options(&ba_recovered, elided_json_opts)
                .expect("mi klama ba elided json");
        let wrong_ku_key_json =
            ba_elided_rec_json.replacen(r#""TaggedElidedSumti":"#, r#""WrongElidedVariant":"#, 1);
        assert_ne!(wrong_ku_key_json, ba_elided_rec_json);
        let err_wrong_ku = verify_direct_recovered_json_string(
            &ba_recovered,
            &wrong_ku_key_json,
            elided_json_opts,
        )
        .expect_err("elided ku under wrong variant key must fail placement oracle");
        assert!(err_wrong_ku.contains("TaggedElidedSumti"), "{err_wrong_ku}");
    });
}
