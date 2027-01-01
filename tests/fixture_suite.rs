#![recursion_limit = "1024"]

mod support;

use std::fs;
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
#[cfg(any(feature = "expensive_contracts", not(debug_assertions)))]
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[allow(unused_imports)]
use bityzba::{contract_trait, data, ensures, invariant, new, requires};
use jbotci_diagnostics::Diagnostic;
use jbotci_output::TextLayout;
use jbotci_source::{IndexedSource, SourceId};
use support::fixtures::{
    BracketExpectations, CllSelector, CommandOutputExpectation, DiagnosticExpectation,
    ExpectationStatus, Expectations, Facet, FacetResult, FixtureBackend, FixtureError,
    FixtureExport, FixtureSelector, GentufaOutputExpectation, JvozbaExpectation,
    JvozbaFixtureInput, JvozbaFixtureMode, JvozbaOutputExpectation, JvozbaSegmentExpectation,
    JvozbaSegmentKindExpectation, LoadedTestCase, MorphologyExpectation, MuplisForm,
    OrthographyBracketExpectations, OutputExpectations, Provenance, ProvenanceData,
    RecoveredExpectation, ReferenceExpectation, SemanticsExpectations, SyntaxExpectation, TestCase,
    TextExpectation, VlaseiOutputExpectation, XfailExpectation, filter_fixtures,
    fixture_morphology_options, import_export_file, load_fixture_file, load_fixture_path,
    load_fixture_tree, run_fixture_facets, run_fixture_facets_parallel, validate_fixture_tree,
    write_fixture_file,
};

#[cfg(any(feature = "expensive_contracts", not(debug_assertions)))]
use support::fixtures::fixture_paths;

#[cfg(not(debug_assertions))]
use jbotci_tree::RecoveryItemState;

#[cfg(not(debug_assertions))]
use support::fixtures::{
    RecoveredTreeExpectation, RecoveredTreeRecoveryItemExpectation,
    RecoveredTreeRecoveryItemKindExpectation,
};

// CI runs the all profile over the whole fixture tree. Keep every facet in
// Facet::all() in that profile so it is checked by the fixture jobs.
#[test]
#[requires(true)]
#[ensures(true)]
fn all_profile_covers_every_facet() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let profile = support::fixtures::load_profile(&root, "all").expect("load all profile");
    assert_eq!(profile.selector, FixtureSelector::default());
    for facet in Facet::all() {
        assert!(
            profile.facets.contains(facet),
            "all profile is missing {facet}"
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn loads_smoke_fixture() {
    let fixture_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/adhoc/smoke/coi.toml");
    let test_case = load_fixture_file(fixture_path).expect("fixture should load");
    assert_eq!(test_case.id, "adhoc.smoke.coi");
    assert_eq!(test_case.lojban, "coi");
    assert!(test_case.tags.contains(&"smoke".to_owned()));
    let vlasei_json = test_case
        .expectations
        .output
        .expect("output expectation")
        .vlasei
        .expect("vlasei output")
        .json
        .expect("vlasei JSON")
        .text;
    let value: serde_json::Value = serde_json::from_str(&vlasei_json).expect("vlasei JSON");
    assert_eq!(value[0]["PlainWord"]["Cmavo"]["phonemes"], "coĭ");
    assert_eq!(
        value[0]["PlainWord"]["Cmavo"]["span"],
        serde_json::json!([0, 3])
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn plain_and_groups_have_the_same_words_in_the_same_order_for_the_fixture_corpus() {
    #[requires(true)]
    #[ensures(true)]
    fn append_word_fragments(
        fragment: &jbotci_output::BracketSourceFragment,
        layout: TextLayout,
        output: &mut Vec<(
            jbotci_output::BracketSourceRange,
            String,
            jbotci_output::BracketSourceFragmentRole,
        )>,
    ) {
        match fragment {
            jbotci_output::BracketSourceFragment::Text { text, range, role } => {
                if let Some(range) = range {
                    output.push((*range, text.clone(), *role));
                }
            }
            jbotci_output::BracketSourceFragment::Span { children, .. } => {
                // In the grouped layout, the first and last children are bracket fragments.
                let contents = match layout {
                    TextLayout::Groups => &children[1..children.len() - 1],
                    TextLayout::Plain => children.as_slice(),
                };
                for child in contents {
                    append_word_fragments(child, layout, output);
                }
            }
        }
    }

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let fixtures = load_fixture_tree(&root).expect("fixtures should load");
    let options = jbotci_output::BracketRenderOptions::default();
    let mut checked = 0usize;
    for fixture in fixtures {
        let dialect = fixture
            .test_case
            .dialect_definition()
            .unwrap_or_else(|error| panic!("{} dialect error: {error}", fixture.test_case.id));
        let morphology_options = fixture_morphology_options(&fixture.test_case.id, &dialect)
            .expect("fixture morphology options");
        let syntax_options =
            jbotci_syntax::ParseOptions::default().with_dialect_definition(&dialect);
        let Ok(words) = jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id(
            &fixture.test_case.lojban,
            &morphology_options,
            Some(SourceId("<fixture>".to_owned())),
        ) else {
            continue;
        };
        let Ok(tree) = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            &fixture.test_case.lojban,
            &syntax_options,
        ) else {
            continue;
        };
        let (groups, plain) =
            jbotci_output::pretty_generated_model_source_fragment_pair_with_options(
                &tree,
                &fixture.test_case.lojban,
                options,
            )
            .expect("source fragment pair");
        let mut group_words = Vec::new();
        let mut plain_words = Vec::new();
        for fragment in &groups {
            append_word_fragments(fragment, TextLayout::Groups, &mut group_words);
        }
        for fragment in &plain {
            append_word_fragments(fragment, TextLayout::Plain, &mut plain_words);
        }
        assert_eq!(plain_words, group_words, "{}", fixture.test_case.id);
        checked += 1;
    }
    assert!(checked > 0);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn recovered_morphology_preserves_strict_first_error_for_failure_fixtures()
-> Result<(), FixtureError> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let fixtures = load_fixture_tree(&root).expect("fixtures should load");
    let mut checked = 0usize;
    let mut rendered_checked = 0usize;
    for fixture in fixtures {
        let Some(expectation) = &fixture.test_case.expectations.morphology else {
            continue;
        };
        if expectation.status != ExpectationStatus::Failure {
            continue;
        }
        let dialect = fixture
            .test_case
            .dialect_definition()
            .unwrap_or_else(|error| panic!("{} dialect error: {error}", fixture.test_case.id));
        let options = fixture_morphology_options(&fixture.test_case.id, &dialect)?;
        let source_id = Some(SourceId("<fixture>".to_owned()));
        let strict =
            jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id_attempt(
                &fixture.test_case.lojban,
                &options,
                source_id.clone(),
            )
            .into_data();
        let strict_error = strict.result.unwrap_err();
        let recovered = jbotci_morphology::segment_words_with_modifiers_recovered_with_options_and_source_id_attempt(
            &fixture.test_case.lojban,
            &options,
            source_id.clone(),
        )
        .into_data()
        .result
        .into_data();
        assert_eq!(
            recovered.errors.first(),
            Some(&strict_error),
            "{}",
            fixture.test_case.id
        );
        let capped = jbotci_morphology::segment_words_with_modifiers_recovered_with_options_and_source_id_attempt(
            &fixture.test_case.lojban,
            &options.clone().with_max_recovery_errors(1),
            source_id.clone(),
        )
        .into_data()
        .result
        .into_data();
        let indexed_source = IndexedSource::borrowed(&fixture.test_case.lojban);
        let mut old_diagnostics = strict
            .warnings
            .iter()
            .map(|warning| {
                warning
                    .to_indexed_diagnostic(source_id.clone(), &indexed_source)
                    .expect("morphology warning offsets belong to the fixture source")
            })
            .collect::<Vec<_>>();
        old_diagnostics.push(
            strict_error
                .to_indexed_diagnostic(source_id.clone(), &indexed_source)
                .expect("morphology error offsets belong to the fixture source"),
        );
        let mut new_diagnostics = capped
            .warnings
            .iter()
            .map(|warning| {
                warning
                    .to_indexed_diagnostic(source_id.clone(), &indexed_source)
                    .expect("morphology warning offsets belong to the fixture source")
            })
            .collect::<Vec<_>>();
        new_diagnostics.extend(capped.errors.iter().map(|error| {
            error
                .to_indexed_diagnostic(source_id.clone(), &indexed_source)
                .expect("morphology error offsets belong to the fixture source")
        }));
        assert_eq!(
            render_fixture_diagnostics(&fixture.test_case.lojban, &new_diagnostics),
            render_fixture_diagnostics(&fixture.test_case.lojban, &old_diagnostics),
            "--max-errors 1 morphology stderr changed for fixture {}",
            fixture.test_case.id,
        );
        rendered_checked += 1;
        checked += 1;
    }
    assert!(checked > 0);
    assert!(rendered_checked > 0);
    Ok(())
}

#[requires(true)]
#[ensures(diagnostics.is_empty() -> ret.is_empty())]
#[ensures(!diagnostics.is_empty() -> !ret.is_empty())]
fn render_fixture_diagnostics(source: &str, diagnostics: &[Diagnostic]) -> String {
    jbotci_output::render_indexed_diagnostics_with_limit(
        "<fixture>",
        &jbotci_source::IndexedSource::borrowed(source),
        diagnostics,
        new!(struct jbotci_output::DiagnosticRenderOptions {
            color: false,
            detail: jbotci_output::DiagnosticDetailMode::Summary,
            glyphs: jbotci_output::GlyphStyle::Unicode,
            terminal_width: jbotci_output::DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
        }),
        jbotci_output::budget::ByteLimit::new(usize::MAX).unwrap(),
    )
    .expect("fixture diagnostics should render")
}

#[cfg(feature = "expensive_contracts")]
#[test]
#[requires(true)]
#[ensures(true)]
fn recovered_morphology_contracts_hold_for_fixture_corpus() -> Result<(), FixtureError> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let fixtures = load_fixture_tree(&root).expect("fixtures should load");
    let mut checked = 0usize;
    for fixture in fixtures {
        let dialect = fixture
            .test_case
            .dialect_definition()
            .unwrap_or_else(|error| panic!("{} dialect error: {error}", fixture.test_case.id));
        let options = fixture_morphology_options(&fixture.test_case.id, &dialect)?;
        let _ =
            jbotci_morphology::segment_words_with_modifiers_recovered_with_options_and_source_id(
                &fixture.test_case.lojban,
                &options,
                Some(SourceId("<fixture>".to_owned())),
            );
        checked += 1;
    }
    assert!(checked > 0);
    Ok(())
}

#[cfg(feature = "expensive_contracts")]
#[test]
#[requires(true)]
#[ensures(true)]
fn recovered_syntax_contracts_hold_for_fixture_corpus() {
    run_on_fixture_worker_stack(recovered_syntax_contracts_hold_for_fixture_corpus_inner);
}

#[cfg(feature = "expensive_contracts")]
#[requires(true)]
#[ensures(true)]
fn recovered_syntax_contracts_hold_for_fixture_corpus_inner() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let paths = fixture_paths(&root).expect("fixture paths should load");
    if let Some((start, end)) = recovered_syntax_contract_worker_range() {
        let checked = recovered_syntax_contract_fixture_range(&paths, start, end)
            .expect("fixture chunk should load");
        println!("checked={checked}");
        return;
    }

    let current_exe = std::env::current_exe().expect("current test binary path");
    let mut checked = 0usize;
    for start in (0..paths.len()).step_by(RECOVERED_SYNTAX_CONTRACT_CHUNK_SIZE) {
        let end = paths
            .len()
            .min(start + RECOVERED_SYNTAX_CONTRACT_CHUNK_SIZE);
        let output = fixture_worker_command(
            &current_exe,
            "recovered_syntax_contracts_hold_for_fixture_corpus",
        )
        .env("RECOVERED_SYNTAX_CONTRACT_START", start.to_string())
        .env("RECOVERED_SYNTAX_CONTRACT_END", end.to_string())
        .output()
        .expect("fixture chunk process should run");
        if !output.status.success() {
            panic!(
                "fixture chunk {start}..{end} failed with status {:?}\nstdout:\n{}\nstderr:\n{}",
                output.status.code(),
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
        }
        checked += checked_count_from_test_stdout(&output.stdout);
    }
    assert!(checked > 0);
}

#[cfg(feature = "expensive_contracts")]
const RECOVERED_SYNTAX_CONTRACT_CHUNK_SIZE: usize = 1000;

#[cfg(feature = "expensive_contracts")]
#[requires(true)]
#[ensures(ret.is_none_or(|(start, end)| start <= end))]
fn recovered_syntax_contract_worker_range() -> Option<(usize, usize)> {
    let start = std::env::var("RECOVERED_SYNTAX_CONTRACT_START")
        .ok()?
        .parse()
        .ok()?;
    let end = std::env::var("RECOVERED_SYNTAX_CONTRACT_END")
        .ok()?
        .parse()
        .ok()?;
    (start <= end).then_some((start, end))
}

#[cfg(feature = "expensive_contracts")]
#[requires(start <= end)]
#[ensures(ret.as_ref().is_ok_and(|checked| *checked <= paths.len()) || ret.is_err())]
fn recovered_syntax_contract_fixture_range(
    paths: &[PathBuf],
    start: usize,
    end: usize,
) -> Result<usize, FixtureError> {
    let start = start.min(paths.len());
    let end = end.min(paths.len());
    let mut checked = 0usize;
    for path in &paths[start..end] {
        let fixture = load_fixture_path(path)?;
        let dialect = fixture
            .test_case
            .dialect_definition()
            .unwrap_or_else(|error| panic!("{} dialect error: {error}", fixture.test_case.id));
        let morphology_options = fixture_morphology_options(&fixture.test_case.id, &dialect)?;
        let syntax_options = jbotci_syntax::ParseOptions::default()
            .with_dialect_definition(&dialect)
            .with_max_recovery_errors(1);
        let Ok(words) = jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id(
            &fixture.test_case.lojban,
            &morphology_options,
            Some(SourceId("<fixture>".to_owned())),
        ) else {
            continue;
        };
        let Ok(strict) = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            &fixture.test_case.lojban,
            &syntax_options,
        ) else {
            continue;
        };
        let strict = *strict;
        let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            &fixture.test_case.lojban,
            &syntax_options,
        )
        .expect("an uninterrupted recovered parse returns a tree")
        .into_data();
        assert!(
            recovered.errors.is_empty(),
            "{} strict parse succeeded but recovered API reported errors: {:?}",
            fixture.test_case.id,
            recovered.errors,
        );
        let valid = (*recovered.parse_tree).try_into_valid();
        assert_eq!(
            valid,
            Ok(strict),
            "{} zero-error recovered parse differs from strict parse",
            fixture.test_case.id,
        );
        checked += 1;
    }
    Ok(checked)
}

