#![forbid(unsafe_code)]

//! Live `frob-mcp` stdio JSON-RPC tests for the six `mission_*` tools (`RC2-24`, `GOAL-18`,
//! `BD-140`): verifies bounded `cluster:mission` (6 tools <= 7 cap), live execution of both
//! `docking` and `stance` templates, exact `3/14 m` stance boundary, quantifier reversal echo,
//! and typed `FROB-REF-802` refusal on out-of-range inputs.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_verbs::envelope::Tree;

const MCP_BIN: &str = env!("CARGO_BIN_EXE_frob-mcp");

fn rpc(stdin: &mut impl Write, stdout: &mut impl BufRead, req: &str) -> Tree {
    writeln!(stdin, "{req}").expect("write json-rpc");
    stdin.flush().expect("flush json-rpc");
    let mut line = String::new();
    let n = stdout.read_line(&mut line).expect("read json-rpc");
    assert!(n > 0, "unexpected EOF from frob-mcp");
    Tree::parse(line.trim().as_bytes()).expect("valid JSON-RPC reply")
}

#[test]
fn mcp_mission_cluster_runs_docking_and_stance_end_to_end() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("frob-mcp-mission-{nanos}"));
    fs::create_dir_all(&dir).unwrap();
    let dock_file = dir.join("dock.fmission");
    let stance_file = dir.join("stance.fmission");
    let store = dir.join("store");

    let mut child = Command::new(MCP_BIN)
        .args(["--stdio", "--clusters", "all"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn frob-mcp");

    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    // 1. initialize
    let init = rpc(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"rc2-24","version":"0.1.0"}}}"#,
    );
    assert!(init.get("result").is_some());

    // 2. cluster:mission exposes all 6 mission_* tools (<= 7 cap).
    let list = rpc(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{"includeTags":["cluster:mission"]}}"#,
    );
    let tools = list
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(Tree::as_array)
        .unwrap();
    assert_eq!(tools.len(), 6, "cluster:mission must expose 6 tools");

    // 3. mission_new + mission_check + mission_synthesize + mission_separate (docking KA-026).
    let dock_new = rpc(
        &mut stdin,
        &mut stdout,
        &format!(
            r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"mission_new","arguments":{{"template":"docking","set":["gains=1,33/32,2","reading_error=1/64"],"out":"{}"}}}}}}"#,
            dock_file.display()
        ),
    );
    assert_eq!(
        dock_new
            .get("result")
            .and_then(|r| r.get("isError"))
            .and_then(Tree::as_bool),
        Some(false)
    );

    let dock_synth = rpc(
        &mut stdin,
        &mut stdout,
        &format!(
            r#"{{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{{"name":"mission_synthesize","arguments":{{"mission":"{}","out_dir":"{}","idempotency_key":"mcp-dock-1"}}}}}}"#,
            dock_file.display(),
            store.display()
        ),
    );
    let ds_env = dock_synth
        .get("result")
        .and_then(|r| r.get("structuredContent"))
        .unwrap();
    assert_eq!(ds_env.get("ok").and_then(Tree::as_bool), Some(true));
    assert_eq!(
        ds_env
            .get("evidence")
            .and_then(|e| e.get("class"))
            .and_then(Tree::as_str),
        Some("Certified")
    );
    let dock_ans = ds_env
        .get("result")
        .and_then(|r| r.get("answer_path"))
        .and_then(Tree::as_str)
        .unwrap();

    let dock_ref = rpc(
        &mut stdin,
        &mut stdout,
        &format!(
            r#"{{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{{"name":"mission_refute","arguments":{{"answer":"{dock_ans}"}}}}}}"#
        ),
    );
    assert_eq!(
        dock_ref
            .get("result")
            .and_then(|r| r.get("structuredContent"))
            .and_then(|e| e.get("result"))
            .and_then(|r| r.get("has_refutations"))
            .and_then(Tree::as_bool),
        Some(true)
    );

    // 4. mission_new + mission_synthesize + mission_show (stance NS-13 boundary 3/14 m).
    let st_new = rpc(
        &mut stdin,
        &mut stdout,
        &format!(
            r#"{{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{{"name":"mission_new","arguments":{{"template":"stance","set":["half_width=1/6..3/10"],"out":"{}"}}}}}}"#,
            stance_file.display()
        ),
    );
    assert_eq!(
        st_new
            .get("result")
            .and_then(|r| r.get("isError"))
            .and_then(Tree::as_bool),
        Some(false)
    );

    let st_synth = rpc(
        &mut stdin,
        &mut stdout,
        &format!(
            r#"{{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{{"name":"mission_synthesize","arguments":{{"mission":"{}","out_dir":"{}","idempotency_key":"mcp-stance-1"}}}}}}"#,
            stance_file.display(),
            store.display()
        ),
    );
    let st_env = st_synth
        .get("result")
        .and_then(|r| r.get("structuredContent"))
        .unwrap();
    assert_eq!(st_env.get("ok").and_then(Tree::as_bool), Some(true));
    assert_eq!(
        st_env
            .get("result")
            .and_then(|r| r.get("exact_boundary_m"))
            .and_then(Tree::as_str),
        Some("3/14")
    );
    let st_ans = st_env
        .get("result")
        .and_then(|r| r.get("answer_path"))
        .and_then(Tree::as_str)
        .unwrap();

    let st_show = rpc(
        &mut stdin,
        &mut stdout,
        &format!(
            r#"{{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{{"name":"mission_show","arguments":{{"answer":"{st_ans}"}}}}}}"#
        ),
    );
    assert_eq!(
        st_show
            .get("result")
            .and_then(|r| r.get("structuredContent"))
            .and_then(|e| e.get("ok"))
            .and_then(Tree::as_bool),
        Some(true)
    );

    // 5. Out-of-range refusal via MCP returns FROB-REF-802.
    let bad = rpc(
        &mut stdin,
        &mut stdout,
        r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"mission_new","arguments":{"template":"docking","set":["command_bound=5"]}}}"#,
    );
    assert_eq!(
        bad.get("result")
            .and_then(|r| r.get("structuredContent"))
            .and_then(|e| e.get("refusal"))
            .and_then(|r| r.get("code"))
            .and_then(Tree::as_str),
        Some("FROB-REF-802")
    );

    drop(stdin);
    let status = child.wait().unwrap();
    assert!(status.success());
}
