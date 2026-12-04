use super::super::*;
use jbotci_output::{
    Indentation, compact_valsi_words_json_value, pretty_valsi_brackets_with_limit,
};

#[requires(diagnostic_terminal_width > 0)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub(crate) fn run_vlatai<WOut: Write>(
    input: VlataiInput,
    stdout: &mut WOut,
    color_policy: CliColorPolicy,
    diagnostic_terminal_width: usize,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<CliStatus> {
    let glyphs = cli_glyph_style(input.ascii);
    let diagnostic_detail = cli_diagnostic_detail(input.detailed_errors);
    let dialect = input.dialect_definition()?;
    let morphology_options = MorphologyOptions::default()
        .try_with_dialect_definition(&dialect)?
        .with_cancellation(cancellation);
    let phoneme_options = phoneme_render_options(input.mark_stress, input.mark_glides, glyphs);
    let analyses = input
        .words
        .iter()
        .enumerate()
        .map(|(index, word)| {
            let source_label = vlatai_source_label(index);
            analyze_valsi_with_options_and_source_id(
                word,
                &morphology_options,
                Some(SourceId(source_label)),
            )
        })
        .collect::<Vec<_>>();
    let status = if analyses.iter().all(|analysis| analysis.result.is_valid()) {
        CliStatus::Success
    } else {
        CliStatus::Failure
    };
    match input.format {
        VlataiFormat::Text => {
            let rendered = render_vlatai_text(
                &analyses,
                phoneme_options,
                color_policy.stdout,
                diagnostic_detail,
                glyphs,
                diagnostic_terminal_width,
            )?;
            stdout.write_all(rendered.as_bytes())?;
        }
        VlataiFormat::Json => {
            let rendered = render_vlatai_json(
                &analyses,
                phoneme_options,
                input.indent.unwrap_or_default(),
                color_policy.stdout,
            )?;
            writeln!(stdout, "{rendered}")?;
        }
    }
    Ok(status)
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(crate) fn vlatai_source_label(index: usize) -> String {
    format!("<arg:{}>", index + 1)
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn render_vlatai_text(
    analyses: &[ValsiAnalysis],
    phoneme_options: PhonemeRenderOptions,
    color_enabled: bool,
    diagnostic_detail: DiagnosticDetailMode,
    glyphs: GlyphStyle,
    diagnostic_terminal_width: usize,
) -> Result<String> {
    let mut out = String::new();
    for (index, analysis) in analyses.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let source_label = vlatai_source_label(index);
        out.push_str(&format!("valsi: {}\n", analysis.input));
        out.push_str(&format!("status: {}\n", vlatai_status(analysis)));
        let diagnostics = vlatai_diagnostics(analysis, Some(SourceId(source_label.clone())))?;
        out.push_str(&render_source_diagnostics(
            &source_label,
            &analysis.input,
            &diagnostics,
            color_enabled,
            diagnostic_detail,
            glyphs,
            diagnostic_terminal_width,
        )?);
        match analysis.result.status {
            ValsiAnalysisStatus::Valid => {
                let unit = analysis
                    .result
                    .word
                    .as_ref()
                    .expect("valid vlatai result carries a unit");
                match unit.as_data() {
                    data!(ValsiUnit::PlainWord(_)) => {
                        let classification = analysis
                            .result
                            .classification
                            .as_ref()
                            .expect("plain word carries classification");
                        render_plain_word_classification_text(
                            &mut out,
                            classification,
                            phoneme_options,
                        );
                    }
                    data!(ValsiUnit::YLetterWord { .. }) => {
                        out.push_str("category: lerfu-word\nselma'o: BY\n");
                    }
                    data!(ValsiUnit::Hesitation { phonemes, .. }) => {
                        out.push_str(&format!(
                            "category: hesitation\nphonemes: {}\n",
                            phonemes.render(phoneme_options)
                        ));
                    }
                }
            }
            ValsiAnalysisStatus::NotSingleWord => {
                let rendered = pretty_valsi_brackets_with_limit(
                    &analysis.result.words,
                    BracketRenderOptions {
                        color: color_enabled,
                        phonemes: phoneme_options,
                        script: LojbanScript::Latin,
                        glyphs,
                        decompose_lujvo: true,
                        insert_hair_space: false,
                        show_elided: false,
                    },
                    jbotci_output::budget::ByteLimit::new(usize::MAX).expect("positive limit"),
                    &jbotci_interrupt::CancellationToken::never(),
                )?;
                out.push_str(&format!("words: {rendered}\n"));
            }
            ValsiAnalysisStatus::Invalid => {}
            // A cancelled word is not an invalid word. The tool boundary
            // returns `Interrupted` before this renderer runs.
            ValsiAnalysisStatus::Interrupted => {
                return Err(jbotci_interrupt::Interrupted.into());
            }
        }
    }
    Ok(out)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| !text.is_empty()) || ret.is_err())]
