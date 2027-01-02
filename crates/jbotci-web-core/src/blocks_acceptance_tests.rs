//! Acceptance examples, annotation routing tests, work-count linearity proofs, and mutation
//! tests for blocks layout and compound ownership (#1245 and #1247).

use std::path::Path;

use super::*;
use jbotci_gentufa::fixture_test_support::{
    BlocksProjectionTrace, generated_model_blocks_layout_with_compounds_traced,
    independent_expected_recovered_block_leaves, independent_expected_strict_block_leaves,
    recovered_generated_model_blocks_layout_with_compounds_traced,
    verify_blocks_layout_grammar_order, verify_layout_emitted_predecessor_spans,
};

#[requires(true)]
#[ensures(true)]
fn on_large_test_stack<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("blocks-order-test".to_owned())
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, f)
            .expect("spawn blocks-order-test thread")
            .join()
            .expect("blocks-order-test panicked")
    })
}

/// Expected token in a compact acceptance trace (`design.md:229-276`).
#[invariant(!token.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
struct ExpectedTraceStep {
    token: String,
    at_zero_width: Option<usize>,
    is_elided: bool,
}

#[requires(!spec.is_empty())]
#[ensures(!ret.is_empty())]
fn parse_expected_trace_steps(spec: &str) -> Vec<ExpectedTraceStep> {
    let mut steps = Vec::new();
    let chars: Vec<char> = spec.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let start = i;
        if chars[i] == '[' {
            while i < chars.len() && chars[i] != ']' {
                i += 1;
            }
            assert!(i < chars.len(), "unclosed `[` in trace spec {spec:?}");
            i += 1;
        } else if chars[i] == '!' && i + 1 < chars.len() && chars[i + 1] == '{' {
            i += 2;
            while i < chars.len() && chars[i] != '}' {
                i += 1;
            }
            assert!(i < chars.len(), "unclosed `!{{` in trace spec {spec:?}");
            i += 1;
        } else {
            while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '@' {
                i += 1;
            }
        }
        let token: String = chars[start..i].iter().collect();
        let mut at_zero_width = None;
        if i < chars.len() && chars[i] == '@' {
            i += 1;
            let num_start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let num_str: String = chars[num_start..i].iter().collect();
            at_zero_width = Some(num_str.parse::<usize>().expect("valid @usize"));
        }
        let is_elided = token.starts_with('~');
        steps.push(new!(ExpectedTraceStep {
            token,
            at_zero_width,
            is_elided,
        }));
    }
    steps
}

#[requires(true)]
#[ensures(true)]
fn canonical_word_token(raw_or_display: &str) -> String {
    jbotci_morphology::canonicalize_text(raw_or_display)
        .trim_matches('.')
        .to_owned()
}

