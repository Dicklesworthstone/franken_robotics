//! N40-03 `scripts/e2e/kill_gate_records.sh` lanes for a commit-pinned RCH Cargo test.
#![deny(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use xtask::e2e_json::{JsonValue, parse_strict};
use xtask::e2e_runner::run_script;

static PINNED_TOOL: OnceLock<PathBuf> = OnceLock::new();
static SHARED_CARGO_TARGET: OnceLock<PathBuf> = OnceLock::new();

const SCRIPT: &str = "kill_gate_records";
const PASS_PREFIX: &str = "PASS  kill_gate_records ";

/// The plants the script header declares (`plants=` in its `# e2e:` line), in header order.
const EXPECTED_PLANTS: &[&str] = &[
    "amended-after-measurement",
    "changed-without-amendment",
    "fired-renamed",
    "self-certified",
    "decision-scope-invalid",
    "decision-entry-duplicate",
];

#[test]
#[ignore = "pinned e2e: the orchestrator runs it with --ignored"]
fn kill_gate_records_plain() {
    let (stdout, logs) = run_lane("n40-03-plain", &[]);

    let passed: Vec<&str> = stdout
        .lines()
        .filter(|line| line.starts_with(PASS_PREFIX))
        .collect();
    assert_eq!(passed.len(), 1, "{stdout}");
    assert!(passed[0].contains(" exit=0 lint=ok "), "{stdout}");

    assert_eq!(logs.len(), 1, "one log per invocation");
    let log = &logs[0];
    assert_eq!(log.plant, "", "plain lane ran with a plant: {:?}", log.path);
    assert!(
        log.passed_asserts > 0,
        "no passing assert in {:?}",
        log.path
    );
    assert!(
        log.failed_assert_names.is_empty(),
        "failed asserts {:?} in {:?}",
        log.failed_assert_names,
        log.path
    );
}

#[test]
#[ignore = "pinned e2e: the orchestrator runs it with --ignored"]
fn kill_gate_records_verify_plants() {
    let declared = header_plants(&workspace_root().join("scripts/e2e/kill_gate_records.sh"));
    assert_eq!(declared, EXPECTED_PLANTS, "script header plants changed");

    let (stdout, logs) = run_lane("n40-03-verify-plants", &["--verify-plants"]);

    let passed = stdout
        .lines()
        .filter(|line| line.starts_with(PASS_PREFIX))
        .count();
    assert_eq!(passed, declared.len(), "{stdout}");
    for plant in &declared {
        let caught = format!(" plant={plant} exit=1 (plant caught)");
        let lines = stdout
            .lines()
            .filter(|line| line.starts_with(PASS_PREFIX) && line.ends_with(&caught))
            .count();
        assert_eq!(lines, 1, "plant {plant} not caught:\n{stdout}");
    }

    assert_eq!(logs.len(), declared.len(), "one log per plant");
    let mut seen = BTreeSet::new();
    for log in &logs {
        assert!(
            !log.failed_assert_names.is_empty(),
            "plant {:?} failed no assert in {:?}",
            log.plant,
            log.path
        );
        for name in &log.failed_assert_names {
            assert!(
                name.contains(log.plant.as_str()),
                "failed assert {name:?} does not name plant {:?} in {:?}",
                log.plant,
                log.path
            );
        }
        assert!(
            seen.insert(log.plant.clone()),
            "two logs for plant {:?}",
            log.plant
        );
    }
    let expected: BTreeSet<String> = declared.into_iter().collect();
    assert_eq!(seen, expected);
}

/// What one NDJSON log of the script says about its run.
struct LogSummary {
    path: PathBuf,
    plant: String,
    passed_asserts: usize,
    failed_assert_names: Vec<String>,
}

fn run_lane(tag: &str, flags: &[&str]) -> (String, Vec<LogSummary>) {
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

    let mut args = vec!["--script", SCRIPT];
    args.extend_from_slice(flags);
    let run = run_script("scripts/e2e/run-all.sh", &args, &vars)
        .expect("launch kill_gate_records via run-all.sh");
    let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(
        run.status.code(),
        Some(0),
        "kill_gate_records {flags:?} failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );

    let mut summaries = Vec::new();
    for entry in fs::read_dir(logs.join(SCRIPT)).expect("find kill_gate_records logs") {
        let path = entry.expect("read log entry").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("ndjson") {
            continue;
        }
        summaries.push(summarize_log(path));
    }
    (stdout, summaries)
}

fn summarize_log(path: PathBuf) -> LogSummary {
    let text = fs::read_to_string(&path).expect("read kill_gate_records log");
    let mut plant = None;
    let mut passed_asserts = 0usize;
    let mut failed_assert_names = Vec::new();
    for line in text.lines() {
        let row = parse_strict(line).expect("parse kill_gate_records NDJSON row");
        match row.get("event").and_then(JsonValue::as_str) {
            // Only the script-level start (empty `step`) carries `plant`; step starts do not.
            Some("start") if row.get("step").and_then(JsonValue::as_str) == Some("") => {
                plant = Some(
                    row.get("plant")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("")
                        .to_owned(),
                );
            }
            Some("assert") => match row.get("status").and_then(JsonValue::as_str) {
                Some("pass") => passed_asserts += 1,
                Some("fail") => failed_assert_names.push(
                    row.get("name")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("")
                        .to_owned(),
                ),
                _ => {}
            },
            _ => {}
        }
    }
    let plant = plant.unwrap_or_else(|| panic!("no start event with a plant field in {path:?}"));
    LogSummary {
        path,
        plant,
        passed_asserts,
        failed_assert_names,
    }
}

fn header_plants(script: &Path) -> Vec<String> {
    let text = fs::read_to_string(script).expect("read kill_gate_records.sh");
    let header = text
        .lines()
        .find(|line| line.starts_with("# e2e:"))
        .expect("script has an `# e2e:` header");
    let plants = header
        .split_whitespace()
        .find_map(|token| token.strip_prefix("plants="))
        .expect("header declares plants=");
    plants.split(',').map(str::to_owned).collect()
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve pinned workspace")
}

fn prepare_lane(tag: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let root = workspace_root();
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
                .join(format!("n40-03-shared-target-{}", std::process::id()));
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
