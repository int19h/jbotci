use std::time::Instant;

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};
use jbotci_morphology::{
    MorphologyOptions, segment_words_with_modifiers,
    segment_words_with_modifiers_with_options_and_source_id,
};
use jbotci_syntax::{
    ParseOptions, WithIndicatorsData, parse_syntax_tree_generated_model_with_source_and_options,
    parse_syntax_tree_recovered_with_source_and_options,
};
use jbotci_tree::TreeVisitor;
use serde::Deserialize;

use crate::budget::ByteLimit;
use crate::json_document::JsonDocument;
use crate::{JsonRenderOptions, compact_generated_model_json_string_with_limits};

const DEEP_STACK: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy)]
enum DeepFamily {
    K,
    L,
    I,
}

#[invariant(true)]
#[derive(Debug, Default)]
struct SyntaxShapeCounts {
    quotes: usize,
    emphasized_with_extra_bahe: usize,
    indicators: usize,
}

impl<'tree> TreeVisitor<'tree> for SyntaxShapeCounts {
    type Node = jbotci_syntax::generated_model::NodeRef<'tree>;
    type Atom = jbotci_syntax::generated_model::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        if node.constructor_name() == "TextQuoteSyntax" {
            self.quotes += 1;
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let jbotci_syntax::generated_model::AtomRef::Token(token) = atom;
        let mut current = token.as_indicators();
        loop {
            match current.as_data() {
                WithIndicatorsData::Plain(_) => break,
                WithIndicatorsData::Emphasized { extra_bahe, .. } => {
                    self.emphasized_with_extra_bahe += usize::from(!extra_bahe.is_empty());
                    break;
                }
                WithIndicatorsData::WithIndicator { base, .. } => {
                    self.indicators += 1;
                    current = base;
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn deep_text(family: DeepFamily, copies: usize) -> String {
    match family {
        DeepFamily::K => format!("{}broda", "ke ".repeat(copies)),
        DeepFamily::L => format!("mi klama {}ku", "lo nu mi klama ".repeat(copies)),
        DeepFamily::I => format!("a{}", " ui".repeat(copies)),
    }
}

#[test]
#[cfg_attr(
    feature = "expensive_contracts",
    ignore = "parsing a 4x-cap input with expensive contracts is recovery-scaling work owned by #1086"
)]
#[requires(true)]
#[ensures(true)]
fn nested_syntax_words_stay_on_two_mib_stack() {
    for (text, quotes, bu, zei, emphasized, indicators, expected_size) in [
        (
            format!("{}mi{}", "lu ".repeat(215), " bu".repeat(1117)),
            215,
            1117,
            0,
            0,
            0,
            Some(162_545),
        ),
        (format!("mi{}", " bu".repeat(5328)), 0, 5328, 0, 0, 0, None),
        (
            format!(
                "{}ba'e ba'e mi{}{} ui nai",
                "lu ".repeat(80),
                " zei do".repeat(240),
                " bu".repeat(500)
            ),
            80,
            500,
            240,
            1,
            1,
            None,
        ),
    ] {
        std::thread::Builder::new()
            .name("nested-syntax-word-parent".to_owned())
            .stack_size(DEEP_STACK)
            .spawn(move || {
                let words = segment_words_with_modifiers(&text).expect("nested syntax morphology");
                let tree = parse_syntax_tree_generated_model_with_source_and_options(
                    &words,
                    &text,
                    &ParseOptions::default(),
                )
                .expect("nested strict syntax");
                let recovered = parse_syntax_tree_recovered_with_source_and_options(
                    &words,
                    &text,
                    &ParseOptions::default(),
                )
                .expect("nested recovered syntax");
                let mut counts = SyntaxShapeCounts::default();
                jbotci_syntax::generated_model::TreeNode::visit_in_order(&tree, &mut counts);
                assert_eq!(counts.quotes, quotes);
                assert_eq!(counts.emphasized_with_extra_bahe, emphasized);
                assert_eq!(counts.indicators, indicators);

                let unlimited = ByteLimit::new(usize::MAX).unwrap();
                let expected = [false, true].map(|show_elided| {
                    let options = JsonRenderOptions {
                        indent: crate::Indentation::compact(),
                        show_elided,
                        ..JsonRenderOptions::default()
                    };
                    let strict = crate::render_generated_json_document(
                        JsonDocument::from_serde(&tree).expect("strict Serde reference"),
                        options,
                        unlimited,
                    )
                    .expect("strict reference rendering");
                    let recovered = crate::render_generated_json_document(
                        JsonDocument::from_serde(recovered.parse_tree.as_ref())
                            .expect("recovered Serde reference"),
                        options,
                        unlimited,
                    )
                    .expect("recovered reference rendering");
                    [strict, recovered]
                });
                // The expensive Serde oracle shares this thread and needs more stack than the product path.
                let render_stack = if cfg!(feature = "expensive_contracts") {
                    DEEP_STACK
                } else {
                    2 * 1024 * 1024
                };
                let actual = std::thread::scope(|scope| {
                    std::thread::Builder::new()
                        .name("nested-syntax-word-render".to_owned())
                        .stack_size(render_stack)
                        .spawn_scoped(scope, || {
                            [false, true].map(|show_elided| {
                                let options = JsonRenderOptions {
                                    indent: crate::Indentation::compact(),
                                    show_elided,
                                    ..JsonRenderOptions::default()
                                };
                                let strict = compact_generated_model_json_string_with_limits(
                                    &tree, options, unlimited, unlimited,
                                )
                                .expect("nested strict JSON");
                                let recovered =
                                    crate::compact_recovered_syntax_json_string_with_limits(
                                        &recovered, options, unlimited, unlimited,
                                    )
                                    .expect("nested recovered JSON");
                                [strict, recovered]
                            })
                        })
                        .expect("spawn scoped nested syntax renderer")
                        .join()
                        .unwrap_or_else(|payload| std::panic::resume_unwind(payload))
                });
                assert_eq!(actual, expected);
                let strict = &actual[0][0];
                assert_eq!(strict.matches("\"LerfuWord\"").count(), bu);
                assert_eq!(strict.matches("\"ZeiCompound\"").count(), zei);
                if let Some(expected_size) = expected_size {
                    assert_eq!(strict.len(), expected_size);
                }
            })
            .expect("spawn nested syntax parent")
            .join()
            .unwrap_or_else(|payload| std::panic::resume_unwind(payload));
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn emphasized_mixed_clean_word_stays_on_two_mib_stack() {
    let text = format!("ba'e ba'e mi{}{}", " zei do".repeat(240), " bu".repeat(500));
    std::thread::Builder::new()
        .name("emphasized-mixed-clean-parent".to_owned())
        .stack_size(DEEP_STACK)
        .spawn(move || {
            let words = segment_words_with_modifiers(&text).expect("mixed clean morphology");
            assert_eq!(words.len(), 3);
            let unlimited = ByteLimit::new(usize::MAX).unwrap();
            let options = JsonRenderOptions {
                indent: crate::Indentation::compact(),
                ..JsonRenderOptions::default()
            };
            let mut document = JsonDocument::from_serde(&words)
                .expect("mixed clean Serde reference")
                .compact(false);
            crate::json_elision::render_phoneme_fields(&mut document, options.phonemes);
            let expected =
                crate::json_writer::render_document(&document, 0, options, true, unlimited)
                    .expect("mixed clean reference rendering");
            // The expensive Serde oracle shares this thread and needs more stack than the product path.
            let render_stack = if cfg!(feature = "expensive_contracts") {
                DEEP_STACK
            } else {
                2 * 1024 * 1024
            };
            let actual = std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .name("emphasized-mixed-clean-render".to_owned())
                    .stack_size(render_stack)
                    .spawn_scoped(scope, || {
                        crate::compact_morphology_json_string_with_limits(
                            &words, options, unlimited, unlimited,
                        )
                        .expect("mixed clean JSON")
                    })
                    .expect("spawn mixed clean renderer")
                    .join()
                    .unwrap_or_else(|payload| std::panic::resume_unwind(payload))
            });
            assert_eq!(actual, expected);
            assert_eq!(actual.matches("\"ZeiCompound\"").count(), 240);
            assert_eq!(actual.matches("\"LerfuWord\"").count(), 500);
        })
        .expect("spawn emphasized mixed clean parent")
        .join()
        .unwrap_or_else(|payload| std::panic::resume_unwind(payload));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn nested_recovered_morphology_json_stays_on_two_mib_stack() {
    for (text, expected_words, bu, zei, expected_size) in [
        (
            format!("mi{} zoi gy", " bu".repeat(1330)),
            1,
            1330,
            0,
            Some(99_226),
        ),
        (
            format!(
                "ba'e ba'e mi{}{} zoi gy",
                " zei do".repeat(240),
                " bu".repeat(500)
            ),
            3,
            500,
            240,
            None,
        ),
    ] {
        std::thread::Builder::new()
            .name("nested-recovered-morphology-parent".to_owned())
            .stack_size(DEEP_STACK)
            .spawn(move || {
                let recovered = jbotci_morphology::segment_words_with_modifiers_recovered(&text);
                assert_eq!(recovered.words.len(), expected_words);
                assert_eq!(recovered.errors.len(), 1);
                assert_eq!(recovered.error_regions.len(), 1);
                let unlimited = ByteLimit::new(usize::MAX).unwrap();
                let expected = [false, true].map(|show_elided| {
                    let options = JsonRenderOptions {
                        indent: crate::Indentation::compact(),
                        show_elided,
                        ..JsonRenderOptions::default()
                    };
                    crate::recovered::compact_recovered_morphology_json_string_with_serde_for_test(
                        &recovered, &text, options, unlimited, unlimited,
                    )
                    .expect("recovered morphology Serde reference")
                });
                // The expensive Serde oracle shares this thread and needs more stack than the product path.
                let render_stack = if cfg!(feature = "expensive_contracts") {
                    DEEP_STACK
                } else {
                    2 * 1024 * 1024
                };
                let actual = std::thread::scope(|scope| {
                    std::thread::Builder::new()
                        .name("nested-recovered-morphology-render".to_owned())
                        .stack_size(render_stack)
                        .spawn_scoped(scope, || {
                            [false, true].map(|show_elided| {
                                let options = JsonRenderOptions {
                                    indent: crate::Indentation::compact(),
                                    show_elided,
                                    ..JsonRenderOptions::default()
                                };
                                crate::compact_recovered_morphology_json_string_with_limits(
                                    &recovered, &text, options, unlimited, unlimited,
                                )
                                .expect("nested recovered morphology JSON")
                            })
                        })
                        .expect("spawn scoped recovered morphology renderer")
                        .join()
                        .unwrap_or_else(|payload| std::panic::resume_unwind(payload))
                });
                assert_eq!(actual, expected);
                let rendered = &actual[0];
                assert_eq!(rendered.matches("\"LerfuWord\"").count(), bu);
                assert_eq!(rendered.matches("\"ZeiCompound\"").count(), zei);
                if let Some(expected_size) = expected_size {
                    assert_eq!(rendered.len(), expected_size);
                    let mut deserializer = serde_json::Deserializer::from_str(rendered);
                    deserializer.disable_recursion_limit();
                    let value = serde_json::Value::deserialize(serde_stacker::Deserializer::new(
                        &mut deserializer,
                    ))
                    .expect("decoded recovered morphology");
                    let items = value.as_array().expect("morphology sequence");
                    assert_eq!(items.len(), 2);
                    let error = items[1]["Error"].as_object().expect("typed error");
                    assert_eq!(
                        error.keys().map(String::as_str).collect::<Vec<_>>(),
                        ["span", "text", "expected", "error_index", "diagnostic_code"]
                    );
                    assert_eq!(error["span"], serde_json::json!([3993, 3999]));
                    assert_eq!(error["text"], "zoi gy");
                    assert_eq!(
                        error["expected"],
                        serde_json::json!(["closing delimiter `gy`"])
                    );
                    assert_eq!(error["error_index"], 0);
                    assert_eq!(
                        error["diagnostic_code"],
                        "morphology.unterminated-zoi-quote"
                    );
                }
            })
            .expect("spawn recovered morphology parent")
            .join()
            .unwrap_or_else(|payload| std::panic::resume_unwind(payload));
    }
}

#[test]
#[cfg_attr(
    feature = "expensive_contracts",
    ignore = "parsing a 4x-cap input with expensive contracts is recovery-scaling work owned by #1086"
)]
#[requires(true)]
#[ensures(true)]
fn nested_clean_morphology_json_stays_on_two_mib_stack() {
    for (text, constructor, depth) in [
        (format!("mi{}", " bu".repeat(5328)), "LerfuWord", 5328),
        (format!("mi{}", " zei do".repeat(1024)), "ZeiCompound", 1024),
        (
            format!("mi{}", " zei do bu".repeat(512)),
            "ZeiCompound",
            512,
        ),
    ] {
        std::thread::Builder::new()
            .name("nested-clean-morphology-parent".to_owned())
            .stack_size(DEEP_STACK)
            .spawn(move || {
                let words = segment_words_with_modifiers(&text).expect("deep clean morphology");
                let unlimited = ByteLimit::new(usize::MAX).unwrap();
                let expected = [false, true].map(|show_elided| {
                    let options = JsonRenderOptions {
                        indent: crate::Indentation::compact(),
                        show_elided,
                        ..JsonRenderOptions::default()
                    };
                    let mut document = JsonDocument::from_serde(&words)
                        .expect("independent Serde morphology reference")
                        .compact(false);
                    crate::json_elision::render_phoneme_fields(&mut document, options.phonemes);
                    crate::json_writer::render_document(&document, 0, options, true, unlimited)
                        .expect("reference morphology rendering")
                });
                // The expensive Serde oracle shares this thread and needs more stack than the product path.
                let render_stack = if cfg!(feature = "expensive_contracts") {
                    DEEP_STACK
                } else {
                    2 * 1024 * 1024
                };
                let actual = std::thread::scope(|scope| {
                    std::thread::Builder::new()
                        .name("nested-clean-morphology-render".to_owned())
                        .stack_size(render_stack)
                        .spawn_scoped(scope, || {
                            [false, true].map(|show_elided| {
                                let options = JsonRenderOptions {
                                    indent: crate::Indentation::compact(),
                                    show_elided,
                                    ..JsonRenderOptions::default()
                                };
                                let bounded = crate::compact_morphology_json_string_with_limits(
                                    &words, options, unlimited, unlimited,
                                )
                                .expect("bounded nested morphology");
                                let unbounded = crate::compact_morphology_json_string_with_options(
                                    &words, options,
                                )
                                .expect("unbounded nested morphology");
                                assert_eq!(unbounded, bounded);
                                bounded
                            })
                        })
                        .expect("spawn scoped nested morphology renderer")
                        .join()
                        .unwrap_or_else(|payload| std::panic::resume_unwind(payload))
                });
                assert_eq!(actual, expected);
                for rendered in actual {
                    assert_eq!(rendered.matches(constructor).count(), depth);
                }
            })
            .expect("spawn nested clean morphology parent")
            .join()
            .unwrap_or_else(|payload| std::panic::resume_unwind(payload));
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn word_layer_saves_and_pops_match_at_each_depth() {
    for depth in [256, 512, 1024] {
        for family in ["bu", "zei", "alternating"] {
            std::thread::Builder::new()
                .name("word-layer-counts".to_owned())
                .stack_size(DEEP_STACK)
                .spawn(move || {
                    let suffix = match family {
                        "bu" => " bu".repeat(depth),
                        "zei" => " zei do".repeat(depth),
                        "alternating" => (0..depth)
                            .map(|index| if index % 2 == 0 { " bu" } else { " zei do" })
                            .collect(),
                        _ => unreachable!("the test lists three word families"),
                    };
                    let text = format!("mi{suffix}");
                    let words = segment_words_with_modifiers(&text).expect("word-layer morphology");
                    crate::json_builder::reset_word_layer_counts();
                    let unlimited = ByteLimit::new(usize::MAX).unwrap();
                    let document = crate::json_builder::morphology_json_document(&words, unlimited)
                        .expect("word-layer JSON");
                    assert_eq!(crate::json_builder::word_layer_counts(), (depth, depth));
                    drop(document);
                })
                .expect("spawn word-layer counter")
                .join()
                .unwrap_or_else(|payload| std::panic::resume_unwind(payload));
        }
    }
}

#[test]
#[cfg_attr(
    feature = "expensive_contracts",
    ignore = "parsing a 4x-cap input with expensive contracts is recovery-scaling work owned by #1086"
)]
#[requires(true)]
#[ensures(true)]
fn deep_json_rendering_finishes_at_four_times_server_cap() {
    for (family, copies) in [
        (DeepFamily::K, 5324),
        (DeepFamily::L, 1060),
        (DeepFamily::I, 5332),
    ] {
        let documents = std::thread::Builder::new()
            .name("json-deep-build-4x".to_owned())
            .stack_size(DEEP_STACK)
            .spawn(move || {
                let text = deep_text(family, copies);
                assert!(text.len() > 15_000 && text.len() < 16_100);
                let words = segment_words_with_modifiers(&text).expect("deep morphology");
                let unlimited = ByteLimit::new(usize::MAX).unwrap();
                let tree = parse_syntax_tree_generated_model_with_source_and_options(
                    &words,
                    &text,
                    &ParseOptions::default(),
                )
                .expect("deep strict syntax");
                let strict = crate::json_builder::generated_json_document(&tree, unlimited)
                    .expect("deep strict raw document");
                let recovered = crate::json_builder::recovered_json_document(
                    parse_syntax_tree_recovered_with_source_and_options(
                        &words,
                        &text,
                        &ParseOptions::default(),
                    )
                    .expect("deep recovered syntax")
                    .parse_tree
                    .as_ref(),
                    unlimited,
                )
                .expect("deep recovered raw document");
                [strict, recovered]
            })
            .expect("spawn deep document builder")
            .join()
            .unwrap_or_else(|payload| std::panic::resume_unwind(payload));

        std::thread::Builder::new()
            .name("json-deep-render-4x".to_owned())
            .stack_size(160 * 1024)
            .spawn(move || {
                let unlimited = ByteLimit::new(usize::MAX).unwrap();
                for show_elided in [false, true] {
                    let options = JsonRenderOptions {
                        indent: crate::Indentation::compact(),
                        show_elided,
                        ..JsonRenderOptions::default()
                    };
                    for document in &documents {
                        let mut document = document.compact(options.show_elided);
                        if options.show_elided {
                            document =
                                crate::json_elision::insert_elided_terminators(&document, options);
                        }
                        crate::json_elision::render_phoneme_fields(&mut document, options.phonemes);
                        let rendered = crate::json_writer::render_document(
                            &document, 0, options, true, unlimited,
                        )
                        .expect("deep JSON rendering");
                        assert_deep_json_document(&rendered);
                    }
                }
            })
            .expect("spawn deep JSON test")
            .join()
            .unwrap_or_else(|payload| std::panic::resume_unwind(payload));
    }
}

#[requires(!json.is_empty())]
#[ensures(true)]
fn assert_deep_json_document(json: &str) {
    let mut deserializer = serde_json::Deserializer::from_str(json);
    deserializer.disable_recursion_limit();
    let value = serde_json::Value::deserialize(serde_stacker::Deserializer::new(&mut deserializer))
        .expect("deep output is valid JSON");
    let document = JsonDocument::from_value(value);
    assert!(matches!(
        document.node(document.root()),
        crate::json_document::JsonNode::Object(_)
    ));
}

#[test]
#[cfg_attr(
    feature = "expensive_contracts",
    ignore = "parsing a 4x-cap input with expensive contracts is recovery-scaling work owned by #1086"
)]
#[requires(true)]
#[ensures(true)]
fn visitor_json_pipeline_handles_cap_inputs_on_two_mib_stack() {
    for (text, strict_expected) in [
        (deep_text(DeepFamily::K, 1331), true),
        (deep_text(DeepFamily::L, 265), true),
        (deep_text(DeepFamily::I, 1333), true),
        (format!("ku{}", " ui".repeat(1333)), false),
        (format!("ku{}", " ui".repeat(5332)), false),
    ] {
        let (strict, recovered) = std::thread::Builder::new()
            .name("json-cap-parse".to_owned())
            .stack_size(DEEP_STACK)
            .spawn(move || {
                let words = segment_words_with_modifiers(&text).expect("cap morphology");
                let strict = parse_syntax_tree_generated_model_with_source_and_options(
                    &words,
                    &text,
                    &ParseOptions::default(),
                );
                if strict_expected {
                    strict.as_ref().expect("strict cap syntax");
                }
                let strict = strict.ok();
                let recovered = parse_syntax_tree_recovered_with_source_and_options(
                    &words,
                    &text,
                    &ParseOptions::default(),
                )
                .expect("recovered cap syntax");
                (strict, recovered)
            })
            .expect("spawn cap parser")
            .join()
            .unwrap_or_else(|payload| std::panic::resume_unwind(payload));

        // The expensive Serde oracle shares this thread and needs more stack than the product path.
        let render_stack = if cfg!(feature = "expensive_contracts") {
            DEEP_STACK
        } else {
            2 * 1024 * 1024
        };
        let trees = std::thread::Builder::new()
            .name("json-cap-render".to_owned())
            .stack_size(render_stack)
            .spawn(move || {
                let unlimited = ByteLimit::new(usize::MAX).unwrap();
                for show_elided in [false, true] {
                    let options = JsonRenderOptions {
                        indent: crate::Indentation::compact(),
                        show_elided,
                        ..JsonRenderOptions::default()
                    };
                    if let Some(tree) = &strict {
                        let document =
                            crate::json_builder::generated_json_document(tree, unlimited)
                                .expect("strict cap raw document");
                        crate::render_generated_json_document(document, options, unlimited)
                            .expect("strict cap JSON");
                    }
                    let document = crate::json_builder::recovered_json_document(
                        recovered.parse_tree.as_ref(),
                        unlimited,
                    )
                    .expect("recovered cap raw document");
                    crate::render_generated_json_document(document, options, unlimited)
                        .expect("recovered cap JSON");
                }
                (strict, recovered)
            })
            .expect("spawn 2 MiB JSON renderer")
            .join()
            .unwrap_or_else(|payload| std::panic::resume_unwind(payload));

        std::thread::Builder::new()
            .name("json-cap-drop".to_owned())
            .stack_size(DEEP_STACK)
            .spawn(move || drop(trees))
            .expect("spawn cap tree drop")
            .join()
            .unwrap_or_else(|payload| std::panic::resume_unwind(payload));
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn visitor_raw_documents_match_serde_on_recovery_and_nested_inputs() {
    // Bind the replacement quote source once. The shape check below and the
    // deep comparisons in the loop must read the same source.
    let replacement_quote_source = "lo'ai y bu le'ai";
    let mut sources = [
        "mi klama",
        "zi ku'o zi",
        "zi ku'o zi mi klama",
        "li pa sei broda se'u boi lo'o",
        "ke broda toi",
        "mi klama ku'o ui ui",
        "ku ui ui ui",
        replacement_quote_source,
    ]
    .into_iter()
    .map(str::to_owned)
    .collect::<Vec<_>>();
    sources.extend([
        deep_text(DeepFamily::K, 16),
        deep_text(DeepFamily::L, 4),
        deep_text(DeepFamily::I, 64),
        format!("ku{}", " ui".repeat(64)),
    ]);
    // The replacement quote holds one run. The run holds one letter word, and
    // the base of the letter word is the hesitation word. Assert this shape
    // before the deep comparisons below.
    let quote_words = segment_words_with_modifiers(replacement_quote_source)
        .expect("replacement quote morphology");
    assert_eq!(quote_words.len(), 1);
    let jbotci_morphology::WordLikeData::ReplacementQuote { runs, .. } = quote_words[0].as_data()
    else {
        panic!("lo'ai y bu le'ai must parse as one replacement quote");
    };
    assert_eq!(runs.len(), 1, "the replacement quote has one run");
    assert_eq!(runs[0].words.len(), 1, "the run holds one quoted word");
    let jbotci_morphology::WordLikeData::LerfuWord { base, bu } = runs[0].words[0].word.as_data()
    else {
        panic!("the quoted word must be a letter word");
    };
    assert!(
        bu.is_cmavo(jbotci_morphology::Cmavo::Bu),
        "the letter word ends with bu"
    );
    assert_eq!(
        base.bare_word()
            .map(|word| word.phonemes().as_str().to_owned()),
        Some("y".to_owned()),
        "the base of the letter word is the hesitation word"
    );
    let unlimited = ByteLimit::new(usize::MAX).unwrap();
    for text in sources {
        let words = segment_words_with_modifiers(&text).expect("raw differential morphology");
        let morphology = crate::json_builder::morphology_json_document(&words, unlimited)
            .expect("morphology raw document");
        morphology.assert_json_equal(
            &JsonDocument::from_serde(&words).expect("Serde morphology reference"),
        );
        if let Ok(tree) = parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            &text,
            &ParseOptions::default(),
        ) {
            let actual = crate::json_builder::generated_json_document(&tree, unlimited)
                .expect("strict raw document");
            actual.assert_json_equal(
                &JsonDocument::from_serde(&tree).expect("Serde strict reference"),
            );
        }
        let recovered = parse_syntax_tree_recovered_with_source_and_options(
            &words,
            &text,
            &ParseOptions::default(),
        )
        .expect("raw differential recovered syntax");
        let actual =
            crate::json_builder::recovered_json_document(recovered.parse_tree.as_ref(), unlimited)
                .expect("recovered raw document");
        actual.assert_json_equal(
            &JsonDocument::from_serde(recovered.parse_tree.as_ref())
                .expect("Serde recovered reference"),
        );
    }

    let dialect = jbotci_dialect::parse_dialect_definition("((ko'oi -> lo ba'e mlatu ku))")
        .expect("dialect definition");
    let options = MorphologyOptions::default().with_dialect_definition(&dialect);
    let source = "mi viska ko'oi";
    let words = segment_words_with_modifiers_with_options_and_source_id(source, &options, None)
        .expect("dialect morphology");
    let tree = parse_syntax_tree_generated_model_with_source_and_options(
        &words,
        source,
        &ParseOptions::default(),
    )
    .expect("dialect syntax");
    let actual = crate::json_builder::generated_json_document(&tree, unlimited)
        .expect("dialect raw document");
    actual.assert_json_equal(&JsonDocument::from_serde(&tree).expect("dialect Serde reference"));
    let recovered = parse_syntax_tree_recovered_with_source_and_options(
        &words,
        source,
        &ParseOptions::default(),
    )
    .expect("recovered dialect syntax");
    let actual =
        crate::json_builder::recovered_json_document(recovered.parse_tree.as_ref(), unlimited)
            .expect("recovered dialect raw document");
    actual.assert_json_equal(
        &JsonDocument::from_serde(recovered.parse_tree.as_ref())
            .expect("recovered dialect Serde reference"),
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn raw_projection_limit_matches_compact_serde_bytes() {
    for (family, copies) in [(DeepFamily::K, 8), (DeepFamily::I, 32)] {
        let text = deep_text(family, copies);
        let words = segment_words_with_modifiers(&text).expect("budget morphology");
        let tree = parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            &text,
            &ParseOptions::default(),
        )
        .expect("budget syntax");
        let unlimited = ByteLimit::new(usize::MAX).unwrap();
        let raw_bytes = crate::budget::bounded_json(&tree, unlimited)
            .expect("unbounded raw JSON")
            .len();
        let exact = ByteLimit::new(raw_bytes).unwrap();
        compact_generated_model_json_string_with_limits(
            &tree,
            JsonRenderOptions::default(),
            unlimited,
            exact,
        )
        .expect("the compact raw projection fits its exact byte count");
        let short = ByteLimit::new(raw_bytes - 1).unwrap();
        assert!(matches!(
            compact_generated_model_json_string_with_limits(
                &tree,
                JsonRenderOptions::default(),
                unlimited,
                short,
            ),
            Err(crate::OutputError::Limit { limit }) if limit == short
        ));
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn json_growth_measurement_reports_time_and_output_size() {
    let unlimited = ByteLimit::new(usize::MAX).unwrap();
    for (copies, expected_bytes, expected_opens) in
        [(8, 2312, 151), (16, 4104, 271), (32, 7689, 511)]
    {
        let text = deep_text(DeepFamily::K, copies);
        let words = segment_words_with_modifiers(&text).expect("growth morphology");
        let tree = parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            &text,
            &ParseOptions::default(),
        )
        .expect("growth syntax");
        let started = Instant::now();
        let rendered = compact_generated_model_json_string_with_limits(
            &tree,
            JsonRenderOptions {
                indent: crate::Indentation::compact(),
                ..JsonRenderOptions::default()
            },
            unlimited,
            unlimited,
        )
        .expect("growth JSON");
        let elapsed = started.elapsed();
        assert_eq!(rendered.len() + 1, expected_bytes);
        assert_eq!(container_opens(&rendered), expected_opens);
        eprintln!(
            "JSON growth: ke={copies} time={}us output_bytes={} container_opens={expected_opens}",
            elapsed.as_micros(),
            rendered.len() + 1,
        );
    }

    let text = deep_text(DeepFamily::K, 8);
    let words = segment_words_with_modifiers(&text).expect("elided growth morphology");
    let tree = parse_syntax_tree_generated_model_with_source_and_options(
        &words,
        &text,
        &ParseOptions::default(),
    )
    .expect("elided growth syntax");
    let rendered = compact_generated_model_json_string_with_limits(
        &tree,
        JsonRenderOptions {
            indent: crate::Indentation::compact(),
            show_elided: true,
            ..JsonRenderOptions::default()
        },
        unlimited,
        unlimited,
    )
    .expect("elided growth JSON");
    assert_eq!(container_opens(&rendered), 196);
}

#[requires(true)]
#[ensures(true)]
fn container_opens(json: &str) -> usize {
    let mut quoted = false;
    let mut escaped = false;
    json.bytes()
        .filter(|byte| {
            if escaped {
                escaped = false;
                return false;
            }
            if *byte == b'\\' && quoted {
                escaped = true;
                return false;
            }
            if *byte == b'"' {
                quoted = !quoted;
                return false;
            }
            !quoted && matches!(*byte, b'{' | b'[')
        })
        .count()
}
