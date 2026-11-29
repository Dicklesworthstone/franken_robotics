//! N41-18 `scripts/session/first/step-1.sh` lanes for a commit-pinned RCH Cargo test.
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
fn first_session_step1_plain() {
    run_lane("n41-18-plain", &["--small"], 1, true);
}

#[test]
#[ignore = "pinned e2e: the orchestrator runs it with --ignored"]
fn first_session_step1_verify_plants() {
    run_lane("n41-18-verify-plants", &["--verify-plants"], 2, false);
}

fn run_lane(tag: &str, flags: &[&str], expected_passes: usize, expect_full_controls: bool) {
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

    let mut args = vec![
        "--scripts-dir",
        "scripts/session/first",
        "--script",
        "step-1",
    ];
    args.extend_from_slice(flags);
    let run =
        run_script("scripts/e2e/run-all.sh", &args, &vars).expect("launch step-1 via run-all.sh");
    let stdout = String::from_utf8_lossy(&run.stdout);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(
        run.status.code(),
        Some(0),
        "step-1 {flags:?} failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );

    let passed = stdout
        .lines()
        .filter(|line| line.starts_with("PASS  step-1 "))
        .count();
    assert_eq!(passed, expected_passes, "{stdout}");

    let mut checked_logs = 0usize;
    for entry in fs::read_dir(logs.join("step-1")).expect("find step-1 logs") {
        let path = entry.expect("read log entry").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("ndjson") {
            continue;
        }
        let mut saw_wall_metric = false;
        let mut saw_pkg_metric = false;
        let mut controls_caught = 0usize;
        let log_text = fs::read_to_string(&path).expect("read step-1 log");
        for line in log_text.lines() {
            let row = parse_strict(line).expect("parse step-1 NDJSON row");
            let ev = row.get("event").and_then(JsonValue::as_str);
            if ev == Some("metric") {
                match row.get("name").and_then(JsonValue::as_str) {
                    Some("cargo_check_wall_seconds") => saw_wall_metric = true,
                    Some("workspace_packages") => saw_pkg_metric = true,
                    _ => {}
                }
            }
            if ev == Some("assert")
                && row.get("kind").and_then(JsonValue::as_str) == Some("negative-control")
                && row.get("caught").and_then(JsonValue::as_bool) == Some(true)
            {
                controls_caught += 1;
            }
        }
        if expect_full_controls {
            assert!(
                saw_wall_metric,
                "missing cargo_check_wall_seconds metric in {path:?}"
            );
            assert!(
                saw_pkg_metric,
                "missing workspace_packages metric in {path:?}"
            );
            assert!(
                controls_caught >= 2,
                "expected >= 2 caught negative controls (dirty-sibling + tampered-record) in {path:?}, found {controls_caught}"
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
                .join(format!("n41-18-shared-target-{}", std::process::id()));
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
