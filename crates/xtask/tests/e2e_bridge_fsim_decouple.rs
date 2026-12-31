//! UBR-03 `scripts/e2e/bridge_fsim_decouple.sh` lane for a commit-pinned RCH Cargo test.
#![deny(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use xtask::e2e_json::{JsonValue, parse_strict};
use xtask::e2e_runner::run_script;

/// Assertions the script must log as passed (manifest, feature walk, cargo tree, 790 envelope,
/// referee opt-in build, ledger entry).
const REQUIRED_PASSES: &[&str] = &[
    "manifest_decouple_check_exit",
    "xtask_fsim_decouple_tests_exit",
    "cargo_tree_frob-verbs_exit",
    "cargo_tree_frob-verbs_root_listed",
    "cargo_tree_frob-verbs_airlock_edges",
    "cargo_tree_frob-cli_exit",
    "cargo_tree_frob-cli_root_listed",
    "cargo_tree_frob-cli_airlock_edges",
    "frob_verbs_790_unit_list_exit",
    "frob_verbs_790_unit_exit",
    "frob_verbs_790_unit_exact_count",
    "frob_cli_790_envelope_list_exit",
    "frob_cli_790_envelope_exit",
    "frob_cli_790_envelope_exact_count",
    "frob_cli_default_790_exit",
    "frob_cli_default_790_verified",
    "misspelled_filter_cargo_exit_zero",
    "misspelled_filter_zero_run_caught",
    "cargo_check_referee_exit",
    "frob_verbs_referee_sanity_list_exit",
    "frob_verbs_referee_sanity_run_exit",
    "frob_verbs_referee_sanity_exact_count",
    "frob_verbs_referee_reexec_list_exit",
    "frob_verbs_referee_reexec_run_exit",
    "frob_verbs_referee_reexec_exact_count",
    "build_frob_referee_exit",
    "frob_cli_referee_g1_verified",
    "kill_fsim_ledger_ubr03_entry",
];

#[test]
#[ignore = "pinned e2e: the orchestrator runs it with --ignored"]
fn bridge_fsim_decouple_plain() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve pinned workspace");
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after epoch")
        .as_nanos();
    let work = lane_scratch_outside_root(
        &root,
        &format!("ubr-03-plain-{}-{stamp}", std::process::id()),
    );
    assert!(
        !work.starts_with(&root),
        "lane scratch must live outside checkout: {work:?}"
    );
    let tool = build_pinned_e2e_tool(&root, &work);
    let logs = work.join("logs");
    let scratch = work.join("scratch");
    let target_base = work.join("rch-target");
    for dir in [&logs, &scratch, &target_base] {
        fs::create_dir_all(dir).expect("create lane dir");
    }

    let vars = [
        ("CARGO_BUILD_JOBS", "4"),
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
    let run = run_script(
        "scripts/e2e/run-all.sh",
        &["--script", "bridge_fsim_decouple"],
        &vars,
    )
    .expect("launch bridge_fsim_decouple via run-all.sh");
    let stdout = String::from_utf8_lossy(&run.stdout);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(
        run.status.code(),
        Some(0),
        "bridge_fsim_decouple failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert_eq!(
        stdout
            .lines()
            .filter(|line| line.starts_with("PASS  bridge_fsim_decouple "))
            .count(),
        1,
        "{stdout}"
    );

    let mut passed = Vec::new();
    for entry in fs::read_dir(logs.join("bridge_fsim_decouple")).expect("find lane logs") {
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
    for name in REQUIRED_PASSES {
        assert!(
            passed.iter().any(|p| p == name),
            "assert `{name}` missing or not passed; passed: {passed:?}"
        );
    }
}

fn build_pinned_e2e_tool(root: &Path, work: &Path) -> PathBuf {
    let target = work.join("frob-e2e-tool");
    fs::create_dir_all(&target).expect("create private tool target directory");
    let status = Command::new("cargo")
        .args([
            "build",
            "--offline",
            "-j",
            "4",
            "-p",
            "frob-conformance",
            "--bin",
            "frob-e2e",
        ])
        .arg("--manifest-path")
        .arg(root.join("Cargo.toml"))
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
    tool
}

/// Choose a scratch directory outside `root`. Prefers `CARGO_TARGET_TMPDIR` when
/// the build target sits outside the checkout (orchestrator lanes), and falls
/// back to `BIG_SCRATCH` / `TMPDIR` / `std::env::temp_dir()` / `/tmp` when RCH
/// rewrites `CARGO_TARGET_DIR` inside `<checkout>/.rch-target-*`.
fn lane_scratch_outside_root(root: &Path, name: &str) -> PathBuf {
    let mut candidates = vec![PathBuf::from(env!("CARGO_TARGET_TMPDIR"))];
    for var in ["BIG_SCRATCH", "TMPDIR"] {
        if let Some(val) = std::env::var_os(var)
            && !val.is_empty()
        {
            candidates.push(PathBuf::from(val));
        }
    }
    candidates.push(std::env::temp_dir());
    let fallback = PathBuf::from("/tmp");
    if fallback.is_dir() {
        candidates.push(fallback);
    }
    let base = candidates
        .into_iter()
        .find(|cand| {
            let _ = fs::create_dir_all(cand);
            cand.is_dir()
                && !cand
                    .canonicalize()
                    .unwrap_or_else(|_| cand.clone())
                    .starts_with(root)
        })
        .expect("find scratch base directory outside checkout");
    let work = base.join(name);
    fs::create_dir_all(&work).expect("create private lane directory");
    work.canonicalize().expect("resolve lane directory")
}

#[test]
fn lane_scratch_selection_stays_outside_checkout() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root");
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after epoch")
        .as_nanos();
    let work = lane_scratch_outside_root(
        &root,
        &format!("ubr-03-scratch-unit-{}-{stamp}", std::process::id()),
    );
    assert!(work.is_dir());
    assert!(
        !work.starts_with(&root),
        "lane scratch must live outside checkout even under RCH target dirs: {work:?}"
    );
}
