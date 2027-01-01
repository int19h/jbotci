//! Discord REST transport for interaction follow-ups and registration.
//!
//! Everything here is blocking (ureq) and is only ever called from the
//! blocking pool through the work governor, never on a Tokio worker.
//!
//! Failures are classified by what Discord may have done: [`TransportError::NotSent`]
//! and [`TransportError::Rejected`] mean the message is known unchanged;
//! [`TransportError::Ambiguous`] means the request may have been applied and
//! the caller must re-read the message before deciding anything.

use jbotci_output::budget::{ByteLimit, OutputBudget};
use std::fmt;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires, try_new};
use serde_json::{Value, json};

use super::components::{FLAG_EPHEMERAL, MessagePayload, payload_fingerprint};
use super::request::Snowflake;

// ureq measures these phase limits in real time. Deadline tests use a
// scripted sender and advance the Tokio deadline instead.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
const RECEIVE_TIMEOUT: Duration = Duration::from_secs(15);
/// The longest any one call may take when its caller states no deadline of
/// its own. Every interaction call states one, so this bounds only the
/// registration path.
const GLOBAL_TIMEOUT: Duration = Duration::from_secs(30);
/// Discord's documented request ceiling; uploads are bounded well below it.
pub(crate) const MAX_REQUEST_BYTES: usize = 25 * 1024 * 1024;
/// What every text file this application uploads is declared as.
pub(crate) const TEXT_CONTENT_TYPE: &str = "text/plain; charset=utf-8";

static MULTIPART_COUNTER: AtomicU64 = AtomicU64::new(0);

/// The continuation token of one interaction. Discord tokens are opaque
/// URL-safe strings; the check keeps them out of path injection.
#[invariant(!value.is_empty() && value.len() <= 1024 && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-' || byte == b'.'))]
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct InteractionToken {
    value: String,
}

impl InteractionToken {
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|token| token.as_str() == value) || ret.is_err())]
    pub(crate) fn parse(value: &str) -> Result<Self, InvalidInteractionToken> {
        try_new!(InteractionToken {
            value: value.to_owned()
        })
        .map_err(|_| InvalidInteractionToken)
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub(crate) fn as_str(&self) -> &str {
        &self.value
    }
}

/// Tokens never appear in logs or error text.
impl fmt::Debug for InteractionToken {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("InteractionToken(<redacted>)")
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InvalidInteractionToken;

impl fmt::Display for InvalidInteractionToken {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("interaction token is not URL-safe")
    }
}

/// How a Discord request failed, in terms of what the caller may assume.
#[invariant(::NotSent { .. } => true)]
#[invariant(::Rejected { .. } => true)]
#[invariant(::Ambiguous { .. } => true)]
#[invariant(::BadResponse { .. } => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TransportError {
    /// Discord never received the request; nothing changed.
    NotSent { reason: String },
    /// Discord answered with an error status; nothing changed.
    Rejected { status: u16, body: String },
    /// The request was (possibly) delivered but no verdict arrived; the
    /// message may or may not have been updated.
    Ambiguous { reason: String },
    /// A response arrived but could not be understood.
    BadResponse { reason: String },
}

impl TransportError {
    /// Whether the request may have taken effect.
    #[requires(true)]
    #[ensures(ret == matches!(self, Self::Ambiguous { .. } | Self::BadResponse { .. }))]
    pub(crate) fn may_have_applied(&self) -> bool {
        matches!(self, Self::Ambiguous { .. } | Self::BadResponse { .. })
    }
}

impl fmt::Display for TransportError {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSent { reason } => write!(formatter, "Discord was not reachable ({reason})"),
            Self::Rejected { status, body } => {
                write!(
                    formatter,
                    "Discord rejected the request (HTTP {status}: {body})"
                )
            }
            Self::Ambiguous { reason } => {
                write!(formatter, "no confirmation from Discord ({reason})")
            }
            Self::BadResponse { reason } => {
                write!(formatter, "unexpected Discord response ({reason})")
            }
        }
    }
}

impl std::error::Error for TransportError {}