#[cfg(feature = "expensive_contracts")]
#[test]
#[requires(true)]
#[ensures(true)]
fn recovery_reachability_filter_matches_disabled_fixture_corpus() -> Result<(), FixtureError> {
    run_on_fixture_worker_stack(recovery_reachability_filter_matches_disabled_fixture_corpus_inner)
}

#[cfg(feature = "expensive_contracts")]
#[test]
#[ignore = "requires JBOTCI_RECOVERY_EQUIVALENCE_DOCUMENT"]
#[requires(true)]
#[ensures(true)]
fn recovery_reachability_external_document_matches_disabled() -> Result<(), FixtureError> {
    let path = std::env::var("JBOTCI_RECOVERY_EQUIVALENCE_DOCUMENT")
        .expect("JBOTCI_RECOVERY_EQUIVALENCE_DOCUMENT must name the external document");
    let source = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("external recovery document {path} should load: {error}"));
    let telemetry =
        recovery_reachability_telemetry_values(assert_recovery_reachability_equivalent(
            &path,
            &source,
            &jbotci_dialect::DialectDefinition::default(),
            None,
        )?);
    println!(
        "external_recovery_document={path} \
         local(exact_considered={},exact_run={},exact_skipped={},exact_wins={},natural_wins={},both_fail={},exact_run_rejected={},skip_verified_rejected={},skip_false_positive={},cap_retained_away={}) \
         boundary_resync(exact_considered={},exact_run={},exact_skipped={},exact_wins={},natural_wins={},both_fail={},exact_run_rejected={},skip_verified_rejected={},skip_false_positive={},cap_retained_away={})",
        telemetry[0],
        telemetry[1],
        telemetry[2],
        telemetry[3],
        telemetry[4],
        telemetry[5],
        telemetry[6],
        telemetry[7],
        telemetry[8],
        telemetry[9],
        telemetry[10],
        telemetry[11],
        telemetry[12],
        telemetry[13],
        telemetry[14],
        telemetry[15],
        telemetry[16],
        telemetry[17],
        telemetry[18],
        telemetry[19],
    );
    assert_eq!(telemetry[8], 0);
    assert_eq!(telemetry[18], 0);
    Ok(())
}

#[cfg(feature = "expensive_contracts")]
#[requires(true)]
#[ensures(true)]
fn recovery_reachability_filter_matches_disabled_fixture_corpus_inner() -> Result<(), FixtureError>
{
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let paths = fixture_paths(&root).expect("fixture paths should load");
    if let Some((start, end)) = recovery_reachability_worker_range() {
        let (checked, telemetry) = recovery_reachability_fixture_range(&paths, start, end)?;
        println!("checked={checked}");
        println!(
            "recovery_reachability_telemetry={}",
            serde_json::to_string(&recovery_reachability_telemetry_values(telemetry))
                .expect("telemetry array serializes")
        );
        return Ok(());
    }

    let current_exe = std::env::current_exe().expect("current test binary path");
    let mut checked = 0usize;
    let mut telemetry_values = [0u64; 20];
    for start in (0..paths.len()).step_by(RECOVERY_REACHABILITY_CHUNK_SIZE) {
        let end = paths.len().min(start + RECOVERY_REACHABILITY_CHUNK_SIZE);
        let output = fixture_worker_command(
            &current_exe,
            "recovery_reachability_filter_matches_disabled_fixture_corpus",
        )
        .env("RECOVERY_REACHABILITY_START", start.to_string())
        .env("RECOVERY_REACHABILITY_END", end.to_string())
        .output()
        .expect("fixture chunk process should run");
        if !output.status.success() {
            panic!(
                "fixture chunk {start}..{end} failed with status {:?}\nstdout:\n{}\nstderr:\n{}",
                output.status.code(),
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
        }
        checked += checked_count_from_test_stdout(&output.stdout);
        let chunk_values = recovery_reachability_values_from_test_stdout(&output.stdout);
        for (total, chunk) in telemetry_values.iter_mut().zip(chunk_values) {
            *total = total
                .checked_add(chunk)
                .expect("corpus telemetry does not overflow");
        }
    }

    if let Ok(path) = std::env::var("JBOTCI_RECOVERY_EQUIVALENCE_DOCUMENT") {
        let source = fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!("external recovery document {path} should load: {error}")
        });
        let external_telemetry = assert_recovery_reachability_equivalent(
            &path,
            &source,
            &jbotci_dialect::DialectDefinition::default(),
            None,
        )?;
        for (total, external) in telemetry_values
            .iter_mut()
            .zip(recovery_reachability_telemetry_values(external_telemetry))
        {
            *total = total
                .checked_add(external)
                .expect("external-document telemetry does not overflow");
        }
        checked += 1;
    }

    println!(
        "filter_off_fixture_corpus checked={checked} \
         local(exact_considered={},exact_run={},exact_skipped={},exact_wins={},natural_wins={},both_fail={},exact_run_rejected={},skip_verified_rejected={},skip_false_positive={},cap_retained_away={}) \
         boundary_resync(exact_considered={},exact_run={},exact_skipped={},exact_wins={},natural_wins={},both_fail={},exact_run_rejected={},skip_verified_rejected={},skip_false_positive={},cap_retained_away={})",
        telemetry_values[0],
        telemetry_values[1],
        telemetry_values[2],
        telemetry_values[3],
        telemetry_values[4],
        telemetry_values[5],
        telemetry_values[6],
        telemetry_values[7],
        telemetry_values[8],
        telemetry_values[9],
        telemetry_values[10],
        telemetry_values[11],
        telemetry_values[12],
        telemetry_values[13],
        telemetry_values[14],
        telemetry_values[15],
        telemetry_values[16],
        telemetry_values[17],
        telemetry_values[18],
        telemetry_values[19],
    );
    assert!(checked > 0);
    assert_eq!(
        telemetry_values[8], 0,
        "Local skip false positives must remain zero"
    );
    assert_eq!(
        telemetry_values[18], 0,
        "BoundaryResync skip false positives must remain zero"
    );
    Ok(())
}

#[cfg(feature = "expensive_contracts")]
const RECOVERY_REACHABILITY_CHUNK_SIZE: usize = 500;

#[cfg(feature = "expensive_contracts")]
#[requires(true)]
#[ensures(ret.is_none_or(|(start, end)| start <= end))]
fn recovery_reachability_worker_range() -> Option<(usize, usize)> {
    let start = std::env::var("RECOVERY_REACHABILITY_START")
        .ok()?
        .parse()
        .ok()?;
    let end = std::env::var("RECOVERY_REACHABILITY_END")
        .ok()?
        .parse()
        .ok()?;
    (start <= end).then_some((start, end))
}

#[cfg(feature = "expensive_contracts")]
#[requires(start <= end)]
#[ensures(ret.as_ref().is_ok_and(|(checked, _)| *checked <= paths.len()) || ret.is_err())]
fn recovery_reachability_fixture_range(
    paths: &[PathBuf],
    start: usize,
    end: usize,
) -> Result<(usize, jbotci_syntax::RecoveryReachabilityTelemetry), FixtureError> {
    let start = start.min(paths.len());
    let end = end.min(paths.len());
    let mut checked = 0usize;
    let mut telemetry = jbotci_syntax::RecoveryReachabilityTelemetry::default();
    for path in &paths[start..end] {
        let fixture = load_fixture_path(path)?;
        let dialect = fixture
            .test_case
            .dialect_definition()
            .unwrap_or_else(|error| panic!("{} dialect error: {error}", fixture.test_case.id));
        let max_errors = fixture
            .test_case
            .expectations
            .syntax
            .as_ref()
            .and_then(|syntax| syntax.recovered.as_ref())
            .and_then(|recovered| recovered.max_errors);
        telemetry.add_assign(assert_recovery_reachability_equivalent(
            &fixture.test_case.id,
            &fixture.test_case.lojban,
            &dialect,
            max_errors,
        )?);
        checked += 1;
    }
    Ok((checked, telemetry))
}

