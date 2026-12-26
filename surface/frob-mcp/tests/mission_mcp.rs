#![forbid(unsafe_code)]

//! Live `frob-mcp` stdio JSON-RPC tests for the six `mission_*` tools (`RC2-24`, `GOAL-18`,
//! `BD-140`): verifies bounded `cluster:mission` (6 tools <= 7 cap), live execution of both
//! `docking` and `stance` templates, exact `3/14 m` stance boundary, quantifier reversal echo,
//! and typed `FROB-REF-802` refusal on out-of-range inputs.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_core::id::hash_blob;
use frob_verbs::envelope::Tree;

const MCP_BIN: &str = env!("CARGO_BIN_EXE_frob-mcp");

struct McpSession {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u32,
}

impl McpSession {
    fn spawn(client_name: &str) -> Self {
        let mut child = Command::new(MCP_BIN)
            .args(["--stdio", "--clusters", "all"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn frob-mcp");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut session = Self {
            child,
            stdin,
            stdout,
            next_id: 1,
        };
        let init = session.rpc(
            "initialize",
            &format!(
                r#"{{"protocolVersion":"2024-11-05","capabilities":{{}},"clientInfo":{{"name":"{client_name}","version":"0.1.0"}}}}"#
            ),
        );
        assert!(init.get("result").is_some());
        session
    }

    fn rpc(&mut self, method: &str, params_json: &str) -> Tree {
        let id = self.next_id;
        self.next_id += 1;
        writeln!(
            self.stdin,
            r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{params_json}}}"#
        )
        .expect("write json-rpc");
        self.stdin.flush().expect("flush json-rpc");
        let mut line = String::new();
        let n = self.stdout.read_line(&mut line).expect("read json-rpc");
        assert!(n > 0, "unexpected EOF from frob-mcp");
        Tree::parse(line.trim().as_bytes()).expect("valid JSON-RPC reply")
    }

    fn call_tool(&mut self, name: &str, args_json: &str) -> (bool, Tree) {
        let reply = self.rpc(
            "tools/call",
            &format!(r#"{{"name":"{name}","arguments":{args_json}}}"#),
        );
        let result = reply.get("result").expect("tools/call result");
        let is_error = result
            .get("isError")
            .and_then(Tree::as_bool)
            .expect("isError bool");
        let content = result
            .get("structuredContent")
            .expect("structuredContent")
            .clone();
        (is_error, content)
    }

    fn finish(mut self) {
        drop(self.stdin);
        let status = self.child.wait().unwrap();
        assert!(status.success());
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("frob-mcp-{tag}-{nanos}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn rewrite_answer_and_receipt(store: &Path, answer_path: &str, edited: &str) {
    let before = fs::read_to_string(answer_path).unwrap();
    assert_ne!(before, edited);
    let receipt = fs::read_dir(store.join("keys"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let raw = fs::read_to_string(&receipt).unwrap();
    let updated = raw.replacen(
        &hash_blob(before.as_bytes()).to_hex(),
        &hash_blob(edited.as_bytes()).to_hex(),
        1,
    );
    assert_ne!(updated, raw);
    fs::write(answer_path, edited).unwrap();
    fs::write(&receipt, updated).unwrap();
}

fn assert_per_load_quantifiers(body: &Tree) {
    assert_eq!(
        body.get("quantifiers").and_then(Tree::as_str),
        Some("forall-loads-exists-stance")
    );
    assert!(
        body.get("quantifier_echo")
            .and_then(Tree::as_str)
            .is_some_and(|echo| echo.starts_with("REVERSED quantifiers (per-payload stance):")),
        "missing reversed stance quantifier_echo in {body:?}"
    );
}

#[test]
fn mcp_mission_cluster_runs_docking_and_stance_end_to_end() {
    let dir = temp_dir("mission");
    let dock_file = dir.join("dock.fmission");
    let stance_file = dir.join("stance.fmission");
    let store = dir.join("store");
    let mut mcp = McpSession::spawn("rc2-24");

    // 1. cluster:mission exposes all 6 mission_* tools (<= 7 cap).
    let list = mcp.rpc("tools/list", r#"{"includeTags":["cluster:mission"]}"#);
    let tools = list
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(Tree::as_array)
        .unwrap();
    assert_eq!(tools.len(), 6, "cluster:mission must expose 6 tools");

    // 2. mission_new + mission_synthesize + mission_refute (docking KA-026).
    let (err, _) = mcp.call_tool(
        "mission_new",
        &format!(
            r#"{{"template":"docking","set":["gains=1,33/32,2","reading_error=1/64"],"out":"{}"}}"#,
            dock_file.display()
        ),
    );
    assert!(!err);

    let (err, ds_env) = mcp.call_tool(
        "mission_synthesize",
        &format!(
            r#"{{"mission":"{}","out_dir":"{}","idempotency_key":"mcp-dock-1"}}"#,
            dock_file.display(),
            store.display()
        ),
    );
    assert!(!err);
    assert_eq!(ds_env.get("ok"), Some(&Tree::Bool(true)));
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

    let (err, dock_ref) = mcp.call_tool("mission_refute", &format!(r#"{{"answer":"{dock_ans}"}}"#));
    assert!(!err);
    assert_eq!(
        dock_ref
            .get("result")
            .and_then(|r| r.get("has_refutations"))
            .and_then(Tree::as_bool),
        Some(true)
    );

    // 3. mission_new + mission_synthesize + mission_show (stance NS-13 boundary 3/14 m).
    let (err, _) = mcp.call_tool(
        "mission_new",
        &format!(
            r#"{{"template":"stance","set":["half_width=1/6..3/10"],"out":"{}"}}"#,
            stance_file.display()
        ),
    );
    assert!(!err);

    let (err, st_env) = mcp.call_tool(
        "mission_synthesize",
        &format!(
            r#"{{"mission":"{}","out_dir":"{}","idempotency_key":"mcp-stance-1"}}"#,
            stance_file.display(),
            store.display()
        ),
    );
    assert!(!err);
    assert_eq!(st_env.get("ok"), Some(&Tree::Bool(true)));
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

    let (err, st_show) = mcp.call_tool("mission_show", &format!(r#"{{"answer":"{st_ans}"}}"#));
    assert!(!err);
    assert_eq!(st_show.get("ok"), Some(&Tree::Bool(true)));

    // 4. Out-of-range refusal via MCP returns FROB-REF-802.
    let (err, bad) = mcp.call_tool(
        "mission_new",
        r#"{"template":"docking","set":["command_bound=5"]}"#,
    );
    assert!(err);
    assert_eq!(
        bad.get("refusal")
            .and_then(|r| r.get("code"))
            .and_then(Tree::as_str),
        Some("FROB-REF-802")
    );

    mcp.finish();
}

#[test]
fn mcp_per_world_stance_retains_witnesses_and_refuses_tampered_replay() {
    let dir = temp_dir("per-load");
    let mission_file = dir.join("per_load.fmission");
    let store = dir.join("store");
    let mut mcp = McpSession::spawn("per-load-stance");

    let (err, _) = mcp.call_tool(
        "mission_new",
        &format!(
            r#"{{"template":"stance","set":["half_length=1/3","half_width=1/20..1/4","weight=400","capacity=250,50,250,50","floor=0","px=-10..10","py=15..45","quantifiers=forall-loads-exists-stance"],"out":"{}"}}"#,
            mission_file.display()
        ),
    );
    assert!(!err);

    let synth_args = format!(
        r#"{{"mission":"{}","out_dir":"{}","idempotency_key":"mcp-per-load-1"}}"#,
        mission_file.display(),
        store.display()
    );
    let (err, first_env) = mcp.call_tool("mission_synthesize", &synth_args);
    assert!(!err);
    assert_eq!(first_env.get("ok"), Some(&Tree::Bool(true)));
    assert_eq!(
        first_env
            .get("evidence")
            .and_then(|e| e.get("class"))
            .and_then(Tree::as_str),
        Some("Estimated")
    );
    let first_res = first_env.get("result").unwrap();
    assert_per_load_quantifiers(first_res);
    let inc_cell = &first_res.get("included").and_then(Tree::as_array).unwrap()[0];
    assert_eq!(
        inc_cell.get("id").and_then(Tree::as_str),
        Some("stance-per-load-included")
    );
    assert!(inc_cell.get("witness_half_width_m").is_none());
    let witnesses_tree = inc_cell.get("per_load_witnesses").unwrap();
    let witnesses = witnesses_tree.as_array().unwrap();
    assert_eq!(witnesses.len(), 4);
    assert_ne!(
        witnesses[0].get("chosen_half_width_m"),
        witnesses[1].get("chosen_half_width_m")
    );
    let ans_path = first_res.get("answer_path").and_then(Tree::as_str).unwrap();

    let (err, shown) = mcp.call_tool("mission_show", &format!(r#"{{"answer":"{ans_path}"}}"#));
    assert!(!err);
    let show_res = shown.get("result").unwrap();
    assert_per_load_quantifiers(show_res);
    assert_eq!(
        show_res
            .get("included")
            .and_then(Tree::as_array)
            .and_then(|a| a.first())
            .and_then(|c| c.get("per_load_witnesses")),
        Some(witnesses_tree)
    );

    let (err, sep) = mcp.call_tool("mission_separate", &format!(r#"{{"answer":"{ans_path}"}}"#));
    assert!(!err);
    let sep_res = sep.get("result").unwrap();
    assert_per_load_quantifiers(sep_res);
    let sep_cell = &sep_res
        .get("separable_cells")
        .and_then(Tree::as_array)
        .unwrap()[0];
    assert_eq!(sep_cell.get("per_load_witnesses"), Some(witnesses_tree));
    assert!(sep_cell.get("witness_half_width_m").is_none());

    let (err, replay_env) = mcp.call_tool("mission_synthesize", &synth_args);
    assert!(!err);
    assert_eq!(replay_env.get("idempotent_replay"), Some(&Tree::Bool(true)));
    assert_eq!(
        replay_env
            .get("evidence")
            .and_then(|e| e.get("class"))
            .and_then(Tree::as_str),
        Some("Estimated")
    );
    let replay_res = replay_env.get("result").unwrap();
    assert_per_load_quantifiers(replay_res);
    assert_eq!(
        replay_res.get("replayed_idempotent"),
        Some(&Tree::Bool(true))
    );
    assert_eq!(
        replay_res
            .get("included")
            .and_then(Tree::as_array)
            .and_then(|a| a.first())
            .and_then(|c| c.get("per_load_witnesses")),
        Some(witnesses_tree)
    );
    for field in ["wall_ms", "cpu_core_s", "gpu_s"] {
        assert_eq!(
            replay_env
                .get("cost")
                .and_then(|c| c.get(field))
                .and_then(Tree::as_f64),
            Some(0.0)
        );
    }

    // Mutate per_load_witnesses[1].chosen_half_width_m to match corner 0 and update receipt digest.
    let before = fs::read_to_string(ans_path).unwrap();
    let mut forged = witnesses.to_vec();
    let Tree::Obj(mut w1_fields) = forged[1].clone() else {
        panic!("witness object");
    };
    w1_fields
        .iter_mut()
        .find(|(k, _)| k == "chosen_half_width_m")
        .unwrap()
        .1 = witnesses[0].get("chosen_half_width_m").unwrap().clone();
    forged[1] = Tree::Obj(w1_fields);
    let old_ws = witnesses_tree.to_canonical().unwrap();
    let new_ws = Tree::Arr(forged).to_canonical().unwrap();
    assert_eq!(before.matches(old_ws.as_str()).count(), 1);
    let edited = before.replacen(old_ws.as_str(), new_ws.as_str(), 1);
    rewrite_answer_and_receipt(&store, ans_path, &edited);

    let (err, tampered_env) = mcp.call_tool("mission_synthesize", &synth_args);
    assert!(err);
    assert_eq!(tampered_env.get("ok"), Some(&Tree::Bool(false)));
    assert_eq!(
        tampered_env
            .get("refusal")
            .and_then(|r| r.get("code"))
            .and_then(Tree::as_str),
        Some("FROB-REF-819")
    );
    assert_eq!(
        tampered_env
            .get("refusal")
            .and_then(|r| r.get("observed"))
            .and_then(Tree::as_str),
        Some("inconsistent cells or certificate references")
    );

    mcp.finish();
}
