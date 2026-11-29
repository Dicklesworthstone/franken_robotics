//! N41-REF `scripts/e2e/delivery_reasons.sh` lanes for a commit-pinned RCH Cargo test.
#![deny(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use xtask::e2e_json::{JsonValue, parse_strict};
use xtask::e2e_runner::run_script;

static PINNED_TOOL: OnceLock<PathBuf> = OnceLock::new();
static SHARED_CARGO_TARGET: OnceLock<PathBuf> = OnceLock::new();

#[test]
#[ignore = "pinned e2e: the orchestrator runs it with --ignored"]
fn delivery_reasons_plain() {
    run_lane("n41-ref-plain", &[], 1, true);
}

#[test]
#[ignore = "pinned e2e: the orchestrator runs it with --ignored"]
fn delivery_reasons_verify_plants() {
    run_lane("n41-ref-verify-plants", &["--verify-plants"], 1, false);
}

fn run_lane(tag: &str, flags: &[&str], expected_passes: usize, expect_full_gates: bool) {
    let (root, work, tool, cargo_target) = prepare_lane(tag);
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
        ("CARGO_NET_OFFLINE", "true"),
        ("E2E_LOGS_ROOT", logs.to_str().unwrap()),
        ("E2E_SCRATCH_ROOT", scratch.to_str().unwrap()),
        ("RCH_TARGET_BASE", cargo_target.to_str().unwrap()),
        ("FROB_E2E_CARGO_TARGET_DIR", cargo_target.to_str().unwrap()),
        ("FROB_E2E_TOOL", tool.to_str().unwrap()),
        ("E2E_DRY_RUN", "0"),
    ];

    let mut args = vec!["--script", "delivery_reasons"];
    args.extend_from_slice(flags);
    let run = run_script("scripts/e2e/run-all.sh", &args, &vars)
        .expect("launch delivery_reasons via run-all.sh");
    let stdout = String::from_utf8_lossy(&run.stdout);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(
        run.status.code(),
        Some(0),
        "delivery_reasons {flags:?} failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );

    let passed = stdout
        .lines()
        .filter(|line| line.starts_with("PASS  delivery_reasons "))
        .count();
    assert_eq!(passed, expected_passes, "{stdout}");

    let mut checked_logs = 0usize;
    for entry in fs::read_dir(logs.join("delivery_reasons")).expect("find delivery_reasons logs") {
        let path = entry.expect("read log entry").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("ndjson") {
            continue;
        }
        let mut saw_gaunt_01 = false;
        let mut saw_ws_08 = false;
        let mut saw_unknown_zero = false;
        let log_text = fs::read_to_string(&path).expect("read delivery_reasons log");
        for line in log_text.lines() {
            let row = parse_strict(line).expect("parse delivery_reasons NDJSON row");
            let ev = row.get("event").and_then(JsonValue::as_str);
            if ev == Some("metric")
                && row.get("name").and_then(JsonValue::as_str) == Some("unknown_reasons_or_codes")
                && row.get("value").and_then(JsonValue::as_i64) == Some(0)
            {
                saw_unknown_zero = true;
            }
            if ev == Some("summary")
                && let Some(gates) = row.get("gates").and_then(JsonValue::as_array)
            {
                for g in gates {
                    let id = g.get("id").and_then(JsonValue::as_str);
                    let measured_ok = g.get("measured_ok").and_then(JsonValue::as_bool);
                    let caught = g
                        .get("controls_caught")
                        .and_then(JsonValue::as_i64)
                        .unwrap_or(0);
                    if id == Some("GATE-GAUNT-01") && measured_ok == Some(true) && caught >= 1 {
                        saw_gaunt_01 = true;
                    }
                    if id == Some("GATE-WS-08") && measured_ok == Some(true) && caught >= 1 {
                        saw_ws_08 = true;
                    }
                }
            }
        }
        if expect_full_gates {
            assert!(
                saw_gaunt_01,
                "missing claimable GATE-GAUNT-01 summary in {path:?}"
            );
            assert!(
                saw_ws_08,
                "missing claimable GATE-WS-08 summary in {path:?}"
            );
            assert!(
                saw_unknown_zero,
                "missing unknown_reasons_or_codes == 0 metric in {path:?}"
            );
        }
        checked_logs += 1;
    }
    assert_eq!(checked_logs, expected_passes, "one log per invocation");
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
    let cargo_target = SHARED_CARGO_TARGET
        .get_or_init(|| {
            let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
                .join(format!("n41-ref-shared-target-{}", std::process::id()));
            fs::create_dir_all(&dir).expect("create shared cargo target dir");
            dir.canonicalize().expect("resolve shared cargo target dir")
        })
        .clone();
    let tool = PINNED_TOOL
        .get_or_init(|| build_pinned_e2e_tool(&root, &cargo_target))
        .clone();
    (root, work, tool, cargo_target)
}

fn build_pinned_e2e_tool(root: &Path, target: &Path) -> PathBuf {
    let manifest = root.join("Cargo.toml");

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
        .env("CARGO_TARGET_DIR", target)
        .env("CARGO_BUILD_BUILD_DIR", target)
        .env("CARGO_NET_OFFLINE", "true")
        .status()
        .expect("launch pinned frob-e2e build");
    assert!(status.success(), "pinned frob-e2e build: {status}");

    let tool = target.join("debug/frob-e2e");
    assert!(tool.is_file(), "pinned frob-e2e missing: {tool:?}");
    tool
}
