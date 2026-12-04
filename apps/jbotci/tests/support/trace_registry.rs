use std::collections::{BTreeMap, BTreeSet};

use bityzba::{invariant, requires};
use jbotci_cli::test_harness::{Cli, CliColorPolicy, Parser, run_cli_with_stdin_and_width};
use jbotci_diagnostics::{
    TraceEntryPoint, TraceFilter, TraceFilterRegistration, TraceLevel, TraceOptions, TracePhase,
    TraceReport,
};
use jbotci_dialect::{DialectSettings, parse_dialect_selection_formula};
use jbotci_morphology::{
    MORPHOLOGY_TRACE_FILTERS, MorphologyOptions,
    segment_words_for_display_with_options_and_source_id_attempt,
    segment_words_with_modifiers_recovered_with_options_and_source_id_attempt,
    segment_words_with_modifiers_with_options_and_source_id,
    segment_words_with_modifiers_with_options_and_source_id_attempt,
};
use jbotci_syntax::{
    ParseOptions, SYNTAX_TRACE_FILTERS, SyntaxParseEntry,
    parse_syntax_entry_with_source_and_options_attempt,
};

// Short inputs from the morphology unit tests and the CAMXES fixture corpus.
const MORPHOLOGY_CORPUS: &[&str] = &[
    "mi klama",
    "jbogri",
    "spageti",
    ".djan.",
    "123",
    "aa",
    "zo si",
    "lo lo'u do cinki le'u mi sa lo'u do fenki le'u cu broda",
    "zoi gy foo gy",
    "lo zo'oi foo mi sa zo'oi bar cu broda",
    "ma'oi ba",
    "lo'ai mi sa'ai do le'ai",
    "mi fa'o",
    ".yyyyy. bu",
    "mi si do",
    "mi klama ni'o do tavla su do cusku",
    "lo broda bu mi sa by di cu broda",
    "mi zei klama",
];
const SYNTAX_CORPUS: &[&str] = &[
    "",
    "mi klama",
    ".djan.",
    "ganai la djan. nanmu ginai la djeimyz. ninmu",
    "lo'ai mi sa'ai do le'ai",
    "ma'oi ba",
    "lo'u do cinki le'u",
    "zoi gy foo gy",
    "zo si",
    "mi si do",
    "li mu",
    "li fu'a ciboi muboi vu'u du li fu'a reboi tu'o va'a",
    "li re su'i re du li vo",
    "li pa fe'i re bi'e pi'i .abu",
    "li pa bi'e je re lo'o",
    "mi klama fi'oi broda",
    "mi klama xoi mutce",
    "mi se fa broda",
    "mi be ko'a be'o broda",
    "lo mi je do mlatu cu blabi",
    "ko'a ce'e ba ko'e .e ca ko'i broda",
    "ki'esai doi redo zo'u xamgu fa lenu la jbovlaste ca pilnykaknykai",
    "mi ne'uzi rirxe",
    "na'eka'e jinga jo na kelci",
    "coi rodo .i. .a'a xu vo'e cu ti cikna",
    "xu do morji le jai ba'o pu morsi fai do",
    "i lu ua ju'o do ca'a co'e sei la mlatu cu cusku romu'ei le du'u do cadzu ze'a lo banzu li'u",
    "mi klama .i .e",
    "mi viska lo .i mi klama le",
    "lo mi cu",
    "mi klama .i fe'e to broda toi ta'e bo do cadzu",
    "li jo'i pa su'i re te'u lo'o",
    "lo gerku poi ke'a barda zi'e noi ke'a melbi cu klama",
    "fa ku me do me'u",
    "mi klama be do be'o",
    "mi klama fi'o klama fe'u do",
    "tei by foi cu klama",
    "mi broda ko'a goi bau do ge'u",
    "mi broda je pu ke do brode ke'e",
    "mi viska lo'oi do klama ku'au",
    "li pe'o su'i pa re ku'e lo'o",
    "lo broda poi ke'a barda ku'o cu klama",
    "mi broda no'oi mi brode ku'oi",
    "mi cusku lu do klama li'u",
    "mi tavla nu'i do ce'e ko'e nu'u",
    "tu'e mi klama tu'u",
    "li vei pa su'i re ve'o lo'o",
];

#[invariant(true)]
#[derive(Clone, Copy, Debug)]
struct TraceSample {
    source: &'static str,
    dialect: Option<&'static str>,
}

const SYNTAX_DIALECT_CORPUS: &[TraceSample] = &[TraceSample {
    source: "li lu'e pa vu'u re lu'u lo'o",
    dialect: Some("(+lahe-mex)"),
}];

#[requires(true)]
#[ensures(ret.source == source && ret.dialect.is_none())]
fn baseline_sample(source: &'static str) -> TraceSample {
    TraceSample {
        source,
        dialect: None,
    }
}

