//! Live studio first-run (`frob-studio-first-run-zt0xr`) + BD-024 G1 referee rollout
//! verification for a commit-pinned RCH Cargo test.
#![deny(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use xtask::e2e_runner::run_script;

#[test]
#[ignore = "pinned e2e: the orchestrator runs it with --ignored"]
fn studio_first_run_default_and_docs_sync() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve pinned workspace");
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after epoch")
        .as_nanos();
    let work = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "studio-first-run-default-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(&work).expect("create private lane directory");
    let work = work.canonicalize().expect("resolve lane directory");

    let target_shared = work.join("rch-target");
    let bin_dir = work.join("bin");
    let logs = work.join("logs");
    let scratch = work.join("scratch");
    for dir in [&target_shared, &bin_dir, &logs, &scratch] {
        fs::create_dir_all(dir).expect("create dir");
    }

    let frob_default_built = build_bin(
        &root,
        &target_shared,
        &["-p", "frob-cli", "--bin", "frob"],
        "frob",
    );
    let frob_default = bin_dir.join("frob-default");
    fs::copy(&frob_default_built, &frob_default).expect("copy default frob binary");

    let frob_e2e = build_bin(
        &root,
        &target_shared,
        &["-p", "frob-conformance", "--bin", "frob-e2e"],
        "frob-e2e",
    );

    // 1. Offline status inside clean-overlay (no .git directory).
    let vars_offline = [
        ("BIG_SCRATCH", scratch.to_str().unwrap()),
        ("FROB_DEFAULT_BIN", frob_default.to_str().unwrap()),
    ];
    let offline = run_script(
        "scripts/e2e/bridge_docs_sync.sh",
        &["--offline-status"],
        &vars_offline,
    )
    .expect("run bridge_docs_sync.sh --offline-status");
    assert_eq!(
        offline.status.code(),
        Some(0),
        "bridge_docs_sync.sh --offline-status failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&offline.stdout),
        String::from_utf8_lossy(&offline.stderr),
    );

    // 2. Full UBR-05 bridge_docs_sync.sh (plain + --verify-plants) with default frob supplied.
    let vars_docs = [
        ("CARGO_BUILD_JOBS", "1"),
        ("CARGO_INCREMENTAL", "0"),
        ("CARGO_PROFILE_DEV_DEBUG", "0"),
        ("CARGO_NET_OFFLINE", "true"),
        ("BIG_SCRATCH", scratch.to_str().unwrap()),
        ("E2E_LOGS_ROOT", logs.to_str().unwrap()),
        ("E2E_SCRATCH_ROOT", scratch.to_str().unwrap()),
        ("RCH_TARGET_BASE", target_shared.to_str().unwrap()),
        ("FROB_E2E_CARGO_TARGET_DIR", target_shared.to_str().unwrap()),
        ("FROB_E2E_TOOL", frob_e2e.to_str().unwrap()),
        ("FROB_DEFAULT_BIN", frob_default.to_str().unwrap()),
        ("E2E_DRY_RUN", "0"),
    ];
    for flags in [&[][..], &["--verify-plants"][..]] {
        let mut args = vec!["--script", "bridge_docs_sync"];
        args.extend_from_slice(flags);
        let run = run_script("scripts/e2e/run-all.sh", &args, &vars_docs)
            .expect("run bridge_docs_sync via run-all.sh");
        let stdout = String::from_utf8_lossy(&run.stdout);
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert_eq!(
            run.status.code(),
            Some(0),
            "bridge_docs_sync {flags:?} failed:\nstdout:\n{stdout}\nstderr:\n{stderr}",
        );
        if flags.is_empty() {
            assert_eq!(
                stdout
                    .lines()
                    .filter(|line| line.starts_with("PASS  bridge_docs_sync "))
                    .count(),
                1,
                "{stdout}"
            );
        } else {
            for plant in ["hand-edited-gate-pass", "stale-readme-claim"] {
                let needle = format!("plant={plant}");
                assert!(
                    stdout
                        .lines()
                        .any(|line| line.starts_with("PASS  bridge_docs_sync ")
                            && line.contains(&needle)),
                    "missing caught plant `{plant}` in stdout:\n{stdout}"
                );
            }
        }
    }
}

