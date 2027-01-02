use super::*;
use base64::Engine as _;
use clap::CommandFactory;
use clap::error::ErrorKind;
use jbotci_dialect::DialectFeature;
use jbotci_embeddings::{EMBEDDING_INDEX_DIR_ENV, EMBEDDING_MODEL_DIR_ENV};
use jbotci_search::vlacku::{INVALID_LOJBAN_WORD_CARD_MESSAGE, INVALID_LOJBAN_WORD_MESSAGE_PREFIX};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

#[test]
#[requires(true)]
#[ensures(true)]
fn parses_canonical_and_english_aliases() {
    assert!(matches!(
        Cli::try_parse_from(["jbotci", "vlasei", "coi"])
            .expect("canonical command")
            .command,
        Command::Vlasei(_)
    ));
    assert!(matches!(
        Cli::try_parse_from(["jbotci", "lex", "coi"])
            .expect("alias command")
            .command,
        Command::Vlasei(_)
    ));
    assert!(matches!(
        Cli::try_parse_from(["jbotci", "vlatai", "coi"])
            .expect("vlatai command")
            .command,
        Command::Vlatai(_)
    ));
    assert!(Cli::try_parse_from(["jbotci", "server"]).is_err());
    assert!(Cli::try_parse_from(["jbotci", "selfu"]).is_err());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn version_flag_reports_workspace_version() {
    let error = Cli::try_parse_from(["jbotci", "--version"])
        .expect_err("the version flag exits through clap's display path");

    assert_eq!(error.kind(), ErrorKind::DisplayVersion);
    assert_eq!(
        error.to_string(),
        format!("jbotci {}\n", env!("CARGO_PKG_VERSION")),
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn lsp_accepts_optional_stdio_and_rejects_other_transports() {
    assert!(matches!(
        Cli::try_parse_from(["jbotci", "lsp"])
            .expect("bare lsp command")
            .command,
        Command::Lsp { stdio: false }
    ));
    assert!(matches!(
        Cli::try_parse_from(["jbotci", "lsp", "--stdio"])
            .expect("editor-compatible stdio flag")
            .command,
        Command::Lsp { stdio: true }
    ));
    assert!(Cli::try_parse_from(["jbotci", "lsp", "--socket"]).is_err());
    assert!(Cli::try_parse_from(["jbotci", "lsp", "--tcp"]).is_err());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlatai_text_reports_lujvo_split_and_stdout_diagnostics() {
    let run = run_cli_capture(
        &["jbotci", "vlatai", "jetcybolxada", "coibroda", "aa"],
        false,
    );

    assert_eq!(run.status, CliStatus::Failure);
    assert!(run.stderr.is_empty());
    assert_in_order(
        &run.stdout,
        &[
            "valsi: jetcybolxada\n",
            "status: valid\n",
            "category: lujvo\n",
            "phonemes: jetcybolxáda\n",
            "split: jetc-y-bolxáda\n",
            "rafsi: jetc",
            "hyphen: y",
            "rafsi: bolxáda",
            "valsi: coibroda\n",
            "status: not-single-word\n",
            "vlatai.not-single-word",
            "words:",
            "valsi: aa\n",
            "status: invalid\n",
            "morphology.vowel-hiatus",
        ],
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlatai_json_reports_machine_readable_statuses() {
    let run = run_cli_capture(
        &[
            "jbotci",
            "vlatai",
            "--format",
            "json",
            "jetcybolxada",
            "coibroda",
        ],
        false,
    );

    assert_eq!(run.status, CliStatus::Failure);
    assert!(run.stderr.is_empty());
    let json: serde_json::Value = serde_json::from_str(&run.stdout).expect("valid JSON");
    assert_eq!(json[0]["status"], "valid");
    assert_eq!(json[0]["classification"]["category"], "lujvo");
    assert_eq!(json[0]["classification"]["split"], "jetc-y-bolxáda");
    assert_eq!(json[1]["status"], "not-single-word");
    assert!(
        json[1]["diagnostics"]
            .as_array()
            .is_some_and(|value| !value.is_empty())
    );
    assert!(json[1]["words"].is_array());

    // ASCII marks also apply to derived lujvo pieces and nested words throughout.
    let ascii_json = run_cli_capture(
        &[
            "jbotci",
            "vlatai",
            "--ascii",
            "--format",
            "json",
            "jetcybolxada",
            "coibroda",
        ],
        false,
    );
    assert_eq!(ascii_json.status, CliStatus::Failure);
    let ascii_value: serde_json::Value =
        serde_json::from_str(&ascii_json.stdout).expect("valid ASCII JSON");
    assert_eq!(ascii_value[0]["classification"]["phonemes"], "jetcybolxada");
    assert_eq!(ascii_value[0]["classification"]["split"], "jetc-y-bolxada");
    assert_eq!(
        ascii_value[0]["classification"]["parts"][2]["text"],
        "bolxada"
    );
    assert_eq!(
        ascii_value[0]["word"][0]["PlainWord"]["Lujvo"]["parts"],
        serde_json::json!([
            {"Rafsi": "jetc"},
            {"Hyphen": "y"},
            {"Rafsi": "bolxada"},
        ])
    );
    assert_eq!(
        ascii_value[1]["words"][0]["PlainWord"]["Cmavo"]["phonemes"],
        "coi"
    );
    assert_eq!(
        ascii_value[1]["words"][1]["PlainWord"]["Gismu"]["phonemes"],
        "broda"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlatai_reports_exact_stage_3_forms_in_text_json_and_orthographies() {
    let default_text = run_cli_capture(&["jbotci", "vlatai", "le,rl,djamo"], false);
    assert_eq!(default_text.status, CliStatus::Success);
    assert!(default_text.stderr.is_empty());
    assert_in_order(
        &default_text.stdout,
        &[
            "valsi: le,rl,djamo\n",
            "status: valid\n",
            "category: fu'ivla\n",
            "phonemes: lerldjámo\n",
            "stage-3 form: ler-l-djámo\n",
        ],
    );
    assert!(!default_text.stdout.contains("stage: "));

    let ascii_text = run_cli_capture(&["jbotci", "vlatai", "--ascii", "le,rl,djamo"], false);
    assert_eq!(ascii_text.status, CliStatus::Success);
    assert!(ascii_text.stdout.contains("phonemes: lerldjamo\n"));
    assert!(ascii_text.stdout.contains("stage-3 form: ler-l-djamo\n"));

    let caps_text = run_cli_capture(
        &["jbotci", "vlatai", "--mark-stress", "caps", "le,rl,djamo"],
        false,
    );
    assert_eq!(caps_text.status, CliStatus::Success);
    assert!(caps_text.stdout.contains("stage-3 form: ler-l-djAmo\n"));

    let cyrillic_text = run_cli_capture(
        &[
            "jbotci",
            "vlatai",
            "--orthography",
            "cyrillic",
            "le,rl,djamo",
        ],
        false,
    );
    assert_eq!(cyrillic_text.status, CliStatus::Success);
    assert!(
        cyrillic_text
            .stdout
            .contains("stage-3 form: лер-л-джа\u{0301}мо\n"),
        "{}",
        cyrillic_text.stdout
    );

    let zbalermorna_text = run_cli_capture(
        &[
            "jbotci",
            "vlatai",
            "--orthography",
            "zbalermorna",
            "le,rl,djamo",
        ],
        false,
    );
    assert_eq!(zbalermorna_text.status, CliStatus::Success);
    let rendered_word = zbalermorna_text
        .stdout
        .lines()
        .find_map(|line| line.strip_prefix("phonemes: "))
        .expect("phonemes line");
    let rendered_split = zbalermorna_text
        .stdout
        .lines()
        .find_map(|line| line.strip_prefix("stage-3 form: "))
        .expect("stage-3 form line");
    let pieces: Vec<&str> = rendered_split.split('-').collect();
    assert_eq!(pieces.len(), 3, "{rendered_split}");
    assert_eq!(pieces.concat(), rendered_word);

    let default_json = run_cli_capture(
        &["jbotci", "vlatai", "--format", "json", "le,rl,djamo"],
        false,
    );
    assert_eq!(default_json.status, CliStatus::Success);
    let default_value: serde_json::Value =
        serde_json::from_str(&default_json.stdout).expect("valid JSON");
    assert_eq!(
        default_value[0]["classification"]["stage"],
        serde_json::json!({
            "stage-3-form": [{"classifier": "ler", "hyphen": "l", "rest": "djámo"}]
        })
    );

    let ascii_json = run_cli_capture(
        &[
            "jbotci",
            "vlatai",
            "--ascii",
            "--format",
            "json",
            "le,rl,djamo",
        ],
        false,
    );
    assert_eq!(ascii_json.status, CliStatus::Success);
    let ascii_value: serde_json::Value =
        serde_json::from_str(&ascii_json.stdout).expect("valid JSON");
    assert_eq!(
        ascii_value[0]["classification"]["stage"],
        serde_json::json!({
            "stage-3-form": [{"classifier": "ler", "hyphen": "l", "rest": "djamo"}]
        })
    );

    let caps_json = run_cli_capture(
        &[
            "jbotci",
            "vlatai",
            "--mark-stress",
            "caps",
            "--format",
            "json",
            "le,rl,djamo",
        ],
        false,
    );
    assert_eq!(caps_json.status, CliStatus::Success);
    let caps_value: serde_json::Value =
        serde_json::from_str(&caps_json.stdout).expect("valid JSON");
    assert_eq!(
        caps_value[0]["classification"]["stage"],
        serde_json::json!({
            "stage-3-form": [{"classifier": "ler", "hyphen": "l", "rest": "djAmo"}]
        })
    );

    let ambiguous_text = run_cli_capture(&["jbotci", "vlatai", "kulnrkore'a"], false);
    assert_eq!(ambiguous_text.status, CliStatus::Success);
    assert_in_order(
        &ambiguous_text.stdout,
        &[
            "stage-3 form: kul-n-rkoré'a\n",
            "stage-3 form: kuln-r-koré'a\n",
        ],
    );

    let ambiguous_json = run_cli_capture(
        &["jbotci", "vlatai", "--format", "json", "kulnrkore'a"],
        false,
    );
    assert_eq!(ambiguous_json.status, CliStatus::Success);
    let ambiguous_value: serde_json::Value =
        serde_json::from_str(&ambiguous_json.stdout).expect("valid JSON");
    assert_eq!(
        ambiguous_value[0]["classification"]["stage"],
        serde_json::json!({
            "stage-3-form": [
                {"classifier": "kul", "hyphen": "n", "rest": "rkoré'a"},
                {"classifier": "kuln", "hyphen": "r", "rest": "koré'a"},
            ]
        })
    );

    let plain_text = run_cli_capture(&["jbotci", "vlatai", "spageti"], false);
    assert_eq!(plain_text.status, CliStatus::Success);
    assert!(plain_text.stdout.contains("category: fu'ivla\n"));
    assert!(plain_text.stdout.contains("phonemes: spagéti\n"));
    assert!(
        !plain_text.stdout.contains("stage"),
        "{}",
        plain_text.stdout
    );

    let plain_json = run_cli_capture(&["jbotci", "vlatai", "--format", "json", "spageti"], false);
    assert_eq!(plain_json.status, CliStatus::Success);
    let plain_value: serde_json::Value =
        serde_json::from_str(&plain_json.stdout).expect("valid JSON");
    assert_eq!(
        plain_value[0]["classification"]["stage"],
        serde_json::Value::Null
    );

    let help = Cli::command()
        .find_subcommand_mut("vlatai")
        .expect("vlatai subcommand")
        .render_long_help()
        .to_string();
    assert!(help.contains("classification.stage"), "{help}");
    let stage_pos = help
        .find("\"stage-3-form\"")
        .unwrap_or_else(|| panic!("missing stage-3-form example in help: {help}"));
    let json_start = help[..stage_pos]
        .rfind('{')
        .unwrap_or_else(|| panic!("missing opening brace for stage example in help: {help}"));
    let json_end = help[json_start..]
        .find('`')
        .map(|offset| json_start + offset)
        .unwrap_or_else(|| panic!("missing closing backtick for stage example in help: {help}"));
    let help_example: serde_json::Value = serde_json::from_str(&help[json_start..json_end])
        .unwrap_or_else(|error| {
            panic!(
                "vlatai --help stage example is not valid JSON ({error}): {}",
                &help[json_start..json_end]
            )
        });
    assert_eq!(help_example, default_value[0]["classification"]["stage"]);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlatai_reports_the_restored_selmaho_in_text_and_json() {
    let cases = [
        ("bi'e", "BIhE"),
        ("bo", "BO"),
        ("boi", "BOI"),
        ("cei", "CEI"),
        ("da'o", "DAhO"),
        ("doi", "DOI"),
        ("do'u", "DOhU"),
        ("fe'e", "FEhE"),
        ("fe'u", "FEhU"),
        ("fi'o", "FIhO"),
        ("foi", "FOI"),
        ("fu'e", "FUhE"),
        ("fu'o", "FUhO"),
        ("ge'u", "GEhU"),
        ("jai", "JAI"),
        ("ke", "KE"),
        ("ke'e", "KEhE"),
        ("kei", "KEI"),
        ("ki", "KI"),
        ("ku'e", "KUhE"),
        ("ku'o", "KUhO"),
        ("lu'u", "LUhU"),
        ("ma'o", "MAhO"),
        ("me", "ME"),
        ("me'u", "MEhU"),
        ("mo'e", "MOhE"),
        ("na'u", "NAhU"),
        ("ni'e", "NIhE"),
        ("nu'a", "NUhA"),
        ("nu'i", "NUhI"),
        ("nu'u", "NUhU"),
        ("pe'o", "PEhO"),
        ("ra'o", "RAhO"),
        ("se'u", "SEhU"),
        ("tei", "TEI"),
        ("te'u", "TEhU"),
        ("tu'u", "TUhU"),
        ("vu'o", "VUhO"),
        ("zi'e", "ZIhE"),
    ];
    for (word, selmaho) in cases {
        let text = run_cli_capture(&["jbotci", "vlatai", word], false);
        assert_eq!(text.status, CliStatus::Success, "{word}");
        assert!(
            text.stdout.contains(&format!("selma'o: {selmaho}\n")),
            "{word}: {}",
            text.stdout
        );
        let json = run_cli_capture(&["jbotci", "vlatai", "--format", "json", word], false);
        assert_eq!(json.status, CliStatus::Success, "{word}");
        let value: serde_json::Value = serde_json::from_str(&json.stdout).expect("valid JSON");
        assert_eq!(value[0]["classification"]["selmaho"], selmaho, "{word}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlatai_lists_possible_short_rafsi_for_gismu() {
    let run = run_cli_capture(&["jbotci", "vlatai", "sakli", "sa,kli"], false);

    assert_eq!(run.status, CliStatus::Success);
    assert_in_order(
        &run.stdout,
        &[
            "valsi: sakli\n",
            "category: gismu\n",
            "possible rafsi: kli sa'i sai sak sal ska\n",
            // Commas are syllable separators that canonical phoneme text drops,
            // so a comma-bearing gismu derives exactly the same forms.
            "valsi: sa,kli\n",
            "possible rafsi: kli sa'i sai sak sal ska\n",
        ],
    );
    // vlatai stays dictionary-free, so it never reports availability.
    assert!(!run.stdout.contains("taken"));

    let json_run = run_cli_capture(
        &["jbotci", "vlatai", "--format", "json", "sakli", "coi"],
        false,
    );
    let json: serde_json::Value = serde_json::from_str(&json_run.stdout).expect("valid JSON");
    assert_eq!(
        json[0]["classification"]["possible-rafsi"],
        serde_json::json!(["kli", "sa'i", "sai", "sak", "sal", "ska"]),
    );
    assert!(json[1]["classification"]["possible-rafsi"].is_null());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlatai_reports_lexical_words_before_magic_operations() {
    let run = run_cli_capture(
        &[
            "jbotci",
            "vlatai",
            "si",
            "latfrOtrikusi",
            "sakli zei bridi",
            "lo'ai y bu le'ai",
        ],
        false,
    );

    assert_eq!(run.status, CliStatus::Failure);
    assert!(run.stderr.is_empty());
    assert_in_order(
        &run.stdout,
        &[
            "valsi: si\nstatus: valid\ncategory: cmavo\n",
            "selma'o: SI",
            "valsi: latfrOtrikusi\nstatus: not-single-word\n",
            "words: (lat·fró·tri ku si)",
            "valsi: sakli zei bridi\nstatus: not-single-word\n",
            "parsed word count: 3",
            "valsi: lo'ai y bu le'ai\nstatus: not-single-word\n",
            "parsed word count: 3",
        ],
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlatai_reports_hesitation_in_text_and_json() {
    for (input, phonemes, span) in [
        ("y", "y", [0, 1]),
        ("yyy", "yyy", [0, 3]),
        (".y.", "y", [1, 2]),
        ("y,y", "yy", [0, 3]),
    ] {
        let text = run_cli_capture(&["jbotci", "vlatai", input], false);
        assert_eq!(text.status, CliStatus::Success, "{input}");
        assert_eq!(
            text.stdout,
            format!("valsi: {input}\nstatus: valid\ncategory: hesitation\nphonemes: {phonemes}\n")
        );
        let json = run_cli_capture(&["jbotci", "vlatai", "--format", "json", input], false);
        assert_eq!(json.status, CliStatus::Success, "{input}");
        let value: serde_json::Value = serde_json::from_str(&json.stdout).expect("valid JSON");
        assert_eq!(
            value[0]["classification"],
            serde_json::json!({
                "category": "hesitation", "phonemes": phonemes,
            }),
            "{input}"
        );
        assert_eq!(
            value[0]["word"],
            serde_json::json!([
                {"Hesitation": {"phonemes": phonemes, "span": span}},
            ]),
            "{input}"
        );
    }

    let input = "mi y klama";
    let text = run_cli_capture(&["jbotci", "vlatai", input], false);
    assert_eq!(text.status, CliStatus::Failure);
    assert!(text.stdout.contains("words: (mi [hesitation y] kláma)\n"));
    let json = run_cli_capture(&["jbotci", "vlatai", "--format", "json", input], false);
    assert_eq!(json.status, CliStatus::Failure);
    let value: serde_json::Value = serde_json::from_str(&json.stdout).expect("valid JSON");
    assert_eq!(value[0]["status"], "not-single-word");
    let words = value[0]["words"].as_array().expect("lexical units");
    assert_eq!(words.len(), 3);
    assert_eq!(
        words[1],
        serde_json::json!({
            "Hesitation": {"phonemes": "y", "span": [3, 4]},
        })
    );

    let ascii_hesitation = run_cli_capture(
        &[
            "jbotci",
            "vlatai",
            "--ascii",
            "--format",
            "json",
            "mi y klama",
        ],
        false,
    );
    assert_eq!(ascii_hesitation.status, CliStatus::Failure);
    let ascii_value: serde_json::Value =
        serde_json::from_str(&ascii_hesitation.stdout).expect("valid JSON");
    assert_eq!(
        ascii_value[0]["words"][1],
        serde_json::json!({"Hesitation": {"phonemes": "y", "span": [3, 4]}})
    );
    assert_eq!(
        ascii_value[0]["words"][2]["PlainWord"]["Gismu"]["phonemes"],
        "klama"
    );

    for input in ["y y", "y.y"] {
        let text = run_cli_capture(&["jbotci", "vlatai", input], false);
        assert_eq!(text.status, CliStatus::Failure, "{input}");
        assert!(
            text.stdout
                .contains("words: ([hesitation y] [hesitation y])\n")
        );
        let json = run_cli_capture(&["jbotci", "vlatai", "--format", "json", input], false);
        let value: serde_json::Value = serde_json::from_str(&json.stdout).expect("valid JSON");
        assert_eq!(
            value[0]["words"],
            serde_json::json!([
                {"Hesitation": {"phonemes": "y", "span": [0, 1]}},
                {"Hesitation": {"phonemes": "y", "span": [2, 3]}},
            ]),
            "{input}"
        );
    }

    // In another orthography, each hesitation in the word list has the
    // letters that the phonemes line gives for the same hesitation alone.
    let phonemes_line = |orthography: &str, input: &str| -> String {
        let alone = run_cli_capture(
            &["jbotci", "vlatai", "--orthography", orthography, input],
            false,
        );
        assert_eq!(alone.status, CliStatus::Success, "{orthography} {input}");
        alone
            .stdout
            .lines()
            .find_map(|line| line.strip_prefix("phonemes: "))
            .expect("phonemes line")
            .to_owned()
    };
    let words_line = |orthography: &str, input: &str| -> String {
        let list = run_cli_capture(
            &["jbotci", "vlatai", "--orthography", orthography, input],
            false,
        );
        assert_eq!(list.status, CliStatus::Failure, "{orthography} {input}");
        list.stdout
            .lines()
            .find(|line| line.starts_with("words: "))
            .expect("words line")
            .to_owned()
    };
    assert_eq!(
        words_line("cyrillic", "mi y klama"),
        "words: (ми [hesitation ъ] кла\u{301}ма)"
    );
    assert_eq!(phonemes_line("zbalermorna", "y"), "\u{eda5}");
    for orthography in ["cyrillic", "zbalermorna"] {
        let y = phonemes_line(orthography, "y");
        let yyy = phonemes_line(orthography, "yyy");
        let klama = phonemes_line(orthography, "klama");
        let mi = phonemes_line(orthography, "mi");
        assert_eq!(
            words_line(orthography, "mi y klama"),
            format!("words: ({mi} [hesitation {y}] {klama})"),
            "{orthography}"
        );
        assert_eq!(
            words_line(orthography, "y klama"),
            format!("words: ([hesitation {y}] {klama})"),
            "{orthography}"
        );
        assert_eq!(
            words_line(orthography, "yyy klama"),
            format!("words: ([hesitation {yyy}] {klama})"),
            "{orthography}"
        );
        for input in ["y y", "y.y"] {
            assert_eq!(
                words_line(orthography, input),
                format!("words: ([hesitation {y}] [hesitation {y}])"),
                "{orthography} {input}"
            );
        }
        // `y bu` stays one lerfu word.
        let y_bu = run_cli_capture(
            &["jbotci", "vlatai", "--orthography", orthography, "y bu"],
            false,
        );
        assert_eq!(y_bu.status, CliStatus::Success, "{orthography}");
        assert!(
            y_bu.stdout.contains("category: lerfu-word\n"),
            "{orthography}: {}",
            y_bu.stdout
        );
        assert!(
            !y_bu.stdout.contains("hesitation"),
            "{orthography}: {}",
            y_bu.stdout
        );
    }
    assert_eq!(phonemes_line("cyrillic", "y bu"), "ъ бу");

    let by = "y'y";
    let text = run_cli_capture(&["jbotci", "vlatai", by], false);
    assert_eq!(text.status, CliStatus::Success);
    assert!(
        text.stdout
            .contains("category: cmavo\nphonemes: y'y\nselma'o: BY\n")
    );
    let json = run_cli_capture(&["jbotci", "vlatai", "--format", "json", by], false);
    assert_eq!(json.status, CliStatus::Success);
    let value: serde_json::Value = serde_json::from_str(&json.stdout).expect("valid JSON");
    assert_eq!(value[0]["classification"]["category"], "cmavo");
    assert_eq!(value[0]["classification"]["selmaho"], "BY");
    assert_eq!(value[0]["word"][0]["PlainWord"]["Cmavo"]["phonemes"], by);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlatai_joins_only_y_followed_by_bu_in_the_raw_reader() {
    for (input, y, y_span, bu_span) in [
        ("ybu", "y", [0, 1], [1, 3]),
        ("y bu", "y", [0, 1], [2, 4]),
        ("y,bu", "y", [0, 1], [2, 4]),
        ("yyybu", "yyy", [0, 3], [3, 5]),
    ] {
        let text = run_cli_capture(&["jbotci", "vlatai", input], false);
        assert_eq!(text.status, CliStatus::Success, "{input}");
        assert!(
            text.stdout.contains(&format!(
                "category: lerfu-word\nphonemes: {y} bu\nselma'o: BY\n"
            )),
            "{input}"
        );
        let json = run_cli_capture(&["jbotci", "vlatai", "--format", "json", input], false);
        assert_eq!(json.status, CliStatus::Success, "{input}");
        let value: serde_json::Value = serde_json::from_str(&json.stdout).expect("valid JSON");
        assert_eq!(
            value[0]["classification"],
            serde_json::json!({
                "category": "lerfu-word", "phonemes": format!("{y} bu"), "selmaho": "BY",
            }),
            "{input}"
        );
        assert_eq!(
            value[0]["word"],
            serde_json::json!([{
                "LerfuWord": {
                    "base": {"PlainWord": {"Cmavo": {"phonemes": y, "span": y_span}}},
                    "bu": {"Cmavo": {"phonemes": "bu", "span": bu_span}},
                },
            }]),
            "{input}"
        );
        let ascii_json = run_cli_capture(
            &["jbotci", "vlatai", "--ascii", "--format", "json", input],
            false,
        );
        assert_eq!(ascii_json.status, CliStatus::Success, "{input}");
        let ascii_value: serde_json::Value =
            serde_json::from_str(&ascii_json.stdout).expect("valid JSON");
        assert_eq!(ascii_value[0]["word"], value[0]["word"], "{input}");
    }

    for (input, bracket_words, count) in [
        (".abu", "(.a bu)", 2),
        ("lo'ai y bu le'ai", "(lo'aĭ [.y bu] le'aĭ)", 3),
    ] {
        let text = run_cli_capture(&["jbotci", "vlatai", input], false);
        assert_eq!(text.status, CliStatus::Failure, "{input}");
        assert!(
            text.stdout.contains(&format!("words: {bracket_words}\n")),
            "{}",
            text.stdout
        );
        let json = run_cli_capture(&["jbotci", "vlatai", "--format", "json", input], false);
        assert_eq!(json.status, CliStatus::Failure, "{input}");
        let value: serde_json::Value = serde_json::from_str(&json.stdout).expect("valid JSON");
        let words = value[0]["words"].as_array().expect("lexical units");
        assert_eq!(words.len(), count, "{input}");
        if count == 2 {
            assert_eq!(words[0]["PlainWord"]["Cmavo"]["phonemes"], "a");
            assert_eq!(words[1]["PlainWord"]["Cmavo"]["phonemes"], "bu");
        } else {
            assert_eq!(words[0]["PlainWord"]["Cmavo"]["phonemes"], "lo'aĭ");
            assert_eq!(words[1]["LerfuWord"]["bu"]["Cmavo"]["phonemes"], "bu");
            assert_eq!(words[2]["PlainWord"]["Cmavo"]["phonemes"], "le'aĭ");
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_finds_y_letter_and_hesitation_entries() {
    for (input, label) in [
        ("ybu", "ybu | by: officialdata | bu-letteral"),
        ("y'y", "y'y | by: officialdata | cmavo: BY2"),
        ("y", "y | by: officialdata | cmavo: Y"),
    ] {
        let run = run_cli_capture(&["jbotci", "vlacku", "--valsi", input], false);
        assert_eq!(run.status, CliStatus::Success, "{input}");
        assert!(run.stdout.contains(label), "{}", run.stdout);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn parses_benchmark_before_and_after_subcommand() {
    let before_cli = Cli::try_parse_from(["jbotci", "--benchmark", "3", "vlasei", "coi"])
        .expect("benchmark before subcommand");
    assert_eq!(before_cli.benchmark.map(NonZeroUsize::get), Some(3));
    assert!(matches!(before_cli.command, Command::Vlasei(_)));

    let after_cli = Cli::try_parse_from(["jbotci", "vlasei", "--benchmark", "4", "coi"])
        .expect("benchmark after subcommand");
    assert_eq!(after_cli.benchmark.map(NonZeroUsize::get), Some(4));
    assert!(matches!(after_cli.command, Command::Vlasei(_)));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn rejects_zero_benchmark_iterations() {
    let error = Cli::try_parse_from(["jbotci", "vlasei", "--benchmark", "0", "coi"])
        .expect_err("zero benchmark iteration count is rejected");
    assert_eq!(error.kind(), ErrorKind::ValueValidation);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn tool_vlacku_semantic_uses_supplied_embedding_context_error() {
    let mut context =
        ToolExecutionContext::embedding_search_unavailable("cached embedding load failed".into());
    let output = run_tool_vlacku_with_context(
        ToolVlackuRequest {
            mode: ToolVlackuMode::Meaning,
            query: "goer".to_owned(),
            count: Some(1),
            word_types: Vec::new(),
            min_votes: None,
            min_similarity: None,
            decompose_lujvo: true,
            show_etymology: false,
        },
        &mut context,
    )
    .expect("tool output");

    assert_eq!(output.status, ToolStatus::InvalidInput);
    assert!(output.stdout.is_empty());
    assert_eq!(output.stderr, "vlacku: cached embedding load failed\n");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn tool_vlacku_rejects_blank_queries_without_a_contract_panic() {
    for query in ["", "   "] {
        let error = run_tool_vlacku(ToolVlackuRequest {
            mode: ToolVlackuMode::Word,
            query: query.to_owned(),
            count: Some(1),
            word_types: Vec::new(),
            min_votes: None,
            min_similarity: None,
            decompose_lujvo: true,
            show_etymology: false,
        })
        .expect_err("blank input is a tool error");
        assert!(error.to_string().contains("query must not be empty"));
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn tool_vlacku_punctuation_only_query_reports_invalid_input_status() {
    let output = run_tool_vlacku(ToolVlackuRequest {
        mode: ToolVlackuMode::Word,
        query: "!!!".to_owned(),
        count: Some(1),
        word_types: Vec::new(),
        min_votes: None,
        min_similarity: None,
        decompose_lujvo: true,
        show_etymology: false,
    })
    .expect("tool output");

    assert_eq!(output.status, ToolStatus::InvalidInput);
    assert!(output.stdout.is_empty());
    assert_eq!(
        output.stderr,
        format!("vlacku: {INVALID_LOJBAN_WORD_MESSAGE_PREFIX}!!!\n")
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn tool_vlacku_invalid_word_with_entry_outputs_card_and_warning() {
    let output = run_tool_vlacku(ToolVlackuRequest {
        mode: ToolVlackuMode::Word,
        query: "fa'onai".to_owned(),
        count: Some(1),
        word_types: Vec::new(),
        min_votes: None,
        min_similarity: None,
        decompose_lujvo: true,
        show_etymology: false,
    })
    .expect("tool output");

    assert_eq!(output.status, ToolStatus::Success);
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 output");
    assert!(stdout.contains("1. fa'onai"), "{stdout}");
    assert!(
        stdout.contains(INVALID_LOJBAN_WORD_CARD_MESSAGE),
        "{stdout}"
    );
    assert!(!stdout.contains("decomposition:"), "{stdout}");
    assert_eq!(
        output.stderr,
        format!("vlacku: {INVALID_LOJBAN_WORD_MESSAGE_PREFIX}fa'onai\n")
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn tool_jvozba_entry_with_no_form_names_that_cause() {
    for (mode, second) in [
        (ToolJvozbaMode::Lujvo, "zei"),
        (ToolJvozbaMode::Cmevla, "zei"),
        (ToolJvozbaMode::Lujvo, "abu zei sance"),
        (ToolJvozbaMode::Cmevla, "abu zei sance"),
    ] {
        let error = run_tool_jvozba(ToolJvozbaRequest {
            mode,
            parts: vec![
                ToolJvozbaPart {
                    kind: ToolJvozbaPartKind::Word,
                    value: "klama".to_owned(),
                },
                ToolJvozbaPart {
                    kind: ToolJvozbaPartKind::Word,
                    value: second.to_owned(),
                },
            ],
        })
        .expect_err("an entry with no form cannot build");
        let message = error.to_string();
        assert!(
            message.contains(&format!(
                "The dictionary word `{second}` gives no form that can end a word, so jvozba cannot use it."
            )),
            "{message}"
        );
        assert!(!message.contains("No rafsi available"), "{message}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn tool_vlacku_missing_card_after_a_stream_modifier_shows_no_class() {
    let output = run_tool_vlacku(ToolVlackuRequest {
        mode: ToolVlackuMode::Word,
        query: "blable fa'o".to_owned(),
        count: Some(1),
        word_types: Vec::new(),
        min_votes: None,
        min_similarity: None,
        decompose_lujvo: false,
        show_etymology: false,
    })
    .expect("tool output");
    assert_eq!(output.status, ToolStatus::ValidMissing);
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 output");
    assert!(stdout.starts_with("1. blable\n"), "{stdout}");
    assert!(stdout.contains("    not in dictionary"), "{stdout}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn tool_cukta_semantic_uses_supplied_embedding_context_error() {
    let mut context =
        ToolExecutionContext::embedding_search_unavailable("cached embedding load failed".into());
    let output = run_tool_cukta_with_context(
        ToolCuktaRequest {
            mode: ToolCuktaMode::Meaning,
            query: Some("goer".to_owned()),
            count: Some(1),
            search_result_kinds: Vec::new(),
            format: ToolCuktaFormat::Markdown,
            orthography: jbotci_cli::Orthography::Latin,
        },
        &mut context,
    )
    .expect("tool output");

    assert_eq!(output.status, ToolStatus::InvalidInput);
    assert!(output.stdout.is_empty());
    assert_eq!(output.stderr, "cached embedding load failed\n");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn tool_cukta_section_output_uses_plain_links() {
    let output = jbotci_cli::run_tool_cukta(ToolCuktaRequest {
        mode: ToolCuktaMode::Section,
        query: Some("9.6".to_owned()),
        count: None,
        search_result_kinds: Vec::new(),
        format: ToolCuktaFormat::Markdown,
        orthography: jbotci_cli::Orthography::Latin,
    })
    .expect("tool output");

    assert_eq!(output.status, ToolStatus::Success);
    assert!(output.stderr.is_empty(), "{}", output.stderr);
    let stdout = String::from_utf8(output.stdout).expect("cukta Markdown should be UTF-8");
    assert!(!stdout.contains("]("), "{stdout}");
    assert!(!stdout.contains("Parse"), "{stdout}");
    assert!(stdout.contains("| mi | viska | do | sepi'o |"), "{stdout}");
}

/// `cukta --orthography` writes the Lojban text of a section in the chosen
/// orthography. The table of contents and search results stay Latin, and the
/// raw source format rejects the option.
#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_orthography_converts_book_lojban_only() {
    let latin = run_cli_capture(&["jbotci", "cukta", "--section", "9.6"], false);
    assert_eq!(latin.status, CliStatus::Success);
    assert!(
        latin.stdout.contains("| mi | viska | do |"),
        "{}",
        latin.stdout
    );
    let cyrillic = run_cli_capture(
        &[
            "jbotci",
            "cukta",
            "--orthography",
            "cyrillic",
            "--section",
            "9.6",
        ],
        false,
    );
    assert_eq!(cyrillic.status, CliStatus::Success);
    assert!(
        cyrillic.stdout.contains("| ми | виска | до |"),
        "{}",
        cyrillic.stdout
    );
    assert!(!cyrillic.stdout.contains("viska"), "{}", cyrillic.stdout);
    for args in [
        &["--toc"][..],
        &["--valsi", "klama"][..],
        &["--format", "html", "--toc"][..],
    ] {
        let latin = run_cli_capture(&[&["jbotci", "cukta"][..], args].concat(), false);
        let zbalermorna = run_cli_capture(
            &[
                &["jbotci", "cukta", "--orthography", "zbalermorna"][..],
                args,
            ]
            .concat(),
            false,
        );
        // Two failures would also print the same text, so each run must
        // succeed and print something before the outputs are compared.
        for run in [&latin, &zbalermorna] {
            assert_eq!(run.status, CliStatus::Success, "{args:?}: {}", run.stderr);
            assert!(!run.stdout.is_empty(), "{args:?}");
        }
        assert_eq!(zbalermorna.stdout, latin.stdout, "{args:?}");
    }
    assert_gentufa_error_contains(
        &[
            "jbotci",
            "cukta",
            "--format",
            "raw",
            "--orthography",
            "cyrillic",
            "--section",
            "9.6",
        ],
        "`--orthography cyrillic` is only supported with `--format markdown` or `--format html`",
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn benchmark_repeats_stdout_and_reports_success_metrics() {
    let once = run_cli_capture(&["jbotci", "vlasei", "--format", "brackets", "coi"], false);
    assert_eq!(once.status, CliStatus::Success);
    assert!(once.stderr.is_empty());

    let benchmark = run_cli_capture(
        &[
            "jbotci",
            "vlasei",
            "--benchmark",
            "2",
            "--format",
            "brackets",
            "coi",
        ],
        false,
    );
    assert_eq!(benchmark.status, CliStatus::Success);
    assert_eq!(benchmark.stdout, format!("{}{}", once.stdout, once.stdout));
    assert_benchmark_report_contains(
        &benchmark.stderr,
        "iterations: 2",
        "statuses: success=2 failure=0 valid-missing=0 invalid-input=0",
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn benchmark_continues_failure_statuses_and_appends_metrics_after_stderr() {
    let once = run_cli_capture(&["jbotci", "vlasei", "aa"], false);
    assert_eq!(once.status, CliStatus::Failure);
    assert!(!once.stderr.is_empty());

    let benchmark = run_cli_capture(&["jbotci", "vlasei", "--benchmark", "2", "aa"], false);
    assert_eq!(benchmark.status, CliStatus::Failure);
    let benchmark_start = benchmark
        .stderr
        .rfind("benchmark:\n")
        .expect("benchmark report");
    assert_eq!(
        &benchmark.stderr[..benchmark_start],
        format!("{}{}", once.stderr, once.stderr)
    );
    assert_benchmark_report_contains(
        &benchmark.stderr[benchmark_start..],
        "iterations: 2",
        "statuses: success=0 failure=2 valid-missing=0 invalid-input=0",
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn benchmark_rejects_unsupported_commands() {
    let cli = Cli::try_parse_from(["jbotci", "jvozba", "--benchmark", "2", "lojbo", "bangu"])
        .expect("benchmark flag parses globally");
    let error = run_cli(cli, &mut Vec::new(), &mut Vec::new(), false)
        .expect_err("benchmark rejects unsupported command");
    assert!(
        error
            .to_string()
            .contains("only supported with vlasei, gentufa, vlacku, and cukta")
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn parses_vlacku_primary_name_and_dict_alias() {
    let Command::Vlacku(primary_input) =
        Cli::try_parse_from(["jbotci", "vlacku", "--valsi", "klama"])
            .expect("primary vlacku command")
            .command
    else {
        panic!("expected vlacku command");
    };
    assert_eq!(primary_input.requests, vec![VlackuRequest::valsi("klama")]);
    assert_eq!(primary_input.places, CliPlaces::Index);

    let Command::Vlacku(alias_input) =
        Cli::try_parse_from(["jbotci", "dict", "--places", "raw", "--rafsi", "kla"])
            .expect("dict alias command")
            .command
    else {
        panic!("expected vlacku command");
    };
    assert_eq!(alias_input.requests, vec![VlackuRequest::rafsi("kla")]);
    assert_eq!(alias_input.places, CliPlaces::Raw);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn parses_jvozba_command() {
    let Command::Jvozba(input) =
        Cli::try_parse_from(["jbotci", "jvozba", "--cmevla", "lojbo", "--rafsi", "bau"])
            .expect("jvozba command")
            .command
    else {
        panic!("expected jvozba command");
    };
    assert!(input.cmevla);
    assert_eq!(
        input.sources,
        vec![
            JvozbaSourceInput::Word("lojbo".to_owned()),
            JvozbaSourceInput::FixedRafsi("bau".to_owned()),
        ]
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn parses_jvozba_word_and_rafsi_order() {
    let Command::Jvozba(input) = Cli::try_parse_from([
        "jbotci", "jvozba", "--rafsi", "jbo", "bangu", "--rafsi", "bau",
    ])
    .expect("jvozba command")
    .command
    else {
        panic!("expected jvozba command");
    };
    assert_eq!(
        input.sources,
        vec![
            JvozbaSourceInput::FixedRafsi("jbo".to_owned()),
            JvozbaSourceInput::Word("bangu".to_owned()),
            JvozbaSourceInput::FixedRafsi("bau".to_owned()),
        ]
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn parses_gimfihi_command_and_apostrophe_alias() {
    let Command::Gimfihi(primary_input) = Cli::try_parse_from([
        "jbotci",
        "gimfihi",
        "--preset",
        "1995",
        "--source",
        "eng::ekspekt",
    ])
    .expect("gimfihi command")
    .command
    else {
        panic!("expected gimfihi command");
    };
    assert_eq!(primary_input.preset.as_deref(), Some("1995"));
    assert_eq!(
        primary_input.sources,
        vec![GimfihiSourceInput {
            language: "eng".to_owned(),
            explicit_weight: None,
            word: "ekspekt".to_owned(),
            ipa: None,
        }]
    );

    let Command::Gimfihi(alias_input) =
        Cli::try_parse_from(["jbotci", "gimfi'i", "--source", "eng:1:ekspekt"])
            .expect("gimfi'i alias command")
            .command
    else {
        panic!("expected gimfihi command");
    };
    assert_eq!(alias_input.preset, None);
    assert_eq!(
        alias_input.sources,
        vec![GimfihiSourceInput {
            language: "eng".to_owned(),
            explicit_weight: Some(1),
            word: "ekspekt".to_owned(),
            ipa: None,
        }]
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_rejects_old_spellings() {
    assert!(Cli::try_parse_from(["jbotci", "gimfihe"]).is_err());
    assert!(Cli::try_parse_from(["jbotci", "gimfi'e"]).is_err());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_parameter_defaults_match_phonetic_crate_and_help_lists_every_knob() {
    let defaults = jbotci_phonetic::AlineParameters::default();
    let Command::Gimfihi(input) =
        Cli::try_parse_from(["jbotci", "gimfihi", "--source", "eng:1:klama"])
            .expect("gimfihi defaults")
            .command
    else {
        panic!("expected gimfihi command");
    };
    assert_eq!(input.scorer, GimfihiCliScorer::Classic);
    assert_eq!(input.c_sub, defaults.c_sub);
    assert_eq!(input.c_exp, defaults.c_exp);
    assert_eq!(input.c_skip, defaults.c_skip);
    assert_eq!(input.c_vwl, defaults.c_vwl);
    assert_eq!(input.c_flank, defaults.c_flank);
    assert_eq!(input.normalizer, GimfihiCliNormalizer::SourceSide);
    assert!(input.saliences.is_empty());

    let help = Cli::command()
        .find_subcommand_mut("gimfihi")
        .expect("gimfihi subcommand")
        .render_long_help()
        .to_string();
    assert!(help.contains("narrow phonetic IPA"));
    assert!(help.contains("supported inventory"));
    for knob in [
        "--scorer",
        "--c-sub",
        "--c-exp",
        "--c-skip",
        "--c-vwl",
        "--c-flank",
        "--normalizer",
        "--salience",
    ] {
        assert!(help.contains(knob), "missing {knob} in {help}");
    }
    for default_text in [
        "default: classic",
        "default: 35",
        "default: 45",
        "default: -10",
        "default: 10",
        "default: 0",
        "default: source-side",
        "manner=50",
        "long=1",
    ] {
        assert!(
            help.contains(default_text),
            "missing {default_text} in {help}"
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_rejects_invalid_scorer_salience_and_nonfinite_coefficient_by_name() {
    let scorer_error = Cli::try_parse_from([
        "jbotci",
        "gimfihi",
        "--scorer",
        "mystery",
        "--source",
        "eng:1:klama",
    ])
    .expect_err("unknown scorer");
    assert!(scorer_error.to_string().contains("scorer"));

    let salience_error = Cli::try_parse_from([
        "jbotci",
        "gimfihi",
        "--salience",
        "mystery=5",
        "--source",
        "eng:1:klama",
    ])
    .expect_err("unknown salience");
    assert!(salience_error.to_string().contains("mystery"));

    let cli = Cli::try_parse_from([
        "jbotci",
        "gimfihi",
        "--c-sub",
        "NaN",
        "--source",
        "eng:1:klama",
    ])
    .expect("clap accepts an f64 spelling");
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let error = run_cli(cli, &mut stdout, &mut stderr, false).expect_err("nonfinite c-sub");
    assert!(error.to_string().contains("c-sub"), "{error}");

    let tool_error = run_tool_gimfihi(
        ToolGimfihiRequest {
            sources: vec![ToolGimfihiSource {
                language: "eng".to_owned(),
                word: "klama".to_owned(),
                weight: Some(1),
            }],
            scorer: ToolGimfihiScorer::Phonetic,
            c_sub: f64::INFINITY,
            ..ToolGimfihiRequest::default()
        },
        GimfihiSourceWordKind::Ipa,
    )
    .expect_err("typed tool rejects nonfinite c-sub");
    assert!(tool_error.to_string().contains("c-sub"), "{tool_error}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn unfinished_gimfihi_source_exits_with_status_two() {
    let language_message = |language: &str| {
        format!(
            "Invalid source language {language:?}. Use a nonempty code without spaces, such as old-english."
        )
    };
    let empty_language = language_message("");
    let spaced_language = language_message("old english");
    let cases = [
        ("", "expected LANG:WORD or LANG:WEIGHT:WORD"),
        (":", empty_language.as_str()),
        ("::", empty_language.as_str()),
        (":5:", empty_language.as_str()),
        (":5:kat", empty_language.as_str()),
        ("Old English:5:kat", spaced_language.as_str()),
    ];
    for (source, expected) in cases {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_jbotci"))
            .args(["gimfihi", "--count", "1", "--source", source])
            .output()
            .expect("run gimfihi");
        let stderr = String::from_utf8(output.stderr.clone()).expect("stderr is UTF-8");
        let stdout = String::from_utf8(output.stdout.clone()).expect("stdout is UTF-8");
        assert_eq!(output.status.code(), Some(2), "{source:?}: {stderr}");
        assert!(stderr.contains(expected), "{source:?}: {stderr}");
        assert!(stdout.is_empty(), "{source:?}: {stdout}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn unfinished_gimfihi_tool_source_names_the_language() {
    let language_message = |language: &str| {
        format!(
            "Invalid source language {language:?}. Use a nonempty code without spaces, such as old-english."
        )
    };
    let bad = run_tool_gimfihi(
        ToolGimfihiRequest {
            sources: vec![ToolGimfihiSource {
                language: "Old\tEnglish".to_owned(),
                word: "kæt".to_owned(),
                weight: Some(5),
            }],
            count: Some(1),
            check_collisions: ToolCollisionScope::None,
            ..ToolGimfihiRequest::default()
        },
        GimfihiSourceWordKind::Ipa,
    )
    .expect_err("a spaced code is refused before scoring");
    assert!(
        bad.to_string().contains(&language_message("old\tenglish")),
        "{bad}"
    );

    let good = run_tool_gimfihi(
        ToolGimfihiRequest {
            sources: vec![ToolGimfihiSource {
                language: " ENG ".to_owned(),
                word: "kæt".to_owned(),
                weight: Some(5),
            }],
            count: Some(1),
            check_collisions: ToolCollisionScope::None,
            format: ToolGimfihiFormat::Json,
            ..ToolGimfihiRequest::default()
        },
        GimfihiSourceWordKind::Ipa,
    )
    .expect("spaced english resolves");
    assert_eq!(good.status, ToolStatus::Success);
    let output: GimfihiOutput =
        serde_json::from_str(good.stdout_text().expect("utf-8")).expect("json");
    assert_eq!(output.resolved_sources.len(), 1);
    assert_eq!(output.resolved_sources[0].language, "eng");
    assert_eq!(output.resolved_sources[0].weight, 5);
    assert_eq!(output.resolved_sources[0].word, "kat");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_cli_and_mcp_bridge_produce_identical_phonetic_ranking() {
    let cli = run_cli_capture(
        &[
            "jbotci",
            "gimfihi",
            "--scorer",
            "phonetic",
            "--c-vwl",
            "8",
            "--source",
            "src:700:[qalma]",
            "--source",
            "support:300:[alma]",
            "--shape",
            "cvccv",
            "--check-collisions",
            "none",
            "--count",
            "5",
            "--format",
            "json",
        ],
        false,
    );
    assert_eq!(cli.status, CliStatus::Success);
    let cli_output: GimfihiOutput =
        serde_json::from_str(&cli.stdout).expect("typed CLI gimfihi output");

    let tool_output = run_tool_gimfihi(
        ToolGimfihiRequest {
            sources: vec![
                ToolGimfihiSource {
                    language: "src".to_owned(),
                    word: "qalma".to_owned(),
                    weight: Some(700),
                },
                ToolGimfihiSource {
                    language: "support".to_owned(),
                    word: "alma".to_owned(),
                    weight: Some(300),
                },
            ],
            scorer: ToolGimfihiScorer::Phonetic,
            c_vwl: 8.0,
            shapes: vec!["cvccv".to_owned()],
            check_collisions: ToolCollisionScope::None,
            count: Some(5),
            format: ToolGimfihiFormat::Json,
            ..ToolGimfihiRequest::default()
        },
        GimfihiSourceWordKind::Ipa,
    )
    .expect("MCP bridge output");
    assert_eq!(tool_output.status, ToolStatus::Success);
    let mcp_output: GimfihiOutput =
        serde_json::from_str(tool_output.stdout_text().expect("MCP bridge UTF-8 output"))
            .expect("typed MCP gimfihi output");

    assert_eq!(
        cli_output
            .candidates
            .iter()
            .map(|candidate| candidate.word.as_str())
            .collect::<Vec<_>>(),
        mcp_output
            .candidates
            .iter()
            .map(|candidate| candidate.word.as_str())
            .collect::<Vec<_>>()
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn parses_vlacku_mixed_repeated_request_order() {
    let Command::Vlacku(input) = Cli::try_parse_from([
        "jbotci",
        "vlacku",
        "--valsi",
        "a",
        "--rafsi",
        "bau",
        "--valsi",
        "klama",
        "--lujvo",
        "mivyselbai",
    ])
    .expect("mixed vlacku requests")
    .command
    else {
        panic!("expected vlacku command");
    };

    assert_eq!(
        input.requests,
        vec![
            VlackuRequest::valsi("a"),
            VlackuRequest::rafsi("bau"),
            VlackuRequest::valsi("klama"),
            VlackuRequest::lujvo("mivyselbai"),
        ]
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn parses_embedding_setup_precomputed_policy_and_validation_skip() {
    let Command::Setup(input) = Cli::try_parse_from([
        "jbotci",
        "setup",
        "--embedding",
        "--use-precomputed",
        "always",
        "--skip-validation",
        "--report-json",
        "setup-report.json",
        "--protect-index-dir",
        "other-index",
        "--protect-index-dir",
        "third-index",
    ])
    .expect("setup command")
    .command
    else {
        panic!("expected setup command");
    };

    assert_eq!(input.use_precomputed, CliUsePrecomputed::Always);
    assert!(input.skip_validation);
    assert_eq!(input.report_json, Some(PathBuf::from("setup-report.json")));
    assert_eq!(
        input.protected_index_dirs,
        [PathBuf::from("other-index"), PathBuf::from("third-index")]
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn rejects_removed_vlacku_min_match_switch() {
    let error = Cli::try_parse_from(["jbotci", "vlacku", "--min-match", "80", "--valsi", "klama"])
        .expect_err("min-match is no longer accepted");
    assert_eq!(error.kind(), ErrorKind::UnknownArgument);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn rejects_removed_embedding_index_switches() {
    let vlacku_error = Cli::try_parse_from(["jbotci", "vlacku", "--index", "--valsi", "klama"])
        .expect_err("vlacku index is no longer accepted");
    assert_eq!(vlacku_error.kind(), ErrorKind::UnknownArgument);

    let cukta_error = Cli::try_parse_from(["jbotci", "cukta", "--index"])
        .expect_err("cukta index is no longer accepted");
    assert_eq!(cukta_error.kind(), ErrorKind::UnknownArgument);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn rejects_removed_camxes_switches() {
    for args in [
        ["jbotci", "vlasei", "--camxes", "coi"],
        ["jbotci", "gentufa", "--camxes", "coi"],
    ] {
        let error = Cli::try_parse_from(args).expect_err("camxes flag is no longer accepted");
        assert_eq!(error.kind(), ErrorKind::UnknownArgument);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_positional_query_uses_semantic_search() {
    let run = run_cli_capture_with_embedding_dirs(
        &["jbotci", "vlacku", "going somewhere"],
        false,
        &unique_embedding_test_path("vlacku-query-model-missing"),
        &unique_embedding_test_path("vlacku-query-index-missing"),
    );
    assert_eq!(run.status, CliStatus::InvalidInput);
    assert!(run.stderr.contains("jbotci setup --embedding"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn rejects_blank_vlacku_positional_queries() {
    for query in ["", "   "] {
        let cli = Cli::try_parse_from(["jbotci", "vlacku", query]).expect("blank query parses");
        let error = run_cli(cli, &mut Vec::new(), &mut Vec::new(), false)
            .expect_err("blank positional query is invalid");
        assert!(error.to_string().contains("query text must be non-empty"));
    }
    for flag in ["--valsi", "--rafsi", "--lujvo", "--sound"] {
        let cli = Cli::try_parse_from(["jbotci", "vlacku", flag, "   "])
            .expect("blank flag value parses");
        assert!(
            run_cli(cli, &mut Vec::new(), &mut Vec::new(), false).is_err(),
            "{flag}"
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn rejects_vlacku_sound_exclusive_combinations() {
    let cli = Cli::try_parse_from(["jbotci", "vlacku", "--sound", "klama", "--valsi", "klama"])
        .expect("sound combination parses");
    let error = run_cli(cli, &mut Vec::new(), &mut Vec::new(), false)
        .expect_err("sound cannot combine with exact modes");
    assert!(error.to_string().contains("cannot be combined"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn rejects_vlacku_min_similarity_outside_sound_mode() {
    let cli = Cli::try_parse_from([
        "jbotci",
        "vlacku",
        "--min-similarity",
        "80",
        "--valsi",
        "klama",
    ])
    .expect("min-similarity with valsi parses");
    let error = run_cli(cli, &mut Vec::new(), &mut Vec::new(), false)
        .expect_err("min-similarity is sound-only");
    assert!(error.to_string().contains("only valid with `--sound`"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn stable_cli_omits_gerna() {
    assert!(Cli::try_parse_from(["jbotci", "gerna"]).is_err());
    let help = Cli::command().render_long_help().to_string();
    assert!(!help.contains("gerna"));
    assert!(!help.contains("grammar"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn unfinished_dialect_feature_exits_with_status_one() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_jbotci"))
        .args(["gentufa", "--dialect", "(+)", "mi klama"])
        .output()
        .expect("run gentufa");
    let stderr = String::from_utf8(output.stderr.clone()).expect("stderr is UTF-8");
    let stdout = String::from_utf8(output.stdout.clone()).expect("stdout is UTF-8");
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("Expected a feature name after + or -."),
        "{stderr}"
    );
    assert!(stdout.is_empty(), "{stdout}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn parses_gentufa_formats_and_flags() {
    let Command::Gentufa(default_input) = Cli::try_parse_from(["jbotci", "gentufa", "coi"])
        .expect("default gentufa")
        .command
    else {
        panic!("expected gentufa command")
    };
    assert_eq!(default_input.format, GentufaFormat::Brackets);

    let Command::Gentufa(brackets_input) =
        Cli::try_parse_from(["jbotci", "gentufa", "--format", "brackets", "coi"])
            .expect("format brackets")
            .command
    else {
        panic!("expected gentufa command")
    };
    assert_eq!(brackets_input.format, GentufaFormat::Brackets);

    let Command::Gentufa(raw_input) =
        Cli::try_parse_from(["jbotci", "gentufa", "--format", "raw", "--show-defs", "coi"])
            .expect("raw with show-defs parses")
            .command
    else {
        panic!("expected gentufa command")
    };
    assert_eq!(raw_input.format, GentufaFormat::Raw);
    assert!(raw_input.show_defs);

    let Command::Gentufa(tree_input) =
        Cli::try_parse_from(["jbotci", "gentufa", "--format", "tree", "coi"])
            .expect("tree parses")
            .command
    else {
        panic!("expected gentufa command")
    };
    assert_eq!(tree_input.format, GentufaFormat::Tree);

    let Command::Gentufa(defs_input) =
        Cli::try_parse_from(["jbotci", "gentufa", "--show-defs", "coi"])
            .expect("show-defs flag")
            .command
    else {
        panic!("expected gentufa command")
    };
    assert!(defs_input.show_defs);

    let Command::Gentufa(dialect_input) = Cli::try_parse_from([
        "jbotci",
        "gentufa",
        "--dialect",
        "(+UNRESTRICTED-FREE)",
        "coi",
    ])
    .expect("dialect flag parses")
    .command
    else {
        panic!("expected gentufa command")
    };
    assert!(
        dialect_input
            .dialect_definition()
            .expect("dialect definition")
            .features
            .contains(&DialectFeature::UnrestrictedFree)
    );

    let Command::Gentufa(bare_dialect_input) =
        Cli::try_parse_from(["jbotci", "gentufa", "--dialect", "case-insensitive", "coi"])
            .expect("bare dialect name parses")
            .command
    else {
        panic!("expected gentufa command")
    };
    assert!(
        bare_dialect_input
            .dialect_definition()
            .expect("bare dialect definition")
            .features
            .contains(&DialectFeature::CaseInsensitive)
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn parses_vlasei_formats_and_rejects_unknown_values() {
    let Command::Vlasei(default_input) = Cli::try_parse_from(["jbotci", "vlasei", "coi"])
        .expect("default vlasei")
        .command
    else {
        panic!("expected vlasei command")
    };
    assert_eq!(default_input.format, VlaseiFormat::Brackets);

    let Command::Vlasei(json_input) =
        Cli::try_parse_from(["jbotci", "vlasei", "--format", "json", "coi"])
            .expect("vlasei json")
            .command
    else {
        panic!("expected vlasei command")
    };
    assert_eq!(json_input.format, VlaseiFormat::Json);

    let Command::Vlasei(raw_input) =
        Cli::try_parse_from(["jbotci", "vlasei", "--format", "raw", "coi"])
            .expect("vlasei raw")
            .command
    else {
        panic!("expected vlasei command")
    };
    assert_eq!(raw_input.format, VlaseiFormat::Raw);

    let Command::Vlasei(alias_input) =
        Cli::try_parse_from(["jbotci", "vlasei", "--format", "djeisone", "coi"])
            .expect("vlasei format alias")
            .command
    else {
        panic!("expected vlasei command")
    };
    assert_eq!(alias_input.format, VlaseiFormat::Json);

    let Command::Vlasei(brackets_input) =
        Cli::try_parse_from(["jbotci", "vlasei", "--format", "brackets", "coi"])
            .expect("vlasei brackets")
            .command
    else {
        panic!("expected vlasei command")
    };
    assert_eq!(brackets_input.format, VlaseiFormat::Brackets);

    let Command::Vlasei(tree_input) =
        Cli::try_parse_from(["jbotci", "vlasei", "--format", "tree", "coi"])
            .expect("vlasei tree")
            .command
    else {
        panic!("expected vlasei command")
    };
    assert_eq!(tree_input.format, VlaseiFormat::Tree);

    let Command::Vlasei(ipa_input) =
        Cli::try_parse_from(["jbotci", "vlasei", "--format", "ipa", "coi"])
            .expect("vlasei IPA")
            .command
    else {
        panic!("expected vlasei command")
    };
    assert_eq!(ipa_input.format, VlaseiFormat::Ipa);

    let Command::Vlasei(bare_dialect_input) =
        Cli::try_parse_from(["jbotci", "vlasei", "--dialect", "case-insensitive", "coi"])
            .expect("bare vlasei dialect")
            .command
    else {
        panic!("expected vlasei command")
    };
    assert!(
        bare_dialect_input
            .dialect_definition()
            .expect("bare vlasei dialect definition")
            .features
            .contains(&DialectFeature::CaseInsensitive)
    );

    assert_eq!(
        Cli::try_parse_from(["jbotci", "vlasei", "--format", "xml", "coi"])
            .expect_err("unknown vlasei format")
            .kind(),
        ErrorKind::InvalidValue
    );
    assert_eq!(
        Cli::try_parse_from(["jbotci", "vlasei", "--termoha", "json", "coi"])
            .expect_err("old vlasei format option")
            .kind(),
        ErrorKind::UnknownArgument
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn parses_color_policy_values() {
    let default_cli = Cli::try_parse_from(["jbotci", "gentufa", "coi"]).expect("default color");
    assert_eq!(default_cli.color, concolor_clap::ColorChoice::Auto);
    let Command::Gentufa(default_input) = default_cli.command else {
        panic!("expected gentufa command");
    };
    assert!(!default_input.ascii);
    assert!(!default_input.detailed_errors);
    assert_eq!(default_input.error_context, 1);

    let bare_cli =
        Cli::try_parse_from(["jbotci", "gentufa", "--color", "coi"]).expect("bare color");
    assert_eq!(bare_cli.color, concolor_clap::ColorChoice::Always);

    let always_cli =
        Cli::try_parse_from(["jbotci", "gentufa", "--color=always", "coi"]).expect("always color");
    assert_eq!(always_cli.color, concolor_clap::ColorChoice::Always);

    let never_cli =
        Cli::try_parse_from(["jbotci", "gentufa", "--color=never", "coi"]).expect("never color");
    assert_eq!(never_cli.color, concolor_clap::ColorChoice::Never);

    let detailed_cli = Cli::try_parse_from(["jbotci", "gentufa", "--detailed-errors", "coi"])
        .expect("detailed errors");
    let Command::Gentufa(detailed_input) = detailed_cli.command else {
        panic!("expected gentufa command");
    };
    assert!(detailed_input.detailed_errors);

    let context_cli = Cli::try_parse_from(["jbotci", "gentufa", "--error-context", "3", "coi"])
        .expect("error context");
    let Command::Gentufa(context_input) = context_cli.command else {
        panic!("expected gentufa command");
    };
    assert_eq!(context_input.error_context, 3);

    let ascii_cli =
        Cli::try_parse_from(["jbotci", "gentufa", "--ascii", "coi"]).expect("ascii flag");
    let Command::Gentufa(ascii_input) = ascii_cli.command else {
        panic!("expected gentufa command");
    };
    assert!(ascii_input.ascii);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn parses_trace_options_and_aliases() {
    let cli = Cli::try_parse_from([
        "jbotci",
        "gentufa",
        "--trace-phase",
        "all",
        "--trace-limit",
        "7",
        "--trace=sumti:3",
        "mi",
        "klama",
    ])
    .expect("trace options");
    let Command::Gentufa(input) = cli.command else {
        panic!("expected gentufa command")
    };
    assert_eq!(input.trace_phase, Some(CliTracePhase::All));
    assert_eq!(input.trace_limit, Some(7));
    let trace = input.trace.expect("syntax trace");
    assert_eq!(trace.level, TraceLevel::All);
    assert_eq!(trace.filter.expect("named filter").name, "sumti");
    assert_eq!(input.text, vec!["mi".to_owned(), "klama".to_owned()]);

    let alias_cli = Cli::try_parse_from(["jbotci", "vlasei", "--plivei=2", "coi"]).expect("alias");
    let Command::Vlasei(input) = alias_cli.command else {
        panic!("expected vlasei command")
    };
    let trace = input.trace.expect("morphology trace");
    assert_eq!(trace.level, TraceLevel::Detailed);
    assert!(trace.filter.is_none());
    assert_eq!(input.text, vec!["coi".to_owned()]);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn empty_trace_value_is_an_argument_error() {
    for command in ["gentufa", "vlasei"] {
        for flag in ["--trace=", "--plivei="] {
            for text in [None, Some("mi")] {
                let args = ["jbotci", command, flag].into_iter().chain(text);
                let error = Cli::try_parse_from(args).expect_err("empty trace value");
                assert_eq!(error.kind(), ErrorKind::ValueValidation);
                assert!(error.to_string().contains("empty value"), "{error}");
            }
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn malformed_trace_specs_are_argument_errors() {
    // `Some(level)` is the level text that must fail. `None` is a bad specification.
    // A bare word such as `sumti` is a filter name, so a non-digit level is the text
    // after `:`, or a bare sign that reaches the level parser.
    let rows: &[(&str, Option<&str>)] = &[
        ("+3", Some("+3")),
        ("sumti:+3", Some("+3")),
        ("-3", Some("-3")),
        ("sumti:-3", Some("-3")),
        ("-1", Some("-1")),
        ("sumti:-1", Some("-1")),
        ("0", Some("0")),
        ("sumti:0", Some("0")),
        ("5", Some("5")),
        ("sumti:5", Some("5")),
        ("256", Some("256")),
        ("sumti:256", Some("256")),
        ("100000000000000000000", Some("100000000000000000000")),
        ("sumti:100000000000000000000", Some("100000000000000000000")),
        ("+", Some("+")),
        ("sumti:+", Some("+")),
        ("-", Some("-")),
        ("sumti:-", Some("-")),
        ("sumti:a", Some("a")),
        ("5:6:7", Some("6:7")),
        ("sumti:3:4", Some("3:4")),
        // A named level keeps a space in the level text.
        // `--trace=sumti: 3` has a leading space. `--trace=sumti:3 ` has a
        // trailing space.
        // A bare ` 3` or `3 ` is a filter name. Those inputs are rows in
        // `explicit_trace_filter_must_exist_in_the_command_and_phase`.
        ("sumti: 3", Some(" 3")),
        ("sumti:3 ", Some("3 ")),
        ("", None),
        (":", None),
        (":3", None),
        ("sumti:", None),
    ];
    for (spec, level) in rows {
        let flag = format!("--trace={spec}");
        let error =
            Cli::try_parse_from(["jbotci", "gentufa", flag.as_str(), "mi klama"]).expect_err(spec);
        assert_eq!(error.kind(), ErrorKind::ValueValidation, "{spec}: {error}");
        assert_eq!(error.exit_code(), 2, "{spec}: {error}");
        let message = error.to_string();
        assert!(
            !message.contains("unavailable") && !message.contains("trace filter"),
            "{spec}: {message}"
        );
        match level {
            Some(level) => {
                let expected = format!("invalid trace level `{level}`. Use a level from 1 to 4");
                assert!(message.contains(&expected), "{spec}: {message}");
            }
            None => {
                assert!(
                    message.contains("invalid trace specification"),
                    "{spec}: {message}"
                );
                if spec.is_empty() {
                    assert!(message.contains("empty value"), "{spec}: {message}");
                } else {
                    assert!(
                        message.contains(&format!("invalid trace specification `{spec}`")),
                        "{spec}: {message}"
                    );
                }
            }
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn named_trace_specs_parse_with_default_level_three() {
    use jbotci_diagnostics::TraceEntryPoint::{RecoveredMorphology, Syntax};

    for filter in jbotci_syntax::SYNTAX_TRACE_FILTERS
        .iter()
        .chain(jbotci_morphology::MORPHOLOGY_TRACE_FILTERS.iter())
    {
        let name = filter.name;
        if !filter
            .entry_points
            .iter()
            .any(|entry| matches!(entry, Syntax | RecoveredMorphology))
        {
            continue;
        }
        let spec = format!("--trace={name}");
        let cli = Cli::try_parse_from(["jbotci", "gentufa", &spec]).expect("named trace");
        let Command::Gentufa(input) = cli.command else {
            panic!("expected gentufa command")
        };
        let trace = input.trace.expect("trace options");
        assert_eq!(trace.level, TraceLevel::All, "{name}");
        assert_eq!(trace.filter.expect("named filter").name, name);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn primitive_trace_filters_record_events() {
    run_on_normal_stack(|| {
        for (name, marker, source) in [
            ("token", "tok token @", "mi klama"),
            ("rewind", "<- rewind @", "mi klama"),
            ("save", "save save @", "mi klama"),
            (
                "CMEVLA",
                "CMEVLA @",
                "ganai la djan. nanmu ginai la djeimyz. ninmu",
            ),
            ("SELBRI WORD", "SELBRI WORD @", "mi klama"),
        ] {
            let implicit_spec = format!("--trace={name}");
            let implicit = run_cli_capture(&["jbotci", "gentufa", &implicit_spec, source], false);
            let explicit_spec = format!("--trace={name}:4");
            let explicit = run_cli_capture(&["jbotci", "gentufa", &explicit_spec, source], false);
            assert_eq!(implicit.status, CliStatus::Success);
            assert_eq!(implicit.stdout, explicit.stdout);
            assert_eq!(implicit.stderr, explicit.stderr);
            assert!(implicit.stderr.contains(marker), "{}", implicit.stderr);
            let lower_spec = format!("--trace={name}:3");
            let lower = run_cli_capture(&["jbotci", "gentufa", &lower_spec, source], false);
            assert_eq!(lower.status, CliStatus::Success);
            assert_eq!(
                lower.stderr, implicit.stderr,
                "matching events bypass the level gate"
            );
        }
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_trace_help_explains_attempt_selection() {
    let help = Cli::try_parse_from(["jbotci", "gentufa", "--help"]).expect_err("help");
    assert_eq!(help.kind(), ErrorKind::DisplayHelp);
    let help = help
        .to_string()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert_in_order(
        &help,
        &[
            "A bare --trace traces at level 1.",
            "Use --trace=N to set a level or --trace=NAME[:N] to select a filter.",
            "Use --trace-list to list filters for the selected phase.",
            "Each report describes one parse attempt. Reports are never merged.",
            "If either step fails without interruption, a new segmentation attempt with recovery supplies the report.",
            "The syntax report can come from the strict parse, a retry, or a recovery trial.",
            "For the full rules, see SyntaxRecoveryParseAttempt in the Rust API source.",
            "https://github.com/int19h/jbotci/blob/main/crates/jbotci-syntax/src/lib.rs",
            "If parsing stops on cancellation, the CLI exits without writing a trace.",
        ],
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_trace_help_explains_attempt_selection() {
    let help = Cli::try_parse_from(["jbotci", "vlasei", "--help"]).expect_err("help");
    assert_eq!(help.kind(), ErrorKind::DisplayHelp);
    let help = help
        .to_string()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert_in_order(
        &help,
        &[
            "Use --trace=N to set a level or --trace=NAME[:N] to select a filter.",
            "Each report describes one parse attempt. Reports are never merged.",
            "If strict segmentation and dialect application succeed, the strict attempt supplies the report.",
            "If either step fails without interruption, a new segmentation attempt with recovery supplies the report.",
            "If parsing stops on cancellation, the CLI exits without writing a trace.",
        ],
    );
    assert!(!help.contains("SyntaxRecoveryParseAttempt"), "{help}");
    assert!(!help.contains("syntax report"), "{help}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_list_prints_known_filters() {
    use jbotci_diagnostics::TraceEntryPoint::{RecoveredMorphology, Syntax};

    for (command, phase, entries, headers) in [
        ("gentufa", None, [Syntax].as_slice(), ["syntax:"].as_slice()),
        (
            "gentufa",
            Some("morphology"),
            &[RecoveredMorphology],
            &["morphology:"],
        ),
        (
            "gentufa",
            Some("all"),
            &[RecoveredMorphology, Syntax],
            &["morphology:", "syntax:"],
        ),
        ("vlasei", None, &[RecoveredMorphology], &["morphology:"]),
        (
            "vlasei",
            Some("all"),
            &[RecoveredMorphology],
            &["morphology:"],
        ),
    ] {
        let mut args = vec!["jbotci", command, "--trace-list"];
        if let Some(phase) = phase {
            args.extend(["--trace-phase", phase]);
        }
        let run = run_cli_capture(&args, false);
        assert_eq!(run.status, CliStatus::Success, "{args:?}");
        assert!(run.stderr.is_empty(), "{args:?}");
        let actual_headers: Vec<_> = run
            .stdout
            .lines()
            .filter(|line| !line.starts_with("- "))
            .collect();
        assert_eq!(actual_headers, headers, "{args:?}");
        let actual: std::collections::BTreeSet<_> = run
            .stdout
            .lines()
            .filter_map(|line| line.strip_prefix("- "))
            .collect();
        let expected: std::collections::BTreeSet<_> = jbotci_syntax::SYNTAX_TRACE_FILTERS
            .iter()
            .chain(jbotci_morphology::MORPHOLOGY_TRACE_FILTERS.iter())
            .filter(|filter| {
                entries
                    .iter()
                    .any(|entry| filter.entry_points.contains(entry))
            })
            .map(|filter| filter.name)
            .collect();
        assert_eq!(actual, expected, "{args:?}");
        for unavailable in ["morphology display", "display segment", "CMAVO prefix"] {
            assert!(!actual.contains(unavailable), "{args:?}");
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn bare_trace_leaves_following_words_as_input_text() {
    run_on_normal_stack(|| {
        for (command, phase, word, event) in [
            ("gentufa", None, "doi", "-> text @"),
            ("vlasei", None, "doi", "-- CMAVO @ 0..3: doi"),
            ("vlasei", None, "cu", "-- CMAVO @ 0..2: cu"),
            ("vlasei", None, "sumti", "-- GISMU @ 0..5: sumti"),
            ("gentufa", Some("morphology"), "doi", "-- CMAVO @ 0..3: doi"),
            ("gentufa", Some("morphology"), "cu", "-- CMAVO @ 0..2: cu"),
            ("gentufa", None, "GISMU", "1 │ GISMU"),
        ] {
            let mut args = vec!["jbotci", command];
            if let Some(phase) = phase {
                args.extend(["--trace-phase", phase]);
            }
            let mut explicit = args.clone();
            explicit.extend(["--trace=1", word]);
            for flag in ["--trace", "--plivei"] {
                let mut bare = args.clone();
                bare.extend([flag, word]);
                let cli = Cli::try_parse_from(&bare).expect("trace flag and positional text");
                let (trace, text) = match cli.command {
                    Command::Gentufa(input) => (input.trace, input.text),
                    Command::Vlasei(input) => (input.trace, input.text),
                    _ => panic!("expected trace command"),
                };
                assert_eq!(text, [word], "{bare:?}");
                let trace = trace.expect("bare trace");
                assert_eq!(trace.level, TraceLevel::Top);
                assert!(trace.filter.is_none());
                let actual = run_cli_capture_with_stdin(&bare, "mi klama");
                let expected = run_cli_capture_with_stdin(&explicit, "mi klama");
                assert_eq!(actual.status, expected.status, "{args:?}");
                assert_eq!(actual.stdout, expected.stdout, "{args:?}");
                assert_eq!(actual.stderr, expected.stderr, "{args:?}");
                assert!(actual.stderr.contains(event), "{args:?}: {}", actual.stderr);
            }
        }
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn named_trace_with_equals_uses_stdin_without_positional_text() {
    run_on_normal_stack(|| {
        let args = ["jbotci", "gentufa", "--trace=doi"];
        let empty = run_cli_capture_with_stdin(&args, "");
        assert_eq!(empty.status, CliStatus::Success);
        assert_eq!(empty.stdout, "\n");
        assert!(empty.stderr.contains("!! doi @ 0..0: expected doi"));

        let source = "mi klama";
        let piped = run_cli_capture_with_stdin(&args, source);
        let explicit = run_cli_capture(&["jbotci", "gentufa", "--trace=doi", source], false);
        assert_eq!(piped.status, CliStatus::Success);
        assert_eq!(piped.stdout, explicit.stdout);
        assert_eq!(piped.stderr, explicit.stderr);
        assert!(piped.stderr.contains("!! doi @ 0..2: expected doi"));

        let morphology =
            run_cli_capture_with_stdin(&["jbotci", "vlasei", "--plivei=CMAVO:1"], "doi");
        assert_eq!(morphology.stdout, "doĭ\n");
        assert!(morphology.stderr.contains("-- CMAVO @ 0..3: doi"));
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn explicit_trace_filter_must_exist_in_the_command_and_phase() {
    for (command, phase, flag, name, effective_phase) in [
        ("gentufa", None, "--trace=GISMU", "GISMU", "syntax"),
        ("gentufa", None, "--trace=argument:3", "argument", "syntax"),
        (
            "gentufa",
            Some("morphology"),
            "--trace=doi",
            "doi",
            "morphology",
        ),
        (
            "gentufa",
            Some("morphology"),
            "--trace=cu",
            "cu",
            "morphology",
        ),
        ("vlasei", None, "--trace=doi", "doi", "morphology"),
        ("vlasei", None, "--trace=cu", "cu", "morphology"),
        ("vlasei", Some("all"), "--plivei=sumti:3", "sumti", "all"),
        (
            "vlasei",
            None,
            "--trace=morphology display",
            "morphology display",
            "morphology",
        ),
        // A bare value with a leading or trailing space is a filter name.
        // ` 3` has a leading space. `3 ` has a trailing space.
        // These rows fail as unknown filters. They are not trace levels.
        ("gentufa", None, "--trace= 3", " 3", "syntax"),
        ("gentufa", None, "--trace=3 ", "3 ", "syntax"),
    ] {
        let mut args = vec!["jbotci", command, flag];
        if let Some(phase) = phase {
            args.extend(["--trace-phase", phase]);
        }
        let cli = Cli::try_parse_from(&args).expect("filter syntax parses");
        let mut output = Vec::new();
        let mut stderr = Vec::new();
        let error = run_cli_with_stdin_and_width(
            cli,
            &mut output,
            &mut stderr,
            CliColorPolicy::same(false),
            DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            "mi klama",
        )
        .expect_err("unavailable filter");
        let message = error.to_string();
        assert!(
            message.contains(&format!("trace filter `{name}`")),
            "{message}"
        );
        assert!(
            message.contains(&format!("for `{command}` in the {effective_phase} phase")),
            "{message}"
        );
        assert!(message.contains("--trace-list"), "{message}");
        assert!(output.is_empty());
        assert!(stderr.is_empty());
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_context_flags_require_trace_or_trace_list() {
    let list_with_filter = [
        "jbotci",
        "gentufa",
        "--trace-list",
        "--trace=sumti:3",
        "coi",
    ];
    let cases = [
        (
            ["jbotci", "gentufa", "--trace-phase", "syntax", "coi"].as_slice(),
            "`--trace-phase` requires `--trace` or `--trace-list`",
        ),
        (
            ["jbotci", "gentufa", "--trace-limit", "3", "coi"].as_slice(),
            "`--trace-limit` requires `--trace`",
        ),
        (
            ["jbotci", "gentufa", "--trace", "--trace-limit", "0", "coi"].as_slice(),
            "--trace-limit must be greater than 0",
        ),
        (
            list_with_filter.as_slice(),
            "`--trace-list` cannot be combined with `--trace`",
        ),
    ];
    for (args, message) in cases {
        let cli = Cli::try_parse_from(args).expect("trace context parses");
        let error = run_cli(cli, &mut Vec::new(), &mut Vec::new(), false)
            .expect_err("trace context rejected");
        assert!(error.to_string().contains(message), "{error}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_phase_is_validated_for_command() {
    let cli = Cli::try_parse_from([
        "jbotci",
        "vlasei",
        "--trace-phase",
        "syntax",
        "--trace",
        "coi",
    ])
    .expect("vlasei trace parses");
    let error = run_cli(cli, &mut Vec::new(), &mut Vec::new(), false)
        .expect_err("syntax trace rejected for vlasei");
    assert!(
        error
            .to_string()
            .contains("`--trace-phase syntax` is not supported with `vlasei`"),
        "{error}"
    );

    let cli = Cli::try_parse_from([
        "jbotci",
        "gentufa",
        "--trace-phase",
        "morphology",
        "--trace-list",
    ])
    .expect("trace list phase parses");
    let mut output = Vec::new();
    let mut error = Vec::new();
    let status = run_cli(cli, &mut output, &mut error, false).expect("trace list run");
    assert_eq!(status, CliStatus::Success);
    assert!(error.is_empty());
    let stdout = String::from_utf8(output).expect("stdout utf8");
    assert!(stdout.contains("morphology:"));
    assert!(!stdout.contains("syntax:"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn rejects_unknown_gentufa_format_and_word_kind_flag() {
    assert_eq!(
        Cli::try_parse_from(["jbotci", "gentufa", "--format", "xml", "coi"])
            .expect_err("unknown format")
            .kind(),
        ErrorKind::InvalidValue
    );
    assert_eq!(
        Cli::try_parse_from(["jbotci", "gentufa", "--format", "ipa", "coi"])
            .expect_err("IPA is only a vlasei format")
            .kind(),
        ErrorKind::InvalidValue
    );
    assert_eq!(
        Cli::try_parse_from(["jbotci", "gentufa", "--turtau", "raw", "coi"])
            .expect_err("old gentufa format option")
            .kind(),
        ErrorKind::UnknownArgument
    );
    assert_eq!(
        Cli::try_parse_from(["jbotci", "gentufa", "--wordKind", "coi"])
            .expect_err("wordKind is not supported")
            .kind(),
        ErrorKind::UnknownArgument
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn turtai_stays_a_hidden_alias_of_format() {
    // `--turtai` was the primary name of the format option before #1425. Each
    // subcommand declares its own format argument, so check the alias on each.
    let Command::Vlasei(vlasei_input) =
        Cli::try_parse_from(["jbotci", "vlasei", "--turtai", "json", "coi"])
            .expect("vlasei --turtai")
            .command
    else {
        panic!("expected vlasei command")
    };
    assert_eq!(vlasei_input.format, VlaseiFormat::Json);

    let Command::Vlatai(vlatai_input) =
        Cli::try_parse_from(["jbotci", "vlatai", "--turtai", "json", "coi"])
            .expect("vlatai --turtai")
            .command
    else {
        panic!("expected vlatai command")
    };
    assert_eq!(vlatai_input.format, VlataiFormat::Json);

    let Command::Gentufa(gentufa_input) =
        Cli::try_parse_from(["jbotci", "gentufa", "--turtai", "raw", "coi"])
            .expect("gentufa --turtai")
            .command
    else {
        panic!("expected gentufa command")
    };
    assert_eq!(gentufa_input.format, GentufaFormat::Raw);

    let Command::Cukta(cukta_input) =
        Cli::try_parse_from(["jbotci", "cukta", "--turtai", "html", "lojban"])
            .expect("cukta --turtai")
            .command
    else {
        panic!("expected cukta command")
    };
    assert_eq!(cukta_input.format, CuktaCliFormat::Html);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn sumti_places_stays_a_hidden_alias_of_places() {
    // `--sumti-places` was the name of the vlacku `--places` option before #1425.
    let Command::Vlacku(input) = Cli::try_parse_from([
        "jbotci",
        "vlacku",
        "--sumti-places",
        "raw",
        "--valsi",
        "klama",
    ])
    .expect("vlacku --sumti-places")
    .command
    else {
        panic!("expected vlacku command");
    };
    assert_eq!(input.places, CliPlaces::Raw);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vipcihe_stays_a_hidden_alias_of_tree() {
    let Command::Gentufa(input) =
        Cli::try_parse_from(["jbotci", "gentufa", "--format", "vipcihe", "coi"])
            .expect("vipcihe parses")
            .command
    else {
        panic!("expected gentufa command")
    };
    assert_eq!(input.format, GentufaFormat::Tree);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn help_shows_english_option_names_and_hides_lojban_aliases() {
    let help_for = |subcommand: &str| {
        let error =
            Cli::try_parse_from(["jbotci", subcommand, "--help"]).expect_err("help is an error");
        assert_eq!(error.kind(), ErrorKind::DisplayHelp);
        error.to_string()
    };
    for subcommand in ["vlasei", "vlatai", "gentufa", "cukta"] {
        let help = help_for(subcommand);
        assert!(help.contains("--format"), "{subcommand} help: {help}");
        assert!(!help.contains("--turtai"), "{subcommand} help: {help}");
        assert!(!help.contains("vipcihe"), "{subcommand} help: {help}");
    }
    let vlacku_help = help_for("vlacku");
    assert!(
        vlacku_help.contains("--places"),
        "vlacku help: {vlacku_help}"
    );
    assert!(
        !vlacku_help.contains("--sumti-places"),
        "vlacku help: {vlacku_help}"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_help_lists_formats_and_brackets_flags() {
    let error = Cli::try_parse_from(["jbotci", "gentufa", "--help"]).expect_err("help");
    assert_eq!(error.kind(), ErrorKind::DisplayHelp);
    let help = error.to_string();
    assert!(help.contains("--format"));
    assert!(!help.contains("--turtai"));
    assert!(help.contains("brackets"));
    assert!(help.contains("mekso/gfm"));
    assert!(help.contains("mekso/mathml"));
    assert!(help.contains("Normalized words with TeX math in GitHub-flavored Markdown"));
    assert!(help.contains("Normalized words with MathML formulas, as an HTML fragment"));
    assert!(
        help.find("plain").expect("plain help") < help.find("mekso/gfm").expect("mekso/gfm help")
    );
    assert!(
        help.find("mekso/gfm").expect("mekso/gfm help")
            < help.find("mekso/mathml").expect("mekso/mathml help")
    );
    assert!(help.contains("blocks"));
    assert!(help.contains("tree"));
    assert!(!help.contains("vipcihe"));
    assert!(!help.contains("compact"));
    assert!(help.contains("raw"));
    assert!(help.contains("--show-defs"));
    assert!(!help.contains("--skicu"));
    assert!(!help.contains("--defs"));
    assert!(help.contains("--indent"));
    assert!(help.contains("--output-type"));
    assert!(help.contains("--output-file"));
    assert!(help.contains("--show-elided"));
    assert!(help.contains("--show-glosses"));
    assert!(help.contains("--no-compounds"));
    assert!(!help.contains("--show-compounds"));
    assert!(!help.contains("--wordKind"));
    assert!(!help.contains("--turtau"));
    assert!(!help.contains("--termoha"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_help_lists_restricted_formats() {
    let error = Cli::try_parse_from(["jbotci", "vlasei", "--help"]).expect_err("help");
    assert_eq!(error.kind(), ErrorKind::DisplayHelp);
    let help = error.to_string();
    assert!(help.contains("--format"));
    assert!(!help.contains("--turtai"));
    assert!(!help.contains("plain"));
    assert!(help.contains("brackets"));
    assert!(help.contains("tree"));
    assert!(help.contains("raw"));
    assert!(help.contains("ipa"));
    assert!(help.contains("json"));
    assert!(!help.contains("--turtau"));
    assert!(!help.contains("--termoha"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_default_output_shows_generated_brackets() {
    run_on_normal_stack(|| {
        let cli =
            Cli::try_parse_from(["jbotci", "gentufa", "mi", "klama"]).expect("gentufa default");
        let mut output = Vec::new();
        let mut error = Vec::new();
        run_cli(cli, &mut output, &mut error, false).expect("gentufa run");
        assert!(error.is_empty());
        let output = String::from_utf8(output).expect("utf8");
        assert_eq!(output.trim_end(), "(mi kláma)");
    });
}

const EMPTY_ERASURE_RAW: &str = "TextSyntax {\n    leading_nai: [],\n    leading_cmevla: [],\n    leading_indicators: [],\n    leading_free_modifiers: [],\n    leading_connective: None,\n    leading_i_statements: [],\n    paragraphs: None,\n}\n";

const EMPTY_ERASURE_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="68" height="56" viewBox="0 0 68 56" role="img"><title>jbotci gentufa generated syntax</title><style>
@font-face {
  font-family: "Noto Sans";
  src: url("https://cdn.jsdelivr.net/fontsource/fonts/noto-sans:vf@5.2.10/latin-wght-normal.woff2") format("woff2-variations");
  font-weight: 100 900;
  font-style: normal;
}
@font-face {
  font-family: "Noto Sans";
  src: url("https://cdn.jsdelivr.net/fontsource/fonts/noto-sans:vf@5.2.10/latin-wght-italic.woff2") format("woff2-variations");
  font-weight: 100 900;
  font-style: italic;
}
@font-face {
  font-family: "STIX Two Math";
  src: url("https://fonts.gstatic.com/s/stixtwomath/v12/pONg1hwwL_6M9EkZySr_yteUi1o.ttf") format("truetype");
  font-weight: 400;
  font-style: normal;
}
@font-face {
  font-family: "STIX Two Text";
  src: url("https://fonts.gstatic.com/s/stixtwotext/v18/YA9Gr02F12Xkf5whdwKf11l0jbKkeidMTtZ5Yihg2SOY.ttf") format("truetype");
  font-weight: 400;
  font-style: normal;
}
@font-face {
  font-family: "STIX Two Text";
  src: url("https://fonts.gstatic.com/s/stixtwotext/v18/YA9Gr02F12Xkf5whdwKf11l0jbKkeidMTtZ5YiiH3iOY.ttf") format("truetype");
  font-weight: 700;
  font-style: normal;
}</style><rect x="0" y="0" width="68" height="56" fill="#ffffff"/></svg>"##;

const EMPTY_ERASURE_PNG_BASE64: &str = "iVBORw0KGgoAAAANSUhEUgAAAIgAAABwCAYAAADFezgmAAABCklEQVR4nO3SAQ0AIBAAoZ+zf2W1gJcAMrDPM/CxBoIgJEFIgpAEIQlCEoQkCEkQkiAkQUiCkAQhCUIShCQISRCSICRBSIKQBCEJQhKEJAhJEJIgJEFIgpAEIQlCEoQkCEkQkiAkQUiCkAQhCUIShCQISRCSICRBSIKQBCEJQhKEJAhJEJIgJEFIgpAEIQlCEoQkCEkQkiAkQUiCkAQhCUIShCQISRCSICRBSIKQBCEJQhKEJAhJEJIgJEFIgpAEIQlCEoQkCEkQkiAkQUiCkAQhCUIShCQISRCSICRBSIKQBCEJQhKEJAhJEJIgJEFIgpAEIQlCEoQkCEkQkiAkQUiCkAQhCUIShHQBRQgE3zTiLRgAAAAASUVORK5CYII=";

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_plain_matches_bracket_words_without_structural_brackets() {
    let brackets = run_cli_capture(
        &[
            "jbotci",
            "gentufa",
            "--format",
            "brackets",
            "--show-elided",
            "mi klama lo zarci",
        ],
        false,
    );
    let plain = run_cli_capture(
        &[
            "jbotci",
            "gentufa",
            "--format",
            "plain",
            "--show-elided",
            "mi klama lo zarci",
        ],
        false,
    );

    assert_eq!(brackets.status, CliStatus::Success);
    assert_eq!(brackets.stdout, "(mi [kláma {lo zárci ku} vaŭ])\n");
    assert_eq!(plain.status, CliStatus::Success);
    assert_eq!(plain.stdout, "mi kláma lo zárci ku vaŭ\n");
    assert!(plain.stderr.is_empty(), "{}", plain.stderr);

    let parsed = Cli::try_parse_from(["jbotci", "gentufa", "--format", "plain", "coi"])
        .expect("plain format");
    let Command::Gentufa(input) = parsed.command else {
        panic!("expected gentufa command");
    };
    assert_eq!(input.format, GentufaFormat::Plain);
}

/// The MCP text of one gentufa request in the given format, with the CLI
/// defaults for everything that the request does not name.
#[requires(!text.is_empty())]
#[ensures(true)]
fn mcp_gentufa_bytes(text: &str, format: jbotci_cli::ToolGentufaFormat) -> Vec<u8> {
    let output = jbotci_cli::run_tool_gentufa(jbotci_cli::ToolGentufaRequest {
        text: text.to_owned(),
        format,
        dialect: None,
        show_defs: false,
        show_spans: false,
        show_refs: None,
        show_elided: false,
        show_glosses: false,
        show_compounds: true,
        decompose_lujvo: false,
        indent: None,
        orthography: Default::default(),
    })
    .expect("MCP gentufa output");
    assert_eq!(output.status, jbotci_cli::ToolStatus::Success, "{text}");
    output.stdout
}

/// CLI and MCP write the same mekso Markdown. A text without a formula reads
/// exactly like plain on both hosts, and literal dollars and backslashes in
/// a quotation are escaped next to a real formula (spec §3 and §7).
#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_mekso_matches_across_cli_and_mcp() {
    for (text, expected) in [
        ("li ci su'i vo pi'i mu du li cimu", None),
        ("mi klama lo zarci", Some("plain")),
        ("zoi gy. price $5 .gy cu jdima li re", None),
        ("zoi gy. a\\b .gy cu namcu li re", None),
    ] {
        let cli = run_success_bytes(&["jbotci", "gentufa", "--format", "mekso/gfm", text]);
        let mcp = mcp_gentufa_bytes(text, jbotci_cli::ToolGentufaFormat::MeksoGfm);
        assert_eq!(
            String::from_utf8_lossy(&cli),
            String::from_utf8_lossy(&mcp),
            "{text}"
        );
        if expected == Some("plain") {
            let plain = run_success_bytes(&["jbotci", "gentufa", "--format", "plain", text]);
            assert_eq!(cli, plain, "{text}");
            assert_eq!(
                mcp,
                mcp_gentufa_bytes(text, jbotci_cli::ToolGentufaFormat::Plain)
            );
        }
    }
    let price = String::from_utf8(run_success_bytes(&[
        "jbotci",
        "gentufa",
        "--format",
        "mekso/gfm",
        "zoi gy. price $5 .gy cu jdima li re",
    ]))
    .expect("UTF-8");
    assert!(
        price.contains("price \\$5") && price.ends_with("$`2`$\n"),
        "{price}"
    );
    let backslash = String::from_utf8(run_success_bytes(&[
        "jbotci",
        "gentufa",
        "--format",
        "mekso/gfm",
        "zoi gy. a\\b .gy cu namcu li re",
    ]))
    .expect("UTF-8");
    assert!(
        backslash.contains("a\\\\b") && backslash.ends_with("$`2`$\n"),
        "{backslash}"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_mekso_writes_exact_markdown_on_every_cli_path() {
    let expected = b"li $`(3+4) \\times 5`$ $`=`$ li $`35`$\n";
    for color in ["never", "always"] {
        let color = format!("--color={color}");
        assert_eq!(
            run_success_bytes(&[
                "jbotci",
                "gentufa",
                "--format",
                "mekso/gfm",
                "--mark-stress",
                "none",
                "--mark-glides",
                "none",
                color.as_str(),
                "li ci su'i vo pi'i mu du li cimu",
            ]),
            expected
        );
    }
    assert_eq!(
        run_success_bytes(&[
            "jbotci",
            "gentufa",
            "--format",
            "mekso/gfm",
            "--ascii",
            "su'e re"
        ]),
        b"$`\\le 2`$\n"
    );

    let path = unique_cli_output_path("gentufa-mekso-output", "txt");
    let _ = fs::remove_file(&path);
    let path_arg = path.to_string_lossy().into_owned();
    assert_eq!(
        run_success_bytes(&[
            "jbotci",
            "gentufa",
            "--format",
            "mekso/gfm",
            "--output-file",
            path_arg.as_str(),
            "pa re",
        ]),
        b""
    );
    assert_eq!(fs::read(&path).expect("mekso output file"), b"$`12`$\n");
    let _ = fs::remove_file(path);
}

const MATH_START: &str = r#"<math xmlns="http://www.w3.org/1998/Math/MathML" display="inline">"#;

/// `mekso/mathml` writes the words of `mekso/gfm` with each formula as
/// MathML. `--indent` sets the spaces per level (default 2, 0 writes each
/// formula on one line), on stdout, in an output file and in the MCP tool.
#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_mekso_mathml_follows_indent_on_cli_and_mcp() {
    let text = "li ci su'i vo pi'i mu du li cimu";
    let product = |indent: &str| {
        let line = |depth: usize, markup: &str| format!("{}{markup}\n", indent.repeat(depth));
        [
            format!("li {MATH_START}\n"),
            line(1, "<mrow>"),
            line(2, "<mrow>"),
            line(3, "<mo>(</mo>"),
            line(3, "<mrow><mn>3</mn><mo>+</mo><mn>4</mn></mrow>"),
            line(3, "<mo>)</mo>"),
            line(2, "</mrow>"),
            line(2, "<mo>×</mo>"),
            line(2, "<mn>5</mn>"),
            line(1, "</mrow>"),
            format!("</math> {MATH_START}\n"),
            line(1, "<mo>=</mo>"),
            format!("</math> li {MATH_START}\n"),
            line(1, "<mn>35</mn>"),
            "</math>\n".to_owned(),
        ]
        .concat()
    };
    let compact = format!(
        "li {MATH_START}<mrow><mrow><mo>(</mo><mrow><mn>3</mn><mo>+</mo><mn>4</mn></mrow><mo>)</mo></mrow><mo>×</mo><mn>5</mn></mrow></math> {MATH_START}<mo>=</mo></math> li {MATH_START}<mn>35</mn></math>\n"
    );
    for (indent, expected) in [
        (None, product("  ")),
        (Some(0), compact),
        (Some(4), product("    ")),
    ] {
        let indent_arg = indent.map(|spaces: usize| spaces.to_string());
        let mut args = vec!["jbotci", "gentufa", "--format", "mekso/mathml"];
        if let Some(indent) = indent_arg.as_deref() {
            args.extend(["--indent", indent]);
        }
        let mut stdout_args = args.clone();
        stdout_args.push(text);
        assert_eq!(
            String::from_utf8(run_success_bytes(&stdout_args)).expect("UTF-8"),
            expected,
            "{indent:?}"
        );

        let path = unique_cli_output_path(
            &format!(
                "gentufa-mekso-mathml-{}",
                indent_arg.as_deref().unwrap_or("default")
            ),
            "html",
        );
        let _ = fs::remove_file(&path);
        let path_arg = path.to_string_lossy().into_owned();
        let mut file_args = args.clone();
        file_args.extend(["--output-file", path_arg.as_str(), text]);
        assert_eq!(run_success_bytes(&file_args), b"", "{indent:?}");
        assert_eq!(
            fs::read_to_string(&path).expect("mekso/mathml output file"),
            expected,
            "{indent:?}"
        );
        let _ = fs::remove_file(path);

        let output = jbotci_cli::run_tool_gentufa(jbotci_cli::ToolGentufaRequest {
            text: text.to_owned(),
            format: jbotci_cli::ToolGentufaFormat::MeksoMathml,
            dialect: None,
            show_defs: false,
            show_spans: false,
            show_refs: None,
            show_elided: false,
            show_glosses: false,
            show_compounds: true,
            decompose_lujvo: false,
            indent: indent.map(|spaces| jbotci_output::Indentation::try_from(spaces).unwrap()),
            orthography: Default::default(),
        })
        .expect("MCP gentufa output");
        assert_eq!(output.status, jbotci_cli::ToolStatus::Success, "{indent:?}");
        assert_eq!(
            String::from_utf8(output.stdout).expect("UTF-8"),
            expected,
            "{indent:?}"
        );
    }
}

/// The words of `mekso/mathml` are HTML text, and so are the definitions
/// before them: the definitions are those of `plain` with `&`, `<` and `>`
/// escaped.
#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_mekso_mathml_escapes_words_and_definitions() {
    assert_eq!(
        String::from_utf8(run_success_bytes(&[
            "jbotci",
            "gentufa",
            "--format",
            "mekso/mathml",
            "--indent",
            "0",
            "zoi gy. a<b&c> .gy cu namcu li re",
        ]))
        .expect("UTF-8"),
        format!("zoĭ gy a&lt;b&amp;c&gt; gy cu námcu li {MATH_START}<mn>2</mn></math>\n")
    );

    let text = "mi'o klama";
    let run = |format: &str, show_defs: bool| {
        let mut args = vec!["jbotci", "gentufa", "--format", format];
        if show_defs {
            args.push("--show-defs");
        }
        args.push(text);
        String::from_utf8(run_success_bytes(&args)).expect("UTF-8")
    };
    let plain = run("plain", true);
    let plain_definitions = plain
        .strip_suffix(&run("plain", false))
        .expect("plain definitions come first");
    let mathml = run("mekso/mathml", true);
    let mathml_definitions = mathml
        .strip_suffix(&run("mekso/mathml", false))
        .expect("mekso/mathml definitions come first");
    assert!(
        plain_definitions.contains("author(s) & you"),
        "{plain_definitions}"
    );
    // As in `mekso/gfm`, one more line ending closes the definitions.
    let escaped = plain_definitions
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    assert_eq!(mathml_definitions, format!("{escaped}\n"));
}

/// Recovered input and elided terminators read as in `mekso/gfm`; only the
/// notation of the formulas differs. Both formats exit with status 1 and the
/// same diagnostics.
#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_mekso_mathml_keeps_recovery_and_elided_terminators() {
    let text = "xy re boi klama .i li re su'i";
    let x2 = format!("{MATH_START}<mi>x2</mi></math>");
    let two = format!("{MATH_START}<mn>2</mn></math>");
    for (show_elided, expected) in [
        (None, format!("{x2} boĭ kláma .i li {two} su'i ‼‼\n")),
        (
            Some("--show-elided"),
            format!("{x2} boĭ kláma vaŭ .i li {two} boĭ lo'o su'i ‼‼ vaŭ\n"),
        ),
    ] {
        let run = |format: &str| {
            let mut args = vec!["jbotci", "gentufa", "--format", format];
            if format == "mekso/mathml" {
                args.extend(["--indent", "0"]);
            }
            args.extend(show_elided);
            args.push(text);
            run_cli_capture(&args, false)
        };
        let mathml = run("mekso/mathml");
        let gfm = run("mekso/gfm");
        assert_eq!(mathml.status, CliStatus::Failure, "{show_elided:?}");
        assert_eq!(mathml.stdout, expected, "{show_elided:?}");
        assert_eq!(mathml.stderr, gfm.stderr, "{show_elided:?}");
        assert!(mathml.stderr.contains("syntax.incomplete-mekso"));
    }
}

/// Bare `mekso` is not a format, `--ascii` (ASCII TeX notation) has no
/// meaning for MathML, and `--indent` lays out only `mekso/mathml`.
#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_mekso_format_names_and_options_are_checked() {
    let error = Cli::try_parse_from(["jbotci", "gentufa", "--format", "mekso", "li re"])
        .expect_err("bare mekso is not a format");
    assert_eq!(error.kind(), ErrorKind::InvalidValue, "{error}");
    let error = error.to_string();
    assert!(
        error.contains("mekso/gfm") && error.contains("mekso/mathml"),
        "{error}"
    );
    assert_gentufa_error_contains(
        &[
            "jbotci",
            "gentufa",
            "--format",
            "mekso/mathml",
            "--ascii",
            "su'e re",
        ],
        "`--ascii` is not compatible with `--format mekso/mathml`",
    );
    assert_gentufa_error_contains(
        &[
            "jbotci",
            "gentufa",
            "--format",
            "mekso/gfm",
            "--indent",
            "2",
            "li re",
        ],
        "`--indent` is only supported with raw, JSON, tree, and mekso/mathml output",
    );
    // MCP has no `ascii` request field, so the option cannot reach MathML there.
    let error = serde_json::from_value::<jbotci_cli::ToolGentufaRequest>(serde_json::json!({
        "text": "su'e re",
        "format": "mekso/mathml",
        "ascii": true,
    }))
    .expect_err("MCP has no ascii field");
    assert!(
        error.to_string().contains("unknown field `ascii`"),
        "{error}"
    );
}

/// The Markdown tab of a formula popup in the web view shows exactly what
/// the CLI mekso output prints for that formula. The CLI output holds the
/// Markdown of every formula of the web view, in the same order, for valid
/// and recovered texts and with or without elided terminators.
#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_mekso_web_markdown_matches_the_cli_formulas() {
    let long = format!("li {}", vec!["pa"; 64].join(" su'i "));
    for text in [
        "li ci su'i vo pi'i mu du li cimu",
        "go li .abu bi'e pi'i vei xy. te'a re ve'o su'i by. bi'e pi'i xy. su'i cy. du li no gi li xy. du li vei va'a by. ku'e su'i ja vu'u fe'a vei by. bi'e te'a re vu'u vo bi'e pi'i .abu bi'e pi'i cy. ve'o ku'e ve'o fe'i re bi'e pi'i .abu",
        "zoi gy. price $5 .gy cu jdima li re",
        "li pa fe'i re",
        long.as_str(),
        "xy re boi klama .i li re su'i",
        "re boi xi ci boi xi vo prenu .i li re su'i",
    ] {
        for show_elided in [false, true] {
            let mut args = vec!["jbotci", "gentufa", "--format", "mekso/gfm"];
            if show_elided {
                args.push("--show-elided");
            }
            args.push(text);
            let cli = run_cli_capture(&args, false).stdout;
            let options = jbotci_web_core::GentufaWebOptions {
                show_elided,
                ..jbotci_web_core::GentufaWebOptions::default()
            };
            let jbotci_web_core::GentufaWebResult::Success(web) =
                jbotci_web_core::parse_gentufa_indexed_for_web(
                    &jbotci_source::IndexedSource::borrowed(text),
                    &options,
                )
            else {
                panic!("the web view parses {text}");
            };
            let presentation = web.mekso_presentation.expect("mekso view");
            let mut rest = cli.as_str();
            let mut formulas = 0;
            for run in &presentation.runs {
                if let bityzba::data!(jbotci_web_core::GentufaMeksoRun::Formula { markdown, .. }) =
                    run.as_data()
                {
                    let at = rest.find(markdown.as_str()).unwrap_or_else(|| {
                        panic!("{markdown:?} after {formulas} formulas in {cli:?} ({text})")
                    });
                    rest = &rest[at + markdown.len()..];
                    formulas += 1;
                }
            }
            assert!(formulas > 0, "{text}");
            // No formula of the CLI output is left over.
            assert!(!rest.contains('$'), "{rest:?} in {cli:?} ({text})");
        }
    }
}

/// A sumti before a broken clause renders as in the strict tree when the
/// text goes through recovery. The broken clause keeps plain's supplied
/// markers, its dangling operator and its error, with its number run as a
/// formula. Both formats exit with status 1 and the same diagnostics.
#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_mekso_recovery_keeps_the_strict_first_clause() {
    for (text, normal, elided) in [
        (
            "xy re boi klama .i li re su'i",
            "$`\\mathrm{x2}`$ boi klama .i li $`2`$ su'i ‼‼\n",
            "$`\\mathrm{x2}`$ boi klama vau .i li $`2`$ boi lo'o su'i ‼‼ vau\n",
        ),
        (
            "xy boi xi re boi klama .i li re su'i",
            "$`x_{2}`$ klama .i li $`2`$ su'i ‼‼\n",
            "$`x`$ boi xi $`2`$ boi klama vau .i li $`2`$ boi lo'o su'i ‼‼ vau\n",
        ),
        (
            "re boi xi ci boi xi vo prenu .i li re su'i",
            "$`2_{3_{4}}`$ prenu .i li $`2`$ su'i ‼‼\n",
            "$`2`$ boi xi $`3`$ boi xi $`4`$ boi prenu ku vau .i li $`2`$ boi lo'o su'i ‼‼ vau\n",
        ),
    ] {
        for (show_elided, expected) in [(None, normal), (Some("--show-elided"), elided)] {
            let run = |format: &str| {
                let mut args = vec![
                    "jbotci",
                    "gentufa",
                    "--format",
                    format,
                    "--mark-stress",
                    "none",
                    "--mark-glides",
                    "none",
                ];
                args.extend(show_elided);
                args.push(text);
                run_cli_capture(&args, false)
            };
            let mekso = run("mekso/gfm");
            let plain = run("plain");
            assert_eq!(mekso.status, CliStatus::Failure, "{text}");
            assert_eq!(plain.status, CliStatus::Failure, "{text}");
            assert_eq!(mekso.stdout, expected, "{text} {show_elided:?}");
            assert!(mekso.stderr.contains("syntax.incomplete-mekso"), "{text}");
            assert_eq!(mekso.stderr, plain.stderr, "{text}");
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_wordless_text_is_an_empty_line_in_text_formats() {
    run_on_normal_stack(|| {
        for source in ["", "y", "mi klama sa y"] {
            for format in ["brackets", "plain", "mekso/gfm", "mekso/mathml"] {
                let run =
                    run_cli_capture_with_stdin(&["jbotci", "gentufa", "--format", format], source);
                assert_eq!(run.status, CliStatus::Success, "{source:?} {format}");
                assert_eq!(run.stdout, "\n", "{source:?} {format}");
            }
        }
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_empty_erasure_has_exact_output_in_every_format() {
    run_on_normal_stack(|| {
        let source = "le broda sa le si";

        assert_eq!(run_success_bytes(&["jbotci", "gentufa", source]), b"\n");
        assert_eq!(
            run_success_bytes(&["jbotci", "gentufa", "--format", "brackets", source]),
            b"\n"
        );
        assert_eq!(
            run_success_bytes(&["jbotci", "gentufa", "--format", "tree", source]),
            b"Text {}\n"
        );
        assert_eq!(
            run_success_bytes(&["jbotci", "gentufa", "--format", "raw", source]),
            EMPTY_ERASURE_RAW.as_bytes()
        );
        assert_eq!(
            run_success_bytes(&["jbotci", "gentufa", "--format", "json", source]),
            b"{}\n"
        );
        assert_eq!(
            run_success_bytes(&["jbotci", "gentufa", "--format", "blocks", source]),
            EMPTY_ERASURE_SVG.as_bytes()
        );
        assert_eq!(
            run_success_bytes(&[
                "jbotci",
                "gentufa",
                "--format",
                "blocks",
                "--output-type",
                "png",
                source,
            ]),
            base64::engine::general_purpose::STANDARD
                .decode(EMPTY_ERASURE_PNG_BASE64)
                .expect("empty-text PNG expectation is valid base64")
        );
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_adjacent_empty_derivations_use_the_explicit_representation() {
    run_on_normal_stack(|| {
        for source in [
            "si",
            "sa",
            "su",
            "si si",
            "sa si",
            "le si   ",
            "le broda su",
        ] {
            assert_eq!(
                run_success_bytes(&["jbotci", "gentufa", source]),
                b"\n",
                "{source:?}"
            );
        }
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_su_preserves_niho_and_lu_boundaries_in_exact_output() {
    run_on_normal_stack(|| {
        for (args, expected_stdout) in [
            (
                [
                    "jbotci", "gentufa", "--format", "brackets", "mi", "klama", "ni'o", "do",
                    "tavla", "su", "do", "cusku",
                ]
                .as_slice(),
                "([mi kláma] [ni'o {do cúsku}])\n",
            ),
            (
                [
                    "jbotci", "gentufa", "--format", "brackets", "lu", "mi", "klama", "su", "do",
                    "cusku", "li'u",
                ]
                .as_slice(),
                "(lu [do cúsku] li'u)\n",
            ),
        ] {
            let cli = Cli::try_parse_from(args).expect("gentufa SU boundary input");
            let mut output = Vec::new();
            let mut error = Vec::new();
            run_cli(cli, &mut output, &mut error, false).expect("gentufa SU boundary run");

            assert!(error.is_empty());
            assert_eq!(
                String::from_utf8(output).expect("stdout utf8"),
                expected_stdout
            );
        }
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_mahoi_quotes_have_exact_bracket_output() {
    run_on_normal_stack(|| {
        for (args, expected_stdout) in [
            (
                ["jbotci", "gentufa", "--format", "brackets", "ma'oi", "ba"].as_slice(),
                "(ma'oĭ ba)\n",
            ),
            (
                ["jbotci", "gentufa", "--format", "brackets", "ma'oi", "pu"].as_slice(),
                "(ma'oĭ pu)\n",
            ),
            (
                [
                    "jbotci", "gentufa", "--format", "brackets", "mi", "cusku", "ma'oi", "ba",
                ]
                .as_slice(),
                "(mi [cúsku {ma'oĭ ba}])\n",
            ),
        ] {
            let run = run_cli_capture(args, false);
            assert_eq!(run.status, CliStatus::Success, "{args:?}");
            assert_eq!(run.stdout, expected_stdout, "{args:?}");
            // `ma'oi` is experimental syntax: a valid parse stays successful but
            // must still surface the experimental-cmavo warning on stderr.
            assert!(
                run.stderr.contains("syntax.warning.experimental-cmavo"),
                "{args:?}: {}",
                run.stderr
            );
            assert!(run.stderr.contains("ma'oi"), "{args:?}: {}", run.stderr);
        }
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_blocks_stdout_defaults_to_svg() {
    run_on_normal_stack(|| {
        let output = run_success_bytes(&["jbotci", "gentufa", "--format", "blocks", "mi", "klama"]);
        let svg = String::from_utf8(output).expect("SVG is UTF-8");
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains("<text"));
        assert!(svg.contains("@font-face"));
        assert!(!svg.ends_with('\n'));
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_blocks_svg_renders_composite_morphology_components() {
    run_on_normal_stack(|| {
        let quote = run_success_bytes(&[
            "jbotci",
            "gentufa",
            "--format",
            "blocks",
            "mi klama zoi gy house gy",
        ]);
        let quote = String::from_utf8(quote).expect("SVG is UTF-8");
        for text in ["mi", "kláma", "zoĭ", "gy", "house", "quote"] {
            assert!(
                quote.contains(&format!(">{text}</text>")),
                "{text}: {quote}"
            );
        }

        let compound = run_success_bytes(&[
            "jbotci",
            "gentufa",
            "--format",
            "blocks",
            "mi bakni zei kanla",
        ]);
        let compound = String::from_utf8(compound).expect("SVG is UTF-8");
        for text in ["mi", "bákni", "zeĭ", "kánla", "tanru unit"] {
            assert!(
                compound.contains(&format!(">{text}</text>")),
                "{text}: {compound}"
            );
        }
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_blocks_output_file_extension_infers_svg_and_png() {
    run_on_normal_stack(|| {
        let svg_path = unique_cli_output_path("gentufa-blocks-inferred-svg", "svg");
        let png_path = unique_cli_output_path("gentufa-blocks-inferred-png", "png");
        let _ = fs::remove_file(&svg_path);
        let _ = fs::remove_file(&png_path);

        let svg_arg = svg_path.to_string_lossy().into_owned();
        let png_arg = png_path.to_string_lossy().into_owned();
        let mut svg_stdout = Vec::new();
        let mut svg_stderr = Vec::new();
        let svg_cli = Cli::try_parse_from([
            "jbotci",
            "gentufa",
            "--format",
            "blocks",
            "--output-file",
            svg_arg.as_str(),
            "mi",
            "klama",
        ])
        .expect("SVG output-file args parse");
        let svg_status =
            run_cli(svg_cli, &mut svg_stdout, &mut svg_stderr, false).expect("SVG run");
        assert_eq!(svg_status, CliStatus::Success);
        assert!(svg_stdout.is_empty());
        assert!(
            svg_stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&svg_stderr)
        );
        let svg = fs::read_to_string(&svg_path).expect("SVG output file");
        assert!(svg.starts_with("<svg"));

        let mut png_stdout = Vec::new();
        let mut png_stderr = Vec::new();
        let png_cli = Cli::try_parse_from([
            "jbotci",
            "gentufa",
            "--format",
            "blocks",
            "--output-file",
            png_arg.as_str(),
            "mi",
            "klama",
        ])
        .expect("PNG output-file args parse");
        let png_status =
            run_cli(png_cli, &mut png_stdout, &mut png_stderr, false).expect("PNG run");
        assert_eq!(png_status, CliStatus::Success);
        assert!(png_stdout.is_empty());
        assert!(
            png_stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&png_stderr)
        );
        let png = fs::read(&png_path).expect("PNG output file");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));

        let _ = fs::remove_file(svg_path);
        let _ = fs::remove_file(png_path);
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_blocks_explicit_output_type_wins_over_extension() {
    run_on_normal_stack(|| {
        let path = unique_cli_output_path("gentufa-blocks-explicit-png", "svg");
        let _ = fs::remove_file(&path);
        let path_arg = path.to_string_lossy().into_owned();
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let cli = Cli::try_parse_from([
            "jbotci",
            "gentufa",
            "--format",
            "blocks",
            "--output-type",
            "png",
            "--output-file",
            path_arg.as_str(),
            "mi",
            "klama",
        ])
        .expect("explicit PNG args parse");
        let status = run_cli(cli, &mut stdout, &mut stderr, false).expect("explicit PNG run");
        assert_eq!(status, CliStatus::Success);
        assert!(stdout.is_empty());
        assert!(stderr.is_empty(), "{}", String::from_utf8_lossy(&stderr));
        let png = fs::read(&path).expect("PNG output file");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let _ = fs::remove_file(path);
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_blocks_png_stdout_is_binary_without_added_newline() {
    run_on_normal_stack(|| {
        let output = run_success_bytes(&[
            "jbotci",
            "gentufa",
            "--format",
            "blocks",
            "--output-type",
            "png",
            "mi",
            "klama",
        ]);
        assert!(output.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_ne!(output.last().copied(), Some(b'\n'));
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_blocks_unknown_extension_requires_explicit_output_type() {
    let path = unique_cli_output_path("gentufa-blocks-unknown-extension", "dat");
    let path_arg = path.to_string_lossy().into_owned();
    let cli = Cli::try_parse_from([
        "jbotci",
        "gentufa",
        "--format",
        "blocks",
        "--output-file",
        path_arg.as_str(),
        "mi",
        "klama",
    ])
    .expect("unknown extension args parse");
    let error = run_cli(cli, &mut Vec::new(), &mut Vec::new(), false)
        .expect_err("unknown extension rejected");
    assert!(
        error
            .to_string()
            .contains("cannot infer gentufa blocks output type")
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_blocks_rejects_text_only_options() {
    assert_gentufa_error_contains(
        &[
            "jbotci",
            "gentufa",
            "--format",
            "blocks",
            "--show-defs",
            "mi",
            "klama",
        ],
        "`--show-defs`",
    );
    assert_gentufa_error_contains(
        &[
            "jbotci", "gentufa", "--format", "blocks", "--indent", "2", "mi", "klama",
        ],
        "`--indent`",
    );
    assert_gentufa_error_contains(
        &[
            "jbotci",
            "gentufa",
            "--format",
            "blocks",
            "--show-spans",
            "mi",
            "klama",
        ],
        "`--show-spans`",
    );
    assert_gentufa_error_contains(
        &[
            "jbotci",
            "gentufa",
            "--format",
            "blocks",
            "--show-refs",
            "mi",
            "klama",
        ],
        "`--show-refs`",
    );
    assert_gentufa_error_contains(
        &[
            "jbotci",
            "gentufa",
            "--format",
            "blocks",
            "--decompose-lujvo",
            "mi",
            "klama",
        ],
        "`--decompose-lujvo`",
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_display_flags_parse_with_expected_defaults() {
    let Command::Gentufa(default_input) = Cli::try_parse_from(["jbotci", "gentufa", "mi", "klama"])
        .expect("default gentufa")
        .command
    else {
        panic!("expected gentufa command")
    };
    assert!(!default_input.show_elided);
    assert!(!default_input.show_glosses);
    assert!(default_input.show_compounds);

    let Command::Gentufa(input) = Cli::try_parse_from([
        "jbotci",
        "gentufa",
        "--format",
        "blocks",
        "--show-elided",
        "--show-glosses",
        "--no-compounds",
        "mi",
        "klama",
    ])
    .expect("display flags parse")
    .command
    else {
        panic!("expected gentufa command")
    };
    assert!(input.show_elided);
    assert!(input.show_glosses);
    assert!(!input.show_compounds);
    assert_eq!(input.text, vec!["mi", "klama"]);

    // Every display flag is a one-shot toggle: repeating it is an error, exactly
    // like the pre-existing gentufa flags.
    for flag in ["--show-elided", "--show-glosses", "--no-compounds"] {
        let error = Cli::try_parse_from([
            "jbotci", "gentufa", "--format", "blocks", flag, flag, "mi", "klama",
        ])
        .expect_err("repeated display flag is rejected");
        assert_eq!(error.kind(), ErrorKind::ArgumentConflict, "{flag}: {error}");
    }
    // There is no positive compounds flag: the default is on and only the
    // negative flag exists.
    for flag in ["--show-compounds", "--compounds"] {
        let error = Cli::try_parse_from(["jbotci", "gentufa", flag, "mi", "klama"])
            .expect_err("unknown compounds flag is rejected");
        assert_eq!(error.kind(), ErrorKind::UnknownArgument, "{flag}: {error}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_image_only_flags_are_rejected_outside_blocks() {
    for format in [
        "brackets",
        "plain",
        "mekso/gfm",
        "mekso/mathml",
        "tree",
        "json",
        "raw",
    ] {
        assert_gentufa_error_contains(
            &[
                "jbotci",
                "gentufa",
                "--format",
                format,
                "--show-glosses",
                "mi",
                "klama",
            ],
            "`--show-glosses` is only supported with `--format blocks`",
        );
        assert_gentufa_error_contains(
            &[
                "jbotci",
                "gentufa",
                "--format",
                format,
                "--no-compounds",
                "mi",
                "klama",
            ],
            "`--no-compounds` is only supported with `--format blocks`",
        );
    }
    // The default format is brackets, so a bare invocation is rejected too
    // instead of silently printing brackets without the requested effect.
    assert_gentufa_error_contains(
        &["jbotci", "gentufa", "--show-glosses", "mi", "klama"],
        "`--show-glosses` is only supported with `--format blocks`",
    );
    assert_gentufa_error_contains(
        &["jbotci", "gentufa", "--no-compounds", "mi", "klama"],
        "`--no-compounds` is only supported with `--format blocks`",
    );
    // Raw dumps the parsed model, which has no elided terminators to show.
    assert_gentufa_error_contains(
        &[
            "jbotci",
            "gentufa",
            "--format",
            "raw",
            "--show-elided",
            "mi",
            "klama",
        ],
        "`--show-elided` is not supported with `--format raw`",
    );
    for format in [
        "brackets",
        "plain",
        "mekso/gfm",
        "mekso/mathml",
        "tree",
        "json",
        "blocks",
    ] {
        let output = run_success_bytes(&[
            "jbotci",
            "gentufa",
            "--format",
            format,
            "--show-elided",
            "mi",
            "klama",
        ]);
        assert!(!output.is_empty(), "{format}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_json_outputs_compact_morphology() {
    let cli =
        Cli::try_parse_from(["jbotci", "vlasei", "--format", "json", "coi"]).expect("vlasei json");
    let mut output = Vec::new();
    let mut error = Vec::new();
    run_cli(cli, &mut output, &mut error, false).expect("vlasei json run");
    assert!(error.is_empty());
    let value: serde_json::Value = serde_json::from_slice(&output).expect("valid uncolored JSON");

    assert_eq!(value[0]["PlainWord"]["Cmavo"]["phonemes"], "coĭ");
    assert_eq!(
        value[0]["PlainWord"]["Cmavo"]["span"],
        serde_json::json!([0, 3])
    );
    assert!(
        String::from_utf8(output)
            .expect("utf8")
            .contains("\"PlainWord\"")
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_ipa_outputs_pronunciation_surface() {
    let cli = Cli::try_parse_from(["jbotci", "vlasei", "--format", "ipa", "by", "klama"])
        .expect("vlasei IPA");
    let mut output = Vec::new();
    let mut error = Vec::new();
    run_cli(cli, &mut output, &mut error, false).expect("vlasei IPA run");

    assert!(error.is_empty());
    assert_eq!(
        String::from_utf8(output).expect("stdout utf8"),
        "bə ˈʔkla.ma\n"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_cgv_warning_keeps_json_stdout_clean() {
    let cli = Cli::try_parse_from(["jbotci", "vlasei", "--format", "json", "siatl."])
        .expect("vlasei json");
    let mut output = Vec::new();
    let mut error = Vec::new();
    let status = run_cli(cli, &mut output, &mut error, false).expect("vlasei run");

    assert_eq!(status, CliStatus::Success);
    let stdout = String::from_utf8(output).expect("stdout utf8");
    let _json: serde_json::Value = serde_json::from_str(&stdout).expect("valid JSON");
    let stderr = String::from_utf8(error).expect("stderr utf8");
    assert!(stderr.contains("morphology.warning.experimental-cgv"));
    assert!(stderr.contains("experimental morphology"));
    assert!(!stdout.contains("morphology.warning.experimental-cgv"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_mz_warning_keeps_json_stdout_clean() {
    let cli = Cli::try_parse_from(["jbotci", "vlasei", "--format", "json", "namzi"])
        .expect("vlasei json");
    let mut output = Vec::new();
    let mut error = Vec::new();
    let status = run_cli(cli, &mut output, &mut error, false).expect("vlasei run");

    assert_eq!(status, CliStatus::Success);
    let stdout = String::from_utf8(output).expect("stdout utf8");
    let _json: serde_json::Value = serde_json::from_str(&stdout).expect("valid JSON");
    let stderr = String::from_utf8(error).expect("stderr utf8");
    assert!(stderr.contains("morphology.warning.experimental-mz"));
    assert!(stderr.contains("experimental morphology: MZ consonant pair"));
    assert!(!stdout.contains("morphology.warning.experimental-mz"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_detailed_error_reports_xlaglymlu_lujvo_progress() {
    let run = run_cli_capture(
        &["jbotci", "vlasei", "--detailed-errors", "xlaglymlu"],
        false,
    );

    assert_eq!(run.status, CliStatus::Failure);
    assert!(run.stdout.contains('‼'), "{}", run.stdout);
    assert!(
        run.stderr.contains("morphology.invalid-lujvo"),
        "{}",
        run.stderr
    );
    assert!(
        run.stderr.contains("invalid lujvo decomposition"),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains("{xlaglymlu}"), "{}", run.stderr);
    assert!(run.stderr.contains("while parsing lujvo"), "{}", run.stderr);
    assert!(run.stderr.contains("after parsing `xla`"), "{}", run.stderr);
    assert!(
        !run.stderr.contains("morphology.slinkuhi"),
        "{}",
        run.stderr
    );
    assert!(
        !run.stderr
            .contains("reason: word is not a valid Lojban word"),
        "{}",
        run.stderr
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_detailed_error_reports_zoi_delimiter_reason() {
    let run = run_cli_capture(&["jbotci", "vlasei", "--detailed-errors", "zoi"], false);

    assert_eq!(run.status, CliStatus::Failure);
    assert!(run.stdout.contains('‼'), "{}", run.stdout);
    assert!(run.stderr.contains("morphology.invalid-zoi-delimiter"));
    assert!(run.stderr.contains("ZOI requires an"));
    let compact_stderr = run.stderr.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(compact_stderr.contains("opening delimiter word after the quote marker"));
    assert!(!compact_stderr.contains("reason: ZOI delimiter must be a single non-y word"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_raw_output_is_debug_morphology() {
    let cli =
        Cli::try_parse_from(["jbotci", "vlasei", "--format", "raw", "coi"]).expect("vlasei raw");
    let mut output = Vec::new();
    let mut error = Vec::new();
    run_cli(cli, &mut output, &mut error, false).expect("vlasei raw run");
    assert!(error.is_empty());
    let output = String::from_utf8(output).expect("utf8");

    assert!(output.starts_with("[\n"));
    assert!(output.contains("PlainWord("));
    assert!(output.contains("Cmavo"));
    assert!(output.contains("Phonemes"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_raw_indent_zero_uses_compact_debug() {
    let cli = Cli::try_parse_from([
        "jbotci", "vlasei", "--format", "raw", "--indent", "0", "coi",
    ])
    .expect("vlasei raw indent zero");
    let mut output = Vec::new();
    let mut error = Vec::new();
    run_cli(cli, &mut output, &mut error, false).expect("vlasei raw run");
    assert!(error.is_empty());
    let output = String::from_utf8(output).expect("utf8");

    assert!(!output.trim_end().contains('\n'));
    assert!(output.starts_with("[PlainWord("));
    assert!(output.contains("PlainWord("));
    assert!(output.contains("Cmavo"));
    assert!(output.contains("Phonemes"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_raw_rejects_nonzero_indent() {
    let cli = Cli::try_parse_from([
        "jbotci", "vlasei", "--format", "raw", "--indent", "2", "coi",
    ])
    .expect("vlasei raw indent parses");
    let error = run_cli(cli, &mut Vec::new(), &mut Vec::new(), false)
        .expect_err("raw nonzero indent rejected");
    assert!(error.to_string().contains("only supports `0`"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_projection_flags_affect_non_raw_output() {
    let cli = Cli::try_parse_from([
        "jbotci",
        "vlasei",
        "--format",
        "tree",
        "--mark-stress",
        "none",
        "--mark-glides",
        "none",
        "coi",
        "klama",
    ])
    .expect("vlasei projection flags parse");
    let mut output = Vec::new();
    let mut error = Vec::new();
    run_cli(cli, &mut output, &mut error, false).expect("vlasei tree run");
    assert!(error.is_empty());
    let output = String::from_utf8(output).expect("utf8");
    assert!(output.contains("Cmavo \"coi\""));
    assert!(output.contains("Gismu \"klama\""));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_morphology_errors_go_to_stderr() {
    let cli = Cli::try_parse_from(["jbotci", "vlasei", "aa"]).expect("vlasei parses");
    let mut output = Vec::new();
    let mut error = Vec::new();
    let status = run_cli(cli, &mut output, &mut error, false).expect("vlasei run");

    assert_eq!(status, CliStatus::Failure);
    let stdout = std::str::from_utf8(&output).expect("stdout utf8");
    assert!(stdout.contains('‼'), "{stdout}");
    let stderr = String::from_utf8(error).expect("stderr utf8");
    assert!(stderr.contains("morphology.vowel-hiatus"));
    assert!(stderr.contains("vowels in hiatus are not allowed"));
    assert!(stderr.contains("aa"));
    assert!(!stderr.contains("jbotci:"));
    assert!(!stderr.contains("\x1b["));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn raw_rejects_projection_flags() {
    let cli = Cli::try_parse_from([
        "jbotci",
        "gentufa",
        "--format",
        "raw",
        "--mark-stress",
        "none",
        "mi",
        "klama",
    ])
    .expect("gentufa raw projection flag parses");
    let error = run_cli(cli, &mut Vec::new(), &mut Vec::new(), false)
        .expect_err("raw projection flags rejected");
    assert!(error.to_string().contains("not supported with raw output"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn ascii_rejects_incompatible_diacritic_flags() {
    let stress_cli = Cli::try_parse_from([
        "jbotci",
        "gentufa",
        "--ascii",
        "--format",
        "tree",
        "--mark-stress",
        "acute",
        "mi",
        "klama",
    ])
    .expect("ASCII stress conflict parses");
    let error = run_cli(stress_cli, &mut Vec::new(), &mut Vec::new(), false)
        .expect_err("ASCII stress conflict rejected");
    assert!(error.to_string().contains("`--ascii`"));
    assert!(error.to_string().contains("`--mark-stress acute`"));

    let glide_cli = Cli::try_parse_from([
        "jbotci",
        "vlasei",
        "--ascii",
        "--format",
        "tree",
        "--mark-glides",
        "breve",
        "coi",
    ])
    .expect("ASCII glide conflict parses");
    let error = run_cli(glide_cli, &mut Vec::new(), &mut Vec::new(), false)
        .expect_err("ASCII glide conflict rejected");
    assert!(error.to_string().contains("`--mark-glides breve`"));

    for format in ["text", "json"] {
        for (extra_args, word) in [
            (["--mark-stress", "acute"], "klama"),
            (["--mark-stress", "caps"], "klama"),
            (["--mark-glides", "breve"], "ia"),
        ] {
            let vlatai_cli = Cli::try_parse_from([
                "jbotci",
                "vlatai",
                "--ascii",
                "--format",
                format,
                extra_args[0],
                extra_args[1],
                word,
            ])
            .expect("vlatai ASCII conflict parses");
            let vlasei_cli = Cli::try_parse_from([
                "jbotci",
                "vlasei",
                "--ascii",
                "--format",
                "tree",
                extra_args[0],
                extra_args[1],
                word,
            ])
            .expect("vlasei ASCII conflict parses");
            let mut vlatai_stdout = Vec::new();
            let vlatai_err = run_cli(vlatai_cli, &mut vlatai_stdout, &mut Vec::new(), false)
                .expect_err("vlatai ASCII conflict rejected");
            let vlasei_err = run_cli(vlasei_cli, &mut Vec::new(), &mut Vec::new(), false)
                .expect_err("vlasei ASCII conflict rejected");
            assert!(vlatai_stdout.is_empty(), "{format} {extra_args:?}");
            assert_eq!(
                vlatai_err.to_string(),
                vlasei_err.to_string(),
                "{format} {extra_args:?}"
            );
        }

        let explicit_none = run_cli_capture(
            &[
                "jbotci",
                "vlatai",
                "--ascii",
                "--format",
                format,
                "--mark-stress",
                "none",
                "--mark-glides",
                "none",
                "klama",
                "ia",
            ],
            false,
        );
        assert_eq!(explicit_none.status, CliStatus::Success, "{format}");
        assert!(explicit_none.stderr.is_empty(), "{format}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_ipa_rejects_ascii_output() {
    let cli = Cli::try_parse_from([
        "jbotci", "vlasei", "--ascii", "--format", "ipa", "mi", "klama",
    ])
    .expect("vlasei IPA ASCII parses");
    let error =
        run_cli(cli, &mut Vec::new(), &mut Vec::new(), false).expect_err("ASCII IPA rejected");

    assert!(error.to_string().contains("`--ascii`"));
    assert!(error.to_string().contains("`--format ipa`"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_ipa_rejects_phoneme_projection_flags() {
    let cli = Cli::try_parse_from([
        "jbotci",
        "vlasei",
        "--format",
        "ipa",
        "--mark-stress",
        "none",
        "mi",
        "klama",
    ])
    .expect("vlasei IPA projection flag parses");
    let error = run_cli(cli, &mut Vec::new(), &mut Vec::new(), false)
        .expect_err("IPA projection flags rejected");

    assert!(error.to_string().contains("`--mark-stress`"));
    assert!(error.to_string().contains("IPA output"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn ascii_accepts_compatible_diacritic_flags() {
    let output = run_success_stdout(&[
        "jbotci",
        "gentufa",
        "--ascii",
        "--format",
        "tree",
        "--mark-stress",
        "none",
        "--mark-glides",
        "none",
        "mi",
        "klama",
    ]);

    assert!(output.contains("Gismu \"klama\""));
    assert!(!output.contains("kláma"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn ascii_affects_human_and_json_outputs() {
    let gentufa_tree = run_success_stdout(&[
        "jbotci",
        "gentufa",
        "--ascii",
        "--format",
        "tree",
        "--show-spans",
        "--show-refs",
        "mi",
        "klama",
        "do",
    ]);
    assert!(gentufa_tree.contains("Cmavo @[0..2) \"mi\""));
    assert!(gentufa_tree.contains("Gismu @[3..8) \"klama\""));
    assert!(!gentufa_tree.contains('→'));
    assert!(!gentufa_tree.contains('‥'));
    assert!(!gentufa_tree.contains('á'));

    let gentufa_brackets = run_success_stdout(&[
        "jbotci",
        "gentufa",
        "--ascii",
        "--format",
        "brackets",
        "--decompose-lujvo",
        "mivyselbai",
    ]);
    assert!(gentufa_brackets.contains("miv~y~sel~bai"));

    let gentufa_json = run_success_stdout(&[
        "jbotci", "gentufa", "--ascii", "--format", "json", "coi", "klama",
    ]);
    assert!(gentufa_json.contains("\"phonemes\": \"coi\""));
    assert!(gentufa_json.contains("\"phonemes\": \"klama\""));

    let vlasei_tree = run_success_stdout(&[
        "jbotci",
        "vlasei",
        "--ascii",
        "--format",
        "tree",
        "--show-spans",
        "coi",
        "klama",
    ]);
    assert!(vlasei_tree.contains("Cmavo @[0..3) \"coi\""));
    assert!(vlasei_tree.contains("Gismu @[4..9) \"klama\""));

    let vlasei_brackets = run_success_stdout(&[
        "jbotci",
        "vlasei",
        "--ascii",
        "--format",
        "brackets",
        "--decompose-lujvo",
        "mivyselbai",
    ]);
    assert!(vlasei_brackets.contains("miv~y~sel~bai"));

    let vlasei_json = run_success_stdout(&[
        "jbotci", "vlasei", "--ascii", "--format", "json", "coi", "klama",
    ]);
    assert!(vlasei_json.contains("\"phonemes\": \"coi\""));
    assert!(vlasei_json.contains("\"phonemes\": \"klama\""));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn show_refs_is_tree_only() {
    let cli = Cli::try_parse_from([
        "jbotci",
        "gentufa",
        "--format",
        "brackets",
        "--show-refs",
        "mi",
        "klama",
    ])
    .expect("gentufa show refs flag parses");
    let error = run_cli(cli, &mut Vec::new(), &mut Vec::new(), false)
        .expect_err("show refs rejected for non-tree output");
    assert!(error.to_string().contains("`--show-refs`"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn tree_show_spans_and_lujvo_decomposition() {
    let cli = Cli::try_parse_from([
        "jbotci",
        "vlasei",
        "--format",
        "tree",
        "--show-spans",
        "--decompose-lujvo",
        "mivyselbai",
    ])
    .expect("vlasei tree span flags parse");
    let mut output = Vec::new();
    let mut error = Vec::new();
    run_cli(cli, &mut output, &mut error, false).expect("vlasei tree run");
    assert!(error.is_empty());
    let output = String::from_utf8(output).expect("utf8");
    assert!(output.contains("Lujvo @[0‥10)"));
    assert!(output.contains("miv·y·sél·baĭ"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_json_outputs_typed_syntax_tree() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from(["jbotci", "gentufa", "--format", "djeisone", "mi", "klama"])
            .expect("gentufa json");
        let mut output = Vec::new();
        let mut error = Vec::new();
        run_cli(cli, &mut output, &mut error, false).expect("gentufa json run");
        assert!(error.is_empty());
        let text = String::from_utf8(output).expect("utf8");
        let value: serde_json::Value = serde_json::from_str(&text).expect("valid JSON");

        assert!(value.get("leading_nai").is_none());
        assert!(value["paragraphs"].as_object().is_some());
        assert!(text.contains("\"BridiStatement\""));
        assert!(!text.contains("\"constructor\""));
        assert!(!text.contains("\"kind\": \"node\""));
        assert!(!text.contains("\"leadingNai\""));
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_morphology_warnings_go_to_stderr() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from([
            "jbotci", "gentufa", "--format", "json", "la", "siatl.", "cu", "klama",
        ])
        .expect("gentufa json");
        let mut output = Vec::new();
        let mut error = Vec::new();
        run_cli(cli, &mut output, &mut error, false).expect("gentufa run");

        let stdout = String::from_utf8(output).expect("stdout utf8");
        let _json: serde_json::Value = serde_json::from_str(&stdout).expect("valid JSON");
        let stderr = String::from_utf8(error).expect("stderr utf8");
        assert!(stderr.contains("morphology.warning.experimental-cgv"));
        assert!(stderr.contains("experimental morphology"));
        assert!(!stdout.contains("morphology.warning.experimental-cgv"));
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_tree_outputs_generated_syntax_tree() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from(["jbotci", "gentufa", "--format", "tree", "mi", "klama"])
            .expect("gentufa tree");
        let mut output = Vec::new();
        let mut error = Vec::new();
        run_cli(cli, &mut output, &mut error, false).expect("gentufa tree run");
        assert!(error.is_empty());
        let output = String::from_utf8(output).expect("utf8");

        assert!(output.starts_with("BridiWithLeadingTerms {\n"));
        assert!(output.contains("leading_terms: ["));
        assert!(output.contains("Cmavo \"mi\""));
        assert!(output.contains("bridi_tail: Gismu \"kláma\""));
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_tree_preserves_source_order_for_selbri_connection() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from([
            "jbotci", "gentufa", "--format", "tree", "gleki", "je", "klama",
        ])
        .expect("gentufa tree");
        let mut output = Vec::new();
        let mut error = Vec::new();
        run_cli(cli, &mut output, &mut error, false).expect("gentufa tree run");
        assert!(error.is_empty());
        let output = String::from_utf8(output).expect("utf8");

        let leading = output.find("Gismu \"gléki\"").expect("leading selbri");
        let connective = output.find("Cmavo \"je\"").expect("connective");
        let trailing = output.find("Gismu \"kláma\"").expect("trailing selbri");
        assert!(leading < connective);
        assert!(connective < trailing);
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_tree_preserves_source_order_for_binary_math() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from([
            "jbotci", "gentufa", "--format", "tree", "li", "pa", "su'i", "re",
        ])
        .expect("gentufa tree");
        let mut output = Vec::new();
        let mut error = Vec::new();
        run_cli(cli, &mut output, &mut error, false).expect("gentufa tree run");
        assert!(error.is_empty());
        let output = String::from_utf8(output).expect("utf8");

        let left = output.find("Cmavo \"pa\"").expect("left expression");
        let operator = output.find("Cmavo \"su'i\"").expect("operator");
        let right = output.find("Cmavo \"re\"").expect("right expression");
        assert!(left < operator);
        assert!(operator < right);
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_indent_zero_makes_tree_single_line() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from([
            "jbotci", "gentufa", "--format", "tree", "--indent", "0", "mi", "klama",
        ])
        .expect("gentufa tree indent zero");
        let mut output = Vec::new();
        let mut error = Vec::new();
        run_cli(cli, &mut output, &mut error, false).expect("gentufa tree run");
        assert!(error.is_empty());
        let output = String::from_utf8(output).expect("utf8");
        assert_eq!(
            output.trim_end(),
            r#"BridiWithLeadingTerms{leading_terms:[Cmavo "mi"],bridi_tail:Gismu "kláma"}"#
        );
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_indent_zero_makes_json_single_line() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from([
            "jbotci", "gentufa", "--format", "json", "--indent", "0", "mi", "klama",
        ])
        .expect("gentufa json indent zero");
        let mut output = Vec::new();
        let mut error = Vec::new();
        run_cli(cli, &mut output, &mut error, false).expect("gentufa json run");
        assert!(error.is_empty());
        let output = String::from_utf8(output).expect("utf8");
        assert!(!output.trim_end().contains('\n'));
        let _: serde_json::Value = serde_json::from_str(&output).expect("valid JSON");
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_warnings_go_to_stderr() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from([
            "jbotci", "gentufa", "--format", "djeisone", "mi", "klama", "fi'oi", "broda",
        ])
        .expect("gentufa warning parse");
        let mut output = Vec::new();
        let mut error = Vec::new();
        run_cli(cli, &mut output, &mut error, false).expect("gentufa warning run");

        let stdout = String::from_utf8(output).expect("stdout utf8");
        let stderr = String::from_utf8(error).expect("stderr utf8");
        assert!(stdout.starts_with('{'));
        assert!(!stdout.contains("warning:"));
        assert!(stderr.contains("experimental syntax"), "{stderr}");
        assert!(stderr.contains("syntax.warning.experimental-fihoi-adverbial"));
        assert!(stderr.contains("FIhOI bridi/subbridi adverbial term"));
        assert!(stderr.contains("fi'oi"));
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_bare_nahe_sumti_without_bo_warning_goes_to_stderr() {
    run_on_normal_stack(|| {
        // Bare `na'e <sumti>` without `bo` is a valid parse (Success) that carries the
        // experimental without-`bo` warning; the warning must surface on stderr.
        let cli = Cli::try_parse_from([
            "jbotci", "gentufa", "--format", "brackets", "mi", "viska", "na'e", "lo", "mlatu",
        ])
        .expect("gentufa nahe warning parse");
        let mut output = Vec::new();
        let mut error = Vec::new();
        let status = run_cli(cli, &mut output, &mut error, false).expect("gentufa nahe run");
        assert_eq!(status, CliStatus::Success);

        let stdout = String::from_utf8(output).expect("stdout utf8");
        let stderr = String::from_utf8(error).expect("stderr utf8");
        assert!(!stdout.contains("warning:"));
        assert!(stderr.contains("experimental syntax"), "{stderr}");
        assert!(
            stderr.contains("syntax.warning.experimental-nahe-sumti-without-bo"),
            "{stderr}"
        );
        assert!(stderr.contains("NAhE argument without BO"), "{stderr}");
        assert!(stderr.contains("na'e"), "{stderr}");
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_syntax_errors_go_to_stderr() {
    run_on_normal_stack(|| {
        let cli =
            Cli::try_parse_from(["jbotci", "gentufa", "gleki", "ku", "klama", "zei", "klama"])
                .expect("gentufa parses");
        let mut output = Vec::new();
        let mut error = Vec::new();
        let status = run_cli(cli, &mut output, &mut error, false).expect("gentufa run");

        assert_eq!(status, CliStatus::Failure);
        let stdout = std::str::from_utf8(&output).expect("stdout utf8");
        assert!(stdout.contains('‼'), "{stdout}");
        let stderr = String::from_utf8(error).expect("stderr utf8");
        assert!(stderr.contains("syntax.unexpected-cmavo"), "{stderr}");
        assert!(stderr.contains("unexpected cmavo"));
        // Every alternative that fails at the KU adds what it expected there, so the label
        // lists each construct that can continue the tanru unit, and the end of input. What the
        // test is for -- that the rendered diagnostic goes to stderr with its code, its message
        // and its context -- is unchanged.
        assert!(
            stderr.contains(
                "expected: free modifier, abstraction, grouped tanru, linked arguments, modal \
                 conversion, operator-to-selbri, pro-bridi, pro-bridi assignment, scalar-negated \
                 tanru unit, sumti-to-selbri, or end of input"
            ),
            "{stderr}"
        );
        assert!(stderr.contains("while parsing tanru unit"), "{stderr}");
        assert!(!stderr.contains("expected one of:"));
        assert!(!stderr.contains("needs one of:"));
        assert!(!stderr.contains("{be}"));
        assert!(!stderr.contains("BRIVLA"));
        assert!(stderr.contains("ku"));
        assert!(!stderr.contains("jbotci:"));
        assert!(!stderr.contains("\x1b["));
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_syntax_error_uses_explicit_diagnostic_width() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from(["jbotci", "gentufa", "--detailed-errors", "mi", "cu"])
            .expect("gentufa parses");
        let mut output = Vec::new();
        let mut error = Vec::new();
        let status = run_cli_with_color_policy_and_width(
            cli,
            &mut output,
            &mut error,
            CliColorPolicy::same(false),
            40,
        )
        .expect("gentufa run");

        assert_eq!(status, CliStatus::Failure);
        let stdout = std::str::from_utf8(&output).expect("stdout utf8");
        assert!(stdout.contains('‼'), "{stdout}");
        let stderr = String::from_utf8(error).expect("stderr utf8");
        assert!(stderr.contains("expected: free modifier, forethought operator connective"));
        assert!(stderr.contains("bridi tail"));
        assert!(stderr.contains("while parsing bridi"));
        assert!(!stderr.contains("expected one of:"));
        assert!(stderr.contains("\n            "));
        assert!(!stderr.contains("\x1b["));
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_detailed_syntax_errors_use_specific_codes() {
    run_on_normal_stack(|| {
        for (source, code, message) in [
            (&["ku"][..], "syntax.unexpected-cmavo", "unexpected cmavo"),
            (&["lo"][..], "syntax.incomplete-sumti", "incomplete sumti"),
            (
                &["ga", "lo", "mlatu", "gi"][..],
                "syntax.incomplete-forethought-connection",
                "incomplete forethought connection",
            ),
        ] {
            let mut args = vec!["jbotci", "gentufa", "--detailed-errors"];
            args.extend_from_slice(source);
            let cli = Cli::try_parse_from(args).expect("gentufa detailed parses");
            let mut output = Vec::new();
            let mut error = Vec::new();
            let status = run_cli(cli, &mut output, &mut error, false).expect("gentufa run");

            assert_eq!(status, CliStatus::Failure);
            let stdout = std::str::from_utf8(&output).expect("stdout utf8");
            assert!(stdout.contains('‼'), "{stdout}");
            let stderr = String::from_utf8(error).expect("stderr utf8");
            assert!(stderr.contains(code), "{stderr}");
            assert!(stderr.contains(message), "{stderr}");
            assert!(!stderr.contains("syntax.parse"), "{stderr}");
            assert!(!stderr.contains("syntax parse failed"), "{stderr}");
        }
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_detailed_syntax_errors_show_expectation_breakdown() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from(["jbotci", "gentufa", "--detailed-errors", "mi", "cu"])
            .expect("gentufa detailed parses");
        let mut output = Vec::new();
        let mut error = Vec::new();
        let status = run_cli(cli, &mut output, &mut error, false).expect("gentufa run");

        assert_eq!(status, CliStatus::Failure);
        let stdout = std::str::from_utf8(&output).expect("stdout utf8");
        assert!(stdout.contains('‼'), "{stdout}");
        let stderr = String::from_utf8(error).expect("stderr utf8");
        assert!(stderr.contains("needs one of:"));
        assert!(stderr.contains("replacement phrase"));
        assert!(stderr.contains("tag"));
        assert!(stderr.contains("NA, NAhE, SE"));
        // A mex before MOI, a selbri since #969, may begin with PEhO.
        assert!(stderr.contains("{pe'o}"));
        assert!(stderr.contains("bridi"));
        let compact_stderr = stderr.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(compact_stderr.contains("[continues bridi tail]"));
        assert!(!stderr.contains("end of input (end of input)"));
        assert!(!stderr.contains("\x1b["));
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_syntax_error_labels_unique_current_construct() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from(["jbotci", "gentufa", "--detailed-errors", "mi", "cu"])
            .expect("gentufa detailed parses");
        let mut output = Vec::new();
        let mut error = Vec::new();
        let status = run_cli(cli, &mut output, &mut error, false).expect("gentufa run");

        assert_eq!(status, CliStatus::Failure);
        let stdout = std::str::from_utf8(&output).expect("stdout utf8");
        assert!(stdout.contains('‼'), "{stdout}");
        let stderr = String::from_utf8(error).expect("stderr utf8");
        assert!(stderr.contains("mi cu"), "{stderr}");
        assert!(stderr.contains("syntax.incomplete-statement"), "{stderr}");
        assert!(stderr.contains("needs one of:"), "{stderr}");
        assert!(stderr.contains("replacement phrase"), "{stderr}");
        assert!(stderr.contains("{pe'o}"), "{stderr}");
        assert!(stderr.contains("while parsing bridi"), "{stderr}");
        assert_eq!(stderr.matches("while parsing bridi").count(), 1, "{stderr}");
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_trace_writes_to_stderr_and_keeps_json_stdout_clean() {
    run_on_normal_stack(|| {
        let plain = run_cli_capture(
            &["jbotci", "gentufa", "--format", "json", "mi klama"],
            false,
        );
        assert_eq!(plain.status, CliStatus::Success);
        assert!(plain.stderr.is_empty());
        let _: serde_json::Value = serde_json::from_str(&plain.stdout).expect("valid JSON");
        for phase in [None, Some("all"), Some("syntax"), Some("morphology")] {
            let mut args = vec![
                "jbotci",
                "gentufa",
                "--trace=1",
                "--format",
                "json",
                "mi klama",
            ];
            if let Some(phase) = phase {
                args.extend(["--trace-phase", phase]);
            }
            let run = run_cli_capture(&args, false);
            assert_eq!(run.status, CliStatus::Success);
            assert_eq!(run.stdout, plain.stdout);
            let syntax = phase != Some("morphology");
            let morphology = matches!(phase, Some("all" | "morphology"));
            assert_eq!(
                run.stderr.contains("trace[syntax]"),
                syntax,
                "{}",
                run.stderr
            );
            assert_eq!(run.stderr.contains("-> text @"), syntax, "{}", run.stderr);
            assert_eq!(
                run.stderr.contains("trace[morphology]"),
                morphology,
                "{}",
                run.stderr
            );
            assert_eq!(
                run.stderr.contains("-- morphology @"),
                morphology,
                "{}",
                run.stderr
            );
            if phase == Some("all") {
                assert_in_order(
                    &run.stderr,
                    &[
                        "trace[morphology]",
                        "-- morphology @",
                        "trace[syntax]",
                        "-> text @",
                    ],
                );
            }
            assert!(!run.stderr.contains("\x1b["));
        }
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_show_elided_renders_tree_and_json_terminators() {
    run_on_normal_stack(|| {
        let tree_cli = Cli::try_parse_from([
            "jbotci",
            "gentufa",
            "--show-elided",
            "--format",
            "tree",
            "--show-spans",
            "mi",
            "klama",
        ])
        .expect("gentufa tree parses");
        let mut tree_output = Vec::new();
        let mut tree_error = Vec::new();
        let tree_status =
            run_cli(tree_cli, &mut tree_output, &mut tree_error, false).expect("gentufa tree");

        assert_eq!(tree_status, CliStatus::Success);
        assert!(tree_error.is_empty());
        let tree_stdout = String::from_utf8(tree_output).expect("tree stdout utf8");
        assert!(tree_stdout.contains("vau: Cmavo @[8‥8) \"vaŭ\""));

        let json_cli = Cli::try_parse_from([
            "jbotci",
            "gentufa",
            "--show-elided",
            "--format",
            "json",
            "mi",
            "klama",
        ])
        .expect("gentufa json parses");
        let mut json_output = Vec::new();
        let mut json_error = Vec::new();
        let json_status =
            run_cli(json_cli, &mut json_output, &mut json_error, false).expect("gentufa json");

        assert_eq!(json_status, CliStatus::Success);
        assert!(json_error.is_empty());
        let json_stdout = String::from_utf8(json_output).expect("json stdout utf8");
        assert!(json_stdout.contains("\"phonemes\": \"vaŭ\""));
        assert!(json_stdout.contains("\"span\": [8, 8]"));
        assert!(json_stdout.contains("\"elided\": true"));

        // Transparent one-field products, direct struct fields, chain links, and damaged inputs (#1289).
        for (source, expected_status, expected_elided) in [
            ("li pa", CliStatus::Success, &["boĭ", "lo'o", "vaŭ"][..]),
            ("li pa toi", CliStatus::Failure, &["boĭ", "lo'o", "vaŭ"][..]),
            (
                "li pa du su'i re li",
                CliStatus::Failure,
                &["boĭ", "lo'o", "vaŭ"][..],
            ),
            ("be lo mlatu", CliStatus::Success, &["ku", "be'o"][..]),
            (
                "mi broda be lo mlatu",
                CliStatus::Success,
                &["ku", "be'o", "vaŭ"][..],
            ),
            (
                "mi klama gi'e cadzu",
                CliStatus::Success,
                &["vaŭ", "vaŭ", "vaŭ"][..],
            ),
            (
                "mi xi vei pa",
                CliStatus::Success,
                &["boĭ", "ve'o", "vaŭ"][..],
            ),
            ("mi xi by", CliStatus::Success, &["boĭ", "vaŭ"][..]),
            (
                "lo mlatu je ke lo gerku",
                CliStatus::Success,
                &["ku", "ku", "ke'e", "vaŭ"][..],
            ),
            (
                "nu'i ga mi gi do",
                CliStatus::Success,
                &["nu'u", "nu'u", "vaŭ"][..],
            ),
        ] {
            let cli = Cli::try_parse_from([
                "jbotci",
                "gentufa",
                "--show-elided",
                "--format",
                "json",
                "--indent",
                "0",
                source,
            ])
            .expect("gentufa json parses");
            let mut out = Vec::new();
            let mut err = Vec::new();
            let status = run_cli(cli, &mut out, &mut err, false).expect("gentufa json runs");
            assert_eq!(status, expected_status, "status for {source:?}");
            let parsed: serde_json::Value =
                serde_json::from_slice(&out).expect("valid JSON output");
            let mut actual_elided = Vec::new();
            collect_cli_json_elided_phonemes(&parsed, &mut actual_elided);
            assert_eq!(
                actual_elided, expected_elided,
                "elided JSON leaves for {source:?}"
            );
        }
    });
}

#[requires(true)]
#[ensures(true)]
fn collect_cli_json_elided_phonemes<'a>(value: &'a serde_json::Value, out: &mut Vec<&'a str>) {
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                collect_cli_json_elided_phonemes(item, out);
            }
        }
        serde_json::Value::Object(map) => {
            if matches!(map.get("elided"), Some(serde_json::Value::Bool(true))) {
                if let Some(phonemes) = map.get("phonemes").and_then(serde_json::Value::as_str) {
                    out.push(phonemes);
                }
                return;
            }
            for child in map.values() {
                collect_cli_json_elided_phonemes(child, out);
            }
        }
        _ => {}
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_show_elided_renders_bracket_terminators() {
    run_on_normal_stack(|| {
        assert_eq!(
            run_success_bytes(&["jbotci", "gentufa", "mi", "klama"]),
            "(mi kláma)\n".as_bytes()
        );
        assert_eq!(
            run_success_bytes(&["jbotci", "gentufa", "--show-elided", "mi", "klama"]),
            "(mi [kláma vaŭ])\n".as_bytes()
        );
    });
}

/// An elided cmavo looks the same as the typed cmavo (#1450).
#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_writes_an_elided_cmavo_like_the_typed_word() {
    run_on_normal_stack(|| {
        let gentufa = |options: &[&str], text: &str| {
            let mut args = vec!["jbotci", "gentufa", "--show-elided"];
            args.extend_from_slice(options);
            args.push(text);
            run_cli_capture(&args, false)
        };
        for (options, expected) in [
            (&[][..], "(mi [kláma vaŭ])\n"),
            (&["--format", "plain"], "mi kláma vaŭ\n"),
            (&["--format", "mekso/gfm"], "mi kláma vaŭ\n"),
            (&["--format", "mekso/mathml"], "mi kláma vaŭ\n"),
            (&["--mark-glides", "none"], "(mi [kláma vau])\n"),
            (&["--mark-stress", "none"], "(mi [klama vaŭ])\n"),
            (&["--mark-stress", "caps"], "(mi [klAma vaŭ])\n"),
            (&["--ascii"], "(mi [klama vau])\n"),
            (&["--orthography", "cyrillic"], "(ми [кла\u{301}ма ваў])\n"),
            (
                &["--orthography", "zbalermorna"],
                "(\u{ed87}\u{eda2} [\u{ed82}\u{ed84}\u{eda0}\u{ed98}\u{ed87}\u{eda0} \
                 \u{ed93}\u{eda9}])\n",
            ),
        ] {
            for text in ["mi klama", "mi klama vau"] {
                let run = gentufa(options, text);
                assert_eq!(run.status, CliStatus::Success, "{options:?} {text}");
                assert_eq!(run.stdout, expected, "{options:?} {text}");
            }
        }
        // These texts reach the other cmavo that end in a diphthong. The
        // `lo'oi` and `no'oi` constructions are experimental, and the last
        // text is a recovered parse.
        for (text, status, expected) in [
            (
                "mi djica lo nu do klama",
                CliStatus::Success,
                "mi djíca lo nu do kláma vaŭ keĭ ku vaŭ\n",
            ),
            ("to mi klama", CliStatus::Success, "to mi kláma vaŭ toĭ\n"),
            (
                "lo'oi mi klama",
                CliStatus::Success,
                "lo'oĭ mi kláma vaŭ ku'aŭ vaŭ\n",
            ),
            (
                "mi klama no'oi do cadzu",
                CliStatus::Success,
                "mi kláma no'oĭ do cádzu vaŭ ku'oĭ vaŭ\n",
            ),
            (
                "li pa toi",
                CliStatus::Failure,
                "li pa ‼toi‼ boĭ lo'o vaŭ\n",
            ),
        ] {
            let run = gentufa(&["--format", "plain"], text);
            assert_eq!(run.status, status, "{text}: {}", run.stderr);
            assert_eq!(run.stdout, expected, "{text}");
        }
    });
}

/// The gloss of an elided cmavo names that cmavo in every orthography (#1450).
#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_blocks_gloss_an_elided_cmavo_in_every_orthography() {
    run_on_normal_stack(|| {
        for (orthography, vau) in [
            ("latin", "vaŭ"),
            ("cyrillic", "ваў"),
            ("zbalermorna", "\u{ed93}\u{eda9}"),
        ] {
            for compounds in [None, Some("--no-compounds")] {
                let mut args = vec!["jbotci", "gentufa", "--format", "blocks"];
                args.extend(["--show-elided", "--show-glosses"]);
                args.extend(["--orthography", orthography]);
                args.extend(compounds);
                args.push("mi klama");
                let svg = orthography_stdout(&args);
                assert!(svg.contains(&format!(">{vau}</text>")), "{svg}");
                assert!(svg.contains(">end simple bridi</text>"), "{svg}");
                assert!(!svg.contains("benefiting from"), "{svg}");
            }
        }
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_blocks_svg_honors_compound_gloss_and_elided_controls() {
    run_on_normal_stack(|| {
        let coalesced = String::from_utf8(run_success_bytes(&[
            "jbotci",
            "gentufa",
            "--format",
            "blocks",
            "mi pa moi klama",
        ]))
        .expect("SVG is UTF-8");
        assert!(coalesced.contains(">pa moĭ</text>"), "{coalesced}");
        for text in [
            "pa",
            "moĭ",
            "ordinal selbri",
            "vaŭ",
            "first (having no predecessor)",
        ] {
            assert!(
                !coalesced.contains(&format!(">{text}</text>")),
                "{text}: {coalesced}"
            );
        }

        let separate = String::from_utf8(run_success_bytes(&[
            "jbotci",
            "gentufa",
            "--format",
            "blocks",
            "--no-compounds",
            "mi pa moi klama",
        ]))
        .expect("SVG is UTF-8");
        for text in ["pa", "moĭ", "ordinal selbri"] {
            assert!(
                separate.contains(&format!(">{text}</text>")),
                "{text}: {separate}"
            );
        }
        assert!(!separate.contains(">pa moĭ</text>"), "{separate}");

        let glossed = String::from_utf8(run_success_bytes(&[
            "jbotci",
            "gentufa",
            "--format",
            "blocks",
            "--show-glosses",
            "mi pa moi klama",
        ]))
        .expect("SVG is UTF-8");
        assert!(glossed.contains(">pa moĭ</text>"), "{glossed}");
        for gloss in ["me", "first (having no predecessor)", "come"] {
            assert!(
                glossed.contains(&format!(">{gloss}</text>")),
                "{gloss}: {glossed}"
            );
        }

        let plain = String::from_utf8(run_success_bytes(&[
            "jbotci", "gentufa", "--format", "blocks", "mi klama",
        ]))
        .expect("SVG is UTF-8");
        assert!(!plain.contains(">vaŭ</text>"), "{plain}");
        let elided = String::from_utf8(run_success_bytes(&[
            "jbotci",
            "gentufa",
            "--format",
            "blocks",
            "--show-elided",
            "mi klama",
        ]))
        .expect("SVG is UTF-8");
        assert!(elided.contains(">vaŭ</text>"), "{elided}");
        assert!(elided.contains(">bridi tail</text>"), "{elided}");
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_recovered_blocks_svg_honors_display_controls() {
    run_on_normal_stack(|| {
        let source = "ba pu mi ku i do";
        let coalesced =
            run_cli_capture(&["jbotci", "gentufa", "--format", "blocks", source], false);
        assert_eq!(coalesced.status, CliStatus::Failure);
        assert!(!coalesced.stderr.is_empty());
        assert_eq!(coalesced.stdout.matches("data-role=\"error\"").count(), 1);
        assert!(
            coalesced.stdout.contains(">ba pu</text>"),
            "{}",
            coalesced.stdout
        );
        assert!(
            !coalesced.stdout.contains(">vaŭ</text>"),
            "{}",
            coalesced.stdout
        );

        let separate = run_cli_capture(
            &[
                "jbotci",
                "gentufa",
                "--format",
                "blocks",
                "--no-compounds",
                source,
            ],
            false,
        );
        assert_eq!(separate.status, CliStatus::Failure);
        assert_eq!(separate.stderr, coalesced.stderr);
        for text in ["ba", "pu", "time tense"] {
            assert!(
                separate.stdout.contains(&format!(">{text}</text>")),
                "{text}: {}",
                separate.stdout
            );
        }
        assert!(
            !separate.stdout.contains(">ba pu</text>"),
            "{}",
            separate.stdout
        );

        let decorated = run_cli_capture(
            &[
                "jbotci",
                "gentufa",
                "--format",
                "blocks",
                "--show-elided",
                "--show-glosses",
                source,
            ],
            false,
        );
        assert_eq!(decorated.status, CliStatus::Failure);
        assert_eq!(decorated.stderr, coalesced.stderr);
        assert_eq!(decorated.stdout.matches("data-role=\"error\"").count(), 1);
        assert_eq!(decorated.stdout.matches(">vaŭ</text>").count(), 2);
        assert!(
            decorated.stdout.contains(">ba pu</text>"),
            "{}",
            decorated.stdout
        );
        for gloss in ["will have been", "me", "end simple bridi", "you"] {
            assert!(
                decorated.stdout.contains(&format!(">{gloss}</text>")),
                "{gloss}: {}",
                decorated.stdout
            );
        }
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn bare_trace_before_text_uses_default_trace_level() {
    run_on_normal_stack(|| {
        let source = "gleki ku klama zei klama";
        let bare = run_cli_capture(&["jbotci", "gentufa", "--trace", source], false);
        let explicit = run_cli_capture(&["jbotci", "gentufa", "--trace=1", source], false);
        assert_eq!(bare.status, CliStatus::Failure);
        assert_eq!(bare.status, explicit.status);
        assert_eq!(bare.stdout, explicit.stdout);
        assert_eq!(bare.stderr, explicit.stderr);
        assert!(bare.stdout.contains('‼'));
        assert!(bare.stderr.contains("-> text @"), "{}", bare.stderr);
        assert!(bare.stderr.contains("syntax.unexpected-cmavo"));
        assert!(!bare.stderr.contains("\n  tok "));
        assert!(!bare.stderr.contains("\n  <- "));
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_color_policy_controls_ansi() {
    run_on_normal_stack(|| {
        for (color, policy, expected) in [
            ("--color=always", CliColorPolicy::same(false), true),
            ("--color=never", CliColorPolicy::same(true), false),
            (
                "--color=auto",
                CliColorPolicy {
                    stdout: false,
                    stderr: true,
                },
                true,
            ),
            (
                "--color=auto",
                CliColorPolicy {
                    stdout: true,
                    stderr: false,
                },
                false,
            ),
        ] {
            let cli =
                Cli::try_parse_from(["jbotci", "gentufa", color, "--trace=sumti:3", "mi klama"])
                    .expect("color trace parses");
            let mut error = Vec::new();
            let status = run_cli_with_color_policy_and_width(
                cli,
                &mut std::io::sink(),
                &mut error,
                policy,
                80,
            )
            .expect("color trace run");
            assert_eq!(status, CliStatus::Success);
            let stderr = String::from_utf8(error).expect("stderr utf8");
            // Valid input emits no diagnostic. Require styling on an event
            // line too, so a colored header alone cannot pass this test.
            let event = stderr
                .lines()
                .find(|line| line.contains("sumti") && line.contains("->"))
                .expect("sumti entry event");
            assert_eq!(event.contains("\x1b["), expected, "{stderr}");
            assert_eq!(stderr.contains("\x1b["), expected, "{stderr}");
            assert!(!stderr.contains("error["));
            assert!(!stderr.contains("warning["));
        }
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn detailed_syntax_error_color_controls_word_braces() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from([
            "jbotci",
            "gentufa",
            "--color=always",
            "--detailed-errors",
            "mi",
            "cu",
        ])
        .expect("gentufa color parses");
        let mut output = Vec::new();
        let mut error = Vec::new();
        let status = run_cli(cli, &mut output, &mut error, false).expect("gentufa run");

        assert_eq!(status, CliStatus::Failure);
        let stdout = std::str::from_utf8(&output).expect("stdout utf8");
        assert!(stdout.contains('‼'), "{stdout}");
        let stderr = String::from_utf8(error).expect("stderr utf8");
        assert!(stderr.contains("\x1b["));
        assert!(stderr.contains("lo'ai"));
        assert!(!stderr.contains("{lo'ai}"));
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_detailed_morphology_errors_show_detail_note() {
    let cli = Cli::try_parse_from(["jbotci", "vlasei", "--detailed-errors", "aa"])
        .expect("vlasei detailed parses");
    let mut output = Vec::new();
    let mut error = Vec::new();
    let status = run_cli(cli, &mut output, &mut error, false).expect("vlasei run");

    assert_eq!(status, CliStatus::Failure);
    let stdout = std::str::from_utf8(&output).expect("stdout utf8");
    assert!(stdout.contains('‼'), "{stdout}");
    let stderr = String::from_utf8(error).expect("stderr utf8");
    assert!(stderr.contains("morphology detail:"));
    assert!(stderr.contains("vowels in hiatus are not allowed"));
    assert!(stderr.contains("while parsing fu'ivla"));
    assert!(stderr.contains("reason"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_trace_writes_morphology_stderr() {
    let cli = Cli::try_parse_from(["jbotci", "vlasei", "--trace=1", "melxi,or."])
        .expect("vlasei trace parses");
    let mut output = Vec::new();
    let mut error = Vec::new();
    let status = run_cli(cli, &mut output, &mut error, false).expect("vlasei run");

    assert_eq!(status, CliStatus::Success);
    assert!(!output.is_empty());
    let stderr = String::from_utf8(error).expect("stderr utf8");
    assert!(stderr.contains("trace[morphology]"), "{stderr}");
    assert!(stderr.contains("-- morphology @"), "{stderr}");
    assert!(
        stderr.contains("morphology.warning.experimental-cgv"),
        "{stderr}"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn warning_context_includes_verbatim_quote_text() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from(["jbotci", "gentufa", "zo'oi", "gleki"])
            .expect("zo'oi warning parse");
        let mut output = Vec::new();
        let mut error = Vec::new();
        run_cli(cli, &mut output, &mut error, false).expect("gentufa warning run");

        let stderr = String::from_utf8(error).expect("stderr utf8");
        assert!(stderr.contains("ZOhOI single-word foreign quote"));
        assert!(stderr.contains("zo'oi gleki"));
        assert!(stderr.contains("syntax.warning.experimental-zoh-oi-quote"));
        assert!(!stderr.contains("<5 chars>"));
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_raw_output_is_debug_syntax_parse() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from(["jbotci", "gentufa", "--format", "raw", "mi", "klama"])
            .expect("gentufa raw");
        let mut output = Vec::new();
        let mut error = Vec::new();
        run_cli(cli, &mut output, &mut error, false).expect("gentufa run");
        assert!(error.is_empty());
        let output = String::from_utf8(output).expect("utf8");
        assert!(output.starts_with("TextSyntax {"));
        assert!(output.contains("BridiStatementSyntax"));
        assert!(!output.contains("SyntaxValue"));
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_raw_indent_zero_uses_compact_debug() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from([
            "jbotci", "gentufa", "--format", "raw", "--indent", "0", "mi", "klama",
        ])
        .expect("gentufa raw indent zero");
        let mut output = Vec::new();
        let mut error = Vec::new();
        run_cli(cli, &mut output, &mut error, false).expect("gentufa raw run");
        assert!(error.is_empty());
        let output = String::from_utf8(output).expect("utf8");
        assert!(!output.trim_end().contains('\n'));
        assert!(output.starts_with("TextSyntax {"));
        assert!(output.contains("BridiStatementSyntax"));
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_raw_rejects_nonzero_indent() {
    let cli = Cli::try_parse_from([
        "jbotci", "gentufa", "--format", "raw", "--indent", "2", "mi", "klama",
    ])
    .expect("gentufa raw indent parses");
    let error = run_cli(cli, &mut Vec::new(), &mut Vec::new(), false)
        .expect_err("raw nonzero indent rejected");
    assert!(error.to_string().contains("only supports `0`"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_show_defs_prepends_dictionary_cards() {
    let output = run_success_stdout(&[
        "jbotci",
        "gentufa",
        "--show-defs",
        "--color=never",
        "mi",
        "klama",
    ]);
    assert!(output.starts_with("1. mi | by: officialdata | cmavo: KOhA3"));
    assert!(output.contains("\n2. klama | by: officialdata | gismu"));
    assert!(output.contains("  definitions:"));
    assert!(output.contains("\n\n(mi kláma)"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_show_defs_rejects_non_text_formats_before_parsing() {
    let dir = tempfile::tempdir().expect("tempdir");
    for (format, expected_error) in [
        (
            "json",
            "--show-defs requires a text format and cannot be used with --format json",
        ),
        (
            "raw",
            "--show-defs requires a text format and cannot be used with --format raw",
        ),
        (
            "blocks",
            "`--show-defs` is not supported with `--format blocks`",
        ),
    ] {
        for text in ["mi klama", "mi klama be"] {
            for prefill in [false, true] {
                let path = dir.path().join(format!(
                    "defs-reject-{format}-{}-{prefill}.out",
                    if text == "mi klama" { "ok" } else { "rec" }
                ));
                if prefill {
                    fs::write(&path, b"KEEP").expect("write KEEP");
                }
                let path_arg = path.to_string_lossy().into_owned();
                let cli = Cli::try_parse_from([
                    "jbotci",
                    "gentufa",
                    "--format",
                    format,
                    "--show-defs",
                    "-o",
                    path_arg.as_str(),
                    "--color=never",
                    text,
                ])
                .expect("args parse");
                let mut stdout = Vec::new();
                let mut stderr = Vec::new();
                let error = run_cli(cli, &mut stdout, &mut stderr, false)
                    .expect_err("non-text format must reject --show-defs");
                assert_eq!(error.to_string(), expected_error, "{format} {text}");
                assert!(stdout.is_empty(), "{format} {text}");
                assert!(stderr.is_empty(), "{format} {text}");
                if prefill {
                    assert_eq!(fs::read(&path).expect("KEEP preserved"), b"KEEP");
                } else {
                    assert!(!path.exists(), "fresh file must stay absent");
                }
            }
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_show_defs_control_prepends_cards_on_success_and_omits_on_recovery_for_text_formats() {
    let dir = tempfile::tempdir().expect("tempdir");
    for format in ["tree", "brackets", "plain", "mekso/gfm", "mekso/mathml"] {
        for (text, expected_status) in [
            ("mi klama", CliStatus::Success),
            ("mi klama be", CliStatus::Failure),
        ] {
            let plain_run = run_cli_capture(
                &[
                    "jbotci",
                    "gentufa",
                    "--format",
                    format,
                    "--color=never",
                    text,
                ],
                false,
            );
            assert_eq!(plain_run.status, expected_status, "{format} {text}");

            for prefill in [false, true] {
                let path = dir.path().join(format!(
                    "defs-ok-{}-{}-{prefill}.out",
                    format.replace('/', "_"),
                    if expected_status == CliStatus::Success {
                        "ok"
                    } else {
                        "rec"
                    }
                ));
                if prefill {
                    fs::write(&path, b"KEEP").expect("write KEEP");
                }
                let path_arg = path.to_string_lossy().into_owned();
                let cli = Cli::try_parse_from([
                    "jbotci",
                    "gentufa",
                    "--format",
                    format,
                    "--show-defs",
                    "-o",
                    path_arg.as_str(),
                    "--color=never",
                    text,
                ])
                .expect("args parse");
                let mut stdout = Vec::new();
                let mut stderr = Vec::new();
                let status = run_cli(cli, &mut stdout, &mut stderr, false)
                    .expect("text format with --show-defs runs");
                assert_eq!(status, expected_status, "{format} {text}");
                assert!(stdout.is_empty(), "{format} {text}");
                assert_eq!(
                    String::from_utf8(stderr).expect("stderr UTF-8"),
                    plain_run.stderr,
                    "{format} {text}"
                );
                let written = fs::read_to_string(&path).expect("read output file");
                if expected_status == CliStatus::Success {
                    let prefix = written
                        .strip_suffix(&plain_run.stdout)
                        .unwrap_or_else(|| panic!("{format}: expected cards before body"));
                    if format == "mekso/gfm" {
                        assert!(
                            prefix.starts_with("1\\. mi \\| by: officialdata \\| cmavo: KOhA3"),
                            "{format}: {prefix}"
                        );
                    } else {
                        assert!(
                            prefix.starts_with("1. mi | by: officialdata | cmavo: KOhA3"),
                            "{format}: {prefix}"
                        );
                    }
                    assert!(prefix.contains("klama"), "{format}: {prefix}");
                } else {
                    assert_eq!(written, plain_run.stdout, "{format}: recovery omits defs");
                }
            }
        }
    }

    // Verify help lists the five text formats and states recovery omits definitions.
    let error = Cli::try_parse_from(["jbotci", "gentufa", "--help"]).expect_err("help");
    assert_eq!(error.kind(), ErrorKind::DisplayHelp);
    let help = error
        .to_string()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for token in [
        "--show-defs",
        "tree",
        "brackets",
        "plain",
        "mekso/gfm",
        "mekso/mathml",
        "Recovery parses omit definitions",
    ] {
        assert!(help.contains(token), "missing `{token}` in help: {help}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_old_definition_flags_are_removed() {
    assert_eq!(
        Cli::try_parse_from(["jbotci", "gentufa", "--defs", "mi", "klama"])
            .expect_err("defs flag removed")
            .kind(),
        ErrorKind::UnknownArgument
    );
    assert_eq!(
        Cli::try_parse_from(["jbotci", "gentufa", "--skicu", "mi", "klama"])
            .expect_err("skicu flag removed")
            .kind(),
        ErrorKind::UnknownArgument
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_color_flag_forces_ansi_bracket_output() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from(["jbotci", "gentufa", "--color", "mi", "klama"])
            .expect("gentufa color");
        assert_eq!(cli.color, concolor_clap::ColorChoice::Always);
        let mut output = Vec::new();
        let mut error = Vec::new();
        run_cli(cli, &mut output, &mut error, false).expect("gentufa color run");
        assert!(error.is_empty());
        let output = String::from_utf8(output).expect("utf8");
        assert!(output.contains("\x1b["));
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_color_flag_forces_ansi_tree_output() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from([
            "jbotci", "gentufa", "--color", "--format", "vipcihe", "mi", "klama",
        ])
        .expect("gentufa tree color");
        let mut output = Vec::new();
        let mut error = Vec::new();
        run_cli(cli, &mut output, &mut error, false).expect("gentufa tree color run");
        assert!(error.is_empty());
        let output = String::from_utf8(output).expect("utf8");
        assert!(output.contains("\x1b[94mBridiWithLeadingTerms\x1b[39m"));
        assert!(output.contains("\x1b[94mGismu\x1b[39m"));
        assert!(output.contains("\x1b[94mCmavo\x1b[39m"));
        assert!(output.contains("\x1b[33m\"mi\"\x1b[39m"));
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_runs_reported_color_case_on_normal_cli_stack() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from([
            "jbotci", "gentufa", "--color", "gleki", "je", "klama", "zei", "klama",
        ])
        .expect("gentufa color");
        let mut output = Vec::new();
        let mut error = Vec::new();
        run_cli(cli, &mut output, &mut error, false).expect("gentufa color run");
        assert!(error.is_empty());
        let output = String::from_utf8(output).expect("utf8");
        assert!(output.contains("\x1b["));
        assert!(output.contains("gléki"));
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn color_never_disables_ansi_output() {
    run_on_normal_stack(|| {
        let cli = Cli::try_parse_from(["jbotci", "gentufa", "--color=never", "mi", "klama"])
            .expect("gentufa color never");
        assert_eq!(cli.color, concolor_clap::ColorChoice::Never);

        let mut output = Vec::new();
        let mut error = Vec::new();
        run_cli(cli, &mut output, &mut error, true).expect("gentufa color never run");

        let output = String::from_utf8(output).expect("utf8");
        assert!(!output.contains("\x1b["));
        assert!(error.is_empty());
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_exact_found_outputs_dictionary_card() {
    let run = run_cli_capture(&["jbotci", "vlacku", "--valsi", "klama"], false);

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(
        run.stdout
            .contains("1. klama | by: officialdata | gismu | similarity: 100% | votes: ∞")
    );
    assert!(run.stdout.contains("  rafsi: "));
    assert!(run.stdout.contains("  glosses:"));
    assert!(run.stdout.contains("  definitions:"));

    for query in ["шой", "\u{ed86}\u{eda8}"] {
        let run = run_cli_capture(&["jbotci", "vlacku", "--valsi", query], false);

        assert_eq!(run.status, CliStatus::Success, "{query}");
        assert!(run.stderr.is_empty(), "{}", run.stderr);
        assert!(
            run.stdout
                .contains("1. coi | by: officialdata | cmavo: COI | similarity: 100%"),
            "{query}: {}",
            run.stdout
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_uses_one_definition_place_map_for_definitions_and_notes() {
    let cases = [
        (
            "baldakyxa'i",
            "⟨1⟩ is a great sword for use against ⟨2⟩ by ⟨3⟩.",
        ),
        ("bircidni", "⟨1⟩ is an elbow of body ⟨2⟩."),
        ("barku'a", "⟨2⟩ = bartu₂. For \"balcony\", see {balni}."),
        ("brivla", "Derived from {bridi} and {valsi}, deleting b₃,"),
    ];

    for (word, expected) in cases {
        let run = run_cli_capture(&["jbotci", "vlacku", "--valsi", word], false);

        assert_eq!(run.status, CliStatus::Success, "{word}: {}", run.stderr);
        assert!(run.stderr.is_empty(), "{word}: {}", run.stderr);
        assert!(run.stdout.contains(expected), "{word}: {}", run.stdout);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_keeps_a_formula_endpoint_whole() {
    let run = run_cli_capture(&["jbotci", "vlacku", "--valsi", "bi'oi"], false);

    assert_eq!(run.status, CliStatus::Success, "{}", run.stderr);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(
        run.stdout.contains("interval between ⟨1⟩ and $x_1 + x_2$"),
        "{}",
        run.stdout
    );
    assert!(
        !run.stdout.contains("interval between ⟨1⟩ and ⟨1⟩"),
        "{}",
        run.stdout
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_glosses_reference_indexed_definition_places() {
    let run = run_cli_capture(&["jbotci", "vlacku", "--valsi", "seltictra"], false);

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(
        run.stdout.lines().any(|line| {
            line == "    known falsehood (⟨3⟩ may be aware of the falsehood, however the intended target of deception is ⟨4⟩)"
        }),
        "{}",
        run.stdout
    );
    assert!(!run.stdout.contains("$x_3$"), "{}", run.stdout);
    assert!(!run.stdout.contains("$x_4$"), "{}", run.stdout);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_etymology_references_indexed_definition_places() {
    let run = run_cli_capture(
        &["jbotci", "vlacku", "--show-etymology", "--valsi", "bu'ivla"],
        false,
    );

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(
        run.stdout.lines().any(|line| {
            line == "    bu + valsi. “valsi” was chosen because ⟨1⟩ quotes words and a “bu” also takes a single word."
        }),
        "{}",
        run.stdout
    );
    assert!(!run.stdout.contains("$x_1$"), "{}", run.stdout);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_section_fetch_outputs_default_section() {
    let run = run_cli_capture(
        &["jbotci", "cukta", "--section", "section-what-is-lojban"],
        false,
    );

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(run.stdout.starts_with("# 1.1. What is Lojban?"));
    assert!(run.stdout.contains("Lojban (pronounced"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_section_fetch_uses_plain_links() {
    let run = run_cli_capture(&["jbotci", "cukta", "--section", "9.6"], false);

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(!run.stdout.contains("]("), "{}", run.stdout);
    assert!(!run.stdout.contains("Parse"), "{}", run.stdout);
    assert!(
        run.stdout.contains("| mi | viska | do | sepi'o |"),
        "{}",
        run.stdout
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_book_alias_exact_word_search_uses_tagged_content() {
    let run = run_cli_capture(&["jbotci", "book", "--valsi", "lojban", "-n", "3"], false);

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert_in_order(
        &run.stdout,
        &[
            "### 1. 4.3. brivla",
            "### 2. Paragraph in 4.3. brivla",
            "### 3.",
        ],
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_word_phrase_respects_target_and_count() {
    for (target, expected) in [
        ("section", "### 1. 13.10."),
        ("paragraph", "No matches found."),
        ("example", "### 1. Example 13.70"),
    ] {
        let run = run_cli_capture(
            &[
                "jbotci", "cukta", "--valsi", "pei o'u", "--target", target, "-n", "1",
            ],
            false,
        );
        assert_eq!(run.status, CliStatus::Success);
        assert!(run.stderr.is_empty(), "{}", run.stderr);
        assert!(run.stdout.contains(expected), "{target}: {}", run.stdout);
        assert!(!run.stdout.contains("### 2."), "{}", run.stdout);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_exact_word_search_accepts_non_latin_query() {
    for query in ["шой", "\u{ed86}\u{eda8}"] {
        let run = run_cli_capture(&["jbotci", "cukta", "--valsi", query, "-n", "3"], false);

        assert_eq!(run.status, CliStatus::Success, "{query}");
        assert!(run.stderr.is_empty(), "{}", run.stderr);
        assert!(
            run.stdout.contains("the cmavo coi means “hello”"),
            "{query}: {}",
            run.stdout
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cukta_toc_outputs_table_of_contents() {
    let run = run_cli_capture(&["jbotci", "cukta", "--toc"], false);

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    let edition = jbotci_cll::cll_edition();
    assert!(run.stdout.starts_with(&format!("# {}\n", edition.title)));
    assert!(run.stdout.contains(&edition.version));
    assert!(run.stdout.contains(&edition.publisher));
    assert!(
        run.stdout
            .contains(&format!("Lineage: {}", edition.lineage()))
    );
    assert!(run.stdout.contains("## Table of Contents"));
    assert!(run.stdout.contains("1.1. What is Lojban?"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn semantic_search_reports_missing_setup_without_installing() {
    for args in [
        ["jbotci", "cukta", "lojban"],
        ["jbotci", "vlacku", "language"],
    ] {
        let model_dir = tempfile::tempdir().unwrap();
        let index_dir = tempfile::tempdir().unwrap();
        let run =
            run_cli_capture_with_embedding_dirs(&args, false, model_dir.path(), index_dir.path());

        assert_eq!(run.status, CliStatus::InvalidInput);
        assert!(run.stdout.is_empty(), "{}", run.stdout);
        assert_eq!(run.stderr.matches("jbotci setup --embedding").count(), 1);
        assert!(model_dir.path().read_dir().unwrap().next().is_none());
        assert!(index_dir.path().read_dir().unwrap().next().is_none());
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn setup_embedding_requires_a_setup_task() {
    let cli = Cli::try_parse_from(["jbotci", "setup"]).expect("setup parses");
    let mut output = Vec::new();
    let mut error = Vec::new();
    let result = run_cli(cli, &mut output, &mut error, false);

    assert!(result.is_err());
    assert!(output.is_empty());
    assert!(error.is_empty());
    assert!(
        result
            .expect_err("setup without task fails")
            .to_string()
            .contains("jbotci setup --embedding")
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn setup_embedding_rejects_unknown_model_without_download() {
    let cli = Cli::try_parse_from(["jbotci", "setup", "--embedding", "--model", "unknown-model"])
        .expect("setup parses");
    let mut output = Vec::new();
    let mut error = Vec::new();
    let result = run_cli(cli, &mut output, &mut error, false);

    assert!(result.is_err());
    assert!(output.is_empty());
    assert!(error.is_empty());
    assert!(
        result
            .expect_err("unknown model fails")
            .to_string()
            .contains("unsupported embedding model")
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn jvozba_outputs_best_lujvo_word() {
    let run = run_cli_capture(&["jbotci", "jvozba", "lojbo", "bangu"], false);

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert_eq!(run.stdout, "jbobau\n");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn jvozba_accepts_fixed_rafsi_and_cmevla_mode() {
    let run = run_cli_capture(
        &["jbotci", "jvozba", "--cmevla", "lojbo", "--rafsi", "bau"],
        false,
    );

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert_eq!(run.stdout, "jbobaus\n");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn jvozba_keeps_extended_name_forms_and_the_exact_added_s_base() {
    for (left, right, expected) in [
        ("spageti", "klama", "spageti'yklam\n"),
        ("spageti", "bajra", "spageti'ybaj\n"),
        ("dutyku'arka", "klama", "dutyku'arkyklam\n"),
        ("gosymantodi", "klama", "gosymantodi'yklam\n"),
        ("se", "velski'y'esku", "selyvelski'y'eskus\n"),
    ] {
        let run = run_cli_capture(&["jbotci", "jvozba", "--cmevla", left, right], false);
        assert_eq!(
            run.status,
            CliStatus::Success,
            "{left} {right}: {}",
            run.stderr
        );
        assert!(run.stderr.is_empty(), "{}", run.stderr);
        assert_eq!(run.stdout, expected, "{left} {right}");
    }
    let run = run_cli_capture(
        &[
            "jbotci", "jvozba", "--cmevla", "--rafsi", "spageti", "--rafsi", "enr",
        ],
        false,
    );
    assert_eq!(run.status, CliStatus::Success, "{}", run.stderr);
    assert_eq!(run.stdout, "spageti'y'enr\n");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn jvozba_rejects_option_like_positional_rafsi() {
    let error = Cli::try_parse_from(["jbotci", "jvozba", "lojbo", "-bau-"])
        .expect_err("fixed rafsi marker is not positional syntax");

    assert_eq!(error.kind(), ErrorKind::UnknownArgument);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn jvozba_rejects_unsupported_flags_with_clap() {
    let error = Cli::try_parse_from(["jbotci", "jvozba", "--detailed-errors", "lojbo"])
        .expect_err("jvozba does not expose detailed errors");

    assert_eq!(error.kind(), ErrorKind::UnknownArgument);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn jvozba_help_only_lists_supported_options() {
    let error = Cli::try_parse_from(["jbotci", "jvozba", "--help"]).expect_err("help");
    assert_eq!(error.kind(), ErrorKind::DisplayHelp);
    let help = error.to_string();

    assert!(help.contains("--cmevla"));
    assert!(help.contains("--rafsi"));
    assert!(help.contains("--color"));
    assert!(!help.contains("--detailed-errors"));
    assert!(!help.contains("--trace-phase"));
    assert!(!help.contains("--trace-list"));
    assert!(!help.contains("--ascii"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn jvozba_colorizes_segments_when_requested() {
    let run = run_cli_capture(&["jbotci", "jvozba", "--color", "lojbo", "bangu"], false);

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(run.stdout.contains("\x1b[32mjbo\x1b[39m"));
    assert!(run.stdout.contains("\x1b[35mbau\x1b[39m"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn jvozba_colorizes_cmevla_suffix_like_hyphen() {
    let run = run_cli_capture(
        &[
            "jbotci", "jvozba", "--color", "--cmevla", "birti", "--rafsi", "zba",
        ],
        false,
    );

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(
        run.stdout.contains("\x1b[32mbit\x1b[39m"),
        "{:?}",
        run.stdout
    );
    assert!(run.stdout.contains("\x1b[90my\x1b[39m"), "{:?}", run.stdout);
    assert!(
        run.stdout.contains("\x1b[35mzba\x1b[39m"),
        "{:?}",
        run.stdout
    );
    assert!(run.stdout.contains("\x1b[90ms\x1b[39m"), "{:?}", run.stdout);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn jvozba_colorizes_cmevla_final_consonant_rafsi_as_rafsi() {
    let run = run_cli_capture(
        &["jbotci", "jvozba", "--color", "--cmevla", "cmene", "valsi"],
        false,
    );

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(run.stdout.contains("\x1b[32mcme\x1b[39m"));
    assert!(run.stdout.contains("\x1b[35mval\x1b[39m"));
    assert!(!run.stdout.contains("\x1b[35mva\x1b[39m\x1b[90ml\x1b[39m"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn jvozba_entry_with_no_form_names_that_cause() {
    for (args, expected) in [
        (
            vec!["jbotci", "jvozba", "klama", "zei"],
            "The dictionary word `zei` gives no form that can end a word, so jvozba cannot use it.",
        ),
        (
            vec!["jbotci", "jvozba", "--cmevla", "klama", "zei"],
            "The dictionary word `zei` gives no form that can end a word, so jvozba cannot use it.",
        ),
        (
            vec!["jbotci", "jvozba", "klama", "abu zei sance"],
            "The dictionary word `abu zei sance` gives no form that can end a word, so jvozba cannot use it.",
        ),
        (
            vec!["jbotci", "jvozba", "--cmevla", "klama", "abu zei sance"],
            "The dictionary word `abu zei sance` gives no form that can end a word, so jvozba cannot use it.",
        ),
    ] {
        let cli = Cli::try_parse_from(args.clone()).expect("jvozba args");
        let error = run_cli(cli, &mut Vec::new(), &mut Vec::new(), false)
            .expect_err("an entry with no form cannot build");
        let message = error.to_string();
        assert!(message.contains(expected), "{args:?}: {message}");
        assert!(!message.contains("--cmevla to allow"), "{args:?}");
        assert!(!message.contains("No rafsi available"), "{args:?}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn jvozba_errors_match_v0_text() {
    let cli = Cli::try_parse_from(["jbotci", "jvozba", "lojbo"]).expect("jvozba args");
    let error = run_cli(cli, &mut Vec::new(), &mut Vec::new(), false).expect_err("jvozba error");

    assert_eq!(
        error.to_string(),
        "jvozba requires at least two rafsi-producing inputs."
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_outputs_table_for_canonical_command() {
    let run = run_cli_capture(&gimfihi_1995_sample_args("gimfihi", &[]), false);

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(run.stdout.contains("sources: cmn:uan → uan"));
    assert!(run.stdout.contains("sources: eng:ekspekt → ekspekt"));
    assert!(run.stdout.contains("winner:"));
    assert!(run.stdout.contains("mark  gismu  score"));
    assert!(run.stdout.contains("*"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_table_shows_bracketed_ipa_and_its_resolved_source() {
    let run = run_cli_capture(
        &[
            "jbotci",
            "gimfihi",
            "--source",
            "eng:100:[kæt]",
            "--check-collisions",
            "none",
            "--count",
            "1",
        ],
        false,
    );

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(run.stdout.contains("sources: eng:[kæt] → kat"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_json_uses_preset_weights_and_explicit_overrides() {
    let run = run_cli_capture(
        &gimfihi_1995_sample_args_with_eng("gimfihi", "eng:250:ekspekt", &["--format", "json"]),
        false,
    );

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    let json: serde_json::Value = serde_json::from_str(&run.stdout).expect("json output");
    let sources = json["resolved-sources"].as_array().expect("sources");
    let cmn = sources
        .iter()
        .find(|source| source["language"] == "cmn")
        .expect("cmn source");
    assert_eq!(cmn["weight"], 347);
    let eng = sources
        .iter()
        .find(|source| source["language"] == "eng")
        .expect("eng source");
    assert_eq!(eng["weight"], 250);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_check_collisions_changes_filtered_winner() {
    let without_collisions = run_cli_capture(
        &gimfihi_1995_sample_args("gimfihi", &["--check-collisions", "none"]),
        false,
    );
    let with_collisions = run_cli_capture(
        &gimfihi_1995_sample_args("gimfihi", &["--check-collisions", "all"]),
        false,
    );

    assert_eq!(without_collisions.status, CliStatus::Success);
    assert_eq!(with_collisions.status, CliStatus::Success);
    assert!(without_collisions.stdout.contains("winner: kanpe"));
    assert!(!with_collisions.stdout.contains("winner: kanpe"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_json_includes_highlighted_candidate_outside_count() {
    let run = run_cli_capture(
        &gimfihi_1995_sample_args(
            "gimfihi",
            &[
                "--check-collisions",
                "none",
                "--count",
                "1",
                "--highlight",
                "nanpe",
                "--format",
                "json",
            ],
        ),
        false,
    );

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    let json: serde_json::Value = serde_json::from_str(&run.stdout).expect("json output");
    assert_eq!(json["highlighted-word"], "nanpe");
    let candidates = json["candidates"].as_array().expect("candidates");
    assert!(candidates.len() >= 2);
    assert!(
        candidates
            .iter()
            .any(|candidate| candidate["word"] == "nanpe" && candidate["highlighted"] == true)
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gimfihi_rejects_incomplete_preset_language_set() {
    let cli = Cli::try_parse_from([
        "jbotci",
        "gimfihi",
        "--preset",
        "1995",
        "--source",
        "eng::ekspekt",
    ])
    .expect("gimfihi args");
    let error = run_cli(cli, &mut Vec::new(), &mut Vec::new(), false).expect_err("gimfihi error");
    assert!(
        error
            .to_string()
            .contains("preset source language `cmn` is missing")
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_exact_valid_missing_outputs_classification_card() {
    let run = run_cli_capture(&["jbotci", "vlacku", "--valsi", "brodax"], false);

    assert_eq!(run.status, CliStatus::ValidMissing);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(run.stdout.contains("1. brodax | cmevla"));
    assert!(!run.stdout.contains("  rafsi:"));
    assert!(!run.stdout.contains("  glosses:"));
    // Issue #709: dictionary-absent words are explicitly flagged where the
    // definition would appear instead of rendering as a definition-less entry.
    assert!(run.stdout.contains("  definitions:"));
    assert!(run.stdout.contains("    not in dictionary"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_missing_card_after_a_stream_modifier_shows_no_class() {
    // A modifier-changed word list gives a missing-entry card with no
    // class, and one plain word keeps its class. The search-level test
    // covers the brief examples (`mi klama si`, `klama fa'o`, `y klama`)
    // with an empty dictionary, where the missing card is the result.
    let run = run_cli_capture(
        &[
            "jbotci",
            "vlacku",
            "--color=never",
            "--valsi",
            "blable fa'o",
        ],
        false,
    );
    assert_eq!(run.status, CliStatus::ValidMissing);
    assert!(run.stdout.starts_with("1. blable\n"), "{}", run.stdout);
    assert!(run.stdout.contains("    not in dictionary"));
    let run = run_cli_capture(
        &["jbotci", "vlacku", "--color=never", "--valsi", "blable"],
        false,
    );
    assert_eq!(run.status, CliStatus::ValidMissing);
    assert!(
        run.stdout.starts_with("1. blable | lujvo\n"),
        "{}",
        run.stdout
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_exact_invalid_word_reports_invalid_input_status() {
    let run = run_cli_capture(&["jbotci", "vlacku", "--valsi", "aa"], false);

    assert_eq!(run.status, CliStatus::InvalidInput);
    assert!(run.stdout.is_empty(), "{}", run.stdout);
    assert!(
        run.stderr
            .contains(&format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}aa"))
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_invalid_word_with_entry_outputs_card_and_warning() {
    let run = run_cli_capture(
        &[
            "jbotci",
            "vlacku",
            "--decompose-lujvo",
            "--valsi",
            "fa'onai",
        ],
        false,
    );

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stdout.contains("1. fa'onai"), "{}", run.stdout);
    assert!(
        run.stdout.contains(INVALID_LOJBAN_WORD_CARD_MESSAGE),
        "{}",
        run.stdout
    );
    assert!(!run.stdout.contains("decomposition:"), "{}", run.stdout);
    assert!(
        run.stderr
            .contains(&format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}fa'onai"))
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_lexical_magic_word_has_no_false_morphology_warning() {
    let run = run_cli_capture(&["jbotci", "vlacku", "--valsi", "zo"], false);

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(run.stdout.contains("1. zo"), "{}", run.stdout);
    assert!(!run.stdout.contains(INVALID_LOJBAN_WORD_CARD_MESSAGE));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_cyrillic_fallback_uses_the_transliterated_lookup_key() {
    let run = run_cli_capture(&["jbotci", "vlacku", "--valsi", "фа'онай"], false);

    assert_eq!(run.status, CliStatus::Success, "{}", run.stderr);
    assert!(run.stdout.contains("1. fa'onai"), "{}", run.stdout);
    assert!(run.stdout.contains(INVALID_LOJBAN_WORD_CARD_MESSAGE));
    assert!(run.stderr.contains("фа'онай"), "{}", run.stderr);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_punctuation_only_query_reports_invalid_input_status() {
    let run = run_cli_capture(&["jbotci", "vlacku", "--valsi", "!!!"], false);

    assert_eq!(run.status, CliStatus::InvalidInput);
    assert!(run.stdout.is_empty(), "{}", run.stdout);
    assert!(
        run.stderr
            .contains(&format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}!!!"))
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_rafsi_lookup_returns_source_entry() {
    let run = run_cli_capture(&["jbotci", "vlacku", "--rafsi", "kla"], false);

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(
        run.stdout
            .contains("1. klama | by: officialdata | gismu | similarity: 100% | votes: ∞")
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_surfaces_extracted_rafsi_in_both_directions() {
    // Issue #768: rafsi recovered from prose are ordinary rafsi on the card
    // and resolve back to their gismu through the rafsi index.
    let word_run = run_cli_capture(&["jbotci", "vlacku", "--valsi", "celdi"], false);

    assert_eq!(word_run.status, CliStatus::Success);
    assert!(word_run.stderr.is_empty(), "{}", word_run.stderr);
    assert!(word_run.stdout.contains("1. celdi | by: blamaa"));
    assert!(word_run.stdout.contains("  rafsi: cle"));

    let rafsi_run = run_cli_capture(&["jbotci", "vlacku", "--rafsi", "cle"], false);

    assert_eq!(rafsi_run.status, CliStatus::Success);
    assert!(rafsi_run.stderr.is_empty(), "{}", rafsi_run.stderr);
    assert!(rafsi_run.stdout.contains("1. celdi | by: blamaa"));

    // A word with two extracted rafsi lists both.
    let multi_run = run_cli_capture(&["jbotci", "vlacku", "--valsi", "loglo"], false);

    assert_eq!(multi_run.status, CliStatus::Success);
    assert!(multi_run.stdout.contains("  rafsi: glo log"));

    // The refresh audit removes the competing xe'e claim from xekce.
    let retained_run = run_cli_capture(&["jbotci", "vlacku", "--valsi", "xekce"], false);
    assert_eq!(retained_run.status, CliStatus::Success);
    assert!(
        retained_run
            .stdout
            .lines()
            .any(|line| line == "  rafsi: xec")
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_lujvo_outputs_headword_decomposition_then_sources() {
    let run = run_cli_capture(
        &["jbotci", "vlacku", "--ascii", "--lujvo", "mivyselbai"],
        false,
    );

    assert_eq!(run.status, CliStatus::ValidMissing);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(run.stdout.contains("1. mivyselbai | lujvo"));
    assert!(run.stdout.contains("  decomposition: miv~y~sel~bai"));
    assert_in_order(
        &run.stdout,
        &[
            "1. mivyselbai | lujvo",
            "2. jmive | by: officialdata | gismu",
            "3. se | by: officialdata | cmavo: SE",
            "4. bapli | by: officialdata | gismu",
        ],
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_lujvo_outputs_unresolved_final_part_and_exact_word_card() {
    let run = run_cli_capture(
        &["jbotci", "vlacku", "--ascii", "--lujvo", "jetcybolxada"],
        false,
    );

    assert_eq!(run.status, CliStatus::ValidMissing);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(run.stdout.contains("1. jetcybolxada | lujvo"));
    assert!(run.stdout.contains("  decomposition: jetc~y~bolxada"));
    assert_in_order(
        &run.stdout,
        &[
            "1. jetcybolxada | lujvo",
            "2. jetce | by: officialdata | gismu",
            "3. bolxada | by: Ilmen | fu'ivla",
        ],
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_lujvo_outputs_unknown_final_full_word_card() {
    let run = run_cli_capture(
        &["jbotci", "vlacku", "--ascii", "--lujvo", "jetcyblorvuku"],
        false,
    );

    assert_eq!(run.status, CliStatus::ValidMissing);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(run.stdout.contains("1. jetcyblorvuku | lujvo"));
    assert!(run.stdout.contains("  decomposition: jetc~y~blorvuku"));
    assert_in_order(
        &run.stdout,
        &[
            "1. jetcyblorvuku | lujvo",
            "2. jetce | by: officialdata | gismu",
            "3. blorvuku | fu'ivla",
        ],
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_decompose_lujvo_adds_decomposition_to_exact_lujvo_cards() {
    let run = run_cli_capture(
        &[
            "jbotci",
            "vlacku",
            "--ascii",
            "--decompose-lujvo",
            "--valsi",
            "mivyselbai",
        ],
        false,
    );

    assert_eq!(run.status, CliStatus::ValidMissing);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(run.stdout.contains("1. mivyselbai | lujvo"));
    assert!(run.stdout.contains("  decomposition: miv~y~sel~bai"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_decompose_lujvo_adds_decomposition_to_name_cards() {
    // A name built from rafsi that need no hyphen between them shows its
    // parts and the words behind them, the same as a lujvo does (#914).
    let run = run_cli_capture(
        &[
            "jbotci",
            "vlacku",
            "--ascii",
            "--decompose-lujvo",
            "--valsi",
            "feklat",
        ],
        false,
    );

    assert_eq!(run.status, CliStatus::ValidMissing);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(run.stdout.contains("1. feklat | cmevla"), "{}", run.stdout);
    assert!(
        run.stdout.contains("  decomposition: fek~lat"),
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains("fenki"), "{}", run.stdout);
    assert!(run.stdout.contains("mlatu"), "{}", run.stdout);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_exact_word_glob_matches_through_valsi() {
    let found = run_cli_capture(
        &["jbotci", "vlacku", "--valsi", "klam@", "--count", "1"],
        false,
    );
    assert_eq!(found.status, CliStatus::Success);
    assert!(found.stdout.contains("1. klama | by: officialdata | gismu"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_exact_rafsi_glob_matches_through_rafsi() {
    let found = run_cli_capture(
        &["jbotci", "vlacku", "--rafsi", "kl@", "--count", "5"],
        false,
    );
    assert_eq!(found.status, CliStatus::Success);
    assert!(found.stdout.contains("klama | by: officialdata | gismu"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_filters_can_turn_hits_into_no_hit_status() {
    let run = run_cli_capture(
        &[
            "jbotci",
            "vlacku",
            "--valsi",
            "klama",
            "--word-type",
            "cmavo",
        ],
        false,
    );

    assert_eq!(run.status, CliStatus::ValidMissing);
    assert_eq!(run.stdout, "No matches found.\n");
    assert!(run.stderr.is_empty(), "{}", run.stderr);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_official_author_low_score_renders_official_marker() {
    let run = run_cli_capture(&["jbotci", "vlacku", "--valsi", "birka"], false);

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(
        run.stdout
            .contains("1. birka | by: officialdata | gismu | similarity: 100% | votes: ∞"),
        "{}",
        run.stdout
    );
    assert!(!run.stdout.contains("votes: +10000"), "{}", run.stdout);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_ascii_renders_official_author_marker_as_ascii() {
    let run = run_cli_capture(&["jbotci", "vlacku", "--ascii", "--valsi", "birka"], false);

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(run.stdout.contains("votes: official"), "{}", run.stdout);
    assert!(!run.stdout.contains('∞'), "{}", run.stdout);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_hides_etymology_by_default() {
    let run = run_cli_capture(&["jbotci", "vlacku", "--valsi", "abniena"], false);

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(!run.stdout.contains("etymology:"), "{}", run.stdout);
    assert!(run.stdout.contains("Guaraní in aspect"), "{}", run.stdout);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_show_etymology_renders_etymology_section() {
    let run = run_cli_capture(
        &["jbotci", "vlacku", "--show-etymology", "--valsi", "abniena"],
        false,
    );

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(run.stdout.contains("  etymology:"), "{}", run.stdout);
    assert!(run.stdout.contains("ava, people"), "{}", run.stdout);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_sound_search_accepts_bracketed_ipa_and_orders_by_similarity() {
    let run = run_cli_capture(
        &[
            "jbotci",
            "vlacku",
            "--sound",
            "[ˈkla.ma]",
            "--count",
            "3",
            "--min-similarity",
            "90",
        ],
        false,
    );

    assert_eq!(run.status, CliStatus::Success);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(
        run.stdout
            .contains("1. klama | by: officialdata | gismu | similarity: 100%")
    );
    assert!(
        run.stdout
            .contains("2. klani | by: officialdata | gismu | similarity: 92%")
    );
    assert!(
        run.stdout
            .contains("3. klina | by: officialdata | gismu | similarity: 92%")
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_colors_card_labels_dividers_and_rich_text() {
    let output = render_vlacku_output_with_options(
        &VlackuSearchOutput {
            cards: vec![new!(VlackuCard {
                entry_index: None,
                word: "klama".to_owned(),
                word_type: Some("gismu".to_owned()),
                selmaho: None,
                known: true,
                invalid_lojban_word: false,
                author: None,
                is_official: false,
                similarity: Some(1.0),
                votes: Some(7),
                rafsi: vec!["kla".to_owned()],
                glosses: vec!["come".to_owned()],
                definition: "references {cadzu} at $x_1$; malformed {bad link}.".to_owned(),
                notes: "unmatched $ remains plain".to_owned(),
                etymology: None,
                decomposition: Vec::new(),
            })],
            outcome: VlackuOutcome::Found,
            diagnostics: Vec::new(),
            vote_filter_hid_results: false,
        },
        new!(VlackuRenderOptions {
            color: true,
            glyphs: GlyphStyle::Unicode,
            output_terminal_width: None,
            places: CliPlaces::Index,
            show_etymology: false,
            place_notation: jbotci_output::PlaceNotation::Display,
        }),
    );

    assert!(output.contains("\x1b[90m1.\x1b[39m"));
    assert!(output.contains("\x1b[4m\x1b[33mklama"), "{output}");
    assert!(output.contains("\x1b[90m | \x1b[39m"));
    assert!(output.contains("\x1b[90msimilarity: \x1b[39m\x1b[35m100%\x1b[39m"));
    assert!(output.contains("\x1b[90mvotes: \x1b[39m\x1b[32m+7\x1b[39m"));
    assert!(output.contains("\x1b[90mrafsi: \x1b[39m\x1b[31mkla\x1b[39m"));
    assert!(output.contains("\x1b[90m{\x1b[39m\x1b[33mcadzu\x1b[39m\x1b[90m}\x1b[39m"));
    assert!(!output.contains("\x1b[4mcadzu"), "{output}");
    assert!(
        output.contains("\x1b[90m⟨\x1b[39m\x1b[36m1\x1b[39m\x1b[90m⟩\x1b[39m"),
        "{output}"
    );
    assert!(output.contains("\x1b[37m{bad link}\x1b[39m"));
    assert!(output.contains("\x1b[37munmatched $ remains plain\x1b[39m"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_raw_places_keep_dollar_spans_and_color_equals() {
    let output = render_vlacku_output_with_options(
        &VlackuSearchOutput {
            cards: vec![new!(VlackuCard {
                entry_index: None,
                word: "klama".to_owned(),
                word_type: Some("gismu".to_owned()),
                selmaho: None,
                known: true,
                invalid_lojban_word: false,
                author: None,
                is_official: false,
                similarity: Some(1.0),
                votes: Some(7),
                rafsi: Vec::new(),
                glosses: Vec::new(),
                definition: "$x_2=b_1$ moves to $x_3$.".to_owned(),
                notes: String::new(),
                etymology: None,
                decomposition: Vec::new(),
            })],
            outcome: VlackuOutcome::Found,
            diagnostics: Vec::new(),
            vote_filter_hid_results: false,
        },
        new!(VlackuRenderOptions {
            color: true,
            glyphs: GlyphStyle::Unicode,
            output_terminal_width: None,
            places: CliPlaces::Raw,
            show_etymology: false,
            place_notation: jbotci_output::PlaceNotation::Display,
        }),
    );

    assert!(output.contains(
        "\x1b[90m$\x1b[39m\x1b[36mx_2\x1b[39m\x1b[90m=\x1b[39m\x1b[36mb_1\x1b[39m\x1b[90m$\x1b[39m"
    ));
    assert!(output.contains("\x1b[90m$\x1b[39m\x1b[36mx_3\x1b[39m\x1b[90m$\x1b[39m"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_raw_places_keep_gloss_and_etymology_references() {
    let output = render_vlacku_output_with_options(
        &VlackuSearchOutput {
            cards: vec![new!(VlackuCard {
                entry_index: None,
                word: "example".to_owned(),
                word_type: Some("lujvo".to_owned()),
                selmaho: None,
                known: true,
                invalid_lojban_word: false,
                author: None,
                is_official: false,
                similarity: Some(1.0),
                votes: None,
                rafsi: Vec::new(),
                glosses: vec!["gloss reference $x_3$".to_owned()],
                definition: "$x_1$ defines the place map.".to_owned(),
                notes: String::new(),
                etymology: Some("etymology reference $x_1$".to_owned()),
                decomposition: Vec::new(),
            })],
            outcome: VlackuOutcome::Found,
            diagnostics: Vec::new(),
            vote_filter_hid_results: false,
        },
        new!(VlackuRenderOptions {
            color: false,
            glyphs: GlyphStyle::Unicode,
            output_terminal_width: None,
            places: CliPlaces::Raw,
            show_etymology: true,
            place_notation: jbotci_output::PlaceNotation::Display,
        }),
    );

    assert!(
        output
            .lines()
            .any(|line| line == "    gloss reference $x_3$"),
        "{output}"
    );
    assert!(
        output
            .lines()
            .any(|line| line == "    etymology reference $x_1$"),
        "{output}"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_terminal_width_wraps_long_detail_lines_with_indent() {
    let output = render_vlacku_output_with_width(
        &VlackuSearchOutput {
            cards: vec![new!(VlackuCard {
                entry_index: None,
                word: "cmevla".to_owned(),
                word_type: Some("lujvo".to_owned()),
                selmaho: None,
                known: true,
                invalid_lojban_word: false,
                author: None,
                is_official: false,
                similarity: Some(1.0),
                votes: Some(4),
                rafsi: Vec::new(),
                glosses: Vec::new(),
                definition:
                    "$x_1$ is a morphologically defined name word meaning $x_2$ in language $x_3$."
                        .to_owned(),
                notes: "In Lojban, such words are characterized by ending with a consonant."
                    .to_owned(),
                etymology: None,
                decomposition: Vec::new(),
            })],
            outcome: VlackuOutcome::Found,
            diagnostics: Vec::new(),
            vote_filter_hid_results: false,
        },
        false,
        GlyphStyle::Unicode,
        Some(48),
    );

    assert!(
        output.contains(
            "    ⟨1⟩ is a morphologically defined name word\n    meaning ⟨2⟩ in language ⟨3⟩."
        ),
        "{output}"
    );
    assert!(
        output.contains(
            "    In Lojban, such words are characterized by\n    ending with a consonant."
        ),
        "{output}"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_official_author_renders_infinity() {
    let output = render_vlacku_output(
        &VlackuSearchOutput {
            cards: vec![new!(VlackuCard {
                entry_index: None,
                word: "birka".to_owned(),
                word_type: Some("gismu".to_owned()),
                selmaho: None,
                known: true,
                invalid_lojban_word: false,
                author: Some(new!(VlackuAuthor {
                    username: "officialdata".to_owned(),
                    realname: Some("Official Data".to_owned()),
                })),
                is_official: true,
                similarity: Some(1.0),
                votes: Some(10000),
                rafsi: Vec::new(),
                glosses: Vec::new(),
                definition: String::new(),
                notes: String::new(),
                etymology: None,
                decomposition: Vec::new(),
            })],
            outcome: VlackuOutcome::Found,
            diagnostics: Vec::new(),
            vote_filter_hid_results: false,
        },
        false,
        GlyphStyle::Unicode,
    );

    assert!(output.contains("votes: ∞"));
    assert!(!output.contains("votes: +10000"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_ascii_renders_index_places_and_official_votes_as_ascii() {
    let output = render_vlacku_output_with_options(
        &VlackuSearchOutput {
            cards: vec![new!(VlackuCard {
                entry_index: None,
                word: "fuhivla".to_owned(),
                word_type: Some("fu'ivla".to_owned()),
                selmaho: None,
                known: true,
                invalid_lojban_word: false,
                author: Some(new!(VlackuAuthor {
                    username: "officialdata".to_owned(),
                    realname: Some("Official Data".to_owned()),
                })),
                is_official: true,
                similarity: Some(1.0),
                votes: Some(10000),
                rafsi: Vec::new(),
                glosses: Vec::new(),
                definition: "$x_1$ is a loanword meaning $x_2$.".to_owned(),
                notes: String::new(),
                etymology: None,
                decomposition: Vec::new(),
            })],
            outcome: VlackuOutcome::Found,
            diagnostics: Vec::new(),
            vote_filter_hid_results: false,
        },
        new!(VlackuRenderOptions {
            color: false,
            glyphs: GlyphStyle::Ascii,
            output_terminal_width: None,
            places: CliPlaces::Index,
            show_etymology: false,
            place_notation: jbotci_output::PlaceNotation::Display,
        }),
    );

    assert!(output.contains("votes: official"));
    assert!(output.contains("<1> is a loanword meaning <2>."));
    assert!(!output.contains('∞'));
    assert!(!output.contains('⟨'));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_unknown_gismu_shaped_word_renders_not_in_dictionary_note() {
    let output = render_vlacku_output_with_options(
        &VlackuSearchOutput {
            cards: vec![new!(VlackuCard {
                entry_index: None,
                word: "blable".to_owned(),
                word_type: Some("gismu".to_owned()),
                selmaho: None,
                known: false,
                invalid_lojban_word: false,
                author: None,
                is_official: false,
                similarity: None,
                votes: None,
                rafsi: Vec::new(),
                glosses: Vec::new(),
                definition: String::new(),
                notes: String::new(),
                etymology: None,
                decomposition: Vec::new(),
            })],
            outcome: VlackuOutcome::ValidMissing,
            diagnostics: Vec::new(),
            vote_filter_hid_results: false,
        },
        new!(VlackuRenderOptions {
            color: false,
            glyphs: GlyphStyle::Unicode,
            output_terminal_width: None,
            places: CliPlaces::Index,
            show_etymology: false,
            place_notation: jbotci_output::PlaceNotation::Display,
        }),
    );

    assert_eq!(
        output, "1. blable | gismu\n  definitions:\n    not in dictionary\n\n",
        "{output}"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_unknown_lujvo_renders_note_and_keeps_decomposition() {
    use jbotci_search::vlacku::{VlackuCompositionKind, VlackuCompositionPiece};

    let output = render_vlacku_output_with_options(
        &VlackuSearchOutput {
            cards: vec![new!(VlackuCard {
                entry_index: None,
                word: "brodau".to_owned(),
                word_type: Some("lujvo".to_owned()),
                selmaho: None,
                known: false,
                invalid_lojban_word: false,
                author: None,
                is_official: false,
                similarity: None,
                votes: None,
                rafsi: Vec::new(),
                glosses: Vec::new(),
                definition: String::new(),
                notes: String::new(),
                etymology: None,
                decomposition: vec![
                    VlackuCompositionPiece {
                        kind: VlackuCompositionKind::Rafsi,
                        surface: "brod".to_owned(),
                        sources: vec![new!(struct jbotci_search::vlacku::VlackuCompositionSource {
                            entry_index: jbotci_dictionary::EntryIndex(0),
                            word: "broda".to_owned(),
                        })],
                    },
                    VlackuCompositionPiece {
                        kind: VlackuCompositionKind::Rafsi,
                        surface: "dau".to_owned(),
                        sources: vec![new!(struct jbotci_search::vlacku::VlackuCompositionSource {
                            entry_index: jbotci_dictionary::EntryIndex(1),
                            word: "darlu".to_owned(),
                        })],
                    },
                ],
            })],
            outcome: VlackuOutcome::ValidMissing,
            diagnostics: Vec::new(),
            vote_filter_hid_results: false,
        },
        new!(VlackuRenderOptions {
            color: false,
            glyphs: GlyphStyle::Unicode,
            output_terminal_width: None,
            places: CliPlaces::Index,
            show_etymology: false,
            place_notation: jbotci_output::PlaceNotation::Display,
        }),
    );

    assert!(output.contains("  decomposition: "), "{output}");
    assert!(
        output.lines().any(|line| line == "    not in dictionary"),
        "{output}"
    );
    let definitions_index = output.find("  definitions:").expect("definitions section");
    let decomposition_index = output
        .find("  decomposition: ")
        .expect("decomposition line");
    assert!(
        decomposition_index < definitions_index,
        "decomposition line must stay before the definitions section: {output}"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_known_card_rendering_is_byte_identical_to_before_known_flag() {
    let output = render_vlacku_output_with_options(
        &VlackuSearchOutput {
            cards: vec![new!(VlackuCard {
                entry_index: None,
                word: "klama".to_owned(),
                word_type: Some("gismu".to_owned()),
                selmaho: None,
                known: true,
                invalid_lojban_word: false,
                author: Some(new!(VlackuAuthor {
                    username: "officialdata".to_owned(),
                    realname: None,
                })),
                is_official: true,
                similarity: Some(1.0),
                votes: Some(42),
                rafsi: vec!["kla".to_owned()],
                glosses: vec!["come".to_owned()],
                definition: "$x_1$ comes to $x_2$.".to_owned(),
                notes: "some note".to_owned(),
                etymology: None,
                decomposition: Vec::new(),
            })],
            outcome: VlackuOutcome::Found,
            diagnostics: Vec::new(),
            vote_filter_hid_results: false,
        },
        new!(VlackuRenderOptions {
            color: false,
            glyphs: GlyphStyle::Unicode,
            output_terminal_width: None,
            places: CliPlaces::Index,
            show_etymology: false,
            place_notation: jbotci_output::PlaceNotation::Display,
        }),
    );

    assert_eq!(
        output,
        "1. klama | by: officialdata | gismu | similarity: 100% | votes: ∞\n  rafsi: kla\n  glosses:\n    come\n  definitions:\n    ⟨1⟩ comes to ⟨2⟩.\n  notes:\n    some note\n\n",
        "{output}"
    );
    assert!(!output.contains("not in dictionary"), "{output}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn joins_positional_text() {
    let cli =
        Cli::try_parse_from(["jbotci", "vlasei", "coi", "rodo"]).expect("positional text parses");
    let Command::Vlasei(input) = cli.command else {
        panic!("expected vlasei command");
    };
    assert_eq!(input.read_text_with_stdin(None).expect("text"), "coi rodo");
}

#[requires(!command.is_empty())]
#[ensures(ret.iter().any(|arg| *arg == "--preset"))]
fn gimfihi_1995_sample_args(
    command: &'static str,
    extra_args: &[&'static str],
) -> Vec<&'static str> {
    gimfihi_1995_sample_args_with_eng(command, "eng::ekspekt", extra_args)
}

#[requires(!command.is_empty())]
#[requires(!eng_source.is_empty())]
#[ensures(ret.iter().any(|arg| *arg == eng_source))]
fn gimfihi_1995_sample_args_with_eng(
    command: &'static str,
    eng_source: &'static str,
    extra_args: &[&'static str],
) -> Vec<&'static str> {
    let mut args = vec![
        "jbotci",
        command,
        "--preset",
        "1995",
        "--source",
        "cmn::uan",
        "--source",
        "hin::rakan",
        "--source",
        eng_source,
        "--source",
        "spa::esper",
        "--source",
        "rus::predpologa",
        "--source",
        "ara::mulud",
    ];
    args.extend_from_slice(extra_args);
    args
}

#[derive(Debug)]
#[invariant(true)]
struct CapturedCliRun {
    status: CliStatus,
    stdout: String,
    stderr: String,
}

static EMBEDDING_ENV_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

#[requires(true)]
#[ensures(true)]
fn embedding_env_lock() -> &'static Mutex<()> {
    EMBEDDING_ENV_LOCK.get_or_init(|| Mutex::new(()))
}

#[requires(!suffix.is_empty())]
#[ensures(!ret.as_os_str().is_empty())]
fn unique_embedding_test_path(suffix: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "jbotci-embedding-test-{}-{}",
        std::process::id(),
        suffix
    ))
}

#[requires(true)]
#[ensures(true)]
fn run_cli_capture_with_embedding_dirs(
    args: &[&str],
    color_enabled: bool,
    model_dir: &Path,
    index_dir: &Path,
) -> CapturedCliRun {
    let _guard = embedding_env_lock()
        .lock()
        .expect("embedding env lock is not poisoned");
    let old_model_dir = std::env::var_os(EMBEDDING_MODEL_DIR_ENV);
    let old_index_dir = std::env::var_os(EMBEDDING_INDEX_DIR_ENV);
    set_embedding_test_env(EMBEDDING_MODEL_DIR_ENV, Some(model_dir.as_os_str()));
    set_embedding_test_env(EMBEDDING_INDEX_DIR_ENV, Some(index_dir.as_os_str()));
    let run = run_cli_capture(args, color_enabled);
    set_embedding_test_env(EMBEDDING_MODEL_DIR_ENV, old_model_dir.as_deref());
    set_embedding_test_env(EMBEDDING_INDEX_DIR_ENV, old_index_dir.as_deref());
    run
}

#[requires(!name.is_empty())]
#[ensures(true)]
fn set_embedding_test_env(name: &str, value: Option<&std::ffi::OsStr>) {
    // The embedding env vars are process-global; tests that mutate them hold
    // EMBEDDING_ENV_LOCK so concurrent semantic-search tests cannot observe a
    // half-updated pair.
    unsafe {
        if let Some(value) = value {
            std::env::set_var(name, value);
        } else {
            std::env::remove_var(name);
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn run_cli_capture(args: &[&str], color_enabled: bool) -> CapturedCliRun {
    let cli = Cli::try_parse_from(args).expect("CLI args parse");
    let mut output = Vec::new();
    let mut error = Vec::new();
    let status = run_cli(cli, &mut output, &mut error, color_enabled).expect("CLI run succeeds");

    CapturedCliRun {
        status,
        stdout: String::from_utf8(output).expect("stdout utf8"),
        stderr: String::from_utf8(error).expect("stderr utf8"),
    }
}

#[requires(true)]
#[ensures(true)]
fn run_cli_capture_with_stdin(args: &[&str], stdin_text: &str) -> CapturedCliRun {
    let cli = Cli::try_parse_from(args).expect("CLI args parse");
    let mut output = Vec::new();
    let mut error = Vec::new();
    let status = run_cli_with_stdin_and_width(
        cli,
        &mut output,
        &mut error,
        CliColorPolicy::same(false),
        DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
        stdin_text,
    )
    .expect("CLI run succeeds");

    CapturedCliRun {
        status,
        stdout: String::from_utf8(output).expect("stdout utf8"),
        stderr: String::from_utf8(error).expect("stderr utf8"),
    }
}

#[requires(!needles.is_empty())]
#[ensures(true)]
fn assert_in_order(haystack: &str, needles: &[&str]) {
    let mut start_index = 0;
    for needle in needles {
        let Some(relative_index) = haystack[start_index..].find(needle) else {
            panic!("missing `{needle}` after byte {start_index} in:\n{haystack}");
        };
        start_index += relative_index + needle.len();
    }
}

#[requires(!expected_statuses.is_empty())]
#[requires(!expected_iterations.is_empty())]
#[ensures(true)]
fn assert_benchmark_report_contains(
    stderr: &str,
    expected_iterations: &str,
    expected_statuses: &str,
) {
    assert_in_order(
        stderr,
        &[
            "benchmark:\n",
            expected_iterations,
            expected_statuses,
            "wall: total=",
            "throughput=",
            "cpu: ",
            "memory: ",
            "page-faults: ",
            "context-switches: ",
            "block-io: ",
        ],
    );
}

#[requires(true)]
#[ensures(true)]
fn run_success_stdout(args: &[&str]) -> String {
    let cli = Cli::try_parse_from(args).expect("CLI args parse");
    let mut output = Vec::new();
    let mut error = Vec::new();
    let status = run_cli(cli, &mut output, &mut error, false).expect("CLI run succeeds");

    assert_eq!(status, CliStatus::Success);
    assert!(error.is_empty(), "{}", String::from_utf8_lossy(&error));
    String::from_utf8(output).expect("stdout utf8")
}

#[requires(true)]
#[ensures(true)]
fn run_success_bytes(args: &[&str]) -> Vec<u8> {
    let cli = Cli::try_parse_from(args).expect("CLI args parse");
    let mut output = Vec::new();
    let mut error = Vec::new();
    let status = run_cli(cli, &mut output, &mut error, false).expect("CLI run succeeds");

    assert_eq!(status, CliStatus::Success);
    assert!(error.is_empty(), "{}", String::from_utf8_lossy(&error));
    output
}

#[requires(!stem.is_empty())]
#[requires(!extension.is_empty())]
#[ensures(ret.extension().is_some())]
fn unique_cli_output_path(stem: &str, extension: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "jbotci-{stem}-{}.{}",
        std::process::id(),
        extension
    ))
}

#[requires(!expected.is_empty())]
#[ensures(true)]
fn assert_gentufa_error_contains(args: &[&str], expected: &str) {
    let cli = Cli::try_parse_from(args).expect("CLI args parse");
    let error =
        run_cli(cli, &mut Vec::new(), &mut Vec::new(), false).expect_err("CLI run rejects args");
    assert!(
        error.to_string().contains(expected),
        "expected `{expected}` in `{error}`"
    );
}

#[requires(true)]
#[ensures(true)]
fn run_on_normal_stack(test: impl FnOnce()) {
    test();
}

#[requires(true)]
#[ensures(true)]
fn run_on_cap_stack(test: impl FnOnce() + Send + 'static) {
    if cfg!(feature = "expensive_contracts") {
        std::thread::Builder::new()
            .name("gentufa-cap-expensive".to_owned())
            .stack_size(16 * 1024 * 1024)
            .spawn(test)
            .expect("spawn expensive cap test")
            .join()
            .unwrap_or_else(|payload| std::panic::resume_unwind(payload));
    } else {
        test();
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_cap_inputs_render_every_text_format_and_svg() {
    run_on_cap_stack(|| {
        let texts = [
            format!("{}broda", "ke ".repeat(1331)),
            format!("mi klama {}ku", "lo nu mi klama ".repeat(265)),
            format!("a{}", " ui".repeat(1333)),
            format!("{}mi{}", "lu ".repeat(215), " bu".repeat(1117)),
        ];
        for text in texts {
            assert!((3986..=4000).contains(&text.len()));
            for format in [
                "json",
                "tree",
                "brackets",
                "plain",
                "mekso/gfm",
                "mekso/mathml",
                "raw",
            ] {
                let mut args = vec!["jbotci", "gentufa", "--format", format];
                if matches!(format, "json" | "tree" | "raw" | "mekso/mathml") {
                    args.extend(["--indent", "0"]);
                }
                args.push(&text);
                let run = run_cli_capture(&args, false);
                assert_eq!(run.status, CliStatus::Success, "{format}");
                assert!(!run.stdout.is_empty(), "{format}");
                assert!(run.stderr.is_empty(), "{format}: {}", run.stderr);
            }
            let run = run_cli_capture(
                &[
                    "jbotci",
                    "gentufa",
                    "--format",
                    "blocks",
                    "--output-type",
                    "svg",
                    &text,
                ],
                false,
            );
            assert_eq!(run.status, CliStatus::Success);
            assert!(run.stdout.starts_with("<svg"));
            assert!(run.stderr.is_empty());
        }
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_min_votes_keeps_missing_words_and_exact_word_groups() {
    for (mode, query) in [("--valsi", "brodax"), ("--lujvo", "klabajra")] {
        let run = run_cli_capture(
            &["jbotci", "vlacku", mode, query, "--min-votes", "2147483647"],
            false,
        );
        assert_eq!(run.status, CliStatus::ValidMissing, "{}", run.stderr);
        assert!(run.stdout.contains(query), "{}", run.stdout);
    }
    let exact = run_cli_capture(
        &[
            "jbotci",
            "vlacku",
            "--valsi",
            "lojbangirzu",
            "--decompose-lujvo",
            "--min-votes",
            "2147483647",
        ],
        false,
    );
    assert_eq!(exact.status, CliStatus::Success, "{}", exact.stderr);
    let baseline = run_cli_capture(
        &[
            "jbotci",
            "vlacku",
            "--valsi",
            "lojbangirzu",
            "--decompose-lujvo",
        ],
        false,
    );
    assert_eq!(exact.stdout, baseline.stdout);
    for (index, word) in ["lojbangirzu", "logji", "bangu", "girzu"]
        .into_iter()
        .enumerate()
    {
        assert!(
            exact.stdout.contains(&format!("{}. {word} |", index + 1)),
            "{}",
            exact.stdout
        );
    }
    let pattern = run_cli_capture(
        &[
            "jbotci",
            "vlacku",
            "--valsi",
            "/^lojbangirzu$/",
            "--min-votes",
            "2147483647",
        ],
        false,
    );
    assert!(!pattern.stdout.contains("1. lojbangirzu"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_min_votes_exempts_literal_magic_words() {
    for word in [
        "me'oi", "ma'oi", "zo'oi", "zo", "zoi", "lo'u", "la'o", "si", "sa", "su", "zei", "bu",
        "fa'o",
    ] {
        let baseline = run_cli_capture(&["jbotci", "vlacku", "--valsi", word], false);
        assert_eq!(
            baseline.status,
            CliStatus::Success,
            "{word}: {}",
            baseline.stderr
        );
        assert!(
            baseline.stdout.contains(&format!("1. {word} |")),
            "{}",
            baseline.stdout
        );
        let filtered = run_cli_capture(
            &[
                "jbotci",
                "vlacku",
                "--valsi",
                word,
                "--min-votes",
                "2147483647",
            ],
            false,
        );
        assert_eq!(
            filtered.status,
            CliStatus::Success,
            "{word}: {}",
            filtered.stderr
        );
        assert_eq!(filtered.stdout, baseline.stdout, "{word}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlacku_vote_exemption_uses_original_word_boundaries() {
    // A period is a word break, so a lookup key reads it as a space (#1130).
    // A dotted query is then the same lookup as its words with spaces.
    for (dotted, spaced) in [
        ("lo.jban.girzu", "lo jban girzu"),
        ("me.hoi", "me hoi"),
        ("ло.жбан.гирзу", "lo jban girzu"),
        (
            "\u{ed84}\u{eda3}.\u{ed96}\u{ed90}\u{eda0}\u{ed97}.\u{ed92}\u{eda2}\u{ed94}\u{ed95}\u{eda4}",
            "lo jban girzu",
        ),
    ] {
        let run = |query: &str| {
            run_cli_capture(
                &[
                    "jbotci",
                    "vlacku",
                    "--valsi",
                    query,
                    "--decompose-lujvo",
                    "--min-votes",
                    "2147483647",
                ],
                false,
            )
        };
        let dotted_run = run(dotted);
        let spaced_run = run(spaced);
        assert_eq!(dotted_run.stdout, spaced_run.stdout, "{dotted}");
        assert_eq!(
            dotted_run.stderr.replace(dotted, spaced),
            spaced_run.stderr,
            "{dotted}"
        );
    }
    for query in ["LOjbangirzu"] {
        let run = run_cli_capture(
            &[
                "jbotci",
                "vlacku",
                "--valsi",
                query,
                "--decompose-lujvo",
                "--min-votes",
                "2147483647",
            ],
            false,
        );
        for word in ["lojbangirzu", "logji", "bangu", "girzu"] {
            assert!(run.stdout.contains(word), "{query}: {}", run.stdout);
        }
    }
    for (query, expected) in [
        (".klama.", "klama"),
        (" klama ", "klama"),
        ("LojbangIrzu", "lojbangirzu"),
        ("lo,jban,girzu", "lojbangirzu"),
        ("mehoi", "me'oi"),
        ("ложбангирзу", "lojbangirzu"),
        (
            "\u{ed84}\u{eda3}\u{ed96}\u{ed90}\u{eda0}\u{ed97}\u{ed92}\u{eda2}\u{ed94}\u{ed95}\u{eda4}",
            "lojbangirzu",
        ),
    ] {
        let baseline = run_cli_capture(
            &["jbotci", "vlacku", "--valsi", query, "--decompose-lujvo"],
            false,
        );
        let run = run_cli_capture(
            &[
                "jbotci",
                "vlacku",
                "--valsi",
                query,
                "--decompose-lujvo",
                "--min-votes",
                "2147483647",
            ],
            false,
        );
        assert_eq!(run.status, CliStatus::Success, "{query}: {}", run.stderr);
        assert_eq!(run.stdout, baseline.stdout, "{query}");
        assert!(
            run.stdout.contains(&format!("1. {expected} |")),
            "{query}: {}",
            run.stdout
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn indentation_is_bounded_at_every_cli_input() {
    for command in ["gentufa", "vlasei", "vlatai"] {
        for invalid in ["-1", "9", "1073741824", "18446744073709551615", "1.5"] {
            let error = Cli::try_parse_from(["jbotci", command, "--indent", invalid, "mi"])
                .expect_err("out-of-range indentation must fail before execution");
            assert!(
                error.to_string().contains("between 0 and 8"),
                "{command}: {error}"
            );
        }
        for spaces in 0..=8 {
            let written = spaces.to_string();
            let cli = Cli::try_parse_from(["jbotci", command, "--indent", &written, "mi"])
                .expect("accepted indentation");
            let indent = match cli.command {
                Command::Gentufa(input) => input.indent,
                Command::Vlasei(input) => input.indent,
                Command::Vlatai(input) => input.indent,
                _ => unreachable!("tested commands accept indentation"),
            };
            assert_eq!(indent.unwrap().spaces(), spaces);
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn indentation_eight_renders_json_and_tree_through_the_cli() {
    run_on_normal_stack(|| {
        for (command, format) in [
            ("gentufa", "json"),
            ("gentufa", "tree"),
            ("vlasei", "json"),
            ("vlasei", "tree"),
            ("vlatai", "json"),
        ] {
            let cli = Cli::try_parse_from([
                "jbotci", command, "--format", format, "--indent", "8", "mi", "klama",
            ])
            .expect("accepted indentation");
            let mut output = Vec::new();
            let mut error = Vec::new();
            run_cli(cli, &mut output, &mut error, false).expect("render output");
            assert!(error.is_empty(), "{command} {format}: {error:?}");
            let output = String::from_utf8(output).unwrap();
            let first_level = output
                .lines()
                .filter_map(|line| {
                    let spaces = line.len() - line.trim_start_matches(' ').len();
                    (spaces > 0).then_some(spaces)
                })
                .min();
            assert_eq!(first_level, Some(8), "{command} {format}: {output}");
            if format == "json" {
                serde_json::from_str::<serde_json::Value>(&output).expect("valid JSON");
            }
        }
    });
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_dialect_matches_stressed_spellings() {
    let outputs = ["ce .klama", "cE .klama", "cé .klama"].map(|input| {
        let run = run_cli_capture(
            &["jbotci", "gentufa", "--dialect", "ce-ki-tau", input],
            false,
        );
        assert_eq!(run.status, CliStatus::Success, "{input}: {}", run.stderr);
        run.stdout
    });
    assert_eq!(
        outputs.map(|output| output.trim().to_owned()),
        ["(ce'u kláma)"; 3]
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_dialect_matches_stressed_spellings() {
    let run = run_cli_capture(
        &[
            "jbotci",
            "vlasei",
            "--format",
            "brackets",
            "--dialect",
            "((mi -> do) (klama -> cadzu))",
            "mí klama",
        ],
        false,
    );
    assert_eq!(run.status, CliStatus::Success, "{}", run.stderr);
    assert_eq!(run.stdout.trim(), "(do cádzu)");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cli_checks_dialect_limits_at_configuration_and_expansion() {
    // Without the guard, twelve entries produce only 4,096 words.
    let chain = format!("({})", "(mi -> mi mi) ".repeat(12).trim_end());
    let oversized = format!("((mi -> {}))", vec!["mi"; 11].join(" "));
    for command in ["vlatai", "vlasei", "gentufa"] {
        let cli = Cli::try_parse_from(["jbotci", command, "--dialect", &oversized, "mi"]).unwrap();
        let error = run_cli(cli, &mut Vec::new(), &mut Vec::new(), false).unwrap_err();
        assert!(error.to_string().contains("source word `mi`"), "{error}");
        assert!(error.to_string().contains("limit is 10"), "{error}");
        let run = run_cli_capture(
            &[
                "jbotci",
                command,
                "--dialect",
                &chain,
                "--format",
                "json",
                "mi",
            ],
            false,
        );
        if command == "vlatai" {
            assert_eq!(run.status, CliStatus::Success);
            let result: serde_json::Value = serde_json::from_str(&run.stdout).expect("valid JSON");
            assert_eq!(result[0]["status"], "valid");
            assert_eq!(result[0]["classification"]["phonemes"], "mi");
            continue;
        }
        assert_eq!(run.status, CliStatus::Failure, "{command}");
        if command == "gentufa" {
            assert!(run.stdout.is_empty());
            assert!(
                run.stderr.contains("morphology.dialect-expansion-limit"),
                "{}",
                run.stderr
            );
            assert!(run.stderr.contains("mi -> mi mi"), "{}", run.stderr);
            continue;
        }
        assert!(
            run.stdout.contains("morphology.dialect-expansion-limit"),
            "{}",
            run.stdout
        );
        assert!(run.stdout.contains("source word `mi`"), "{}", run.stdout);
        assert!(run.stdout.contains(&chain), "{}", run.stdout);
    }
}

/// Run one CLI command that must succeed and return its standard output.
#[requires(!args.is_empty())]
#[ensures(true)]
fn orthography_stdout(args: &[&str]) -> String {
    let run = run_cli_capture(args, false);
    assert_eq!(run.status, CliStatus::Success, "{args:?}: {}", run.stderr);
    run.stdout
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_orthography_writes_the_words_of_every_display_format() {
    assert_eq!(
        orthography_stdout(&[
            "jbotci",
            "gentufa",
            "--orthography",
            "cyrillic",
            "--format",
            "brackets",
            "mi klama lo zarci",
        ]),
        "(ми [кла́ма {ло за́рши}])\n"
    );
    assert_eq!(
        orthography_stdout(&[
            "jbotci",
            "gentufa",
            "--orthography",
            "zbalermorna",
            "--format",
            "brackets",
            "mi klama lo zarci",
        ]),
        "(\u{ED87}\u{EDA2} [\u{ED82}\u{ED84}\u{EDA0}\u{ED98}\u{ED87}\u{EDA0} \
         {\u{ED84}\u{EDA3} \u{ED95}\u{EDA0}\u{ED98}\u{ED94}\u{ED86}\u{EDA2}}])\n"
    );
    assert_eq!(
        orthography_stdout(&[
            "jbotci",
            "gentufa",
            "--orthography",
            "cyrillic",
            "--format",
            "plain",
            "mi klama",
        ]),
        "ми кла́ма\n"
    );
    assert_eq!(
        orthography_stdout(&[
            "jbotci",
            "gentufa",
            "--orthography",
            "cyrillic",
            "--format",
            "mekso/gfm",
            "li pa su'i re",
        ]),
        "ли $`1+2`$\n"
    );
    assert_eq!(
        orthography_stdout(&[
            "jbotci",
            "gentufa",
            "--orthography",
            "cyrillic",
            "--format",
            "mekso/mathml",
            "--indent",
            "0",
            "li pa su'i re",
        ]),
        format!("ли {MATH_START}<mrow><mn>1</mn><mo>+</mo><mn>2</mn></mrow></math>\n")
    );
    let blocks = orthography_stdout(&[
        "jbotci",
        "gentufa",
        "--orthography",
        "cyrillic",
        "--format",
        "blocks",
        "mi klama",
    ]);
    assert!(blocks.contains(">кла́ма<"), "{blocks}");
    assert!(!blocks.contains(">kláma<"), "{blocks}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_tree_orthography_covers_word_leaves_elided_words_and_rafsi() {
    assert_eq!(
        orthography_stdout(&[
            "jbotci",
            "gentufa",
            "--orthography",
            "zbalermorna",
            "--format",
            "tree",
            "--show-elided",
            "--decompose-lujvo",
            "mi brivla",
        ]),
        "BridiWithLeadingTerms {\n  leading_terms: [\n    Cmavo \"\u{ED87}\u{EDA2}\",\n  ],\n  \
         bridi_tail: SelbriSimpleBridiTail {\n    \
         selbri: Lujvo \"\u{ED90}\u{ED94}\u{EDA2}\u{ED98}·\u{ED93}\u{ED84}\u{EDA0}\",\n    \
         vau: Cmavo \"\u{ED93}\u{EDA9}\",\n  },\n}\n"
    );
    assert_eq!(
        orthography_stdout(&[
            "jbotci",
            "gentufa",
            "--orthography",
            "cyrillic",
            "--format",
            "tree",
            "--show-elided",
            "mi klama",
        ]),
        "BridiWithLeadingTerms {\n  leading_terms: [\n    Cmavo \"ми\",\n  ],\n  \
         bridi_tail: SelbriSimpleBridiTail {\n    selbri: Gismu \"кла́ма\",\n    \
         vau: Cmavo \"ваў\",\n  },\n}\n"
    );
    // A place label quotes the words that it refers to in the same
    // orthography as the leaves, including the words of a modal tag.
    let refs = orthography_stdout(&[
        "jbotci",
        "gentufa",
        "--orthography",
        "cyrillic",
        "--format",
        "tree",
        "--show-refs",
        "mi klama bau la lojban fi'o tavla do",
    ]);
    for expected in [
        "к⟨1⟩→ Cmavo \"ми\"",
        "selbri: Gismu \"кла́ма\" →к",
        "sumti: к⟨баў⟩→ NameSumti",
        "sumti: к⟨фио та́вла⟩→ Cmavo \"до\"",
    ] {
        assert!(refs.contains(expected), "{expected}: {refs}");
    }
}

/// A blocks image writes the Lojban words of its reference labels in the
/// orthography of its leaves, as the text tree does: the abbreviation of
/// the selbri and the words of a modal tag. Place numbers keep the math
/// digits. The labels have no stress marks, as in Latin.
#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_blocks_reference_labels_use_the_orthography() {
    for (orthography, expected) in [
        ("cyrillic", ["→ к", "к⟨𝟣⟩", "к⟨фио тавла⟩", "к⟨баў⟩"]),
        (
            "zbalermorna",
            [
                "→ \u{ED82}",
                "\u{ED82}⟨𝟣⟩",
                "\u{ED82}⟨\u{ED83}\u{EDA2}\u{ED8A}\u{EDA3} \u{ED81}\u{EDA0}\u{ED93}\u{ED84}\u{EDA0}⟩",
                "\u{ED82}⟨\u{ED90}\u{EDA9}⟩",
            ],
        ),
    ] {
        let svg = orthography_stdout(&[
            "jbotci",
            "gentufa",
            "--orthography",
            orthography,
            "--format",
            "blocks",
            "mi klama fi'o tavla do bau la lojban",
        ]);
        let texts = svg_text_contents(&svg);
        for expected in expected {
            assert!(
                texts.iter().any(|text| text == expected),
                "{orthography}: {expected:?} not in {texts:?}"
            );
        }
        // No label keeps a Latin math letter.
        assert!(
            !texts
                .iter()
                .any(|text| text.contains('𝑘') || text.contains('𝖿')),
            "{orthography}: {texts:?}"
        );
    }
}

/// The labels after an arrow on the lines of a text tree, in the order of
/// the text.
#[requires(!arrow.is_empty())]
#[ensures(true)]
fn tree_outgoing_labels(tree: &str, arrow: &str) -> Vec<String> {
    tree.split_whitespace()
        .filter_map(|token| token.strip_prefix(arrow))
        .map(|label| label.trim_end_matches(',').to_owned())
        .collect()
}

/// The labels after an arrow in a blocks image, in the order of the text,
/// without the arrow.
#[requires(true)]
#[ensures(true)]
fn svg_outgoing_labels(svg: &str) -> Vec<String> {
    svg_text_contents(svg)
        .iter()
        .filter_map(|text| text.strip_prefix("→ "))
        .map(str::to_owned)
        .collect()
}

#[requires(!text.is_empty())]
#[ensures(true)]
fn tree_with_references(flags: &[&str], text: &str) -> String {
    let mut args = vec!["jbotci", "gentufa", "--format", "tree", "--show-refs"];
    args.extend_from_slice(flags);
    args.push(text);
    orthography_stdout(&args)
}

#[requires(!text.is_empty())]
#[ensures(true)]
fn blocks_image(flags: &[&str], text: &str) -> String {
    let mut args = vec!["jbotci", "gentufa", "--format", "blocks"];
    args.extend_from_slice(flags);
    args.push(text);
    orthography_stdout(&args)
}

/// `ricpurdi` and `ri` both refer to `ti`.
const EQUAL_STEM_TEXT: &str = "ti ricpurdi .i ri raktu do";

/// Two words that a label would shorten to the same text get different
/// stems, and a number counts only the occurrences of one word. The two ends
/// of a reference always show the same label.
#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_tree_lengthens_equal_reference_stems() {
    let tree = tree_with_references(&[], EQUAL_STEM_TEXT);
    assert_eq!(tree_outgoing_labels(&tree, "→"), ["ric", "ri₁", "rá"]);
    for expected in [
        "ri₁→ ric⟨1⟩→ Cmavo \"ti\",",
        "rá⟨1⟩→ Cmavo \"ri\" →ri₁,",
        "rá⟨2⟩→ Cmavo \"do\",",
    ] {
        assert!(
            tree.lines().any(|line| line.trim() == expected),
            "{expected:?} not in\n{tree}"
        );
    }

    let ascii = tree_with_references(&["--ascii"], EQUAL_STEM_TEXT);
    assert_eq!(tree_outgoing_labels(&ascii, "->"), ["ric", "ri1", "ra"]);
    assert!(
        ascii
            .lines()
            .any(|line| line.trim().starts_with("ri1-> ric<1>-> Cmavo \"ti\"")),
        "{ascii}"
    );

    for (flags, text, expected) in [
        (
            &["--mark-stress", "acute"][..],
            "mi rinka ti .i ri raktu do",
            &["rí", "ri₁", "rá"][..],
        ),
        // Without the stress mark, `rinka` and `ri` start in the same way.
        (
            &["--mark-stress", "none"],
            "mi rinka ti .i ri raktu do",
            &["rin", "ri₁", "ra"],
        ),
        // All the occurrences of a word get the longer stem.
        (
            &[],
            "ti ricpurdi .i ri raktu do .i ri ricpurdi",
            &["ric₁", "ri₁", "rá", "ri₂", "ric₂"],
        ),
        (&[], "ti rinka ta .i ti ricpurdi", &["rí", "ri"]),
        (
            &[],
            "ti rinka .i ri raktu do .i mi rinka ti",
            &["rí₁", "ri₁", "rá", "rí₂"],
        ),
        // Labels without a collision stay as short as before.
        (&[], "ti pluka .i ri raktu do", &["p", "ri₁", "r"]),
        (
            &[],
            "mi klama .i mi klama .i mi kakne",
            &["kl₁", "kl₂", "ká"],
        ),
        (
            &["--orthography", "cyrillic"],
            EQUAL_STEM_TEXT,
            &["риш", "ри₁", "ра"],
        ),
        (
            &["--orthography", "zbalermorna"],
            EQUAL_STEM_TEXT,
            &[
                "\u{ED94}\u{EDA2}\u{ED86}",
                "\u{ED94}\u{EDA2}₁",
                "\u{ED94}\u{EDA0}",
            ],
        ),
    ] {
        let tree = tree_with_references(flags, text);
        assert_eq!(
            tree_outgoing_labels(&tree, "→"),
            expected,
            "{flags:?} {text}\n{tree}"
        );
    }
}

/// A blocks image writes no stress marks, so it can need a longer stem where
/// the text tree does not.
#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_blocks_lengthen_equal_reference_stems() {
    let svg = blocks_image(&[], EQUAL_STEM_TEXT);
    assert_eq!(svg_outgoing_labels(&svg), ["𝑟𝑖𝑐", "𝑟𝑖₁", "𝑟𝑎"]);
    let texts = svg_text_contents(&svg);
    for expected in ["𝑟𝑖₁", "𝑟𝑖𝑐⟨𝟣⟩"] {
        assert_eq!(
            texts.iter().filter(|text| *text == expected).count(),
            1,
            "{expected}: {texts:?}"
        );
    }

    let cyrillic = &["--orthography", "cyrillic"][..];
    let zbalermorna = &["--orthography", "zbalermorna"][..];
    let cbm = &["--dialect", "(cbm)"][..];
    for (flags, text, expected) in [
        (
            &[][..],
            "mi rinka ti .i ri raktu do",
            &["𝑟𝑖𝑛", "𝑟𝑖₁", "𝑟𝑎"][..],
        ),
        (cyrillic, EQUAL_STEM_TEXT, &["риш", "ри₁", "ра"]),
        (
            zbalermorna,
            EQUAL_STEM_TEXT,
            &[
                "\u{ED94}\u{EDA2}\u{ED86}",
                "\u{ED94}\u{EDA2}₁",
                "\u{ED94}\u{EDA0}",
            ],
        ),
        (&[], "ti rinka ta .i ti ricpurdi", &["𝑟𝑖𝑛", "𝑟𝑖𝑐"]),
        (cyrillic, "ti rinka ta .i ti ricpurdi", &["рин", "риш"]),
        (
            zbalermorna,
            "ti rinka ta .i ti ricpurdi",
            &["\u{ED94}\u{EDA2}\u{ED97}", "\u{ED94}\u{EDA2}\u{ED86}"],
        ),
        (
            &[],
            "ti rinka .i ri raktu do .i mi rinka ti",
            &["𝑟𝑖𝑛₁", "𝑟𝑖₁", "𝑟𝑎", "𝑟𝑖𝑛₂"],
        ),
        // The first word grows to its end before the two stems differ.
        (&[], "ti rinka .i mi rinklama", &["𝑟𝑖𝑛𝑘𝑎₁", "𝑟𝑖𝑛𝑘𝑙"]),
        // A longer stem reaches the stem of a third word. A whole word keeps
        // its stem there, and the third word grows.
        (
            cbm,
            "ti .abák. .i mi .aban. .i do .ábaks. .i ta .ábals.",
            &["𝑎𝑏𝑎𝑘₁", "𝑎𝑏𝑎𝑛₁", "𝑎𝑏𝑎𝑘𝑠₁", "𝑎𝑏𝑎𝑙"],
        ),
        // Without a whole word at that stem, the third word keeps it, because
        // it was there first.
        (
            cbm,
            "ti .abákan. .i mi .aban. .i do .ábaks. .i ta .ábals.",
            &["𝑎𝑏𝑎𝑘𝑎", "𝑎𝑏𝑎𝑛₁", "𝑎𝑏𝑎𝑘", "𝑎𝑏𝑎𝑙"],
        ),
        // The image spells these three words in the same way.
        (
            cbm,
            "ti .rín. .i mi .rin. .i do .rín.",
            &["𝑟𝑖₁", "𝑟𝑖₂", "𝑟𝑖₃"],
        ),
    ] {
        let svg = blocks_image(flags, text);
        assert_eq!(svg_outgoing_labels(&svg), expected, "{flags:?} {text}");
    }
}

/// The analysis has two links from `ri` to `lo zarci` here. The text tree and
/// the image show the label once at each end.
#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_shows_one_label_for_several_links_of_one_word() {
    let text = "la .alis. klama lo zarci .i ri goi ko'a blanu";
    let tree = tree_with_references(&[], text);
    assert_eq!(tree.matches("→ri₁").count(), 1, "{tree}");
    assert_eq!(tree.matches("ri₁→").count(), 1, "{tree}");
    let texts = svg_text_contents(&blocks_image(&[], text));
    let labels = texts
        .iter()
        .filter(|text| text.contains("𝑟𝑖"))
        .collect::<Vec<_>>();
    assert_eq!(labels.len(), 2, "{labels:?}");
    assert!(labels.contains(&&"→ 𝑟𝑖₁".to_owned()), "{labels:?}");
    assert!(labels.contains(&&"𝑟𝑖₁".to_owned()), "{labels:?}");
}

/// The slot of a `fai` place names the cmavo `fai`, so both the text tree
/// and the blocks image write it in the orthography, like the stem.
#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_fai_reference_labels_use_the_orthography() {
    let text = "mi fai do klama";
    for (orthography, label, leaf) in [
        ("latin", "k⟨fai⟩", "\"do\""),
        ("cyrillic", "к⟨фай⟩", "\"до\""),
        (
            "zbalermorna",
            "\u{ED82}⟨\u{ED83}\u{EDA6}⟩",
            "\"\u{ED91}\u{EDA3}\"",
        ),
    ] {
        let tree = orthography_stdout(&[
            "jbotci",
            "gentufa",
            "--orthography",
            orthography,
            "--format",
            "tree",
            "--show-refs",
            text,
        ]);
        let expected = format!("sumti: {label}→ Cmavo {leaf},");
        assert!(
            tree.lines().any(|line| line.trim() == expected),
            "{orthography}: {expected:?} not in\n{tree}"
        );
    }
    for (orthography, label) in [
        ("cyrillic", "к⟨фай⟩"),
        ("zbalermorna", "\u{ED82}⟨\u{ED83}\u{EDA6}⟩"),
    ] {
        let svg = orthography_stdout(&[
            "jbotci",
            "gentufa",
            "--orthography",
            orthography,
            "--format",
            "blocks",
            text,
        ]);
        let texts = svg_text_contents(&svg);
        assert!(
            texts.iter().any(|text| text == label),
            "{orthography}: {label:?} not in {texts:?}"
        );
        assert!(
            !texts.iter().any(|text| text.contains('𝖿')),
            "{orthography}: {texts:?}"
        );
    }
}

/// Run a command with `--mark-stress caps` and with `--mark-stress acute`.
#[requires(!args.is_empty())]
#[ensures(true)]
fn caps_and_acute_stdout(args: &[&str]) -> (String, String) {
    let with_stress = |stress: &str| {
        let mut full = vec![args[0], args[1], "--mark-stress", stress];
        full.extend_from_slice(&args[2..]);
        orthography_stdout(&full)
    };
    (with_stress("caps"), with_stress("acute"))
}

#[test]
#[requires(true)]
#[ensures(true)]
fn caps_writes_the_same_words_as_acute_in_other_orthographies() {
    for orthography in ["cyrillic", "zbalermorna"] {
        for decompose_args in [&[][..], &["--decompose-lujvo"][..]] {
            let mut vlasei = vec![
                "jbotci",
                "vlasei",
                "--orthography",
                orthography,
                "--format",
                "tree",
            ];
            vlasei.extend_from_slice(decompose_args);
            vlasei.extend_from_slice(&["mi", "brivla", "klama"]);
            let (caps, acute) = caps_and_acute_stdout(&vlasei);
            assert_eq!(caps, acute, "{vlasei:?}");
            let mut gentufa = vec![
                "jbotci",
                "gentufa",
                "--orthography",
                orthography,
                "--format",
                "tree",
            ];
            gentufa.extend_from_slice(decompose_args);
            gentufa.push("mi brivla");
            let (caps, acute) = caps_and_acute_stdout(&gentufa);
            assert_eq!(caps, acute, "{gentufa:?}");
            if orthography == "cyrillic" {
                let lujvo = if decompose_args.is_empty() {
                    "Lujvo \"бри\u{301}вла\""
                } else {
                    "Lujvo \"бри\u{301}·вла\""
                };
                assert!(
                    caps.contains(lujvo),
                    "{gentufa:?}: {lujvo:?} not in\n{caps}"
                );
            }
        }
        let (caps, acute) = caps_and_acute_stdout(&[
            "jbotci",
            "gentufa",
            "--orthography",
            orthography,
            "--format",
            "tree",
            "--show-refs",
            "mi klama",
        ]);
        assert_eq!(caps, acute, "{orthography} tree");
        assert!(
            !caps.contains("phonemes"),
            "{orthography}: raw phonemes in\n{caps}"
        );
        assert!(
            caps.contains('→'),
            "{orthography}: no outgoing reference in\n{caps}"
        );
        assert!(
            caps.contains('⟨'),
            "{orthography}: no incoming place in\n{caps}"
        );
        if orthography == "cyrillic" {
            assert!(caps.contains("кла\u{301}ма"), "{caps}");
        }
        let (caps, acute) = caps_and_acute_stdout(&[
            "jbotci",
            "gentufa",
            "--orthography",
            orthography,
            "--format",
            "blocks",
            "mi klama",
        ]);
        assert_eq!(caps, acute, "{orthography} blocks");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn caps_writes_the_good_words_of_a_recovered_tree_in_the_orthography() {
    let run = |stress: &str| {
        run_cli_capture(
            &[
                "jbotci",
                "gentufa",
                "--mark-stress",
                stress,
                "--orthography",
                "cyrillic",
                "--format",
                "tree",
                "mi klama ku'o",
            ],
            false,
        )
    };
    let caps = run("caps");
    let acute = run("acute");
    assert_eq!(caps.stdout, acute.stdout);
    assert!(caps.stdout.contains("кла\u{301}ма"), "{}", caps.stdout);
    assert!(caps.stdout.contains("ku'o"), "{}", caps.stdout);
    assert!(!caps.stdout.contains("klAma"), "{}", caps.stdout);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn stress_none_and_latin_caps_keep_their_forms() {
    let cyrillic = orthography_stdout(&[
        "jbotci",
        "gentufa",
        "--mark-stress",
        "none",
        "--orthography",
        "cyrillic",
        "--format",
        "brackets",
        "mi klama",
    ]);
    assert_eq!(cyrillic, "(ми клама)\n");
    let latin = orthography_stdout(&[
        "jbotci",
        "gentufa",
        "--mark-stress",
        "caps",
        "--format",
        "brackets",
        "mi klama",
    ]);
    assert_eq!(latin, "(mi klAma)\n");
}

/// A Latin caps tree writes the typed word. The old tree read the formatted
/// text back as canonical phonemes and failed on the capital vowel: it wrote
/// a raw `Gismu { phonemes, span }` object without references, and a
/// decomposed lujvo lost its stressed rafsi (`Lujvo "vla"`).
#[test]
#[requires(true)]
#[ensures(true)]
fn latin_caps_trees_write_the_typed_words() {
    let refs = orthography_stdout(&[
        "jbotci",
        "gentufa",
        "--format",
        "tree",
        "--mark-stress",
        "caps",
        "--show-refs",
        "mi klama",
    ]);
    assert_eq!(
        refs,
        "BridiWithLeadingTerms {\n  leading_terms: [\n    k\u{27e8}1\u{27e9}\u{2192} Cmavo \"mi\",\n  ],\n  bridi_tail: Gismu \"klAma\" \u{2192}k,\n}\n"
    );
    let decomposed = orthography_stdout(&[
        "jbotci",
        "gentufa",
        "--format",
        "tree",
        "--mark-stress",
        "caps",
        "--decompose-lujvo",
        "mi brivla",
    ]);
    assert_eq!(
        decomposed,
        "BridiWithLeadingTerms {\n  leading_terms: [\n    Cmavo \"mi\",\n  ],\n  bridi_tail: Lujvo \"brI\u{b7}vla\",\n}\n"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn blocks_render_a_text_with_a_non_lojban_tail_after_faho() {
    for orthography in ["latin", "cyrillic", "zbalermorna"] {
        let svg = orthography_stdout(&[
            "jbotci",
            "gentufa",
            "--orthography",
            orthography,
            "--format",
            "blocks",
            "mi klama fa'o hello world!",
        ]);
        assert!(svg.starts_with("<svg"), "{orthography}: {svg}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn blocks_render_a_quote_opener_after_zei() {
    for orthography in ["cyrillic", "zbalermorna"] {
        for text in ["lo broda zei zoi cu klama", "lo broda zei y zoi cu klama"] {
            let svg = orthography_stdout(&[
                "jbotci",
                "gentufa",
                "--orthography",
                orthography,
                "--format",
                "blocks",
                text,
            ]);
            assert!(svg.starts_with("<svg"), "{orthography} {text:?}: {svg}");
        }
    }
}

/// The parse leaves out a hesitation that a quote reader skips, so the views
/// of the parsed words do not write it. Only a view of the source text does.
#[test]
#[requires(true)]
#[ensures(true)]
fn views_of_parsed_words_leave_out_a_skipped_hesitation() {
    let gentufa = |format| {
        orthography_stdout(&[
            "jbotci",
            "gentufa",
            "--orthography",
            "cyrillic",
            "--format",
            format,
            "zo .y. valsi cu klama",
        ])
    };
    let words = "зо ва\u{301}лси шу кла\u{301}ма";
    assert_eq!(gentufa("plain"), format!("{words}\n"));
    let svg_texts = svg_text_contents(&gentufa("blocks"));
    for word in words.split(' ') {
        assert_eq!(
            svg_texts.iter().filter(|text| *text == word).count(),
            1,
            "{word:?}: {svg_texts:?}"
        );
    }
    assert!(
        !svg_texts.iter().any(|text| text.contains(['y', 'ъ'])),
        "{svg_texts:?}"
    );

    let vlasei = |source: &str, options: &[&str]| {
        let mut args = vec!["jbotci", "vlasei"];
        args.extend_from_slice(options);
        args.push(source);
        orthography_stdout(&args)
    };
    assert_eq!(
        vlasei("zo .y. valsi", &["--orthography", "cyrillic"]),
        "(зо ва\u{301}лси)\n"
    );
    for (source, ipa) in [
        ("zo y valsi", "zo ˈval.si\n"),
        ("zo y . y valsi", "zo ˈval.si\n"),
        ("zo .y. valsi", "zo ˈʔval.si\n"),
    ] {
        assert_eq!(vlasei(source, &["--format", "ipa"]), ipa, "{source}");
    }
}

/// The font family and the text content of each `<text>` element.
#[requires(true)]
#[ensures(true)]
fn svg_text_fonts(svg: &str) -> Vec<(String, String)> {
    let mut texts = Vec::new();
    let mut rest = svg;
    while let Some(start) = rest.find("<text") {
        rest = &rest[start..];
        let open_end = rest.find('>').expect("text element closes its start tag");
        let close = rest.find("</text>").expect("text element has an end tag");
        let open = &rest[..open_end];
        let family = open
            .split("font-family=\"")
            .nth(1)
            .and_then(|tail| tail.split('"').next())
            .unwrap_or_default();
        texts.push((family.to_owned(), rest[open_end + 1..close].to_owned()));
        rest = &rest[close..];
    }
    texts
}

#[test]
#[requires(true)]
#[ensures(true)]
fn zbalermorna_reference_labels_name_crisa_in_their_font_list() {
    for text in ["mi fai do klama", "mi klama bau do"] {
        for (orthography, family) in [
            ("latin", "STIX Two Text, STIX Two Math, serif"),
            ("zbalermorna", "STIX Two Text, STIX Two Math, Crisa, serif"),
        ] {
            let svg = orthography_stdout(&[
                "jbotci",
                "gentufa",
                "--orthography",
                orthography,
                "--format",
                "blocks",
                text,
            ]);
            let references: Vec<_> = svg_text_fonts(&svg)
                .into_iter()
                .filter(|(_, content)| content.contains('⟨') || content.contains('→'))
                .collect();
            // Outgoing arrows and the incoming place and modal slots.
            assert!(
                references.iter().any(|(_, content)| content.contains('→')),
                "{orthography} {text:?}: {references:?}"
            );
            assert!(
                references.iter().any(|(_, content)| content.contains('⟨')),
                "{orthography} {text:?}: {references:?}"
            );
            for (font, content) in &references {
                assert_eq!(font, family, "{orthography} {text:?}: {content:?}");
            }
        }
        // The PNG renderer has its own font fallback. It must still render.
        let png = run_success_bytes(&[
            "jbotci",
            "gentufa",
            "--orthography",
            "zbalermorna",
            "--format",
            "blocks",
            "--output-type",
            "png",
            text,
        ]);
        assert!(png.starts_with(b"\x89PNG"), "{text:?}");
    }
}

/// The text content of each `<text>` element of an SVG image.
#[requires(true)]
#[ensures(true)]
fn svg_text_contents(svg: &str) -> Vec<String> {
    let mut texts = Vec::new();
    let mut rest = svg;
    while let Some(start) = rest.find("<text") {
        rest = &rest[start..];
        let open_end = rest.find('>').expect("text element closes its start tag");
        let close = rest.find("</text>").expect("text element has an end tag");
        texts.push(rest[open_end + 1..close].to_owned());
        rest = &rest[close..];
    }
    texts
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_recovered_tree_writes_its_words_in_the_orthography() {
    let run = run_cli_capture(
        &[
            "jbotci",
            "gentufa",
            "--orthography",
            "cyrillic",
            "--format",
            "tree",
            "mi klama ku'o",
        ],
        false,
    );
    assert_eq!(run.status, CliStatus::Failure);
    assert!(
        run.stderr.contains("syntax.unexpected-cmavo"),
        "{}",
        run.stderr
    );
    // Word leaves follow the orthography. The error leaf quotes the source
    // text as typed, because it is not a parsed word.
    assert_eq!(
        run.stdout,
        "BridiWithLeadingTerms {\n  leading_terms: [\n    Cmavo \"ми\",\n  ],\n  \
         bridi_tail: SelbriSimpleBridiTail {\n    selbri: Gismu \"кла́ма\",\n    \
         terms: Error \"ku'o\",\n  },\n}\n"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlasei_orthography_writes_brackets_and_tree() {
    assert_eq!(
        orthography_stdout(&[
            "jbotci",
            "vlasei",
            "--orthography",
            "cyrillic",
            "mi brivla .alis.",
        ]),
        "(ми бри́вла .алис.)\n"
    );
    assert_eq!(
        orthography_stdout(&[
            "jbotci",
            "vlasei",
            "--orthography",
            "cyrillic",
            "--format",
            "tree",
            "mi brivla",
        ]),
        "[\n  Cmavo \"ми\",\n  Lujvo \"бри́вла\",\n]\n"
    );
    assert_eq!(
        orthography_stdout(&[
            "jbotci",
            "vlasei",
            "--orthography",
            "zbalermorna",
            "--format",
            "brackets",
            "--decompose-lujvo",
            "brivla",
        ]),
        "\u{ED90}\u{ED94}\u{EDA2}\u{ED98}·\u{ED93}\u{ED84}\u{EDA0}\n"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlatai_orthography_writes_phonemes_rafsi_and_parts_but_echoes_the_input() {
    assert_eq!(
        orthography_stdout(&["jbotci", "vlatai", "--orthography", "cyrillic", "klama"]),
        "valsi: klama\nstatus: valid\ncategory: gismu\nphonemes: кла́ма\n\
         possible rafsi: каа кам кла лаа лам\n"
    );
    assert_eq!(
        orthography_stdout(&["jbotci", "vlatai", "--orthography", "zbalermorna", "brivla",]),
        "valsi: brivla\nstatus: valid\ncategory: lujvo\n\
         phonemes: \u{ED90}\u{ED94}\u{EDA2}\u{ED98}\u{ED93}\u{ED84}\u{EDA0}\n\
         split: \u{ED90}\u{ED94}\u{EDA2}-\u{ED93}\u{ED84}\u{EDA0}\nparts:\n  \
         - rafsi: \u{ED90}\u{ED94}\u{EDA2} (ccv-rafsi)\n  \
         - rafsi: \u{ED93}\u{ED84}\u{EDA0} (ccv-rafsi)\n"
    );
    assert_eq!(
        orthography_stdout(&["jbotci", "vlatai", "--orthography", "cyrillic", "ybu"]),
        "valsi: ybu\nstatus: valid\ncategory: lerfu-word\nphonemes: ъ бу\nselma'o: BY\n"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn orthography_is_rejected_where_the_output_stays_latin() {
    for (args, message) in [
        (
            &[
                "jbotci",
                "gentufa",
                "--orthography",
                "zbalermorna",
                "--format",
                "json",
                "mi",
            ][..],
            "`--orthography zbalermorna` is only supported with `--format tree`",
        ),
        (
            &[
                "jbotci",
                "gentufa",
                "--orthography",
                "cyrillic",
                "--format",
                "raw",
                "mi",
            ][..],
            "`--orthography cyrillic` is only supported with `--format tree`",
        ),
        (
            &[
                "jbotci",
                "vlasei",
                "--orthography",
                "cyrillic",
                "--format",
                "ipa",
                "mi",
            ][..],
            "`--orthography cyrillic` is only supported with `--format tree` or `--format brackets`",
        ),
        (
            &[
                "jbotci",
                "vlasei",
                "--orthography",
                "cyrillic",
                "--format",
                "json",
                "mi",
            ][..],
            "`--orthography cyrillic` is only supported with `--format tree` or `--format brackets`",
        ),
        (
            &[
                "jbotci",
                "vlatai",
                "--orthography",
                "cyrillic",
                "--format",
                "json",
                "mi",
            ][..],
            "`--orthography cyrillic` is only supported with `--format text`",
        ),
        (
            &[
                "jbotci",
                "gentufa",
                "--orthography",
                "cyrillic",
                "--ascii",
                "mi",
            ][..],
            "`--ascii` is not compatible with `--orthography cyrillic`",
        ),
        (
            &[
                "jbotci",
                "vlasei",
                "--orthography",
                "zbalermorna",
                "--mark-glides",
                "none",
                "coi",
            ][..],
            "`--mark-glides none` is not compatible with `--orthography zbalermorna`",
        ),
    ] {
        let cli = Cli::try_parse_from(args).expect("orthography arguments parse");
        let error = run_cli(cli, &mut Vec::new(), &mut Vec::new(), false)
            .expect_err("orthography conflict rejected");
        assert!(error.to_string().contains(message), "{args:?}: {error}");
    }
    let latin_json = orthography_stdout(&[
        "jbotci",
        "gentufa",
        "--orthography",
        "latin",
        "--format",
        "json",
        "mi",
    ]);
    assert!(latin_json.starts_with('{'), "{latin_json}");
}

#[cfg(unix)]
#[invariant(true)]
struct BinaryCliRun {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

#[cfg(unix)]
#[requires(true)]
#[ensures(true)]
fn run_jbotci_piped(args: &[&str]) -> BinaryCliRun {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_jbotci"));
    command.args(args);
    command.env("TERM", "xterm-256color");
    command.env_remove("FORCE_COLOR");
    command.env_remove("NO_COLOR");
    command.env_remove("CLICOLOR");
    command.env_remove("CLICOLOR_FORCE");
    let output = command.output().expect("run jbotci binary");
    BinaryCliRun {
        code: output.status.code(),
        stdout: output.stdout,
        stderr: output.stderr,
    }
}

#[cfg(unix)]
#[requires(width > 0)]
#[ensures(true)]
fn open_test_pty(width: u16, raw_output: bool) -> (std::fs::File, std::fs::File) {
    use std::fs::File;
    use std::os::fd::{AsRawFd, FromRawFd};

    let mut master = -1;
    let mut slave = -1;
    let mut size = libc::winsize {
        ws_row: 24,
        ws_col: width,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: openpty writes both descriptors into initialized storage.
    let result = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null(),
            &raw mut size,
        )
    };
    assert_eq!(
        result,
        0,
        "open test PTY: {}",
        std::io::Error::last_os_error()
    );
    // SAFETY: openpty returned two owned file descriptors on success.
    let (master, slave) = unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) };
    for fd in [master.as_raw_fd(), slave.as_raw_fd()] {
        // SAFETY: Both descriptors belong to this PTY pair.
        assert_eq!(
            unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) },
            0
        );
    }
    if raw_output {
        let slave_fd = slave.as_raw_fd();
        let mut attributes = std::mem::MaybeUninit::<libc::termios>::uninit();
        // SAFETY: The slave is an open PTY and tcgetattr initializes attributes.
        assert_eq!(
            unsafe { libc::tcgetattr(slave_fd, attributes.as_mut_ptr()) },
            0
        );
        // SAFETY: tcgetattr succeeded and initialized attributes.
        let mut attributes = unsafe { attributes.assume_init() };
        attributes.c_oflag &= !libc::OPOST;
        // SAFETY: attributes comes from this PTY and remains valid for tcsetattr.
        assert_eq!(
            unsafe { libc::tcsetattr(slave_fd, libc::TCSANOW, &attributes) },
            0
        );
    }
    let master_fd = master.as_raw_fd();
    // SAFETY: master owns this open file descriptor.
    let flags = unsafe { libc::fcntl(master_fd, libc::F_GETFL) };
    assert!(flags >= 0, "read PTY master flags");
    assert_eq!(
        unsafe { libc::fcntl(master_fd, libc::F_SETFL, flags | libc::O_NONBLOCK) },
        0,
        "set PTY master nonblocking"
    );
    (master, slave)
}

#[cfg(unix)]
#[requires(true)]
#[ensures(true)]
fn read_two_pty_masters(
    mut first: std::fs::File,
    mut second: std::fs::File,
    deadline: std::time::Instant,
) -> (Vec<u8>, Vec<u8>) {
    use std::io::{Error, ErrorKind, Read};
    use std::os::fd::AsRawFd;

    let mut first_bytes = Vec::new();
    let mut second_bytes = Vec::new();
    let mut first_open = true;
    let mut second_open = true;
    let mut buffer = [0u8; 8192];

    while first_open || second_open {
        let remaining = jbotci_interrupt::remaining_before(std::time::Instant::now(), deadline)
            .expect("PTY child closes streams before deadline");
        let millis = i32::try_from(remaining.as_millis().saturating_add(1)).unwrap_or(i32::MAX);
        let mut fds = [
            libc::pollfd {
                fd: if first_open { first.as_raw_fd() } else { -1 },
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: if second_open { second.as_raw_fd() } else { -1 },
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: Open descriptors belong to `first` and `second`; `-1` is ignored by poll.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, millis) };
        if ready == 0 {
            continue;
        }
        if ready < 0 {
            let error = Error::last_os_error();
            if error.kind() == ErrorKind::Interrupted {
                continue;
            }
            panic!("poll PTY masters: {error}");
        }
        for (slot, file, out, open) in [
            (0usize, &mut first, &mut first_bytes, &mut first_open),
            (1usize, &mut second, &mut second_bytes, &mut second_open),
        ] {
            if !*open || fds[slot].revents == 0 {
                continue;
            }
            loop {
                match file.read(&mut buffer) {
                    Ok(0) => {
                        *open = false;
                        break;
                    }
                    Ok(count) => out.extend_from_slice(&buffer[..count]),
                    Err(error)
                        if matches!(
                            error.kind(),
                            ErrorKind::Interrupted | ErrorKind::WouldBlock
                        ) =>
                    {
                        if (fds[slot].revents & libc::POLLHUP) != 0 {
                            *open = false;
                        }
                        break;
                    }
                    // Linux reports EIO when the slave closes.
                    Err(error) if error.raw_os_error() == Some(libc::EIO) => {
                        *open = false;
                        break;
                    }
                    Err(error) => panic!("read PTY master: {error}"),
                }
            }
        }
    }
    (first_bytes, second_bytes)
}

#[cfg(unix)]
#[requires(true)]
#[ensures(true)]
fn run_jbotci_on_pty(args: &[&str]) -> BinaryCliRun {
    let (stdout_master, stdout_slave) = open_test_pty(80, false);
    let (stderr_master, stderr_slave) = open_test_pty(80, true);
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_jbotci"));
    command.args(args);
    command.stdin(std::process::Stdio::null());
    command.stdout(stdout_slave);
    command.stderr(stderr_slave);
    command.env("TERM", "xterm-256color");
    command.env_remove("FORCE_COLOR");
    command.env_remove("NO_COLOR");
    command.env_remove("CLICOLOR");
    command.env_remove("CLICOLOR_FORCE");
    let mut child = command.spawn().expect("spawn jbotci on PTY");
    drop(command);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let (stdout, stderr) = read_two_pty_masters(stdout_master, stderr_master, deadline);
    let status = child.wait().expect("wait for PTY child");
    BinaryCliRun {
        code: status.code(),
        stdout,
        stderr,
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_output_file_writes_pipe_bytes_for_valid_and_recovered_across_all_formats() {
    let dir = tempfile::tempdir().expect("tempdir");
    let formats: &[(&str, Option<&str>)] = &[
        ("brackets", None),
        ("plain", None),
        ("mekso/gfm", None),
        ("mekso/mathml", None),
        ("blocks", Some("svg")),
        ("blocks", Some("png")),
        ("tree", None),
        ("raw", None),
        ("json", None),
    ];
    for &(format, output_type) in formats {
        for (text, expected_status, expected_diag) in [
            ("mi klama", CliStatus::Success, None),
            (
                "mi klama be",
                CliStatus::Failure,
                Some("syntax.incomplete-selbri"),
            ),
        ] {
            let mut pipe_args = vec!["jbotci", "gentufa", "--color=never", "--format", format];
            if let Some(kind) = output_type {
                pipe_args.extend(["--output-type", kind]);
            }
            pipe_args.push(text);
            let pipe_cli = Cli::try_parse_from(&pipe_args).expect("pipe args parse");
            let mut pipe_stdout = Vec::new();
            let mut pipe_stderr = Vec::new();
            let pipe_status = run_cli(pipe_cli, &mut pipe_stdout, &mut pipe_stderr, false)
                .expect("pipe run succeeds");
            assert_eq!(
                pipe_status, expected_status,
                "{format} {output_type:?} {text}"
            );
            let pipe_stderr_text = String::from_utf8(pipe_stderr.clone()).expect("stderr UTF-8");
            if let Some(code) = expected_diag {
                assert!(
                    pipe_stderr_text.contains(code),
                    "{format}: {pipe_stderr_text}"
                );
            } else {
                assert!(pipe_stderr_text.is_empty(), "{format}: {pipe_stderr_text}");
            }
            if format == "brackets" {
                let expected = if expected_status == CliStatus::Success {
                    "(mi kláma)\n".as_bytes()
                } else {
                    "(mi [kláma {be ‼‼}])\n".as_bytes()
                };
                assert_eq!(pipe_stdout, expected, "{text}");
            }

            for prefill in [false, true] {
                let path = dir.path().join(format!(
                    "out-{}-{}-{}-{}",
                    format.replace('/', "_"),
                    output_type.unwrap_or("default"),
                    if expected_status == CliStatus::Success {
                        "ok"
                    } else {
                        "rec"
                    },
                    if prefill { "keep" } else { "fresh" },
                ));
                if prefill {
                    fs::write(&path, b"KEEP").expect("write KEEP");
                }
                let path_arg = path.to_string_lossy().into_owned();
                let mut file_args = vec![
                    "jbotci",
                    "gentufa",
                    "--color=never",
                    "--format",
                    format,
                    "-o",
                    path_arg.as_str(),
                ];
                if let Some(kind) = output_type {
                    file_args.extend(["--output-type", kind]);
                }
                file_args.push(text);
                let file_cli = Cli::try_parse_from(&file_args).expect("file args parse");
                let mut file_stdout = Vec::new();
                let mut file_stderr = Vec::new();
                let file_status = run_cli(file_cli, &mut file_stdout, &mut file_stderr, false)
                    .expect("file run succeeds");

                assert_eq!(
                    file_status, pipe_status,
                    "{format} {output_type:?} {text} {prefill}"
                );
                assert!(
                    file_stdout.is_empty(),
                    "{format} {output_type:?} {text} {prefill}"
                );
                assert_eq!(
                    file_stderr, pipe_stderr,
                    "{format} {output_type:?} {text} {prefill}"
                );
                let written = fs::read(&path).expect("read output file");
                assert_eq!(
                    written, pipe_stdout,
                    "{format} {output_type:?} {text} {prefill}"
                );
            }
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_output_file_infers_png_and_overwrites_stale_file_on_recovery() {
    let dir = tempfile::tempdir().expect("tempdir");
    let text = "mi klama gi.e";
    let pipe_cli = Cli::try_parse_from([
        "jbotci",
        "gentufa",
        "--color=never",
        "--format",
        "blocks",
        "--output-type",
        "png",
        text,
    ])
    .expect("pipe PNG args parse");
    let mut pipe_stdout = Vec::new();
    let mut pipe_stderr = Vec::new();
    let pipe_status = run_cli(pipe_cli, &mut pipe_stdout, &mut pipe_stderr, false)
        .expect("pipe PNG recovery runs");
    assert_eq!(pipe_status, CliStatus::Failure);
    assert!(pipe_stdout.starts_with(b"\x89PNG\r\n\x1a\n"));
    let pipe_stderr_text = String::from_utf8(pipe_stderr.clone()).expect("stderr UTF-8");
    assert!(
        pipe_stderr_text.contains("syntax.unexpected-cmavo"),
        "{pipe_stderr_text}"
    );

    for prefill in [false, true] {
        let path = dir
            .path()
            .join(if prefill { "keep.png" } else { "fresh.png" });
        if prefill {
            fs::write(&path, b"KEEP").expect("write KEEP");
        }
        let path_arg = path.to_string_lossy().into_owned();
        let file_cli = Cli::try_parse_from([
            "jbotci",
            "gentufa",
            "--color=never",
            "--format",
            "blocks",
            "-o",
            path_arg.as_str(),
            text,
        ])
        .expect("file PNG args parse");
        let mut file_stdout = Vec::new();
        let mut file_stderr = Vec::new();
        let file_status = run_cli(file_cli, &mut file_stdout, &mut file_stderr, false)
            .expect("file PNG recovery runs");

        assert_eq!(file_status, CliStatus::Failure);
        assert!(file_stdout.is_empty());
        assert_eq!(file_stderr, pipe_stderr);
        let written = fs::read(&path).expect("read PNG file");
        assert_eq!(written, pipe_stdout);
        assert!(written.starts_with(b"\x89PNG\r\n\x1a\n"));
    }
}

#[cfg(unix)]
#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_blocks_png_is_refused_on_terminal_stdout() {
    for text in ["mi klama", "mi klama be"] {
        let run = run_jbotci_on_pty(&[
            "gentufa",
            "--format",
            "blocks",
            "--output-type",
            "png",
            "--color=never",
            text,
        ]);
        assert_eq!(run.code, Some(1), "{text}");
        assert!(run.stdout.is_empty(), "{text}: {:?}", run.stdout);
        assert_eq!(
            String::from_utf8(run.stderr).expect("stderr UTF-8"),
            "jbotci: PNG output requires a file or pipe. Use -o FILE.png.\n",
            "{text}"
        );
    }

    let benchmark_run = run_jbotci_on_pty(&[
        "--benchmark",
        "2",
        "gentufa",
        "--format",
        "blocks",
        "--output-type",
        "png",
        "--color=never",
        "mi klama",
    ]);
    assert_eq!(benchmark_run.code, Some(1));
    assert!(benchmark_run.stdout.is_empty());
    assert_eq!(
        String::from_utf8(benchmark_run.stderr).expect("stderr UTF-8"),
        "jbotci: PNG output requires a file or pipe. Use -o FILE.png.\n"
    );

    let trace_list_run = run_jbotci_on_pty(&[
        "gentufa",
        "--format",
        "blocks",
        "--output-type",
        "png",
        "--trace-list",
    ]);
    assert_eq!(trace_list_run.code, Some(0));
    assert!(!trace_list_run.stdout.is_empty());
    assert!(trace_list_run.stderr.is_empty());
}

#[cfg(unix)]
#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_output_file_auto_color_disables_file_ansi_and_preserves_stderr_and_overrides() {
    let dir = tempfile::tempdir().expect("tempdir");

    // First prove that auto color actually styles stdout on this PTY when no -o file is used.
    let tty_plain = run_jbotci_on_pty(&["gentufa", "--format", "json", "mi klama"]);
    assert_eq!(tty_plain.code, Some(0));
    assert!(
        String::from_utf8_lossy(&tty_plain.stdout).contains("\x1b["),
        "expected ANSI escapes on terminal stdout without -o"
    );

    for (text, expected_code) in [("mi klama", 0), ("mi klama be", 1)] {
        let pipe_uncolored =
            run_jbotci_piped(&["gentufa", "--format", "json", "--color=never", text]);
        assert_eq!(pipe_uncolored.code, Some(expected_code));
        let pipe_colored =
            run_jbotci_piped(&["gentufa", "--format", "json", "--color=always", text]);
        assert_eq!(pipe_colored.code, Some(expected_code));
        assert!(pipe_colored.stdout.contains(&0x1b));

        for prefill in [false, true] {
            for (label, color_arg, expect_color) in [
                ("omitted", None, false),
                ("auto", Some("--color=auto"), false),
                ("never", Some("--color=never"), false),
                ("always", Some("--color=always"), true),
            ] {
                let path = dir
                    .path()
                    .join(format!("out-{expected_code}-{prefill}-{label}.json"));
                if prefill {
                    fs::write(&path, b"KEEP").expect("write KEEP");
                }
                let path_arg = path.to_string_lossy().into_owned();
                let mut args = vec!["gentufa", "--format", "json", "-o", path_arg.as_str()];
                if let Some(color) = color_arg {
                    args.push(color);
                }
                args.push(text);
                let run = run_jbotci_on_pty(&args);
                assert_eq!(run.code, Some(expected_code), "{text} {prefill} {label}");
                assert!(run.stdout.is_empty(), "{text} {prefill} {label}");
                let written = fs::read(&path).expect("read JSON file");
                if expect_color {
                    assert_eq!(written, pipe_colored.stdout, "{text} {prefill} {label}");
                    assert!(written.contains(&0x1b), "{text} {prefill} {label}");
                } else {
                    assert_eq!(written, pipe_uncolored.stdout, "{text} {prefill} {label}");
                    assert!(!written.contains(&0x1b), "{text} {prefill} {label}");
                    let _: serde_json::Value = serde_json::from_slice(&written)
                        .expect("file output decodes as one JSON value");
                }
            }
        }
    }

    // With --trace=sumti:3 and automatic color, terminal stderr keeps colored trace events
    // while -o out.json stays plain valid JSON.
    let trace_path = dir.path().join("traced.json");
    let trace_path_arg = trace_path.to_string_lossy().into_owned();
    let traced = run_jbotci_on_pty(&[
        "gentufa",
        "--format",
        "json",
        "--trace=sumti:3",
        "-o",
        trace_path_arg.as_str(),
        "mi klama",
    ]);
    assert_eq!(traced.code, Some(0));
    assert!(traced.stdout.is_empty());
    let trace_stderr = String::from_utf8(traced.stderr).expect("trace stderr UTF-8");
    let event = trace_stderr
        .lines()
        .find(|line| line.contains("sumti") && line.contains("->"))
        .expect("sumti trace event");
    assert!(event.contains("\x1b["), "{trace_stderr}");
    let traced_json = fs::read(&trace_path).expect("read traced JSON");
    assert!(!traced_json.contains(&0x1b));
    let _: serde_json::Value = serde_json::from_slice(&traced_json).expect("valid JSON");

    // Stdin dispatch path shares the same file color suppression.
    let stdin_path = dir.path().join("stdin.json");
    let stdin_path_arg = stdin_path.to_string_lossy().into_owned();
    let cli = Cli::try_parse_from([
        "jbotci",
        "gentufa",
        "--format",
        "json",
        "-o",
        stdin_path_arg.as_str(),
    ])
    .expect("stdin gentufa args parse");
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let status = run_cli_with_stdin_and_width(
        cli,
        &mut stdout,
        &mut stderr,
        CliColorPolicy::same(true),
        80,
        "mi klama",
    )
    .expect("stdin gentufa run");
    assert_eq!(status, CliStatus::Success);
    assert!(stdout.is_empty());
    let stdin_json = fs::read(&stdin_path).expect("read stdin JSON");
    assert!(!stdin_json.contains(&0x1b));
    let _: serde_json::Value = serde_json::from_slice(&stdin_json).expect("valid JSON");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_output_file_directory_reports_write_error_without_stdout_fallback() {
    let dir = tempfile::tempdir().expect("tempdir");
    let dir_arg = dir.path().to_string_lossy().into_owned();
    for text in ["mi klama", "mi klama be"] {
        let cli = Cli::try_parse_from([
            "jbotci",
            "gentufa",
            "--color=never",
            "--format",
            "brackets",
            "-o",
            dir_arg.as_str(),
            text,
        ])
        .expect("directory -o args parse");
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let error = run_cli(cli, &mut stdout, &mut stderr, false)
            .expect_err("directory -o must fail to write");
        assert!(error.to_string().contains(&dir_arg), "{text}: {error}");
        assert!(stdout.is_empty(), "{text}: stdout must stay empty");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_output_file_control_absent_on_morphology_error_and_empty_tree_json() {
    let dir = tempfile::tempdir().expect("tempdir");
    for prefill in [false, true] {
        let path = dir
            .path()
            .join(if prefill { "keep.json" } else { "fresh.json" });
        if prefill {
            fs::write(&path, b"KEEP").expect("write KEEP");
        }
        let path_arg = path.to_string_lossy().into_owned();

        // Morphology failure produces no result: file stays absent or unchanged.
        let morph_cli = Cli::try_parse_from([
            "jbotci",
            "gentufa",
            "--color=never",
            "--format",
            "json",
            "-o",
            path_arg.as_str(),
            "mi @@@",
        ])
        .expect("morphology failure args parse");
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let status = run_cli(morph_cli, &mut stdout, &mut stderr, false)
            .expect("morphology failure returns status");
        assert_eq!(status, CliStatus::Failure);
        assert!(stdout.is_empty());
        assert!(
            String::from_utf8(stderr)
                .expect("stderr UTF-8")
                .contains("morphology.invalid-character")
        );
        if prefill {
            assert_eq!(fs::read(&path).expect("KEEP preserved"), b"KEEP");
        } else {
            assert!(!path.exists(), "fresh file must stay absent");
        }

        // Valid empty tree writes `{}\n`.
        let empty_cli = Cli::try_parse_from([
            "jbotci",
            "gentufa",
            "--color=never",
            "--format",
            "json",
            "-o",
            path_arg.as_str(),
            "le broda sa le si",
        ])
        .expect("empty tree args parse");
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let status =
            run_cli(empty_cli, &mut stdout, &mut stderr, false).expect("empty tree succeeds");
        assert_eq!(status, CliStatus::Success);
        assert!(stdout.is_empty());
        assert!(stderr.is_empty());
        assert_eq!(fs::read(&path).expect("read empty tree JSON"), b"{}\n");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_help_documents_output_file_and_png_terminal_restriction() {
    let error = Cli::try_parse_from(["jbotci", "gentufa", "--help"]).expect_err("help");
    assert_eq!(error.kind(), ErrorKind::DisplayHelp);
    let help = error
        .to_string()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(help.contains("Recovered parses"), "{help}");
    assert!(help.contains("status 1"), "{help}");
    assert!(help.contains("no result"), "{help}");
    assert!(help.contains("PNG output requires"), "{help}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlatai_ascii_uses_unmarked_phonemes_across_all_result_shapes_in_json_and_text() {
    let json_run = run_cli_capture(
        &[
            "jbotci", "vlatai", "--ascii", "--format", "json", "--indent", "0", "klama", "ia",
            "mi klama", "y", "ybu", "@@@",
        ],
        false,
    );
    assert_eq!(json_run.status, CliStatus::Failure);
    assert!(json_run.stderr.is_empty());
    let report: serde_json::Value = serde_json::from_str(&json_run.stdout).expect("valid JSON");
    let items = report.as_array().expect("JSON array of 6 items");
    assert_eq!(items.len(), 6);

    assert_eq!(items[0]["status"], "valid");
    assert_eq!(items[0]["classification"]["phonemes"], "klama");
    assert_eq!(
        items[0]["word"][0]["PlainWord"]["Gismu"]["phonemes"],
        "klama"
    );

    assert_eq!(items[1]["status"], "valid");
    assert_eq!(items[1]["classification"]["phonemes"], "ia");
    assert_eq!(items[1]["word"][0]["PlainWord"]["Cmavo"]["phonemes"], "ia");

    assert_eq!(items[2]["status"], "not-single-word");
    assert_eq!(
        items[2]["words"],
        serde_json::json!([
            {"PlainWord": {"Cmavo": {"phonemes": "mi", "span": [0, 2]}}},
            {"PlainWord": {"Gismu": {"phonemes": "klama", "span": [3, 8]}}},
        ])
    );

    assert_eq!(items[3]["status"], "valid");
    assert_eq!(items[3]["classification"]["phonemes"], "y");
    assert_eq!(
        items[3]["word"],
        serde_json::json!([{"Hesitation": {"phonemes": "y", "span": [0, 1]}}])
    );

    assert_eq!(items[4]["status"], "valid");
    assert_eq!(items[4]["classification"]["phonemes"], "y bu");
    assert_eq!(
        items[4]["word"],
        serde_json::json!([{
            "LerfuWord": {
                "base": {"PlainWord": {"Cmavo": {"phonemes": "y", "span": [0, 1]}}},
                "bu": {"Cmavo": {"phonemes": "bu", "span": [1, 3]}},
            }
        }])
    );

    assert_eq!(items[5]["status"], "invalid");
    let invalid_obj = items[5].as_object().expect("invalid object");
    assert_eq!(invalid_obj.len(), 3, "{invalid_obj:?}");
    assert!(invalid_obj.contains_key("input"));
    assert!(invalid_obj.contains_key("status"));
    assert!(
        invalid_obj["diagnostics"]
            .as_array()
            .is_some_and(|diags| !diags.is_empty())
    );

    let text_run = run_cli_capture(
        &[
            "jbotci", "vlatai", "--ascii", "klama", "ia", "mi klama", "y", "ybu", "@@@",
        ],
        false,
    );
    assert_eq!(text_run.status, CliStatus::Failure);
    assert!(text_run.stderr.is_empty());
    assert_in_order(
        &text_run.stdout,
        &[
            "valsi: klama\nstatus: valid\ncategory: gismu\nphonemes: klama\n",
            "valsi: ia\nstatus: valid\ncategory: cmavo\nphonemes: ia\n",
            "valsi: mi klama\nstatus: not-single-word\n",
            "words: (mi klama)\n",
            "valsi: y\nstatus: valid\ncategory: hesitation\nphonemes: y\n",
            "valsi: ybu\nstatus: valid\ncategory: lerfu-word\nphonemes: y bu\n",
            "valsi: @@@\nstatus: invalid\n",
        ],
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlatai_stress_and_glide_flags_govern_classification_and_nested_words_with_literal_input() {
    let cases: &[(&[&str], &str, &str)] = &[
        (
            &["--mark-stress", "none", "--mark-glides", "none"],
            "klama",
            "ia",
        ),
        (&["--mark-stress", "caps"], "klAma", "ĭa"),
        (&[], "kláma", "ĭa"),
    ];
    for &(flags, expected_klama, expected_ia) in cases {
        let mut json_args = vec!["jbotci", "vlatai", "--format", "json"];
        json_args.extend_from_slice(flags);
        json_args.extend(["klama", "ia"]);
        let json_run = run_cli_capture(&json_args, false);
        assert_eq!(json_run.status, CliStatus::Success, "{flags:?}");
        let report: serde_json::Value = serde_json::from_str(&json_run.stdout).expect("valid JSON");
        assert_eq!(
            report[0]["classification"]["phonemes"], expected_klama,
            "{flags:?}"
        );
        assert_eq!(
            report[0]["word"][0]["PlainWord"]["Gismu"]["phonemes"], expected_klama,
            "{flags:?}"
        );
        assert_eq!(
            report[1]["classification"]["phonemes"], expected_ia,
            "{flags:?}"
        );
        assert_eq!(
            report[1]["word"][0]["PlainWord"]["Cmavo"]["phonemes"], expected_ia,
            "{flags:?}"
        );

        let mut text_args = vec!["jbotci", "vlatai"];
        text_args.extend_from_slice(flags);
        text_args.extend(["klama", "ia"]);
        let text_run = run_cli_capture(&text_args, false);
        assert_eq!(text_run.status, CliStatus::Success, "{flags:?}");
        assert!(
            text_run
                .stdout
                .contains(&format!("phonemes: {expected_klama}\n")),
            "{flags:?}: {}",
            text_run.stdout
        );
        assert!(
            text_run
                .stdout
                .contains(&format!("phonemes: {expected_ia}\n")),
            "{flags:?}: {}",
            text_run.stdout
        );
    }

    // Input `kláma` stays literal even under `--ascii`, while phonemes and span follow the rules.
    let literal_json = run_cli_capture(
        &["jbotci", "vlatai", "--ascii", "--format", "json", "kláma"],
        false,
    );
    assert_eq!(literal_json.status, CliStatus::Success);
    let literal_value: serde_json::Value =
        serde_json::from_str(&literal_json.stdout).expect("valid JSON");
    assert_eq!(literal_value[0]["input"], "kláma");
    assert_eq!(literal_value[0]["classification"]["phonemes"], "klama");
    assert_eq!(
        literal_value[0]["word"][0]["PlainWord"]["Gismu"]["phonemes"],
        "klama"
    );
    assert_eq!(
        literal_value[0]["word"][0]["PlainWord"]["Gismu"]["span"],
        serde_json::json!([0, "kláma".chars().count()])
    );

    let literal_text = run_cli_capture(&["jbotci", "vlatai", "--ascii", "kláma"], false);
    assert_eq!(literal_text.status, CliStatus::Success);
    assert!(literal_text.stdout.starts_with("valsi: kláma\n"));
    assert!(literal_text.stdout.contains("phonemes: klama\n"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn vlatai_lujvo_pieces_follow_ascii_and_stress_marks_in_text_and_json() {
    let ascii_text = run_cli_capture(&["jbotci", "vlatai", "--ascii", "jetcybolxada"], false);
    assert_eq!(ascii_text.status, CliStatus::Success);
    assert!(ascii_text.stdout.contains("phonemes: jetcybolxada\n"));
    assert!(ascii_text.stdout.contains("split: jetc-y-bolxada\n"));
    assert!(ascii_text.stdout.contains("  - rafsi: jetc "));
    assert!(ascii_text.stdout.contains("  - hyphen: y\n"));
    assert!(ascii_text.stdout.contains("  - rafsi: bolxada "));
    assert!(!ascii_text.stdout.contains("bolxáda"));

    let ascii_json = run_cli_capture(
        &[
            "jbotci",
            "vlatai",
            "--ascii",
            "--format",
            "json",
            "jetcybolxada",
        ],
        false,
    );
    assert_eq!(ascii_json.status, CliStatus::Success);
    let ascii_value: serde_json::Value =
        serde_json::from_str(&ascii_json.stdout).expect("valid JSON");
    assert_eq!(ascii_value[0]["classification"]["phonemes"], "jetcybolxada");
    assert_eq!(ascii_value[0]["classification"]["split"], "jetc-y-bolxada");
    let ascii_parts: Vec<&str> = ascii_value[0]["classification"]["parts"]
        .as_array()
        .expect("lujvo parts")
        .iter()
        .map(|part| part["text"].as_str().expect("part text"))
        .collect();
    assert_eq!(ascii_parts, ["jetc", "y", "bolxada"]);
    assert_eq!(
        ascii_value[0]["word"][0]["PlainWord"]["Lujvo"]["parts"],
        serde_json::json!([
            {"Rafsi": "jetc"},
            {"Hyphen": "y"},
            {"Rafsi": "bolxada"},
        ])
    );

    let caps_text = run_cli_capture(
        &["jbotci", "vlatai", "--mark-stress", "caps", "jetcybolxada"],
        false,
    );
    assert_eq!(caps_text.status, CliStatus::Success);
    assert!(caps_text.stdout.contains("phonemes: jetcybolxAda\n"));
    assert!(caps_text.stdout.contains("split: jetc-y-bolxAda\n"));
    assert!(caps_text.stdout.contains("  - rafsi: bolxAda "));

    let caps_json = run_cli_capture(
        &[
            "jbotci",
            "vlatai",
            "--mark-stress",
            "caps",
            "--format",
            "json",
            "jetcybolxada",
        ],
        false,
    );
    assert_eq!(caps_json.status, CliStatus::Success);
    let caps_value: serde_json::Value =
        serde_json::from_str(&caps_json.stdout).expect("valid JSON");
    assert_eq!(caps_value[0]["classification"]["phonemes"], "jetcybolxAda");
    assert_eq!(caps_value[0]["classification"]["split"], "jetc-y-bolxAda");
    assert_eq!(
        caps_value[0]["classification"]["parts"][2]["text"],
        "bolxAda"
    );
    assert_eq!(
        caps_value[0]["word"][0]["PlainWord"]["Lujvo"]["parts"][2],
        serde_json::json!({"Rafsi": "bolxAda"})
    );
}

#[invariant(true)]
struct BrokenPipeWriter;

impl std::io::Write for BrokenPipeWriter {
    #[requires(true)]
    #[ensures(true)]
    fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "broken diagnostic pipe",
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn gentufa_closed_diagnostic_pipe_keeps_result_and_surfaces_write_error() {
    let dir = tempfile::tempdir().expect("tempdir");

    for text in ["mi klama", "mi klama be"] {
        let normal_cli = Cli::try_parse_from([
            "jbotci",
            "gentufa",
            "--color=never",
            "--trace=4",
            "--format",
            "json",
            text,
        ])
        .expect("normal args parse");
        let mut normal_stdout = Vec::new();
        let mut normal_stderr = Vec::new();
        let _ = run_cli(normal_cli, &mut normal_stdout, &mut normal_stderr, false)
            .expect("normal run succeeds");
        assert!(!normal_stderr.is_empty(), "{text}: trace produces stderr");
        assert!(!normal_stdout.is_empty(), "{text}: parse produces JSON");

        // File destination: result is written once despite a broken diagnostic pipe.
        let file_path = dir.path().join(if text == "mi klama" {
            "ok.json"
        } else {
            "rec.json"
        });
        fs::write(&file_path, b"KEEP").expect("write KEEP");
        let file_arg = file_path.to_string_lossy().into_owned();
        let file_cli = Cli::try_parse_from([
            "jbotci",
            "gentufa",
            "--color=never",
            "--trace=4",
            "--format",
            "json",
            "-o",
            file_arg.as_str(),
            text,
        ])
        .expect("file args parse");
        let mut file_stdout = Vec::new();
        let error = run_cli(file_cli, &mut file_stdout, &mut BrokenPipeWriter, false)
            .expect_err("broken diagnostic pipe propagates");
        assert_eq!(
            error
                .downcast_ref::<std::io::Error>()
                .map(std::io::Error::kind),
            Some(std::io::ErrorKind::BrokenPipe),
            "{text}: {error}"
        );
        assert!(file_stdout.is_empty(), "{text}: stdout stays empty for -o");
        assert_eq!(
            fs::read(&file_path).expect("read output file"),
            normal_stdout,
            "{text}: file gets exact normal bytes"
        );

        // Stdout destination: result is written once despite a broken diagnostic pipe.
        let out_cli = Cli::try_parse_from([
            "jbotci",
            "gentufa",
            "--color=never",
            "--trace=4",
            "--format",
            "json",
            text,
        ])
        .expect("stdout args parse");
        let mut out_bytes = Vec::new();
        let error = run_cli(out_cli, &mut out_bytes, &mut BrokenPipeWriter, false)
            .expect_err("broken diagnostic pipe propagates");
        assert_eq!(
            error
                .downcast_ref::<std::io::Error>()
                .map(std::io::Error::kind),
            Some(std::io::ErrorKind::BrokenPipe),
            "{text}: {error}"
        );
        assert_eq!(
            out_bytes, normal_stdout,
            "{text}: stdout gets exact normal bytes"
        );

        // Directory as -o: destination error (with path) wins over diagnostic BrokenPipe.
        let dir_arg = dir.path().to_string_lossy().into_owned();
        let dir_cli = Cli::try_parse_from([
            "jbotci",
            "gentufa",
            "--color=never",
            "--trace=4",
            "--format",
            "json",
            "-o",
            dir_arg.as_str(),
            text,
        ])
        .expect("dir args parse");
        let mut dir_stdout = Vec::new();
        let error = run_cli(dir_cli, &mut dir_stdout, &mut BrokenPipeWriter, false)
            .expect_err("directory write error propagates");
        assert!(
            error.to_string().contains(&dir_arg),
            "{text}: expected path `{dir_arg}` in `{error}`"
        );
        assert!(dir_stdout.is_empty(), "{text}: no stdout fallback");
    }

    // Morphology failure produces no result: existing file stays intact despite BrokenPipe.
    let morph_path = dir.path().join("morph.json");
    fs::write(&morph_path, b"KEEP").expect("write KEEP");
    let morph_arg = morph_path.to_string_lossy().into_owned();
    let morph_cli = Cli::try_parse_from([
        "jbotci",
        "gentufa",
        "--color=never",
        "--format",
        "json",
        "-o",
        morph_arg.as_str(),
        "mi @@@",
    ])
    .expect("morph args parse");
    let mut morph_stdout = Vec::new();
    let error = run_cli(morph_cli, &mut morph_stdout, &mut BrokenPipeWriter, false)
        .expect_err("broken diagnostic pipe propagates");
    assert_eq!(
        error
            .downcast_ref::<std::io::Error>()
            .map(std::io::Error::kind),
        Some(std::io::ErrorKind::BrokenPipe),
        "{error}"
    );
    assert!(morph_stdout.is_empty());
    assert_eq!(fs::read(&morph_path).expect("read morph file"), b"KEEP");

    // vlasei and vlacku also preserve their stdout result on a closed diagnostic pipe.
    let vlasei_normal = run_cli_capture(
        &["jbotci", "vlasei", "--color=never", "--trace=4", "mi klama"],
        false,
    );
    assert!(!vlasei_normal.stderr.is_empty());
    let vlasei_cli =
        Cli::try_parse_from(["jbotci", "vlasei", "--color=never", "--trace=4", "mi klama"])
            .expect("vlasei args parse");
    let mut vlasei_stdout = Vec::new();
    let error = run_cli(vlasei_cli, &mut vlasei_stdout, &mut BrokenPipeWriter, false)
        .expect_err("vlasei broken diagnostic pipe propagates");
    assert_eq!(
        error
            .downcast_ref::<std::io::Error>()
            .map(std::io::Error::kind),
        Some(std::io::ErrorKind::BrokenPipe),
    );
    assert_eq!(vlasei_stdout, vlasei_normal.stdout.as_bytes());

    let vlacku_normal = run_cli_capture(
        &[
            "jbotci",
            "vlacku",
            "--color=never",
            "--decompose-lujvo",
            "--valsi",
            "fa'onai",
        ],
        false,
    );
    assert!(!vlacku_normal.stderr.is_empty());
    let vlacku_cli = Cli::try_parse_from([
        "jbotci",
        "vlacku",
        "--color=never",
        "--decompose-lujvo",
        "--valsi",
        "fa'onai",
    ])
    .expect("vlacku args parse");
    let mut vlacku_stdout = Vec::new();
    let error = run_cli(vlacku_cli, &mut vlacku_stdout, &mut BrokenPipeWriter, false)
        .expect_err("vlacku broken diagnostic pipe propagates");
    assert_eq!(
        error
            .downcast_ref::<std::io::Error>()
            .map(std::io::Error::kind),
        Some(std::io::ErrorKind::BrokenPipe),
    );
    assert_eq!(vlacku_stdout, vlacku_normal.stdout.as_bytes());

    // Real binary with a closed stderr pipe writes the file and exits 1 without panicking.
    #[cfg(unix)]
    {
        use std::fs::File;
        use std::os::fd::FromRawFd;

        let mut fds = [-1; 2];
        // SAFETY: pipe writes two descriptors into initialized storage.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        // SAFETY: pipe returned two owned file descriptors on success.
        let (read_end, write_end) =
            unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) };
        drop(read_end);

        let bin_path = dir.path().join("bin-closed-stderr.json");
        fs::write(&bin_path, b"KEEP").expect("write KEEP");
        let bin_arg = bin_path.to_string_lossy().into_owned();
        let status = std::process::Command::new(env!("CARGO_BIN_EXE_jbotci"))
            .args([
                "gentufa",
                "--color=never",
                "--trace=4",
                "--format",
                "json",
                "-o",
                bin_arg.as_str(),
                "mi klama",
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(write_end)
            .status()
            .expect("spawn jbotci with closed stderr");
        assert_eq!(status.code(), Some(1), "exit 1 instead of panic 101");
        let written = fs::read(&bin_path).expect("read binary output file");
        let _: serde_json::Value =
            serde_json::from_slice(&written).expect("binary wrote complete valid JSON");
    }
}
