#![recursion_limit = "1024"]

//! Full-corpus grammar-order, compound-conservation, donor-ownership, predecessor-span,
//! tree-provenance, and direct-model-JSON verification gate (#1245 and #1247).
//!
//! Independent ground-truth sources enforced on every parsed corpus fixture (`design.md:169`):
//! - **Field & token order** is proven independently of `jbotci-tree-macros` generated traversals
//!   by [`parse_syntax_tree_with_recovery_and_verify_independent_oracles`], which checks that
//!   consumed and skipped token occurrences partition the prepared morphology token stream
//!   (`jbotci_syntax::syntax_tokens`) monotonically 1-to-1 and verifies every visited struct
//!   node's direct field sequence against `SYNTAX_GRAMMAR_RULES`.
//! - **Skip & replacement ownership** is proven independently of `jbotci-syntax-macros`
//!   constructor forwarding and `jbotci-tree-macros` descent by the accepted parser-construction
//!   recovery-emission trace (`AcceptedParserRecoveryEmission` recorded in `generated_runtime.rs`
//!   and `degraded_recovered_text`), resolved purely against `SYNTAX_GRAMMAR_RULES`
//!   (`next_stored_field` vs `NodeTrailing`) and matched 1-to-1 against the final AST owners.
//! - **Plain and show-elided JSON** have the same shape apart from the elided terminators
//!   that show-elided JSON adds (#1301).

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use jbotci_gentufa::fixture_test_support::{
    generated_model_blocks_layout_with_compounds_traced,
    independent_expected_recovered_block_leaves, independent_expected_strict_block_leaves,
    recovered_generated_model_blocks_layout_with_compounds_traced,
    verify_blocks_layout_grammar_order, verify_layout_emitted_predecessor_spans,
};
use jbotci_gentufa::{
    GentufaBlockOptions, GentufaBlocksLayout, GentufaCompoundExpectation,
    GentufaCompoundExpectationData, GentufaCompoundKind, GentufaCompoundMember,
    GentufaCompoundSpec,
};
use jbotci_interrupt::CancellationToken;
use jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id;
use jbotci_output::fixture_test_support::{
    verify_direct_recovered_json_order, verify_recovered_json_and_tree_elided_leaves,
    verify_recovered_plain_and_show_elided_json_shapes, verify_strict_and_recovered_json_parity,
    verify_strict_json_and_tree_elided_leaves, verify_strict_plain_and_show_elided_json_shapes,
    verify_strict_tree_grammar_order, verify_tree_grammar_order,
};
use jbotci_output::{Indentation, JsonRenderOptions, TreeRenderOptions};
use jbotci_source::SourceId;
use jbotci_syntax::fixture_test_support::parse_syntax_tree_with_recovery_and_verify_independent_oracles;
use jbotci_syntax::{ParseOptions, RecoveredSyntaxParse, SyntaxRecoveryParseData, generated_model};
use jbotci_web_core::{
    GentufaBlocksProjectionOptions, GentufaWebOptions, GentufaWebRequest, GentufaWebResult,
    generated_model_gentufa_blocks_projection, parse_gentufa_indexed_for_web,
    recovered_gentufa_blocks_projection,
};
use rayon::prelude::*;
use xtask_common::fixtures::{
    ExpectationStatus, fixture_morphology_options, fixture_paths, load_fixture_path,
};

#[invariant(
    *damaged_with_elision <= *damaged_fixture
        && *tree_no_single_primary_nodes <= *tree_syntax_nodes
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FixtureAuditOutcome {
    morphology_failure: usize,
    blank_input: usize,
    valid_fixture: usize,
    damaged_fixture: usize,
    damaged_with_elision: usize,
    dialect_fixture: usize,
    tested_modes: usize,
    tree_syntax_nodes: usize,
    tree_no_single_primary_nodes: usize,
    applied_compound_layouts: usize,
    elided_leaves_checked: usize,
}

impl FixtureAuditOutcome {
    #[requires(true)]
    #[ensures(ret.valid_fixture == 0 && ret.damaged_fixture == 0)]
    fn zero() -> Self {
        new!(FixtureAuditOutcome {
            morphology_failure: 0,
            blank_input: 0,
            valid_fixture: 0,
            damaged_fixture: 0,
            damaged_with_elision: 0,
            dialect_fixture: 0,
            tested_modes: 0,
            tree_syntax_nodes: 0,
            tree_no_single_primary_nodes: 0,
            applied_compound_layouts: 0,
            elided_leaves_checked: 0,
        })
    }

