// The LSP moves immutable generated syntax snapshots across the analysis worker
// boundary. Proving their recursive generated model is `Send + Sync` requires
// the same kind of deep auto-trait traversal as generating that model itself.
#![recursion_limit = "2048"]

use jbotci_output::Indentation;
use jbotci_output::PlaceNotation;
use jbotci_output::budget::{ByteLimit, OutputBudget, RenderLimits, bounded_format};
use jbotci_output::{
    TextLayout, compact_generated_model_json_string_with_limits,
    compact_morphology_json_string_with_limits,
    compact_recovered_morphology_json_string_with_limits,
    compact_recovered_syntax_json_string_with_limits, pretty_generated_model_text_with_limit,
    pretty_generated_model_tree_with_limit, pretty_morphology_brackets_with_limit,
    pretty_morphology_tree_with_limit, pretty_recovered_morphology_brackets_with_limit,
    pretty_recovered_morphology_raw_with_limit, pretty_recovered_morphology_tree_with_limit,
    pretty_recovered_syntax_raw_with_limit, pretty_recovered_syntax_text_with_limit,
    pretty_recovered_syntax_tree_with_limit, render_indexed_diagnostics_with_limit,
};

#[requires(true)]
#[ensures(true)]
fn tool_render_limits(limits: Option<&ToolExecutionLimits>) -> RenderLimits {
    limits.map(|limits| limits.render).unwrap_or_else(|| {
        let unlimited = ByteLimit::new(usize::MAX).expect("positive unlimited limit");
        RenderLimits::new(unlimited, unlimited)
    })
}

mod benchmark;
mod cli;
mod commands;
mod lsp;
pub mod mcp;
mod output;
mod tool;

/// Help for `--dialect`, shared by every command that takes it.
static DIALECT_HELP: jbotci_process_table::ProcessTable<String> =
    jbotci_process_table::ProcessTable::new(|| {
        let mut help = String::from(
            "Dialect to use. Give a builtin dialect name, such as cbm or ce-ki-tau. You can also give a formula in parentheses, such as (cbm ce-ki-tau). A formula combines dialect names. In a formula, +NAME turns on one grammar feature, such as (+na-joik). ",
        );
        help.push_str("The grammar features are ");
        for (index, feature) in jbotci_dialect::DialectFeature::all().iter().enumerate() {
            if index > 0 {
                help.push_str(
                    if index + 1 == jbotci_dialect::DialectFeature::all().len() {
                        " and "
                    } else {
                        ", "
                    },
                );
            }
            help.push_str(feature.name());
        }
        help.push_str(". ");
        for feature in jbotci_dialect::DialectFeature::all() {
            help.push_str(feature.description());
            help.push(' ');
        }
        help.push_str("Omit the option for standard Lojban.");
        help
    });

#[cfg(test)]
mod windows_stack;

pub use cli::main_entry;
use cli::run_cli_command_with_tool_context;
use commands::*;
use output::*;
pub use tool::*;

#[doc(hidden)]
pub mod test_harness {
    pub use super::commands::VlackuRenderOptions;
    pub use super::{
        Cli, CliCollisionScope, CliColorPolicy, CliGlideMark, CliPlaces, CliStatus, CliStressMark,
        CliTracePhase, CliUsePrecomputed, Command, CuktaCliFormat, CuktaInput, GentufaFormat,
        GentufaImageOutputType, GentufaInput, GimfihiCliFormat, GimfihiCliNormalizer,
        GimfihiCliScorer, GimfihiInput, GimfihiSourceWordKind, JvozbaInput, SetupInput,
        ToolAlineNormalizer, ToolAlineSaliences, ToolCollisionScope, ToolCuktaFormat,
        ToolCuktaMode, ToolCuktaRequest, ToolExecutionContext, ToolGimfihiFormat,
        ToolGimfihiRequest, ToolGimfihiScorer, ToolGimfihiSource, ToolJvozbaMode, ToolJvozbaPart,
        ToolJvozbaPartKind, ToolJvozbaRequest, ToolStatus, ToolVlackuMode, ToolVlackuRequest,
        VlackuInput, VlaseiFormat, VlaseiInput, VlataiFormat, VlataiInput,
        run_tool_cukta_with_context, run_tool_gimfihi, run_tool_jvozba, run_tool_vlacku,
        run_tool_vlacku_with_context,
    };
    pub use bityzba::{ensures, invariant, new, requires};
    pub use clap::{CommandFactory, Parser};
    pub use jbotci_diagnostics::{TraceLevel, TraceOptions, TracePhase};
    pub use jbotci_gimfihi::{GimfihiOutput, GimfihiScorer, GimfihiSourceInput};
    pub use jbotci_jvozba::JvozbaInput as JvozbaSourceInput;
    pub use jbotci_output::{DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH, GlyphStyle};
    pub use jbotci_phonetic::{AlineParameters, AlineSaliences};
    pub use jbotci_search::vlacku::{
        VlackuAuthor, VlackuCard, VlackuOutcome, VlackuRequest, VlackuSearchOutput,
    };
    pub use std::fs;
    pub use std::num::NonZeroUsize;
    pub use std::path::PathBuf;

    #[requires(true)]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    pub fn run_cli<WOut: std::io::Write, WErr: std::io::Write>(
        cli: Cli,
        stdout: &mut WOut,
        stderr: &mut WErr,
        color_enabled: bool,
    ) -> anyhow::Result<CliStatus> {
        super::cli::run_cli(cli, stdout, stderr, color_enabled)
    }

    #[requires(diagnostic_terminal_width > 0)]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    pub fn run_cli_with_color_policy_and_width<WOut: std::io::Write, WErr: std::io::Write>(
        cli: Cli,
        stdout: &mut WOut,
        stderr: &mut WErr,
        color_policy: CliColorPolicy,
        diagnostic_terminal_width: usize,
    ) -> anyhow::Result<CliStatus> {
        super::cli::run_cli_with_color_policy_and_width(
            cli,
            stdout,
            stderr,
            color_policy,
            diagnostic_terminal_width,
        )
    }

    #[requires(diagnostic_terminal_width > 0)]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    pub fn run_cli_with_stdin_and_width<WOut: std::io::Write, WErr: std::io::Write>(
        cli: Cli,
        stdout: &mut WOut,
        stderr: &mut WErr,
        color_policy: CliColorPolicy,
        diagnostic_terminal_width: usize,
        stdin_text: &str,
    ) -> anyhow::Result<CliStatus> {
        super::cli::run_cli_with_stdin_text(
            cli,
            stdout,
            stderr,
            color_policy,
            diagnostic_terminal_width,
            stdin_text,
        )
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn render_vlacku_output(
        output: &VlackuSearchOutput,
        color: bool,
        glyphs: GlyphStyle,
    ) -> String {
        super::render_vlacku_output(output, color, glyphs)
    }

    #[requires(output_terminal_width.is_none_or(|width| width > 0))]
    #[ensures(!ret.is_empty())]
    pub fn render_vlacku_output_with_width(
        output: &VlackuSearchOutput,
        color: bool,
        glyphs: GlyphStyle,
        output_terminal_width: Option<usize>,
    ) -> String {
        super::render_vlacku_output_with_width(output, color, glyphs, output_terminal_width)
    }

    #[requires(options.output_terminal_width.is_none_or(|width| width > 0))]
    #[ensures(!ret.is_empty())]
    pub fn render_vlacku_output_with_options(
        output: &VlackuSearchOutput,
        options: VlackuRenderOptions,
    ) -> String {
        super::render_vlacku_output_with_options(output, options)
    }
}

use benchmark::BenchmarkMeasurement;
use bityzba::{data, invariant, new, requires};
use std::fs;
use std::io::{IsTerminal, Read, Write};
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::process::ExitCode;
use std::str::FromStr;

use anyhow::{Context, Result, anyhow, bail};
use clap::{
    Arg, ArgAction, ArgMatches, Args, Command as ClapCommand, FromArgMatches, Parser, Subcommand,
    ValueEnum, value_parser,
};
use clx::progress::{ProgressJobBuilder, ProgressStatus};
use jbotci_cll::{
    CllError, CllLinkRenderMode, CllMarkdownDialect, CllRenderTarget, CuktaRequest,
    CuktaSearchMode, CuktaSearchWindow, CuktaTargetFilter, DEFAULT_CUKTA_CLI_RESULT_COUNT,
    embedded_cll_site,
};
use jbotci_diagnostics::{
    DEFAULT_TRACE_LIMIT, Diagnostic, TraceEntryPoint, TraceFilter, TraceFilterRegistration,
    TraceLevel, TraceOptions, TracePhase, TraceReport,
};
use jbotci_dialect::{DialectDefinition, DialectSettings, parse_dialect_selection_formula};
use jbotci_embeddings::native::{
    load_backend_for_search, setup_embeddings_with_progress, suppress_llama_logs_for_cli,
};
use jbotci_embeddings::{
    DEFAULT_MODEL_KEY, SetupOptions, SetupProgress, UsePrecomputed, default_index_root,
    semantic_cukta_output, semantic_vlacku_hits_filtered,
};
use jbotci_gentufa::{
    EmbeddedGentufaFonts, GentufaBlockOptions, GentufaPngOptions, GentufaSvgOptions,
    render_gentufa_blocks_png, render_gentufa_blocks_svg,
};
use jbotci_gimfihi::{
    CollisionKind, CollisionScope, GIMFIHI_DEFAULT_COUNT, GIMFIHI_MAX_COUNT, GIMFIHI_MAX_WEIGHT,
    GIMFIHI_MIN_WEIGHT, GimfihiCandidate, GimfihiOutput, GimfihiRequest, GimfihiScorer,
    GimfihiSourceInput, GismuCollision, RafsiAvailability, RafsiAvailabilityData, RafsiClaimKind,
    compose_gismu, default_shapes, parse_preset, parse_shape, parse_source_spec,
};
use jbotci_jvozba::{
    JvozbaBuildResult, JvozbaInput as JvozbaSourceInput, JvozbaMode, JvozbaSegmentKind,
    build_best_jvozba_detailed,
};
use jbotci_morphology::{
    MORPHOLOGY_TRACE_FILTERS, MorphologyOptions, MorphologyWarning, Phonemes,
    PlainWordClassification, ValsiAnalysis, ValsiAnalysisStatus, ValsiClassification,
    ValsiLujvoPart, ValsiLujvoPartKind, ValsiLujvoRafsiKind, WordKind, WordLike,
    analyze_valsi_with_options_and_source_id,
    segment_words_with_modifiers_recovered_with_options_and_source_id_attempt,
};
use jbotci_output::{
    BracketRenderOptions, DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH, DefinitionPlaceMap,
    DiagnosticDetailMode, DiagnosticRenderOptions, GlideMark, GlyphStyle, JsonRenderOptions,
    LojbanOrthography, PhonemeRenderOptions, StressMark, TraceRenderOptions, TreeRenderOptions,
    phoneme_render_options_for_orthography, render_json_value_with_options, render_trace_report,
};
use jbotci_phonetic::{AlineFeature, AlineNormalizer, AlineParameters, AlineSaliences};
use jbotci_search::vlacku::{
    DEFAULT_VLACKU_RESULT_COUNT, INVALID_LOJBAN_WORD_CARD_MESSAGE, VlackuCard,
    VlackuCompositionKind, VlackuCompositionPiece, VlackuOutcome, VlackuRequest, VlackuRequestData,
    VlackuSearchOptions, VlackuSearchOutput, WordTypeFilter, dictionary_entry_card,
    dictionary_entry_passes_vlacku_entry_filters, dictionary_entry_passes_vlacku_filters,
    format_vote_display, normalize_word_type_filter, parse_word_type_filter, run_vlacku_requests,
};
use jbotci_source::{IndexedSource, SourceId};
use jbotci_syntax::{
    ParseOptions, SYNTAX_TRACE_FILTERS, SyntaxRecoveryParse, SyntaxRecoveryParseData,
};
use jbotci_web_core::{
    GentufaBlocksProjectionOptions, generated_model_gentufa_blocks_projection,
    recovered_gentufa_blocks_projection,
};
use unicode_width::UnicodeWidthStr;