pub(crate) fn render_vlatai_json(
    analyses: &[ValsiAnalysis],
    phoneme_options: PhonemeRenderOptions,
    indent: Indentation,
    color: bool,
) -> Result<String> {
    let reports = analyses
        .iter()
        .enumerate()
        .map(|(index, analysis)| vlatai_json_value(index, analysis, phoneme_options))
        .collect::<Result<Vec<_>>>()?;
    let value = serde_json::Value::Array(reports);
    Ok(render_json_value_with_options(
        &value,
        JsonRenderOptions {
            indent,
            color,
            ..JsonRenderOptions::default()
        },
    ))
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok() || ret.is_err())]
fn vlatai_json_value(
    index: usize,
    analysis: &ValsiAnalysis,
    phoneme_options: PhonemeRenderOptions,
) -> Result<serde_json::Value> {
    let diagnostics = vlatai_diagnostics(analysis, Some(SourceId(vlatai_source_label(index))))?;
    let mut value = serde_json::json!({
        "input": analysis.input,
        "status": vlatai_status(analysis),
        "diagnostics": diagnostics,
    });
    match analysis.result.status {
        ValsiAnalysisStatus::Valid => {
            let unit = analysis
                .result
                .word
                .as_ref()
                .expect("valid vlatai result carries a unit");
            value["classification"] = match unit.as_data() {
                data!(ValsiUnit::PlainWord(_)) => plain_word_classification_json(
                    analysis
                        .result
                        .classification
                        .as_ref()
                        .expect("plain word carries classification"),
                    phoneme_options,
                ),
                data!(ValsiUnit::YLetterWord { .. }) => serde_json::json!({
                    "category": "lerfu-word",
                    "selmaho": "BY",
                }),
                data!(ValsiUnit::Hesitation { phonemes, .. }) => serde_json::json!({
                    "category": "hesitation",
                    "phonemes": phonemes.render(phoneme_options),
                }),
            };
            value["word"] = compact_valsi_words_json_value(std::slice::from_ref(unit));
        }
        ValsiAnalysisStatus::Invalid => {}
        ValsiAnalysisStatus::NotSingleWord => {
            value["words"] = compact_valsi_words_json_value(&analysis.result.words);
        }
        ValsiAnalysisStatus::Interrupted => {
            return Err(jbotci_interrupt::Interrupted.into());
        }
    }
    Ok(value)
}

#[requires(true)]
#[ensures(matches!(ret, "valid" | "invalid" | "not-single-word" | "interrupted"))]
fn vlatai_status(analysis: &ValsiAnalysis) -> &'static str {
    match analysis.result.status {
        ValsiAnalysisStatus::Valid => "valid",
        ValsiAnalysisStatus::Invalid => "invalid",
        ValsiAnalysisStatus::NotSingleWord => "not-single-word",
        ValsiAnalysisStatus::Interrupted => "interrupted",
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok() || ret.is_err())]
fn vlatai_diagnostics(
    analysis: &ValsiAnalysis,
    source_id: Option<SourceId>,
) -> Result<Vec<Diagnostic>> {
    jbotci_web_core::vlatai_diagnostics(analysis, source_id).map_err(|error| anyhow!(error))
}

