//! Vlatai presentation: validity, class, phonemes and formation facts of one
//! word, or the lexical words in a multi-word input.

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use jbotci_morphology::{
    GlideMark, PhonemeRenderOptions, StressMark, ValsiAnalysisStatus, ValsiClassification,
    ValsiLujvoPartKind, ValsiLujvoRafsiKind, WordKind,
};
use jbotci_output::{
    BracketRenderOptions, GlyphStyle, LojbanOrthography, pretty_valsi_brackets_with_limit,
};
use jbotci_web_core::VlataiReport;

use super::RenderedResult;
use super::diagnostics::{render_diagnostics_in_scope, summary_in_scope};
use super::markdown::{
    code_block_in_scope, escape_in_scope, inline_code_in_scope, join_lines_in_scope,
    subtext_in_scope,
};
use crate::discord::request::{DiscordTool, VlataiOptions, VlataiRequest};

#[requires(true)]
#[ensures(ret.mark_stress == if options.mark_stress { StressMark::Acute } else { StressMark::None })]
pub(crate) fn phoneme_options(options: VlataiOptions) -> PhonemeRenderOptions {
    PhonemeRenderOptions {
        mark_stress: if options.mark_stress {
            StressMark::Acute
        } else {
            StressMark::None
        },
        mark_glides: if options.mark_glides {
            GlideMark::Breve
        } else {
            GlideMark::None
        },
    }
}

#[requires(true)]
#[ensures(text_scope.is_exceeded() || (ret.tool() == DiscordTool::Vlatai))]
pub(crate) fn render_in_scope(
    report: &VlataiReport,
    request: &VlataiRequest,
    text_scope: &jbotci_output::budget::TextScope,
) -> RenderedResult {
    let options = request.options;
    let phonemes = phoneme_options(options);
    let input = report.analysis.input.as_str();
    let status_word = match report.analysis.result.status {
        ValsiAnalysisStatus::Valid => "valid",
        ValsiAnalysisStatus::Invalid => "invalid",
        ValsiAnalysisStatus::NotSingleWord => "not a single word",
        ValsiAnalysisStatus::Interrupted => "interrupted",
    };
    let mut status =
        text_scope.buffer_with(&text_scope.format(format_args!("vlatai · {status_word}")));
    if let Some(counts) = summary_in_scope(&report.diagnostics, text_scope) {
        status.push_str(&text_scope.format(format_args!(" · {counts}")));
    }
    let mut rendered = RenderedResult::new_in_scope(DiscordTool::Vlatai, status, text_scope);
    let mut lines = Vec::new();
    match report.analysis.result.status {
        ValsiAnalysisStatus::Valid => {
            let classification = report
                .analysis
                .result
                .classification
                .as_ref()
                .expect("valid vlatai result carries a classification");
            lines.push(text_scope.format(format_args!(
                "**{}** — valid",
                escape_in_scope(input, text_scope)
            )));
            lines.extend(classification_lines_in_scope(
                classification,
                &report.possible_rafsi,
                phonemes,
                options.show_details,
                text_scope,
            ));
        }
        ValsiAnalysisStatus::Invalid => {
            lines.push(text_scope.format(format_args!(
                "**{}** — not a valid Lojban word",
                escape_in_scope(input, text_scope)
            )));
        }
        ValsiAnalysisStatus::Interrupted => {
            // The operation returns before presentation. This arm exists so a
            // cancelled word is never described as invalid.
            lines.push(text_scope.format(format_args!(
                "**{}** — interrupted",
                escape_in_scope(input, text_scope)
            )));
        }
        ValsiAnalysisStatus::NotSingleWord => {
            let words = &report.analysis.result.words;
            lines.push(text_scope.format(format_args!(
                "**{}** — {} words, not one",
                escape_in_scope(input, text_scope),
                words.len(),
            )));
            if !words.is_empty() {
                let brackets = pretty_valsi_brackets_with_limit(
                    words,
                    BracketRenderOptions {
                        color: false,
                        phonemes,
                        orthography: LojbanOrthography::Latin,
                        glyphs: GlyphStyle::Unicode,
                        decompose_lujvo: options.show_details,
                        insert_hair_space: false,
                        show_elided: false,
                    },
                    text_scope.limit(),
                    &jbotci_interrupt::CancellationToken::never(),
                );
                let brackets = super::render_output_in_scope(brackets, text_scope);
                lines.push(code_block_in_scope(&brackets, text_scope));
                lines.push(subtext_in_scope(
                    "Use vlasei for the full segmentation.",
                    text_scope,
                ));
            }
        }
    }
    rendered.body.push(join_lines_in_scope(lines, text_scope));
    rendered.set_diagnostics(render_diagnostics_in_scope(
        &report.source,
        &report.diagnostics,
        text_scope,
    ));
    rendered
}