const DEFAULT_MAX_ERRORS: NonZeroUsize = NonZeroUsize::new(20).unwrap();
const VLACKU_DETAIL_INDENT: &str = "    ";

#[derive(Debug, Clone, Parser)]
#[command(name = "jbotci")]
#[command(about = "Command-line Lojban toolkit")]
#[command(version)]
#[invariant(true)]
pub struct Cli {
    #[arg(
        long = "color",
        global = true,
        value_name = "WHEN",
        value_enum,
        num_args = 0..=1,
        default_value_t = concolor_clap::ColorChoice::Auto,
        default_missing_value = "always",
        require_equals = true,
    )]
    pub color: concolor_clap::ColorChoice,
    #[arg(long = "benchmark", global = true, value_name = "N")]
    pub benchmark: Option<NonZeroUsize>,
    #[command(subcommand)]
    pub command: Command,
}

#[invariant(::Vlasei(..) => true)]
#[invariant(::Vlatai(..) => true)]
#[invariant(::Gentufa(..) => true)]
#[invariant(::Vlacku(..) => true)]
#[invariant(::Jvozba(..) => true)]
#[invariant(::Gimfihi(..) => true)]
#[invariant(::Cukta(..) => true)]
#[invariant(::Setup(..) => true)]
#[invariant(::Lsp { .. } => true)]
#[invariant(::Mcp => true)]
#[derive(Debug, Clone, Subcommand)]
pub enum Command {
    #[command(name = "vlasei", visible_alias = "lex")]
    Vlasei(VlaseiInput),
    #[command(
        name = "vlatai",
        about = "Classify Lojban words by morphology and show their form.",
        long_about = "Classify each input as one Lojban word and report its category, phonemes, and form. For a fu'ivla that matches the stage-3 rule, report every exact stage-3 form split from shortest classifier first. Other fu'ivla print no stage line."
    )]
    Vlatai(VlataiInput),
    #[command(name = "gentufa", visible_alias = "parse")]
    Gentufa(GentufaInput),
    #[command(name = "vlacku", visible_alias = "dict")]
    Vlacku(VlackuInput),
    #[command(name = "jvozba")]
    Jvozba(JvozbaInput),
    #[command(name = "gimfihi", alias = "gimfi'i")]
    Gimfihi(GimfihiInput),
    #[command(name = "cukta", visible_alias = "book")]
    Cukta(CuktaInput),
    #[command(name = "setup")]
    Setup(SetupInput),
    /// Serve Lojban tools and resources over MCP on standard input and output.
    #[command(name = "mcp")]
    Mcp,
    /// Run the Language Server Protocol server over standard input/output.
    #[command(name = "lsp")]
    Lsp {
        /// Accepted for editor compatibility; the LSP transport is always stdio.
        #[arg(long)]
        stdio: bool,
    },
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliStatus {
    Success,
    Failure,
    ValidMissing,
    InvalidInput,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CliColorPolicy {
    pub stdout: bool,
    pub stderr: bool,
}

impl CliColorPolicy {
    #[requires(true)]
    #[ensures(!ret.stdout)]
    #[ensures(!ret.stderr)]
    pub fn never() -> Self {
        Self {
            stdout: false,
            stderr: false,
        }
    }

    #[requires(true)]
    #[ensures(ret.stdout == enabled)]
    #[ensures(ret.stderr == enabled)]
    pub fn same(enabled: bool) -> Self {
        Self {
            stdout: enabled,
            stderr: enabled,
        }
    }

    #[requires(true)]
    #[ensures(ret.stdout == (self.stdout && !output_to_file))]
    #[ensures(ret.stderr == self.stderr)]
    fn for_result_file(self, output_to_file: bool) -> Self {
        Self {
            stdout: self.stdout && !output_to_file,
            stderr: self.stderr,
        }
    }

    #[requires(true)]
    #[ensures(ret.stdout == match choice {
        concolor_clap::ColorChoice::Auto => self.stdout,
        concolor_clap::ColorChoice::Always => true,
        concolor_clap::ColorChoice::Never => false,
    })]
    #[ensures(ret.stderr == match choice {
        concolor_clap::ColorChoice::Auto => self.stderr,
        concolor_clap::ColorChoice::Always => true,
        concolor_clap::ColorChoice::Never => false,
    })]
    fn with_choice(self, choice: concolor_clap::ColorChoice) -> Self {
        match choice {
            concolor_clap::ColorChoice::Auto => self,
            concolor_clap::ColorChoice::Always => Self::same(true),
            concolor_clap::ColorChoice::Never => Self::never(),
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CliProgressPolicy {
    pub embedding_setup: bool,
}

impl CliProgressPolicy {
    #[requires(true)]
    #[ensures(!ret.embedding_setup)]
    pub fn disabled() -> Self {
        Self {
            embedding_setup: false,
        }
    }

    #[requires(true)]
    #[ensures(ret.embedding_setup == enabled)]
    pub fn embedding_setup(enabled: bool) -> Self {
        Self {
            embedding_setup: enabled,
        }
    }
}

#[invariant(::None => true)]
#[invariant(::CompactOnly => true)]
#[invariant(::AnyWidth => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IndentationSupport {
    None,
    CompactOnly,
    AnyWidth,
}

impl IndentationSupport {
    #[requires(true)]
    #[ensures(match self {
        Self::None => ret.is_none(),
        Self::CompactOnly => ret == indent.filter(|value| value.spaces() == 0),
        Self::AnyWidth => ret == indent,
    })]
    pub(crate) fn normalize_for_tool(self, indent: Option<Indentation>) -> Option<Indentation> {
        match self {
            Self::None => None,
            Self::CompactOnly => indent.filter(|value| value.spaces() == 0),
            Self::AnyWidth => indent,
        }
    }

    #[requires(!unsupported_message.is_empty())]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    pub(crate) fn validate_cli(
        self,
        indent: Option<Indentation>,
        unsupported_message: &str,
    ) -> Result<()> {
        match self {
            Self::None => validate_no_indent(indent, unsupported_message),
            Self::CompactOnly => validate_raw_indent(indent),
            Self::AnyWidth => Ok(()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum GentufaFormat {
    Brackets,
    /// The same normalized words as brackets, without structural brackets.
    Plain,
    /// Normalized words with TeX math in GitHub-flavored Markdown.
    #[value(name = "mekso/gfm")]
    MeksoGfm,
    /// Normalized words with MathML formulas, as an HTML fragment.
    #[value(name = "mekso/mathml")]
    MeksoMathml,
    Blocks,
    #[value(alias = "vipcihe")]
    Tree,
    Raw,
    #[value(alias = "djeisone")]
    Json,
}

impl GentufaFormat {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub(crate) fn cli_name(self) -> &'static str {
        match self {
            Self::Brackets => "brackets",
            Self::Plain => "plain",
            Self::MeksoGfm => "mekso/gfm",
            Self::MeksoMathml => "mekso/mathml",
            Self::Blocks => "blocks",
            Self::Tree => "tree",
            Self::Raw => "raw",
            Self::Json => "json",
        }
    }

    #[requires(true)]
    #[ensures(ret == matches!(self, Self::Tree))]
    pub(crate) fn supports_spans(self) -> bool {
        match self {
            Self::Tree => true,
            Self::Brackets
            | Self::Plain
            | Self::MeksoGfm
            | Self::MeksoMathml
            | Self::Blocks
            | Self::Raw
            | Self::Json => false,
        }
    }

    #[requires(true)]
    #[ensures(ret == matches!(self, Self::Tree))]
    pub(crate) fn supports_refs(self) -> bool {
        match self {
            Self::Tree => true,
            Self::Brackets
            | Self::Plain
            | Self::MeksoGfm
            | Self::MeksoMathml
            | Self::Blocks
            | Self::Raw
            | Self::Json => false,
        }
    }

    #[requires(true)]
    #[ensures(ret == matches!(
        self,
        Self::Tree | Self::Brackets | Self::Plain | Self::MeksoGfm | Self::MeksoMathml
    ))]
    pub(crate) fn supports_defs(self) -> bool {
        match self {
            Self::Tree | Self::Brackets | Self::Plain | Self::MeksoGfm | Self::MeksoMathml => true,
            Self::Blocks | Self::Raw | Self::Json => false,
        }
    }

    #[requires(true)]
    #[ensures(ret == matches!(
        self,
        Self::Tree | Self::Brackets | Self::Plain | Self::MeksoGfm | Self::MeksoMathml
    ))]
    pub(crate) fn supports_decompose_lujvo(self) -> bool {
        match self {
            Self::Tree | Self::Brackets | Self::Plain | Self::MeksoGfm | Self::MeksoMathml => true,
            Self::Blocks | Self::Raw | Self::Json => false,
        }
    }

    #[requires(true)]
    #[ensures(ret == matches!(
        self,
        Self::Tree
            | Self::Brackets
            | Self::Plain
            | Self::MeksoGfm
            | Self::MeksoMathml
            | Self::Blocks
    ))]
    pub(crate) fn supports_orthography(self) -> bool {
        match self {
            Self::Tree
            | Self::Brackets
            | Self::Plain
            | Self::MeksoGfm
            | Self::MeksoMathml
            | Self::Blocks => true,
            Self::Raw | Self::Json => false,
        }
    }

    #[requires(true)]
    #[ensures(ret == match self {
        Self::Tree | Self::Json | Self::MeksoMathml => IndentationSupport::AnyWidth,
        Self::Raw => IndentationSupport::CompactOnly,
        Self::Brackets | Self::Plain | Self::MeksoGfm | Self::Blocks => IndentationSupport::None,
    })]
    pub(crate) fn indentation_support(self) -> IndentationSupport {
        match self {
            Self::Tree | Self::Json | Self::MeksoMathml => IndentationSupport::AnyWidth,
            Self::Raw => IndentationSupport::CompactOnly,
            Self::Brackets | Self::Plain | Self::MeksoGfm | Self::Blocks => {
                IndentationSupport::None
            }
        }
    }

    #[requires(true)]
    #[ensures(ret == !matches!(self, Self::Raw))]
    pub(crate) fn supports_elided(self) -> bool {
        match self {
            Self::Raw => false,
            Self::Brackets
            | Self::Plain
            | Self::MeksoGfm
            | Self::MeksoMathml
            | Self::Blocks
            | Self::Tree
            | Self::Json => true,
        }
    }

    #[requires(true)]
    #[ensures(ret == matches!(self, Self::Blocks))]
    pub(crate) fn supports_image_options(self) -> bool {
        match self {
            Self::Blocks => true,
            Self::Brackets
            | Self::Plain
            | Self::MeksoGfm
            | Self::MeksoMathml
            | Self::Tree
            | Self::Raw
            | Self::Json => false,
        }
    }

    #[requires(true)]
    #[ensures(ret == match self {
        Self::Brackets => Some(TextLayout::Groups),
        Self::Plain => Some(TextLayout::Plain),
        Self::MeksoGfm
        | Self::MeksoMathml
        | Self::Blocks
        | Self::Tree
        | Self::Raw
        | Self::Json => None,
    })]
    pub(crate) fn text_layout(self) -> Option<TextLayout> {
        match self {
            Self::Brackets => Some(TextLayout::Groups),
            Self::Plain => Some(TextLayout::Plain),
            Self::MeksoGfm
            | Self::MeksoMathml
            | Self::Blocks
            | Self::Tree
            | Self::Raw
            | Self::Json => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum GentufaImageOutputType {
    Svg,
    Png,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum VlaseiFormat {
    Brackets,
    Tree,
    Ipa,
    Raw,
    #[value(alias = "djeisone")]
    Json,
}

impl VlaseiFormat {
    #[requires(true)]
    #[ensures(ret == matches!(self, Self::Tree))]
    pub(crate) fn supports_spans(self) -> bool {
        match self {
            Self::Tree => true,
            Self::Brackets | Self::Ipa | Self::Raw | Self::Json => false,
        }
    }

    #[requires(true)]
    #[ensures(ret == matches!(self, Self::Tree | Self::Brackets))]
    pub(crate) fn supports_decompose_lujvo(self) -> bool {
        match self {
            Self::Tree | Self::Brackets => true,
            Self::Ipa | Self::Raw | Self::Json => false,
        }
    }

    #[requires(true)]
    #[ensures(ret == matches!(self, Self::Tree | Self::Brackets))]
    pub(crate) fn supports_orthography(self) -> bool {
        match self {
            Self::Tree | Self::Brackets => true,
            Self::Ipa | Self::Raw | Self::Json => false,
        }
    }

    #[requires(true)]
    #[ensures(ret == match self {
        Self::Tree | Self::Json => IndentationSupport::AnyWidth,
        Self::Raw => IndentationSupport::CompactOnly,
        Self::Brackets | Self::Ipa => IndentationSupport::None,
    })]
    pub(crate) fn indentation_support(self) -> IndentationSupport {
        match self {
            Self::Tree | Self::Json => IndentationSupport::AnyWidth,
            Self::Raw => IndentationSupport::CompactOnly,
            Self::Brackets | Self::Ipa => IndentationSupport::None,
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum VlataiFormat {
    Text,
    #[value(alias = "djeisone")]
    Json,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum GimfihiCliFormat {
    Table,
    #[value(alias = "djeisone")]
    Json,
}

#[invariant(::Classic => true)]
#[invariant(::Phonetic => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum GimfihiCliScorer {
    Classic,
    Phonetic,
}

impl From<GimfihiCliScorer> for GimfihiScorer {
    #[requires(true)]
    #[ensures(true)]
    fn from(value: GimfihiCliScorer) -> Self {
        match value {
            GimfihiCliScorer::Classic => Self::Classic,
            GimfihiCliScorer::Phonetic => Self::Phonetic,
        }
    }
}

#[invariant(::SourceSide => true)]
#[invariant(::CandidateSide => true)]
#[invariant(::Symmetric => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum GimfihiCliNormalizer {
    SourceSide,
    CandidateSide,
    Symmetric,
}

impl From<GimfihiCliNormalizer> for AlineNormalizer {
    #[requires(true)]
    #[ensures(true)]
    fn from(value: GimfihiCliNormalizer) -> Self {
        match value {
            GimfihiCliNormalizer::SourceSide => Self::SourceSide,
            GimfihiCliNormalizer::CandidateSide => Self::CandidateSide,
            GimfihiCliNormalizer::Symmetric => Self::Symmetric,
        }
    }
}

#[invariant(value.is_finite() && *value >= 0.0)]
#[derive(Debug, Clone, PartialEq)]
pub struct GimfihiSalienceOverride {
    pub feature: AlineFeature,
    pub value: f64,
}

impl FromStr for GimfihiSalienceOverride {
    type Err = String;

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|override_value| override_value.value.is_finite()) || ret.is_err())]
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let Some((feature_name, raw_value)) = value.split_once('=') else {
            return Err("salience must use FEATURE=VALUE".to_owned());
        };
        let feature_name = feature_name.trim().to_ascii_lowercase();
        let Some(feature) = AlineFeature::all()
            .iter()
            .copied()
            .find(|feature| feature.as_str() == feature_name)
        else {
            return Err(format!("unknown salience feature `{feature_name}`"));
        };
        let parsed = raw_value
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("invalid salience `{feature_name}` value `{raw_value}`"))?;
        if !parsed.is_finite() {
            return Err(format!("salience `{feature_name}` must be finite"));
        }
        if parsed < 0.0 {
            return Err(format!("salience `{feature_name}` must be nonnegative"));
        }
        Ok(new!(GimfihiSalienceOverride {
            feature,
            value: parsed,
        }))
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CliCollisionScope {
    All,
    Official,
    None,
}

