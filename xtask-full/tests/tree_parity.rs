#![recursion_limit = "1024"]

use std::path::Path;

use bityzba::{invariant, requires};
use jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id;
use jbotci_output::{
    TreeRenderOptions,
    fixture_test_support::{TreeRenderPair, fixture_tree_renderings},
};
use jbotci_source::SourceId;
use jbotci_syntax::{ParseOptions, parse_syntax_tree_with_source_and_options};
use xtask_common::fixtures::{fixture_morphology_options, fixture_paths, load_fixture_path};

#[test]
#[ignore = "compares both renderers across the full fixture corpus"]
#[requires(true)]
#[ensures(true)]
fn strict_and_recovered_tree_renderers_agree_on_valid_fixtures() {
    let counts = compare_fixture_trees();
    assert!(counts.all_compared > 0, "expected a valid fixture");
    assert_eq!(counts.all_mismatches, 0);
}

#[test]
#[ignore = "compares leading I markers across the full fixture corpus"]
#[requires(true)]
#[ensures(true)]
fn strict_and_recovered_leading_i_renderers_agree_on_valid_fixtures() {
    let counts = compare_fixture_trees();
    assert!(
        counts.leading_i_compared > 0,
        "expected a valid leading I fixture"
    );
    assert_eq!(counts.leading_i_mismatches, 0);
}

#[invariant(all_mismatches <= all_compared
    && leading_i_mismatches <= leading_i_compared
    && *leading_i_deferred <= leading_i_compared - leading_i_mismatches
    && leading_i_compared <= all_compared)]
#[derive(Default)]
struct FixtureTreeParityCounts {
    all_compared: usize,
    all_mismatches: usize,
    leading_i_compared: usize,
    leading_i_mismatches: usize,
    leading_i_deferred: usize,
}

#[requires(true)]
#[ensures(true)]
fn compare_fixture_trees() -> FixtureTreeParityCounts {
    run_on_normal_stack(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
        let paths = fixture_paths(root).expect("fixture paths");
        let options = TreeRenderOptions {
            show_spans: true,
            ..TreeRenderOptions::default()
        };
        let mut counts = FixtureTreeParityCounts::default().into_data();
        let mut morphology_failures = 0;
        let mut syntax_failures = 0;
        for path in paths {
            let fixture = load_fixture_path(&path).expect("fixture");
            let test_case = &fixture.test_case;
            let source = &test_case.lojban;
            let dialect = test_case.dialect_definition().expect("fixture dialect");
            let morphology = fixture_morphology_options(&test_case.id, &dialect)
                .expect("fixture morphology options");
            let syntax = ParseOptions::default().with_dialect_definition(&dialect);
            let Ok(words) = segment_words_with_modifiers_with_options_and_source_id(
                source,
                &morphology,
                Some(SourceId("<fixture>".to_owned())),
            ) else {
                morphology_failures += 1;
                continue;
            };
            let Ok(parsed) = parse_syntax_tree_with_source_and_options(&words, source, &syntax)
            else {
                syntax_failures += 1;
                continue;
            };
            let renderings =
                fixture_tree_renderings(parsed, source, options).expect("fixture tree renderings");
            counts.all_compared += 1;
            if tree_render_differs(test_case.id.as_str(), &path, &renderings.full, "full") {
                counts.all_mismatches += 1;
            }

            if let Some(markers) = &renderings.leading_i {
                counts.leading_i_compared += 1;
                if tree_render_differs(test_case.id.as_str(), &path, markers, "leading-i") {
                    if renderings.empty_description_order_only {
                        counts.leading_i_deferred += 1;
                        eprintln!("Deferred to #1219: {}", test_case.id);
                    } else {
                        counts.leading_i_mismatches += 1;
                    }
                }
            }
        }
        println!(
            "Full tree: {} valid fixtures, {} mismatches, \
             {morphology_failures} morphology failures, {syntax_failures} syntax failures",
            counts.all_compared, counts.all_mismatches,
        );
        println!(
            "Leading I: {} valid fixtures, {} mismatches, {} deferred to #1219",
            counts.leading_i_compared, counts.leading_i_mismatches, counts.leading_i_deferred,
        );
        FixtureTreeParityCounts::from_data(counts)
    })
}

#[requires(true)]
#[ensures(true)]
fn tree_render_differs(
    id: &str,
    path: &std::path::Path,
    renderings: &TreeRenderPair,
    scope: &str,
) -> bool {
    let strict = &renderings.strict;
    let recovered = &renderings.recovered;
    if strict == recovered {
        return false;
    }
    let mut strict_lines = strict.split('\n');
    let mut recovered_lines = recovered.split('\n');
    for line in 1.. {
        let strict_line = strict_lines.next();
        let recovered_line = recovered_lines.next();
        if strict_line != recovered_line {
            eprintln!(
                "{scope}\t{id}\t{}\tline {line}\tstrict={strict_line:?}\trecovered={recovered_line:?}",
                path.display(),
            );
            break;
        }
    }
    true
}

#[requires(true)]
#[ensures(true)]
fn run_on_normal_stack<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("fixture-tree-parity".to_owned())
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, f)
            .expect("spawn fixture parity thread")
            .join()
            .expect("fixture parity thread panicked")
    })
}