#[test]
#[ignore = "pinned e2e: the orchestrator runs it with --ignored"]
fn studio_first_run_and_g1_referee() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve pinned workspace");
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after epoch")
        .as_nanos();
    let work = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("studio-first-run-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&work).expect("create private lane directory");
    let work = work.canonicalize().expect("resolve lane directory");

    let target_shared = work.join("rch-target");
    let target_dev = work.join("rch-target-dev");
    let bin_dir = work.join("bin");
    let logs = work.join("logs");
    let scratch = work.join("scratch");
    for dir in [&target_shared, &target_dev, &bin_dir, &logs, &scratch] {
        fs::create_dir_all(dir).expect("create dir");
    }

    let frob_default_built = build_bin(
        &root,
        &target_shared,
        &["-p", "frob-cli", "--bin", "frob"],
        "frob",
    );
    let frob_default = bin_dir.join("frob-default");
    fs::copy(&frob_default_built, &frob_default).expect("copy default frob binary");

    let frob_referee_built = build_bin_with_env(
        &root,
        &target_shared,
        &["-p", "frob-cli", "--bin", "frob", "--features", "referee"],
        &[("FROB_STACK_DEV", "0")],
        "frob",
    );
    let frob_referee = bin_dir.join("frob-referee");
    fs::copy(&frob_referee_built, &frob_referee).expect("copy referee frob binary");

    let frob_referee_dev_built = build_bin_with_env(
        &root,
        &target_dev,
        &["-p", "frob-cli", "--bin", "frob", "--features", "referee"],
        &[("FROB_STACK_DEV", "1")],
        "frob",
    );
    let frob_referee_dev = bin_dir.join("frob-referee-dev");
    fs::copy(&frob_referee_dev_built, &frob_referee_dev).expect("copy dev referee frob binary");

    let frob_e2e = build_bin(
        &root,
        &target_shared,
        &["-p", "frob-conformance", "--bin", "frob-e2e"],
        "frob-e2e",
    );

    // 1. Offline status + live --first-run examples against both default & referee frob builds.
    let vars_first_run = [
        ("BIG_SCRATCH", scratch.to_str().unwrap()),
        ("FROB_DEFAULT_BIN", frob_default.to_str().unwrap()),
        ("FROB_REFEREE_BIN", frob_referee.to_str().unwrap()),
    ];
    let offline = run_script(
        "scripts/e2e/bridge_docs_sync.sh",
        &["--offline-status"],
        &vars_first_run,
    )
    .expect("run bridge_docs_sync.sh --offline-status");
    assert_eq!(
        offline.status.code(),
        Some(0),
        "bridge_docs_sync.sh --offline-status failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&offline.stdout),
        String::from_utf8_lossy(&offline.stderr),
    );

    let first_run = run_script(
        "scripts/e2e/bridge_docs_sync.sh",
        &["--first-run"],
        &vars_first_run,
    )
    .expect("run bridge_docs_sync.sh --first-run");
    assert_eq!(
        first_run.status.code(),
        Some(0),
        "bridge_docs_sync.sh --first-run failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&first_run.stdout),
        String::from_utf8_lossy(&first_run.stderr),
    );

    // 2. Full UBR-05 bridge_docs_sync.sh (plain + --verify-plants) with both binaries supplied.
    let vars_docs = [
        ("CARGO_BUILD_JOBS", "1"),
        ("CARGO_INCREMENTAL", "0"),
        ("CARGO_PROFILE_DEV_DEBUG", "0"),
        ("CARGO_NET_OFFLINE", "true"),
        ("BIG_SCRATCH", scratch.to_str().unwrap()),
        ("E2E_LOGS_ROOT", logs.to_str().unwrap()),
        ("E2E_SCRATCH_ROOT", scratch.to_str().unwrap()),
        ("RCH_TARGET_BASE", target_shared.to_str().unwrap()),
        ("FROB_E2E_CARGO_TARGET_DIR", target_shared.to_str().unwrap()),
        ("FROB_E2E_TOOL", frob_e2e.to_str().unwrap()),
        ("FROB_DEFAULT_BIN", frob_default.to_str().unwrap()),
        ("FROB_REFEREE_BIN", frob_referee.to_str().unwrap()),
        ("E2E_DRY_RUN", "0"),
    ];
    for flags in [&[][..], &["--verify-plants"][..]] {
        let mut args = vec!["--script", "bridge_docs_sync"];
        args.extend_from_slice(flags);
        let run = run_script("scripts/e2e/run-all.sh", &args, &vars_docs)
            .expect("run bridge_docs_sync via run-all.sh");
        assert_eq!(
            run.status.code(),
            Some(0),
            "bridge_docs_sync {flags:?} failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr),
        );
    }

    // 3. Separate BD-024 + frob-g1-stack-replay rollout script with clean, dev, and default builds.
    let vars_referee = [
        ("E2E_LOGS_ROOT", logs.to_str().unwrap()),
        ("E2E_SCRATCH_ROOT", scratch.to_str().unwrap()),
        ("FROB_E2E_TOOL", frob_e2e.to_str().unwrap()),
        ("FROB_BIN", frob_referee.to_str().unwrap()),
        ("FROB_DEV_BIN", frob_referee_dev.to_str().unwrap()),
        ("FROB_DEFAULT_BIN", frob_default.to_str().unwrap()),
        ("E2E_DRY_RUN", "0"),
    ];
    let g1 = run_script(
        "scripts/e2e/run-all.sh",
        &["--script", "sim_run_referee_g1"],
        &vars_referee,
    )
    .expect("run sim_run_referee_g1 via run-all.sh");
    let g1_stdout = String::from_utf8_lossy(&g1.stdout);
    let g1_stderr = String::from_utf8_lossy(&g1.stderr);
    assert_eq!(
        g1.status.code(),
        Some(0),
        "sim_run_referee_g1 failed:\nstdout:\n{g1_stdout}\nstderr:\n{g1_stderr}"
    );
    assert_eq!(
        g1_stdout
            .lines()
            .filter(|line| line.starts_with("PASS  sim_run_referee_g1 "))
            .count(),
        1,
        "{g1_stdout}"
    );
}

fn build_bin(root: &Path, target: &Path, cargo_args: &[&str], bin_name: &str) -> PathBuf {
    build_bin_with_env(root, target, cargo_args, &[], bin_name)
}

fn build_bin_with_env(
    root: &Path,
    target: &Path,
    cargo_args: &[&str],
    extra_env: &[(&str, &str)],
    bin_name: &str,
) -> PathBuf {
    let mut cmd = Command::new("cargo");
    cmd.arg("build")
        .args(["--offline", "-j", "1"])
        .args(cargo_args)
        .arg("--manifest-path")
        .arg(root.join("Cargo.toml"))
        .current_dir(root)
        .env("CARGO_TARGET_DIR", target)
        .env("CARGO_BUILD_BUILD_DIR", target)
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_PROFILE_DEV_DEBUG", "0")
        .env("CARGO_NET_OFFLINE", "true");
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let status = cmd.status().expect("launch pinned cargo build");
    assert!(status.success(), "cargo build {cargo_args:?}: {status}");
    let bin = target.join("debug").join(bin_name);
    assert!(bin.is_file(), "built binary missing: {bin:?}");
    bin
}
