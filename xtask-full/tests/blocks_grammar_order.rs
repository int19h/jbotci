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
    ancestors: Vec<ConstructId>,
    owner_lca_len: Option<usize>,
}

/// Identity of one construct node in a rendered tree, assigned in
/// rendering order so that two leaves share a path prefix exactly when
/// they share those ancestors.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ConstructId {
    node: usize,
}

/// One open construct on the ancestor path while reading a rendered tree.
#[invariant(true)]
#[derive(Debug, Clone, Copy)]
struct AncestorFrame {
    indent: usize,
    construct: ConstructId,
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
                ancestors: Vec::new(),
                owner_lca_len: None,
            })
        })
        .collect()
}

/// Leaf sequences match when every leaf has the same kind, text, and span,
/// so a dropped, renamed, or swapped leaf fails even when two leaves share
/// one span. A compound leaf matches the consecutive expected leaves its
/// space-joined text names, bounded by the first and last member spans.
#[requires(true)]
#[bityzba::ensures(true)]
fn leaf_sequences_match(expected: &[LeafKey], actual: &[LeafKey]) -> bool {
    let mut tagged = expected.to_vec();
    tag_compound_members(&mut tagged, actual);
    let expected = move_compound_internal_elided(&tagged, actual);
    let Some(want) = relocate_compound_members(&expected, actual) else {
        return false;
    };
    leaf_sequences_match_relocated(&want, actual, true)
}