#[requires(true)]
#[ensures(text_scope.is_exceeded() || (!ret.is_empty()))]
fn classification_lines_in_scope(
    classification: &ValsiClassification,
    possible_rafsi: &[String],
    phonemes: PhonemeRenderOptions,
    show_details: bool,
    text_scope: &jbotci_output::budget::TextScope,
) -> Vec<String> {
    let mut head = text_scope
        .buffer_with(&text_scope.format(format_args!("{}", classification.category().label())));
    if let Some(selmaho) = classification.selmaho() {
        head.push_str(&text_scope.format(format_args!(
            " · selma'o {}",
            escape_in_scope(selmaho, text_scope)
        )));
    }
    let mut rendered_phonemes = text_scope.buffer();
    if classification
        .write_phonemes(phonemes, &mut rendered_phonemes)
        .is_err()
    {
        // The phonemes are already valid. A failed write exhausts the text budget.
        return Vec::new();
    }
    let rendered_phonemes = rendered_phonemes.into_piece();
    head.push_str(&text_scope.format(format_args!(
        " · phonemes {}",
        inline_code_in_scope(&rendered_phonemes, text_scope)
    )));
    let mut lines = vec![head.into_piece()];
    if show_details && let Some(word) = classification.plain_word() {
        if word.category == WordKind::Gismu && !possible_rafsi.is_empty() {
            lines.push(subtext_in_scope(
                &text_scope.format(format_args!(
                    "possible short rafsi (by form only, not dictionary assignment): {}",
                    text_scope.join(possible_rafsi, " ")
                )),
                text_scope,
            ));
        }
        if word.category == WordKind::Lujvo {
            if let Some(split) = &word.split {
                lines.push(subtext_in_scope(
                    &text_scope.format(format_args!("split: {split}")),
                    text_scope,
                ));
            }
            if !word.parts.is_empty() {
                let parts = word
                    .parts
                    .iter()
                    .map(|part| match part.kind {
                        ValsiLujvoPartKind::Hyphen => {
                            text_scope.format(format_args!("-{}-", part.text))
                        }
                        ValsiLujvoPartKind::Rafsi => text_scope.format(format_args!(
                            "{} ({})",
                            part.text,
                            part.rafsi_kind.map(rafsi_kind_label).unwrap_or("rafsi")
                        )),
                    })
                    .collect::<Vec<_>>();
                lines.push(subtext_in_scope(
                    &text_scope.format(format_args!("parts: {}", text_scope.join(&parts, " + "))),
                    text_scope,
                ));
            }
        }
        if word.category == WordKind::Fuhivla
            && let Some(form) = &word.stage
        {
            for split in &form.splits {
                let mut detail = text_scope.buffer_with("stage-3 form: ");
                if split.write_rendered(phonemes, &mut detail).is_err() {
                    return Vec::new();
                }
                lines.push(subtext_in_scope(&detail.into_piece(), text_scope));
            }
        }
    }
    lines
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn rafsi_kind_label(kind: ValsiLujvoRafsiKind) -> &'static str {
    match kind {
        ValsiLujvoRafsiKind::Cvc => "CVC rafsi",
        ValsiLujvoRafsiKind::Ccv => "CCV rafsi",
        ValsiLujvoRafsiKind::Cvv => "CVV rafsi",
        ValsiLujvoRafsiKind::Long => "long rafsi",
        ValsiLujvoRafsiKind::Gismu => "gismu",
        ValsiLujvoRafsiKind::Fuhivla => "fu'ivla",
        ValsiLujvoRafsiKind::FuhivlaRafsi => "fu'ivla rafsi",
        ValsiLujvoRafsiKind::Cultural => "cultural rafsi",
        ValsiLujvoRafsiKind::Extended => "extended rafsi",
        ValsiLujvoRafsiKind::Unknown => "unknown rafsi",
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn render(report: &VlataiReport, request: &VlataiRequest) -> RenderedResult {
    let text_scope = jbotci_output::budget::TextScope::new(
        jbotci_output::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    );
    let result = render_in_scope(report, request, &text_scope);
    text_scope
        .finish(String::new())
        .expect("unrestricted Discord rendering");
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discord::request::SourceText;
    use jbotci_morphology::MorphologyOptions;
    use jbotci_web_core::analyze_vlatai;

    #[requires(true)]
    #[ensures(true)]
    fn request(text: &str, options: VlataiOptions) -> VlataiRequest {
        VlataiRequest {
            text: SourceText::new(text).expect("text"),
            dialect: None,
            options,
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gismu_shows_class_phonemes_and_possible_rafsi_without_claiming_assignment() {
        let default_request = request("klama", VlataiOptions::default());
        let report = analyze_vlatai("klama", &MorphologyOptions::default(), None).expect("report");
        let rendered = render(&report, &default_request);
        assert_eq!(rendered.status.text, "vlatai · valid");
        let body = rendered.body.join("\n");
        assert!(body.contains("gismu"), "{body}");
        assert!(
            body.contains("`klá.ma`") || body.contains("`kláma`") || body.contains("`kla"),
            "{body}"
        );
        assert!(
            body.contains("possible short rafsi \\(by form only"),
            "{body}"
        );
        assert!(body.contains("kla"), "{body}");
        // Details off hides the formation facts but keeps the class.
        let quiet = render(
            &report,
            &request(
                "klama",
                VlataiOptions {
                    show_details: false,
                    ..VlataiOptions::default()
                },
            ),
        );
        assert!(!quiet.body.join("\n").contains("possible short rafsi"));
        // Stress marks follow the option.
        let unmarked = render(
            &report,
            &request(
                "klama",
                VlataiOptions {
                    mark_stress: false,
                    ..VlataiOptions::default()
                },
            ),
        );
        assert!(
            !unmarked.body.join("\n").contains('á'),
            "{}",
            unmarked.body.join("\n")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_and_multiword_inputs_are_distinct() {
        let options = MorphologyOptions::default();
        let invalid = render(
            &analyze_vlatai("'klama", &options, None).expect("report"),
            &request("'klama", VlataiOptions::default()),
        );
        assert_eq!(invalid.status.text.split(" · ").nth(1), Some("invalid"));
        assert!(invalid.diagnostics.is_some());
        let multi = render(
            &analyze_vlatai("mi klama", &options, None).expect("report"),
            &request("mi klama", VlataiOptions::default()),
        );
        assert!(
            multi.status.text.contains("not a single word"),
            "{}",
            multi.status.text
        );
        let body = multi.body.join("\n");
        assert!(body.contains("2 words, not one"), "{body}");
        assert!(body.contains("```"), "segmentation shown: {body}");
        let lujvo = render(
            &analyze_vlatai("klabajra", &options, None).expect("report"),
            &request("klabajra", VlataiOptions::default()),
        );
        let body = lujvo.body.join("\n");
        assert!(body.contains("lujvo"), "{body}");
        assert!(body.contains("parts\\:"), "{body}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn hesitation_uses_its_own_label_in_discord() {
        let options = MorphologyOptions::default();
        for (input, label) in [
            ("y,y", "hesitation · phonemes `yy`"),
            ("mi y klama", "(mi [hesitation y] kláma)"),
            ("ybu", "lerfu word · selma'o BY · phonemes `y bu`"),
        ] {
            let report = analyze_vlatai(input, &options, None).expect("report");
            let rendered = render(&report, &request(input, VlataiOptions::default()));
            assert!(rendered.body.join("\n").contains(label), "{rendered:?}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fuhivla_stage_3_forms_render_as_detail_lines_and_follow_options() {
        let options = MorphologyOptions::default();

        let single_report = analyze_vlatai("le,rl,djamo", &options, None).expect("report");
        let single_rendered = render(
            &single_report,
            &request("le,rl,djamo", VlataiOptions::default()),
        );
        let single_body = single_rendered.body.join("\n");
        let single_lines: Vec<&str> = single_body.lines().collect();
        assert!(
            single_lines[1].contains("fu'ivla · phonemes `lerldjámo`"),
            "{single_body}"
        );
        assert!(
            !single_lines[1].contains("stage"),
            "heading must not carry a stage label: {single_body}"
        );
        assert!(
            single_body.contains("-# stage-3 form\\: ler-l-djámo"),
            "{single_body}"
        );

        let unmarked = render(
            &single_report,
            &request(
                "le,rl,djamo",
                VlataiOptions {
                    mark_stress: false,
                    ..VlataiOptions::default()
                },
            ),
        );
        let unmarked_body = unmarked.body.join("\n");
        assert!(
            unmarked_body.contains("-# stage-3 form\\: ler-l-djamo"),
            "{unmarked_body}"
        );
        assert!(!unmarked_body.contains('á'), "{unmarked_body}");

        let quiet = render(
            &single_report,
            &request(
                "le,rl,djamo",
                VlataiOptions {
                    show_details: false,
                    ..VlataiOptions::default()
                },
            ),
        );
        let quiet_body = quiet.body.join("\n");
        assert!(!quiet_body.contains("stage-3 form"), "{quiet_body}");

        let ambiguous_report = analyze_vlatai("kulnrkore'a", &options, None).expect("report");
        let ambiguous_rendered = render(
            &ambiguous_report,
            &request("kulnrkore'a", VlataiOptions::default()),
        );
        let ambiguous_body = ambiguous_rendered.body.join("\n");
        let first = ambiguous_body
            .find("-# stage-3 form\\: kul-n-rkoré'a")
            .unwrap_or_else(|| panic!("missing first split: {ambiguous_body}"));
        let second = ambiguous_body
            .find("-# stage-3 form\\: kuln-r-koré'a")
            .unwrap_or_else(|| panic!("missing second split: {ambiguous_body}"));
        assert!(first < second, "{ambiguous_body}");

        let ambiguous_quiet = render(
            &ambiguous_report,
            &request(
                "kulnrkore'a",
                VlataiOptions {
                    show_details: false,
                    ..VlataiOptions::default()
                },
            ),
        );
        assert!(
            !ambiguous_quiet.body.join("\n").contains("stage-3 form"),
            "{}",
            ambiguous_quiet.body.join("\n")
        );

        let plain_report = analyze_vlatai("spageti", &options, None).expect("report");
        let plain_rendered = render(&plain_report, &request("spageti", VlataiOptions::default()));
        let plain_body = plain_rendered.body.join("\n");
        assert!(
            plain_body.contains("fu'ivla · phonemes `spagéti`"),
            "{plain_body}"
        );
        assert!(!plain_body.contains("stage"), "{plain_body}");

        // Tight text budget truncates cleanly without panicking.
        let tight_scope = jbotci_output::budget::TextScope::new(
            jbotci_output::budget::ByteLimit::new(48).expect("positive limit"),
        );
        let _ = render_in_scope(
            &ambiguous_report,
            &request("kulnrkore'a", VlataiOptions::default()),
            &tight_scope,
        );
        assert!(tight_scope.is_exceeded());
    }
}
