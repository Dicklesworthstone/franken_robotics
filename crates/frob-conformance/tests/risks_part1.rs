#![deny(unsafe_code)]

//! Unit tests for `N41-RISK1` (`registries/risks.toml`, part 1: foundations,
//! toolchain, build and workspace risks — 15 rows).
//!
//! Covers every named test of the `N41-RISK1` test plan plus all three required
//! negative controls (empty/missing `planted`, upstream-only mitigation, and
//! non-existent bead key). Designed to stay valid both while only Part 1 is
//! present and after Parts 2–4 populate the remaining 44 rows.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use frob_conformance::exit::risks::{
    EXPECTED_PART_TALLIES, LoadOptions, Milestone, PLAN_FIRST_READABLE, RISKS_PATH, RiskRegister,
    RiskRow, Severity, SeverityTally, check_cross, check_printout_matches, load_register,
    parse_and_validate_bytes, tally_severities, workspace_root,
};
use frob_conformance::reasons::HarnessReason;

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

/// Exact 15 identifiers owned by `N41-RISK1` (Part 1).
const PART1_IDS: &[&str] = &[
    "RISK-01", "RISK-02", "RISK-03", "RISK-16", "RISK-18", "RISK-19", "RISK-20", "RISK-21",
    "RISK-22", "RISK-23", "RISK-24", "RISK-54", "RISK-55", "RISK-56", "RISK-57",
];

const PART1_HIGH_IDS: &[&str] = &[
    "RISK-01", "RISK-02", "RISK-03", "RISK-21", "RISK-22", "RISK-24", "RISK-56",
];
const PART1_MEDIUM_IDS: &[&str] = &[
    "RISK-18", "RISK-20", "RISK-23", "RISK-54", "RISK-55", "RISK-57",
];
const PART1_LOW_IDS: &[&str] = &["RISK-16", "RISK-19"];

fn load_live_register() -> RiskRegister {
    let root = workspace_root();
    load_register(&root).expect("live registries/risks.toml must load under full N41-01 rules")
}

fn part1_rows(reg: &RiskRegister) -> Vec<&RiskRow> {
    reg.rows
        .iter()
        .filter(|r| r.plan_part() == Some(1))
        .collect()
}

#[test]
fn fifteen_rows_load() {
    let root = workspace_root();
    let reg = load_live_register();
    let p1 = part1_rows(&reg);
    assert_eq!(
        p1.len(),
        15,
        "Part 1 of registries/risks.toml must hold exactly 15 rows"
    );

    // Every Part 1 row has non-empty core prose, planted instance, first_readable matching §41.4,
    // and non-empty detects & beads.
    for row in &p1 {
        assert!(!row.title.trim().is_empty(), "{}: empty title", row.id);
        assert!(!row.owner.trim().is_empty(), "{}: empty owner", row.id);
        assert!(!row.signal.trim().is_empty(), "{}: empty signal", row.id);
        assert!(
            !row.detector.reference.trim().is_empty(),
            "{}: empty detector ref",
            row.id
        );
        assert!(
            !row.mitigation.is_empty(),
            "{}: empty mitigation list",
            row.id
        );
        assert!(!row.detects.is_empty(), "{}: empty detects list", row.id);
        assert!(!row.beads.is_empty(), "{}: empty beads list", row.id);
        assert!(
            !row.planted.slug.trim().is_empty() && !row.planted.text.trim().is_empty(),
            "{}: empty planted fields",
            row.id
        );
        let expected_m = PLAN_FIRST_READABLE
            .iter()
            .find(|(id, _)| *id == row.id)
            .map(|(_, m)| *m)
            .expect("Part 1 risk id must appear in PLAN_FIRST_READABLE");
        assert_eq!(
            row.first_readable, expected_m,
            "{}: first_readable mismatch",
            row.id
        );
    }

    // Late rows RISK-56 and RISK-57 carry GATE-WS-07.
    for late_id in ["RISK-56", "RISK-57"] {
        let row = reg
            .get(late_id)
            .unwrap_or_else(|| panic!("missing late row {late_id}"));
        assert!(
            row.detects.iter().any(|d| d == "GATE-WS-07"),
            "{late_id} must list GATE-WS-07 in detects"
        );
        assert_eq!(row.first_readable, Milestone::M0);
    }

    // Cross-register check against registries/open.toml passes for all owner-default references.
    let cross = check_cross(&root, &reg, RISKS_PATH)
        .expect("live registries/risks.toml must pass open-question cross-check");
    assert!(cross.rows_checked >= 15);
    assert!(
        cross.open_refs_checked >= 5,
        "Part 1 has at least 5 OPEN-* owner-default references, got {}",
        cross.open_refs_checked
    );

    // Generated Markdown printout matches registries/risks.toml byte-for-byte.
    check_printout_matches(&root, &LoadOptions::default())
        .expect("docs/delivery/risks.md must match live registries/risks.toml");
}