/// Classify a ureq failure. Anything after the request may have left the
/// process is ambiguous; only resolution/connect-stage failures and explicit
/// rejections are known to have changed nothing.
#[requires(true)]
#[ensures(true)]
fn classify(error: ureq::Error) -> TransportError {
    use ureq::Timeout;
    match error {
        ureq::Error::Timeout(Timeout::Resolve) | ureq::Error::Timeout(Timeout::Connect) => {
            TransportError::NotSent {
                reason: "connection timed out".to_owned(),
            }
        }
        ureq::Error::Timeout(timeout) => TransportError::Ambiguous {
            reason: format!("timed out ({timeout:?})"),
        },
        ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        | ureq::Error::BadUri(_)
        | ureq::Error::Http(_)
        | ureq::Error::InvalidProxyUrl
        | ureq::Error::BodyExceedsLimit(_) => TransportError::NotSent {
            reason: describe(&error),
        },
        ureq::Error::Io(io) if io.kind() == std::io::ErrorKind::ConnectionRefused => {
            TransportError::NotSent {
                reason: format!("I/O {}", io.kind()),
            }
        }
        ureq::Error::StatusCode(status) => TransportError::Rejected {
            status,
            body: String::new(),
        },
        other => TransportError::Ambiguous {
            reason: describe(&other),
        },
    }
}

/// A fixed description of a ureq failure. The library's `Display` output can
/// embed the request URL, which for interaction follow-ups contains the
/// token, so reasons are built from the variant alone.
#[requires(true)]
#[ensures(!ret.is_empty())]
fn describe(error: &ureq::Error) -> String {
    match error {
        ureq::Error::StatusCode(status) => format!("HTTP {status}"),
        ureq::Error::Http(_) => "invalid request headers".to_owned(),
        ureq::Error::BadUri(_) => "invalid request URL".to_owned(),
        ureq::Error::Protocol(_) => "HTTP protocol error".to_owned(),
        ureq::Error::Io(io) => format!("I/O {}", io.kind()),
        ureq::Error::Timeout(timeout) => format!("timed out ({timeout:?})"),
        ureq::Error::HostNotFound => "host not found".to_owned(),
        ureq::Error::RedirectFailed => "unexpected redirect".to_owned(),
        ureq::Error::InvalidProxyUrl => "invalid proxy configuration".to_owned(),
        ureq::Error::ConnectionFailed => "connection failed".to_owned(),
        ureq::Error::BodyExceedsLimit(_) => "request body exceeded its declared length".to_owned(),
        _ => "transport error".to_owned(),
    }
}

/// Whether the call changes Discord state. A server error after a mutating
/// request proves nothing about whether the change was committed.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CallKind {
    ReadOnly,
    Mutating,
}

/// Longest slice of a Discord error body kept in an error value.
const MAX_ERROR_BODY_CHARS: usize = 512;

/// The response side of a Discord call once a status arrived.
#[requires(true)]
#[ensures(true)]
fn read_json_response(
    mut response: ureq::http::Response<ureq::Body>,
    kind: CallKind,
) -> Result<Value, TransportError> {
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .with_config()
        .limit(4 * 1024 * 1024)
        .read_to_string()
        .map_err(|error| TransportError::BadResponse {
            reason: format!("could not read the response body ({})", describe(&error)),
        })?;
    if !(200..300).contains(&status) {
        if kind == CallKind::Mutating && status >= 500 {
            return Err(TransportError::Ambiguous {
                reason: format!("Discord answered HTTP {status} after the request was sent"),
            });
        }
        let body = body.chars().take(MAX_ERROR_BODY_CHARS).collect();
        return Err(TransportError::Rejected { status, body });
    }
    if body.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&body).map_err(|error| TransportError::BadResponse {
        reason: format!("response is not JSON: {error}"),
    })
}

/// A multipart/form-data body carrying `payload_json` plus `files[n]` parts.
#[invariant(!boundary.is_empty() && boundary.is_ascii())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MultipartBody {
    pub(crate) boundary: String,
    pub(crate) bytes: Vec<u8>,
}

#[invariant(!content_type.is_empty() && !bytes.is_empty())]
#[cfg_attr(test, invariant(payload_json.is_some() == content_type.starts_with("multipart/")))]
#[derive(Debug, Clone)]
pub(crate) struct PreparedDiscordBody {
    content_type: String,
    fingerprint: Vec<String>,
    payload_json: Option<Vec<u8>>,
    bytes: Vec<u8>,
}

