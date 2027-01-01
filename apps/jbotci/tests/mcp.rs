#[allow(unused_imports)]
use bityzba::{ensures, requires};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
#[path = "support/test_process.rs"]
mod test_process;

#[test]
#[requires(true)]
#[ensures(true)]
fn transcript_over_stdio() {
    let data = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_jbotci"))
        .args(["--color=always", "mcp"])
        .env("JBOTCI_EMBEDDING_MODEL_DIR", data.path())
        .env("JBOTCI_EMBEDDING_INDEX_DIR", data.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let mut process = test_process::TestProcess::new(child);
    let (lines_tx, lines) = mpsc::channel();
    process.add_reader(std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if lines_tx.send(line.unwrap()).is_err() {
                break;
            }
        }
    }));
    let (stderr_tx, errors) = mpsc::channel();
    process.add_reader(std::thread::spawn(move || {
        let mut text = String::new();
        stderr.read_to_string(&mut text).unwrap();
        let _ = stderr_tx.send(text);
    }));
    let send = |input: &mut std::process::ChildStdin, value: Value| {
        writeln!(input, "{value}").unwrap();
        input.flush().unwrap();
    };
    let receive = || -> Value {
        let line = lines
            .recv_timeout(Duration::from_secs(60))
            .expect("MCP reply");
        serde_json::from_str(&line).expect("compact JSON line")
    };
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","id":0,"method":"server/discover"}),
    );
    assert_eq!(receive()["error"]["code"], -32601);
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"probe","version":"1"}}}),
    );
    let response = receive();
    assert_eq!(response["id"], 1);
    assert_eq!(response["result"]["protocolVersion"], "2025-06-18");
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    );
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","id":"t","method":"tools/list"}),
    );
    let response = receive();
    assert_eq!(response["id"], "t");
    assert_eq!(response["result"]["tools"].as_array().unwrap().len(), 6);
    let common = jbotci_cli::mcp::dispatch(
        serde_json::from_value(json!({"jsonrpc":"2.0","id":"t","method":"tools/list"})).unwrap(),
    )
    .1;
    let jbotci_cli::mcp::Dispatch::Immediate(expected) = common else {
        panic!("tools list")
    };
    assert_eq!(response["result"], expected);
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","id":2,"method":"resources/list"}),
    );
    assert_eq!(
        receive()["result"]["resources"].as_array().unwrap().len(),
        6
    );
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","id":3,"method":"resources/read","params":{"uri":"skill://lojban/SKILL.md"}}),
    );
    assert_eq!(
        receive()["result"]["contents"][0]["text"],
        include_str!("../resources/skills/lojban/SKILL.md")
    );
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"gentufa","arguments":{"text":"mi klama","show-defs":false},"_meta":{"progressToken":7}}}),
    );
    let response = receive();
    assert_eq!(response["id"], 4);
    let text = response["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("k:x1→") && text.contains("mi"), "{text}");
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"cukta","arguments":{"query":"relative clause"}}}),
    );
    let response = receive();
    assert_eq!(response["id"], 5);
    assert_eq!(response["result"]["isError"], true);
    assert!(response.to_string().contains("jbotci setup --embedding"));
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"vlacku","arguments":{"query":"klama"}}}),
    );
    let response = receive();
    assert_eq!(response["id"], 6);
    assert!(response.to_string().contains("x2"));
    stdin
        .write_all(b"{bad}\r\n{\"jsonrpc\":\"2.0\",\"id\":null,\"method\":\"ping\"}\n")
        .unwrap();
    assert_eq!(receive()["error"]["code"], -32700);
    assert_eq!(receive()["error"]["code"], -32600);
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","id":8,"method":"resources/read","params":{"uri":"skill://missing"}}),
    );
    assert_eq!(receive()["error"]["code"], -32602);
    send(
        &mut stdin,
        json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"vlasei","arguments":[]}}),
    );
    assert_eq!(receive()["error"]["code"], -32602);
    send(&mut stdin, json!({"jsonrpc":"2.0","id":7,"method":"ping"}));
    assert_eq!(receive(), json!({"jsonrpc":"2.0","id":7,"result":{}}));
    for (id, tool, arguments) in [
        (20, "vlasei", json!({"text":""})),
        (21, "vlasei", json!({"text":"-"})),
        (
            22,
            "gentufa",
            json!({"text":"mi klama kei", "show-defs":false}),
        ),
        (
            23,
            "gentufa",
            json!({"text":"mi klama \u{e000}", "show-defs":false}),
        ),
        (24, "gentufa", json!({"text":"mi klama", "format":"json"})),
        (25, "gentufa", json!({"text":"mi klama", "format":"svg"})),
        (26, "gentufa", json!({"text":"mi klama", "format":"png"})),
        (
            27,
            "gentufa",
            json!({"text":format!("mi klama{}", " ".repeat(4001)), "show-defs":false}),
        ),
    ] {
        send(
            &mut stdin,
            json!({"jsonrpc":"2.0", "id":id, "method":"tools/call", "params":{"name":tool,"arguments":arguments}}),
        );
        let response = receive();
        assert_eq!(response["id"], id);
        assert!(response.get("result").is_some());
        if id == 26 {
            assert_eq!(response["result"]["content"][0]["type"], "image");
        }
        if id == 27 {
            assert_ne!(response["result"]["isError"], true);
        }
    }
    drop(stdin);
    assert!(
        process
            .wait_until(Instant::now() + Duration::from_secs(60))
            .unwrap()
            .unwrap()
            .success()
    );
    assert_eq!(errors.recv_timeout(Duration::from_secs(60)).unwrap(), "");
    assert!(lines.recv_timeout(Duration::from_secs(60)).is_err());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn benchmark_is_rejected() {
    let output = Command::new(env!("CARGO_BIN_EXE_jbotci"))
        .args(["--benchmark=2", "mcp"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--benchmark"));
}
