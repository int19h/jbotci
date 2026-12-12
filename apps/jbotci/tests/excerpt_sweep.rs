//! Generated excerpt sweep.
//!
//! `JBOTCI_BASELINE` names the comparison binary.
//! That binary is the renderer this branch is based on.
//! The test does not guess a binary. An old binary can draw a different fold mark.
//! Every compared case must match its exit status and both output streams.
//! The Unix baseline runs with a raw terminal on stderr to set its width.
//! Any byte mismatch or raw C0 control leak fails the sweep.

#[allow(unused_imports)]
use bityzba::{ensures, expensive_invariant, invariant, new, requires};
use jbotci_cli::test_harness::*;
use std::collections::HashSet;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/test_process.rs"]
mod test_process;

#[invariant(!name.is_empty())]
struct SweepCase {
    name: String,
    text: String,
}

#[invariant(true)]
#[derive(PartialEq, Eq)]
struct SweepOutput {
    status: Option<i32>,
    stdout: Vec<u8>,
    stderr: String,
}

#[expensive_invariant(failed.iter().all(|tag| !tag.is_empty()))]
#[expensive_invariant(notes.iter().all(|note| !note.is_empty()))]
struct SweepTotals {
    inputs: usize,
    byte_equal: usize,
    parity_failures: usize,
    control_leaks: usize,
    failed: Vec<String>,
    notes: Vec<String>,
}

#[test]
#[requires(true)]
#[ensures(true)]
fn excerpt_sweep_matches_the_baseline() {
    let cases = sweep_cases();
    assert!(
        cases.len() >= 307,
        "sweep has {} base cases, the wide set has 307",
        cases.len()
    );
    let baseline = baseline_binary();
    // A baseline on a non-Unix host uses the default width of piped stderr.
    let widths: &[u16] = if !cfg!(unix) && baseline.is_some() {
        &[80]
    } else {
        &[80, 120, 200]
    };
    let workers = 8usize;
    let chunk = cases.len().div_ceil(workers);
    let baseline_ref = baseline.as_deref();
    let parts = thread::scope(|scope| {
        let mut joins = Vec::new();
        for piece in cases.chunks(chunk) {
            joins.push(scope.spawn(move || run_chunk(piece, baseline_ref, widths)));
        }
        joins
            .into_iter()
            .map(|join| join.join().expect("sweep worker"))
            .collect::<Vec<_>>()
    });
    let mut totals = new!(SweepTotals {
        inputs: 0,
        byte_equal: 0,
        parity_failures: 0,
        control_leaks: 0,
        failed: Vec::new(),
        notes: Vec::new(),
    })
    .into_data();
    for part in parts {
        let part = part.into_data();
        totals.inputs += part.inputs;
        totals.byte_equal += part.byte_equal;
        totals.parity_failures += part.parity_failures;
        totals.control_leaks += part.control_leaks;
        for tag in part.failed {
            remember(&mut totals.failed, &tag);
        }
        for note in part.notes {
            if totals.notes.len() < 12 {
                totals.notes.push(note);
            }
        }
    }
    let summary = format!(
        "SWEEP inputs={} byte_equal={} parity_failures={} control_leaks={} baseline={} cases={} widths={widths:?}",
        totals.inputs,
        totals.byte_equal,
        totals.parity_failures,
        totals.control_leaks,
        if baseline.is_some() { "yes" } else { "no" },
        cases.len(),
    );
    eprintln!("{summary}");
    if let Some(path) = std::env::var_os("EXCERPT_SWEEP_LOG") {
        let mut body = summary.clone();
        body.push('\n');
        body.push_str("failures: ");
        body.push_str(&totals.failed.join(", "));
        body.push('\n');
        for note in &totals.notes {
            body.push_str(note);
            body.push('\n');
        }
        std::fs::write(path, body).expect("sweep log");
    }
    assert!(
        totals.parity_failures == 0 && totals.control_leaks == 0,
        "{summary}\nfailures: {}\n{}",
        totals.failed.join(", "),
        totals.notes.join("\n")
    );
}

