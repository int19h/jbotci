use super::super::*;
use jbotci_orthography::render_latin_word_surface_for_orthography;
use jbotci_output::{
    Indentation, LujvoFragmentKind, compact_valsi_words_json_value_with_options,
    pretty_valsi_brackets_with_limit, render_lujvo_fragment_for_orthography,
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
    // JSON is Latin data, so only the text report takes another orthography.
    validate_orthography(
        input.orthography,
        input.format == VlataiFormat::Text,
        "`--format text`",
        glyphs,
        input.mark_glides,
    )?;
    validate_ascii_phoneme_projection(input.mark_stress, input.mark_glides, glyphs)?;
    let dialect = input.dialect_definition()?;
    let morphology_options = MorphologyOptions::default()
        .try_with_dialect_definition(&dialect)?
        .with_cancellation(cancellation);
    let phoneme_options = phoneme_render_options(
        input.mark_stress,
        input.mark_glides,
        glyphs,
        input.orthography,
    );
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
                input.orthography,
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
    orthography: Orthography,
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
        let source = IndexedSource::borrowed(&analysis.input);
        let diagnostics = jbotci_web_core::vlatai_indexed_diagnostics(
            analysis,
            &source,
            Some(SourceId(source_label.clone())),
        )?;
        out.push_str(&render_source_diagnostics(
            &source_label,
            &source,
            &diagnostics,
            color_enabled,
            diagnostic_detail,
            glyphs,
            diagnostic_terminal_width,
        )?);
        match analysis.result.status {
            ValsiAnalysisStatus::Valid => {
                let classification = analysis
                    .result
                    .classification
                    .as_ref()
                    .expect("valid vlatai result carries a classification");
                render_vlatai_classification_text(
                    &mut out,
                    classification,
                    phoneme_options,
                    orthography,
                )?;
            }
            ValsiAnalysisStatus::NotSingleWord => {
                let rendered = pretty_valsi_brackets_with_limit(
                    &analysis.result.words,
                    BracketRenderOptions {
                        color: color_enabled,
                        phonemes: phoneme_options,
                        orthography: orthography.into(),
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
            let classification = analysis
                .result
                .classification
                .as_ref()
                .expect("valid vlatai result carries a classification");
            value["classification"] = vlatai_classification_json(classification, phoneme_options);
            value["word"] = compact_valsi_words_json_value_with_options(
                std::slice::from_ref(unit),
                phoneme_options,
            );
        }
        ValsiAnalysisStatus::Invalid => {}
        ValsiAnalysisStatus::NotSingleWord => {
            value["words"] = compact_valsi_words_json_value_with_options(
                &analysis.result.words,
                phoneme_options,
            );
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

/// The text report of one valid word. The `valsi:` line, written by the
/// caller, echoes the input as typed. Every other Lojban value here is written
/// in `orthography` through the shared transliteration helpers.
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn render_vlatai_classification_text(
    out: &mut String,
    classification: &ValsiClassification,
    phoneme_options: PhonemeRenderOptions,
    orthography: Orthography,
) -> Result<()> {
    let orthography = LojbanOrthography::from(orthography);
    out.push_str(&format!("category: {}\n", classification.category().name()));
    // A lerfu word and a hesitation are cmavo-like; only fu'ivla and cmevla
    // take the full vowel forms in Zbalermorna.
    let kind = match classification.category() {
        jbotci_morphology::ValsiCategory::PlainWord(kind) => kind,
        jbotci_morphology::ValsiCategory::LerfuWord
        | jbotci_morphology::ValsiCategory::Hesitation => WordKind::Cmavo,
    };
    out.push_str(&format!(
        "phonemes: {}\n",
        render_latin_word_surface_for_orthography(
            orthography,
            kind,
            &classification.render_phonemes(phoneme_options)
        )
    ));
    if let Some(selmaho) = classification.selmaho() {
        out.push_str(&format!("selma'o: {selmaho}\n"));
    }
    let Some(word) = classification.plain_word() else {
        return Ok(());
    };
    match word.category {
        WordKind::Gismu => {
            let rafsi = vlatai_possible_rafsi(word)
                .iter()
                .map(|rafsi| {
                    vlatai_lujvo_fragment(
                        rafsi,
                        LujvoFragmentKind::Rafsi,
                        orthography,
                        phoneme_options,
                    )
                })
                .collect::<Result<Vec<_>>>()?;
            out.push_str(&format!("possible rafsi: {}\n", rafsi.join(" ")));
        }
        WordKind::Lujvo => {
            let parts = word
                .parts
                .iter()
                .map(|part| vlatai_lujvo_part_surface(part, orthography, phoneme_options))
                .collect::<Result<Vec<_>>>()?;
            out.push_str(&format!("split: {}\n", parts.join("-")));
            out.push_str("parts:\n");
            for (part, surface) in word.parts.iter().zip(&parts) {
                out.push_str(&format!("  - {}\n", vlatai_lujvo_part_text(part, surface)));
            }
        }
        WordKind::Fuhivla => {
            if let Some(form) = &word.stage {
                for split in &form.splits {
                    let classifier = render_latin_word_surface_for_orthography(
                        orthography,
                        WordKind::Fuhivla,
                        &split.classifier.render(phoneme_options),
                    );
                    let hyphen = render_latin_word_surface_for_orthography(
                        orthography,
                        WordKind::Fuhivla,
                        split.hyphen.as_str(),
                    );
                    let rest = render_latin_word_surface_for_orthography(
                        orthography,
                        WordKind::Fuhivla,
                        &split.rest.render(phoneme_options),
                    );
                    out.push_str(&format!("stage-3 form: {classifier}-{hyphen}-{rest}\n"));
                }
            }
        }
        WordKind::Cmavo | WordKind::Cmevla => {}
    }
    Ok(())
}

/// One lujvo piece in `orthography`. Latin keeps the classifier's text exactly.
#[requires(!text.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|surface| !surface.is_empty()) || ret.is_err())]
#[ensures(orthography != LojbanOrthography::Latin || ret.is_ok(), "Latin cannot fail")]
#[ensures(orthography != LojbanOrthography::Latin || ret.as_ref().is_ok_and(|surface| surface == text) || ret.is_err())]
fn vlatai_lujvo_fragment(
    text: &str,
    kind: LujvoFragmentKind,
    orthography: LojbanOrthography,
    phoneme_options: PhonemeRenderOptions,
) -> Result<String> {
    if orthography == LojbanOrthography::Latin {
        return Ok(text.to_owned());
    }
    render_lujvo_fragment_for_orthography(text, kind, orthography, phoneme_options)
        .map_err(|error| anyhow!("cannot write lujvo piece `{text}` in {orthography}: {error}"))
}

/// Render one canonical lujvo part in Latin using `phoneme_options`.
#[requires(!part.text.is_empty())]
#[ensures(!ret.is_empty())]
fn vlatai_lujvo_part_latin(part: &ValsiLujvoPart, phoneme_options: PhonemeRenderOptions) -> String {
    Phonemes::render_canonical(&part.text, phoneme_options)
        .expect("classified lujvo part text is canonical Lojban phonemes")
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|surface| !surface.is_empty()) || ret.is_err())]
fn vlatai_lujvo_part_surface(
    part: &ValsiLujvoPart,
    orthography: LojbanOrthography,
    phoneme_options: PhonemeRenderOptions,
) -> Result<String> {
    if orthography == LojbanOrthography::Latin {
        return Ok(vlatai_lujvo_part_latin(part, phoneme_options));
    }
    vlatai_lujvo_fragment(
        &part.text,
        match part.kind {
            ValsiLujvoPartKind::Rafsi => LujvoFragmentKind::Rafsi,
            ValsiLujvoPartKind::Hyphen => LujvoFragmentKind::BondingHyphen,
        },
        orthography,
        phoneme_options,
    )
}

#[requires(!part.text.is_empty() && !surface.is_empty())]
#[ensures(!ret.is_empty())]
fn vlatai_lujvo_part_text(part: &ValsiLujvoPart, surface: &str) -> String {
    match part.kind {
        ValsiLujvoPartKind::Hyphen => format!("hyphen: {surface}"),
        ValsiLujvoPartKind::Rafsi => format!(
            "rafsi: {surface} ({})",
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
#[ensures(true)]
fn vlatai_classification_json(
    classification: &ValsiClassification,
    phoneme_options: PhonemeRenderOptions,
) -> serde_json::Value {
    let plain = classification.plain_word();
    let mut value = if let Some(word) = plain {
        serde_json::to_value(word).expect("plain word classification serializes")
    } else {
        let mut value =
            serde_json::json!({"category": classification.category().name(), "phonemes": null});
        if let Some(selmaho) = classification.selmaho() {
            value["selmaho"] = serde_json::json!(selmaho);
        }
        value
    };
    value["phonemes"] = serde_json::Value::String(classification.render_phonemes(phoneme_options));
    if let Some(lujvo) = plain.filter(|word| word.category == WordKind::Lujvo) {
        let rendered_parts = lujvo
            .parts
            .iter()
            .map(|part| {
                let text = vlatai_lujvo_part_latin(part, phoneme_options);
                new!(ValsiLujvoPart {
                    kind: part.kind,
                    text,
                    rafsi_kind: part.rafsi_kind,
                })
            })
            .collect::<Vec<_>>();
        let split = rendered_parts
            .iter()
            .map(|part| part.text.as_str())
            .collect::<Vec<_>>()
            .join("-");
        value["split"] = serde_json::Value::String(split);
        value["parts"] =
            serde_json::to_value(&rendered_parts).expect("rendered lujvo parts serialize");
    }
    if let Some(form) = plain.and_then(|word| word.stage.as_ref()) {
        let splits = form
            .splits
            .iter()
            .map(|split| {
                serde_json::json!({
                    "classifier": split.classifier.render(phoneme_options),
                    "hyphen": split.hyphen,
                    "rest": split.rest.render(phoneme_options),
                })
            })
            .collect::<Vec<_>>();
        value["stage"] = serde_json::json!({ "stage-3-form": splits });
    }
    // Derive these forms here so consumers that only need the word class
    // do not pay to compute possible rafsi.
    if let Some(gismu) = plain.filter(|word| word.category == WordKind::Gismu) {
        value["possible-rafsi"] = serde_json::json!(vlatai_possible_rafsi(gismu));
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