impl From<CliCollisionScope> for CollisionScope {
    #[requires(true)]
    #[ensures(true)]
    fn from(value: CliCollisionScope) -> Self {
        match value {
            CliCollisionScope::All => Self::All,
            CliCollisionScope::Official => Self::Official,
            CliCollisionScope::None => Self::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CliStressMark {
    None,
    Acute,
    Caps,
}

impl From<CliStressMark> for StressMark {
    #[requires(true)]
    #[ensures(true)]
    fn from(value: CliStressMark) -> Self {
        match value {
            CliStressMark::None => Self::None,
            CliStressMark::Acute => Self::Acute,
            CliStressMark::Caps => Self::Caps,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CliGlideMark {
    None,
    Breve,
}

/// The orthography of the Lojban text that a command renders. The CLI option
/// `--orthography` and the MCP parameter `orthography` share this type.
///
/// The value names an orthography, not a script, because more than one
/// orthography can use the same script.
#[invariant(true)]
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum Orthography {
    /// The standard Latin orthography (the default).
    #[default]
    Latin,
    /// The Cyrillic orthography.
    Cyrillic,
    /// Zbalermorna, the native Lojban orthography. Its letters are Private Use Area
    /// characters from U+ED80.
    Zbalermorna,
}

impl From<Orthography> for LojbanOrthography {
    #[requires(true)]
    #[ensures((orthography == Orthography::Latin) == (ret == LojbanOrthography::Latin))]
    fn from(orthography: Orthography) -> Self {
        match orthography {
            Orthography::Latin => Self::Latin,
            Orthography::Cyrillic => Self::Cyrillic,
            Orthography::Zbalermorna => Self::Zbalermorna,
        }
    }
}

impl Orthography {
    /// The value as the CLI and MCP spell it, for messages.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn name(self) -> &'static str {
        match self {
            Self::Latin => "latin",
            Self::Cyrillic => "cyrillic",
            Self::Zbalermorna => "zbalermorna",
        }
    }
}

/// Help for `cukta --orthography`. The book has no stress or glide options,
/// so the help of the word commands does not apply.
const CUKTA_ORTHOGRAPHY_HELP: &str = "Orthography of the Lojban text of the book. The table of \
     contents and search results stay in Latin letters.";

/// Help for `--orthography`, shared by the word commands that take it.
const ORTHOGRAPHY_HELP: &str = "Orthography of the rendered Lojban words. Cyrillic and \
     Zbalermorna always mark glides. With them, `--mark-stress caps` writes the normal stress mark \
     of the orthography.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CliTracePhase {
    Morphology,
    Syntax,
    All,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliParsedTraceSpec {
    pub level: TraceLevel,
    pub filter: Option<TraceFilter>,
}

#[invariant(*limit > 0)]
#[invariant(command.supports_phase(*phase))]
#[invariant(spec.as_ref().and_then(|spec| spec.filter.as_ref()).is_none_or(
    |filter| is_known_trace_filter(&filter.name, *command, *phase)
))]
pub(crate) struct CliTrace {
    command: CliTraceCommand,
    phase: TracePhase,
    limit: usize,
    spec: Option<CliParsedTraceSpec>,
}

impl CliTrace {
    #[requires(true)]
    #[ensures(ret.enabled == old(self.spec.is_some()))]
    fn into_options(self) -> TraceOptions {
        let data!(CliTrace {
            phase,
            limit,
            spec,
            ..
        }) = self.into_data();
        spec.map_or_else(TraceOptions::disabled, |spec| {
            TraceOptions::enabled(spec.level, spec.filter, phase, limit)
        })
    }

    #[requires(true)]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    fn write_filter_list<W: Write>(&self, stdout: &mut W) -> Result<()> {
        for group in cli_trace_filter_groups(self.command, self.phase) {
            writeln!(stdout, "{}:", trace_phase_argument(group.phase))?;
            for filter in group.filters() {
                writeln!(stdout, "- {}", filter.name)?;
            }
        }
        Ok(())
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CliTraceCommand {
    Gentufa,
    Vlasei,
}

impl CliTraceCommand {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn name(self) -> &'static str {
        match self {
            Self::Gentufa => "gentufa",
            Self::Vlasei => "vlasei",
        }
    }

    #[requires(true)]
    #[ensures(requested.is_some() -> Some(ret) == requested)]
    fn phase(self, requested: Option<TracePhase>) -> TracePhase {
        requested.unwrap_or(match self {
            Self::Gentufa => TracePhase::Syntax,
            Self::Vlasei => TracePhase::Morphology,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn supports_phase(self, phase: TracePhase) -> bool {
        self == Self::Gentufa || phase != TracePhase::Syntax
    }
}

const TRACE_HELP: &str = "Trace at level 1, or use --trace=N or --trace=NAME[:N]";

macro_rules! trace_long_help {
    ($($syntax_help:literal,)?) => {
        concat!(
            "A bare --trace traces at level 1. Use --trace=N to set a level or \
             --trace=NAME[:N] to select a filter. Use --trace-list to list filters for the selected phase. \
             A named filter records its own events at every level. A matching construct also records \
             nested events up to level N, which defaults to 3. \
             A matching single event does not select later events.\n\n",
            "Each report describes one parse attempt. Reports are never merged. Event limits and failure summaries apply to that attempt.\n\n",
            "Morphology splits the input into words. If strict segmentation and dialect application succeed, \
             the strict attempt supplies the report. If either step fails without interruption, \
             a new segmentation attempt with recovery supplies the report.\n\n",
            $($syntax_help,)?
            "If parsing stops on cancellation, the CLI exits without writing a trace."
        )
    };
}

impl From<CliTracePhase> for TracePhase {
    #[requires(true)]
    #[ensures(true)]
    fn from(value: CliTracePhase) -> Self {
        match value {
            CliTracePhase::Morphology => Self::Morphology,
            CliTracePhase::Syntax => Self::Syntax,
            CliTracePhase::All => Self::All,
        }
    }
}

impl From<CliGlideMark> for GlideMark {
    #[requires(true)]
    #[ensures(true)]
    fn from(value: CliGlideMark) -> Self {
        match value {
            CliGlideMark::None => Self::None,
            CliGlideMark::Breve => Self::Breve,
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Args)]
pub struct VlaseiInput {
    #[arg(long = "file", alias = "sfaile")]
    pub file: Option<PathBuf>,
    #[arg(long = "ascii")]
    pub ascii: bool,
    #[arg(long = "detailed-errors")]
    pub detailed_errors: bool,
    #[arg(long = "max-errors", default_value_t = DEFAULT_MAX_ERRORS)]
    pub max_errors: NonZeroUsize,
    #[arg(long = "trace-phase", value_enum)]
    pub trace_phase: Option<CliTracePhase>,
    #[arg(long = "trace-limit")]
    pub trace_limit: Option<usize>,
    #[arg(long = "trace-list")]
    pub trace_list: bool,
    #[arg(
        long = "format",
        alias = "turtai",
        default_value_t = VlaseiFormat::Brackets,
        value_enum
    )]
    pub format: VlaseiFormat,
    #[arg(
        long = "trace",
        alias = "plivei",
        value_name = "SPEC",
        num_args = 0..=1,
        default_missing_value = "1",
        require_equals = true,
        value_parser = parse_trace_spec,
        help = TRACE_HELP,
        long_help = trace_long_help!()
    )]
    pub trace: Option<CliParsedTraceSpec>,
    #[arg(long = "dialect", help = DIALECT_HELP.as_str())]
    pub dialect: Option<String>,
    #[arg(
        long = "indent",
        allow_hyphen_values = true,
        help = "Spaces per indentation level (0 through 8)"
    )]
    pub indent: Option<Indentation>,
    #[arg(long = "mark-stress", value_enum)]
    pub mark_stress: Option<CliStressMark>,
    #[arg(long = "mark-glides", value_enum)]
    pub mark_glides: Option<CliGlideMark>,
    #[arg(
        long = "orthography",
        value_enum,
        default_value_t = Orthography::Latin,
        help = ORTHOGRAPHY_HELP
    )]
    pub orthography: Orthography,
    #[arg(long = "show-spans")]
    pub show_spans: bool,
    #[arg(long = "decompose-lujvo")]
    pub decompose_lujvo: bool,
    #[arg()]
    pub text: Vec<String>,
}

