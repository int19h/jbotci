#![recursion_limit = "1024"]

use std::path::Path;

use bityzba::{new, requires};
use jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id;
use jbotci_output::{TreeRenderOptions, fixture_test_support::fixture_syntax_renderings};
use jbotci_source::SourceId;
use jbotci_syntax::{
    ParseOptions, RecoveredSyntaxParse, generated_model, parse_syntax_tree_with_source_and_options,
};
use xtask_common::fixtures::{fixture_morphology_options, fixture_paths, load_fixture_path};

#[test]
#[ignore = "release corpus gate, run explicitly in CI"]
#[requires(true)]
#[ensures(true)]
fn strict_and_recovered_renderers_agree_on_valid_fixtures() {
    run_on_normal_stack(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
        let paths = fixture_paths(root).expect("fixture paths");
        let mut compared = 0;
        let mut tree_mismatches = 0;
        let mut json_mismatches = 0;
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
            // The recovery parser uses this conversion for strictly valid input.
            let recovered = new!(RecoveredSyntaxParse {
                parse_tree: Box::new(generated_model::recovered::TextSyntax::from_valid(
                    parsed.parse_tree.as_ref().clone(),
                )),
                errors: Vec::new(),
                warnings: parsed.warnings.clone(),
            });
            compared += 1;
            for show_elided in [false, true] {
                let options = TreeRenderOptions {
                    show_spans: true,
                    show_elided,
                    ..TreeRenderOptions::default()
                };
                let renderings =
                    fixture_syntax_renderings(&parsed.parse_tree, &recovered, source, options)
                        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                tree_mismatches += usize::from(report_mismatch(
                    if show_elided {
                        "tree with elision"
                    } else {
                        "tree"
                    },
                    &path,
                    &renderings.strict_tree,
                    &renderings.recovered_tree,
                ));
                json_mismatches += usize::from(report_mismatch(
                    if show_elided {
                        "JSON with elision"
                    } else {
                        "JSON"
                    },
                    &path,
                    &renderings.strict_json,
                    &renderings.recovered_json,
                ));
            }
        }
        println!(
            "{compared} valid fixtures (with and without elided terminators), \
             {tree_mismatches} tree mismatches, {json_mismatches} JSON mismatches, \
             {morphology_failures} morphology failures, \
             {syntax_failures} syntax failures",
        );
        assert!(compared > 0, "expected a valid fixture");
        assert_eq!((tree_mismatches, json_mismatches), (0, 0));
    });
}

#[requires(true)]
#[ensures(ret == (strict != recovered))]
fn report_mismatch(format: &str, path: &Path, strict: &str, recovered: &str) -> bool {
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
                "{format}\t{}\tline {line}\tstrict={strict_line:?}\trecovered={recovered_line:?}",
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
