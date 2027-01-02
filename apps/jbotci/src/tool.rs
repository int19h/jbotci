use super::*;
use bityzba::contract_trait;
use jbotci_output::Indentation;
use schemars::transform::{Transform, transform_subschemas};
use schemars::{JsonSchema, Schema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use jbotci_embeddings::native::NativeEmbeddingSearchService as ToolEmbeddingSearchService;
pub const TOOL_DEFAULT_EMBEDDING_MODEL_KEY: &str = DEFAULT_MODEL_KEY;

/// Search operations used by tool commands.
#[contract_trait]
pub trait ToolEmbeddingSearch: std::fmt::Debug {
    #[requires(!query.trim().is_empty() && count > 0)]
    #[ensures(true)]
    fn vlacku_hits(
        &mut self,
        query: &str,
        count: usize,
        filter: &mut dyn FnMut(usize) -> bool,
    ) -> std::result::Result<
        Vec<jbotci_embeddings::DictionarySemanticHit>,
        jbotci_embeddings::EmbeddingError,
    >;

    #[requires(!query.trim().is_empty())]
    #[ensures(true)]
    fn cukta_output(
        &mut self,
        chunks: &[jbotci_cll::CllSearchChunk],
        query: &str,
        window: CuktaSearchWindow,
        targets: CuktaTargetFilter,
    ) -> std::result::Result<jbotci_cll::CuktaSearchOutput, jbotci_embeddings::EmbeddingError>;
}

#[contract_trait]
impl ToolEmbeddingSearch for ToolEmbeddingSearchService {
    fn vlacku_hits(
        &mut self,
        query: &str,
        count: usize,
        filter: &mut dyn FnMut(usize) -> bool,
    ) -> std::result::Result<
        Vec<jbotci_embeddings::DictionarySemanticHit>,
        jbotci_embeddings::EmbeddingError,
    > {
        self.semantic_vlacku_hits_filtered(query, count, filter)
    }

    fn cukta_output(
        &mut self,
        chunks: &[jbotci_cll::CllSearchChunk],
        query: &str,
        window: CuktaSearchWindow,
        targets: CuktaTargetFilter,
    ) -> std::result::Result<jbotci_cll::CuktaSearchOutput, jbotci_embeddings::EmbeddingError> {
        self.semantic_cukta_output(chunks, query, window, targets)
    }
}

/// A load error shared by requests that use the same search service.
#[invariant(true)]
#[derive(Debug, Clone)]
pub struct ToolEmbeddingLoadError(pub std::sync::Arc<anyhow::Error>);

impl PartialEq for ToolEmbeddingLoadError {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Display for ToolEmbeddingLoadError {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

impl std::error::Error for ToolEmbeddingLoadError {}

/// Generate the model-facing JSON schema for a production tool request.
#[requires(true)]
#[ensures(ret.is_object())]
#[ensures(!json_value_contains_key(&ret, "$ref"))]
#[ensures(!json_value_contains_key(&ret, "$defs"))]
pub fn tool_request_schema<T>() -> Value
where
    T: JsonSchema,
{
    // Inline every subschema. The MCP clients we target (including chatbot
    // harnesses) do not resolve `$ref`/`$defs`, so each referenced enum and
    // nested struct must be expanded in place. The tool request types are all
    // non-recursive, so full inlining terminates. This also keeps every field's
    // and enum variant's doc comment as an inline `description`.
    //
    // `StringEnumTypeTransform` then restores an explicit `type: "string"` on the
    // inlined enums (schemars omits it on a documented `oneOf` of consts).
    let mut settings = schemars::generate::SchemaSettings::default();
    settings.inline_subschemas = true;
    settings.transforms.push(Box::new(StringEnumTypeTransform));
    let generator = schemars::generate::SchemaGenerator::new(settings);
    serde_json::to_value(generator.into_root_schema_for::<T>())
        .expect("generated tool request schema serializes to JSON")
}

/// schemars renders a *documented* unit enum as a `oneOf` of
/// `{ "type": "string", "const": … }` — and, unlike the plain `{ "type":
/// "string", "enum": [...] }` it emits for an *undocumented* enum, it omits the
/// `type` at the enclosing level. The schema is still valid (the string type is
/// implied by every branch), but schema viewers and tool layers that read the
/// property-level `type` find none and present the field as untyped ("any").
/// This schemars [`Transform`] declares an explicit `type: "string"` alongside
/// the `oneOf`, keeping the per-variant descriptions.
#[invariant(true)]
#[derive(Clone, Debug)]
struct StringEnumTypeTransform;

impl Transform for StringEnumTypeTransform {
    #[requires(true)]
    #[ensures(true)]
    fn transform(&mut self, schema: &mut Schema) {
        if let Some(object) = schema.as_object_mut() {
            let is_string_const_enum =
                object
                    .get("oneOf")
                    .and_then(Value::as_array)
                    .is_some_and(|variants| {
                        !variants.is_empty()
                            && variants.iter().all(|variant| {
                                variant.get("const").is_some()
                                    && variant.get("type").and_then(Value::as_str) == Some("string")
                            })
                    });
            if is_string_const_enum && !object.contains_key("type") {
                object.insert("type".to_owned(), Value::String("string".to_owned()));
            }
        }
        // Recurse through nested subschemas (properties, array items, …).
        transform_subschemas(self, schema);
    }
}

#[requires(!key.is_empty())]
#[ensures(true)]
fn json_value_contains_key(value: &Value, key: &str) -> bool {
    match value {
        Value::Object(object) => object.iter().any(|(object_key, object_value)| {
            object_key == key || json_value_contains_key(object_value, key)
        }),
        Value::Array(items) => items.iter().any(|item| json_value_contains_key(item, key)),
        _ => false,
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolStatus {
    Success,
    Failure,
    ValidMissing,
    InvalidInput,
}

impl ToolStatus {
    #[requires(true)]
    #[ensures(ret == (*self == Self::Success))]
    pub fn is_success(&self) -> bool {
        *self == Self::Success
    }
}

impl From<CliStatus> for ToolStatus {
    #[requires(true)]
    #[ensures(true)]
    fn from(value: CliStatus) -> Self {
        match value {
            CliStatus::Success => Self::Success,
            CliStatus::Failure => Self::Failure,
            CliStatus::ValidMissing => Self::ValidMissing,
            CliStatus::InvalidInput => Self::InvalidInput,
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRenderedOutput {
    pub status: ToolStatus,
    pub stdout: Vec<u8>,
    pub stderr: String,
    pub content_type: Option<String>,
}

impl ToolRenderedOutput {
    #[requires(stderr.is_empty() || stderr.ends_with('\n'))]
    #[ensures(ret.status == ToolStatus::from(status))]
    fn new(
        status: CliStatus,
        stdout: Vec<u8>,
        stderr: String,
        content_type: Option<&'static str>,
    ) -> Self {
        Self {
            status: status.into(),
            stdout,
            stderr,
            content_type: content_type.map(str::to_owned),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn stdout_text(&self) -> std::result::Result<&str, std::str::Utf8Error> {
        std::str::from_utf8(&self.stdout)
    }
}

#[invariant(true)]
#[derive(Debug)]
pub struct ToolExecutionContext<'a> {
    embedding_search: Option<&'a mut dyn ToolEmbeddingSearch>,
    embedding_search_error: Option<anyhow::Error>,
}

impl<'a> ToolExecutionContext<'a> {
    #[requires(true)]
    #[ensures(ret.embedding_search.is_none())]
    pub fn stateless() -> Self {
        Self {
            embedding_search: None,
            embedding_search_error: None,
        }
    }

    #[requires(true)]
    #[ensures(ret.embedding_search.is_some())]
    pub fn with_embedding_search(embedding_search: &'a mut dyn ToolEmbeddingSearch) -> Self {
        Self {
            embedding_search: Some(embedding_search),
            embedding_search_error: None,
        }
    }

    #[requires(!message.trim().is_empty())]
    #[ensures(ret.embedding_search.is_none())]
    pub fn embedding_search_unavailable(message: String) -> Self {
        Self {
            embedding_search: None,
            embedding_search_error: Some(anyhow!(message)),
        }
    }

    #[requires(true)]
    #[ensures(ret.embedding_search.is_none())]
    pub fn with_embedding_search_error(error: anyhow::Error) -> Self {
        Self {
            embedding_search: None,
            embedding_search_error: Some(error),
        }
    }

    #[requires(true)]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    pub(super) fn embedding_search(
        &mut self,
    ) -> Result<Option<&mut (dyn ToolEmbeddingSearch + 'a)>> {
        if let Some(error) = self.embedding_search_error.take() {
            return Err(error);
        }
        Ok(self.embedding_search.as_deref_mut())
    }
}

/// Output format for a `gentufa` syntax parse. Text formats are the most
/// readable and token-efficient; `svg`/`png` return a rendered diagram image.
#[invariant(::Tree => true)]
#[invariant(::Brackets => true)]
#[invariant(::Raw => true)]
#[invariant(::Json => true)]
#[invariant(::Svg => true)]
#[invariant(::Png => true)]
#[invariant(::Plain => true)]
#[invariant(::MeksoGfm => true)]
#[invariant(::MeksoMathml => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ToolGentufaFormat {
    /// Indented, labelled syntax tree (the default). Shows every grammatical
    /// node (bridi, sumti, selbri, …) and is the clearest format for reasoning
    /// about structure.
    Tree,
    /// Compact nested-bracket notation on one line, e.g. `([lo nánmu] cu
    /// kláma)`. Most token-efficient; omits node-type labels.
    Brackets,
    /// The same normalized words as `brackets`, with single spaces and no
    /// structural brackets. Supports the same elision, decomposition, and
    /// definition options.
    Plain,
    /// Normalized words with TeX math in GitHub-flavored Markdown, ready to
    /// paste into GitHub. The result is always Markdown source.
    #[serde(rename = "mekso/gfm")]
    MeksoGfm,
    /// Normalized words with each formula as MathML, as an HTML fragment.
    /// `indent` sets the spaces per level of the MathML (default 2; 0 writes
    /// each formula on one line).
    #[serde(rename = "mekso/mathml")]
    MeksoMathml,
    /// Verbose debug dump of the raw parser AST. For troubleshooting the parser
    /// itself, not normal use.
    Raw,
    /// The full parse tree as structured JSON, for programmatic consumers.
    Json,
    /// Constituency diagram as SVG source, returned as text (XML you can read or
    /// embed in a page). Use `png` if you want a directly displayable image.
    Svg,
    /// Constituency diagram rendered as a PNG image (best for direct display).
    Png,
}

impl Default for ToolGentufaFormat {
    #[requires(true)]
    #[ensures(ret == ToolGentufaFormat::Tree)]
    fn default() -> Self {
        Self::Tree
    }
}

/// Parse Lojban text into a syntax (grammar) tree. This runs the full grammar
/// parser, so it is the authoritative way to see how a sentence is structured
/// and where each word fits. For word-level (morphology) analysis only, use
/// `vlasei` instead. Recoverable syntax failures return the partial result in
/// the requested format alongside diagnostics, without definitions, except
/// `png`, which returns diagnostics only.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct ToolGentufaRequest {
    /// The Lojban text to parse. May be a word, a sentence, or several
    /// sentences.
    pub text: String,
    /// How to render the parse. Defaults to the readable `tree`.
    #[serde(default)]
    pub format: ToolGentufaFormat,
    /// Optional dialect selector: a builtin dialect name (e.g.
    /// `cbm`, `ce-ki-tau`) or a parenthesized formula combining them, e.g.
    /// `(cbm ce-ki-tau)`. In a formula, `+NAME` turns on one grammar feature:
    /// for example, `(+na-joik)` reads NA before JOI as one connective, as
    /// camxes-exp does. With `be-keeps-place-numbers`, fe can name the second
    /// place again after be fills it. Omit for standard Lojban.
    #[serde(default)]
    pub dialect: Option<String>,
    /// Prepend full dictionary definitions to `tree`, `brackets`, `plain`,
    /// `mekso/gfm`, and `mekso/mathml` output. Definitions are on by default.
    /// Set this to `false` to save tokens. The flag is suppressed for `raw`,
    /// `json`, `svg`, and `png`, and recovery parses omit definitions.
    #[serde(default = "tool_show_defs_default")]
    pub show_defs: bool,
    /// Annotate each node with its source byte span in `tree` output. Off by
    /// default. Ignored for other formats.
    #[serde(default)]
    pub show_spans: bool,
    /// Show place-structure cross-references in `tree` output, e.g. `k⟨1⟩`
    /// marking which sumti fills place 1 of selbri `k`. On by default for
    /// `tree`, and ignored for other formats.
    #[serde(default)]
    #[schemars(
        schema_with = "tool_show_refs_schema",
        default = "tool_show_refs_default"
    )]
    pub show_refs: Option<bool>,
    /// Show the terminators the grammar elides (omits implicitly), e.g. `vau`
    /// and `ku`, as if they had been written. Off by default. Ignored for `raw`,
    /// which dumps the parsed model in which elided terminators do not exist.
    #[serde(default)]
    pub show_elided: bool,
    /// Add an English gloss row under each word of the `svg`/`png` diagram. Off
    /// by default. Only affects `svg`/`png`; ignored for other formats.
    #[serde(default)]
    pub show_glosses: bool,
    /// Merge dictionary-attested compounds such as `pa moi` or `batke zei uidje`
    /// into a single leaf of the `svg`/`png` diagram. On by default; set this to
    /// `false` to keep every word as its own leaf. Only affects `svg`/`png`;
    /// ignored for other formats.
    #[serde(default = "tool_show_compounds_default")]
    pub show_compounds: bool,
    /// Break compound words (lujvo) into their component rafsi in `tree`,
    /// `brackets`, `plain`, `mekso/gfm`, and `mekso/mathml` output. Off by
    /// default. Ignored for `raw`, `json`, `svg`, and `png`.
    #[serde(default)]
    pub decompose_lujvo: bool,
    /// Spaces per indent level, from 0 through 8, for `tree`, `json`, and
    /// `mekso/mathml`. For `raw`, `0` selects compact output and widths 1
    /// through 8 are ignored. Ignored for `brackets`, `plain`, `mekso/gfm`,
    /// `svg`, and `png`. Omit for the standard width.
    #[serde(default)]
    #[schemars(schema_with = "tool_indent_schema")]
    pub indent: Option<Indentation>,
    /// Orthography of the Lojban words: `latin` (the default), `cyrillic` or
    /// `zbalermorna`. It applies to `tree`, `brackets`, `plain`, `mekso/gfm`,
    /// `mekso/mathml`, `svg` and `png`, and is ignored for `json` and `raw`,
    /// which stay Latin data.
    /// Zbalermorna letters are Private Use Area characters: text output writes
    /// each one as `\u{ED8A}`, with uppercase hex digits.
    #[serde(default)]
    pub orthography: Orthography,
}

#[invariant(output_type.is_some() == matches!(format, GentufaFormat::Blocks))]
struct ToolGentufaCommandFormat {
    format: GentufaFormat,
    output_type: Option<GentufaImageOutputType>,
}

impl ToolGentufaFormat {
    #[requires(true)]
    #[ensures(ret.output_type.is_some() == ret.format.supports_image_options())]
    #[ensures(match self {
        Self::Brackets => ret.format == GentufaFormat::Brackets && ret.output_type.is_none(),
        Self::Plain => ret.format == GentufaFormat::Plain && ret.output_type.is_none(),
        Self::MeksoGfm => ret.format == GentufaFormat::MeksoGfm && ret.output_type.is_none(),
        Self::MeksoMathml => ret.format == GentufaFormat::MeksoMathml && ret.output_type.is_none(),
        Self::Tree => ret.format == GentufaFormat::Tree && ret.output_type.is_none(),
        Self::Raw => ret.format == GentufaFormat::Raw && ret.output_type.is_none(),
        Self::Json => ret.format == GentufaFormat::Json && ret.output_type.is_none(),
        Self::Svg => {
            ret.format == GentufaFormat::Blocks
                && ret.output_type == Some(GentufaImageOutputType::Svg)
        }
        Self::Png => {
            ret.format == GentufaFormat::Blocks
                && ret.output_type == Some(GentufaImageOutputType::Png)
        }
    })]
    fn command_format(self) -> ToolGentufaCommandFormat {
        match self {
            Self::Brackets => new!(ToolGentufaCommandFormat {
                format: GentufaFormat::Brackets,
                output_type: None,
            }),
            Self::Plain => new!(ToolGentufaCommandFormat {
                format: GentufaFormat::Plain,
                output_type: None,
            }),
            Self::MeksoGfm => new!(ToolGentufaCommandFormat {
                format: GentufaFormat::MeksoGfm,
                output_type: None,
            }),
            Self::MeksoMathml => new!(ToolGentufaCommandFormat {
                format: GentufaFormat::MeksoMathml,
                output_type: None,
            }),
            Self::Tree => new!(ToolGentufaCommandFormat {
                format: GentufaFormat::Tree,
                output_type: None,
            }),
            Self::Raw => new!(ToolGentufaCommandFormat {
                format: GentufaFormat::Raw,
                output_type: None,
            }),
            Self::Json => new!(ToolGentufaCommandFormat {
                format: GentufaFormat::Json,
                output_type: None,
            }),
            Self::Svg => new!(ToolGentufaCommandFormat {
                format: GentufaFormat::Blocks,
                output_type: Some(GentufaImageOutputType::Svg),
            }),
            Self::Png => new!(ToolGentufaCommandFormat {
                format: GentufaFormat::Blocks,
                output_type: Some(GentufaImageOutputType::Png),
            }),
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn content_type(self) -> &'static str {
        match self {
            Self::Json => APPLICATION_JSON_CONTENT_TYPE,
            Self::Svg => "image/svg+xml; charset=utf-8",
            Self::Png => "image/png",
            Self::MeksoGfm => "text/markdown; charset=utf-8",
            Self::MeksoMathml => "text/html; charset=utf-8",
            Self::Brackets | Self::Plain | Self::Tree | Self::Raw => TEXT_PLAIN_CONTENT_TYPE,
        }
    }
}

impl From<ToolGentufaRequest> for Command {
    #[requires(true)]
    #[ensures(match &ret {
        Command::Gentufa(input) => {
            input.format == old(request.format.command_format().format)
                && input.output_type == old(request.format.command_format().output_type)
                && (input.output_type.is_some() == input.format.supports_image_options())
                && input.show_spans == (old(request.show_spans) && input.format.supports_spans())
                && input.show_refs
                    == (input.format.supports_refs() && old(request.show_refs).unwrap_or(true))
                && input.show_defs == (old(request.show_defs) && input.format.supports_defs())
                && input.decompose_lujvo
                    == (old(request.decompose_lujvo) && input.format.supports_decompose_lujvo())
                && input.orthography
                    == if input.format.supports_orthography() {
                        old(request.orthography)
                    } else {
                        Orthography::Latin
                    }
                && input.indent
                    == input
                        .format
                        .indentation_support()
                        .normalize_for_tool(old(request.indent))
                && input.show_elided == (old(request.show_elided) && input.format.supports_elided())
                && input.show_glosses
                    == (old(request.show_glosses) && input.format.supports_image_options())
                && input.show_compounds
                    == (!input.format.supports_image_options() || old(request.show_compounds))
        }
        _ => false,
    })]
    fn from(request: ToolGentufaRequest) -> Self {
        let command_format = request.format.command_format();
        let format = command_format.format;
        // Format-specific controls are normalized through the shared
        // `GentufaFormat` predicates rather than rejected so every schema
        // combination stays valid for MCP and Discord callers.
        let show_spans = request.show_spans && format.supports_spans();
        let show_refs = format.supports_refs() && request.show_refs.unwrap_or(true);
        let show_defs = request.show_defs && format.supports_defs();
        let decompose_lujvo = request.decompose_lujvo && format.supports_decompose_lujvo();
        let orthography = if format.supports_orthography() {
            request.orthography
        } else {
            Orthography::Latin
        };
        let indent = format
            .indentation_support()
            .normalize_for_tool(request.indent);
        let show_elided = request.show_elided && format.supports_elided();
        let show_glosses = request.show_glosses && format.supports_image_options();
        let show_compounds = !format.supports_image_options() || request.show_compounds;
        Self::Gentufa(GentufaInput {
            file: None,
            ascii: false,
            detailed_errors: true,
            error_context: 1,
            max_errors: None,
            trace_phase: None,
            trace_limit: None,
            trace_list: false,
            format,
            trace: None,
            dialect: request.dialect,
            show_defs,
            indent,
            mark_stress: None,
            mark_glides: None,
            orthography,
            show_spans,
            show_refs,
            show_elided,
            show_glosses,
            show_compounds,
            decompose_lujvo,
            output_type: command_format.output_type,
            output_file: None,
            text: vec![request.text],
        })
    }
}

