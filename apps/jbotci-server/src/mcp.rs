use crate::execution::{AdmittedWorkContext, ServerExecution};
use crate::policy::ServerRequest;
use std::future::Future;
use std::sync::Arc;

use crate::error::ServerErrorCode;
use axum::body::{Body, Bytes};
use axum::extract::Extension;
use axum::http::header::{ACCEPT, CACHE_CONTROL, CONTENT_TYPE, VARY};
use axum::http::{HeaderMap, HeaderValue, Response, StatusCode};
use base64::display::Base64Display;
use bityzba::{data, invariant, new, requires};
use jbotci_cli::{
    GimfihiSourceWordKind, ToolCuktaRequest, ToolGentufaRequest, ToolGimfihiRequest,
    ToolJvozbaRequest, ToolRenderedOutput, ToolStatus, ToolVlackuRequest, ToolVlaseiRequest,
    tool_request_schema,
};
use serde::Deserialize;
use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Serialize, Serializer};
use serde_json::{Value, json};

use crate::{AppState, ToolServices};

mod private_use;
use private_use::{McpContentKind, escape_private_use_for_mcp};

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

#[invariant(true)]
#[derive(Debug, Deserialize)]
struct JsonRpcMessage {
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
struct ToolCallParams {
    name: String,
    #[serde(default = "empty_json_object")]
    arguments: Value,
}

#[requires(true)]
#[ensures(true)]
pub(crate) async fn mcp_get(headers: HeaderMap) -> Response<Body> {
    let html = headers
        .get_all(ACCEPT)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|item| {
            item.split(';')
                .next()
                .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("text/html"))
        });
    let mut response = if html {
        let page = include_str!("../resources/mcp.html")
            .replace(
                "{{LIGHT_LOGO}}",
                include_str!("../../../crates/jbotci-ui/assets/icons/jbotci.svg"),
            )
            .replace(
                "{{DARK_LOGO}}",
                include_str!("../../../crates/jbotci-ui/assets/icons/jbotci-dark.svg"),
            );
        let mut response = Response::new(Body::from(page));
        response.headers_mut().insert(
            CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        );
        response
            .headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response
    } else {
        plain_response(
            StatusCode::METHOD_NOT_ALLOWED,
            "MCP Streamable HTTP SSE is not supported by this stateless endpoint.",
        )
    };
    response
        .headers_mut()
        .insert(VARY, HeaderValue::from_static("Accept"));
    response
}

#[requires(true)]
#[ensures(true)]
pub(crate) async fn mcp_post(
    Extension(state): Extension<Arc<AppState>>,
    Extension(deadline): Extension<crate::delivery::OperationDeadline>,
    body: Bytes,
) -> Response<Body> {
    let json_response = |status, value: Value| {
        crate::execution::json_response(status, &value, &state.tool_services.execution.policy, None)
    };
    let mut message = match serde_json::from_slice::<JsonRpcMessage>(&body) {
        Ok(message) => message,
        Err(error) => {
            return formatted_protocol_error(
                StatusCode::BAD_REQUEST,
                Value::Null,
                -32700,
                format_args!("Invalid JSON payload: {error}"),
                &state.tool_services.execution.policy,
            );
        }
    };
    let id = message.id.take();
    if message.jsonrpc.as_deref() != Some("2.0") {
        return json_response(
            StatusCode::OK,
            json_rpc_error(id.unwrap_or(Value::Null), -32600, "`jsonrpc` must be `2.0`"),
        );
    }
    let Some(method) = message.method.as_deref() else {
        return json_response(
            StatusCode::OK,
            json_rpc_error(id.unwrap_or(Value::Null), -32600, "Missing JSON-RPC method"),
        );
    };
    if id.is_none() {
        return notification_response(method);
    }
    let id = id.unwrap_or(Value::Null);
    let result = match method {
        "initialize" => initialize_result(),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": mcp_tools() }),
        "resources/list" => json!({ "resources": mcp_resources() }),
        "resources/templates/list" => json!({ "resourceTemplates": [] }),
        "resources/read" => {
            let uri = message
                .params
                .as_ref()
                .and_then(|params| params.get("uri"))
                .and_then(Value::as_str);
            match (
                uri,
                uri.and_then(|uri| RESOURCES.iter().find(|resource| resource.uri == uri)),
            ) {
                (_, Some(resource)) => resource_contents(resource),
                (Some(other), None) => {
                    return formatted_protocol_error(
                        StatusCode::OK,
                        id,
                        -32602,
                        format_args!("Unknown resource URI: {other}"),
                        &state.tool_services.execution.policy,
                    );
                }
                (None, None) => {
                    return json_response(
                        StatusCode::OK,
                        json_rpc_error(id, -32602, "`resources/read` requires a `uri`"),
                    );
                }
            }
        }
        "tools/call" => {
            let params = match message.params {
                Some(params) => params,
                None => {
                    return json_response(
                        StatusCode::OK,
                        json_rpc_error(id, -32602, "`tools/call` requires params"),
                    );
                }
            };
            match serde_json::from_value::<ToolCallParams>(params) {
                Ok(params) => {
                    if !tool_error_envelope_fits(&id, &state.tool_services.execution.policy) {
                        return crate::execution::work_error_response(
                            crate::work::WorkError::OutputLimit,
                        );
                    }
                    use crate::failure::Operation;
                    let operation = match params.name.as_str() {
                        "cukta" => Operation::McpCukta,
                        "vlacku" => Operation::McpVlacku,
                        "gentufa" => Operation::McpGentufa,
                        "vlasei" => Operation::McpVlasei,
                        "jvozba" => Operation::McpJvozba,
                        "gimfihi" => Operation::McpGimfihi,
                        _ => Operation::Mcp,
                    };
                    let context = crate::failure::current().with_operation(operation);
                    return crate::failure::scope(context, async move {
                        let result = call_tool_with_deadline(
                            params,
                            state.tool_services(),
                            Some(deadline.0),
                        )
                        .await;
                        admitted_tool_json_response(
                            id,
                            result,
                            &state.tool_services().execution.policy,
                        )
                        .await
                    })
                    .await;
                }
                Err(error) => {
                    return formatted_protocol_error(
                        StatusCode::OK,
                        id,
                        -32602,
                        format_args!("Invalid tool call params: {error}"),
                        &state.tool_services.execution.policy,
                    );
                }
            }
        }
        other => {
            return formatted_protocol_error(
                StatusCode::OK,
                id,
                -32601,
                format_args!("Unsupported MCP method: {other}"),
                &state.tool_services.execution.policy,
            );
        }
    };
    json_response(
        StatusCode::OK,
        json!({ "jsonrpc": "2.0", "id": id, "result": result }),
    )
}

#[requires(true)]
#[ensures(true)]
fn notification_response(_method: &str) -> Response<Body> {
    // JSON-RPC notifications have no response body; acknowledge supported and
    // ignored notifications alike.
    Response::builder()
        .status(StatusCode::ACCEPTED)
        .body(Body::empty())
        .expect("MCP notification response builder is valid")
}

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

