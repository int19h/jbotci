use super::*;

#[requires(true)]
#[ensures(true)]
pub fn main_entry() -> ExitCode {
    match run() {
        Ok(CliStatus::Success) => ExitCode::SUCCESS,
        Ok(CliStatus::Failure) => ExitCode::FAILURE,
        Ok(CliStatus::ValidMissing) => ExitCode::from(10),
        Ok(CliStatus::InvalidInput) => ExitCode::from(11),
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "jbotci: {error}");
            ExitCode::FAILURE
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn run() -> Result<CliStatus> {
    let cli = Cli::parse();
    if matches!(&cli.command, Command::Lsp { .. }) {
        if cli.benchmark.is_some() {
            bail!("`--benchmark` is not supported with lsp");
        }
        super::lsp::run()?;
        return Ok(CliStatus::Success);
    }
    suppress_llama_logs_for_cli();
    if matches!(&cli.command, Command::Mcp) {
        if cli.benchmark.is_some() {
            bail!("`--benchmark` is not supported with mcp");
        }
        super::mcp::stdio::run()?;
        return Ok(CliStatus::Success);
    }
    let color_policy = CliColorPolicy {
        stdout: stream_supports_ansi_color(concolor::Stream::Stdout),
        stderr: stream_supports_ansi_color(concolor::Stream::Stderr),
    };
    let output_terminal_width = stdout_terminal_width();
    let diagnostic_terminal_width = stderr_terminal_width();
    let mut stdout = std::io::stdout();
    let mut stderr = std::io::stderr();
    if stdout.is_terminal() {
        validate_terminal_stdout(&cli.command)?;
    }
    let progress_policy = CliProgressPolicy::embedding_setup(stderr.is_terminal());
    run_cli_with_color_policy_and_terminal_widths_and_progress(
        cli,
        &mut stdout,
        &mut stderr,
        color_policy,
        diagnostic_terminal_width,
        output_terminal_width,
        progress_policy,
    )
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub(super) fn run_cli<WOut: Write, WErr: Write>(
    cli: Cli,
    stdout: &mut WOut,
    stderr: &mut WErr,
    color_enabled: bool,
) -> Result<CliStatus> {
    run_cli_with_color_policy(cli, stdout, stderr, CliColorPolicy::same(color_enabled))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn run_cli_with_color_policy<WOut: Write, WErr: Write>(
    cli: Cli,
    stdout: &mut WOut,
    stderr: &mut WErr,
    color_policy: CliColorPolicy,
) -> Result<CliStatus> {
    run_cli_with_color_policy_and_width(
        cli,
        stdout,
        stderr,
        color_policy,
        DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
    )
}

#[requires(diagnostic_terminal_width > 0)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub(super) fn run_cli_with_color_policy_and_width<WOut: Write, WErr: Write>(
    cli: Cli,
    stdout: &mut WOut,
    stderr: &mut WErr,
    color_policy: CliColorPolicy,
    diagnostic_terminal_width: usize,
) -> Result<CliStatus> {
    run_cli_with_color_policy_and_terminal_widths(
        cli,
        stdout,
        stderr,
        color_policy,
        diagnostic_terminal_width,
        None,
    )
}

#[requires(diagnostic_terminal_width > 0)]
#[requires(output_terminal_width.is_none_or(|width| width > 0))]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn run_cli_with_color_policy_and_terminal_widths<WOut: Write, WErr: Write>(
    cli: Cli,
    stdout: &mut WOut,
    stderr: &mut WErr,
    color_policy: CliColorPolicy,
    diagnostic_terminal_width: usize,
    output_terminal_width: Option<usize>,
) -> Result<CliStatus> {
    run_cli_with_color_policy_and_terminal_widths_and_progress(
        cli,
        stdout,
        stderr,
        color_policy,
        diagnostic_terminal_width,
        output_terminal_width,
        CliProgressPolicy::disabled(),
    )
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn validate_terminal_stdout(command: &Command) -> Result<()> {
    if let Command::Gentufa(input) = command
        && !input.trace_list
        && input.format == GentufaFormat::Blocks
        && input.output_file.is_none()
        && resolve_gentufa_blocks_output_type(input)? == GentufaImageOutputType::Png
    {
        bail!("PNG output requires a file or pipe. Use -o FILE.png.");
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn resolve_cli_color_policy(
    color_policy: CliColorPolicy,
    command: &Command,
    choice: concolor_clap::ColorChoice,
) -> CliColorPolicy {
    let output_to_file = matches!(
        command,
        Command::Gentufa(input) if !input.trace_list && input.output_file.is_some()
    );
    color_policy
        .for_result_file(output_to_file)
        .with_choice(choice)
}

#[allow(clippy::too_many_arguments)]
#[requires(diagnostic_terminal_width > 0)]
#[requires(output_terminal_width.is_none_or(|width| width > 0))]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn run_cli_with_color_policy_and_terminal_widths_and_progress<WOut: Write, WErr: Write>(
    cli: Cli,
    stdout: &mut WOut,
    stderr: &mut WErr,
    color_policy: CliColorPolicy,
    diagnostic_terminal_width: usize,
    output_terminal_width: Option<usize>,
    progress_policy: CliProgressPolicy,
) -> Result<CliStatus> {
    let color_policy = resolve_cli_color_policy(color_policy, &cli.command, cli.color);
    if let Some(iterations) = cli.benchmark {
        return run_cli_benchmark(
            cli.command,
            iterations,
            stdout,
            stderr,
            color_policy,
            diagnostic_terminal_width,
            output_terminal_width,
        );
    }
    run_cli_command(
        cli.command,
        stdout,
        stderr,
        color_policy,
        diagnostic_terminal_width,
        output_terminal_width,
        progress_policy,
        None,
    )
}

/// Run one parsed command with `stdin_text` instead of the process stdin.
///
/// The caller passes no positional text, so the source label is `<stdin>`.
#[requires(diagnostic_terminal_width > 0)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub(super) fn run_cli_with_stdin_text<WOut: Write, WErr: Write>(
    cli: Cli,
    stdout: &mut WOut,
    stderr: &mut WErr,
    color_policy: CliColorPolicy,
    diagnostic_terminal_width: usize,
    stdin_text: &str,
) -> Result<CliStatus> {
    let color_policy = resolve_cli_color_policy(color_policy, &cli.command, cli.color);
    run_cli_command(
        cli.command,
        stdout,
        stderr,
        color_policy,
        diagnostic_terminal_width,
        None,
        CliProgressPolicy::disabled(),
        Some(stdin_text),
    )
}

#[allow(clippy::too_many_arguments)]
#[requires(diagnostic_terminal_width > 0)]
#[requires(output_terminal_width.is_none_or(|width| width > 0))]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn run_cli_benchmark<WOut: Write, WErr: Write>(
    command: Command,
    iterations: NonZeroUsize,
    stdout: &mut WOut,
    stderr: &mut WErr,
    color_policy: CliColorPolicy,
    diagnostic_terminal_width: usize,
    output_terminal_width: Option<usize>,
) -> Result<CliStatus> {
    validate_benchmark_command(&command)?;
    let stdin_text = benchmark_stdin_text(&command)?;
    let mut measurement = BenchmarkMeasurement::start(iterations);
    for _ in 0..iterations.get() {
        let iteration_start = std::time::Instant::now();
        let status = run_cli_command(
            command.clone(),
            stdout,
            stderr,
            color_policy,
            diagnostic_terminal_width,
            output_terminal_width,
            CliProgressPolicy::disabled(),
            stdin_text.as_deref(),
        )?;
        measurement.record_iteration(iteration_start.elapsed(), status);
    }
    let report = measurement.finish();
    stderr.write_all(report.render().as_bytes())?;
    Ok(report.final_status())
}

#[allow(clippy::too_many_arguments)]
#[requires(diagnostic_terminal_width > 0)]
#[requires(output_terminal_width.is_none_or(|width| width > 0))]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn run_cli_command<WOut: Write, WErr: Write>(
    command: Command,
    stdout: &mut WOut,
    stderr: &mut WErr,
    color_policy: CliColorPolicy,
    diagnostic_terminal_width: usize,
    output_terminal_width: Option<usize>,
    progress_policy: CliProgressPolicy,
    stdin_text: Option<&str>,
) -> Result<CliStatus> {
    run_cli_command_with_tool_context(
        command,
        stdout,
        stderr,
        color_policy,
        diagnostic_terminal_width,
        output_terminal_width,
        progress_policy,
        stdin_text,
        None,
        None,
        true,
        false,
        PlaceNotation::Display,
        &jbotci_interrupt::CancellationToken::never(),
    )
}

