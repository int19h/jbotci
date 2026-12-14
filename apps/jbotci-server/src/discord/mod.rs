//! The Discord application: modules, the signed endpoint, and registration.
//!
//! Every interaction arrives at one URL. This module checks that Discord
//! really sent it, hands it to [`interaction::DiscordService`], and turns the
//! answer into an HTTP response. The command schema those interactions belong
//! to lives in [`schema`], and registering it is the one operation that
//! changes anything at Discord's end.

pub(crate) mod assemble;
pub(crate) mod codec;
pub(crate) mod components;
pub(crate) mod dedupe;
pub(crate) mod diagram;
pub(crate) mod interaction;
pub(crate) mod links;
pub(crate) mod locks;
pub(crate) mod modal;
pub(crate) mod operations;
pub(crate) mod present;
pub(crate) mod request;
pub(crate) mod schema;
pub(crate) mod transport;

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::Extension;
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, Response, StatusCode};
#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_ensures, invariant, new, requires};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde_json::{Value, json};

use jbotci_hex::{HexAlphabet, HexDecodeError};

use crate::AppState;
use interaction::DiscordService;
use request::Snowflake;
use transport::DiscordApi;

#[cfg(feature = "memory_probe")]
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[doc(hidden)]
pub struct DiscordProbeRequest {
    pub method: String,
    pub body: Vec<u8>,
}

#[cfg(feature = "memory_probe")]
#[invariant(true)]
#[derive(Debug)]
#[doc(hidden)]
pub struct DiscordMemoryProbe {
    pub usage: Option<crate::memory::MemoryUsage>,
    pub tool_status: String,
    pub requests: Vec<DiscordProbeRequest>,
}

#[cfg(feature = "memory_probe")]
#[requires(true)]
#[ensures(true)]
async fn finish_discord_probe(
    execution: Arc<crate::execution::ServerExecution>,
    tool_status: String,
) -> DiscordMemoryProbe {
    let samples = crate::execution::MemoryProbe::new(execution)
        .finish(std::time::Duration::from_secs(30))
        .await;
    let usage = match samples.as_slice() {
        [crate::execution::FinalSample::Finished(usage)] => Some(*usage),
        _ => None,
    };
    DiscordMemoryProbe {
        usage,
        tool_status,
        requests: Vec::new(),
    }
}

#[doc(hidden)]
#[cfg(feature = "memory_probe")]
#[requires(true)]
#[ensures(true)]
pub async fn measure_cukta_projection_for_probe(
    output: jbotci_cll::CuktaSearchOutput,
    budget: std::num::NonZeroUsize,
) -> DiscordMemoryProbe {
    let policy = crate::ServerPolicy::default().with_request_memory_bytes_for_probe(budget);
    let execution = crate::ServerExecution::new(policy);
    let mut output = Some(output);
    let tools = crate::ToolServices::with_worker_and_execution(Arc::clone(&execution), move || {
        move |envelope| match envelope.job {
            crate::EmbeddingJob::CuktaSearch { reply, .. } => {
                let _ = reply.send(Ok(output.take().unwrap()));
            }
            _ => panic!("the probe dispatches only Cukta meaning search"),
        }
    });
    let request = request::DiscordRequest::Cukta(request::CuktaRequest {
        query: Some(request::SourceText::new("water").unwrap()),
        options: request::CuktaOptions {
            mode: request::CuktaMode::Meaning,
            kinds: request::CuktaResultKindSet::empty(),
            page: request::PageNumber::first(),
        },
    });
    let completed = operations::run_request(
        request,
        operations::OperationContext {
            tools: &tools,
            deadline: tokio::time::Instant::now() + std::time::Duration::from_secs(3600),
            keepalive: None,
            attachment_size_limit: None,
        },
    )
    .await
    .unwrap();
    let tool_status = match completed.outcome {
        Ok(_) => "success".to_owned(),
        Err(operations::OperationError::Work(crate::work::WorkError::MemoryLimit { .. })) => {
            "memory_limit_exceeded".to_owned()
        }
        Err(error) => error.to_string(),
    };
    drop(completed.context);
    finish_discord_probe(execution, tool_status).await
}

#[doc(hidden)]
#[cfg(feature = "memory_probe")]
#[requires(true)]
#[ensures(true)]
pub async fn measure_private_note_for_probe(
    reason: String,
    policy: crate::ServerPolicy,
) -> DiscordMemoryProbe {
    DiscordService::measure_private_note_for_probe(reason, policy).await
}