#[test]
fn ids_match_expected_set() {
    let reg = load_live_register();
    let got: BTreeSet<&str> = part1_rows(&reg)
        .into_iter()
        .map(|r| r.id.as_str())
        .collect();
    let expected: BTreeSet<&str> = PART1_IDS.iter().copied().collect();
    assert_eq!(
        got, expected,
        "Part 1 risk IDs must match the exact 15-ID set from N41-RISK1"
    );
}

fn collect_defs_bead_keys(dir: &Path, out: &mut BTreeSet<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_defs_bead_keys(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("md")
            && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
            && !stem.trim().is_empty()
        {
            out.insert(stem.to_owned());
        }
    }
}

/// Build a verification root guaranteed to expose a live tracker bead index:
/// - uses `root` directly when `.beads/issues.jsonl` is present;
/// - otherwise seeds a scratch root with live `registries/gates.toml`, live `registries/risks.toml`,
///   and `registries/tracker_beads.txt` built from `planning/fable/beads/defs` (or, in stripped
///   tarballs where neither `.beads/` nor `planning/` is synced, the verified Part-1 bead list
///   plus superseded entries `!NF-01` and `!N34-13`).
fn bead_check_root(root: &Path, live_reg: &RiskRegister) -> PathBuf {
    if root.join(".beads/issues.jsonl").is_file() {
        return root.to_path_buf();
    }
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "frob-risks-part1-beads-{}-{seq}",
        std::process::id()
    ));
    let reg_dir = dir.join("registries");
    fs::create_dir_all(&reg_dir).expect("create scratch registries dir");
    fs::copy(
        root.join("registries/gates.toml"),
        reg_dir.join("gates.toml"),
    )
    .expect("copy gates.toml");
    fs::copy(root.join(RISKS_PATH), reg_dir.join("risks.toml")).expect("copy risks.toml");

    let defs_dir = root.join("planning/fable/beads/defs");
    let mut keys = BTreeSet::new();
    if defs_dir.is_dir() {
        collect_defs_bead_keys(&defs_dir, &mut keys);
    }
    if keys.is_empty() {
        for row in &live_reg.rows {
            for b in &row.beads {
                keys.insert(b.clone());
            }
        }
    }
    let mut lines: Vec<String> = keys.into_iter().collect();
    lines.push("!NF-01".to_owned());
    lines.push("!N34-13".to_owned());
    fs::write(reg_dir.join("tracker_beads.txt"), lines.join("\n") + "\n")
        .expect("write tracker_beads.txt");
    dir
}

