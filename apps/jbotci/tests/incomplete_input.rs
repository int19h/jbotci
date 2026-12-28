#![recursion_limit = "2048"]

//! One pass over unfinished reader inputs.
//!
//! The set is every prefix and every one-scalar deletion of the listed
//! strings, plus four generated seeds, deduplicated to 184 strings.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

// 120 seconds only stops a hang. A short limit measures how busy the machine
// is, and CI runs many tests at once on slower machines.
const HANG_GUARD: Duration = Duration::from_secs(120);

use bityzba::{invariant, new, requires};
use clap::Parser;
use jbotci_cli::{
    Cli, Command, GimfihiSourceWordKind, ToolCollisionScope, ToolGimfihiFormat, ToolGimfihiRequest,
    ToolGimfihiSource, ToolRenderedOutput, ToolStatus, run_tool_gimfihi,
};
use jbotci_cll::truncate_preview;
use jbotci_dialect::{
    CustomDialect, DialectDefinition, DialectFeature, DialectSettings, custom_dialect_is_valid,
    parse_dialect_definition, parse_dialect_definition_with_custom_dialects,
    parse_dialect_selection_formula,
};
use jbotci_gimfihi::{
    GimfihiOutput, GimfihiSourceInput, ResolvedSource, default_shapes, parse_source_spec,
    parse_weight, resolve_sources,
};
use jbotci_ide::{
    DocumentSnapshot, LineIndex, PositionEncoding, PositionRange, PreparedDocumentAnalysis,
};
use jbotci_interrupt::CancellationToken;
use jbotci_source::IndexedSource;
use jbotci_web_core::{
    CollisionScope, GentufaWebOptions, GentufaWebRequest, GentufaWebResult, GentufaWebState,
    GimfihiScorer, GimfihiWebSource, GimfihiWebState, PageMeta, WebComputeRequest,
    WebComputeResponse, build_gentufa_page_meta_from_result, check_gimfihi_source_row,
    gimfihi_source_word_preview, gimfihi_web_source_from_record, parse_gentufa_indexed_for_web,
    run_web_compute_request,
};

const GENTUFA_BLANK_DESCRIPTION: &str =
    "Parse Lojban text into bracketed blocks, table rows, and reference arrows.";

const SOURCE_TEXTS: &[&str] = &[
    "(+)",
    "(-)",
    "(+cbm)",
    "() (cbm)",
    ":",
    "::",
    ":5:",
    "Old English:5:kat",
    "eng:5:[kæt]",
    "mi klama",
    "mi si",
    "do su",
    ".",
    "zoi gy. a\u{301}\u{1F600}",
];

#[invariant(true)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InputEdit {
    Prefix,
    Delete,
}

#[invariant(
    !self.seed.is_empty()
        && match self.edit {
            InputEdit::Prefix => self.scalar_index <= self.seed.chars().count(),
            InputEdit::Delete => self.scalar_index < self.seed.chars().count(),
        }
)]
#[derive(Clone, Debug)]
struct InputCase {
    text: String,
    seed: String,
    edit: InputEdit,
    scalar_index: usize,
}

/// The call in progress, so a hang can name the reader and the input.
#[invariant(true)]
struct HangGuard {
    reader: Mutex<String>,
    input: Mutex<String>,
}

/// The total time for one reader and the time of each input.
#[invariant(true)]
struct ReaderTiming {
    total: Duration,
    inputs: Vec<(String, Duration)>,
}

/// Time spent in each reader. The total sits beside the input times.
#[invariant(true)]
struct ReaderClock {
    readers: BTreeMap<&'static str, ReaderTiming>,
}

thread_local! {
    static GUARD: RefCell<Option<Arc<HangGuard>>> = const { RefCell::new(None) };
}

impl ReaderClock {
    #[requires(true)]
    #[ensures(true)]
    fn record(&mut self, reader: &'static str, input: &str, elapsed: Duration) {
        let timing = self.readers.entry(reader).or_insert_with(|| ReaderTiming {
            total: Duration::ZERO,
            inputs: Vec::new(),
        });
        timing.total += elapsed;
        timing.inputs.push((input.to_owned(), elapsed));
    }

