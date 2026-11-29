//! N39a-03 `scripts/e2e/tenfold_clock.sh` lanes for a commit-pinned RCH Cargo test.
#![deny(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use xtask::e2e_json::{JsonValue, parse_strict};
use xtask::e2e_runner::run_script;

static PINNED_TOOL: OnceLock<PathBuf> = OnceLock::new();

#[test]
#[ignore = "pinned e2e: the orchestrator runs it with --ignored"]
fn tenfold_clock_plain() {
    run_lane("n39a-03-plain", &[], 1, true);
}

#[test]
#[ignore = "pinned e2e: the orchestrator runs it with --ignored"]
fn tenfold_clock_verify_plants() {
    run_lane("n39a-03-verify-plants", &["--verify-plants"], 2, false);
}

fn run_lane(tag: &str, flags: &[&str], expected_passes: usize, expect_arms_metric: bool) {
    let (root, work, tool) = prepare_lane(tag);
    let logs = work.join("logs");
    let scratch = work.join("scratch");
    let target_base = work.join("rch-target");
    fs::create_dir_all(&logs).expect("create lane logs dir");
    fs::create_dir_all(&scratch).expect("create lane scratch dir");
    fs::create_dir_all(&target_base).expect("create lane target base");
    assert!(
        !work.starts_with(&root),
        "lane scratch must live outside checkout: {work:?}"
    );

    let vars = [
        ("CARGO_BUILD_JOBS", "1"),
        ("CARGO_NET_OFFLINE", "true"),
        ("E2E_LOGS_ROOT", logs.to_str().unwrap()),
        ("E2E_SCRATCH_ROOT", scratch.to_str().unwrap()),
        ("RCH_TARGET_BASE", target_base.to_str().unwrap()),
        ("FROB_E2E_CARGO_TARGET_DIR", target_base.to_str().unwrap()),
        ("FROB_E2E_TOOL", tool.to_str().unwrap()),
        ("E2E_DRY_RUN", "0"),
    ];

    let mut args = vec!["--script", "tenfold_clock"];
    args.extend_from_slice(flags);
    let run = run_script("scripts/e2e/run-all.sh", &args, &vars)
        .expect("launch tenfold_clock via run-all.sh");
    let stdout = String::from_utf8_lossy(&run.stdout);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(
        run.status.code(),
        Some(0),
        "tenfold_clock {flags:?} failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );

    let passed = stdout
        .lines()
        .filter(|line| line.starts_with("PASS  tenfold_clock "))
        .count();
    assert_eq!(passed, expected_passes, "{stdout}");

    let mut checked_logs = 0usize;
    for entry in fs::read_dir(logs.join("tenfold_clock")).expect("find tenfold_clock logs") {
        let path = entry.expect("read log entry").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("ndjson") {
            continue;
        }
        let mut saw_arms_metric = false;
        let mut saw_arm1_clock = false;
        let mut controls_caught = 0usize;
        let log_text = fs::read_to_string(&path).expect("read tenfold_clock log");
        for line in log_text.lines() {
            let row = parse_strict(line).expect("parse tenfold_clock NDJSON row");
            let ev = row.get("event").and_then(JsonValue::as_str);
            if ev == Some("metric") {
                match row.get("name").and_then(JsonValue::as_str) {
                    Some("tenfold_clock_arms_verified") => saw_arms_metric = true,
                    Some("arm1_clock_s") => saw_arm1_clock = true,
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
        if expect_arms_metric {
            assert!(
                saw_arms_metric,
                "missing tenfold_clock_arms_verified metric in {path:?}"
            );
            assert!(saw_arm1_clock, "missing arm1_clock_s metric in {path:?}");
            assert!(
                controls_caught >= 3,
                "expected >= 3 caught negative controls in {path:?}, found {controls_caught}"
            );
        }
        checked_logs += 1;
    }
    assert_eq!(checked_logs, expected_passes, "one log per invocation");
}

fn prepare_lane(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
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
    let tool = PINNED_TOOL
        .get_or_init(|| build_pinned_e2e_tool(&root))
        .clone();
    (root, work, tool)
}

fn build_pinned_e2e_tool(root: &Path) -> PathBuf {
    let manifest = root.join("Cargo.toml");
    let target = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("n39a-03-frob-e2e-tool-{}", std::process::id()));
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
        .env("CARGO_NET_OFFLINE", "true")
        .status()
        .expect("launch pinned frob-e2e build");
    assert!(status.success(), "pinned frob-e2e build: {status}");

    let tool = target.join("debug/frob-e2e");
    assert!(tool.is_file(), "pinned frob-e2e missing: {tool:?}");
    tool
}