#[doc(hidden)]
#[cfg(feature = "memory_probe")]
#[requires(true)]
#[ensures(true)]
pub async fn measure_gentufa_publication_for_probe(
    text: String,
    dialect: Option<String>,
    include_diagram: bool,
    policy: crate::ServerPolicy,
) -> DiscordMemoryProbe {
    let execution = crate::ServerExecution::new(policy);
    let tools = crate::ToolServices::with_execution(Arc::clone(&execution));
    let script = Arc::new(interaction::ProbeScript::default());
    let config = new!(interaction::DiscordConfig {
        public_key: "00".repeat(32),
        api_base: "http://127.0.0.1:9".to_owned(),
        public_base_url: "https://jbotci.app".to_owned(),
    });
    let api = transport::DiscordApi::with_limit(
        "http://127.0.0.1:9",
        jbotci_output::budget::ByteLimit::new(execution.policy.response_bytes)
            .expect("validated response limit"),
    )
    .with_script(script.clone());
    let service = interaction::DiscordService::new(config, tools.clone())
        .with_data(data! { api: api.clone() });
    let target = interaction::Target {
        application_id: request::Snowflake::parse("1").unwrap(),
        token: transport::InteractionToken::parse("probe-token").unwrap(),
    };
    let deadline = tokio::time::Instant::now() + execution.policy.deadline;
    let request = request::DiscordRequest::Gentufa(request::GentufaRequest {
        text: request::SourceText::new(&text).expect("probe text is within the source limit"),
        dialect: dialect.as_ref().map(|dialect| {
            request::SourceText::new(dialect).expect("fixture dialect is within the source limit")
        }),
        options: request::GentufaOptions {
            include_diagram,
            ..Default::default()
        },
    });
    let published = request::PublishedRequest {
        request: request.clone(),
        revision: request::Revision::INITIAL,
        initiator: request::Snowflake::parse("1").unwrap(),
        build_tag: request::BuildTag::current(),
    };
    let completed = operations::run_request(
        request,
        operations::OperationContext {
            tools: &tools,
            deadline,
            keepalive: None,
            attachment_size_limit: Some(transport::MAX_REQUEST_BYTES as u64),
        },
    )
    .await;
    let completed = match completed {
        Ok(completed) => completed,
        Err(error) => {
            return finish_discord_probe(execution, error.to_string()).await;
        }
    };
    let context = completed.context.clone();
    let cancellation = context.token();
    let limits = context.execution.policy.tool_limits();
    let admission = context.clone();
    let result = context
        .run_final_result(move || {
            let outcome = completed.outcome.map_err(|error| error.to_string())?;
            let rendered = present::render_with_limits(
                &outcome,
                &published.request,
                limits.render,
                &cancellation,
            )
            .map_err(|error| error.to_string())?;
            let tool_status = rendered.status.text.clone();
            let message = assemble::assemble_admitted(
                &rendered,
                &published,
                transport::MAX_REQUEST_BYTES,
                &api,
                admission.clone(),
            )
            .map_err(|error| error.to_string())?;
            Ok((tool_status, message))
        })
        .await;
    let tool_status = match result {
        Ok(Ok((status, message))) => {
            service
                .publish_first(
                    &target,
                    message
                        .wire
                        .as_ref()
                        .expect("admitted message has prepared delivery"),
                    message.delivery_deadline(deadline),
                    Some(message.delivery_keepalive(None)),
                )
                .await;
            status
        }
        Ok(Err(error)) => error,
        Err(error) => {
            service
                .publish_refusal(
                    &target,
                    crate::error::ServerErrorCode::from(&error),
                    deadline,
                    None,
                )
                .await;
            crate::error::ServerErrorCode::from(&error)
                .as_str()
                .to_owned()
        }
    };
    drop(completed.context);
    drop(context);
    let mut probe = finish_discord_probe(execution, tool_status).await;
    probe.requests = script.requests();
    probe
}

const DISCORD_SIGNATURE_HEADER: &str = "x-signature-ed25519";
const DISCORD_TIMESTAMP_HEADER: &str = "x-signature-timestamp";
pub(crate) const DEFAULT_PUBLIC_BASE_URL: &str = "https://jbotci.app";
pub(crate) const DEFAULT_DISCORD_API_BASE: &str = "https://discord.com/api/v10";
pub(crate) const DISCORD_PUBLIC_KEY_ENV: &str = "DISCORD_PUBLIC_KEY";

pub(crate) const DISCORD_PUBLIC_BASE_URL_ENV: &str = "JBOTCI_PUBLIC_BASE_URL";
const DISCORD_APPLICATION_ID_ENV: &str = "DISCORD_APPLICATION_ID";
const DISCORD_BOT_TOKEN_ENV: &str = "DISCORD_BOT_TOKEN";

