use super::super::*;

const EMPTY_TEXT_RENDERING: &str = "Text {}";
const GENERATED_BLOCKS_TITLE: &str = "jbotci gentufa generated syntax";
const RECOVERED_BLOCKS_TITLE: &str = "jbotci gentufa recovered syntax";

/// A cancelled render is the typed interrupt, not a broken document.
#[requires(true)]
#[ensures(ret.to_string() == "computation interrupted" || !ret.to_string().is_empty())]
fn interruptible_output_error(error: jbotci_output::OutputError) -> anyhow::Error {
    match error {
        jbotci_output::OutputError::Interrupted => jbotci_interrupt::Interrupted.into(),
        other => other.into(),
    }
}

/// A cancelled diagram is the typed interrupt, not a failed export.
#[requires(true)]
#[ensures(ret.to_string() == "computation interrupted" || !ret.to_string().is_empty())]
fn interruptible_export_error(error: jbotci_gentufa::GentufaExportError) -> anyhow::Error {
    match error {
        jbotci_gentufa::GentufaExportError::Interrupted => jbotci_interrupt::Interrupted.into(),
        other => other.into(),
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
#[ensures(!rendered.is_empty() -> ret == rendered)]
#[ensures(rendered.is_empty() -> ret == EMPTY_TEXT_RENDERING)]
fn visible_bracket_rendering(rendered: &str) -> &str {
    if rendered.is_empty() {
        EMPTY_TEXT_RENDERING
    } else {
        rendered
    }
}

#[allow(clippy::too_many_arguments)]
#[requires(diagnostic_terminal_width > 0)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub(crate) fn run_gentufa<WOut: Write, WErr: Write>(
    input: GentufaInput,
    stdout: &mut WOut,
    stderr: &mut WErr,
    color_policy: CliColorPolicy,
    diagnostic_detail: DiagnosticDetailMode,
    glyphs: GlyphStyle,
    place_notation: PlaceNotation,
    diagnostic_terminal_width: usize,
    trace: CliTrace,
    stdin_text: Option<&str>,
    limits: Option<&ToolExecutionLimits>,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<CliStatus> {
    let rendered = render_gentufa(
        &input,
        color_policy,
        diagnostic_detail,
        glyphs,
        place_notation,
        diagnostic_terminal_width,
        trace,
        stdin_text,
        limits,
        cancellation,
    )?;
    let stderr_result = stderr.write_all(rendered.stderr.as_bytes());
    let output_result = if let Some(output) = rendered.output.as_deref() {
        if let Some(path) = input.output_file.as_deref() {
            fs::write(path, output)
                .with_context(|| format!("failed to write gentufa output to `{}`", path.display()))
        } else {
            stdout.write_all(output).map_err(anyhow::Error::from)
        }
    } else {
        Ok(())
    };
    output_result?;
    stderr_result?;
    Ok(rendered.status)
}

/// Both parsing phases over one CLI input, kept apart from rendering so every
/// output format starts from the same analysis.
#[invariant(!source_label.is_empty())]
#[invariant(trace_stderr.is_empty() || trace_stderr.ends_with('\n'))]
#[invariant(
    !matches!(syntax, GentufaSyntaxStage::MorphologyFailed) || !diagnostics.is_empty(),
    "failed segmentation always reports its errors"
)]
struct GentufaAnalysis {
    source: IndexedSource<'static>,
    source_label: String,
    trace_stderr: String,
    /// Morphology warnings, followed by the morphology errors when segmentation
    /// failed; syntax diagnostics are appended by the renderer.
    diagnostics: Vec<Diagnostic>,
    syntax: GentufaSyntaxStage,
}

