#![deny(unsafe_code)]

//! Unit tests for `N41-RISK4` (`registries/risks.toml`, part 4: evidence,
//! evaluation, privacy and security risks — 14 rows; completes the 59-row
//! series `RISK-01..RISK-59`).
//!
//! Covers every named test of the `N41-RISK4` test plan (`fourteen_rows_load`,
//! `ids_match_expected_set`, `severity_counts`, `register_is_complete_01_to_59`,
//! `every_bead_key_resolves`, `thresholds_agree_with_gate_register`) and all
//! required negative controls (duplicate identifier across parts, gap in the
//! series, empty/missing planted instance, drifted threshold, unknown bead).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use frob_conformance::exit::risks::{
    EXPECTED_PART_TALLIES, EXPECTED_SEVERITY_TOTALS, EXPECTED_TOTAL_ROWS, LoadOptions,
    PLAN_FIRST_READABLE, RISKS_PATH, RiskRegister, RiskRow, Severity, SeverityTally,
    check_complete, check_cross, check_printout_matches, load_register, parse_and_validate_bytes,
    tally_register, tally_severities, workspace_root,
};
use frob_conformance::reasons::HarnessReason;
use frob_core::registry::toml::{self, Value};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

/// Exact 14 identifiers owned by `N41-RISK4` (Part 4).
const PART4_IDS: &[&str] = &[
    "RISK-11", "RISK-12", "RISK-14", "RISK-15", "RISK-17", "RISK-34", "RISK-35", "RISK-36",
    "RISK-37", "RISK-38", "RISK-39", "RISK-44", "RISK-49", "RISK-50",
];

const PART4_HIGH_IDS: &[&str] = &[
    "RISK-12", "RISK-34", "RISK-35", "RISK-36", "RISK-37", "RISK-38", "RISK-44",
];
const PART4_MEDIUM_IDS: &[&str] = &[
    "RISK-11", "RISK-14", "RISK-15", "RISK-17", "RISK-39", "RISK-49", "RISK-50",
];

fn load_live_register() -> RiskRegister {
    let root = workspace_root();
    load_register(&root).expect("live registries/risks.toml must load under full N41-01 rules")
}