#[requires(true)]
#[ensures(ret.is_object())]
fn empty_json_object() -> Value {
    json!({})
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn mcp_tools() -> Vec<Value> {
    // The `cukta` description names the edition this build actually answers
    // from, so a caller can tell which revision of the grammar it is reading.
    let edition = jbotci_cll::cll_edition();
    vec![
        tool_definition(
            "cukta",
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
        ),
        tool_definition(
            "vlacku",
            "Lojban dictionary lookup",
            "For places or anaphora in reading or writing, always use gentufa with format tree and show-refs true. Look up dictionary entries and numbered definitions. Match each argument to its x-number. Word mode looks up spelling, meaning mode searches by sense, lujvo mode analyzes a compound. Use cukta for grammar. If guidance is not loaded, use the local lojban skill once or, if absent, read skill://lojban/SKILL.md once.",
            tool_request_schema::<ToolVlackuRequest>(),
        ),
        tool_definition(
            "jvozba",
            "Build a compound word",
            "Assemble a lujvo (compound word) or cmevla (name) from source words and/or fixed rafsi. \
             This is the *construction* tool; to take an existing lujvo apart, use `vlacku` with \
             `mode: lujvo`.",
            tool_request_schema::<ToolJvozbaRequest>(),
        ),
        tool_definition(
            "vlasei",
            "Lojban morphology",
            "Split Lojban text into words and classify each one (gismu, cmavo, lujvo, cmevla, \
             fu'ivla, …). This is word-level analysis — for the grammar of a whole sentence use \
             `gentufa`. Recoverable errors return marked partial output plus diagnostics. Defaults \
             to a readable tree. Set `orthography` to write the words in Cyrillic or Zbalermorna.",
            tool_request_schema::<ToolVlaseiRequest>(),
        ),
        tool_definition(
            "gentufa",
            "Parse Lojban grammar",
            "For places or anaphora in reading or writing, always use gentufa with format tree and show-refs true. Parse the exact Lojban text. Tree and references are the defaults. Other formats ignore show-refs. Match b:x2 to place x2 of predicate b. A partial tree can contain errors. PNG returns only diagnostics on recovery. Use show-defs false to skip dictionary cards. If guidance is not loaded, use the local lojban skill once or, if absent, read skill://lojban/SKILL.md once.",
            mcp_gentufa_schema(),
        ),
        tool_definition(
            "gimfihi",
            "Invent candidate gismu",
            "Propose Lojban roots from weighted IPA sources. The scorer defaults to classic. Choose phonetic for the alternative. Use show-collisions to inspect rejected roots. For instructions use the installed gismu-making skill or, if absent, read skill://gismu-making/SKILL.md once. Use vlacku for existing words.",
            tool_request_schema::<ToolGimfihiRequest>(),
        ),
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

#[invariant(::Output(_) => true)]
#[invariant(::Error { .. } => true)]
enum ToolPayload {
    Output(ToolRenderedOutput),
    Error {
        message: String,
        code: Option<ServerErrorCode>,
    },
}

#[invariant(true)]
struct ToolResult {
    payload: ToolPayload,
    context: Option<AdmittedWorkContext>,
}

impl ToolResult {
    #[requires(true)]
    #[ensures(true)]
    fn error(message: String) -> Self {
        Self {
            payload: ToolPayload::Error {
                message,
                code: None,
            },
            context: None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn error_bounded(arguments: std::fmt::Arguments<'_>, policy: &crate::ServerPolicy) -> Self {
        let limit =
            jbotci_output::budget::ByteLimit::new(policy.text_bytes).expect("validated text limit");
        match jbotci_output::budget::bounded_format(arguments, limit) {
            Ok(message) => Self::error(message),
            Err(_) => Self::work_error(crate::work::WorkError::OutputLimit),
        }
    }
    #[requires(true)]
    #[ensures(true)]
    fn work_error(error: crate::work::WorkError) -> Self {
        if crate::execution::work_error_code(&error) == ServerErrorCode::Failed {
            crate::failure::log(
                crate::failure::current(),
                crate::failure::Cause::WorkerLost,
                None,
            );
        }
        Self {
            payload: ToolPayload::Error {
                message: crate::failure::message(crate::execution::work_error_code(&error)),
                code: Some(crate::execution::work_error_code(&error)),
            },
            context: None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn failed(error: anyhow::Error, policy: &crate::ServerPolicy) -> Self {
        if let Some(error) = error.downcast_ref::<jbotci_cli::ToolEmbeddingLoadError>() {
            let cause = error
                .0
                .downcast_ref::<jbotci_embeddings::EmbeddingError>()
                .map(crate::failure::embedding_cause)
                .unwrap_or(crate::failure::Cause::ModelUnavailable);
            crate::failure::log(crate::failure::current(), cause, None);
            return Self {
                payload: ToolPayload::Error {
                    message: crate::failure::search_advice(),
                    code: Some(ServerErrorCode::Failed),
                },
                context: None,
            };
        }
        if let Some(error) = error.downcast_ref::<jbotci_embeddings::EmbeddingError>() {
            crate::failure::log(
                crate::failure::current(),
                crate::failure::embedding_cause(error),
                None,
            );
            return Self {
                payload: ToolPayload::Error {
                    message: crate::failure::search_advice(),
                    code: Some(ServerErrorCode::Failed),
                },
                context: None,
            };
        }
        if let Some(error) = error.downcast_ref::<crate::work::WorkError>() {
            return Self::work_error(error.clone());
        }
        if let Some(error) = error.downcast_ref::<crate::SemanticSearchError>() {
            match error.as_data() {
                bityzba::data!(crate::SemanticSearchError::Lane(error)) => {
                    return Self::work_error(error.clone());
                }
                bityzba::data!(crate::SemanticSearchError::Embedding { error }) => {
                    crate::failure::log(
                        crate::failure::current(),
                        crate::failure::embedding_load_cause(error),
                        None,
                    );
                    return Self {
                        payload: ToolPayload::Error {
                            message: crate::failure::search_advice(),
                            code: Some(ServerErrorCode::Failed),
                        },
                        context: None,
                    };
                }
                bityzba::data!(crate::SemanticSearchError::Failed { cause, .. }) => {
                    crate::failure::log(crate::failure::current(), *cause, None);
                    return Self {
                        payload: ToolPayload::Error {
                            message: if cause.is_search_unavailable() {
                                crate::failure::search_advice()
                            } else {
                                crate::failure::message(ServerErrorCode::Failed)
                            },
                            code: Some(ServerErrorCode::Failed),
                        },
                        context: None,
                    };
                }
                bityzba::data!(crate::SemanticSearchError::Unavailable { reason }) => {
                    crate::failure::log(
                        crate::failure::current(),
                        crate::failure::embedding_load_cause(reason),
                        None,
                    );
                    return Self {
                        payload: ToolPayload::Error {
                            message: crate::failure::search_advice(),
                            code: Some(ServerErrorCode::Failed),
                        },
                        context: None,
                    };
                }
            }
        }
        if let Some(code) = crate::execution::operation_error_code(&error) {
            crate::failure::record(code);
            return Self {
                payload: ToolPayload::Error {
                    message: crate::failure::message(code),
                    code: Some(code),
                },
                context: None,
            };
        }
        Self::error_bounded(format_args!("{error}"), policy)
    }

    #[requires(true)]
    #[ensures(true)]
    async fn failed_admitted(error: anyhow::Error, context: AdmittedWorkContext) -> Self {
        if let Some(error) = context.cancellation_error() {
            let mut result = Self::work_error(error);
            result.context = Some(context);
            return result;
        }
        let policy = context.execution.policy.clone();
        let owner = context.clone();
        match context.run(move || Self::failed(error, &policy)).await {
            Ok(mut result) => {
                result.context = Some(owner);
                result
            }
            Err(error) => {
                let mut result = Self::work_error(error);
                result.context = Some(owner);
                result
            }
        }
    }
}

#[invariant(true)]
struct ToolContent<'a>(&'a ToolPayload);

impl Serialize for ToolPayload {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut result = serializer.serialize_map(None)?;
        result.serialize_entry("content", &ToolContent(self))?;
        match self {
            Self::Error { message, code } => {
                result.serialize_entry("isError", &true)?;
                if let Some(code) = code {
                    result.serialize_entry(
                        "structuredContent",
                        &StructuredToolError {
                            error: ToolErrorDetail {
                                code: code.as_str(),
                                message: &escape_private_use_for_mcp(message, McpContentKind::Text),
                            },
                        },
                    )?;
                }
            }
            Self::Output(output)
                if matches!(
                    output.status,
                    ToolStatus::Failure | ToolStatus::InvalidInput
                ) =>
            {
                result.serialize_entry("isError", &true)?
            }
            _ => {}
        }
        result.end()
    }
}

#[invariant(::Text { .. } => true)]
#[invariant(::Image { mime_type, .. } => mime_type.starts_with("image/") && *mime_type != "image/svg+xml")]
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum ContentItem<'a> {
    Text {
        text: ToolText<'a>,
    },
    Image {
        #[serde(rename = "mimeType")]
        mime_type: &'a str,
        data: EncodedImage<'a>,
    },
}

#[invariant(true)]
struct EncodedImage<'a>(&'a [u8]);
impl Serialize for EncodedImage<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&Base64Display::new(
            self.0,
            &base64::engine::general_purpose::STANDARD,
        ))
    }
}

