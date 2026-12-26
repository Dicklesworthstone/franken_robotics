#![forbid(unsafe_code)]

//! Live `frob-mcp` stdio JSON-RPC tests for the six `mission_*` tools (`RC2-24`, `GOAL-18`,
//! `BD-140`): verifies bounded `cluster:mission` (6 tools <= 7 cap), live execution of both
//! `docking` and `stance` templates, exact `3/14 m` stance boundary, quantifier reversal echo,
//! and typed `FROB-REF-802` refusal on out-of-range inputs.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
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
            .stderr(Stdio::inherit())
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

    fn assert_replay(&mut self, first_env: &Tree, args: &str, expected_class: &str) -> Tree {
        let (err, replay_env) = self.call_tool("mission_synthesize", args);
        assert!(!err, "expected clean replay: {replay_env:?}");
        assert_mcp_replay(first_env, &replay_env, expected_class);
        replay_env
    }

    fn assert_replay_refused(&mut self, args: &str, code: &str, obs: &str, ctx: &str) {
        let (err, refused) = self.call_tool("mission_synthesize", args);
        assert!(err, "{ctx} must refuse tampered answer");
        assert_mcp_refusal(&refused, code, Some(obs), ctx);
    }

    fn assert_conflict(&mut self, args: &str, ctx: &str) {
        let (err, env) = self.call_tool("mission_synthesize", args);
        assert!(err, "{ctx} must refuse conflicting key");
        assert_mcp_refusal(&env, "FROB-REF-803", None, ctx);
        let refusal = env.get("refusal").unwrap();
        assert_eq!(
            refusal.get("pointer").and_then(Tree::as_str),
            Some("/idempotency_key"),
            "{ctx}: {env:?}"
        );
        assert_ne!(
            refusal.get("observed").and_then(Tree::as_str),
            refusal.get("required").and_then(Tree::as_str),
            "{ctx}: conflict digests must differ"
        );
    }

    fn assert_readers_ok(&mut self, answer_arg: &str, ctx: &str) {
        for tool in READERS {
            let (err, ok) = self.call_tool(tool, answer_arg);
            assert!(!err, "{ctx} {tool}: {ok:?}");
            assert_eq!(
                ok.get("ok"),
                Some(&Tree::Bool(true)),
                "{ctx} {tool}: {ok:?}"
            );
        }
    }

    fn assert_readers_refuse(&mut self, answer_arg: &str, code: &str, obs: &str, ctx: &str) {
        for tool in READERS {
            let (err, refused) = self.call_tool(tool, answer_arg);
            assert!(err, "{ctx} {tool} must refuse tampered answer");
            assert_mcp_refusal(&refused, code, Some(obs), tool);
        }
    }

    fn finish(mut self) {
        drop(self.stdin);
        let status = self.child.wait().unwrap();
        assert!(status.success());
    }
}

const READERS: [&str; 3] = ["mission_show", "mission_separate", "mission_refute"];

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT_TMP: AtomicUsize = AtomicUsize::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let seq = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("frob-mcp-{tag}-{pid}-{nanos}-{seq}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn synth_args(mission: &Path, store: &Path, key: &str, budget_steps: Option<usize>) -> String {
    match budget_steps {
        Some(steps) => format!(
            r#"{{"mission":"{}","out_dir":"{}","budget_steps":{steps},"idempotency_key":"{key}"}}"#,
            mission.display(),
            store.display()
        ),
        None => format!(
            r#"{{"mission":"{}","out_dir":"{}","idempotency_key":"{key}"}}"#,
            mission.display(),
            store.display()
        ),
    }
}