    /// Print one total per reader. When one reader is more than half the
    /// time, also print that reader's time for each input.
    #[requires(true)]
    #[ensures(true)]
    fn report(&self) {
        let mut sum = Duration::ZERO;
        let mut most: Option<(&str, Duration)> = None;
        for (reader, timing) in &self.readers {
            sum += timing.total;
            println!("READER_MS reader={reader} ms={}", timing.total.as_millis());
            if most.is_none_or(|(_, best)| timing.total > best) {
                most = Some((*reader, timing.total));
            }
        }
        if let Some((reader, elapsed)) = most
            && !sum.is_zero()
            && elapsed.as_millis() * 2 > sum.as_millis()
        {
            for (input, input_elapsed) in &self.readers[reader].inputs {
                println!(
                    "READER_INPUT_MS reader={reader} x={input:?} ms={}",
                    input_elapsed.as_millis()
                );
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn note_progress(reader: &str, input: &str) {
    GUARD.with(|slot| {
        let Some(guard) = slot.borrow().as_ref().map(Arc::clone) else {
            return;
        };
        *guard
            .reader
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = reader.to_owned();
        *guard
            .input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = input.to_owned();
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn incomplete_input_readers_agree() {
    let guard = Arc::new(HangGuard {
        reader: Mutex::new(String::from("start")),
        input: Mutex::new(String::new()),
    });
    let guard_for_worker = Arc::clone(&guard);
    let (sender, receiver) = mpsc::channel();
    let worker = thread::spawn(move || {
        let started = Instant::now();
        let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
            run_incomplete_input(&guard_for_worker);
        }));
        let _ = sender.send((outcome, started.elapsed()));
    });
    // The expensive-contract run stays untimed. The spec exempts it, and the
    // contracts add work that this hang guard does not measure.
    let received = if cfg!(feature = "expensive_contracts") {
        receiver
            .recv()
            .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
    } else {
        receiver.recv_timeout(HANG_GUARD)
    };
    match received {
        Ok((Ok(()), elapsed)) => {
            worker
                .join()
                .expect("the incomplete input worker finishes after it sends");
            println!("ELAPSED_MS={}", elapsed.as_millis());
        }
        Ok((Err(payload), elapsed)) => {
            println!("ELAPSED_MS={}", elapsed.as_millis());
            let _ = worker.join();
            std::panic::resume_unwind(payload);
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            let reader = guard
                .reader
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            let input = guard
                .input
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            // Drop the worker without joining. A join waits for the hung call.
            // process::exit hides the panic text under libtest capture.
            drop(worker);
            panic!("TIMEOUT reader={reader} x={input:?}");
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => match worker.join() {
            Ok(()) => panic!("the incomplete input worker stopped without a result"),
            Err(payload) => std::panic::resume_unwind(payload),
        },
    }
}

#[requires(true)]
#[ensures(true)]
fn run_incomplete_input(guard: &Arc<HangGuard>) {
    GUARD.with(|slot| *slot.borrow_mut() = Some(Arc::clone(guard)));
    let cases = input_cases();
    assert_eq!(cases.len(), 184, "the unfinished set has one fixed size");
    let mut clock = ReaderClock {
        readers: BTreeMap::new(),
    };
    let confirmed = DocumentSnapshot::new("mi klama".to_owned(), 1);
    let mi_open = DocumentSnapshot::new("mi".to_owned(), 3);
    for case in &cases {
        let input = case.text.clone();
        time_reader(&mut clock, "dialect", &input, || read_dialect(case));
        time_reader(&mut clock, "gimfihi-spec", &input, || {
            let _ = read_gimfihi_spec(case);
        });
        time_reader(&mut clock, "gimfihi-language", &input, || {
            read_gimfihi_language(case);
        });
        time_reader(&mut clock, "gimfihi-web", &input, || {
            let _ = read_gimfihi_web(case);
        });
        time_reader(&mut clock, "gentufa", &input, || read_gentufa(case));
        time_reader(&mut clock, "snapshot", &input, || {
            read_snapshot(case, &confirmed, &mi_open);
        });
    }
    // Each reader runs its good input once after the 184 unfinished inputs.
    // The snapshot reader already compares a fresh open on every input.
    time_reader(&mut clock, "dialect-good", "(+cbm)", check_dialect_good);
    time_reader(
        &mut clock,
        "gimfihi-good-spec",
        "eng:5:kat",
        check_gimfihi_good_spec,
    );
    time_reader(
        &mut clock,
        "gimfihi-language-good",
        "eng",
        check_language_good,
    );
    time_reader(
        &mut clock,
        "gimfihi-web-good",
        "eng:5:kat",
        check_gimfihi_web_good,
    );
    time_reader(&mut clock, "gentufa-good", "mi", check_gentufa_good);
    clock.report();
}

#[requires(true)]
#[ensures(true)]
fn time_reader(clock: &mut ReaderClock, reader: &'static str, input: &str, body: impl FnOnce()) {
    let input = input.to_owned();
    let started = Instant::now();
    body();
    clock.record(reader, &input, started.elapsed());
}

#[requires(true)]
#[ensures(ret.len() == 184)]
fn input_cases() -> Vec<InputCase> {
    let mut first = BTreeMap::<String, InputCase>::new();
    for source in source_texts() {
        let scalars: Vec<char> = source.chars().collect();
        for kept in 0..=scalars.len() {
            let text: String = scalars[..kept].iter().collect();
            first.entry(text.clone()).or_insert_with(|| {
                new!(InputCase {
                    text: text,
                    seed: source.clone(),
                    edit: InputEdit::Prefix,
                    scalar_index: kept,
                })
            });
        }
        for index in 0..scalars.len() {
            let mut chars = scalars.clone();
            chars.remove(index);
            let text: String = chars.into_iter().collect();
            first.entry(text.clone()).or_insert_with(|| {
                new!(InputCase {
                    text: text,
                    seed: source.clone(),
                    edit: InputEdit::Delete,
                    scalar_index: index,
                })
            });
        }
    }
    let mut cases: Vec<_> = first.into_values().collect();
    cases.sort_by(|left, right| {
        left.text
            .chars()
            .count()
            .cmp(&right.text.chars().count())
            .then(left.text.cmp(&right.text))
    });
    cases
}

#[requires(true)]
#[ensures(ret.len() == SOURCE_TEXTS.len() + 4)]
fn source_texts() -> Vec<String> {
    let mut sources: Vec<String> = SOURCE_TEXTS.iter().map(|text| (*text).to_owned()).collect();
    let alphabet: Vec<char> = "()+-: []mi.y\u{301}".chars().collect();
    let mut state: u32 = 1468;
    for _seed in 0..4 {
        let mut chars = Vec::with_capacity(6);
        for _scalar in 0..6 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let index =
                (state % u32::try_from(alphabet.len()).expect("alphabet fits in u32")) as usize;
            chars.push(alphabet[index]);
        }
        sources.push(chars.into_iter().collect());
    }
    sources
}

#[requires(true)]
#[ensures(true)]
fn trace(reader: &str, input: &str) {
    note_progress(reader, input);
    println!("CALL reader={reader} x={input:?}");
}

#[requires(true)]
#[ensures(true)]
fn verdict(reader: &str, case: &InputCase, text: &str) {
    println!("VERDICT reader={reader} x={:?} {text}", case.text);
}

#[requires(true)]
#[ensures(true)]
fn rejection_is_nonempty(message: &str) {
    assert!(!message.is_empty(), "a rejection needs a message");
}

#[requires(true)]
#[ensures(true)]
fn read_dialect(case: &InputCase) {
    trace("dialect-definition", &case.text);
    let definition = parse_dialect_definition(&case.text);
    trace("dialect-custom", &case.text);
    let custom = parse_dialect_definition_with_custom_dialects(&[], &case.text);
    trace("dialect-draft", &case.text);
    // The checker reads one stored row. This row is the only stored dialect.
    let stored = vec![CustomDialect {
        name: "draft".to_owned(),
        definition: case.text.clone(),
        show_in_gentufa: false,
    }];
    let draft = custom_dialect_is_valid(&stored, 0);
    if definition.is_ok() != custom.is_ok() || definition.is_ok() != draft.is_ok() {
        panic!(
            "expected the three dialect readers to agree on {:?} actual definition {} custom {} draft {}",
            case.text,
            outcome_label(definition.is_ok()),
            outcome_label(custom.is_ok()),
            outcome_label(draft.is_ok())
        );
    }
    match (&definition, &custom) {
        (Ok(left), Ok(right)) => {
            if left != right {
                panic!(
                    "expected dialect definition {left:?} actual custom definition {right:?} for {:?}",
                    case.text
                );
            }
        }
        (Err(left), Err(right)) => {
            rejection_is_nonempty(left.message());
            rejection_is_nonempty(right.message());
        }
        _ => unreachable!("the definition readers agreed on the verdict"),
    }
    if let Err(error) = &draft {
        rejection_is_nonempty(error.message());
    }
    if case.text == "(+cbm)" {
        let enabled = definition.as_ref().expect("(+cbm) is a dialect definition");
        assert!(
            enabled.cmavo_entries.is_empty()
                && enabled.features == BTreeSet::from([DialectFeature::Cbm]),
            "expected only Cbm actual {enabled:?}"
        );
        assert!(draft.is_ok(), "a draft named draft accepts (+cbm)");
    }
    verdict(
        "dialect-definition",
        case,
        if definition.is_ok() { "ok" } else { "err" },
    );

    trace("dialect-formula", &case.text);
    let formula = parse_dialect_selection_formula(&DialectSettings::default(), &case.text);
    trace("dialect-cli", &case.text);
    let cli = cli_dialect(&case.text);
    match (&formula, &cli) {
        (Ok(formula), Ok(cli)) => {
            if formula != cli {
                panic!(
                    "expected dialect definition {formula:?} actual cli definition {cli:?} for {:?}",
                    case.text
                );
            }
            verdict("dialect-formula", case, "ok");
        }
        (Err(formula), Err(cli)) => {
            rejection_is_nonempty(formula.message());
            rejection_is_nonempty(cli);
            verdict("dialect-formula", case, "err");
        }
        (Ok(formula), Err(cli)) => panic!(
            "expected dialect definition {formula:?} actual cli error {cli} for {:?}",
            case.text
        ),
        (Err(formula), Ok(cli)) => panic!(
            "expected dialect error {} actual cli definition {cli:?} for {:?}",
            formula.message(),
            case.text
        ),
    }
    if case.text == "(+cbm)" {
        let Ok(formula_value) = &formula else {
            panic!("expected (+cbm) from the formula parser");
        };
        let enabled = definition.as_ref().expect("(+cbm) is a dialect definition");
        if formula_value != enabled {
            panic!(
                "expected dialect definition {enabled:?} actual formula {formula_value:?} for {:?}",
                case.text
            );
        }
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|message| !message.is_empty()))]
fn cli_dialect(source: &str) -> Result<DialectDefinition, String> {
    let parsed = Cli::try_parse_from([
        "jbotci".to_owned(),
        "gentufa".to_owned(),
        format!("--dialect={source}"),
        "mi".to_owned(),
    ])
    .map_err(|error| error.to_string())?;
    let Command::Gentufa(input) = parsed.command else {
        return Err("the gentufa command was not selected".to_owned());
    };
    input
        .dialect_definition()
        .map_err(|error| error.to_string())
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|rows| !rows.is_empty()))]
fn read_gimfihi_spec(case: &InputCase) -> Option<Vec<ResolvedSource>> {
    trace("gimfihi-spec", &case.text);
    let parsed = parse_source_spec(&case.text);
    trace("gimfihi-from-spec", &case.text);
    let from_tool = ToolGimfihiSource::from_spec(&case.text);
    trace("gimfihi-cli", &case.text);
    let from_cli = cli_gimfihi_source(&case.text);
    let parsed_ok = parsed.is_ok();
    if parsed_ok != from_tool.is_ok() || parsed_ok != from_cli.is_ok() {
        panic!(
            "expected the three gimfihi spec readers to agree on {:?} actual spec {} tool {} cli {}",
            case.text,
            outcome_label(parsed_ok),
            outcome_label(from_tool.is_ok()),
            outcome_label(from_cli.is_ok())
        );
    }
    let resolved_rows = match (parsed, from_tool, from_cli) {
        (Ok(parsed), Ok(from_tool), Ok(from_cli)) => {
            if !same_source_fields(&parsed, &from_tool, &from_cli) {
                panic!(
                    "expected source fields language {:?} weight {:?} word {:?} actual tool {:?} cli {:?} for {:?}",
                    parsed.language,
                    parsed.explicit_weight,
                    parsed.word,
                    from_tool,
                    from_cli,
                    case.text
                );
            }
            trace("gimfihi-resolve", &case.text);
            match resolve_sources(None, &[parsed]) {
                Ok(resolved) => {
                    verdict(
                        "gimfihi-spec",
                        case,
                        &format!("resolved {}", resolved.len()),
                    );
                    Some(resolved)
                }
                Err(error) => {
                    let message = error.to_string();
                    rejection_is_nonempty(&message);
                    verdict("gimfihi-spec", case, "resolve-err");
                    None
                }
            }
        }
        (Err(parsed), Err(from_tool), Err(from_cli)) => {
            rejection_is_nonempty(&parsed.to_string());
            rejection_is_nonempty(&from_tool);
            rejection_is_nonempty(&from_cli);
            verdict("gimfihi-spec", case, "err");
            None
        }
        _ => unreachable!("the three readers agreed on the verdict"),
    };

    trace("gimfihi-weight", &case.text);
    match parse_weight(&case.text) {
        Ok(weight) => verdict("gimfihi-weight", case, &format!("ok {weight}")),
        Err(error) => {
            let message = error.to_string();
            rejection_is_nonempty(&message);
            verdict("gimfihi-weight", case, "err");
        }
    }
    resolved_rows
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|message| !message.is_empty()))]
fn cli_gimfihi_source(source: &str) -> Result<GimfihiSourceInput, String> {
    let parsed = Cli::try_parse_from([
        "jbotci".to_owned(),
        "gimfihi".to_owned(),
        format!("--source={source}"),
    ])
    .map_err(|error| error.to_string())?;
    let Command::Gimfihi(input) = parsed.command else {
        return Err("the gimfihi command was not selected".to_owned());
    };
    let mut sources = input.sources;
    if sources.len() != 1 {
        return Err(format!("expected one source actual {}", sources.len()));
    }
    Ok(sources.pop().expect("one source"))
}

