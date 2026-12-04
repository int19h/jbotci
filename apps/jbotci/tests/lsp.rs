use std::io::{Read, Write};
use std::panic::AssertUnwindSafe;
use std::process::{ChildStderr, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/lsp_frame.rs"]
mod lsp_frame;
#[path = "support/lsp_stdin.rs"]
mod lsp_stdin;
#[path = "support/test_process.rs"]
mod test_process;

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};
use serde_json::{Value, json};

/// The text of a watchdog panic.
/// The text is not empty.
#[requires(true)]
#[ensures(!ret.is_empty())]
fn lsp_watchdog_panic(payload: Box<dyn std::any::Any + Send>) -> String {
    xtask_common::stub_io::prefixed_panic_message(payload.as_ref(), "the lsp watchdog panicked")
}

/// Finish a shutdown watchdog.
/// The join result is inspected first.
/// A watchdog panic or timeout message is reported even when the disarm send fails.
#[requires(!send_label.is_empty())]
#[ensures(true)]
fn finish_lsp_watchdog(
    join: thread::Result<Option<String>>,
    send: Result<(), mpsc::SendError<()>>,
    send_label: &'static str,
) {
    match join {
        Err(payload) => panic!("{}", lsp_watchdog_panic(payload)),
        Ok(Some(timeout_message)) => panic!("{timeout_message}"),
        Ok(None) => send.expect(send_label),
    }
}

const LSP_MESSAGE_TIMEOUT: Duration = Duration::from_secs(60);
const DIAGNOSTIC_SETTLE_TIMEOUT: Duration = Duration::from_secs(30);
// Hang detector for process exit after the exit notification.
// A normal server leaves within a few milliseconds.
const EXIT_TIMEOUT: Duration = Duration::from_secs(30);

const DOCUMENT_URI: &str = "file:///encoding.jbo";
const INVALID_TEXT: &str = "zoi gy 𝙰«a gy ku";
const UTF8_ERROR_START: u64 = 18;
const UTF8_ERROR_END: u64 = 20;
const UTF16_ERROR_START: u64 = 15;
const UTF16_ERROR_END: u64 = 17;

#[invariant(true)]
struct LspClient {
    process: Arc<Mutex<test_process::TestProcess>>,
    stdin: Option<lsp_stdin::StdinWriter>,
    messages: mpsc::Receiver<Value>,
    stderr: ChildStderr,
    next_id: u64,
}

impl LspClient {
    #[requires(true)]
    #[ensures(true)]
    fn spawn() -> Self {
        Self::spawn_with_stdio_flag(false)
    }

    #[requires(true)]
    #[ensures(true)]
    fn spawn_with_stdio_flag(stdio: bool) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_jbotci"));
        command.arg("lsp");
        if stdio {
            command.arg("--stdio");
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn jbotci lsp");
        let stdin = child.stdin.take().expect("child stdin");
        let stdout = child.stdout.take().expect("child stdout");
        let stderr = child.stderr.take().expect("child stderr");
        let (messages, stdout_reader) = lsp_frame::spawn_lsp_reader(stdout);
        let mut process = test_process::TestProcess::new(child);
        process.add_reader(stdout_reader);
        let process = Arc::new(Mutex::new(process));
        let stdin = lsp_stdin::StdinWriter::spawn(stdin, Arc::clone(&process));
        Self {
            process,
            stdin: Some(stdin),
            messages,
            stderr,
            next_id: 1,
        }
    }

    #[requires(true)]
    #[ensures(ret > 0)]
    fn process_id(&self) -> u32 {
        self.process.lock().expect("LSP process lock").id()
    }

    #[requires(true)]
    #[ensures(true)]
    fn reader_joined(&self) -> Arc<AtomicBool> {
        self.process.lock().expect("LSP process lock").joined_flag()
    }

    #[requires(true)]
    #[ensures(true)]
    fn child_reaped(&self) -> Arc<AtomicBool> {
        self.process.lock().expect("LSP process lock").reaped_flag()
    }

    #[requires(!method.is_empty())]
    #[ensures(ret.is_null() || ret.is_object() || ret.is_array())]
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.request_until(method, params, Instant::now() + LSP_MESSAGE_TIMEOUT)
    }

    #[requires(!method.is_empty())]
    #[ensures(ret.is_null() || ret.is_object() || ret.is_array())]
    fn request_until(&mut self, method: &str, params: Value, deadline: Instant) -> Value {
        assert!(
            Instant::now() < deadline,
            "LSP deadline expired before the client sent {method}"
        );
        let id = self.start_request(method, params, deadline);
        self.response(id, method, deadline)
    }

    #[requires(!method.is_empty())]
    #[ensures(ret > 0 && ret < self.next_id)]
    fn start_request(&mut self, method: &str, params: Value, deadline: Instant) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.send_until(
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": method,
                "params": params,
            }),
            deadline,
        );
        id
    }

    #[requires(id > 0 && id < self.next_id)]
    #[requires(!method.is_empty())]
    #[ensures(ret.is_null() || ret.is_object() || ret.is_array())]
    fn response(&mut self, id: u64, method: &str, deadline: Instant) -> Value {
        let waited_for = format!("a response to {method} (request {id})");
        loop {
            let message = next_message_until(&self.messages, deadline, &waited_for)
                .unwrap_or_else(|| panic!("LSP timed out waiting for {waited_for}"));
            if self.respond_to_server_request(&message, deadline) {
                continue;
            }
            if message.get("id") == Some(&json!(id)) {
                assert!(
                    message.get("error").is_none(),
                    "LSP error response: {message}"
                );
                return message.get("result").cloned().expect("response result");
            }
        }
    }

    #[requires(!method.is_empty())]
    #[ensures(true)]
    fn notify(&mut self, method: &str, params: Value) {
        self.notify_until(method, params, Instant::now() + LSP_MESSAGE_TIMEOUT);
    }

    #[requires(!method.is_empty())]
    #[ensures(true)]
    fn notify_until(&mut self, method: &str, params: Value, deadline: Instant) {
        self.send_until(
            json!({
                "jsonrpc": "2.0",
                "method": method,
                "params": params,
            }),
            deadline,
        );
    }

    #[requires(!method.is_empty())]
    #[requires(!expected.is_empty())]
    #[ensures(ret.get("method").and_then(Value::as_str) == Some(method))]
    fn next_notification(&mut self, method: &str, expected: &str, deadline: Instant) -> Value {
        let waited_for = format!("{expected} ({method})");
        loop {
            let message = next_message_until(&self.messages, deadline, &waited_for)
                .unwrap_or_else(|| panic!("LSP timed out waiting for {waited_for}"));
            if self.respond_to_server_request(&message, deadline) {
                continue;
            }
            if message.get("method").and_then(Value::as_str) == Some(method) {
                return message;
            }
        }
    }

    #[requires(message.is_object())]
    #[ensures(true)]
    fn respond_to_server_request(&mut self, message: &Value, deadline: Instant) -> bool {
        let Some(id) = message.get("id") else {
            return false;
        };
        if message.get("method").and_then(Value::as_str).is_none() {
            return false;
        }
        self.send_until(
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": null,
            }),
            deadline,
        );
        true
    }

    #[requires(message.is_object())]
    #[ensures(true)]
    fn send(&mut self, message: Value) {
        self.send_until(message, Instant::now() + LSP_MESSAGE_TIMEOUT);
    }

    #[requires(message.is_object())]
    #[ensures(true)]
    fn send_until(&mut self, message: Value, deadline: Instant) {
        let label = lsp_stdin::message_label(&message);
        let Some(stdin) = self.stdin.as_ref() else {
            panic!("LSP stdin writer stopped before it sent {label}");
        };
        stdin.write_until(&message, deadline);
    }

    #[requires(true)]
    #[ensures(true)]
    fn shutdown(mut self) {
        assert_eq!(self.request("shutdown", Value::Null), Value::Null);
        self.exit_after_shutdown();
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_after_shutdown(mut self) {
        let deadline = Instant::now() + EXIT_TIMEOUT;
        self.notify_until("exit", Value::Null, deadline);
        // Close stdin after the exit write.
        // Do not kill the server on this path.
        self.stdin
            .take()
            .expect("LSP stdin remains open")
            .close_for_exit();
        let status = {
            let mut process = self.process.lock().expect("LSP process lock");
            // Do not kill a live server on this path.
            // A non-zero status must still fail the test.
            let status = process.wait_until(deadline).expect("poll LSP server");
            let Some(status) = status else {
                drop(process);
                panic!(
                    "LSP server did not exit within {} seconds",
                    EXIT_TIMEOUT.as_secs()
                );
            };
            // The child has exited, so its stdout is closed.
            // The reader reaches end of file, and this call joins it.
            process.join_readers_strict();
            status
        };
        let mut stderr = String::new();
        // The child has exited, so the kernel closed its copy of stderr.
        // This server starts no other process. The read reaches end of file.
        self.stderr
            .read_to_string(&mut stderr)
            .expect("read LSP stderr");
        assert!(status.success(), "LSP exit {status}: {stderr}");
        assert!(stderr.is_empty(), "unexpected LSP stderr: {stderr}");
    }
}

