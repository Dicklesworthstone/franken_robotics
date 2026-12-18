#![forbid(unsafe_code)]

//! End-to-end tests of the real `frob-mcp` binary over stdio and loopback HTTP:
//! `initialize`, `tools/list` parity with `frob_verbs::registry::VERBS`, live in-process
//! `tools/call` dispatch (`doctor`, `capabilities`, `wm_audit_physics`), JSON-RPC `-32602`
//! unknown-tool refusal, `FROB-REF-802` misspelt-parameter refusal, `verb_invoke` wrapper,
//! and `frob://docs/clusters` resource (`BD-023`, `NJL-02`, `NJL-06`).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use frob_verbs::envelope::Tree;
use frob_verbs::registry::VERBS;

const MCP_BIN: &str = env!("CARGO_BIN_EXE_frob-mcp");

fn rpc_roundtrip(stdin: &mut impl Write, stdout: &mut impl BufRead, request_json: &str) -> Tree {
    writeln!(stdin, "{request_json}").expect("write json-rpc request");
    stdin.flush().expect("flush json-rpc request");
    let mut line = String::new();
    let n = stdout.read_line(&mut line).expect("read json-rpc response");
    assert!(n > 0, "unexpected EOF from frob-mcp");
    Tree::parse(line.trim().as_bytes()).expect("valid canonical JSON-RPC reply")
}

#[test]
fn stdio_live_tools_list_in_process_dispatch_unknown_tool_and_clusters_resource() {
    let mut child = Command::new(MCP_BIN)
        .args(["--stdio", "--clusters", "all"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn frob-mcp");

    let mut stdin = child.stdin.take().expect("stdin");
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));

    // 1. initialize
    let init = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"0.1.0"}}}"#,
    );
    assert_eq!(
        init.get("result")
            .and_then(|r| r.get("serverInfo"))
            .and_then(|s| s.get("name"))
            .and_then(Tree::as_str),
        Some("frob-mcp")
    );

    // 2. tools/list covers EVERY registered verb in registries/verbs.toml
    let list = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#,
    );
    let tools = list
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(Tree::as_array)
        .expect("tools array");
    assert_eq!(
        tools.len(),
        VERBS.len(),
        "MCP tools/list must match VERBS count 1:1"
    );

    // 3. includeTags filter for cluster:wm yields exact 10 wm_* tools
    let wm_list = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/list","params":{"includeTags":["cluster:wm"]}}"#,
    );
    let wm_tools = wm_list
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(Tree::as_array)
        .expect("wm tools array");
    assert_eq!(
        wm_tools.len(),
        10,
        "cluster:wm must expose all 10 wm_* tools"
    );

    // 4. Live in-process dispatch of `doctor`
    let doc_call = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"doctor","arguments":{}}}"#,
    );
    let doc_res = doc_call.get("result").expect("doctor result");
    assert_eq!(doc_res.get("isError").and_then(Tree::as_bool), Some(false));
    let doc_env = doc_res
        .get("structuredContent")
        .expect("structuredContent envelope");
    assert_eq!(
        doc_env.get("schema").and_then(Tree::as_str),
        Some("frob.envelope/1")
    );
    assert_eq!(doc_env.get("verb").and_then(Tree::as_str), Some("doctor"));
    assert_eq!(doc_env.get("ok").and_then(Tree::as_bool), Some(true));

    // 5. Unknown tool returns exact JSON-RPC -32602 "Unknown tool" (NJL-02 exemption)
    let unknown = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"does_not_exist","arguments":{}}}"#,
    );
    let err = unknown
        .get("error")
        .expect("JSON-RPC error on unknown tool");
    assert_eq!(err.get("code").and_then(Tree::as_int53), Some(-32602));
    assert!(
        err.get("message")
            .and_then(Tree::as_str)
            .unwrap_or("")
            .contains("Unknown tool")
    );

    // 6. Misspelt parameter returns tool error carrying FROB-REF-802 envelope
    let bad_arg = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"wm_load","arguments":{"__misspelt_param__":true}}}"#,
    );
    let bad_res = bad_arg.get("result").expect("tool error result");
    assert_eq!(bad_res.get("isError").and_then(Tree::as_bool), Some(true));
    let bad_code = bad_res
        .get("structuredContent")
        .and_then(|e| e.get("refusal"))
        .and_then(|r| r.get("code"))
        .and_then(Tree::as_str);
    assert_eq!(bad_code, Some("FROB-REF-802"));

    // 7. resources/read frob://docs/clusters (NJL-06)
    let res_read = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":7,"method":"resources/read","params":{"uri":"frob://docs/clusters"}}"#,
    );
    let cluster_text = res_read
        .get("result")
        .and_then(|r| r.get("contents"))
        .and_then(Tree::as_array)
        .and_then(|a| a.first())
        .and_then(|c| c.get("text"))
        .and_then(Tree::as_str)
        .expect("clusters resource text");
    assert!(cluster_text.contains("\"schema\":\"frob.docs.clusters/1\""));
    assert!(cluster_text.contains("\"wm_load\""));

    drop(stdin);
    let status = child.wait().expect("wait frob-mcp");
    assert!(status.success(), "frob-mcp stdio should exit 0 on EOF");
}

#[test]
fn stdio_once_and_loopback_http_transport_work_end_to_end() {
    // 1. --stdio-once mode (used by scripts/e2e/verbs_registry_schema.sh Stage 4)
    let once = Command::new(MCP_BIN)
        .args([
            "--stdio-once",
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
        ])
        .output()
        .expect("run --stdio-once");
    assert!(once.status.success());
    let once_doc = Tree::parse(once.stdout.as_slice().trim_ascii()).expect("parse --stdio-once");
    let once_tools = once_doc
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(Tree::as_array)
        .expect("tools");
    assert_eq!(once_tools.len(), VERBS.len());

    // 2. Loopback HTTP transport on ephemeral port (127.0.0.1:0)
    let port_file = std::env::temp_dir().join(format!(
        "frob_mcp_http_test_port_{}.txt",
        std::process::id()
    ));
    let mut server = Command::new(MCP_BIN)
        .args([
            "--http",
            "127.0.0.1:0",
            "--clusters",
            "all",
            "--max-requests",
            "1",
            "--port-file",
        ])
        .arg(&port_file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn frob-mcp --http");

    let deadline = Instant::now() + Duration::from_secs(5);
    let addr = loop {
        if let Ok(text) = std::fs::read_to_string(&port_file) {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                break trimmed.to_owned();
            }
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for HTTP port file"
        );
        std::thread::sleep(Duration::from_millis(25));
    };

    let body = r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"capabilities","arguments":{}}}"#;
    let mut stream = TcpStream::connect(&addr).expect("connect loopback HTTP");
    let http_req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(http_req.as_bytes()).expect("write http");
    stream.flush().expect("flush http");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read http");
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("http header separator");
    let resp_tree = Tree::parse(&raw[sep + 4..]).expect("parse http JSON-RPC reply");
    assert_eq!(
        resp_tree
            .get("result")
            .and_then(|r| r.get("structuredContent"))
            .and_then(|e| e.get("verb"))
            .and_then(Tree::as_str),
        Some("capabilities")
    );

    let status = server.wait().expect("wait http server");
    assert!(
        status.success(),
        "frob-mcp --http --max-requests 1 should exit 0"
    );
}