impl VlaseiInput {
    #[requires(true)]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    fn trace_config(&self) -> Result<CliTrace> {
        cli_trace_config(
            self.trace.as_ref(),
            CliTraceCommand::Vlasei,
            self.trace_phase,
            self.trace_limit,
            self.trace_list,
        )
    }

    #[requires(true)]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    pub fn read_text_with_stdin(&self, stdin_text: Option<&str>) -> Result<String> {
        read_text_input(self.file.as_ref(), &self.text, stdin_text)
    }

    #[requires(true)]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    pub fn dialect_definition(&self) -> Result<DialectDefinition> {
        dialect_definition(self.dialect.as_deref())
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Args)]
pub struct VlataiInput {
    #[arg(long = "ascii")]
    pub ascii: bool,
    #[arg(long = "detailed-errors")]
    pub detailed_errors: bool,
    #[arg(
        long = "format",
        alias = "turtai",
        default_value_t = VlataiFormat::Text,
        value_enum,
        help = "Output format.",
        long_help = "Output format. In JSON, `classification.stage` is `null` when no stage-3 form fits, or an object such as `{\"stage-3-form\":[{\"classifier\":\"ler\",\"hyphen\":\"l\",\"rest\":\"djámo\"}]}`. Each entry is one possible split of the same word into classifier, joining consonant, and rest, with the shortest classifier first. This object replaces the earlier stage string."
    )]
    pub format: VlataiFormat,
    #[arg(
        long = "indent",
        allow_hyphen_values = true,
        help = "Spaces per indentation level (0 through 8)"
    )]
    pub indent: Option<Indentation>,
    #[arg(long = "dialect", help = DIALECT_HELP.as_str())]
    pub dialect: Option<String>,
    #[arg(long = "mark-stress", value_enum)]
    pub mark_stress: Option<CliStressMark>,
    #[arg(long = "mark-glides", value_enum)]
    pub mark_glides: Option<CliGlideMark>,
    #[arg(
        long = "orthography",
        value_enum,
        default_value_t = Orthography::Latin,
        help = ORTHOGRAPHY_HELP
    )]
    pub orthography: Orthography,
    #[arg(required = true)]
    pub words: Vec<String>,
}

impl VlataiInput {
    #[requires(true)]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    pub fn dialect_definition(&self) -> Result<DialectDefinition> {
        dialect_definition(self.dialect.as_deref())
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Args)]
pub struct GentufaInput {
    #[arg(long = "file", alias = "sfaile")]
    pub file: Option<PathBuf>,
    #[arg(long = "ascii")]
    pub ascii: bool,
    #[arg(long = "detailed-errors")]
    pub detailed_errors: bool,
    #[arg(long = "error-context", default_value_t = 1)]
    pub error_context: usize,
    #[arg(long = "max-errors")]
    pub max_errors: Option<NonZeroUsize>,
    #[arg(long = "trace-phase", value_enum)]
    pub trace_phase: Option<CliTracePhase>,
    #[arg(long = "trace-limit")]
    pub trace_limit: Option<usize>,
    #[arg(long = "trace-list")]
    pub trace_list: bool,
    #[arg(
        long = "format",
        alias = "turtai",
        default_value_t = GentufaFormat::Brackets,
        value_enum
    )]
    pub format: GentufaFormat,
    #[arg(
        long = "trace",
        alias = "plivei",
        value_name = "SPEC",
        num_args = 0..=1,
        default_missing_value = "1",
        require_equals = true,
        value_parser = parse_trace_spec,
        help = TRACE_HELP,
        long_help = trace_long_help!(
            "The syntax report can come from the strict parse, a retry, or a recovery trial. \
             For the full rules, see SyntaxRecoveryParseAttempt in the Rust API source.\n\
             https://github.com/int19h/jbotci/blob/main/crates/jbotci-syntax/src/lib.rs\n\n",
        )
    )]
    pub trace: Option<CliParsedTraceSpec>,
    #[arg(long = "dialect", help = DIALECT_HELP.as_str())]
    pub dialect: Option<String>,
    /// Prepend dictionary definitions for `--format tree`, `brackets`,
    /// `plain`, `mekso/gfm`, or `mekso/mathml`. Recovery parses omit
    /// definitions.
    #[arg(long = "show-defs")]
    pub show_defs: bool,
    #[arg(
        long = "indent",
        allow_hyphen_values = true,
        help = "Spaces per indentation level (0 through 8)"
    )]
    pub indent: Option<Indentation>,
    #[arg(long = "mark-stress", value_enum)]
    pub mark_stress: Option<CliStressMark>,
    #[arg(long = "mark-glides", value_enum)]
    pub mark_glides: Option<CliGlideMark>,
    #[arg(
        long = "orthography",
        value_enum,
        default_value_t = Orthography::Latin,
        help = ORTHOGRAPHY_HELP
    )]
    pub orthography: Orthography,
    #[arg(long = "show-spans")]
    pub show_spans: bool,
    #[arg(long = "show-refs")]
    pub show_refs: bool,
    /// Show the terminators the grammar elided (e.g. `vau`, `ku`) as if they had
    /// been written. Supported by every format except raw.
    #[arg(long = "show-elided")]
    pub show_elided: bool,
    /// Add an English gloss row under each word of a `--format blocks` image.
    #[arg(long = "show-glosses")]
    pub show_glosses: bool,
    /// Keep every word as its own leaf of a `--format blocks` image instead of
    /// merging dictionary-attested compounds such as `pa moi` into one leaf.
    #[arg(long = "no-compounds", action = ArgAction::SetFalse)]
    pub show_compounds: bool,
    #[arg(long = "decompose-lujvo")]
    pub decompose_lujvo: bool,
    /// Image type for `--format blocks` (`svg` or `png`). PNG output requires
    /// `--output-file` or a pipe. The command rejects PNG output on a terminal
    /// stdout.
    #[arg(long = "output-type", value_enum)]
    pub output_type: Option<GentufaImageOutputType>,
    /// Write the rendered result to FILE instead of stdout. Recovered parses
    /// also write to FILE and exit with status 1. When parsing produces no
    /// result, such as on a morphology error, the command leaves FILE
    /// untouched.
    #[arg(short = 'o', long = "output-file")]
    pub output_file: Option<PathBuf>,
    #[arg()]
    pub text: Vec<String>,
}