impl PreparedDiscordBody {
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|body| body.bytes.len() <= limit.get()) || ret.is_err())]
    pub(crate) fn build_with_limit(
        payload: &MessagePayload,
        limit: ByteLimit,
    ) -> std::io::Result<Self> {
        let json = payload.encode_with_limit(limit)?;
        let uploads = payload.uploads();
        if uploads.is_empty() {
            return Ok(new!(PreparedDiscordBody {
                content_type: "application/json".to_owned(),
                fingerprint: payload_fingerprint(payload),
                payload_json: None,
                bytes: json,
            }));
        }
        let parts = uploads
            .iter()
            .map(|(index, name, content_type, bytes)| {
                (*index, name.as_str(), *content_type, *bytes)
            })
            .collect::<Vec<_>>();
        let body = MultipartBody::build_with_limit(&json, &parts, limit)?;
        let content_type = body.content_type();
        let bytes = body.into_data().bytes;
        #[cfg(test)]
        let payload_json = Some(json);
        #[cfg(not(test))]
        let payload_json = None;
        Ok(new!(PreparedDiscordBody {
            content_type,
            fingerprint: payload_fingerprint(payload),
            payload_json,
            bytes,
        }))
    }

    #[requires(!content.trim().is_empty())]
    #[ensures(ret.as_ref().is_ok_and(|body| body.bytes.len() <= limit.get()) || ret.is_err())]
    pub(crate) fn build_ephemeral_with_limit(
        content: &str,
        detail: Option<(&str, &[u8])>,
        limit: ByteLimit,
    ) -> std::io::Result<Self> {
        let payload = jbotci_output::budget::bounded_json(
            &json!({
                "content": content,
                "flags": FLAG_EPHEMERAL,
                "allowed_mentions": { "parse": [] },
                "attachments": detail
                    .map(|(name, _)| json!([{ "id": 0, "filename": name }]))
                    .unwrap_or_else(|| json!([])),
            }),
            limit,
        )?;
        let Some((name, bytes)) = detail else {
            return Ok(new!(PreparedDiscordBody {
                content_type: "application/json".to_owned(),
                fingerprint: Vec::new(),
                payload_json: None,
                bytes: payload,
            }));
        };
        let body = MultipartBody::build_with_limit(
            payload.as_slice(),
            &[(0, name, TEXT_CONTENT_TYPE, bytes)],
            limit,
        )?;
        let content_type = body.content_type();
        let bytes = body.into_data().bytes;
        #[cfg(test)]
        let payload_json = Some(payload);
        #[cfg(not(test))]
        let payload_json = None;
        Ok(new!(PreparedDiscordBody {
            content_type,
            fingerprint: Vec::new(),
            payload_json,
            bytes,
        }))
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn payload_json(&self) -> &[u8] {
        self.payload_json.as_deref().unwrap_or(&self.bytes)
    }

    #[cfg(not(test))]
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn payload_json(&self) -> &[u8] {
        &self.bytes
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn fingerprint(&self) -> &[String] {
        &self.fingerprint
    }
}

#[invariant(body.as_ref().err().is_none_or(|error| matches!(error, TransportError::NotSent { .. })))]
#[derive(Debug, Clone)]
pub(crate) struct PreparedDelivery {
    body: Result<PreparedDiscordBody, TransportError>,
}

impl PreparedDelivery {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn fingerprint(&self) -> &[String] {
        self.body
            .as_ref()
            .expect("an ambiguous write had a prepared body")
            .fingerprint()
    }
}

/// The boundary text for one multipart body.
///
/// Every field has a fixed width, so every boundary has the same length. The
/// body size then does not depend on the counter or the clock, and a body
/// that fits a limit once fits it again. RFC 2046 allows at most 70
/// characters.
#[requires(true)]
#[ensures(ret.len() == MULTIPART_BOUNDARY_LEN && ret.len() <= 70 && ret.is_ascii())]
fn multipart_boundary(process: u32, counter: u64, nanos: u64, attempt: u32) -> String {
    format!("----jbotci{process:08x}{counter:016x}{nanos:016x}{attempt:08x}")
}

/// The length of every boundary from [`multipart_boundary`].
const MULTIPART_BOUNDARY_LEN: usize = "----jbotci".len() + 8 + 16 + 16 + 8;

impl MultipartBody {
    /// Build the body. The boundary is regenerated until it occurs in no part,
    /// so arbitrary upload bytes can never terminate the form early.
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|body| body.bytes.ends_with(b"--\r\n")) || ret.is_err())]
    pub(crate) fn build_with_limit(
        payload_json: &[u8],
        uploads: &[(usize, &str, &str, &[u8])],
        limit: ByteLimit,
    ) -> std::io::Result<Self> {
        let mut attempt = 0u32;
        loop {
            let counter = MULTIPART_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX))
                .unwrap_or(0);
            let boundary = multipart_boundary(std::process::id(), counter, nanos, attempt);
            let collides = payload_json
                .windows(boundary.len())
                .any(|window| window == boundary.as_bytes())
                || uploads.iter().any(|(_, name, content_type, bytes)| {
                    name.contains(&boundary)
                        || content_type.contains(&boundary)
                        || bytes
                            .windows(boundary.len())
                            .any(|window| window == boundary.as_bytes())
                });
            if collides {
                attempt += 1;
                continue;
            }
            let bytes = Self::encode_parts(&boundary, payload_json, uploads, limit)?;
            return Ok(new!(MultipartBody { boundary, bytes }));
        }
    }

    #[requires(!boundary.is_empty())]
    #[ensures(ret.as_ref().is_ok_and(|bytes| bytes.len() <= limit.get()) || ret.is_err())]
    fn encode_parts(
        boundary: &str,
        payload_json: &[u8],
        uploads: &[(usize, &str, &str, &[u8])],
        limit: ByteLimit,
    ) -> std::io::Result<Vec<u8>> {
        let mut bytes = OutputBudget::new(limit).writer();
        write!(bytes, "--{boundary}\r\n")?;
        bytes.write_all(
    b"Content-Disposition: form-data; name=\"payload_json\"\r\nContent-Type: application/json\r\n\r\n",
)?;
        bytes.write_all(payload_json)?;
        bytes.write_all(b"\r\n")?;
        for (index, name, content_type, data) in uploads {
            write!(bytes, "--{boundary}\r\n")?;
            write!(
                bytes,
                "Content-Disposition: form-data; name=\"files[{index}]\"; filename=\"{name}\"\r\nContent-Type: {content_type}\r\n\r\n"
            )?;
            bytes.write_all(data)?;
            bytes.write_all(b"\r\n")?;
        }
        write!(bytes, "--{boundary}--\r\n")?;
        Ok(bytes.into_bytes())
    }

    #[requires(true)]
    #[ensures(ret.starts_with("multipart/form-data; boundary="))]
    pub(crate) fn content_type(&self) -> String {
        format!("multipart/form-data; boundary={}", self.boundary)
    }
}