#[requires(true)]
#[ensures(true)]
fn run_chunk(cases: &[SweepCase], baseline: Option<&Path>, widths: &[u16]) -> SweepTotals {
    let mut totals = new!(SweepTotals {
        inputs: 0,
        byte_equal: 0,
        parity_failures: 0,
        control_leaks: 0,
        failed: Vec::new(),
        notes: Vec::new(),
    })
    .into_data();
    for case in cases {
        let mut equal_runs = 0usize;
        for &width in widths {
            for detailed in [false, true] {
                for ascii in [false, true] {
                    for color in [false, true] {
                        totals.inputs += 1;
                        let mode = mode_name(ascii, color);
                        let detail = if detailed { "detailed" } else { "summary" };
                        let tag = format!("{} {width} columns {mode} {detail}", case.name);
                        let head = render_head(&case.text, width, ascii, color, detailed);
                        if control_leak(&head.stderr, color) {
                            totals.control_leaks += 1;
                            remember(&mut totals.failed, &tag);
                            note(
                                &mut totals.notes,
                                format!("{tag}: raw terminal control in head stderr"),
                            );
                        }
                        let Some(binary) = baseline else {
                            continue;
                        };
                        let main =
                            render_baseline(binary, &case.text, width, ascii, color, detailed);
                        if head == main {
                            equal_runs += 1;
                            continue;
                        }
                        totals.parity_failures += 1;
                        remember(&mut totals.failed, &tag);
                        note(
                            &mut totals.notes,
                            format!(
                                "{tag}: exit {:?} vs {:?}, stdout equal {}\nHEAD stderr:\n{}\nBASE stderr:\n{}",
                                head.status,
                                main.status,
                                head.stdout == main.stdout,
                                clip(&head.stderr),
                                clip(&main.stderr),
                            ),
                        );
                    }
                }
            }
        }
        if baseline.is_some() && equal_runs == widths.len() * 8 {
            totals.byte_equal += 1;
        }
    }
    SweepTotals::from_data(totals)
}

#[requires(true)]
#[ensures(true)]
fn note(notes: &mut Vec<String>, text: String) {
    if notes.len() < 8 {
        notes.push(text);
    }
}

#[requires(true)]
#[ensures(true)]
fn remember(failed: &mut Vec<String>, tag: &str) {
    if !failed.iter().any(|item| item == tag) {
        failed.push(tag.to_owned());
    }
}

#[requires(!name.is_empty())]
#[ensures(!ret.name.is_empty())]
fn sweep_case(name: String, text: String) -> SweepCase {
    new!(SweepCase { name, text })
}