#[invariant(stderr.is_empty() || stderr.ends_with('\n'))]
#[invariant(matches!(status, CliStatus::Success | CliStatus::Failure))]
#[invariant(*status != CliStatus::Success || output.is_some())]
#[invariant(output.as_ref().is_none_or(|bytes| !bytes.is_empty()))]
struct GentufaRendered {
    status: CliStatus,
    output: Option<Vec<u8>>,
    stderr: String,
}

impl GentufaInput {
    #[requires(true)]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    fn trace_config(&self) -> Result<CliTrace> {
        cli_trace_config(
            self.trace.as_ref(),
            CliTraceCommand::Gentufa,
            self.trace_phase,
            self.trace_limit,
            self.trace_list,
        )
    }

    #[requires(true)]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    pub fn read_text_with_stdin(&self, stdin_text: Option<&str>) -> Result<String> {
        read_text_input(self.file.as_ref(), &self.text, stdin_text)
    }

    #[requires(true)]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    pub fn dialect_definition(&self) -> Result<DialectDefinition> {
        dialect_definition(self.dialect.as_deref())
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Args)]
pub struct CuktaInput {
    #[arg(short = 'n', long = "count")]
    pub count: Option<usize>,
    #[arg(long = "toc")]
    pub toc: bool,
    #[arg(long = "section", value_name = "REF")]
    pub section: Option<String>,
    #[arg(long = "example", value_name = "REF")]
    pub example: Option<String>,
    #[arg(long = "valsi", value_name = "WORD")]
    pub valsi: Option<String>,
    #[arg(long = "target", value_name = "section|paragraph|example", action = ArgAction::Append)]
    pub targets: Vec<String>,
    #[arg(long = "sections")]
    pub target_sections: bool,
    #[arg(long = "paragraphs")]
    pub target_paragraphs: bool,
    #[arg(long = "examples")]
    pub target_examples: bool,
    #[arg(
        long = "format",
        alias = "turtai",
        default_value_t = CuktaCliFormat::Markdown,
        value_enum
    )]
    pub format: CuktaCliFormat,
    #[arg(
        long = "orthography",
        value_enum,
        default_value_t = Orthography::Latin,
        help = CUKTA_ORTHOGRAPHY_HELP
    )]
    pub orthography: Orthography,
    #[arg()]
    pub query: Vec<String>,
}

#[invariant(true)]
#[derive(Debug, Clone, Args)]
pub struct GimfihiInput {
    /// A source word as `LANG[:WEIGHT]:WORD` (repeat per source). WORD is Lojban
    /// letters, or narrow phonetic IPA from the supported inventory in `[ ... ]` brackets (e.g.
    /// `eng:210:[kæt]`).
    #[arg(
        long = "source",
        value_name = "LANG[:WEIGHT]:WORD",
        value_parser = parse_source_spec,
        action = ArgAction::Append
    )]
    pub sources: Vec<GimfihiSourceInput>,
    /// Candidate scorer. `classic` preserves CLL §4.14 behavior; `phonetic`
    /// uses docs/gismu-phonetic-medoid.md.
    #[arg(long = "scorer", value_enum, default_value_t = GimfihiCliScorer::Classic)]
    pub scorer: GimfihiCliScorer,
    /// ALINE substitution ceiling from docs/gismu-phonetic-medoid.md.
    #[arg(long = "c-sub", default_value_t = AlineParameters::default().c_sub)]
    pub c_sub: f64,
    /// ALINE 1↔2 expansion ceiling from docs/gismu-phonetic-medoid.md.
    #[arg(long = "c-exp", default_value_t = AlineParameters::default().c_exp)]
    pub c_exp: f64,
    /// ALINE unmatched-segment penalty from docs/gismu-phonetic-medoid.md.
    #[arg(long = "c-skip", default_value_t = AlineParameters::default().c_skip)]
    pub c_skip: f64,
    /// ALINE vowel evidence discount from docs/gismu-phonetic-medoid.md.
    #[arg(long = "c-vwl", default_value_t = AlineParameters::default().c_vwl)]
    pub c_vwl: f64,
    /// Source prefix/suffix skip rate from docs/gismu-phonetic-medoid.md.
    #[arg(long = "c-flank", default_value_t = AlineParameters::default().c_flank)]
    pub c_flank: f64,
    /// ALINE normalizer from docs/gismu-phonetic-medoid.md.
    #[arg(
        long = "normalizer",
        value_enum,
        default_value_t = GimfihiCliNormalizer::SourceSide
    )]
    pub normalizer: GimfihiCliNormalizer,
    /// Override a feature salience as FEATURE=VALUE (repeatable). Defaults:
    /// syllabic=5, place=40, manner=50, voice=10, nasal=10,
    /// retroflex=10, lateral=10, aspirated=5, high=5, back=5, round=5,
    /// long=1; see docs/gismu-phonetic-medoid.md.
    #[arg(
        long = "salience",
        value_name = "FEATURE=VALUE",
        action = ArgAction::Append
    )]
    pub saliences: Vec<GimfihiSalienceOverride>,
    #[arg(long = "preset", value_name = "PRESET")]
    pub preset: Option<String>,
    #[arg(long = "shape", value_name = "SHAPE", action = ArgAction::Append)]
    pub shapes: Vec<String>,
    #[arg(
        long = "check-collisions",
        value_enum,
        default_value_t = CliCollisionScope::All
    )]
    pub check_collisions: CliCollisionScope,
    #[arg(long = "all-letters")]
    pub all_letters: bool,
    #[arg(long = "show-collisions")]
    pub show_collisions: bool,
    #[arg(long = "require-free-short-rafsi")]
    pub require_free_short_rafsi: bool,
    #[arg(short = 'n', long = "count", value_name = "N")]
    pub count: Option<usize>,
    #[arg(long = "highlight", value_name = "GISMU")]
    pub highlight: Option<String>,
    #[arg(long = "format", value_enum, default_value_t = GimfihiCliFormat::Table)]
    pub format: GimfihiCliFormat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CuktaCliFormat {
    Markdown,
    Html,
    #[value(alias = "docbook")]
    Raw,
}

impl From<CuktaCliFormat> for CllRenderTarget {
    #[requires(true)]
    // The match is the function body. The two enums have no separate property.
    #[ensures(true)]
    fn from(value: CuktaCliFormat) -> Self {
        match value {
            CuktaCliFormat::Markdown | CuktaCliFormat::Raw => {
                Self::Markdown(CllMarkdownDialect::GitHub)
            }
            CuktaCliFormat::Html => Self::Html(CllLinkRenderMode::Plain),
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliPlaces {
    Raw,
    Index,
}

impl CliPlaces {
    #[requires(true)]
    #[ensures(true)]
    fn parse(value: &str) -> Option<Self> {
        match value {
            "raw" => Some(Self::Raw),
            "index" => Some(Self::Index),
            _ => None,
        }
    }
}

#[invariant(requests.is_empty() -> query.iter().all(|text| text.trim().is_empty()))]
#[derive(Debug, Clone)]
pub struct VlackuInput {
    pub count: Option<usize>,
    pub ascii: bool,
    pub word_types: Vec<String>,
    pub min_votes: Option<i32>,
    pub min_similarity: Option<f32>,
    pub places: CliPlaces,
    pub decompose_lujvo: bool,
    pub show_etymology: bool,
    pub requests: Vec<VlackuRequest>,
    pub query: Vec<String>,
    pub has_blank_request: bool,
}

#[invariant(true)]
#[derive(Debug, Clone, Args)]
pub struct SetupInput {
    /// Write the setup report separately from the published pack.
    #[arg(long)]
    pub report_json: Option<PathBuf>,
    #[arg(long, conflicts_with = "skip_validation")]
    pub reuse_index_dir: Option<PathBuf>,
    /// Protect catalogs in this index root. Repeat to name more roots.
    #[arg(long = "protect-index-dir")]
    pub protected_index_dirs: Vec<PathBuf>,
    #[arg(long)]
    pub adopt_legacy_pack: bool,
    #[arg(long = "embedding")]
    pub embedding: bool,
    #[arg(long = "force")]
    pub force: bool,
    #[arg(
        long = "use-precomputed",
        value_enum,
        default_value_t = CliUsePrecomputed::Auto
    )]
    pub use_precomputed: CliUsePrecomputed,
    /// Skip the model hash comparison for precomputed packs. Local builds always compare it.
    #[arg(long = "skip-validation")]
    pub skip_validation: bool,
    #[arg(long = "model", default_value = DEFAULT_MODEL_KEY)]
    pub model: String,
    #[arg(long = "index-dir")]
    pub index_dir: Option<PathBuf>,
    #[arg(long = "model-dir")]
    pub model_dir: Option<PathBuf>,
}

#[invariant(::Auto => true)]
#[invariant(::Always => true)]
#[invariant(::Never => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CliUsePrecomputed {
    Auto,
    Always,
    Never,
}

impl From<CliUsePrecomputed> for UsePrecomputed {
    #[requires(true)]
    #[ensures(true)]
    fn from(value: CliUsePrecomputed) -> Self {
        match value {
            CliUsePrecomputed::Auto => Self::Auto,
            CliUsePrecomputed::Always => Self::Always,
            CliUsePrecomputed::Never => Self::Never,
        }
    }
}

impl Args for VlackuInput {
    #[requires(true)]
    #[ensures(true)]
    fn augment_args(command: ClapCommand) -> ClapCommand {
        augment_vlacku_args(command)
    }