#[requires(true)]
#[ensures(true)]
fn trace(
    entry: TraceEntryPoint,
    sample: TraceSample,
    filter: Option<&str>,
    level: TraceLevel,
) -> TraceReport {
    let TraceSample { source, dialect } = sample;
    let phase = if entry == TraceEntryPoint::Syntax {
        TracePhase::Syntax
    } else {
        TracePhase::Morphology
    };
    let options = TraceOptions::enabled(
        level,
        filter.map(|name| TraceFilter::new(name.to_owned())),
        phase,
        1_000_000,
    );
    let dialect = dialect.map_or_else(Default::default, |formula| {
        parse_dialect_selection_formula(&DialectSettings::default(), formula).expect("test dialect")
    });
    let morphology = MorphologyOptions::default()
        .try_with_dialect_definition(&dialect)
        .expect("morphology options");
    let traced_morphology = morphology.clone().with_trace_options(options.clone());
    let report = match entry {
        TraceEntryPoint::Syntax => {
            let words =
                segment_words_with_modifiers_with_options_and_source_id(source, &morphology, None)
                    .expect("syntax corpus morphology");
            parse_syntax_entry_with_source_and_options_attempt(
                SyntaxParseEntry::Text,
                &words,
                &ParseOptions::default()
                    .with_dialect_definition(&dialect)
                    .with_trace_options(options),
            )
            .trace
        }
        TraceEntryPoint::Morphology => {
            segment_words_with_modifiers_with_options_and_source_id_attempt(
                source,
                &traced_morphology,
                None,
            )
            .into_data()
            .trace
        }
        TraceEntryPoint::RecoveredMorphology => {
            segment_words_with_modifiers_recovered_with_options_and_source_id_attempt(
                source,
                &traced_morphology,
                None,
            )
            .into_data()
            .trace
        }
        TraceEntryPoint::DisplayMorphology => {
            segment_words_for_display_with_options_and_source_id_attempt(
                source,
                &traced_morphology,
                None,
            )
            .into_data()
            .trace
        }
    }
    .expect("enabled trace");
    assert!(
        !report.truncated,
        "registry corpus must retain every event: {source}"
    );
    report
}

#[requires(true)]
#[ensures(true)]
fn assert_registry(
    registry: &[TraceFilterRegistration],
    entry: TraceEntryPoint,
    corpus: impl IntoIterator<Item = TraceSample>,
) {
    let expected: BTreeSet<_> = registry
        .iter()
        .filter(|filter| filter.entry_points.contains(&entry))
        .map(|filter| filter.name)
        .collect();
    let mut witnesses = BTreeMap::new();
    for sample in corpus {
        for event in &trace(entry, sample, None, TraceLevel::Primitives).events {
            witnesses.entry(event.label.clone()).or_insert(sample);
        }
    }
    let unregistered: Vec<_> = witnesses
        .iter()
        .filter(|(name, _)| !expected.contains(name.as_str()))
        .collect();
    let missing: Vec<_> = expected
        .iter()
        .filter(|name| !witnesses.contains_key(**name))
        .collect();
    assert!(
        unregistered.is_empty() && missing.is_empty(),
        "{entry:?} unregistered labels and their inputs: {unregistered:?}; \
         registry labels without an input: {missing:?}"
    );
    // Reparse each witness with just its label at level 1. This checks actual
    // recording, not merely membership in a list or an unfiltered report.
    for (name, sample) in witnesses {
        let report = trace(entry, sample, Some(&name), TraceLevel::Top);
        assert!(
            report.events.iter().any(|event| event.label == name),
            "{entry:?} filter {name:?} did not record with {sample:?}"
        );
        if matches!(
            entry,
            TraceEntryPoint::Syntax | TraceEntryPoint::RecoveredMorphology
        ) {
            let command = if entry == TraceEntryPoint::Syntax {
                "gentufa"
            } else {
                "vlasei"
            };
            let spec = format!("--trace={name}");
            let mut args = vec!["jbotci", command, &spec];
            if let Some(dialect) = sample.dialect {
                args.extend(["--dialect", dialect]);
            }
            let cli = Cli::try_parse_from(args).expect("registered CLI filter parses");
            let mut output = Vec::new();
            let mut error = Vec::new();
            run_cli_with_stdin_and_width(
                cli,
                &mut output,
                &mut error,
                CliColorPolicy::same(false),
                80,
                sample.source,
            )
            .expect("CLI trace runs");
            let stderr = String::from_utf8(error).expect("trace UTF-8");
            let event_label = format!("{name} @ ");
            assert!(
                stderr
                    .lines()
                    .any(|line| line
                        .trim_start()
                        .split_once(' ')
                        .is_some_and(|(marker, rest)| {
                            matches!(
                                marker,
                                "->" | "memo" | "ok" | "!!" | "??" | "tok" | "save" | "<-" | "--"
                            ) && rest.starts_with(&event_label)
                        })),
                "CLI filter {name:?} did not record with {sample:?}: {stderr}"
            );
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn morphology_trace_registry_matches_all_entry_points_in_both_directions() {
    for entry in [
        TraceEntryPoint::Morphology,
        TraceEntryPoint::RecoveredMorphology,
        TraceEntryPoint::DisplayMorphology,
    ] {
        assert_registry(
            &MORPHOLOGY_TRACE_FILTERS,
            entry,
            MORPHOLOGY_CORPUS.iter().copied().map(baseline_sample),
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn syntax_trace_registry_matches_recording_in_both_directions() {
    assert_registry(
        &SYNTAX_TRACE_FILTERS,
        TraceEntryPoint::Syntax,
        SYNTAX_CORPUS
            .iter()
            .copied()
            .map(baseline_sample)
            .chain(SYNTAX_DIALECT_CORPUS.iter().copied()),
    );
}