#[requires(true)]
#[ensures(ret.len() >= 307)]
fn sweep_cases() -> Vec<SweepCase> {
    let mut cases = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |family: &str, name: &str, text: String| {
        if seen.insert(text.clone()) {
            cases.push(sweep_case(format!("{family}/{name}"), text));
        }
    };

    for lines in 1..=5 {
        for indent in [0usize, 15, 27] {
            let pad = " ".repeat(indent);
            let text = if lines == 1 {
                format!("{pad}mi nelci lo ku ku")
            } else {
                let mut parts = vec![format!("{pad}mi nelci lo")];
                for _ in 0..lines - 2 {
                    parts.push(format!("{pad}barda"));
                }
                parts.push(format!("{pad}ku ku"));
                parts.join("\n")
            };
            add("lines", &format!("lines_{lines}_ind{indent}"), text);
        }
    }

    let middles = [
        ("blank", ""),
        ("spaces", "   "),
        ("comment", "//x"),
        ("doc", "/// note"),
        ("paren", "("),
        ("close_paren", ")"),
        ("brace", "{"),
        ("close_brace", "}"),
        ("bracket", "["),
        ("close_bracket", "]"),
    ];
    for (name, middle) in middles {
        add(
            "middle",
            &format!("zoi_mid_{name}"),
            format!("mi cusku zoi gy. abc\n{middle}\nghi"),
        );
        add(
            "middle",
            &format!("zoi_mid_{name}_long"),
            format!("mi cusku zoi gy. {}\n{middle}\nghi", "a".repeat(90)),
        );
    }

    for gap in 1..=3 {
        add(
            "gaps",
            &format!("gap_{gap}"),
            format!("mi nelci lo\n{}\nku ku", "\n".repeat(gap - 1)),
        );
        add(
            "gaps",
            &format!("gap_{gap}_ind15"),
            format!(
                "mi nelci lo\n{}\n{}ku ku",
                "\n".repeat(gap - 1),
                " ".repeat(15)
            ),
        );
    }

    add("point", "eof_point", "mi nelci lo".to_owned());
    add("point", "eof_after_newline", "mi nelci lo\n".to_owned());
    add(
        "point",
        "line_end_2line",
        "mi nelci lo barda\nku ku".to_owned(),
    );
    add(
        "point",
        "line_end_3line",
        "mi nelci lo barda\nzarci\nku ku".to_owned(),
    );
    add(
        "point",
        "zoi_line_end",
        "mi cusku zoi gy. abc\ndef".to_owned(),
    );
    add("point", "mid_line", "mi tavla kkk do".to_owned());
    add("point", "simple_ku_ku", "mi nelci lo ku ku".to_owned());
    add("point", "warning_fihoi", "mi klama fi'oi broda".to_owned());
    add("point", "lu_2line", "mi cusku lu\ndo citka".to_owned());
    add(
        "point",
        "lu_2line_trailing_nl",
        "mi cusku lu\ndo citka\n".to_owned(),
    );

    for count in [20usize, 25, 30, 40, 60, 100, 150, 200] {
        add(
            "longline",
            &format!("barda_{count}"),
            format!("mi nelci lo {}ku ku", "barda ".repeat(count)),
        );
    }
    for count in [120usize, 200, 400] {
        add("longline", &format!("keys_{count}"), "k".repeat(count));
    }
    for (index, suffix) in [
        "lo",
        "mi cusku lu",
        "mi cusku zoi gy. def",
        "mi cusku zoi gy. 漢字",
        "mi sei broda",
        "mi to broda",
    ]
    .into_iter()
    .enumerate()
    {
        add(
            "longline",
            &format!("left_cut_{index}"),
            format!("{}{suffix}", "mi klama lo zarci .i ".repeat(5)),
        );
    }
    add(
        "longline",
        "no_left_cut_barda30",
        format!("lo {}ku ku", "barda ".repeat(30)),
    );
    add(
        "longline",
        "two_labels_long",
        format!("lo {}ku ku", "barda ".repeat(15)),
    );

    for count in [10usize, 30, 40, 60, 80, 120, 200] {
        add(
            "han",
            &format!("han_zoi_{count}"),
            format!("mi nelci lo zoi gy. {} .gy ku ku", "漢".repeat(count)),
        );
    }
    for count in [30usize, 60, 120] {
        add(
            "han",
            &format!("han_nelci_{count}"),
            format!("mi nelci lo {} ku ku", "漢".repeat(count)),
        );
    }
    add(
        "han",
        "han_ascii_mix",
        format!("mi nelci lo zoi gy. {} .gy ku ku", "漢a".repeat(60)),
    );

    add(
        "combining",
        "comb_short",
        "mi cusku zoi gy. a\u{0301}\u{0308} \u{1f469}\u{200d}\u{1f52c} .gy ku".to_owned(),
    );
    add(
        "combining",
        "comb_mid",
        format!("mi cusku zoi gy. {} .gy ku", "a\u{0301}".repeat(40)),
    );
    add(
        "combining",
        "comb_long",
        format!("mi cusku zoi gy. {} .gy ku", "a\u{0301}".repeat(120)),
    );
    add(
        "combining",
        "zwj_long",
        format!(
            "mi cusku zoi gy. {} .gy ku",
            "\u{1f469}\u{200d}\u{1f52c}".repeat(40)
        ),
    );
    add(
        "combining",
        "comb_nelci",
        "mi nelci lo a\u{0301}\u{0308} ku ku".to_owned(),
    );

    add("tabs", "tabs_short", "mi\tnelci\tlo ku ku".to_owned());
    add(
        "tabs",
        "seven_tabs",
        format!("{}mi nelci lo\nku ku", "\t".repeat(7)),
    );
    add(
        "tabs",
        "tab_long",
        format!("mi nelci lo\t{}ku ku", "barda ".repeat(30)),
    );
    add("tabs", "tab_before_point", "mi nelci\tlo".to_owned());
    add(
        "tabs",
        "tab_middle_line",
        "mi nelci lo\n\t\nku ku".to_owned(),
    );

    for code in (0x00..0x09).chain(0x0B..0x20) {
        add(
            "c0",
            &format!("c0_{code:02x}"),
            format!("mi nelci lo {} ku", char::from(code as u8)),
        );
    }
    add("c0", "del_7f", "mi nelci lo \u{7f} ku".to_owned());
    add(
        "c0",
        "c0_cluster",
        "mi nelci lo \u{7}\u{1b}\u{7f} ku".to_owned(),
    );
    add(
        "c0",
        "c0_in_cut_run",
        format!(
            "mi cusku zoi gy. {}\nab\u{1}\u{7}\u{1b}\u{7f}cd",
            "a".repeat(90)
        ),
    );

    for code in [0x80u32, 0x85, 0x9B, 0x9F] {
        let ch = char::from_u32(code).expect("c1");
        add(
            "c1",
            &format!("c1_zoi_{code:02x}"),
            format!("mi cusku zoi gy. {ch} .gy ku"),
        );
    }
    for code in [0x80u32, 0x85, 0x9F] {
        let ch = char::from_u32(code).expect("c1");
        add(
            "c1",
            &format!("c1_nelci_{code:02x}"),
            format!("mi nelci lo {ch} ku"),
        );
    }
    add(
        "c1",
        "c1_cluster_zoi",
        "mi cusku zoi gy. \u{85}\u{9f} .gy ku".to_owned(),
    );
    add(
        "c1",
        "c1_in_cut_run",
        format!("mi cusku zoi gy. {}\ndef\u{85}\u{9f}", "a".repeat(90)),
    );
    add(
        "c1",
        "c1_long_line",
        format!("mi nelci lo \u{85}{}ku ku", "barda ".repeat(30)),
    );

    for code in [
        0x202Au32, 0x202B, 0x202C, 0x202D, 0x202E, 0x2066, 0x2067, 0x2068, 0x2069,
    ] {
        let ch = char::from_u32(code).expect("bidi");
        add(
            "bidi",
            &format!("bidi_{code:04x}"),
            format!("mi cusku zoi gy. a{ch} .gy ku"),
        );
    }
    add(
        "bidi",
        "bidi_long",
        format!(
            "mi cusku zoi gy. a{}\u{202e}\u{202e}\u{202e}a .gy ku",
            "a".repeat(90)
        ),
    );

    add("crlf", "crlf_2line", "mi nelci lo\r\nku ku\r\n".to_owned());
    add("crlf", "crlf_bridge", "mi nelci lo\r\n\r\nku ku".to_owned());
    add("crlf", "lone_cr", "lo\rku ku".to_owned());
    add("crlf", "cr_at_eof", "mi nelci lo\r".to_owned());
    add(
        "crlf",
        "crlf_long",
        format!("mi cusku zoi gy. {}\r\ndef\r\n", "a".repeat(90)),
    );
    add(
        "crlf",
        "mixed_endings",
        "mi nelci lo\r\nbarda\nku ku\r\n".to_owned(),
    );
    add("crlf", "cr_then_crlf", "mi nelci lo\r\r\nku ku".to_owned());
    add(
        "crlf",
        "cr_only_separators",
        "mi nelci lo\rku ku\rdo".to_owned(),
    );

    for indent in [1usize, 8, 15, 27, 28, 30, 40] {
        let pad = " ".repeat(indent);
        add(
            "indent",
            &format!("ind{indent}_nelci"),
            format!("{pad}mi nelci lo\n{pad}ku ku"),
        );
        add(
            "indent",
            &format!("ind{indent}_zoi_long"),
            format!("{pad}mi cusku zoi gy. {}\n{pad}def", "a".repeat(90)),
        );
    }
    add(
        "indent",
        "ind27_first_line_only",
        format!("{}mi nelci lo\nku ku", " ".repeat(27)),
    );
    add(
        "c0",
        "control_short_committed",
        "mi nelci lo \u{7}ku".to_owned(),
    );

    for count in [100usize, 101, 105, 120] {
        add(
            "gutter3",
            &format!("g3_{count}"),
            format!("mi nelci lo\n{}ku ku", "barda\n".repeat(count - 2)),
        );
    }
    add(
        "gutter3",
        "g3_far_end",
        format!(
            "mi cusku zoi gy. {}\n{}\ndef",
            "a".repeat(90),
            "\n".repeat(99)
        ),
    );
    add(
        "gutter3",
        "g3_long_last",
        format!(
            "mi cusku zoi gy. abc\n{}{}def",
            "mi klama\n".repeat(99),
            "barda ".repeat(25)
        ),
    );
    add(
        "gutter3",
        "g3_long_first",
        format!(
            "mi cusku zoi gy. {}\n{}def",
            "a".repeat(90),
            "mi klama\n".repeat(99)
        ),
    );
    add(
        "gutter3",
        "g3_indent20",
        format!(
            "{}mi nelci lo\n{}{}ku ku",
            " ".repeat(20),
            format!("{}barda\n", " ".repeat(20)).repeat(103),
            " ".repeat(20)
        ),
    );

    add(
        "mixed",
        "seam_raw_then_prepared",
        format!(
            "mi cusku zoi gy. abc\n{}{}def",
            "mi klama\n".repeat(10),
            "barda ".repeat(25)
        ),
    );
    add(
        "mixed",
        "seam_prepared_then_raw",
        format!(
            "mi cusku zoi gy. {}\n{}def",
            "a".repeat(90),
            "mi klama\n".repeat(10)
        ),
    );
    add(
        "mixed",
        "seam_3digit_raw_prepared",
        format!(
            "mi nelci lo\n{}{}ku ku",
            "barda\n".repeat(102),
            "barda ".repeat(25)
        ),
    );
    add(
        "mixed",
        "seam_3digit_prepared_raw",
        format!(
            "{}mi nelci lo\n{}ku ku",
            " ".repeat(30),
            "barda\n".repeat(102)
        ),
    );
    add(
        "mixed",
        "seam_ind15",
        format!(
            "{}mi nelci lo\n{}{}{}ku ku",
            " ".repeat(15),
            format!("{}barda\n", " ".repeat(15)).repeat(10),
            " ".repeat(15),
            "barda ".repeat(25)
        ),
    );
    add(
        "mixed",
        "seam_blank_98",
        format!(
            "mi cusku zoi gy. {}\n{}\ndef",
            "a".repeat(90),
            "\n".repeat(98)
        ),
    );

    add("dots", "dots_end_57", format!("kkk {}...", "a".repeat(50)));
    add(
        "dots",
        "ellipsis_end",
        format!("kkk zoi gy. {}\u{2026}", "a".repeat(40)),
    );
    add("dots", "dots_end_short", "mi tavla kkk do ...".to_owned());
    add("dots", "dots_mid", "mi tavla ... do kkk".to_owned());
    add(
        "dots",
        "dots_inside_zoi",
        "mi cusku zoi gy. a...b .gy ku".to_owned(),
    );
    add(
        "dots",
        "ellipsis_inside_zoi",
        "mi cusku zoi gy. \u{2026} \u{2026} .gy ku".to_owned(),
    );
    add("dots", "dots_lo", "lo ... ku ku".to_owned());
    add("dots", "dots_nelci", "mi nelci lo ... ku ku".to_owned());
    add("dots", "dots_edge_71", format!("{}...", "k".repeat(68)));
    add("dots", "ellipsis_x30", "\u{2026}".repeat(30));
    add("dots", "dots_x20", "...".repeat(20));
    add(
        "dots",
        "dots_mixed",
        "mi tavla a\u{2026}b...c\u{2025}d kkk".to_owned(),
    );

    for count in 8..16 {
        add(
            "border",
            &format!("border_barda_{count}"),
            format!("mi nelci lo {}ku ku", "barda ".repeat(count)),
        );
    }
    for width in [68usize, 70, 72, 74, 76, 78, 80, 84, 88, 96] {
        add("border", &format!("border_k_{width}"), "k".repeat(width));
    }
    for count in 9..13 {
        add(
            "border",
            &format!("border_2line_{count}"),
            format!("mi nelci lo\n{}ku ku", "barda ".repeat(count)),
        );
    }

    add(
        "multiline",
        "zoi_4line",
        "mi cusku zoi gy. a\nb\nc\nd".to_owned(),
    );
    add(
        "multiline",
        "zoi_7line",
        format!("mi cusku zoi gy. a\n{}c", "b\n".repeat(5)),
    );
    add(
        "multiline",
        "zoi_8line_fold",
        format!("mi cusku zoi gy. a\n{}c", "b\n".repeat(6)),
    );
    add(
        "multiline",
        "zoi_10line_fold",
        format!("mi cusku zoi gy. a\n{}c", "b\n".repeat(8)),
    );
    add(
        "multiline",
        "lu_9line",
        format!("mi cusku lu\n{}", "mi klama\n".repeat(8)),
    );
    add(
        "multiline",
        "long_first_short_rest",
        format!("mi cusku zoi gy. {}\nmi klama\ndef", "a".repeat(90)),
    );
    add(
        "multiline",
        "short_first_long_second",
        format!("mi cusku zoi gy. abc\n{}\ndef", "barda ".repeat(30)),
    );
    add(
        "multiline",
        "all_three_long",
        format!(
            "mi cusku zoi gy. {}\n{}\n{}",
            "a".repeat(90),
            "b".repeat(90),
            "c".repeat(90)
        ),
    );
    add(
        "multiline",
        "trailing_newline_end",
        format!("mi cusku zoi gy. {}\ndef\n", "a".repeat(90)),
    );
    add(
        "multiline",
        "nelci_5line_long_mid",
        format!("mi nelci lo\n{}\nbarda\nbarda\nku ku", "barda ".repeat(30)),
    );
    add(
        "multiline",
        "zoi_long_line2_caret",
        format!(
            "mi nelci lo zoi gy. \u{7}\u{1b} .gy\n{}ku ku",
            "barda ".repeat(25)
        ),
    );
    add(
        "multiline",
        "controls_uncut_line2",
        format!(
            "mi cusku zoi gy. {}\nab\u{1}\u{7}\u{1b}\u{7f}\u{85}\u{9b}\u{9f}cd",
            "a".repeat(90)
        ),
    );

    for count in 0..7 {
        add(
            "eof",
            &format!("zoi_gy_nl{count}"),
            format!("zoi gy{}", "\n".repeat(count)),
        );
        add(
            "eof",
            &format!("zoi_gy_nl{count}_x"),
            format!("zoi gy{}x", "\n".repeat(count)),
        );
        add(
            "eof",
            &format!("zoi_gy_x_nl{count}"),
            format!("zoi gy\nx{}", "\n".repeat(count)),
        );
        add(
            "eof",
            &format!("cusku_abc_nl{count}"),
            format!("mi cusku zoi gy. abc{}", "\n".repeat(count)),
        );
        add(
            "eof",
            &format!("cusku_abc_nl{count}_def"),
            format!("mi cusku zoi gy. abc{}def", "\n".repeat(count)),
        );
        add(
            "eof",
            &format!("nelci_lo_nl{count}"),
            format!("mi nelci lo{}", "\n".repeat(count)),
        );
        add(
            "eof",
            &format!("nelci_lo_nl{count}_kuku"),
            format!("mi nelci lo{}ku ku", "\n".repeat(count)),
        );
    }
    for (base_name, base) in [("nelci", "mi nelci lo"), ("cusku", "mi cusku zoi gy. abc")] {
        for (name, middle) in [
            ("blank", ""),
            ("comment", "//x"),
            ("paren", "("),
            ("brace", "{"),
            ("spaces", "   "),
        ] {
            for count in 0..3 {
                add(
                    "eof",
                    &format!("{base_name}_mid_{name}_nl{count}"),
                    format!("{base}\n{middle}{}", "\n".repeat(count)),
                );
            }
        }
    }
    for gap in 1..=3 {
        add(
            "eof",
            &format!("nelci_gap_eof_{gap}"),
            format!("mi nelci lo\n{}", "\n".repeat(gap)),
        );
        add(
            "eof",
            &format!("cusku_gap_eof_{gap}"),
            format!("mi cusku zoi gy. abc\n{}", "\n".repeat(gap)),
        );
    }

    for count in 0..5 {
        add(
            "eof_other",
            &format!("lu_nl{count}"),
            format!("mi cusku lu{}", "\n".repeat(count)),
        );
        add(
            "eof_other",
            &format!("sei_nl{count}"),
            format!("mi sei broda{}", "\n".repeat(count)),
        );
        add(
            "eof_other",
            &format!("to_nl{count}"),
            format!("mi to broda{}", "\n".repeat(count)),
        );
    }
    for count in 0..3 {
        add(
            "eof_other",
            &format!("warning_nl{count}"),
            format!("mi klama fi'oi broda{}", "\n".repeat(count)),
        );
    }

    cases
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn mode_name(ascii: bool, color: bool) -> &'static str {
    match (ascii, color) {
        (false, false) => "unicode-plain",
        (false, true) => "unicode-color",
        (true, false) => "ascii-plain",
        (true, true) => "ascii-color",
    }
}

