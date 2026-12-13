use std::time::Instant;

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use jbotci_morphology::segment_words_with_modifiers;
use jbotci_syntax::{
    ParseOptions, parse_syntax_tree_generated_model_with_source_and_options,
    parse_syntax_tree_recovered_with_source_and_options,
};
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
                let strict = JsonDocument::from_bounded_serde(&tree, unlimited)
                    .expect("deep strict raw document");
                let recovered = JsonDocument::from_bounded_serde(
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