#[cfg(any(test, feature = "memory_probe"))]
#[bityzba::contract_trait]
pub(super) trait DiscordScript: fmt::Debug + Send + Sync {
    #[requires(!timeout.is_zero())]
    #[ensures(true)]
    fn send(
        &self,
        method: ureq::http::Method,
        timeout: Duration,
        bytes: &[u8],
    ) -> ureq::http::Response<ureq::Body>;
}

#[invariant(true)]
#[derive(Debug, Clone)]
struct DiscordSender {
    agent: ureq::Agent,
    #[cfg(any(test, feature = "memory_probe"))]
    script: Option<std::sync::Arc<dyn DiscordScript>>,
}

impl DiscordSender {
    #[requires(!timeout.is_zero())]
    #[ensures(true)]
    fn execute(
        &self,
        #[cfg_attr(not(any(test, feature = "memory_probe")), allow(unused_variables))]
        method: ureq::http::Method,
        timeout: Duration,
        #[cfg_attr(not(any(test, feature = "memory_probe")), allow(unused_variables))]
        json: &[u8],
        send: impl FnOnce(&ureq::Agent) -> Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<ureq::http::Response<ureq::Body>, TransportError> {
        #[cfg(any(test, feature = "memory_probe"))]
        if let Some(script) = &self.script {
            return Ok(script.send(method, timeout, json));
        }
        send(&self.agent).map_err(classify)
    }
}

/// Blocking Discord API client bound to one API base URL.
#[invariant(!base_url.is_empty() && !base_url.ends_with('/'))]
#[invariant(response_limit.get() <= MAX_REQUEST_BYTES)]
#[derive(Debug, Clone)]
pub(crate) struct DiscordApi {
    base_url: String,
    sender: DiscordSender,
    response_limit: ByteLimit,
}

impl DiscordApi {
    #[requires(!base_url.trim().is_empty())]
    #[ensures(true)]
    pub(crate) fn new(base_url: &str) -> Self {
        Self::with_limit(
            base_url,
            ByteLimit::new(MAX_REQUEST_BYTES).expect("positive Discord request limit"),
        )
    }