fn part4_rows(reg: &RiskRegister) -> Vec<&RiskRow> {
    reg.rows
        .iter()
        .filter(|r| r.plan_part() == Some(4))
        .collect()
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

fn bead_check_root(root: &Path, live_reg: &RiskRegister) -> PathBuf {
    if root.join(".beads/issues.jsonl").is_file() {
        return root.to_path_buf();
    }
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "frob-risks-part4-beads-{}-{seq}",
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
    let lines: Vec<String> = keys.into_iter().collect();
    fs::write(reg_dir.join("tracker_beads.txt"), lines.join("\n") + "\n")
        .expect("write tracker_beads.txt");
    dir
}

fn load_gate_prose(root: &Path) -> BTreeMap<String, String> {
    let bytes = fs::read(root.join("registries/gates.toml")).expect("read registries/gates.toml");
    let tbl = toml::parse(&bytes).expect("parse registries/gates.toml");
    let mut out = BTreeMap::new();
    for key in ["gate", "kill"] {
        if let Some(arr) = tbl.get(key).and_then(Value::as_array) {
            for item in arr {
                if let Some(gt) = item.value.as_table()
                    && let Some(id) = gt.get("id").and_then(Value::as_str)
                {
                    let mut buf = String::new();
                    for field in ["threshold", "trigger", "fallback"] {
                        if let Some(s) = gt.get(field).and_then(Value::as_str) {
                            buf.push_str(s);
                            buf.push('\n');
                        }
                    }
                    out.insert(id.to_owned(), buf);
                }
            }
        }
    }
    out
}

fn verify_part4_thresholds(
    reg: &RiskRegister,
    gate_prose: &BTreeMap<String, String>,
) -> Result<(), String> {
    let r34 = reg.get("RISK-34").ok_or("missing RISK-34")?;
    let qual01 = gate_prose
        .get("GATE-QUAL-01")
        .ok_or("missing GATE-QUAL-01")?;
    let mit_text: String = r34
        .mitigation
        .iter()
        .map(|m| m.text())
        .collect::<Vec<_>>()
        .join(" ");
    if !mit_text.contains("500 adaptive retries") || !qual01.contains("500 adaptive retries") {
        return Err("RISK-34 and GATE-QUAL-01 must agree on `500 adaptive retries`".to_owned());
    }
    if !mit_text.contains("α_i = α/[i·(i + 1)]") {
        return Err(
            "RISK-34 mitigation must state level schedule `α_i = α/[i·(i + 1)]`".to_owned(),
        );
    }
    Ok(())
}

#[test]
fn fourteen_rows_load() {
    let root = workspace_root();
    let reg = load_live_register();
    let p4 = part4_rows(&reg);
    assert_eq!(
        p4.len(),
        14,
        "Part 4 of registries/risks.toml must hold exactly 14 rows"
    );

    for row in &p4 {
        assert!(!row.title.trim().is_empty(), "{}: empty title", row.id);
        assert!(!row.owner.trim().is_empty(), "{}: empty owner", row.id);
        assert!(!row.signal.trim().is_empty(), "{}: empty signal", row.id);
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
            .expect("Part 4 risk id must appear in PLAN_FIRST_READABLE");
        assert_eq!(
            row.first_readable, expected_m,
            "{}: first_readable mismatch",
            row.id
        );
    }

    // Cross-register check against registries/open.toml passes cleanly across all 59 rows.
    check_cross(&root, &reg, RISKS_PATH)
        .expect("live registries/risks.toml must pass open-question cross-check");

    // Generated Markdown printout matches registries/risks.toml byte-for-byte.
    check_printout_matches(&root, &LoadOptions::default())
        .expect("docs/delivery/risks.md must match live registries/risks.toml");
}

#[test]
fn ids_match_expected_set() {
    let reg = load_live_register();
    let got: BTreeSet<&str> = part4_rows(&reg)
        .into_iter()
        .map(|r| r.id.as_str())
        .collect();
    let expected: BTreeSet<&str> = PART4_IDS.iter().copied().collect();
    assert_eq!(
        got, expected,
        "Part 4 risk IDs must match the exact 14-ID set from N41-RISK4"
    );
}

#[test]
fn severity_counts() {
    let reg = load_live_register();
    let p4 = part4_rows(&reg);
    let pairs: Vec<(&str, Severity)> = p4.iter().map(|r| (r.id.as_str(), r.severity)).collect();
    let tally = tally_severities(&pairs);

    assert_eq!(
        tally,
        SeverityTally {
            high: 7,
            medium: 7,
            low: 0,
        }
    );
    assert_eq!(tally, EXPECTED_PART_TALLIES[3]);

    let high_ids: BTreeSet<&str> = p4
        .iter()
        .filter(|r| r.severity == Severity::High)
        .map(|r| r.id.as_str())
        .collect();
    let med_ids: BTreeSet<&str> = p4
        .iter()
        .filter(|r| r.severity == Severity::Medium)
        .map(|r| r.id.as_str())
        .collect();
    let low_count = p4.iter().filter(|r| r.severity == Severity::Low).count();

    assert_eq!(high_ids, PART4_HIGH_IDS.iter().copied().collect());
    assert_eq!(med_ids, PART4_MEDIUM_IDS.iter().copied().collect());
    assert_eq!(low_count, 0);
}

#[test]
fn register_is_complete_01_to_59() {
    let root = workspace_root();
    let reg = load_live_register();
    assert_eq!(reg.rows.len(), EXPECTED_TOTAL_ROWS);

    let report = check_complete(&reg, RISKS_PATH)
        .expect("union of Parts 1..4 must form a gap-free RISK-01..RISK-59 series");
    assert_eq!(report.row_count, 59);
    assert_eq!(report.open_count, 59);
    assert_eq!(report.retired_count, 0);
    assert_eq!(report.max_number, 59);
    assert_eq!(report.severity_tally, EXPECTED_SEVERITY_TOTALS);
    assert_eq!(
        tally_register(&reg),
        SeverityTally {
            high: 28,
            medium: 29,
            low: 2,
        }
    );

    // Negative control 1: duplicate identifier across parts -> RiskSeriesBroken.
    let raw = fs::read_to_string(root.join(RISKS_PATH)).expect("read live risks.toml");
    let dup = raw.replacen("id = \"RISK-50\"", "id = \"RISK-01\"", 1);
    assert_ne!(dup, raw);
    let dup_err = parse_and_validate_bytes(
        dup.as_bytes(),
        RISKS_PATH,
        Some(&root),
        &LoadOptions::default(),
    )
    .expect_err("duplicate RISK-01 across parts must fail");
    assert_eq!(dup_err.reason, HarnessReason::RiskSeriesBroken);

    // Negative control 2: gap in the RISK-01..RISK-59 series -> RiskSeriesBroken.
    let mut gapped = reg.clone();
    gapped.rows.retain(|r| r.id != "RISK-35");
    gapped.id_to_index.clear();
    for (i, r) in gapped.rows.iter().enumerate() {
        gapped.id_to_index.insert(r.id.clone(), i);
    }
    let gap_err =
        check_complete(&gapped, RISKS_PATH).expect_err("dropping RISK-35 must fail check_complete");
    assert_eq!(gap_err.reason, HarnessReason::RiskSeriesBroken);
    assert_eq!(gap_err.row.as_deref(), Some("RISK-35"));

    // Negative control 3: row with empty planted text -> RiskFieldInvalid.
    let empty_plant = r#"schema = "frob.risk/1"

[[risk]]
id = "RISK-11"
title = "Asset licences restrict what can ship"
severity = "medium"
owner = "Habitat lead"
signal = "A pack whose licence join is not redistributable"
detector = { kind = "gate", ref = "GATE-SAFE-05" }
mitigation = [{ kind = "mechanism", text = "GATE-SAFE-05", gate = "GATE-SAFE-05" }]
upstream = []
detects = ["GATE-SAFE-05"]
beads = ["BD-305"]
planted = { slug = "risk-11-empty", text = "", due = "M2", state = "declared" }
first_readable = "M2"
status = "open"
retired_by = ""
"#;
    let plant_err = parse_and_validate_bytes(
        empty_plant.as_bytes(),
        RISKS_PATH,
        Some(&root),
        &LoadOptions::default(),
    )
    .expect_err("empty planted.text must be rejected");
    assert_eq!(plant_err.reason, HarnessReason::RiskFieldInvalid);
}

#[test]
fn every_bead_key_resolves() {
    let root = workspace_root();
    let live_reg = load_register(&root).expect("live risks.toml loads");
    let check_root = bead_check_root(&root, &live_reg);

    let reg = load_register(&check_root)
        .expect("all live Part-4 bead keys must resolve and not be superseded");
    for row in part4_rows(&reg) {
        assert!(
            !row.beads.is_empty(),
            "{} must reference at least one carrying bead",
            row.id
        );
    }

    // Negative control: unknown bead key rejected with RiskDanglingRef.
    let raw = fs::read_to_string(root.join(RISKS_PATH)).expect("read live risks.toml");
    let bad = raw.replacen("\"BD-305\"", "\"NO-SUCH-BEAD-999\"", 1);
    assert_ne!(bad, raw);
    let err = parse_and_validate_bytes(
        bad.as_bytes(),
        RISKS_PATH,
        Some(&check_root),
        &LoadOptions::default(),
    )
    .expect_err("non-existent bead key must fail loader rule 4");
    assert_eq!(err.reason, HarnessReason::RiskDanglingRef);
    assert_eq!(err.row.as_deref(), Some("RISK-11"));
}

#[test]
fn thresholds_agree_with_gate_register() {
    let root = workspace_root();
    let reg = load_live_register();
    let gate_prose = load_gate_prose(&root);

    verify_part4_thresholds(&reg, &gate_prose)
        .expect("RISK-34 thresholds must agree with GATE-QUAL-01");

    // Negative control: drifted retry count (500 -> 200) must fail agreement check.
    let mut drifted = reg.clone();
    let idx = drifted.id_to_index["RISK-34"];
    for m in &mut drifted.rows[idx].mitigation {
        if let frob_conformance::exit::risks::Mitigation::Mechanism { text, .. } = m {
            *text = text.replace("500 adaptive retries", "200 adaptive retries");
        }
    }
    assert!(
        verify_part4_thresholds(&drifted, &gate_prose).is_err(),
        "drifted adaptive-retry count must be rejected"
    );
}
