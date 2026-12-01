#![deny(unsafe_code)]

//! Integration tests for the risk register (`N41-01`, §41.3–§41.5, §43.2).
//!
//! Uses real fixture registry files and scratch workspace copies under
//! `BIG_SCRATCH`/`TMPDIR`; zero mocks, zero deletions.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::exit::risks::{
    Detector, DetectorKind, EXPECTED_PART_TALLIES, EXPECTED_SEVERITY_TOTALS, FiredOutcome,
    LoadOptions, ManualReading, Milestone, Mitigation, PLAN_FIRST_READABLE, PLAN_SEVERITIES,
    PlantState, PlantedInstance, RISK_READINGS_SCHEMA, RISKS_PATH, RISKS_PRINTOUT_PATH,
    RISKS_SCHEMA, ReviewInput, RiskRow, RiskStatus, Severity, check_complete, check_cross,
    check_printout_matches, load_register, parse_and_validate_bytes, render_risks_markdown,
    render_risks_toml, review_exit, run_cli, select_first_readable, select_register_first_readable,
    tally_severities, tally_severities_by_part, workspace_root, write_risk_review_json,
};
use frob_conformance::reasons::HarnessReason;
use frob_core::json::{Limits, admit};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-IndigoFalcon")
        .join(format!("n41-01-{label}-{nanos}-{seq}"));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn fixture_risks_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/risks/risks.toml")
}

fn fixture_risks_text() -> String {
    fs::read_to_string(fixture_risks_path()).expect("read fixture risks.toml")
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write fixture file");
}

/// Seed a minimal self-contained scratch workspace carrying `registries/gates.toml`,
/// `registries/open.toml`, `registries/tracker_beads.txt`, `controls.toml`, ADRs,
/// and `registries/risks.toml`.
fn seed_scratch_workspace(label: &str, risks_toml: &str) -> PathBuf {
    let dir = scratch_dir(label);

    write_file(
        &dir.join("registries/gates.toml"),
        r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-WS-01"
status = "passing"

[[gate]]
id = "INT-TOOLCHAIN-01"
status = "passing"

[[gate]]
id = "INT-FSIM-01"
status = "passing"

[[gate]]
id = "GATE-KIN-01"
status = "passing"

[[gate]]
id = "GATE-CORTEX-01"
status = "passing"

[[kill]]
id = "KILL-FSIM"
status = "open"

[[kill]]
id = "KILL-CORTEX"
status = "open"
"#,
    );

    write_file(
        &dir.join("registries/open.toml"),
        r#"schema = "frob.open/1"

[[open]]
id = "OPEN-SUITE-2"
question = "One toolchain T across the build graph"
owner = "Owner"
default = "One toolchain T"
default_effect = "none"
decided_by = { kind = "owner", ref = "ADR-SUITE-2-owner" }
blocks = ["GATE-WS-01"]
deadline = "M0"
asked_at = "M0"
note = ""
tracked_by = ""
decision_bead = "BD-001"
pending_decision_bead = false
status = "decided"
adr = "ADR-SUITE-2-owner"
decision_digest = ""
aliases = []
confirmed_by_gate_register = false

[[open]]
id = "OPEN-TETHER-1"
question = "frob-mcp in the core graph"
owner = "Owner"
default = "frob-mcp in core graph"
default_effect = "none"
decided_by = { kind = "owner", ref = "ADR-TETHER-1-owner" }
blocks = ["GATE-WS-01"]
deadline = "M0"
asked_at = "M0"
note = ""
tracked_by = ""
decision_bead = "BD-001"
pending_decision_bead = false
status = "decided"
adr = "ADR-TETHER-1-owner"
decision_digest = ""
aliases = []
confirmed_by_gate_register = false
"#,
    );

    write_file(
        &dir.join("registries/tracker_beads.txt"),
        "BD-001\nBD-025\nN33a-04\nN41-01\nN41-02\nN41-32\n!N99-OLD\n",
    );

    write_file(
        &dir.join("crates/frob-conformance/registry/controls.toml"),
        r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0001"

[[control]]
id = "NC-0002"

[[control]]
id = "NC-0009"
"#,
    );

    write_file(
        &dir.join("docs/adr/ADR-FSIM-FALLBACK.md"),
        "# ADR-FSIM-FALLBACK\n\nAdopt the pinned FrankenSim fallback after KILL-FSIM fired.\n",
    );
    write_file(
        &dir.join("docs/adr/ADR-WS-MITIGATION.md"),
        "# ADR-WS-MITIGATION\n\nTighten workspace receipt check scope.\n",
    );

    write_file(&dir.join(RISKS_PATH), risks_toml);
    dir
}