    #[requires(!base_url.trim().is_empty())]
    #[ensures(true)]
    pub(crate) fn with_limit(base_url: &str, response_limit: ByteLimit) -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_send_request(Some(SEND_TIMEOUT))
            .timeout_send_body(Some(SEND_TIMEOUT))
            .timeout_recv_response(Some(RECEIVE_TIMEOUT))
            .timeout_recv_body(Some(RECEIVE_TIMEOUT))
            .timeout_global(Some(GLOBAL_TIMEOUT))
            .max_redirects(0)
            .build()
            .into();
        new!(DiscordApi {
            base_url: base_url.trim().trim_end_matches('/').to_owned(),
            sender: DiscordSender {
                agent,
                #[cfg(any(test, feature = "memory_probe"))]
                script: None,
            },
            response_limit: ByteLimit::new(response_limit.get().min(MAX_REQUEST_BYTES))
                .expect("positive request limit"),
        })
    }

    #[cfg(any(test, feature = "memory_probe"))]
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn with_script(self, script: std::sync::Arc<dyn DiscordScript>) -> Self {
        let sender = DiscordSender {
            agent: self.sender.agent.clone(),
            script: Some(script),
        };
        self.with_data(data! { sender: sender })
    }

    #[requires(true)]
    #[ensures(ret.starts_with(&self.base_url))]
    fn original_message_url(&self, application_id: &Snowflake, token: &InteractionToken) -> String {
        format!(
            "{}/webhooks/{}/{}/messages/@original",
            self.base_url,
            application_id,
            token.as_str()
        )
    }