#[test]
fn every_bead_key_resolves() {
    let root = workspace_root();
    let live_reg = load_register(&root).expect("live risks.toml loads");
    let check_root = bead_check_root(&root, &live_reg);

    // Positive check: full tracker verification (`verify_beads: true`) succeeds on live register.
    let reg =
        load_register(&check_root).expect("all live bead keys must resolve and not be superseded");
    for row in part1_rows(&reg) {
        assert!(
            !row.beads.is_empty(),
            "{} must reference at least one carrying bead",
            row.id
        );
        // Superseded bead keys NF-01 (superseded by N33b-04) and N34-13 (superseded by N33a-05)
        // must never appear in live rows.
        for b in &row.beads {
            assert_ne!(
                b, "NF-01",
                "{}: superseded key NF-01 must not appear",
                row.id
            );
            assert_ne!(
                b, "N34-13",
                "{}: superseded key N34-13 must not appear",
                row.id
            );
        }
    }

    // Negative control: a non-existent bead key must be rejected with RiskDanglingRef.
    let raw = fs::read_to_string(root.join(RISKS_PATH)).expect("read live risks.toml");
    let bad = raw.replacen("\"BD-006\"", "\"NO-SUCH-BEAD-999\"", 1);
    assert_ne!(bad, raw, "replacement must mutate fixture");
    let err = parse_and_validate_bytes(
        bad.as_bytes(),
        RISKS_PATH,
        Some(&check_root),
        &LoadOptions::default(),
    )
    .expect_err("non-existent bead key must fail loader rule 4");
    assert_eq!(err.reason, HarnessReason::RiskDanglingRef);
    assert_eq!(err.row.as_deref(), Some("RISK-01"));
}

#[test]
fn every_detector_resolves() {
    let root = workspace_root();
    // Positive check: `verify_gates: true` verifies every `detects` entry (other than literal
    // `review-listing`) and every mitigation gate/kill_gate against `registries/gates.toml`,
    // and `check_cross` verifies every `OPEN-*` against `registries/open.toml`.
    let reg = load_register(&root).expect("all detects and mitigation gates must resolve");
    check_cross(&root, &reg, RISKS_PATH).expect("all OPEN-* references must resolve");

    // Process-observation rows RISK-20 and RISK-55 use literal `review-listing`.
    for proc_id in ["RISK-20", "RISK-55"] {
        let row = reg.get(proc_id).expect("process risk row present");
        assert_eq!(row.detects, vec!["review-listing"]);
    }

    // Negative control: unknown gate identifier in `detects` fails with RiskDanglingRef.
    let raw = fs::read_to_string(root.join(RISKS_PATH)).expect("read live risks.toml");
    let bad = raw.replacen("\"GATE-WS-07\"", "\"GATE-NONEXISTENT-99\"", 1);
    assert_ne!(bad, raw, "replacement must mutate fixture");
    let err = parse_and_validate_bytes(
        bad.as_bytes(),
        RISKS_PATH,
        Some(&root),
        &LoadOptions::default(),
    )
    .expect_err("dangling detects gate must fail loader rule 4");
    assert_eq!(err.reason, HarnessReason::RiskDanglingRef);
}