/// The text of one MCP content item. Every piece is written through
/// `escape_private_use_for_mcp` with the content kind of that piece, so no
/// tool result reaches the client with raw Private Use Area characters.
#[invariant(::Plain(_) => true)]
#[invariant(::Output(output) => !matches!(output.status, ToolStatus::Failure | ToolStatus::InvalidInput))]
#[invariant(::Failure(output) => matches!(output.status, ToolStatus::Failure | ToolStatus::InvalidInput))]
enum ToolText<'a> {
    /// Diagnostics and error messages, which are always text.
    Plain(&'a str),
    /// The standard output of a successful tool, escaped for the content kind
    /// that its content type names.
    Output(&'a ToolRenderedOutput),
    Failure(&'a ToolRenderedOutput),
}
impl Serialize for ToolText<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}
impl std::fmt::Display for ToolText<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = |text| escape_private_use_for_mcp(text, McpContentKind::Text);
        match self.as_data() {
            data!(ToolText::Plain(message)) => formatter.write_str(&text(message)),
            data!(ToolText::Output(output)) => {
                let stdout = output.stdout_text().map_err(|_| std::fmt::Error)?;
                formatter.write_str(&escape_private_use_for_mcp(
                    stdout,
                    McpContentKind::of(output.content_type.as_deref()),
                ))
            }
            data!(ToolText::Failure(output)) => {
                let stdout = output.stdout_text().unwrap_or("");
                if output.stderr.is_empty() && stdout.trim().is_empty() {
                    return write!(formatter, "tool failed with status {:?}", output.status);
                }
                formatter.write_str(&text(&output.stderr))?;
                if !stdout.trim().is_empty() {
                    if !output.stderr.is_empty() && !output.stderr.ends_with('\n') {
                        formatter.write_str("\n")?;
                    }
                    // The diagnostics are text, but the partial output keeps
                    // its own kind, so recovered JSON keeps JSON escapes.
                    formatter.write_str(&escape_private_use_for_mcp(
                        stdout,
                        McpContentKind::of(output.content_type.as_deref()),
                    ))?;
                }
                Ok(())
            }
        }
    }
}

impl Serialize for ToolContent<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut sequence = serializer.serialize_seq(None)?;
        match self.0 {
            ToolPayload::Error { message, .. } => {
                sequence.serialize_element(&new!(ContentItem::Text {
                    text: new!(ToolText::Plain(message)),
                }))?
            }
            ToolPayload::Output(output)
                if matches!(
                    output.status,
                    ToolStatus::Failure | ToolStatus::InvalidInput
                ) =>
            {
                sequence.serialize_element(&new!(ContentItem::Text {
                    text: new!(ToolText::Failure(output)),
                }))?
            }
            ToolPayload::Output(output) => {
                if !output.stderr.is_empty() {
                    sequence.serialize_element(&new!(ContentItem::Text {
                        text: new!(ToolText::Plain(&output.stderr)),
                    }))?;
                }
                if content_type_is_raster_image(output.content_type.as_deref()) {
                    sequence.serialize_element(&new!(ContentItem::Image {
                        mime_type: output
                            .content_type
                            .as_deref()
                            .and_then(|content_type| content_type.split(';').next())
                            .map(str::trim)
                            .unwrap_or("application/octet-stream"),
                        data: EncodedImage(&output.stdout),
                    }))?;
                } else {
                    output.stdout_text().map_err(serde::ser::Error::custom)?;
                    sequence.serialize_element(&new!(ContentItem::Text {
                        text: new!(ToolText::Output(output)),
                    }))?;
                }
            }
        }
        sequence.end()
    }
}

#[invariant(true)]
#[derive(Serialize)]
struct ToolEnvelope<'a> {
    jsonrpc: &'static str,
    id: &'a Value,
    result: &'a ToolPayload,
}

#[requires(true)]
#[ensures(true)]
fn tool_json_response(
    id: std::sync::Arc<Value>,
    result: ToolResult,
    policy: &crate::ServerPolicy,
) -> Response<Body> {
    let limit = jbotci_output::budget::ByteLimit::new(policy.response_bytes)
        .expect("validated response limit");
    let mut error_code = match &result.payload {
        ToolPayload::Error { code, .. } => *code,
        _ => None,
    };
    let encoded = jbotci_output::budget::bounded_json(
        &ToolEnvelope {
            jsonrpc: "2.0",
            id: id.as_ref(),
            result: &result.payload,
        },
        limit,
    );
    let bytes = match encoded {
        Ok(bytes) => bytes,
        Err(error) => {
            let code = if error.io_error_kind() == Some(std::io::ErrorKind::FileTooLarge) {
                ServerErrorCode::OutputLimit
            } else {
                crate::failure::log(
                    crate::failure::current(),
                    crate::failure::Cause::EncodingFailed,
                    None,
                );
                ServerErrorCode::Failed
            };
            error_code = Some(code);
            let payload = ToolPayload::Error {
                message: crate::failure::message(code),
                code: Some(code),
            };
            match jbotci_output::budget::bounded_json(
                &ToolEnvelope {
                    jsonrpc: "2.0",
                    id: id.as_ref(),
                    result: &payload,
                },
                limit,
            ) {
                Ok(bytes) => bytes,
                Err(_) => {
                    return crate::execution::work_error_response(
                        crate::work::WorkError::OutputLimit,
                    );
                }
            }
        }
    };
    let mut response = Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "application/json")
        .body(crate::execution::owned_body(bytes, result.context))
        .expect("MCP response");
    if let Some(code) = error_code {
        response.extensions_mut().insert(code);
    }
    response
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn canonical_tool_error(code: ServerErrorCode) -> String {
    if code == ServerErrorCode::Failed {
        crate::failure::failure_text("34679ACD")
    } else {
        code.message().to_owned()
    }
}

/// Reject an identifier that leaves no room for a canonical error envelope.
#[requires(true)]
#[ensures(true)]
fn tool_error_envelope_fits(id: &Value, policy: &crate::ServerPolicy) -> bool {
    let limit = jbotci_output::budget::ByteLimit::new(policy.response_bytes)
        .expect("validated response limit");
    ServerErrorCode::ALL.into_iter().all(|code| {
        let payload = ToolPayload::Error {
            message: canonical_tool_error(code).to_owned(),
            code: Some(code),
        };
        jbotci_output::budget::bounded_json_size(
            &ToolEnvelope {
                jsonrpc: "2.0",
                id,
                result: &payload,
            },
            limit,
        )
        .is_ok()
    })
}

#[cfg(test)]
#[requires(!params.name.trim().is_empty())]
#[ensures(true)]
async fn call_tool(params: ToolCallParams, tool_services: ToolServices) -> ToolResult {
    call_tool_with_deadline(params, tool_services, None).await
}

