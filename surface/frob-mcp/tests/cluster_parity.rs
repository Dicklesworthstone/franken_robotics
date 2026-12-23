#![forbid(unsafe_code)]

//! `<= 7`-tool MCP cluster cap & bit-for-bit `frob-verbs` registry parity tests
//! (`RCB-12`, `RCB-13`, `RCB-T04`), including planted 8th-tool negative control.

use frob_mcp::clusters::{
    ClusterError, McpCluster, all_clusters, validate_clusters,
    weights_wm::{WEIGHTS_WM_CLUSTERS, record_frontier_mcp_call},
};
use frob_verbs::envelope::Tree;
use frob_verbs::frontier_wire::{WEIGHTS_VERBS, WM_VERBS, verify_frontier_cluster_partition};
use frob_verbs::registry::{MAX_TOOLS_PER_TASK_CLUSTER, VERBS, lookup_entry_json};

#[test]
fn static_tasks_list_and_call_the_same_registered_union() {
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let state =
        std::env::temp_dir().join(format!("frob-static-{}-{stamp}.json", std::process::id()));
    let run = |clusters: &str, method: &str, params: &str, with_invoke: bool| {
        let request =
            format!(r#"{{"jsonrpc":"2.0","id":"static","method":"{method}","params":{params}}}"#);
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_frob-mcp"));
        if with_invoke {
            cmd.arg("--with-verb-invoke");
        }
        let output = cmd
            .env_remove("FROB_SESSION")
            .env("FROB_SESSION_STATE", &state)
            .args(["--clusters", clusters, "--stdio-once", &request])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let reply = Tree::parse(output.stdout.trim_ascii()).unwrap();
        assert_eq!(reply.get("id").and_then(Tree::as_str), Some("static"));
        reply
    };
    let list = |clusters: &str, params: &str| {
        let reply = run(clusters, "tools/list", params, false);
        let tools = reply
            .get("result")
            .unwrap()
            .get("tools")
            .unwrap()
            .as_array()
            .unwrap();
        tools
            .iter()
            .map(|tool| tool.get("name").unwrap().as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let tasks = "orient,author,simulate";
    let expected: Vec<_> = VERBS
        .iter()
        .filter(|entry| {
            entry.name == "session.focus"
                || entry
                    .task_clusters
                    .iter()
                    .any(|name| tasks.split(',').any(|v| v == *name))
        })
        .map(|entry| entry.tool_name())
        .collect();
    assert!(expected.iter().any(|name| name == "doctor"));
    assert!(expected.iter().any(|name| name == "sim_run"));
    assert_eq!(list(tasks, "{}"), expected);
    assert_eq!(list("simulate,orient,author,orient", "{}"), expected);
    assert_eq!(
        list("orient,author", r#"{"includeTags":["task:simulate"]}"#),
        ["session_focus"]
    );
    assert_eq!(list("all", "{}").len(), VERBS.len());

    let open = r#"{"name":"session_open","arguments":{"idempotency_key":"invisible"}}"#;
    let wrapped = r#"{"name":"verb_invoke","arguments":{"verb":"session.open","arguments":{"idempotency_key":"invisible"}}}"#;
    for (selection, params, invoke) in [
        (tasks, open, false),
        (tasks, wrapped, true),
        ("all", wrapped, false),
    ] {
        let denied = run(selection, "tools/call", params, invoke);
        let error = denied.get("error").expect("outside the static set");
        assert_eq!(error.get("code").and_then(Tree::as_int53), Some(-32602));
        assert!(
            error
                .get("message")
                .and_then(Tree::as_str)
                .unwrap()
                .starts_with("Unknown tool")
        );
    }
    assert!(!state.exists());
    let focus = run(
        tasks,
        "tools/call",
        r#"{"name":"session_focus","arguments":{"cluster":"mission"}}"#,
        false,
    );
    let result = focus.get("result").unwrap();
    let content = result.get("structuredContent").unwrap();
    assert_eq!(content.get("ok"), Some(&Tree::Bool(true)));
    assert!(
        content
            .get("warnings")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .any(|w| { w.get("code").and_then(Tree::as_str) == Some("focus-static") })
    );
    let text = result.get("content").unwrap().as_array().unwrap()[0]
        .get("text")
        .unwrap()
        .as_str()
        .unwrap();
    assert_eq!(Tree::parse(text.as_bytes()).unwrap(), *content);
    assert_eq!(list(tasks, "{}"), expected);
    let shown = run(
        tasks,
        "tools/call",
        r#"{"name":"verb_invoke","arguments":{"verb":"session.show"}}"#,
        true,
    );
    let shown = shown
        .get("result")
        .unwrap()
        .get("structuredContent")
        .unwrap()
        .get("result")
        .unwrap();
    assert_eq!(shown.get("focus").and_then(Tree::as_str), Some("mission"));
}

#[test]
fn stdio_invalid_frames_cannot_open_a_registered_session_or_stop_the_server() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::time::{SystemTime, UNIX_EPOCH};

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let state = std::env::temp_dir().join(format!("frob-id-{}-{stamp}.json", std::process::id()));
    let run = |frames: &[String]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_frob-mcp"))
            .env_remove("FROB_SESSION")
            .env("FROB_SESSION_STATE", &state)
            .args(["--stdio", "--clusters", "housekeeping"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        for frame in frames {
            writeln!(input, "{frame}").unwrap();
        }
        drop(input);
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(|line| Tree::parse(line.as_bytes()).unwrap())
            .collect::<Vec<_>>()
    };
    let open = |version: &str, id: &str| {
        format!(
            r#"{{"jsonrpc":"{version}","id":{id},"method":"tools/call","params":{{"name":"session_open","arguments":{{"namespace":"rpc","idempotency_key":"first"}}}}}}"#
        )
    };
    let mut frames: Vec<_> = [
        "9007199254740993",
        "9007199254740992",
        "null",
        "[]",
        "false",
        "0.5",
        "1.0000000000000001",
        "2e-3",
        "{}",
    ]
    .map(|id| open("2.0", id))
    .into();
    frames.push(open("1.0", "12"));
    frames.push(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#.into());
    frames.push(r#"{"jsonrpc":"2.0","method":"ping","id":"still-alive"}"#.into());
    let replies = run(&frames);
    assert_eq!(replies.len(), frames.len() - 1);
    let (last, errors) = replies.split_last().unwrap();
    for (i, reply) in errors.iter().enumerate() {
        assert_eq!(
            reply
                .get("error")
                .unwrap()
                .get("code")
                .and_then(Tree::as_int53),
            Some(-32600),
            "{reply:?}"
        );
        if i + 1 < errors.len() {
            assert_eq!(reply.get("id"), Some(&Tree::Null));
        } else {
            assert_eq!(reply.get("id").and_then(Tree::as_int53), Some(12));
        }
    }
    assert_eq!(last.get("id").and_then(Tree::as_str), Some("still-alive"));
    assert_eq!(last.get("result"), Some(&Tree::Obj(vec![])));
    assert!(!state.exists());

    // The same selected tool and arguments really do create a session with a valid ID.
    let valid = run(&[open("2.0", "12")]);
    assert_eq!(
        valid[0].get("result").unwrap().get("isError"),
        Some(&Tree::Bool(false))
    );
    assert!(state.is_file());
}

#[test]
fn invalid_static_selections_fail_before_serving() {
    for selection in [
        "orient,",
        "orient,,mission",
        "orient,misssion",
        "all,mission",
        "",
    ] {
        let reply = std::process::Command::new(env!("CARGO_BIN_EXE_frob-mcp"))
            .arg(format!("--clusters={selection}"))
            .args([
                "--stdio-once",
                r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
            ])
            .output()
            .unwrap();
        assert_eq!(reply.status.code(), Some(2), "{selection}");
        assert!(reply.stdout.is_empty());
        assert!(String::from_utf8_lossy(&reply.stderr).contains("--clusters"));
    }
}

#[test]
fn mcp_clusters_obey_cap_7_match_verbs_registry_and_reject_8th_tool() {
    assert_eq!(MAX_TOOLS_PER_TASK_CLUSTER, 7);
    assert!(verify_frontier_cluster_partition());

    // 1. All registered clusters pass <= 7 cap and match frob_verbs::registry::VERBS bit-for-bit
    let clusters = all_clusters();
    let resolved = validate_clusters(&clusters).expect("all registered clusters valid");
    assert_eq!(
        resolved.len(),
        VERBS.len(),
        "MCP clusters must cover every registered verb in registries/verbs.toml"
    );
    let mut cluster_names = std::collections::BTreeSet::new();
    for c in &clusters {
        assert!(
            cluster_names.insert(c.name.as_ref()),
            "duplicate MCP cluster name `{}`",
            c.name
        );
        assert!(
            c.verbs.len() <= MAX_TOOLS_PER_TASK_CLUSTER,
            "cluster {} exceeded cap 7",
            c.name
        );
        for &v in c.verbs.as_ref() {
            let entry_json = lookup_entry_json(v).expect("registered verb JSON schema");
            assert!(entry_json.contains(v));
        }
    }

    // 2. All 19 Frontier weights.* / wm.* verbs are covered by WEIGHTS_WM_CLUSTERS & mint provenance
    assert_eq!(WEIGHTS_WM_CLUSTERS.len(), 4);
    for &v in WEIGHTS_VERBS.iter().chain(WM_VERBS.iter()) {
        let receipt = record_frontier_mcp_call(v, "k-parity-1", "m:cart-75", 42, b"payload")
            .expect("frontier receipt");
        assert_eq!(receipt.verb, v);
        assert!(!receipt.authorization.execution_authorized.as_bool());
    }

    // 3. Negative control: planting an 8th tool in a cluster MUST fail ClusterError::ExceedsCap
    let bloated = McpCluster::static_cluster(
        "planted-8-tool-cluster",
        "Negative control exceeding 7-tool cap",
        &[
            "weights.inspect",
            "weights.diff",
            "weights.xray",
            "weights.dormant",
            "weights.patch",
            "weights.compose",
            "weights.bisect",
            "weights.eval",
        ],
    );
    assert!(matches!(
        validate_clusters(&[bloated]).expect_err("8 tools must fail cluster cap"),
        ClusterError::ExceedsCap {
            tool_count: 8,
            max_allowed: 7,
            ..
        }
    ));

    // 4. Negative control: cross-cluster duplicate verb MUST fail ClusterError::DuplicateTool
    let dup_a = McpCluster::static_cluster("dup-a", "Duplicate A", &["doctor"]);
    let dup_b = McpCluster::static_cluster("dup-b", "Duplicate B", &["doctor"]);
    assert!(matches!(
        validate_clusters(&[dup_a, dup_b]).expect_err("cross-cluster duplicate must fail"),
        ClusterError::DuplicateTool { .. }
    ));

    // 5. Negative control: unregistered or retired verb names MUST fail ClusterError::UnregisteredVerb
    const BAD_VERBS: &[&[&str]] = &[
        &["design.nonexistent_flag"],
        &["eval.audit"],
        &["eval.rankcheck"],
        &["cert.bundle"],
    ];
    for verbs in BAD_VERBS {
        let bogus = McpCluster::static_cluster(
            "planted-unknown-or-retired-verb",
            "Negative control for unknown or retired verb",
            verbs,
        );
        assert!(matches!(
            validate_clusters(&[bogus]).expect_err("unknown/retired verb must fail"),
            ClusterError::UnregisteredVerb { .. }
        ));
    }
}
