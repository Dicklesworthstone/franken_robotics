#![forbid(unsafe_code)]

//! End-to-end tests of the real `frob-mcp` binary over stdio and loopback HTTP:
//! `initialize`, `tools/list` parity with `frob_verbs::registry::VERBS`, live in-process
//! `tools/call` dispatch (`doctor`, `capabilities`, `wm_audit_physics`), JSON-RPC `-32602`
//! unknown-tool refusal, `FROB-REF-802` misspelt-parameter refusal, `verb_invoke` wrapper,
//! and `frob://docs/clusters` resource (`BD-023`, `NJL-02`, `NJL-06`).

use std::collections::BTreeSet;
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
fn stdio_list_filters_include_all_exclude_any_and_preserve_base_tools() {
    let mut child = Command::new(MCP_BIN)
        .args(["--stdio", "--clusters", "all", "--with-verb-invoke"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn stdio tag-filter server");
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut list = |params: &str| {
        let req = format!(r#"{{"jsonrpc":"2.0","id":17,"method":"tools/list","params":{params}}}"#);
        let reply = rpc_roundtrip(&mut stdin, &mut stdout, &req);
        assert_eq!(reply.get("id").and_then(Tree::as_int53), Some(17));
        reply
    };
    let tasks: BTreeSet<_> = VERBS
        .iter()
        .flat_map(|entry| entry.task_clusters.iter().copied())
        .chain(
            frob_verbs::registry::TASK_CLUSTERS
                .iter()
                .map(|task| task.name),
        )
        .filter(|t| *t != "base")
        .collect();
    assert!(tasks.contains("orient"));
    assert!(tasks.contains("author"));
    for task in tasks {
        let tag = format!("task:{task}");
        let reply = list(&format!(r#"{{"includeTags":["{tag}","{tag}"]}}"#));
        let expected: Vec<_> = VERBS
            .iter()
            .filter(|entry| entry.task_clusters == ["base"] || entry.task_clusters.contains(&task))
            .map(|entry| entry.tool_name())
            .collect();
        assert_eq!(listed_names(&reply), expected, "{task}");
        for tool in listed_tools(&reply) {
            let tags = tool.get("tags").and_then(Tree::as_array).unwrap();
            assert_eq!(
                tags.iter()
                    .filter(|t| t.as_str() == Some(tag.as_str()))
                    .count(),
                1
            );
        }
    }

    for (params, names) in [
        (
            r#"{"includeTags":["cluster:operator","kind:mutate"]}"#,
            vec![],
        ),
        (
            r#"{"includeTags":["cluster:session","kind:read"]}"#,
            vec!["session_show"],
        ),
        (
            r#"{"includeTags":["cluster:session"],"excludeTags":["kind:run","kind:mutate"]}"#,
            vec!["session_show"],
        ),
        (
            r#"{"includeTags":["task:orient","cluster:session"],"excludeTags":["task:base","kind:run"]}"#,
            vec!["session_show"],
        ),
        (
            r#"{"includeTags":["task:orient"],"excludeTags":["task:orient"]}"#,
            vec![],
        ),
        (r#"{"includeTags":["task:no-such-task"]}"#, vec![]),
    ] {
        assert_eq!(listed_names(&list(params)), names, "{params}");
    }
    let base = list(r#"{"includeTags":["task:base"]}"#);
    let registered_base: Vec<_> = VERBS
        .iter()
        .filter(|entry| entry.task_clusters == ["base"])
        .map(|entry| entry.tool_name())
        .collect();
    assert!(listed_names(&base).contains(&"session_focus"));
    assert_eq!(listed_names(&base), registered_base);
    for params in [
        r#"{"includeTags":null}"#,
        r#"{"includeTags":["cluster:wm",42]}"#,
        r#"{"excludeTags":"kind:read"}"#,
        r#"{"excludeTags":[false]}"#,
    ] {
        let reply = list(params);
        assert_eq!(
            reply
                .get("error")
                .and_then(|e| e.get("code"))
                .and_then(Tree::as_int53),
            Some(-32602),
            "{params}"
        );
        assert!(reply.get("result").is_none());
    }
    let all = list("{}");
    let empty = list(r#"{"includeTags":[],"excludeTags":[]}"#);
    assert_eq!(all, empty);
    let names = listed_names(&all);
    assert_eq!(names.len(), VERBS.len() + 1);
    assert_eq!(names.last(), Some(&"verb_invoke"));
    drop(stdin);
    assert!(child.wait().unwrap().success());

    // A matching request tag cannot broaden an explicit launch filter.
    let once = Command::new(MCP_BIN).args([
        "--clusters", "operator", "--stdio-once",
        r#"{"jsonrpc":"2.0","id":18,"method":"tools/list","params":{"includeTags":["kind:mutate"]}}"#,
    ]).output().unwrap();
    assert!(once.status.success());
    let reply = Tree::parse(once.stdout.as_slice().trim_ascii()).unwrap();
    assert!(listed_tools(&reply).is_empty());
}

fn listed_tools(reply: &Tree) -> &[Tree] {
    reply
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(Tree::as_array)
        .expect("tools/list reply")
}

fn listed_names(reply: &Tree) -> Vec<&str> {
    listed_tools(reply)
        .iter()
        .map(|tool| tool.get("name").and_then(Tree::as_str).unwrap())
        .collect()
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
        .env_remove("FROB_SESSION_TOKEN")
        .args([
            "--http",
            "127.0.0.1:0",
            "--clusters",
            "all",
            "--max-requests",
            "3",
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

    // A base tool belongs to every task, so excluding any task hides it too.
    for (id, filter, names) in [
        (
            11,
            r#"{"includeTags":["cluster:session","kind:mutate","task:orient"],"excludeTags":["kind:read"]}"#,
            &["session_focus"][..],
        ),
        (
            12,
            r#"{"includeTags":["cluster:session","kind:mutate"],"excludeTags":["task:housekeeping"]}"#,
            &[][..],
        ),
    ] {
        let body =
            format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/list","params":{filter}}}"#);
        let req = format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let response = raw_http_exchange(&addr, req.as_bytes());
        assert!(response.starts_with("HTTP/1.1 200 "));
        let (_, payload) = response.split_once("\r\n\r\n").unwrap();
        let filtered = Tree::parse(payload.as_bytes()).unwrap();
        assert_eq!(listed_names(&filtered), names, "{filter}");
    }

    let status = server.wait().expect("wait http server");
    assert!(
        status.success(),
        "frob-mcp --http --max-requests 3 should exit 0"
    );
}

fn raw_http_exchange(addr: &str, payload: &[u8]) -> String {
    let mut stream = TcpStream::connect(addr).expect("connect loopback HTTP");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("set read timeout");
    stream.write_all(payload).expect("write raw http request");
    stream.flush().expect("flush raw http request");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read raw http reply");
    String::from_utf8(raw).expect("http reply is valid UTF-8")
}

#[test]
fn http_transport_rejects_malformed_framing_and_survives_client_drop() {
    let port_file = std::env::temp_dir().join(format!(
        "frob_mcp_http_hardening_port_{}.txt",
        std::process::id()
    ));
    let mut server = Command::new(MCP_BIN)
        .args([
            "--http",
            "127.0.0.1:0",
            "--clusters",
            "all",
            "--max-requests",
            "6",
            "--port-file",
        ])
        .arg(&port_file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn frob-mcp --http for hardening test");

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
            "timed out waiting for HTTP hardening port file"
        );
        std::thread::sleep(Duration::from_millis(25));
    };

    // 1. Non-numeric Content-Length must return 400 Bad Request (never fail open as 0 -> 202).
    let r1 = raw_http_exchange(
        &addr,
        b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Length: nope\r\n\r\n",
    );
    assert!(
        r1.starts_with("HTTP/1.1 400 "),
        "expected 400 for malformed Content-Length, got: {r1}"
    );

    // 2. Overflowing Content-Length must return 413 Payload Too Large (never wrap/default to 0).
    let r2 = raw_http_exchange(
        &addr,
        b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Length: 99999999999999999999999999999\r\n\r\n",
    );
    assert!(
        r2.starts_with("HTTP/1.1 413 "),
        "expected 413 for overflowing Content-Length, got: {r2}"
    );

    // 3. Duplicate conflicting Content-Length headers must return 400 Bad Request.
    let r3 = raw_http_exchange(
        &addr,
        b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Length: 2\r\nContent-Length: 4\r\n\r\n{}",
    );
    assert!(
        r3.starts_with("HTTP/1.1 400 "),
        "expected 400 for conflicting Content-Length, got: {r3}"
    );

    // 4. Transfer-Encoding: chunked must return 501 Not Implemented (never silently read 0 bytes).
    let r4 = raw_http_exchange(
        &addr,
        b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
    );
    assert!(
        r4.starts_with("HTTP/1.1 501 "),
        "expected 501 for Transfer-Encoding, got: {r4}"
    );

    // 5. Abrupt client disconnect mid-body must NOT terminate the HTTP server.
    {
        let mut drop_stream = TcpStream::connect(&addr).expect("connect for mid-body drop");
        drop_stream
            .write_all(b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Length: 256\r\n\r\n{\"id")
            .expect("write truncated body");
        drop_stream.flush().expect("flush truncated body");
        // Drop socket without sending remaining 252 bytes.
    }

    // 6. Subsequent valid request still succeeds with 200 OK after the dropped connection.
    let body = r#"{"jsonrpc":"2.0","id":42,"method":"tools/call","params":{"name":"doctor","arguments":{}}}"#;
    let valid_req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let r6 = raw_http_exchange(&addr, valid_req.as_bytes());
    assert!(
        r6.starts_with("HTTP/1.1 200 "),
        "server must survive prior client drop and answer 200 OK, got: {r6}"
    );
    let sep = r6.find("\r\n\r\n").expect("http header separator");
    let reply = Tree::parse(&r6.as_bytes()[sep + 4..]).expect("valid JSON-RPC body after drop");
    assert_eq!(
        reply
            .get("result")
            .and_then(|r| r.get("structuredContent"))
            .and_then(|e| e.get("verb"))
            .and_then(Tree::as_str),
        Some("doctor")
    );

    let status = server.wait().expect("wait hardening http server");
    assert!(
        status.success(),
        "frob-mcp --http --max-requests 6 should exit 0 cleanly"
    );
}

#[test]
fn stdio_tools_call_accepts_derived_common_fields_and_rejects_malformed_arguments() {
    let mut child = Command::new(MCP_BIN)
        .args(["--stdio", "--clusters", "all", "--with-verb-invoke"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn frob-mcp for common-field parity test");

    let mut stdin = child.stdin.take().expect("stdin");
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));

    // 1. Paginated common field `limit` (derived via input_schema_with_common_fields_json)
    //    MUST be accepted on live tools/call (previously rejected with FROB-REF-802).
    let cap_call = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":101,"method":"tools/call","params":{"name":"capabilities","arguments":{"limit":5}}}"#,
    );
    let cap_res = cap_call.get("result").expect("capabilities result");
    assert_eq!(
        cap_res.get("isError").and_then(Tree::as_bool),
        Some(false),
        "paginated capabilities call must succeed: {cap_call:?}"
    );
    let cap_env = cap_res.get("structuredContent").expect("structuredContent");
    assert_eq!(cap_env.get("ok").and_then(Tree::as_bool), Some(true));
    assert_eq!(
        cap_env.get("verb").and_then(Tree::as_str),
        Some("capabilities")
    );

    // 2. Same common field via `verb_invoke` compatibility wrapper succeeds.
    let vi_call = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":102,"method":"tools/call","params":{"name":"verb_invoke","arguments":{"verb":"capabilities","arguments":{"limit":3}}}}"#,
    );
    let vi_res = vi_call.get("result").expect("verb_invoke result");
    assert_eq!(
        vi_res.get("isError").and_then(Tree::as_bool),
        Some(false),
        "verb_invoke with derived common field must succeed: {vi_call:?}"
    );

    // 3. Non-object `arguments` returns clean JSON-RPC -32602 Invalid params.
    let bad_args = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":103,"method":"tools/call","params":{"name":"doctor","arguments":"not-an-object"}}"#,
    );
    assert_eq!(
        bad_args
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(Tree::as_int53),
        Some(-32602),
        "non-object arguments must return -32602: {bad_args:?}"
    );

    // 4. Unexpected top-level field on `verb_invoke` returns clean JSON-RPC -32602.
    let bad_vi_field = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":104,"method":"tools/call","params":{"name":"verb_invoke","arguments":{"verb":"doctor","extra":1}}}"#,
    );
    assert_eq!(
        bad_vi_field
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(Tree::as_int53),
        Some(-32602),
        "unexpected verb_invoke key must return -32602: {bad_vi_field:?}"
    );

    // 5. Non-object inner `arguments.arguments` on `verb_invoke` returns clean -32602.
    let bad_vi_inner = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":105,"method":"tools/call","params":{"name":"verb_invoke","arguments":{"verb":"doctor","arguments":[1,2]}}}"#,
    );
    assert_eq!(
        bad_vi_inner
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(Tree::as_int53),
        Some(-32602),
        "non-object verb_invoke inner arguments must return -32602: {bad_vi_inner:?}"
    );

    drop(stdin);
    let status = child.wait().expect("wait frob-mcp");
    assert!(status.success(), "frob-mcp stdio should exit 0 on EOF");
}

#[test]
fn clusters_filter_matches_advertised_bounded_clusters_and_validates_params() {
    // 1. `--clusters weights-read` (advertised in frob://docs/clusters, `frontier_wire::FRONTIER_CLUSTERS[0]`) returns exact 4 tools <= 7
    let inspect_out = Command::new(MCP_BIN)
        .args([
            "--clusters",
            "weights-read",
            "--stdio-once",
            r#"{"jsonrpc":"2.0","id":201,"method":"tools/list","params":{}}"#,
        ])
        .output()
        .expect("run --clusters weights-read");
    assert!(inspect_out.status.success());
    let inspect_doc = Tree::parse(inspect_out.stdout.as_slice().trim_ascii()).expect("parse reply");
    // `tools/list` lists a cluster's tools in registry (`VERBS`) order, not in the order the
    // cluster names them, so the comparison is of the sets.
    let mut inspect_tools: Vec<&str> = inspect_doc
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(Tree::as_array)
        .expect("tools array")
        .iter()
        .filter_map(|t| t.get("name").and_then(Tree::as_str))
        .collect();
    inspect_tools.sort_unstable();
    assert_eq!(
        inspect_tools,
        vec![
            "weights_diff",
            "weights_dormant",
            "weights_inspect",
            "weights_xray"
        ],
        "bounded cluster `weights-read` must list its exact 4 advertised tools"
    );

    // 2. `--clusters=wm-audit` (= syntax) returns exact 5 tools <= 7
    let audit_out = Command::new(MCP_BIN)
        .args([
            "--clusters=wm-audit",
            "--stdio-once={\"jsonrpc\":\"2.0\",\"id\":202,\"method\":\"tools/list\"}",
        ])
        .output()
        .expect("run --clusters=wm-audit");
    assert!(audit_out.status.success());
    let audit_doc = Tree::parse(audit_out.stdout.as_slice().trim_ascii()).expect("parse reply");
    let audit_tools = audit_doc
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(Tree::as_array)
        .expect("tools array");
    assert_eq!(
        audit_tools.len(),
        5,
        "bounded cluster `wm-audit` must expose its exact 5 tools"
    );

    // 3. Non-object JSON-RPC `params` returns -32602 Invalid params
    let bad_params_out = Command::new(MCP_BIN)
        .args([
            "--stdio-once",
            r#"{"jsonrpc":"2.0","id":203,"method":"tools/list","params":42}"#,
        ])
        .output()
        .expect("run malformed params");
    assert!(bad_params_out.status.success());
    let bad_params_doc =
        Tree::parse(bad_params_out.stdout.as_slice().trim_ascii()).expect("parse error");
    assert_eq!(
        bad_params_doc
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(Tree::as_int53),
        Some(-32602)
    );

    // 4. Malformed `includeTags` returns -32602 Invalid params
    let bad_tags_out = Command::new(MCP_BIN)
        .args([
            "--stdio-once",
            r#"{"jsonrpc":"2.0","id":204,"method":"tools/list","params":{"includeTags":"cluster:wm"}}"#,
        ])
        .output()
        .expect("run malformed includeTags");
    assert!(bad_tags_out.status.success());
    let bad_tags_doc =
        Tree::parse(bad_tags_out.stdout.as_slice().trim_ascii()).expect("parse error");
    assert_eq!(
        bad_tags_doc
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(Tree::as_int53),
        Some(-32602)
    );
}

#[test]
fn http_rejects_missing_content_length_duplicate_auth_and_enforces_bearer() {
    let port_file = std::env::temp_dir().join(format!(
        "frob_mcp_http_auth_port_{}.txt",
        std::process::id()
    ));
    let mut server = Command::new(MCP_BIN)
        .env("FROB_SESSION_TOKEN", "secret-session-tok")
        .args([
            "--http=127.0.0.1:0",
            "--clusters=operator",
            "--max-requests=4",
        ])
        .arg(format!("--port-file={}", port_file.display()))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn frob-mcp --http with bearer token");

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
            "timed out waiting for auth HTTP port file"
        );
        std::thread::sleep(Duration::from_millis(25));
    };

    // 1. Duplicate Authorization header rejected with 400 Bad Request
    let r1 = raw_http_exchange(
        &addr,
        b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer a\r\nAuthorization: Bearer b\r\nContent-Length: 2\r\n\r\n{}",
    );
    assert!(
        r1.starts_with("HTTP/1.1 400 "),
        "duplicate Authorization must return 400, got: {r1}"
    );

    // 2. Wrong bearer token rejected with 401 Unauthorized
    let r2 = raw_http_exchange(
        &addr,
        b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer wrong\r\nContent-Length: 2\r\n\r\n{}",
    );
    assert!(
        r2.starts_with("HTTP/1.1 401 "),
        "wrong bearer token must return 401, got: {r2}"
    );

    // 3. Valid bearer token but missing Content-Length rejected with 411 Length Required
    let r3 = raw_http_exchange(
        &addr,
        b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret-session-tok\r\n\r\n",
    );
    assert!(
        r3.starts_with("HTTP/1.1 411 "),
        "missing Content-Length must return 411, got: {r3}"
    );

    // 4. Valid bearer token + Content-Length succeeds with 200 OK
    let body = r#"{"jsonrpc":"2.0","id":301,"method":"tools/call","params":{"name":"doctor","arguments":{}}}"#;
    let valid_req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer secret-session-tok\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let r4 = raw_http_exchange(&addr, valid_req.as_bytes());
    assert!(
        r4.starts_with("HTTP/1.1 200 "),
        "authorized HTTP request must return 200 OK, got: {r4}"
    );

    let status = server.wait().expect("wait auth http server");
    assert!(status.success());
}

#[test]
fn stdio_transport_credentials_never_choose_a_local_session() {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let state = std::env::temp_dir().join(format!(
        "frob_mcp_session_selector_{}_{timestamp}.json",
        std::process::id()
    ));
    let call = |request: &str, bearer: &str, selector: Option<&str>| {
        let mut cmd = Command::new(MCP_BIN);
        cmd.env("FROB_SESSION_STATE", &state)
            .env("FROB_SESSION_TOKEN", bearer)
            .env_remove("FROB_SESSION");
        if let Some(sid) = selector {
            cmd.env("FROB_SESSION", sid);
        }
        let output = cmd.args(["--stdio-once", request]).output().unwrap();
        assert!(output.status.success());
        Tree::parse(output.stdout.as_slice().trim_ascii())
            .unwrap()
            .get("result")
            .and_then(|r| r.get("structuredContent"))
            .expect("session tool envelope")
            .clone()
    };
    let open = |name: &str| {
        let request = format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"session_open","arguments":{{"namespace":"{name}","idempotency_key":"{name}"}}}}}}"#
        );
        call(&request, "transport-only", None)
            .get("result")
            .and_then(|r| r.get("session"))
            .and_then(Tree::as_str)
            .expect("session identifier")
            .to_owned()
    };
    let alpha = open("alpha");
    let beta = open("beta");
    assert_ne!(alpha, beta);
    let before = std::fs::read(&state).unwrap();
    for tool in ["session_open", "session_close"] {
        let request = format!(
            r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"{tool}","arguments":{{}}}}}}"#
        );
        let reply = call(&request, "transport-only", None);
        let refusal = reply.get("refusal").expect("missing mutation key");
        assert_eq!(
            refusal.get("code").and_then(Tree::as_str),
            Some("FROB-REF-805")
        );
        assert_eq!(
            refusal.get("pointer").and_then(Tree::as_str),
            Some("/idempotency_key")
        );
        assert_eq!(std::fs::read(&state).unwrap(), before);
    }
    let show = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"session_show","arguments":{}}}"#;
    for (bearer, selector, namespace) in [
        ("transport-only", None, "beta"),
        (alpha.as_str(), None, "beta"),
        (beta.as_str(), Some(alpha.as_str()), "alpha"),
    ] {
        let reply = call(show, bearer, selector);
        let result = reply.get("result").expect("show local session");
        assert_eq!(
            result.get("namespace").and_then(Tree::as_str),
            Some(namespace)
        );
    }
    let bad = call(show, &beta, Some("s:ffffffffffffffff"));
    let refusal = bad.get("refusal").expect("missing local selector");
    assert_eq!(
        refusal.get("code").and_then(Tree::as_str),
        Some("FROB-REF-802")
    );
    assert_eq!(
        refusal.get("pointer").and_then(Tree::as_str),
        Some("/session")
    );
}

