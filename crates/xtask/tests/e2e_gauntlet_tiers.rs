//! N38a-02 `scripts/e2e/gauntlet_tiers.sh` lanes for a commit-pinned RCH Cargo test.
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
fn gauntlet_tiers_plain() {
    run_lane("n38a-02-plain", &[], true);
}

#[test]
#[ignore = "pinned e2e: the orchestrator runs it with --ignored"]
fn gauntlet_tiers_verify_plants() {
    run_lane("n38a-02-verify-plants", &["--verify-plants"], false);
}

fn run_lane(tag: &str, flags: &[&str], check_plain_asserts: bool) {
    let (root, work, tool, target_base) = prepare_lane(tag);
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
        ("RCH_TARGET_BASE", target_base.to_str().unwrap()),
        ("FROB_E2E_CARGO_TARGET_DIR", target_base.to_str().unwrap()),
        ("FROB_E2E_TOOL", tool.to_str().unwrap()),
        ("E2E_DRY_RUN", "0"),
    ];

    let mut args = vec!["--script", "gauntlet_tiers"];
    args.extend_from_slice(flags);
    let run = run_script("scripts/e2e/run-all.sh", &args, &vars)
        .expect("launch gauntlet_tiers via run-all.sh");
    let stdout = String::from_utf8_lossy(&run.stdout);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(
        run.status.code(),
        Some(0),
        "gauntlet_tiers {flags:?} failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );

    if check_plain_asserts {
        assert_eq!(
            stdout
                .lines()
                .filter(|line| line.starts_with("PASS  gauntlet_tiers "))
                .count(),
            1,
            "{stdout}"
        );
        let mut passed = Vec::new();
        for entry in fs::read_dir(logs.join("gauntlet_tiers")).expect("find gauntlet_tiers logs") {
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
            "tier_runner_units_exit",
            "g0_laws_exit",
            "g1_known_answers_exit",
            "g2_parity_exit",
            "g3_metamorphic_exit",
            "g4_chaos_exit",
            "g5_determinism_exit",
            "drop_control_gate_not_eligible",
        ] {
            assert!(
                passed.iter().any(|p| p == req),
                "missing passed assert `{req}` in {passed:?}"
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
    let (tool, target_base) = PINNED_TOOL
        .get_or_init(|| build_pinned_e2e_tool(&root))
        .clone();
    (root, work, tool, target_base)
}

fn build_pinned_e2e_tool(root: &Path) -> (PathBuf, PathBuf) {
    let manifest = root.join("Cargo.toml");
    let target = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("n38a-02-frob-e2e-tool-{}", std::process::id()));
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