    #[requires(true)]
    #[ensures(
        ret.valid_fixture == self.valid_fixture + other.valid_fixture
            && ret.damaged_fixture == self.damaged_fixture + other.damaged_fixture
    )]
    fn add(self, other: Self) -> Self {
        new!(FixtureAuditOutcome {
            morphology_failure: self.morphology_failure + other.morphology_failure,
            blank_input: self.blank_input + other.blank_input,
            valid_fixture: self.valid_fixture + other.valid_fixture,
            damaged_fixture: self.damaged_fixture + other.damaged_fixture,
            damaged_with_elision: self.damaged_with_elision + other.damaged_with_elision,
            dialect_fixture: self.dialect_fixture + other.dialect_fixture,
            tested_modes: self.tested_modes + other.tested_modes,
            tree_syntax_nodes: self.tree_syntax_nodes + other.tree_syntax_nodes,
            tree_no_single_primary_nodes: self.tree_no_single_primary_nodes
                + other.tree_no_single_primary_nodes,
            applied_compound_layouts: self.applied_compound_layouts
                + other.applied_compound_layouts,
            elided_leaves_checked: self.elided_leaves_checked + other.elided_leaves_checked,
        })
    }
}

/// Reconstruct `GentufaCompoundSpec`s directly from the applied compound leaf blocks of a
/// coalesced `GentufaBlocksLayout` and the bare layout's normal leaves, so the traced
/// `jbotci-gentufa` oracle verifies exact conservation, LCA, field inheritance, and donor ownership!
#[requires(true)]
#[ensures(true)]
fn specs_from_coalesced_and_bare<T, R>(
    coalesced: &GentufaBlocksLayout<T, R>,
    bare: &GentufaBlocksLayout<T, R>,
) -> Result<Vec<GentufaCompoundSpec>, String> {
    let mut bare_normal_leaves: Vec<_> = bare
        .blocks
        .iter()
        .filter(|b| b.is_leaf && b.role.is_normal())
        .collect();
    bare_normal_leaves.sort_by_key(|b| b.col);

    let mut compound_blocks: Vec<_> = coalesced
        .blocks
        .iter()
        .filter(|b| b.is_leaf && b.compound_kind.is_some())
        .collect();
    compound_blocks.sort_by_key(|b| b.col);

    let mut specs = Vec::with_capacity(compound_blocks.len());
    for cblock in compound_blocks {
        let kind = cblock.compound_kind.expect("filtered compound_kind");
        let range = cblock
            .span
            .ok_or_else(|| format!("compound block {} missing span", cblock.block_id))?;
        let members_in_bare: Vec<_> = bare_normal_leaves
            .iter()
            .copied()
            .filter(|leaf| {
                leaf.token_kind.is_some()
                    && leaf.span.is_some_and(|s| {
                        range.byte_start <= s.byte_start
                            && s.byte_end <= range.byte_end
                            && s.byte_start < s.byte_end
                    })
            })
            .collect();
        if members_in_bare.len() != cblock.col_span || members_in_bare.len() < 2 {
            return Err(format!(
                "compound {} col_span {} != matched bare normal members {}",
                cblock.block_id,
                cblock.col_span,
                members_in_bare.len()
            ));
        }
        let mut members = Vec::with_capacity(members_in_bare.len());
        for mleaf in &members_in_bare {
            let mrange = mleaf.span.expect("checked span");
            let expectation = match kind {
                GentufaCompoundKind::CmavoSequence => {
                    let canonical = mleaf
                        .word_key
                        .as_ref()
                        .map(|k| jbotci_morphology::canonicalize_text(k.phonemes.as_str()))
                        .unwrap_or_else(|| {
                            jbotci_morphology::canonicalize_text(&mleaf.display_text)
                                .trim_matches('.')
                                .to_owned()
                        });
                    new!(GentufaCompoundExpectation::Cmavo { canonical })
                }
                GentufaCompoundKind::Zei => new!(GentufaCompoundExpectation::ZeiMember),
            };
            members.push(new!(GentufaCompoundMember {
                range: mrange,
                expectation,
            }));
        }
        specs.push(new!(GentufaCompoundSpec {
            kind,
            range,
            members,
            lookup_text: cblock.display_text.clone(),
            columns: NonZeroUsize::new(cblock.col_span).expect("compound col_span >= 2"),
        }));
    }
    Ok(specs)
}