/// The interaction endpoint. A request Discord did not sign is refused before
/// anything is parsed, as Discord's own verification check requires.
#[requires(true)]
#[ensures(true)]
pub(crate) async fn discord_post(
    Extension(state): Extension<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response<Body> {
    let Some(service) = state.discord_service() else {
        return plain_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "This deployment has no Discord application configured.",
        );
    };
    if let Err(error) = verify_discord_signature(service.public_key(), &headers, &body) {
        return plain_response(StatusCode::UNAUTHORIZED, &error);
    }
    let Ok(value) = serde_json::from_slice::<Value>(&body) else {
        return plain_response(StatusCode::BAD_REQUEST, "Malformed interaction payload.");
    };
    json_response(StatusCode::OK, service.handle(&value).await.to_json())
}

/// The command schema this build registers.
#[requires(true)]
#[ensures(ret.get("name").and_then(Value::as_str) == Some("jbotci"))]
pub fn discord_command_registration() -> Value {
    schema::registration_payload()
}

/// Replace the application's commands with this build's schema. `guild` scopes
/// the registration to one guild, which is how a change is tried before it
/// reaches everyone; `dry_run` prints what would be sent and calls nothing.
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub fn register_discord_commands_from_env(
    guild: Option<&str>,
    dry_run: bool,
) -> anyhow::Result<()> {
    let application_id = required_env(DISCORD_APPLICATION_ID_ENV)?;
    if !discord_snowflake_is_valid(&application_id) {
        anyhow::bail!("{DISCORD_APPLICATION_ID_ENV} must be a Discord snowflake");
    }
    let application_id = Snowflake::parse(&application_id)
        .map_err(|error| anyhow::anyhow!("{DISCORD_APPLICATION_ID_ENV}: {error}"))?;
    let guild = guild
        .map(|guild| Snowflake::parse(guild).map_err(|error| anyhow::anyhow!("--guild: {error}")))
        .transpose()?;
    let payload = discord_command_registration();
    if dry_run {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "application_id": application_id.as_str(),
                "guild_id": guild.as_ref().map(Snowflake::as_str),
                "commands": [payload],
            }))
            .map_err(|error| anyhow::anyhow!("could not render the registration: {error}"))?
        );
        return Ok(());
    }
    let bot_token = required_env(DISCORD_BOT_TOKEN_ENV)?;
    if !discord_authorization_token_is_valid(&bot_token) {
        anyhow::bail!("{DISCORD_BOT_TOKEN_ENV} must be non-empty visible ASCII without spaces");
    }
    let api = DiscordApi::new(&discord_api_base());
    api.overwrite_commands(&application_id, guild.as_ref(), &bot_token, &payload)
        .map(|_| ())
        .map_err(|error| anyhow::anyhow!("registering the jbotci command: {error}"))
}

#[requires(name.starts_with("DISCORD_"))]
#[ensures(ret.as_ref().is_ok_and(|value| !value.trim().is_empty()) || ret.is_err())]
fn required_env(name: &str) -> anyhow::Result<String> {
    let value = std::env::var(name).map_err(|_| anyhow::anyhow!("{name} is required"))?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        anyhow::bail!("{name} must not be empty");
    }
    Ok(trimmed.to_owned())
}