#[cfg(feature = "expensive_contracts")]
#[requires(!id.is_empty())]
#[ensures(true)]
fn assert_recovery_reachability_equivalent(
    id: &str,
    source: &str,
    dialect: &jbotci_dialect::DialectDefinition,
    max_errors: Option<usize>,
) -> Result<jbotci_syntax::RecoveryReachabilityTelemetry, FixtureError> {
    let morphology_options = fixture_morphology_options(id, dialect)?;
    let Ok(words) = jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id(
        source,
        &morphology_options,
        Some(SourceId("<fixture>".to_owned())),
    ) else {
        return Ok(jbotci_syntax::RecoveryReachabilityTelemetry::default());
    };
    let mut syntax_options =
        jbotci_syntax::ParseOptions::default().with_dialect_definition(dialect);
    if let Some(max_errors) = max_errors {
        syntax_options = syntax_options.with_max_recovery_errors(max_errors);
    }
    let (filtered, telemetry) =
        jbotci_syntax::with_recovery_reachability_instrumentation(true, || {
            jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
                &words,
                source,
                &syntax_options,
            )
            .expect("an uninterrupted recovered parse returns a tree")
        });
    let (unfiltered, _) = jbotci_syntax::with_recovery_reachability_instrumentation(false, || {
        jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &syntax_options,
        )
        .expect("an uninterrupted recovered parse returns a tree")
    });
    // Compare typed contents rather than pretty-printing deeply nested trees.
    // Exhaustive patterns force this check to cover any future result fields.
    let data!(struct jbotci_syntax::RecoveredSyntaxParse {
        parse_tree: filtered_tree,
        errors: filtered_errors,
        warnings: filtered_warnings,
    }) = filtered.as_data();
    let data!(struct jbotci_syntax::RecoveredSyntaxParse {
        parse_tree: unfiltered_tree,
        errors: unfiltered_errors,
        warnings: unfiltered_warnings,
    }) = unfiltered.as_data();
    assert_eq!(
        filtered_tree, unfiltered_tree,
        "{id}: filtered and filter-disabled recovered parse trees differ"
    );
    assert_eq!(
        filtered_errors, unfiltered_errors,
        "{id}: filtered and filter-disabled recovered syntax errors differ"
    );
    assert_eq!(
        filtered_warnings, unfiltered_warnings,
        "{id}: filtered and filter-disabled recovered syntax warnings differ"
    );
    Ok(telemetry)
}

#[cfg(feature = "expensive_contracts")]
#[requires(true)]
#[ensures(ret.len() == 20)]
fn recovery_reachability_telemetry_values(
    telemetry: jbotci_syntax::RecoveryReachabilityTelemetry,
) -> [u64; 20] {
    [
        telemetry.local.exact_considered,
        telemetry.local.exact_run,
        telemetry.local.exact_skipped,
        telemetry.local.exact_wins,
        telemetry.local.natural_wins,
        telemetry.local.both_fail,
        telemetry.local.exact_run_rejected,
        telemetry.local.skip_verified_rejected,
        telemetry.local.skip_false_positive,
        telemetry.local.cap_retained_away,
        telemetry.boundary_resync.exact_considered,
        telemetry.boundary_resync.exact_run,
        telemetry.boundary_resync.exact_skipped,
        telemetry.boundary_resync.exact_wins,
        telemetry.boundary_resync.natural_wins,
        telemetry.boundary_resync.both_fail,
        telemetry.boundary_resync.exact_run_rejected,
        telemetry.boundary_resync.skip_verified_rejected,
        telemetry.boundary_resync.skip_false_positive,
        telemetry.boundary_resync.cap_retained_away,
    ]
}

#[cfg(feature = "expensive_contracts")]
#[requires(true)]
#[ensures(ret.len() == 20)]
fn recovery_reachability_values_from_test_stdout(stdout: &[u8]) -> [u64; 20] {
    let stdout = String::from_utf8_lossy(stdout);
    let values = stdout
        .lines()
        .find_map(|line| line.strip_prefix("recovery_reachability_telemetry="))
        .unwrap_or_else(|| panic!("worker stdout is missing telemetry: {stdout}"));
    serde_json::from_str(values)
        .unwrap_or_else(|error| panic!("worker telemetry should be a 20-value array: {error}"))
}

/// Keep worker markers separate from libtest's progress output in either thread mode.
#[cfg(any(feature = "expensive_contracts", not(debug_assertions)))]
#[requires(exe.is_absolute() && !test_name.is_empty() && !test_name.contains('\0'))]
#[ensures(ret.get_program() == exe.as_os_str())]
#[ensures(ret.get_args().any(|arg| arg == std::ffi::OsStr::new("--format=terse")))]
fn fixture_worker_command(exe: &Path, test_name: &str) -> Command {
    let mut command = Command::new(exe);
    command
        .arg(test_name)
        .arg("--exact")
        .arg("--nocapture")
        .arg("--format=terse");
    command
}

#[cfg(any(feature = "expensive_contracts", not(debug_assertions)))]
#[test]
#[requires(true)]
#[ensures(true)]
fn fixture_worker_count_protocol_survives_both_test_thread_modes() {
    const PROBE: &str = "FIXTURE_WORKER_COUNT_PROTOCOL_PROBE";
    if std::env::var_os(PROBE).is_some() {
        println!("checked=7");
        return;
    }
    let current_exe = std::env::current_exe().expect("current test binary path");
    for threads in ["1", "2"] {
        let output = fixture_worker_command(
            &current_exe,
            "fixture_worker_count_protocol_survives_both_test_thread_modes",
        )
        .env(PROBE, "1")
        .env("RUST_TEST_THREADS", threads)
        .output()
        .expect("count probe should run");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            checked_count_from_test_stdout(&output.stdout),
            7,
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
    }
}

#[cfg(any(feature = "expensive_contracts", not(debug_assertions)))]
#[requires(true)]
#[ensures(true)]
fn checked_count_from_test_stdout(stdout: &[u8]) -> usize {
    let stdout = String::from_utf8_lossy(stdout);
    stdout
        .lines()
        .find_map(|line| line.strip_prefix("checked=")?.parse().ok())
        .unwrap_or(0)
}