/// Output format for `vlasei` morphology analysis. `tree` is the readable
/// default; `ipa` gives pronunciation.
#[invariant(::Tree => true)]
#[invariant(::Brackets => true)]
#[invariant(::Ipa => true)]
#[invariant(::Raw => true)]
#[invariant(::Json => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ToolVlaseiFormat {
    /// Indented list of classified words with their word-class (the default),
    /// e.g. `Cmavo "lo"`, `Gismu "nánmu"`.
    Tree,
    /// Compact bracket notation on one line, e.g. `(lo nánmu cu kláma)`.
    Brackets,
    /// IPA phonetic transcription showing syllabification and stress, e.g.
    /// `lo ˈnan.mu ʃu ˈkla.ma`.
    Ipa,
    /// Verbose debug dump of the raw morphology result. For troubleshooting.
    Raw,
    /// Structured JSON of the classified words, for programmatic consumers.
    Json,
}

impl Default for ToolVlaseiFormat {
    #[requires(true)]
    #[ensures(ret == ToolVlaseiFormat::Tree)]
    fn default() -> Self {
        Self::Tree
    }
}

/// Run Lojban morphology: split text into words and classify each one
/// (gismu, cmavo, lujvo, cmevla, fu'ivla, …). Word boundaries in Lojban cannot
/// be found reliably from spaces alone — this runs the real morphology parser.
/// For full sentence grammar, use `gentufa` instead. Recoverable morphology
/// failures mark skipped regions in `tree`, `brackets`, `raw`, and `json`
/// output alongside diagnostics.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct ToolVlaseiRequest {
    /// The Lojban text to analyze. May be a single word or a longer stream.
    pub text: String,
    /// How to render the analysis. Defaults to the readable `tree`.
    #[serde(default)]
    pub format: ToolVlaseiFormat,
    /// Optional dialect selector: a builtin dialect name (e.g.
    /// `cbm`, `ce-ki-tau`) or a parenthesized formula combining them, e.g.
    /// `(cbm ce-ki-tau)`. Omit for standard Lojban.
    #[serde(default)]
    pub dialect: Option<String>,
    /// Annotate each word with its source byte span in `tree` output. Off by
    /// default. Ignored for other formats.
    #[serde(default)]
    pub show_spans: bool,
    /// Break compound words (lujvo) into their component rafsi in `tree` and
    /// `brackets` output. Off by default. Ignored for `ipa`, `raw`, and `json`.
    #[serde(default)]
    pub decompose_lujvo: bool,
    /// Spaces per indent level, from 0 through 8, for `tree` and `json`. For
    /// `raw`, `0` selects compact output and widths 1 through 8 are ignored.
    /// Ignored for `brackets` and `ipa`. Omit for the standard width.
    #[serde(default)]
    #[schemars(schema_with = "tool_indent_schema")]
    pub indent: Option<Indentation>,
    /// Orthography of the Lojban words: `latin` (the default), `cyrillic` or
    /// `zbalermorna`. It applies to `tree` and `brackets`, and is ignored for
    /// `ipa`, `json` and `raw`, which stay Latin data. Zbalermorna letters are
    /// Private Use Area characters: text output writes each one as
    /// `\u{ED8A}`, with uppercase hex digits.
    #[serde(default)]
    pub orthography: Orthography,
}

impl ToolVlaseiFormat {
    #[requires(true)]
    #[ensures(ret == match self {
        Self::Brackets => VlaseiFormat::Brackets,
        Self::Tree => VlaseiFormat::Tree,
        Self::Ipa => VlaseiFormat::Ipa,
        Self::Raw => VlaseiFormat::Raw,
        Self::Json => VlaseiFormat::Json,
    })]
    fn command_format(self) -> VlaseiFormat {
        match self {
            Self::Brackets => VlaseiFormat::Brackets,
            Self::Tree => VlaseiFormat::Tree,
            Self::Ipa => VlaseiFormat::Ipa,
            Self::Raw => VlaseiFormat::Raw,
            Self::Json => VlaseiFormat::Json,
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn content_type(self) -> &'static str {
        match self {
            Self::Json => APPLICATION_JSON_CONTENT_TYPE,
            Self::Brackets | Self::Tree | Self::Ipa | Self::Raw => TEXT_PLAIN_CONTENT_TYPE,
        }
    }
}

impl From<ToolVlaseiRequest> for Command {
    #[requires(true)]
    #[ensures(match &ret {
        Command::Vlasei(input) => {
            input.format == old(request.format.command_format())
                && input.show_spans == (old(request.show_spans) && input.format.supports_spans())
                && input.decompose_lujvo
                    == (old(request.decompose_lujvo) && input.format.supports_decompose_lujvo())
                && input.orthography
                    == if input.format.supports_orthography() {
                        old(request.orthography)
                    } else {
                        Orthography::Latin
                    }
                && input.indent
                    == input
                        .format
                        .indentation_support()
                        .normalize_for_tool(old(request.indent))
        }
        _ => false,
    })]
    fn from(request: ToolVlaseiRequest) -> Self {
        let format = request.format.command_format();
        Self::Vlasei(VlaseiInput {
            file: None,
            ascii: false,
            detailed_errors: true,
            max_errors: DEFAULT_MAX_ERRORS,
            trace_phase: None,
            trace_limit: None,
            trace_list: false,
            format,
            trace: None,
            dialect: request.dialect,
            indent: format
                .indentation_support()
                .normalize_for_tool(request.indent),
            mark_stress: None,
            mark_glides: None,
            // Normalized through the shared `VlaseiFormat` predicates so every
            // advertised format stays valid.
            orthography: if format.supports_orthography() {
                request.orthography
            } else {
                Orthography::Latin
            },
            show_spans: request.show_spans && format.supports_spans(),
            decompose_lujvo: request.decompose_lujvo && format.supports_decompose_lujvo(),
            text: vec![request.text],
        })
    }
}

/// Output format for `cukta` (the CLL reference book). `markdown` is the
/// readable default.
#[invariant(::Markdown => true)]
#[invariant(::Html => true)]
#[invariant(::Raw => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ToolCuktaFormat {
    /// Markdown (the default): readable prose with headings and tables. Link
    /// labels remain as text, but web-only routes and Parse controls are
    /// omitted.
    Markdown,
    /// Rendered HTML of the same content, without web-only links or Parse
    /// controls.
    Html,
    /// The raw underlying DocBook source. For tooling that needs the original
    /// markup.
    Raw,
}

impl Default for ToolCuktaFormat {
    #[requires(true)]
    #[ensures(ret == ToolCuktaFormat::Markdown)]
    fn default() -> Self {
        Self::Markdown
    }
}

/// What kind of CLL lookup to perform. The `query` field is interpreted
/// according to this mode.
#[invariant(::Meaning => true)]
#[invariant(::Word => true)]
#[invariant(::Section => true)]
#[invariant(::Example => true)]
#[invariant(::Toc => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ToolCuktaMode {
    /// Semantic search (the default): `query` is a natural-language description
    /// and the best-matching passages are returned. Best for finding where a
    /// concept is explained. Requires the embedding model.
    Meaning,
    /// Find a cited term or a sequence of Lojban words next to each other
    /// in the given order. This search works without the embedding model.
    Word,
    /// Retrieve one numbered section by reference, e.g. `query: "5.7"`.
    Section,
    /// Retrieve one numbered example by reference, e.g. `query: "6.8"`.
    Example,
    /// Return the book's full table of contents. `query` is ignored.
    Toc,
}

impl Default for ToolCuktaMode {
    #[requires(true)]
    #[ensures(ret == ToolCuktaMode::Meaning)]
    fn default() -> Self {
        Self::Meaning
    }
}

/// One kind of CLL content a `meaning`/`word` search can keep. These are content
/// *kinds*, not references — see `search_result_kinds` on the request.
#[invariant(::Section => true)]
#[invariant(::Paragraph => true)]
#[invariant(::Example => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ToolCuktaSearchResultKind {
    /// Whole sections (a heading and its prose).
    Section,
    /// Individual paragraphs.
    Paragraph,
    /// Worked examples (Lojban with interlinear glosses).
    Example,
}

impl ToolCuktaSearchResultKind {
    /// The canonical lowercase name, matching the CLI `--target` vocabulary.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Section => "section",
            Self::Paragraph => "paragraph",
            Self::Example => "example",
        }
    }
}

