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

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use jbotci_dialect::{CmavoDialectEntry, CmavoDialectEntryData};
use jbotci_gentufa::{
    GentufaBlockOptions, GentufaBlockRole, recovered_generated_model_blocks_layout,
};
use jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id;
use jbotci_output::{
    TreeRenderOptions, budget::ByteLimit, pretty_recovered_syntax_tree_with_limit,
};
use jbotci_source::SourceId;
use jbotci_syntax::{ParseOptions, parse_syntax_tree_recovered_with_source_and_options};
use jbotci_web_core::{GentufaBlocksProjectionOptions, recovered_gentufa_blocks_projection};
use xtask_common::fixtures::{fixture_morphology_options, fixture_paths, load_fixture_path};

#[invariant(
    char_start.is_none() == char_end.is_none() && char_start.unwrap_or(0) <= char_end.unwrap_or(0),
    "leaf char span endpoints must be paired and ordered"
)]
#[invariant(*kind == LeafKind::Error || !text.is_empty(), "non-error leaves must have text")]
#[derive(Debug, Clone, PartialEq, Eq)]
struct LeafKey {
    kind: LeafKind,
    text: String,
    compound: bool,
    char_start: Option<usize>,
    char_end: Option<usize>,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
        let mut expansion_skipped = 0usize;
        let mut with_elided = 0usize;
        let mut mismatches = 0usize;
        for path in &paths {
            let fixture = load_fixture_path(path).expect("fixture");
            let test_case = &fixture.test_case;
            let source = &test_case.lojban;
            let dialect = test_case.dialect_definition().expect("fixture dialect");
            // Dialect expansion gives every expanded word the source
            // word's one span, so the tree and the blocks layout do not
            // have a defined leaf correspondence for those words on main
            // either; they are out of scope for this ordering check.
            if dialect
                .cmavo_entries
                .iter()
                .any(|entry| matches!(entry.as_data(), data!(CmavoDialectEntry::Expansion { .. })))
            {
                expansion_skipped += 1;
                continue;
            }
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
            let block_options = GentufaBlockOptions {
                show_elided: true,
                ..GentufaBlockOptions::default()
            };
            let bare = recovered_generated_model_blocks_layout(
                recovered.parse_tree.as_ref(),
                source,
                recovered.errors.len(),
                &Vec::<jbotci_gentufa::GentufaBlockAnnotation<()>>::new(),
                &block_options,
            );
            // Compounds on is the default CLI and web path: exercise the
            // dictionary-backed projection, not only bare blocks.
            let compounds = recovered_gentufa_blocks_projection(
                &recovered,
                source,
                &words,
                &GentufaBlocksProjectionOptions {
                    blocks: block_options,
                    show_compounds: true,
                },
            )
            .into_blocks_layout();
            for (mode, actual) in [
                ("bare", actual_leaf_keys(&bare.blocks)),
                ("compounds", actual_leaf_keys(&compounds.blocks)),
            ] {
                if !leaf_sequences_match(&expected, &actual) {
                    mismatches += 1;
                    eprintln!(
                        "blocks-order\t{mode}\t{}\texpected={expected:?}\tactual={actual:?}",
                        path.display()
                    );
                }
            }
        }
        println!(
            "{damaged} damaged fixtures, {with_elided} with elided terminators shown, \
             {expansion_skipped} dialect-expansion fixtures skipped, \
             {mismatches} blocks leaf-order mismatches"
        );
        assert!(
            expansion_skipped <= 20,
            "dialect-expansion scope exemption grew to {expansion_skipped}"
        );
        assert!(
            with_elided >= 1_800,
            "expected the damaged corpus to keep covering elided terminators, got {with_elided}"
        );
        assert_eq!(mismatches, 0);
    });
}

/// Word identity for comparison: the blocks renderer marks a leading or
/// trailing pause with a dot (`.a`, `.not.`), while the tree quotes the
/// word itself. Strip those pause dots on both sides so a dropped or
/// renamed word still fails, but a pause mark does not.
#[requires(true)]
#[ensures(!ret.starts_with('.') && !ret.ends_with('.'))]
fn normalize_leaf_text(text: &str) -> String {
    text.trim_start_matches('.')
        .trim_end_matches('.')
        .to_owned()
}

#[requires(true)]
#[ensures(true)]
fn actual_leaf_keys<Tooltip, ReferenceTooltip>(
    blocks: &[jbotci_gentufa::GentufaBlock<Tooltip, ReferenceTooltip>],
) -> Vec<LeafKey> {
    let mut blocks: Vec<_> = blocks.iter().filter(|block| block.is_leaf).collect();
    blocks.sort_by_key(|block| (block.col, block.row));
    blocks
        .iter()
        .map(|block| {
            new!(LeafKey {
                kind: match block.role {
                    GentufaBlockRole::Normal => LeafKind::Normal,
                    GentufaBlockRole::Elided => LeafKind::Elided,
                    GentufaBlockRole::Error => LeafKind::Error,
                },
                text: normalize_leaf_text(&block.display_text),
                compound: block.compound_kind.is_some(),
                char_start: block.span.map(|span| span.char_start),
                char_end: block.span.map(|span| span.char_end),
            })
        })
        .collect()
}