#[requires(true)]
#[ensures(true)]
fn baseline_binary() -> Option<PathBuf> {
    let required = std::env::var_os("JBOTCI_REQUIRE_BASELINE").is_some();
    let Some(raw) = std::env::var_os("JBOTCI_BASELINE") else {
        if required {
            panic!("JBOTCI_REQUIRE_BASELINE is set and JBOTCI_BASELINE is unset");
        }
        return None;
    };
    let path = PathBuf::from(raw);
    if path.is_file() {
        return Some(path);
    }
    if required {
        panic!("JBOTCI_BASELINE is not a file: {}", path.display());
    }
    None
}

#[requires(width > 0)]
#[ensures(true)]
fn render_head(text: &str, width: u16, ascii: bool, color: bool, detailed: bool) -> SweepOutput {
    let color_arg = if color {
        "--color=always"
    } else {
        "--color=never"
    };
    let mut args = vec!["jbotci", color_arg, "gentufa"];
    if ascii {
        args.push("--ascii");
    }
    if detailed {
        args.push("--detailed-errors");
    }
    let cli = Cli::try_parse_from(args).expect("sweep args parse");
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let status = run_cli_with_stdin_and_width(
        cli,
        &mut stdout,
        &mut stderr,
        CliColorPolicy::never(),
        usize::from(width),
        text,
    )
    .expect("head render");
    SweepOutput {
        status: Some(match status {
            CliStatus::Success => 0,
            CliStatus::Failure => 1,
            other => panic!("unexpected gentufa status {other:?}"),
        }),
        stdout,
        stderr: String::from_utf8(stderr).expect("head stderr is UTF-8"),
    }
}