#[test]
#[requires(true)]
#[ensures(true)]
fn load_fixture_normalizes_crlf_storage_newlines() {
    let temp_root = temp_root("jbotci-fixture-crlf-load-test");
    fs::create_dir_all(&temp_root).expect("temp root");
    let fixture_path = temp_root.join("fixture.toml");
    fs::write(
        &fixture_path,
        "id = \"adhoc.crlf-load\"\r\nlojban = \"\"\"\r\ncoi\r\n.i do klama\"\"\"\r\n",
    )
    .expect("write fixture");

    let test_case = load_fixture_file(&fixture_path).expect("fixture should load");

    assert_eq!(test_case.id, "adhoc.crlf-load");
    assert_eq!(test_case.lojban, "coi\n.i do klama");
    let _ = fs::remove_dir_all(temp_root);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn load_fixture_reads_external_lojban_filename() {
    let temp_root = temp_root("jbotci-fixture-external-source-test");
    let text_dir = temp_root.join("texts");
    fs::create_dir_all(&text_dir).expect("text dir");
    fs::write(text_dir.join("source.txt"), "coi\r\n.i do klama\r\n").expect("write source");
    let fixture_path = temp_root.join("fixture.toml");
    fs::write(
        &fixture_path,
        "id = \"adhoc.external-source\"\nlojban-filename = \"texts/source.txt\"\n",
    )
    .expect("write fixture");

    let test_case = load_fixture_file(&fixture_path).expect("fixture should load");

    assert_eq!(test_case.id, "adhoc.external-source");
    assert_eq!(test_case.lojban, "coi\n.i do klama\n");
    assert_eq!(
        test_case.lojban_filename.as_deref(),
        Some(Path::new("texts/source.txt"))
    );

    write_fixture_file(&fixture_path, &test_case).expect("rewrite fixture");
    let rewritten = fs::read_to_string(&fixture_path).expect("read rewritten fixture");
    assert!(rewritten.contains("lojban-filename = \"texts/source.txt\""));
    assert!(!rewritten.contains("lojban = "));
    let _ = fs::remove_dir_all(temp_root);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn load_fixture_rejects_ambiguous_lojban_sources() {
    let temp_root = temp_root("jbotci-fixture-ambiguous-source-test");
    fs::create_dir_all(&temp_root).expect("temp root");
    let fixture_path = temp_root.join("fixture.toml");
    fs::write(
        &fixture_path,
        "id = \"adhoc.ambiguous-source\"\nlojban = \"coi\"\nlojban-filename = \"coi.txt\"\n",
    )
    .expect("write fixture");

    let error = load_fixture_file(&fixture_path).expect_err("fixture should fail");

    assert!(matches!(error, FixtureError::InvalidLojbanSource { .. }));
    let _ = fs::remove_dir_all(temp_root);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn load_fixture_rejects_unsafe_lojban_filename() {
    let temp_root = temp_root("jbotci-fixture-unsafe-source-test");
    fs::create_dir_all(&temp_root).expect("temp root");
    let fixture_path = temp_root.join("fixture.toml");
    fs::write(
        &fixture_path,
        "id = \"adhoc.unsafe-source\"\nlojban-filename = \"../outside.txt\"\n",
    )
    .expect("write fixture");

    let error = load_fixture_file(&fixture_path).expect_err("fixture should fail");

    assert!(matches!(error, FixtureError::InvalidLojbanSource { .. }));
    let _ = fs::remove_dir_all(temp_root);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn profile_filters_cll_chapter_and_muplis_form() {
    let root = Path::new("tests/fixtures");
    let cll = loaded_case(
        "tests/fixtures/cll/chapter-18/section-18.3/c18e3d1.toml",
        TestCase {
            id: "cll.18.3.c18e3d1".into(),
            lojban: "coi".into(),
            lojban_filename: None,
            dialect: None,
            translation_en: None,
            gloss_en: None,
            tags: vec![],
            provenance: vec![new!(Provenance::Cll {
                chapter: Some(nonzero_chapter(18)),
                appendix: None,
                section_number: Some("18.3".into()),
                section_id: "c18s3".into(),
                example_number: Some("18.12".into()),
                example_id: Some("c18e3d1".into()),
                source_path: Some("vendor/cll/chapters/18.xml".into()),
                lojban_divergence: None,
                former_cll_example: None,
            })],
            expectations: Expectations::default(),
        },
    );
    let muplis = loaded_case(
        "tests/fixtures/muplis/collection-18/1-front.toml",
        TestCase {
            id: "muplis.18.1.front".into(),
            lojban: "coi".into(),
            lojban_filename: None,
            dialect: None,
            translation_en: None,
            gloss_en: None,
            tags: vec![],
            provenance: vec![new!(Provenance::Muplis {
                collection_id: "18".into(),
                item_id: Some("1".into()),
                form: Some(MuplisForm::Front),
                url: None,
            })],
            expectations: Expectations::default(),
        },
    );
    let fixtures = vec![cll, muplis];
    let mut cll_selector_data = FixtureSelector::default().into_data();
    cll_selector_data.cll = Some(CllSelector {
        chapter: Some(nonzero_chapter(18)),
        example_id: Some("c18e3d1".into()),
        ..CllSelector::default()
    });
    let cll_selector = FixtureSelector::from_data(cll_selector_data);
    assert_eq!(filter_fixtures(root, &fixtures, &cll_selector).len(), 1);

    let mut muplis_selector_data = FixtureSelector::default().into_data();
    muplis_selector_data.muplis = Some(support::fixtures::MuplisSelector {
        collection_id: Some("18".into()),
        form: Some(MuplisForm::Front),
        ..support::fixtures::MuplisSelector::default()
    });
    let muplis_selector = FixtureSelector::from_data(muplis_selector_data);
    assert_eq!(filter_fixtures(root, &fixtures, &muplis_selector).len(), 1);

    let mut exact_selector_data = FixtureSelector::default().into_data();
    exact_selector_data
        .paths
        .push("muplis/collection-18/1-front.toml".to_owned());
    let exact_selector = FixtureSelector::from_data(exact_selector_data);
    let exact_matches = filter_fixtures(root, &fixtures, &exact_selector);
    assert_eq!(exact_matches.len(), 1);
    assert_eq!(exact_matches[0].test_case.id, "muplis.18.1.front");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn fixture_loader_ignores_legacy_markers_inside_strings() {
    let temp_root = temp_root("jbotci-fixture-legacy-string-test");
    fs::create_dir_all(&temp_root).expect("temp root");
    let fixture_path = temp_root.join("fixture.toml");
    fs::write(
        &fixture_path,
        r#"
id = "adhoc.legacy-string"
lojban = "coi"
translation-en = "This prose mentions constructor = and kind = \"node\"."

[[provenance]]
kind = "adhoc"

[expectations]
"#,
    )
    .expect("write fixture");

    let loaded = load_fixture_file(&fixture_path).expect("fixture should load");

    assert_eq!(loaded.id, "adhoc.legacy-string");
    fs::remove_dir_all(temp_root).unwrap();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn fixture_loader_rejects_structural_legacy_expectation_keys() {
    let temp_root = temp_root("jbotci-fixture-legacy-key-test");
    fs::create_dir_all(&temp_root).expect("temp root");
    let fixture_path = temp_root.join("fixture.toml");
    fs::write(
        &fixture_path,
        r#"
id = "adhoc.legacy-key"
lojban = "coi"

[[provenance]]
kind = "adhoc"

[expectations.syntax.parse-tree]
kind = "node"
"#,
    )
    .expect("write fixture");

    let error = load_fixture_file(&fixture_path).expect_err("legacy fixture should fail");

    assert!(matches!(
        error,
        FixtureError::LegacyExpectationFormat { .. }
    ));
    fs::remove_dir_all(temp_root).unwrap();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn fake_runner_counts_failures() {
    #[invariant(true)]
    struct FakeBackend;
    #[contract_trait]
    impl FixtureBackend for FakeBackend {
        #[requires(true)]
        #[ensures(true)]
        fn run(&self, _fixture: &LoadedTestCase, facet: Facet) -> FacetResult {
            match facet {
                Facet::Morphology => FacetResult::passed(),
                Facet::Syntax => FacetResult::failed("syntax failed"),
                _ => FacetResult::skipped("not selected"),
            }
        }
    }

    let case = loaded_case(
        "tests/fixtures/adhoc/smoke/coi.toml",
        TestCase {
            id: "adhoc.smoke.coi".into(),
            lojban: "coi".into(),
            lojban_filename: None,
            dialect: None,
            translation_en: None,
            gloss_en: None,
            tags: vec!["smoke".into()],
            provenance: vec![new!(Provenance::Adhoc { description: None })],
            expectations: Expectations::default(),
        },
    );
    let fixtures = vec![&case];
    let summary = run_fixture_facets(&FakeBackend, &fixtures, &[Facet::Morphology, Facet::Syntax]);
    assert_eq!(summary.passed, 1);
    assert_eq!(summary.failed, 1);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn fake_runner_counts_xfails() {
    #[invariant(true)]
    struct FakeBackend;
    #[contract_trait]
    impl FixtureBackend for FakeBackend {
        #[requires(true)]
        #[ensures(true)]
        fn run(&self, _fixture: &LoadedTestCase, facet: Facet) -> FacetResult {
            match facet {
                Facet::Syntax => FacetResult::xfailed("known v0 xfail"),
                _ => FacetResult::passed(),
            }
        }
    }

    let case = loaded_case(
        "tests/fixtures/adhoc/xfail.toml",
        TestCase {
            id: "adhoc.xfail".into(),
            lojban: "coi".into(),
            lojban_filename: None,
            dialect: None,
            translation_en: None,
            gloss_en: None,
            tags: vec![],
            provenance: vec![new!(Provenance::Adhoc { description: None })],
            expectations: Expectations::default(),
        },
    );
    let fixtures = vec![&case];
    let summary = run_fixture_facets(&FakeBackend, &fixtures, &[Facet::Syntax]);
    assert_eq!(summary.xfailed, 1);
    assert_eq!(summary.failed, 0);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn parallel_runner_matches_serial_summary() {
    #[invariant(true)]
    struct FakeBackend;
    #[contract_trait]
    impl FixtureBackend for FakeBackend {
        #[requires(true)]
        #[ensures(true)]
        fn run(&self, fixture: &LoadedTestCase, facet: Facet) -> FacetResult {
            match (&fixture.test_case.id[..], facet) {
                ("adhoc.first", Facet::Morphology) => FacetResult::passed(),
                ("adhoc.second", Facet::Morphology) => FacetResult::failed("mismatch"),
                _ => FacetResult::skipped("not selected"),
            }
        }
    }

    let first = loaded_case(
        "tests/fixtures/adhoc/first.toml",
        TestCase {
            id: "adhoc.first".into(),
            lojban: "coi".into(),
            lojban_filename: None,
            dialect: None,
            translation_en: None,
            gloss_en: None,
            tags: vec![],
            provenance: vec![new!(Provenance::Adhoc { description: None })],
            expectations: Expectations::default(),
        },
    );
    let second = loaded_case(
        "tests/fixtures/adhoc/second.toml",
        TestCase {
            id: "adhoc.second".into(),
            lojban: "co'o".into(),
            lojban_filename: None,
            dialect: None,
            translation_en: None,
            gloss_en: None,
            tags: vec![],
            provenance: vec![new!(Provenance::Adhoc { description: None })],
            expectations: Expectations::default(),
        },
    );
    let fixtures = vec![&first, &second];
    let facets = [Facet::Morphology, Facet::Syntax];
    assert_eq!(
        run_fixture_facets_parallel(&FakeBackend, &fixtures, &facets),
        run_fixture_facets(&FakeBackend, &fixtures, &facets)
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn morphology_matches_simple_cll_fixture_expectation() {
    let fixture_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/cll/chapter-05/section-5.1/c5e1d1.toml");
    let test_case = load_fixture_file(fixture_path).expect("fixture should load");
    let expected = test_case
        .expectations
        .morphology
        .expect("morphology expectation")
        .raw
        .expect("morphology raw")
        .text;
    let actual = jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id(
        &test_case.lojban,
        &jbotci_morphology::MorphologyOptions::default(),
        Some(SourceId("<fixture>".to_owned())),
    )
    .expect("simple fixture should segment");
    assert_eq!(format!("{actual:?}"), expected);
}

#[cfg(not(debug_assertions))]
#[test]
#[requires(true)]
#[ensures(true)]
fn recovered_syntax_first_error_matches_strict_failure_fixtures() {
    run_on_fixture_worker_stack(recovered_syntax_first_error_matches_strict_failure_fixtures_inner);
}

#[cfg(not(debug_assertions))]
#[requires(true)]
#[ensures(true)]
fn recovered_syntax_first_error_matches_strict_failure_fixtures_inner() {
    let fixture_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let paths = fixture_paths(&fixture_root).expect("fixture paths should load");
    if let Some((start, end)) = recovered_syntax_first_error_worker_range() {
        let checked = recovered_syntax_first_error_fixture_range(&paths, start, end)
            .expect("fixture chunk should load");
        println!("checked={checked}");
        return;
    }

    let current_exe = std::env::current_exe().expect("current test binary path");
    let mut checked = 0usize;
    for start in (0..paths.len()).step_by(RECOVERED_SYNTAX_FIRST_ERROR_CHUNK_SIZE) {
        let end = paths
            .len()
            .min(start + RECOVERED_SYNTAX_FIRST_ERROR_CHUNK_SIZE);
        let output = fixture_worker_command(
            &current_exe,
            "recovered_syntax_first_error_matches_strict_failure_fixtures",
        )
        .env("RECOVERED_SYNTAX_FIRST_ERROR_START", start.to_string())
        .env("RECOVERED_SYNTAX_FIRST_ERROR_END", end.to_string())
        .output()
        .expect("fixture chunk process should run");
        if !output.status.success() {
            panic!(
                "fixture chunk {start}..{end} failed with status {:?}\nstdout:\n{}\nstderr:\n{}",
                output.status.code(),
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
        }
        checked += checked_count_from_test_stdout(&output.stdout);
    }
    assert!(checked > 0, "expected at least one syntax-failure fixture");
}

#[cfg(not(debug_assertions))]
const RECOVERED_SYNTAX_FIRST_ERROR_CHUNK_SIZE: usize = 1000;

#[cfg(not(debug_assertions))]
#[requires(true)]
#[ensures(ret.is_none_or(|(start, end)| start <= end))]
fn recovered_syntax_first_error_worker_range() -> Option<(usize, usize)> {
    let start = std::env::var("RECOVERED_SYNTAX_FIRST_ERROR_START")
        .ok()?
        .parse()
        .ok()?;
    let end = std::env::var("RECOVERED_SYNTAX_FIRST_ERROR_END")
        .ok()?
        .parse()
        .ok()?;
    (start <= end).then_some((start, end))
}

#[cfg(not(debug_assertions))]
#[requires(start <= end)]
#[ensures(ret.as_ref().is_ok_and(|checked| *checked <= paths.len()) || ret.is_err())]
fn recovered_syntax_first_error_fixture_range(
    paths: &[PathBuf],
    start: usize,
    end: usize,
) -> Result<usize, FixtureError> {
    let start = start.min(paths.len());
    let end = end.min(paths.len());
    let mut checked = 0usize;
    for path in &paths[start..end] {
        let fixture = load_fixture_path(path)?;
        let Some(expectation) = fixture.test_case.expectations.syntax.as_ref() else {
            continue;
        };
        if expectation.status != ExpectationStatus::Failure {
            continue;
        }
        let dialect = fixture
            .test_case
            .dialect_definition()
            .expect("fixture dialect should parse");
        let morphology_options = fixture_morphology_options(&fixture.test_case.id, &dialect)?;
        let source_id = Some(SourceId("<fixture>".to_owned()));
        let morphology =
            jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id_attempt(
                &fixture.test_case.lojban,
                &morphology_options,
                source_id.clone(),
            )
            .into_data();
        let Ok(words) = morphology.result else {
            continue;
        };
        let syntax_options =
            jbotci_syntax::ParseOptions::default().with_dialect_definition(&dialect);
        let strict = match jbotci_syntax::parse_syntax_tree_with_source_and_options(
            &words,
            &fixture.test_case.lojban,
            &syntax_options,
        ) {
            Ok(_) => continue,
            Err(error) => error,
        };
        let capped_options = syntax_options.clone().with_max_recovery_errors(1);
        let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            &fixture.test_case.lojban,
            &capped_options,
        )
        .expect("an uninterrupted recovered parse returns a tree");
        assert_eq!(
            recovered.errors.first(),
            Some(&strict),
            "first recovered syntax error differs for fixture {}",
            fixture.test_case.id,
        );
        let indexed_source = IndexedSource::borrowed(&fixture.test_case.lojban);
        let mut old_diagnostics = morphology
            .warnings
            .iter()
            .map(|warning| {
                warning
                    .to_indexed_diagnostic(source_id.clone(), &indexed_source)
                    .expect("morphology warning offsets belong to the fixture source")
            })
            .collect::<Vec<_>>();
        old_diagnostics.push(strict.to_indexed_diagnostic(source_id.clone(), &indexed_source));
        let mut new_diagnostics = morphology
            .warnings
            .iter()
            .map(|warning| {
                warning
                    .to_indexed_diagnostic(source_id.clone(), &indexed_source)
                    .expect("morphology warning offsets belong to the fixture source")
            })
            .collect::<Vec<_>>();
        new_diagnostics.extend(
            recovered
                .errors
                .iter()
                .map(|error| error.to_indexed_diagnostic(source_id.clone(), &indexed_source)),
        );
        new_diagnostics.extend(
            recovered
                .warnings
                .iter()
                .map(|warning| warning.to_indexed_diagnostic(source_id.clone(), &indexed_source)),
        );
        assert_eq!(
            render_fixture_diagnostics(&fixture.test_case.lojban, &new_diagnostics),
            render_fixture_diagnostics(&fixture.test_case.lojban, &old_diagnostics),
            "--max-errors 1 syntax stderr changed for fixture {}",
            fixture.test_case.id,
        );
        checked += 1;
    }
    Ok(checked)
}

#[cfg(not(debug_assertions))]
#[test]
#[requires(true)]
#[ensures(true)]
fn recovered_syntax_first_error_matches_strict_with_default_recovery_cap() {
    for source in [
        "mi ku i do",
        "mi ku ni'o do",
        "mi cu ku",
        "le ku do",
        "mi viska lo",
        "lu mi ku i do li'u i mi klama",
        "mi ku i mi ku i mi klama",
    ] {
        assert_default_cap_recovered_syntax_first_error_matches_strict(source);
    }
}

#[cfg(not(debug_assertions))]
#[requires(!source.is_empty())]
#[ensures(true)]
fn assert_default_cap_recovered_syntax_first_error_matches_strict(source: &str) {
    let words = jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id(
        source,
        &jbotci_morphology::MorphologyOptions::default(),
        Some(SourceId("<fixture>".to_owned())),
    )
    .expect("default-cap first-error source has valid morphology");
    let options = jbotci_syntax::ParseOptions::default();
    let strict = jbotci_syntax::parse_syntax_tree_with_source_and_options(&words, source, &options)
        .expect_err("default-cap first-error source should fail strict syntax");
    let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
        &words, source, &options,
    )
    .expect("an uninterrupted recovered parse returns a tree");
    assert_eq!(
        recovered.errors.first(),
        Some(&strict),
        "first recovered syntax error differs for source {source:?}",
    );
}

#[cfg(not(debug_assertions))]
#[test]
#[requires(true)]
#[ensures(true)]
fn recovered_syntax_recovery_fixtures_match() -> Result<(), FixtureError> {
    let fixture_root =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/adhoc/recovery/syntax");
    let fixtures = load_fixture_tree(&fixture_root).expect("syntax recovery fixtures");
    assert!(!fixtures.is_empty());
    let mut checked = 0usize;
    for fixture in fixtures {
        let Some(expectation) = fixture
            .test_case
            .expectations
            .syntax
            .as_ref()
            .and_then(|syntax| syntax.recovered.as_ref())
        else {
            continue;
        };
        assert_recovered_syntax_expectation(&fixture.test_case, expectation)?;
        checked += 1;
    }
    assert!(checked > 0, "expected recovered syntax expectations");
    Ok(())
}

#[test]
#[requires(true)]
#[ensures(true)]
fn camxes_compatible_morphology_fixtures_match() -> Result<(), FixtureError> {
    let fixture_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/adhoc/morphology/camxes-compatible");
    let fixtures = load_fixture_tree(&fixture_root).expect("camxes-compatible morphology fixtures");
    assert!(!fixtures.is_empty());
    for fixture in fixtures {
        let Some(expectation) = fixture.test_case.expectations.morphology.as_ref() else {
            continue;
        };
        assert_morphology_expectation(&fixture.test_case, expectation)?;
    }
    Ok(())
}

#[test]
#[requires(true)]
#[ensures(true)]
fn jvozba_fixtures_validate_output_and_parse_back() {
    let fixture_root =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/adhoc/jvozba");
    let fixtures = load_fixture_tree(&fixture_root).expect("jvozba fixtures");
    assert!(!fixtures.is_empty());
    for fixture in fixtures {
        let Some(expectation) = fixture.test_case.expectations.jvozba.as_ref() else {
            continue;
        };
        assert_jvozba_expectation(&fixture.test_case.id, expectation);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn import_writes_toml_fixture() {
    let temp_root = temp_root("jbotci-fixtures-import-test");
    fs::create_dir_all(&temp_root).expect("temp root");
    let input = temp_root.join("export.json");
    let output = temp_root.join("fixtures");
    let export = FixtureExport {
        schema_version: 1,
        cases: vec![TestCase {
            id: "adhoc.import".into(),
            lojban: "coi".into(),
            lojban_filename: None,
            dialect: Some("(case-insensitive)".into()),
            translation_en: None,
            gloss_en: None,
            tags: vec!["generated".into()],
            provenance: vec![new!(Provenance::Adhoc {
                description: Some("test".into()),
            })],
            expectations: Expectations::default(),
        }],
    };
    fs::write(&input, serde_json::to_string(&export).expect("json")).expect("write export");
    let summary = import_export_file(&input, &output).expect("import");
    assert_eq!(summary.written, 1);
    let fixtures = load_fixture_tree(&output).expect("fixtures");
    assert_eq!(fixtures.len(), 1);
    assert_eq!(
        fixtures[0].test_case.dialect.as_deref(),
        Some("(case-insensitive)")
    );
    let _ = fs::remove_dir_all(temp_root);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn fixture_check_rejects_invalid_dialect_formula() {
    let temp_root = temp_root("jbotci-fixtures-invalid-dialect-test");
    let fixture_root = temp_root.join("fixtures");
    fs::create_dir_all(fixture_root.join("adhoc")).expect("temp fixture root");
    fs::write(
        fixture_root.join("adhoc").join("bad.toml"),
        "id = \"adhoc.bad\"\nlojban = \"coi\"\ndialect = \"(no-cgv)\"\n",
    )
    .expect("write invalid fixture");
    let error = validate_fixture_tree(&fixture_root).expect_err("invalid dialect");
    assert!(error.to_string().contains("invalid dialect formula"));
    assert!(error.to_string().contains("no-cgv"));
    let _ = fs::remove_dir_all(temp_root);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn fixture_check_rejects_invalid_xfail_metadata() {
    let temp_root = temp_root("jbotci-fixtures-invalid-xfail-test");
    let fixture_root = temp_root.join("fixtures");
    fs::create_dir_all(fixture_root.join("adhoc")).expect("temp fixture root");
    fs::write(
        fixture_root.join("adhoc").join("bad.toml"),
        "id = \"adhoc.bad\"\nlojban = \"coi\"\n\n[expectations.syntax]\nstatus = \"success\"\nxfail = { source = \"\", reason = \"\", accepted-status = \"success\" }\n",
    )
    .expect("write invalid fixture");
    let error = validate_fixture_tree(&fixture_root).expect_err("invalid xfail");
    assert!(error.to_string().contains("invalid syntax xfail metadata"));
    let _ = fs::remove_dir_all(temp_root);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn writer_keeps_tree_and_output_values() {
    let temp_root = temp_root("jbotci-fixtures-writer-test");
    fs::create_dir_all(&temp_root).expect("temp root");
    let fixture_path = temp_root.join("fixture.toml");
    let test_case = TestCase {
        id: "adhoc.syntax".into(),
        lojban: "coi".into(),
        lojban_filename: None,
        dialect: Some("(case-insensitive)".into()),
        translation_en: None,
        gloss_en: None,
        tags: vec![],
        provenance: vec![],
        expectations: Expectations {
            output: Some(OutputExpectations {
                vlasei: Some(VlaseiOutputExpectation {
                    json: Some(TextExpectation {
                        text: "[{\"PlainWord\":{\"Cmavo\":{\"phonemes\":\"coĭ\",\"span\":[0,3]}}}]"
                            .into(),
                        sha256: None,
                    }),
                    ..VlaseiOutputExpectation::default()
                }),
                gentufa: Some(GentufaOutputExpectation {
                    brackets: Some(TextExpectation {
                        text: "[coi]".into(),
                        sha256: None,
                    }),
                    tree: Some(TextExpectation {
                        text: "\"coi\"".into(),
                        sha256: None,
                    }),
                    json: Some(TextExpectation {
                        text: "{}".into(),
                        sha256: None,
                    }),
                    show_elided: None,
                }),
            }),
            morphology: Some(MorphologyExpectation {
                status: ExpectationStatus::Success,
                raw: Some(TextExpectation {
                    text: "[WordLike(PlainWord(Word(Cmavo { phonemes: Phonemes(PhonemesData { text: \"coĭ\" }), span: SourceSpan(SourceSpanData { source_id: None, byte_start: 0, byte_end: 3, char_start: 0, char_end: 3, start: None, end: None }) })))]".into(),
                    sha256: None,
                }),
                diagnostics: Some(vec![]),
                recovered: None,
            }),
            jvozba: None,
            syntax: Some(SyntaxExpectation {
                status: ExpectationStatus::Success,
                raw: Some(TextExpectation {
                    text: "TextSyntax { leading_nai: [], leading_cmevla: [], leading_indicators: [], leading_free_modifiers: [], leading_connective: None, paragraphs: [] }".into(),
                    sha256: None,
                }),
                diagnostics: Some(vec![]),
                recovered: Some(new!(RecoveredExpectation {
                    status: ExpectationStatus::Success,
                    max_errors: None,
                    raw: None,
                    diagnostics: vec![],
                    tree: None,
                })),
                xfail: Some(XfailExpectation {
                    source: "test".into(),
                    reason: "intentional writer coverage".into(),
                    accepted_status: ExpectationStatus::Failure,
                }),
            }),
            semantics: Some(SemanticsExpectations {
                refs: Some(ReferenceExpectation {
                    status: ExpectationStatus::Success,
                    raw: Some(TextExpectation {
                        text: "{\"frames\":[],\"assignments\":[],\"relation-places\":[],\"references\":[]}".into(),
                        sha256: None,
                    }),
                    error: None,
                }),
            }),
        },
    };
    write_fixture_file(&fixture_path, &test_case).expect("write fixture");
    let text = fs::read_to_string(&fixture_path).expect("read fixture");
    assert!(
        text.starts_with(
            "id = \"adhoc.syntax\"\nlojban = \"coi\"\ndialect = \"(case-insensitive)\""
        )
    );
    assert!(text.contains("[expectations.output.vlasei]\njson = "));
    assert!(text.contains("[expectations.output.gentufa]\nbrackets = \"[coi]\""));
    assert!(text.contains("tree = '\"coi\"'"));
    assert!(text.contains("[expectations.morphology]\nstatus = \"success\"\nraw = "));
    assert!(!text.contains("words = ["));
    assert!(!text.contains("options = "));
    assert!(text.contains("[expectations.syntax]\nstatus = \"success\"\nraw = "));
    assert!(text.contains("[expectations.syntax.recovered]\nstatus = \"success\""));
    assert!(text.contains("[expectations.semantics.refs]\nstatus = \"success\"\nraw = "));
    assert!(!text.contains("parse-tree"));
    assert!(
        text.contains(
            "xfail = { source = \"test\", reason = \"intentional writer coverage\", accepted-status = \"failure\" }"
        )
    );
    assert!(!text.contains("[expectations.morphology.words"));
    assert!(!text.contains("[expectations.syntax.parse-tree"));
    assert_eq!(
        load_fixture_file(&fixture_path).expect("load fixture"),
        test_case
    );
    let _ = fs::remove_dir_all(temp_root);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn writer_round_trips_orthography_brackets_and_show_elided_profile() {
    let temp_root = temp_root("jbotci-fixtures-orthography-writer-test");
    fs::create_dir_all(&temp_root).expect("temp root");
    let fixture_path = temp_root.join("fixture.toml");
    let test_case = TestCase {
        id: "adhoc.orthography-output".into(),
        lojban: "mi klama".into(),
        lojban_filename: None,
        dialect: None,
        translation_en: None,
        gloss_en: None,
        tags: vec![],
        provenance: vec![],
        expectations: Expectations {
            output: Some(OutputExpectations {
                vlasei: Some(VlaseiOutputExpectation {
                    brackets: Some(BracketExpectations::Orthographies(
                        OrthographyBracketExpectations {
                            latin: Some(TextExpectation {
                                text: "(mi kláma)".into(),
                                sha256: None,
                            }),
                            cyrillic: Some(TextExpectation {
                                text: "(ми кла́ма)".into(),
                                sha256: None,
                            }),
                            zbalermorna: Some(TextExpectation {
                                text: "zbal".into(),
                                sha256: None,
                            }),
                        },
                    )),
                    ..VlaseiOutputExpectation::default()
                }),
                gentufa: Some(GentufaOutputExpectation {
                    show_elided: Some(CommandOutputExpectation {
                        brackets: Some(TextExpectation {
                            text: "(mi kláma vau)".into(),
                            sha256: None,
                        }),
                        tree: Some(TextExpectation {
                            text: "tree".into(),
                            sha256: None,
                        }),
                        json: Some(TextExpectation {
                            text: "{}".into(),
                            sha256: None,
                        }),
                    }),
                    ..GentufaOutputExpectation::default()
                }),
                ..OutputExpectations::default()
            }),
            ..Expectations::default()
        },
    };
    write_fixture_file(&fixture_path, &test_case).expect("write fixture");
    let text = fs::read_to_string(&fixture_path).expect("read fixture");
    assert!(text.contains("[expectations.output.vlasei.brackets]\nlatin = "));
    assert!(text.contains("cyrillic = "));
    assert!(text.contains("zbalermorna = "));
    assert!(text.contains("[expectations.output.gentufa.show-elided]\nbrackets = "));
    assert_eq!(
        load_fixture_file(&fixture_path).expect("load fixture"),
        test_case
    );
    let _ = fs::remove_dir_all(temp_root);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn writer_round_trips_jvozba_expectation() {
    let temp_root = temp_root("jbotci-fixtures-jvozba-writer-test");
    fs::create_dir_all(&temp_root).expect("temp root");
    let fixture_path = temp_root.join("fixture.toml");
    let test_case = TestCase {
        id: "adhoc.jvozba.writer".into(),
        lojban: "fulta ismu".into(),
        lojban_filename: None,
        dialect: None,
        translation_en: None,
        gloss_en: None,
        tags: vec!["jvozba".into()],
        provenance: vec![],
        expectations: Expectations {
            jvozba: Some(JvozbaExpectation {
                status: ExpectationStatus::Success,
                mode: JvozbaFixtureMode::Lujvo,
                inputs: vec![
                    JvozbaFixtureInput::Word {
                        text: "fulta".into(),
                    },
                    JvozbaFixtureInput::Word {
                        text: "ismu".into(),
                    },
                ],
                output: Some(JvozbaOutputExpectation {
                    word: "fuly'ismu".into(),
                    segments: vec![
                        JvozbaSegmentExpectation {
                            kind: JvozbaSegmentKindExpectation::Rafsi,
                            text: "ful".into(),
                        },
                        JvozbaSegmentExpectation {
                            kind: JvozbaSegmentKindExpectation::Hyphen,
                            text: "y'".into(),
                        },
                        JvozbaSegmentExpectation {
                            kind: JvozbaSegmentKindExpectation::Rafsi,
                            text: "ismu".into(),
                        },
                    ],
                }),
                error: None,
            }),
            ..Expectations::default()
        },
    };
    write_fixture_file(&fixture_path, &test_case).expect("write fixture");
    let text = fs::read_to_string(&fixture_path).expect("read fixture");
    assert!(text.contains("[expectations.jvozba]\nstatus = \"success\""));
    assert!(text.contains("mode = \"lujvo\""));
    assert!(text.contains("kind = \"fixed-rafsi\"") || text.contains("kind = \"word\""));
    assert_eq!(
        load_fixture_file(&fixture_path).expect("load fixture"),
        test_case
    );
    let _ = fs::remove_dir_all(temp_root);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn writer_round_trips_gentufa_expectations_and_rejects_retired_tersmu_facets() {
    let case = TestCase {
        id: "adhoc.tree".into(),
        lojban: "coi".into(),
        lojban_filename: None,
        dialect: None,
        translation_en: None,
        gloss_en: None,
        tags: vec![],
        provenance: vec![],
        expectations: Expectations {
            output: Some(OutputExpectations {
                gentufa: Some(GentufaOutputExpectation {
                    tree: Some(TextExpectation {
                        text: "\"coi\"".into(),
                        sha256: None,
                    }),
                    ..GentufaOutputExpectation::default()
                }),
                ..OutputExpectations::default()
            }),
            ..Expectations::default()
        },
    };
    let facets = case.available_facets();
    assert!(facets.contains(&Facet::GentufaTree));
    assert!(!facets.contains(&Facet::GentufaBrackets));
    assert_eq!(
        "gentufa-tree".parse::<Facet>().expect("tree facet"),
        Facet::GentufaTree
    );
    // The tersmu renderers were retired with no alias (#869 for `tersmu-json`,
    // and the tree/tree+proj/claims/combined renderers before it), so none of
    // their fixture facet strings may parse.
    assert!("tersmu-json".parse::<Facet>().is_err());
    assert!("tersmu-tree".parse::<Facet>().is_err());
    assert!("tersmu-tree+proj".parse::<Facet>().is_err());
    assert!("tersmu-claims".parse::<Facet>().is_err());
    assert!("tersmu-combined".parse::<Facet>().is_err());

    let temp_root = temp_root("jbotci-fixtures-gentufa-writer-test");
    fs::create_dir_all(&temp_root).expect("temp root");
    let fixture_path = temp_root.join("fixture.toml");
    write_fixture_file(&fixture_path, &case).expect("write fixture");
    let text = fs::read_to_string(&fixture_path).expect("read fixture");
    assert!(!text.contains("tersmu"));
    assert_eq!(
        load_fixture_file(&fixture_path).expect("load fixture"),
        case
    );
    let _ = fs::remove_dir_all(temp_root);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn legacy_vlasei_brackets_load_as_latin_facet() {
    let source = r#"
id = "adhoc.legacy-brackets"
lojban = "mi klama"

[expectations.output.vlasei]
brackets = "(mi kláma)"
"#;
    let case: TestCase = toml::from_str(source).expect("legacy fixture");
    let facets = case.available_facets();
    assert!(facets.contains(&Facet::VlaseiBrackets));
    assert!(!facets.contains(&Facet::VlaseiBracketsCyrillic));
    let brackets = case
        .expectations
        .output
        .as_ref()
        .and_then(|output| output.vlasei.as_ref())
        .and_then(|vlasei| vlasei.brackets.as_ref())
        .expect("brackets expectation");
    assert_eq!(
        brackets
            .expectation_for_orthography(jbotci_orthography::LojbanOrthography::Latin)
            .map(|expectation| expectation.text.as_str()),
        Some("(mi kláma)")
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn available_facets_include_orthography_bracket_expectations() {
    let case = TestCase {
        id: "adhoc.orthography-brackets".into(),
        lojban: "mi klama".into(),
        lojban_filename: None,
        dialect: None,
        translation_en: None,
        gloss_en: None,
        tags: vec![],
        provenance: vec![],
        expectations: Expectations {
            output: Some(OutputExpectations {
                vlasei: Some(VlaseiOutputExpectation {
                    brackets: Some(BracketExpectations::Orthographies(
                        OrthographyBracketExpectations {
                            latin: Some(TextExpectation {
                                text: "(mi kláma)".into(),
                                sha256: None,
                            }),
                            cyrillic: Some(TextExpectation {
                                text: "(ми кла́ма)".into(),
                                sha256: None,
                            }),
                            zbalermorna: Some(TextExpectation {
                                text: "zbal".into(),
                                sha256: None,
                            }),
                        },
                    )),
                    ..VlaseiOutputExpectation::default()
                }),
                ..OutputExpectations::default()
            }),
            ..Expectations::default()
        },
    };
    let facets = case.available_facets();
    assert!(facets.contains(&Facet::VlaseiBrackets));
    assert!(facets.contains(&Facet::VlaseiBracketsCyrillic));
    assert!(facets.contains(&Facet::VlaseiBracketsZbalermorna));
    assert_eq!(
        "vlasei-brackets-cyrillic"
            .parse::<Facet>()
            .expect("cyrillic facet"),
        Facet::VlaseiBracketsCyrillic
    );
    assert_eq!(
        Facet::VlaseiBracketsZbalermorna.to_string(),
        "vlasei-brackets-zbalermorna"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn available_facets_include_gentufa_show_elided_expectations() {
    let case = TestCase {
        id: "adhoc.show-elided".into(),
        lojban: "mi klama".into(),
        lojban_filename: None,
        dialect: None,
        translation_en: None,
        gloss_en: None,
        tags: vec![],
        provenance: vec![],
        expectations: Expectations {
            output: Some(OutputExpectations {
                gentufa: Some(GentufaOutputExpectation {
                    show_elided: Some(CommandOutputExpectation {
                        brackets: Some(TextExpectation {
                            text: "()".into(),
                            sha256: None,
                        }),
                        tree: Some(TextExpectation {
                            text: "tree".into(),
                            sha256: None,
                        }),
                        json: Some(TextExpectation {
                            text: "{}".into(),
                            sha256: None,
                        }),
                    }),
                    ..GentufaOutputExpectation::default()
                }),
                ..OutputExpectations::default()
            }),
            ..Expectations::default()
        },
    };
    let facets = case.available_facets();
    assert!(facets.contains(&Facet::GentufaBracketsShowElided));
    assert!(facets.contains(&Facet::GentufaTreeShowElided));
    assert!(facets.contains(&Facet::GentufaJsonShowElided));
    assert_eq!(
        "gentufa-json-show-elided"
            .parse::<Facet>()
            .expect("show-elided facet"),
        Facet::GentufaJsonShowElided
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn available_facets_include_semantics_refs_expectations() {
    let case = TestCase {
        id: "adhoc.refs".into(),
        lojban: "mi klama do".into(),
        lojban_filename: None,
        dialect: None,
        translation_en: None,
        gloss_en: None,
        tags: vec![],
        provenance: vec![],
        expectations: Expectations {
            semantics: Some(SemanticsExpectations {
                refs: Some(ReferenceExpectation {
                    status: ExpectationStatus::Success,
                    raw: Some(TextExpectation {
                        text: "{}".into(),
                        sha256: None,
                    }),
                    error: None,
                }),
            }),
            ..Expectations::default()
        },
    };
    let facets = case.available_facets();
    assert!(facets.contains(&Facet::SemanticsRefs));
    assert_eq!(
        "semantics-refs".parse::<Facet>().expect("refs facet"),
        Facet::SemanticsRefs
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn available_facets_include_jvozba_expectations() {
    let case = TestCase {
        id: "adhoc.jvozba".into(),
        lojban: "fulta ismu".into(),
        lojban_filename: None,
        dialect: None,
        translation_en: None,
        gloss_en: None,
        tags: vec![],
        provenance: vec![],
        expectations: Expectations {
            jvozba: Some(JvozbaExpectation {
                status: ExpectationStatus::Failure,
                mode: JvozbaFixtureMode::Lujvo,
                inputs: vec![
                    JvozbaFixtureInput::FixedRafsi {
                        text: "kerl".into(),
                    },
                    JvozbaFixtureInput::FixedRafsi { text: "u'u".into() },
                    JvozbaFixtureInput::Word {
                        text: "kerlo".into(),
                    },
                ],
                output: None,
                error: Some(TextExpectation {
                    text: "Input 2 (`u'u`) offers no nonfinal rafsi. Its form `u'u` has only a final role.".into(),
                    sha256: None,
                }),
            }),
            ..Expectations::default()
        },
    };
    let facets = case.available_facets();
    assert!(facets.contains(&Facet::Jvozba));
    assert_eq!(
        "jvozba".parse::<Facet>().expect("jvozba facet"),
        Facet::Jvozba
    );
    assert_eq!(Facet::Jvozba.to_string(), "jvozba");
}

#[test]
#[should_panic]
#[requires(true)]
#[ensures(true)]
fn write_fixture_rejects_invalid_metadata_by_contract() {
    let test_case = TestCase {
        id: String::new(),
        lojban: "coi".into(),
        lojban_filename: None,
        dialect: None,
        translation_en: None,
        gloss_en: None,
        tags: vec![],
        provenance: vec![],
        expectations: Expectations::default(),
    };
    let fixture_path = temp_root("jbotci-invalid-fixture-contract").join("invalid.toml");
    let _ = write_fixture_file(fixture_path, &test_case);
}

/// A chapter number for tests. `Provenance::Cll` mirrors the core model's
/// `NonZeroU16`, so chapter 0 cannot be written down at all.
#[requires(number > 0)]
#[ensures(ret.get() == number)]
fn nonzero_chapter(number: u16) -> NonZeroU16 {
    NonZeroU16::new(number).expect("test chapter numbers are non-zero")
}

/// The division fields a malformed CLL provenance block can carry, paired with
/// the reason the `Provenance::Cll` invariant rejects it.
const MALFORMED_CLL_PROVENANCE_BLOCKS: &[(&str, &str)] = &[
    (
        "chapter = 18\nappendix = \"volume-chrestomathy\"\nsection-number = \"18.3\"\n",
        "names both a chapter and an appendix",
    ),
    ("", "names neither a chapter nor an appendix"),
    (
        "chapter = 18\n",
        "a numbered chapter without its section number",
    ),
    (
        "appendix = \"volume-chrestomathy\"\nsection-number = \"23.1\"\n",
        "an appendix carrying a section number",
    ),
    (
        "chapter = 0\nsection-number = \"0.1\"\n",
        "chapter 0, which NonZeroU16 rules out",
    ),
    ("appendix = \"\"\n", "an empty appendix id"),
    (
        "chapter = 18\nsection-number = \"\"\n",
        "an empty section number",
    ),
];

#[test]
#[requires(true)]
#[ensures(true)]
fn malformed_cll_provenance_is_rejected_by_the_public_toml_loader() {
    let root = temp_root("jbotci-malformed-cll-provenance-toml");
    fs::create_dir_all(&root).expect("create temp fixture root");

    // The well-formed shapes both load.
    for (block, shape) in [
        (
            "chapter = 18\nsection-number = \"18.3\"\n",
            "numbered chapter",
        ),
        ("appendix = \"volume-chrestomathy\"\n", "appendix"),
    ] {
        let path = root.join("valid.toml");
        fs::write(
            &path,
            format!(
                "id = \"cll.example\"\nlojban = \"coi\"\n\n[[provenance]]\nkind = \"cll\"\n{block}section-id = \"section-example\"\n"
            ),
        )
        .expect("write fixture");
        load_fixture_file(&path)
            .unwrap_or_else(|error| panic!("{shape} provenance should load: {error}"));
    }

    for (block, reason) in MALFORMED_CLL_PROVENANCE_BLOCKS {
        let path = root.join("invalid.toml");
        fs::write(
            &path,
            format!(
                "id = \"cll.example\"\nlojban = \"coi\"\n\n[[provenance]]\nkind = \"cll\"\n{block}section-id = \"section-example\"\n"
            ),
        )
        .expect("write fixture");

        // Every public load path rejects it, not just the separately callable
        // tree validator: the invariant runs inside `Provenance`'s deserializer.
        assert!(
            matches!(
                load_fixture_file(&path),
                Err(FixtureError::ParseToml { .. })
            ),
            "load_fixture_file should reject {reason}"
        );
        assert!(
            matches!(
                load_fixture_path(&path),
                Err(FixtureError::ParseToml { .. })
            ),
            "load_fixture_path should reject {reason}"
        );
        assert!(
            matches!(
                load_fixture_tree(&root),
                Err(FixtureError::ParseToml { .. })
            ),
            "load_fixture_tree should reject {reason}"
        );
        assert!(
            matches!(
                validate_fixture_tree(&root),
                Err(FixtureError::ParseToml { .. })
            ),
            "validate_fixture_tree should reject {reason}"
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn malformed_cll_provenance_is_rejected_by_the_public_json_import() {
    let root = temp_root("jbotci-malformed-cll-provenance-json");
    fs::create_dir_all(&root).expect("create temp import root");
    let input = root.join("export.json");
    let output = root.join("fixtures");

    for (chapter, appendix, section_number, reason) in [
        (
            Some(18u16),
            Some("volume-chrestomathy"),
            Some("18.3"),
            "names both a chapter and an appendix",
        ),
        (None, None, None, "names neither a chapter nor an appendix"),
        (
            Some(18),
            None,
            None,
            "a numbered chapter without its section number",
        ),
        (
            None,
            Some("volume-chrestomathy"),
            Some("23.1"),
            "an appendix carrying a section number",
        ),
        (
            Some(0),
            None,
            Some("0.1"),
            "chapter 0, which NonZeroU16 rules out",
        ),
        (None, Some(""), None, "an empty appendix id"),
    ] {
        let mut provenance = serde_json::Map::new();
        provenance.insert("kind".into(), serde_json::json!("cll"));
        if let Some(chapter) = chapter {
            provenance.insert("chapter".into(), serde_json::json!(chapter));
        }
        if let Some(appendix) = appendix {
            provenance.insert("appendix".into(), serde_json::json!(appendix));
        }
        if let Some(section_number) = section_number {
            provenance.insert("section-number".into(), serde_json::json!(section_number));
        }
        provenance.insert("section-id".into(), serde_json::json!("section-example"));
        let export = serde_json::json!({
            "cases": [{
                "id": "cll.example",
                "lojban": "coi",
                "provenance": [serde_json::Value::Object(provenance)],
            }],
        });
        fs::write(&input, serde_json::to_string(&export).expect("json")).expect("write export");

        assert!(
            matches!(
                import_export_file(&input, &output),
                Err(FixtureError::ParseJson { .. })
            ),
            "import_export_file should reject {reason}"
        );
    }
}

#[requires(!test_case.id.is_empty())]
#[ensures(true)]
fn assert_morphology_expectation(
    test_case: &TestCase,
    expectation: &MorphologyExpectation,
) -> Result<(), FixtureError> {
    let dialect = test_case
        .dialect_definition()
        .unwrap_or_else(|error| panic!("{} dialect error: {error}", test_case.id));
    let options = fixture_morphology_options(&test_case.id, &dialect)?;
    let attempt =
        jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id_attempt(
            &test_case.lojban,
            &options,
            Some(SourceId("<fixture>".to_owned())),
        );
    let data = attempt.into_data();
    let indexed_source = IndexedSource::borrowed(&test_case.lojban);
    let mut diagnostics = data
        .warnings
        .iter()
        .map(|warning| {
            DiagnosticExpectation::from_diagnostic(
                &test_case.lojban,
                &warning
                    .to_indexed_diagnostic(Some(SourceId("<fixture>".to_owned())), &indexed_source)
                    .expect("morphology warning offsets belong to the fixture source"),
            )
        })
        .collect::<Vec<_>>();
    match (expectation.status, data.result) {
        (ExpectationStatus::Success, Ok(words)) => {
            if let Some(raw) = &expectation.raw {
                assert_eq!(format!("{words:?}"), raw.text, "{}", test_case.id);
            }
        }
        (ExpectationStatus::Failure, Err(error)) => {
            diagnostics.push(DiagnosticExpectation::from_diagnostic(
                &test_case.lojban,
                &error
                    .to_indexed_diagnostic(Some(SourceId("<fixture>".to_owned())), &indexed_source)
                    .expect("morphology error offsets belong to the fixture source"),
            ));
        }
        (ExpectationStatus::Success, Err(error)) => {
            panic!("{} should parse, got {error}", test_case.id);
        }
        (ExpectationStatus::Failure, Ok(words)) => {
            panic!("{} should fail, got {words:?}", test_case.id);
        }
        (ExpectationStatus::Pending | ExpectationStatus::NotApplicable, _) => {
            panic!("{} has unsupported morphology status", test_case.id);
        }
    }
    if let Some(expected_diagnostics) = &expectation.diagnostics {
        assert_eq!(&diagnostics, expected_diagnostics, "{}", test_case.id);
    }
    if let Some(recovered) = &expectation.recovered {
        assert_recovered_morphology_expectation(test_case, recovered)?;
    }
    Ok(())
}

#[requires(!test_case.id.is_empty())]
#[ensures(true)]
fn assert_recovered_morphology_expectation(
    test_case: &TestCase,
    expectation: &RecoveredExpectation,
) -> Result<(), FixtureError> {
    let dialect = test_case
        .dialect_definition()
        .unwrap_or_else(|error| panic!("{} dialect error: {error}", test_case.id));
    let options = fixture_morphology_options(&test_case.id, &dialect)?;
    let attempt =
        jbotci_morphology::segment_words_with_modifiers_recovered_with_options_and_source_id(
            &test_case.lojban,
            &options,
            Some(SourceId("<fixture>".to_owned())),
        );
    let actual_status = if attempt.errors.is_empty() {
        ExpectationStatus::Success
    } else {
        ExpectationStatus::Failure
    };
    assert_eq!(actual_status, expectation.status, "{}", test_case.id);
    let diagnostics = recovered_morphology_diagnostics(test_case, &attempt);
    assert_eq!(diagnostics, expectation.diagnostics, "{}", test_case.id);
    if let Some(expected_raw) = &expectation.raw {
        assert!(
            text_expectation_matches(expected_raw, &format!("{:?}", attempt.words)),
            "{}: recovered morphology raw differs",
            test_case.id
        );
    }
    Ok(())
}

/// Whether an actual rendering satisfies a text expectation, digest form included.
///
/// The recovered trees these witnesses pin run to tens of kilobytes, so they are spelled as a
/// `sha256` digest rather than inline; a digest pins the WHOLE tree, which is what makes a
/// recovered witness able to prove which rule won an extent.
#[requires(true)]
#[ensures(true)]
fn text_expectation_matches(expectation: &TextExpectation, actual: &str) -> bool {
    if expectation.sha256.is_none() {
        return actual == expectation.text;
    }
    (expectation.text.is_empty() || actual == expectation.text)
        && expectation.sha256.as_deref().is_none_or(|expected| {
            use sha2::Digest;
            base16ct::lower::encode_string(&sha2::Sha256::digest(actual.as_bytes())) == expected
        })
}

#[cfg(not(debug_assertions))]
#[requires(true)]
#[ensures(true)]
fn recovered_syntax_tree_expectation(
    recovered: &jbotci_syntax::RecoveredSyntaxParse,
) -> RecoveredTreeExpectation {
    let mut visitor = RecoveredSyntaxTreeExpectationVisitor::default();
    jbotci_syntax::generated_model::recovered::TreeNode::visit_in_order(
        recovered.parse_tree.as_ref(),
        &mut visitor,
    );
    new!(RecoveredTreeExpectation {
        valid_tokens: visitor.valid_tokens,
        recovery_items: visitor.recovery_items,
    })
}

#[cfg(not(debug_assertions))]
#[derive(Default)]
#[invariant(true)]
struct RecoveredSyntaxTreeExpectationVisitor {
    valid_tokens: Vec<String>,
    recovery_items: Vec<RecoveredTreeRecoveryItemExpectation>,
    recovery_projection: jbotci_tree::RecoveryProjection,
}

#[cfg(not(debug_assertions))]
impl<'tree> jbotci_tree::TreeVisitor<'tree> for RecoveredSyntaxTreeExpectationVisitor {
    type Node = jbotci_syntax::generated_model::recovered::NodeRef<'tree>;
    type Atom = jbotci_syntax::generated_model::recovered::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let jbotci_syntax::generated_model::recovered::AtomRef::Token(token) = atom;
        self.recovery_projection.separate();
        let token = token.core_word().to_string();
        let token = token
            .split_once(':')
            .map_or(token.as_str(), |(_kind, text)| text)
            .to_owned();
        self.valid_tokens.push(token);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error(
        &mut self,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        if !self.recovery_projection.include(item) {
            return;
        }
        let mut byte_spans = Vec::new();
        item.visit_source_spans(&mut |span| {
            byte_spans.push([span.byte_start, span.byte_end]);
        });
        self.recovery_items
            .push(new!(RecoveredTreeRecoveryItemExpectation {
                kind: recovered_tree_item_kind(item.recovery_item_kind()),
                error_index: item.recovery_error_index(),
                byte_spans,
            }));
    }
}

#[cfg(not(debug_assertions))]
#[requires(true)]
#[ensures(true)]
fn recovered_tree_item_kind(
    kind: jbotci_tree::RecoveryItemKind,
) -> RecoveredTreeRecoveryItemKindExpectation {
    match kind {
        jbotci_tree::RecoveryItemKind::Invalid => RecoveredTreeRecoveryItemKindExpectation::Invalid,
        jbotci_tree::RecoveryItemKind::Missing => RecoveredTreeRecoveryItemKindExpectation::Missing,
    }
}

#[requires(!test_case.id.is_empty())]
#[ensures(true)]
fn recovered_morphology_diagnostics(
    test_case: &TestCase,
    recovered: &jbotci_morphology::RecoveredMorphologySegmentation,
) -> Vec<DiagnosticExpectation> {
    let indexed_source = IndexedSource::borrowed(&test_case.lojban);
    let mut diagnostics = recovered
        .warnings
        .iter()
        .map(|warning| {
            DiagnosticExpectation::from_diagnostic(
                &test_case.lojban,
                &warning
                    .to_indexed_diagnostic(Some(SourceId("<fixture>".to_owned())), &indexed_source)
                    .expect("morphology warning offsets belong to the fixture source"),
            )
        })
        .chain(recovered.errors.iter().map(|error| {
            DiagnosticExpectation::from_diagnostic(
                &test_case.lojban,
                &error
                    .to_indexed_diagnostic(Some(SourceId("<fixture>".to_owned())), &indexed_source)
                    .expect("morphology error offsets belong to the fixture source"),
            )
        }))
        .collect::<Vec<_>>();
    diagnostics.sort_by_key(|diagnostic| {
        (
            diagnostic.byte_span[0],
            diagnostic.byte_span[1],
            diagnostic.code.clone(),
        )
    });
    diagnostics
}

#[cfg(not(debug_assertions))]
#[requires(!test_case.id.is_empty())]
#[ensures(true)]
fn assert_recovered_syntax_expectation(
    test_case: &TestCase,
    expectation: &RecoveredExpectation,
) -> Result<(), FixtureError> {
    let dialect = test_case
        .dialect_definition()
        .unwrap_or_else(|error| panic!("{} dialect error: {error}", test_case.id));
    let morphology_options = fixture_morphology_options(&test_case.id, &dialect)?;
    let mut syntax_options =
        jbotci_syntax::ParseOptions::default().with_dialect_definition(&dialect);
    if let Some(max_errors) = expectation.max_errors {
        syntax_options = syntax_options.with_max_recovery_errors(max_errors);
    }
    let attempt =
        jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id_attempt(
            &test_case.lojban,
            &morphology_options,
            Some(SourceId("<fixture>".to_owned())),
        )
        .into_data();
    let words = attempt
        .result
        .unwrap_or_else(|error| panic!("{} morphology should parse: {error}", test_case.id));
    let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
        &words,
        &test_case.lojban,
        &syntax_options,
    )
    .expect("an uninterrupted recovered parse returns a tree");
    let actual_status = if recovered.errors.is_empty() {
        ExpectationStatus::Success
    } else {
        ExpectationStatus::Failure
    };
    assert_eq!(actual_status, expectation.status, "{}", test_case.id);
    let mut diagnostics =
        morphology_warning_diagnostics_from_warnings(test_case, &attempt.warnings);
    diagnostics.extend(recovered_syntax_diagnostics(test_case, &recovered));
    diagnostics.sort_by_key(|diagnostic| {
        (
            diagnostic.byte_span[0],
            diagnostic.byte_span[1],
            diagnostic.code.clone(),
        )
    });
    assert_eq!(diagnostics, expectation.diagnostics, "{}", test_case.id);
    if let Some(expected_raw) = &expectation.raw {
        assert!(
            text_expectation_matches(
                expected_raw,
                &format!("{:?}", recovered.parse_tree.as_ref())
            ),
            "{}: recovered syntax raw tree differs",
            test_case.id
        );
    }
    if let Some(expected_tree) = &expectation.tree {
        assert_eq!(
            recovered_syntax_tree_expectation(&recovered),
            *expected_tree,
            "{}",
            test_case.id
        );
    }
    Ok(())
}

#[cfg(not(debug_assertions))]
#[requires(!test_case.id.is_empty())]
#[ensures(true)]
fn morphology_warning_diagnostics_from_warnings(
    test_case: &TestCase,
    warnings: &[jbotci_morphology::MorphologyWarning],
) -> Vec<DiagnosticExpectation> {
    let indexed_source = IndexedSource::borrowed(&test_case.lojban);
    warnings
        .iter()
        .map(|warning| {
            DiagnosticExpectation::from_diagnostic(
                &test_case.lojban,
                &warning
                    .to_indexed_diagnostic(Some(SourceId("<fixture>".to_owned())), &indexed_source)
                    .expect("morphology warning offsets belong to the fixture source"),
            )
        })
        .collect()
}

#[cfg(not(debug_assertions))]
#[requires(!test_case.id.is_empty())]
#[ensures(true)]
fn recovered_syntax_diagnostics(
    test_case: &TestCase,
    recovered: &jbotci_syntax::RecoveredSyntaxParse,
) -> Vec<DiagnosticExpectation> {
    let indexed_source = IndexedSource::borrowed(&test_case.lojban);
    recovered
        .warnings
        .iter()
        .map(|warning| {
            DiagnosticExpectation::from_diagnostic(
                &test_case.lojban,
                &warning
                    .to_indexed_diagnostic(Some(SourceId("<fixture>".to_owned())), &indexed_source),
            )
        })
        .chain(recovered.errors.iter().map(|error| {
            DiagnosticExpectation::from_diagnostic(
                &test_case.lojban,
                &error
                    .to_indexed_diagnostic(Some(SourceId("<fixture>".to_owned())), &indexed_source),
            )
        }))
        .collect()
}

#[requires(!id.is_empty())]
#[ensures(true)]
fn assert_jvozba_expectation(id: &str, expectation: &JvozbaExpectation) {
    let inputs = expectation
        .inputs
        .iter()
        .map(to_jvozba_input)
        .collect::<Vec<_>>();
    let result = jbotci_jvozba::build_best_jvozba_detailed(
        to_jvozba_mode(expectation.mode),
        jbotci_dictionary_data::english(),
        &inputs,
        &jbotci_interrupt::CancellationToken::never(),
    );
    match expectation.status {
        ExpectationStatus::Success => {
            let actual = result
                .unwrap_or_else(|error| panic!("jvozba fixture {id} should succeed, got {error}"));
            let expected = expectation
                .output
                .as_ref()
                .unwrap_or_else(|| panic!("jvozba fixture {id} missing output expectation"));
            assert_eq!(actual.word, expected.word, "{id}");
            assert_segments_match(id, &actual.segments, &expected.segments);
            assert_jvozba_output_parses_back(id, expectation.mode, expected);
        }
        ExpectationStatus::Failure => {
            let error = result.expect_err("jvozba fixture should fail").to_string();
            let expected = expectation
                .error
                .as_ref()
                .unwrap_or_else(|| panic!("jvozba fixture {id} missing error expectation"));
            assert_eq!(error, expected.text, "{id}");
        }
        ExpectationStatus::Pending | ExpectationStatus::NotApplicable => {
            panic!("jvozba fixture {id} has unsupported status");
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn to_jvozba_mode(mode: JvozbaFixtureMode) -> jbotci_jvozba::JvozbaMode {
    match mode {
        JvozbaFixtureMode::Lujvo => jbotci_jvozba::JvozbaMode::Lujvo,
        JvozbaFixtureMode::Cmevla => jbotci_jvozba::JvozbaMode::Cmevla,
    }
}

#[requires(true)]
#[ensures(true)]
fn to_jvozba_input(input: &JvozbaFixtureInput) -> jbotci_jvozba::JvozbaInput {
    match input {
        JvozbaFixtureInput::Word { text } => jbotci_jvozba::JvozbaInput::Word(text.clone()),
        JvozbaFixtureInput::FixedRafsi { text } => {
            jbotci_jvozba::JvozbaInput::FixedRafsi(text.clone())
        }
    }
}

#[requires(!id.is_empty())]
#[ensures(true)]
fn assert_segments_match(
    id: &str,
    actual: &[jbotci_jvozba::JvozbaSegment],
    expected: &[JvozbaSegmentExpectation],
) {
    assert_eq!(actual.len(), expected.len(), "{id}: segment count");
    for (actual, expected) in actual.iter().zip(expected) {
        assert_eq!(
            to_fixture_segment_kind(actual.kind),
            expected.kind,
            "{id}: segment kind for {}",
            expected.text
        );
        assert_eq!(actual.text, expected.text, "{id}: segment text");
    }
}

#[requires(true)]
#[ensures(true)]
fn to_fixture_segment_kind(kind: jbotci_jvozba::JvozbaSegmentKind) -> JvozbaSegmentKindExpectation {
    match kind {
        jbotci_jvozba::JvozbaSegmentKind::Rafsi => JvozbaSegmentKindExpectation::Rafsi,
        jbotci_jvozba::JvozbaSegmentKind::Hyphen => JvozbaSegmentKindExpectation::Hyphen,
    }
}

#[requires(!id.is_empty())]
#[ensures(true)]
fn assert_jvozba_output_parses_back(
    id: &str,
    mode: JvozbaFixtureMode,
    expected: &JvozbaOutputExpectation,
) {
    let words = jbotci_morphology::segment_words_with_modifiers(&expected.word)
        .unwrap_or_else(|error| panic!("jvozba fixture {id} output did not parse: {error}"));
    let [word_like] = words.as_slice() else {
        panic!("jvozba fixture {id} output did not parse as one word");
    };
    let word = word_like
        .bare_word()
        .unwrap_or_else(|| panic!("jvozba fixture {id} output was not a bare word"));
    match mode {
        JvozbaFixtureMode::Lujvo => {
            assert_eq!(word.kind(), jbotci_morphology::WordKind::Lujvo, "{id}");
            let parts = word
                .lujvo_parts()
                .unwrap_or_else(|| panic!("jvozba fixture {id} output lacks lujvo parts"));
            assert_eq!(parts.len(), expected.segments.len(), "{id}");
            for (part, segment) in parts.iter().zip(&expected.segments) {
                assert!(
                    jbotci_morphology::canonical_text_eq(part.phonemes().as_str(), &segment.text),
                    "{id}: parsed part `{}` did not match expected `{}`",
                    part.phonemes().as_str(),
                    segment.text
                );
            }
        }
        JvozbaFixtureMode::Cmevla => {
            assert_eq!(word.kind(), jbotci_morphology::WordKind::Cmevla, "{id}");
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn loaded_case(path: &str, test_case: TestCase) -> LoadedTestCase {
    LoadedTestCase {
        path: PathBuf::from(path),
        test_case,
    }
}

#[requires(true)]
#[ensures(true)]
fn temp_root(prefix: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "{}-{}",
        prefix,
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ))
}

#[cfg(any(feature = "expensive_contracts", not(debug_assertions)))]
#[requires(true)]
#[ensures(true)]
fn run_on_fixture_worker_stack<R: Send + 'static>(test: impl FnOnce() -> R + Send + 'static) -> R {
    let handle = std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(test)
        .expect("fixture worker stack test thread should spawn");
    match handle.join() {
        Ok(result) => result,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}