#[requires(!params.name.trim().is_empty())]
#[ensures(true)]
async fn call_tool_with_deadline(
    params: ToolCallParams,
    tool_services: ToolServices,
    deadline: Option<tokio::time::Instant>,
) -> ToolResult {
    let execution = Arc::clone(&tool_services.execution);
    let limits = execution.policy.tool_limits();
    let params = params.into_data();
    let name = params.name;
    let arguments = params.arguments;
    match name.as_str() {
        "cukta" => {
            call_async_typed_tool(
                arguments,
                execution,
                deadline,
                move |request, context| async move {
                    tool_services.run_cukta_admitted(request, &context).await
                },
            )
            .await
        }
        "vlacku" => {
            call_async_typed_tool(
                arguments,
                execution,
                deadline,
                move |request, context| async move {
                    tool_services
                        .run_vlacku_admitted(request, &context, jbotci_output::PlaceNotation::Model)
                        .await
                },
            )
            .await
        }
        "jvozba" => {
            call_typed_tool(
                arguments,
                execution,
                deadline,
                move |request, cancellation| {
                    jbotci_cli::run_tool_jvozba_with_limits(request, &limits, cancellation)
                },
            )
            .await
        }
        "vlasei" => {
            call_typed_tool(
                arguments,
                execution,
                deadline,
                move |request, cancellation| {
                    jbotci_cli::run_tool_vlasei_with_limits(request, &limits, cancellation)
                },
            )
            .await
        }
        "gentufa" => {
            call_typed_tool(
                arguments,
                execution,
                deadline,
                move |request, cancellation| {
                    jbotci_cli::run_tool_gentufa_with_notation_and_limits(
                        request,
                        &limits,
                        cancellation,
                        jbotci_output::PlaceNotation::Model,
                    )
                },
            )
            .await
        }
        "gimfihi" => {
            call_typed_tool(
                arguments,
                execution,
                deadline,
                move |request, cancellation| {
                    jbotci_cli::run_tool_gimfihi_with_limits(
                        request,
                        GimfihiSourceWordKind::Ipa,
                        &limits,
                        cancellation,
                    )
                },
            )
            .await
        }
        _ => ToolResult::error_bounded(format_args!("Unknown tool: {name}"), &execution.policy),
    }
}

#[requires(true)]
#[ensures(true)]
async fn call_async_typed_tool<T, F, Fut>(
    arguments: Value,
    execution: Arc<ServerExecution>,
    deadline: Option<tokio::time::Instant>,
    runner: F,
) -> ToolResult
where
    T: for<'de> Deserialize<'de> + ServerRequest + Send + 'static,
    F: FnOnce(T, AdmittedWorkContext) -> Fut + Send + 'static,
    Fut: Future<Output = anyhow::Result<ToolRenderedOutput>> + Send + 'static,
{
    let request = match serde_json::from_value::<T>(arguments) {
        Ok(request) => request,
        Err(error) => {
            return ToolResult::error_bounded(
                format_args!("Invalid tool arguments: {error}"),
                &execution.policy,
            );
        }
    };
    if let Err(error) = request.validate(&execution.policy) {
        return ToolResult::failed(anyhow::Error::new(error), &execution.policy);
    }
    let context = match execution.admit(deadline).await {
        Ok(context) => context,
        Err(error) => return ToolResult::work_error(error),
    };
    let payload = match runner(request, context.clone()).await {
        Ok(output) => ToolPayload::Output(output),
        Err(error) => return ToolResult::failed_admitted(error, context).await,
    };
    ToolResult {
        payload,
        context: Some(context),
    }
}