#[requires(true)]
#[ensures(true)]
fn audit_single_fixture(path: &Path) -> Result<FixtureAuditOutcome, String> {
    let fixture = load_fixture_path(path).map_err(|err| format!("load fixture: {err}"))?;
    let test_case = &fixture.test_case;
    let source = &test_case.lojban;
    let has_dialect = test_case.dialect.is_some();
    let dialect = test_case
        .dialect_definition()
        .map_err(|err| format!("dialect_definition: {err}"))?;
    let morphology_opts = fixture_morphology_options(&test_case.id, &dialect)
        .map_err(|err| format!("fixture_morphology_options: {err}"))?;
    let parse_opts = ParseOptions::default().with_dialect_definition(&dialect);

    let morphology_expected = test_case
        .expectations
        .morphology
        .as_ref()
        .is_some_and(|exp| exp.status == ExpectationStatus::Success);
    let syntax_expected = test_case
        .expectations
        .syntax
        .as_ref()
        .is_some_and(|exp| exp.status == ExpectationStatus::Success && exp.xfail.is_none());

    let words = match segment_words_with_modifiers_with_options_and_source_id(
        source,
        &morphology_opts,
        Some(SourceId("<fixture>".to_owned())),
    ) {
        Ok(words) => words,
        Err(err) => {
            if morphology_expected || syntax_expected {
                return Err(format!(
                    "expected morphology segmentation to succeed: {err}"
                ));
            }
            return Ok(new!(FixtureAuditOutcome {
                morphology_failure: 1,
                blank_input: 0,
                valid_fixture: 0,
                damaged_fixture: 0,
                damaged_with_elision: 0,
                dialect_fixture: usize::from(has_dialect),
                tested_modes: 0,
                tree_syntax_nodes: 0,
                tree_no_single_primary_nodes: 0,
                applied_compound_layouts: 0,
                elided_leaves_checked: 0,
            }));
        }
    };

    let is_blank = source.trim().is_empty();
    let blank_count = usize::from(is_blank);
    if is_blank {
        let web_res = {
            let request = GentufaWebRequest {
                text: source.clone(),
                options: GentufaWebOptions {
                    dialect: test_case.dialect.clone(),
                    ..GentufaWebOptions::default()
                },
            };
            parse_gentufa_indexed_for_web(
                &jbotci_source::IndexedSource::borrowed(&request.text),
                &request.options,
            )
        };
        if !matches!(web_res, GentufaWebResult::Blank) {
            return Err(format!(
                "blank fixture {source:?} produced {web_res:?} instead of GentufaWebResult::Blank"
            ));
        }
    }

    // Parse once while enforcing both independent syntax sources:
    // 1. Morphology token-stream 1-to-1 partition (`syntax_tokens`) + `SYNTAX_GRAMMAR_RULES`
    //    per-node field sequence (proves field & token order independently of `jbotci-tree-macros`).
    // 2. Accepted parser-construction recovery-emission trace resolved against
    //    `SYNTAX_GRAMMAR_RULES` (proves skip & replacement ownership independently of macro
    //    constructor forwarding and generated tree descent).
    let parse_result =
        parse_syntax_tree_with_recovery_and_verify_independent_oracles(&words, source, &parse_opts)
            .map_err(|err| format!("independent syntax order/owner oracle: {err}"))?;

    let mut tested_modes = 0usize;
    let mut tree_syntax_nodes = 0usize;
    let mut tree_no_single_primary_nodes = 0usize;
    let mut applied_compound_layouts = 0usize;
    let mut elided_leaves_checked = 0usize;
    let mut saw_damaged_elision = false;
    let mut is_valid = false;

    match parse_result.into_data() {
        data!(SyntaxRecoveryParse::Valid { parse: valid }) => {
            is_valid = true;
            let strict_tree = &valid.parse_tree;
            let clean_recovered = new!(RecoveredSyntaxParse {
                parse_tree: Box::new(generated_model::recovered::TextSyntax::from_valid(
                    strict_tree.as_ref().clone(),
                )),
                errors: Vec::new(),
                warnings: valid.warnings.clone(),
            });

            for show_elided in [false, true] {
                let tree_opts = TreeRenderOptions {
                    show_spans: true,
                    show_elided,
                    ..TreeRenderOptions::default()
                };
                let tstats = verify_strict_tree_grammar_order(strict_tree, source, tree_opts)
                    .map_err(|err| format!("strict tree oracle (elided={show_elided}): {err}"))?;
                tree_syntax_nodes += tstats.syntax_nodes_checked;
                tree_no_single_primary_nodes += tstats.no_single_primary_nodes_checked;
                tested_modes += 1;

                let json_opts = JsonRenderOptions {
                    indent: Indentation::compact(),
                    show_elided,
                    ..JsonRenderOptions::default()
                };
                verify_strict_and_recovered_json_parity(strict_tree, &clean_recovered, json_opts)
                    .map_err(|err| {
                    format!("strict/recovered JSON parity (elided={show_elided}): {err}")
                })?;
                elided_leaves_checked +=
                    verify_strict_json_and_tree_elided_leaves(strict_tree, source, json_opts)
                        .map_err(|err| {
                            format!("strict JSON/tree elided leaves (elided={show_elided}): {err}")
                        })?;
                if show_elided {
                    verify_strict_plain_and_show_elided_json_shapes(strict_tree, json_opts)
                        .map_err(|err| format!("strict plain/show-elided JSON shapes: {err}"))?;
                }
                tested_modes += 1;

                let block_opts = GentufaBlockOptions {
                    show_elided,
                    ..GentufaBlockOptions::default()
                };
                let proj_opts = GentufaBlocksProjectionOptions {
                    blocks: block_opts,
                    show_compounds: true,
                };
                let surface = jbotci_output::SourceSurface::new_or_latin(
                    source,
                    proj_opts.blocks.orthography,
                    &morphology_opts,
                    proj_opts.blocks.phonemes,
                )
                .map_err(|err| format!("source surface: {err}"))?;
                let projection = generated_model_gentufa_blocks_projection(
                    strict_tree,
                    valid.features,
                    &surface,
                    &words,
                    &proj_opts,
                    &CancellationToken::never(),
                )
                .map_err(|err| format!("strict blocks projection (elided={show_elided}): {err}"))?;

                let expected_leaves =
                    independent_expected_strict_block_leaves(strict_tree, source, &block_opts);
                let (bare_traced, bare_trace) =
                    generated_model_blocks_layout_with_compounds_traced::<()>(
                        strict_tree,
                        source,
                        None,
                        None,
                        &[],
                        &block_opts,
                        &[],
                    );
                verify_blocks_layout_grammar_order(
                    &bare_traced.layout,
                    &bare_trace,
                    Some(&expected_leaves),
                    true,
                )
                .map_err(|err| {
                    format!("strict bare blocks oracle (elided={show_elided}): {err}")
                })?;
                verify_layout_emitted_predecessor_spans(&projection.bare).map_err(|err| {
                    format!("strict bare predecessor spans (elided={show_elided}): {err}")
                })?;
                tested_modes += 1;

                if let Some(ref coalesced) = projection.coalesced {
                    verify_layout_emitted_predecessor_spans(coalesced).map_err(|err| {
                        format!("strict grouped predecessor spans (elided={show_elided}): {err}")
                    })?;
                    let specs = specs_from_coalesced_and_bare(coalesced, &projection.bare)?;
                    let (grouped_traced, grouped_trace) =
                        generated_model_blocks_layout_with_compounds_traced::<()>(
                            strict_tree,
                            source,
                            None,
                            None,
                            &[],
                            &block_opts,
                            &specs,
                        );
                    verify_blocks_layout_grammar_order(
                        &grouped_traced.layout,
                        &grouped_trace,
                        Some(&expected_leaves),
                        false,
                    )
                    .map_err(|err| {
                        format!("strict grouped blocks oracle (elided={show_elided}): {err}")
                    })?;
                    applied_compound_layouts += 1;
                    tested_modes += 1;
                }
            }
        }
        data!(SyntaxRecoveryParse::Recovered { parse: recovered }) => {
            if syntax_expected {
                return Err(format!(
                    "expected strict syntax parse to succeed, got {} recovery errors",
                    recovered.errors.len()
                ));
            }
            for show_elided in [false, true] {
                let tree_opts = TreeRenderOptions {
                    show_spans: true,
                    show_elided,
                    ..TreeRenderOptions::default()
                };
                let tstats =
                    verify_tree_grammar_order(&recovered, source, tree_opts).map_err(|err| {
                        format!("recovered tree oracle (elided={show_elided}): {err}")
                    })?;
                tree_syntax_nodes += tstats.syntax_nodes_checked;
                tree_no_single_primary_nodes += tstats.no_single_primary_nodes_checked;
                tested_modes += 1;

                let json_opts = JsonRenderOptions {
                    indent: Indentation::compact(),
                    show_elided,
                    ..JsonRenderOptions::default()
                };
                verify_direct_recovered_json_order(&recovered, json_opts).map_err(|err| {
                    format!("direct recovered JSON oracle (elided={show_elided}): {err}")
                })?;
                elided_leaves_checked +=
                    verify_recovered_json_and_tree_elided_leaves(&recovered, source, json_opts)
                        .map_err(|err| {
                            format!(
                                "recovered JSON/tree elided leaves (elided={show_elided}): {err}"
                            )
                        })?;
                if show_elided {
                    verify_recovered_plain_and_show_elided_json_shapes(&recovered, json_opts)
                        .map_err(|err| format!("recovered plain/show-elided JSON shapes: {err}"))?;
                }
                tested_modes += 1;

                let block_opts = GentufaBlockOptions {
                    show_elided,
                    ..GentufaBlockOptions::default()
                };
                let proj_opts = GentufaBlocksProjectionOptions {
                    blocks: block_opts,
                    show_compounds: true,
                };
                let projection =
                    recovered_gentufa_blocks_projection(&recovered, source, &words, &proj_opts);

                if show_elided
                    && projection
                        .bare
                        .blocks
                        .iter()
                        .any(|b| b.is_leaf && b.role.is_elided())
                {
                    saw_damaged_elision = true;
                }

                let expected_leaves = independent_expected_recovered_block_leaves(
                    recovered.parse_tree.as_ref(),
                    source,
                    &block_opts,
                );
                let (bare_traced, bare_trace) =
                    recovered_generated_model_blocks_layout_with_compounds_traced::<()>(
                        recovered.parse_tree.as_ref(),
                        source,
                        recovered.errors.len(),
                        &[],
                        &block_opts,
                        &[],
                    );
                verify_blocks_layout_grammar_order(
                    &bare_traced.layout,
                    &bare_trace,
                    Some(&expected_leaves),
                    true,
                )
                .map_err(|err| {
                    format!("recovered bare blocks oracle (elided={show_elided}): {err}")
                })?;
                verify_layout_emitted_predecessor_spans(&projection.bare).map_err(|err| {
                    format!("recovered bare predecessor spans (elided={show_elided}): {err}")
                })?;
                tested_modes += 1;

                if let Some(ref coalesced) = projection.coalesced {
                    verify_layout_emitted_predecessor_spans(coalesced).map_err(|err| {
                        format!("recovered grouped predecessor spans (elided={show_elided}): {err}")
                    })?;
                    let specs = specs_from_coalesced_and_bare(coalesced, &projection.bare)?;
                    let (grouped_traced, grouped_trace) =
                        recovered_generated_model_blocks_layout_with_compounds_traced::<()>(
                            recovered.parse_tree.as_ref(),
                            source,
                            recovered.errors.len(),
                            &[],
                            &block_opts,
                            &specs,
                        );
                    verify_blocks_layout_grammar_order(
                        &grouped_traced.layout,
                        &grouped_trace,
                        Some(&expected_leaves),
                        false,
                    )
                    .map_err(|err| {
                        format!("recovered grouped blocks oracle (elided={show_elided}): {err}")
                    })?;
                    applied_compound_layouts += 1;
                    tested_modes += 1;
                }
            }
        }
        other => {
            return Err(format!("unexpected parse outcome: {other:?}"));
        }
    }

    Ok(new!(FixtureAuditOutcome {
        morphology_failure: 0,
        blank_input: blank_count,
        valid_fixture: usize::from(is_valid),
        damaged_fixture: usize::from(!is_valid),
        damaged_with_elision: usize::from(saw_damaged_elision),
        dialect_fixture: usize::from(has_dialect),
        tested_modes,
        tree_syntax_nodes,
        tree_no_single_primary_nodes,
        applied_compound_layouts,
        elided_leaves_checked,
    }))
}

