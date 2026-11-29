//! N25e-13 `scripts/e2e/augur_pilot_utility_bracket.sh` lanes for a commit-pinned RCH Cargo test.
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
fn augur_pilot_utility_bracket_plain() {
    run_lane("n25e-13-plain", &[], 1, true);
}

#[test]
#[ignore = "pinned e2e: the orchestrator runs it with --ignored"]
fn augur_pilot_utility_bracket_verify_plants() {
    run_lane("n25e-13-verify-plants", &["--verify-plants"], 2, false);
}

fn run_lane(tag: &str, flags: &[&str], expected_passes: usize, expect_pairs_metric: bool) {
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

    let mut args = vec!["--script", "augur_pilot_utility_bracket"];
    args.extend_from_slice(flags);
    let run = run_script("scripts/e2e/run-all.sh", &args, &vars)
        .expect("launch augur_pilot_utility_bracket via run-all.sh");
    let stdout = String::from_utf8_lossy(&run.stdout);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(
        run.status.code(),
        Some(0),
        "augur_pilot_utility_bracket {flags:?} failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );

    let passed = stdout
        .lines()
        .filter(|line| line.starts_with("PASS  augur_pilot_utility_bracket "))
        .count();
    assert_eq!(passed, expected_passes, "{stdout}");

    let mut checked_logs = 0usize;
    for entry in fs::read_dir(logs.join("augur_pilot_utility_bracket"))
        .expect("find augur_pilot_utility_bracket logs")
    {
        let path = entry.expect("read log entry").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("ndjson") {
            continue;
        }
        let mut saw_controls = false;
        let mut saw_pairs = false;
        let log_text = fs::read_to_string(&path).expect("read augur_pilot_utility_bracket log");
        for line in log_text.lines() {
            let row = parse_strict(line).expect("parse augur_pilot_utility_bracket NDJSON row");
            if row.get("event").and_then(JsonValue::as_str) == Some("metric") {
                match row.get("name").and_then(JsonValue::as_str) {
                    Some("pilot_controls_caught") => saw_controls = true,
                    Some("pilot_pairs_solved") => saw_pairs = true,
                    _ => {}
                }
            }
        }
        assert!(
            saw_controls,
            "missing pilot_controls_caught metric in {path:?}"
        );
        if expect_pairs_metric {
            assert!(saw_pairs, "missing pilot_pairs_solved metric in {path:?}");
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
        .join(format!("n25e-13-frob-e2e-tool-{}", std::process::id()));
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