/// Leaf sequences match when every leaf has the same kind, text, and span,
/// so a dropped, renamed, or swapped leaf fails even when two leaves share
/// one span. A compound leaf matches the consecutive expected leaves its
/// space-joined text names, bounded by the first and last member spans.
#[requires(true)]
#[ensures(true)]
fn leaf_sequences_match(expected: &[LeafKey], actual: &[LeafKey]) -> bool {
    let Some(want) = relocate_compound_members(expected, actual) else {
        return false;
    };
    if leaf_sequences_match_relocated(&want, actual, true) {
        return true;
    }
    if !actual.iter().any(|leaf| leaf.compound) {
        return false;
    }
    // A compound is one atomic leaf, so an elided terminator inside its
    // span can stand on either side of it in the layout, while the tree
    // keeps it between the members. When the strict order fails only on
    // such leaves, keep every non-elided leaf strict and compare the
    // elided leaves as a text multiset. Bare mode never takes this path,
    // so a swapped or dropped elided terminator still fails there.
    let want_non_elided: Vec<LeafKey> = want
        .iter()
        .filter(|leaf| leaf.kind != LeafKind::Elided)
        .cloned()
        .collect();
    let mut got_elided: Vec<&str> = actual
        .iter()
        .filter(|leaf| leaf.kind == LeafKind::Elided)
        .map(|leaf| leaf.text.as_str())
        .collect();
    let mut want_elided: Vec<&str> = expected
        .iter()
        .filter(|leaf| leaf.kind == LeafKind::Elided)
        .map(|leaf| leaf.text.as_str())
        .collect();
    got_elided.sort_unstable();
    want_elided.sort_unstable();
    if got_elided != want_elided {
        return false;
    }
    let actual_non_elided: Vec<LeafKey> = actual
        .iter()
        .filter(|leaf| leaf.kind != LeafKind::Elided)
        .cloned()
        .collect();
    leaf_sequences_match_relocated(&want_non_elided, &actual_non_elided, false)
}

/// Move each compound's members in the expected sequence into one block
/// at the last member's position, checking the compound span against the
/// first and last members. Returns None when a member is missing, which
/// is exactly the dropped-word failure this check exists to catch.
#[requires(true)]
#[ensures(true)]
fn relocate_compound_members(expected: &[LeafKey], actual: &[LeafKey]) -> Option<Vec<LeafKey>> {
    let mut want: Vec<LeafKey> = expected.to_vec();
    for got in actual.iter().filter(|leaf| leaf.compound) {
        let members: Vec<&str> = got.text.split(' ').collect();
        let mut indices = Vec::new();
        let mut search_from = 0usize;
        for (member_index, member) in members.iter().enumerate() {
            // The compound span starts at its first member, which pins
            // that member when the same word also occurs earlier.
            let found = want[search_from..]
                .iter()
                .position(|leaf| {
                    leaf.kind == LeafKind::Normal
                        && !leaf.compound
                        && leaf.text == *member
                        && (member_index > 0 || leaf.char_start == got.char_start)
                })
                .map(|offset| search_from + offset)?;
            indices.push(found);
            search_from = found + 1;
        }
        let (&first, &last) = (indices.first()?, indices.last()?);
        if got.char_start != want[first].char_start || got.char_end != want[last].char_end {
            return None;
        }
        let mut block: Vec<LeafKey> = Vec::new();
        for &index in indices.iter().rev() {
            block.push(want.remove(index));
        }
        block.reverse();
        let insert_at = last + 1 - block.len();
        for (offset, leaf) in block.into_iter().enumerate() {
            want.insert(insert_at + offset, leaf);
        }
    }
    Some(want)
}

#[requires(true)]
#[ensures(true)]
fn leaf_sequences_match_relocated(
    want: &[LeafKey],
    actual: &[LeafKey],
    compare_elided_spans: bool,
) -> bool {
    let mut want_iter = want.iter();
    for got in actual {
        if got.compound {
            for member in got.text.split(' ') {
                let Some(want) = want_iter.next() else {
                    return false;
                };
                if want.kind != LeafKind::Normal || want.text != member {
                    return false;
                }
            }
            continue;
        }
        let Some(want) = want_iter.next() else {
            return false;
        };
        // In compounds mode an elided leaf between compound members takes
        // its display range from the atomic compound leaf, not from the
        // member the tree places before it, so only its kind, text, and
        // order are comparable there. Bare mode keeps the span check.
        let spans_match = match want.kind {
            LeafKind::Elided => {
                !compare_elided_spans
                    || want.char_start.is_none()
                    || (want.char_start == got.char_start && want.char_end == got.char_end)
            }
            LeafKind::Normal | LeafKind::Error => {
                want.char_start == got.char_start && want.char_end == got.char_end
            }
        };
        if want.kind != got.kind || want.text != got.text || !spans_match {
            return false;
        }
    }
    want_iter.next().is_none()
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
    let text = {
        let open = line.find('"')?;
        let rest = &line[open + 1..];
        normalize_leaf_text(&rest[..rest.find('"')?])
    };
    Some(new!(LeafKey {
        kind,
        text,
        compound: false,
        char_start,
        char_end,
    }))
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