#[requires(true)]
#[ensures(true)]
async fn call_typed_tool<T, F>(
    arguments: Value,
    execution: Arc<ServerExecution>,
    deadline: Option<tokio::time::Instant>,
    runner: F,
) -> ToolResult
where
    T: for<'de> Deserialize<'de> + ServerRequest + Send + 'static,
    F: FnOnce(T, &jbotci_interrupt::CancellationToken) -> anyhow::Result<ToolRenderedOutput>
        + Send
        + 'static,
{
    let request = match serde_json::from_value::<T>(arguments) {
        Ok(request) => request,
        Err(error) => {
            return ToolResult::error_bounded(
                format_args!("Invalid tool arguments: {error}"),
                &execution.policy,
            );
        }
    };
    if let Err(error) = request.validate(&execution.policy) {
        return ToolResult::failed(anyhow::Error::new(error), &execution.policy);
    }
    let context = match execution.admit(deadline).await {
        Ok(context) => context,
        Err(error) => return ToolResult::work_error(error),
    };
    let cancellation = context.token();
    let payload = match context.run(move || runner(request, &cancellation)).await {
        Ok(Ok(output)) => ToolPayload::Output(output),
        Ok(Err(error)) => return ToolResult::failed_admitted(error, context).await,
        Err(error) => {
            let mut result = ToolResult::work_error(error);
            result.context = Some(context);
            return result;
        }
    };
    ToolResult {
        payload,
        context: Some(context),
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn tool_output_result(output: ToolRenderedOutput) -> Value {
    serde_json::to_value(ToolPayload::Output(output)).expect("tool result serializes")
}

#[requires(true)]
#[ensures(true)]
fn content_type_is_raster_image(content_type: Option<&str>) -> bool {
    content_type
        .and_then(|value| value.split(';').next())
        .map(str::trim)
        // SVG is XML text, not a raster image, so it is excluded here and served
        // as text instead (the harnesses we target cannot render SVG images).
        .is_some_and(|value| value.starts_with("image/") && value != "image/svg+xml")
}

#[requires(true)]
#[ensures(true)]
fn formatted_protocol_error(
    status: StatusCode,
    id: Value,
    code: i64,
    message: std::fmt::Arguments<'_>,
    policy: &crate::ServerPolicy,
) -> Response<Body> {
    let limit = jbotci_output::budget::ByteLimit::new(policy.text_bytes.min(policy.response_bytes))
        .expect("validated output limits");
    match jbotci_output::budget::bounded_format(message, limit) {
        Ok(message) => crate::execution::json_response(
            status,
            &json_rpc_error(id, code, &message),
            policy,
            None,
        ),
        Err(_) => crate::execution::work_error_response(crate::work::WorkError::OutputLimit),
    }
}

#[requires(true)]
#[ensures(true)]
fn json_rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

#[requires(true)]
#[ensures(true)]
fn plain_response(status: StatusCode, text: &str) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Body::from(text.to_owned()))
        .expect("MCP plain response builder is valid")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn raster_encoding_and_text_escaping_obey_the_wire_byte_limit() {
        use jbotci_output::budget::{ByteLimit, bounded_json};
        let payload = ToolPayload::Output(ToolRenderedOutput {
            status: ToolStatus::Success,
            stdout: vec![0, 1, 2],
            stderr: String::new(),
            content_type: Some("image/png".into()),
        });
        let expected = br#"{"content":[{"type":"image","mimeType":"image/png","data":"AAEC"}]}"#;
        assert_eq!(
            bounded_json(&payload, ByteLimit::new(expected.len()).unwrap()).unwrap(),
            expected
        );
        assert!(bounded_json(&payload, ByteLimit::new(expected.len() - 1).unwrap()).is_err());
        let payload = ToolPayload::Output(ToolRenderedOutput {
            status: ToolStatus::Success,
            stdout: b"\n".to_vec(),
            stderr: String::new(),
            content_type: Some("text/plain".into()),
        });
        let expected = br#"{"content":[{"type":"text","text":"\n"}]}"#;
        assert_eq!(
            bounded_json(&payload, ByteLimit::new(expected.len()).unwrap()).unwrap(),
            expected
        );
        assert!(bounded_json(&payload, ByteLimit::new(expected.len() - 1).unwrap()).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn failure_text_preserves_diagnostics_and_recovered_output() {
        let output = ToolRenderedOutput {
            status: ToolStatus::Failure,
            stdout: "([mi ‼ku‼] [.i do])\n".as_bytes().to_vec(),
            stderr: "error[syntax.unexpected-cmavo]: unexpected cmavo\n".to_owned(),
            content_type: Some("text/plain; charset=utf-8".to_owned()),
        };

        let result = tool_output_result(output);

        assert_eq!(result["isError"], true);
        assert_eq!(
            result["content"][0]["text"],
            "error[syntax.unexpected-cmavo]: unexpected cmavo\n([mi ‼ku‼] [.i do])\n"
        );
    }
    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn mcp_and_discord_use_the_same_compound_limits_in_both_modes() {
        use crate::discord::{
            operations::{OperationContext, ToolOutcome, run_request},
            request::{DiscordRequest, JvozbaOptions, JvozbaRequest, JvozbaTarget, SourceText},
        };
        use jbotci_jvozba::{JvozbaError, JvozbaWorkMeasure};
        let defaults = crate::ServerPolicy::default();
        for (jvozba, measure) in [
            (
                defaults.jvozba.with_data(data! { max_pieces: 2 }),
                JvozbaWorkMeasure::Pieces,
            ),
            (
                defaults.jvozba.with_data(data! { max_placements: 1 }),
                JvozbaWorkMeasure::Placements,
            ),
            (
                defaults.jvozba.with_data(data! { max_spelling_letters: 1 }),
                JvozbaWorkMeasure::SpellingLetters,
            ),
        ] {
            let execution =
                ServerExecution::new(defaults.clone().with_data(data! { jvozba: jvozba }));
            let tools = ToolServices::with_worker_and_execution(execution.clone(), || {
                |_| panic!("compound builds cannot use the embedding worker")
            });
            for (mode, target) in [
                ("lujvo", JvozbaTarget::Lujvo),
                ("cmevla", JvozbaTarget::Cmevla),
            ] {
                let result = call_tool(new!(ToolCallParams { name: "jvozba".to_owned(), arguments: json!({ "mode": mode, "parts": [{ "kind": "word", "value": "jbobau" }, { "kind": "word", "value": "klama" }] }) }), tools.clone()).await;
                assert!(
                    matches!(
                        &result.payload,
                        ToolPayload::Error {
                            code: Some(ServerErrorCode::OperationLimit),
                            ..
                        }
                    ),
                    "{mode} did not use {measure:?}"
                );
                drop(result);
                let completed = run_request(
                    DiscordRequest::Jvozba(JvozbaRequest {
                        parts: SourceText::new("jbobau klama").unwrap(),
                        options: JvozbaOptions { target },
                    }),
                    OperationContext {
                        tools: &tools,
                        deadline: tokio::time::Instant::now() + std::time::Duration::from_secs(20),
                        keepalive: None,
                        attachment_size_limit: None,
                    },
                )
                .await
                .unwrap();
                let Ok(ToolOutcome::Jvozba(outcome)) = &completed.outcome else {
                    panic!("compound outcome");
                };
                assert!(
                    matches!(&outcome.result, Err(JvozbaError::TooMuchWork { measure: actual, .. }) if *actual == measure),
                    "{mode}: {:?}",
                    outcome.result
                );
                drop(completed);
                assert_eq!(execution.governor.snapshot().compute_active, 0);
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn canonical_memory_envelopes_keep_the_exact_admission_boundary() {
        let longest_earlier = ServerErrorCode::ALL
            .into_iter()
            .filter(|code| *code != ServerErrorCode::MemoryLimit)
            .map(|code| code.message().len())
            .max()
            .unwrap();
        assert!(ServerErrorCode::MemoryLimit.message().len() <= longest_earlier);
        let unlimited = jbotci_output::budget::ByteLimit::new(usize::MAX).unwrap();
        for (id, earlier_maximum, memory_maximum) in
            [(json!(0), 265, 256), (json!("a\n\"\\"), 273, 264)]
        {
            let envelope_size = |code| {
                let payload = ToolPayload::Error {
                    message: canonical_tool_error(code).to_owned(),
                    code: Some(code),
                };
                jbotci_output::budget::bounded_json_size(
                    &ToolEnvelope {
                        jsonrpc: "2.0",
                        id: &id,
                        result: &payload,
                    },
                    unlimited,
                )
                .unwrap()
            };
            let exact = ServerErrorCode::ALL
                .into_iter()
                .filter(|code| *code != ServerErrorCode::MemoryLimit)
                .map(envelope_size)
                .max()
                .unwrap();
            assert_eq!(exact, earlier_maximum);
            assert_eq!(envelope_size(ServerErrorCode::MemoryLimit), memory_maximum);
            assert!(memory_maximum <= exact);
            for (limit, expected) in [(exact, true), (exact - 1, false)] {
                let policy = crate::ServerPolicy::default().with_data(data! {
                    response_bytes: limit,
                });
                assert_eq!(
                    tool_error_envelope_fits(&id, &policy),
                    expected,
                    "id={id}, limit={limit}"
                );
            }
        }
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn encoded_output_overflow_preserves_the_mcp_error_envelope() {
        let policy = crate::ServerPolicy::default().with_data(data! { response_bytes: 512 });
        let id = json!("byte-boundary");
        assert!(tool_error_envelope_fits(&id, &policy));
        assert!(!tool_error_envelope_fits(&json!("x".repeat(1024)), &policy));
        let response = tool_json_response(
            std::sync::Arc::new(id.clone()),
            ToolResult {
                payload: ToolPayload::Output(ToolRenderedOutput {
                    status: ToolStatus::Success,
                    stdout: vec![b'x'; 1024],
                    stderr: String::new(),
                    content_type: Some("text/plain".to_owned()),
                }),
                context: None,
            },
            &policy,
        );
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 512)
            .await
            .unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["id"], id);
        assert_eq!(value["result"]["isError"], true);
        assert_eq!(
            value["result"]["structuredContent"]["error"]["code"],
            "output_limit_exceeded"
        );
    }
}

#[invariant(true)]
#[derive(Serialize)]
struct StructuredToolError<'a> {
    error: ToolErrorDetail<'a>,
}
#[invariant(true)]
#[derive(Serialize)]
struct ToolErrorDetail<'a> {
    code: &'a str,
    message: &'a str,
}

#[requires(true)]
#[ensures(true)]
async fn admitted_tool_json_response(
    id: Value,
    result: ToolResult,
    policy: &crate::ServerPolicy,
) -> Response<Body> {
    let id = std::sync::Arc::new(id);
    let Some(context) = result.context.clone() else {
        return tool_json_response(id, result, policy);
    };
    let refusal = matches!(
        &result.payload,
        ToolPayload::Error { code: Some(code), .. } if code.uses_refusal_grace()
    );
    if refusal {
        coded_error_json_response(id, result, context).await
    } else {
        let policy = context.execution.policy.clone();
        let error_id = std::sync::Arc::clone(&id);
        match context
            .run_final(move || tool_json_response(id, result, &policy))
            .await
        {
            Ok(response) => response,
            Err(error) => {
                let mut refusal = ToolResult::work_error(error);
                refusal.context = Some(context.clone());
                coded_error_json_response(error_id, refusal, context).await
            }
        }
    }
}

#[requires(true)]
#[ensures(matches!(ret, crate::work::WorkError::MemoryLimit { .. } | crate::work::WorkError::WaitTimedOut { .. } | crate::work::WorkError::TimedOut { .. }))]
fn canonical_refusal_expiry(result: &ToolResult) -> crate::work::WorkError {
    match &result.payload {
        ToolPayload::Error {
            code: Some(ServerErrorCode::MemoryLimit),
            ..
        } => crate::work::WorkError::MemoryLimit {
            lane: crate::work::WorkLane::Compute,
        },
        ToolPayload::Error {
            code: Some(ServerErrorCode::Busy),
            ..
        } => crate::work::WorkError::WaitTimedOut {
            lane: crate::work::WorkLane::Compute,
        },
        _ => crate::work::WorkError::TimedOut {
            lane: crate::work::WorkLane::Compute,
        },
    }
}

/// Encode only a canonical error. Its bounded envelope was reserved by the
/// preflight before the operation could exhaust its account.
#[requires(matches!(&result.payload, ToolPayload::Error { code: Some(_), .. }))]
#[ensures(true)]
async fn coded_error_json_response(
    id: std::sync::Arc<Value>,
    result: ToolResult,
    context: crate::execution::AdmittedWorkContext,
) -> Response<Body> {
    let policy = context.execution.policy.clone();
    let deadline = if matches!(
        &result.payload,
        ToolPayload::Error { code: Some(code), .. } if code.uses_refusal_grace()
    ) {
        context
            .deadline
            .checked_add(policy.error_delivery)
            .unwrap_or(context.deadline)
    } else {
        context.deadline
    };
    let expiry = canonical_refusal_expiry(&result);
    match crate::work::run_canonical_refusal(context.lease.clone(), deadline, expiry, move || {
        tool_json_response(id, result, &policy)
    })
    .await
    {
        Ok(response) => response,
        Err(error) => crate::execution::work_error_response(error),
    }
}

#[cfg(test)]
mod budget_integration_tests {
    use super::*;

    #[requires(true)]
    #[ensures(true)]
    fn services(policy: crate::ServerPolicy) -> ToolServices {
        ToolServices::with_worker_and_execution(ServerExecution::new(policy), || {
            |_| panic!("these requests cannot use native embedding search")
        })
    }
    #[requires(true)]
    #[ensures(true)]
    async fn run_on_cap_stack(test: impl Future<Output = ()> + Send + 'static) {
        if cfg!(feature = "expensive_contracts") {
            std::thread::Builder::new()
                .name("gentufa-cap-expensive".to_owned())
                .stack_size(16 * 1024 * 1024)
                .spawn(move || {
                    tokio::runtime::Builder::new_multi_thread()
                        .worker_threads(2)
                        .thread_stack_size(16 * 1024 * 1024)
                        .enable_all()
                        .build()
                        .expect("expensive cap runtime")
                        .block_on(test)
                })
                .expect("spawn expensive cap test")
                .join()
                .unwrap_or_else(|payload| std::panic::resume_unwind(payload));
        } else {
            test.await;
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn params(name: &str, arguments: Value) -> ToolCallParams {
        new!(ToolCallParams {
            name: name.to_owned(),
            arguments
        })
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn mcp_admission_keeps_the_deadline_from_the_http_boundary() {
        let tools = services(crate::ServerPolicy::default());
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        let result = call_tool_with_deadline(
            params("vlasei", json!({ "text": "klama", "format": "ipa" })),
            tools.clone(),
            Some(deadline),
        )
        .await;
        assert!(matches!(result.payload, ToolPayload::Output(_)));
        assert_eq!(result.context.unwrap().deadline, deadline);
        let expired = call_tool_with_deadline(
            params("vlasei", json!({ "text": "klama", "format": "ipa" })),
            tools,
            Some(tokio::time::Instant::now()),
        )
        .await;
        assert!(matches!(
            expired.payload,
            ToolPayload::Error {
                code: Some(ServerErrorCode::Busy),
                ..
            }
        ));
        assert!(expired.context.is_none());
    }

    /// Hand a normal tool result to `admitted_tool_json_response` after its
    /// admission deadline. The deadline is the current instant, and the
    /// clock then moves forward by `after_deadline`.
    #[requires(true)]
    #[ensures(true)]
    async fn late_tool_result_response(
        execution: &std::sync::Arc<ServerExecution>,
        after_deadline: std::time::Duration,
    ) -> Response<Body> {
        let context = execution
            .admit(None)
            .await
            .unwrap()
            .with_data(data! { deadline: tokio::time::Instant::now() });
        tokio::time::advance(after_deadline).await;
        let original_deadline = context.deadline;
        let response = admitted_tool_json_response(
            json!(7),
            ToolResult {
                payload: ToolPayload::Output(ToolRenderedOutput {
                    status: ToolStatus::Success,
                    stdout: b"LATE NORMAL RESULT".to_vec(),
                    stderr: String::new(),
                    content_type: Some("text/plain".to_owned()),
                }),
                context: Some(context.clone()),
            },
            &execution.policy,
        )
        .await;
        assert_eq!(context.deadline, original_deadline);
        response
    }

    // The error-delivery grace is part of the contract: an operation that
    // missed its deadline still gets `error_delivery` after that deadline to
    // encode its coded refusal. This test needs the grace, because the
    // deadline is already over when the result arrives, and without the
    // grace the encoder is refused at once. The clock is paused, so
    // the grace cannot run out while the encoder works: Tokio does not
    // advance a paused clock while a blocking task is alive. A loaded runner
    // therefore cannot change the outcome (#1312). The next test shows the
    // other edge of the window.
    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn an_expired_tool_result_becomes_a_coded_timeout_without_extending_the_operation() {
        let execution = ServerExecution::new(crate::ServerPolicy::default());
        let response = late_tool_result_response(&execution, std::time::Duration::ZERO).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.extensions().get::<ServerErrorCode>(),
            Some(&ServerErrorCode::Deadline)
        );
        let bytes = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["id"], 7);
        assert_eq!(value["result"]["isError"], true);
        assert_eq!(
            value["result"]["structuredContent"]["error"]["code"],
            "work_deadline_exceeded"
        );
        assert!(
            !String::from_utf8(bytes.to_vec())
                .unwrap()
                .contains("LATE NORMAL RESULT")
        );
    }

    /// The grace window ends at the operation deadline plus `error_delivery`.
    /// A result that arrives at that instant gets the plain deadline response.
    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn an_expired_tool_result_after_the_error_delivery_grace_is_a_plain_timeout() {
        let execution = ServerExecution::new(crate::ServerPolicy::default());
        let response = late_tool_result_response(&execution, execution.policy.error_delivery).await;
        assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
        assert_eq!(
            response.extensions().get::<ServerErrorCode>(),
            Some(&ServerErrorCode::Deadline)
        );
        let bytes = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        assert_eq!(
            bytes.as_ref(),
            ServerErrorCode::Deadline.message().as_bytes()
        );
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn memory_refusal_preserves_the_mcp_id_and_structured_error_after_the_deadline() {
        let execution = ServerExecution::new(crate::ServerPolicy::default());
        let context = execution
            .admit(None)
            .await
            .unwrap()
            .with_data(data! { deadline: tokio::time::Instant::now() });
        let response = admitted_tool_json_response(
            json!("largest-accepted-test-id"),
            ToolResult {
                payload: ToolPayload::Error {
                    message: ServerErrorCode::MemoryLimit.message().to_owned(),
                    code: Some(ServerErrorCode::MemoryLimit),
                },
                context: Some(context),
            },
            &execution.policy,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.extensions().get::<ServerErrorCode>(),
            Some(&ServerErrorCode::MemoryLimit)
        );
        let bytes = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["id"], "largest-accepted-test-id");
        assert_eq!(value["result"]["isError"], true);
        assert_eq!(
            value["result"]["content"][0]["text"],
            ServerErrorCode::MemoryLimit.message()
        );
        assert_eq!(
            value["result"]["structuredContent"]["error"]["code"],
            "memory_limit_exceeded"
        );
        assert_eq!(
            value["result"]["structuredContent"]["error"]["message"],
            ServerErrorCode::MemoryLimit.message()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stalled_memory_refusal_encoder_expires_without_a_second_classification() {
        use crate::work::paused_blocking::{
            block_on_hang_guard, drain_blocking_thread, paused_runtime, wait_for_worker,
        };
        use std::{future::Future, task::Poll};

        block_on_hang_guard(paused_runtime(), async {
            let policy = crate::ServerPolicy::default().with_data(data! {
                request_memory_bytes: std::num::NonZeroUsize::MIN,
            });
            let execution = ServerExecution::new(policy);
            let context = execution.admit(None).await.unwrap();
            context.memory_account().charge_for_test(2);
            assert!(context.memory_account().memory_limit_exceeded());
            let result = ToolResult {
                payload: ToolPayload::Error {
                    message: ServerErrorCode::MemoryLimit.message().to_owned(),
                    code: Some(ServerErrorCode::MemoryLimit),
                },
                context: Some(context.clone()),
            };
            let expiry = canonical_refusal_expiry(&result);
            let deadline = context.deadline + execution.policy.error_delivery;
            let response_policy = execution.policy.clone();
            let (started_tx, started_rx) = tokio::sync::oneshot::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            let mut response = Box::pin(crate::work::run_canonical_refusal(
                context.lease.clone(),
                deadline,
                expiry,
                move || {
                    started_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    tool_json_response(
                        std::sync::Arc::new(json!("stalled-memory")),
                        result,
                        &response_policy,
                    )
                },
            ));
            std::future::poll_fn(|cx| {
                assert!(response.as_mut().poll(cx).is_pending());
                Poll::Ready(())
            })
            .await;
            wait_for_worker("the job to start", started_rx)
                .await
                .unwrap();
            tokio::time::advance(context.deadline - tokio::time::Instant::now()).await;
            tokio::time::advance(execution.policy.error_delivery).await;
            assert!(matches!(
                response.await,
                Err(crate::work::WorkError::MemoryLimit {
                    lane: crate::work::WorkLane::Compute
                })
            ));
            release_tx.send(()).unwrap();
            drain_blocking_thread().await;
        });
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn a_tool_shares_one_text_budget_between_output_and_diagnostics() {
        let arguments = json!({ "text": "mi ku .i do", "format": "brackets" });
        let default_tools = services(crate::ServerPolicy::default());
        let baseline = call_tool(params("gentufa", arguments.clone()), default_tools.clone()).await;
        let ToolPayload::Output(output) = baseline.payload else {
            panic!("baseline tool output");
        };
        assert!(!output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
        let exact = output.stdout.len() + output.stderr.len();
        for bytes in [exact, exact - 1] {
            let policy = crate::ServerPolicy::default().with_data(data! { text_bytes: bytes });
            let tools = services(policy);
            let result = call_tool(params("gentufa", arguments.clone()), tools.clone()).await;
            if bytes == exact {
                let ToolPayload::Output(actual) = result.payload else {
                    panic!("exact budget must fit");
                };
                assert_eq!(actual.stdout, output.stdout);
                assert_eq!(actual.stderr, output.stderr);
            } else {
                assert!(matches!(
                    result.payload,
                    ToolPayload::Error {
                        code: Some(ServerErrorCode::OutputLimit),
                        ..
                    }
                ));
            }
        }
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn book_formats_use_the_server_text_limit() {
        for format in ["markdown", "html", "raw"] {
            let policy = crate::ServerPolicy::default().with_data(data! { text_bytes: 1 });
            let tools = services(policy);
            let result = call_tool(
                params(
                    "cukta",
                    json!({ "mode": "section", "query": "5.7", "format": format }),
                ),
                tools.clone(),
            )
            .await;
            assert!(
                matches!(
                    result.payload,
                    ToolPayload::Error {
                        code: Some(ServerErrorCode::OutputLimit),
                        ..
                    }
                ),
                "{format} bypassed the text budget"
            );
        }
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn every_morphology_tool_format_uses_the_server_text_limit() {
        for format in ["json", "tree", "brackets", "ipa", "raw"] {
            let policy = crate::ServerPolicy::default().with_data(data! { text_bytes: 1 });
            let tools = services(policy);
            let mut arguments = json!({ "text": ".klama.", "format": format });
            if matches!(format, "json" | "tree") {
                arguments["indent"] = json!(8);
            }
            if format == "raw" {
                arguments["indent"] = json!(0);
            }
            let result = call_tool(params("vlasei", arguments), tools.clone()).await;
            assert!(
                matches!(
                    result.payload,
                    ToolPayload::Error {
                        code: Some(ServerErrorCode::OutputLimit),
                        ..
                    }
                ),
                "{format} bypassed the text budget"
            );
        }
    }
    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn both_image_tool_formats_use_each_shared_diagram_limit() {
        let defaults = crate::ServerPolicy::default();
        for diagram in [
            defaults.diagram.with_data(data! { max_blocks: 1 }),
            defaults.diagram.with_data(data! { max_columns: 1 }),
            defaults.diagram.with_data(data! { max_pixels: 1 }),
            defaults.diagram.with_data(data! { max_bytes: 1 }),
        ] {
            for format in ["png", "svg"] {
                let tools = services(defaults.clone().with_data(data! { diagram: diagram }));
                let result = call_tool(
                    params(
                        "gentufa",
                        json!({
                            "text": "lo nanmu cu klama", "format": format,
                        }),
                    ),
                    tools,
                )
                .await;
                assert!(
                    matches!(
                        result.payload,
                        ToolPayload::Error {
                            code: Some(ServerErrorCode::OutputLimit),
                            ..
                        }
                    ),
                    "{format} bypassed {diagram:?}"
                );
            }
        }
    }
    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn excess_explicit_compound_parts_fail_before_admission_with_the_shared_code() {
        let defaults = crate::ServerPolicy::default();
        let work = defaults.work.with_data(data! { compute_queue: 0 });
        let jvozba = defaults.jvozba.with_data(data! { max_pieces: 2 });
        let tools = services(defaults.with_data(data! { work: work, jvozba: jvozba }));
        let occupied = tools.execution.admit(None).await.unwrap();
        for mode in ["lujvo", "cmevla"] {
            let result = call_tool(
                params(
                    "jvozba",
                    json!({
                        "mode": mode,
                        "parts": [
                            {"kind": "word", "value": "klama"},
                            {"kind": "word", "value": "bajra"},
                            {"kind": "word", "value": "sutra"},
                        ],
                    }),
                ),
                tools.clone(),
            )
            .await;
            assert!(matches!(
                result.payload,
                ToolPayload::Error {
                    code: Some(ServerErrorCode::OperationLimit),
                    ..
                }
            ));
            assert!(result.context.is_none());
            assert_eq!(tools.execution.governor.snapshot().compute_waiting, 0);
        }
        drop(occupied);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[requires(true)]
    #[ensures(true)]
    async fn gentufa_cap_inputs_render_all_tool_formats() {
        run_on_cap_stack(async {
            let texts = [
                format!("{}broda", "ke ".repeat(1331)),
                format!("mi klama {}ku", "lo nu mi klama ".repeat(265)),
                format!("a{}", " ui".repeat(1333)),
                format!("{}mi{}", "lu ".repeat(215), " bu".repeat(1117)),
            ];
            let tools = services(crate::ServerPolicy::default().with_data(data! {
                deadline: std::time::Duration::from_secs(if cfg!(feature = "expensive_contracts") {
                    3600
                } else {
                    60
                })
            }));
            for text in texts {
                assert!((3986..=4000).contains(&text.len()));
                for format in [
                    "json",
                    "tree",
                    "brackets",
                    "plain",
                    "mekso/gfm",
                    "mekso/mathml",
                    "raw",
                    "svg",
                    "png",
                ] {
                    let arguments = if matches!(format, "json" | "tree" | "raw" | "mekso/mathml") {
                        json!({ "text": &text, "format": format, "show-defs": false, "indent": 0 })
                    } else {
                        json!({ "text": &text, "format": format, "show-defs": false })
                    };
                    let result = call_tool(params("gentufa", arguments), tools.clone()).await;
                    match result.payload {
                        ToolPayload::Output(output) => {
                            assert!(!output.stdout.is_empty(), "{format}");
                            assert!(output.stderr.is_empty(), "{format}: {}", output.stderr);
                        }
                        ToolPayload::Error {
                            code: Some(ServerErrorCode::OutputLimit),
                            ..
                        } if matches!(format, "svg" | "png") => {}
                        _ => panic!("{format} returned a tool error"),
                    }
                }
            }
        })
        .await;
    }

    /// The text of every content item in a tool result, as an MCP client
    /// decodes it from the response.
    #[requires(true)]
    #[ensures(true)]
    fn content_texts(result: &ToolResult) -> Vec<String> {
        let value = serde_json::to_value(&result.payload).expect("tool result serializes");
        value["content"]
            .as_array()
            .expect("tool result has content")
            .iter()
            .filter_map(|item| item["text"].as_str().map(str::to_owned))
            .collect()
    }

    #[requires(true)]
    #[ensures(true)]
    fn has_private_use(text: &str) -> bool {
        text.chars().any(private_use::is_private_use)
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn wordless_gentufa_text_formats_reach_mcp() {
        let tools = services(crate::ServerPolicy::default());
        for text in ["", "y", "mi klama sa y"] {
            for format in ["brackets", "plain", "mekso/gfm", "mekso/mathml"] {
                let result = call_tool(
                    params(
                        "gentufa",
                        json!({ "text": text, "format": format, "show-defs": false }),
                    ),
                    tools.clone(),
                )
                .await;
                assert_eq!(content_texts(&result), ["\n"], "{text:?} {format}");
            }
        }
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn cukta_zbalermorna_section_reaches_mcp_escaped() {
        let tools = services(crate::ServerPolicy::default());
        for format in ["markdown", "html", "raw"] {
            let arguments = json!({ "mode": "section", "query": "3.12", "format": format });
            // The tool layer itself keeps the raw letters, as the CLI does.
            let raw =
                jbotci_cli::run_tool_cukta(serde_json::from_value(arguments.clone()).unwrap())
                    .unwrap();
            assert!(has_private_use(raw.stdout_text().unwrap()), "{format}");
            let result = call_tool(params("cukta", arguments), tools.clone()).await;
            let texts = content_texts(&result);
            assert!(!texts.is_empty(), "{format}");
            assert!(
                texts.iter().all(|text| !has_private_use(text)),
                "{format} sent raw PUA"
            );
            assert!(
                texts.iter().any(|text| text.contains("\\u{ED")),
                "{format} lost the Zbalermorna letters"
            );
        }
    }

    /// A section with no Zbalermorna of its own, read in the Zbalermorna
    /// orthography, reaches the client escaped. The raw format stays Latin.
    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn cukta_zbalermorna_orthography_reaches_mcp_escaped() {
        let tools = services(crate::ServerPolicy::default());
        let run = |arguments: &Value| {
            jbotci_cli::run_tool_cukta(serde_json::from_value(arguments.clone()).unwrap()).unwrap()
        };
        for format in ["markdown", "html"] {
            let latin = json!({ "mode": "section", "query": "2.1", "format": format });
            assert!(
                !has_private_use(run(&latin).stdout_text().unwrap()),
                "{format}"
            );
            let arguments = json!({
                "mode": "section",
                "query": "2.1",
                "format": format,
                "orthography": "zbalermorna",
            });
            // The tool layer itself keeps the raw letters, as the CLI does.
            assert!(
                has_private_use(run(&arguments).stdout_text().unwrap()),
                "{format}"
            );
            let result = call_tool(params("cukta", arguments), tools.clone()).await;
            let texts = content_texts(&result);
            assert!(!texts.is_empty(), "{format}");
            assert!(
                texts.iter().all(|text| !has_private_use(text)),
                "{format} sent raw PUA"
            );
            assert!(
                texts.iter().any(|text| text.contains("\\u{ED")),
                "{format} lost the Zbalermorna letters"
            );
        }
        let raw = json!({ "mode": "section", "query": "2.1", "format": "raw" });
        let raw_zbalermorna = json!({
            "mode": "section",
            "query": "2.1",
            "format": "raw",
            "orthography": "zbalermorna",
        });
        assert_eq!(run(&raw_zbalermorna), run(&raw));
    }

    /// A Zbalermorna letter and a plane-15 character inside a `zoi` quote.
    const PRIVATE_USE_QUOTE: &str = "zoi gy \u{ED8A}\u{F0000} gy";

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn json_tool_output_gets_json_escapes_that_parse_back_to_the_raw_characters() {
        let tools = services(crate::ServerPolicy::default());
        for tool in ["gentufa", "vlasei"] {
            let arguments = json!({ "text": PRIVATE_USE_QUOTE, "format": "json" });
            let raw = match tool {
                "gentufa" => {
                    jbotci_cli::run_tool_gentufa(serde_json::from_value(arguments.clone()).unwrap())
                }
                _ => {
                    jbotci_cli::run_tool_vlasei(serde_json::from_value(arguments.clone()).unwrap())
                }
            }
            .unwrap();
            let raw = raw.stdout_text().unwrap().to_owned();
            assert!(has_private_use(&raw), "{tool}");
            let result = call_tool(params(tool, arguments), tools.clone()).await;
            let [escaped] = content_texts(&result).try_into().unwrap();
            assert!(!has_private_use(&escaped), "{tool}");
            assert!(escaped.contains(r"\uED8A\uDB80\uDC00"), "{tool}: {escaped}");
            assert_eq!(
                serde_json::from_str::<Value>(&escaped).unwrap(),
                serde_json::from_str::<Value>(&raw).unwrap(),
                "{tool}"
            );
        }
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn text_tool_output_and_diagnostics_get_braced_escapes() {
        let tools = services(crate::ServerPolicy::default());
        for format in ["tree", "brackets"] {
            let result = call_tool(
                params(
                    "vlasei",
                    json!({ "text": PRIVATE_USE_QUOTE, "format": format }),
                ),
                tools.clone(),
            )
            .await;
            let [text] = content_texts(&result).try_into().unwrap();
            assert!(!has_private_use(&text), "{format}");
            assert!(text.contains(r"\u{ED8A}\u{F0000}"), "{format}: {text}");
        }
        // A failure joins the diagnostics, which quote the source, with the
        // partial output. Both parts are escaped.
        for format in ["tree", "json"] {
            let result = call_tool(
                params(
                    "vlasei",
                    json!({ "text": "mi \u{ED8A} klama", "format": format }),
                ),
                tools.clone(),
            )
            .await;
            assert!(
                matches!(&result.payload, ToolPayload::Output(output) if output.status == ToolStatus::Failure),
                "{format}"
            );
            let [text] = content_texts(&result).try_into().unwrap();
            assert!(!has_private_use(&text), "{format}");
            assert!(text.contains(r"\u{ED8A}"), "{format}: {text}");
        }
        // A successful tool writes its warnings to stderr, and stderr goes out
        // as its own plain text item, before stdout. The warning quotes the source, so the
        // plain text item is escaped too.
        let result = call_tool(
            params(
                "vlasei",
                json!({ "text": ".an,iis. zoi gy \u{ED8A} gy", "format": "tree" }),
            ),
            tools.clone(),
        )
        .await;
        assert!(
            matches!(&result.payload, ToolPayload::Output(output)
                if output.status == ToolStatus::Success && !output.stderr.is_empty()),
            "the CgV warning goes to stderr of a successful run"
        );
        let [stderr, stdout] = content_texts(&result).try_into().unwrap();
        assert!(!has_private_use(&stdout), "{stdout}");
        assert!(!has_private_use(&stderr), "{stderr}");
        assert!(stderr.contains(r"\u{ED8A}"), "{stderr}");
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn zbalermorna_orthography_reaches_mcp_as_text_escapes() {
        let tools = services(crate::ServerPolicy::default());
        for (tool, format) in [
            ("gentufa", "tree"),
            ("gentufa", "brackets"),
            ("vlasei", "tree"),
        ] {
            let mut arguments =
                json!({ "text": "mi klama", "format": format, "orthography": "zbalermorna" });
            if tool == "gentufa" {
                arguments["show-defs"] = json!(false);
            }
            let result = call_tool(params(tool, arguments), tools.clone()).await;
            let texts = content_texts(&result);
            assert!(!texts.is_empty(), "{tool} {format}");
            assert!(
                texts.iter().all(|text| !has_private_use(text)),
                "{tool} {format}"
            );
            // `mi` starts with the Zbalermorna letter m.
            assert!(
                texts.iter().any(|text| text.contains(r"\u{ED87}")),
                "{tool} {format}: {texts:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn image_output_stays_unchanged() {
        use base64::Engine as _;
        let svg = "<svg><text>\u{ED8A}</text></svg>";
        let result = tool_output_result(ToolRenderedOutput {
            status: ToolStatus::Success,
            stdout: svg.as_bytes().to_vec(),
            stderr: String::new(),
            content_type: Some("image/svg+xml; charset=utf-8".to_owned()),
        });
        assert_eq!(result["content"][0]["text"], svg);
        let png = "\u{ED8A}".as_bytes().to_vec();
        let result = tool_output_result(ToolRenderedOutput {
            status: ToolStatus::Success,
            stdout: png.clone(),
            stderr: String::new(),
            content_type: Some("image/png".to_owned()),
        });
        assert_eq!(
            result["content"][0]["data"],
            base64::engine::general_purpose::STANDARD.encode(png)
        );
    }
}