fn find_existing_example(exe: &Path, bin_name: &str) -> Option<PathBuf> {
    for ancestor in exe.ancestors() {
        let direct = ancestor.join("examples").join(bin_name);
        if direct.is_file() {
            return Some(direct);
        }
        let build_examples = ancestor
            .join("build")
            .join("frob-conformance")
            .join("examples");
        if build_examples.is_dir()
            && let Ok(rd) = fs::read_dir(&build_examples)
        {
            for entry in rd.flatten() {
                let candidate = entry.path().join("out").join(bin_name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        let build_pkg = ancestor.join("build").join("frob-conformance");
        if build_pkg.is_dir()
            && let Ok(rd) = fs::read_dir(&build_pkg)
        {
            for entry in rd.flatten() {
                let out_dir = entry.path().join("out");
                if out_dir.is_dir()
                    && let Ok(files) = fs::read_dir(&out_dir)
                {
                    for f in files.flatten() {
                        let p = f.path();
                        if p.is_file()
                            && p.file_name().and_then(|s| s.to_str()).is_some_and(|n| {
                                n == bin_name || n.starts_with(&format!("{bin_name}-"))
                            })
                            && p.extension().is_none()
                        {
                            return Some(p);
                        }
                    }
                }
            }
        }
    }
    None
}

fn find_or_build_risks_example() -> PathBuf {
    let exe = env::current_exe().expect("current test executable path");
    let bin_name = format!("risks{}", env::consts::EXE_SUFFIX);
    if let Some(found) = find_existing_example(&exe, &bin_name) {
        return found;
    }

    let root = workspace_root();
    let cargo_bin = env::var_os("CARGO")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("cargo"));
    let output = Command::new(cargo_bin)
        .current_dir(&root)
        .args([
            "build",
            "--offline",
            "--message-format=json",
            "-p",
            "frob-conformance",
            "--example",
            "risks",
        ])
        .output()
        .expect("invoke cargo build for risks example");
    assert!(
        output.status.success(),
        "building risks example failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    for line in output.stdout.split(|&b| b == b'\n') {
        if line.is_empty() {
            continue;
        }
        let Ok(doc) = admit(line, &Limits::default()) else {
            continue;
        };
        let val = doc.value();
        if val.get("reason").and_then(|v| v.as_str()) != Some("compiler-artifact") {
            continue;
        }
        if val
            .get("target")
            .and_then(|t| t.get("name"))
            .and_then(|v| v.as_str())
            != Some("risks")
        {
            continue;
        }
        if let Some(path) = val.get("executable").and_then(|v| v.as_str()) {
            let candidate = PathBuf::from(path);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    find_existing_example(&exe, &bin_name)
        .unwrap_or_else(|| panic!("expected compiled risks example near {}", exe.display()))
}

fn sample_row(id: &str, num: u32, first_readable: Milestone, severity: Severity) -> RiskRow {
    RiskRow {
        id: id.to_owned(),
        number: num,
        title: format!("Synthetic risk {id}"),
        severity,
        owner: "Build lead".to_owned(),
        signal: format!("Signal for {id}"),
        detector: Detector {
            kind: DetectorKind::Check,
            reference: "xtask check-stack".to_owned(),
        },
        mitigation: vec![Mitigation::Mechanism {
            text: "gated by workspace check".to_owned(),
            gate: "GATE-WS-01".to_owned(),
        }],
        upstream: Vec::new(),
        detects: vec!["GATE-WS-01".to_owned()],
        beads: vec!["BD-001".to_owned()],
        planted: PlantedInstance {
            slug: format!("plant-{num:02}"),
            text: format!("planted instance for {id}"),
            due: first_readable,
            state: PlantState::Declared,
            control: None,
        },
        first_readable,
        status: RiskStatus::Open,
        retired_by: String::new(),
        theme: None,
    }
}

// ============================================================================
// Loader rule tests
// ============================================================================

#[test]
fn loads_fixture_registry() {
    let root = seed_scratch_workspace("loads-fixture", &fixture_risks_text());
    let reg = load_register(&root).expect("conforming fixture registry must load");
    assert_eq!(reg.schema, RISKS_SCHEMA);
    assert_eq!(reg.rows.len(), 8);

    // Verify at least one open row per milestone M0..M5, one retired row, all five detector kinds.
    for m in [
        Milestone::M0,
        Milestone::M1,
        Milestone::M2,
        Milestone::M3,
        Milestone::M4,
        Milestone::M5,
    ] {
        assert!(
            reg.rows
                .iter()
                .any(|r| r.status == RiskStatus::Open && r.first_readable == m),
            "fixture must carry at least one open row for {}",
            m.as_str()
        );
    }
    assert!(reg.rows.iter().any(|r| r.status == RiskStatus::Retired));
    for dk in [
        DetectorKind::Check,
        DetectorKind::Gate,
        DetectorKind::Admission,
        DetectorKind::LedgerQuery,
        DetectorKind::ReviewListing,
    ] {
        assert!(
            reg.rows.iter().any(|r| r.detector.kind == dk),
            "fixture must carry detector kind `{}`",
            dk.as_str()
        );
    }

    // Complete and cross checks also pass on the fixture workspace.
    let comp = check_complete(&reg, RISKS_PATH).expect("fixture series is contiguous");
    assert_eq!(comp.row_count, 8);
    assert_eq!(comp.open_count, 7);
    assert_eq!(comp.retired_count, 1);

    let cross = check_cross(&root, &reg, RISKS_PATH).expect("fixture open refs resolve");
    assert_eq!(cross.rows_checked, 8);
    assert_eq!(cross.open_refs_checked, 2);
}

#[test]
fn partial_series_loads() {
    // Part 1's non-contiguous 15 identifiers must load cleanly in plain load.
    let part1_ids: &[(u32, Severity)] = &[
        (1, Severity::High),
        (2, Severity::High),
        (3, Severity::High),
        (16, Severity::Low),
        (18, Severity::Medium),
        (19, Severity::Low),
        (20, Severity::Medium),
        (21, Severity::High),
        (22, Severity::High),
        (23, Severity::Medium),
        (24, Severity::High),
        (54, Severity::Medium),
        (55, Severity::Medium),
        (56, Severity::High),
        (57, Severity::Medium),
    ];
    let mut rows = Vec::new();
    let mut id_to_index = BTreeMap::new();
    for &(n, sev) in part1_ids {
        let id = format!("RISK-{n:02}");
        id_to_index.insert(id.clone(), rows.len());
        rows.push(sample_row(&id, n, Milestone::M0, sev));
    }
    let reg = frob_conformance::exit::risks::RiskRegister {
        schema: RISKS_SCHEMA.to_owned(),
        rows,
        id_to_index,
    };
    let root = seed_scratch_workspace("partial-part1", &render_risks_toml(&reg));
    let loaded =
        load_register(&root).expect("non-contiguous Part 1 series must load in plain load");
    assert_eq!(loaded.rows.len(), 15);
    assert!(loaded.get("RISK-56").is_some());
    assert!(loaded.get("RISK-04").is_none());
}

#[test]
fn series_has_no_gap() {
    let root = seed_scratch_workspace("no-gap", &fixture_risks_text());
    let reg = load_register(&root).expect("load fixture");
    let report = check_complete(&reg, RISKS_PATH).expect("RISK-01..RISK-08 has no gap");
    assert_eq!(report.row_count, 8);
    assert_eq!(report.max_number, 8);
}

#[test]
fn gap_rejected() {
    let root = seed_scratch_workspace("gap-rejected", &fixture_risks_text());
    let mut reg = load_register(&root).expect("load fixture");
    // Drop RISK-04, leaving a gap between RISK-03 and RISK-05.
    reg.rows.retain(|r| r.id != "RISK-04");
    reg.id_to_index.clear();
    for (idx, r) in reg.rows.iter().enumerate() {
        reg.id_to_index.insert(r.id.clone(), idx);
    }
    let err = check_complete(&reg, RISKS_PATH).expect_err("gap must fail completeness check");
    assert_eq!(err.reason, HarnessReason::RiskSeriesBroken);
    assert_eq!(err.row.as_deref(), Some("RISK-04"));
    assert!(err.message.contains("RISK-04"), "message: {}", err.message);
}

#[test]
fn duplicate_id_rejected() {
    let dup = fixture_risks_text().replace("id = \"RISK-02\"", "id = \"RISK-01\"");
    let root = seed_scratch_workspace("dup-id", &dup);
    let err = load_register(&root).expect_err("duplicate RISK-01 must fail");
    assert_eq!(err.reason, HarnessReason::RiskSeriesBroken);
    assert_eq!(err.row.as_deref(), Some("RISK-01"));
}

#[test]
fn hope_mitigation_rejected() {
    let hope = fixture_risks_text().replace(
        "mitigation = [{ kind = \"mechanism\", text = \"the resolution receipt hashes bytes\", gate = \"GATE-WS-01\" }, { kind = \"owner-default\", open = \"OPEN-SUITE-2\", text = \"no gate records a PASS on a dirty tree\" }]",
        "mitigation = [{ kind = \"intent\", text = \"monitor throughput\" }]",
    );
    let root = seed_scratch_workspace("hope-mitigation", &hope);
    let err = load_register(&root).expect_err("hope mitigation must be rejected");
    assert_eq!(err.reason, HarnessReason::RiskHopeMitigation);
    assert_eq!(err.row.as_deref(), Some("RISK-01"));
}

#[test]
fn invalid_outcome_kind_rejected() {
    // A reading whose outcome names a kind outside kill-gate-decided | adr | reason is refused
    // `risk-fired-no-outcome` naming the row (the outcome table is marked failed, so the refusal is returned
    // rather than the table's unfinished-drop guard firing first).
    let root = seed_scratch_workspace("invalid-outcome-kind", &fixture_risks_text());
    let path = root.join("risk-readings.toml");
    write_file(
        &path,
        &format!(
            "schema = \"{RISK_READINGS_SCHEMA}\"\n\n[[reading]]\nid = \"RISK-02\"\nfired = \"yes\"\n\
             observed = \"matrix cell failed\"\nartifact = \"registries/gates.toml#INT-TOOLCHAIN-01\"\n\
             outcome = {{ kind = \"maybe-later\", text = \"to be decided\" }}\n"
        ),
    );
    let err =
        ReviewInput::load_toml_file(&path).expect_err("an invalid outcome kind must be refused");
    assert_eq!(err.reason, HarnessReason::RiskFiredNoOutcome);
    assert_eq!(err.row.as_deref(), Some("RISK-02"));
}

#[test]
fn bare_upstream_rejected() {
    // Case A: upstream work item is the only content (mitigation empty).
    let bare_only = fixture_risks_text().replace(
        "mitigation = [{ kind = \"mechanism\", text = \"six-set toolchain matrix gates every pin move\", gate = \"INT-TOOLCHAIN-01\" }, { kind = \"fallback\", text = \"adopt pinned fallback toolchain via kill gate\", kill_gate = \"KILL-FSIM\" }]",
        "mitigation = []",
    );
    let root_a = seed_scratch_workspace("bare-upstream-only", &bare_only);
    let err_a = load_register(&root_a).expect_err("upstream-only row must be rejected");
    assert_eq!(err_a.reason, HarnessReason::RiskBareUpstream);
    assert_eq!(err_a.row.as_deref(), Some("RISK-02"));

    // Case B: upstream entry lacks an interim_posture even when mitigation is present.
    let no_posture = fixture_risks_text().replace(
        "upstream = [{ id = \"FD-FSIM-01\", interim_posture = \"pin the last passing toolchain revision while upstream repairs\" }]",
        "upstream = [{ id = \"FD-FSIM-01\", interim_posture = \"\" }]",
    );
    let root_b = seed_scratch_workspace("bare-upstream-no-posture", &no_posture);
    let err_b = load_register(&root_b).expect_err("upstream without interim_posture must fail");
    assert_eq!(err_b.reason, HarnessReason::RiskBareUpstream);
    assert_eq!(err_b.row.as_deref(), Some("RISK-02"));
}

#[test]
fn upstream_with_posture_loads() {
    // RISK-02 in the fixture carries FD-FSIM-01 with interim_posture + fallback mitigation.
    let root = seed_scratch_workspace("upstream-with-posture", &fixture_risks_text());
    let reg = load_register(&root).expect("upstream with interim_posture + fallback must load");
    let r2 = reg.get("RISK-02").expect("RISK-02 present");
    assert_eq!(r2.upstream.len(), 1);
    assert_eq!(r2.upstream[0].id, "FD-FSIM-01");
    assert!(!r2.upstream[0].interim_posture.is_empty());
    assert!(
        r2.mitigation.iter().any(
            |m| matches!(m, Mitigation::Fallback { kill_gate, .. } if kill_gate == "KILL-FSIM")
        )
    );
}

#[test]
fn unknown_gate_rejected() {
    let bad =
        fixture_risks_text().replace("detects = [\"GATE-WS-01\"]", "detects = [\"GATE-NOPE-99\"]");
    let root = seed_scratch_workspace("unknown-gate", &bad);
    let err = load_register(&root).expect_err("unknown gate must fail");
    assert_eq!(err.reason, HarnessReason::RiskDanglingRef);
    assert_eq!(err.row.as_deref(), Some("RISK-01"));
}

#[test]
fn unknown_bead_rejected() {
    let bad = fixture_risks_text().replace(
        "beads = [\"N33a-04\", \"BD-001\"]",
        "beads = [\"N33a-04\", \"N99-GHOST\"]",
    );
    let root = seed_scratch_workspace("unknown-bead", &bad);
    let err = load_register(&root).expect_err("unknown bead key must fail");
    assert_eq!(err.reason, HarnessReason::RiskDanglingRef);
    assert_eq!(err.row.as_deref(), Some("RISK-01"));
}

#[test]
fn superseded_bead_rejected() {
    // `!N99-OLD` is registered as superseded in seed_scratch_workspace's tracker_beads.txt.
    let bad = fixture_risks_text().replace(
        "beads = [\"N33a-04\", \"BD-001\"]",
        "beads = [\"N33a-04\", \"N99-OLD\"]",
    );
    let root = seed_scratch_workspace("superseded-bead", &bad);
    let err = load_register(&root).expect_err("superseded bead key must fail");
    assert_eq!(err.reason, HarnessReason::RiskDanglingRef);
    assert_eq!(err.row.as_deref(), Some("RISK-01"));
    assert!(err.message.contains("superseded"));
}

#[test]
fn missing_planted_rejected() {
    let bad = fixture_risks_text().replace(
        "planted = { slug = \"risk-01-dirty-tree\", text = \"one modified file in a sibling during a gate run\", due = \"M0\", state = \"runnable\", control = \"NC-0001\" }\n",
        "",
    );
    let root = seed_scratch_workspace("missing-planted", &bad);
    let err = load_register(&root).expect_err("row without planted field must fail");
    assert_eq!(err.reason, HarnessReason::RiskWithoutPlant);
    assert_eq!(err.row.as_deref(), Some("RISK-01"));
}

#[test]
fn invalid_field_rejected() {
    // 1. Severity `critical` (outside high | medium | low).
    let bad_sev =
        fixture_risks_text().replacen("severity = \"medium\"", "severity = \"critical\"", 1);
    let root1 = seed_scratch_workspace("invalid-severity", &bad_sev);
    let err1 = load_register(&root1).expect_err("severity critical must fail");
    assert_eq!(err1.reason, HarnessReason::RiskFieldInvalid);
    assert_eq!(err1.row.as_deref(), Some("RISK-01"));

    // 2. Retired row with empty `retired_by`.
    let bad_ret = fixture_risks_text().replace("retired_by = \"GATE-WS-01\"", "retired_by = \"\"");
    let root2 = seed_scratch_workspace("invalid-retired-by", &bad_ret);
    let err2 = load_register(&root2).expect_err("retired row without retired_by must fail");
    assert_eq!(err2.reason, HarnessReason::RiskFieldInvalid);
    assert_eq!(err2.row.as_deref(), Some("RISK-08"));

    // 3. `planted.due` earlier than `first_readable` (RISK-04 has first_readable = M2, due = M1).
    let bad_due = fixture_risks_text().replace(
        "planted = { slug = \"risk-04-creep-drift\", text = \"planted creep exceedance in fidelity ledger\", due = \"M2\", state = \"declared\" }",
        "planted = { slug = \"risk-04-creep-drift\", text = \"planted creep exceedance in fidelity ledger\", due = \"M1\", state = \"declared\" }",
    );
    let root3 = seed_scratch_workspace("invalid-due-before-readable", &bad_due);
    let err3 = load_register(&root3).expect_err("due earlier than first_readable must fail");
    assert_eq!(err3.reason, HarnessReason::RiskFieldInvalid);
    assert_eq!(err3.row.as_deref(), Some("RISK-04"));
}

#[test]
fn open_ref_resolved_only_by_cross() {
    // 1. Well-formed but nonexistent `OPEN-NOPE-9` loads in plain load and fails `--cross`
    //    with exit 1 and `risk-dangling-ref`.
    let nope = fixture_risks_text().replace("open = \"OPEN-SUITE-2\"", "open = \"OPEN-NOPE-9\"");
    let root_nope = seed_scratch_workspace("open-nope-cross", &nope);
    let reg = load_register(&root_nope).expect("well-formed OPEN-NOPE-9 must pass plain load");
    let cross_err =
        check_cross(&root_nope, &reg, RISKS_PATH).expect_err("OPEN-NOPE-9 must fail check_cross");
    assert_eq!(cross_err.reason, HarnessReason::RiskDanglingRef);
    assert_eq!(cross_err.row.as_deref(), Some("RISK-01"));

    // Also verify via the CLI driver (`check --cross --json` -> Err(1) + risk-dangling-ref).
    let mut out = Vec::new();
    let mut err = Vec::new();
    let cli_res = run_cli(
        &[
            "check".to_owned(),
            "--cross".to_owned(),
            "--root".to_owned(),
            root_nope.to_string_lossy().into_owned(),
            "--json".to_owned(),
        ],
        &mut out,
        &mut err,
    );
    assert_eq!(cli_res, Err(1));
    let doc = admit(&out, &Limits::default()).expect("valid JSON");
    assert_eq!(doc.value().get("ok").and_then(|v| v.as_bool()), Some(false));
    let first_err = doc
        .value()
        .get("errors")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .expect("errors[0]");
    assert_eq!(
        first_err.get("reason").and_then(|v| v.as_str()),
        Some("risk-dangling-ref")
    );

    // 2. Malformed identifier `OPEN_9` fails the plain load immediately.
    let malformed = fixture_risks_text().replace("open = \"OPEN-SUITE-2\"", "open = \"OPEN_9\"");
    let root_bad = seed_scratch_workspace("open-malformed", &malformed);
    let plain_err = load_register(&root_bad).expect_err("malformed OPEN_9 must fail plain load");
    assert_eq!(plain_err.reason, HarnessReason::RiskFieldInvalid);
    assert_eq!(plain_err.row.as_deref(), Some("RISK-01"));
}

#[test]
fn risks_example_target() {
    let bin = find_or_build_risks_example();
    let root_ok = seed_scratch_workspace("cli-ok", &fixture_risks_text());

    // 1. `check --complete --json` exits 0 and prints rows_checked = 8.
    let out_comp = Command::new(&bin)
        .args([
            "check",
            "--complete",
            "--root",
            &root_ok.to_string_lossy(),
            "--json",
        ])
        .output()
        .expect("run risks check --complete");
    assert_eq!(
        out_comp.status.code(),
        Some(0),
        "check --complete failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out_comp.stdout),
        String::from_utf8_lossy(&out_comp.stderr)
    );
    let doc_comp = admit(&out_comp.stdout, &Limits::default()).expect("valid JSON");
    assert_eq!(
        doc_comp.value().get("ok").and_then(|v| v.as_bool()),
        Some(true)
    );
    assert_eq!(
        doc_comp
            .value()
            .get("rows_checked")
            .and_then(|v| v.as_int53().ok()),
        Some(8)
    );

    // 2. `check --cross --json` exits 0 and checks both open refs.
    let out_cross = Command::new(&bin)
        .args([
            "check",
            "--cross",
            "--root",
            &root_ok.to_string_lossy(),
            "--json",
        ])
        .output()
        .expect("run risks check --cross");
    assert_eq!(out_cross.status.code(), Some(0));
    let doc_cross = admit(&out_cross.stdout, &Limits::default()).expect("valid JSON");
    assert_eq!(
        doc_cross
            .value()
            .get("open_refs_checked")
            .and_then(|v| v.as_int53().ok()),
        Some(2)
    );

    // 3. Copy with a gap (remove RISK-05) exits 1 with `risk-series-broken` naming `RISK-05`.
    let mut reg_gap = load_register(&root_ok).expect("load");
    reg_gap.rows.retain(|r| r.id != "RISK-05");
    reg_gap.id_to_index.clear();
    for (idx, r) in reg_gap.rows.iter().enumerate() {
        reg_gap.id_to_index.insert(r.id.clone(), idx);
    }
    let root_gap = seed_scratch_workspace("cli-gap", &render_risks_toml(&reg_gap));
    let out_gap = Command::new(&bin)
        .args([
            "check",
            "--complete",
            "--root",
            &root_gap.to_string_lossy(),
            "--json",
        ])
        .output()
        .expect("run risks check --complete on gap");
    assert_eq!(out_gap.status.code(), Some(1));
    let doc_gap = admit(&out_gap.stdout, &Limits::default()).expect("valid JSON");
    let gap_err = doc_gap
        .value()
        .get("errors")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .expect("errors[0]");
    assert_eq!(
        gap_err.get("reason").and_then(|v| v.as_str()),
        Some("risk-series-broken")
    );
    assert_eq!(gap_err.get("row").and_then(|v| v.as_str()), Some("RISK-05"));

    // 4. `scripts/exit/risk-review.sh M0 --root <scratch> --json` pre-fills mechanical
    //    detectors and writes `docs/delivery/exits/M0/risk-review.json`.
    write_file(
        &root_ok.join("docs/delivery/exits/M0/checks/xtask_check-stack.json"),
        "{\"exit_code\":0,\"fired\":false,\"observed\":\"all siblings on-pin\"}\n",
    );
    let script = workspace_root().join("scripts/exit/risk-review.sh");
    let out_rev = Command::new(&script)
        .env("FROB_RISKS_BIN", &bin)
        .args([
            "M0",
            "--root",
            &root_ok.to_string_lossy(),
            "--reviewer",
            "session:fresh-auditor",
            "--commit",
            "0123456789abcdef",
            "--implementers",
            "session:builder-a",
            "--json",
        ])
        .output()
        .expect("run scripts/exit/risk-review.sh M0");
    assert_eq!(
        out_rev.status.code(),
        Some(0),
        "risk-review.sh failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out_rev.stdout),
        String::from_utf8_lossy(&out_rev.stderr)
    );
    let doc_rev = admit(&out_rev.stdout, &Limits::default()).expect("attached-check JSON");
    assert_eq!(
        doc_rev.value().get("check").and_then(|v| v.as_str()),
        Some("risk-review")
    );
    assert_eq!(
        doc_rev.value().get("milestone").and_then(|v| v.as_str()),
        Some("M0")
    );
    assert_eq!(
        doc_rev.value().get("blocked").and_then(|v| v.as_bool()),
        Some(false)
    );
    let review_file = root_ok.join("docs/delivery/exits/M0/risk-review.json");
    assert!(review_file.is_file(), "risk-review.json must be written");
    let review_bytes = fs::read(&review_file).expect("read risk-review.json");
    let review_doc = admit(&review_bytes, &Limits::default()).expect("valid risk-review.json");
    assert_eq!(
        review_doc.value().get("schema").and_then(|v| v.as_str()),
        Some("frob.riskreview/1")
    );
    // M0 open rows: RISK-01 and RISK-02 (2 readable); M1..M5: RISK-03..RISK-07 (5 not-readable); RISK-08 retired.
    assert_eq!(
        review_doc
            .value()
            .get("entries")
            .and_then(|v| v.as_array())
            .map(<[_]>::len),
        Some(2)
    );
    assert_eq!(
        review_doc
            .value()
            .get("not_readable")
            .and_then(|v| v.as_array())
            .map(<[_]>::len),
        Some(5)
    );
}

// ============================================================================
// Known-answer tally & first-readable table tests (K41-04, K41-05, X41-52)
// ============================================================================

#[test]
fn severity_tally_from_rows() {
    // K41-04: 59 transcribed pairs -> 28 High, 29 Medium, 2 Low;
    // by part -> 7/6/2, 10/5/0, 4/11/0, 7/7/0.
    // Under X41-52 mutant (`gauntlet-mutations,severity-tally-printed-rows-only`),
    // drops RISK-56..RISK-59 giving 25 High, 28 Medium, 2 Low and failing this assertion.
    assert_eq!(PLAN_SEVERITIES.len(), 59);
    let pairs: Vec<(&str, Severity)> = PLAN_SEVERITIES
        .iter()
        .map(|&(id, sev, _)| (id, sev))
        .collect();
    let total = tally_severities(&pairs);
    assert_eq!(
        total, EXPECTED_SEVERITY_TOTALS,
        "severity tally over RISK-01..RISK-59 must equal 28 High, 29 Medium, 2 Low (got {total:?})"
    );
    assert_eq!(total.total(), 59);

    let by_part = tally_severities_by_part(PLAN_SEVERITIES);
    assert_eq!(
        by_part, EXPECTED_PART_TALLIES,
        "per-part tallies must equal 7/6/2, 10/5/0, 4/11/0, 7/7/0 (got {by_part:?})"
    );
}

#[test]
fn first_readable_table() {
    // K41-05: selection function on the 59 transcribed pairs -> 21, 9, 11, 15, 1, 2, sum 59.
    assert_eq!(PLAN_FIRST_READABLE.len(), 59);
    let grouped = select_first_readable(PLAN_FIRST_READABLE);
    let counts = [
        grouped[&Milestone::M0].len(),
        grouped[&Milestone::M1].len(),
        grouped[&Milestone::M2].len(),
        grouped[&Milestone::M3].len(),
        grouped[&Milestone::M4].len(),
        grouped[&Milestone::M5].len(),
        grouped[&Milestone::M6].len(),
        grouped[&Milestone::M7].len(),
        grouped[&Milestone::M8].len(),
    ];
    assert_eq!(counts, [21, 9, 11, 15, 1, 2, 0, 0, 0]);
    assert_eq!(counts.iter().sum::<usize>(), 59);

    // Also verify on the fixture registry itself (M0=3 incl. retired RISK-08, M1..M5=1 each).
    let root = seed_scratch_workspace("first-readable-fixture", &fixture_risks_text());
    let reg = load_register(&root).expect("load fixture");
    let fix_grouped = select_register_first_readable(&reg);
    assert_eq!(fix_grouped[&Milestone::M0].len(), 3);
    assert_eq!(fix_grouped[&Milestone::M1].len(), 1);
    assert_eq!(fix_grouped[&Milestone::M2].len(), 1);
    assert_eq!(fix_grouped[&Milestone::M3].len(), 1);
    assert_eq!(fix_grouped[&Milestone::M4].len(), 1);
    assert_eq!(fix_grouped[&Milestone::M5].len(), 1);
}

// ============================================================================
// Review step tests (X41-11, RC-17, X41-12, X41-14, K41-07)
// ============================================================================

#[test]
fn fired_without_outcome_blocks() {
    // Plant a failing INT-TOOLCHAIN-01 gate (RISK-02 fires at M0) with no outcome.
    let root = seed_scratch_workspace("fired-no-outcome", &fixture_risks_text());
    let gates = fs::read_to_string(root.join("registries/gates.toml"))
        .expect("read gates")
        .replace(
            "id = \"INT-TOOLCHAIN-01\"\nstatus = \"passing\"",
            "id = \"INT-TOOLCHAIN-01\"\nstatus = \"failing\"",
        );
    write_file(&root.join("registries/gates.toml"), &gates);
    write_file(
        &root.join("docs/delivery/exits/M0/checks/xtask_check-stack.json"),
        "{\"exit_code\":0,\"fired\":false,\"observed\":\"on-pin\"}\n",
    );

    let reg = load_register(&root).expect("load fixture");
    let input = ReviewInput {
        commit: "deadbeef".to_owned(),
        reviewer_session: "session:fresh-reviewer".to_owned(),
        milestone_implementers: vec!["session:implementer-1".to_owned()],
        readings: BTreeMap::new(),
    };
    let rec = review_exit(&root, &reg, Milestone::M0, &input).expect("review runs");
    assert!(rec.is_blocked(), "fired RISK-02 with no outcome must block");
    assert_eq!(rec.fired_count(), 1);
    assert!(
        rec.blocks
            .iter()
            .any(|b| b.id == "RISK-02" && b.reason == HarnessReason::RiskFiredNoOutcome),
        "expected RISK-02 risk-fired-no-outcome block, got: {:?}",
        rec.blocks
    );

    // Also verify missing reading on a review-listing row (RISK-05 at M3) blocks with risk-no-reading.
    let rec_m3 = review_exit(&root, &reg, Milestone::M3, &input).expect("review M3 runs");
    assert!(
        rec_m3
            .blocks
            .iter()
            .any(|b| b.id == "RISK-05" && b.reason == HarnessReason::RiskNoReading),
        "review-listing row without reading must block with risk-no-reading"
    );
}

#[test]
fn three_outcomes_each_unblock() {
    let root = seed_scratch_workspace("three-outcomes", &fixture_risks_text());
    // Mark INT-TOOLCHAIN-01 failing and record a kill-gate decision on KILL-FSIM.
    write_file(
        &root.join("registries/gates.toml"),
        r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-WS-01"
status = "passing"

[[gate]]
id = "INT-TOOLCHAIN-01"
status = "failing"

[[gate]]
id = "INT-FSIM-01"
status = "passing"

[[gate]]
id = "GATE-KIN-01"
status = "passing"

[[gate]]
id = "GATE-CORTEX-01"
status = "passing"

[[kill]]
id = "KILL-FSIM"
status = "killed"
decision_adr = "docs/adr/ADR-FSIM-FALLBACK.md"

[[kill]]
id = "KILL-CORTEX"
status = "open"
"#,
    );
    write_file(
        &root.join("docs/delivery/exits/M0/checks/xtask_check-stack.json"),
        "{\"exit_code\":0,\"fired\":false,\"observed\":\"on-pin\"}\n",
    );
    let reg = load_register(&root).expect("load fixture");

    let cases = [
        (
            "kill-gate-decided",
            FiredOutcome::KillGateDecided {
                kill_gate: "KILL-FSIM".to_owned(),
                adr: "docs/adr/ADR-FSIM-FALLBACK.md".to_owned(),
            },
        ),
        (
            "adr",
            FiredOutcome::Adr {
                adr: "docs/adr/ADR-WS-MITIGATION.md".to_owned(),
            },
        ),
        (
            "reason",
            FiredOutcome::Reason {
                text: "Single transient worker outage verified by rerun receipt on clean pin."
                    .to_owned(),
                evidence: "receipts/toolchain-rerun-m0.json".to_owned(),
            },
        ),
    ];

    for (label, outcome) in cases {
        let mut readings = BTreeMap::new();
        readings.insert(
            "RISK-02".to_owned(),
            ManualReading {
                fired: "yes".to_owned(),
                observed: "cell 3 failed on nightly".to_owned(),
                artifact: "registries/gates.toml#INT-TOOLCHAIN-01".to_owned(),
                outcome: Some(outcome),
            },
        );
        let input = ReviewInput {
            commit: "cafebabe".to_owned(),
            reviewer_session: "session:fresh-reviewer".to_owned(),
            milestone_implementers: vec!["session:impl-a".to_owned()],
            readings,
        };
        let rec = review_exit(&root, &reg, Milestone::M0, &input).expect("review runs");
        assert!(
            !rec.is_blocked(),
            "outcome `{label}` must unblock fired RISK-02, got blocks: {:?}",
            rec.blocks
        );
        let section = rec.render_exit_section();
        assert!(section.contains("### Fired signals"));
        assert!(section.contains("RISK-02"));
        let out_path = write_risk_review_json(&root, &rec).expect("write json");
        assert!(out_path.is_file());
    }
}

#[test]
fn outcome_with_missing_adr_blocks() {
    let root = seed_scratch_workspace("missing-adr-blocks", &fixture_risks_text());
    write_file(
        &root.join("docs/delivery/exits/M0/checks/xtask_check-stack.json"),
        "{\"exit_code\":0,\"fired\":false,\"observed\":\"on-pin\"}\n",
    );
    let reg = load_register(&root).expect("load fixture");

    // 1. Outcome `adr` naming a non-existent ADR file still blocks.
    let mut readings = BTreeMap::new();
    readings.insert(
        "RISK-02".to_owned(),
        ManualReading {
            fired: "yes".to_owned(),
            observed: "matrix cell failed".to_owned(),
            artifact: "registries/gates.toml#INT-TOOLCHAIN-01".to_owned(),
            outcome: Some(FiredOutcome::Adr {
                adr: "docs/adr/ADR-DOES-NOT-EXIST.md".to_owned(),
            }),
        },
    );
    let input = ReviewInput {
        commit: "11223344".to_owned(),
        reviewer_session: "session:fresh-reviewer".to_owned(),
        milestone_implementers: Vec::new(),
        readings,
    };
    let rec = review_exit(&root, &reg, Milestone::M0, &input).expect("review runs");
    assert!(rec.is_blocked(), "missing ADR file must still block");
    assert!(
        rec.blocks
            .iter()
            .any(|b| b.id == "RISK-02" && b.reason == HarnessReason::RiskFiredNoOutcome)
    );

    // 2. Outcome `kill-gate-decided` when kill gate has no decision record still blocks.
    let mut readings2 = BTreeMap::new();
    readings2.insert(
        "RISK-02".to_owned(),
        ManualReading {
            fired: "yes".to_owned(),
            observed: "matrix cell failed".to_owned(),
            artifact: "registries/gates.toml#INT-TOOLCHAIN-01".to_owned(),
            outcome: Some(FiredOutcome::KillGateDecided {
                kill_gate: "KILL-FSIM".to_owned(),
                adr: "docs/adr/ADR-FSIM-FALLBACK.md".to_owned(),
            }),
        },
    );
    let input2 = ReviewInput {
        commit: "11223344".to_owned(),
        reviewer_session: "session:fresh-reviewer".to_owned(),
        milestone_implementers: Vec::new(),
        readings: readings2,
    };
    let rec2 = review_exit(&root, &reg, Milestone::M0, &input2).expect("review runs");
    assert!(
        rec2.is_blocked(),
        "kill-gate-decided without a decision record on KILL-FSIM must still block"
    );
}

#[test]
fn not_readable_is_not_no() {
    let root = seed_scratch_workspace("not-readable-is-not-no", &fixture_risks_text());
    write_file(
        &root.join("docs/delivery/exits/M0/checks/xtask_check-stack.json"),
        "{\"exit_code\":0,\"fired\":false,\"observed\":\"on-pin\"}\n",
    );
    let reg = load_register(&root).expect("load fixture");

    // 1. At M0, RISK-05 (first_readable = M3) appears strictly in `not_readable`, NOT in `entries`.
    let input_ok = ReviewInput {
        commit: "aabbccdd".to_owned(),
        reviewer_session: "session:fresh-reviewer".to_owned(),
        milestone_implementers: Vec::new(),
        readings: BTreeMap::new(),
    };
    let rec = review_exit(&root, &reg, Milestone::M0, &input_ok).expect("review M0 runs");
    assert!(rec.entries.iter().all(|e| e.id != "RISK-05"));
    assert!(rec.not_readable.iter().any(|nr| nr.id == "RISK-05"));
    assert_eq!(rec.not_fired_count(), 2);
    assert_eq!(rec.not_readable.len(), 5);

    // 2. X41-12: Attempting to record RISK-05 (first_readable = M3) as `fired = "no"` at M0 is rejected.
    let mut bad_readings = BTreeMap::new();
    bad_readings.insert(
        "RISK-05".to_owned(),
        ManualReading {
            fired: "no".to_owned(),
            observed: "did not fire yet".to_owned(),
            artifact: String::new(),
            outcome: None,
        },
    );
    let input_bad = ReviewInput {
        commit: "aabbccdd".to_owned(),
        reviewer_session: "session:fresh-reviewer".to_owned(),
        milestone_implementers: Vec::new(),
        readings: bad_readings,
    };
    let err = review_exit(&root, &reg, Milestone::M0, &input_bad)
        .expect_err("recording a future-milestone row as `no` must be refused");
    assert_eq!(err.reason, HarnessReason::RiskFieldInvalid);
    assert_eq!(err.row.as_deref(), Some("RISK-05"));
}

#[test]
fn implementer_cannot_review() {
    // X41-14: reviewer session identity that appears as an implementer of the milestone is refused.
    let root = seed_scratch_workspace("implementer-review", &fixture_risks_text());
    let reg = load_register(&root).expect("load fixture");

    let bad_input = ReviewInput {
        commit: "99887766".to_owned(),
        reviewer_session: "session:IndigoFalcon".to_owned(),
        milestone_implementers: vec![
            "session:AzureCarp".to_owned(),
            "session:IndigoFalcon".to_owned(),
        ],
        readings: BTreeMap::new(),
    };
    let err = review_exit(&root, &reg, Milestone::M0, &bad_input)
        .expect_err("implementer must not review own milestone");
    assert_eq!(err.reason, HarnessReason::ExitReviewImplements);

    // Fresh-context reviewer succeeds.
    let good_input = ReviewInput {
        commit: "99887766".to_owned(),
        reviewer_session: "session:FreshAuditor".to_owned(),
        milestone_implementers: vec![
            "session:AzureCarp".to_owned(),
            "session:IndigoFalcon".to_owned(),
        ],
        readings: BTreeMap::new(),
    };
    review_exit(&root, &reg, Milestone::M0, &good_input)
        .expect("fresh-context reviewer must be accepted");
}

// ============================================================================
// Growth, retirement, and generated printout tests (X41-13)
// ============================================================================

#[test]
fn retire_keeps_row() {
    let root = seed_scratch_workspace("retire-keeps-row", &fixture_risks_text());
    let prev = load_register(&root).expect("load prev");

    // 1. Retiring RISK-01 keeps it in the file and printout with its `retired_by`.
    let mut retired_reg = prev.clone();
    if let Some(r1) = retired_reg.rows.iter_mut().find(|r| r.id == "RISK-01") {
        r1.status = RiskStatus::Retired;
        r1.retired_by = "GATE-WS-01".to_owned();
    }
    let retired_toml = render_risks_toml(&retired_reg);
    let opts_with_prev = LoadOptions {
        previous: Some(prev.clone()),
        ..LoadOptions::default()
    };
    let loaded = parse_and_validate_bytes(
        retired_toml.as_bytes(),
        RISKS_PATH,
        Some(&root),
        &opts_with_prev,
    )
    .expect("retiring an existing row in place must load");
    let r1 = loaded
        .get("RISK-01")
        .expect("retired RISK-01 stays in file");
    assert_eq!(r1.status, RiskStatus::Retired);
    assert_eq!(r1.retired_by, "GATE-WS-01");
    let md = render_risks_markdown(&loaded);
    assert!(md.contains("RISK-01"));
    assert!(md.contains("retired"));
    assert!(md.contains("GATE-WS-01"));

    // 2. X41-13: Deleting a retired row (RISK-08) is rejected.
    let mut deleted_reg = prev.clone();
    deleted_reg.rows.retain(|r| r.id != "RISK-08");
    let del_toml = render_risks_toml(&deleted_reg);
    let del_err = parse_and_validate_bytes(
        del_toml.as_bytes(),
        RISKS_PATH,
        Some(&root),
        &opts_with_prev,
    )
    .expect_err("deleting retired row must fail");
    assert_eq!(del_err.reason, HarnessReason::RiskSeriesBroken);
    assert_eq!(del_err.row.as_deref(), Some("RISK-08"));

    // 3. X41-13: Reusing retired RISK-08's number for a new open risk is rejected.
    let mut reused_reg = prev;
    if let Some(r8) = reused_reg.rows.iter_mut().find(|r| r.id == "RISK-08") {
        r8.status = RiskStatus::Open;
        r8.retired_by.clear();
        r8.title = "Brand new risk reusing retired number".to_owned();
    }
    let reused_toml = render_risks_toml(&reused_reg);
    let reuse_err = parse_and_validate_bytes(
        reused_toml.as_bytes(),
        RISKS_PATH,
        Some(&root),
        &opts_with_prev,
    )
    .expect_err("reusing retired RISK-08 number must fail");
    assert_eq!(reuse_err.reason, HarnessReason::RiskSeriesBroken);
    assert_eq!(reuse_err.row.as_deref(), Some("RISK-08"));
}

#[test]
fn new_row_takes_next_number() {
    let root = seed_scratch_workspace("new-row-next-number", &fixture_risks_text());
    let prev = load_register(&root).expect("load prev (RISK-01..RISK-08)");
    let opts_with_prev = LoadOptions {
        previous: Some(prev.clone()),
        ..LoadOptions::default()
    };

    // 1. Adding the next free number (RISK-09) with a planted control loads.
    let mut next_reg = prev.clone();
    let mut r9 = sample_row("RISK-09", 9, Milestone::M1, Severity::Medium);
    r9.planted.state = PlantState::Runnable;
    r9.planted.control = Some("NC-0009".to_owned());
    next_reg
        .id_to_index
        .insert(r9.id.clone(), next_reg.rows.len());
    next_reg.rows.push(r9);
    let next_toml = render_risks_toml(&next_reg);
    let loaded = parse_and_validate_bytes(
        next_toml.as_bytes(),
        RISKS_PATH,
        Some(&root),
        &opts_with_prev,
    )
    .expect("adding RISK-09 with planted control must load");
    assert_eq!(loaded.rows.len(), 9);
    assert!(check_complete(&loaded, RISKS_PATH).is_ok());

    // 2. Adding RISK-09 WITHOUT a `planted` field fails with `risk-without-plant`.
    let no_plant_toml = format!(
        "{}\n[[risk]]\nid = \"RISK-09\"\ntitle = \"New risk without plant\"\nseverity = \"low\"\nowner = \"Build lead\"\nsignal = \"Some signal\"\ndetector = {{ kind = \"check\", ref = \"xtask check-stack\" }}\nmitigation = [{{ kind = \"mechanism\", text = \"gated\", gate = \"GATE-WS-01\" }}]\nupstream = []\ndetects = [\"GATE-WS-01\"]\nbeads = [\"BD-001\"]\nfirst_readable = \"M1\"\nstatus = \"open\"\nretired_by = \"\"\n",
        fixture_risks_text()
    );
    let no_plant_err = parse_and_validate_bytes(
        no_plant_toml.as_bytes(),
        RISKS_PATH,
        Some(&root),
        &opts_with_prev,
    )
    .expect_err("adding new risk without planted control must fail");
    assert_eq!(no_plant_err.reason, HarnessReason::RiskWithoutPlant);
    assert_eq!(no_plant_err.row.as_deref(), Some("RISK-09"));

    // 3. Skipping a number (adding RISK-10 instead of RISK-09) fails with `risk-series-broken`.
    let mut skip_reg = prev;
    let r10 = sample_row("RISK-10", 10, Milestone::M1, Severity::Low);
    skip_reg
        .id_to_index
        .insert(r10.id.clone(), skip_reg.rows.len());
    skip_reg.rows.push(r10);
    let skip_toml = render_risks_toml(&skip_reg);
    let skip_err = parse_and_validate_bytes(
        skip_toml.as_bytes(),
        RISKS_PATH,
        Some(&root),
        &opts_with_prev,
    )
    .expect_err("skipping RISK-09 to add RISK-10 must fail");
    assert_eq!(skip_err.reason, HarnessReason::RiskSeriesBroken);
    assert_eq!(skip_err.row.as_deref(), Some("RISK-10"));
}

#[test]
fn printout_is_generated() {
    // 1. Committed repository `docs/delivery/risks.md` matches `registries/risks.toml` byte-for-byte.
    let real_root = workspace_root();
    check_printout_matches(
        &real_root,
        &LoadOptions {
            verify_gates: false,
            verify_beads: false,
            verify_controls: false,
            current_milestone: None,
            previous: None,
        },
    )
    .expect("committed docs/delivery/risks.md must match registries/risks.toml");

    // 2. Golden comparison on fixture workspace: generate, verify identical, catch hand-edit,
    //    and confirm registry edit updates printout deterministically.
    let root = seed_scratch_workspace("printout-golden", &fixture_risks_text());
    let reg = load_register(&root).expect("load fixture");
    let rendered1 = render_risks_markdown(&reg);
    let rendered2 = render_risks_markdown(&reg);
    assert_eq!(rendered1, rendered2, "printout must be D0 byte-identical");
    assert!(rendered1.contains("RISK-01"));
    assert!(rendered1.contains("RISK-08"));
    assert!(rendered1.contains("GATE-WS-01"));

    write_file(&root.join(RISKS_PRINTOUT_PATH), &rendered1);
    check_printout_matches(&root, &LoadOptions::default())
        .expect("freshly generated printout must match");

    // Hand-edit the printout only -> caught!
    write_file(
        &root.join(RISKS_PRINTOUT_PATH),
        &format!("{rendered1}\n<!-- hand edit -->\n"),
    );
    let drift_err = check_printout_matches(&root, &LoadOptions::default())
        .expect_err("hand-edited printout must be caught");
    assert!(drift_err.message.contains("differs"));

    // Edit registry and regenerate via CLI `printout --write`, then `printout --check` passes.
    let edited_toml = fixture_risks_text().replace(
        "Dirty or off-pin sibling trees make a receipt unrepeatable",
        "Dirty or off-pin sibling trees invalidate receipt repeatability",
    );
    write_file(&root.join(RISKS_PATH), &edited_toml);
    let mut out = Vec::new();
    let mut err = Vec::new();
    run_cli(
        &[
            "printout".to_owned(),
            "--write".to_owned(),
            "--root".to_owned(),
            root.to_string_lossy().into_owned(),
            "--json".to_owned(),
        ],
        &mut out,
        &mut err,
    )
    .expect("printout --write must succeed");
    let updated_md = fs::read_to_string(root.join(RISKS_PRINTOUT_PATH)).expect("read updated md");
    assert!(updated_md.contains("invalidate receipt repeatability"));
    assert_ne!(updated_md, rendered1);

    out.clear();
    err.clear();
    run_cli(
        &[
            "printout".to_owned(),
            "--check".to_owned(),
            "--root".to_owned(),
            root.to_string_lossy().into_owned(),
            "--json".to_owned(),
        ],
        &mut out,
        &mut err,
    )
    .expect("printout --check must pass after regeneration");
}