#[requires(binary.is_file() && width > 0)]
#[ensures(true)]
fn render_baseline(
    binary: &Path,
    text: &str,
    width: u16,
    ascii: bool,
    color: bool,
    detailed: bool,
) -> SweepOutput {
    let mut command = Command::new(binary);
    command.arg(if color {
        "--color=always"
    } else {
        "--color=never"
    });
    command.arg("gentufa");
    if ascii {
        command.arg("--ascii");
    }
    if detailed {
        command.arg("--detailed-errors");
    }
    let mut input = tempfile::tempfile().expect("create baseline input");
    input
        .write_all(text.as_bytes())
        .expect("write baseline input");
    input.rewind().expect("rewind baseline input");
    let mut stdout = tempfile::tempfile().expect("create baseline stdout");
    command.stdin(input);
    command.stdout(stdout.try_clone().expect("open baseline stdout"));
    #[cfg(unix)]
    let master = {
        let (master, slave) = baseline_terminal(width);
        command.stderr(slave);
        master
    };
    #[cfg(not(unix))]
    let mut stderr_file = {
        assert_eq!(width, 80);
        let stderr = tempfile::tempfile().expect("create baseline stderr");
        command.stderr(stderr.try_clone().expect("open baseline stderr"));
        stderr
    };
    command.env_remove("FORCE_COLOR");
    command.env_remove("NO_COLOR");
    command.env_remove("CLICOLOR");
    command.env_remove("CLICOLOR_FORCE");
    let mut child = test_process::TestProcess::new(command.spawn().expect("baseline render"));
    drop(command);
    let deadline = Instant::now() + Duration::from_secs(60);
    #[cfg(unix)]
    let stderr = read_baseline_terminal(master, deadline);
    let status = child
        .wait_until(deadline)
        .expect("baseline wait")
        .expect("baseline exits before its deadline");
    stdout.rewind().expect("rewind baseline stdout");
    let mut stdout_bytes = Vec::new();
    stdout
        .read_to_end(&mut stdout_bytes)
        .expect("read baseline stdout");
    #[cfg(not(unix))]
    let stderr = {
        stderr_file.rewind().expect("rewind baseline stderr");
        let mut bytes = Vec::new();
        stderr_file
            .read_to_end(&mut bytes)
            .expect("read baseline stderr");
        bytes
    };
    SweepOutput {
        status: status.code(),
        stdout: stdout_bytes,
        stderr: String::from_utf8(stderr).expect("baseline stderr is UTF-8"),
    }
}

