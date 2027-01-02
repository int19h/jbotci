use super::super::*;

#[allow(clippy::too_many_arguments)]
#[requires(diagnostic_terminal_width > 0)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub(crate) fn run_vlasei<WOut: Write, WErr: Write>(
    input: VlaseiInput,
    stdout: &mut WOut,
    stderr: &mut WErr,
    color_policy: CliColorPolicy,
    diagnostic_terminal_width: usize,
    stdin_text: Option<&str>,
    limits: Option<&ToolExecutionLimits>,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<CliStatus> {
    let render_limits = tool_render_limits(limits);
    let glyphs = cli_glyph_style(input.ascii);
    let diagnostic_detail = cli_diagnostic_detail(input.detailed_errors);
    let trace = input.trace_config()?;
    validate_vlasei_options(&input, glyphs)?;
    if input.trace_list {
        trace.write_filter_list(stdout)?;
        return Ok(CliStatus::Success);
    }
    let morphology_trace_options = trace.into_options();
    let source_label = input_source_label(input.file.as_ref(), input.text.is_empty());
    let text = input.read_text_with_stdin(stdin_text)?;
    let source = IndexedSource::borrowed(&text);
    let dialect = input.dialect_definition()?;
    let morphology_options = MorphologyOptions::default()
        .try_with_dialect_definition(&dialect)?
        .with_max_recovery_errors(input.max_errors.get())
        .with_trace_options(morphology_trace_options)
        .with_cancellation(cancellation);
    let attempt = segment_words_with_modifiers_recovered_with_options_and_source_id_attempt(
        &text,
        &morphology_options,
        Some(SourceId(source_label.clone())),
    );
    if attempt.result.was_interrupted() {
        return Err(jbotci_interrupt::Interrupted.into());
    }
    let attempt = attempt.into_data();
    let trace_stderr = render_cli_trace(attempt.trace.as_ref(), color_policy.stderr);
    let morphology = attempt.result;
    let phoneme_options = phoneme_render_options(
        input.mark_stress,
        input.mark_glides,
        glyphs,
        input.orthography,
    );
    if !morphology.errors.is_empty() {
        if let Some(rendered) = render_recovered_vlasei_output(
            &morphology,
            &text,
            &input,
            color_policy.stdout,
            glyphs,
            phoneme_options,
            render_limits,
            cancellation,
        )? {
            stdout.write_all(rendered.as_bytes())?;
        }
        stderr.write_all(trace_stderr.as_bytes())?;
        let mut diagnostics = morphology_warning_diagnostics(
            &morphology.warnings,
            Some(SourceId(source_label.clone())),
            &source,
        );
        diagnostics.extend(morphology.errors.iter().map(|error| {
            error
                .to_indexed_diagnostic(Some(SourceId(source_label.clone())), &source)
                .expect("morphology error offsets belong to the parser source")
        }));
        stderr.write_all(
            render_source_diagnostics_with_limit(
                &source_label,
                &source,
                &diagnostics,
                color_policy.stderr,
                diagnostic_detail,
                glyphs,
                diagnostic_terminal_width,
                render_limits.text,
            )?
            .as_bytes(),
        )?;
        return Ok(CliStatus::Failure);
    }
    let morphology = morphology.into_data();
    let words = morphology.words;
    let diagnostics = morphology_warning_diagnostics(
        &morphology.warnings,
        Some(SourceId(source_label.clone())),
        &source,
    );
    let rendered_diagnostics = render_source_diagnostics_with_limit(
        &source_label,
        &source,
        &diagnostics,
        color_policy.stderr,
        diagnostic_detail,
        glyphs,
        diagnostic_terminal_width,
        render_limits.text,
    )?;
    let stderr_result = stderr
        .write_all(trace_stderr.as_bytes())
        .and_then(|()| stderr.write_all(rendered_diagnostics.as_bytes()));
    let stdout_result: Result<()> = match input.format {
        VlaseiFormat::Json => {
            let rendered = compact_morphology_json_string_with_limits(
                &words,
                JsonRenderOptions {
                    indent: input.indent.unwrap_or_default(),
                    phonemes: phoneme_options,
                    show_elided: false,
                    color: color_policy.stdout,
                },
                render_limits.text,
                render_limits.projection,
            )?;
            writeln!(stdout, "{rendered}").map_err(anyhow::Error::from)
        }
        VlaseiFormat::Brackets => {
            let rendered = pretty_morphology_brackets_with_limit(
                &words,
                &text,
                BracketRenderOptions {
                    color: color_policy.stdout,
                    phonemes: phoneme_options,
                    orthography: input.orthography.into(),
                    glyphs,
                    decompose_lujvo: input.decompose_lujvo,
                    insert_hair_space: false,
                    show_elided: false,
                },
                render_limits.text,
                cancellation,
            )?;
            writeln!(stdout, "{rendered}").map_err(anyhow::Error::from)
        }
        VlaseiFormat::Tree => {
            let rendered = pretty_morphology_tree_with_limit(
                &words,
                &text,
                TreeRenderOptions {
                    features: Default::default(),
                    color: color_policy.stdout,
                    indent: input.indent.unwrap_or_default(),
                    phonemes: phoneme_options,
                    glyphs,
                    show_spans: input.show_spans,
                    // Morphology has no place-structure references.
                    show_refs: false,
                    place_notation: jbotci_output::PlaceNotation::Display,
                    decompose_lujvo: input.decompose_lujvo,
                    show_elided: false,
                    orthography: input.orthography.into(),
                },
                render_limits.text,
                cancellation,
            )?;
            writeln!(stdout, "{rendered}").map_err(anyhow::Error::from)
        }
        VlaseiFormat::Ipa => {
            let rendered =
                jbotci_output::ipa_morphology_text_with_limit(&words, &text, render_limits.text)?;
            writeln!(stdout, "{rendered}").map_err(anyhow::Error::from)
        }
        VlaseiFormat::Raw => write_debug_output(stdout, &words, input.indent),
    };
    stdout_result?;
    stderr_result?;
    Ok(CliStatus::Success)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn render_recovered_vlasei_output(
    recovered: &jbotci_morphology::RecoveredMorphologySegmentation,
    source: &str,
    input: &VlaseiInput,
    color: bool,
    glyphs: GlyphStyle,
    phonemes: PhonemeRenderOptions,
    render_limits: RenderLimits,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<Option<String>> {
    let rendered = match input.format {
        VlaseiFormat::Ipa => return Ok(None),
        VlaseiFormat::Json => compact_recovered_morphology_json_string_with_limits(
            recovered,
            source,
            JsonRenderOptions {
                indent: input.indent.unwrap_or_default(),
                phonemes,
                show_elided: false,
                color,
            },
            render_limits.text,
            render_limits.projection,
        )?,
        VlaseiFormat::Brackets => pretty_recovered_morphology_brackets_with_limit(
            recovered,
            source,
            BracketRenderOptions {
                color,
                phonemes,
                orthography: input.orthography.into(),
                glyphs,
                decompose_lujvo: input.decompose_lujvo,
                insert_hair_space: false,
                show_elided: false,
            },
            render_limits.text,
            cancellation,
        )?,
        VlaseiFormat::Tree => pretty_recovered_morphology_tree_with_limit(
            recovered,
            source,
            TreeRenderOptions {
                features: Default::default(),
                color,
                indent: input.indent.unwrap_or_default(),
                phonemes,
                glyphs,
                show_spans: input.show_spans,
                show_refs: false,
                place_notation: jbotci_output::PlaceNotation::Display,
                decompose_lujvo: input.decompose_lujvo,
                show_elided: false,
                orthography: input.orthography.into(),
            },
            render_limits.text,
            cancellation,
        )?,
        VlaseiFormat::Raw => pretty_recovered_morphology_raw_with_limit(
            recovered,
            source,
            input.indent,
            render_limits.text,
            cancellation,
        )?,
    };
    if matches!(input.format, VlaseiFormat::Raw) {
        Ok(Some(rendered))
    } else {
        Ok(Some(bounded_format(
            format_args!("{rendered}\n"),
            render_limits.text,
        )?))
    }
}