/// Read or search the CLL — *The Contemporary Lojban Language*, the unofficial
/// community edition of the Lojban reference grammar (not an LLG publication).
/// Use this to look up grammar rules, find where a concept is explained, or pull
/// a specific section or example. `mode: "toc"` names the exact edition this
/// build answers from, along with its lineage from the first edition.
///
/// Returned content is transport-safe: linked labels remain as readable text,
/// while web-only routes and navigation-only Parse controls are omitted.
///
/// To fetch a specific section or example, set `mode` and put the reference in
/// `query` — e.g. `{"mode": "section", "query": "5.2"}` or `{"mode": "example",
/// "query": "6.8"}`. To search, use `mode: "meaning"` (natural language) or
/// `"word"` (term or ordered phrase), optionally narrowing the kinds of hits with
/// `search_result_kinds` — e.g. `{"mode": "meaning", "query": "tanru",
/// "search-result-kinds": ["section"]}`.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct ToolCuktaRequest {
    /// How to interpret `query`. Defaults to `meaning` (semantic search).
    #[serde(default)]
    pub mode: ToolCuktaMode,
    /// The query, interpreted per `mode`: a natural-language description
    /// (`meaning`), a term or phrase (`word`), or a section/example reference such
    /// as `5.2` (`section`) or `6.8` (`example`). Ignored for `toc`; required
    /// otherwise.
    #[serde(default)]
    pub query: Option<String>,
    /// Maximum number of results for the search modes (`meaning`, `word`).
    /// Ignored by `section`/`example`/`toc`.
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub count: Option<usize>,
    /// Narrow the results of a `meaning`/`word` search to these content kinds —
    /// the literal values `section`, `paragraph`, and/or `example`. Empty means
    /// all kinds. This is NOT how you fetch a specific section or example and it
    /// does NOT take references like `5.2`: for that, use `mode: section`/
    /// `example` with the reference in `query`.
    #[serde(default)]
    pub search_result_kinds: Vec<ToolCuktaSearchResultKind>,
    /// Output format. Defaults to the readable `markdown`.
    #[serde(default)]
    pub format: ToolCuktaFormat,
    /// Orthography of the Lojban text of the book: `latin` (the default),
    /// `cyrillic` or `zbalermorna`. It applies to sections and examples in
    /// `markdown` and `html`, and is ignored for `raw`, which stays Latin
    /// source. The table of contents and search results stay Latin.
    /// Zbalermorna letters are Private Use Area characters: text output writes
    /// each one as `\u{ED8A}`, with uppercase hex digits.
    #[serde(default)]
    pub orthography: Orthography,
}

impl ToolCuktaRequest {
    #[requires(true)]
    #[ensures(ret == (self.mode == ToolCuktaMode::Meaning))]
    pub fn uses_semantic_search(&self) -> bool {
        self.mode == ToolCuktaMode::Meaning
    }
}

impl ToolCuktaFormat {
    #[requires(true)]
    #[ensures(true)]
    fn command_format(self) -> CuktaCliFormat {
        match self {
            Self::Markdown => CuktaCliFormat::Markdown,
            Self::Html => CuktaCliFormat::Html,
            Self::Raw => CuktaCliFormat::Raw,
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn content_type(self) -> &'static str {
        match self {
            Self::Markdown => "text/markdown; charset=utf-8",
            Self::Html => "text/html; charset=utf-8",
            Self::Raw => TEXT_PLAIN_CONTENT_TYPE,
        }
    }
}

impl From<ToolCuktaRequest> for Command {
    #[requires(true)]
    #[ensures(true)]
    fn from(request: ToolCuktaRequest) -> Self {
        let query = request.query.unwrap_or_default();
        // The typed `search_result_kinds` set maps directly onto the CLI's
        // per-kind target flags; the CLI's string `targets` channel stays empty.
        // Filters only apply to the search modes and are rejected (downstream)
        // for navigation.
        let mut input = CuktaInput {
            count: request.count,
            toc: false,
            section: None,
            example: None,
            valsi: None,
            targets: Vec::new(),
            target_sections: request
                .search_result_kinds
                .contains(&ToolCuktaSearchResultKind::Section),
            target_paragraphs: request
                .search_result_kinds
                .contains(&ToolCuktaSearchResultKind::Paragraph),
            target_examples: request
                .search_result_kinds
                .contains(&ToolCuktaSearchResultKind::Example),
            format: request.format.command_format(),
            // The raw format is Latin source, so the orthography is masked
            // there rather than rejected, as for `gentufa`.
            orthography: if request.format == ToolCuktaFormat::Raw {
                Orthography::Latin
            } else {
                request.orthography
            },
            query: Vec::new(),
        };
        match request.mode {
            ToolCuktaMode::Meaning => input.query = vec![query],
            ToolCuktaMode::Word => input.valsi = Some(query),
            ToolCuktaMode::Section => input.section = Some(query),
            ToolCuktaMode::Example => input.example = Some(query),
            ToolCuktaMode::Toc => input.toc = true,
        }
        Self::Cukta(input)
    }
}

/// Which field of a dictionary entry the `query` matches against. See the
/// `query` field for the syntaxes (plain text, glob, and regex) accepted by the
/// `word` and `rafsi` modes.
#[invariant(::Word => true)]
#[invariant(::Rafsi => true)]
#[invariant(::Lujvo => true)]
#[invariant(::Sound => true)]
#[invariant(::Meaning => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ToolVlackuMode {
    /// Match the word itself (the default). Accepts plain text, `*`/`?` globs,
    /// or `/regex/`.
    Word,
    /// Match by rafsi (a word's short affix forms). Accepts plain text, globs,
    /// or `/regex/`.
    Rafsi,
    /// Treat `query` as a lujvo (compound word) and find/analyze it, including
    /// its decomposition into component words.
    Lujvo,
    /// Phonetic search: find words that sound like `query` (given as text or
    /// `[IPA]`).
    Sound,
    /// Semantic search: `query` is a natural-language meaning and the
    /// closest-matching definitions are returned. Requires the embedding model.
    Meaning,
}

impl Default for ToolVlackuMode {
    #[requires(true)]
    #[ensures(ret == ToolVlackuMode::Word)]
    fn default() -> Self {
        Self::Word
    }
}

/// Search the Lojban dictionary (jbovlaste). Returns cards with each entry's
/// word class, rafsi, glosses, place structure, definition, and notes.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct ToolVlackuRequest {
    /// Which field to search. Defaults to `word`.
    #[serde(default)]
    pub mode: ToolVlackuMode,
    /// The query, interpreted per `mode`. For `word`/`rafsi` it may be plain
    /// text, a `*`/`?` glob that describes the whole word, or a `/regex/` matched
    /// as an unanchored substring — so `/^kla/` matches a prefix, `/kla/` matches
    /// anywhere, and `/^klama$/` matches the exact word.
    pub query: String,
    /// Maximum number of entries to return.
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub count: Option<usize>,
    /// Restrict results to these word classes: `gismu`, `lujvo`, `cmavo`,
    /// `cmevla`, `fu'ivla`, or `brivla`. An empty list returns all classes.
    #[serde(default)]
    pub word_types: Vec<String>,
    /// Only return entries whose net community vote count is at least this.
    /// Official words have effectively infinite votes.
    #[serde(default)]
    pub min_votes: Option<i32>,
    /// For `sound`/`meaning` search, only return entries scoring at least this
    /// similarity percentage (0–100).
    #[serde(default)]
    #[schemars(range(min = 0, max = 100))]
    pub min_similarity: Option<f32>,
    /// For lujvo results, show the decomposition into component rafsi. Off by
    /// default.
    #[serde(default)]
    pub decompose_lujvo: bool,
    /// Show etymology details (source words/rafsi) where available. Off by
    /// default.
    #[serde(default)]
    pub show_etymology: bool,
}

impl ToolVlackuRequest {
    #[requires(true)]
    #[ensures(ret == (self.mode == ToolVlackuMode::Meaning))]
    pub fn uses_semantic_search(&self) -> bool {
        self.mode == ToolVlackuMode::Meaning
    }
}

#[invariant((requests.len() == 1 && query_text.is_empty()) || (requests.is_empty() && query_text.len() == 1))]
struct ToolVlackuCommandQuery {
    requests: Vec<VlackuRequest>,
    query_text: Vec<String>,
}

impl ToolVlackuMode {
    #[requires(true)]
    #[ensures(true)]
    fn command_query(self, query: &str) -> ToolVlackuCommandQuery {
        match self {
            Self::Word => new!(ToolVlackuCommandQuery {
                requests: vec![VlackuRequest::valsi(query)],
                query_text: Vec::new(),
            }),
            Self::Rafsi => new!(ToolVlackuCommandQuery {
                requests: vec![VlackuRequest::rafsi(query)],
                query_text: Vec::new(),
            }),
            Self::Lujvo => new!(ToolVlackuCommandQuery {
                requests: vec![VlackuRequest::lujvo(query)],
                query_text: Vec::new(),
            }),
            Self::Sound => new!(ToolVlackuCommandQuery {
                requests: vec![VlackuRequest::sound(query)],
                query_text: Vec::new(),
            }),
            Self::Meaning => new!(ToolVlackuCommandQuery {
                requests: vec![VlackuRequest::meaning(query)],
                query_text: Vec::new(),
            }),
        }
    }
}

impl TryFrom<ToolVlackuRequest> for Command {
    type Error = anyhow::Error;

    #[requires(true)]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    fn try_from(request: ToolVlackuRequest) -> std::result::Result<Self, Self::Error> {
        let query = request.query;
        let query = query.trim();
        if query.is_empty() {
            bail!("vlacku query must not be empty");
        }
        let command_query = request.mode.command_query(query).into_data();
        Ok(Self::Vlacku(new!(VlackuInput {
            count: request.count,
            ascii: false,
            word_types: request.word_types,
            min_votes: request.min_votes,
            min_similarity: request.min_similarity,
            places: CliPlaces::Index,
            decompose_lujvo: request.decompose_lujvo,
            show_etymology: request.show_etymology,
            requests: command_query.requests,
            query: command_query.query_text,
            has_blank_request: false,
        })))
    }
}

/// What kind of word `jvozba` should assemble.
#[invariant(::Lujvo => true)]
#[invariant(::Cmevla => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ToolJvozbaMode {
    /// Build a lujvo — an ordinary compound predicate word (the default).
    Lujvo,
    /// Build a cmevla — a name word (ends in a consonant).
    Cmevla,
}

impl Default for ToolJvozbaMode {
    #[requires(true)]
    #[ensures(ret == ToolJvozbaMode::Lujvo)]
    fn default() -> Self {
        Self::Lujvo
    }
}

/// How one source part of a compound is supplied.
#[invariant(::Word => true)]
#[invariant(::FixedRafsi => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ToolJvozbaPartKind {
    /// A whole word (e.g. a gismu like `bratu`); jvozba picks its best rafsi.
    Word,
    /// A specific rafsi to use verbatim (e.g. `brat`), not chosen by jvozba.
    FixedRafsi,
}

/// One component of the compound, in the order it should appear.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct ToolJvozbaPart {
    /// Whether `value` is a whole word or a fixed rafsi.
    pub kind: ToolJvozbaPartKind,
    /// The word or rafsi text for this part.
    pub value: String,
}

/// Assemble a lujvo (compound word) or cmevla (name) from source parts, applying
/// the standard rafsi-selection and hyphenation rules. Provide at least two
/// rafsi-producing parts, in order. The inverse operation — taking a lujvo apart
/// — is `vlacku` with `mode: "lujvo"`.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct ToolJvozbaRequest {
    /// Whether to build a lujvo or a cmevla. Defaults to `lujvo`.
    #[serde(default)]
    pub mode: ToolJvozbaMode,
    /// The source components, in order. Each is a whole word or a fixed rafsi.
    #[serde(default)]
    pub parts: Vec<ToolJvozbaPart>,
}

impl From<ToolJvozbaPart> for JvozbaSourceInput {
    #[requires(true)]
    #[ensures(true)]
    fn from(part: ToolJvozbaPart) -> Self {
        match part.kind {
            ToolJvozbaPartKind::Word => Self::Word(part.value),
            ToolJvozbaPartKind::FixedRafsi => Self::FixedRafsi(part.value),
        }
    }
}

impl From<ToolJvozbaRequest> for Command {
    #[requires(true)]
    #[ensures(true)]
    fn from(request: ToolJvozbaRequest) -> Self {
        Self::Jvozba(JvozbaInput {
            cmevla: request.mode == ToolJvozbaMode::Cmevla,
            sources: request.parts.into_iter().map(Into::into).collect(),
        })
    }
}

/// Output format for `gimfihi` candidate gismu.
#[invariant(::Table => true)]
#[invariant(::Json => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ToolGimfihiFormat {
    /// Compact ranked table (the default): one row per candidate with score and
    /// per-rafsi collision notes.
    Table,
    /// Full structured JSON of all candidates and their scoring, for
    /// programmatic use.
    Json,
}

/// Gismu candidate scoring algorithm. See `docs/gismu-phonetic-medoid.md`.
#[invariant(::Classic => true)]
#[invariant(::Phonetic => true)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ToolGimfihiScorer {
    /// CLL §4.14 letter-overlap scorer (default; preserves historical output).
    #[default]
    Classic,
    /// Full-precision IPA semi-global ALINE medoid scorer.
    Phonetic,
}

/// ALINE normalization denominator from `docs/gismu-phonetic-medoid.md`.
#[invariant(::SourceSide => true)]
#[invariant(::CandidateSide => true)]
#[invariant(::Symmetric => true)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ToolAlineNormalizer {
    /// Divide by source self-similarity (default coverage semantics).
    #[default]
    SourceSide,
    /// Divide by candidate self-similarity.
    CandidateSide,
    /// Divide by the mean of candidate and source self-similarity.
    Symmetric,
}

/// Per-feature ALINE saliences from `docs/gismu-phonetic-medoid.md`.
#[invariant(
    syllabic.is_finite() && *syllabic >= 0.0
        && place.is_finite() && *place >= 0.0
        && manner.is_finite() && *manner >= 0.0
        && voice.is_finite() && *voice >= 0.0
        && nasal.is_finite() && *nasal >= 0.0
        && retroflex.is_finite() && *retroflex >= 0.0
        && lateral.is_finite() && *lateral >= 0.0
        && aspirated.is_finite() && *aspirated >= 0.0
        && high.is_finite() && *high >= 0.0
        && back.is_finite() && *back >= 0.0
        && round.is_finite() && *round >= 0.0
        && long.is_finite() && *long >= 0.0
)]
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct ToolAlineSaliences {
    /// Syllabic salience (default 5).
    #[serde(default = "tool_salience_syllabic_default")]
    #[schemars(range(min = 0.0))]
    pub syllabic: f64,
    /// Place salience (default 40).
    #[serde(default = "tool_salience_place_default")]
    #[schemars(range(min = 0.0))]
    pub place: f64,
    /// Manner salience (default 50).
    #[serde(default = "tool_salience_manner_default")]
    #[schemars(range(min = 0.0))]
    pub manner: f64,
    /// Voice salience (default 10).
    #[serde(default = "tool_salience_voice_default")]
    #[schemars(range(min = 0.0))]
    pub voice: f64,
    /// Nasal salience (default 10).
    #[serde(default = "tool_salience_nasal_default")]
    #[schemars(range(min = 0.0))]
    pub nasal: f64,
    /// Retroflex salience (default 10).
    #[serde(default = "tool_salience_retroflex_default")]
    #[schemars(range(min = 0.0))]
    pub retroflex: f64,
    /// Lateral salience (default 10).
    #[serde(default = "tool_salience_lateral_default")]
    #[schemars(range(min = 0.0))]
    pub lateral: f64,
    /// Aspirated salience (default 5; aspiration segments are issue #271).
    #[serde(default = "tool_salience_aspirated_default")]
    #[schemars(range(min = 0.0))]
    pub aspirated: f64,
    /// Vowel height salience (default 5).
    #[serde(default = "tool_salience_high_default")]
    #[schemars(range(min = 0.0))]
    pub high: f64,
    /// Vowel backness salience (default 5).
    #[serde(default = "tool_salience_back_default")]
    #[schemars(range(min = 0.0))]
    pub back: f64,
    /// Roundedness salience (default 5).
    #[serde(default = "tool_salience_round_default")]
    #[schemars(range(min = 0.0))]
    pub round: f64,
    /// Length salience (default 1).
    #[serde(default = "tool_salience_long_default")]
    #[schemars(range(min = 0.0))]
    pub long: f64,
}