#[allow(clippy::too_many_arguments)]
#[requires(diagnostic_terminal_width > 0)]
#[requires(output_terminal_width.is_none_or(|width| width > 0))]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub(super) fn run_cli_command_with_tool_context<WOut: Write, WErr: Write>(
    command: Command,
    stdout: &mut WOut,
    stderr: &mut WErr,
    color_policy: CliColorPolicy,
    diagnostic_terminal_width: usize,
    output_terminal_width: Option<usize>,
    progress_policy: CliProgressPolicy,
    stdin_text: Option<&str>,
    mut tool_context: Option<&mut ToolExecutionContext<'_>>,
    limits: Option<&ToolExecutionLimits>,
    show_embedding_setup_hint: bool,
    propagate_embedding_errors: bool,
    place_notation: PlaceNotation,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<CliStatus> {
    // Commands whose own loops are bounded by a result cap still refuse to
    // start after the flag is set. Morphology, syntax, and rendering read the
    // same flag inside their loops.
    if cancellation.is_cancelled() {
        return Err(jbotci_interrupt::Interrupted.into());
    }
    match command {
        Command::Vlasei(input) => run_vlasei(
            input,
            stdout,
            stderr,
            color_policy,
            diagnostic_terminal_width,
            stdin_text,
            limits,
            cancellation,
        ),
        Command::Vlatai(input) => run_vlatai(
            input,
            stdout,
            color_policy,
            diagnostic_terminal_width,
            cancellation,
        ),
        Command::Gentufa(input) => {
            let glyphs = cli_glyph_style(input.ascii);
            let diagnostic_detail = cli_diagnostic_detail(input.detailed_errors);
            let trace = input.trace_config()?;
            if input.trace_list {
                trace.write_filter_list(stdout)?;
                return Ok(CliStatus::Success);
            }
            run_gentufa(
                input,
                stdout,
                stderr,
                color_policy,
                diagnostic_detail,
                glyphs,
                place_notation,
                diagnostic_terminal_width,
                trace,
                stdin_text,
                limits,
                cancellation,
            )
        }
        Command::Vlacku(input) => {
            let glyphs = cli_glyph_style(input.ascii);
            run_vlacku(
                input,
                stdout,
                stderr,
                color_policy.stdout,
                glyphs,
                place_notation,
                output_terminal_width,
                tool_context.as_deref_mut(),
                limits,
                show_embedding_setup_hint,
                propagate_embedding_errors,
                cancellation,
            )
        }
        Command::Jvozba(input) => {
            run_jvozba(input, stdout, color_policy.stdout, limits, cancellation)
        }
        Command::Gimfihi(input) => run_gimfihi(input, stdout, limits, cancellation),
        Command::Cukta(input) => run_cukta(
            input,
            stdout,
            stderr,
            tool_context.as_deref_mut(),
            limits,
            show_embedding_setup_hint,
            propagate_embedding_errors,
        ),
        Command::Setup(input) => run_setup(input, stdout, progress_policy),
        Command::Lsp { .. } => bail!("lsp requires the process standard input/output streams"),
        Command::Mcp => bail!("mcp requires the process standard input/output streams"),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn validate_benchmark_command(command: &Command) -> Result<()> {
    if command_supports_benchmark(command) {
        Ok(())
    } else {
        bail!("`--benchmark` is only supported with vlasei, gentufa, vlacku, and cukta")
    }
}

#[requires(true)]
#[ensures(true)]
fn command_supports_benchmark(command: &Command) -> bool {
    matches!(
        command,
        Command::Vlasei(_) | Command::Gentufa(_) | Command::Vlacku(_) | Command::Cukta(_)
    )
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn benchmark_stdin_text(command: &Command) -> Result<Option<String>> {
    if benchmark_command_reads_stdin(command)? {
        read_text_input(None, &[], None).map(Some)
    } else {
        Ok(None)
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn benchmark_command_reads_stdin(command: &Command) -> Result<bool> {
    match command {
        Command::Vlasei(input)
            if !input.trace_list && input.file.is_none() && input.text.is_empty() =>
        {
            input.trace_config().map(|_| true)
        }
        Command::Gentufa(input)
            if !input.trace_list && input.file.is_none() && input.text.is_empty() =>
        {
            input.trace_config().map(|_| true)
        }
        _ => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    #[allow(unused_imports)]
    use bityzba::{ensures, new, requires};
    use jbotci_jvozba::JvozbaBuildLimits;
    use jbotci_output::budget::{ByteLimit, RenderLimits};

    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_strict_expansion_keeps_the_main_json_shape() {
        let cli = Cli::try_parse_from([
            "jbotci",
            "gentufa",
            "--format",
            "json",
            "--indent",
            "0",
            "--dialect",
            "((ko'oi -> lo mlatu ku))",
            "mi viska ko'oi",
        ])
        .expect("valid gentufa options");
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let cancellation = jbotci_interrupt::CancellationToken::trip_after_checks(1_000_000);
        let status = run_cli_command_with_tool_context(
            cli.command,
            &mut stdout,
            &mut stderr,
            CliColorPolicy::never(),
            DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            None,
            CliProgressPolicy::disabled(),
            None,
            None,
            None,
            true,
            false,
            PlaceNotation::Display,
            &cancellation,
        )
        .expect("strict gentufa output");
        assert_eq!(status, CliStatus::Success);
        assert!(stderr.is_empty(), "{}", String::from_utf8_lossy(&stderr));
        assert_eq!(
            stdout,
            include_bytes!("../tests/support/fixtures/gentufa-expanded-main.json"),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn trace_benchmark_stdin_follows_parsed_text() {
        for (command, filter, unavailable) in [
            ("gentufa", "--trace=doi", "--trace=GISMU"),
            ("vlasei", "--trace=CMAVO", "--trace=doi"),
        ] {
            for (args, reads_stdin) in [
                (["--trace", "doi"].as_slice(), false),
                (&[filter], true),
                (&["--trace-list"], false),
                (&[filter, "--file", "text.txt"], false),
            ] {
                let mut cli_args = vec!["jbotci", command, "--benchmark", "2"];
                cli_args.extend(args);
                let cli = Cli::try_parse_from(cli_args).expect("benchmark trace args parse");
                assert_eq!(
                    benchmark_command_reads_stdin(&cli.command).expect("valid trace"),
                    reads_stdin,
                    "{args:?}"
                );
            }
            let cli = Cli::try_parse_from(["jbotci", command, "--benchmark", "2", unavailable])
                .expect("benchmark filter syntax parses");
            let error =
                benchmark_stdin_text(&cli.command).expect_err("reject before reading stdin");
            assert!(error.to_string().contains("unavailable"));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlasei_raw_compact_probe_fits_between_printed_size_and_old_json_charge() {
        let stdin_text = format!("mi {} klama", "\u{0001}".repeat(1000));
        let cli = Cli::try_parse_from([
            "jbotci",
            "--color=never",
            "vlasei",
            "--format",
            "raw",
            "--indent",
            "0",
        ])
        .expect("vlasei CLI args parse");
        let mut unrestricted_stdout = Vec::new();
        let mut unrestricted_stderr = Vec::new();
        let status = run_cli_with_stdin_text(
            cli.clone(),
            &mut unrestricted_stdout,
            &mut unrestricted_stderr,
            CliColorPolicy::never(),
            DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            &stdin_text,
        )
        .expect("unrestricted vlasei raw run succeeds");
        assert_eq!(status, CliStatus::Failure);
        let printed_len = unrestricted_stdout.len();
        // Each U+0001 cost 6 bytes under the old JSON charge (6,000+ bytes) vs
        // 5 bytes under Rust Debug (`\u{1}`), so the printed output is strictly
        // smaller than the old JSON charge.
        assert!(printed_len < 6_000, "unexpected printed size {printed_len}");

        let limit = ByteLimit::new((printed_len + 6_000) / 2).expect("positive limit");
        let limits = ToolExecutionLimits {
            render: RenderLimits::new(limit, limit),
            entries: NonZeroUsize::new(8).expect("positive count"),
            jvozba: JvozbaBuildLimits::unlimited(),
            diagram: new!(struct jbotci_gentufa::GentufaRenderLimits {
                max_blocks: 64,
                max_columns: 64,
                max_pixels: 4_000_000,
                max_bytes: 4_000_000,
            }),
        };
        let mut bounded_stdout = Vec::new();
        let mut bounded_stderr = Vec::new();
        let bounded_status = run_cli_command_with_tool_context(
            cli.command.clone(),
            &mut bounded_stdout,
            &mut bounded_stderr,
            CliColorPolicy::never(),
            DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            None,
            CliProgressPolicy::disabled(),
            Some(&stdin_text),
            None,
            Some(&limits),
            false,
            false,
            PlaceNotation::Display,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("vlasei raw compact output must fit a limit between printed size and old charge");
        assert_eq!(bounded_status, CliStatus::Failure);
        assert_eq!(bounded_stdout, unrestricted_stdout);

        let too_small = ByteLimit::new(printed_len - 1).expect("positive smaller limit");
        let tight_limits = ToolExecutionLimits {
            render: RenderLimits::new(too_small, too_small),
            ..limits
        };
        let mut tight_stdout = Vec::new();
        let mut tight_stderr = Vec::new();
        let error = run_cli_command_with_tool_context(
            cli.command,
            &mut tight_stdout,
            &mut tight_stderr,
            CliColorPolicy::never(),
            DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            None,
            CliProgressPolicy::disabled(),
            Some(&stdin_text),
            None,
            Some(&tight_limits),
            false,
            false,
            PlaceNotation::Display,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect_err("a limit below the printed raw output must fail");
        assert!(
            error
                .downcast_ref::<jbotci_output::OutputError>()
                .is_some_and(|err| matches!(err, jbotci_output::OutputError::Limit { .. })),
            "expected OutputError::Limit, got: {error:?}"
        );
    }
}