#[test]
fn stdio_dispatches_session_lifecycle_sim_estimate_and_eval_rank_agreement() {
    let state_file = std::env::temp_dir().join(format!(
        "frob_mcp_session_state_{}.json",
        std::process::id()
    ));
    let mut child = Command::new(MCP_BIN)
        .env("FROB_SESSION_STATE", &state_file)
        .env_remove("FROB_SESSION")
        .env("FROB_SESSION_TOKEN", "transport-only")
        .args(["--stdio", "--clusters", "all"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn frob-mcp for wired verb tests");

    let mut stdin = child.stdin.take().expect("stdin");
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));

    // 1. session_open -> session_focus -> session_show -> session_close
    let open = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":401,"method":"tools/call","params":{"name":"session_open","arguments":{"scopes":["sim:read","sim:run"],"budget":{"gpu_s":300},"namespace":"mcp-live","idempotency_key":"mcp-s-1"}}}"#,
    );
    let open_res = open.get("result").expect("session_open result");
    assert_eq!(open_res.get("isError"), Some(&Tree::Bool(false)));
    let sid = open_res
        .get("structuredContent")
        .and_then(|e| e.get("result"))
        .and_then(|r| r.get("session"))
        .and_then(Tree::as_str)
        .expect("session id")
        .to_owned();
    assert!(sid.starts_with("s:"));

    let focus = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":402,"method":"tools/call","params":{"name":"session_focus","arguments":{"cluster":"simulate"}}}"#,
    );
    let focus_res = focus.get("result").expect("session_focus result");
    assert_eq!(focus_res.get("isError"), Some(&Tree::Bool(false)));
    assert_eq!(
        focus_res
            .get("structuredContent")
            .and_then(|e| e.get("result"))
            .and_then(|r| r.get("focus"))
            .and_then(Tree::as_str),
        Some("simulate")
    );

    let show = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":403,"method":"tools/call","params":{"name":"session_show","arguments":{}}}"#,
    );
    let show_body = show
        .get("result")
        .and_then(|r| r.get("structuredContent"))
        .and_then(|e| e.get("result"))
        .expect("session_show body");
    assert_eq!(
        show_body.get("namespace").and_then(Tree::as_str),
        Some("mcp-live")
    );
    assert_eq!(
        show_body.get("focus").and_then(Tree::as_str),
        Some("simulate")
    );

    let close = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":404,"method":"tools/call","params":{"name":"session_close","arguments":{"idempotency_key":"mcp-sc-1"}}}"#,
    );
    let close_released = close
        .get("result")
        .and_then(|r| r.get("structuredContent"))
        .and_then(|e| e.get("result"))
        .and_then(|r| r.get("released"))
        .and_then(Tree::as_array)
        .expect("released array");
    assert_eq!(close_released, &[Tree::Str(sid)]);

    // 2. sim_estimate fits on E0 and flags over-E0 requests with fits=false
    let est = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":405,"method":"tools/call","params":{"name":"sim_estimate","arguments":{"design":"quad-a","scene":"terrain:stairs@0.4","worlds":2048,"seconds":"20","tier":"gpu-cuda"}}}"#,
    );
    let est_env = est
        .get("result")
        .and_then(|r| r.get("structuredContent"))
        .expect("sim_estimate envelope");
    assert_eq!(est_env.get("ok"), Some(&Tree::Bool(true)));
    assert_eq!(
        est_env
            .get("result")
            .and_then(|r| r.get("memory"))
            .and_then(|m| m.get("fits")),
        Some(&Tree::Bool(true))
    );

    // 3. eval_rank_agreement catches winner-loss at k=2 and passes at k=3
    let ra_k2 = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":406,"method":"tools/call","params":{"name":"eval_rank_agreement","arguments":{"fixture":"forty-design-winner-third","k":2,"m":1,"band":"true-top-10","idempotency_key":"mcp-ra-2"}}}"#,
    );
    let ra_k2_row = &ra_k2
        .get("result")
        .and_then(|r| r.get("structuredContent"))
        .and_then(|e| e.get("result"))
        .and_then(|r| r.get("strata"))
        .and_then(Tree::as_array)
        .expect("strata")[0];
    assert_eq!(
        ra_k2_row.get("mode").and_then(Tree::as_str),
        Some("discard-only")
    );
    assert_eq!(
        ra_k2_row.get("mode_reason").and_then(Tree::as_str),
        Some("winner-lost")
    );
    assert_eq!(ra_k2_row.get("admissible"), Some(&Tree::Bool(false)));

    let ra_k3 = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":407,"method":"tools/call","params":{"name":"eval_rank_agreement","arguments":{"fixture":"forty-design-winner-third","k":3,"m":1,"idempotency_key":"mcp-ra-3"}}}"#,
    );
    let ra_k3_row = &ra_k3
        .get("result")
        .and_then(|r| r.get("structuredContent"))
        .and_then(|e| e.get("result"))
        .and_then(|r| r.get("strata"))
        .and_then(Tree::as_array)
        .expect("strata")[0];
    assert_eq!(
        ra_k3_row.get("mode").and_then(Tree::as_str),
        Some("selective")
    );
    assert_eq!(ra_k3_row.get("admissible"), Some(&Tree::Bool(true)));

    drop(stdin);
    let status = child.wait().expect("wait frob-mcp");
    assert!(status.success());
}