#[requires(true)]
#[ensures(ret == AlineSaliences::default().syllabic)]
fn tool_salience_syllabic_default() -> f64 {
    AlineSaliences::default().syllabic
}

#[requires(true)]
#[ensures(ret == AlineSaliences::default().place)]
fn tool_salience_place_default() -> f64 {
    AlineSaliences::default().place
}

#[requires(true)]
#[ensures(ret == AlineSaliences::default().manner)]
fn tool_salience_manner_default() -> f64 {
    AlineSaliences::default().manner
}

#[requires(true)]
#[ensures(ret == AlineSaliences::default().voice)]
fn tool_salience_voice_default() -> f64 {
    AlineSaliences::default().voice
}

#[requires(true)]
#[ensures(ret == AlineSaliences::default().nasal)]
fn tool_salience_nasal_default() -> f64 {
    AlineSaliences::default().nasal
}

#[requires(true)]
#[ensures(ret == AlineSaliences::default().retroflex)]
fn tool_salience_retroflex_default() -> f64 {
    AlineSaliences::default().retroflex
}

#[requires(true)]
#[ensures(ret == AlineSaliences::default().lateral)]
fn tool_salience_lateral_default() -> f64 {
    AlineSaliences::default().lateral
}

#[requires(true)]
#[ensures(ret == AlineSaliences::default().aspirated)]
fn tool_salience_aspirated_default() -> f64 {
    AlineSaliences::default().aspirated
}

#[requires(true)]
#[ensures(ret == AlineSaliences::default().high)]
fn tool_salience_high_default() -> f64 {
    AlineSaliences::default().high
}

#[requires(true)]
#[ensures(ret == AlineSaliences::default().back)]
fn tool_salience_back_default() -> f64 {
    AlineSaliences::default().back
}

#[requires(true)]
#[ensures(ret == AlineSaliences::default().round)]
fn tool_salience_round_default() -> f64 {
    AlineSaliences::default().round
}

#[requires(true)]
#[ensures(ret == AlineSaliences::default().long)]
fn tool_salience_long_default() -> f64 {
    AlineSaliences::default().long
}

impl Default for ToolAlineSaliences {
    #[requires(true)]
    #[ensures(ret.manner == AlineSaliences::default().manner)]
    fn default() -> Self {
        let defaults = AlineSaliences::default();
        new!(ToolAlineSaliences {
            syllabic: defaults.syllabic,
            place: defaults.place,
            manner: defaults.manner,
            voice: defaults.voice,
            nasal: defaults.nasal,
            retroflex: defaults.retroflex,
            lateral: defaults.lateral,
            aspirated: defaults.aspirated,
            high: defaults.high,
            back: defaults.back,
            round: defaults.round,
            long: defaults.long,
        })
    }
}

impl ToolAlineSaliences {
    #[requires(true)]
    #[ensures(ret.is_finite() && ret >= 0.0)]
    fn value(&self, feature: AlineFeature) -> f64 {
        match feature {
            AlineFeature::Syllabic => self.syllabic,
            AlineFeature::Place => self.place,
            AlineFeature::Manner => self.manner,
            AlineFeature::Voice => self.voice,
            AlineFeature::Nasal => self.nasal,
            AlineFeature::Retroflex => self.retroflex,
            AlineFeature::Lateral => self.lateral,
            AlineFeature::Aspirated => self.aspirated,
            AlineFeature::High => self.high,
            AlineFeature::Back => self.back,
            AlineFeature::Round => self.round,
            AlineFeature::Long => self.long,
        }
    }
}

#[requires(true)]
#[ensures(ret == AlineParameters::default().c_sub)]
fn tool_c_sub_default() -> f64 {
    AlineParameters::default().c_sub
}

#[requires(true)]
#[ensures(ret == AlineParameters::default().c_exp)]
fn tool_c_exp_default() -> f64 {
    AlineParameters::default().c_exp
}

#[requires(true)]
#[ensures(ret == AlineParameters::default().c_skip)]
fn tool_c_skip_default() -> f64 {
    AlineParameters::default().c_skip
}

#[requires(true)]
#[ensures(ret == AlineParameters::default().c_vwl)]
fn tool_c_vwl_default() -> f64 {
    AlineParameters::default().c_vwl
}

#[requires(true)]
#[ensures(ret == AlineParameters::default().c_flank)]
fn tool_c_flank_default() -> f64 {
    AlineParameters::default().c_flank
}

impl Default for ToolGimfihiFormat {
    #[requires(true)]
    #[ensures(ret == ToolGimfihiFormat::Table)]
    fn default() -> Self {
        Self::Table
    }
}

/// Which existing gismu a candidate is checked against for rafsi collisions.
#[invariant(::All => true)]
#[invariant(::Official => true)]
#[invariant(::None => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ToolCollisionScope {
    /// Check against every gismu, official and experimental (the default).
    All,
    /// Check only against official gismu.
    Official,
    /// Skip collision checking entirely.
    None,
}

impl Default for ToolCollisionScope {
    #[requires(true)]
    #[ensures(ret == ToolCollisionScope::All)]
    fn default() -> Self {
        Self::All
    }
}

impl From<ToolCollisionScope> for CliCollisionScope {
    #[requires(true)]
    #[ensures(true)]
    fn from(value: ToolCollisionScope) -> Self {
        match value {
            ToolCollisionScope::All => Self::All,
            ToolCollisionScope::Official => Self::Official,
            ToolCollisionScope::None => Self::None,
        }
    }
}

/// One source word feeding the gismu-composition algorithm: the word from a
/// natural language, optionally with a custom blending weight.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct ToolGimfihiSource {
    /// A short language code for this source (e.g. `eng`, `cmn`, `spa`). Each
    /// language may appear only once. With a `preset`, the code must be exactly
    /// one the preset lists (see the `preset` field).
    pub language: String,
    /// The word for this concept as a **broad phonetic IPA transcription** of how it
    /// is pronounced in this language — its sounds, not its phonemes, and definitely
    /// not its spelling.
    ///
    /// Transcribe carefully:
    /// - Work at the **narrow phonetic** level to the extent permitted by the
    ///   inventory provided. For example, if some phoneme has allophones which map to
    ///   different IPA symbols in the inventory, then use those different symbols
    ///   according to the actual pronunciation. Apply the language's own vowel
    ///   weakening and reduction rules such as akanye, final devoicing, consonant
    ///   assimilation such as nb→mb or kz→gz, effect of adjacent phonemes on each
    ///   other etc, and pick positional allophones according to how the language is
    ///   actually spoken.
    /// - Drop grammatical endings (Spanish noun -o/-a: *gato* → `ɡat`).
    /// - **Do not use the schwa `ə`** — it is rejected. Where you would use it, instead
    ///   use the nearest full vowel in the provided IPA symbol inventory corresponding
    ///   to the actual allophone of schwa in this position, based on the language's
    ///   actual pronunciation of this word.
    ///
    /// Use standard IPA from this inventory; the tie bar `◌͡◌`, length `ː`,
    /// nasalization `◌̃`, palatalization `ʲ`, labialization `ʷ`, aspiration `ʰ`,
    /// and emphasis `ˤ` are fine to include:
    /// - Consonants `p b t d k g q`, `f v θ ð s z ʃ ʒ ɕ ʑ ʂ ʐ ç x ɣ χ ħ h ɦ`,
    ///   affricates `t͡ʃ d͡ʒ t͡s d͡z t͡ɕ d͡ʑ`, `m n ŋ ɲ ɳ`, `l ʎ ɫ`,
    ///   `r ɾ ɹ ɻ ʀ ʁ ɽ`, `j w ɥ ʋ`, retroflex `ʈ ɖ`.
    /// - Vowels `i y ɨ ʉ ɯ u ɪ ʊ`, `e ø ɛ œ ɘ ɜ o ɔ ɤ ɵ ɒ`, `a æ ɐ ɑ ʌ`, nasal
    ///   vowels (`ɛ̃ ɑ̃ ɔ̃` …), glides, and length (`aː`).
    ///
    /// Examples (word → IPA): English *cat* → `kæt`, *late* → `leɪ̯t`; Spanish *gato*
    /// (drop -o) → `ɡat`; Mandarin 用心 → `jʊŋɕin`; French *bon* → `bɔ̃`; Arabic
    /// *ḥasan* → `ħasan`; Russian *мягко* → `mʲaxkʌ`, *мялись* → `mʲælʲɪsʲ`, *спасибо*
    /// → `spɐsʲibʌ`.
    ///
    /// Reason carefully about the precise transcription and double-check to make sure
    /// that you didn't use morphological or orthographic representation masquerading
    /// as IPA; enumerate all the relevant features of the language phonology, such as
    /// vowel reduction, devoicing, assimilation etc, and make sure that you have
    /// correctly represented their effects in all positions. If in doubt, look the
    /// word up in Wiktionary and check Wikipedia articles on the language's phonology.
    pub word: String,
    /// Optional blending weight (1–999). Required for every source unless
    /// `preset` supplies the weights. Use presets unless user specifically requests
    /// custom weights, in which case weights are typically based on the number of
    /// speakers based on some specified criteria.
    #[serde(default)]
    #[schemars(range(min = 1, max = 999))]
    pub weight: Option<u16>,
}

impl ToolGimfihiSource {
    /// Parse the CLI `LANG[:WEIGHT]:WORD` source spec into a typed source. This
    /// is a convenience for delivery vehicles whose input is inherently a flat
    /// string (the Discord slash command); MCP callers pass the fields directly.
    #[requires(true)]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
    pub fn from_spec(spec: &str) -> std::result::Result<Self, String> {
        let parsed = parse_source_spec(spec).map_err(|error| error.to_string())?;
        Ok(Self {
            language: parsed.language,
            word: parsed.word,
            weight: parsed.explicit_weight,
        })
    }
}

/// Propose candidate gismu (root words) from a set of source-language words,
/// using the standard gismu-creation algorithm: score every legal candidate by how
/// well its letters recall the weighted sources, then rank them. This *creates new
/// root words*; it does not look up existing ones. The set of inputs is determined by
/// the `sources` and/or `preset` fields. Presets are based on the number of L1 and,
/// depending on the preset, L2 speakers, relative weights assigned to them, and the
/// number of top languages picked from the list. Unless specifically directed
/// otherwise by the user, use ilmen12.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct ToolGimfihiRequest {
    /// The source words, one per language. Provide weights here, or via
    /// `preset`.
    #[serde(default)]
    pub sources: Vec<ToolGimfihiSource>,
    /// Scoring algorithm; defaults to `classic`. The `phonetic` formula is
    /// specified by `docs/gismu-phonetic-medoid.md`.
    #[serde(default)]
    pub scorer: ToolGimfihiScorer,
    /// ALINE substitution ceiling C_sub (default 35); see
    /// `docs/gismu-phonetic-medoid.md`.
    #[serde(default = "tool_c_sub_default")]
    pub c_sub: f64,
    /// ALINE expansion ceiling C_exp (default 45); see
    /// `docs/gismu-phonetic-medoid.md`.
    #[serde(default = "tool_c_exp_default")]
    pub c_exp: f64,
    /// ALINE unmatched-segment penalty C_skip (default -10, nonpositive); see
    /// `docs/gismu-phonetic-medoid.md`.
    #[serde(default = "tool_c_skip_default")]
    #[schemars(range(max = 0.0))]
    pub c_skip: f64,
    /// ALINE vowel discount C_vwl (default 10, nonnegative); see
    /// `docs/gismu-phonetic-medoid.md`.
    #[serde(default = "tool_c_vwl_default")]
    #[schemars(range(min = 0.0))]
    pub c_vwl: f64,
    /// Source flank skip rate C_flank (default 0; must lie between C_skip and
    /// 0); see `docs/gismu-phonetic-medoid.md`.
    #[serde(default = "tool_c_flank_default")]
    #[schemars(range(max = 0.0))]
    pub c_flank: f64,
    /// Normalizer mode from `docs/gismu-phonetic-medoid.md`; defaults to
    /// `source-side`.
    #[serde(default)]
    pub normalizer: ToolAlineNormalizer,
    /// Complete feature-salience table from
    /// `docs/gismu-phonetic-medoid.md`; omitted fields use the documented
    /// Kondrak defaults.
    #[serde(default)]
    pub saliences: ToolAlineSaliences,
    /// Use a named weight preset instead of supplying per-source `weight`s. You
    /// must then provide exactly the languages that preset covers (ISO 639-3
    /// codes):
    /// - `1985`, `1987`, `1994`, `1995`, `1999`, `evenly` — the classic six:
    ///   `cmn` (Mandarin), `hin` (Hindi), `eng` (English), `spa` (Spanish),
    ///   `rus` (Russian), `ara` (Arabic). The years differ only in their
    ///   speaker-population weights; `evenly` weights all six equally.
    /// - `ilmen6` — `cmn`, `eng`, `hin`, `spa`, `ara`, `fra`
    /// - `ilmen8` — `cmn`, `eng`, `spa`, `hin`, `ara`, `ben` (Bengali), `rus`,
    ///   `por` (Portuguese).
    /// - `ilmen12` — the `ilmen8` languages plus `msa` (Malay), `jpn`
    ///   (Japanese), `deu` (German), `fra` (French).
    #[serde(default)]
    pub preset: Option<String>,
    /// Candidate letter shapes to generate. Each is `ccvcv` or `cvccv`; empty
    /// means both (the standard gismu shapes).
    #[serde(default)]
    pub shapes: Vec<String>,
    /// Which gismu to check rafsi collisions against. Defaults to `all`.
    #[serde(default)]
    pub check_collisions: ToolCollisionScope,
    /// Score using all letters rather than only the rafsi-relevant ones. Off by
    /// default.
    #[serde(default)]
    pub all_letters: bool,
    /// Also include candidates that collide with an existing gismu (each marked
    /// with the colliding word); otherwise they are omitted. Off by default.
    #[serde(default)]
    pub show_collisions: bool,
    /// Only keep candidates that have at least one free (unclaimed) short rafsi.
    /// Off by default.
    #[serde(default)]
    pub require_free_short_rafsi: bool,
    /// Maximum number of ranked candidates to return (1–512).
    #[serde(default)]
    #[schemars(range(min = 1, max = 512))]
    pub count: Option<usize>,
    /// Highlight this specific gismu in the output if it appears among the
    /// candidates.
    #[serde(default)]
    pub highlight: Option<String>,
    /// Output format. Defaults to the readable `table`.
    #[serde(default)]
    pub format: ToolGimfihiFormat,
}

impl Default for ToolGimfihiRequest {
    #[requires(true)]
    #[ensures(ret.scorer == ToolGimfihiScorer::Classic)]
    fn default() -> Self {
        Self {
            sources: Vec::new(),
            scorer: ToolGimfihiScorer::Classic,
            c_sub: tool_c_sub_default(),
            c_exp: tool_c_exp_default(),
            c_skip: tool_c_skip_default(),
            c_vwl: tool_c_vwl_default(),
            c_flank: tool_c_flank_default(),
            normalizer: ToolAlineNormalizer::SourceSide,
            saliences: ToolAlineSaliences::default(),
            preset: None,
            shapes: Vec::new(),
            check_collisions: ToolCollisionScope::default(),
            all_letters: false,
            show_collisions: false,
            require_free_short_rafsi: false,
            count: None,
            highlight: None,
            format: ToolGimfihiFormat::default(),
        }
    }
}

