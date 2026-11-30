//! UBR-01 `scripts/e2e/bridge_contracts_and_map.sh` lane for a commit-pinned RCH Cargo test.
#![deny(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use xtask::e2e_json::{JsonValue, parse_strict};
use xtask::e2e_runner::run_script;

/// Assertions the script must log as passed (live-tree telemetry and layer checks).
const REQUIRED_PASSES: &[&str] = &[
    "xtask_ubr01_tests_exit",
    "live_check_contracts_exit",
    "cap_enforcement_informational",
    "loc_telemetry_xtask_advisory",
    "loc_telemetry_frob-conformance_advisory",
    "loc_telemetry_frob-core_advisory",
    "loc_telemetry_frob_weights_cap",
    "loc_telemetry_frob_worldmodel_cap",
    "live_check_layers_exit",
    "live_check_layers_no_findings",
];

#[test]
#[ignore = "pinned e2e: the orchestrator runs it with --ignored"]
fn bridge_contracts_and_map_plain() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve pinned workspace");
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after epoch")
        .as_nanos();
    let work = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("ubr-01-plain-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&work).expect("create private lane directory");
    let work = work.canonicalize().expect("resolve lane directory");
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
        ("CARGO_BUILD_JOBS", "1"),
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
        &["--script", "bridge_contracts_and_map"],
        &vars,
    )
    .expect("launch bridge_contracts_and_map via run-all.sh");
    let stdout = String::from_utf8_lossy(&run.stdout);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(
        run.status.code(),
        Some(0),
        "bridge_contracts_and_map failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert_eq!(
        stdout
            .lines()
            .filter(|line| line.starts_with("PASS  bridge_contracts_and_map "))
            .count(),
        1,
        "{stdout}"
    );

    let mut passed = Vec::new();
    for entry in fs::read_dir(logs.join("bridge_contracts_and_map")).expect("find lane logs") {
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
            "1",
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
        .env("CARGO_NET_OFFLINE", "true")
        .status()
        .expect("launch pinned frob-e2e build");
    assert!(status.success(), "pinned frob-e2e build: {status}");
    let tool = target.join("debug/frob-e2e");
    assert!(tool.is_file(), "pinned frob-e2e missing: {tool:?}");
    tool
}
