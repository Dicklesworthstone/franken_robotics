//! N38b-18 `scripts/e2e/gate_record_schema.sh` lanes for a commit-pinned RCH Cargo test.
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
fn gate_record_schema_plain() {
    run_lane("n38b-18-plain", &[], 1);
}

#[test]
#[ignore = "pinned e2e: the orchestrator runs it with --ignored"]
fn gate_record_schema_verify_plants() {
    run_lane("n38b-18-verify-plants", &["--verify-plants"], 2);
}

fn run_lane(tag: &str, flags: &[&str], expected_passes: usize) {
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

    let mut args = vec!["--script", "gate_record_schema"];
    args.extend_from_slice(flags);
    let run = run_script("scripts/e2e/run-all.sh", &args, &vars)
        .expect("launch gate_record_schema via run-all.sh");
    let stdout = String::from_utf8_lossy(&run.stdout);
    let stderr = String::from_utf8_lossy(&run.stderr);
    if run.status.code() != Some(0) {
        let mut lint_diag = String::new();
        if let Ok(entries) = fs::read_dir(logs.join("gate_record_schema")) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.extension().and_then(|e| e.to_str()) == Some("ndjson")
                    && let Ok(out) = Command::new(&tool).arg("lint").arg(&p).output()
                {
                    lint_diag.push_str(&format!(
                        "\n--- frob-e2e lint {} (exit {:?}) ---\n{}\n{}",
                        p.display(),
                        out.status.code(),
                        String::from_utf8_lossy(&out.stdout),
                        String::from_utf8_lossy(&out.stderr),
                    ));
                }
            }
        }
        panic!(
            "gate_record_schema {flags:?} failed (exit {:?}):\nstdout:\n{stdout}\nstderr:\n{stderr}{lint_diag}",
            run.status.code()
        );
    }

    let passed = stdout
        .lines()
        .filter(|line| line.starts_with("PASS  gate_record_schema "))
        .count();
    assert_eq!(passed, expected_passes, "{stdout}");

    let mut checked_logs = 0usize;
    for entry in
        fs::read_dir(logs.join("gate_record_schema")).expect("find gate_record_schema logs")
    {
        let path = entry.expect("read log entry").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("ndjson") {
            continue;
        }
        let mut saw_plants_metric = false;
        let log_text = fs::read_to_string(&path).expect("read gate_record_schema log");
        for line in log_text.lines() {
            let row = parse_strict(line).expect("parse gate_record_schema NDJSON row");
            if row.get("event").and_then(JsonValue::as_str) == Some("metric")
                && row.get("name").and_then(JsonValue::as_str) == Some("gates_plants_caught")
            {
                saw_plants_metric = true;
            }
        }
        assert!(
            saw_plants_metric,
            "missing gates_plants_caught metric in {path:?}"
        );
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
        .join(format!("n38b-18-frob-e2e-tool-{}", std::process::id()));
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