/// The Discord application this deployment answers for, when it is configured.
#[requires(true)]
#[ensures(true)]
pub(crate) fn configured_service(tools: crate::ToolServices) -> Option<Arc<DiscordService>> {
    let public_key = std::env::var(DISCORD_PUBLIC_KEY_ENV)
        .ok()
        .map(|key| key.trim().to_owned())
        .filter(|key| !key.is_empty())?;
    let config = new!(interaction::DiscordConfig {
        public_key,
        api_base: discord_api_base(),
        public_base_url: public_base_url(),
    });
    Some(Arc::new(DiscordService::new(config, tools)))
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn public_base_url() -> String {
    std::env::var(DISCORD_PUBLIC_BASE_URL_ENV)
        .ok()
        .map(|url| url.trim().trim_end_matches('/').to_owned())
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| DEFAULT_PUBLIC_BASE_URL.to_owned())
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn verify_discord_signature(
    public_key: &str,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<(), String> {
    let signature = header_str(headers, DISCORD_SIGNATURE_HEADER)
        .ok_or_else(|| "Missing X-Signature-Ed25519 header.".to_owned())?;
    let timestamp = header_str(headers, DISCORD_TIMESTAMP_HEADER)
        .ok_or_else(|| "Missing X-Signature-Timestamp header.".to_owned())?;
    let key_bytes = decode_hex_fixed::<32>(public_key)
        .map_err(|error| format!("Invalid Discord public key: {error}"))?;
    let signature_bytes = decode_hex_fixed::<64>(&signature)
        .map_err(|error| format!("Invalid Discord signature: {error}"))?;
    let key = VerifyingKey::from_bytes(&key_bytes)
        .map_err(|error| format!("Invalid Discord public key: {error}"))?;
    let signature = Signature::from_bytes(&signature_bytes);
    let mut signed = Vec::with_capacity(timestamp.len() + body.len());
    signed.extend_from_slice(timestamp.as_bytes());
    signed.extend_from_slice(body);
    key.verify(&signed, &signature)
        .map_err(|_| "invalid request signature".to_owned())
}

#[requires(true)]
#[ensures(true)]
fn header_str(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

#[requires(true)]
#[ensures(ret.is_err() || input.len() == N * 2)]
#[expensive_ensures(ret.is_err() || input.bytes().all(|byte| byte.is_ascii_hexdigit()))]
fn decode_hex_fixed<const N: usize>(input: &str) -> Result<[u8; N], String> {
    jbotci_hex::decode_hex_array(input.as_bytes(), HexAlphabet::Mixed).map_err(
        |error| match error {
            HexDecodeError::Length => format!("expected {} hex characters", N * 2),
            HexDecodeError::Encoding => "invalid hexadecimal".to_owned(),
        },
    )
}

/// A Discord id: decimal digits, and short enough to be one.
#[requires(true)]
#[ensures(ret -> !value.is_empty())]
fn discord_snowflake_is_valid(value: &str) -> bool {
    !value.is_empty() && value.len() <= 20 && value.bytes().all(|byte| byte.is_ascii_digit())
}

/// A bot token, as far as an HTTP header is concerned.
#[requires(true)]
#[ensures(ret -> !value.trim().is_empty())]
fn discord_authorization_token_is_valid(value: &str) -> bool {
    !value.trim().is_empty() && value.bytes().all(|byte| byte.is_ascii_graphic())
}

#[requires(true)]
#[ensures(true)]
fn json_response(status: StatusCode, value: Value) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "application/json")
        .body(Body::from(value.to_string()))
        .expect("Discord JSON response builder is valid")
}

#[requires(true)]
#[ensures(true)]
fn plain_response(status: StatusCode, text: &str) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Body::from(text.to_owned()))
        .expect("Discord plain response builder is valid")
}

#[requires(true)]
#[ensures(!ret.trim().is_empty())]
fn discord_api_base() -> String {
    std::env::var("DISCORD_API_BASE")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_DISCORD_API_BASE.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(unused_imports)]
    use bityzba::{ensures, requires};

    #[requires(text.len() != N * 2)]
    #[ensures(true)]
    fn assert_length<const N: usize>(text: &str) {
        let error = decode_hex_fixed::<N>(text).unwrap_err();
        assert!(
            error.contains(&format!("expected {} hex characters", N * 2)),
            "{text:?} -> {error}"
        );
    }

    #[requires(text.len() == N * 2)]
    #[ensures(true)]
    fn assert_encoding<const N: usize>(text: &str) {
        let error = decode_hex_fixed::<N>(text).unwrap_err();
        assert!(error.contains("invalid hexadecimal"), "{text:?} -> {error}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn signature_hex_rejects_loose_spellings_and_keeps_both_cases() {
        for text in ["a", "abc", "aa\n", "\u{0660}0", "\u{FF10}\u{FF10}"] {
            assert_length::<1>(text);
        }
        for text in ["+a", "-a", "g0", " a", "a ", "\t0", "\u{0660}"] {
            assert_encoding::<1>(text);
        }
        assert_encoding::<2>("0\u{FF10}");
        assert_eq!(decode_hex_fixed::<1>("0a").unwrap(), [0x0a]);
        assert_eq!(decode_hex_fixed::<1>("0A").unwrap(), [0x0a]);
        assert_eq!(decode_hex_fixed::<2>("00ff").unwrap(), [0x00, 0xff]);
        assert_eq!(decode_hex_fixed::<2>("00FF").unwrap(), [0x00, 0xff]);
        let wide_sign = format!("+a{}", "00".repeat(31));
        assert_eq!(wide_sign.len(), 64);
        assert_encoding::<32>(&wide_sign);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_signed_header_with_a_plus_fails_before_verification() {
        let mut headers = HeaderMap::new();
        let signature = format!("+a{}", "00".repeat(63));
        headers.insert(
            DISCORD_SIGNATURE_HEADER,
            signature
                .parse()
                .expect("header characters are visible ASCII"),
        );
        headers.insert(
            DISCORD_TIMESTAMP_HEADER,
            "1".parse().expect("a digit is a valid header"),
        );
        let error = verify_discord_signature(&"ab".repeat(32), &headers, b"{}").unwrap_err();
        assert!(
            error.contains("Invalid Discord signature"),
            "unexpected error: {error}"
        );
        assert!(
            error.contains("invalid hexadecimal"),
            "unexpected error: {error}"
        );
    }
}
