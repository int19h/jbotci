pub mod content;
mod private_use;
use crate::{
    ToolCuktaRequest, ToolGentufaRequest, ToolGimfihiRequest, ToolJvozbaRequest, ToolVlackuRequest,
    ToolVlaseiRequest, tool_request_schema,
};
use bityzba::{invariant, new, requires};
use serde::Deserialize;
use serde_json::{Value, json};

const MCP_PROTOCOL_VERSION: &str = "2025-06-18";
const SERVER_NAME: &str = "jbotci";
const SERVER_TITLE: &str = "jbotci";

/// The Lojban formal grammar, embedded so the server is self-contained and the
/// resource works on any transport without a reachable base URL.
const LOJBAN_GRAMMAR_EBNF: &str = include_str!("../resources/lojban-grammar.ebnf");
const LOJBAN_GRAMMAR_URI: &str = "jbotci:///grammar/lojban.ebnf";
const LOJBAN_GRAMMAR_NAME: &str = "lojban-grammar";
const LOJBAN_GRAMMAR_TITLE: &str = "Lojban EBNF grammar";
const LOJBAN_GRAMMAR_MIME: &str = "text/plain; charset=utf-8";
const LOJBAN_GRAMMAR_DESCRIPTION: &str =
    "Lojban EBNF grammar with a guide to its notation. Use gentufa to check actual input.";

#[invariant(!uri.is_empty() && !name.is_empty() && !mime.is_empty() && !text.is_empty())]
struct Resource {
    uri: &'static str,
    name: &'static str,
    mime: &'static str,
    text: &'static str,
}

static RESOURCES: jbotci_process_table::ProcessTable<[Resource; 6]> =
    jbotci_process_table::ProcessTable::new(|| {
        [
            new!(Resource {
                uri: LOJBAN_GRAMMAR_URI,
                name: LOJBAN_GRAMMAR_NAME,
                mime: LOJBAN_GRAMMAR_MIME,
                text: LOJBAN_GRAMMAR_EBNF,
            }),
            new!(Resource {
                uri: "skill://lojban/SKILL.md",
                name: "SKILL.md",
                mime: "text/markdown",
                text: include_str!("../resources/skills/lojban/SKILL.md"),
            }),
            new!(Resource {
                uri: "skill://lojban/references/checks.md",
                name: "checks.md",
                mime: "text/markdown",
                text: include_str!("../resources/skills/lojban/references/checks.md"),
            }),
            new!(Resource {
                uri: "skill://gismu-making/SKILL.md",
                name: "SKILL.md",
                mime: "text/markdown",
                text: include_str!("../resources/skills/gismu-making/SKILL.md"),
            }),
            new!(Resource {
                uri: "skill://gismu-making/references/presets.md",
                name: "presets.md",
                mime: "text/markdown",
                text: include_str!("../resources/skills/gismu-making/references/presets.md"),
            }),
            new!(Resource {
                uri: "skill://gismu-making/references/ipa-transcription.md",
                name: "ipa-transcription.md",
                mime: "text/markdown",
                text: include_str!(
                    "../resources/skills/gismu-making/references/ipa-transcription.md"
                ),
            }),
        ]
    });

#[requires(true)]
#[ensures(true)]
fn initialize_result() -> Value {
    json!({
        "protocolVersion": MCP_PROTOCOL_VERSION,
        "capabilities": {
            "tools": {
                "listChanged": false
            },
            "resources": {
                "subscribe": false,
                "listChanged": false
            }
        },
        "serverInfo": {
            "name": SERVER_NAME,
            "title": SERVER_TITLE,
            "version": env!("CARGO_PKG_VERSION")
        },
        "instructions": "For places or anaphora in reading or writing, always use gentufa with format tree and show-refs true. Parse the original in context and every final text. With no sentence, parse an example using ko'a through ko'u as needed. Check diagnostics. Use vlacku for definitions and cukta for rules. Check nested vo'a against section 7.8. Text and JSON escape private-use characters. If guidance is not loaded, use the local lojban skill once or, if absent, read skill://lojban/SKILL.md once."
    })
}

type Decoder = fn(Value) -> Result<ToolCall, serde_json::Error>;