#[cfg(unix)]
#[requires(width > 0)]
#[ensures(true)]
fn baseline_terminal(width: u16) -> (std::fs::File, std::fs::File) {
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
    // SAFETY: openpty writes the two descriptors to initialized storage.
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
        "open baseline terminal: {}",
        std::io::Error::last_os_error()
    );
    // SAFETY: A successful openpty returned two owned descriptors.
    let (master, slave) = unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) };
    for fd in [master.as_raw_fd(), slave.as_raw_fd()] {
        // SAFETY: Both descriptors belong to this call.
        assert_eq!(
            unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) },
            0
        );
    }
    let slave_fd = slave.as_raw_fd();
    let mut attributes = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: The terminal is open and tcgetattr initializes attributes on success.
    assert_eq!(
        unsafe { libc::tcgetattr(slave_fd, attributes.as_mut_ptr()) },
        0
    );
    // SAFETY: tcgetattr succeeded and initialized the attributes.
    let mut attributes = unsafe { attributes.assume_init() };
    // Keep stderr bytes intact, including line breaks.
    attributes.c_oflag &= !libc::OPOST;
    // SAFETY: attributes comes from this terminal and remains valid for the call.
    assert_eq!(
        unsafe { libc::tcsetattr(slave_fd, libc::TCSANOW, &attributes) },
        0
    );
    assert_eq!(
        terminal_size::terminal_size_of(&slave).map(|(columns, _)| columns.0),
        Some(width),
    );
    let master_fd = master.as_raw_fd();
    // SAFETY: The file owns this open descriptor through both calls.
    let flags = unsafe { libc::fcntl(master_fd, libc::F_GETFL) };
    assert!(flags >= 0, "read baseline terminal flags");
    assert_eq!(
        unsafe { libc::fcntl(master_fd, libc::F_SETFL, flags | libc::O_NONBLOCK) },
        0,
        "set baseline terminal to nonblocking"
    );
    (master, slave)
}