#[requires(true)]
#[ensures(true)]
fn same_source_fields(
    parsed: &GimfihiSourceInput,
    from_tool: &ToolGimfihiSource,
    from_cli: &GimfihiSourceInput,
) -> bool {
    parsed.language == from_tool.language
        && parsed.explicit_weight == from_tool.weight
        && parsed.word == from_tool.word
        && parsed.language == from_cli.language
        && parsed.explicit_weight == from_cli.explicit_weight
        && parsed.word == from_cli.word
}

#[requires(true)]
#[ensures(true)]
fn read_gimfihi_language(case: &InputCase) {
    exercise_language(&case.text, case, "gimfihi-language");
}

#[requires(true)]
#[ensures(true)]
fn exercise_language(language: &str, case: &InputCase, reader: &str) {
    trace(reader, language);
    let letters = GimfihiSourceInput::from_fields(language, "kat", Some(5));
    let ipa = GimfihiSourceInput::from_ipa_fields(language, "kæt", Some(5));
    let letters_resolved = resolve_sources(None, &[letters]);
    let ipa_resolved = resolve_sources(None, &[ipa]);
    let expected = language_rejection(language);
    if let Some(expected) = expected {
        assert_language_error(letters_resolved.err(), &expected, reader, language);
        assert_language_error(ipa_resolved.err(), &expected, reader, language);
        trace(reader, language);
        assert_tool_language_error(
            &tool_request(language, "kat"),
            GimfihiSourceWordKind::LojbanOrBracketedIpa,
            &expected,
        );
        trace(reader, language);
        assert_tool_language_error(
            &tool_request(language, "kæt"),
            GimfihiSourceWordKind::Ipa,
            &expected,
        );
        verdict(reader, case, "language-err");
        return;
    }
    let letters_resolved = letters_resolved.expect("a usable language resolves kat");
    let ipa_resolved = ipa_resolved.expect("a usable language resolves kæt");
    assert_kat_source(&letters_resolved, language);
    assert_kat_source(&ipa_resolved, language);
    trace(reader, language);
    let letters_tool = run_tool_gimfihi(
        tool_request(language, "kat"),
        GimfihiSourceWordKind::LojbanOrBracketedIpa,
    )
    .unwrap_or_else(|error| panic!("expected tool success actual {error} for {language:?}"));
    trace(reader, language);
    let ipa_tool = run_tool_gimfihi(tool_request(language, "kæt"), GimfihiSourceWordKind::Ipa)
        .unwrap_or_else(|error| panic!("expected tool success actual {error} for {language:?}"));
    assert_tool_kat(&letters_tool, language);
    assert_tool_kat(&ipa_tool, language);
    verdict(reader, case, "ok");
}

