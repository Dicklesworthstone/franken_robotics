//! Conformance test suite for generated status views (`N38b-20`, `GATE-GAUNT-10`, `INV-GAUNT-06`).
//!
//! All synthetic fixtures are explicitly marked `synthetic`. No test reads
//! `registries/rubric.toml` or modifies any file inside the repository checkout.
#![deny(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use frob_conformance::catalogue;
use frob_conformance::controls;
use frob_conformance::register::print::{
    CAPABILITIES_GATES_SCHEMA, GENERATED_VIEWS_PATH, REGISTER_PRINTOUT_PATH, RUBRIC_STATUS_PATH,
    capabilities_feed, capabilities_json, contains_forbidden_verified_word, first_differing_line,
    parse_gates_toml, parse_generated_registry, print_register_bytes, readme_table,
    readme_table_checked, rubric, verify_pass_bead_logs,
};
use frob_core::json::{Limits, admit};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/frob-conformance lives two levels below repo root")
        .to_path_buf()
}

fn fresh_scratch(tag: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("frob-n38b20-{tag}-{}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn extract_readme_status_block(readme: &str) -> (&str, usize) {
    let b_mark = "<!-- status:begin -->\n";
    let e_mark = "<!-- status:end -->";
    let b_pos = readme
        .find(b_mark)
        .expect("README.md must contain <!-- status:begin -->");
    let inner_start = b_pos + b_mark.len();
    let e_pos = readme[inner_start..]
        .find(e_mark)
        .expect("README.md must contain <!-- status:end -->")
        + inner_start;
    let first_line = readme[..inner_start]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
        + 1;
    (&readme[inner_start..e_pos], first_line)
}

/// Synthetic 7-gate fixture covering every one of the seven gate statuses.
const SEVEN_STATUS_FIXTURE: &str = r#"# synthetic fixture: seven gates, one per status (N38b-20)
schema = "frob.gates/1"

[[gate]]
id = "GATE-SYN-01-OPEN"
claim = "known-answer"
claim_id = "clm:syn-01"
section = "38.13"
threshold = "exact"
milestone = "M0"
tier = ["G0"]
controls = ["NC-0001"]

[[gate.part]]
milestone = "M0"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }

[[gate]]
id = "GATE-SYN-02-PASS"
claim = "known-answer"
claim_id = "clm:syn-02"
section = "38.13"
threshold = "561 cells"
milestone = "M1"
tier = ["G1:host"]
controls = ["NC-0001", "NC-0002"]

[[gate.part]]
milestone = "M1"
status = "pass"
measured = "561 of 561 cells"
evidence = ["seq:10"]
recorded = { date = "2027-01-15", session = "session:reviewer", implemented_by = "session:author" }

[[gate]]
id = "GATE-SYN-03-FAIL"
claim = "parity"
claim_id = "clm:syn-03"
section = "38.13"
threshold = "< 1e-6 rad"
milestone = "M2"
tier = ["G2:host"]
controls = ["NC-0003"]

[[gate.part]]
milestone = "M2"
status = "fail"
measured = "3.2e-4 rad"
evidence = ["seq:11"]
recorded = { date = "2027-02-01", session = "session:reviewer", implemented_by = "session:author" }

[[gate]]
id = "GATE-SYN-04-KILLED"
claim = "performance"
claim_id = "clm:syn-04"
section = "38.13"
threshold = ">= 1.0x incumbent"
milestone = "M2"
tier = ["G2:gpu-metal"]
controls = ["NC-0004"]

[[gate.part]]
milestone = "M2"
status = "killed"
measured = "0.22x incumbent"
evidence = ["seq:12"]
recorded = { date = "2027-02-10", session = "session:reviewer", implemented_by = "session:author" }
kill_gate = "KILL-METAL"
fallback = "CPU and CUDA rollout tiers only"

[[gate]]
id = "GATE-SYN-05-BLOCKED"
claim = "proof"
claim_id = "clm:syn-05"
section = "38.13"
threshold = "0 violations"
milestone = "M0"
tier = ["G0"]
controls = ["NC-0005"]

[[gate.part]]
milestone = "M0"
status = "blocked"
measured = ""
evidence = []
recorded = { date = "2027-01-10", session = "session:reviewer", implemented_by = "" }
detail = "OPEN-SPARK-1"

[[gate]]
id = "GATE-SYN-06-NOCLAIM"
claim = "reality"
claim_id = "clm:syn-06"
section = "38.13"
threshold = "bench residual < 5%"
milestone = "M5"
tier = ["G1:host"]
controls = []

[[gate.part]]
milestone = "M5"
status = "no-claim"
measured = ""
evidence = []
recorded = { date = "2027-05-01", session = "session:reviewer", implemented_by = "" }
detail = "no-dataset-admitted"

[[gate]]
id = "GATE-SYN-07-SUPERSEDED"
claim = "fidelity"
claim_id = "clm:syn-07"
section = "38.13"
threshold = "rho >= 0.8"
milestone = "M3"
tier = ["G1:host"]
controls = ["NC-0006"]

[[gate.part]]
milestone = "M3"
status = "superseded"
measured = ""
evidence = []
recorded = { date = "2027-03-10", session = "session:reviewer", implemented_by = "" }
detail = "GATE-SYN-08-NEW"
"#;