    #[requires(true)]
    #[ensures(true)]
    fn augment_args_for_update(command: ClapCommand) -> ClapCommand {
        augment_vlacku_args(command)
    }
}

impl FromArgMatches for VlackuInput {
    #[requires(true)]
    #[ensures(ret.is_ok())]
    fn from_arg_matches(matches: &ArgMatches) -> std::result::Result<Self, clap::Error> {
        Ok(parse_vlacku_matches(matches))
    }

    #[requires(true)]
    #[ensures(ret.is_ok())]
    fn update_from_arg_matches(
        &mut self,
        matches: &ArgMatches,
    ) -> std::result::Result<(), clap::Error> {
        *self = parse_vlacku_matches(matches);
        Ok(())
    }
}

#[requires(true)]
#[ensures(true)]
fn augment_vlacku_args(command: ClapCommand) -> ClapCommand {
    command
        .arg(
            Arg::new("count")
                .short('n')
                .long("count")
                .value_name("N")
                .value_parser(value_parser!(usize)),
        )
        .arg(Arg::new("ascii").long("ascii").action(ArgAction::SetTrue))
        .arg(
            Arg::new("word_type")
                .long("word-type")
                .value_name("T,...")
                .action(ArgAction::Append),
        )
        .arg(
            Arg::new("min_votes")
                .long("min-votes")
                .value_name("N")
                .value_parser(value_parser!(i32)),
        )
        .arg(
            Arg::new("min_similarity")
                .long("min-similarity")
                .value_name("PCT")
                .value_parser(value_parser!(f32)),
        )
        .arg(
            Arg::new("places")
                .long("places")
                .alias("sumti-places")
                .value_name("STYLE")
                .value_parser(["raw", "index"]),
        )
        .arg(
            Arg::new("valsi")
                .long("valsi")
                .value_name("WORD")
                .value_parser(clap::builder::NonEmptyStringValueParser::new())
                .action(ArgAction::Append),
        )
        .arg(
            Arg::new("rafsi")
                .long("rafsi")
                .value_name("RAFSI")
                .value_parser(clap::builder::NonEmptyStringValueParser::new())
                .action(ArgAction::Append),
        )
        .arg(
            Arg::new("lujvo")
                .long("lujvo")
                .value_name("WORD")
                .value_parser(clap::builder::NonEmptyStringValueParser::new())
                .action(ArgAction::Append),
        )
        .arg(
            Arg::new("sound")
                .long("sound")
                .value_name("TEXT|[IPA]")
                .value_parser(clap::builder::NonEmptyStringValueParser::new())
                .action(ArgAction::Append),
        )
        .arg(
            Arg::new("decompose_lujvo")
                .long("decompose-lujvo")
                .action(ArgAction::SetTrue),
        )
        .arg(
            Arg::new("show_etymology")
                .long("show-etymology")
                .action(ArgAction::SetTrue),
        )
        .arg(Arg::new("query").action(ArgAction::Append).num_args(0..))
}

#[requires(true)]
#[ensures(true)]
fn parse_vlacku_matches(matches: &ArgMatches) -> VlackuInput {
    let mut ordered_requests = Vec::new();
    let mut has_blank_request = false;
    collect_ordered_vlacku_requests(
        matches,
        "valsi",
        VlackuRequest::valsi,
        &mut ordered_requests,
        &mut has_blank_request,
    );
    collect_ordered_vlacku_requests(
        matches,
        "rafsi",
        VlackuRequest::rafsi,
        &mut ordered_requests,
        &mut has_blank_request,
    );
    collect_ordered_vlacku_requests(
        matches,
        "lujvo",
        VlackuRequest::lujvo,
        &mut ordered_requests,
        &mut has_blank_request,
    );
    collect_ordered_vlacku_requests(
        matches,
        "sound",
        VlackuRequest::sound,
        &mut ordered_requests,
        &mut has_blank_request,
    );
    ordered_requests.sort_by_key(|(index, _)| *index);
    let query = matches
        .get_many::<String>("query")
        .map(|values| values.cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    let positional_meaning_request = ordered_requests
        .is_empty()
        .then(|| joined_query_text(&query))
        .and_then(|query| {
            let query = query.trim();
            (!query.is_empty()).then(|| VlackuRequest::meaning(query))
        });
    let has_positional_meaning_request = positional_meaning_request.is_some();

    new!(VlackuInput {
        count: matches.get_one::<usize>("count").copied(),
        ascii: matches.get_flag("ascii"),
        word_types: matches
            .get_many::<String>("word_type")
            .map(|values| values.cloned().collect())
            .unwrap_or_default(),
        min_votes: matches.get_one::<i32>("min_votes").copied(),
        min_similarity: matches.get_one::<f32>("min_similarity").copied(),
        places: matches
            .get_one::<String>("places")
            .and_then(|value| CliPlaces::parse(value))
            .unwrap_or(CliPlaces::Index),
        decompose_lujvo: matches.get_flag("decompose_lujvo"),
        show_etymology: matches.get_flag("show_etymology"),
        requests: positional_meaning_request
            .into_iter()
            .chain(ordered_requests.into_iter().map(|(_, request)| request))
            .collect(),
        query: if has_positional_meaning_request {
            Vec::new()
        } else {
            query
        },
        has_blank_request,
    })
}

#[requires(true)]
#[ensures(true)]
fn collect_ordered_vlacku_requests<F>(
    matches: &ArgMatches,
    id: &'static str,
    make_request: F,
    output: &mut Vec<(usize, VlackuRequest)>,
    has_blank_request: &mut bool,
) where
    F: Fn(&str) -> VlackuRequest,
{
    let values = matches
        .get_many::<String>(id)
        .map(|values| values.cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    let indices = matches
        .indices_of(id)
        .map(|indices| indices.collect::<Vec<_>>())
        .unwrap_or_default();
    for (index, value) in indices.into_iter().zip(values) {
        let value = value.trim();
        if value.is_empty() {
            *has_blank_request = true;
        } else {
            output.push((index, make_request(value)));
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone)]
pub struct JvozbaInput {
    pub cmevla: bool,
    pub sources: Vec<JvozbaSourceInput>,
}

impl Args for JvozbaInput {
    #[requires(true)]
    #[ensures(true)]
    fn augment_args(command: ClapCommand) -> ClapCommand {
        augment_jvozba_args(command)
    }

    #[requires(true)]
    #[ensures(true)]
    fn augment_args_for_update(command: ClapCommand) -> ClapCommand {
        augment_jvozba_args(command)
    }
}

impl FromArgMatches for JvozbaInput {
    #[requires(true)]
    #[ensures(ret.is_ok())]
    fn from_arg_matches(matches: &ArgMatches) -> std::result::Result<Self, clap::Error> {
        Ok(parse_jvozba_matches(matches))
    }

    #[requires(true)]
    #[ensures(ret.is_ok())]
    fn update_from_arg_matches(
        &mut self,
        matches: &ArgMatches,
    ) -> std::result::Result<(), clap::Error> {
        *self = parse_jvozba_matches(matches);
        Ok(())
    }
}

#[requires(true)]
#[ensures(true)]
fn augment_jvozba_args(command: ClapCommand) -> ClapCommand {
    command
        .arg(Arg::new("cmevla").long("cmevla").action(ArgAction::SetTrue))
        .arg(
            Arg::new("rafsi")
                .long("rafsi")
                .value_name("RAFSI")
                .action(ArgAction::Append),
        )
        .arg(
            Arg::new("parts")
                .value_name("WORD")
                .action(ArgAction::Append)
                .num_args(0..),
        )
}

#[requires(true)]
#[ensures(true)]
fn parse_jvozba_matches(matches: &ArgMatches) -> JvozbaInput {
    let mut ordered_sources = Vec::new();
    collect_ordered_jvozba_sources(
        matches,
        "parts",
        JvozbaSourceInput::Word,
        &mut ordered_sources,
    );
    collect_ordered_jvozba_sources(
        matches,
        "rafsi",
        JvozbaSourceInput::FixedRafsi,
        &mut ordered_sources,
    );
    ordered_sources.sort_by_key(|(index, _)| *index);
    JvozbaInput {
        cmevla: matches.get_flag("cmevla"),
        sources: ordered_sources
            .into_iter()
            .map(|(_, source)| source)
            .collect(),
    }
}

#[requires(true)]
#[ensures(true)]
fn collect_ordered_jvozba_sources<F>(
    matches: &ArgMatches,
    id: &'static str,
    make_source: F,
    output: &mut Vec<(usize, JvozbaSourceInput)>,
) where
    F: Fn(String) -> JvozbaSourceInput,
{
    let values = matches
        .get_many::<String>(id)
        .map(|values| values.cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    let indices = matches
        .indices_of(id)
        .map(|indices| indices.collect::<Vec<_>>())
        .unwrap_or_default();
    for (index, value) in indices.into_iter().zip(values) {
        output.push((index, make_source(value)));
    }
}

#[requires(true)]
#[ensures(true)]
fn joined_query_text(query: &[String]) -> String {
    query.join(" ")
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn input_source_label(file: Option<&PathBuf>, stdin: bool) -> String {
    match file {
        Some(path) => path.display().to_string(),
        None if stdin => "<stdin>".to_owned(),
        None => "<input>".to_owned(),
    }
}

#[requires(!source_label.is_empty())]
#[requires(diagnostic_terminal_width > 0)]
#[ensures(diagnostics.is_empty() -> (!ret.is_err() && ret.as_ref().is_ok_and(String::is_empty)))]
#[ensures(!diagnostics.is_empty() -> (!ret.is_err() && ret.as_ref().is_ok_and(|text| !text.is_empty())))]
fn render_source_diagnostics(
    source_label: &str,
    source: &IndexedSource<'_>,
    diagnostics: &[Diagnostic],
    color_enabled: bool,
    diagnostic_detail: DiagnosticDetailMode,
    glyphs: GlyphStyle,
    diagnostic_terminal_width: usize,
) -> Result<String> {
    render_source_diagnostics_with_limit(
        source_label,
        source,
        diagnostics,
        color_enabled,
        diagnostic_detail,
        glyphs,
        diagnostic_terminal_width,
        ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    )
}

#[requires(!source_label.is_empty())]
#[requires(diagnostic_terminal_width > 0)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
fn render_source_diagnostics_with_limit(
    source_label: &str,
    source: &IndexedSource<'_>,
    diagnostics: &[Diagnostic],
    color_enabled: bool,
    diagnostic_detail: DiagnosticDetailMode,
    glyphs: GlyphStyle,
    diagnostic_terminal_width: usize,
    limit: ByteLimit,
) -> Result<String> {
    render_indexed_diagnostics_with_limit(
        source_label,
        source,
        diagnostics,
        new!(DiagnosticRenderOptions {
            color: color_enabled,
            detail: diagnostic_detail,
            glyphs,
            terminal_width: diagnostic_terminal_width,
        }),
        limit,
    )
    .map_err(|error| anyhow!(error))
}

#[requires(true)]
#[ensures(ret.len() == warnings.len())]
fn morphology_warning_diagnostics(
    warnings: &[MorphologyWarning],
    source_id: Option<SourceId>,
    source: &IndexedSource<'_>,
) -> Vec<Diagnostic> {
    warnings
        .iter()
        .map(|warning| {
            warning
                .to_indexed_diagnostic(source_id.clone(), source)
                .expect("morphology warning offsets belong to the parser source")
        })
        .collect()
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|parsed| parsed.filter.as_ref().is_none_or(|filter| !filter.name.is_empty())) || ret.is_err())]
fn parse_trace_spec(spec: &str) -> Result<CliParsedTraceSpec> {
    if spec.is_empty() {
        bail!("invalid trace specification: empty value");
    }
    // A sign is routed to the level parser so `+3` gets a level error, not an unknown-filter error.
    if spec
        .strip_prefix(['+', '-'])
        .unwrap_or(spec)
        .bytes()
        .all(|byte| byte.is_ascii_digit())
    {
        return Ok(CliParsedTraceSpec {
            level: parse_trace_level(spec)?,
            filter: None,
        });
    }
    if let Some((filter, level)) = spec.split_once(':') {
        if filter.is_empty() || level.is_empty() {
            bail!("invalid trace specification `{spec}`. Use --trace=N or --trace=NAME[:N]");
        }
        return Ok(CliParsedTraceSpec {
            level: parse_trace_level(level)?,
            filter: Some(TraceFilter::new(filter.to_owned())),
        });
    }
    Ok(CliParsedTraceSpec {
        level: TraceLevel::All,
        filter: Some(TraceFilter::new(spec.to_owned())),
    })
}

#[requires(true)]
#[ensures(ret.to_string().contains("Use a level from 1 to 4"))]
#[ensures(ret.to_string().contains(level))]
fn invalid_trace_level(level: &str) -> anyhow::Error {
    anyhow!("invalid trace level `{level}`. Use a level from 1 to 4")
}

#[requires(true)]
#[ensures(match ret.as_ref() {
    Ok(parsed) => {
        (1..=4).contains(&parsed.number())
            && !level.is_empty()
            && level.bytes().all(|byte| byte.is_ascii_digit())
            && level.parse() == Ok(parsed.number())
    }
    Err(error) => !error.to_string().is_empty(),
})]
fn parse_trace_level(level: &str) -> Result<TraceLevel> {
    if level.is_empty() || !level.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid_trace_level(level));
    }
    let Ok(value) = level.parse::<u8>() else {
        return Err(invalid_trace_level(level));
    };
    TraceLevel::from_number(value).map_err(|_| invalid_trace_level(level))
}