#[requires(true)]
#[ensures(true)]
fn assert_language_error(
    error: Option<jbotci_gimfihi::GimfihiError>,
    expected: &str,
    reader: &str,
    language: &str,
) {
    let Some(error) = error else {
        panic!("expected {expected} actual success for {reader} {language:?}");
    };
    let actual = error.to_string();
    rejection_is_nonempty(&actual);
    assert_eq!(actual, expected, "reader {reader}");
}

#[requires(true)]
#[ensures(true)]
fn assert_tool_language_error(
    request: &ToolGimfihiRequest,
    word_kind: GimfihiSourceWordKind,
    expected: &str,
) {
    match run_tool_gimfihi(request.clone(), word_kind) {
        Err(error) => {
            let actual = error.to_string();
            rejection_is_nonempty(&actual);
            assert!(
                actual.contains(expected),
                "expected {expected} actual {actual}"
            );
        }
        Ok(output) => panic!(
            "expected {expected} actual status {:?} stderr {}",
            output.status, output.stderr
        ),
    }
}

#[requires(true)]
#[ensures(true)]
fn assert_kat_source(resolved: &[jbotci_gimfihi::ResolvedSource], language: &str) {
    assert_eq!(
        resolved.len(),
        1,
        "expected one source actual {}",
        resolved.len()
    );
    assert_eq!(resolved[0].language, language.trim().to_ascii_lowercase());
    assert_eq!(resolved[0].weight, 5);
    assert_eq!(resolved[0].word, "kat");
}