const SEVEN_STATUS_GOLDEN: &str = concat!(
    "| Gate                   | Claim             | Milestone | Status                                                     | Measured         | Controls            | Recorded                      |\n",
    "| ---------------------- | ----------------- | --------- | ---------------------------------------------------------- | ---------------- | ------------------- | ----------------------------- |\n",
    "| GATE-SYN-01-OPEN       | known-answer      | M0        | open                                                       |                  | 0 of 1 caught       | —                             |\n",
    "| GATE-SYN-02-PASS       | known-answer      | M1        | pass                                                       | 561 of 561 cells | 2 of 2 caught       | 2027-01-15 (session:reviewer) |\n",
    "| GATE-SYN-03-FAIL       | parity            | M2        | FAIL                                                       | 3.2e-4 rad       | 0 of 1 caught       | 2027-02-01 (session:reviewer) |\n",
    "| GATE-SYN-04-KILLED     | performance       | M2        | killed: fallback adopted (CPU and CUDA rollout tiers only) | 0.22x incumbent  | 0 of 1 caught       | 2027-02-10 (session:reviewer) |\n",
    "| GATE-SYN-05-BLOCKED    | proof             | M0        | blocked: OPEN-SPARK-1                                      |                  | 0 of 1 caught       | 2027-01-10 (session:reviewer) |\n",
    "| GATE-SYN-06-NOCLAIM    | reality           | M5        | no-claim                                                   |                  | **none registered** | 2027-05-01 (session:reviewer) |\n",
    "| GATE-SYN-07-SUPERSEDED | fidelity          | M3        | superseded by GATE-SYN-08-NEW                              |                  | 0 of 1 caught       | 2027-03-10 (session:reviewer) |\n",
    "\n",
    "Summary: 7 gates (open: 1, pass: 1, fail: 1, killed: 1, blocked: 1, no-claim: 1, superseded: 1; no registered control: 1)\n",
);

#[test]
fn readme_table_golden() {
    let rendered = readme_table(SEVEN_STATUS_FIXTURE.as_bytes()).expect("render 7-status fixture");
    assert_eq!(
        rendered,
        SEVEN_STATUS_GOLDEN,
        "7-status golden mismatch: {:?}",
        first_differing_line(SEVEN_STATUS_GOLDEN, &rendered)
    );
}

#[test]
fn fail_is_printed_as_fail() {
    let rendered = readme_table(SEVEN_STATUS_FIXTURE.as_bytes()).expect("render");
    let fail_line = rendered
        .lines()
        .find(|l| l.starts_with("| GATE-SYN-03-FAIL "))
        .expect("fail row present");
    let cells: Vec<&str> = fail_line
        .split('|')
        .skip(1)
        .take(7)
        .map(str::trim)
        .collect();
    assert_eq!(cells[3], "FAIL");
    assert_eq!(cells[4], "3.2e-4 rad");

    // A fail row with empty measured prints as open (no measured value rule).
    let unmeasured_fail = r#"# synthetic fixture
schema = "frob.gates/1"
[[gate]]
id = "GATE-SYN-EMPTY-FAIL"
claim = "parity"
claim_id = "clm:syn-ef"
section = "38.13"
threshold = "0"
milestone = "M1"
tier = ["G1:host"]
controls = ["NC-0001"]
[[gate.part]]
milestone = "M1"
status = "fail"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
"#;
    let out = readme_table(unmeasured_fail.as_bytes()).expect("render empty fail");
    let row = out.lines().nth(2).expect("row");
    let c: Vec<&str> = row.split('|').skip(1).take(7).map(str::trim).collect();
    assert_eq!(c[3], "open");
    assert_eq!(c[4], "");
}

#[test]
fn fallback_named() {
    let rendered = readme_table(SEVEN_STATUS_FIXTURE.as_bytes()).expect("render");
    let killed_line = rendered
        .lines()
        .find(|l| l.starts_with("| GATE-SYN-04-KILLED "))
        .expect("killed row");
    let cells: Vec<&str> = killed_line
        .split('|')
        .skip(1)
        .take(7)
        .map(str::trim)
        .collect();
    assert_eq!(
        cells[3],
        "killed: fallback adopted (CPU and CUDA rollout tiers only)"
    );
    assert!(!cells[3].contains("pass"));
    assert!(!cells[3].contains("FAIL"));
}

#[test]
fn not_run_never_marked_passed() {
    let rendered = readme_table(SEVEN_STATUS_FIXTURE.as_bytes()).expect("render");
    let open_line = rendered
        .lines()
        .find(|l| l.starts_with("| GATE-SYN-01-OPEN "))
        .expect("open row");
    let cells: Vec<&str> = open_line
        .split('|')
        .skip(1)
        .take(7)
        .map(str::trim)
        .collect();
    assert_eq!(cells[3], "open");
    assert_eq!(cells[4], "");
    assert!(!open_line.contains("pass"));
    assert!(!open_line.contains('✓'));
}

#[test]
fn no_claim_is_not_pass() {
    let rendered = readme_table(SEVEN_STATUS_FIXTURE.as_bytes()).expect("render");
    let nc_line = rendered
        .lines()
        .find(|l| l.starts_with("| GATE-SYN-06-NOCLAIM "))
        .expect("no-claim row");
    let cells: Vec<&str> = nc_line.split('|').skip(1).take(7).map(str::trim).collect();
    assert_eq!(cells[3], "no-claim");
    assert!(!nc_line.contains("| pass"));

    let invalid = SEVEN_STATUS_FIXTURE.replace(
        "id = \"GATE-SYN-06-NOCLAIM\"\nclaim = \"reality\"",
        "id = \"GATE-SYN-06-NOCLAIM\"\nclaim = \"parity\"",
    );
    let err = readme_table(invalid.as_bytes()).expect_err("no-claim on non-reality gate must fail");
    assert!(err.to_string().contains("GATE-SYN-06-NOCLAIM"), "{err}");
}