#[requires(true)]
#[ensures(ret -> !name.is_empty())]
fn is_known_trace_filter(name: &str, command: CliTraceCommand, phase: TracePhase) -> bool {
    cli_trace_filter_groups(command, phase)
        .flat_map(CliTraceFilterGroup::filters)
        .any(|filter| filter.name == name)
}

#[requires(true)]
#[ensures(match ret.as_ref() {
    Ok(parsed) => parsed.command == command && parsed.spec.as_ref() == trace,
    Err(error) => !error.to_string().is_empty(),
})]
fn cli_trace_config(
    trace: Option<&CliParsedTraceSpec>,
    command: CliTraceCommand,
    requested_phase: Option<CliTracePhase>,
    trace_limit: Option<usize>,
    trace_list: bool,
) -> Result<CliTrace> {
    let limit = trace_limit.unwrap_or(DEFAULT_TRACE_LIMIT);
    if limit == 0 {
        bail!("--trace-limit must be greater than 0");
    }
    let trace_enabled = trace.is_some();
    if trace_list && trace_enabled {
        bail!("`--trace-list` cannot be combined with `--trace`");
    }
    if trace_limit.is_some() && !trace_enabled {
        bail!("`--trace-limit` requires `--trace`");
    }
    if requested_phase.is_some() && !trace_enabled && !trace_list {
        bail!("`--trace-phase` requires `--trace` or `--trace-list`");
    }
    let phase = command.phase(requested_phase.map(TracePhase::from));
    if !command.supports_phase(phase) {
        bail!(
            "`--trace-phase {}` is not supported with `{}`",
            trace_phase_argument(phase),
            command.name()
        );
    }
    if let Some(filter) = trace.and_then(|spec| spec.filter.as_ref())
        && !is_known_trace_filter(&filter.name, command, phase)
    {
        bail!(
            "trace filter `{}` is unavailable for `{}` in the {} phase. Use `--trace-list` with the same phase to see available filters.",
            filter.name,
            command.name(),
            trace_phase_argument(phase),
        );
    }
    Ok(new!(CliTrace {
        command,
        phase,
        limit,
        spec: trace.cloned(),
    }))
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn trace_phase_argument(phase: TracePhase) -> &'static str {
    match phase {
        TracePhase::Morphology => "morphology",
        TracePhase::Syntax => "syntax",
        TracePhase::All => "all",
    }
}

#[invariant(*phase != TracePhase::All, "a filter group is one phase")]
struct CliTraceFilterGroup {
    phase: TracePhase,
}

impl CliTraceFilterGroup {
    #[requires(self.phase != TracePhase::All)]
    #[ensures(matches!(
        (self.phase, ret),
        (TracePhase::Morphology, TraceEntryPoint::RecoveredMorphology)
            | (TracePhase::Syntax, TraceEntryPoint::Syntax)
    ))]
    fn entry_point(&self) -> TraceEntryPoint {
        match self.phase {
            TracePhase::Morphology => TraceEntryPoint::RecoveredMorphology,
            TracePhase::Syntax => TraceEntryPoint::Syntax,
            // `All` selects both phases. It is not one group.
            TracePhase::All => unreachable!("a trace filter group is one phase"),
        }
    }

    #[requires(self.phase != TracePhase::All)]
    #[ensures(ret.as_ptr() == match self.phase {
        TracePhase::Morphology => MORPHOLOGY_TRACE_FILTERS.as_slice().as_ptr(),
        TracePhase::Syntax => SYNTAX_TRACE_FILTERS.as_slice().as_ptr(),
        TracePhase::All => std::ptr::null(),
    })]
    fn registry(&self) -> &'static [TraceFilterRegistration] {
        match self.phase {
            TracePhase::Morphology => MORPHOLOGY_TRACE_FILTERS.as_slice(),
            TracePhase::Syntax => SYNTAX_TRACE_FILTERS.as_slice(),
            // `All` selects both phases. It is not one group.
            TracePhase::All => unreachable!("a trace filter group is one phase"),
        }
    }

    #[requires(self.phase != TracePhase::All)]
    #[ensures(true)]
    fn filters(self) -> impl Iterator<Item = &'static TraceFilterRegistration> {
        let entry_point = self.entry_point();
        let registry = self.registry();
        registry
            .iter()
            .filter(move |filter| filter.entry_points.contains(&entry_point))
    }
}

#[requires(true)]
#[ensures(true)]
fn cli_trace_filter_groups(
    command: CliTraceCommand,
    phase: TracePhase,
) -> impl Iterator<Item = CliTraceFilterGroup> {
    [
        new!(CliTraceFilterGroup {
            phase: TracePhase::Morphology,
        }),
        new!(CliTraceFilterGroup {
            phase: TracePhase::Syntax,
        }),
    ]
    .into_iter()
    .filter(move |group| command.supports_phase(group.phase) && phase.includes(group.phase))
}