/// The reader thread owns stdout. The caller waits on the channel.
/// Return a message only when this wait observes it before the deadline.
/// `waited_for` names that message when the server closes stdout.
#[requires(!waited_for.is_empty())]
#[ensures(ret.as_ref().is_none_or(|message| message.is_object()))]
fn next_message_until(
    messages: &mpsc::Receiver<Value>,
    deadline: Instant,
    waited_for: &str,
) -> Option<Value> {
    let remaining = jbotci_interrupt::remaining_before(Instant::now(), deadline)?;
    match messages.recv_timeout(remaining) {
        Ok(message) if Instant::now() < deadline => Some(message),
        Ok(_) | Err(mpsc::RecvTimeoutError::Timeout) => None,
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            panic!("LSP server closed stdout before {waited_for}");
        }
    }
}

impl Drop for LspClient {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        // A failed assertion skips `exit_after_shutdown`.
        // Drop the writer before taking the process lock.
        // The writer stops the server, so a blocked write can finish.
        // Then it joins the writer thread.
        // `finish_quiet` reaps the child and joins the readers.
        drop(self.stdin.take());
        let mut process = self
            .process
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        process.finish_quiet();
    }
}

/// Hold cleanup until `shutdown` returns, and run it if that wait expires.
///
/// The child stays in the client.
/// A timeout uses one bounded stop and returns that text.
/// `Drop` does not stop the child again.
#[requires(true)]
#[ensures(true)]
fn spawn_shutdown_watchdog(
    process: Arc<Mutex<test_process::TestProcess>>,
    timeout: Duration,
) -> (mpsc::SyncSender<()>, thread::JoinHandle<Option<String>>) {
    let (disarm_sender, disarm_receiver) = mpsc::sync_channel(1);
    let watchdog = thread::spawn(move || {
        if disarm_receiver.recv_timeout(timeout).is_ok() {
            return None;
        }
        let mut process = process
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let detail = process.stop_once();
        process.join_readers_quiet();
        Some(match detail {
            Some(error) => format!(
                "shutdown timed out after {} seconds. The stop failed: {error}",
                timeout.as_secs_f64()
            ),
            None => format!("shutdown timed out after {} seconds", timeout.as_secs_f64()),
        })
    });
    (disarm_sender, watchdog)
}

#[requires(matches!(position_encoding, "utf-8" | "utf-16"))]
#[ensures(true)]
fn initialize_completion(
    client: &mut LspClient,
    position_encoding: &str,
    grammar_time_limit_ms: Option<u64>,
) {
    initialize_with_options(
        client,
        position_encoding,
        true,
        Some(json!({
            "completionGrammarTimeLimitMs": grammar_time_limit_ms,
        })),
    );
}

#[requires(matches!(position_encoding, "utf-8" | "utf-16"))]
#[ensures(true)]
fn initialize(client: &mut LspClient, position_encoding: &str, pull_diagnostics: bool) -> Value {
    initialize_with_options(client, position_encoding, pull_diagnostics, None)
}