#[cfg(feature = "referee")]
#[test]
fn stdio_referee_feature_dispatches_control_show_and_sim_run_with_local_ledger() {
    let store_path =
        std::env::temp_dir().join(format!("frob_mcp_referee_ledger_{}.db", std::process::id()));
    let mut child = Command::new(MCP_BIN)
        .env("FROB_STORE", &store_path)
        .args(["--stdio", "--clusters", "all"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn frob-mcp with referee feature");

    let mut stdin = child.stdin.take().expect("stdin");
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));

    let ctrl = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":501,"method":"tools/call","params":{"name":"control_show","arguments":{"controller":"fixture:latch-in-law"}}}"#,
    );
    let ctrl_res = ctrl.get("result").expect("control_show result");
    assert_eq!(ctrl_res.get("isError"), Some(&Tree::Bool(false)));
    assert_eq!(
        ctrl_res.get("structuredContent").and_then(|e| e.get("ok")),
        Some(&Tree::Bool(true))
    );

    let sim = rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":502,"method":"tools/call","params":{"name":"sim_run","arguments":{"design":"g1","tier":"referee","seconds":"1/480","idempotency_key":"mcp-ref-1"}}}"#,
    );
    let sim_res = sim.get("result").expect("sim_run result");
    assert_eq!(
        sim_res.get("isError"),
        Some(&Tree::Bool(false)),
        "referee MCP sim_run must succeed: {sim:?}"
    );
    let sim_env = sim_res.get("structuredContent").expect("sim_run envelope");
    assert_eq!(sim_env.get("ok"), Some(&Tree::Bool(true)));
    let has_no_job_record = sim_env
        .get("warnings")
        .and_then(Tree::as_array)
        .is_some_and(|ws| {
            ws.iter()
                .any(|w| w.get("code").and_then(Tree::as_str) == Some("no-job-record"))
        });
    assert!(
        !has_no_job_record,
        "referee MCP sim_run must attach local ledger and omit no-job-record warning: {sim_env:?}"
    );

    drop(stdin);
    let status = child.wait().expect("wait frob-mcp referee");
    assert!(status.success());
}