#[requires(true)]
#[ensures(true)]
fn assert_tool_kat(output: &ToolRenderedOutput, language: &str) {
    assert_eq!(output.status, ToolStatus::Success);
    let parsed: GimfihiOutput =
        serde_json::from_str(output.stdout_text().expect("tool json is utf-8")).expect("tool json");
    assert_kat_source(&parsed.resolved_sources, language);
}

#[requires(true)]
#[ensures(true)]
fn tool_request(language: &str, word: &str) -> ToolGimfihiRequest {
    ToolGimfihiRequest {
        sources: vec![ToolGimfihiSource {
            language: language.to_owned(),
            word: word.to_owned(),
            weight: Some(5),
        }],
        count: Some(1),
        check_collisions: ToolCollisionScope::None,
        format: ToolGimfihiFormat::Json,
        ..ToolGimfihiRequest::default()
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|message| !message.is_empty()))]
fn language_rejection(language: &str) -> Option<String> {
    let normalized = language.trim().to_ascii_lowercase();
    if normalized.is_empty() || normalized.chars().any(char::is_whitespace) {
        Some(format!(
            "Invalid source language {normalized:?}. Use a nonempty code without spaces, such as old-english."
        ))
    } else {
        None
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|rows| !rows.is_empty()))]
fn read_gimfihi_web(case: &InputCase) -> Option<Vec<ResolvedSource>> {
    trace("gimfihi-web", &case.text);
    let source = gimfihi_web_source_from_record(&case.text);
    trace("gimfihi-web", &case.text);
    let row = check_gimfihi_source_row(&source, None);
    trace("gimfihi-web", &case.text);
    let result = gimfihi_page(source.clone());
    match row {
        Ok(()) => {
            let Some(output) = result.output else {
                panic!(
                    "expected gimfihi output actual errors {:?} for {:?}",
                    result.errors, case.text
                );
            };
            verdict("gimfihi-web", case, "output");
            Some(output.resolved_sources)
        }
        Err(error) => {
            rejection_is_nonempty(&error.message);
            let preview = gimfihi_source_word_preview(&source.word);
            let preview_error = preview.error.as_deref().unwrap_or("");
            if result.output.is_some() || (result.errors.is_empty() && preview_error.is_empty()) {
                panic!(
                    "expected errors or a row IPA error actual output {:?} errors {:?} preview {preview_error} for {:?}",
                    result.output.is_some(),
                    result.errors,
                    case.text
                );
            }
            for message in &result.errors {
                rejection_is_nonempty(message);
            }
            if !preview_error.is_empty() {
                rejection_is_nonempty(&preview_error);
            }
            verdict("gimfihi-web", case, "err");
            None
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn gimfihi_page(source: GimfihiWebSource) -> jbotci_web_core::GimfihiWebResult {
    let state = GimfihiWebState {
        preset: None,
        scorer: GimfihiScorer::Classic,
        sources: vec![source],
        shapes: default_shapes(),
        all_letters: false,
        check_collisions: CollisionScope::None,
        show_collisions: false,
        require_free_short_rafsi: false,
        count: 1,
        highlight: None,
    };
    let response = run_web_compute_request(WebComputeRequest::GimfihiPage {
        base_path: String::new(),
        state,
    })
    .unwrap_or_else(|error| panic!("unexpected gimfihi transport error: {error}"));
    let WebComputeResponse::GimfihiPage { result, .. } = response else {
        panic!("expected a gimfihi page");
    };
    result
}

#[requires(true)]
#[ensures(true)]
fn read_gentufa(case: &InputCase) {
    trace("gentufa", &case.text);
    let (result, meta) = gentufa_page(&case.text);
    let verdict_text = match &result {
        GentufaWebResult::Blank => "blank".to_owned(),
        GentufaWebResult::Success(success)
            if truncate_preview(&success.brackets_text, 160).is_empty() =>
        {
            assert_eq!(meta.description, GENTUFA_BLANK_DESCRIPTION);
            assert!(meta.image.is_none());
            "empty-preview".to_owned()
        }
        GentufaWebResult::Success(_) => format!("success {}", meta.description),
        GentufaWebResult::Error(error) => {
            rejection_is_nonempty(&error.message);
            "error".to_owned()
        }
    };
    match case.text.as_str() {
        "" => assert_eq!(verdict_text, "blank"),
        "mi si" => assert_eq!(verdict_text, "empty-preview"),
        "mi" => assert_eq!(verdict_text, "success mi"),
        "zoi gy." => assert_eq!(verdict_text, "error"),
        _ => {}
    }
    verdict("gentufa", case, &verdict_text);
}

#[requires(true)]
#[ensures(true)]
fn gentufa_page(text: &str) -> (GentufaWebResult, PageMeta) {
    let state = GentufaWebState {
        text: text.to_owned(),
        ..GentufaWebState::default()
    };
    let response = run_web_compute_request(WebComputeRequest::GentufaPage {
        base_path: String::new(),
        state: state.clone(),
        request: GentufaWebRequest {
            text: text.to_owned(),
            options: GentufaWebOptions::default(),
        },
    })
    .unwrap_or_else(|error| panic!("unexpected gentufa transport error for {text:?}: {error}"));
    let WebComputeResponse::GentufaPage { result, meta } = response else {
        panic!("expected a gentufa page for {text:?}");
    };
    let source = IndexedSource::borrowed(text);
    let parsed = parse_gentufa_indexed_for_web(&source, &GentufaWebOptions::default());
    if result != parsed {
        panic!("expected parse {parsed:?} actual compute {result:?} for {text:?}");
    }
    let built = build_gentufa_page_meta_from_result("", &state, &parsed, &source);
    if meta != built {
        panic!("expected metadata {built:?} actual {meta:?} for {text:?}");
    }
    let blank = matches!(result, GentufaWebResult::Blank);
    if blank != text.trim().is_empty() {
        panic!(
            "expected blank {} actual {blank} for {text:?}",
            text.trim().is_empty()
        );
    }
    if let GentufaWebResult::Success(success) = &result
        && truncate_preview(&success.brackets_text, 160).is_empty()
    {
        assert_eq!(meta.description, GENTUFA_BLANK_DESCRIPTION);
        assert!(meta.image.is_none());
    }
    (result, meta)
}

#[requires(true)]
#[ensures(true)]
fn read_snapshot(case: &InputCase, confirmed: &DocumentSnapshot, mi_open: &DocumentSnapshot) {
    trace("snapshot-v2", &case.text);
    let prepared = PreparedDocumentAnalysis::prepare_indexed(
        Some(confirmed),
        LineIndex::new(std::sync::Arc::from(case.text.as_str())),
        2,
        &CancellationToken::never(),
    )
    .expect("a never token does not stop preparation");
    trace("snapshot-v2", &case.text);
    let version_two = prepared
        .confirm(&CancellationToken::never())
        .expect("a never token does not stop confirmation");
    assert_eq!(version_two.text.as_ref(), case.text);
    fresh_open_matches(&version_two);
    trace("snapshot-v3", "mi");
    let prepared = PreparedDocumentAnalysis::prepare_indexed(
        Some(&version_two),
        LineIndex::new(std::sync::Arc::from("mi")),
        3,
        &CancellationToken::never(),
    )
    .expect("a never token does not stop preparation");
    trace("snapshot-v3", "mi");
    let version_three = prepared
        .confirm(&CancellationToken::never())
        .expect("a never token does not stop confirmation");
    assert_eq!(version_three.text.as_ref(), "mi");
    same_snapshot(&version_three, mi_open);
    verdict("snapshot", case, "fresh");
}

#[requires(true)]
#[ensures(true)]
fn check_dialect_good() {
    read_dialect(&finished_case("(+cbm)"));
}

#[requires(true)]
#[ensures(true)]
fn check_gimfihi_good_spec() {
    let case = finished_case("eng:5:kat");
    let resolved = read_gimfihi_spec(&case)
        .unwrap_or_else(|| panic!("expected resolved rows for {:?}", case.text));
    assert_kat_source(&resolved, "eng");
    trace("gimfihi-weight", "5");
    let weight = parse_weight("5").expect("weight 5 parses");
    assert_eq!(weight, 5, "expected weight 5 actual {weight}");
}

#[requires(true)]
#[ensures(true)]
fn check_language_good() {
    let case = finished_case("eng");
    exercise_language("eng", &case, "gimfihi-language-good");
}

#[requires(true)]
#[ensures(true)]
fn check_gimfihi_web_good() {
    let case = finished_case("eng:5:kat");
    let resolved = read_gimfihi_web(&case)
        .unwrap_or_else(|| panic!("expected resolved rows for {:?}", case.text));
    assert_kat_source(&resolved, "eng");
}

#[requires(true)]
#[ensures(true)]
fn check_gentufa_good() {
    read_gentufa(&finished_case("mi"));
}

#[requires(!text.is_empty())]
#[ensures(ret.text == text && ret.seed == text && ret.scalar_index == text.chars().count())]
fn finished_case(text: &str) -> InputCase {
    new!(InputCase {
        text: text.to_owned(),
        seed: text.to_owned(),
        edit: InputEdit::Prefix,
        scalar_index: text.chars().count(),
    })
}

#[requires(true)]
#[ensures(true)]
fn fresh_open_matches(snapshot: &DocumentSnapshot) {
    let fresh = DocumentSnapshot::new(snapshot.text.to_string(), snapshot.version);
    same_snapshot(snapshot, &fresh);
}

#[requires(true)]
#[ensures(true)]
fn same_snapshot(left: &DocumentSnapshot, right: &DocumentSnapshot) {
    assert_eq!(left.text.as_ref(), right.text.as_ref());
    assert_eq!(left.version, right.version);
    assert_eq!(left.words, right.words);
    assert_eq!(left.diagnostics, right.diagnostics);
    for encoding in [
        PositionEncoding::Utf8,
        PositionEncoding::Utf16,
        PositionEncoding::Utf32,
    ] {
        assert_eq!(
            label_positions(left, encoding),
            label_positions(right, encoding),
            "{encoding:?}"
        );
    }
    assert_eq!(
        left.semantic_tokens().cloned().collect::<Vec<_>>(),
        right.semantic_tokens().cloned().collect::<Vec<_>>()
    );
}

#[requires(true)]
#[ensures(true)]
fn label_positions(snapshot: &DocumentSnapshot, encoding: PositionEncoding) -> Vec<PositionRange> {
    snapshot
        .diagnostics(encoding)
        .flat_map(|diagnostic| {
            diagnostic
                .labels()
                .map(|label| label.positions)
                .collect::<Vec<_>>()
        })
        .collect()
}

#[requires(true)]
#[ensures(ret == if ok { "ok" } else { "err" })]
fn outcome_label(ok: bool) -> &'static str {
    if ok { "ok" } else { "err" }
}
