//! N19c-29 `scripts/e2e/habitat_gates_status.sh` lanes for a commit-pinned RCH Cargo test.
#![deny(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use xtask::e2e_json::{JsonValue, parse_strict};
use xtask::e2e_runner::run_script;

static PINNED_TOOL: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();

#[test]
#[ignore = "pinned e2e: the orchestrator runs it with --ignored"]
fn habitat_gates_status_plain() {
    run_lane("n19c-29-plain", &[], true);
}

#[test]
#[ignore = "pinned e2e: the orchestrator runs it with --ignored"]
fn habitat_gates_status_verify_plants() {
    run_lane("n19c-29-verify-plants", &["--verify-plants"], false);
}

fn run_lane(tag: &str, flags: &[&str], check_plain_asserts: bool) {
    let (root, work, tool, target_shared) = prepare_lane(tag);
    let logs = work.join("logs");
    let scratch = work.join("scratch");
    fs::create_dir_all(&logs).expect("create lane logs dir");
    fs::create_dir_all(&scratch).expect("create lane scratch dir");
    assert!(
        !work.starts_with(&root),
        "lane scratch must live outside checkout: {work:?}"
    );

    let vars = [
        ("CARGO_BUILD_JOBS", "1"),
        ("CARGO_INCREMENTAL", "0"),
        ("CARGO_PROFILE_DEV_DEBUG", "0"),
        ("CARGO_NET_OFFLINE", "true"),
        ("E2E_LOGS_ROOT", logs.to_str().unwrap()),
        ("E2E_SCRATCH_ROOT", scratch.to_str().unwrap()),
        ("RCH_TARGET_BASE", target_shared.to_str().unwrap()),
        ("FROB_E2E_CARGO_TARGET_DIR", target_shared.to_str().unwrap()),
        ("FROB_E2E_TOOL", tool.to_str().unwrap()),
        ("E2E_DRY_RUN", "0"),
    ];

    let mut args = vec!["--script", "habitat_gates_status"];
    args.extend_from_slice(flags);
    let run = run_script("scripts/e2e/run-all.sh", &args, &vars)
        .expect("launch habitat_gates_status via run-all.sh");
    let stdout = String::from_utf8_lossy(&run.stdout);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(
        run.status.code(),
        Some(0),
        "habitat_gates_status {flags:?} failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );

    if check_plain_asserts {
        assert_eq!(
            stdout
                .lines()
                .filter(|line| line.starts_with("PASS  habitat_gates_status "))
                .count(),
            1,
            "{stdout}"
        );
        let mut passed = Vec::new();
        for entry in
            fs::read_dir(logs.join("habitat_gates_status")).expect("find habitat_gates_status logs")
        {
            let path = entry.expect("read log entry").path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("ndjson") {
                continue;
            }
            for line in fs::read_to_string(&path).expect("read log").lines() {
                let row = parse_strict(line).expect("parse NDJSON row");
                if row.get("event").and_then(JsonValue::as_str) == Some("assert")
                    && row.get("status").and_then(JsonValue::as_str) == Some("pass")
                    && let Some(name) = row.get("name").and_then(JsonValue::as_str)
                {
                    passed.push(name.to_owned());
                }
            }
        }
        for req in [
            "validate_register_exit",
            "habitat_gates_consistent_exit",
            "habitat_gates_all_exit",
            "plant_deleted_gate_hab_16_caught_exact",
            "plant_copied_threshold_pass_caught_exact",
            "plant_decided_kill_no_adr_caught_exact",
        ] {
            assert!(
                passed.iter().any(|p| p == req),
                "missing passed assert `{req}` in {passed:?}"
            );
        }
    } else {
        for plant in [
            "deleted-gate-hab-16",
            "copied-threshold-pass",
            "decided-kill-no-adr",
        ] {
            let needle = format!("plant={plant}");
            assert!(
                stdout
                    .lines()
                    .any(|line| line.starts_with("PASS  habitat_gates_status ")
                        && line.contains(&needle)),
                "missing caught plant `{plant}` in stdout:\n{stdout}"
            );
        }
    }
}

fn prepare_lane(tag: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve pinned workspace");
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after epoch")
        .as_nanos();
    let work = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("{tag}-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&work).expect("create private lane directory");
    let work = work.canonicalize().expect("resolve lane directory");
    let (tool, target_shared) = PINNED_TOOL
        .get_or_init(|| build_pinned_e2e_tool(&root))
        .clone();
    (root, work, tool, target_shared)
}

fn build_pinned_e2e_tool(root: &Path) -> (PathBuf, PathBuf) {
    let manifest = root.join("Cargo.toml");
    let target = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("n19c-29-frob-e2e-tool-{}", std::process::id()));
    fs::create_dir_all(&target).expect("create private tool target directory");
    let target = target
        .canonicalize()
        .expect("resolve tool target directory");

    let status = Command::new("cargo")
        .args([
            "build",
            "--offline",
            "-j",
            "1",
            "-p",
            "frob-conformance",
            "--bin",
            "frob-e2e",
        ])
        .arg("--manifest-path")
        .arg(&manifest)
        .current_dir(root)
        .env("CARGO_TARGET_DIR", &target)
        .env("CARGO_BUILD_BUILD_DIR", &target)
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_PROFILE_DEV_DEBUG", "0")
        .env("CARGO_NET_OFFLINE", "true")
        .status()
        .expect("launch pinned frob-e2e build");
    assert!(status.success(), "pinned frob-e2e build: {status}");

    let tool = target.join("debug/frob-e2e");
    assert!(tool.is_file(), "pinned frob-e2e missing: {tool:?}");
    (tool, target)
}
