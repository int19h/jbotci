//! Framing and session dispatch for the local MCP transport.
use super::{Dispatch, JsonRpcMessage, dispatch, json_rpc_error, json_rpc_success, read_resource};
use bityzba::{invariant, new, requires};
use jbotci_gentufa::GentufaRenderLimits;
use serde_json::Value;
use std::io::{self, BufRead, Write};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Session {
    New,
    Initializing,
    Ready,
}

#[invariant(::Reply(_) => true)]
#[invariant(::Tool(_) => true)]
#[invariant(::Cancel(_) => true)]
#[derive(Debug)]
enum Action {
    Reply(Value),
    Tool(Job),
    Cancel(Value),
    None,
}

impl Session {
    #[requires(true)]
    #[ensures(ret == Session::New)]
    fn new() -> Self {
        Self::New
    }
    #[requires(true)]
    #[ensures(true)]
    fn frame(&mut self, frame: &[u8]) -> Action {
        let value: Value = match serde_json::from_slice(frame) {
            Ok(value) => value,
            Err(_) => return Action::Reply(json_rpc_error(Value::Null, -32700, "Invalid JSON")),
        };
        let Some(object) = value.as_object() else {
            return Action::Reply(json_rpc_error(Value::Null, -32600, "Invalid request"));
        };
        if !object.contains_key("method")
            && (object.contains_key("result") || object.contains_key("error"))
        {
            return Action::None;
        }
        let id = match object.get("id") {
            None => None,
            Some(Value::String(_) | Value::Number(_))
                if object["id"].is_string()
                    || object["id"].as_i64().is_some()
                    || object["id"].as_u64().is_some() =>
            {
                Some(object["id"].clone())
            }
            Some(_) => {
                return Action::Reply(json_rpc_error(Value::Null, -32600, "Invalid request ID"));
            }
        };
        let Some(method) = object.get("method").and_then(Value::as_str) else {
            return Action::Reply(json_rpc_error(
                id.unwrap_or(Value::Null),
                -32600,
                "Missing method",
            ));
        };
        if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Action::Reply(json_rpc_error(
                id.unwrap_or(Value::Null),
                -32600,
                "Invalid JSON-RPC version",
            ));
        }
        if id.is_none() {
            if method == "notifications/cancelled" {
                if let Some(request_id) = object.get("params").and_then(|p| p.get("requestId")) {
                    if request_id.is_string()
                        || request_id.as_i64().is_some()
                        || request_id.as_u64().is_some()
                    {
                        return Action::Cancel(request_id.clone());
                    }
                }
                return Action::None;
            }
            if method == "notifications/initialized" && *self == Self::Initializing {
                *self = Self::Ready;
            }
            return Action::None;
        }
        let id = id.unwrap_or(Value::Null);
        if method == "server/discover" {
            return Action::Reply(json_rpc_error(
                id,
                -32601,
                "Unsupported MCP method: server/discover",
            ));
        }
        if method == "initialize" {
            if *self != Self::New {
                return Action::Reply(json_rpc_error(id, -32600, "Already initialized"));
            }
            *self = Self::Initializing;
        } else if method != "ping" && *self != Self::Ready {
            return Action::Reply(json_rpc_error(id, -32600, "Not initialized"));
        }
        let message: JsonRpcMessage = match serde_json::from_value(value) {
            Ok(message) => message,
            Err(_) => return Action::Reply(json_rpc_error(id, -32600, "Invalid request")),
        };
        let (_, action) = dispatch(message);
        match action {
            Dispatch::Immediate(result) => Action::Reply(json_rpc_success(id, result)),
            Dispatch::Tool(params) => Action::Tool(Job { id, params }),
            Dispatch::Resource(params) => {
                let uri = params
                    .as_ref()
                    .and_then(|p| p.get("uri"))
                    .and_then(Value::as_str);
                match uri {
                    Some(uri) => match read_resource(uri) {
                        Some(result) => Action::Reply(json_rpc_success(id, result)),
                        None => Action::Reply(json_rpc_error(
                            id,
                            -32602,
                            &format!("Unknown resource URI: {uri}"),
                        )),
                    },
                    None => Action::Reply(json_rpc_error(
                        id,
                        -32602,
                        "`resources/read` requires a `uri`",
                    )),
                }
            }
            Dispatch::UnknownMethod(method) => Action::Reply(json_rpc_error(
                id,
                -32601,
                &format!("Unsupported MCP method: {method}"),
            )),
            Dispatch::InvalidVersion | Dispatch::MissingMethod => {
                Action::Reply(json_rpc_error(id, -32600, "Invalid request"))
            }
            Dispatch::Notification => Action::None,
        }
    }
}