#[requires(matches!(position_encoding, "utf-8" | "utf-16"))]
#[ensures(true)]
fn initialize_with_options(
    client: &mut LspClient,
    position_encoding: &str,
    pull_diagnostics: bool,
    initialization_options: Option<Value>,
) -> Value {
    let text_document = if pull_diagnostics {
        json!({
            "diagnostic": {
                "dynamicRegistration": false,
                "relatedDocumentSupport": true
            },
            "publishDiagnostics": {
                "relatedInformation": true
            }
        })
    } else {
        json!({
            "publishDiagnostics": {
                "relatedInformation": true
            }
        })
    };
    let mut params = json!({
        "processId": null,
        "capabilities": {
            "general": {
                "positionEncodings": [position_encoding]
            },
            "workspace": {
                "diagnostic": {
                    "refreshSupport": pull_diagnostics
                }
            },
            "textDocument": text_document
        }
    });
    if let Some(initialization_options) = initialization_options {
        params["initializationOptions"] = initialization_options;
    }
    let result = client.request("initialize", params);
    assert_eq!(result["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(
        result["capabilities"]["positionEncoding"],
        position_encoding
    );
    assert_eq!(
        result["capabilities"]["textDocumentSync"]["openClose"],
        true
    );
    assert_eq!(result["capabilities"]["textDocumentSync"]["change"], 2);
    assert!(result["capabilities"]["diagnosticProvider"].is_object());
    assert_eq!(result["capabilities"]["hoverProvider"], true);
    assert_eq!(
        result["capabilities"]["completionProvider"]["resolveProvider"],
        true
    );
    assert!(
        result["capabilities"]["completionProvider"]
            .get("triggerCharacters")
            .is_none(),
        "Lojban completion has no punctuation trigger characters",
    );
    assert_eq!(
        result["capabilities"]["semanticTokensProvider"]["legend"]["tokenTypes"],
        json!([
            "gismu",
            "lujvo",
            "fuhivla",
            "cmevla",
            "sumtiWord",
            "selbriWord",
            "connective",
            "terminator",
            "quotationMarker",
            "number",
            "letteral",
            "attitudinal",
            "tenseModal",
            "cmavo",
            "string"
        ])
    );
    assert_eq!(
        result["capabilities"]["semanticTokensProvider"]["legend"]["tokenModifiers"],
        json!([])
    );
    assert_eq!(
        result["capabilities"]["semanticTokensProvider"]["full"],
        true
    );
    assert!(
        result["capabilities"]["semanticTokensProvider"]
            .get("range")
            .is_none()
    );
    assert_eq!(
        result["capabilities"]["inlayHintProvider"]["resolveProvider"],
        false,
    );
    assert_eq!(result["capabilities"]["selectionRangeProvider"], true);
    assert_eq!(result["capabilities"]["foldingRangeProvider"], true);
    client.notify("initialized", json!({}));
    result
}

#[requires(version >= 0)]
#[ensures(true)]
fn open_document(client: &mut LspClient, version: i32) {
    open_document_text(client, DOCUMENT_URI, version, INVALID_TEXT);
}

#[requires(version >= 0)]
#[requires(!uri.is_empty())]
#[ensures(true)]
fn open_document_text(client: &mut LspClient, uri: &str, version: i32, text: &str) {
    client.notify(
        "textDocument/didOpen",
        json!({
            "textDocument": {
                "uri": uri,
                "languageId": "lojban",
                "version": version,
                "text": text
            }
        }),
    );
}

#[requires(true)]
#[ensures(ret.is_object())]
fn pull_diagnostics(client: &mut LspClient, previous_result_id: Option<&str>) -> Value {
    pull_diagnostics_until(
        client,
        previous_result_id,
        Instant::now() + LSP_MESSAGE_TIMEOUT,
    )
}

#[requires(true)]
#[ensures(ret.is_object())]
fn pull_diagnostics_until(
    client: &mut LspClient,
    previous_result_id: Option<&str>,
    deadline: Instant,
) -> Value {
    client.request_until(
        "textDocument/diagnostic",
        json!({
            "textDocument": { "uri": DOCUMENT_URI },
            "identifier": "jbotci",
            "previousResultId": previous_result_id
        }),
        deadline,
    )
}

/// Poll until version 2 is confirmed.
///
/// This loop owns `deadline`.
/// An unconfirmed report after the deadline fails here and keeps that report.
/// A request that gets no answer still fails inside `request_until`.
#[requires(!uri.is_empty())]
#[requires(!previous_result_id.is_empty())]
#[ensures(ret.get("resultId").and_then(Value::as_str).is_some_and(|result_id| result_id.ends_with(":2:confirmed")))]
fn pull_until_confirmed(
    client: &mut LspClient,
    uri: &str,
    previous_result_id: &str,
    deadline: Instant,
) -> Value {
    loop {
        let report = client.request_until(
            "textDocument/diagnostic",
            json!({
                "textDocument": { "uri": uri },
                "identifier": "jbotci",
                "previousResultId": previous_result_id
            }),
            deadline,
        );
        if report
            .get("resultId")
            .and_then(Value::as_str)
            .is_some_and(|result_id| result_id.ends_with(":2:confirmed"))
        {
            return report;
        }
        assert!(
            Instant::now() < deadline,
            "version 2 did not confirm within the hang limit; last report: {report}"
        );
        let pause =
            Duration::from_millis(10).min(deadline.saturating_duration_since(Instant::now()));
        thread::sleep(pause);
        // The sleep can cross the deadline. This loop still owns that expiry.
        assert!(
            Instant::now() < deadline,
            "version 2 did not confirm within the hang limit; last report: {report}"
        );
    }
}

#[requires(!uri.is_empty())]
#[ensures(ret.is_null() || ret.is_object())]
fn hover(client: &mut LspClient, uri: &str, character: u64) -> Value {
    client.request(
        "textDocument/hover",
        json!({
            "textDocument": { "uri": uri },
            "position": { "line": 0, "character": character }
        }),
    )
}

#[requires(!uri.is_empty() && positions.is_array())]
#[ensures(ret.is_array())]
fn selection_ranges(client: &mut LspClient, uri: &str, positions: Value) -> Value {
    client.request(
        "textDocument/selectionRange",
        json!({
            "textDocument": { "uri": uri },
            "positions": positions,
        }),
    )
}

#[requires(!uri.is_empty())]
#[ensures(ret.is_array())]
fn folding_ranges(client: &mut LspClient, uri: &str) -> Value {
    client.request(
        "textDocument/foldingRange",
        json!({ "textDocument": { "uri": uri } }),
    )
}

#[requires(!uri.is_empty())]
#[ensures(ret.is_object() && ret["isIncomplete"].is_boolean() && ret["items"].is_array())]
fn completion(client: &mut LspClient, uri: &str, character: u64) -> Value {
    completion_until(client, uri, character, Instant::now() + LSP_MESSAGE_TIMEOUT)
}

#[requires(!uri.is_empty())]
#[ensures(ret.is_object() && ret["isIncomplete"].is_boolean() && ret["items"].is_array())]
fn completion_until(client: &mut LspClient, uri: &str, character: u64, deadline: Instant) -> Value {
    client.request_until(
        "textDocument/completion",
        json!({
            "textDocument": { "uri": uri },
            "position": { "line": 0, "character": character }
        }),
        deadline,
    )
}

#[requires(item.is_object())]
#[ensures(ret.is_object())]
fn resolve_completion(client: &mut LspClient, item: Value) -> Value {
    client.request("completionItem/resolve", item)
}

#[requires(!uri.is_empty())]
#[ensures(ret.is_null() || ret.is_object())]
fn semantic_tokens(client: &mut LspClient, uri: &str) -> Value {
    client.request(
        "textDocument/semanticTokens/full",
        json!({ "textDocument": { "uri": uri } }),
    )
}

#[requires(!uri.is_empty())]
#[ensures(ret.is_null() || ret.is_array())]
fn inlay_hints(client: &mut LspClient, uri: &str, start: Value, end: Value) -> Value {
    client.request(
        "textDocument/inlayHint",
        json!({
            "textDocument": { "uri": uri },
            "range": { "start": start, "end": end }
        }),
    )
}

#[requires(hints.is_array())]
#[ensures(ret.iter().all(|(_, label)| !label.is_empty()))]
fn inlay_positions_and_labels(hints: &Value) -> Vec<(u64, String)> {
    hints
        .as_array()
        .expect("inlay array required by precondition")
        .iter()
        .map(|hint| {
            (
                hint["position"]["character"]
                    .as_u64()
                    .expect("inlay column"),
                hint["label"].as_str().expect("inlay label").to_owned(),
            )
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn decode_semantic_tokens(result: &Value, legend: &[Value]) -> Vec<Value> {
    let data = result["data"]
        .as_array()
        .expect("semantic token data array");
    assert_eq!(data.len() % 5, 0, "semantic token data uses 5-tuples");
    let mut line = 0_u64;
    let mut start = 0_u64;
    data.chunks_exact(5)
        .map(|token| {
            let delta_line = token[0].as_u64().expect("deltaLine");
            let delta_start = token[1].as_u64().expect("deltaStart");
            if delta_line == 0 {
                start += delta_start;
            } else {
                line += delta_line;
                start = delta_start;
            }
            let token_type = token[3].as_u64().expect("tokenType") as usize;
            json!({
                "line": line,
                "start": start,
                "length": token[2],
                "kind": legend.get(token_type).expect("tokenType is in the legend"),
                "modifiers": token[4],
            })
        })
        .collect()
}

#[requires(matches!(position_encoding, "utf-8" | "utf-16"))]
#[requires(le_start < nu_start)]
#[ensures(true)]
fn assert_hover_ranges(position_encoding: &str, le_start: u64, nu_start: u64) {
    const URI: &str = "file:///hover-encoding.jbo";
    const TEXT: &str = "zoi gy 𝙰«a gy lenu";

    let mut client = LspClient::spawn();
    initialize(&mut client, position_encoding, true);
    open_document_text(&mut client, URI, 1, TEXT);

    let le = hover(&mut client, URI, le_start);
    assert_eq!(le["contents"]["kind"], "markdown");
    assert_eq!(
        le["contents"]["value"],
        concat!(
            "### `lenu` — *cmavo sequence* · **LE\\***\n\n",
            "specific event descriptor: contraction of {le nu} and identical in meaning.\n\n",
            "**Glosses:** `the specific event of`",
        ),
    );
    assert_eq!(
        le["range"],
        json!({
            "start": { "line": 0, "character": le_start },
            "end": { "line": 0, "character": nu_start + 2 }
        })
    );

    let nu = hover(&mut client, URI, nu_start);
    assert_eq!(nu["contents"]["kind"], "markdown");
    assert_eq!(nu["contents"]["value"], le["contents"]["value"]);
    assert_eq!(
        nu["range"],
        json!({
            "start": { "line": 0, "character": le_start },
            "end": { "line": 0, "character": nu_start + 2 }
        })
    );
    client.shutdown();
}

#[requires(matches!(position_encoding, "utf-8" | "utf-16"))]
#[ensures(true)]
fn assert_selection_range_encoding(position_encoding: &str) {
    const URI: &str = "file:///selection-encoding.jbo";
    const TEXT: &str = "mi cusku zoi gy 𝙰«a gy .i do tavla";

    let tavla_byte_start = TEXT.find("tavla").expect("fixture contains selection word");
    let prefix = &TEXT[..tavla_byte_start];
    let tavla_start = match position_encoding {
        "utf-8" => prefix.len(),
        "utf-16" => prefix.encode_utf16().count(),
        _ => unreachable!("precondition limits position encodings"),
    } as u64;
    let document_end = match position_encoding {
        "utf-8" => TEXT.len(),
        "utf-16" => TEXT.encode_utf16().count(),
        _ => unreachable!("precondition limits position encodings"),
    } as u64;

    let mut client = LspClient::spawn();
    initialize(&mut client, position_encoding, true);
    open_document_text(&mut client, URI, 1, TEXT);
    let result = selection_ranges(
        &mut client,
        URI,
        json!([
            { "line": 0, "character": tavla_start + 1 },
            { "line": 0, "character": 1 },
        ]),
    );
    let ranges = result.as_array().expect("selection range array");

    assert_eq!(
        ranges.len(),
        2,
        "request order and cardinality are preserved"
    );
    assert_eq!(
        ranges[0]["range"],
        json!({
            "start": { "line": 0, "character": tavla_start },
            "end": { "line": 0, "character": tavla_start + 5 },
        }),
    );
    assert_eq!(
        ranges[1]["range"],
        json!({
            "start": { "line": 0, "character": 0 },
            "end": { "line": 0, "character": 2 },
        }),
    );

    for range in ranges {
        let mut outermost = range;
        while let Some(parent) = outermost.get("parent") {
            outermost = parent;
        }
        assert_eq!(
            outermost["range"],
            json!({
                "start": { "line": 0, "character": 0 },
                "end": { "line": 0, "character": document_end },
            }),
            "every selection chain must end at the completed document snapshot",
        );
    }
    client.shutdown();
}

#[requires(matches!(position_encoding, "utf-8" | "utf-16"))]
#[ensures(true)]
fn assert_completion_encoding(position_encoding: &str) {
    const URI: &str = "file:///completion-encoding.jbo";
    const TEXT: &str = "mí klama le bar";
    const SEED: &str = "bar";

    let seed_byte_start = TEXT.rfind(SEED).expect("fixture contains completion seed");
    let prefix = &TEXT[..seed_byte_start];
    let seed_start = match position_encoding {
        "utf-8" => prefix.len(),
        "utf-16" => prefix.encode_utf16().count(),
        _ => unreachable!("precondition limits position encodings"),
    } as u64;
    let cursor = seed_start + SEED.len() as u64;

    let mut client = LspClient::spawn();
    initialize_completion(&mut client, position_encoding, None);
    open_document_text(&mut client, URI, 1, TEXT);

    let result = completion(&mut client, URI, cursor);
    assert_eq!(result["isIncomplete"], false);
    let item = result["items"]
        .as_array()
        .expect("completion array")
        .iter()
        .find(|item| item["label"] == "barda")
        .expect("bar extends to dictionary brivla barda")
        .clone();
    assert_eq!(item["kind"], 3, "brivla map to Function");
    assert_eq!(item["labelDetails"]["description"], "big");
    assert_eq!(item["detail"], "starts tanru unit");
    assert_eq!(item["sortText"], "1·barda");
    assert!(item.get("preselect").is_none());
    assert!(
        item.get("documentation").is_none(),
        "completion lists defer documentation",
    );
    assert_eq!(item["data"]["jbotciWord"], "barda");
    assert_eq!(
        item["textEdit"],
        json!({
            "range": {
                "start": { "line": 0, "character": seed_start },
                "end": { "line": 0, "character": cursor }
            },
            "newText": "barda"
        })
    );

    let resolved = resolve_completion(&mut client, item);
    assert_eq!(resolved["documentation"]["kind"], "markdown");
    assert!(
        resolved["documentation"]["value"]
            .as_str()
            .is_some_and(|markdown| markdown.contains("### `barda`")),
        "completion resolution uses the shared dictionary Markdown renderer",
    );
    client.shutdown();
}

#[requires(matches!(position_encoding, "utf-8" | "utf-16"))]
#[requires(payload_length > 0 && closing_start < le_start)]
#[ensures(true)]
fn assert_semantic_token_encoding(
    position_encoding: &str,
    payload_length: u64,
    closing_start: u64,
    le_start: u64,
) {
    const URI: &str = "file:///semantic-encoding.jbo";
    const TEXT: &str = "klama cu .alis. zoi gy 𝙰«a gy lenu";

    let mut client = LspClient::spawn();
    let initialize_result = initialize(&mut client, position_encoding, true);
    let legend =
        initialize_result["capabilities"]["semanticTokensProvider"]["legend"]["tokenTypes"]
            .as_array()
            .expect("semantic token legend");
    open_document_text(&mut client, URI, 1, TEXT);
    let result = semantic_tokens(&mut client, URI);
    assert!(
        result.get("resultId").is_none(),
        "M1 does not advertise delta"
    );
    assert_eq!(
        decode_semantic_tokens(&result, legend),
        vec![
            json!({"line": 0, "start": 0, "length": 5, "kind": "gismu", "modifiers": 0}),
            json!({"line": 0, "start": 6, "length": 2, "kind": "cmavo", "modifiers": 0}),
            json!({"line": 0, "start": 10, "length": 4, "kind": "cmevla", "modifiers": 0}),
            json!({"line": 0, "start": 16, "length": 3, "kind": "quotationMarker", "modifiers": 0}),
            json!({"line": 0, "start": 20, "length": 2, "kind": "quotationMarker", "modifiers": 0}),
            json!({"line": 0, "start": 23, "length": payload_length, "kind": "string", "modifiers": 0}),
            json!({"line": 0, "start": closing_start, "length": 2, "kind": "quotationMarker", "modifiers": 0}),
            json!({"line": 0, "start": le_start, "length": 2, "kind": "sumtiWord", "modifiers": 0}),
            json!({"line": 0, "start": le_start + 2, "length": 2, "kind": "selbriWord", "modifiers": 0}),
        ]
    );
    client.shutdown();
}

#[requires(error_start < error_end)]
#[ensures(true)]
fn assert_pull_round_trip(position_encoding: &str, error_start: u64, error_end: u64) {
    let mut client = LspClient::spawn();
    initialize(&mut client, position_encoding, true);
    open_document(&mut client, 1);

    let first = pull_diagnostics(&mut client, None);
    assert_eq!(first["kind"], "full");
    let first_result_id = first["resultId"]
        .as_str()
        .expect("diagnostic result id")
        .to_owned();
    assert!(first_result_id.ends_with(":1:confirmed"));
    let diagnostics = first["items"].as_array().expect("diagnostic items");
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic["code"] == "syntax.unexpected-cmavo")
        .expect("syntax error diagnostic");
    assert_eq!(
        diagnostic["range"]["start"],
        json!({"line": 0, "character": error_start})
    );
    assert_eq!(
        diagnostic["range"]["end"],
        json!({"line": 0, "character": error_end})
    );
    assert_eq!(diagnostic["severity"], 1);
    assert_eq!(diagnostic["source"], "jbotci/syntax");
    assert!(
        diagnostic["message"]
            .as_str()
            .is_some_and(|message| message.contains('\n'))
    );
    for related in diagnostic["relatedInformation"]
        .as_array()
        .expect("secondary labels become related information")
    {
        assert_eq!(related["location"]["uri"], DOCUMENT_URI);
    }

    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": DOCUMENT_URI, "version": 2 },
            "contentChanges": [{
                "range": {
                    "start": { "line": 0, "character": error_start },
                    "end": { "line": 0, "character": error_end }
                },
                "text": ""
            }]
        }),
    );
    let clean = pull_diagnostics(&mut client, Some(&first_result_id));
    assert_eq!(clean["kind"], "full");
    let mut clean_result_id = clean["resultId"]
        .as_str()
        .expect("diagnostic result id")
        .to_owned();
    assert!(clean_result_id.contains(":2:"));
    assert_eq!(clean["items"], json!([]));

    // Wait for version 2 to confirm before checking `unchanged`, so a slow
    // runner cannot transition from `:2:provisional` to `:2:confirmed` between
    // the two requests.
    if clean_result_id.ends_with(":2:provisional") {
        let report = pull_until_confirmed(
            &mut client,
            DOCUMENT_URI,
            &clean_result_id,
            Instant::now() + DIAGNOSTIC_SETTLE_TIMEOUT,
        );
        assert_eq!(report["kind"], "full");
        assert_eq!(report["items"], json!([]));
        clean_result_id = report["resultId"]
            .as_str()
            .expect("confirmed diagnostic result id")
            .to_owned();
    }

    let unchanged = pull_diagnostics(&mut client, Some(&clean_result_id));
    assert_eq!(unchanged["kind"], "unchanged");
    assert_eq!(unchanged["resultId"], clean_result_id);
    client.shutdown();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pull_diagnostics_negotiate_utf8_and_apply_utf8_edits() {
    assert_ne!(UTF8_ERROR_START, UTF16_ERROR_START);
    assert_ne!(UTF8_ERROR_START, 14, "UTF-8 must not use scalar columns");
    assert_pull_round_trip("utf-8", UTF8_ERROR_START, UTF8_ERROR_END);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pull_diagnostics_fall_back_to_utf16_and_apply_utf16_edits() {
    assert_ne!(UTF16_ERROR_START, 14, "UTF-16 must not use scalar columns");
    assert_pull_round_trip("utf-16", UTF16_ERROR_START, UTF16_ERROR_END);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pull_diagnostics_surface_valid_syntax_warnings_through_the_shared_severity_table() {
    const URI: &str = "file:///valid-syntax-warning.jbo";
    const TEXT: &str = "mi cusku zo'oi kitten";

    let mut client = LspClient::spawn();
    initialize(&mut client, "utf-16", true);
    open_document_text(&mut client, URI, 1, TEXT);
    let report = client.request(
        "textDocument/diagnostic",
        json!({
            "textDocument": { "uri": URI },
            "identifier": "jbotci",
            "previousResultId": null
        }),
    );

    assert_eq!(report["kind"], "full");
    let diagnostics = report["items"].as_array().expect("diagnostic items");
    assert_eq!(diagnostics.len(), 1);
    let diagnostic = &diagnostics[0];
    assert_eq!(
        diagnostic["code"],
        "syntax.warning.experimental-zoh-oi-quote",
    );
    assert_eq!(
        diagnostic["severity"], 2,
        "the established diagnostic-to-LSP table maps Warning to LSP Warning",
    );
    assert_eq!(diagnostic["source"], "jbotci/syntax");
    assert_eq!(
        diagnostic["range"],
        json!({
            "start": { "line": 0, "character": 9 },
            "end": { "line": 0, "character": 21 }
        }),
    );
    client.shutdown();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pull_diagnostics_expose_provisional_then_confirmed_generations() {
    const URI: &str = "file:///incremental-diagnostics.jbo";
    const OLD_TEXT: &str = "mi klama\nni'o\ndo cadzu\nni'o\nmi ku i do";
    const NEW_TEXT: &str = "mi klama\nni'o\ndo cadzu le zarci\nni'o\nmi ku i do";

    let mut client = LspClient::spawn();
    initialize(&mut client, "utf-16", true);
    open_document_text(&mut client, URI, 1, OLD_TEXT);
    let initial = client.request(
        "textDocument/diagnostic",
        json!({
            "textDocument": { "uri": URI },
            "identifier": "jbotci",
            "previousResultId": null
        }),
    );
    let initial_id = initial["resultId"]
        .as_str()
        .expect("initial result id")
        .to_owned();
    assert!(initial_id.ends_with(":1:confirmed"));

    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": URI, "version": 2 },
            "contentChanges": [{ "text": NEW_TEXT }]
        }),
    );
    let provisional = client.request(
        "textDocument/diagnostic",
        json!({
            "textDocument": { "uri": URI },
            "identifier": "jbotci",
            "previousResultId": initial_id
        }),
    );
    let provisional_id = provisional["resultId"]
        .as_str()
        .expect("provisional result id")
        .to_owned();
    assert!(provisional_id.ends_with(":2:provisional"));

    let confirmed = pull_until_confirmed(
        &mut client,
        URI,
        &provisional_id,
        Instant::now() + DIAGNOSTIC_SETTLE_TIMEOUT,
    );
    assert_eq!(provisional["items"], confirmed["items"]);
    client.shutdown();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn shutdown_is_orderly_during_background_confirmation() {
    const URI: &str = "file:///confirmation-shutdown.jbo";
    // This limit detects a hang. It does not measure speed.
    // One debug run of this request, with the test alone, took 89 seconds.
    const INITIAL_DIAGNOSTICS_TIMEOUT: Duration = Duration::from_secs(300);
    const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(30);

    let old_text = format!(
        "{}do cadzu\nni'o\nmi ku i do",
        "mi klama\nni'o\n".repeat(1_200),
    );
    let new_text = old_text.replacen("do cadzu", "do cadzu le zarci", 1);
    let mut client = LspClient::spawn();
    initialize(&mut client, "utf-16", true);
    open_document_text(&mut client, URI, 1, &old_text);
    let initial = client.request_until(
        "textDocument/diagnostic",
        json!({
            "textDocument": { "uri": URI },
            "identifier": "jbotci",
            "previousResultId": null
        }),
        Instant::now() + INITIAL_DIAGNOSTICS_TIMEOUT,
    );
    let initial_id = initial["resultId"]
        .as_str()
        .expect("initial result id")
        .to_owned();
    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": URI, "version": 2 },
            "contentChanges": [{ "text": new_text }]
        }),
    );
    let provisional = client.request(
        "textDocument/diagnostic",
        json!({
            "textDocument": { "uri": URI },
            "identifier": "jbotci",
            "previousResultId": initial_id
        }),
    );
    assert!(
        provisional["resultId"]
            .as_str()
            .is_some_and(|result_id| result_id.ends_with(":2:provisional"))
    );

    // The confirming phase starts at the 200 ms debounce deadline.
    // The response deadline fails the test when shutdown is late.
    // The same deadline bounds the shutdown write.
    // The watchdog starts one second after that deadline.
    thread::sleep(Duration::from_millis(205));
    let shutdown_deadline = Instant::now() + SHUTDOWN_TIMEOUT;
    let (disarm_sender, watchdog) = spawn_shutdown_watchdog(
        Arc::clone(&client.process),
        SHUTDOWN_TIMEOUT + jbotci_interrupt::DRAIN_AFTER_DEADLINE,
    );

    assert_eq!(
        client.request_until("shutdown", Value::Null, shutdown_deadline),
        Value::Null
    );
    // The join is inspected first.
    // A watchdog panic or timeout is reported even when the disarm send fails.
    let send_result = disarm_sender.send(());
    finish_lsp_watchdog(
        watchdog.join(),
        send_result,
        "disarm confirmation shutdown watchdog",
    );
    client.exit_after_shutdown();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn lsp_watchdog_panic_wins_over_a_closed_channel() {
    let (disarm_sender, disarm_receiver) = mpsc::sync_channel(1);
    let watchdog = thread::spawn(move || -> Option<String> {
        drop(disarm_receiver);
        panic!("lsp watchdog sentinel");
    });
    let join_result = watchdog.join();
    let send_result = disarm_sender.send(());
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        finish_lsp_watchdog(join_result, send_result, "disarm");
    }));
    let payload = caught.expect_err("the watchdog panic reaches the test");
    let message = jbotci_interrupt::panic_message(payload.as_ref(), "the lsp watchdog panicked");
    assert!(message.contains("lsp watchdog sentinel"), "{message}");
    assert!(!message.contains("disarm"), "{message}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn lsp_watchdog_timeout_wins_over_a_closed_channel() {
    let (disarm_sender, disarm_receiver) = mpsc::sync_channel(1);
    let watchdog = thread::spawn(move || -> Option<String> {
        drop(disarm_receiver);
        Some("shutdown timed out after 5 seconds. The stop failed: stop sentinel".to_owned())
    });
    let join_result = watchdog.join();
    let send_result = disarm_sender.send(());
    assert!(send_result.is_err(), "the exited watchdog closed disarm");
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        finish_lsp_watchdog(join_result, send_result, "disarm");
    }));
    let payload = caught.expect_err("the timeout message reaches the test");
    let message = jbotci_interrupt::panic_message(payload.as_ref(), "the lsp watchdog panicked");
    assert!(message.contains("shutdown timed out"), "{message}");
    assert!(message.contains("stop sentinel"), "{message}");
    assert!(!message.contains("disarm"), "{message}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn hover_uses_utf8_ranges_for_a_spaceless_sequence() {
    assert_hover_ranges("utf-8", 18, 20);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn hover_uses_utf16_ranges_for_a_spaceless_sequence() {
    assert_hover_ranges("utf-16", 15, 17);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn selection_ranges_round_trip_multibyte_utf8_positions() {
    assert_selection_range_encoding("utf-8");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn selection_ranges_round_trip_multibyte_utf16_positions() {
    assert_selection_range_encoding("utf-16");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn folding_ranges_are_plain_encoding_independent_lines_on_recovered_text() {
    const URI: &str = "file:///folding-encoding.jbo";
    const TEXT: &str = concat!(
        "mi cusku zoi gy 𝙰«a gy .i mi cusku lu\n",
        "do tavla\n",
        "li'u\n",
        ".i ku cu klama",
    );

    let mut results = Vec::new();
    for position_encoding in ["utf-8", "utf-16"] {
        let mut client = LspClient::spawn();
        initialize(&mut client, position_encoding, true);
        open_document_text(&mut client, URI, 1, TEXT);
        results.push(folding_ranges(&mut client, URI));
        client.shutdown();
    }

    assert_eq!(results[0], results[1]);
    let ranges = results[0].as_array().expect("folding range array");
    assert!(
        ranges
            .iter()
            .any(|range| range["startLine"] == 0 && range["endLine"] == 2),
        "the real LU quotation must remain foldable despite later recovery: {ranges:?}",
    );
    assert!(
        ranges.iter().all(|range| {
            range.get("startCharacter").is_none()
                && range.get("endCharacter").is_none()
                && range.get("kind").is_none()
                && range.get("collapsedText").is_none()
        }),
        "folds must remain plain line ranges without invented semantic kinds",
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn hover_round_trip_exposes_compact_zei_compound_markdown() {
    const URI: &str = "file:///hover-compact.jbo";
    const TEXT: &str = "gleki zei py.";

    let mut client = LspClient::spawn();
    initialize(&mut client, "utf-16", true);
    open_document_text(&mut client, URI, 1, TEXT);

    let result = hover(&mut client, URI, 1);
    assert_eq!(result["contents"]["kind"], "markdown");
    let markdown = result["contents"]["value"]
        .as_str()
        .expect("hover contents are Markdown text");
    assert!(markdown.starts_with("### `gleki zei py` — *ZEI compound*\n\n---\n\n"));
    assert!(markdown.contains("### `gleki` — *gismu*"));
    assert!(markdown.contains("\n\n---\n\n### `py` — *cmavo* · **BY2**"));
    assert!(!markdown.contains("**Word type:**"));
    assert!(!markdown.contains("Component definitions"));
    assert_eq!(
        result["range"],
        json!({
            "start": { "line": 0, "character": 0 },
            "end": { "line": 0, "character": 12 }
        }),
    );
    client.shutdown();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn completion_uses_utf8_seed_edit_ranges_and_resolves_markdown() {
    assert_completion_encoding("utf-8");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn completion_uses_utf16_seed_edit_ranges_and_resolves_markdown() {
    assert_completion_encoding("utf-16");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn completion_maps_preselection_and_two_document_local_sort_blocks() {
    const ORDER_URI: &str = "file:///completion-order.jbo";
    const ORDER_TEXT: &str = "mi barda gi'e cadzu le ";
    const PRESELECT_URI: &str = "file:///completion-preselect.jbo";
    const PRESELECT_TEXT: &str = "mi klama le zarci";

    let mut client = LspClient::spawn();
    initialize_completion(&mut client, "utf-16", None);
    open_document_text(&mut client, ORDER_URI, 1, ORDER_TEXT);
    let ordered = completion(&mut client, ORDER_URI, ORDER_TEXT.chars().count() as u64);
    assert_eq!(ordered["isIncomplete"], false);
    let ordered = ordered["items"].as_array().expect("completion array");
    let local = ordered
        .iter()
        .filter(|item| {
            item["sortText"]
                .as_str()
                .is_some_and(|sort_text| sort_text.starts_with("0·"))
        })
        .map(|item| item["label"].as_str().expect("completion label"))
        .collect::<Vec<_>>();
    let remainder = ordered
        .iter()
        .filter(|item| {
            item["sortText"]
                .as_str()
                .is_some_and(|sort_text| sort_text.starts_with("1·"))
        })
        .map(|item| item["label"].as_str().expect("completion label"))
        .collect::<Vec<_>>();
    assert!(local.contains(&"barda") && local.contains(&"cadzu"));
    assert!(!remainder.is_empty());
    assert!(local.windows(2).all(|pair| pair[0] <= pair[1]));
    assert!(remainder.windows(2).all(|pair| pair[0] <= pair[1]));

    open_document_text(&mut client, PRESELECT_URI, 1, PRESELECT_TEXT);
    let cursor = PRESELECT_TEXT.find("zarci").expect("fixture word") + "zar".len();
    let items = completion(&mut client, PRESELECT_URI, cursor as u64);
    assert_eq!(items["isIncomplete"], false);
    let items = items["items"].as_array().expect("completion array");
    let preselected = items
        .iter()
        .filter(|item| item["preselect"] == true)
        .collect::<Vec<_>>();
    assert_eq!(preselected.len(), 1);
    assert_eq!(preselected[0]["label"], "zarci");
    assert_eq!(preselected[0]["sortText"], "0·zarci");
    client.shutdown();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn error_heavy_completion_returns_before_followup_diagnostics() {
    let text = format!("{}mukti lo nu", "mi ku .i ".repeat(14));
    let cursor = text
        .find("mukti lo nu")
        .expect("fixture contains the completion phrase")
        + "mukti l".len();
    let mut client = LspClient::spawn();
    initialize_completion(&mut client, "utf-16", None);
    open_document_text(&mut client, DOCUMENT_URI, 1, &text);

    let completions = completion(&mut client, DOCUMENT_URI, cursor as u64);
    assert_eq!(completions["isIncomplete"], false);

    let diagnostics = pull_diagnostics(&mut client, None);
    assert_eq!(diagnostics["kind"], "full");
    assert!(
        diagnostics["items"]
            .as_array()
            .is_some_and(|items| !items.is_empty()),
        "the server must answer diagnostics after error-heavy completion",
    );
    client.shutdown();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn zero_completion_limit_returns_an_incomplete_morphology_list() {
    const TEXT: &str = "mí klama le bar";
    let mut client = LspClient::spawn();
    initialize_completion(&mut client, "utf-16", Some(0));
    open_document_text(&mut client, DOCUMENT_URI, 1, TEXT);
    let result = completion(
        &mut client,
        DOCUMENT_URI,
        TEXT.encode_utf16().count() as u64,
    );
    assert_eq!(result["isIncomplete"], true);
    let barda = result["items"]
        .as_array()
        .expect("completion list")
        .iter()
        .find(|item| item["label"] == "barda")
        .expect("morphology fallback includes barda");
    assert_eq!(
        barda["detail"],
        "morphology only: grammar completion did not finish"
    );
    client.shutdown();
}

#[cfg(not(feature = "expensive_contracts"))]
#[test]
#[requires(true)]
#[ensures(true)]
fn timing_error_heavy_completion_meets_6500_ms() {
    let text = format!("{}mukti lo nu", "mi ku .i ".repeat(14));
    let cursor = text.find("mukti lo nu").expect("fixture") + "mukti l".len();
    let mut client = LspClient::spawn();
    initialize(&mut client, "utf-16", true);
    open_document_text(&mut client, DOCUMENT_URI, 1, &text);
    let deadline = Instant::now() + Duration::from_millis(6_500);
    completion_until(&mut client, DOCUMENT_URI, cursor as u64, deadline);
    client.shutdown();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn shutdown_completes_during_an_in_flight_completion() {
    const URI: &str = "file:///completion-shutdown.jbo";
    const TEXT: &str = ".i la prux. ba'o sruma lo du'u le ckule cipra ku frili ra";
    const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(30);

    let cursor = TEXT.find("sruma").expect("fixture contains sruma") as u64;
    let mut client = LspClient::spawn();
    initialize(&mut client, "utf-16", true);
    open_document_text(&mut client, URI, 1, TEXT);
    let diagnostics = client.request(
        "textDocument/diagnostic",
        json!({
            "textDocument": { "uri": URI },
            "identifier": "jbotci",
            "previousResultId": null
        }),
    );
    assert_eq!(diagnostics["kind"], "full");

    // The response deadline fails the test when shutdown is late.
    // The same deadline bounds the shutdown write.
    // The watchdog starts one second after that deadline.
    // A stuck server then fails in bounded time.
    let shutdown_deadline = Instant::now() + SHUTDOWN_TIMEOUT;
    let (disarm_sender, watchdog) = spawn_shutdown_watchdog(
        Arc::clone(&client.process),
        SHUTDOWN_TIMEOUT + jbotci_interrupt::DRAIN_AFTER_DEADLINE,
    );

    let _completion_id = client.start_request(
        "textDocument/completion",
        json!({
            "textDocument": { "uri": URI },
            "position": { "line": 0, "character": cursor }
        }),
        shutdown_deadline,
    );
    let shutdown_id = client.start_request("shutdown", Value::Null, shutdown_deadline);
    assert_eq!(
        client.response(shutdown_id, "shutdown", shutdown_deadline),
        Value::Null
    );

    // The join is inspected first.
    // A watchdog panic or timeout is reported even when the disarm send fails.
    let send_result = disarm_sender.send(());
    finish_lsp_watchdog(watchdog.join(), send_result, "disarm the shutdown watchdog");
    client.exit_after_shutdown();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn semantic_tokens_full_uses_utf8_units_and_morphology_boundaries() {
    assert_semantic_token_encoding("utf-8", 7, 31, 34);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn semantic_tokens_full_uses_utf16_units_and_morphology_boundaries() {
    assert_semantic_token_encoding("utf-16", 4, 28, 31);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn structure_inlays_are_range_scoped_on_a_recovered_document() {
    const URI: &str = "file:///structure-recovered.jbo";
    const TEXT: &str = "mi ku i do viska le mlatu\n";

    let mut client = LspClient::spawn();
    initialize(&mut client, "utf-16", true);
    open_document_text(&mut client, URI, 1, TEXT);

    let full = inlay_hints(
        &mut client,
        URI,
        json!({"line": 0, "character": 0}),
        json!({"line": 1, "character": 0}),
    );
    let subset = inlay_hints(
        &mut client,
        URI,
        json!({"line": 0, "character": 6}),
        json!({"line": 0, "character": 25}),
    );
    let full = full.as_array().expect("full inlay array");
    let subset = subset.as_array().expect("subset inlay array");
    assert!(subset.len() < full.len());
    assert_eq!(
        subset
            .iter()
            .map(|inlay| inlay["position"]["character"].as_u64())
            .collect::<Vec<_>>(),
        vec![Some(6), Some(8), Some(11), Some(17)],
    );
    assert!(subset.iter().all(|inlay| {
        inlay["position"]["line"] == 0
            && inlay["position"]["character"]
                .as_u64()
                .is_some_and(|character| (6..25).contains(&character))
            && inlay["label"]
                .as_str()
                .is_some_and(|label| !label.is_empty())
            && inlay.get("kind").is_none()
            && inlay.get("textEdits").is_none()
    }));
    assert!(
        subset.iter().any(|inlay| inlay["position"]["character"]
            .as_u64()
            .is_some_and(|character| character > "mi ku".len() as u64)),
        "structure hints must continue after the recovered error",
    );
    client.shutdown();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn structure_inlay_initialization_options_select_construct_profile() {
    const URI: &str = "file:///structure-profile.jbo";
    const TEXT: &str = "mi viska le mlatu\n";

    let mut client = LspClient::spawn();
    initialize_with_options(
        &mut client,
        "utf-16",
        true,
        Some(json!({
            "inlays": {
                "structureBrackets": {
                    "profile": "raw-brackets",
                    "constructs": "sumti-boundaries"
                }
            }
        })),
    );
    open_document_text(&mut client, URI, 1, TEXT);
    let hints = inlay_hints(
        &mut client,
        URI,
        json!({"line": 0, "character": 0}),
        json!({"line": 1, "character": 0}),
    );
    let hints = hints.as_array().expect("profile inlay array");
    assert_eq!(hints.len(), 2, "only the multiword sumti boundary remains");
    assert_eq!(hints[0]["position"], json!({"line": 0, "character": 9}));
    assert_eq!(hints[1]["position"], json!({"line": 0, "character": 17}));
    client.shutdown();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn legacy_structure_inlay_options_emit_a_deprecation_warning() {
    let mut client = LspClient::spawn();
    initialize_with_options(
        &mut client,
        "utf-16",
        true,
        Some(json!({
            "structureInlays": {
                "profile": "raw-brackets",
                "constructs": "sumti-boundaries"
            }
        })),
    );
    let warning = client.next_notification(
        "window/logMessage",
        "the deprecation warning",
        Instant::now() + LSP_MESSAGE_TIMEOUT,
    );
    assert_eq!(warning["params"]["type"], 2);
    assert_eq!(
        warning["params"]["message"],
        "initializationOptions.structureInlays is deprecated; use initializationOptions.inlays.structureBrackets instead",
    );
    client.shutdown();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn word_and_rafsi_inlay_flags_and_ranges_are_independent() {
    const URI: &str = "file:///word-stream-inlays.jbo";
    const TEXT: &str = "uanaisaidai ua nai sai dai lenkymipri\n";

    let hints_for = |word_boundaries: bool, rafsi_boundaries: bool, start: u64, end: u64| {
        let mut client = LspClient::spawn();
        initialize_with_options(
            &mut client,
            "utf-16",
            true,
            Some(json!({
                "inlays": {
                    "structureBrackets": false,
                    "wordBoundaries": word_boundaries,
                    "rafsiBoundaries": rafsi_boundaries
                }
            })),
        );
        open_document_text(&mut client, URI, 1, TEXT);
        let hints = inlay_hints(
            &mut client,
            URI,
            json!({"line": 0, "character": start}),
            json!({"line": 0, "character": end}),
        );
        client.shutdown();
        hints
    };

    let word_only = hints_for(true, false, 0, TEXT.len() as u64);
    assert_eq!(
        inlay_positions_and_labels(&word_only),
        vec![
            (2, "-".to_owned()),
            (5, "-".to_owned()),
            (8, "-".to_owned()),
        ],
    );

    let rafsi_only = hints_for(false, true, 0, TEXT.len() as u64);
    assert_eq!(
        inlay_positions_and_labels(&rafsi_only),
        vec![(31, "·".to_owned()), (32, "·".to_owned())],
    );

    let scoped = hints_for(true, true, 5, 32);
    assert_eq!(
        inlay_positions_and_labels(&scoped),
        vec![
            (5, "-".to_owned()),
            (8, "-".to_owned()),
            (31, "·".to_owned()),
        ],
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn word_stream_inlay_positions_round_trip_on_a_multibyte_line() {
    const URI: &str = "file:///word-stream-encoding.jbo";
    const TEXT: &str = "mí uanaisaidai lenkymipri\n";

    let hints_for_encoding = |encoding: &str| {
        let mut client = LspClient::spawn();
        initialize_with_options(
            &mut client,
            encoding,
            true,
            Some(json!({
                "inlays": {
                    "structureBrackets": false,
                    "wordBoundaries": true,
                    "rafsiBoundaries": true
                }
            })),
        );
        open_document_text(&mut client, URI, 1, TEXT);
        let hints = inlay_hints(
            &mut client,
            URI,
            json!({"line": 0, "character": 0}),
            json!({"line": 1, "character": 0}),
        );
        client.shutdown();
        hints
    };
    assert_eq!(
        inlay_positions_and_labels(&hints_for_encoding("utf-8")),
        vec![
            (6, "-".to_owned()),
            (9, "-".to_owned()),
            (12, "-".to_owned()),
            (20, "·".to_owned()),
            (21, "·".to_owned()),
        ],
    );
    assert_eq!(
        inlay_positions_and_labels(&hints_for_encoding("utf-16")),
        vec![
            (5, "-".to_owned()),
            (8, "-".to_owned()),
            (11, "-".to_owned()),
            (19, "·".to_owned()),
            (20, "·".to_owned()),
        ],
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn structure_inlay_positions_round_trip_on_a_multibyte_line() {
    const URI: &str = "file:///structure-encoding.jbo";
    const TEXT: &str = "mí klama le zarci\n";

    let hints_for_encoding = |encoding: &str| {
        let mut client = LspClient::spawn();
        initialize(&mut client, encoding, true);
        open_document_text(&mut client, URI, 1, TEXT);
        let hints = inlay_hints(
            &mut client,
            URI,
            json!({"line": 0, "character": 0}),
            json!({"line": 1, "character": 0}),
        );
        client.shutdown();
        hints
    };
    let utf8 = hints_for_encoding("utf-8");
    let utf16 = hints_for_encoding("utf-16");
    let utf8 = utf8.as_array().expect("UTF-8 inlay array");
    let utf16 = utf16.as_array().expect("UTF-16 inlay array");
    assert_eq!(utf8.len(), utf16.len());
    assert!(!utf8.is_empty());

    let mut observed_distinct_column = false;
    for (utf8_hint, utf16_hint) in utf8.iter().zip(utf16) {
        assert_eq!(utf8_hint["label"], utf16_hint["label"]);
        let byte_column = utf8_hint["position"]["character"]
            .as_u64()
            .expect("UTF-8 byte column") as usize;
        let utf16_column = utf16_hint["position"]["character"]
            .as_u64()
            .expect("UTF-16 column") as usize;
        assert!(TEXT.is_char_boundary(byte_column));
        assert_eq!(utf16_column, TEXT[..byte_column].encode_utf16().count());
        observed_distinct_column |= byte_column != utf16_column;
    }
    assert!(
        observed_distinct_column,
        "the multibyte prefix must distinguish UTF-8 and UTF-16 columns",
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn stdio_compatibility_flag_runs_the_same_lsp_transport() {
    let mut client = LspClient::spawn_with_stdio_flag(true);
    initialize(&mut client, "utf-16", true);
    client.shutdown();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn clients_without_pull_support_receive_push_diagnostics_and_close_clears_them() {
    let mut client = LspClient::spawn();
    initialize(&mut client, "utf-8", false);
    open_document(&mut client, 5);

    let first = client.next_notification(
        "textDocument/publishDiagnostics",
        "the opening diagnostics",
        Instant::now() + LSP_MESSAGE_TIMEOUT,
    );
    assert_eq!(first["params"]["uri"], DOCUMENT_URI);
    assert_eq!(first["params"]["version"], 5);
    assert!(
        first["params"]["diagnostics"]
            .as_array()
            .is_some_and(|diagnostics| !diagnostics.is_empty())
    );

    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": DOCUMENT_URI, "version": 6 },
            "contentChanges": [{
                "range": {
                    "start": { "line": 0, "character": UTF8_ERROR_START },
                    "end": { "line": 0, "character": UTF8_ERROR_END }
                },
                "text": ""
            }]
        }),
    );
    let clean = client.next_notification(
        "textDocument/publishDiagnostics",
        "the version 6 diagnostics",
        Instant::now() + LSP_MESSAGE_TIMEOUT,
    );
    assert_eq!(clean["params"]["version"], 6);
    assert_eq!(clean["params"]["diagnostics"], json!([]));

    client.notify(
        "textDocument/didClose",
        json!({ "textDocument": { "uri": DOCUMENT_URI } }),
    );
    // Background confirmation for version 6 may emit a second clean push
    // before `didClose` is processed; skip that version-6 confirmation and
    // verify the version-less close notification that follows it.
    let close_deadline = Instant::now() + DIAGNOSTIC_SETTLE_TIMEOUT;
    let closed = loop {
        let notification = client.next_notification(
            "textDocument/publishDiagnostics",
            "the close diagnostics notification",
            close_deadline,
        );
        assert_eq!(notification["params"]["uri"], DOCUMENT_URI);
        assert_eq!(notification["params"]["diagnostics"], json!([]));
        if notification["params"].get("version") == Some(&json!(6)) {
            continue;
        }
        break notification;
    };
    assert_eq!(closed["params"]["uri"], DOCUMENT_URI);
    assert!(closed["params"].get("version").is_none());
    assert_eq!(closed["params"]["diagnostics"], json!([]));
    client.shutdown();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn two_frames_in_one_write_both_arrive_before_the_timeout() {
    use std::net::{TcpListener, TcpStream};

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local socket");
    let port = listener.local_addr().expect("read the local port").port();
    let mut writer = TcpStream::connect(("127.0.0.1", port)).expect("connect to the local socket");
    let (reader, _) = listener.accept().expect("accept the local socket");
    let frame = |body: &str| format!("Content-Length: {}\r\n\r\n{body}", body.len());
    let first_body = r#"{"jsonrpc":"2.0","id":1}"#;
    let second_body = r#"{"jsonrpc":"2.0","id":2}"#;
    write!(writer, "{}{}", frame(first_body), frame(second_body)).expect("write two frames");
    writer.flush().expect("flush two frames");

    let (messages, reader_thread) = lsp_frame::spawn_lsp_reader(reader);
    let mut guard = test_process::ReaderGuard::new(writer, reader_thread);
    let deadline = Instant::now() + Duration::from_secs(30);
    let first = next_message_until(&messages, deadline, "the first LSP frame")
        .expect("the first LSP frame arrives");
    let second = next_message_until(&messages, deadline, "the second LSP frame")
        .expect("the second LSP frame arrives");
    assert_eq!(first["id"], 1);
    assert_eq!(second["id"], 2);
    guard.finish();
}

/// A panic must reap the server and join the reader before the test continues.
///
/// The joined flag changes only after `join` returns.
/// A finished thread and a joined thread look the same in `/proc`.
#[test]
#[requires(true)]
#[ensures(true)]
fn a_panic_inside_the_client_reaps_the_child_and_joins_the_reader() {
    let client = LspClient::spawn();
    let pid = client.process_id();
    let joined = client.reader_joined();
    let reaped = client.child_reaped();
    assert!(pid > 0, "the child has a process id");
    assert!(!reaped.load(Ordering::SeqCst), "the child is still live");
    assert!(
        !joined.load(Ordering::SeqCst),
        "the reader is not joined yet"
    );
    let caught = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let _client = client;
        panic!("planned panic inside the LSP client scope");
    }));
    assert!(caught.is_err(), "the planned panic reaches the test");
    assert!(reaped.load(Ordering::SeqCst), "the child was waited on");
    assert!(joined.load(Ordering::SeqCst), "the reader was joined");
    #[cfg(target_os = "linux")]
    assert!(
        !child_is_zombie_of_this_process(pid),
        "the child is not a zombie of this test"
    );
}

/// Read `/proc/<pid>/stat` and report a zombie whose parent is this process.
///
/// The command name can contain spaces.
/// The state follows the last `)`.
#[cfg(target_os = "linux")]
#[requires(pid > 0)]
#[ensures(true)]
fn child_is_zombie_of_this_process(pid: u32) -> bool {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    let Some(marker) = stat.rfind(')') else {
        return false;
    };
    let mut fields = stat[marker + 1..].split_whitespace();
    let Some(state) = fields.next() else {
        return false;
    };
    let Ok(ppid) = fields.next().unwrap_or("").parse::<u32>() else {
        return false;
    };
    state == "Z" && ppid == std::process::id()
}

#[test]
#[requires(true)]
#[ensures(true)]
fn an_unanswered_refresh_does_not_block_the_next_refresh() {
    let uri = "file:///refresh-order.jbo";
    let mut client = LspClient::spawn();
    initialize(&mut client, "utf-16", true);
    open_document_text(&mut client, uri, 1, "mi klama");

    let mut refreshes = Vec::new();
    let first = next_refresh_within(&mut client, Duration::from_secs(30))
        .expect("the first refresh arrives");
    refreshes.push(first);

    for (version, text) in [
        (2, "mi klama le zarci"),
        (3, "mi klama le zdani"),
        (4, "do klama"),
    ] {
        client.notify(
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": uri, "version": version },
                "contentChanges": [{ "text": text }]
            }),
        );
    }

    let deadline = Instant::now() + Duration::from_secs(60);
    let mut confirmed = false;
    while Instant::now() < deadline && !confirmed {
        let round_deadline = deadline.min(Instant::now() + Duration::from_secs(30));
        let request_id = client.start_request(
            "textDocument/diagnostic",
            json!({
                "textDocument": { "uri": uri },
                "identifier": "jbotci",
                "previousResultId": null
            }),
            round_deadline,
        );
        while let Some(message) = next_message_until(
            &client.messages,
            round_deadline,
            "a diagnostic response or a refresh",
        ) {
            if message.get("method").and_then(Value::as_str) == Some("workspace/diagnostic/refresh")
            {
                refreshes.push(message);
                continue;
            }
            if message.get("id") == Some(&json!(request_id)) && message.get("method").is_none() {
                let result_id = message
                    .get("result")
                    .and_then(|result| result.get("resultId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                confirmed = result_id.ends_with(":4:confirmed");
                break;
            }
        }
    }
    assert!(
        confirmed,
        "version 4 confirms while the first refresh is unanswered"
    );
    let second_refresh_deadline = Instant::now() + Duration::from_secs(15);
    while refreshes.len() < 2 {
        let Some(message) = next_message_until(
            &client.messages,
            second_refresh_deadline,
            "another workspace/diagnostic/refresh",
        ) else {
            break;
        };
        if message.get("method").and_then(Value::as_str) == Some("workspace/diagnostic/refresh") {
            refreshes.push(message);
        }
    }
    assert!(
        refreshes.len() >= 2,
        "a later edit sends another refresh while the first is unanswered"
    );
    assert_ne!(refreshes[0]["id"], refreshes[1]["id"]);

    for refresh in &refreshes {
        client.send(json!({
            "jsonrpc": "2.0",
            "id": refresh["id"],
            "result": null
        }));
    }
    let replay_deadline = Instant::now() + Duration::from_secs(1);
    while let Some(message) = next_message_until(
        &client.messages,
        replay_deadline,
        "a message in the refresh quiet window",
    ) {
        assert_ne!(
            message.get("method").and_then(Value::as_str),
            Some("workspace/diagnostic/refresh"),
            "a late answer must not replay a refresh"
        );
    }
    client.shutdown();
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|message| message.is_object()))]
fn next_refresh_within(client: &mut LspClient, timeout: Duration) -> Option<Value> {
    let deadline = Instant::now() + timeout;
    while let Some(message) = next_message_until(
        &client.messages,
        deadline,
        "the first workspace/diagnostic/refresh",
    ) {
        if message.get("method").and_then(Value::as_str) == Some("workspace/diagnostic/refresh") {
            return Some(message);
        }
    }
    None
}

#[test]
#[requires(true)]
#[ensures(true)]
fn stale_versions_are_rejected_full_sync_is_accepted_and_close_drops_state() {
    let mut client = LspClient::spawn();
    initialize(&mut client, "utf-16", true);
    open_document(&mut client, 10);

    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": DOCUMENT_URI, "version": 9 },
            "contentChanges": [{ "text": "mi klama" }]
        }),
    );
    let stale = pull_diagnostics(&mut client, None);
    let stale_result_id = stale["resultId"]
        .as_str()
        .expect("diagnostic result id")
        .to_owned();
    assert!(stale_result_id.ends_with(":10:confirmed"));
    assert!(
        stale["items"]
            .as_array()
            .is_some_and(|diagnostics| !diagnostics.is_empty())
    );

    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": DOCUMENT_URI, "version": 11 },
            "contentChanges": [{ "text": "mi klama" }]
        }),
    );
    let full_sync = pull_diagnostics(&mut client, Some(&stale_result_id));
    assert!(
        full_sync["resultId"]
            .as_str()
            .is_some_and(|result_id| result_id.contains(":11:"))
    );
    assert_eq!(full_sync["items"], json!([]));

    client.notify(
        "textDocument/didClose",
        json!({ "textDocument": { "uri": DOCUMENT_URI } }),
    );
    let closed = pull_diagnostics(&mut client, None);
    assert_eq!(closed["kind"], "full");
    assert_eq!(closed["items"], json!([]));
    assert!(closed.get("resultId").is_none());
    client.shutdown();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn save_and_unknown_notifications_do_not_kill_the_server() {
    let mut client = LspClient::spawn();
    initialize(&mut client, "utf-8", true);
    open_document(&mut client, 1);

    // Editors freely send save and workspace notifications the server does not
    // handle; LSP requires ignoring them. Before the unhandled-notification
    // fallback was installed, the first didSave killed the main loop and the
    // editor observed an EOF on stdout.
    client.notify(
        "textDocument/didSave",
        json!({ "textDocument": { "uri": DOCUMENT_URI } }),
    );
    client.notify(
        "textDocument/willSave",
        json!({ "textDocument": { "uri": DOCUMENT_URI }, "reason": 1 }),
    );
    client.notify(
        "workspace/didChangeConfiguration",
        json!({ "settings": {} }),
    );
    client.notify("custom/experimental", json!({ "payload": true }));

    let report = pull_diagnostics(&mut client, None);
    assert_eq!(report["kind"], "full");
    assert!(
        report["items"]
            .as_array()
            .is_some_and(|diagnostics| !diagnostics.is_empty()),
        "server must still answer diagnostics after ignoring unknown notifications"
    );
    client.shutdown();
}

/// Editors also spawn LSP servers over socket pairs or ptys rather than
/// pipes; the transport must fall back from the pipe-only fast path instead
/// of dying at startup.
#[cfg(unix)]
#[test]
#[requires(true)]
#[ensures(true)]
fn server_survives_socketpair_stdio() {
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;

    let (parent, child_end) = UnixStream::pair().expect("socketpair");
    let child_stdin = child_end.try_clone().expect("clone socket for child stdin");
    let child = Command::new(env!("CARGO_BIN_EXE_jbotci"))
        .arg("lsp")
        .stdin(Stdio::from(OwnedFd::from(child_stdin)))
        .stdout(Stdio::from(OwnedFd::from(child_end)))
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn jbotci lsp over socketpair");
    let process = Arc::new(Mutex::new(test_process::TestProcess::new(child)));
    let reader_stream = parent.try_clone().expect("clone socket for reads");
    let writer = lsp_stdin::StdinWriter::spawn(parent, Arc::clone(&process));
    let deadline = Instant::now() + LSP_MESSAGE_TIMEOUT;
    writer.write_until(
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "processId": null,
                "capabilities": {
                    "general": { "positionEncodings": ["utf-8"] }
                }
            }
        }),
        deadline,
    );

    let (messages, reader) = lsp_frame::spawn_lsp_reader(reader_stream);
    process.lock().expect("LSP process lock").add_reader(reader);
    let response = next_message_until(&messages, deadline, "the socketpair initialize response")
        .expect("LSP timed out waiting for the socketpair initialize response");
    assert_eq!(response["id"], 1);
    assert_eq!(
        response["result"]["capabilities"]["positionEncoding"],
        "utf-8"
    );

    // The server already answered.
    // One bounded stop reaps it.
    // A stop error fails this test.
    {
        let mut process = process.lock().expect("LSP process lock");
        process.kill_and_wait();
        process.join_readers_strict();
    }
    drop(writer);
}