#[requires(true)]
#[ensures(true)]
fn render_plain_word_classification_text(
    out: &mut String,
    classification: &PlainWordClassification,
    phoneme_options: PhonemeRenderOptions,
) {
    match classification.category {
        WordKind::Cmavo => {
            out.push_str("category: cmavo\n");
            out.push_str(&format!(
                "phonemes: {}\n",
                render_vlatai_phonemes(&classification.phonemes, phoneme_options)
            ));
            if let Some(selmaho) = &classification.selmaho {
                out.push_str(&format!("selma'o: {selmaho}\n"));
            }
        }
        WordKind::Gismu => {
            out.push_str("category: gismu\n");
            out.push_str(&format!(
                "phonemes: {}\n",
                render_vlatai_phonemes(&classification.phonemes, phoneme_options)
            ));
            out.push_str(&format!(
                "possible rafsi: {}\n",
                vlatai_possible_rafsi(classification).join(" ")
            ));
        }
        WordKind::Lujvo => {
            out.push_str("category: lujvo\n");
            out.push_str(&format!(
                "phonemes: {}\n",
                render_vlatai_phonemes(&classification.phonemes, phoneme_options)
            ));
            let split = classification
                .split
                .as_ref()
                .expect("lujvo classification carries split");
            out.push_str(&format!("split: {split}\n"));
            out.push_str("parts:\n");
            for part in &classification.parts {
                out.push_str(&format!("  - {}\n", vlatai_lujvo_part_text(part)));
            }
        }
        WordKind::Fuhivla => {
            out.push_str("category: fu'ivla\n");
            out.push_str(&format!(
                "phonemes: {}\n",
                render_vlatai_phonemes(&classification.phonemes, phoneme_options)
            ));
            let stage = classification
                .stage
                .expect("fu'ivla classification carries stage");
            out.push_str(&format!("stage: {}\n", vlatai_fuhivla_stage(stage)));
        }
        WordKind::Cmevla => {
            out.push_str("category: cmevla\n");
            out.push_str(&format!(
                "phonemes: {}\n",
                render_vlatai_phonemes(&classification.phonemes, phoneme_options)
            ));
        }
    }
}

#[requires(!part.text.is_empty())]
#[ensures(!ret.is_empty())]
fn vlatai_lujvo_part_text(part: &ValsiLujvoPart) -> String {
    match part.kind {
        ValsiLujvoPartKind::Hyphen => format!("hyphen: {}", part.text),
        ValsiLujvoPartKind::Rafsi => format!(
            "rafsi: {} ({})",
            part.text,
            part.rafsi_kind
                .map(vlatai_rafsi_kind)
                .unwrap_or("unknown-rafsi")
        ),
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn vlatai_rafsi_kind(kind: ValsiLujvoRafsiKind) -> &'static str {
    match kind {
        ValsiLujvoRafsiKind::Cvc => "cvc-rafsi",
        ValsiLujvoRafsiKind::Ccv => "ccv-rafsi",
        ValsiLujvoRafsiKind::Cvv => "cvv-rafsi",
        ValsiLujvoRafsiKind::Long => "long-rafsi",
        ValsiLujvoRafsiKind::Gismu => "gismu",
        ValsiLujvoRafsiKind::Fuhivla => "fu'ivla",
        ValsiLujvoRafsiKind::FuhivlaRafsi => "fu'ivla-rafsi",
        ValsiLujvoRafsiKind::Cultural => "cultural-rafsi",
        ValsiLujvoRafsiKind::Extended => "extended-rafsi",
        ValsiLujvoRafsiKind::Unknown => "unknown-rafsi",
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn vlatai_fuhivla_stage(stage: ValsiFuhivlaStage) -> &'static str {
    match stage {
        ValsiFuhivlaStage::Stage3 => "stage-3",
        ValsiFuhivlaStage::Stage4 => "stage-4",
        ValsiFuhivlaStage::Unknown => "unknown",
    }
}

#[requires(true)]
#[ensures(true)]
fn plain_word_classification_json(
    classification: &PlainWordClassification,
    phoneme_options: PhonemeRenderOptions,
) -> serde_json::Value {
    let mut value =
        serde_json::to_value(classification).expect("plain word classification serializes");
    value["phonemes"] = serde_json::Value::String(render_vlatai_phonemes(
        &classification.phonemes,
        phoneme_options,
    ));
    // Derive these forms here so consumers that only need the word class
    // do not pay to compute possible rafsi.
    if classification.category == WordKind::Gismu {
        value["possible-rafsi"] = serde_json::Value::Array(
            vlatai_possible_rafsi(classification)
                .into_iter()
                .map(serde_json::Value::String)
                .collect(),
        );
    }
    value
}

/// The short rafsi a gismu classification could claim (shared with the other
/// surfaces; formation possibility, not dictionary availability).
#[requires(classification.category == WordKind::Gismu)]
#[ensures(ret.windows(2).all(|pair| pair[0] < pair[1]))]
fn vlatai_possible_rafsi(classification: &PlainWordClassification) -> Vec<String> {
    jbotci_web_core::possible_rafsi_for_gismu(classification)
}

#[requires(true)]
#[ensures(!ret.is_empty() || phonemes.is_empty())]
fn render_vlatai_phonemes(phonemes: &str, options: PhonemeRenderOptions) -> String {
    Phonemes::from_canonical(phonemes.to_owned())
        .map(|value| value.render(options))
        .unwrap_or_else(|_| phonemes.to_owned())
}