    /// `GET /webhooks/{app}/{token}/messages/@original`: the message the
    /// interaction belongs to, as Discord currently has it. `timeout` is what
    /// is left of the caller's own deadline, so a call cannot outlive the
    /// interaction it belongs to.
    #[requires(!timeout.is_zero())]
    #[ensures(true)]
    pub(crate) fn get_original(
        &self,
        application_id: &Snowflake,
        token: &InteractionToken,
        timeout: Duration,
    ) -> Result<Value, TransportError> {
        let url = self.original_message_url(application_id, token);
        let response = self
            .sender
            .execute(ureq::http::Method::GET, timeout, &[], |agent| {
                agent
                    .get(&url)
                    .config()
                    .timeout_global(Some(timeout))
                    .build()
                    .call()
            })?;
        read_json_response(response, CallKind::ReadOnly)
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn prepare_message(&self, payload: &MessagePayload) -> PreparedDelivery {
        new!(PreparedDelivery {
            body: PreparedDiscordBody::build_with_limit(payload, self.response_limit)
                .map_err(output_rejected),
        })
    }

    #[requires(!content.trim().is_empty())]
    #[ensures(true)]
    pub(crate) fn prepare_followup(
        &self,
        content: &str,
        detail: Option<(&str, &[u8])>,
    ) -> PreparedDelivery {
        new!(PreparedDelivery {
            body: PreparedDiscordBody::build_ephemeral_with_limit(
                content,
                detail,
                self.response_limit,
            )
            .map_err(output_rejected),
        })
    }

    /// `PATCH /webhooks/{app}/{token}/messages/@original` with the full
    /// payload; multipart when files are uploaded. Returns the edited message.
    #[requires(!timeout.is_zero())]
    #[ensures(true)]
    pub(crate) fn edit_original(
        &self,
        application_id: &Snowflake,
        token: &InteractionToken,
        payload: &MessagePayload,
        timeout: Duration,
    ) -> Result<Value, TransportError> {
        let body = self.prepare_message(payload);
        self.edit_original_prepared(application_id, token, &body, timeout)
    }

    #[requires(!timeout.is_zero())]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.may_have_applied() || body.body.is_ok()))]
    pub(crate) fn edit_original_prepared(
        &self,
        application_id: &Snowflake,
        token: &InteractionToken,
        body: &PreparedDelivery,
        timeout: Duration,
    ) -> Result<Value, TransportError> {
        let body = body.body.as_ref().map_err(Clone::clone)?;
        let url = self.original_message_url(application_id, token);
        let response = self.sender.execute(
            ureq::http::Method::PATCH,
            timeout,
            body.payload_json(),
            |agent| {
                agent
                    .patch(&url)
                    .config()
                    .timeout_global(Some(timeout))
                    .build()
                    .header("content-type", &body.content_type)
                    .send(body.bytes.as_slice())
            },
        )?;
        read_json_response(response, CallKind::Mutating)
    }

    /// Reserve only the bytes of the two fixed error envelopes.
    #[requires(true)]
    #[ensures(true)]
    fn for_refusal(&self, code: crate::error::ServerErrorCode) -> Self {
        let unlimited = ByteLimit::new(usize::MAX).expect("positive counting limit");
        let original = MessagePayload::refusal(code)
            .encode_with_limit(unlimited)
            .expect("fixed refusal JSON")
            .len();
        let followup = jbotci_output::budget::bounded_json_size(
            &json!({
                "content": crate::failure::message(code), "flags": FLAG_EPHEMERAL,
                "allowed_mentions": { "parse": [] }, "attachments": [],
            }),
            unlimited,
        )
        .expect("fixed follow-up JSON");
        self.clone().with_data(data! { response_limit: ByteLimit::new(self.response_limit.get().max(original).max(followup)).expect("positive reserved limit") })
    }

    #[requires(!timeout.is_zero())]
    #[ensures(true)]
    pub(crate) fn edit_original_refusal(
        &self,
        application_id: &Snowflake,
        token: &InteractionToken,
        code: crate::error::ServerErrorCode,
        timeout: Duration,
    ) -> Result<Value, TransportError> {
        self.for_refusal(code).edit_original(
            application_id,
            token,
            &MessagePayload::refusal(code),
            timeout,
        )
    }

    #[requires(!timeout.is_zero())]
    #[ensures(true)]
    pub(crate) fn create_refusal_followup(
        &self,
        application_id: &Snowflake,
        token: &InteractionToken,
        code: crate::error::ServerErrorCode,
        timeout: Duration,
    ) -> Result<(), TransportError> {
        self.for_refusal(code).create_ephemeral_followup(
            application_id,
            token,
            &crate::failure::message(code),
            None,
            timeout,
        )
    }

    /// `POST /webhooks/{app}/{token}`: a private follow-up to the acting user.
    #[requires(!content.trim().is_empty())]
    #[requires(!timeout.is_zero())]
    #[ensures(true)]
    pub(crate) fn create_ephemeral_followup(
        &self,
        application_id: &Snowflake,
        token: &InteractionToken,
        content: &str,
        detail: Option<(&str, &[u8])>,
        timeout: Duration,
    ) -> Result<(), TransportError> {
        let body = self.prepare_followup(content, detail);
        self.create_ephemeral_followup_prepared(application_id, token, &body, timeout)
    }

    #[requires(!timeout.is_zero())]
    #[ensures(true)]
    pub(crate) fn create_ephemeral_followup_prepared(
        &self,
        application_id: &Snowflake,
        token: &InteractionToken,
        body: &PreparedDelivery,
        timeout: Duration,
    ) -> Result<(), TransportError> {
        let body = body.body.as_ref().map_err(Clone::clone)?;
        let url = format!(
            "{}/webhooks/{}/{}",
            self.base_url,
            application_id,
            token.as_str()
        );
        let response = self.sender.execute(
            ureq::http::Method::POST,
            timeout,
            body.payload_json(),
            |agent| {
                agent
                    .post(&url)
                    .config()
                    .timeout_global(Some(timeout))
                    .build()
                    .header("content-type", &body.content_type)
                    .send(body.bytes.as_slice())
            },
        )?;
        read_json_response(response, CallKind::Mutating).map(|_| ())
    }

    /// Download an attachment from a URL Discord supplied in this interaction,
    /// bounded by `byte_cap` and `timeout` (which also covers body transfer).
    #[requires(byte_cap > 0)]
    #[requires(!timeout.is_zero())]
    #[ensures(ret.as_ref().is_ok_and(|bytes| bytes.len() <= byte_cap) || ret.is_err())]
    pub(crate) fn fetch_attachment(
        &self,
        url: &str,
        byte_cap: usize,
        timeout: Duration,
    ) -> Result<Vec<u8>, TransportError> {
        let mut response = self
            .sender
            .execute(ureq::http::Method::GET, timeout, &[], |agent| {
                agent
                    .get(url)
                    .config()
                    .timeout_global(Some(timeout))
                    .build()
                    .call()
            })?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(TransportError::Rejected {
                status,
                body: String::new(),
            });
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(byte_cap as u64 + 1)
            .read_to_vec()
            .map_err(|error| TransportError::BadResponse {
                reason: format!("could not read the attachment ({})", describe(&error)),
            })?;
        if bytes.len() > byte_cap {
            return Err(TransportError::BadResponse {
                reason: format!("attachment exceeds {byte_cap} bytes"),
            });
        }
        Ok(bytes)
    }

    /// `PUT /applications/{app}/commands` (or the guild variant): bulk
    /// overwrite the application's commands with `payload`.
    #[requires(!bot_token.trim().is_empty())]
    #[ensures(true)]
    pub(crate) fn overwrite_commands(
        &self,
        application_id: &Snowflake,
        guild_id: Option<&Snowflake>,
        bot_token: &str,
        payload: &Value,
    ) -> Result<Value, TransportError> {
        let url = match guild_id {
            Some(guild) => format!(
                "{}/applications/{}/guilds/{}/commands",
                self.base_url, application_id, guild
            ),
            None => format!("{}/applications/{}/commands", self.base_url, application_id),
        };
        let body = json!([payload]).to_string();
        let response = self
            .sender
            .agent
            .put(&url)
            .header("content-type", "application/json")
            .header("authorization", &format!("Bot {bot_token}"))
            .send(body.as_bytes())
            .map_err(classify)?;
        read_json_response(response, CallKind::Mutating)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn timeouts_before_sending_are_not_sent_and_later_ones_are_ambiguous() {
        assert!(matches!(
            classify(ureq::Error::Timeout(ureq::Timeout::Connect)),
            TransportError::NotSent { .. }
        ));
        assert!(matches!(
            classify(ureq::Error::Timeout(ureq::Timeout::Resolve)),
            TransportError::NotSent { .. }
        ));
        for timeout in [
            ureq::Timeout::SendRequest,
            ureq::Timeout::SendBody,
            ureq::Timeout::RecvResponse,
            ureq::Timeout::RecvBody,
            ureq::Timeout::Global,
        ] {
            let error = classify(ureq::Error::Timeout(timeout));
            assert!(error.may_have_applied(), "{timeout:?}: {error}");
        }
        assert!(!classify(ureq::Error::HostNotFound).may_have_applied());
        assert!(!classify(ureq::Error::ConnectionFailed).may_have_applied());
        assert!(
            !classify(ureq::Error::Io(std::io::Error::from(
                std::io::ErrorKind::ConnectionRefused
            )))
            .may_have_applied()
        );
        assert!(
            classify(ureq::Error::Io(std::io::Error::from(
                std::io::ErrorKind::ConnectionReset
            )))
            .may_have_applied()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reasons_never_embed_the_request_url() {
        let secret = "https://discord.com/api/v10/webhooks/1/SECRET-TOKEN/messages/@original";
        for error in [
            ureq::Error::BadUri(secret.to_owned()),
            ureq::Error::Io(std::io::Error::other(secret)),
            ureq::Error::Io(std::io::Error::new(
                std::io::ErrorKind::ConnectionRefused,
                secret,
            )),
        ] {
            let classified = classify(error);
            let text = format!("{classified} {classified:?}");
            assert!(!text.contains("SECRET"), "{text}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn multipart_body_is_well_formed_and_avoids_boundary_collisions() {
        let payload = r#"{"attachments":[{"id":0,"filename":"a.png"}]}"#;
        let image = vec![0x89, b'P', b'N', b'G', b'\r', b'\n'];
        let body = MultipartBody::build(payload, &[(0, "a.png", "image/png", &image)]);
        let text = String::from_utf8_lossy(&body.bytes);
        assert!(text.starts_with(&format!(
            "--{}\r\nContent-Disposition: form-data; name=\"payload_json\"",
            body.boundary
        )));
        assert!(
            text.contains(
                "name=\"files[0]\"; filename=\"a.png\"\r\nContent-Type: image/png\r\n\r\n"
            )
        );
        assert!(text.ends_with(&format!("--{}--\r\n", body.boundary)));
        assert_eq!(
            body.content_type(),
            format!("multipart/form-data; boundary={}", body.boundary)
        );
        // The payload and the file must not contain the boundary.
        assert_eq!(payload.matches(&body.boundary).count(), 0);
        let first = MultipartBody::build(payload, &[]);
        let second = MultipartBody::build(payload, &[]);
        assert_ne!(
            first.boundary, second.boundary,
            "boundaries are unique per request"
        );
    }

    /// The boundary length must not depend on any field value. The test
    /// `delivery_body_edges_preserve_main_effects` sets a limit to the exact
    /// size of an earlier body, and it failed when the counter moved from
    /// `f` to `10` in between.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn multipart_boundary_length_does_not_depend_on_its_fields() {
        let lengths: std::collections::BTreeSet<usize> = [0u64, 13, 15, 16, 255, 256, u64::MAX]
            .into_iter()
            .flat_map(|value| {
                let narrow = u32::try_from(value).unwrap_or(u32::MAX);
                [
                    multipart_boundary(narrow, 0, 0, 0),
                    multipart_boundary(0, value, 0, 0),
                    multipart_boundary(0, 0, value, 0),
                    multipart_boundary(0, 0, 0, narrow),
                ]
            })
            .map(|boundary| boundary.len())
            .collect();
        assert_eq!(lengths, std::collections::BTreeSet::from([58]));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn multipart_encoding_counts_headers_json_and_binary_at_exact_boundaries() {
        let payload = br#"{"content":"\n\""}"#;
        let uploads = [(0, "é.png", "image/png", b"\x89PNG".as_slice())];
        let bytes = MultipartBody::encode_parts(
            "test-boundary",
            payload,
            &uploads,
            ByteLimit::new(4096).unwrap(),
        )
        .unwrap();
        assert_eq!(
            MultipartBody::encode_parts(
                "test-boundary",
                payload,
                &uploads,
                ByteLimit::new(bytes.len()).unwrap(),
            )
            .unwrap(),
            bytes
        );
        assert_eq!(
            MultipartBody::encode_parts(
                "test-boundary",
                payload,
                &uploads,
                ByteLimit::new(bytes.len() - 1).unwrap(),
            )
            .unwrap_err()
            .kind(),
            std::io::ErrorKind::FileTooLarge
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tokens_are_validated_and_redacted() {
        assert!(InteractionToken::parse("aW50ZXJhY3Rpb24.abc-DEF_123").is_ok());
        assert!(InteractionToken::parse("bad/token").is_err());
        assert!(InteractionToken::parse("").is_err());
        let token = InteractionToken::parse("secret-token").expect("token");
        assert_eq!(format!("{token:?}"), "InteractionToken(<redacted>)");
        let api = DiscordApi::new("https://discord.com/api/v10/");
        assert_eq!(
            api.original_message_url(&Snowflake::parse("1").expect("id"), &token),
            "https://discord.com/api/v10/webhooks/1/secret-token/messages/@original"
        );
    }
}

#[requires(true)]
#[ensures(true)]
fn output_rejected(_error: impl std::fmt::Display) -> TransportError {
    TransportError::NotSent {
        reason: crate::work::WorkError::OutputLimit.to_string(),
    }
}
#[cfg(test)]
impl MultipartBody {
    #[requires(true)]
    #[ensures(ret.bytes.ends_with(b"--\r\n"))]
    pub(crate) fn build(payload_json: &str, uploads: &[(usize, &str, &str, &[u8])]) -> Self {
        Self::build_with_limit(
            payload_json.as_bytes(),
            uploads,
            ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
        )
        .expect("unrestricted multipart rendering")
    }
}
