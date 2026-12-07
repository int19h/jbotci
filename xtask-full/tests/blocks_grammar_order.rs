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

use bityzba::{data, invariant, new, requires};
use jbotci_dialect::CmavoDialectEntryData;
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum LeafKind {
    Normal,
    Elided,
    Error,
}

#[test]
#[ignore = "release corpus gate, run explicitly"]
#[requires(true)]
#[bityzba::ensures(true)]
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
            // Skip reason: these are the dialect-recovery fixtures whose
            // definition uses `->` expansion. Expansion gives every
            // expanded word the source word's one span, so the tree and
            // the blocks layout do not have a defined leaf correspondence
            // for those words on main either; they are out of scope here.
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
            if expected.iter().any(|leaf| leaf.kind == LeafKind::Elided) {
                with_elided += 1;
            }
            for show_elided in [true, false] {
                let expected_mode: Vec<LeafKey> = if show_elided {
                    expected.clone()
                } else {
                    expected
                        .iter()
                        .filter(|leaf| leaf.kind != LeafKind::Elided)
                        .cloned()
                        .collect()
                };
                let block_options_mode = GentufaBlockOptions {
                    show_elided,
                    ..GentufaBlockOptions::default()
                };
                let bare_mode = recovered_generated_model_blocks_layout(
                    recovered.parse_tree.as_ref(),
                    source,
                    recovered.errors.len(),
                    &Vec::<jbotci_gentufa::GentufaBlockAnnotation<()>>::new(),
                    &block_options_mode,
                );
                let bare_actual = actual_leaf_keys(&bare_mode.blocks);
                if bare_actual != expected_mode {
                    mismatches += 1;
                    eprintln!(
                        "blocks-order\tbare elided={show_elided}\t{}\texpected={expected_mode:?}\tactual={bare_actual:?}",
                        path.display()
                    );
                }
                let compounds_mode = recovered_gentufa_blocks_projection(
                    &recovered,
                    source,
                    &words,
                    &GentufaBlocksProjectionOptions {
                        blocks: block_options_mode,
                        show_compounds: true,
                    },
                )
                .into_blocks_layout();
                if !compound_children_follow_bare_positions(&bare_actual, &compounds_mode.blocks) {
                    mismatches += 1;
                    eprintln!(
                        "blocks-order\tcompounds elided={show_elided}\t{}\texpected={expected_mode:?}",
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
#[bityzba::ensures(!ret.starts_with('.') && !ret.ends_with('.'))]
fn normalize_leaf_text(text: &str) -> String {
    text.trim_start_matches('.')
        .trim_end_matches('.')
        .to_owned()
}

#[requires(true)]
#[bityzba::ensures(true)]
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

/// With compounds, each leaf takes its position from the bare layout
/// (whose leaves equal the tree leaves). The children of every block
/// must stand in increasing order of their smallest leaf position: each
/// box stands where its first leaf stands in the tree. This states no
/// placement rule of its own.
#[requires(true)]
#[bityzba::ensures(true)]
fn compound_children_follow_bare_positions<Tooltip, ReferenceTooltip>(
    bare: &[LeafKey],
    blocks: &[jbotci_gentufa::GentufaBlock<Tooltip, ReferenceTooltip>],
) -> bool {
    use std::collections::{HashMap, VecDeque};
    let mut positions: HashMap<(LeafKind, String), VecDeque<usize>> = HashMap::new();
    for (index, leaf) in bare.iter().enumerate() {
        positions
            .entry((leaf.kind, leaf.text.clone()))
            .or_default()
            .push_back(index);
    }
    let mut leaves: Vec<_> = blocks.iter().filter(|block| block.is_leaf).collect();
    leaves.sort_by_key(|block| block.col);
    let mut leaf_position: HashMap<String, usize> = HashMap::new();
    let mut expanded: Vec<(LeafKind, String)> = Vec::new();
    for block in &leaves {
        let kind = match block.role {
            GentufaBlockRole::Normal => LeafKind::Normal,
            GentufaBlockRole::Elided => LeafKind::Elided,
            GentufaBlockRole::Error => LeafKind::Error,
        };
        if block.compound_kind.is_some() {
            let mut first: Option<usize> = None;
            for member in block.display_text.split(' ') {
                let member = normalize_leaf_text(member);
                let Some(position) = positions
                    .get_mut(&(LeafKind::Normal, member.clone()))
                    .and_then(VecDeque::pop_front)
                else {
                    return false;
                };
                first = first.map_or(Some(position), |f: usize| Some(f.min(position)));
                expanded.push((LeafKind::Normal, member));
            }
            let Some(first) = first else { return false };
            leaf_position.insert(block.block_id.clone(), first);
        } else {
            let text = normalize_leaf_text(&block.display_text);
            let Some(position) = positions
                .get_mut(&(kind, text.clone()))
                .and_then(VecDeque::pop_front)
            else {
                return false;
            };
            leaf_position.insert(block.block_id.clone(), position);
            expanded.push((kind, text));
        }
    }
    // No leaf dropped, duplicated, or invented by the rewrite.
    let mut want_expanded: Vec<(LeafKind, String)> = bare
        .iter()
        .map(|leaf| (leaf.kind, leaf.text.clone()))
        .collect();
    let mut got_expanded = expanded;
    want_expanded.sort();
    got_expanded.sort();
    if want_expanded != got_expanded {
        return false;
    }
    // Children of every block in column order must have increasing
    // smallest leaf positions.
    let mut children_of: HashMap<
        Option<String>,
        Vec<&jbotci_gentufa::GentufaBlock<Tooltip, ReferenceTooltip>>,
    > = HashMap::new();
    for block in blocks {
        children_of
            .entry(block.parent_block_id.clone())
            .or_default()
            .push(block);
    }
    let min_position = |block: &jbotci_gentufa::GentufaBlock<Tooltip, ReferenceTooltip>,
                        children_of: &HashMap<
        Option<String>,
        Vec<&jbotci_gentufa::GentufaBlock<Tooltip, ReferenceTooltip>>,
    >,
                        leaf_position: &HashMap<String, usize>|
     -> Option<usize> {
        let mut best: Option<usize> = None;
        let mut stack = vec![block];
        while let Some(current) = stack.pop() {
            if current.is_leaf {
                best = match (best, leaf_position.get(&current.block_id)) {
                    (Some(b), Some(p)) => Some(b.min(*p)),
                    (None, Some(p)) => Some(*p),
                    (b, None) => b,
                };
            }
            if let Some(children) = children_of.get(&Some(current.block_id.clone())) {
                stack.extend(children.iter());
            }
        }
        best
    };
    for children in children_of.values() {
        let mut ordered: Vec<_> = children.to_vec();
        ordered.sort_by_key(|block| block.col);
        let mut previous: Option<usize> = None;
        for child in ordered {
            let Some(position) = min_position(child, &children_of, &leaf_position) else {
                return false;
            };
            if previous.is_some_and(|prev| position <= prev) {
                return false;
            }
            previous = Some(position);
        }
    }
    true
}

/// Read the leaf sequence out of a rendered recovered tree. A word leaf with
/// a zero-width span is an elided word; an `Error` leaf is a recovery item.
#[requires(true)]
#[bityzba::ensures(true)]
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
#[bityzba::ensures(true)]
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
#[bityzba::ensures(true)]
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

#[requires(true)]
#[bityzba::ensures(true)]
fn assert_compound_leaf_texts(source: &str, expected_texts: &[&str]) {
    let dialect = jbotci_dialect::DialectDefinition::default();
    let morphology = fixture_morphology_options("blocks-order-unit", &dialect)
        .expect("fixture morphology options");
    let syntax = ParseOptions::default().with_dialect_definition(&dialect);
    let words = segment_words_with_modifiers_with_options_and_source_id(
        source,
        &morphology,
        Some(SourceId("<fixture>".to_owned())),
    )
    .expect("segmented words");
    let recovered = parse_syntax_tree_recovered_with_source_and_options(&words, source, &syntax)
        .expect("recovered parse");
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
    .expect("recovered tree");
    let expected = tree_leaf_keys(&tree);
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
    assert_eq!(
        actual_leaf_keys(&bare.blocks),
        expected,
        "bare leaf order for {source:?}"
    );
    if recovered.errors.is_empty() {
        // Valid text takes the strict web path, not the recovered one.
        let result = jbotci_web_core::parse_gentufa_for_web(&jbotci_web_core::GentufaWebRequest {
            text: source.to_owned(),
            options: jbotci_web_core::GentufaWebOptions {
                show_elided: true,
                ..jbotci_web_core::GentufaWebOptions::default()
            },
        });
        let jbotci_web_core::GentufaWebResult::Success(success) = result else {
            panic!("expected successful web parse for {source:?}");
        };
        let mut leaves: Vec<_> = success
            .blocks_layout
            .blocks
            .iter()
            .filter(|block| block.is_leaf)
            .collect();
        leaves.sort_by_key(|block| block.col);
        let texts: Vec<&str> = leaves
            .iter()
            .map(|block| block.display_text.as_str())
            .collect();
        assert_eq!(texts, expected_texts, "compound leaves for {source:?}");
        return;
    }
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
    assert!(
        compound_children_follow_bare_positions(&actual_leaf_keys(&bare.blocks), &compounds.blocks),
        "compound children order for {source:?}"
    );
    let mut leaves: Vec<_> = compounds
        .blocks
        .iter()
        .filter(|block| block.is_leaf)
        .collect();
    leaves.sort_by_key(|block| block.col);
    let texts: Vec<&str> = leaves
        .iter()
        .map(|block| block.display_text.as_str())
        .collect();
    assert_eq!(texts, expected_texts, "compound leaves for {source:?}");
}

#[test]
#[requires(true)]
#[bityzba::ensures(true)]
fn leaf_order_matches_tree_on_li_ro_da_example() {
    assert_compound_leaf_texts(
        "li ro da broda .i ku",
        &["li", "boi", "lo'o", "ro da", "bróda", "vau", ".i", "ku", ""],
    );
}

#[test]
#[requires(true)]
#[bityzba::ensures(true)]
fn leaf_order_matches_tree_on_re_mai_example() {
    assert_compound_leaf_texts(
        "mi broda na'e bo re mai .i ku",
        &[
            "mi", "bróda", "na'e bo", "boi", "lu'u", "re maĭ", "vau", ".i", "ku", "",
        ],
    );
}

#[test]
#[requires(true)]
#[bityzba::ensures(true)]
fn leaf_order_matches_tree_on_bi_pihi_teha_example() {
    assert_compound_leaf_texts(
        "li bi pi'i xa vo te'a re .i ku",
        &[
            "li",
            "bi pi'i xa",
            "boi",
            "vo te'a re",
            "boi",
            "boi",
            "lo'o",
            "vau",
            ".i",
            "ku",
            "",
        ],
    );
}

#[test]
#[requires(true)]
#[bityzba::ensures(true)]
fn leaf_order_matches_tree_on_lo_ro_da_kuho_example() {
    assert_compound_leaf_texts("lo ro da ku'o", &["lo ro da", "boi", "ku'o", "ku", "vau"]);
}

#[test]
#[requires(true)]
#[bityzba::ensures(true)]
fn leaf_order_matches_tree_on_lo_ro_da_kuho_broda_example() {
    assert_compound_leaf_texts(
        "lo ro da ku'o broda",
        &["lo ro da", "boi", "ku'o broda", "ku", "vau"],
    );
}

#[test]
#[requires(true)]
#[bityzba::ensures(true)]
fn leaf_order_matches_tree_on_mi_viska_lo_ro_da_kuho_example() {
    assert_compound_leaf_texts(
        "mi viska lo ro da ku'o",
        &["mi", "víska", "lo ro da", "boi", "ku'o", "ku", "vau"],
    );
}

#[test]
#[requires(true)]
#[bityzba::ensures(true)]
fn leaf_order_matches_tree_on_lo_ro_da_beho_example() {
    assert_compound_leaf_texts("lo ro da be'o", &["lo ro da", "boi", "be'o", "ku", "vau"]);
}

#[test]
#[requires(true)]
#[bityzba::ensures(true)]
fn leaf_order_matches_tree_on_be_lo_ro_da_kei_example() {
    assert_compound_leaf_texts(
        "be lo ro da kei",
        &["be", "lo ro da", "boi", "kei", "ku", "be'o"],
    );
}

#[test]
#[requires(true)]
#[bityzba::ensures(true)]
fn leaf_order_matches_tree_on_le_re_lo_ro_da_kuho_example() {
    assert_compound_leaf_texts(
        "le re lo ro da ku'o",
        &[
            "le", "re", "boi", "lo ro da", "boi", "ku'o", "ku", "ku", "vau",
        ],
    );
}

#[test]
#[requires(true)]
#[bityzba::ensures(true)]
fn leaf_order_matches_tree_on_valid_li_ro_da_example() {
    assert_compound_leaf_texts(
        "li ro da broda",
        &["li", "boi", "lo'o", "ro da", "bróda", "vau"],
    );
}