#[test]
fn controls_cell_counts() {
    let rendered = readme_table(SEVEN_STATUS_FIXTURE.as_bytes()).expect("render");
    let pass_line = rendered
        .lines()
        .find(|l| l.starts_with("| GATE-SYN-02-PASS "))
        .expect("pass row");
    let pass_cells: Vec<&str> = pass_line
        .split('|')
        .skip(1)
        .take(7)
        .map(str::trim)
        .collect();
    assert_eq!(pass_cells[5], "2 of 2 caught");

    let empty_ctrl_line = rendered
        .lines()
        .find(|l| l.starts_with("| GATE-SYN-06-NOCLAIM "))
        .expect("empty controls row");
    let empty_cells: Vec<&str> = empty_ctrl_line
        .split('|')
        .skip(1)
        .take(7)
        .map(str::trim)
        .collect();
    assert_eq!(empty_cells[5], "**none registered**");

    // Explicit controls_caught overrides default count on a fail row.
    let partial = r#"# synthetic fixture
schema = "frob.gates/1"
[[gate]]
id = "GATE-SYN-PARTIAL"
claim = "known-answer"
claim_id = "clm:syn-partial"
section = "38.13"
threshold = "0"
milestone = "M1"
tier = ["G1:host"]
controls = ["NC-0001", "NC-0002", "NC-0003"]
[[gate.part]]
milestone = "M1"
status = "fail"
measured = "1.2e-3"
controls_caught = 2
evidence = ["seq:1"]
recorded = { date = "2027-01-15", session = "session:r", implemented_by = "session:a" }
"#;
    let out = readme_table(partial.as_bytes()).expect("render partial controls");
    assert!(out.contains("2 of 3 caught"), "{out}");
}

#[test]
fn footer_totals() {
    let rendered = readme_table(SEVEN_STATUS_FIXTURE.as_bytes()).expect("render");
    let footer = rendered.lines().last().expect("footer line");
    assert_eq!(
        footer,
        "Summary: 7 gates (open: 1, pass: 1, fail: 1, killed: 1, blocked: 1, no-claim: 1, superseded: 1; no registered control: 1)"
    );
}

#[test]
fn hand_edit_detected() {
    let good = readme_table(SEVEN_STATUS_FIXTURE.as_bytes()).expect("render good");
    let tampered = good.replacen("| open ", "| pass ", 1);
    let diff = first_differing_line(&good, &tampered)
        .expect("hand edit changing open to pass must be detected");
    // Line 1: header, line 2: separator, line 3: GATE-SYN-01-OPEN
    assert_eq!(diff.0, 3, "expected mismatch on line 3, got: {diff:?}");
    assert!(
        diff.1.as_deref().unwrap_or("").contains("open")
            && diff.2.as_deref().unwrap_or("").contains("pass"),
        "diff must show expected vs observed lines: {diff:?}"
    );
}