/// Locate a compound's members in the expected sequence, in order.
/// The first member is pinned by its char start, which keeps an earlier
/// compound's already relocated members (different spans) and an
/// earlier same word (different span) from being consumed.
#[requires(true)]
#[bityzba::ensures(true)]
fn find_compound_members(want: &[LeafKey], got: &LeafKey) -> Option<Vec<usize>> {
    let members: Vec<&str> = got.text.split(' ').collect();
    let mut indices = Vec::new();
    let mut search_from = 0usize;
    for (member_index, member) in members.iter().enumerate() {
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
    Some(indices)
}

#[requires(true)]
#[bityzba::ensures(true)]
fn compound_lca_len(want: &[LeafKey], indices: &[usize]) -> usize {
    let mut len = want[indices[0]].ancestors.len();
    for &index in &indices[1..] {
        len = want[indices[0]]
            .ancestors
            .iter()
            .zip(want[index].ancestors.iter())
            .take_while(|(a, b)| a == b)
            .count()
            .min(len);
    }
    len
}

/// Tag each compound member with its owning compound's LCA depth, in
/// the order the product applies compounds. The tag travels with the
/// leaf through every later oracle step, so a placement decision made
/// after an earlier compound reads the state that compound left.
#[requires(true)]
#[bityzba::ensures(true)]
fn tag_compound_members(want: &mut [LeafKey], actual: &[LeafKey]) {
    for got in actual.iter().filter(|leaf| leaf.compound) {
        let Some(indices) = find_compound_members(want, got) else {
            continue;
        };
        let len = compound_lca_len(want, &indices);
        for index in indices {
            want[index] = want[index]
                .clone()
                .with_data(data! { owner_lca_len: Some(len) });
        }
    }
}

/// An elided leaf between a compound's members belongs to the compound
/// as a whole in the layout: the atomic compound leaf cannot contain it.
/// Placement rule: the compound sits at its members' lowest common
/// ancestor. An elided leaf between the members moves with the direct
/// child of that ancestor that holds it: it stands immediately before
/// the compound when that child retains a leaf before the first member,
/// otherwise immediately after it. Move each such elided leaf in the
/// expected sequence to that side of the compound's members. Every
/// other leaf keeps its exact position. This is the grammar order
/// because the layout orders the ancestor's children as units, so a
/// child that starts before the compound in the tree stays before it.
#[requires(true)]
#[bityzba::ensures(true)]
fn move_compound_internal_elided(expected: &[LeafKey], actual: &[LeafKey]) -> Vec<LeafKey> {
    let mut want: Vec<LeafKey> = expected.to_vec();
    for got in actual.iter().filter(|leaf| leaf.compound) {
        let Some(indices) = find_compound_members(&want, got) else {
            continue;
        };
        let (Some(&first), Some(&last)) = (indices.first(), indices.last()) else {
            continue;
        };
        let internal: Vec<usize> = (first + 1..last)
            .filter(|&index| want[index].kind == LeafKind::Elided && !indices.contains(&index))
            .collect();
        if internal.is_empty() {
            continue;
        }
        // The compound sits at the members' lowest common ancestor.
        // An internal elided leaf moves with the direct child D of that
        // ancestor that holds it: before the compound when D retains a
        // leaf before the first member, otherwise after it. A leaf that
        // sits directly on the ancestor has no D and goes after. Only a
        // leaf that an earlier compound anchored at or above this
        // ancestor extracted out of D no longer counts for D; a leaf
        // held by a deeper compound (or no compound) still counts.
        let common_len = compound_lca_len(&want, &indices);
        let (before, after): (Vec<LeafKey>, Vec<LeafKey>) = internal
            .iter()
            .map(|&index| want[index].clone())
            .partition(|leaf| {
                let Some(direct) = leaf.ancestors.get(common_len) else {
                    return false;
                };
                want[..first].iter().any(|earlier| {
                    earlier.ancestors.get(common_len) == Some(direct)
                        && earlier.owner_lca_len.is_none_or(|len| len > common_len)
                })
            });
        for &index in internal.iter().rev() {
            want.remove(index);
        }
        // After removal the first member sits at `first`; the last at
        // last - internal.len(). Insert the before group ahead of the
        // first member and the after group behind the last member.
        let mut insert_at = first;
        for leaf in before {
            want.insert(insert_at, leaf);
            insert_at += 1;
        }
        let mut insert_at = last - internal.len() + 1 + insert_at - first;
        for leaf in after {
            want.insert(insert_at, leaf);
            insert_at += 1;
        }
    }
    want
}

/// Move each compound's members in the expected sequence into one block
/// at the last member's position, checking the compound span against the
/// first and last members. Returns None when a member is missing, which
/// is exactly the dropped-word failure this check exists to catch.
#[requires(true)]
#[bityzba::ensures(true)]
fn relocate_compound_members(expected: &[LeafKey], actual: &[LeafKey]) -> Option<Vec<LeafKey>> {
    let mut want: Vec<LeafKey> = expected.to_vec();
    for got in actual.iter().filter(|leaf| leaf.compound) {
        let indices = find_compound_members(&want, got)?;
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
#[bityzba::ensures(true)]
fn leaf_sequences_match_relocated(
    want: &[LeafKey],
    actual: &[LeafKey],
    compare_elided_spans: bool,
) -> bool {
    let mut want_iter = want.iter();
    for (actual_index, got) in actual.iter().enumerate() {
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
        // An elided leaf next to a compound takes its display range from
        // the atomic compound leaf, not from the member the tree places
        // before it, so its span is not comparable there; its kind, text,
        // and exact position still are. Every other elided span is strict.
        let compound_adjacent = actual[..actual_index]
            .iter()
            .rev()
            .skip_while(|prev| prev.kind == LeafKind::Elided)
            .next()
            .is_some_and(|prev| prev.compound)
            || actual[actual_index + 1..]
                .iter()
                .skip_while(|next| next.kind == LeafKind::Elided)
                .next()
                .is_some_and(|next| next.compound);
        let spans_match = match want.kind {
            LeafKind::Elided => {
                !compare_elided_spans
                    || compound_adjacent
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
#[bityzba::ensures(true)]
fn tree_leaf_keys(tree: &str) -> Vec<LeafKey> {
    // Track each leaf's full ancestor path by indentation: every
    // construct line opens a frame, and a leaf records the constructs
    // still open at its indentation.
    let mut ancestors: Vec<AncestorFrame> = Vec::new();
    let mut next_node = 0usize;
    let mut leaves = Vec::new();
    for line in tree.lines() {
        let indent = line.len() - line.trim_start().len();
        while ancestors.last().is_some_and(|frame| frame.indent >= indent) {
            ancestors.pop();
        }
        if line.trim_end().ends_with('{') {
            ancestors.push(AncestorFrame {
                indent,
                construct: ConstructId { node: next_node },
            });
            next_node += 1;
            continue;
        }
        let Some(mut leaf) = tree_line_leaf(line) else {
            continue;
        };
        let path: Vec<ConstructId> = ancestors.iter().map(|frame| frame.construct).collect();
        leaf = leaf.with_data(data! { ancestors: path });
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
        ancestors: Vec::new(),
        owner_lca_len: None,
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
fn assert_leaf_order_matches_tree(source: &str) {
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
        assert!(
            leaf_sequences_match(&expected, &actual),
            "{mode} leaf order mismatch for {source:?}\nexpected={expected:?}\nactual={actual:?}"
        );
    }
}

#[test]
#[requires(true)]
#[bityzba::ensures(true)]
fn leaf_order_matches_tree_on_li_ro_da_example() {
    assert_leaf_order_matches_tree("li ro da broda .i ku");
}

#[test]
#[requires(true)]
#[bityzba::ensures(true)]
fn leaf_order_matches_tree_on_re_mai_example() {
    assert_leaf_order_matches_tree("mi broda na'e bo re mai .i ku");
}

#[test]
#[requires(true)]
#[bityzba::ensures(true)]
fn leaf_order_matches_tree_on_bi_pihi_teha_example() {
    assert_leaf_order_matches_tree("li bi pi'i xa vo te'a re .i ku");
}