#[invariant(true)]
#[derive(Debug)]
struct Job {
    id: Value,
    params: Option<Value>,
}

#[invariant(true)]
struct Active {
    id: Value,
    cancellation: jbotci_interrupt::CancellationSource,
}

#[invariant(true)]
#[derive(Default)]
struct WorkQueue {
    pending: std::collections::VecDeque<Job>,
    active: Option<Active>,
}

impl WorkQueue {
    #[requires(true)]
    #[ensures(true)]
    fn submit(&mut self, job: Job) {
        self.pending.push_back(job);
    }

    #[requires(true)]
    #[ensures(true)]
    fn start(&mut self) -> Option<(Job, jbotci_interrupt::CancellationToken)> {
        if self.active.is_some() {
            return None;
        }
        let job = self.pending.pop_front()?;
        let cancellation = jbotci_interrupt::CancellationSource::new();
        let token = cancellation.token();
        self.active = Some(Active {
            id: job.id.clone(),
            cancellation,
        });
        Some((job, token))
    }

    #[requires(true)]
    #[ensures(true)]
    fn cancel(&mut self, id: &Value) {
        if let Some(active) = &self.active {
            if &active.id == id {
                active.cancellation.cancel();
                return;
            }
        }
        if let Some(index) = self.pending.iter().position(|job| &job.id == id) {
            self.pending.remove(index);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn complete(&mut self) -> bool {
        self.active
            .take()
            .is_some_and(|active| !active.cancellation.is_cancelled())
    }

    #[requires(true)]
    #[ensures(true)]
    fn shutdown(&mut self) {
        self.pending.clear();
        if let Some(active) = &self.active {
            active.cancellation.cancel();
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn read_frame(reader: &mut impl BufRead, frame: &mut Vec<u8>) -> io::Result<usize> {
    frame.clear();
    let size = reader.read_until(b'\n', frame)?;
    if frame.last() == Some(&b'\n') {
        frame.pop();
    }
    if frame.last() == Some(&b'\r') {
        frame.pop();
    }
    Ok(size)
}
#[requires(true)]
#[ensures(true)]
fn write_reply(writer: &mut impl Write, value: &Value) -> io::Result<()> {
    writer.write_all(&encode_reply(
        value.get("id").unwrap_or(&Value::Null),
        value,
    )?)?;
    writer.flush()
}

#[invariant(::Frame(_) => true)]
#[invariant(::Done(_) => true)]
#[invariant(::InputError(_) => true)]
#[derive(Debug)]
enum Event {
    Frame(Vec<u8>),
    InputEnd,
    InputError(io::ErrorKind),
    Done(Vec<u8>),
    WorkerExit,
}

#[requires(true)]
#[ensures(true)]
fn drive<R, W, Factory, F>(mut reader: R, mut writer: W, factory: Factory) -> io::Result<()>
where
    R: BufRead + Send + 'static,
    W: Write,
    Factory: FnOnce() -> F + Send + 'static,
    F: FnMut(Job, jbotci_interrupt::CancellationToken) -> io::Result<Vec<u8>> + 'static,
{
    use std::sync::mpsc;
    let (events, incoming) = mpsc::channel();
    let reader_events = events.clone();
    std::thread::spawn(move || {
        let mut frame = Vec::new();
        loop {
            match read_frame(&mut reader, &mut frame) {
                Ok(0) => {
                    let _ = reader_events.send(Event::InputEnd);
                    break;
                }
                Ok(_) => {
                    if reader_events
                        .send(Event::Frame(std::mem::take(&mut frame)))
                        .is_err()
                    {
                        break;
                    }
                }
                Err(error) => {
                    let _ = reader_events.send(Event::InputError(error.kind()));
                    break;
                }
            }
        }
    });
    let (work, commands) = mpsc::channel();
    let worker_events = events;
    let worker = std::thread::spawn(move || {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut run_tool = factory();
            while let Ok((job, token)) = commands.recv() {
                match run_tool(job, token) {
                    Ok(bytes) => {
                        if worker_events.send(Event::Done(bytes)).is_err() {
                            return;
                        }
                    }
                    Err(_) => return,
                }
            }
        }));
        let _ = outcome;
        let _ = worker_events.send(Event::WorkerExit);
    });
    let mut session = Session::new();
    let mut queue = WorkQueue::default();
    let result = loop {
        let event = match incoming.recv() {
            Ok(event) => event,
            Err(_) => break Err(io::Error::other("MCP worker stopped")),
        };
        let write = match event {
            Event::Frame(frame) => match session.frame(&frame) {
                Action::Reply(reply) => write_reply(&mut writer, &reply),
                Action::Tool(job) => {
                    queue.submit(job);
                    Ok(())
                }
                Action::Cancel(id) => {
                    queue.cancel(&id);
                    Ok(())
                }
                Action::None => Ok(()),
            },
            Event::Done(bytes) => {
                if queue.complete() {
                    writer.write_all(&bytes).and_then(|_| writer.flush())
                } else {
                    Ok(())
                }
            }
            Event::InputEnd => break Ok(()),
            Event::InputError(kind) => break Err(io::Error::from(kind)),
            Event::WorkerExit => break Err(io::Error::other("MCP worker stopped")),
        };
        if let Err(error) = write {
            if error.kind() == io::ErrorKind::BrokenPipe {
                break Ok(());
            }
            break Err(error);
        }
        if let Some((job, token)) = queue.start() {
            if work.send((job, token)).is_err() {
                break Err(io::Error::other("MCP worker stopped"));
            }
        }
    };
    queue.shutdown();
    drop(work);
    let _ = worker.join();
    result
}

const MAX_REPLY: usize = 16 * 1024 * 1024;
const TOO_LARGE: &str = "Result too large. Request less text, fewer results or a smaller diagram.";
pub(super) const MISSING_DATA: &str = "Local meaning search needs a compatible embedding model and index. To install them, run `jbotci setup --embedding` separately. Setup may download data. For a literal lookup use mode \"word\".";

#[invariant(true)]
#[derive(serde::Serialize)]
struct ToolReply<'a> {
    jsonrpc: &'static str,
    id: &'a Value,
    result: super::content::ToolPayloadView<'a>,
}

#[requires(true)]
#[ensures(true)]
fn encode_reply<T: serde::Serialize>(id: &Value, value: &T) -> io::Result<Vec<u8>> {
    encode_reply_with_limit(id, value, MAX_REPLY)
}

#[requires(max_bytes > 1)]
#[ensures(true)]
fn encode_reply_with_limit<T: serde::Serialize>(
    id: &Value,
    value: &T,
    max_bytes: usize,
) -> io::Result<Vec<u8>> {
    use jbotci_output::budget::{ByteLimit, bounded_json};
    let limit = ByteLimit::new(max_bytes - 1).unwrap();
    let mut bytes = bounded_json(value, limit)
        .or_else(|_| bounded_json(&json_rpc_error(id.clone(), -32603, TOO_LARGE), limit))
        .map_err(|_| io::Error::other("MCP reply too large"))?;
    bytes.push(b'\n');
    Ok(bytes)
}

#[requires(true)]
#[ensures(true)]
fn prepare_model<T>(
    service: &mut Option<T>,
    token: &jbotci_interrupt::CancellationToken,
    load: impl FnOnce() -> Option<T>,
) -> bool {
    if !token.is_cancelled() && service.is_none() {
        *service = load();
    }
    !token.is_cancelled()
}

#[requires(true)]
#[ensures(true)]
fn execute_tool(
    job: Job,
    token: jbotci_interrupt::CancellationToken,
    service: &mut Option<crate::ToolEmbeddingSearchService>,
) -> io::Result<Vec<u8>> {
    use super::{ToolCall, ToolCallParams, content::ToolPayloadView, decode_tool};
    use crate::ToolExecutionContext;
    use jbotci_output::budget::{ByteLimit, RenderLimits};
    let Some(params) = job.params else {
        return encode_reply(
            &job.id,
            &json_rpc_error(job.id.clone(), -32602, "`tools/call` requires params"),
        );
    };
    let params = match serde_json::from_value::<ToolCallParams>(params) {
        Ok(params) => params.into_data(),
        Err(error) => {
            return encode_reply(
                &job.id,
                &json_rpc_error(
                    job.id.clone(),
                    -32602,
                    &format!("Invalid tool call params: {error}"),
                ),
            );
        }
    };
    let call = match decode_tool(&params.name, params.arguments) {
        Some(Ok(call)) => call,
        failure => {
            let error = failure.as_ref().and_then(|result| result.as_ref().err());
            let message =
                super::with_tool_decode_error(&params.name, error, |args| args.to_string());
            let payload = ToolPayloadView::Error {
                message: &message,
                code: None,
            };
            return encode_reply(
                &job.id,
                &ToolReply {
                    jsonrpc: "2.0",
                    id: &job.id,
                    result: payload,
                },
            );
        }
    };
    let semantic = match &call {
        ToolCall::Cukta(request) => request.uses_semantic_search(),
        ToolCall::Vlacku(request) => request.uses_semantic_search(),
        _ => false,
    };
    let mut load_error = None;
    if semantic
        && !prepare_model(
            service,
            &token,
            || match crate::ToolEmbeddingSearchService::load(crate::DEFAULT_MODEL_KEY, None, None) {
                Ok(service) => Some(service),
                Err(error) => {
                    load_error = Some(error);
                    None
                }
            },
        )
    {
        return Ok(Vec::new());
    }
    if token.is_cancelled() {
        return Ok(Vec::new());
    }
    let mut context = match (semantic, service.as_mut()) {
        (true, Some(service)) => ToolExecutionContext::with_embedding_search(service),
        (true, None) => ToolExecutionContext::embedding_search_unavailable(
            load_error
                .as_ref()
                .map_or(MISSING_DATA, super::local_embedding_message)
                .to_owned(),
        ),
        _ => ToolExecutionContext::stateless(),
    };
    let bytes = ByteLimit::new(MAX_REPLY - 1).unwrap();
    let limits = crate::ToolExecutionLimits {
        render: RenderLimits::new(bytes, bytes),
        entries: std::num::NonZeroUsize::MAX,
        jvozba: jbotci_jvozba::JvozbaBuildLimits::unlimited(),
        diagram: new!(GentufaRenderLimits {
            max_blocks: usize::MAX,
            max_columns: usize::MAX,
            max_pixels: 8_000_000,
            max_bytes: MAX_REPLY - 1,
        }),
    };
    let result = match call {
        ToolCall::Cukta(request) => {
            crate::run_tool_cukta_with_limits(request, Some(&mut context), &limits, &token)
        }
        ToolCall::Vlacku(request) => crate::run_tool_vlacku_with_notation_and_limits(
            request,
            Some(&mut context),
            &limits,
            &token,
            jbotci_output::PlaceNotation::Model,
        ),
        ToolCall::Jvozba(request) => crate::run_tool_jvozba_with_limits(request, &limits, &token),
        ToolCall::Vlasei(request) => crate::run_tool_vlasei_with_limits(request, &limits, &token),
        ToolCall::Gentufa(request) => super::run_gentufa(request, &limits, &token),
        ToolCall::Gimfihi(request) => super::run_gimfihi(request, &limits, &token),
    };
    let message;
    let payload = match &result {
        Ok(output) => ToolPayloadView::Output(output),
        Err(error) => {
            message = error
                .downcast_ref::<jbotci_embeddings::EmbeddingError>()
                .map(super::local_embedding_message)
                .map(str::to_owned)
                .unwrap_or_else(|| error.to_string());
            ToolPayloadView::Error {
                message: &message,
                code: None,
            }
        }
    };
    let bytes = encode_reply(
        &job.id,
        &ToolReply {
            jsonrpc: "2.0",
            id: &job.id,
            result: payload,
        },
    )?;
    if token.is_cancelled() {
        Ok(Vec::new())
    } else {
        Ok(bytes)
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn run() -> anyhow::Result<()> {
    std::panic::set_hook(Box::new(|_| {}));
    drive(io::BufReader::new(io::stdin()), io::stdout(), || {
        let mut service = None;
        move |job, token| execute_tool(job, token, &mut service)
    })
    .map_err(|_| anyhow::anyhow!("MCP transport failed"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn local_embedding_errors_are_classified_without_exposing_details() {
        use jbotci_embeddings::{EmbeddingError, SearchIndexFailure};
        let missing = EmbeddingError::MissingIndexFile {
            path: "private/items.json".into(),
            description: "items".into(),
        };
        let stale = EmbeddingError::SearchIndex {
            kind: SearchIndexFailure::Stale,
            source: Box::new(EmbeddingError::InvalidIndex {
                message: "fingerprint secret".into(),
            }),
        };
        let backend = EmbeddingError::Backend {
            message: "private backend detail".into(),
        };
        assert_eq!(
            super::super::local_embedding_message(&missing),
            MISSING_DATA
        );
        assert_eq!(super::super::local_embedding_message(&stale), MISSING_DATA);
        assert_ne!(
            super::super::local_embedding_message(&backend),
            MISSING_DATA
        );
        assert!(!super::super::local_embedding_message(&backend).contains("private"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn model_load_finishes_after_cancellation_without_starting_work() {
        use std::sync::mpsc;
        let source = jbotci_interrupt::CancellationSource::new();
        let token = source.token();
        let (started, starts) = mpsc::channel();
        let (release, releases) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let mut service = None;
            let ready = prepare_model(&mut service, &token, || {
                started.send(()).unwrap();
                releases
                    .recv_timeout(std::time::Duration::from_secs(10))
                    .unwrap();
                Some(7)
            });
            (ready, service)
        });
        starts
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        source.cancel();
        release.send(()).unwrap();
        let (ready, service) = worker.join().unwrap();
        assert!(!ready);
        assert_eq!(service, Some(7));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cancellation_at_parser_checkpoint_discards_reply() {
        let source = jbotci_interrupt::CancellationSource::new();
        let token = source.token();
        let observer = jbotci_interrupt::StageObserver::begin();
        let stage = jbotci_interrupt::CancellationStage::new("syntax.parse");
        observer.arm_at_first_work(&source, stage);
        let job = Job {
            id: serde_json::json!(3),
            params: Some(serde_json::json!({"name":"gentufa", "arguments":{"text":"mi klama"}})),
        };
        let bytes = execute_tool(job, token.clone(), &mut None).unwrap();
        assert!(observer.work_saw(stage, &token));
        assert!(source.is_cancelled());
        assert!(bytes.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn failed_model_load_is_retried_and_success_is_cached() {
        let mut service = None;
        let mut loads = 0;
        let token = jbotci_interrupt::CancellationToken::never();
        prepare_model(&mut service, &token, || {
            loads += 1;
            None::<u8>
        });
        prepare_model(&mut service, &token, || {
            loads += 1;
            Some(7)
        });
        prepare_model(&mut service, &token, || {
            loads += 1;
            Some(8)
        });
        assert_eq!(loads, 2);
        assert_eq!(service, Some(7));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tool_runner_and_response_budget() {
        let source = jbotci_interrupt::CancellationSource::new();
        let mut service = None;
        let job = Job {
            id: serde_json::json!(5),
            params: Some(serde_json::json!({"name":"vlacku","arguments":{"query":"klama"}})),
        };
        let bytes = execute_tool(job, source.token(), &mut service).unwrap();
        let result: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(result["id"], 5);
        assert!(
            result["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("x2")
        );
        assert!(service.is_none());
        let job = Job {
            id: serde_json::json!(6),
            params: Some(serde_json::json!({"name":"vlacku","arguments":[]})),
        };
        let bytes = execute_tool(job, source.token(), &mut service).unwrap();
        let result: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(result["error"]["code"], -32602);
        let id = serde_json::json!(7);
        let result = json_rpc_success(id.clone(), serde_json::json!({"text":"a".repeat(300)}));
        let exact = serde_json::to_vec(&result).unwrap().len() + 1;
        assert_eq!(
            encode_reply_with_limit(&id, &result, exact).unwrap().len(),
            exact
        );
        let overflow: Value =
            serde_json::from_slice(&encode_reply_with_limit(&id, &result, exact - 1).unwrap())
                .unwrap();
        assert_eq!(overflow["id"], id);
        assert_eq!(overflow["error"]["message"], TOO_LARGE);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn queue_cancellation_and_shutdown_are_deterministic() {
        let mut queue = WorkQueue::default();
        queue.submit(Job {
            id: serde_json::json!(7),
            params: None,
        });
        queue.submit(Job {
            id: serde_json::json!("7"),
            params: None,
        });
        let (_, token) = queue.start().unwrap();
        assert!(queue.start().is_none());
        queue.cancel(&serde_json::json!("7"));
        assert!(!token.is_cancelled());
        queue.cancel(&serde_json::json!(7));
        assert!(token.is_cancelled());
        assert!(!queue.complete());
        queue.cancel(&serde_json::json!(7)); // A late cancellation has no effect.
        assert!(queue.start().is_none());
        queue.submit(Job {
            id: serde_json::json!(8),
            params: None,
        });
        let (_, token) = queue.start().unwrap();
        queue.shutdown();
        assert!(token.is_cancelled());
        assert!(!queue.complete());
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn eof_cancels_active_work_and_joins_the_worker() {
        use std::os::unix::net::UnixStream;
        use std::sync::mpsc;
        use std::time::{Duration, Instant};
        let (mut input, server_input) = UnixStream::pair().unwrap();
        let (server_output, output) = UnixStream::pair().unwrap();
        output
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut output = io::BufReader::new(output);
        let (started, starts) = mpsc::channel();
        let (observed, observations) = mpsc::channel();
        let runner = std::thread::spawn(move || {
            drive(io::BufReader::new(server_input), server_output, move || {
                move |_, token| {
                    started.send(()).unwrap();
                    let deadline = Instant::now() + Duration::from_secs(10);
                    while !token.is_cancelled() && Instant::now() < deadline {
                        std::thread::yield_now();
                    }
                    observed.send(token.is_cancelled()).unwrap();
                    Ok(Vec::new())
                }
            })
        });
        input
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":0,\"method\":\"initialize\"}\n")
            .unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        input.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\"}\n").unwrap();
        starts.recv_timeout(Duration::from_secs(10)).unwrap();
        input.shutdown(std::net::Shutdown::Write).unwrap();
        assert!(observations.recv_timeout(Duration::from_secs(10)).unwrap());
        assert!(runner.join().unwrap().is_ok());
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn broken_output_does_not_wait_for_open_input() {
        use std::os::unix::net::UnixStream;
        use std::sync::mpsc;
        use std::time::Duration;
        let (mut input, server_input) = UnixStream::pair().unwrap();
        let (server_output, output) = UnixStream::pair().unwrap();
        drop(output);
        let (done, result) = mpsc::channel();
        std::thread::spawn(move || {
            let outcome = drive(io::BufReader::new(server_input), server_output, || {
                |_, _| Ok(Vec::new())
            });
            done.send(outcome.is_ok()).unwrap();
        });
        input
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":0,\"method\":\"ping\"}\n")
            .unwrap();
        assert!(result.recv_timeout(Duration::from_secs(10)).unwrap());
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn failed_worker_wakes_dispatcher_with_input_open() {
        use std::os::unix::net::UnixStream;
        use std::sync::mpsc;
        use std::time::Duration;
        let (mut input, server_input) = UnixStream::pair().unwrap();
        let (server_output, output) = UnixStream::pair().unwrap();
        output
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut output = io::BufReader::new(output);
        let (done, result) = mpsc::channel();
        std::thread::spawn(move || {
            let outcome = drive(io::BufReader::new(server_input), server_output, || {
                |_, _| Err(io::Error::other("failure"))
            });
            done.send(outcome.is_err()).unwrap();
        });
        input
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":0,\"method\":\"initialize\"}\n")
            .unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        input.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\"}\n").unwrap();
        assert!(result.recv_timeout(Duration::from_secs(10)).unwrap());
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn worker_cancellation_does_not_block_ping_or_next_job() {
        use std::os::unix::net::UnixStream;
        use std::sync::mpsc;
        use std::time::Duration;
        let (mut input, server_input) = UnixStream::pair().unwrap();
        let (server_output, output) = UnixStream::pair().unwrap();
        output
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut output = io::BufReader::new(output);
        let (started, starts) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let (cancelled, cancellations) = mpsc::channel();
        let runner = std::thread::spawn(move || {
            drive(io::BufReader::new(server_input), server_output, move || {
                move |job, token| {
                    started.send(job.id.clone()).unwrap();
                    if job.id == 1 {
                        released.recv().unwrap();
                        cancelled.send(token.is_cancelled()).unwrap();
                    }
                    let mut bytes =
                        serde_json::to_vec(&json_rpc_success(job.id, serde_json::json!({})))
                            .unwrap();
                    bytes.push(b'\n');
                    Ok(bytes)
                }
            })
        });
        let send = |input: &mut UnixStream, text: &str| {
            input.write_all(text.as_bytes()).unwrap();
        };
        let read = |output: &mut io::BufReader<UnixStream>| {
            let mut line = String::new();
            output.read_line(&mut line).unwrap();
            serde_json::from_str::<Value>(&line).unwrap()
        };
        send(
            &mut input,
            "{\"jsonrpc\":\"2.0\",\"id\":0,\"method\":\"initialize\"}\n",
        );
        assert_eq!(read(&mut output)["id"], 0);
        send(
            &mut input,
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\"}\n",
        );
        assert_eq!(starts.recv_timeout(Duration::from_secs(10)).unwrap(), 1);
        send(
            &mut input,
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\"}\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":1}}\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":2}}\n{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"ping\"}\n",
        );
        assert_eq!(read(&mut output)["id"], 9);
        release.send(()).unwrap();
        assert!(cancellations.recv_timeout(Duration::from_secs(10)).unwrap());
        send(
            &mut input,
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\"}\n",
        );
        assert_eq!(starts.recv_timeout(Duration::from_secs(10)).unwrap(), 3);
        assert_eq!(read(&mut output)["id"], 3);
        input.shutdown(std::net::Shutdown::Write).unwrap();
        assert!(runner.join().unwrap().is_ok());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn framing_and_lifecycle() {
        let mut reader =
            io::Cursor::new(b"{bad}\r\n{\"jsonrpc\":\"2.0\",\"id\":0,\"method\":\"ping\"}\nlast");
        let mut frame = Vec::new();
        let mut session = Session::new();
        assert!(read_frame(&mut reader, &mut frame).unwrap() > 0);
        assert!(
            matches!(session.frame(&frame), Action::Reply(ref v) if v["error"]["code"] == -32700)
        );
        read_frame(&mut reader, &mut frame).unwrap();
        let Action::Reply(reply) = session.frame(&frame) else {
            panic!("ping reply")
        };
        assert_eq!(reply["id"], 0);
        let mut out = Vec::new();
        write_reply(&mut out, &reply).unwrap();
        assert_eq!(out.last(), Some(&b'\n'));
        read_frame(&mut reader, &mut frame).unwrap();
        assert_eq!(frame, b"last");
        assert_eq!(read_frame(&mut reader, &mut frame).unwrap(), 0);
        let init = br#"{"jsonrpc":"2.0","id":"i","method":"initialize"}"#;
        assert!(
            matches!(session.frame(init), Action::Reply(ref v) if v["result"]["protocolVersion"] == "2025-06-18")
        );
        assert!(
            matches!(session.frame(br#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#), Action::Reply(ref v) if v["error"]["code"] == -32600)
        );
        assert!(matches!(
            session.frame(br#"{"jsonrpc":"2.0","id":7,"result":{}}"#),
            Action::None
        ));
        assert!(
            matches!(session.frame(br#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":"7","reason":"private"}}"#), Action::Cancel(ref id) if id == "7")
        );
        assert!(matches!(
            session.frame(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
            Action::None
        ));
        assert!(
            matches!(session.frame(br#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#), Action::Reply(ref v) if v["result"]["tools"].as_array().unwrap().len() == 6)
        );
    }
}