#[test]
fn pass_without_log_line_fails_generation() {
    let scratch = fresh_scratch("beadlog");
    let logs_dir = scratch.join("docs/delivery/logs");

    // 1. Missing logs directory fails generation naming GATE-SYN-02-PASS.
    let err = readme_table_checked(SEVEN_STATUS_FIXTURE.as_bytes(), &logs_dir)
        .expect_err("pass row without logs dir must fail generation");
    assert!(
        err.to_string().contains("GATE-SYN-02-PASS"),
        "error must name missing-log gate: {err}"
    );

    // 2. Self-recorded log line (recorded_by == implementer session:author) still fails.
    fs::create_dir_all(&logs_dir).expect("mkdir logs");
    let log_file = logs_dir.join("BD-SYN-02.ndjson");
    let self_line = r#"{"claim_ids":["clm:syn-02"],"date":"2027-01-15","evidence":["seq:10"],"gate":"GATE-SYN-02-PASS","kind":"gate-record","part":"M1","receipt":"b3:0000000000000000000000000000000000000000000000000000000000000000","recorded_by":"session:author","schema":"frob.beadlog/1","verdict":"pass"}"#;
    fs::write(&log_file, format!("{self_line}\n")).expect("write self log");
    let err2 = readme_table_checked(SEVEN_STATUS_FIXTURE.as_bytes(), &logs_dir)
        .expect_err("self-recorded pass log line must fail");
    assert!(err2.to_string().contains("GATE-SYN-02-PASS"), "{err2}");

    // 3. Non-pass verdict line still fails.
    let fail_line = self_line
        .replace("session:author", "session:reviewer")
        .replace(r#""verdict":"pass""#, r#""verdict":"fail""#);
    fs::write(&log_file, format!("{fail_line}\n")).expect("write fail log");
    let err3 = readme_table_checked(SEVEN_STATUS_FIXTURE.as_bytes(), &logs_dir)
        .expect_err("non-pass verdict line must fail");
    assert!(err3.to_string().contains("GATE-SYN-02-PASS"), "{err3}");

    // 4. Independent resolving pass line succeeds and contributes ZERO cells to the output.
    let good_line = self_line.replace("session:author", "session:reviewer");
    fs::write(&log_file, format!("{good_line}\n")).expect("write good log");
    let checked = readme_table_checked(SEVEN_STATUS_FIXTURE.as_bytes(), &logs_dir)
        .expect("resolving pass bead-log line must allow generation");
    let pure = readme_table(SEVEN_STATUS_FIXTURE.as_bytes()).expect("pure generation");
    assert_eq!(
        checked, pure,
        "bead log is a cross-check only and must contribute no cell"
    );

    let reg = parse_gates_toml(SEVEN_STATUS_FIXTURE.as_bytes()).expect("parse");
    verify_pass_bead_logs(&reg, &logs_dir).expect("direct verify_pass_bead_logs must pass");
}

#[test]
fn demoted_part_printed() {
    let fixture = r#"# synthetic fixture: N29bp1-01 demoted part
schema = "frob.gates/1"

[[gate]]
id = "GATE-SYN-DEMOTED"
claim = "known-answer"
claim_id = "clm:syn-demoted"
section = "38.13"
threshold = "0.0"
milestone = "M1"
tier = ["G1:host"]
controls = ["NC-0001"]

[[gate.part]]
milestone = "M1"
status = "not-run"
measured = "STALE_FORMER_VALUE_99.9"
evidence = []
recorded = { date = "2027-01-15", session = "session:s2", implemented_by = "session:s1" }
detail = { cause = "evidence-unavailable", demoted = { date = "2027-03-02", session = "session:s4" } }
"#;
    let out = readme_table(fixture.as_bytes()).expect("render demoted part");
    let row = out.lines().nth(2).expect("data row");
    let cells: Vec<&str> = row.split('|').skip(1).take(7).map(str::trim).collect();
    assert_eq!(cells[0], "GATE-SYN-DEMOTED");
    assert_eq!(cells[3], "not run (evidence unavailable since 2027-03-02)");
    assert_eq!(
        cells[4], "",
        "former measured value must NEVER be printed on a demoted part"
    );
    assert!(
        !out.contains("STALE_FORMER_VALUE_99.9"),
        "stale measured value leaked into output: {out}"
    );
    assert!(
        !row.contains("| open |") && !row.contains("| pass |"),
        "demoted part must print neither plain open nor pass: {row}"
    );
    assert!(
        out.contains("Summary: 1 gates (open: 1, pass: 0,"),
        "footer must count demoted part under open (not run): {out}"
    );

    // Printed gate register also prints the demoted label.
    let reg_md = print_register_bytes(fixture.as_bytes()).expect("print register demoted");
    assert!(
        reg_md.contains("not run (evidence unavailable since 2027-03-02)"),
        "{reg_md}"
    );
}

#[test]
fn capabilities_feed_equals_file() {
    let entries = capabilities_feed(SEVEN_STATUS_FIXTURE.as_bytes()).expect("feed");
    assert_eq!(entries.len(), 7);

    let json_text = capabilities_json(SEVEN_STATUS_FIXTURE.as_bytes()).expect("json");
    let doc = admit(json_text.as_bytes(), &Limits::default()).expect("valid canonical JSON");
    let root = doc.value();
    assert_eq!(
        root.get("schema").and_then(|v| v.as_str()),
        Some(CAPABILITIES_GATES_SCHEMA)
    );
    let arr = root
        .get("gates")
        .and_then(|v| v.as_array())
        .expect("gates array");
    assert_eq!(arr.len(), 7);

    for (entry, jv) in entries.iter().zip(arr.iter()) {
        let obj = jv.as_object().expect("entry object");
        assert_eq!(
            obj.len(),
            8,
            "each entry must carry exactly the 8 feed fields"
        );
        assert_eq!(
            jv.get("id").and_then(|v| v.as_str()),
            Some(entry.id.as_str())
        );
        assert_eq!(
            jv.get("claim").and_then(|v| v.as_str()),
            Some(entry.claim.as_str())
        );
        assert_eq!(
            jv.get("milestone").and_then(|v| v.as_str()),
            Some(entry.milestone.as_str())
        );
        assert_eq!(
            jv.get("status").and_then(|v| v.as_str()),
            Some(entry.status.as_str())
        );
        assert_eq!(
            jv.get("measured").and_then(|v| v.as_str()),
            Some(entry.measured.as_str())
        );
        assert_eq!(
            jv.get("controls_caught").and_then(|v| v.as_int53().ok()),
            Some(entry.controls_caught as i64)
        );
        assert_eq!(
            jv.get("controls_total").and_then(|v| v.as_int53().ok()),
            Some(entry.controls_total as i64)
        );
        match &entry.fallback {
            Some(fb) => assert_eq!(
                jv.get("fallback").and_then(|v| v.as_str()),
                Some(fb.as_str())
            ),
            None => assert!(jv.get("fallback").is_some_and(|v| v.is_null())),
        }
    }

    let killed = entries
        .iter()
        .find(|e| e.id == "GATE-SYN-04-KILLED")
        .expect("killed entry");
    assert_eq!(
        killed.fallback.as_deref(),
        Some("CPU and CUDA rollout tiers only")
    );
    assert_eq!(
        killed.status,
        "killed: fallback adopted (CPU and CUDA rollout tiers only)"
    );

    let pass_entry = entries
        .iter()
        .find(|e| e.id == "GATE-SYN-02-PASS")
        .expect("pass entry");
    assert_eq!(pass_entry.controls_caught, 2);
    assert_eq!(pass_entry.controls_total, 2);
    assert_eq!(pass_entry.fallback, None);
}

#[test]
fn killed_is_derived() {
    let base_fixture = |outcome: &str| {
        format!(
            r#"# synthetic fixture: derived killed via apply_decisions
schema = "frob.gates/1"

[[gate]]
id = "GATE-SPARK-04"
kind = "convergence"
claim = "performance"
claim_id = "clm:spark-04"
section = "21.14"
threshold = ">= 0.5x incumbent"
milestone = "M2"
tier = ["G2:gpu-metal"]
controls = ["NC-0419"]

[[gate.part]]
milestone = "M2"
status = "fail"
measured = "0.18x incumbent"
evidence = ["seq:44"]
recorded = {{ date = "2027-02-20", session = "session:s2", implemented_by = "session:s1" }}

[[gate]]
id = "KILL-METAL"
kind = "kill"
section = "21.14"
trigger = "Metal throughput < 0.33x incumbent"
fallback = "Metal stays a development and replay tier"
decided = "M2"
mode = "exit"
reads = ["GATE-SPARK-04"]
decision = {{ outcome = "{outcome}", adr = "docs/adr/ADR-KILL-METAL-M2.md", date = "2027-02-21", session = "session:s3", receipts = [] }}
"#
        )
    };

    // 1. Decision `fired`: stored `fail` prints as `killed: fallback adopted (...)` in BOTH README & REGISTER.md & feed.
    let fired_toml = base_fixture("fired");
    let readme_fired = readme_table(fired_toml.as_bytes()).expect("render fired README");
    let gate_row = readme_fired
        .lines()
        .find(|l| l.starts_with("| GATE-SPARK-04 "))
        .expect("GATE-SPARK-04 row");
    assert!(
        gate_row.contains("killed: fallback adopted (Metal stays a development and replay tier)"),
        "fired decision must derive killed status: {gate_row}"
    );
    assert!(
        !gate_row.contains("| FAIL "),
        "must not print plain FAIL: {gate_row}"
    );
    assert!(
        !gate_row.contains("| pass "),
        "must not print pass: {gate_row}"
    );

    let reg_fired = print_register_bytes(fired_toml.as_bytes()).expect("render fired REGISTER");
    let reg_row = reg_fired
        .lines()
        .find(|l| l.starts_with("| GATE-SPARK-04 "))
        .expect("REGISTER GATE-SPARK-04 row");
    assert!(
        reg_row.contains("killed: fallback adopted (Metal stays a development and replay tier)"),
        "REGISTER.md must print killed under fallback name: {reg_row}"
    );
    assert!(
        !reg_row.contains("| FAIL |"),
        "REGISTER must not print plain FAIL: {reg_row}"
    );

    let feed_fired = capabilities_feed(fired_toml.as_bytes()).expect("feed fired");
    let feed_row = feed_fired
        .iter()
        .find(|e| e.id == "GATE-SPARK-04")
        .expect("feed row");
    assert_eq!(
        feed_row.fallback.as_deref(),
        Some("Metal stays a development and replay tier")
    );
    assert_eq!(
        feed_row.status,
        "killed: fallback adopted (Metal stays a development and replay tier)"
    );

    // 2. Decision `not-fired`: stored `fail` remains `FAIL`!
    let not_fired_toml = base_fixture("not-fired");
    let readme_nf = readme_table(not_fired_toml.as_bytes()).expect("render not-fired README");
    let nf_row = readme_nf
        .lines()
        .find(|l| l.starts_with("| GATE-SPARK-04 "))
        .expect("not-fired row");
    assert!(
        nf_row.contains("| FAIL "),
        "not-fired must stay FAIL: {nf_row}"
    );
    assert!(
        !nf_row.contains("killed:"),
        "not-fired must not print killed: {nf_row}"
    );

    let reg_nf =
        print_register_bytes(not_fired_toml.as_bytes()).expect("render not-fired REGISTER");
    let reg_nf_row = reg_nf
        .lines()
        .find(|l| l.starts_with("| GATE-SPARK-04 "))
        .expect("REGISTER not-fired row");
    assert!(
        reg_nf_row.contains("| FAIL |"),
        "REGISTER not-fired must stay FAIL: {reg_nf_row}"
    );
}

#[test]
fn kill_row_cells() {
    let fixture = r#"# synthetic fixture: 2 gates with controls, 1 gate without, 3 kill rows
schema = "frob.gates/1"

[[gate]]
id = "GATE-A-01"
claim = "known-answer"
claim_id = "clm:a01"
section = "38.13"
threshold = "exact"
milestone = "M0"
tier = ["G0"]
controls = ["NC-0001"]

[[gate]]
id = "GATE-A-02"
claim = "parity"
claim_id = "clm:a02"
section = "38.13"
threshold = "exact"
milestone = "M1"
tier = ["G2:host"]
controls = ["NC-0002"]

[[gate]]
id = "GATE-A-03"
claim = "reality"
claim_id = "clm:a03"
section = "38.13"
threshold = "bench"
milestone = "M5"
tier = ["G1:host"]
controls = []

[[gate]]
id = "KILL-ONE"
kind = "kill"
section = "21.14"
trigger = "t1"
fallback = "fb1"
decided = "M2"
reads = ["GATE-A-01"]

[[gate]]
id = "KILL-TWO"
kind = "kill"
section = "21.14"
trigger = "t2"
fallback = "fb2"
decided = "M2"
reads = ["GATE-A-02"]
decision = { outcome = "not-fired", adr = "docs/adr/ADR-KILL-TWO-M2.md", date = "2027-02-22", session = "session:s3", receipts = [] }

[[gate]]
id = "KILL-THREE"
kind = "kill"
section = "39.18"
trigger = "t3"
fallback = "fb3"
decided = "M3"
scope_kind = "stratum"
reads = []
decision = [
  { scope = "quadruped", outcome = "fired", adr = "docs/adr/ADR-KILL-THREE-M3.md", date = "2027-03-01", session = "session:s4", receipts = [] },
  { scope = "wheeled", outcome = "not-fired", adr = "docs/adr/ADR-KILL-THREE-M3.md", date = "2027-03-01", session = "session:s4", receipts = [] }
]
"#;
    let out = readme_table(fixture.as_bytes()).expect("render kill rows");

    let k1 = out
        .lines()
        .find(|l| l.starts_with("| KILL-ONE ✖"))
        .expect("KILL-ONE");
    let k1_cells: Vec<&str> = k1.split('|').skip(1).take(7).map(str::trim).collect();
    assert_eq!(k1_cells[0], "KILL-ONE ✖");
    assert_eq!(k1_cells[1], "—");
    assert_eq!(k1_cells[2], "M2");
    assert_eq!(k1_cells[3], "open");
    assert_eq!(k1_cells[4], "—");
    assert_eq!(k1_cells[5], "—");

    let k2 = out
        .lines()
        .find(|l| l.starts_with("| KILL-TWO ✖"))
        .expect("KILL-TWO");
    let k2_cells: Vec<&str> = k2.split('|').skip(1).take(7).map(str::trim).collect();
    assert_eq!(k2_cells[1], "—");
    assert_eq!(k2_cells[3], "not-fired");
    assert_eq!(k2_cells[4], "—");
    assert_eq!(k2_cells[5], "—");

    let k3 = out
        .lines()
        .find(|l| l.starts_with("| KILL-THREE ✖"))
        .expect("KILL-THREE");
    let k3_cells: Vec<&str> = k3.split('|').skip(1).take(7).map(str::trim).collect();
    assert_eq!(k3_cells[3], "quadruped: fired; wheeled: not-fired");
    assert_eq!(k3_cells[4], "—");
    assert_eq!(k3_cells[5], "—");

    // 2 gates with controls + 1 without + 3 kill rows -> no registered control count MUST be 1.
    let footer = out.lines().last().expect("footer");
    assert!(
        footer.ends_with("no registered control: 1)"),
        "kill rows must be excluded from no-control count (expected 1): {footer}"
    );
}

#[test]
fn blocked_causes() {
    let fixture = r#"# synthetic fixture: both N40-01 blocked causes
schema = "frob.gates/1"

[[gate]]
id = "GATE-BLK-OPEN"
claim = "proof"
claim_id = "clm:blk-open"
section = "21.1"
threshold = "0"
milestone = "M0"
tier = ["G0"]
controls = ["NC-0001"]
[[gate.part]]
milestone = "M0"
status = "blocked"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
detail = "OPEN-SPARK-1"

[[gate]]
id = "GATE-BLK-READING"
claim = "parity"
claim_id = "clm:blk-reading"
section = "16.21"
threshold = "0"
milestone = "M2"
tier = ["G2:host"]
controls = ["NC-0002"]
[[gate.part]]
milestone = "M2"
status = "blocked"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
detail = "claim-reading: N16c-05"
"#;
    let out = readme_table(fixture.as_bytes()).expect("render blocked causes");
    let open_row = out
        .lines()
        .find(|l| l.starts_with("| GATE-BLK-OPEN "))
        .expect("OPEN row");
    assert!(open_row.contains("| blocked: OPEN-SPARK-1 "), "{open_row}");

    let reading_row = out
        .lines()
        .find(|l| l.starts_with("| GATE-BLK-READING "))
        .expect("claim-reading row");
    assert!(
        reading_row.contains("| blocked: claim reading "),
        "{reading_row}"
    );
}

#[test]
fn register_printout_is_a_view() {
    let root = repo_root();
    let gen_bytes =
        fs::read(root.join(GENERATED_VIEWS_PATH)).expect("read registry/generated.toml");
    let reg = parse_generated_registry(&gen_bytes).expect("parse generated.toml");
    assert_eq!(
        reg.views.len(),
        6,
        "generated.toml must register all 6 views"
    );

    let reg_view = reg
        .views
        .iter()
        .find(|v| v.id == "printed-gate-register")
        .expect("printed-gate-register row in generated.toml");
    assert_eq!(reg_view.output, REGISTER_PRINTOUT_PATH);
    assert_eq!(reg_view.generator, "register::print::print_register");
    assert_eq!(reg_view.inputs, vec!["registries/gates.toml"]);
    assert!(reg_view.committed);

    // Committed REGISTER.md must match fresh generation byte-for-byte.
    let gates_bytes = fs::read(root.join("registries/gates.toml")).expect("read gates.toml");
    let committed =
        fs::read_to_string(root.join(REGISTER_PRINTOUT_PATH)).expect("read committed REGISTER.md");
    let fresh = print_register_bytes(&gates_bytes).expect("regenerate REGISTER.md");
    assert_eq!(
        committed,
        fresh,
        "views-differ: committed REGISTER.md differs at {:?}",
        first_differing_line(&fresh, &committed)
    );
}

#[test]
fn rubric_prints_registry_milestones() {
    let root = repo_root();
    let gates_bytes = fs::read(root.join("registries/gates.toml")).expect("read gates.toml");
    let milestones_bytes =
        fs::read(root.join("registries/milestones.toml")).expect("read milestones.toml");
    let rendered = rubric(&gates_bytes, &milestones_bytes).expect("render rubric STATUS.md");

    let headings: Vec<&str> = rendered.lines().filter(|l| l.starts_with("## M")).collect();
    assert_eq!(
        headings,
        vec![
            "## M0: Spine and airlock",
            "## M1: Referee studio and first mission slice, CPU only",
            "## M2: Batch, backends, families",
            "## M3: Places, tasks, adversaries, qualification",
            "## M4: Amortized control, co-design, mission queries at scale",
            "## M5: Proofs, reality, manufacture",
            "## M6: Frontier physics",
            "## M7: The ten-fold tournament",
            "## M8: Frontier delivery",
        ]
    );

    // Perturbing one milestone name changes ONLY that heading line.
    let mutated_ms = String::from_utf8(milestones_bytes).expect("utf8").replacen(
        "name = \"Frontier physics\"",
        "name = \"Frontier physics (synthetic rename)\"",
        1,
    );
    let rendered2 = rubric(&gates_bytes, mutated_ms.as_bytes()).expect("render mutated rubric");
    let changed_lines: Vec<(&str, &str)> = rendered
        .lines()
        .zip(rendered2.lines())
        .filter(|(a, b)| a != b)
        .collect();
    assert_eq!(changed_lines.len(), 1, "exactly one heading must change");
    assert_eq!(
        changed_lines[0],
        (
            "## M6: Frontier physics",
            "## M6: Frontier physics (synthetic rename)"
        )
    );

    // Must not print any of the three rubric prose sentences.
    let lower = rendered.to_ascii_lowercase();
    assert!(!lower.contains("what a user can do"));
    assert!(!lower.contains("what must be true"));
    assert!(!lower.contains("what must not be said"));
    assert!(!rendered.contains("registries/rubric.toml"));
}

#[test]
fn generation_is_pure() {
    let root = repo_root();
    let gates_bytes = fs::read(root.join("registries/gates.toml")).expect("read gates.toml");
    let ms_bytes = fs::read(root.join("registries/milestones.toml")).expect("read milestones.toml");
    let cx_bytes = fs::read(root.join(catalogue::COUNTEREXAMPLES_TOML_PATH))
        .expect("read counterexamples.toml");
    let ctrl_bytes = fs::read(root.join("crates/frob-conformance/registry/controls.toml"))
        .expect("read controls.toml");
    let hist_bytes = fs::read(root.join("crates/frob-conformance/registry/control_history.ndjson"))
        .expect("read control_history.ndjson");

    // Repeated generations produce byte-identical output.
    assert_eq!(
        readme_table(&gates_bytes).unwrap().as_bytes(),
        readme_table(&gates_bytes).unwrap().as_bytes()
    );
    assert_eq!(
        rubric(&gates_bytes, &ms_bytes).unwrap().as_bytes(),
        rubric(&gates_bytes, &ms_bytes).unwrap().as_bytes()
    );
    assert_eq!(
        capabilities_json(&gates_bytes).unwrap().as_bytes(),
        capabilities_json(&gates_bytes).unwrap().as_bytes()
    );
    assert_eq!(
        print_register_bytes(&gates_bytes).unwrap().as_bytes(),
        print_register_bytes(&gates_bytes).unwrap().as_bytes()
    );
    assert_eq!(
        catalogue::print(&cx_bytes).unwrap().as_bytes(),
        catalogue::print(&cx_bytes).unwrap().as_bytes()
    );
    assert_eq!(
        controls::print(&ctrl_bytes, &hist_bytes)
            .unwrap()
            .as_bytes(),
        controls::print(&ctrl_bytes, &hist_bytes)
            .unwrap()
            .as_bytes()
    );

    // Reordering [[gate]] records changes zero bytes in README table, rubric, capabilities feed, and REGISTER.md.
    let reordered = reorder_toml_gate_blocks(SEVEN_STATUS_FIXTURE);
    assert_ne!(
        SEVEN_STATUS_FIXTURE, reordered,
        "reordered fixture must differ in input order"
    );
    assert_eq!(
        readme_table(SEVEN_STATUS_FIXTURE.as_bytes()).unwrap(),
        readme_table(reordered.as_bytes()).unwrap()
    );
    assert_eq!(
        rubric(SEVEN_STATUS_FIXTURE.as_bytes(), &ms_bytes).unwrap(),
        rubric(reordered.as_bytes(), &ms_bytes).unwrap()
    );
    assert_eq!(
        capabilities_json(SEVEN_STATUS_FIXTURE.as_bytes()).unwrap(),
        capabilities_json(reordered.as_bytes()).unwrap()
    );
    assert_eq!(
        print_register_bytes(SEVEN_STATUS_FIXTURE.as_bytes()).unwrap(),
        print_register_bytes(reordered.as_bytes()).unwrap()
    );
}

fn reorder_toml_gate_blocks(src: &str) -> String {
    let mut parts: Vec<&str> = src.split("\n[[gate]]\n").collect();
    let header = parts.remove(0);
    parts.reverse();
    let mut out = String::from(header);
    for blk in parts {
        out.push_str("\n[[gate]]\n");
        out.push_str(blk);
    }
    out
}

#[test]
fn no_forbidden_words() {
    // Positive + negative unit check on the whole-word detector itself.
    assert!(contains_forbidden_verified_word("status: verified"));
    assert!(contains_forbidden_verified_word("Verified by CI"));
    assert!(!contains_forbidden_verified_word("two unverified claims"));

    let root = repo_root();
    let gates_bytes = fs::read(root.join("registries/gates.toml")).expect("read gates");
    let ms_bytes = fs::read(root.join("registries/milestones.toml")).expect("read milestones");
    let cx_bytes = fs::read(root.join(catalogue::COUNTEREXAMPLES_TOML_PATH)).expect("read cx");
    let ctrl_bytes = fs::read(root.join("crates/frob-conformance/registry/controls.toml"))
        .expect("read controls");
    let hist_bytes = fs::read(root.join("crates/frob-conformance/registry/control_history.ndjson"))
        .expect("read history");

    let views: Vec<(&str, String)> = vec![
        ("README status block", readme_table(&gates_bytes).unwrap()),
        (
            "docs/release/STATUS.md",
            rubric(&gates_bytes, &ms_bytes).unwrap(),
        ),
        (
            "capabilities_json",
            capabilities_json(&gates_bytes).unwrap(),
        ),
        ("REGISTER.md", print_register_bytes(&gates_bytes).unwrap()),
        ("COUNTEREXAMPLES.md", catalogue::print(&cx_bytes).unwrap()),
        (
            "CONTROLS.md",
            controls::print(&ctrl_bytes, &hist_bytes).unwrap(),
        ),
        (
            "7-status golden",
            readme_table(SEVEN_STATUS_FIXTURE.as_bytes()).unwrap(),
        ),
    ];
    for (name, text) in views {
        assert!(
            !contains_forbidden_verified_word(&text),
            "forbidden word `verified` appeared in generated view `{name}`"
        );
    }
}

#[test]
fn metamorphic_recording_one_gate_changes_one_row_and_footer() {
    let before = readme_table(SEVEN_STATUS_FIXTURE.as_bytes()).expect("render before");
    let updated_toml = SEVEN_STATUS_FIXTURE.replacen(
        "[[gate.part]]\nmilestone = \"M0\"\nstatus = \"not-run\"\nmeasured = \"\"\nevidence = []\nrecorded = { date = \"\", session = \"\", implemented_by = \"\" }",
        "[[gate.part]]\nmilestone = \"M0\"\nstatus = \"pass\"\nmeasured = \"1.000\"\nevidence = [\"seq:99\"]\nrecorded = { date = \"2027-01-20\", session = \"session:reviewer\", implemented_by = \"session:author\" }",
        1,
    );
    let after = readme_table(updated_toml.as_bytes()).expect("render after");

    let before_lines: Vec<&str> = before.lines().collect();
    let after_lines: Vec<&str> = after.lines().collect();
    assert_eq!(before_lines.len(), after_lines.len());

    let mut changed_indices = Vec::new();
    for (idx, (b, a)) in before_lines.iter().zip(after_lines.iter()).enumerate() {
        if b != a {
            changed_indices.push(idx);
        }
    }
    // Only row index 2 (GATE-SYN-01-OPEN) and the footer line (last line) may change.
    assert_eq!(
        changed_indices,
        vec![2, before_lines.len() - 1],
        "recording one gate must change only its row and the footer: changed={changed_indices:?}"
    );
}

#[test]
fn generator_modules_depend_only_on_frob_core() {
    let root = repo_root();
    let modules = [
        "crates/frob-conformance/src/register/print.rs",
        "crates/frob-conformance/src/catalogue.rs",
        "crates/frob-conformance/src/controls_print.rs",
    ];
    for rel in modules {
        let src = fs::read_to_string(root.join(rel)).expect("read generator module");
        assert!(
            src.contains("#![deny(unsafe_code)]"),
            "{rel} must deny unsafe_code"
        );
        for (line_no, line) in src.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            assert!(
                !trimmed.starts_with("use crate::")
                    && !trimmed.starts_with("use super::")
                    && !trimmed.starts_with("use frob_conformance::"),
                "{rel}:{} must not depend on frob-conformance internals: {trimmed}",
                line_no + 1
            );
            assert!(
                !trimmed.contains("rubric.toml"),
                "{rel}:{} must never read registries/rubric.toml: {trimmed}",
                line_no + 1
            );
        }
    }
}