/// Drain the nonblocking terminal within the child deadline.
#[cfg(unix)]
#[requires(true)]
#[ensures(true)]
fn read_baseline_terminal(mut master: std::fs::File, deadline: Instant) -> Vec<u8> {
    use std::io::{Error, ErrorKind};
    use std::os::fd::AsRawFd;

    let mut stderr = Vec::new();
    let mut buffer = [0; 8192];
    let mut descriptor = libc::pollfd {
        fd: master.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        let remaining = jbotci_interrupt::remaining_before(Instant::now(), deadline)
            .expect("baseline terminal closes before its deadline");
        let millis = i32::try_from(remaining.as_millis().saturating_add(1)).unwrap_or(i32::MAX);
        // SAFETY: The descriptor refers to the open master and poll updates one entry.
        let ready = unsafe { libc::poll(&mut descriptor, 1, millis) };
        let read = match ready {
            0 => continue,
            ready if ready < 0 => Err(Error::last_os_error()),
            _ => master.read(&mut buffer),
        };
        match read {
            Ok(0) => return stderr,
            Ok(count) => stderr.extend_from_slice(&buffer[..count]),
            Err(error)
                if matches!(error.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => {}
            // Linux reports EIO when the slave closes.
            Err(error) if ready > 0 && error.raw_os_error() == Some(libc::EIO) => return stderr,
            Err(error) => panic!("read baseline terminal: {error}"),
        }
    }
}

#[requires(true)]
#[ensures(ret == (character != '\n' && character != '\r' && character != '\t' && (character as u32) <= 0x1F))]
fn is_terminal_control(character: char) -> bool {
    character != '\n' && character != '\r' && character != '\t' && (character as u32) <= 0x1F
}

#[requires(true)]
#[ensures(true)]
fn control_leak(raw: &str, allow_ansi: bool) -> bool {
    let mut chars = raw.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '\u{1b}' && allow_ansi && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if next == 'm' || (!next.is_ascii_digit() && next != ';') {
                    break;
                }
            }
            continue;
        }
        if is_terminal_control(character) {
            return true;
        }
    }
    false
}

#[requires(true)]
#[ensures(ret.len() <= 604)]
fn clip(text: &str) -> String {
    let mut end = text.len().min(600);
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut short = text[..end].to_owned();
    if end < text.len() {
        short.push_str(" ...");
    }
    short
}