#[test]
#[ignore = "release corpus gate, run explicitly in CI"]
#[requires(true)]
#[ensures(true)]
fn corpus_tree_json_and_blocks_projections_preserve_grammar_order_and_ownership() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
    let paths = fixture_paths(root).expect("fixture paths");
    let total_inputs = paths.len();

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(8)
        .stack_size(16 * 1024 * 1024)
        .thread_name(|idx| format!("blocks-order-corpus-{idx}"))
        .build()
        .expect("build 8-thread rayon pool");

    let results: Vec<(PathBuf, Result<FixtureAuditOutcome, String>)> = pool.install(|| {
        paths
            .into_par_iter()
            .map(|path| {
                let res = audit_single_fixture(&path);
                (path, res)
            })
            .collect()
    });

    let mut summary = FixtureAuditOutcome::zero();
    let mut failures = Vec::new();
    for (path, res) in results {
        match res {
            Ok(outcome) => summary = summary.add(outcome),
            Err(err) => failures.push((path, err)),
        }
    }

    if !failures.is_empty() {
        for (path, err) in failures.iter().take(25) {
            eprintln!("FAIL {}: {err}", path.display());
        }
        panic!(
            "blocks_grammar_order failed on {} of {} fixtures",
            failures.len(),
            total_inputs
        );
    }

    // Small representative set of full `parse_gentufa_indexed_for_web` requests for web wiring and tooltips (`design.md:177`).
    assert!(matches!(
        {
            let request = GentufaWebRequest {
                text: String::new(),
                options: GentufaWebOptions::default(),
            };
            parse_gentufa_indexed_for_web(
                &jbotci_source::IndexedSource::borrowed(&request.text),
                &request.options,
            )
        },
        GentufaWebResult::Blank
    ));
    for (src, dialect) in [
        ("mi klama fi lo pa moi .i ku", None),
        ("le me lo me mi moi cu broda .i ku", None),
        ("mi djuno le nu do djuno le nu mi klama", None),
        ("zoi gy broda gy .e zoily lylyly ly", None),
        (
            "mi cusku ko'oi klama li'u .i ku",
            Some("((ko'oi -> lu mi))"),
        ),
        ("mi viska ko'oi", Some("((ko'oi -> lo ku lo ku))")),
    ] {
        for show_elided in [false, true] {
            for show_compounds in [false, true] {
                let res = {
                    let request = GentufaWebRequest {
                        text: src.to_owned(),
                        options: GentufaWebOptions {
                            show_elided,
                            show_compounds,
                            show_glosses: true,
                            dialect: dialect.map(str::to_owned),
                            ..GentufaWebOptions::default()
                        },
                    };
                    parse_gentufa_indexed_for_web(
                        &jbotci_source::IndexedSource::borrowed(&request.text),
                        &request.options,
                    )
                };
                let GentufaWebResult::Success(succ) = res else {
                    panic!("expected full web success on {src:?}");
                };
                verify_layout_emitted_predecessor_spans(&succ.blocks_layout)
                    .expect("full web layout predecessor spans");
            }
        }
    }

    println!(
        "CORPUS SUMMARY: total_inputs={total_inputs}, morphology_failures={}, blanks={}, \
         valid={}, damaged={}, damaged_with_elisions={}, dialect_fixtures={}, \
         tested_modes={}, applied_compound_layouts={}, tree_syntax_nodes={}, \
         tree_no_single_primary_nodes={}, elided_leaves_checked={}",
        summary.morphology_failure,
        summary.blank_input,
        summary.valid_fixture,
        summary.damaged_fixture,
        summary.damaged_with_elision,
        summary.dialect_fixture,
        summary.tested_modes,
        summary.applied_compound_layouts,
        summary.tree_syntax_nodes,
        summary.tree_no_single_primary_nodes,
        summary.elided_leaves_checked,
    );

    assert!(summary.valid_fixture > 0, "expected valid fixtures");
    assert!(summary.damaged_fixture > 0, "expected damaged fixtures");
    assert!(
        summary.elided_leaves_checked > 0,
        "expected non-zero elided leaves checked across corpus"
    );
    assert!(
        summary.damaged_with_elision >= 1_800,
        "damaged-with-elision count {} fell below required floor 1,800",
        summary.damaged_with_elision
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn representative_corpus_fixtures_pass_independent_order_and_owner_gate() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
    let representative = [
        "cll/chapter-13/section-13.13/c13e13d1.toml",
        "cll/chapter-04/section-4.7/c4e7d4.2.toml",
        "adhoc/syntax/descriptors/d0-recovered-through-quantified-operand.toml",
        "adhoc/syntax/links-jai/lr-be-error.toml",
        "adhoc/syntax/links-jai/ce-sr-elided-nonterm-default.toml",
        "adhoc/syntax/dialect-recovery/adjacent-descriptions.toml",
        "adhoc/syntax/dialect-recovery/brackets-round-trip.toml",
        "adhoc/morphology/sa/counted-shared-class.toml",
        "adhoc/syntax/camxes-exp-readd/lahe-mex/lahe-mai-infix-explicit-luhu-default.toml",
        "adhoc/syntax/cardinality/sei-no-terms-cu-nested.toml",
    ];
    let mut summary = FixtureAuditOutcome::zero();
    for rel in representative {
        let path = root.join(rel);
        let outcome = audit_single_fixture(&path)
            .unwrap_or_else(|err| panic!("blocks_grammar_order failed on {rel}: {err}"));
        summary = summary.add(outcome);
    }
    assert!(summary.valid_fixture >= 1);
    assert!(summary.damaged_fixture >= 4);
    assert!(summary.dialect_fixture >= 2);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn corpus_gate_oracle_rejects_moving_missing_item_past_valid_item_in_same_sequence() {
    use std::sync::Arc;

    use jbotci_morphology::segment_words_with_modifiers;
    use jbotci_source::SourceSpan;
    use jbotci_syntax::SyntaxRecoveryItem;
    use jbotci_syntax::fixture_test_support::{
        AcceptedParserRecoveryEmission, ParserRecoveryEmissionSite,
        parse_syntax_tree_with_recovery_and_captured_trace,
        verify_recovered_tree_against_independent_sources,
        verify_recovered_tree_token_partition_only,
    };
    use jbotci_syntax::tree::SyntaxRecoveryItemData;

    let source = "sei broda se'u mi klama vau vau";
    let words = segment_words_with_modifiers(source).expect("valid morphology");
    let (parse_result, captured_tokens, mut trace) =
        parse_syntax_tree_with_recovery_and_captured_trace(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("captured recovery trace");
    let data!(SyntaxRecoveryParse::Recovered { parse }) = parse_result.into_data() else {
        panic!("expected Recovered parse");
    };
    let mut tree = *parse.into_data().parse_tree;
    let text_occ_id = trace
        .occurrences
        .iter()
        .position(|occ| occ.rule == "text")
        .expect("root `text` occurrence");

    let missing = new!(SyntaxRecoveryItem::MissingRequiredField {
        error_index: 99,
        span: Arc::new(SourceSpan::new(None, 0, 0, 0, 0).expect("empty span")),
        expected: "free modifier".to_owned(),
    });
    tree.leading_free_modifiers.payload_mut().insert(
        0,
        Arc::new(generated_model::recovered::Recovered::error(
            missing.clone(),
        )),
    );
    trace.emissions.insert(
        0,
        new!(AcceptedParserRecoveryEmission {
            owner_occurrence_id: Some(text_occ_id),
            rule: "text",
            parser_field_index: 3,
            sequence_index: Some(0),
            site: ParserRecoveryEmissionSite::PayloadReplacement,
            item: missing,
        }),
    );

    verify_recovered_tree_against_independent_sources(&captured_tokens, &tree, &trace, true)
        .expect("unmutated `[Missing(e), Valid(item)]` at seq=Some(0) passes corpus gate oracle");

    // Planted mutant: move the zero-token `Missing` item past the `Valid` item in the same
    // sequence (`[Missing(e), Valid(item)] -> [Valid(item), Missing(e)]`), leaving the prepared
    // morphology token stream 100% unchanged.
    tree.leading_free_modifiers.payload_mut().swap(0, 1);
    verify_recovered_tree_token_partition_only(&captured_tokens, &tree, true)
        .expect("zero-token Missing swap leaves prepared morphology token stream unchanged");

    let err =
        verify_recovered_tree_against_independent_sources(&captured_tokens, &tree, &trace, true)
            .expect_err(
                "moving Missing past Valid in the same sequence must fail corpus gate oracle",
            );
    println!("[MUTATION CAUGHT: corpus_gate_sequence_move_missing_past_valid] {err}");
    assert!(
        err.contains("seq=Some(0)") && err.contains("seq=Some(1)"),
        "expected sequence-index mismatch error, got: {err}"
    );
}
