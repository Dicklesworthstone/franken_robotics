//! N25a-01 `scripts/e2e/mission_boundaries.sh` lane for a commit-pinned RCH Cargo test.
#![deny(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use xtask::e2e_runner::run_script;

static PINNED_TOOL: OnceLock<PathBuf> = OnceLock::new();

fn run_lane(label: &str, extra_args: &[&str]) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve pinned workspace");
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after epoch")
        .as_nanos();
    let work = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("n25a-01-{label}-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&work).expect("create private lane directory");
    let work = work.canonicalize().expect("resolve lane directory");
    assert!(
        !work.starts_with(&root),
        "lane scratch must live outside checkout: {work:?}"
    );
    let tool = pinned_e2e_tool(&root);
    let logs = work.join("logs");
    let scratch = work.join("scratch");
    let target_base = work.join("rch-target");
    for dir in [&logs, &scratch, &target_base] {
        fs::create_dir_all(dir).expect("create lane dir");
    }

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
    let mut args = vec!["--script", "mission_boundaries"];
    args.extend_from_slice(extra_args);
    let run = run_script("scripts/e2e/run-all.sh", &args, &vars)
        .expect("launch mission_boundaries via run-all.sh");
    let stdout = String::from_utf8_lossy(&run.stdout);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(
        run.status.code(),
        Some(0),
        "mission_boundaries {extra_args:?} failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
}

#[test]
#[ignore = "pinned e2e: the orchestrator runs it with --ignored"]
fn mission_boundaries_plain_and_plants() {
    run_lane("plain", &[]);
    run_lane("verify-plants", &["--verify-plants"]);
}

fn pinned_e2e_tool(root: &Path) -> PathBuf {
    PINNED_TOOL
        .get_or_init(|| {
            let target = Path::new(env!("CARGO_TARGET_TMPDIR"))
                .join(format!("n25a-01-tool-{}", std::process::id()));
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
                .env("CARGO_INCREMENTAL", "0")
                .env("CARGO_PROFILE_DEV_DEBUG", "0")
                .env("CARGO_NET_OFFLINE", "true")
                .status()
                .expect("launch pinned frob-e2e build");
            assert!(status.success(), "pinned frob-e2e build: {status}");
            let tool = target.join("debug/frob-e2e");
            assert!(tool.is_file(), "pinned frob-e2e missing: {tool:?}");
            tool
        })
        .clone()
}