impl ToolGimfihiFormat {
    #[requires(true)]
    #[ensures(true)]
    fn command_format(self) -> GimfihiCliFormat {
        match self {
            Self::Table => GimfihiCliFormat::Table,
            Self::Json => GimfihiCliFormat::Json,
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn content_type(self) -> &'static str {
        match self {
            Self::Json => APPLICATION_JSON_CONTENT_TYPE,
            Self::Table => TEXT_PLAIN_CONTENT_TYPE,
        }
    }
}

#[invariant(true)]
struct ToolGimfihiCommandInput {
    request: ToolGimfihiRequest,
    word_kind: GimfihiSourceWordKind,
}

impl TryFrom<ToolGimfihiCommandInput> for Command {
    type Error = anyhow::Error;

    #[requires(true)]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    fn try_from(input: ToolGimfihiCommandInput) -> std::result::Result<Self, Self::Error> {
        let request = input.request;
        let sources = request
            .sources
            .into_iter()
            .map(|source| tool_gimfihi_source_to_input(source, input.word_kind))
            .collect::<Result<Vec<_>>>()?;
        let scorer = match request.scorer {
            ToolGimfihiScorer::Classic => GimfihiCliScorer::Classic,
            ToolGimfihiScorer::Phonetic => GimfihiCliScorer::Phonetic,
        };
        let normalizer = match request.normalizer {
            ToolAlineNormalizer::SourceSide => GimfihiCliNormalizer::SourceSide,
            ToolAlineNormalizer::CandidateSide => GimfihiCliNormalizer::CandidateSide,
            ToolAlineNormalizer::Symmetric => GimfihiCliNormalizer::Symmetric,
        };
        let saliences = AlineFeature::all()
            .iter()
            .copied()
            .map(|feature| {
                new!(GimfihiSalienceOverride {
                    feature,
                    value: request.saliences.value(feature),
                })
            })
            .collect();
        Ok(Self::Gimfihi(GimfihiInput {
            sources,
            scorer,
            c_sub: request.c_sub,
            c_exp: request.c_exp,
            c_skip: request.c_skip,
            c_vwl: request.c_vwl,
            c_flank: request.c_flank,
            normalizer,
            saliences,
            preset: request.preset,
            shapes: request.shapes,
            check_collisions: request.check_collisions.into(),
            all_letters: request.all_letters,
            show_collisions: request.show_collisions,
            require_free_short_rafsi: request.require_free_short_rafsi,
            count: request.count,
            highlight: request.highlight,
            format: request.format.command_format(),
        }))
    }
}

#[requires(true)]
#[ensures(ret)]
fn tool_show_defs_default() -> bool {
    true
}

#[requires(true)]
#[ensures(ret)]
fn tool_show_compounds_default() -> bool {
    true
}

#[requires(true)]
#[ensures(ret.as_object().is_some())]
fn tool_indent_schema(_generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "type": ["integer", "null"],
        "minimum": 0,
        "maximum": Indentation::MAX_SPACES
    })
}

#[requires(true)]
#[ensures(ret.as_object().is_some())]
fn tool_show_refs_schema(_generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "type": "boolean",
        "default": true
    })
}