#[invariant(::MorphologyFailed => true)]
#[invariant(::Parsed { .. } => true)]
enum GentufaSyntaxStage {
    /// Word segmentation failed, so there is no syntax parse to render.
    MorphologyFailed,
    Parsed {
        words: Vec<WordLike>,
        /// The options of the segmentation, without tracing. A blocks
        /// projection segments the text again for display with them.
        morphology_options: MorphologyOptions,
        parse: SyntaxRecoveryParse,
    },
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn analyze_gentufa_input(
    input: &GentufaInput,
    color_stderr: bool,
    trace: CliTrace,
    stdin_text: Option<&str>,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<GentufaAnalysis> {
    let trace_options = trace.into_options();
    let source_label = input_source_label(input.file.as_ref(), input.text.is_empty());
    let source = IndexedSource::owned(std::sync::Arc::from(
        input.read_text_with_stdin(stdin_text)?,
    ));
    let dialect = input.dialect_definition()?;
    let mut morphology_options = MorphologyOptions::default()
        .try_with_dialect_definition(&dialect)?
        .with_trace_options(trace_options.clone())
        .with_cancellation(cancellation);
    if let Some(max_errors) = input.max_errors {
        morphology_options = morphology_options.with_max_recovery_errors(max_errors.get());
    }
    let morphology_attempt =
        segment_words_with_modifiers_recovered_with_options_and_source_id_attempt(
            source.text(),
            &morphology_options,
            Some(SourceId(source_label.clone())),
        );
    // Match the wrapper before `into_data`: the interrupted outcome is not a
    // reader error, and the data view does not carry `was_interrupted`.
    if morphology_attempt.result.was_interrupted() {
        return Err(jbotci_interrupt::Interrupted.into());
    }
    let morphology_attempt = morphology_attempt.into_data();
    let mut trace_stderr = render_cli_trace(morphology_attempt.trace.as_ref(), color_stderr);
    let morphology = morphology_attempt.result.into_data();
    let mut diagnostics = morphology_warning_diagnostics(
        &morphology.warnings,
        Some(SourceId(source_label.clone())),
        &source,
    );
    if !morphology.errors.is_empty() {
        diagnostics.extend(morphology.errors.iter().map(|error| {
            error
                .to_indexed_diagnostic(Some(SourceId(source_label.clone())), &source)
                .expect("morphology error offsets belong to the parser source")
        }));
        return Ok(new!(GentufaAnalysis {
            source,
            source_label,
            trace_stderr,
            diagnostics,
            syntax: GentufaSyntaxStage::MorphologyFailed,
        }));
    }
    let words = morphology.words;
    let mut parse_options = ParseOptions::default()
        .with_dialect_definition(&dialect)
        .with_trace_options(trace_options)
        .with_error_context_depth(input.error_context)
        .with_cancellation(cancellation);
    if let Some(max_errors) = input.max_errors {
        parse_options = parse_options.with_max_recovery_errors(max_errors.get());
    }
    let syntax_attempt = jbotci_syntax::parse_syntax_entry_with_recovery_indexed(
        jbotci_syntax::SyntaxParseEntry::Text,
        &words,
        &source,
        &parse_options,
    );
    match syntax_attempt.result.as_data() {
        data!(SyntaxRecoveryParse::InvalidPreparedTokenOrder { error }) => {
            return Err((*error).into());
        }
        data!(SyntaxRecoveryParse::Interrupted) => return Err(jbotci_interrupt::Interrupted.into()),
        _ => {}
    }
    trace_stderr.push_str(&render_cli_trace(
        syntax_attempt.trace.as_ref(),
        color_stderr,
    ));
    let parse = syntax_attempt.result;
    Ok(new!(GentufaAnalysis {
        source,
        source_label,
        trace_stderr,
        diagnostics,
        syntax: GentufaSyntaxStage::Parsed {
            words,
            morphology_options: morphology_options.with_trace_options(TraceOptions::disabled()),
            parse,
        },
    }))
}

#[requires(diagnostic_terminal_width > 0)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn render_gentufa(
    input: &GentufaInput,
    color_policy: CliColorPolicy,
    diagnostic_detail: DiagnosticDetailMode,
    glyphs: GlyphStyle,
    place_notation: PlaceNotation,
    diagnostic_terminal_width: usize,
    trace: CliTrace,
    stdin_text: Option<&str>,
    limits: Option<&ToolExecutionLimits>,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<GentufaRendered> {
    let render_limits = tool_render_limits(limits);
    validate_gentufa_options(input, glyphs)?;
    let analysis =
        analyze_gentufa_input(input, color_policy.stderr, trace, stdin_text, cancellation)?;
    let data!(GentufaAnalysis {
        source,
        source_label,
        trace_stderr,
        diagnostics,
        syntax,
    }) = analysis.into_data();
    let text = source.text();
    let mut diagnostics = diagnostics;
    let (words, morphology_options, parse) = match syntax {
        GentufaSyntaxStage::MorphologyFailed => {
            let stderr_scope = jbotci_output::budget::TextScope::new(render_limits.text);
            let mut stderr = stderr_scope.buffer_with(&trace_stderr);
            stderr.push_str(&render_source_diagnostics_with_limit(
                &source_label,
                &source,
                &diagnostics,
                color_policy.stderr,
                diagnostic_detail,
                glyphs,
                diagnostic_terminal_width,
                render_limits.text,
            )?);
            let stderr = stderr_scope.finish(stderr.into_piece())?;
            return Ok(new!(GentufaRendered {
                status: CliStatus::Failure,
                output: None,
                stderr,
            }));
        }
        GentufaSyntaxStage::Parsed {
            words,
            morphology_options,
            parse,
        } => (words, morphology_options, parse),
    };
    let phoneme_options = phoneme_render_options(
        input.mark_stress,
        input.mark_glides,
        glyphs,
        input.orthography,
    );
    // A valid (non-recovered) parse can still carry warnings (e.g. experimental
    // syntax). They are advisory, not errors, so the command stays successful,
    // but the warnings must still reach stderr just like on the recovered path.
    // Both arms fold their syntax diagnostics into the same accumulator, seeded
    // with the morphology diagnostics.
    let generated_model = match parse.into_data() {
        data!(SyntaxRecoveryParse::Valid { parse }) => {
            let parsed = parse.into_data();
            diagnostics.extend(parsed.warnings.iter().map(|warning| {
                warning.to_indexed_diagnostic(Some(SourceId(source_label.clone())), &source)
            }));
            parsed.parse_tree
        }
        data!(SyntaxRecoveryParse::Recovered { parse }) => {
            let output = render_recovered_gentufa_output(
                &parse,
                text,
                words.as_slice(),
                input,
                color_policy.stdout,
                glyphs,
                place_notation,
                phoneme_options,
                limits,
                cancellation,
            )?;
            let parsed = parse.into_data();
            diagnostics.extend(parsed.errors.iter().map(|error| {
                error.to_indexed_diagnostic(Some(SourceId(source_label.clone())), &source)
            }));
            diagnostics.extend(parsed.warnings.iter().map(|warning| {
                warning.to_indexed_diagnostic(Some(SourceId(source_label.clone())), &source)
            }));
            let stderr_scope = jbotci_output::budget::TextScope::new(render_limits.text);
            let mut stderr = stderr_scope.buffer_with(&trace_stderr);
            stderr.push_str(&render_source_diagnostics_with_limit(
                &source_label,
                &source,
                &diagnostics,
                color_policy.stderr,
                diagnostic_detail,
                glyphs,
                diagnostic_terminal_width,
                render_limits.text,
            )?);
            let stderr = stderr_scope.finish(stderr.into_piece())?;
            return Ok(new!(GentufaRendered {
                status: CliStatus::Failure,
                output: Some(output),
                stderr,
            }));
        }
        data!(SyntaxRecoveryParse::InvalidPreparedTokenOrder { error }) => {
            return Err(error.into());
        }
        data!(SyntaxRecoveryParse::Interrupted) => {
            return Err(jbotci_interrupt::Interrupted.into());
        }
    };
    let stderr_scope = jbotci_output::budget::TextScope::new(render_limits.text);
    let mut stderr = stderr_scope.buffer_with(&trace_stderr);
    stderr.push_str(&render_source_diagnostics_with_limit(
        &source_label,
        &source,
        &diagnostics,
        color_policy.stderr,
        diagnostic_detail,
        glyphs,
        diagnostic_terminal_width,
        render_limits.text,
    )?);
    let mut stdout = OutputBudget::new(render_limits.text).writer();
    if input.show_defs {
        let definitions = render_dictionary_definitions_with_limits(
            words.as_slice(),
            if matches!(
                input.format,
                GentufaFormat::MeksoGfm | GentufaFormat::MeksoMathml
            ) {
                false
            } else {
                color_policy.stdout
            },
            glyphs,
            place_notation,
            limits,
        )?;
        match input.format {
            // The definitions are text of the same document as the sentence,
            // so they take the same escaping as its words.
            GentufaFormat::MeksoGfm if !definitions.is_empty() => {
                jbotci_output::mekso::append_mekso_markdown_prose(&definitions, &mut stdout)?;
                writeln!(stdout)?;
            }
            GentufaFormat::MeksoMathml if !definitions.is_empty() => {
                jbotci_output::mekso::append_mekso_html_prose(&definitions, &mut stdout)?;
                writeln!(stdout)?;
            }
            GentufaFormat::MeksoGfm | GentufaFormat::MeksoMathml => {}
            _ => stdout.write_all(definitions.as_bytes())?,
        }
    }
    match input.format {
        GentufaFormat::Blocks => {
            let output_type = resolve_gentufa_blocks_output_type(input)?;
            let options = gentufa_blocks_projection_options(input, phoneme_options);
            let surface = jbotci_output::SourceSurface::new_or_latin(
                text,
                options.blocks.orthography,
                &morphology_options,
                options.blocks.phonemes,
            )
            .map_err(|_| interruptible_output_error(jbotci_output::OutputError::Interrupted))?;
            let layout = generated_model_gentufa_blocks_projection(
                &generated_model,
                &surface,
                words.as_slice(),
                &options,
                cancellation,
            )
            .map_err(interruptible_output_error)?
            .into_blocks_layout();
            let output = render_gentufa_blocks_output(
                &layout,
                input.show_glosses,
                input.orthography,
                output_type,
                GENERATED_BLOCKS_TITLE,
                limits,
                cancellation,
            )?;
            let stderr = stderr_scope.finish(stderr.into_piece())?;
            return Ok(new!(GentufaRendered {
                status: CliStatus::Success,
                output: Some(output),
                stderr,
            }));
        }
        GentufaFormat::MeksoGfm | GentufaFormat::MeksoMathml => {
            let options = gentufa_bracket_render_options(input, false, glyphs, phoneme_options);
            let document = jbotci_output::mekso::project_mekso(
                &generated_model,
                text,
                options,
                render_limits.text,
                cancellation,
            )
            .map_err(interruptible_output_error)?;
            let empty = document.runs.is_empty();
            append_mekso_document(&document, input, &mut stdout)?;
            if empty {
                write!(stdout, "{EMPTY_TEXT_RENDERING}")?;
            }
            writeln!(stdout)?;
        }
        GentufaFormat::Brackets | GentufaFormat::Plain => {
            let layout = input
                .format
                .text_layout()
                .expect("brackets and plain formats have a text layout");
            let options =
                gentufa_bracket_render_options(input, color_policy.stdout, glyphs, phoneme_options);
            let rendered = pretty_generated_model_text_with_limit(
                &generated_model,
                text,
                layout,
                options,
                render_limits.text,
                cancellation,
            )
            .map_err(interruptible_output_error)?;
            writeln!(stdout, "{}", visible_bracket_rendering(&rendered))?;
        }
        GentufaFormat::Raw => {
            write_debug_output(&mut stdout, &generated_model, input.indent)?;
        }
        GentufaFormat::Tree => {
            let tree_options = TreeRenderOptions {
                color: color_policy.stdout,
                indent: input.indent.unwrap_or_default(),
                phonemes: phoneme_options,
                glyphs,
                show_spans: input.show_spans,
                show_refs: input.show_refs,
                place_notation,
                decompose_lujvo: input.decompose_lujvo,
                show_elided: input.show_elided,
                orthography: input.orthography.into(),
            };
            let rendered = pretty_generated_model_tree_with_limit(
                &generated_model,
                text,
                tree_options,
                render_limits.text,
                cancellation,
            )
            .map_err(interruptible_output_error)?;
            writeln!(stdout, "{rendered}")?;
        }
        GentufaFormat::Json => {
            let rendered = compact_generated_model_json_string_with_limits(
                &generated_model,
                JsonRenderOptions {
                    indent: input.indent.unwrap_or_default(),
                    phonemes: phoneme_options,
                    show_elided: input.show_elided,
                    color: color_policy.stdout,
                },
                render_limits.text,
                render_limits.projection,
            )?;
            writeln!(stdout, "{rendered}")?;
        }
    }
    let output = stdout.into_bytes();
    let stderr = stderr_scope.finish(stderr.into_piece())?;
    Ok(new!(GentufaRendered {
        status: CliStatus::Success,
        output: Some(output),
        stderr,
    }))
}

/// Writes the mekso document in the notation that the format names.
#[requires(matches!(input.format, GentufaFormat::MeksoGfm | GentufaFormat::MeksoMathml))]
#[ensures(true)]
fn append_mekso_document(
    document: &jbotci_output::mekso::MeksoDocument,
    input: &GentufaInput,
    output: &mut impl Write,
) -> std::io::Result<()> {
    if input.format == GentufaFormat::MeksoMathml {
        jbotci_output::mekso::append_mekso_mathml(
            document,
            input.indent.unwrap_or_default(),
            output,
        )
    } else {
        jbotci_output::mekso::append_mekso_markdown_with_ascii(document, input.ascii, output)
    }
}

#[requires(!recovered.errors.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
#[ensures(ret.as_ref().is_ok_and(|bytes| !bytes.is_empty()) || ret.is_err())]
fn render_recovered_gentufa_output(
    recovered: &jbotci_syntax::RecoveredSyntaxParse,
    source: &str,
    words: &[WordLike],
    input: &GentufaInput,
    color: bool,
    glyphs: GlyphStyle,
    place_notation: PlaceNotation,
    phonemes: PhonemeRenderOptions,
    limits: Option<&ToolExecutionLimits>,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<Vec<u8>> {
    let render_limits = tool_render_limits(limits);
    let rendered = match input.format {
        GentufaFormat::Blocks => {
            let output_type = resolve_gentufa_blocks_output_type(input)?;
            let layout = recovered_gentufa_blocks_projection(
                recovered,
                source,
                words,
                &gentufa_blocks_projection_options(input, phonemes),
            )
            .into_blocks_layout();
            return render_gentufa_blocks_output(
                &layout,
                input.show_glosses,
                input.orthography,
                output_type,
                RECOVERED_BLOCKS_TITLE,
                limits,
                cancellation,
            );
        }
        GentufaFormat::MeksoGfm | GentufaFormat::MeksoMathml => {
            let options = gentufa_bracket_render_options(input, false, glyphs, phonemes);
            let document = jbotci_output::mekso::project_recovered_mekso(
                recovered,
                source,
                options,
                render_limits.text,
                cancellation,
            )
            .map_err(interruptible_output_error)?;
            let empty = document.runs.is_empty();
            let mut output = OutputBudget::new(render_limits.text).writer();
            append_mekso_document(&document, input, &mut output)?;
            if empty {
                write!(output, "{EMPTY_TEXT_RENDERING}")?;
            }
            writeln!(output)?;
            output.into_string().expect("mekso output is UTF-8")
        }
        GentufaFormat::Brackets | GentufaFormat::Plain => {
            let layout = input
                .format
                .text_layout()
                .expect("brackets and plain formats have a text layout");
            let options = gentufa_bracket_render_options(input, color, glyphs, phonemes);
            let rendered = pretty_recovered_syntax_text_with_limit(
                recovered,
                source,
                layout,
                options,
                render_limits.text,
                cancellation,
            )
            .map_err(interruptible_output_error)?;
            bounded_format(
                format_args!("{}\n", visible_bracket_rendering(&rendered)),
                render_limits.text,
            )?
        }
        GentufaFormat::Raw => {
            pretty_recovered_syntax_raw_with_limit(recovered, input.indent, render_limits.text)?
        }
        GentufaFormat::Tree => {
            let rendered = pretty_recovered_syntax_tree_with_limit(
                recovered,
                source,
                TreeRenderOptions {
                    color,
                    indent: input.indent.unwrap_or_default(),
                    phonemes,
                    glyphs,
                    show_spans: input.show_spans,
                    show_refs: input.show_refs,
                    place_notation,
                    decompose_lujvo: input.decompose_lujvo,
                    show_elided: input.show_elided,
                    orthography: input.orthography.into(),
                },
                render_limits.text,
            )?;
            bounded_format(format_args!("{rendered}\n"), render_limits.text)?
        }
        GentufaFormat::Json => {
            let rendered = compact_recovered_syntax_json_string_with_limits(
                recovered,
                JsonRenderOptions {
                    indent: input.indent.unwrap_or_default(),
                    phonemes,
                    show_elided: input.show_elided,
                    color,
                },
                render_limits.text,
                render_limits.projection,
            )?;
            bounded_format(format_args!("{rendered}\n"), render_limits.text)?
        }
    };
    Ok(rendered.into_bytes())
}

#[requires(true)]
#[ensures(ret.color == color && ret.decompose_lujvo == input.decompose_lujvo && ret.show_elided == input.show_elided && !ret.insert_hair_space)]
fn gentufa_bracket_render_options(
    input: &GentufaInput,
    color: bool,
    glyphs: GlyphStyle,
    phonemes: PhonemeRenderOptions,
) -> BracketRenderOptions {
    BracketRenderOptions {
        color,
        phonemes,
        orthography: input.orthography.into(),
        glyphs,
        decompose_lujvo: input.decompose_lujvo,
        insert_hair_space: false,
        show_elided: input.show_elided,
    }
}

/// The CLI's blocks share the web's dictionary-backed projection. The
/// orthography and the phonemes follow the CLI's flags.
#[requires(true)]
#[ensures(ret.blocks.show_elided == input.show_elided)]
#[ensures(ret.show_compounds == input.show_compounds)]
fn gentufa_blocks_projection_options(
    input: &GentufaInput,
    phonemes: PhonemeRenderOptions,
) -> GentufaBlocksProjectionOptions {
    GentufaBlocksProjectionOptions {
        blocks: GentufaBlockOptions {
            orthography: input.orthography.into(),
            show_elided: input.show_elided,
            phonemes,
        },
        show_compounds: input.show_compounds,
    }
}

#[requires(!title.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|output| !output.is_empty()) || ret.is_err())]
fn render_gentufa_blocks_output<Tooltip, ReferenceTooltip>(
    layout: &jbotci_gentufa::GentufaBlocksLayout<Tooltip, ReferenceTooltip>,
    show_glosses: bool,
    orthography: Orthography,
    output_type: GentufaImageOutputType,
    title: &str,
    limits: Option<&ToolExecutionLimits>,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<Vec<u8>> {
    let svg_options = GentufaSvgOptions {
        show_glosses,
        orthography: orthography.into(),
        title: title.to_owned(),
    };
    let fonts = EmbeddedGentufaFonts::get();
    if let Some(limits) = limits {
        return match output_type {
            GentufaImageOutputType::Svg => {
                Ok(jbotci_gentufa::render_gentufa_blocks_svg_with_limits(
                    layout,
                    &svg_options,
                    fonts,
                    limits.diagram,
                    cancellation,
                )
                .map_err(interruptible_export_error)?
                .into_bytes())
            }
            GentufaImageOutputType::Png => {
                Ok(jbotci_gentufa::render_gentufa_blocks_png_with_limits(
                    layout,
                    &GentufaPngOptions::default().with_data(data! { svg: svg_options }),
                    fonts,
                    limits.diagram,
                    cancellation,
                )
                .map_err(interruptible_export_error)?)
            }
        };
    }
    match output_type {
        GentufaImageOutputType::Svg => {
            Ok(render_gentufa_blocks_svg(&layout, &svg_options, fonts)?.into_bytes())
        }
        GentufaImageOutputType::Png => Ok(render_gentufa_blocks_png(
            &layout,
            &GentufaPngOptions::default().with_data(data! { svg: svg_options }),
            fonts,
        )?),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jbotci_web_core::{
        GentufaBlocksLayout, GentufaWebOptions, GentufaWebRequest, GentufaWebResult,
        parse_gentufa_indexed_for_web,
    };

    /// The layout the CLI renders for `args`, produced by the CLI's own parse
    /// pipeline and option resolution exactly as `render_gentufa` does it.
    #[requires(!args.is_empty())]
    #[ensures(true)]
    fn cli_blocks_layout(args: &[&str]) -> GentufaBlocksLayout {
        let cli = Cli::try_parse_from(args).expect("CLI args parse");
        let Command::Gentufa(input) = cli.command else {
            panic!("gentufa command");
        };
        validate_gentufa_options(&input, GlyphStyle::Unicode).expect("blocks options validate");
        let trace = input.trace_config().expect("trace controls validate");
        let analysis = analyze_gentufa_input(
            &input,
            false,
            trace,
            None,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("analysis");
        let data!(GentufaAnalysis { source, syntax, .. }) = analysis.into_data();
        let text = source.text();
        let GentufaSyntaxStage::Parsed {
            words,
            morphology_options,
            parse,
        } = syntax
        else {
            panic!("morphology succeeds for {args:?}");
        };
        let phonemes = phoneme_render_options(
            input.mark_stress,
            input.mark_glides,
            GlyphStyle::Unicode,
            input.orthography,
        );
        let options = gentufa_blocks_projection_options(&input, phonemes);
        match parse.into_data() {
            data!(SyntaxRecoveryParse::Valid { parse }) => {
                let surface = jbotci_output::SourceSurface::new_or_latin(
                    text,
                    options.blocks.orthography,
                    &morphology_options,
                    options.blocks.phonemes,
                )
                .expect("an uncancelled surface");
                generated_model_gentufa_blocks_projection(
                    &parse.parse_tree,
                    &surface,
                    &words,
                    &options,
                    &jbotci_interrupt::CancellationToken::never(),
                )
                .expect("valid projection")
                .into_blocks_layout()
            }
            data!(SyntaxRecoveryParse::Recovered { parse }) => {
                recovered_gentufa_blocks_projection(&parse, text, &words, &options)
                    .into_blocks_layout()
            }
            data!(SyntaxRecoveryParse::InvalidPreparedTokenOrder { error }) => panic!("{error}"),
            data!(SyntaxRecoveryParse::Interrupted) => {
                panic!("cli layout fixtures are not cancelled")
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn blocks_layout_matches_the_web_projection_for_identical_options() {
        // Valid inputs with and without attested compounds, then recovered inputs
        // whose error regions must stay compound barriers on both surfaces.
        for (source, has_compound) in [
            ("mi pa moi klama", true),
            ("mi klama", false),
            ("la pa da cu klama .i ri tavla", true),
            ("ba pu mi ku i do", true),
            ("mi ku i do ku i mi klama", false),
        ] {
            for show_elided in [false, true] {
                for show_compounds in [false, true] {
                    let mut args = vec!["jbotci", "gentufa", "--format", "blocks"];
                    if show_elided {
                        args.push("--show-elided");
                    }
                    if !show_compounds {
                        args.push("--no-compounds");
                    }
                    args.push(source);
                    let cli = cli_blocks_layout(&args);
                    let request = GentufaWebRequest {
                        text: source.to_owned(),
                        options: GentufaWebOptions {
                            show_elided,
                            show_compounds,
                            ..GentufaWebOptions::default()
                        },
                    };
                    let GentufaWebResult::Success(web) = parse_gentufa_indexed_for_web(
                        &jbotci_source::IndexedSource::borrowed(&request.text),
                        &request.options,
                    ) else {
                        panic!("web projection succeeds for {source}");
                    };
                    let context =
                        format!("{source} elided={show_elided} compounds={show_compounds}");
                    assert_eq!(cli, web.blocks_layout, "{context}");
                    assert_eq!(
                        cli.blocks.iter().any(|block| block.compound_kind.is_some()),
                        has_compound && show_compounds,
                        "{context}"
                    );
                    assert_eq!(
                        cli.blocks.iter().any(|block| block.role.is_elided()),
                        show_elided,
                        "{context}"
                    );
                }
            }
        }
    }
}