#[invariant(!name.is_empty())]
struct ToolDescriptor {
    name: &'static str,
    definition: fn(&str) -> Value,
    decode: Decoder,
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn tool_table() -> Vec<ToolDescriptor> {
    vec![
        new!(ToolDescriptor {
            name: "cukta",
            definition: |name| {
                let edition = jbotci_cll::cll_edition();
                tool_definition(
                    name,
                    "Lojban reference book (CLL)",
                    &format!(
                        "Read or search the Lojban reference grammar (CLL). Use it for grammar rules, \
                 explanations of how constructs work, and worked examples — not for plain word \
                 definitions (use `vlacku` for those). Answers come from *{}*, edition `{}` — {}; \
                 it teaches the amendments made since the first edition and labels each of them \
                 with its status. Defaults to semantic search; output is readable Markdown. \
                 Zbalermorna letters in the book are Private Use Area characters; they appear as \
                 escapes such as `\\u{{ED8A}}`.",
                        edition.title, edition.version, edition.publisher,
                    ),
                    tool_request_schema::<ToolCuktaRequest>(),
                )
            },
            decode: |args| serde_json::from_value(args).map(ToolCall::Cukta),
        }),
        new!(ToolDescriptor {
            name: "vlacku",
            definition: |name| {
                tool_definition(
                    name,
                    "Lojban dictionary lookup",
                    "For places or anaphora in reading or writing, always use gentufa with format tree and show-refs true. Look up dictionary entries and numbered definitions. Match each argument to its x-number. Word mode looks up spelling, meaning mode searches by sense, lujvo mode analyzes a compound. Use cukta for grammar. If guidance is not loaded, use the local lojban skill once or, if absent, read skill://lojban/SKILL.md once.",
                    tool_request_schema::<ToolVlackuRequest>(),
                )
            },
            decode: |args| serde_json::from_value(args).map(ToolCall::Vlacku),
        }),
        new!(ToolDescriptor {
            name: "jvozba",
            definition: |name| {
                tool_definition(
                    name,
                    "Build a compound word",
                    "Assemble a lujvo (compound word) or cmevla (name) from source words and/or fixed rafsi. \
             This is the *construction* tool; to take an existing lujvo apart, use `vlacku` with \
             `mode: lujvo`.",
                    tool_request_schema::<ToolJvozbaRequest>(),
                )
            },
            decode: |args| serde_json::from_value(args).map(ToolCall::Jvozba),
        }),
        new!(ToolDescriptor {
            name: "vlasei",
            definition: |name| {
                tool_definition(
                    name,
                    "Lojban morphology",
                    "Split Lojban text into words and classify each one (gismu, cmavo, lujvo, cmevla, \
             fu'ivla, …). This is word-level analysis — for the grammar of a whole sentence use \
             `gentufa`. Recoverable errors return marked partial output plus diagnostics. Defaults \
             to a readable tree. Set `orthography` to write the words in Cyrillic or Zbalermorna.",
                    tool_request_schema::<ToolVlaseiRequest>(),
                )
            },
            decode: |args| serde_json::from_value(args).map(ToolCall::Vlasei),
        }),
        new!(ToolDescriptor {
            name: "gentufa",
            definition: |name| {
                tool_definition(
                    name,
                    "Parse Lojban grammar",
                    "For places or anaphora in reading or writing, always use gentufa with format tree and show-refs true. Parse the exact Lojban text. Tree and references are the defaults. Other formats ignore show-refs. Match b:x2 to place x2 of predicate b. A partial tree can contain errors. PNG returns only diagnostics on recovery. Use show-defs false to skip dictionary cards. If guidance is not loaded, use the local lojban skill once or, if absent, read skill://lojban/SKILL.md once.",
                    mcp_gentufa_schema(),
                )
            },
            decode: |args| serde_json::from_value(args).map(ToolCall::Gentufa),
        }),
        new!(ToolDescriptor {
            name: "gimfihi",
            definition: |name| {
                tool_definition(
                    name,
                    "Invent candidate gismu",
                    "Propose Lojban roots from weighted IPA sources. The scorer defaults to classic. Choose phonetic for the alternative. Use show-collisions to inspect rejected roots. For instructions use the installed gismu-making skill or, if absent, read skill://gismu-making/SKILL.md once. Use vlacku for existing words.",
                    tool_request_schema::<ToolGimfihiRequest>(),
                )
            },
            decode: |args| serde_json::from_value(args).map(ToolCall::Gimfihi),
        }),
    ]
}

#[requires(true)]
#[ensures(ret.is_object())]
fn mcp_gentufa_schema() -> Value {
    let mut schema = tool_request_schema::<ToolGentufaRequest>();
    schema["properties"]["show-refs"]["description"] = json!(
        "Show place and anaphora links in tree, for example k:x1. On by default in tree. Ignored in all other formats."
    );
    schema
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn mcp_resources() -> Vec<Value> {
    RESOURCES
        .iter()
        .map(|resource| {
            let mut item =
                json!({"uri": resource.uri, "name": resource.name, "mimeType": resource.mime});
            if resource.uri == LOJBAN_GRAMMAR_URI {
                item["title"] = json!(LOJBAN_GRAMMAR_TITLE);
                item["description"] = json!(LOJBAN_GRAMMAR_DESCRIPTION);
            }
            item
        })
        .collect()
}

#[requires(true)]
#[ensures(ret.is_object())]
fn resource_contents(resource: &Resource) -> Value {
    let mut content = json!({"uri": resource.uri, "name": resource.name, "mimeType": resource.mime, "text": resource.text});
    if resource.uri == LOJBAN_GRAMMAR_URI {
        content["title"] = json!(LOJBAN_GRAMMAR_TITLE);
    }
    json!({"contents": [content]})
}

#[requires(!name.trim().is_empty())]
#[requires(!title.trim().is_empty())]
#[requires(!description.trim().is_empty())]
#[ensures(true)]
fn tool_definition(name: &str, title: &str, description: &str, input_schema: Value) -> Value {
    json!({
            "name": name,
            "title": title,
            "description": description,
            "inputSchema": input_schema,
            "annotations": {
                "title": title,
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
    })
}

#[requires(true)]
#[ensures(true)]
pub fn read_resource(uri: &str) -> Option<Value> {
    RESOURCES
        .iter()
        .find(|resource| resource.uri == uri)
        .map(resource_contents)
}

#[invariant(true)]
#[derive(Debug, Deserialize)]
pub struct JsonRpcMessage {
    jsonrpc: Option<String>,
    #[serde(default)]
    id: Option<Value>,
    method: Option<String>,
    #[serde(default)]
    params: Option<Value>,
}

// Deliberately NOT `deny_unknown_fields`: the MCP spec reserves a sibling
// `_meta` object inside `tools/call` params (e.g. `progressToken`, sent by the
// Claude Agent SDK and other clients) that a conformant server must tolerate,
// and the protocol may add further params fields over time. Rejecting them would
// break interop on every tool call. The tool *arguments* are still validated
// strictly by each tool's request type.
#[invariant(!name.trim().is_empty(), "MCP tool call name must be present")]
#[invariant(arguments.is_object(), "MCP tool call arguments must be an object")]
#[derive(Debug, Deserialize)]
pub struct ToolCallParams {
    pub name: String,
    #[serde(default = "empty_json_object")]
    pub arguments: Value,
}

#[requires(true)]
#[ensures(ret.is_object())]
fn empty_json_object() -> Value {
    json!({})
}

#[requires(true)]
#[ensures(true)]
pub fn json_rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

#[invariant(::Cukta(_) => true)]
#[invariant(::Vlacku(_) => true)]
#[invariant(::Jvozba(_) => true)]
#[invariant(::Vlasei(_) => true)]
#[invariant(::Gentufa(_) => true)]
#[invariant(::Gimfihi(_) => true)]
#[derive(Debug)]
pub enum ToolCall {
    Cukta(ToolCuktaRequest),
    Vlacku(ToolVlackuRequest),
    Jvozba(ToolJvozbaRequest),
    Vlasei(ToolVlaseiRequest),
    Gentufa(ToolGentufaRequest),
    Gimfihi(ToolGimfihiRequest),
}
#[requires(true)]
#[ensures(true)]
fn mcp_tools() -> Vec<Value> {
    tool_table()
        .into_iter()
        .map(|entry| (entry.definition)(entry.name))
        .collect()
}
#[requires(true)]
#[ensures(true)]
pub fn decode_tool(name: &str, arguments: Value) -> Option<Result<ToolCall, serde_json::Error>> {
    tool_table()
        .into_iter()
        .find(|entry| entry.name == name)
        .map(|entry| (entry.decode)(arguments))
}

/// Formats a decoder failure without allocating an unbounded intermediate string.
#[requires(true)]
#[ensures(true)]
pub fn with_tool_decode_error<R>(
    name: &str,
    error: Option<&serde_json::Error>,
    f: impl FnOnce(std::fmt::Arguments<'_>) -> R,
) -> R {
    match error {
        Some(error) => f(format_args!("Invalid tool arguments: {error}")),
        None => f(format_args!("Unknown tool: {name}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tool_catalog_and_decoders_have_one_entry_per_tool() {
        let examples = [
            ("cukta", json!({"query": "relative clause"})),
            ("vlacku", json!({"query": "klama"})),
            (
                "jvozba",
                json!({"mode": "lujvo", "parts": [{"kind": "word", "value": "jbobau"}, {"kind": "word", "value": "klama"}]}),
            ),
            ("vlasei", json!({"text": "coi"})),
            ("gentufa", json!({"text": "mi klama"})),
            (
                "gimfihi",
                json!({"preset": "1995", "sources": [{"language": "eng", "word": "ekspekt"}]}),
            ),
        ];
        let names: Vec<_> = mcp_tools()
            .into_iter()
            .map(|item| item["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            names,
            examples.iter().map(|(name, _)| *name).collect::<Vec<_>>()
        );
        for (name, args) in examples {
            let call = decode_tool(name, args)
                .expect("listed tool")
                .expect("valid arguments");
            assert!(matches!(
                (name, call),
                ("cukta", ToolCall::Cukta(_))
                    | ("vlacku", ToolCall::Vlacku(_))
                    | ("jvozba", ToolCall::Jvozba(_))
                    | ("vlasei", ToolCall::Vlasei(_))
                    | ("gentufa", ToolCall::Gentufa(_))
                    | ("gimfihi", ToolCall::Gimfihi(_))
            ));
        }
        assert!(decode_tool("unknown", json!({})).is_none());
        assert!(decode_tool("gentufa", json!({})).unwrap().is_err());
    }
}

#[invariant(::Immediate(_) => true)]
#[invariant(::Resource(_) => true)]
#[invariant(::Tool(_) => true)]
#[invariant(::UnknownMethod(_) => true)]
#[invariant(::InvalidVersion => true)]
#[invariant(::MissingMethod => true)]
#[invariant(::Notification => true)]
#[derive(Debug)]
pub enum Dispatch {
    Immediate(Value),
    Resource(Option<Value>),
    Tool(Option<Value>),
    UnknownMethod(String),
    InvalidVersion,
    MissingMethod,
    Notification,
}

#[requires(true)]
#[ensures(true)]
pub fn dispatch(mut message: JsonRpcMessage) -> (Option<Value>, Dispatch) {
    let id = message.id.take();
    if message.jsonrpc.as_deref() != Some("2.0") {
        return (id, Dispatch::InvalidVersion);
    }
    let Some(method) = message.method else {
        return (id, Dispatch::MissingMethod);
    };
    if id.is_none() {
        return (id, Dispatch::Notification);
    }
    let action = match method.as_str() {
        "initialize" => Dispatch::Immediate(initialize_result()),
        "ping" => Dispatch::Immediate(json!({})),
        "tools/list" => Dispatch::Immediate(json!({"tools": mcp_tools()})),
        "resources/list" => Dispatch::Immediate(json!({"resources": mcp_resources()})),
        "resources/templates/list" => Dispatch::Immediate(json!({"resourceTemplates": []})),
        "resources/read" => Dispatch::Resource(message.params),
        "tools/call" => Dispatch::Tool(message.params),
        _ => Dispatch::UnknownMethod(method),
    };
    (id, action)
}

#[requires(true)]
#[ensures(true)]
pub fn json_rpc_success(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

#[requires(true)]
#[ensures(true)]
pub fn run_gentufa(
    request: ToolGentufaRequest,
    limits: &crate::ToolExecutionLimits,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> anyhow::Result<crate::ToolRenderedOutput> {
    crate::run_tool_gentufa_with_notation_and_limits(
        request,
        limits,
        cancellation,
        jbotci_output::PlaceNotation::Model,
    )
}

#[requires(true)]
#[ensures(true)]
pub fn run_gimfihi(
    request: ToolGimfihiRequest,
    limits: &crate::ToolExecutionLimits,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> anyhow::Result<crate::ToolRenderedOutput> {
    crate::run_tool_gimfihi_with_limits(
        request,
        crate::GimfihiSourceWordKind::Ipa,
        limits,
        cancellation,
    )
}

#[requires(true)]
#[ensures(true)]
fn local_embedding_message(error: &jbotci_embeddings::EmbeddingError) -> &'static str {
    use jbotci_embeddings::EmbeddingError;
    match error {
        EmbeddingError::Backend { .. } => {
            "Local meaning search failed because the embedding backend failed."
        }
        EmbeddingError::Environment { .. }
        | EmbeddingError::Io { .. }
        | EmbeddingError::Json { .. }
        | EmbeddingError::Http { .. }
        | EmbeddingError::InvalidModel { .. }
        | EmbeddingError::SearchIndex { .. }
        | EmbeddingError::InvalidIndex { .. }
        | EmbeddingError::MissingIndexFile { .. }
        | EmbeddingError::UnsupportedModel { .. }
        | EmbeddingError::SkipValidationRequiresPrecomputed
        | EmbeddingError::SymlinkCopySource { .. }
        | EmbeddingError::MissingCompatiblePack { .. }
        | EmbeddingError::DimensionMismatch { .. } => stdio::MISSING_DATA,
    }
}

pub(super) mod stdio;
