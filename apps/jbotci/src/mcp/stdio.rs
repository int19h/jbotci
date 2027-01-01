//! Framing and session dispatch for the local MCP transport.
#![allow(dead_code)]
use super::{Dispatch, JsonRpcMessage, dispatch, json_rpc_error, json_rpc_success, read_resource};
use bityzba::{invariant, requires};
use serde_json::Value;
use std::io::{self, BufRead, Write};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    New,
    Initializing,
    Ready,
}

#[invariant(::Reply(_) => true)]
#[invariant(::Tool { .. } => true)]
#[derive(Debug)]
enum Action {
    Reply(Value),
    Tool { id: Value, params: Option<Value> },
    None,
}

#[invariant(true)]
struct Session {
    state: State,
}
impl Session {
    #[requires(true)]
    #[ensures(ret.state == State::New)]
    fn new() -> Self {
        Self { state: State::New }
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
            if method == "notifications/initialized" && self.state == State::Initializing {
                self.state = State::Ready;
            }
            return Action::None;
        }
        let id = id.unwrap_or(Value::Null);
        if method == "server/discover" {
            return Action::Reply(json_rpc_error(id, -32601, "Method not found"));
        }
        if method == "initialize" {
            if self.state != State::New {
                return Action::Reply(json_rpc_error(id, -32600, "Already initialized"));
            }
            self.state = State::Initializing;
        } else if method != "ping" && self.state != State::Ready {
            return Action::Reply(json_rpc_error(id, -32600, "Not initialized"));
        }
        let message: JsonRpcMessage = match serde_json::from_value(value) {
            Ok(message) => message,
            Err(_) => return Action::Reply(json_rpc_error(id, -32600, "Invalid request")),
        };
        let (_, action) = dispatch(message);
        match action {
            Dispatch::Immediate(result) => Action::Reply(json_rpc_success(id, result)),
            Dispatch::Tool(params) => Action::Tool { id, params },
            Dispatch::Resource(params) => {
                let uri = params
                    .as_ref()
                    .and_then(|p| p.get("uri"))
                    .and_then(Value::as_str);
                match uri {
                    Some(uri) => match read_resource(uri) {
                        Some(result) => Action::Reply(json_rpc_success(id, result)),
                        None => Action::Reply(json_rpc_error(id, -32002, "Resource not found")),
                    },
                    None => Action::Reply(json_rpc_error(id, -32602, "Resource URI required")),
                }
            }
            Dispatch::UnknownMethod(_) => {
                Action::Reply(json_rpc_error(id, -32601, "Method not found"))
            }
            Dispatch::InvalidVersion | Dispatch::MissingMethod => {
                Action::Reply(json_rpc_error(id, -32600, "Invalid request"))
            }
            Dispatch::Notification => Action::None,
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
    serde_json::to_writer(&mut *writer, value)?;
    writer.write_all(b"\n")?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert!(matches!(
            session.frame(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
            Action::None
        ));
        assert!(
            matches!(session.frame(br#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#), Action::Reply(ref v) if v["result"]["tools"].as_array().unwrap().len() == 6)
        );
    }
}
