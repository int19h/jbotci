//! Corpus check: on damaged fixtures, the blocks leaf order must match the
//! grammar order shown by the recovered tree output.
//!
//! The expected order comes from the recovered tree renderer, which keeps
//! elided items at their grammar index and only sorts source-backed runs
//! between them. This check never uses the blocks layout's own ordering to
//! decide the expected order: blocks leaves are read in column order, the
//! order the layout assigns them, and compared against the tree sequence.

#![recursion_limit = "1024"]

use std::path::Path;

use bityzba::{ensures, invariant, requires};
use jbotci_gentufa::{
    GentufaBlockOptions, GentufaBlockRole, recovered_generated_model_blocks_layout,
};
use jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id;
use jbotci_output::{
    TreeRenderOptions, budget::ByteLimit, pretty_recovered_syntax_tree_with_limit,
};
use jbotci_source::SourceId;
use jbotci_syntax::{ParseOptions, parse_syntax_tree_recovered_with_source_and_options};
use xtask_common::fixtures::{fixture_morphology_options, fixture_paths, load_fixture_path};

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(char_start.is_none() == char_end.is_none() && char_start.unwrap_or(0) <= char_end.unwrap_or(0))]
struct LeafKey {
    kind: LeafKind,
    char_start: Option<usize>,
    char_end: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
enum LeafKind {
    Normal,
    Elided,
    Error,
}

#[test]
#[ignore = "release corpus gate, run explicitly"]
#[requires(true)]
#[ensures(true)]
fn blocks_leaf_order_matches_tree_grammar_order_on_damaged_fixtures() {
    run_on_normal_stack(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
        let paths = fixture_paths(root).expect("fixture paths");
        let mut damaged = 0usize;
        let mut with_elided = 0usize;
        let mut mismatches = 0usize;
        for path in &paths {
            let fixture = load_fixture_path(path).expect("fixture");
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
                continue;
            };
            if jbotci_syntax::parse_syntax_tree_with_source_and_options(&words, source, &syntax)
                .is_ok()
            {
                continue;
            }
            damaged += 1;
            let recovered =
                parse_syntax_tree_recovered_with_source_and_options(&words, source, &syntax)
                    .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            if recovered.errors.is_empty() {
                continue;
            }
            let options = TreeRenderOptions {
                show_spans: true,
                show_elided: true,
                ..TreeRenderOptions::default()
            };
            let tree = pretty_recovered_syntax_tree_with_limit(
                &recovered,
                source,
                options,
                ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
            )
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            let expected = tree_leaf_keys(&tree);
            if !expected.iter().any(|leaf| leaf.kind == LeafKind::Elided) {
                continue;
            }
            with_elided += 1;
            let layout = recovered_generated_model_blocks_layout(
                recovered.parse_tree.as_ref(),
                source,
                recovered.errors.len(),
                &Vec::<jbotci_gentufa::GentufaBlockAnnotation<()>>::new(),
                &GentufaBlockOptions {
                    show_elided: true,
                    ..GentufaBlockOptions::default()
                },
            );
            let mut blocks: Vec<_> = layout.blocks.iter().filter(|block| block.is_leaf).collect();
            blocks.sort_by_key(|block| (block.col, block.row));
            let actual: Vec<LeafKey> = blocks
                .iter()
                .map(|block| LeafKey {
                    kind: match block.role {
                        GentufaBlockRole::Normal => LeafKind::Normal,
                        GentufaBlockRole::Elided => LeafKind::Elided,
                        GentufaBlockRole::Error => LeafKind::Error,
                    },
                    char_start: block.span.map(|span| span.char_start),
                    char_end: block.span.map(|span| span.char_end),
                })
                .collect();
            if !leaf_sequences_match(&expected, &actual) {
                mismatches += 1;
                eprintln!(
                    "blocks-order\t{}\texpected={expected:?}\tactual={actual:?}",
                    path.display()
                );
            }
        }
        println!(
            "{damaged} damaged fixtures, {with_elided} with elided terminators shown, \
             {mismatches} blocks leaf-order mismatches"
        );
        assert!(with_elided > 0, "expected a damaged fixture with elision");
        assert_eq!(mismatches, 0);
    });
}

/// Two leaf sequences match when they have the same length and each pair has
/// the same kind. An elided leaf also compares its span when the tree gave it
/// one; a source or error leaf must match its span exactly.
#[requires(true)]
#[ensures(true)]
fn leaf_sequences_match(expected: &[LeafKey], actual: &[LeafKey]) -> bool {
    expected.len() == actual.len()
        && expected.iter().zip(actual).all(|(want, got)| {
            want.kind == got.kind
                && match want.kind {
                    LeafKind::Elided => {
                        want.char_start.is_none()
                            || (want.char_start == got.char_start && want.char_end == got.char_end)
                    }
                    LeafKind::Normal | LeafKind::Error => {
                        want.char_start == got.char_start && want.char_end == got.char_end
                    }
                }
        })
}

/// Read the leaf sequence out of a rendered recovered tree. A word leaf with
/// a zero-width span is an elided word; an `Error` leaf is a recovery item.
#[requires(true)]
#[ensures(true)]
fn tree_leaf_keys(tree: &str) -> Vec<LeafKey> {
    let mut leaves = Vec::new();
    for line in tree.lines() {
        let Some(leaf) = tree_line_leaf(line) else {
            continue;
        };
        leaves.push(leaf);
    }
    leaves
}

#[requires(true)]
#[ensures(true)]
fn tree_line_leaf(line: &str) -> Option<LeafKey> {
    let constructors = [
        "Cmavo", "Gismu", "Lujvo", "Fuhivla", "Cmevla", "Verbatim", "Error",
    ];
    let constructor = constructors.iter().find(|name| {
        line.split_whitespace()
            .any(|token| token == **name || token.strip_suffix(':') == Some(name))
    })?;
    let kind_constructor = *constructor;
    let (char_start, char_end) = match line.find("@[") {
        Some(open) => {
            let rest = &line[open + 2..];
            let close = rest.find(')')?;
            let (start, end) = rest[..close].split_once('‥')?;
            (
                Some(start.trim().parse::<usize>().ok()?),
                Some(end.trim().parse::<usize>().ok()?),
            )
        }
        None => {
            // A leaf without a span in the tree can only be an elided word
            // with no preceding source position.
            if !line.contains('"') {
                return None;
            }
            (None, None)
        }
    };
    let kind = if kind_constructor == "Error" {
        LeafKind::Error
    } else if char_start.is_none() || char_start == char_end {
        LeafKind::Elided
    } else {
        LeafKind::Normal
    };
    Some(LeafKey {
        kind,
        char_start,
        char_end,
    })
}

#[requires(true)]
#[ensures(true)]
fn run_on_normal_stack<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("fixture-blocks-order".to_owned())
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, f)
            .expect("spawn blocks order thread")
            .join()
            .expect("blocks order thread panicked")
    })
}