#[requires(true)]
#[ensures(ret.is_empty() || ret.ends_with('\n'))]
fn render_cli_trace(report: Option<&TraceReport>, color_enabled: bool) -> String {
    report.map_or_else(String::new, |report| {
        render_trace_report(
            report,
            TraceRenderOptions {
                color: color_enabled,
            },
        )
    })
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn dialect_definition(source: Option<&str>) -> Result<DialectDefinition> {
    source.map_or_else(
        || Ok(DialectDefinition::default()),
        |source| {
            parse_dialect_selection_formula(&DialectSettings::default(), source)
                .map_err(|error| anyhow!(error))
        },
    )
}

#[requires(true)]
#[ensures(true)]
fn cli_glyph_style(ascii: bool) -> GlyphStyle {
    if ascii {
        GlyphStyle::Ascii
    } else {
        GlyphStyle::Unicode
    }
}

#[requires(true)]
#[ensures(true)]
fn cli_diagnostic_detail(detailed_errors: bool) -> DiagnosticDetailMode {
    if detailed_errors {
        DiagnosticDetailMode::Detailed
    } else {
        DiagnosticDetailMode::Summary
    }
}

#[requires(true)]
#[ensures(true)]
fn phoneme_render_options(
    mark_stress: Option<CliStressMark>,
    mark_glides: Option<CliGlideMark>,
    glyphs: GlyphStyle,
    orthography: Orthography,
) -> PhonemeRenderOptions {
    let default = match glyphs {
        GlyphStyle::Unicode => PhonemeRenderOptions::default(),
        GlyphStyle::Ascii => PhonemeRenderOptions {
            mark_stress: StressMark::None,
            mark_glides: GlideMark::None,
        },
    };
    // Cyrillic and Zbalermorna spell a glide with its own letter, so the
    // transliteration needs the glides marked, as in the web app.
    phoneme_render_options_for_orthography(
        orthography.into(),
        PhonemeRenderOptions {
            mark_stress: mark_stress
                .map(StressMark::from)
                .unwrap_or(default.mark_stress),
            mark_glides: mark_glides
                .map(GlideMark::from)
                .unwrap_or(default.mark_glides),
        },
    )
}

/// Reject `--orthography` values that the output cannot honor.
///
/// Latin is always accepted. A non-Latin orthography needs a format whose
/// renderer writes Lojban words in that orthography, Unicode output, and
/// marked glides, because Cyrillic and Zbalermorna spell a glide with its own
/// letter.
#[requires(!supported_formats.is_empty())]
#[ensures(orthography == Orthography::Latin -> ret.is_ok())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn validate_orthography(
    orthography: Orthography,
    format_supported: bool,
    supported_formats: &str,
    glyphs: GlyphStyle,
    mark_glides: Option<CliGlideMark>,
) -> Result<()> {
    if orthography == Orthography::Latin {
        return Ok(());
    }
    let name = orthography.name();
    if !format_supported {
        bail!("`--orthography {name}` is only supported with {supported_formats}");
    }
    if glyphs == GlyphStyle::Ascii {
        bail!("`--ascii` is not compatible with `--orthography {name}`");
    }
    if matches!(mark_glides, Some(CliGlideMark::None)) {
        bail!("`--mark-glides none` is not compatible with `--orthography {name}`");
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn validate_vlasei_options(input: &VlaseiInput, glyphs: GlyphStyle) -> Result<()> {
    validate_orthography(
        input.orthography,
        input.format.supports_orthography(),
        "`--format tree` or `--format brackets`",
        glyphs,
        input.mark_glides,
    )?;
    if input.format == VlaseiFormat::Ipa && glyphs == GlyphStyle::Ascii {
        return Err(anyhow!("`--ascii` is not compatible with `--format ipa`"));
    }
    validate_ascii_phoneme_projection(input.mark_stress, input.mark_glides, glyphs)?;
    // `--show-refs` is intentionally absent from vlasei: morphology has no
    // place-structure references, so the flag is only defined for `gentufa`.
    input.format.indentation_support().validate_cli(
        input.indent,
        "`--indent` is only supported with raw, JSON, and tree output",
    )?;
    match input.format {
        VlaseiFormat::Raw if glyphs == GlyphStyle::Unicode => {
            validate_no_phoneme_projection(input.mark_stress, input.mark_glides, "raw")?;
        }
        VlaseiFormat::Ipa => {
            validate_no_phoneme_projection(input.mark_stress, input.mark_glides, "IPA")?;
        }
        VlaseiFormat::Raw | VlaseiFormat::Json | VlaseiFormat::Tree | VlaseiFormat::Brackets => {}
    }
    if !input.format.supports_spans() {
        validate_not_present(
            input.show_spans,
            "`--show-spans` is only supported with `--format tree`",
        )?;
    }
    if !input.format.supports_decompose_lujvo() {
        validate_not_present(
            input.decompose_lujvo,
            "`--decompose-lujvo` is only supported with `--format tree` or `--format brackets`",
        )?;
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
#[ensures(ret.is_ok() -> (!input.show_defs || input.format.supports_defs()))]
fn validate_gentufa_options(input: &GentufaInput, glyphs: GlyphStyle) -> Result<()> {
    // JSON and raw output are Latin data, so only the display formats take
    // another orthography.
    validate_orthography(
        input.orthography,
        input.format.supports_orthography(),
        "`--format tree`, `--format brackets`, `--format plain`, `--format mekso/gfm`, `--format mekso/mathml`, or `--format blocks`",
        glyphs,
        input.mark_glides,
    )?;
    // `--ascii` selects ASCII TeX notation. MathML has no such notation.
    if input.format == GentufaFormat::MeksoMathml && glyphs == GlyphStyle::Ascii {
        return Err(anyhow!(
            "`--ascii` is not compatible with `--format mekso/mathml`"
        ));
    }
    validate_ascii_phoneme_projection(input.mark_stress, input.mark_glides, glyphs)?;
    if !input.format.supports_image_options() {
        validate_not_present(
            input.output_type.is_some(),
            "`--output-type` is only supported with `--format blocks`",
        )?;
        validate_not_present(
            input.show_glosses,
            "`--show-glosses` is only supported with `--format blocks`",
        )?;
        // `show_compounds` is false exactly when `--no-compounds` was typed.
        validate_not_present(
            !input.show_compounds,
            "`--no-compounds` is only supported with `--format blocks`",
        )?;
    }
    input.format.indentation_support().validate_cli(
        input.indent,
        "`--indent` is only supported with raw, JSON, tree, and mekso/mathml output",
    )?;
    if input.format == GentufaFormat::Raw && glyphs == GlyphStyle::Unicode {
        validate_no_phoneme_projection(input.mark_stress, input.mark_glides, "raw")?;
    }
    if !input.format.supports_defs() && input.show_defs {
        if input.format == GentufaFormat::Blocks {
            bail!("`--show-defs` is not supported with `--format blocks`");
        }
        bail!(
            "--show-defs requires a text format and cannot be used with --format {}",
            input.format.cli_name()
        );
    }
    if !input.format.supports_spans() {
        validate_not_present(
            input.show_spans,
            "`--show-spans` is only supported with `--format tree`",
        )?;
    }
    if !input.format.supports_refs() {
        validate_not_present(
            input.show_refs,
            "`--show-refs` is only supported with `--format tree`",
        )?;
    }
    if !input.format.supports_elided() {
        // Raw dumps the parsed model, in which elided terminators do not
        // exist (the other renderers synthesize them), so the flag could
        // never take effect.
        validate_not_present(
            input.show_elided,
            "`--show-elided` is not supported with `--format raw`",
        )?;
    }
    if !input.format.supports_decompose_lujvo() {
        validate_not_present(
            input.decompose_lujvo,
            "`--decompose-lujvo` is only supported with `--format tree`, `--format brackets`, `--format plain`, `--format mekso/gfm`, or `--format mekso/mathml`",
        )?;
    }
    if input.format.supports_image_options() {
        let _ = resolve_gentufa_blocks_output_type(input)?;
    }
    Ok(())
}

#[requires(input.format == GentufaFormat::Blocks)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn resolve_gentufa_blocks_output_type(input: &GentufaInput) -> Result<GentufaImageOutputType> {
    if let Some(output_type) = input.output_type {
        return Ok(output_type);
    }
    let Some(path) = input.output_file.as_ref() else {
        return Ok(GentufaImageOutputType::Svg);
    };
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.trim().to_ascii_lowercase());
    match extension.as_deref() {
        Some("svg") => Ok(GentufaImageOutputType::Svg),
        Some("png") => Ok(GentufaImageOutputType::Png),
        Some(extension) if !extension.is_empty() => Err(anyhow!(
            "cannot infer gentufa blocks output type from extension `.{extension}`; use `--output-type svg` or `--output-type png`"
        )),
        _ => Err(anyhow!(
            "cannot infer gentufa blocks output type without a .svg or .png extension; use `--output-type svg` or `--output-type png`"
        )),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn validate_ascii_phoneme_projection(
    mark_stress: Option<CliStressMark>,
    mark_glides: Option<CliGlideMark>,
    glyphs: GlyphStyle,
) -> Result<()> {
    if glyphs == GlyphStyle::Unicode {
        return Ok(());
    }
    if matches!(
        mark_stress,
        Some(CliStressMark::Acute | CliStressMark::Caps)
    ) {
        return Err(anyhow!(
            "`--ascii` is not compatible with `--mark-stress acute` or `--mark-stress caps`"
        ));
    }
    if matches!(mark_glides, Some(CliGlideMark::Breve)) {
        return Err(anyhow!(
            "`--ascii` is not compatible with `--mark-glides breve`"
        ));
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn validate_no_indent(indent: Option<Indentation>, message: &str) -> Result<()> {
    if indent.is_some() {
        return Err(anyhow!(message.to_owned()));
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn validate_not_present(value: bool, message: &str) -> Result<()> {
    if value {
        return Err(anyhow!(message.to_owned()));
    }
    Ok(())
}

#[requires(!output_format.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn validate_no_phoneme_projection(
    mark_stress: Option<CliStressMark>,
    mark_glides: Option<CliGlideMark>,
    output_format: &str,
) -> Result<()> {
    if mark_stress.is_some() || mark_glides.is_some() {
        return Err(anyhow!(
            "`--mark-stress` and `--mark-glides` are not supported with {output_format} output"
        ));
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn validate_raw_indent(indent: Option<Indentation>) -> Result<()> {
    if let Some(indent) = indent
        && indent.spaces() != 0
    {
        return Err(anyhow!(
            "`--indent` for raw output only supports `0`, because Rust Debug formatting only supports pretty or compact output"
        ));
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn write_debug_output<W: Write, T: jbotci_tree::pretty_debug::PrettyDebug + ?Sized>(
    stdout: &mut W,
    value: &T,
    indent: Option<Indentation>,
) -> Result<()> {
    if indent == Some(Indentation::compact()) {
        jbotci_tree::pretty_debug::CompactDebug(value).write_io(stdout)?;
        stdout.write_all(b"\n")?;
    } else {
        jbotci_tree::pretty_debug::RawDebug(value).write_io(stdout)?;
        stdout.write_all(b"\n")?;
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn read_text_input(
    file: Option<&PathBuf>,
    text: &[String],
    stdin_text: Option<&str>,
) -> Result<String> {
    match (file, text.is_empty()) {
        (Some(path), _) => fs::read_to_string(path)
            .map_err(|source| anyhow!("failed to read `{}`: {source}", path.display())),
        (None, false) => Ok(text.join(" ")),
        (None, true) => {
            if let Some(input) = stdin_text {
                return Ok(input.to_owned());
            }
            let mut input = String::new();
            let mut stdin = std::io::stdin();
            stdin
                .read_to_string(&mut input)
                .map_err(|source| anyhow!("failed to read stdin: {source}"))?;
            Ok(input)
        }
    }
}

#[cfg(test)]
mod dialect_help_tests {
    use bityzba::requires;

    #[test]
    #[requires(true)]
    #[bityzba::ensures(true)]
    fn dialect_help_contains_every_feature_description() {
        for feature in jbotci_dialect::DialectFeature::all() {
            assert!(super::DIALECT_HELP.contains(feature.description()));
        }
        for example in [
            "ko'a na joi ko'e broda",
            "ci su'i re prenu cu klama",
            "li lu'e pa su'i re lu'u lo'o",
            "mi panzi be ny ci mei",
            "Omit the option for standard Lojban.",
        ] {
            assert!(super::DIALECT_HELP.contains(example));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dialect_help_names_every_grammar_feature() {
        for feature in jbotci_dialect::DialectFeature::all() {
            assert!(
                super::DIALECT_HELP.contains(feature.name()),
                "--dialect help does not name {feature}"
            );
        }
    }
}