#[test]
fn committed_views_equal_fresh_generation() {
    let root = repo_root();
    let gates_bytes = fs::read(root.join("registries/gates.toml")).expect("read gates.toml");
    let ms_bytes = fs::read(root.join("registries/milestones.toml")).expect("read milestones.toml");
    let cx_bytes = fs::read(root.join(catalogue::COUNTEREXAMPLES_TOML_PATH))
        .expect("read counterexamples.toml");
    let ctrl_bytes = fs::read(root.join("crates/frob-conformance/registry/controls.toml"))
        .expect("read controls.toml");
    let hist_bytes = fs::read(root.join("crates/frob-conformance/registry/control_history.ndjson"))
        .expect("read control_history.ndjson");

    // 1. README.md status block
    let readme = fs::read_to_string(root.join("README.md")).expect("read README.md");
    let (actual_block, first_line) = extract_readme_status_block(&readme);
    let expected_block = readme_table(&gates_bytes).expect("gen README block");
    if let Some((off, exp, obs)) = first_differing_line(&expected_block, actual_block) {
        panic!(
            "views-differ: README.md differs at line {}: expected={exp:?} observed={obs:?}",
            first_line + off - 1
        );
    }

    // 2. Committed whole-file views
    let checks: Vec<(&str, String)> = vec![
        (
            RUBRIC_STATUS_PATH,
            rubric(&gates_bytes, &ms_bytes).expect("gen STATUS.md"),
        ),
        (
            REGISTER_PRINTOUT_PATH,
            print_register_bytes(&gates_bytes).expect("gen REGISTER.md"),
        ),
        (
            catalogue::COUNTEREXAMPLES_PRINTOUT_PATH,
            catalogue::print(&cx_bytes).expect("gen COUNTEREXAMPLES.md"),
        ),
        (
            controls::CONTROLS_PRINTOUT_PATH,
            controls::print(&ctrl_bytes, &hist_bytes).expect("gen CONTROLS.md"),
        ),
    ];
    for (rel, expected) in checks {
        let path = root.join(rel);
        assert!(
            path.is_file(),
            "views-differ: missing committed view `{rel}`"
        );
        let committed = fs::read_to_string(&path).expect("read committed view");
        if let Some((line, exp, obs)) = first_differing_line(&expected, &committed) {
            panic!(
                "views-differ: `{rel}` differs at line {line}: expected={exp:?} observed={obs:?}"
            );
        }
    }

    // 3. Validate generated.toml lists every committed output path above.
    let gen_bytes = fs::read(root.join(GENERATED_VIEWS_PATH)).expect("read generated.toml");
    let gen_reg = parse_generated_registry(&gen_bytes).expect("parse generated.toml");
    let listed: Vec<&str> = gen_reg.views.iter().map(|v| v.output.as_str()).collect();
    for expected_path in [
        "README.md",
        RUBRIC_STATUS_PATH,
        "",
        REGISTER_PRINTOUT_PATH,
        catalogue::COUNTEREXAMPLES_PRINTOUT_PATH,
        controls::CONTROLS_PRINTOUT_PATH,
    ] {
        assert!(
            listed.contains(&expected_path),
            "generated.toml missing view output `{expected_path}`"
        );
    }
    let _ = Path::new(GENERATED_VIEWS_PATH);
}