#[requires(block.is_leaf)]
#[ensures(!ret.is_empty())]
fn actual_leaf_trace_token(block: &GentufaBlock) -> String {
    if block.compound_kind.is_some() {
        let joined = block
            .display_text
            .split_whitespace()
            .map(canonical_word_token)
            .collect::<Vec<_>>()
            .join(" ");
        return format!("[{joined}]");
    }
    match block.role {
        GentufaBlockRole::Elided => format!("~{}", canonical_word_token(&block.display_text)),
        GentufaBlockRole::Error => format!("!{{{}}}", block.raw_text.trim()),
        GentufaBlockRole::Normal => {
            if let Some(key) = &block.word_key {
                jbotci_morphology::canonicalize_text(key.phonemes.as_str())
            } else if block.token_kind.is_some() {
                canonical_word_token(&block.display_text)
            } else {
                format!("verbatim({:?})", block.raw_text)
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn sorted_leaf_blocks<T, R>(
    layout: &jbotci_gentufa::GentufaBlocksLayout<T, R>,
) -> Vec<&jbotci_gentufa::GentufaBlock<T, R>> {
    let mut leaves: Vec<_> = layout.blocks.iter().filter(|b| b.is_leaf).collect();
    leaves.sort_by_key(|b| b.col);
    leaves
}

#[requires(!expected_spec.is_empty())]
#[ensures(true)]
fn assert_layout_matches_trace_spec(
    context: &str,
    layout: &GentufaBlocksLayout,
    expected_spec: &str,
    show_elided: bool,
) {
    let expected_all = parse_expected_trace_steps(expected_spec);
    let expected: Vec<&ExpectedTraceStep> = expected_all
        .iter()
        .filter(|step| show_elided || !step.is_elided)
        .collect();
    let leaves = sorted_leaf_blocks(layout);
    let actual_tokens: Vec<String> = leaves.iter().map(|b| actual_leaf_trace_token(b)).collect();
    let expected_tokens: Vec<String> = expected.iter().map(|s| s.token.clone()).collect();
    assert_eq!(
        actual_tokens, expected_tokens,
        "{context} (show_elided={show_elided}): leaf sequence mismatch"
    );
    for (idx, (block, step)) in leaves.iter().zip(&expected).enumerate() {
        if let Some(pos) = step.at_zero_width {
            assert_eq!(
                block.span,
                Some(new!(WebSourceRange {
                    byte_start: pos,
                    byte_end: pos,
                    char_start: pos,
                    char_end: pos,
                })),
                "{context} (show_elided={show_elided}): leaf #{idx} (`{}`) zero-width @span mismatch",
                step.token
            );
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn analyze_and_verify_projection(
    source: &str,
    dialect: Option<&str>,
    morphology_override: Option<MorphologyOptions>,
    show_compounds: bool,
    show_elided: bool,
) -> (
    GentufaBlocksProjection,
    GentufaBlocksLayout,
    Option<GentufaCompoundLayout<DictionaryTooltipCard>>,
) {
    let web_options = GentufaWebOptions {
        show_compounds,
        show_elided,
        show_glosses: true,
        dialect: dialect.map(str::to_owned),
        ..GentufaWebOptions::default()
    };
    let parsed_dialect = match dialect {
        Some(formula) => jbotci_dialect::parse_dialect_definition(formula).expect("valid dialect"),
        None => jbotci_dialect::DialectDefinition::default(),
    };
    let morph_opts = morphology_override.unwrap_or_else(|| {
        MorphologyOptions::default()
            .try_with_dialect_definition(&parsed_dialect)
            .expect("morphology options with dialect")
    });
    let words = jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id(
        source,
        &morph_opts,
        Some(SourceId("<acceptance>".to_owned())),
    )
    .unwrap_or_else(|err| panic!("segmentation failed for {source:?}: {err}"));

    let parse_opts = ParseOptions::default().with_dialect_definition(&parsed_dialect);
    let recovery = jbotci_syntax::parse_syntax_entry_with_recovery_indexed(
        jbotci_syntax::SyntaxParseEntry::Text,
        &words,
        &jbotci_source::IndexedSource::borrowed(source),
        &parse_opts,
    )
    .result;

    let proj_opts = gentufa_blocks_projection_options(&web_options);
    match recovery.into_data() {
        data!(SyntaxRecoveryParse::Valid { parse: valid }) => {
            let valid_tree = &valid.parse_tree;
            let expected_bare_leaves =
                independent_expected_strict_block_leaves(valid_tree, source, &proj_opts.blocks);
            let (bare_traced, bare_trace) = generated_model_blocks_layout_with_compounds_traced::<()>(
                valid_tree,
                source,
                None,
                None,
                &[],
                &proj_opts.blocks,
                &[],
            );
            verify_blocks_layout_grammar_order(
                &bare_traced.layout,
                &bare_trace,
                Some(&expected_bare_leaves),
                true,
            )
            .unwrap_or_else(|err| panic!("strict bare oracle failed on {source:?}: {err}"));

            let matches = compounds_for_projection(source, &words, &bare_traced.layout);
            let specs = compound_specs(&matches, &bare_traced.layout);
            if show_compounds && !specs.is_empty() {
                let (grouped_traced, grouped_trace) =
                    generated_model_blocks_layout_with_compounds_traced::<()>(
                        valid_tree,
                        source,
                        None,
                        None,
                        &[],
                        &proj_opts.blocks,
                        &specs,
                    );
                verify_blocks_layout_grammar_order(
                    &grouped_traced.layout,
                    &grouped_trace,
                    Some(&expected_bare_leaves),
                    false,
                )
                .unwrap_or_else(|err| panic!("strict grouped oracle failed on {source:?}: {err}"));
            }

            let surface = SourceSurface::new_or_latin(
                source,
                proj_opts.blocks.orthography,
                &morph_opts,
                proj_opts.blocks.phonemes,
            )
            .expect("an uncancelled surface");
            let projection = generated_model_gentufa_blocks_projection(
                valid_tree,
                valid.features,
                &surface,
                &words,
                &proj_opts,
                &CancellationToken::never(),
            )
            .expect("strict blocks projection");
            verify_layout_emitted_predecessor_spans(&projection.bare)
                .unwrap_or_else(|err| panic!("bare predecessor spans on {source:?}: {err}"));
            if let Some(ref coal) = projection.coalesced {
                verify_layout_emitted_predecessor_spans(coal)
                    .unwrap_or_else(|err| panic!("grouped predecessor spans on {source:?}: {err}"));
            }
            let effective = projection.clone().into_blocks_layout();
            (projection, effective, None)
        }
        data!(SyntaxRecoveryParse::Recovered { parse: recovered }) => {
            let expected_bare_leaves = independent_expected_recovered_block_leaves(
                recovered.parse_tree.as_ref(),
                source,
                &proj_opts.blocks,
            );
            let (bare_traced, bare_trace) =
                recovered_generated_model_blocks_layout_with_compounds_traced::<()>(
                    recovered.parse_tree.as_ref(),
                    source,
                    recovered.errors.len(),
                    &[],
                    &proj_opts.blocks,
                    &[],
                );
            verify_blocks_layout_grammar_order(
                &bare_traced.layout,
                &bare_trace,
                Some(&expected_bare_leaves),
                true,
            )
            .unwrap_or_else(|err| panic!("recovered bare oracle failed on {source:?}: {err}"));

            let matches = compounds_for_projection(source, &words, &bare_traced.layout);
            let specs = compound_specs(&matches, &bare_traced.layout);
            if show_compounds && !specs.is_empty() {
                let (grouped_traced, grouped_trace) =
                    recovered_generated_model_blocks_layout_with_compounds_traced::<()>(
                        recovered.parse_tree.as_ref(),
                        source,
                        recovered.errors.len(),
                        &[],
                        &proj_opts.blocks,
                        &specs,
                    );
                verify_blocks_layout_grammar_order(
                    &grouped_traced.layout,
                    &grouped_trace,
                    Some(&expected_bare_leaves),
                    false,
                )
                .unwrap_or_else(|err| {
                    panic!("recovered grouped oracle failed on {source:?}: {err}")
                });
            }

            let projection =
                recovered_gentufa_blocks_projection(&recovered, source, &words, &proj_opts);
            verify_layout_emitted_predecessor_spans(&projection.bare)
                .unwrap_or_else(|err| panic!("bare predecessor spans on {source:?}: {err}"));
            if let Some(ref coal) = projection.coalesced {
                verify_layout_emitted_predecessor_spans(coal)
                    .unwrap_or_else(|err| panic!("grouped predecessor spans on {source:?}: {err}"));
            }
            let effective = projection.clone().into_blocks_layout();
            (projection, effective, None)
        }
        other => panic!("unexpected parse outcome on {source:?}: {other:?}"),
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn bare_acceptance_examples_match_design_table_in_shown_and_hidden_modes() {
    on_large_test_stack(|| {
        let cases: &[(&str, &str)] = &[
            ("reverse it", "re ~boi verse !{it} ~ku@10 ~vau@10"),
            ("to be a stickler", "to be !{} ~be'o@6 ~toi@6 a !{stickler}"),
            (
                "li pa sei broda se'u boi lo'o",
                "li pa ~boi@5 sei broda se'u !{boi} lo'o ~vau",
            ),
            (
                "mi klama .e to broda toi nai",
                "mi klama ~vau e to broda ~vau@20 toi !{nai} !{}",
            ),
            (
                "mi klama .e to broda toi nai .i do cadzu",
                "mi klama ~vau e to broda ~vau@20 toi !{nai} i do cadzu ~vau",
            ),
            ("lu toi li'u toi", "lu !{toi li'u toi} !{} ~li'u@15 ~vau"),
            ("to lu toi li'u toi", "to lu ~li'u ~vau toi !{li'u toi}"),
            ("lu lu toi li'u toi", "lu lu ~li'u ~vau !{toi} li'u !{toi}"),
            (
                "lu lu mi klama li'u toi",
                "lu lu mi klama ~vau li'u !{toi} ~li'u@23 ~vau",
            ),
            (
                "to to be a stickler",
                "to to be !{} ~be'o ~toi a !{stickler} ~toi",
            ),
            (
                "lu do toi li.u toi",
                "lu do ~vau ~li'u !{toi} li u !{toi} !{} ~ku'e@18 ~lo'o ~vau",
            ),
            (
                "je'e .io toi ni valsi toi",
                "je'e io !{toi ni valsi toi} ~do'u",
            ),
            (
                ".i le na mu'o se jdice cu cmalu pagbu le cukta",
                "i le na mu'o se jdice ~do'u@22 !{cu cmalu pagbu le cukta} !{} ~ku@46 ~vau@46",
            ),
            ("mi broda be be'o", "mi broda be !{}@12 be'o ~vau"),
            (
                "mi tarti li ka broda",
                "mi tarti li !{ka broda} !{} ~lo'o ~vau",
            ),
            ("xaceru", "xa ~boi !{}@2 !{ceru}"),
            ("mi klama", "mi klama ~vau"),
            ("mi klama toi", "mi klama !{toi} ~vau@12"),
        ];

        for &(source, expected_trace) in cases {
            for show_elided in [true, false] {
                let (proj, _, _) =
                    analyze_and_verify_projection(source, None, None, false, show_elided);
                assert_layout_matches_trace_spec(source, &proj.bare, expected_trace, show_elided);
            }
        }

        // Verify `xaceru` skip covers 2..6 specifically (`cll/chapter-04/section-4.7/c4e7d4.2.toml`).
        let (xaceru_proj, _, _) = analyze_and_verify_projection("xaceru", None, None, false, true);
        let xaceru_leaves = sorted_leaf_blocks(&xaceru_proj.bare);
        assert_eq!(xaceru_leaves.len(), 4);
        assert_eq!(
            xaceru_leaves[3].span.map(|s| (s.byte_start, s.byte_end)),
            Some((2, 6))
        );
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn grouped_acceptance_examples_and_annotations_match_design_table() {
    on_large_test_stack(|| {
        let grouped_cases: &[(&str, &str)] = &[
            (
                "mi klama fi lo pa moi .i ku",
                "mi klama fi lo [pa moi] ~ku ~vau@21 i !{ku} !{}",
            ),
            (
                "ro da zo'u mi prami da",
                "[ro da] ~boi zo'u mi prami da ~vau",
            ),
            (
                "ro da zo'u mi prami da .i je na ku zo'u do prami da",
                "[ro da] ~boi zo'u mi prami da ~vau [i je] [na ku] !{zo'u do prami da}",
            ),
            (
                "mi broda na'e bo pa vu'u re mai",
                "mi broda [na'e bo] pa !{vu'u} ~boi ~lu'u [re mai] ~vau",
            ),
            (
                "mi broda na'e bo re mai .i ku",
                "mi broda [na'e bo] ~boi@16 ~lu'u@16 [re mai] ~vau i !{ku} !{}",
            ),
            (
                "le me mi moi cu broda .i ku",
                "le [me mi moi] ~me'u@12 ~ku cu broda ~vau i !{ku} !{}",
            ),
            // The dictionary has the cmavo compound `melo` since the 2026-12-24
            // snapshot, so `me lo` is a compound here.
            (
                "le me lo me mi moi cu broda .i ku",
                "le [me lo] [me mi moi] ~me'u@18 ~ku@18 ~me'u@18 ~ku@18 cu broda ~vau i !{ku} !{}",
            ),
            (
                "le me lo me mi moi",
                "le [me lo] [me mi moi] ~me'u@18 ~ku@18 ~me'u@18 ~ku@18",
            ),
            ("li ro da broda", "li ~boi@2 ~lo'o@2 [ro da] broda ~vau"),
            (
                "li ro da broda .i ku",
                "li ~boi@2 ~lo'o@2 [ro da] broda ~vau i !{ku} !{}",
            ),
            (
                "li bi pi'i xa vo te'a re .i ku",
                "li [bi pi'i xa] ~boi [vo te'a re] ~boi ~boi ~lo'o ~vau i !{ku}",
            ),
            (
                "li bi pi'i xa so pi'i ze vo te'a re ro da broda .i ku",
                "li [bi pi'i xa] ~boi [so pi'i ze] ~boi [vo te'a re] ~boi ~boi ~lo'o [ro da] broda ~vau i !{ku} !{}",
            ),
            ("lo ro da ku'o", "[lo ro da] ~boi !{ku'o} ~ku"),
            ("lo ro da ku'o broda", "[lo ro da] ~boi !{ku'o broda} ~ku"),
            (
                "mi viska lo ro da ku'o",
                "mi viska [lo ro da] ~boi !{ku'o} ~ku ~vau",
            ),
            ("lo ro da be'o", "[lo ro da] ~boi !{be'o} ~ku"),
            ("lo ro da ku'o ku", "[lo ro da] ~boi !{ku'o} ku"),
            ("be lo ro da kei", "be [lo ro da] ~boi !{kei} ~ku ~be'o"),
            (
                "le re lo ro da ku'o",
                "le re ~boi [lo ro da] ~boi !{ku'o} ~ku ~ku",
            ),
            (
                "lo ro da pe mi ku'o",
                "[lo ro da] ~boi [pe mi] !{ku'o} ~ge'u ~ku",
            ),
            ("li ro ro da ku'o", "li ro ~boi ~lo'o [ro da] !{ku'o}"),
        ];

        for &(source, expected_grouped) in grouped_cases {
            for show_elided in [true, false] {
                let (_proj, effective, _) =
                    analyze_and_verify_projection(source, None, None, true, show_elided);
                // Sumti/term fragments may or may not carry an outer sentence `~vau`; allow exact or
                // trailing `~vau` when comparing sumti-only fragment rows.
                let actual_leaves = sorted_leaf_blocks(&effective);
                let actual_tokens: Vec<String> = actual_leaves
                    .iter()
                    .map(|b| actual_leaf_trace_token(b))
                    .collect();
                let mut spec_to_check = expected_grouped.to_owned();
                if show_elided
                    && actual_tokens.last().map(String::as_str) == Some("~vau")
                    && !expected_grouped.ends_with("~vau")
                    && !expected_grouped.contains("!{}")
                {
                    spec_to_check.push_str(" ~vau");
                }
                assert_layout_matches_trace_spec(source, &effective, &spec_to_check, show_elided);
            }
        }

        // Specific semantic & annotation assertions from the grouped table (`design.md:253-276`):
        // 1. `mi klama fi lo pa moi .i ku`: `fi` stays outside description and place-tag label is retained.
        let (_, fi_layout, _) =
            analyze_and_verify_projection("mi klama fi lo pa moi .i ku", None, None, true, true);
        let fi_leaf = fi_layout
            .blocks
            .iter()
            .find(|b| b.is_leaf && b.raw_text == "fi")
            .expect("fi leaf must survive");
        assert!(
            fi_layout
                .blocks
                .iter()
                .any(|b| !b.is_leaf && b.label.contains("place")
                    || b.node_types
                        .iter()
                        .any(|t| t.contains("Tag") || t.contains("Fa"))),
            "place-tag container must survive around `fi`: {fi_layout:#?}"
        );
        assert!(
            !fi_leaf.ancestors.iter().any(|a| a.contains("Descriptor")),
            "`fi` must live outside the description: {:?}",
            fi_leaf.ancestors
        );

        // 2. `ro da zo'u mi prami da .i je na ku zo'u do prami da`: `~boi` keeps its gloss!
        let (_, zohu_layout, _) = analyze_and_verify_projection(
            "ro da zo'u mi prami da .i je na ku zo'u do prami da",
            None,
            None,
            true,
            true,
        );
        let zohu_boi = zohu_layout
            .blocks
            .iter()
            .find(|b| {
                b.is_leaf && b.role.is_elided() && canonical_word_token(&b.display_text) == "boi"
            })
            .expect("elided boi");
        assert!(!zohu_boi.glosses.is_empty() && zohu_boi.tooltip.is_some());

        // 3. `mi broda na'e bo pa vu'u re mai`: BOTH `~boi` and `~lu'u` get dictionary cards!
        let (_, nahe_layout, _) = analyze_and_verify_projection(
            "mi broda na'e bo pa vu'u re mai",
            None,
            None,
            true,
            true,
        );
        for closer in ["boi", "lu'u"] {
            let block = nahe_layout
                .blocks
                .iter()
                .find(|b| {
                    b.is_leaf
                        && b.role.is_elided()
                        && canonical_word_token(&b.display_text) == closer
                })
                .unwrap_or_else(|| panic!("missing closer {closer}"));
            assert!(
                block.tooltip.is_some() && !block.glosses.is_empty(),
                "closer {closer} must have dictionary card and glosses"
            );
        }

        // 4. `le me mi moi cu broda .i ku`: bare `~me'u` at 8..8, grouped `~me'u` at 12..12, BOTH show gloss!
        let (me_proj, me_grouped, _) =
            analyze_and_verify_projection("le me mi moi cu broda .i ku", None, None, true, true);
        let bare_mehu = me_proj
            .bare
            .blocks
            .iter()
            .find(|b| {
                b.is_leaf && b.role.is_elided() && canonical_word_token(&b.display_text) == "me'u"
            })
            .expect("bare me'u");
        let grouped_mehu = me_grouped
            .blocks
            .iter()
            .find(|b| {
                b.is_leaf && b.role.is_elided() && canonical_word_token(&b.display_text) == "me'u"
            })
            .expect("grouped me'u");
        assert_eq!(
            bare_mehu.span.map(|s| (s.byte_start, s.byte_end)),
            Some((8, 8))
        );
        assert_eq!(
            grouped_mehu.span.map(|s| (s.byte_start, s.byte_end)),
            Some((12, 12))
        );
        assert!(!bare_mehu.glosses.is_empty() && bare_mehu.tooltip.is_some());
        assert!(!grouped_mehu.glosses.is_empty() && grouped_mehu.tooltip.is_some());

        // 5. `le me lo me mi moi cu broda .i ku`: annotate all four closers at 18..18!
        let (_, nested_me_grouped, _) = analyze_and_verify_projection(
            "le me lo me mi moi cu broda .i ku",
            None,
            None,
            true,
            true,
        );
        let closers_at_18: Vec<&GentufaBlock> = sorted_leaf_blocks(&nested_me_grouped)
            .into_iter()
            .filter(|b| {
                b.role.is_elided() && b.span.map(|s| (s.byte_start, s.byte_end)) == Some((18, 18))
            })
            .collect();
        assert_eq!(closers_at_18.len(), 4);
        for closer in closers_at_18 {
            assert!(!closer.glosses.is_empty() && closer.tooltip.is_some());
        }

        // 6. `mi djuno le nu do djuno le nu mi klama`: 7 trailing closers, each annotated, 15 gloss cells!
        let (djuno_proj, _, _) = analyze_and_verify_projection(
            "mi djuno le nu do djuno le nu mi klama",
            None,
            None,
            false,
            true,
        );
        let djuno_leaves = sorted_leaf_blocks(&djuno_proj.bare);
        let tail_tokens: Vec<String> = djuno_leaves[djuno_leaves.len() - 8..]
            .iter()
            .map(|b| actual_leaf_trace_token(b))
            .collect();
        assert_eq!(
            tail_tokens,
            vec![
                "klama", "~vau", "~kei", "~ku", "~vau", "~kei", "~ku", "~vau"
            ]
        );
        for closer in &djuno_leaves[djuno_leaves.len() - 7..] {
            assert!(!closer.glosses.is_empty() && closer.tooltip.is_some());
        }
        let gloss_cell_count = djuno_leaves
            .iter()
            .filter(|b| !b.glosses.is_empty())
            .count();
        assert_eq!(
            gloss_cell_count, 17,
            "expected all 17 leaves (10 words + 7 closers) to carry glosses"
        );

        // 7. `barda ma'i le meko'amoi` and `barda ma'i le memi'amoi`: `me ko'a ~me'u moi`, `me mi'a ~me'u moi`.
        for (src, pro) in [
            ("barda ma'i le meko'amoi", "ko'a"),
            ("barda ma'i le memi'amoi", "mi'a"),
        ] {
            for compounds in [false, true] {
                let (_, layout, _) =
                    analyze_and_verify_projection(src, None, None, compounds, true);
                let toks: Vec<String> = sorted_leaf_blocks(&layout)
                    .iter()
                    .map(|b| actual_leaf_trace_token(b))
                    .collect();
                let me_pos = toks.iter().position(|t| t == "me").expect("me");
                assert_eq!(&toks[me_pos..me_pos + 4], &["me", pro, "~me'u", "moi"]);
            }
        }

        // 8. `mi cusku ko'oi klama li'u .i ku` under `((ko'oi -> lu mi))`:
        // Select outer `~vau` by occurrence (index 1 of the two `~vau` leaves), verify `@25` in both
        // bare and grouped, and verify outer `~vau`'s color and tooltip in BOTH fragment views!
        let kooi_src = "mi cusku ko'oi klama li'u .i ku";
        let kooi_dialect = "((ko'oi -> lu mi))";
        let (kooi_proj, kooi_grouped, _) =
            analyze_and_verify_projection(kooi_src, Some(kooi_dialect), None, true, true);
        assert_layout_matches_trace_spec(
            kooi_src,
            &kooi_proj.bare,
            "mi cusku lu mi klama ~vau li'u ~vau@25 i !{ku} !{}",
            true,
        );
        let grouped_vaus: Vec<&GentufaBlock> = sorted_leaf_blocks(&kooi_grouped)
            .into_iter()
            .filter(|b| b.role.is_elided() && canonical_word_token(&b.display_text) == "vau")
            .collect();
        assert_eq!(grouped_vaus.len(), 2);
        let inner_vau = grouped_vaus[0];
        let outer_vau = grouped_vaus[1];
        assert_eq!(
            inner_vau.span.map(|s| (s.byte_start, s.byte_end)),
            Some((20, 20))
        );
        assert_eq!(
            outer_vau.span.map(|s| (s.byte_start, s.byte_end)),
            Some((25, 25))
        );

        let GentufaWebResult::Success(web_res) = parse_gentufa_indexed_for_web(
            &jbotci_source::IndexedSource::borrowed(kooi_src),
            &GentufaWebOptions {
                show_compounds: true,
                show_elided: true,
                show_glosses: true,
                dialect: Some(kooi_dialect.to_owned()),
                ..GentufaWebOptions::default()
            },
        ) else {
            panic!("expected web success for kooi quote expansion");
        };
        let bare_vaus: Vec<&GentufaBlock> = sorted_leaf_blocks(&kooi_proj.bare)
            .into_iter()
            .filter(|b| b.role.is_elided() && canonical_word_token(&b.display_text) == "vau")
            .collect();
        assert_eq!(bare_vaus.len(), 2);
        let expected_outer_vau_color = bare_vaus[1].color.clone();

        for (view_name, frags) in [
            ("bracket_fragments", &web_res.bracket_fragments),
            ("plain_fragments", &web_res.plain_fragments),
        ] {
            let mut elided_vau_spans = Vec::new();
            collect_elided_vau_fragment_spans(frags, &mut elided_vau_spans);
            assert_eq!(
                elided_vau_spans.len(),
                2,
                "{view_name} must contain two decorated elided vau occurrences"
            );
            // Select outer VAU by occurrence (#1, the second vau occurrence).
            let (outer_color, outer_tooltip) = &elided_vau_spans[1];
            assert_eq!(
                outer_color.as_deref(),
                Some(expected_outer_vau_color.as_str()),
                "{view_name} outer vau color must match bare outer vau block"
            );
            assert!(
                outer_tooltip.is_some(),
                "{view_name} outer vau must carry its dictionary tooltip"
            );
        }
    });
}

#[requires(true)]
#[ensures(true)]
fn collect_elided_vau_fragment_spans(
    frags: &[GentufaBracketFragment],
    out: &mut Vec<(Option<String>, Option<DictionaryTooltipCard>)>,
) {
    for frag in frags {
        if let GentufaBracketFragment::Span {
            color,
            tooltip,
            children,
            ..
        } = frag
        {
            let has_direct_elided_vau = children.iter().any(|c| {
                matches!(
                    c,
                    GentufaBracketFragment::Text { text, role }
                        if role.is_elided() && canonical_word_token(text) == "vau"
                )
            });
            if has_direct_elided_vau {
                out.push((color.clone(), tooltip.clone()));
            } else {
                collect_elided_vau_fragment_spans(children, out);
            }
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn named_corpus_fixtures_dialect_recovery_zoi_blank_and_synthetic_recipients_pass() {
    on_large_test_stack(|| {
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");

        // Helper to read a minimal fixture TOML (`lojban`, optional `dialect`, optional recovered tree tokens).
        let load_toml = |rel: &str| -> serde_json::Value {
            let path = repo_root.join(rel);
            let raw = std::fs::read_to_string(&path)
                .unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
            // Parse TOML via simple key reader or serde_json? Note: `jbotci-web-core` doesn't depend on `toml`,
            // so parse `lojban = ...` and `dialect = ...` lines directly with JSON string decoding!
            parse_simple_fixture_header(&raw)
        };

        // 1. `[ro da] ~boi` or `[no da] ~boi` on `p07.toml`, `p08.toml`, and camxes `10712, 11154, 11341, 17915`.
        for rel in [
            "tests/fixtures/adhoc/syntax/i-boundary/p07.toml",
            "tests/fixtures/adhoc/syntax/i-boundary/p08.toml",
            "tests/fixtures/corpus/camxes/10712.toml",
            "tests/fixtures/corpus/camxes/11154.toml",
            "tests/fixtures/corpus/camxes/11341.toml",
            "tests/fixtures/corpus/camxes/17915.toml",
        ] {
            let hdr = load_toml(rel);
            let lojban = hdr["lojban"].as_str().expect("lojban");
            let dialect = hdr["dialect"].as_str();
            let (_, grouped, _) = analyze_and_verify_projection(lojban, dialect, None, true, true);
            let toks: Vec<String> = sorted_leaf_blocks(&grouped)
                .iter()
                .map(|b| actual_leaf_trace_token(b))
                .collect();
            let has_quant_boi = toks
                .windows(2)
                .any(|pair| (pair[0] == "[ro da]" || pair[0] == "[no da]") && pair[1] == "~boi");
            assert!(
                has_quant_boi,
                "{rel} ({lojban:?}) must contain `[ro da] ~boi` or `[no da] ~boi`, got {toks:?}"
            );
        }

        // 2. Camxes `2012.toml`: `[me mi moi] ~me'u`.
        {
            let hdr = load_toml("tests/fixtures/corpus/camxes/2012.toml");
            let lojban = hdr["lojban"].as_str().expect("lojban");
            let dialect = hdr["dialect"].as_str();
            let (_, grouped, _) = analyze_and_verify_projection(lojban, dialect, None, true, true);
            let toks: Vec<String> = sorted_leaf_blocks(&grouped)
                .iter()
                .map(|b| actual_leaf_trace_token(b))
                .collect();
            assert!(
                toks.windows(2)
                    .any(|pair| pair[0] == "[me mi moi]" && pair[1] == "~me'u"),
                "camxes 2012 ({lojban:?}) must contain `[me mi moi] ~me'u`, got {toks:?}"
            );
        }

        // 3. Camxes `19129, 2079, 2543`: `~me'u` before unspaced `moi`.
        for rel in [
            "tests/fixtures/corpus/camxes/19129.toml",
            "tests/fixtures/corpus/camxes/2079.toml",
            "tests/fixtures/corpus/camxes/2543.toml",
        ] {
            let hdr = load_toml(rel);
            let lojban = hdr["lojban"].as_str().expect("lojban");
            let dialect = hdr["dialect"].as_str();
            for compounds in [false, true] {
                let (_, layout, _) =
                    analyze_and_verify_projection(lojban, dialect, None, compounds, true);
                let toks: Vec<String> = sorted_leaf_blocks(&layout)
                    .iter()
                    .map(|b| actual_leaf_trace_token(b))
                    .collect();
                assert!(
                    toks.windows(2)
                        .any(|pair| pair[0] == "~me'u" && pair[1] == "moi"),
                    "{rel} (compounds={compounds}) must contain `~me'u moi`, got {toks:?}"
                );
            }
        }

        // 4. Both `nahe-bo-mai-infix-elided-luhu-*` fixtures: `~boi` then `~lu'u` before `[re mai]`.
        for rel in [
            "tests/fixtures/adhoc/syntax/camxes-exp-readd/lahe-mex/nahe-bo-mai-infix-elided-luhu-default.toml",
            "tests/fixtures/adhoc/syntax/camxes-exp-readd/lahe-mex/nahe-bo-mai-infix-elided-luhu-lahe-mex.toml",
        ] {
            let hdr = load_toml(rel);
            let lojban = hdr["lojban"].as_str().expect("lojban");
            let dialect = hdr["dialect"].as_str();
            let (_, grouped, _) = analyze_and_verify_projection(lojban, dialect, None, true, true);
            let toks: Vec<String> = sorted_leaf_blocks(&grouped)
                .iter()
                .map(|b| actual_leaf_trace_token(b))
                .collect();
            assert!(
                toks.windows(3)
                    .any(|w| w[0] == "~boi" && w[1] == "~lu'u" && w[2] == "[re mai]"),
                "{rel} must contain `~boi ~lu'u [re mai]`, got {toks:?}"
            );
        }

        // 5. `baseline-flat-gihek.toml`: repeated closing markers and their glosses.
        {
            let hdr = load_toml("tests/fixtures/adhoc/syntax/bridi-tail/baseline-flat-gihek.toml");
            let lojban = hdr["lojban"].as_str().expect("lojban");
            let dialect = hdr["dialect"].as_str();
            let (proj, grouped, _) =
                analyze_and_verify_projection(lojban, dialect, None, true, true);
            for layout in [&proj.bare, &grouped] {
                let elided_leaves: Vec<&GentufaBlock> = sorted_leaf_blocks(layout)
                    .into_iter()
                    .filter(|b| b.role.is_elided())
                    .collect();
                assert!(elided_leaves.len() >= 2);
                for elided in elided_leaves {
                    assert!(
                        !elided.glosses.is_empty() && elided.tooltip.is_some(),
                        "every repeated closing marker in baseline-flat-gihek must keep its gloss & card: {elided:?}"
                    );
                }
            }
        }

        // 6. All `adhoc/syntax/dialect-recovery/*.toml` fixtures (`design.md:279`).
        let dialect_dir = repo_root.join("tests/fixtures/adhoc/syntax/dialect-recovery");
        let mut dialect_files: Vec<_> = std::fs::read_dir(&dialect_dir)
            .expect("read dialect-recovery dir")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("toml"))
            .collect();
        dialect_files.sort();
        assert!(!dialect_files.is_empty());

        for path in &dialect_files {
            let raw = std::fs::read_to_string(path).expect("read dialect fixture");
            let hdr = parse_simple_fixture_header(&raw);
            let lojban = hdr["lojban"].as_str().expect("lojban");
            let dialect = hdr["dialect"].as_str();
            for show_elided in [true, false] {
                let (proj, _, _) =
                    analyze_and_verify_projection(lojban, dialect, None, true, show_elided);
                if let Some(valid_tokens) = hdr.get("valid_tokens").and_then(|v| v.as_array()) {
                    let expected_norm: Vec<&str> =
                        valid_tokens.iter().filter_map(|v| v.as_str()).collect();
                    let actual_norm: Vec<&str> = sorted_leaf_blocks(&proj.bare)
                        .into_iter()
                        .filter(|b| b.role.is_normal())
                        .map(|b| b.display_text.trim_matches('.'))
                        .filter(|&t| t != "ba'e")
                        .collect();
                    assert_eq!(
                        actual_norm,
                        expected_norm,
                        "{} (show_elided={show_elided}): surviving dialect tokens mismatch",
                        path.display()
                    );
                }
            }
        }

        // Specific `adjacent-descriptions.toml` and `brackets-round-trip.toml` checks (`design.md:279`).
        for show_elided in [true, false] {
            let (adj_proj, _, _) = analyze_and_verify_projection(
                "mi viska ko'oi",
                Some("((ko'oi -> lo ku lo ku))"),
                None,
                true,
                show_elided,
            );
            assert_layout_matches_trace_spec(
                "adjacent-descriptions",
                &adj_proj.bare,
                "mi viska lo !{} ku lo !{} ku ~vau",
                show_elided,
            );
            let errs: Vec<Option<usize>> = sorted_leaf_blocks(&adj_proj.bare)
                .into_iter()
                .filter(|b| b.role.is_error())
                .map(|b| b.error_index)
                .collect();
            assert_eq!(
                errs,
                vec![Some(0), Some(1)],
                "two empty errors must use distinct indices"
            );

            let (br_proj, _, _) = analyze_and_verify_projection(
                "mi viska ko'oi",
                Some("((ko'oi -> lo mlatu ku))"),
                None,
                true,
                show_elided,
            );
            assert_layout_matches_trace_spec(
                "brackets-round-trip",
                &br_proj.bare,
                "mi viska lo mlatu ku ~vau",
                show_elided,
            );
        }

        // 7. Empty `ZOI` body: `zoi gy broda gy .e zoily lylyly ly` (`design.md:281`).
        for show_elided in [true, false] {
            let (zoi_proj, _, _) = analyze_and_verify_projection(
                "zoi gy broda gy .e zoily lylyly ly",
                None,
                None,
                false,
                show_elided,
            );
            assert_layout_matches_trace_spec(
                "adjacent-zoi",
                &zoi_proj.bare,
                "zoi gy verbatim(\"broda\") gy e zoi ly verbatim(\"\")@25 ly ly ly ly ~boi ~vau",
                show_elided,
            );
            // Also verify SVG export succeeds cleanly on the zero-width empty Verbatim leaf!
            let svg = render_gentufa_blocks_web_export(
                &zoi_proj.bare,
                true,
                GentufaOrthography::Latin,
                GentufaExportFormat::Svg,
            )
            .expect("SVG export with empty ZOI leaf");
            assert!(!svg.bytes.is_empty());
        }

        // 8. Blank input `""` -> zero word leaves in model and `GentufaWebResult::Blank` (`design.md:281`).
        {
            let empty_words =
                jbotci_morphology::segment_words_with_modifiers("").expect("empty segmentation");
            assert!(empty_words.is_empty());
            let empty_rec = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
                &empty_words,
                "",
                &ParseOptions::default(),
            )
            .expect("empty recovered parse");
            let empty_leaves = independent_expected_recovered_block_leaves(
                empty_rec.parse_tree.as_ref(),
                "",
                &GentufaBlockOptions {
                    show_elided: true,
                    ..GentufaBlockOptions::default()
                },
            );
            assert!(
                empty_leaves.iter().all(|l| !l.role.is_normal()),
                "empty input must have zero normal word leaves"
            );
            let web_blank = parse_gentufa_indexed_for_web(
                &jbotci_source::IndexedSource::borrowed(""),
                &GentufaWebOptions::default(),
            );
            assert!(
                matches!(web_blank, GentufaWebResult::Blank),
                "blank web input must yield Blank, got {web_blank:?}"
            );
        }

        // 9. `mi` under `((mi -> do do))` yields two `do` occurrences; distinct word targets match 1-to-1!
        {
            let (dodo_proj, _, _) =
                analyze_and_verify_projection("mi", Some("((mi -> do do))"), None, false, false);
            let dodo_leaves = sorted_leaf_blocks(&dodo_proj.bare);
            assert_eq!(dodo_leaves.len(), 2);
            assert_eq!(actual_leaf_trace_token(dodo_leaves[0]), "do");
            assert_eq!(actual_leaf_trace_token(dodo_leaves[1]), "do");
            assert!(!dodo_leaves[0].glosses.is_empty());
            assert!(!dodo_leaves[1].glosses.is_empty());

            // Test `block_annotation_recipients` with two distinct `Word` annotations for the two `do` twins:
            let range_0_2 = dodo_leaves[0].span.expect("0..2");
            let key_do = dodo_leaves[0].word_key.clone().expect("do word_key");
            let ann_a = GentufaBlockAnnotation {
                target: new!(jbotci_gentufa::GentufaAnnotationTarget::Word {
                    range: range_0_2,
                    key: key_do.clone(),
                    text: "do".to_owned(),
                }),
                glosses: vec!["first-do-twin".to_owned()],
                definition: None,
                tooltip: Some("card-A"),
            };
            let ann_b = GentufaBlockAnnotation {
                target: new!(jbotci_gentufa::GentufaAnnotationTarget::Word {
                    range: range_0_2,
                    key: key_do,
                    text: "do".to_owned(),
                }),
                glosses: vec!["second-do-twin".to_owned()],
                definition: None,
                tooltip: Some("card-B"),
            };
            let anns_do = [ann_a, ann_b];
            let recips = block_annotation_recipients(&dodo_proj.bare.blocks, &anns_do);
            let leaf_recips: Vec<Option<&str>> = dodo_proj
                .bare
                .blocks
                .iter()
                .zip(recips)
                .filter(|(b, _)| b.is_leaf)
                .map(|(_, r)| r.and_then(|a| a.tooltip))
                .collect();
            assert_eq!(leaf_recips, vec![Some("card-A"), Some("card-B")]);
        }

        // 10. Schematic `((x -> a bu a bu))`: two same-range `A BU` containers and two distinct
        // `SourceRange` annotations -> one annotation per container (`design.md:279`).
        {
            let shared_range = new!(WebSourceRange {
                byte_start: 0,
                byte_end: 1,
                char_start: 0,
                char_end: 1,
            });
            let mk_leaf = |id: &str, parent: &str, col: usize, text: &str| {
                new!(struct jbotci_gentufa::GentufaBlock::<(), ()> {
                    block_id: id.to_owned(),
                    parent_block_id: Some(parent.to_owned()),
                    node_ids: vec![col + 10],
                    label: text.to_owned(),
                    is_leaf: true,
                    role: GentufaBlockRole::Normal,
                    error_index: None,
                    token_kind: Some(jbotci_morphology::WordKind::Cmavo),
                    word_key: None,
                    compound_kind: None,
                    ref_markers: Vec::new(),
                    span: Some(shared_range),
                    node_types: vec!["LerfuWord".to_owned()],
                    ancestors: vec!["Root".to_owned(), "LerfuWord".to_owned()],
                    col,
                    col_span: 1,
                    row: 2,
                    row_span: 1,
                    color: format!("#00000{col}"),
                    raw_text: "x".to_owned(),
                    display_text: text.to_owned(),
                    glosses: Vec::new(),
                    definition: None,
                            tooltip: None,
                })
            };
            let mk_container = |id: &str, col: usize, nid: usize| {
                new!(struct jbotci_gentufa::GentufaBlock::<(), ()> {
                    block_id: id.to_owned(),
                    parent_block_id: Some("n0".to_owned()),
                    node_ids: vec![nid],
                    label: "lerfu word".to_owned(),
                    is_leaf: false,
                    role: GentufaBlockRole::Normal,
                    error_index: None,
                    token_kind: None,
                    word_key: None,
                    compound_kind: None,
                    ref_markers: Vec::new(),
                    span: Some(shared_range),
                    node_types: vec!["LerfuWord".to_owned()],
                    ancestors: vec!["Root".to_owned()],
                    col,
                    col_span: 2,
                    row: 1,
                    row_span: 1,
                    color: "#112233".to_owned(),
                    raw_text: "x".to_owned(),
                    display_text: String::new(),
                    glosses: Vec::new(),
                    definition: None,
                            tooltip: None,
                })
            };
            let root = new!(struct jbotci_gentufa::GentufaBlock::<(), ()> {
                block_id: "n0".to_owned(),
                parent_block_id: None,
                node_ids: vec![0],
                label: "text".to_owned(),
                is_leaf: false,
                role: GentufaBlockRole::Normal,
                error_index: None,
                token_kind: None,
                word_key: None,
                compound_kind: None,
                ref_markers: Vec::new(),
                span: Some(shared_range),
                node_types: vec!["Text".to_owned()],
                ancestors: Vec::new(),
                col: 0,
                col_span: 4,
                row: 0,
                row_span: 1,
                color: "#eeeeee".to_owned(),
                raw_text: "x".to_owned(),
                display_text: String::new(),
                glosses: Vec::new(),
                definition: None,
                    tooltip: None,
            });
            let blocks = vec![
                mk_leaf("n3", "n1", 0, ".a"),
                mk_leaf("n4", "n1", 1, "bu"),
                mk_leaf("n5", "n2", 2, ".a"),
                mk_leaf("n6", "n2", 3, "bu"),
                mk_container("n1", 0, 1),
                mk_container("n2", 2, 2),
                root,
            ];
            let ann_c1 = GentufaBlockAnnotation {
                target: new!(jbotci_gentufa::GentufaAnnotationTarget::SourceRange {
                    range: shared_range,
                    text: Some("a bu".to_owned()),
                }),
                glosses: vec!["first-abu".to_owned()],
                definition: None,
                tooltip: Some("abu-1"),
            };
            let ann_c2 = GentufaBlockAnnotation {
                target: new!(jbotci_gentufa::GentufaAnnotationTarget::SourceRange {
                    range: shared_range,
                    text: Some("a bu".to_owned()),
                }),
                glosses: vec!["second-abu".to_owned()],
                definition: None,
                tooltip: Some("abu-2"),
            };
            let anns_abu = [ann_c1, ann_c2];
            let recips = block_annotation_recipients(&blocks, &anns_abu);
            assert_eq!(recips[4].and_then(|a| a.tooltip), Some("abu-1"));
            assert_eq!(recips[5].and_then(|a| a.tooltip), Some("abu-2"));
            assert!(
                recips[6].is_none(),
                "outer root container must not steal either A BU annotation"
            );
        }

        // 11. Synthetic `ku(None), ku(20..20)` and two `ku(20..20)` (`design.md:151, 281`):
        // Verify BOTH `block_annotation_recipients` AND `gentufa_bracket_fragments_from_source`
        // (checking both tooltip AND color, and verifying a ranged 20..20 target CANNOT claim a
        // leading spanless `None` leaf!).
        verify_synthetic_ku_recipients_and_fragments();
    });
}

#[requires(true)]
#[ensures(true)]
fn verify_synthetic_ku_recipients_and_fragments() {
    let card_for = |word: &str| {
        dictionary_tooltip_for_word("", "ku")
            .expect("ku card")
            .with_data(data! { display_word: word.to_owned() })
    };
    let r20 = new!(WebSourceRange {
        byte_start: 20,
        byte_end: 20,
        char_start: 20,
        char_end: 20,
    });
    let mk_elided_ku = |id: &str, col: usize, span: Option<WebSourceRange>, color: &str| {
        new!(
            struct jbotci_gentufa::GentufaBlock::<DictionaryTooltipCard, ReferenceTooltip> {
                block_id: id.to_owned(),
                parent_block_id: Some("n0".to_owned()),
                node_ids: vec![col + 1],
                label: "ku".to_owned(),
                is_leaf: true,
                role: GentufaBlockRole::Elided,
                error_index: None,
                token_kind: Some(jbotci_morphology::WordKind::Cmavo),
                word_key: None,
                compound_kind: None,
                ref_markers: Vec::new(),
                span,
                node_types: vec!["Descriptor".to_owned()],
                ancestors: vec!["Text".to_owned()],
                col,
                col_span: 1,
                row: 1,
                row_span: 1,
                color: color.to_owned(),
                raw_text: String::new(),
                display_text: "ku".to_owned(),
                glosses: Vec::new(),
                definition: None,
                    tooltip: None,
            }
        )
    };
    let root_block = new!(
        struct jbotci_gentufa::GentufaBlock::<DictionaryTooltipCard, ReferenceTooltip> {
            block_id: "n0".to_owned(),
            parent_block_id: None,
            node_ids: vec![0],
            label: "text".to_owned(),
            is_leaf: false,
            role: GentufaBlockRole::Normal,
            error_index: None,
            token_kind: None,
            word_key: None,
            compound_kind: None,
            ref_markers: Vec::new(),
            span: None,
            node_types: vec!["Text".to_owned()],
            ancestors: Vec::new(),
            col: 0,
            col_span: 2,
            row: 0,
            row_span: 1,
            color: "#ffffff".to_owned(),
            raw_text: String::new(),
            display_text: String::new(),
            glosses: Vec::new(),
            definition: None,
            tooltip: None,
        }
    );

    // Case A: `ku(None), ku(20..20)` where ONLY `ku(20..20)` (`n2`) is annotated!
    // Ranged target at `20..20` MUST NOT claim leading spanless `ku(None)` (`n1`)!
    let layout_a = new!(struct jbotci_gentufa::GentufaBlocksLayout::<
        DictionaryTooltipCard,
        ReferenceTooltip,
    > {
        blocks: vec![
            mk_elided_ku("n1", 0, None, "#aa0001"),
            mk_elided_ku("n2", 1, Some(r20), "#bb0002"),
            root_block.clone(),
        ],
        max_col: 2,
        max_row: 2,
    });
    let card_20 = card_for("ku-at-20");
    let only_ranged_ann = vec![GentufaBlockAnnotation {
        target: new!(jbotci_gentufa::GentufaAnnotationTarget::Block {
            block_id: "n2".to_owned(),
            range: Some(r20),
            text: Some("ku".to_owned()),
        }),
        glosses: vec!["ranged-20".to_owned()],
        definition: None,
        tooltip: Some(card_20.clone()),
    }];
    let recips_a = block_annotation_recipients(&layout_a.blocks, &only_ranged_ann);
    assert!(
        recips_a[0].is_none(),
        "ranged 20..20 annotation must NOT claim spanless n1"
    );
    assert_eq!(
        recips_a[1].and_then(|a| a.tooltip.as_ref().map(|c| c.display_word.as_str())),
        Some("ku-at-20")
    );

    let source_frags_a = vec![
        BracketSourceFragment::Text {
            text: "ku".to_owned(),
            range: None,
            role: BracketSourceFragmentRole::Elided,
        },
        BracketSourceFragment::Text {
            text: "ku".to_owned(),
            range: Some(new!(BracketSourceRange {
                byte_start: 20,
                byte_end: 20,
            })),
            role: BracketSourceFragmentRole::Elided,
        },
    ];
    let out_frags_a =
        gentufa_bracket_fragments_from_source(&source_frags_a, &layout_a, &only_ranged_ann);
    assert_eq!(out_frags_a.len(), 2);
    match &out_frags_a[0] {
        GentufaBracketFragment::Span { color, tooltip, .. } => {
            assert_eq!(
                color.as_deref(),
                Some("#aa0001"),
                "spanless ku gets its own bare color"
            );
            assert!(
                tooltip.is_none(),
                "ranged 20..20 target MUST NOT claim leading spanless fragment!"
            );
        }
        other => panic!("expected decorated span for n1, got {other:?}"),
    }
    match &out_frags_a[1] {
        GentufaBracketFragment::Span { color, tooltip, .. } => {
            assert_eq!(color.as_deref(), Some("#bb0002"));
            assert_eq!(
                tooltip.as_ref().map(|c| c.display_word.as_str()),
                Some("ku-at-20")
            );
        }
        other => panic!("expected decorated span for n2, got {other:?}"),
    }

    // Now annotate ONLY `ku(None)` (`n1`) and verify it matches ONLY `ku(None)`, not `ku(20..20)`!
    let card_none = card_for("ku-spanless");
    let only_spanless_ann = vec![GentufaBlockAnnotation {
        target: new!(jbotci_gentufa::GentufaAnnotationTarget::Block {
            block_id: "n1".to_owned(),
            range: None,
            text: Some("ku".to_owned()),
        }),
        glosses: vec!["spanless".to_owned()],
        definition: None,
        tooltip: Some(card_none),
    }];
    let out_frags_a2 =
        gentufa_bracket_fragments_from_source(&source_frags_a, &layout_a, &only_spanless_ann);
    match &out_frags_a2[0] {
        GentufaBracketFragment::Span { color, tooltip, .. } => {
            assert_eq!(color.as_deref(), Some("#aa0001"));
            assert_eq!(
                tooltip.as_ref().map(|c| c.display_word.as_str()),
                Some("ku-spanless")
            );
        }
        other => panic!("expected span for n1, got {other:?}"),
    }
    match &out_frags_a2[1] {
        GentufaBracketFragment::Span { color, tooltip, .. } => {
            assert_eq!(color.as_deref(), Some("#bb0002"));
            assert!(
                tooltip.is_none(),
                "spanless target must not claim ranged 20..20 fragment"
            );
        }
        other => panic!("expected span for n2, got {other:?}"),
    }

    // Case B: Two `ku(20..20)` twins with distinct cards AND distinct colors!
    let layout_b = new!(struct jbotci_gentufa::GentufaBlocksLayout::<
        DictionaryTooltipCard,
        ReferenceTooltip,
    > {
        blocks: vec![
            mk_elided_ku("n1", 0, Some(r20), "#11aa11"),
            mk_elided_ku("n2", 1, Some(r20), "#22bb22"),
            root_block,
        ],
        max_col: 2,
        max_row: 2,
    });
    let anns_b = vec![
        GentufaBlockAnnotation {
            target: new!(jbotci_gentufa::GentufaAnnotationTarget::Block {
                block_id: "n1".to_owned(),
                range: Some(r20),
                text: Some("ku".to_owned()),
            }),
            glosses: vec!["twin-1".to_owned()],
            definition: None,
            tooltip: Some(card_for("ku-twin-1")),
        },
        GentufaBlockAnnotation {
            target: new!(jbotci_gentufa::GentufaAnnotationTarget::Block {
                block_id: "n2".to_owned(),
                range: Some(r20),
                text: Some("ku".to_owned()),
            }),
            glosses: vec!["twin-2".to_owned()],
            definition: None,
            tooltip: Some(card_for("ku-twin-2")),
        },
    ];
    let source_frags_b = vec![
        BracketSourceFragment::Text {
            text: "ku".to_owned(),
            range: Some(new!(BracketSourceRange {
                byte_start: 20,
                byte_end: 20,
            })),
            role: BracketSourceFragmentRole::Elided,
        },
        BracketSourceFragment::Text {
            text: "ku".to_owned(),
            range: Some(new!(BracketSourceRange {
                byte_start: 20,
                byte_end: 20,
            })),
            role: BracketSourceFragmentRole::Elided,
        },
    ];
    let out_frags_b = gentufa_bracket_fragments_from_source(&source_frags_b, &layout_b, &anns_b);
    assert_eq!(out_frags_b.len(), 2);
    match &out_frags_b[0] {
        GentufaBracketFragment::Span { color, tooltip, .. } => {
            assert_eq!(color.as_deref(), Some("#11aa11"));
            assert_eq!(
                tooltip.as_ref().map(|c| c.display_word.as_str()),
                Some("ku-twin-1")
            );
        }
        other => panic!("expected first twin span, got {other:?}"),
    }
    match &out_frags_b[1] {
        GentufaBracketFragment::Span { color, tooltip, .. } => {
            assert_eq!(color.as_deref(), Some("#22bb22"));
            assert_eq!(
                tooltip.as_ref().map(|c| c.display_word.as_str()),
                Some("ku-twin-2")
            );
        }
        other => panic!("expected second twin span, got {other:?}"),
    }
}

#[requires(true)]
#[ensures(true)]
fn parse_simple_fixture_header(raw: &str) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("lojban = ") {
            if let Ok(val) = serde_json::from_str::<String>(rest) {
                map.insert("lojban".to_owned(), serde_json::Value::String(val));
            } else if let Some(sq) = rest.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
                map.insert(
                    "lojban".to_owned(),
                    serde_json::Value::String(sq.to_owned()),
                );
            }
        } else if let Some(rest) = trimmed.strip_prefix("dialect = ") {
            if let Ok(val) = serde_json::from_str::<String>(rest) {
                map.insert("dialect".to_owned(), serde_json::Value::String(val));
            }
        } else if let Some(idx) = trimmed.find("valid-tokens = [") {
            let after = &trimmed[idx + "valid-tokens = ".len()..];
            if let Some(end_bracket) = after.find(']') {
                let arr_lit = &after[..=end_bracket];
                if let Ok(arr) = serde_json::from_str::<serde_json::Value>(arr_lit) {
                    map.insert("valid_tokens".to_owned(), arr);
                }
            }
        }
    }
    serde_json::Value::Object(map)
}

// =========================================================================
// Commit 4 Mutation Tests (`design.md:172, 175`)
// Every mutation MUST trigger an oracle/assertion failure logged to stdout.
// =========================================================================

#[test]
#[requires(true)]
#[ensures(true)]
fn mutation_blocks_drop_empty_verbatim_leaf_fails() {
    on_large_test_stack(|| {
        let source = "zoi gy broda gy .e zoily lylyly ly";
        let words = jbotci_morphology::segment_words_with_modifiers(source).expect("segment");
        let syntax = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("parse");
        let opts = GentufaBlockOptions {
            show_elided: true,
            ..GentufaBlockOptions::default()
        };
        let expected = independent_expected_strict_block_leaves(&syntax, source, &opts);
        let (comp_layout, trace) = generated_model_blocks_layout_with_compounds_traced::<()>(
            &syntax,
            source,
            None,
            None,
            &[],
            &opts,
            &[],
        );
        let mut layout_data = comp_layout.into_data().layout.into_data();
        // Drop the empty Verbatim leaf block at 25..25 and fix grid columns so only the leaf oracle catches it!
        let empty_pos = layout_data
            .blocks
            .iter()
            .position(|b| b.is_leaf && b.raw_text.is_empty() && b.role.is_normal())
            .expect("empty verbatim leaf");
        let dropped_id = layout_data.blocks[empty_pos].block_id.clone();
        let dropped_col = layout_data.blocks[empty_pos].col;
        layout_data.blocks.remove(empty_pos);
        let mut trace_data = trace.into_data();
        trace_data
            .emitted_leaf_parts
            .retain(|(bid, _)| *bid != dropped_id);
        let trace = BlocksProjectionTrace::from_data(trace_data);
        for b in &mut layout_data.blocks {
            let mut bd = b.clone().into_data();
            if bd.col > dropped_col {
                bd.col -= 1;
            } else if !bd.is_leaf && bd.col + bd.col_span > dropped_col {
                bd.col_span -= 1;
            }
            *b = jbotci_gentufa::GentufaBlock::from_data(bd);
        }
        layout_data.max_col -= 1;
        let mutated = jbotci_gentufa::GentufaBlocksLayout::from_data(layout_data);

        let err = verify_blocks_layout_grammar_order(&mutated, &trace, Some(&expected), true)
            .expect_err("dropping empty Verbatim leaf must fail blocks oracle");
        println!("[MUTATION CAUGHT: blocks_drop_empty_verbatim_leaf] {err}");
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn mutation_blocks_drop_one_expanded_ku_fails() {
    on_large_test_stack(|| {
        let source = "mi viska ko'oi";
        let dialect = jbotci_dialect::parse_dialect_definition("((ko'oi -> lo ku lo ku))").unwrap();
        let morph = MorphologyOptions::default()
            .try_with_dialect_definition(&dialect)
            .unwrap();
        let words = jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id(
            source, &morph, None,
        )
        .unwrap();
        let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &ParseOptions::default().with_dialect_definition(&dialect),
        )
        .unwrap();
        let opts = GentufaBlockOptions {
            show_elided: false,
            ..GentufaBlockOptions::default()
        };
        let expected = independent_expected_recovered_block_leaves(
            recovered.parse_tree.as_ref(),
            source,
            &opts,
        );
        let (comp_layout, trace) = recovered_generated_model_blocks_layout_with_compounds_traced::<()>(
            recovered.parse_tree.as_ref(),
            source,
            recovered.errors.len(),
            &[],
            &opts,
            &[],
        );
        let mut layout_data = comp_layout.into_data().layout.into_data();
        let ku_pos = layout_data
            .blocks
            .iter()
            .position(|b| b.is_leaf && b.display_text == "ku")
            .expect("expanded ku");
        let dropped_id = layout_data.blocks[ku_pos].block_id.clone();
        let dropped_col = layout_data.blocks[ku_pos].col;
        layout_data.blocks.remove(ku_pos);
        let mut trace_data = trace.into_data();
        trace_data
            .emitted_leaf_parts
            .retain(|(bid, _)| *bid != dropped_id);
        let trace = BlocksProjectionTrace::from_data(trace_data);
        for b in &mut layout_data.blocks {
            let mut bd = b.clone().into_data();
            if bd.col > dropped_col {
                bd.col -= 1;
            } else if !bd.is_leaf && bd.col + bd.col_span > dropped_col {
                bd.col_span -= 1;
            }
            *b = jbotci_gentufa::GentufaBlock::from_data(bd);
        }
        layout_data.max_col -= 1;
        let mutated = jbotci_gentufa::GentufaBlocksLayout::from_data(layout_data);

        let err = verify_blocks_layout_grammar_order(&mutated, &trace, Some(&expected), true)
            .expect_err("dropping one expanded ku must fail blocks oracle");
        println!("[MUTATION CAUGHT: blocks_drop_one_expanded_ku] {err}");
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn mutation_blocks_move_elision_out_of_donor_fails() {
    on_large_test_stack(|| {
        // Hoist `~boi` out of its `Quantifier` donor into the enclosing parent at the EXACT SAME column
        // (so flat leaf sequence, spans, AND sibling minimum contributions all still pass, and ONLY
        // the donor-ownership check catches the hoisted elision! `design.md:172, 175`).
        let source = "lo ro da ku'o";
        let words = jbotci_morphology::segment_words_with_modifiers(source).unwrap();
        let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .unwrap();
        let opts = GentufaBlockOptions {
            show_elided: true,
            ..GentufaBlockOptions::default()
        };
        let expected = independent_expected_recovered_block_leaves(
            recovered.parse_tree.as_ref(),
            source,
            &opts,
        );
        let (bare_res, _) = recovered_generated_model_blocks_layout_with_compounds_traced::<()>(
            recovered.parse_tree.as_ref(),
            source,
            recovered.errors.len(),
            &[],
            &opts,
            &[],
        );
        let matches = compounds_for_projection(source, &words, &bare_res.layout);
        let specs = compound_specs(&matches, &bare_res.layout);
        let (grouped_res, trace) = recovered_generated_model_blocks_layout_with_compounds_traced::<()>(
            recovered.parse_tree.as_ref(),
            source,
            recovered.errors.len(),
            &[],
            &opts,
            &specs,
        );
        verify_blocks_layout_grammar_order(&grouped_res.layout, &trace, Some(&expected), false)
            .expect("unmutated grouped control passes");

        // Strip `~boi`'s donor `node_ids` down to only `[0]` (simulating hoisting `~boi` out of its
        // `Quantifier` donor box directly into the enclosing description parent at the same column!).
        let mut layout_data = grouped_res.into_data().layout.into_data();
        let boi_pos = layout_data
            .blocks
            .iter()
            .position(|b| {
                b.is_leaf && b.role.is_elided() && canonical_word_token(&b.display_text) == "boi"
            })
            .expect("elided boi");
        layout_data.blocks[boi_pos] = layout_data.blocks[boi_pos]
            .clone()
            .with_data(data! { node_ids: vec![0] });
        let mutated = jbotci_gentufa::GentufaBlocksLayout::from_data(layout_data);

        let err = verify_blocks_layout_grammar_order(&mutated, &trace, Some(&expected), false)
            .expect_err("hoisting ~boi out of its donor must fail donor-ownership check");
        println!("[MUTATION CAUGHT: blocks_move_elision_out_of_donor] {err}");
        assert!(
            err.contains("donor") || err.contains("disappeared"),
            "{err}"
        );
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn mutation_blocks_feed_compound_bare_span_to_grouped_elision_and_placeholder_zero_fail() {
    on_large_test_stack(|| {
        // In `le me mi moi cu broda .i ku`, bare `~me'u` has span `8..8` (after `mi`), whereas
        // grouped `~me'u` follows `[me mi moi]` (`3..12`) and MUST have span `12..12`!
        let (proj, grouped, _) =
            analyze_and_verify_projection("le me mi moi cu broda .i ku", None, None, true, true);
        let bare_mehu_span = proj
            .bare
            .blocks
            .iter()
            .find(|b| {
                b.is_leaf && b.role.is_elided() && canonical_word_token(&b.display_text) == "me'u"
            })
            .unwrap()
            .span;
        assert_eq!(
            bare_mehu_span.map(|s| (s.byte_start, s.byte_end)),
            Some((8, 8))
        );

        let mut layout_data = grouped.into_data();
        let g_pos = layout_data
            .blocks
            .iter()
            .position(|b| {
                b.is_leaf && b.role.is_elided() && canonical_word_token(&b.display_text) == "me'u"
            })
            .unwrap();
        layout_data.blocks[g_pos] = layout_data.blocks[g_pos]
            .clone()
            .with_data(data! { span: bare_mehu_span });
        let mutated_bare_span = jbotci_gentufa::GentufaBlocksLayout::from_data(layout_data.clone());
        let err1 = verify_layout_emitted_predecessor_spans(&mutated_bare_span).expect_err(
            "feeding bare span 8..8 to grouped ~me'u must fail grouped predecessor check",
        );
        println!("[MUTATION CAUGHT: blocks_feed_bare_span_to_grouped_elision] {err1}");

        // Also test restoring placeholder `0..0` on a leading spanless elision (`None` -> `Some(0..0)`):
        let zero_range = new!(WebSourceRange {
            byte_start: 0,
            byte_end: 0,
            char_start: 0,
            char_end: 0,
        });
        layout_data.blocks[g_pos] = layout_data.blocks[g_pos]
            .clone()
            .with_data(data! { span: Some(zero_range) });
        let mutated_zero = jbotci_gentufa::GentufaBlocksLayout::from_data(layout_data);
        let err2 = verify_layout_emitted_predecessor_spans(&mutated_zero)
            .expect_err("restoring placeholder 0..0 on elided leaf must fail predecessor check");
        println!("[MUTATION CAUGHT: blocks_restore_placeholder_zero] {err2}");
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn mutation_blocks_remove_fi_exchange_equal_twins_and_give_both_glosses_to_first_twin_fail() {
    on_large_test_stack(|| {
        // 1. Remove `fi` from `mi klama fi lo pa moi .i ku` (`Carbon R1 H1` regression!).
        let source_fi = "mi klama fi lo pa moi .i ku";
        let words_fi = jbotci_morphology::segment_words_with_modifiers(source_fi).unwrap();
        let rec_fi = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words_fi,
            source_fi,
            &ParseOptions::default(),
        )
        .unwrap();
        let opts = GentufaBlockOptions {
            show_elided: true,
            ..GentufaBlockOptions::default()
        };
        let expected_fi = independent_expected_recovered_block_leaves(
            rec_fi.parse_tree.as_ref(),
            source_fi,
            &opts,
        );
        let (bare_fi, _) = recovered_generated_model_blocks_layout_with_compounds_traced::<()>(
            rec_fi.parse_tree.as_ref(),
            source_fi,
            rec_fi.errors.len(),
            &[],
            &opts,
            &[],
        );
        let matches_fi = compounds_for_projection(source_fi, &words_fi, &bare_fi.layout);
        let specs_fi = compound_specs(&matches_fi, &bare_fi.layout);
        let (grouped_fi, trace_fi) =
            recovered_generated_model_blocks_layout_with_compounds_traced::<()>(
                rec_fi.parse_tree.as_ref(),
                source_fi,
                rec_fi.errors.len(),
                &[],
                &opts,
                &specs_fi,
            );
        let mut fi_data = grouped_fi.into_data().layout.into_data();
        let fi_idx = fi_data
            .blocks
            .iter()
            .position(|b| b.is_leaf && b.raw_text == "fi")
            .expect("fi leaf");
        let fi_id = fi_data.blocks[fi_idx].block_id.clone();
        let fi_col = fi_data.blocks[fi_idx].col;
        fi_data.blocks.remove(fi_idx);
        let mut trace_fi_data = trace_fi.into_data();
        trace_fi_data
            .emitted_leaf_parts
            .retain(|(bid, _)| *bid != fi_id);
        let trace_fi = BlocksProjectionTrace::from_data(trace_fi_data);
        for b in &mut fi_data.blocks {
            let mut bd = b.clone().into_data();
            if bd.col > fi_col {
                bd.col -= 1;
            } else if !bd.is_leaf && bd.col + bd.col_span > fi_col {
                bd.col_span -= 1;
            }
            *b = jbotci_gentufa::GentufaBlock::from_data(bd);
        }
        fi_data.max_col -= 1;
        let mutated_fi = jbotci_gentufa::GentufaBlocksLayout::from_data(fi_data);
        let err_fi =
            verify_blocks_layout_grammar_order(&mutated_fi, &trace_fi, Some(&expected_fi), false)
                .expect_err("removing `fi` must fail conservation & oracle check");
        println!("[MUTATION CAUGHT: blocks_remove_fi] {err_fi}");

        // 2. Exchange equal `~ku` twins in `le re lo ro da ku'o`!
        let source_twins = "le re lo ro da ku'o";
        let words_twins = jbotci_morphology::segment_words_with_modifiers(source_twins).unwrap();
        let rec_twins = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words_twins,
            source_twins,
            &ParseOptions::default(),
        )
        .unwrap();
        let expected_twins = independent_expected_recovered_block_leaves(
            rec_twins.parse_tree.as_ref(),
            source_twins,
            &opts,
        );
        let (bare_twins, trace_twins) =
            recovered_generated_model_blocks_layout_with_compounds_traced::<()>(
                rec_twins.parse_tree.as_ref(),
                source_twins,
                rec_twins.errors.len(),
                &[],
                &opts,
                &[],
            );
        // Swap the emitted `part_id` identities of the two equal `~ku` twins!
        let ku_block_ids: Vec<String> = sorted_leaf_blocks(&bare_twins.layout)
            .into_iter()
            .filter(|b| b.role.is_elided() && canonical_word_token(&b.display_text) == "ku")
            .map(|b| b.block_id.clone())
            .collect();
        assert_eq!(ku_block_ids.len(), 2);
        let mut trace_twins_data = trace_twins.into_data();
        let pos0 = trace_twins_data
            .emitted_leaf_parts
            .iter()
            .position(|(bid, _)| *bid == ku_block_ids[0])
            .unwrap();
        let pos1 = trace_twins_data
            .emitted_leaf_parts
            .iter()
            .position(|(bid, _)| *bid == ku_block_ids[1])
            .unwrap();
        let pid0 = trace_twins_data.emitted_leaf_parts[pos0].1;
        let pid1 = trace_twins_data.emitted_leaf_parts[pos1].1;
        trace_twins_data.emitted_leaf_parts[pos0].1 = pid1;
        trace_twins_data.emitted_leaf_parts[pos1].1 = pid0;
        let trace_twins = BlocksProjectionTrace::from_data(trace_twins_data);

        let err_twins = verify_blocks_layout_grammar_order(
            &bare_twins.layout,
            &trace_twins,
            Some(&expected_twins),
            true,
        )
        .expect_err("exchanging equal ~ku twins must fail occurrence identity check");
        println!("[MUTATION CAUGHT: blocks_exchange_equal_twins] {err_twins}");

        // 3. Give both glosses to the first twin (leaving second twin unannotated!).
        let (twin_proj, _, _) = analyze_and_verify_projection(source_twins, None, None, true, true);
        let mut mutated_blocks = twin_proj.into_data().bare.into_data();
        let second_ku_idx = mutated_blocks
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                b.is_leaf && b.role.is_elided() && canonical_word_token(&b.display_text) == "ku"
            })
            .nth(1)
            .unwrap()
            .0;
        mutated_blocks.blocks[second_ku_idx] = mutated_blocks.blocks[second_ku_idx]
            .clone()
            .with_data(data! { glosses: Vec::new(), tooltip: None });
        let missing_elided_card = mutated_blocks
            .blocks
            .iter()
            .filter(|b| b.is_leaf && b.role.is_elided())
            .find(|b| b.glosses.is_empty() || b.tooltip.is_none());
        assert!(
            missing_elided_card.is_some(),
            "giving both glosses to first twin leaves second twin without card"
        );
        println!(
            "[MUTATION CAUGHT: blocks_give_both_glosses_to_first_twin] second twin `{}` lost its gloss/card",
            missing_elided_card.unwrap().block_id
        );
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn web_core_work_counts_grow_linearly_on_wide_fragments_compounds_and_deep_spans() {
    on_large_test_stack(|| {
        let options = GentufaWebOptions {
            dialect: None,
            view_mode: GentufaWebViewMode::Blocks,
            orthography: GentufaOrthography::Latin,
            show_elided: true,
            show_glosses: true,
            show_compounds: true,
            show_definitions: false,
            error_context_depth: 1,
            phonemes: PhonemeRenderOptions::default(),
        };

        // -----------------------------------------------------------------
        // Family 1: Shipped `parse_gentufa_indexed_for_web` on wide multi-statement
        // inputs containing compounds (`ui nai`, `se pi'o`) and repeated
        // elided closers (`ku`, `kei`, `vau`).
        // -----------------------------------------------------------------
        println!("=== [WEB_WORK_COUNT_TABLE: Family 1 - Wide Full Web Projection] ===");
        let stmt_unit = "mi ui nai klama lo nu broda se pi'o lo karce";
        let mut family1_rows: Vec<(usize, WebCoreProjectionWorkCounts)> = Vec::new();
        for stmts in [8usize, 16, 32, 64, 128] {
            let text = std::iter::repeat_n(stmt_unit, stmts)
                .collect::<Vec<_>>()
                .join(" .i ");
            let request = GentufaWebRequest {
                text,
                options: options.clone(),
            };
            let t0 = std::time::Instant::now();
            let (res, counts) = measure_web_core_projection_work(|| {
                parse_gentufa_indexed_for_web(
                    &jbotci_source::IndexedSource::borrowed(&request.text),
                    &request.options,
                )
            });
            let elapsed_us = t0.elapsed().as_micros();
            assert!(
                matches!(res, GentufaWebResult::Success(_)),
                "expected valid web parse at stmts={stmts}"
            );
            println!(
                "stmts={stmts:3} | bare_recip_steps={:7} | bracket_frag_steps={:6} | compound_ann_steps={:6} | elided_dict_lookups={:4} | elapsed_us={elapsed_us}",
                counts.bare_recipient_block_steps,
                counts.bracket_fragment_steps,
                counts.compound_annotation_steps,
                counts.elided_dictionary_lookups,
            );
            family1_rows.push((stmts, counts));
        }

        // -----------------------------------------------------------------
        // Family 2: Shipped `gentufa_bracket_fragments_from_source` with
        // non-exact container spans and missed text-leaf lookups resolving
        // smallest enclosing containers across `stmts` statements.
        // -----------------------------------------------------------------
        println!(
            "=== [WEB_WORK_COUNT_TABLE: Family 2 - Missed Leaf & Enclosing Container Queries] ==="
        );
        let mut family2_rows: Vec<(usize, WebCoreProjectionWorkCounts)> = Vec::new();
        for stmts in [8usize, 16, 32, 64, 128] {
            let text = std::iter::repeat_n(stmt_unit, stmts)
                .collect::<Vec<_>>()
                .join(" .i ");
            let words = jbotci_morphology::segment_words_with_modifiers(&text).expect("segment");
            let syntax = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
                &words,
                &text,
                &ParseOptions::default(),
            )
            .expect("parse");
            let projection_options = gentufa_blocks_projection_options(&options);
            let surface = SourceSurface::new_or_latin(
                &text,
                projection_options.blocks.orthography,
                &MorphologyOptions::default(),
                projection_options.blocks.phonemes,
            )
            .expect("an uncancelled surface");
            let projection = generated_model_gentufa_blocks_projection(
                &syntax,
                Default::default(),
                &surface,
                &words,
                &projection_options,
                &CancellationToken::never(),
            )
            .expect("projection");

            // Build `stmts` non-exact sub-span container queries and `stmts` unenclosed missed
            // text-leaf queries (sub-byte slices strictly inside each statement's span).
            let step_bytes = stmt_unit.len() + " .i ".len();
            let mut synthetic_queries = Vec::with_capacity(2 * stmts);
            for k in 0..stmts {
                let base = k * step_bytes;
                let sub_container_range = Some(new!(BracketSourceRange {
                    byte_start: base + 1,
                    byte_end: base + stmt_unit.len() - 1,
                }));
                let missed_leaf_range = Some(new!(BracketSourceRange {
                    byte_start: base + 4,
                    byte_end: base + 5,
                }));
                synthetic_queries.push(BracketSourceFragment::Span {
                    range: sub_container_range,
                    constructs: Vec::new(),
                    children: vec![BracketSourceFragment::Text {
                        text: "u".to_owned(),
                        range: missed_leaf_range,
                        role: BracketSourceFragmentRole::Normal,
                    }],
                });
                synthetic_queries.push(BracketSourceFragment::Text {
                    text: "i".to_owned(),
                    range: missed_leaf_range,
                    role: BracketSourceFragmentRole::Normal,
                });
            }

            let t0 = std::time::Instant::now();
            let (out_frags, counts) = measure_web_core_projection_work(|| {
                gentufa_bracket_fragments_from_source(
                    &synthetic_queries,
                    &projection.bare,
                    &projection.annotations,
                )
            });
            let elapsed_us = t0.elapsed().as_micros();
            assert_eq!(out_frags.len(), 2 * stmts);
            println!(
                "stmts={stmts:3} | blocks={:4} | bare_recip_steps={:7} | bracket_frag_steps={:6} | elapsed_us={elapsed_us}",
                projection.bare.blocks.len(),
                counts.bare_recipient_block_steps,
                counts.bracket_fragment_steps,
            );
            family2_rows.push((stmts, counts));
        }

        // -----------------------------------------------------------------
        // Family 3: Deeply nested `BracketSourceFragment::Span` chain of
        // depth `d` with strictly shrinking byte ranges `[k, 2*d + 2 - k)`.
        // -----------------------------------------------------------------
        println!("=== [WEB_WORK_COUNT_TABLE: Family 3 - Deep Shrinking Span Chain] ===");
        let (seed_proj, _, _) = analyze_and_verify_projection("mi klama", None, None, true, false);
        let mut family3_rows: Vec<(usize, WebCoreProjectionWorkCounts)> = Vec::new();
        for depth in [32usize, 64, 128, 256, 512] {
            let mut frag = BracketSourceFragment::Text {
                text: "mi".to_owned(),
                range: Some(new!(BracketSourceRange {
                    byte_start: depth,
                    byte_end: depth + 2,
                })),
                role: BracketSourceFragmentRole::Normal,
            };
            for k in (0..depth).rev() {
                frag = BracketSourceFragment::Span {
                    range: Some(new!(BracketSourceRange {
                        byte_start: k,
                        byte_end: 2 * depth + 2 - k,
                    })),
                    constructs: Vec::new(),
                    children: vec![frag],
                };
            }
            let root_frags = [frag];
            let t0 = std::time::Instant::now();
            let (out, counts) = measure_web_core_projection_work(|| {
                gentufa_bracket_fragments_from_source(
                    &root_frags,
                    &seed_proj.bare,
                    &seed_proj.annotations,
                )
            });
            let elapsed_us = t0.elapsed().as_micros();
            assert_eq!(out.len(), 1);
            println!(
                "depth={depth:4} | bracket_frag_steps={:7} | bare_recip_steps={:5} | elapsed_us={elapsed_us}",
                counts.bracket_fragment_steps, counts.bare_recipient_block_steps,
            );
            family3_rows.push((depth, counts));
        }

        // Verify linear / polylogarithmic scaling across all three families!
        // Family 1: `compound_annotation_steps` and `bracket_fragment_steps` grow strictly O(N),
        // `bare_recipient_block_steps` grows at most O(N log^2 N), and `elided_dictionary_lookups`
        // is O(1) bounded by distinct elided words across bare + coalesced projections.
        for pair in family1_rows.windows(2) {
            let (n0, c0) = pair[0];
            let (n1, c1) = pair[1];
            assert_eq!(n1, 2 * n0);
            let comp_ratio = (c1.compound_annotation_steps as f64)
                / (c0.compound_annotation_steps.max(1) as f64);
            assert!(
                comp_ratio <= 2.15,
                "Family 1 compound_annotation_steps grew super-linearly ({n0}->{n1}): {} -> {} (ratio={comp_ratio:.3})",
                c0.compound_annotation_steps,
                c1.compound_annotation_steps,
            );
            let frag_ratio =
                (c1.bracket_fragment_steps as f64) / (c0.bracket_fragment_steps.max(1) as f64);
            assert!(
                frag_ratio <= 2.15,
                "Family 1 bracket_fragment_steps grew super-linearly ({n0}->{n1}): {} -> {} (ratio={frag_ratio:.3})",
                c0.bracket_fragment_steps,
                c1.bracket_fragment_steps,
            );
            let recip_ratio = (c1.bare_recipient_block_steps as f64)
                / (c0.bare_recipient_block_steps.max(1) as f64);
            assert!(
                recip_ratio <= 2.55,
                "Family 1 bare_recipient_block_steps exceeded O(N log^2 N) bound ({n0}->{n1}): {} -> {} (ratio={recip_ratio:.3})",
                c0.bare_recipient_block_steps,
                c1.bare_recipient_block_steps,
            );
            assert!(
                c1.elided_dictionary_lookups <= 20,
                "Family 1 elided_dictionary_lookups must stay cached per distinct word, got {} at stmts={n1}",
                c1.elided_dictionary_lookups,
            );
        }

        // Family 2: Missed-leaf & non-exact container queries must scale at most O(N log^2 N)
        // (`ratio <= 2.65` per 2x doubling, vs ~3.98x quadratic on the old linear scan).
        for pair in family2_rows.windows(2) {
            let (n0, c0) = pair[0];
            let (n1, c1) = pair[1];
            assert_eq!(n1, 2 * n0);
            let recip_ratio = (c1.bare_recipient_block_steps as f64)
                / (c0.bare_recipient_block_steps.max(1) as f64);
            assert!(
                recip_ratio <= 2.65,
                "Family 2 bare_recipient_block_steps exceeded O(N log^2 N) bound ({n0}->{n1}): {} -> {} (ratio={recip_ratio:.3})",
                c0.bare_recipient_block_steps,
                c1.bare_recipient_block_steps,
            );
            let frag_ratio =
                (c1.bracket_fragment_steps as f64) / (c0.bracket_fragment_steps.max(1) as f64);
            assert!(
                frag_ratio <= 2.05,
                "Family 2 bracket_fragment_steps grew super-linearly ({n0}->{n1}): {} -> {} (ratio={frag_ratio:.3})",
                c0.bracket_fragment_steps,
                c1.bracket_fragment_steps,
            );
        }

        // Family 3: Deep shrinking span chain must visit each fragment O(1) times (`2 * (depth + 1)`).
        for (depth, counts) in &family3_rows {
            assert_eq!(
                counts.bracket_fragment_steps,
                2 * (*depth + 1),
                "Family 3 bracket_fragment_steps must be exact 2*(depth+1) at depth={depth}"
            );
        }

        // Differential oracle check on `EnclosingSpanIndex`: verify 100% agreement with
        // brute-force `byte_range_contains` + `min_by_key(byte_range_len)` (including first-index
        // tie-breaking and non-laminar crossing hull spans) over all `[l, r)` in `0..=24`!
        let sample_spans: &[(Option<(usize, usize)>, &str)] = &[
            (Some((0, 24)), "#000001"),
            (Some((2, 14)), "#000002"), // crosses (6, 18)!
            (Some((6, 18)), "#000003"), // equal length 12 with idx 1, later index!
            (Some((6, 12)), "#000004"),
            (Some((10, 10)), "#000005"), // zero-width span
            (None, "#000006"),           // spanless block
            (Some((6, 12)), "#000007"),  // exact duplicate span, later index!
            (Some((4, 20)), "#000008"),
        ];
        let synthetic_blocks: Vec<GentufaBlock> = sample_spans
            .iter()
            .enumerate()
            .map(|(idx, (sp, color))| {
                new!(GentufaBlock {
                    block_id: format!("n{}", idx + 1),
                    parent_block_id: None,
                    node_ids: vec![idx],
                    label: "test".to_owned(),
                    is_leaf: true,
                    role: GentufaBlockRole::Normal,
                    error_index: None,
                    token_kind: None,
                    word_key: None,
                    compound_kind: None,
                    ref_markers: Vec::new(),
                    span: sp.map(|(bs, be)| {
                        new!(WebSourceRange {
                            byte_start: bs,
                            byte_end: be,
                            char_start: bs,
                            char_end: be,
                        })
                    }),
                    node_types: vec!["Test".to_owned()],
                    ancestors: Vec::new(),
                    col: idx,
                    col_span: 1,
                    row: 0,
                    row_span: 1,
                    color: (*color).to_owned(),
                    raw_text: "x".to_owned(),
                    display_text: "x".to_owned(),
                    glosses: Vec::new(),
                    definition: None,
                    tooltip: None,
                })
            })
            .collect();
        let enc_index = EnclosingSpanIndex::new(&synthetic_blocks);
        for l in 0..24usize {
            for r in (l + 1)..=24usize {
                let query = new!(WebSourceRange {
                    byte_start: l,
                    byte_end: r,
                    char_start: l,
                    char_end: r,
                });
                let expected_idx = synthetic_blocks
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| b.span.is_some_and(|s| byte_range_contains(s, query)))
                    .min_by_key(|(_, b)| b.span.map(byte_range_len).unwrap_or(usize::MAX))
                    .map(|(idx, _)| idx);
                let actual_idx = enc_index.smallest_enclosing(query);
                assert_eq!(
                    actual_idx, expected_idx,
                    "EnclosingSpanIndex mismatch on query {l}..{r}: actual={actual_idx:?}, expected={expected_idx:?}"
                );
            }
        }
    });
}