fn rewrite_answer_and_receipt(store: &Path, key: &str, answer_path: &str, edited: &str) {
    let before = fs::read_to_string(answer_path).unwrap();
    assert_ne!(before, edited);
    let key_hash = hash_blob(format!("mission.synthesize:{key}").as_bytes()).to_hex();
    let receipt = store.join("keys").join(format!("{key_hash}.json"));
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

fn replace_canonical_once(doc: &str, old: &Tree, new: &Tree) -> String {
    let old_s = old.to_canonical().unwrap();
    let new_s = new.to_canonical().unwrap();
    assert_eq!(doc.matches(old_s.as_str()).count(), 1);
    doc.replacen(old_s.as_str(), new_s.as_str(), 1)
}

fn set_obj_field(entry: &Tree, field: &str, value: Tree) -> Tree {
    let Tree::Obj(mut pairs) = entry.clone() else {
        panic!("expected JSON object");
    };
    pairs.iter_mut().find(|(k, _)| k == field).unwrap().1 = value;
    Tree::Obj(pairs)
}

fn push_obj_field(entry: &Tree, field: &str, value: Tree) -> Tree {
    let Tree::Obj(mut pairs) = entry.clone() else {
        panic!("expected JSON object");
    };
    pairs.push((field.to_owned(), value));
    Tree::Obj(pairs)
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

fn assert_mcp_replay(first_env: &Tree, replay_env: &Tree, expected_class: &str) {
    assert_eq!(first_env.get("idempotent_replay"), None);
    assert_eq!(replay_env.get("ok"), Some(&Tree::Bool(true)));
    assert_eq!(replay_env.get("idempotent_replay"), Some(&Tree::Bool(true)));
    assert_eq!(
        replay_env
            .get("evidence")
            .and_then(|e| e.get("class"))
            .and_then(Tree::as_str),
        Some(expected_class)
    );
    let first_res = first_env.get("result").unwrap();
    let replay_res = replay_env.get("result").unwrap();
    assert_eq!(
        first_res.get("replayed_idempotent"),
        Some(&Tree::Bool(false))
    );
    assert_eq!(
        replay_res.get("replayed_idempotent"),
        Some(&Tree::Bool(true))
    );
    assert_eq!(
        replay_res.as_object().unwrap().len(),
        first_res.as_object().unwrap().len()
    );
    for (key, value) in first_res.as_object().unwrap() {
        if key != "replayed_idempotent" {
            assert_eq!(replay_res.get(key), Some(value), "changed field {key}");
        }
    }
    for field in ["wall_ms", "cpu_core_s", "gpu_s"] {
        assert_eq!(
            replay_env
                .get("cost")
                .and_then(|c| c.get(field))
                .and_then(Tree::as_f64),
            Some(0.0)
        );
    }
}

fn assert_mcp_refusal(env: &Tree, code: &str, observed: Option<&str>, ctx: &str) {
    assert_eq!(env.get("ok"), Some(&Tree::Bool(false)), "{ctx}: {env:?}");
    let refusal = env.get("refusal").unwrap();
    assert_eq!(
        refusal.get("code").and_then(Tree::as_str),
        Some(code),
        "{ctx}: {env:?}"
    );
    if let Some(obs) = observed {
        assert_eq!(
            refusal.get("observed").and_then(Tree::as_str),
            Some(obs),
            "{ctx}: {env:?}"
        );
    }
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
    let dock_res = ds_env.get("result").unwrap();
    assert_eq!(
        dock_res
            .get("excluded")
            .and_then(Tree::as_array)
            .and_then(|a| a.first())
            .and_then(|c| c.get("refutation"))
            .and_then(|r| r.get("worst_case_position_error_lb_m"))
            .and_then(Tree::as_str),
        Some("1/65")
    );
    assert_eq!(
        dock_res
            .get("certificates")
            .and_then(Tree::as_array)
            .and_then(|a| a.first())
            .and_then(|c| c.get("recomputed"))
            .and_then(|r| r.get("worst_case_position_error_lb"))
            .and_then(Tree::as_str),
        Some("1/65")
    );
    let dock_ans = dock_res.get("answer_path").and_then(Tree::as_str).unwrap();

    let (err, dock_ref) = mcp.call_tool("mission_refute", &format!(r#"{{"answer":"{dock_ans}"}}"#));
    assert!(!err);
    let dock_ref_res = dock_ref.get("result").unwrap();
    assert_eq!(
        dock_ref_res.get("has_refutations").and_then(Tree::as_bool),
        Some(true)
    );
    assert_eq!(
        dock_ref_res
            .get("refutations")
            .and_then(Tree::as_array)
            .and_then(|a| a.first())
            .and_then(|r| r.get("cell"))
            .and_then(|c| c.get("refutation"))
            .and_then(|r| r.get("worst_case_position_error_lb_m"))
            .and_then(Tree::as_str),
        Some("1/65")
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

    let (err, st_sep) = mcp.call_tool("mission_separate", &format!(r#"{{"answer":"{st_ans}"}}"#));
    assert!(!err);
    assert_eq!(st_sep.get("ok"), Some(&Tree::Bool(true)));
    assert_eq!(
        st_sep
            .get("result")
            .and_then(|r| r.get("separable_cells"))
            .and_then(Tree::as_array)
            .and_then(|a| a.first())
            .and_then(|c| c.get("witness_half_width_m"))
            .and_then(Tree::as_str),
        Some("3/14")
    );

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

    let per_load_args = synth_args(&mission_file, &store, "mcp-per-load-1", None);
    let (err, first_env) = mcp.call_tool("mission_synthesize", &per_load_args);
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
    assert_eq!(first_res.get("budget_exhausted"), Some(&Tree::Bool(false)));
    assert_eq!(
        first_res.get("all_certificates_verified"),
        Some(&Tree::Bool(false))
    );
    assert_eq!(first_res.get("certificates"), Some(&Tree::Arr(Vec::new())));
    assert!(
        first_res
            .get("steps_used")
            .and_then(Tree::as_int53)
            .is_some_and(|n| (4..=2048).contains(&n))
    );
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

    let (err, refuted) = mcp.call_tool("mission_refute", &format!(r#"{{"answer":"{ans_path}"}}"#));
    assert!(!err);
    let ref_res = refuted.get("result").unwrap();
    assert_per_load_quantifiers(ref_res);
    assert_eq!(ref_res.get("has_refutations"), Some(&Tree::Bool(false)));
    assert_eq!(
        ref_res.get("excluded_count").and_then(Tree::as_int53),
        Some(0)
    );

    let replay_env = mcp.assert_replay(&first_env, &per_load_args, "Estimated");
    assert_per_load_quantifiers(replay_env.get("result").unwrap());

    // Resealed-receipt tampers must refuse across mission_show, mission_separate,
    // mission_refute, and mission_synthesize replay with exact refusal-code parity.
    let before = fs::read_to_string(ans_path).unwrap();
    let saved = Tree::parse(before.as_bytes()).unwrap();
    let answer_arg = format!(r#"{{"answer":"{ans_path}"}}"#);

    let extra_auth_edited = set_obj_field(
        &saved,
        "authorization",
        push_obj_field(
            saved.get("authorization").unwrap(),
            "override",
            Tree::Bool(true),
        ),
    )
    .to_canonical()
    .unwrap();
    let stray_edited = push_obj_field(
        &saved,
        "evidence",
        Tree::Obj(vec![(
            "class".to_owned(),
            Tree::Str("Certified".to_owned()),
        )]),
    )
    .to_canonical()
    .unwrap();
    let spoofed_echo_edited = set_obj_field(
        &saved,
        "quantifier_echo",
        Tree::Str(
            "One stance for every allowed payload: for each stance geometry, there exists an adjustable force allocation keeping all foot forces in [floor, capacity] for all payloads in the load box."
                .to_owned(),
        ),
    )
    .to_canonical()
    .unwrap();

    let fake_vertices: Vec<Tree> = witnesses
        .iter()
        .map(|w| {
            Tree::Obj(vec![
                (
                    "first_moment".to_owned(),
                    w.get("first_moment").unwrap().clone(),
                ),
                (
                    "support_torque".to_owned(),
                    w.get("support_torque").unwrap().clone(),
                ),
                (
                    "forces_newton".to_owned(),
                    w.get("forces_newton").unwrap().clone(),
                ),
            ])
        })
        .collect();
    let impersonated_cell = Tree::Obj(vec![
        (
            "id".to_owned(),
            Tree::Str("stance-per-load-included".to_owned()),
        ),
        ("parameter".to_owned(), Tree::Str("half_width_m".to_owned())),
        (
            "interval".to_owned(),
            inc_cell.get("interval").unwrap().clone(),
        ),
        (
            "witness_half_width_m".to_owned(),
            witnesses[0].get("chosen_half_width_m").unwrap().clone(),
        ),
        (
            "witness_center_shift_x_m".to_owned(),
            witnesses[0].get("chosen_center_shift_x_m").unwrap().clone(),
        ),
        ("vertices".to_owned(), Tree::Arr(fake_vertices)),
        ("certificate_ids".to_owned(), Tree::Arr(Vec::new())),
    ]);
    let impersonated_edited = replace_canonical_once(&before, inc_cell, &impersonated_cell);

    let mut forged = witnesses.to_vec();
    forged[1] = set_obj_field(
        &forged[1],
        "chosen_half_width_m",
        witnesses[0].get("chosen_half_width_m").unwrap().clone(),
    );
    let width_edited = replace_canonical_once(&before, witnesses_tree, &Tree::Arr(forged));

    for (edited, reader_code, reader_obs, replay_code, replay_obs) in [
        (
            extra_auth_edited.as_str(),
            "FROB-REF-816",
            "extra:override",
            "FROB-REF-816",
            "extra:override",
        ),
        (
            stray_edited.as_str(),
            "FROB-REF-802",
            "inconsistent stored mission answer",
            "FROB-REF-819",
            "inconsistent cells or certificate references",
        ),
        (
            impersonated_edited.as_str(),
            "FROB-REF-802",
            "inconsistent stored mission answer",
            "FROB-REF-819",
            "inconsistent cells or certificate references",
        ),
        (
            width_edited.as_str(),
            "FROB-REF-802",
            "inconsistent stored mission answer",
            "FROB-REF-819",
            "inconsistent cells or certificate references",
        ),
        (
            spoofed_echo_edited.as_str(),
            "FROB-REF-802",
            "inconsistent stored mission answer",
            "FROB-REF-819",
            "wrong quantifier_echo for this mission",
        ),
    ] {
        rewrite_answer_and_receipt(&store, "mcp-per-load-1", ans_path, edited);
        mcp.assert_readers_refuse(&answer_arg, reader_code, reader_obs, "per-load");
        mcp.assert_replay_refused(&per_load_args, replay_code, replay_obs, "per-load replay");
    }

    // Joint stance NS-13 over MCP in one shared store: genuine budget_steps=0 + authentic
    // Certified replay, resealed contradictions (mixed-proof load splice, steps_used=0,
    // and fake budget-0 stop on unlimited budget), clean restoration, and FROB-REF-803
    // conflicts in both directions.
    let ns13_file = dir.join("ns13.fmission");
    let ns13_store = dir.join("store-ns13");
    let (err, _) = mcp.call_tool(
        "mission_new",
        &format!(
            r#"{{"template":"stance","set":["half_width=1/6..3/10"],"out":"{}"}}"#,
            ns13_file.display()
        ),
    );
    assert!(!err);

    let ns13_b0_args = synth_args(&ns13_file, &ns13_store, "mcp-ns13-b0", Some(0));
    let (err, b0_env) = mcp.call_tool("mission_synthesize", &ns13_b0_args);
    assert!(!err);
    assert_eq!(b0_env.get("ok"), Some(&Tree::Bool(true)));
    assert_eq!(
        b0_env
            .get("evidence")
            .and_then(|e| e.get("class"))
            .and_then(Tree::as_str),
        Some("Estimated")
    );
    let b0_res = b0_env.get("result").unwrap();
    assert_eq!(b0_res.get("steps_used").and_then(Tree::as_int53), Some(0));
    assert_eq!(b0_res.get("budget_exhausted"), Some(&Tree::Bool(true)));
    assert_eq!(
        b0_res.get("all_certificates_verified"),
        Some(&Tree::Bool(false))
    );
    for (field, expected_len) in [
        ("included", 0),
        ("excluded", 0),
        ("undecided", 1),
        ("certificates", 0),
    ] {
        assert_eq!(
            b0_res.get(field).and_then(Tree::as_array).unwrap().len(),
            expected_len,
            "b0 {field} len"
        );
    }
    let b0_ans = b0_res.get("answer_path").and_then(Tree::as_str).unwrap();
    mcp.assert_readers_ok(&format!(r#"{{"answer":"{b0_ans}"}}"#), "genuine b0");
    let b0_saved = Tree::parse(fs::read_to_string(b0_ans).unwrap().as_bytes()).unwrap();

    let ns13_args = synth_args(&ns13_file, &ns13_store, "mcp-ns13-mixed", None);
    let (err, ns13_env) = mcp.call_tool("mission_synthesize", &ns13_args);
    assert!(!err);
    assert_eq!(
        ns13_env
            .get("evidence")
            .and_then(|e| e.get("class"))
            .and_then(Tree::as_str),
        Some("Certified")
    );
    mcp.assert_replay(&ns13_env, &ns13_args, "Certified");

    let ns13_res = ns13_env.get("result").unwrap();
    let ns13_ans = ns13_res.get("answer_path").and_then(Tree::as_str).unwrap();
    assert_ne!(b0_ans, ns13_ans);
    let ns13_arg = format!(r#"{{"answer":"{ns13_ans}"}}"#);
    let (err, ns13_ref) = mcp.call_tool("mission_refute", &ns13_arg);
    assert!(!err);
    let ns13_ref_res = ns13_ref.get("result").unwrap();
    assert_eq!(ns13_ref_res.get("has_refutations"), Some(&Tree::Bool(true)));
    assert_eq!(
        ns13_ref_res.get("excluded_count").and_then(Tree::as_int53),
        Some(1)
    );

    let ns13_before = fs::read_to_string(ns13_ans).unwrap();
    let ns13_saved = Tree::parse(ns13_before.as_bytes()).unwrap();
    let ns13_exc = &ns13_res.get("excluded").and_then(Tree::as_array).unwrap()[0];
    let spliced_exc = set_obj_field(
        &set_obj_field(
            ns13_exc,
            "failing_load_corner",
            Tree::Arr(vec![
                Tree::Str("100".to_owned()),
                Tree::Str("15".to_owned()),
            ]),
        ),
        "multipliers",
        Tree::Arr(vec![
            Tree::Str("0".to_owned()),
            Tree::Str("1/2".to_owned()),
            Tree::Str("1".to_owned()),
        ]),
    );
    let ns13_spliced = replace_canonical_once(&ns13_before, ns13_exc, &spliced_exc);
    let ns13_zero_steps = set_obj_field(&ns13_saved, "steps_used", Tree::Num("0".to_owned()))
        .to_canonical()
        .unwrap();

    for (edited, replay_obs) in [
        (
            ns13_spliced.as_str(),
            "audited proof does not cover the recorded mission cell",
        ),
        (
            ns13_zero_steps.as_str(),
            "inconsistent cells or certificate references",
        ),
    ] {
        rewrite_answer_and_receipt(&ns13_store, "mcp-ns13-mixed", ns13_ans, edited);
        mcp.assert_readers_refuse(
            &ns13_arg,
            "FROB-REF-802",
            "inconsistent stored mission answer",
            "NS-13",
        );
        mcp.assert_replay_refused(&ns13_args, "FROB-REF-819", replay_obs, "ns13 replay");
    }

    // Splice the genuine budget-0 answer onto unlimited-budget NS-13 (matching all three
    // request-derived identity fields so replay reaches check_joint_stance_budget_and_steps):
    // MCP replay refuses FROB-REF-819 while spec-free readers still accept a budget-0-shaped
    // document.
    assert_ne!(
        b0_saved.get("mission_digest"),
        ns13_saved.get("mission_digest")
    );
    let mut ns13_fake_b0_doc = b0_saved;
    for field in ["answer_id", "answer_path", "mission_digest"] {
        ns13_fake_b0_doc = set_obj_field(
            &ns13_fake_b0_doc,
            field,
            ns13_saved.get(field).unwrap().clone(),
        );
    }
    let ns13_fake_b0 = ns13_fake_b0_doc.to_canonical().unwrap();
    rewrite_answer_and_receipt(
        &ns13_store,
        "mcp-ns13-mixed",
        ns13_ans,
        ns13_fake_b0.as_str(),
    );
    mcp.assert_replay_refused(
        &ns13_args,
        "FROB-REF-819",
        "inconsistent cells or certificate references",
        "ns13 fake budget-0 replay",
    );
    mcp.assert_readers_ok(&ns13_arg, "spec-free budget-0");

    // Restoring intact NS-13 re-enables all three readers and authentic Certified replay;
    // conflicting retries refuse with FROB-REF-803 without harming either key in the store.
    rewrite_answer_and_receipt(&ns13_store, "mcp-ns13-mixed", ns13_ans, &ns13_before);
    mcp.assert_readers_ok(&ns13_arg, "restored NS-13");
    mcp.assert_replay(&ns13_env, &ns13_args, "Certified");
    mcp.assert_conflict(
        &synth_args(&ns13_file, &ns13_store, "mcp-ns13-mixed", Some(0)),
        "ns13 budget conflict",
    );
    mcp.assert_replay(&ns13_env, &ns13_args, "Certified");
    mcp.assert_replay(&b0_env, &ns13_b0_args, "Estimated");
    mcp.assert_conflict(
        &synth_args(&ns13_file, &ns13_store, "mcp-ns13-b0", None),
        "ns13 b0 unlimited conflict",
    );

    mcp.finish();
}

#[test]
fn mcp_per_world_docking_verifies_replay_and_readers() {
    let dir = temp_dir("per-world-docking");
    let range_file = dir.join("dock_range.fmission");
    let ka_file = dir.join("dock_ka098.fmission");
    let range_store = dir.join("store-range");
    let ka_store = dir.join("store-ka098");
    let mut mcp = McpSession::spawn("per-world-docking");

    // 1. Reversed command_bound range 1/2..3/4 (#57569, packet_arrival=2):
    //    genuine unlimited, partial budget=2, and budget=0 in one shared store.
    let (err, _) = mcp.call_tool(
        "mission_new",
        &format!(
            r#"{{"template":"docking","set":["gains=3/4,2","command_bound=1/2..3/4","reading_error=0","packet_arrival=2","quantifiers=forall-worlds-exists-policy"],"out":"{}"}}"#,
            range_file.display()
        ),
    );
    assert!(!err);

    let range_args = synth_args(&range_file, &range_store, "mcp-pw-range", None);
    let b2_args = synth_args(&range_file, &range_store, "mcp-pw-range-b2", Some(2));
    let b0_args = synth_args(&range_file, &range_store, "mcp-pw-range-b0", Some(0));

    let (err, range_env) = mcp.call_tool("mission_synthesize", &range_args);
    assert!(!err);
    let range_res = range_env.get("result").unwrap();
    assert_eq!(
        range_res.get("quantifiers").and_then(Tree::as_str),
        Some("forall-worlds-exists-policy")
    );
    assert_eq!(
        range_res.get("steps_used").and_then(Tree::as_int53),
        Some(4)
    );
    assert_eq!(range_res.get("certificates"), Some(&Tree::Arr(Vec::new())));
    let range_exc = &range_res.get("excluded").and_then(Tree::as_array).unwrap()[0];
    let range_inc = &range_res.get("included").and_then(Tree::as_array).unwrap()[0];
    assert_eq!(
        range_exc
            .get("refutation")
            .and_then(|r| r.get("worst_case_position_error_lb_m"))
            .and_then(Tree::as_str),
        Some("1/8")
    );
    let range_ans = range_res.get("answer_path").and_then(Tree::as_str).unwrap();
    let range_arg = format!(r#"{{"answer":"{range_ans}"}}"#);
    mcp.assert_readers_ok(&range_arg, "pw-dock range");
    mcp.assert_replay(&range_env, &range_args, "Estimated");

    let (err, b2_env) = mcp.call_tool("mission_synthesize", &b2_args);
    assert!(!err);
    let b2_res = b2_env.get("result").unwrap();
    assert_eq!(b2_res.get("steps_used").and_then(Tree::as_int53), Some(2));
    assert_eq!(b2_res.get("budget_exhausted"), Some(&Tree::Bool(true)));
    let b2_ans = b2_res.get("answer_path").and_then(Tree::as_str).unwrap();
    let b2_arg = format!(r#"{{"answer":"{b2_ans}"}}"#);
    mcp.assert_readers_ok(&b2_arg, "pw-dock b2");
    mcp.assert_replay(&b2_env, &b2_args, "Estimated");

    let (err, b0_env) = mcp.call_tool("mission_synthesize", &b0_args);
    assert!(!err);
    let b0_res = b0_env.get("result").unwrap();
    assert_eq!(b0_res.get("steps_used").and_then(Tree::as_int53), Some(0));
    let b0_unds = b0_res.get("undecided").and_then(Tree::as_array).unwrap();
    assert_eq!(b0_unds.len(), 2);
    let b0_ans = b0_res.get("answer_path").and_then(Tree::as_str).unwrap();
    mcp.assert_readers_ok(&format!(r#"{{"answer":"{b0_ans}"}}"#), "pw-dock b0");
    mcp.assert_replay(&b0_env, &b0_args, "Estimated");
    let b0_saved = Tree::parse(fs::read_to_string(b0_ans).unwrap().as_bytes()).unwrap();

    // Resealed tampers on range (#57569 lb 1/8->1/4, unknown cell field, late arrival 2->1,
    // dropped cells, and identical duplicate JSON key).
    let range_before = fs::read_to_string(range_ans).unwrap();
    let range_saved = Tree::parse(range_before.as_bytes()).unwrap();
    let bad_lb = replace_canonical_once(
        &range_before,
        range_exc,
        &set_obj_field(
            range_exc,
            "refutation",
            set_obj_field(
                range_exc.get("refutation").unwrap(),
                "worst_case_position_error_lb_m",
                Tree::Str("1/4".to_owned()),
            ),
        ),
    );
    let unknown_cell_field = replace_canonical_once(
        &range_before,
        range_exc,
        &push_obj_field(range_exc, "extra", Tree::Str("1".to_owned())),
    );
    let bad_arrival = set_obj_field(
        &set_obj_field(
            &range_saved,
            "excluded",
            Tree::Arr(vec![set_obj_field(
                range_exc,
                "packet_arrival_time",
                Tree::Str("1".to_owned()),
            )]),
        ),
        "included",
        Tree::Arr(vec![set_obj_field(
            range_inc,
            "packet_arrival_time",
            Tree::Str("1".to_owned()),
        )]),
    )
    .to_canonical()
    .unwrap();
    let dropped_cells = set_obj_field(
        &set_obj_field(&range_saved, "excluded", Tree::Arr(Vec::new())),
        "included",
        Tree::Arr(Vec::new()),
    )
    .to_canonical()
    .unwrap();
    for (label, edited) in [
        ("range lb 1/8->1/4", bad_lb.as_str()),
        ("range unknown field", unknown_cell_field.as_str()),
        ("range late arrival 2->1", bad_arrival.as_str()),
        ("range dropped cells", dropped_cells.as_str()),
    ] {
        rewrite_answer_and_receipt(&range_store, "mcp-pw-range", range_ans, edited);
        mcp.assert_readers_refuse(
            &range_arg,
            "FROB-REF-802",
            "inconsistent stored mission answer",
            label,
        );
        mcp.assert_replay_refused(
            &range_args,
            "FROB-REF-819",
            "inconsistent cells or certificate references",
            label,
        );
    }

    // Identical extra (duplicate) JSON key refuses FROB-REF-802 at admission across readers & replay.
    let dup_key = range_before.replacen(
        r#""worst_case_position_error_lb_m":"1/8""#,
        r#""worst_case_position_error_lb_m":"1/8","worst_case_position_error_lb_m":"1/8""#,
        1,
    );
    assert_ne!(dup_key, range_before);
    rewrite_answer_and_receipt(&range_store, "mcp-pw-range", range_ans, &dup_key);
    mcp.assert_readers_refuse(&range_arg, "FROB-REF-802", range_ans, "range dup key");
    mcp.assert_replay_refused(&range_args, "FROB-REF-802", range_ans, "range dup key");

    // Fake budget=0 spliced onto unlimited-budget range: replay refuses FROB-REF-819,
    // while spec-free readers accept genuine budget-0 shape.
    let mut fake_b0 = b0_saved;
    for field in ["answer_id", "answer_path", "mission_digest"] {
        fake_b0 = set_obj_field(&fake_b0, field, range_saved.get(field).unwrap().clone());
    }
    rewrite_answer_and_receipt(
        &range_store,
        "mcp-pw-range",
        range_ans,
        fake_b0.to_canonical().unwrap().as_str(),
    );
    mcp.assert_replay_refused(
        &range_args,
        "FROB-REF-819",
        "inconsistent cells or certificate references",
        "range fake b0",
    );
    mcp.assert_readers_ok(&range_arg, "range spec-free b0");

    // Bounded decision ordering tamper on budget=2: undecided-then-decided refuses everywhere.
    let b2_before = fs::read_to_string(b2_ans).unwrap();
    let b2_saved = Tree::parse(b2_before.as_bytes()).unwrap();
    let undecided_then_decided = set_obj_field(
        &set_obj_field(
            &set_obj_field(&b2_saved, "excluded", Tree::Arr(Vec::new())),
            "undecided",
            Tree::Arr(vec![b0_unds[0].clone()]),
        ),
        "included",
        Tree::Arr(vec![range_inc.clone()]),
    )
    .to_canonical()
    .unwrap();
    rewrite_answer_and_receipt(
        &range_store,
        "mcp-pw-range-b2",
        b2_ans,
        undecided_then_decided.as_str(),
    );
    mcp.assert_readers_refuse(
        &b2_arg,
        "FROB-REF-802",
        "inconsistent stored mission answer",
        "b2 undecided-then-decided",
    );
    mcp.assert_replay_refused(
        &b2_args,
        "FROB-REF-819",
        "inconsistent cells or certificate references",
        "b2 undecided-then-decided",
    );

    // Restore intact range & b2 answers -> readers, replays, and FROB-REF-803 conflict.
    rewrite_answer_and_receipt(&range_store, "mcp-pw-range", range_ans, &range_before);
    rewrite_answer_and_receipt(&range_store, "mcp-pw-range-b2", b2_ans, &b2_before);
    mcp.assert_readers_ok(&range_arg, "restored range");
    mcp.assert_replay(&range_env, &range_args, "Estimated");
    mcp.assert_readers_ok(&b2_arg, "restored b2");
    mcp.assert_replay(&b2_env, &b2_args, "Estimated");
    mcp.assert_conflict(
        &synth_args(&range_file, &range_store, "mcp-pw-range", Some(0)),
        "range budget conflict",
    );

    // 2. KA-098 late packet (arrival=3, gains=1,2, U=3/4): over-authority [1,-1,0]
    //    and tampered packet_arrival_time 3->1 refuse across all 3 readers and replay.
    let (err, _) = mcp.call_tool(
        "mission_new",
        &format!(
            r#"{{"template":"docking","set":["gains=1,2","command_bound=3/4","packet_arrival=3","quantifiers=forall-worlds-exists-policy"],"out":"{}"}}"#,
            ka_file.display()
        ),
    );
    assert!(!err);
    let ka_args = synth_args(&ka_file, &ka_store, "mcp-pw-ka098", None);
    let (err, ka_env) = mcp.call_tool("mission_synthesize", &ka_args);
    assert!(!err);
    let ka_res = ka_env.get("result").unwrap();
    let ka_ans = ka_res.get("answer_path").and_then(Tree::as_str).unwrap();
    let ka_arg = format!(r#"{{"answer":"{ka_ans}"}}"#);
    mcp.assert_readers_ok(&ka_arg, "ka098");
    mcp.assert_replay(&ka_env, &ka_args, "Estimated");

    let ka_before = fs::read_to_string(ka_ans).unwrap();
    let ka_inc = &ka_res.get("included").and_then(Tree::as_array).unwrap()[0];
    let ka_trajs_tree = ka_inc.get("per_world_trajectories").unwrap();
    let ka_trajs = ka_trajs_tree.as_array().unwrap();
    let over_auth = replace_canonical_once(
        &ka_before,
        ka_trajs_tree,
        &Tree::Arr(vec![
            set_obj_field(
                &set_obj_field(
                    &ka_trajs[0],
                    "commands",
                    Tree::Arr(vec![
                        Tree::Str("1".to_owned()),
                        Tree::Str("-1".to_owned()),
                        Tree::Str("0".to_owned()),
                    ]),
                ),
                "reading_interval",
                Tree::Arr(vec![Tree::Str("1".to_owned()), Tree::Str("1".to_owned())]),
            ),
            ka_trajs[1].clone(),
        ]),
    );
    let ka_bad_arrival = replace_canonical_once(
        &ka_before,
        ka_inc,
        &set_obj_field(ka_inc, "packet_arrival_time", Tree::Str("1".to_owned())),
    );
    for (label, edited) in [
        ("ka098 over-authority", over_auth.as_str()),
        ("ka098 arrival 3->1", ka_bad_arrival.as_str()),
    ] {
        rewrite_answer_and_receipt(&ka_store, "mcp-pw-ka098", ka_ans, edited);
        mcp.assert_readers_refuse(
            &ka_arg,
            "FROB-REF-802",
            "inconsistent stored mission answer",
            label,
        );
        mcp.assert_replay_refused(
            &ka_args,
            "FROB-REF-819",
            "inconsistent cells or certificate references",
            label,
        );
    }
    rewrite_answer_and_receipt(&ka_store, "mcp-pw-ka098", ka_ans, &ka_before);
    mcp.assert_readers_ok(&ka_arg, "restored ka098");
    mcp.assert_replay(&ka_env, &ka_args, "Estimated");

    mcp.finish();
}

fn splice_mcp_cert_record(target: &Tree, donor: &Tree) -> Tree {
    let mut changed = target.clone();
    for key in ["bundle_digest", "query_digest", "merkle_root", "recomputed"] {
        changed = set_obj_field(&changed, key, donor.get(key).unwrap().clone());
    }
    changed
}

fn mcp_synth_docking(
    mcp: &mut McpSession,
    dir: &Path,
    tag: &str,
    sets: &str,
) -> (PathBuf, PathBuf, String, Tree) {
    let mfile = dir.join(format!("{tag}.fmission"));
    let store = dir.join(format!("store-{tag}"));
    let (err, _) = mcp.call_tool(
        "mission_new",
        &format!(
            r#"{{"template":"docking","set":[{sets}],"out":"{}"}}"#,
            mfile.display()
        ),
    );
    assert!(!err, "mission_new failed for {tag}");
    let args = synth_args(&mfile, &store, tag, None);
    let (err, env) = mcp.call_tool("mission_synthesize", &args);
    assert!(!err, "mission_synthesize failed for {tag}: {env:?}");
    assert_eq!(
        env.get("evidence")
            .and_then(|e| e.get("class"))
            .and_then(Tree::as_str),
        Some("Certified"),
        "{tag}"
    );
    (mfile, store, args, env)
}

struct McpAnswerTarget<'a> {
    store: &'a Path,
    key: &'a str,
    answer_path: &'a str,
    answer_arg: &'a str,
    synth_args: &'a str,
}

fn mcp_assert_spliced_cert_refused(
    mcp: &mut McpSession,
    t: &McpAnswerTarget<'_>,
    original_answer: &str,
    target_cert: &Tree,
    donor_cert: &Tree,
    label: &str,
) {
    let bp = target_cert.get("bundle_path").unwrap().as_str().unwrap();
    let qp = target_cert.get("query_path").unwrap().as_str().unwrap();
    let orig_b = fs::read(bp).unwrap();
    let orig_q = fs::read(qp).unwrap();
    fs::write(
        bp,
        fs::read(donor_cert.get("bundle_path").unwrap().as_str().unwrap()).unwrap(),
    )
    .unwrap();
    fs::write(
        qp,
        fs::read(donor_cert.get("query_path").unwrap().as_str().unwrap()).unwrap(),
    )
    .unwrap();
    let edited = replace_canonical_once(
        original_answer,
        target_cert,
        &splice_mcp_cert_record(target_cert, donor_cert),
    );
    mcp_assert_tamper_refused(
        mcp,
        t,
        &edited,
        "audited proof does not cover the recorded mission cell",
        label,
    );
    fs::write(bp, &orig_b).unwrap();
    fs::write(qp, &orig_q).unwrap();
    rewrite_answer_and_receipt(t.store, t.key, t.answer_path, original_answer);
}

fn mcp_assert_tamper_refused(
    mcp: &mut McpSession,
    t: &McpAnswerTarget<'_>,
    edited: &str,
    replay_obs: &str,
    label: &str,
) {
    rewrite_answer_and_receipt(t.store, t.key, t.answer_path, edited);
    mcp.assert_readers_refuse(
        t.answer_arg,
        "FROB-REF-802",
        "inconsistent stored mission answer",
        label,
    );
    mcp.assert_replay_refused(t.synth_args, "FROB-REF-819", replay_obs, label);
}

#[test]
fn mcp_joint_docking_full_cell_interval_certificates_and_tamper_refusals() {
    let dir = temp_dir("joint-dock-interval");
    let mut mcp = McpSession::spawn("joint-dock-interval");

    // 1. {3/4, 1}, U=1/2..3/4, eps=0: [1/2, 2/3) has rep LB 1/8 vs cell infimum 0;
    //    substituting a real Fixed [0,0] midpoint (U=7/12) bundle refuses everywhere.
    let (u34_file, u34_store, u34_args, u34_env) = mcp_synth_docking(
        &mut mcp,
        &dir,
        "mcp-u34-range",
        r#""gains=3/4,1","command_bound=1/2..3/4","reading_error=0""#,
    );
    let u34_res = u34_env.get("result").unwrap();
    let u34_ans = u34_res.get("answer_path").unwrap().as_str().unwrap();
    let u34_arg = format!(r#"{{"answer":"{u34_ans}"}}"#);
    let u34_target = McpAnswerTarget {
        store: &u34_store,
        key: "mcp-u34-range",
        answer_path: u34_ans,
        answer_arg: &u34_arg,
        synth_args: &u34_args,
    };
    let u34_exc = &u34_res.get("excluded").unwrap().as_array().unwrap()[0];
    let u34_refut = u34_exc.get("refutation").unwrap();
    assert_eq!(
        u34_refut
            .get("worst_case_position_error_lb_m")
            .and_then(Tree::as_str),
        Some("1/8")
    );
    assert_eq!(
        u34_refut
            .get("cell_worst_case_position_error_lb_m")
            .and_then(Tree::as_str),
        Some("0")
    );
    let u34_exc_cert = u34_res
        .get("certificates")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c.get("kind").and_then(Tree::as_str) == Some("alias-pair"))
        .unwrap();
    assert_eq!(
        u34_exc_cert
            .get("recomputed")
            .and_then(|r| r.get("domain_hi"))
            .and_then(Tree::as_str),
        Some("2/3")
    );
    mcp.assert_readers_ok(&u34_arg, "u34-range");
    let (err, u34_sep) = mcp.call_tool("mission_separate", &u34_arg);
    assert!(!err);
    assert_eq!(
        u34_sep
            .get("result")
            .unwrap()
            .get("blocked_cells")
            .unwrap()
            .as_array()
            .unwrap()[0]
            .get("cell_worst_case_position_error_lb_m")
            .and_then(Tree::as_str),
        Some("0")
    );
    mcp.assert_replay(&u34_env, &u34_args, "Certified");

    // Unknown MCP request parameter refuses with FROB-REF-802 before admission.
    let (err, unknown_arg) = mcp.call_tool(
        "mission_synthesize",
        &format!(
            r#"{{"mission":"{}","out_dir":"{}","idempotency_key":"mcp-u34-unknown","extra_arg":"1"}}"#,
            u34_file.display(),
            u34_store.display()
        ),
    );
    assert!(err);
    assert_mcp_refusal(&unknown_arg, "FROB-REF-802", None, "mcp unknown arg");

    let (_, _, _, u712_env) = mcp_synth_docking(
        &mut mcp,
        &dir,
        "mcp-u712-pt",
        r#""gains=3/4,1","command_bound=7/12","reading_error=0""#,
    );
    let u712_cert = &u712_env
        .get("result")
        .unwrap()
        .get("certificates")
        .unwrap()
        .as_array()
        .unwrap()[0];
    assert!(
        u712_cert
            .get("recomputed")
            .unwrap()
            .get("domain_parameter")
            .is_none()
    );

    let u34_before = fs::read_to_string(u34_ans).unwrap();
    mcp_assert_spliced_cert_refused(
        &mut mcp,
        &u34_target,
        &u34_before,
        u34_exc_cert,
        u712_cert,
        "u34 Fixed midpoint splice",
    );

    let u34_bad_cell_lb = replace_canonical_once(
        &u34_before,
        u34_exc,
        &set_obj_field(
            u34_exc,
            "refutation",
            set_obj_field(
                u34_refut,
                "cell_worst_case_position_error_lb_m",
                Tree::Str("1/8".to_owned()),
            ),
        ),
    );
    mcp_assert_tamper_refused(
        &mut mcp,
        &u34_target,
        &u34_bad_cell_lb,
        "audited proof does not cover the recorded mission cell",
        "u34 forged cell_lb",
    );
    rewrite_answer_and_receipt(&u34_store, "mcp-u34-range", u34_ans, &u34_before);
    mcp.assert_readers_ok(&u34_arg, "restored u34");
    mcp.assert_replay(&u34_env, &u34_args, "Certified");
    mcp.assert_conflict(
        &synth_args(&u34_file, &u34_store, "mcp-u34-range", Some(0)),
        "u34 budget conflict",
    );

    // 2. {1, 2}, U=3/4, eps=0..1/2: open-upper [0, 5/16) separates midpoint margin 5/16 &
    //    winning probes (5/16, 5/8] from uniform margin infimum 0 & uniform probes [5/8, 5/8].
    let (_, eps_store, eps_args, eps_env) = mcp_synth_docking(
        &mut mcp,
        &dir,
        "mcp-eps-range",
        r#""gains=1,2","command_bound=3/4","reading_error=0..1/2""#,
    );
    let eps_res = eps_env.get("result").unwrap();
    let eps_ans = eps_res.get("answer_path").unwrap().as_str().unwrap();
    let eps_arg = format!(r#"{{"answer":"{eps_ans}"}}"#);
    let eps_target = McpAnswerTarget {
        store: &eps_store,
        key: "mcp-eps-range",
        answer_path: eps_ans,
        answer_arg: &eps_arg,
        synth_args: &eps_args,
    };
    let eps_inc = &eps_res.get("included").unwrap().as_array().unwrap()[0];
    let eps_pol = eps_inc.get("policy").unwrap();
    assert_eq!(
        eps_pol
            .get("uniform_separation_margin_inf")
            .and_then(Tree::as_str),
        Some("0")
    );
    assert_eq!(
        eps_pol
            .get("uniform_winning_probe_intervals")
            .unwrap()
            .as_array()
            .unwrap()[0]
            .get("bracket")
            .and_then(Tree::as_str),
        Some("[5/8, 5/8]")
    );
    mcp.assert_readers_ok(&eps_arg, "eps-range");
    mcp.assert_replay(&eps_env, &eps_args, "Certified");

    let (_, _, _, mid532_env) = mcp_synth_docking(
        &mut mcp,
        &dir,
        "mcp-eps532-pt",
        r#""gains=1,2","command_bound=3/4","reading_error=5/32""#,
    );
    let eps_inc_cert = eps_res
        .get("certificates")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c.get("kind").and_then(Tree::as_str) == Some("finite-game"))
        .unwrap();
    let mid532_cert = &mid532_env
        .get("result")
        .unwrap()
        .get("certificates")
        .unwrap()
        .as_array()
        .unwrap()[0];
    let eps_before = fs::read_to_string(eps_ans).unwrap();
    mcp_assert_spliced_cert_refused(
        &mut mcp,
        &eps_target,
        &eps_before,
        eps_inc_cert,
        mid532_cert,
        "eps Fixed midpoint splice",
    );

    let eps_bad_margin = replace_canonical_once(
        &eps_before,
        eps_inc,
        &set_obj_field(
            eps_inc,
            "policy",
            set_obj_field(
                eps_pol,
                "uniform_separation_margin_inf",
                Tree::Str("5/16".to_owned()),
            ),
        ),
    );
    let eps_rec = eps_inc_cert.get("recomputed").unwrap();
    let mut eps_bad_verts = eps_rec
        .get("error_vertices")
        .unwrap()
        .as_array()
        .unwrap()
        .to_vec();
    eps_bad_verts[0] = push_obj_field(&eps_bad_verts[0], "extra", Tree::Str("1".to_owned()));
    let eps_extra_vert = replace_canonical_once(
        &eps_before,
        eps_inc_cert,
        &set_obj_field(
            eps_inc_cert,
            "recomputed",
            set_obj_field(eps_rec, "error_vertices", Tree::Arr(eps_bad_verts)),
        ),
    );
    for (edited, replay_obs, label) in [
        (
            eps_bad_margin.as_str(),
            "audited proof does not cover the recorded mission cell",
            "eps forged uniform margin",
        ),
        (
            eps_extra_vert.as_str(),
            "recorded certificate differs from audited bytes",
            "eps unknown key in error_vertices",
        ),
    ] {
        mcp_assert_tamper_refused(&mut mcp, &eps_target, edited, replay_obs, label);
    }
    rewrite_answer_and_receipt(&eps_store, "mcp-eps-range", eps_ans, &eps_before);
    mcp.assert_readers_ok(&eps_arg, "restored eps-range");
    mcp.assert_replay(&eps_env, &eps_args, "Certified");

    // 3. {1, 2}, U=1/2..1, eps=3/10: splicing genuine [1/2, 3/5] alias cert onto [1/2, 7/10]
    //    and unknown key on undecided dock-u-open-boundary must refuse across readers and replay.
    let (_, u310_store, u310_args, u310_env) = mcp_synth_docking(
        &mut mcp,
        &dir,
        "mcp-u310-range",
        r#""gains=1,2","command_bound=1/2..1","reading_error=3/10""#,
    );
    let (_, _, _, u35_env) = mcp_synth_docking(
        &mut mcp,
        &dir,
        "mcp-u35-range",
        r#""gains=1,2","command_bound=1/2..3/5","reading_error=3/10""#,
    );
    let u310_res = u310_env.get("result").unwrap();
    let u310_ans = u310_res.get("answer_path").unwrap().as_str().unwrap();
    let u310_arg = format!(r#"{{"answer":"{u310_ans}"}}"#);
    let u310_target = McpAnswerTarget {
        store: &u310_store,
        key: "mcp-u310-range",
        answer_path: u310_ans,
        answer_arg: &u310_arg,
        synth_args: &u310_args,
    };
    let u310_exc_cert = u310_res
        .get("certificates")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c.get("kind").and_then(Tree::as_str) == Some("alias-pair"))
        .unwrap();
    let u35_cert = &u35_env
        .get("result")
        .unwrap()
        .get("certificates")
        .unwrap()
        .as_array()
        .unwrap()[0];
    let u310_before = fs::read_to_string(u310_ans).unwrap();
    mcp_assert_spliced_cert_refused(
        &mut mcp,
        &u310_target,
        &u310_before,
        u310_exc_cert,
        u35_cert,
        "u310 spliced 3/5 cert",
    );
    let u310_und = &u310_res.get("undecided").unwrap().as_array().unwrap()[0];
    let u310_und_extra = replace_canonical_once(
        &u310_before,
        u310_und,
        &push_obj_field(u310_und, "extra", Tree::Str("1".to_owned())),
    );
    mcp_assert_tamper_refused(
        &mut mcp,
        &u310_target,
        &u310_und_extra,
        "inconsistent cells or certificate references",
        "u310 unknown key on undecided cell",
    );
    rewrite_answer_and_receipt(&u310_store, "mcp-u310-range", u310_ans, &u310_before);
    mcp.assert_replay(&u310_env, &u310_args, "Certified");

    // 4. Genuine point mission {1, 2}, U=3/4, eps=1/4 preserves Fixed [0,0] shape, excludes
    //    probe=1/2, and refuses forged [1/2, 5/8] winning_probe_intervals across readers & replay.
    let (_, pt14_store, pt14_args, pt14_env) = mcp_synth_docking(
        &mut mcp,
        &dir,
        "mcp-eps14-pt",
        r#""gains=1,2","command_bound=3/4","reading_error=1/4""#,
    );
    let pt14_res = pt14_env.get("result").unwrap();
    let pt14_ans = pt14_res.get("answer_path").unwrap().as_str().unwrap();
    let pt14_arg = format!(r#"{{"answer":"{pt14_ans}"}}"#);
    let pt14_target = McpAnswerTarget {
        store: &pt14_store,
        key: "mcp-eps14-pt",
        answer_path: pt14_ans,
        answer_arg: &pt14_arg,
        synth_args: &pt14_args,
    };
    let pt14_pol = pt14_res.get("included").unwrap().as_array().unwrap()[0]
        .get("policy")
        .unwrap();
    assert!(pt14_pol.get("uniform_separation_margin_inf").is_none());
    assert!(pt14_pol.get("uniform_winning_probe_intervals").is_none());
    mcp.assert_readers_ok(&pt14_arg, "eps14-pt");
    mcp.assert_replay(&pt14_env, &pt14_args, "Certified");

    let pt14_before = fs::read_to_string(pt14_ans).unwrap();
    assert_eq!(pt14_before.matches(r#""lo_closed":false"#).count(), 1);
    let forged_pt14 = pt14_before
        .replacen("(1/2, 5/8]", "[1/2, 5/8]", 1)
        .replacen(r#""lo_closed":false"#, r#""lo_closed":true"#, 1);
    assert_ne!(forged_pt14, pt14_before);
    mcp_assert_tamper_refused(
        &mut mcp,
        &pt14_target,
        &forged_pt14,
        "audited proof does not cover the recorded mission cell",
        "eps14 forged probe=1/2",
    );
    rewrite_answer_and_receipt(&pt14_store, "mcp-eps14-pt", pt14_ans, &pt14_before);
    mcp.assert_readers_ok(&pt14_arg, "restored eps14-pt");
    mcp.assert_replay(&pt14_env, &pt14_args, "Certified");

    mcp.finish();
}