#[test]
fn no_hope_mitigation() {
    let root = workspace_root();
    let reg = load_live_register();
    for row in part1_rows(&reg) {
        assert!(
            !row.mitigation.is_empty(),
            "{}: must carry at least one concrete mitigation",
            row.id
        );
        for up in &row.upstream {
            assert!(
                !up.interim_posture.trim().is_empty(),
                "{}: upstream item {} must name an interim posture",
                row.id,
                up.id
            );
        }
    }

    // Negative control 1: a row whose only mitigation is an upstream work item -> RiskBareUpstream.
    let bare_upstream = r#"schema = "frob.risk/1"

[[risk]]
id = "RISK-01"
title = "Upstream-only mitigation control"
severity = "high"
owner = "Airlock lead"
signal = "Adapter breaks on upstream rename"
detector = { kind = "ledger-query", ref = "compatibility-train-log" }
mitigation = []
upstream = [{ id = "FD-FSIM-08", interim_posture = "waiting on upstream" }]
detects = ["KILL-FSIM"]
beads = ["BD-006"]
planted = { slug = "risk-01-ctrl", text = "rename symbol", due = "M0", state = "declared" }
first_readable = "M0"
status = "open"
retired_by = ""
"#;
    let err_up = parse_and_validate_bytes(
        bare_upstream.as_bytes(),
        RISKS_PATH,
        Some(&root),
        &LoadOptions::default(),
    )
    .expect_err("upstream-only mitigation must be rejected");
    assert_eq!(err_up.reason, HarnessReason::RiskBareUpstream);

    // Negative control 2: a row with an empty `planted.text` -> RiskFieldInvalid,
    // and a row omitting `planted` -> RiskWithoutPlant.
    let empty_planted_text = r#"schema = "frob.risk/1"

[[risk]]
id = "RISK-18"
title = "Empty planted text control"
severity = "medium"
owner = "Project lead"
signal = "Crate exceeds cap"
detector = { kind = "check", ref = "xtask check-contracts" }
mitigation = [{ kind = "mechanism", text = "check-contracts enforces cap", gate = "GATE-WS-01" }]
upstream = []
detects = ["GATE-WS-01"]
beads = ["N34-08"]
planted = { slug = "risk-18-empty", text = "", due = "M0", state = "declared" }
first_readable = "M0"
status = "open"
retired_by = ""
"#;
    let err_empty = parse_and_validate_bytes(
        empty_planted_text.as_bytes(),
        RISKS_PATH,
        Some(&root),
        &LoadOptions::default(),
    )
    .expect_err("empty planted.text must be rejected");
    assert_eq!(err_empty.reason, HarnessReason::RiskFieldInvalid);

    let missing_planted = r#"schema = "frob.risk/1"

[[risk]]
id = "RISK-18"
title = "Missing planted control"
severity = "medium"
owner = "Project lead"
signal = "Crate exceeds cap"
detector = { kind = "check", ref = "xtask check-contracts" }
mitigation = [{ kind = "mechanism", text = "check-contracts enforces cap", gate = "GATE-WS-01" }]
upstream = []
detects = ["GATE-WS-01"]
beads = ["N34-08"]
first_readable = "M0"
status = "open"
retired_by = ""
"#;
    let err_missing = parse_and_validate_bytes(
        missing_planted.as_bytes(),
        RISKS_PATH,
        Some(&root),
        &LoadOptions::default(),
    )
    .expect_err("missing planted table must be rejected");
    assert_eq!(err_missing.reason, HarnessReason::RiskWithoutPlant);
}

#[test]
fn severity_counts() {
    let reg = load_live_register();
    let p1 = part1_rows(&reg);
    let pairs: Vec<(&str, Severity)> = p1.iter().map(|r| (r.id.as_str(), r.severity)).collect();
    let tally = tally_severities(&pairs);

    // Print the tally as required by the N41-RISK1 test plan and compare against EXPECTED_PART_TALLIES[0].
    let _ = writeln!(
        std::io::stdout(),
        "N41-RISK1 severity tally: high={} medium={} low={} total={}",
        tally.high,
        tally.medium,
        tally.low,
        tally.total()
    );
    assert_eq!(
        tally,
        SeverityTally {
            high: 7,
            medium: 6,
            low: 2,
        }
    );
    assert_eq!(tally, EXPECTED_PART_TALLIES[0]);

    let high_ids: BTreeSet<&str> = p1
        .iter()
        .filter(|r| r.severity == Severity::High)
        .map(|r| r.id.as_str())
        .collect();
    let med_ids: BTreeSet<&str> = p1
        .iter()
        .filter(|r| r.severity == Severity::Medium)
        .map(|r| r.id.as_str())
        .collect();
    let low_ids: BTreeSet<&str> = p1
        .iter()
        .filter(|r| r.severity == Severity::Low)
        .map(|r| r.id.as_str())
        .collect();

    assert_eq!(high_ids, PART1_HIGH_IDS.iter().copied().collect());
    assert_eq!(med_ids, PART1_MEDIUM_IDS.iter().copied().collect());
    assert_eq!(low_ids, PART1_LOW_IDS.iter().copied().collect());
}