#[requires(true)]
#[ensures(ret == Some(true))]
fn tool_show_refs_default() -> Option<bool> {
    Some(true)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub fn run_tool_gentufa(request: ToolGentufaRequest) -> Result<ToolRenderedOutput> {
    let content_type = request.format.content_type();
    run_tool_command(Command::from(request), Some(content_type))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub fn run_tool_vlasei(request: ToolVlaseiRequest) -> Result<ToolRenderedOutput> {
    let content_type = request.format.content_type();
    run_tool_command(Command::from(request), Some(content_type))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub fn run_tool_cukta(request: ToolCuktaRequest) -> Result<ToolRenderedOutput> {
    run_tool_cukta_inner(request, None)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub fn run_tool_cukta_with_context(
    request: ToolCuktaRequest,
    context: &mut ToolExecutionContext<'_>,
) -> Result<ToolRenderedOutput> {
    run_tool_cukta_inner(request, Some(context))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn run_tool_cukta_inner(
    request: ToolCuktaRequest,
    tool_context: Option<&mut ToolExecutionContext<'_>>,
) -> Result<ToolRenderedOutput> {
    let content_type = request.format.content_type();
    run_tool_command_with_context(Command::from(request), Some(content_type), tool_context)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub fn run_tool_vlacku(request: ToolVlackuRequest) -> Result<ToolRenderedOutput> {
    run_tool_vlacku_inner(request, None)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub fn run_tool_vlacku_with_context(
    request: ToolVlackuRequest,
    context: &mut ToolExecutionContext<'_>,
) -> Result<ToolRenderedOutput> {
    run_tool_vlacku_inner(request, Some(context))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn run_tool_vlacku_inner(
    request: ToolVlackuRequest,
    tool_context: Option<&mut ToolExecutionContext<'_>>,
) -> Result<ToolRenderedOutput> {
    let command = Command::try_from(request)?;
    run_tool_command_with_context(command, Some(TEXT_PLAIN_CONTENT_TYPE), tool_context)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub fn run_tool_jvozba(request: ToolJvozbaRequest) -> Result<ToolRenderedOutput> {
    run_tool_command(Command::from(request), Some(TEXT_PLAIN_CONTENT_TYPE))
}

/// How a tool caller's source `word` should be read.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GimfihiSourceWordKind {
    /// Bare phonetic IPA within the supported inventory, always transliterated to Lojban (the MCP tool).
    Ipa,
    /// Lojban letters by default, with `[IPA]` opting into transliteration (the
    /// CLI/Discord/web bracket convention).
    LojbanOrBracketedIpa,
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub fn run_tool_gimfihi(
    request: ToolGimfihiRequest,
    word_kind: GimfihiSourceWordKind,
) -> Result<ToolRenderedOutput> {
    let content_type = request.format.content_type();
    let command = Command::try_from(ToolGimfihiCommandInput { request, word_kind })?;
    run_tool_command(command, Some(content_type))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn tool_gimfihi_source_to_input(
    source: ToolGimfihiSource,
    word_kind: GimfihiSourceWordKind,
) -> Result<GimfihiSourceInput> {
    if let Some(weight) = source.weight
        && !(GIMFIHI_MIN_WEIGHT..=GIMFIHI_MAX_WEIGHT).contains(&weight)
    {
        bail!(
            "source weight for `{}` must be from {GIMFIHI_MIN_WEIGHT} to {GIMFIHI_MAX_WEIGHT}, got {weight}",
            source.language
        );
    }
    Ok(match word_kind {
        GimfihiSourceWordKind::Ipa => {
            GimfihiSourceInput::from_ipa_fields(&source.language, &source.word, source.weight)
        }
        GimfihiSourceWordKind::LojbanOrBracketedIpa => {
            GimfihiSourceInput::from_fields(&source.language, &source.word, source.weight)
        }
    })
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn run_tool_command(
    command: Command,
    content_type: Option<&'static str>,
) -> Result<ToolRenderedOutput> {
    run_tool_command_with_context(command, content_type, None)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn run_tool_command_with_context(
    command: Command,
    content_type: Option<&'static str>,
    tool_context: Option<&mut ToolExecutionContext<'_>>,
) -> Result<ToolRenderedOutput> {
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let status = run_cli_command_with_tool_context(
        command,
        &mut stdout,
        &mut stderr,
        CliColorPolicy::never(),
        DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
        None,
        CliProgressPolicy::disabled(),
        None,
        tool_context,
        None,
        false,
        true,
        PlaceNotation::Display,
        &jbotci_interrupt::CancellationToken::never(),
    )?;
    let stderr =
        String::from_utf8(stderr).context("jbotci tool diagnostics were not valid UTF-8")?;
    Ok(ToolRenderedOutput::new(
        status,
        stdout,
        stderr,
        content_type,
    ))
}

const TEXT_PLAIN_CONTENT_TYPE: &str = "text/plain; charset=utf-8";
const APPLICATION_JSON_CONTENT_TYPE: &str = "application/json; charset=utf-8";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn indentation_tool_schemas_and_requests_share_the_bound() {
        for schema in [
            tool_request_schema::<ToolGentufaRequest>(),
            tool_request_schema::<ToolVlaseiRequest>(),
        ] {
            assert_eq!(schema["properties"]["indent"]["minimum"], 0);
            assert_eq!(
                schema["properties"]["indent"]["maximum"],
                Indentation::MAX_SPACES
            );
            let indent_desc = schema["properties"]["indent"]["description"]
                .as_str()
                .expect("indent description");
            assert!(indent_desc.contains("raw"), "{indent_desc}");
            assert!(indent_desc.contains("`0`"), "{indent_desc}");
            assert!(indent_desc.contains("ignored"), "{indent_desc}");
        }
        for spaces in 0..=Indentation::MAX_SPACES {
            let value = serde_json::json!({"text": "mi klama", "indent": spaces});
            let syntax = serde_json::from_value::<ToolGentufaRequest>(value.clone()).unwrap();
            let words = serde_json::from_value::<ToolVlaseiRequest>(value).unwrap();
            assert_eq!(syntax.indent.unwrap().spaces(), spaces);
            assert_eq!(words.indent.unwrap().spaces(), spaces);
        }
        for indent in [
            serde_json::json!(-1),
            serde_json::json!(9),
            serde_json::json!(1.5),
        ] {
            let value = serde_json::json!({"text": "mi klama", "indent": indent});
            assert!(serde_json::from_value::<ToolGentufaRequest>(value.clone()).is_err());
            assert!(serde_json::from_value::<ToolVlaseiRequest>(value).is_err());
        }
        assert!(
            serde_json::from_value::<ToolGentufaRequest>(
                serde_json::json!({"text":"mi", "indent":null})
            )
            .unwrap()
            .indent
            .is_none()
        );
    }

    #[requires(true)]
    #[ensures(ret.format == format && ret.show_defs == show_defs)]
    fn gentufa_request(format: ToolGentufaFormat, show_defs: bool) -> ToolGentufaRequest {
        ToolGentufaRequest {
            text: "mi klama".to_owned(),
            format,
            dialect: None,
            show_defs,
            show_spans: false,
            show_refs: None,
            show_elided: false,
            show_glosses: false,
            show_compounds: true,
            decompose_lujvo: false,
            indent: None,
            orthography: Default::default(),
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_tool_request_schema_inlines_and_types_documented_enums() {
        let schema = tool_request_schema::<ToolGentufaRequest>();

        assert!(!json_value_contains_key(&schema, "$ref"));
        assert!(!json_value_contains_key(&schema, "$defs"));
        assert_eq!(schema["properties"]["format"]["type"], "string");
        assert!(schema["properties"]["format"]["oneOf"].is_array());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn orthography_schema_lists_the_three_orthographies_and_the_escape() {
        for schema in [
            tool_request_schema::<ToolGentufaRequest>(),
            tool_request_schema::<ToolVlaseiRequest>(),
            tool_request_schema::<ToolCuktaRequest>(),
        ] {
            let orthography = &schema["properties"]["orthography"];
            assert_eq!(orthography["type"], "string");
            let values = orthography["oneOf"]
                .as_array()
                .expect("documented orthography values")
                .iter()
                .map(|value| value["const"].as_str().expect("value name"))
                .collect::<Vec<_>>();
            assert_eq!(values, ["latin", "cyrillic", "zbalermorna"]);
            let description = orthography["description"].as_str().unwrap();
            assert!(description.contains(r"\u{ED8A}"), "{description}");
            assert!(description.contains("ignored for"), "{description}");
        }
    }

    /// Run `gentufa` on `mi klama` in one format and orthography.
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_in(format: ToolGentufaFormat, orthography: Orthography) -> ToolRenderedOutput {
        run_tool_gentufa(ToolGentufaRequest {
            orthography,
            ..gentufa_request(format, false)
        })
        .expect("gentufa tool runs")
    }

    #[requires(true)]
    #[ensures(true)]
    fn vlasei_in(format: ToolVlaseiFormat, orthography: Orthography) -> ToolRenderedOutput {
        run_tool_vlasei(ToolVlaseiRequest {
            text: "mi klama".to_owned(),
            format,
            dialect: None,
            show_spans: false,
            decompose_lujvo: false,
            indent: None,
            orthography,
        })
        .expect("vlasei tool runs")
    }

    #[requires(true)]
    #[ensures(true)]
    fn has_zbalermorna(output: &ToolRenderedOutput) -> bool {
        String::from_utf8_lossy(&output.stdout).contains('\u{ED87}')
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_orthography_applies_to_display_formats_and_is_masked_for_latin_data() {
        for format in [
            ToolGentufaFormat::Tree,
            ToolGentufaFormat::Brackets,
            ToolGentufaFormat::Plain,
            ToolGentufaFormat::MeksoGfm,
            ToolGentufaFormat::MeksoMathml,
            ToolGentufaFormat::Svg,
        ] {
            let latin = gentufa_in(format, Orthography::Latin);
            assert!(!has_zbalermorna(&latin), "{format:?}");
            let zbalermorna = gentufa_in(format, Orthography::Zbalermorna);
            assert!(has_zbalermorna(&zbalermorna), "{format:?}");
            let cyrillic = gentufa_in(format, Orthography::Cyrillic);
            assert!(
                String::from_utf8_lossy(&cyrillic.stdout).contains("м"),
                "{format:?}"
            );
        }
        let latin = gentufa_in(ToolGentufaFormat::Png, Orthography::Latin);
        let zbalermorna = gentufa_in(ToolGentufaFormat::Png, Orthography::Zbalermorna);
        assert_ne!(latin.stdout, zbalermorna.stdout);
        for format in [ToolGentufaFormat::Json, ToolGentufaFormat::Raw] {
            for orthography in [Orthography::Cyrillic, Orthography::Zbalermorna] {
                assert_eq!(
                    gentufa_in(format, orthography),
                    gentufa_in(format, Orthography::Latin),
                    "{format:?} {orthography:?}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlasei_orthography_applies_to_display_formats_and_is_masked_for_latin_data() {
        for format in [ToolVlaseiFormat::Tree, ToolVlaseiFormat::Brackets] {
            assert!(
                !has_zbalermorna(&vlasei_in(format, Orthography::Latin)),
                "{format:?}"
            );
            assert!(
                has_zbalermorna(&vlasei_in(format, Orthography::Zbalermorna)),
                "{format:?}"
            );
            assert!(
                String::from_utf8_lossy(&vlasei_in(format, Orthography::Cyrillic).stdout)
                    .contains("м"),
                "{format:?}"
            );
        }
        for format in [
            ToolVlaseiFormat::Ipa,
            ToolVlaseiFormat::Json,
            ToolVlaseiFormat::Raw,
        ] {
            for orthography in [Orthography::Cyrillic, Orthography::Zbalermorna] {
                assert_eq!(
                    vlasei_in(format, orthography),
                    vlasei_in(format, Orthography::Latin),
                    "{format:?} {orthography:?}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn definition_grounding_defaults_to_true_when_requests_omit_the_field() {
        let gentufa: ToolGentufaRequest =
            serde_json::from_value(serde_json::json!({ "text": "mi klama" }))
                .expect("gentufa request without show-defs");

        assert!(gentufa.show_defs);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn definition_grounding_schema_documents_true_defaults() {
        let schema = tool_request_schema::<ToolGentufaRequest>();
        assert_eq!(schema["properties"]["show-defs"]["default"], true);
        let description = schema["properties"]["show-defs"]["description"]
            .as_str()
            .expect("show-defs description");
        assert!(description.contains("by default"), "{description}");
        assert!(description.contains("suppressed"), "{description}");
        assert!(description.contains("`raw`"), "{description}");
        assert!(description.contains("recovery"), "{description}");
        for property in ["show-spans", "show-refs", "decompose-lujvo"] {
            let desc = schema["properties"][property]["description"]
                .as_str()
                .unwrap_or_else(|| panic!("{property} description"));
            assert!(
                desc.to_ascii_lowercase().contains("ignored"),
                "{property}: {desc}"
            );
        }
        let vlasei_schema = tool_request_schema::<ToolVlaseiRequest>();
        for property in ["show-spans", "decompose-lujvo"] {
            let desc = vlasei_schema["properties"][property]["description"]
                .as_str()
                .unwrap_or_else(|| panic!("{property} description"));
            assert!(
                desc.to_ascii_lowercase().contains("ignored"),
                "{property}: {desc}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_plain_uses_the_shared_normalized_printer() {
        let output = run_tool_gentufa(gentufa_display_request(
            "mi klama lo zarci",
            ToolGentufaFormat::Plain,
            true,
            false,
            true,
        ))
        .expect("plain MCP gentufa output");

        assert_eq!(output.status, ToolStatus::Success);
        assert_eq!(output.stdout, "mi kláma lo zárci ku vaŭ\n".as_bytes());
        assert_eq!(
            output.content_type.as_deref(),
            Some(TEXT_PLAIN_CONTENT_TYPE)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_mekso_gfm_uses_markdown_math_and_content_type() {
        let output = run_tool_gentufa(gentufa_display_request(
            "pa re",
            ToolGentufaFormat::MeksoGfm,
            false,
            false,
            true,
        ))
        .expect("mekso/gfm MCP gentufa output");

        assert_eq!(output.status, ToolStatus::Success);
        assert_eq!(output.stdout, b"$`12`$\n");
        assert_eq!(
            output.content_type.as_deref(),
            Some("text/markdown; charset=utf-8")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_mekso_mathml_follows_indent_and_content_type() {
        for (indent, expected) in [
            (
                None,
                "go'i li <math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">\n  <mn>12</mn>\n</math>\n",
            ),
            (
                Some(0),
                "go'i li <math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\"><mn>12</mn></math>\n",
            ),
            (
                Some(5),
                "go'i li <math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">\n     <mn>12</mn>\n</math>\n",
            ),
        ] {
            let mut request = gentufa_display_request(
                "go'i li pa re",
                ToolGentufaFormat::MeksoMathml,
                false,
                false,
                true,
            );
            request.indent = indent.map(|spaces| Indentation::try_from(spaces).unwrap());
            let output = run_tool_gentufa(request).expect("mekso/mathml MCP gentufa output");
            assert_eq!(output.status, ToolStatus::Success, "{indent:?}");
            assert_eq!(
                output.stdout_text().expect("UTF-8 output"),
                expected,
                "{indent:?}"
            );
            assert_eq!(
                output.content_type.as_deref(),
                Some("text/html; charset=utf-8")
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_mekso_formats_are_named_in_the_schema_and_bare_mekso_is_rejected() {
        let schema = tool_request_schema::<ToolGentufaRequest>();
        let names: Vec<&str> = schema["properties"]["format"]["oneOf"]
            .as_array()
            .expect("format variants")
            .iter()
            .filter_map(|variant| variant["const"].as_str())
            .collect();
        assert!(names.contains(&"mekso/gfm"), "{names:?}");
        assert!(names.contains(&"mekso/mathml"), "{names:?}");
        assert!(!names.contains(&"mekso"), "{names:?}");
        for (name, format) in [
            ("mekso/gfm", ToolGentufaFormat::MeksoGfm),
            ("mekso/mathml", ToolGentufaFormat::MeksoMathml),
        ] {
            let decoded: ToolGentufaRequest = serde_json::from_value(serde_json::json!({
                "text": "pa re",
                "format": name,
                "show-defs": false,
            }))
            .expect("mekso request schema");
            assert_eq!(decoded.format, format);
        }
        let error = serde_json::from_value::<ToolGentufaRequest>(serde_json::json!({
            "text": "pa re",
            "format": "mekso",
        }))
        .expect_err("bare mekso is not a format");
        let error = error.to_string();
        assert!(error.contains("unknown variant `mekso`"), "{error}");
        assert!(
            error.contains("mekso/gfm") && error.contains("mekso/mathml"),
            "{error}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_machine_formats_suppress_definitions() {
        for format in [
            ToolGentufaFormat::Raw,
            ToolGentufaFormat::Json,
            ToolGentufaFormat::Svg,
            ToolGentufaFormat::Png,
        ] {
            let grounded = run_tool_gentufa(gentufa_request(format, true))
                .expect("grounded machine gentufa output");
            let ungrounded = run_tool_gentufa(gentufa_request(format, false))
                .expect("ungrounded machine gentufa output");

            assert_eq!(grounded.status, ToolStatus::Success, "{format:?}");
            assert_eq!(grounded.stdout, ungrounded.stdout, "{format:?}");
            match format {
                ToolGentufaFormat::Raw => {
                    let raw = grounded.stdout_text().expect("UTF-8 raw");
                    assert!(!raw.contains("1. mi |"), "{raw}");
                    assert!(raw.starts_with("TextSyntax {"), "{raw}");
                }
                ToolGentufaFormat::Json => {
                    let _: serde_json::Value = serde_json::from_slice(&grounded.stdout)
                        .expect("single pure JSON document");
                }
                ToolGentufaFormat::Svg => {
                    let svg = grounded.stdout_text().expect("UTF-8 SVG");
                    let document = roxmltree::Document::parse(svg).expect("valid SVG XML");
                    assert_eq!(document.root_element().tag_name().name(), "svg");
                }
                ToolGentufaFormat::Png => {
                    assert!(grounded.stdout.starts_with(b"\x89PNG\r\n\x1a\n"));
                }
                ToolGentufaFormat::Tree
                | ToolGentufaFormat::Brackets
                | ToolGentufaFormat::Plain
                | ToolGentufaFormat::MeksoGfm
                | ToolGentufaFormat::MeksoMathml => {
                    unreachable!("human format excluded from loop")
                }
            }
        }
    }

    #[requires(!text.is_empty())]
    #[ensures(ret.format == format && ret.show_elided == show_elided)]
    #[ensures(ret.show_glosses == show_glosses && ret.show_compounds == show_compounds)]
    fn gentufa_display_request(
        text: &str,
        format: ToolGentufaFormat,
        show_elided: bool,
        show_glosses: bool,
        show_compounds: bool,
    ) -> ToolGentufaRequest {
        ToolGentufaRequest {
            text: text.to_owned(),
            format,
            dialect: None,
            show_defs: false,
            show_spans: false,
            show_refs: None,
            show_elided,
            show_glosses,
            show_compounds,
            decompose_lujvo: false,
            indent: None,
            orthography: Default::default(),
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_display_controls_default_to_compounds_on_and_glosses_off() {
        let request: ToolGentufaRequest =
            serde_json::from_value(serde_json::json!({ "text": "mi klama" }))
                .expect("gentufa request without display controls");
        assert!(!request.show_elided);
        assert!(!request.show_glosses);
        assert!(request.show_compounds);

        let schema = tool_request_schema::<ToolGentufaRequest>();
        for (property, default, note) in [
            ("show-elided", false, "Ignored for `raw`"),
            ("show-glosses", false, "ignored for other formats"),
            ("show-compounds", true, "ignored for other formats"),
        ] {
            let property_schema = &schema["properties"][property];
            assert_eq!(property_schema["type"], "boolean", "{property}");
            assert_eq!(property_schema["default"], default, "{property}");
            let description = property_schema["description"]
                .as_str()
                .unwrap_or_else(|| panic!("{property} description"));
            assert!(description.contains(note), "{property}: {description}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_image_controls_are_masked_for_non_image_formats() {
        for format in [
            ToolGentufaFormat::Tree,
            ToolGentufaFormat::Brackets,
            ToolGentufaFormat::Plain,
            ToolGentufaFormat::MeksoGfm,
            ToolGentufaFormat::MeksoMathml,
            ToolGentufaFormat::Raw,
            ToolGentufaFormat::Json,
        ] {
            let text = "mi pa moi klama";
            let baseline =
                run_tool_gentufa(gentufa_display_request(text, format, false, false, true))
                    .expect("baseline gentufa output");
            let glossed =
                run_tool_gentufa(gentufa_display_request(text, format, false, true, true))
                    .expect("glossed gentufa output");
            let uncoalesced =
                run_tool_gentufa(gentufa_display_request(text, format, false, false, false))
                    .expect("uncoalesced gentufa output");

            assert_eq!(baseline.status, ToolStatus::Success, "{format:?}");
            assert_eq!(glossed.stdout, baseline.stdout, "{format:?}");
            assert_eq!(uncoalesced.stdout, baseline.stdout, "{format:?}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_elision_is_masked_for_raw_and_honored_elsewhere() {
        let raw = run_tool_gentufa(gentufa_display_request(
            "mi klama",
            ToolGentufaFormat::Raw,
            false,
            false,
            true,
        ))
        .expect("raw gentufa output");
        let raw_elided = run_tool_gentufa(gentufa_display_request(
            "mi klama",
            ToolGentufaFormat::Raw,
            true,
            false,
            true,
        ))
        .expect("raw gentufa output with show-elided");
        assert_eq!(raw.status, ToolStatus::Success);
        assert_eq!(raw_elided.stdout, raw.stdout);

        for format in [
            ToolGentufaFormat::Tree,
            ToolGentufaFormat::Brackets,
            ToolGentufaFormat::Plain,
            ToolGentufaFormat::MeksoGfm,
            ToolGentufaFormat::MeksoMathml,
            ToolGentufaFormat::Json,
            ToolGentufaFormat::Svg,
        ] {
            let plain = run_tool_gentufa(gentufa_display_request(
                "mi klama", format, false, false, true,
            ))
            .expect("plain gentufa output");
            let elided = run_tool_gentufa(gentufa_display_request(
                "mi klama", format, true, false, true,
            ))
            .expect("elided gentufa output");
            assert_eq!(elided.status, ToolStatus::Success, "{format:?}");
            let plain = plain.stdout_text().expect("UTF-8 output");
            let elided = elided.stdout_text().expect("UTF-8 output");
            assert!(!plain.contains("vaŭ"), "{format:?}: {plain}");
            assert!(elided.contains("vaŭ"), "{format:?}: {elided}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_image_formats_honor_display_controls() {
        for format in [ToolGentufaFormat::Svg, ToolGentufaFormat::Png] {
            let text = "mi pa moi klama";
            let baseline =
                run_tool_gentufa(gentufa_display_request(text, format, false, false, true))
                    .expect("baseline image");
            let uncoalesced =
                run_tool_gentufa(gentufa_display_request(text, format, false, false, false))
                    .expect("uncoalesced image");
            let glossed =
                run_tool_gentufa(gentufa_display_request(text, format, false, true, true))
                    .expect("glossed image");
            let elided = run_tool_gentufa(gentufa_display_request(text, format, true, false, true))
                .expect("elided image");
            for output in [&baseline, &uncoalesced, &glossed, &elided] {
                assert_eq!(output.status, ToolStatus::Success, "{format:?}");
                assert_eq!(
                    output.content_type.as_deref(),
                    Some(format.content_type()),
                    "{format:?}"
                );
            }
            assert_ne!(uncoalesced.stdout, baseline.stdout, "{format:?}");
            assert_ne!(glossed.stdout, baseline.stdout, "{format:?}");
            assert_ne!(elided.stdout, baseline.stdout, "{format:?}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_human_formats_prepend_definitions() {
        for format in [
            ToolGentufaFormat::Tree,
            ToolGentufaFormat::Brackets,
            ToolGentufaFormat::Plain,
            ToolGentufaFormat::MeksoGfm,
            ToolGentufaFormat::MeksoMathml,
        ] {
            let grounded = run_tool_gentufa(gentufa_request(format, true))
                .expect("grounded human gentufa output");
            let ungrounded = run_tool_gentufa(gentufa_request(format, false))
                .expect("ungrounded human gentufa output");
            let grounded = grounded.stdout_text().expect("UTF-8 gentufa output");
            let ungrounded = ungrounded.stdout_text().expect("UTF-8 gentufa output");
            let definitions = grounded
                .strip_suffix(ungrounded)
                .expect("show-defs only prepends definitions");

            let (first, second) = if format == ToolGentufaFormat::MeksoGfm {
                (
                    "1\\. mi \\| by: officialdata \\| cmavo: KOhA3",
                    "\n2\\. klama \\| by: officialdata \\| gismu",
                )
            } else {
                (
                    "1. mi | by: officialdata | cmavo: KOhA3",
                    "\n2. klama | by: officialdata | gismu",
                )
            };
            assert!(
                definitions.starts_with(first),
                "{format:?}: {definitions:?}"
            );
            assert!(definitions.contains(second), "{format:?}: {definitions:?}");
            assert!(definitions.ends_with('\n'), "{format:?}");
        }
    }

    #[requires(schema.is_object())]
    #[ensures(ret.is_object())]
    fn fill_missing_published_defaults(base: Value, schema: &Value) -> Value {
        let mut object = base
            .as_object()
            .expect("base request is a JSON object")
            .clone();
        let properties = schema["properties"]
            .as_object()
            .expect("schema has properties");
        for (name, property_schema) in properties {
            if !object.contains_key(name)
                && let Some(default_value) = property_schema.get("default")
            {
                object.insert(name.clone(), default_value.clone());
            }
        }
        Value::Object(object)
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tools_accept_minimal_and_published_default_filled_requests_across_all_formats() {
        let gentufa_schema = tool_request_schema::<ToolGentufaRequest>();
        let gentufa_formats = gentufa_schema["properties"]["format"]["oneOf"]
            .as_array()
            .expect("gentufa schema formats");
        assert_eq!(gentufa_formats.len(), 9);
        for variant in gentufa_formats {
            let format = variant["const"].as_str().expect("format name");
            let minimal_json = serde_json::json!({ "text": "mi klama", "format": format });
            let filled_json =
                fill_missing_published_defaults(minimal_json.clone(), &gentufa_schema);

            let minimal_req: ToolGentufaRequest =
                serde_json::from_value(minimal_json).expect("minimal gentufa request");
            let filled_req: ToolGentufaRequest =
                serde_json::from_value(filled_json).expect("default-filled gentufa request");

            let minimal_out = run_tool_gentufa(minimal_req).expect("minimal gentufa runs");
            let filled_out = run_tool_gentufa(filled_req).expect("default-filled gentufa runs");

            assert_eq!(minimal_out.status, ToolStatus::Success, "{format}");
            assert_eq!(filled_out, minimal_out, "{format}");
        }

        // Raw gentufa with defaults equals explicit `"show-defs": false`.
        let raw_default = run_tool_gentufa(
            serde_json::from_value(serde_json::json!({ "text": "mi klama", "format": "raw" }))
                .expect("raw default request"),
        )
        .expect("raw default runs");
        let raw_no_defs = run_tool_gentufa(
            serde_json::from_value(serde_json::json!({
                "text": "mi klama",
                "format": "raw",
                "show-defs": false
            }))
            .expect("raw show-defs=false request"),
        )
        .expect("raw show-defs=false runs");
        assert_eq!(raw_default, raw_no_defs);

        // Tree refs omitted equals true, and false disables them.
        let tree_omitted = run_tool_gentufa(
            serde_json::from_value(serde_json::json!({
                "text": "mi klama",
                "format": "tree",
                "show-defs": false
            }))
            .expect("tree omitted refs"),
        )
        .expect("tree omitted refs runs");
        let tree_true = run_tool_gentufa(
            serde_json::from_value(serde_json::json!({
                "text": "mi klama",
                "format": "tree",
                "show-defs": false,
                "show-refs": true
            }))
            .expect("tree show-refs=true"),
        )
        .expect("tree show-refs=true runs");
        let tree_false = run_tool_gentufa(
            serde_json::from_value(serde_json::json!({
                "text": "mi klama",
                "format": "tree",
                "show-defs": false,
                "show-refs": false
            }))
            .expect("tree show-refs=false"),
        )
        .expect("tree show-refs=false runs");
        assert_eq!(tree_omitted, tree_true);
        assert_ne!(tree_false.stdout, tree_true.stdout);
        assert!(tree_true.stdout_text().expect("UTF-8").contains('⟨'));
        assert!(!tree_false.stdout_text().expect("UTF-8").contains('⟨'));

        let vlasei_schema = tool_request_schema::<ToolVlaseiRequest>();
        let vlasei_formats = vlasei_schema["properties"]["format"]["oneOf"]
            .as_array()
            .expect("vlasei schema formats");
        assert_eq!(vlasei_formats.len(), 5);
        for variant in vlasei_formats {
            let format = variant["const"].as_str().expect("format name");
            let minimal_json = serde_json::json!({ "text": "mi klama", "format": format });
            let filled_json = fill_missing_published_defaults(minimal_json.clone(), &vlasei_schema);

            let minimal_req: ToolVlaseiRequest =
                serde_json::from_value(minimal_json).expect("minimal vlasei request");
            let filled_req: ToolVlaseiRequest =
                serde_json::from_value(filled_json).expect("default-filled vlasei request");

            let minimal_out = run_tool_vlasei(minimal_req).expect("minimal vlasei runs");
            let filled_out = run_tool_vlasei(filled_req).expect("default-filled vlasei runs");

            assert_eq!(minimal_out.status, ToolStatus::Success, "{format}");
            assert_eq!(filled_out, minimal_out, "{format}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tools_convert_all_option_combinations_and_preserve_raw_zero_indent() {
        let indents = [
            None,
            Some(Indentation::try_from(0).unwrap()),
            Some(Indentation::try_from(3).unwrap()),
            Some(Indentation::try_from(8).unwrap()),
        ];

        for format in [
            ToolGentufaFormat::Tree,
            ToolGentufaFormat::Brackets,
            ToolGentufaFormat::Plain,
            ToolGentufaFormat::MeksoGfm,
            ToolGentufaFormat::MeksoMathml,
            ToolGentufaFormat::Raw,
            ToolGentufaFormat::Json,
            ToolGentufaFormat::Svg,
            ToolGentufaFormat::Png,
        ] {
            let expected_cmd_format = format.command_format();
            let cli_fmt = expected_cmd_format.format;
            // Base request with defaults, each boolean flipped separately, and all flipped together.
            let mut variants = Vec::new();
            let default_req = gentufa_request(format, true);
            variants.push(default_req.clone());
            variants.push(ToolGentufaRequest {
                show_defs: false,
                ..default_req.clone()
            });
            variants.push(ToolGentufaRequest {
                show_spans: true,
                ..default_req.clone()
            });
            variants.push(ToolGentufaRequest {
                show_refs: Some(true),
                ..default_req.clone()
            });
            variants.push(ToolGentufaRequest {
                show_refs: Some(false),
                ..default_req.clone()
            });
            variants.push(ToolGentufaRequest {
                show_elided: true,
                ..default_req.clone()
            });
            variants.push(ToolGentufaRequest {
                show_glosses: true,
                ..default_req.clone()
            });
            variants.push(ToolGentufaRequest {
                show_compounds: false,
                ..default_req.clone()
            });
            variants.push(ToolGentufaRequest {
                decompose_lujvo: true,
                ..default_req.clone()
            });
            // All booleans flipped together, plus Cyrillic orthography.
            variants.push(ToolGentufaRequest {
                show_defs: false,
                show_spans: true,
                show_refs: Some(false),
                show_elided: true,
                show_glosses: true,
                show_compounds: false,
                decompose_lujvo: true,
                orthography: Orthography::Cyrillic,
                ..default_req.clone()
            });
            // All booleans enabled, plus Cyrillic orthography.
            variants.push(ToolGentufaRequest {
                show_defs: true,
                show_spans: true,
                show_refs: Some(true),
                show_elided: true,
                show_glosses: true,
                show_compounds: false,
                decompose_lujvo: true,
                orthography: Orthography::Cyrillic,
                ..default_req
            });

            for base in variants {
                for indent in indents {
                    let req = ToolGentufaRequest {
                        indent,
                        ..base.clone()
                    };
                    let Command::Gentufa(input) = Command::from(req.clone()) else {
                        panic!("expected gentufa command");
                    };
                    let expect_spans = matches!(format, ToolGentufaFormat::Tree);
                    let expect_refs = matches!(format, ToolGentufaFormat::Tree);
                    let expect_defs = matches!(
                        format,
                        ToolGentufaFormat::Tree
                            | ToolGentufaFormat::Brackets
                            | ToolGentufaFormat::Plain
                            | ToolGentufaFormat::MeksoGfm
                            | ToolGentufaFormat::MeksoMathml
                    );
                    let expect_decompose = expect_defs;
                    let expect_orthography =
                        !matches!(format, ToolGentufaFormat::Raw | ToolGentufaFormat::Json);
                    let expect_indent = match format {
                        ToolGentufaFormat::Tree
                        | ToolGentufaFormat::Json
                        | ToolGentufaFormat::MeksoMathml => req.indent,
                        ToolGentufaFormat::Raw => req.indent.filter(|value| value.spaces() == 0),
                        ToolGentufaFormat::Brackets
                        | ToolGentufaFormat::Plain
                        | ToolGentufaFormat::MeksoGfm
                        | ToolGentufaFormat::Svg
                        | ToolGentufaFormat::Png => None,
                    };
                    let expect_elided = format != ToolGentufaFormat::Raw;
                    let expect_image =
                        matches!(format, ToolGentufaFormat::Svg | ToolGentufaFormat::Png);
                    assert_eq!(input.format, cli_fmt, "{format:?}");
                    assert_eq!(
                        input.output_type, expected_cmd_format.output_type,
                        "{format:?}"
                    );
                    assert_eq!(
                        input.show_spans,
                        req.show_spans && expect_spans,
                        "{format:?}"
                    );
                    assert_eq!(
                        input.show_refs,
                        expect_refs && req.show_refs.unwrap_or(true),
                        "{format:?}"
                    );
                    assert_eq!(input.show_defs, req.show_defs && expect_defs, "{format:?}");
                    assert_eq!(
                        input.decompose_lujvo,
                        req.decompose_lujvo && expect_decompose,
                        "{format:?}"
                    );
                    assert_eq!(
                        input.orthography,
                        if expect_orthography {
                            req.orthography
                        } else {
                            Orthography::Latin
                        },
                        "{format:?}"
                    );
                    assert_eq!(input.indent, expect_indent, "{format:?}");
                    assert_eq!(
                        input.show_elided,
                        req.show_elided && expect_elided,
                        "{format:?}"
                    );
                    assert_eq!(
                        input.show_glosses,
                        req.show_glosses && expect_image,
                        "{format:?}"
                    );
                    assert_eq!(
                        input.show_compounds,
                        !expect_image || req.show_compounds,
                        "{format:?}"
                    );
                    validate_gentufa_options(&input, GlyphStyle::Unicode)
                        .unwrap_or_else(|err| panic!("CLI validation failed for {req:?}: {err}"));
                }
            }
        }

        // Raw gentufa indent 3 and 8 equal omission, while 0 stays compact.
        let raw_none = run_tool_gentufa(ToolGentufaRequest {
            indent: None,
            ..gentufa_request(ToolGentufaFormat::Raw, false)
        })
        .expect("raw gentufa indent=None");
        let raw_zero = run_tool_gentufa(ToolGentufaRequest {
            indent: Some(Indentation::try_from(0).unwrap()),
            ..gentufa_request(ToolGentufaFormat::Raw, false)
        })
        .expect("raw gentufa indent=0");
        let raw_three = run_tool_gentufa(ToolGentufaRequest {
            indent: Some(Indentation::try_from(3).unwrap()),
            ..gentufa_request(ToolGentufaFormat::Raw, false)
        })
        .expect("raw gentufa indent=3");
        let raw_eight = run_tool_gentufa(ToolGentufaRequest {
            indent: Some(Indentation::try_from(8).unwrap()),
            ..gentufa_request(ToolGentufaFormat::Raw, false)
        })
        .expect("raw gentufa indent=8");
        assert_eq!(raw_three, raw_none);
        assert_eq!(raw_eight, raw_none);
        assert_ne!(raw_zero.stdout, raw_none.stdout);
        assert_eq!(
            raw_zero.stdout_text().expect("UTF-8").lines().count(),
            1,
            "raw indent 0 stays compact"
        );

        for format in [
            ToolVlaseiFormat::Tree,
            ToolVlaseiFormat::Brackets,
            ToolVlaseiFormat::Ipa,
            ToolVlaseiFormat::Raw,
            ToolVlaseiFormat::Json,
        ] {
            let cli_fmt = format.command_format();
            let base = ToolVlaseiRequest {
                text: "mi klama".to_owned(),
                format,
                dialect: None,
                show_spans: false,
                decompose_lujvo: false,
                indent: None,
                orthography: Orthography::Latin,
            };
            let variants = [
                base.clone(),
                ToolVlaseiRequest {
                    show_spans: true,
                    ..base.clone()
                },
                ToolVlaseiRequest {
                    decompose_lujvo: true,
                    ..base.clone()
                },
                ToolVlaseiRequest {
                    show_spans: true,
                    decompose_lujvo: true,
                    orthography: Orthography::Cyrillic,
                    ..base
                },
            ];
            for variant in variants {
                for indent in indents {
                    let req = ToolVlaseiRequest {
                        indent,
                        ..variant.clone()
                    };
                    let Command::Vlasei(input) = Command::from(req.clone()) else {
                        panic!("expected vlasei command");
                    };
                    let expect_spans = matches!(format, ToolVlaseiFormat::Tree);
                    let expect_decompose =
                        matches!(format, ToolVlaseiFormat::Tree | ToolVlaseiFormat::Brackets);
                    let expect_orthography = expect_decompose;
                    let expect_indent = match format {
                        ToolVlaseiFormat::Tree | ToolVlaseiFormat::Json => req.indent,
                        ToolVlaseiFormat::Raw => req.indent.filter(|value| value.spaces() == 0),
                        ToolVlaseiFormat::Brackets | ToolVlaseiFormat::Ipa => None,
                    };
                    assert_eq!(input.format, cli_fmt, "{format:?}");
                    assert_eq!(
                        input.show_spans,
                        req.show_spans && expect_spans,
                        "{format:?}"
                    );
                    assert_eq!(
                        input.decompose_lujvo,
                        req.decompose_lujvo && expect_decompose,
                        "{format:?}"
                    );
                    assert_eq!(
                        input.orthography,
                        if expect_orthography {
                            req.orthography
                        } else {
                            Orthography::Latin
                        },
                        "{format:?}"
                    );
                    assert_eq!(input.indent, expect_indent, "{format:?}");
                    validate_vlasei_options(&input, GlyphStyle::Unicode)
                        .unwrap_or_else(|err| panic!("CLI validation failed for {req:?}: {err}"));
                }
            }
        }

        // Raw vlasei indent 3 and 8 equal omission, while 0 stays compact.
        let vlasei_raw = |indent| {
            run_tool_vlasei(ToolVlaseiRequest {
                text: "mi klama".to_owned(),
                format: ToolVlaseiFormat::Raw,
                dialect: None,
                show_spans: false,
                decompose_lujvo: false,
                indent,
                orthography: Orthography::Latin,
            })
            .expect("raw vlasei runs")
        };
        let v_none = vlasei_raw(None);
        let v_zero = vlasei_raw(Some(Indentation::try_from(0).unwrap()));
        let v_three = vlasei_raw(Some(Indentation::try_from(3).unwrap()));
        let v_eight = vlasei_raw(Some(Indentation::try_from(8).unwrap()));
        assert_eq!(v_three, v_none);
        assert_eq!(v_eight, v_none);
        assert_ne!(v_zero.stdout, v_none.stdout);
        assert_eq!(v_zero.stdout_text().expect("UTF-8").lines().count(), 1);

        // Width 9 fails deserialization for both tools.
        assert!(
            serde_json::from_value::<ToolGentufaRequest>(
                serde_json::json!({ "text": "mi klama", "indent": 9 })
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<ToolVlaseiRequest>(
                serde_json::json!({ "text": "mi klama", "indent": 9 })
            )
            .is_err()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_tool_word_types_schema_matches_accepted_classes() {
        let schema = tool_request_schema::<ToolVlackuRequest>();
        let word_types_schema = &schema["properties"]["word-types"];
        assert_eq!(word_types_schema["type"], "array");
        assert_eq!(word_types_schema["items"]["type"], "string");
        assert_eq!(word_types_schema["default"], serde_json::json!([]));
        let description = word_types_schema["description"]
            .as_str()
            .expect("word-types description");
        let classes = ["gismu", "lujvo", "cmavo", "cmevla", "fu'ivla", "brivla"];
        for class in classes {
            assert!(
                description.contains(class),
                "missing {class}: {description}"
            );
        }
        assert!(
            !description.contains("experimental"),
            "schema must not advertise rejected experimental class: {description}"
        );

        let cmavo = run_tool_vlacku(
            serde_json::from_value(serde_json::json!({
                "query": "mi",
                "word-types": ["cmavo"]
            }))
            .expect("cmavo request"),
        )
        .expect("cmavo lookup succeeds");
        assert_eq!(cmavo.status, ToolStatus::Success);

        for other in ["gismu", "lujvo", "cmevla", "fu'ivla", "brivla"] {
            let output = run_tool_vlacku(
                serde_json::from_value(serde_json::json!({
                    "query": "mi",
                    "word-types": [other]
                }))
                .expect("word-type request"),
            )
            .unwrap_or_else(|err| panic!("{other} lookup failed: {err}"));
            assert_eq!(output.status, ToolStatus::ValidMissing, "{other}");
            assert_eq!(
                output.stdout_text().expect("UTF-8"),
                "No matches found.\n",
                "{other}"
            );
        }

        let normalized = run_tool_vlacku(
            serde_json::from_value(serde_json::json!({
                "query": "mi",
                "word-types": [" CMAVO,cmavo "]
            }))
            .expect("comma/whitespace word-type request"),
        )
        .expect("normalized lookup succeeds");
        assert_eq!(normalized, cmavo);

        for rejected in ["experimental", "experimental-cmavo"] {
            let req: ToolVlackuRequest = serde_json::from_value(serde_json::json!({
                "query": "mi",
                "word-types": [rejected]
            }))
            .expect("rejected word-type deserializes");
            assert!(
                run_tool_vlacku(req).is_err(),
                "{rejected} must remain an error"
            );
        }
    }
}

/// These limits bound generated output and compound searches.
/// The server bounds source fields before it admits work.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolExecutionLimits {
    pub render: jbotci_output::budget::RenderLimits,
    pub entries: std::num::NonZeroUsize,
    pub jvozba: jbotci_jvozba::JvozbaBuildLimits,
    pub diagram: jbotci_gentufa::GentufaRenderLimits,
}

#[requires(true)]
#[ensures(true)]
fn check_tool_count(count: usize, maximum: std::num::NonZeroUsize) -> Result<()> {
    if count == 0 || count > maximum.get() {
        bail!(
            "The requested result count must be from 1 through {}.",
            maximum.get()
        );
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
pub fn run_tool_gentufa_with_notation_and_limits(
    request: ToolGentufaRequest,
    limits: &ToolExecutionLimits,
    cancellation: &jbotci_interrupt::CancellationToken,
    place_notation: PlaceNotation,
) -> Result<ToolRenderedOutput> {
    let content_type = request.format.content_type();
    run_tool_command_with_limits(
        Command::from(request),
        Some(content_type),
        None,
        limits,
        cancellation,
        place_notation,
    )
}

#[requires(true)]
#[ensures(true)]
pub fn run_tool_gentufa_with_limits(
    request: ToolGentufaRequest,
    limits: &ToolExecutionLimits,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<ToolRenderedOutput> {
    run_tool_gentufa_with_notation_and_limits(request, limits, cancellation, PlaceNotation::Display)
}

#[requires(true)]
#[ensures(true)]
pub fn run_tool_vlasei_with_limits(
    request: ToolVlaseiRequest,
    limits: &ToolExecutionLimits,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<ToolRenderedOutput> {
    let content_type = request.format.content_type();
    run_tool_command_with_limits(
        Command::from(request),
        Some(content_type),
        None,
        limits,
        cancellation,
        PlaceNotation::Display,
    )
}

#[requires(true)]
#[ensures(true)]
pub fn run_tool_cukta_with_limits(
    request: ToolCuktaRequest,
    context: Option<&mut ToolExecutionContext<'_>>,
    limits: &ToolExecutionLimits,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<ToolRenderedOutput> {
    if matches!(request.mode, ToolCuktaMode::Word | ToolCuktaMode::Meaning) {
        check_tool_count(
            request
                .count
                .unwrap_or(jbotci_cll::DEFAULT_CUKTA_CLI_RESULT_COUNT),
            limits.entries,
        )?;
    }
    let content_type = request.format.content_type();
    run_tool_command_with_limits(
        Command::from(request),
        Some(content_type),
        context,
        limits,
        cancellation,
        PlaceNotation::Display,
    )
}

#[requires(true)]
#[ensures(true)]
pub fn run_tool_vlacku_with_notation_and_limits(
    request: ToolVlackuRequest,
    context: Option<&mut ToolExecutionContext<'_>>,
    limits: &ToolExecutionLimits,
    cancellation: &jbotci_interrupt::CancellationToken,
    place_notation: PlaceNotation,
) -> Result<ToolRenderedOutput> {
    check_tool_count(
        request
            .count
            .unwrap_or(jbotci_search::vlacku::DEFAULT_VLACKU_RESULT_COUNT),
        limits.entries,
    )?;
    run_tool_command_with_limits(
        Command::try_from(request)?,
        Some(TEXT_PLAIN_CONTENT_TYPE),
        context,
        limits,
        cancellation,
        place_notation,
    )
}

#[requires(true)]
#[ensures(true)]
pub fn run_tool_vlacku_with_limits(
    request: ToolVlackuRequest,
    context: Option<&mut ToolExecutionContext<'_>>,
    limits: &ToolExecutionLimits,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<ToolRenderedOutput> {
    run_tool_vlacku_with_notation_and_limits(
        request,
        context,
        limits,
        cancellation,
        PlaceNotation::Display,
    )
}

#[requires(true)]
#[ensures(true)]
pub fn run_tool_gimfihi_with_limits(
    request: ToolGimfihiRequest,
    word_kind: GimfihiSourceWordKind,
    limits: &ToolExecutionLimits,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<ToolRenderedOutput> {
    check_tool_count(
        request
            .count
            .unwrap_or(jbotci_gimfihi::GIMFIHI_DEFAULT_COUNT),
        limits.entries,
    )?;
    let content_type = request.format.content_type();
    let command = Command::try_from(ToolGimfihiCommandInput { request, word_kind })?;
    run_tool_command_with_limits(
        command,
        Some(content_type),
        None,
        limits,
        cancellation,
        PlaceNotation::Display,
    )
}

#[requires(true)]
#[ensures(true)]
fn run_tool_command_with_limits(
    command: Command,
    content_type: Option<&'static str>,
    context: Option<&mut ToolExecutionContext<'_>>,
    limits: &ToolExecutionLimits,
    cancellation: &jbotci_interrupt::CancellationToken,
    place_notation: PlaceNotation,
) -> Result<ToolRenderedOutput> {
    use jbotci_output::budget::{ByteLimit, OutputBudget};
    let text = OutputBudget::new(limits.render.text);
    let diagram =
        matches!(&command, Command::Gentufa(input) if input.format == GentufaFormat::Blocks);
    let mut stdout = if diagram {
        OutputBudget::new(
            ByteLimit::new(limits.diagram.max_bytes).expect("validated diagram limit"),
        )
        .writer()
    } else {
        text.writer()
    };
    let mut stderr = text.writer();
    let status = run_cli_command_with_tool_context(
        command,
        &mut stdout,
        &mut stderr,
        CliColorPolicy::never(),
        DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
        None,
        CliProgressPolicy::disabled(),
        None,
        context,
        Some(limits),
        false,
        true,
        place_notation,
        cancellation,
    )?;
    let stderr = stderr
        .into_string()
        .context("tool diagnostics were not valid UTF-8")?;
    Ok(ToolRenderedOutput::new(
        status,
        stdout.into_bytes(),
        stderr,
        content_type,
    ))
}

#[requires(true)]
#[ensures(true)]
pub fn run_tool_jvozba_with_limits(
    request: ToolJvozbaRequest,
    limits: &ToolExecutionLimits,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<ToolRenderedOutput> {
    if request.parts.len() > limits.jvozba.max_pieces {
        bail!("The requested compound has too many parts for the execution limit.");
    }
    run_tool_command_with_limits(
        Command::from(request),
        Some(TEXT_PLAIN_CONTENT_TYPE),
        None,
        limits,
        cancellation,
        PlaceNotation::Display,
    )
}

#[cfg(test)]
mod cancellation_tests {
    use std::num::NonZeroUsize;
    use std::panic::AssertUnwindSafe;
    use std::sync::atomic::Ordering;

    #[allow(unused_imports)]
    use bityzba::{ensures, new, requires};
    use jbotci_jvozba::JvozbaBuildLimits;
    use jbotci_output::budget::{ByteLimit, RenderLimits};

    use super::{
        ToolExecutionLimits, ToolGentufaFormat, ToolGentufaRequest, run_tool_gentufa_with_limits,
    };

    /// Copies of unspaced `lo` in the parser tool test.
    const SLOW_LO_COPIES: usize = 320;

    /// Copies of `zbasu` before the closing `y`.
    ///
    /// 700 copies plus `y` are 3,501 letters, and each letter is one word end.
    /// The cmevla scan visits only the end of the run (claims A0 and A1 of
    /// #1253), so the run visits few boundaries.
    const SLOW_ZBASU_COPIES: usize = 700;

    /// Clear continuation checks the trip allows inside the guarded loop.
    const LOOP_MARGIN: usize = 1_000;

    /// Extra visits a correct change to the probe window may add.
    ///
    /// The normal trip still records `LOOP_MARGIN` visits.
    /// The in-flight budget is `LOOP_MARGIN` plus this slack.
    /// A lost token does not trip.
    /// The parser walk of 320 unspaced `lo` copies continues past this budget.
    const LOOP_VISIT_SLACK: usize = 1_000;

    /// In-flight visit budget for the tool trip.
    const LOOP_BUDGET: usize = LOOP_MARGIN + LOOP_VISIT_SLACK;

    /// Loads in a one-continuation probe besides the loads before the loop.
    ///
    /// The constructor load is one. The probe panics on the second continuation.
    /// That continuation and the one before it are the other two.
    const PROBE_LOOP_LOADS: usize = 3;

    /// Native stack for the recovered `lo` walk.
    const PARSE_STACK_BYTES: usize = 64 * 1024 * 1024;

    #[requires(true)]
    #[ensures(true)]
    fn tool_limits() -> ToolExecutionLimits {
        let bytes = ByteLimit::new(8_000_000).expect("positive limit");
        ToolExecutionLimits {
            render: RenderLimits::new(bytes, bytes),
            entries: NonZeroUsize::new(8).expect("positive count"),
            jvozba: JvozbaBuildLimits::unlimited(),
            diagram: new!(struct jbotci_gentufa::GentufaRenderLimits {
                max_blocks: 64,
                max_columns: 64,
                max_pixels: 4_000_000,
                max_bytes: 4_000_000,
            }),
        }
    }

    #[requires(true)]
    #[ensures(ret.text.len() == old(text.len()))]
    fn gentufa_request(text: String) -> ToolGentufaRequest {
        ToolGentufaRequest {
            text,
            format: ToolGentufaFormat::Brackets,
            dialect: None,
            show_defs: false,
            show_spans: false,
            show_refs: Some(false),
            show_elided: false,
            show_glosses: false,
            show_compounds: false,
            decompose_lujvo: false,
            indent: None,
            orthography: Default::default(),
        }
    }

    /// Count the clear loads before a guarded loop, then trip inside that loop.
    ///
    /// The probe uses a budget of one. The second continuation panics.
    /// `seen` then holds `PROBE_LOOP_LOADS` plus the loads before the loop.
    /// `trip_after_checks` spends one initial load in its constructor.
    /// The trip allows the loads before the loop, then `LOOP_MARGIN` continuations.
    /// The next load reports cancellation.
    /// A missing token keeps returning a continuation. The budget then panics.
    /// A trip that lands before the loop records no visits.
    #[requires(true)]
    #[ensures(true)]
    fn loads_before_guarded_loop(
        probe_panic: &str,
        probe: impl FnOnce(&jbotci_interrupt::CancellationToken),
    ) -> usize {
        let (token, seen) = jbotci_interrupt::CancellationToken::counting();
        let caught = std::panic::catch_unwind(AssertUnwindSafe(|| probe(&token)));
        let payload = caught.expect_err("the one-continuation probe panics");
        let message = jbotci_interrupt::panic_message(payload.as_ref(), "the probe panicked");
        assert!(message.contains(probe_panic), "{message}");
        let seen = seen.load(Ordering::Relaxed);
        if seen < PROBE_LOOP_LOADS {
            std::panic::resume_unwind(payload);
        }
        seen - PROBE_LOOP_LOADS
    }

    #[requires(loads_before_loop <= usize::MAX - 1 - LOOP_MARGIN)]
    #[ensures(ret == loads_before_loop + 1 + LOOP_MARGIN)]
    fn trip_after_prefix(loads_before_loop: usize) -> usize {
        loads_before_loop + 1 + LOOP_MARGIN
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn caller_token_reaches_the_parser_inside_gentufa() {
        let request = gentufa_request("lo".repeat(SLOW_LO_COPIES));
        let limits = tool_limits();
        let worker = std::thread::Builder::new()
            .name("gentufa-parse-trip".to_owned())
            .stack_size(PARSE_STACK_BYTES)
            .spawn(move || {
                let loads_before_parse = loads_before_guarded_loop("parse stop budget exceeded", |token| {
                    let _ = jbotci_syntax::with_parse_stop_budget(1, || {
                        run_tool_gentufa_with_limits(request.clone(), &limits, token)
                    });
                });
                let token =
                    jbotci_interrupt::CancellationToken::trip_after_checks(trip_after_prefix(
                        loads_before_parse,
                    ));
                let (result, visits) = jbotci_syntax::with_parse_stop_budget(LOOP_BUDGET, || {
                    run_tool_gentufa_with_limits(request, &limits, &token)
                });
                let error = result.expect_err("the trip stops the parse");
                assert!(
                    error
                        .downcast_ref::<jbotci_interrupt::Interrupted>()
                        .is_some(),
                    "{error:?}"
                );
                assert!(
                    visits > 0,
                    "the trip must land inside the parse, visits {visits}, loads before the parse {loads_before_parse}"
                );
                eprintln!(
                    "PARSE_TRIP loads_before={loads_before_parse} visits={visits} margin={LOOP_MARGIN} slack={LOOP_VISIT_SLACK} budget={LOOP_BUDGET}"
                );
            })
            .expect("the parse trip worker starts");
        match worker.join() {
            Ok(()) => {}
            Err(payload) => panic!(
                "{}",
                jbotci_interrupt::panic_message(
                    payload.as_ref(),
                    "the gentufa parse worker panicked"
                )
            ),
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn caller_token_reaches_the_morphology_scan_inside_gentufa() {
        let request = gentufa_request(format!("{}y", "zbasu".repeat(SLOW_ZBASU_COPIES)));
        let limits = tool_limits();
        // The probe of the shared helper has a budget of no visits, so it
        // stops at the first visit of the strict pass. A probe with a budget
        // of one visit would run the whole strict pass and stop only when
        // recovery visits the start again.
        let token = jbotci_morphology::trip_after_the_first_cmevla_boundary_visit(|token| {
            let _ = run_tool_gentufa_with_limits(request.clone(), &limits, token);
        });
        // A lost token lets the run finish or visit a second boundary, and
        // this budget rejects the second visit.
        let (result, visits) = jbotci_morphology::with_cmevla_boundary_budget(1, || {
            run_tool_gentufa_with_limits(request, &limits, &token)
        });
        let error = result.expect_err("the trip after the first boundary visit stops the run");
        assert!(
            error
                .downcast_ref::<jbotci_interrupt::Interrupted>()
                .is_some(),
            "{error:?}"
        );
        assert_eq!(
            visits, 1,
            "the trip must land after the first boundary visit"
        );
    }
}
