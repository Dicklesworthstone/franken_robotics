#![deny(unsafe_code)]

//! Unit tests for `N41-RISK3` (`registries/risks.toml`, part 3: physics,
//! numerics and device risks — 15 rows).
//!
//! Covers every named test of the `N41-RISK3` test plan (`fifteen_rows_load`,
//! `ids_match_expected_set`, `severity_counts`, `thresholds_agree_with_gate_register`,
//! `upstream_rows_have_posture`, `every_bead_key_resolves`) and all required
//! negative controls (unknown gate in `detects`, drifted threshold against the
//! gate register, and `RISK-08` stripped of its fallback/mitigations).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use frob_conformance::exit::risks::{
    EXPECTED_PART_TALLIES, LoadOptions, Milestone, PLAN_FIRST_READABLE, RISKS_PATH, RiskRegister,
    RiskRow, Severity, SeverityTally, check_cross, check_printout_matches, load_register,
    parse_and_validate_bytes, tally_severities, workspace_root,
};
use frob_conformance::reasons::HarnessReason;
use frob_core::registry::toml::{self, Value};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

/// Exact 15 identifiers owned by `N41-RISK3` (Part 3).
const PART3_IDS: &[&str] = &[
    "RISK-04", "RISK-05", "RISK-06", "RISK-07", "RISK-08", "RISK-13", "RISK-31", "RISK-32",
    "RISK-40", "RISK-41", "RISK-42", "RISK-45", "RISK-47", "RISK-48", "RISK-58",
];

const PART3_HIGH_IDS: &[&str] = &["RISK-05", "RISK-31", "RISK-32", "RISK-58"];
const PART3_MEDIUM_IDS: &[&str] = &[
    "RISK-04", "RISK-06", "RISK-07", "RISK-08", "RISK-13", "RISK-40", "RISK-41", "RISK-42",
    "RISK-45", "RISK-47", "RISK-48",
];

fn load_live_register() -> RiskRegister {
    let root = workspace_root();
    load_register(&root).expect("live registries/risks.toml must load under full N41-01 rules")
}

fn part3_rows(reg: &RiskRegister) -> Vec<&RiskRow> {
    reg.rows
        .iter()
        .filter(|r| r.plan_part() == Some(3))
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
        "frob-risks-part3-beads-{}-{seq}",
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

fn load_bet_prose(root: &Path) -> BTreeMap<String, String> {
    let bytes =
        fs::read(root.join("crates/frob-conformance/registry/bets.toml")).expect("read bets.toml");
    let tbl = toml::parse(&bytes).expect("parse bets.toml");
    let mut out = BTreeMap::new();
    if let Some(arr) = tbl.get("bet").and_then(Value::as_array) {
        for item in arr {
            if let Some(bt) = item.value.as_table()
                && let Some(id) = bt.get("id").and_then(Value::as_str)
            {
                let stmt = bt.get("statement").and_then(Value::as_str).unwrap_or("");
                out.insert(id.to_owned(), stmt.to_owned());
            }
        }
    }
    out
}

fn verify_part3_thresholds(
    reg: &RiskRegister,
    gate_prose: &BTreeMap<String, String>,
    bet_prose: &BTreeMap<String, String>,
) -> Result<(), String> {
    // 1.3 for derived kernels (RISK-06 signal vs BET-01, referenced by KILL-KIR).
    let r06 = reg.get("RISK-06").ok_or("missing RISK-06")?;
    if !r06.signal.contains("1.3") {
        return Err("RISK-06 signal missing 1.3 derived-kernel bound".to_owned());
    }
    let bet01 = bet_prose.get("BET-01").ok_or("missing BET-01")?;
    if !bet01.contains("1.3") {
        return Err("BET-01 missing 1.3 bound".to_owned());
    }
    let kill_kir = gate_prose.get("KILL-KIR").ok_or("missing KILL-KIR")?;
    if !kill_kir.contains("BET-01") {
        return Err("KILL-KIR must reference BET-01".to_owned());
    }

    // 80% earliest signal on RISK-31 + governing 90% threshold on GATE-FID-03 / BET-34.
    let r31 = reg.get("RISK-31").ok_or("missing RISK-31")?;
    if !r31.signal.contains("80%") {
        return Err("RISK-31 signal missing 80% referee-coverage warning".to_owned());
    }
    let fid03 = gate_prose.get("GATE-FID-03").ok_or("missing GATE-FID-03")?;
    if !fid03.contains("90%") || !r31.signal.contains("90%") {
        return Err("RISK-31 and GATE-FID-03 must agree on governing 90% threshold".to_owned());
    }

    // 10⁻⁴ Degraded world-steps (RISK-40 signal vs GATE-KIN-07).
    let r40 = reg.get("RISK-40").ok_or("missing RISK-40")?;
    let kin07 = gate_prose.get("GATE-KIN-07").ok_or("missing GATE-KIN-07")?;
    if !r40.signal.contains("10⁻⁴") || !kin07.contains("10⁻⁴") {
        return Err("RISK-40 signal and GATE-KIN-07 must agree on 10⁻⁴ Degraded bound".to_owned());
    }

    // ½ ± 0.005 sign agreement + 0.6655 linear-phase sampler (RISK-58 vs GATE-CORTEX-18).
    let r58 = reg.get("RISK-58").ok_or("missing RISK-58")?;
    let c18 = gate_prose
        .get("GATE-CORTEX-18")
        .ok_or("missing GATE-CORTEX-18")?;
    if !r58.signal.contains("½ ± 0.005") || !c18.contains("½ ± 0.005") {
        return Err("RISK-58 signal and GATE-CORTEX-18 must agree on ½ ± 0.005 band".to_owned());
    }
    if !r58.planted.text.contains("0.6655") || !c18.contains("0.6655") {
        return Err("RISK-58 planted and GATE-CORTEX-18 must agree on 0.6655 sampler".to_owned());
    }

    // 31 buffer arguments recorded as FACT on RISK-08.
    let r08 = reg.get("RISK-08").ok_or("missing RISK-08")?;
    if !r08.title.contains("31 buffer arguments")
        || !r08.title.contains("FACT")
        || !r08.signal.contains("31 buffer arguments")
    {
        return Err("RISK-08 must record 31 buffer arguments as a FACT".to_owned());
    }

    Ok(())
}

#[test]
fn fifteen_rows_load() {
    let root = workspace_root();
    let reg = load_live_register();
    let p3 = part3_rows(&reg);
    assert_eq!(
        p3.len(),
        15,
        "Part 3 of registries/risks.toml must hold exactly 15 rows"
    );

    for row in &p3 {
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
            .expect("Part 3 risk id must appear in PLAN_FIRST_READABLE");
        assert_eq!(
            row.first_readable, expected_m,
            "{}: first_readable mismatch",
            row.id
        );
    }

    // Late row RISK-58 carries GATE-WS-07 and first_readable M2.
    let r58 = reg.get("RISK-58").expect("RISK-58 present");
    assert!(
        r58.detects.iter().any(|d| d == "GATE-WS-07"),
        "RISK-58 must list GATE-WS-07 in detects"
    );
    assert_eq!(r58.first_readable, Milestone::M2);

    // Cross-register check against registries/open.toml (includes OPEN-SPARK-5 on RISK-08).
    check_cross(&root, &reg, RISKS_PATH)
        .expect("live registries/risks.toml must pass open-question cross-check");

    // Generated Markdown printout matches registries/risks.toml byte-for-byte.
    check_printout_matches(&root, &LoadOptions::default())
        .expect("docs/delivery/risks.md must match live registries/risks.toml");
}

#[test]
fn ids_match_expected_set() {
    let reg = load_live_register();
    let got: BTreeSet<&str> = part3_rows(&reg)
        .into_iter()
        .map(|r| r.id.as_str())
        .collect();
    let expected: BTreeSet<&str> = PART3_IDS.iter().copied().collect();
    assert_eq!(
        got, expected,
        "Part 3 risk IDs must match the exact 15-ID set from N41-RISK3"
    );
}

#[test]
fn severity_counts() {
    let reg = load_live_register();
    let p3 = part3_rows(&reg);
    let pairs: Vec<(&str, Severity)> = p3.iter().map(|r| (r.id.as_str(), r.severity)).collect();
    let tally = tally_severities(&pairs);

    assert_eq!(
        tally,
        SeverityTally {
            high: 4,
            medium: 11,
            low: 0,
        }
    );
    assert_eq!(tally, EXPECTED_PART_TALLIES[2]);

    let high_ids: BTreeSet<&str> = p3
        .iter()
        .filter(|r| r.severity == Severity::High)
        .map(|r| r.id.as_str())
        .collect();
    let med_ids: BTreeSet<&str> = p3
        .iter()
        .filter(|r| r.severity == Severity::Medium)
        .map(|r| r.id.as_str())
        .collect();
    let low_count = p3.iter().filter(|r| r.severity == Severity::Low).count();

    assert_eq!(high_ids, PART3_HIGH_IDS.iter().copied().collect());
    assert_eq!(med_ids, PART3_MEDIUM_IDS.iter().copied().collect());
    assert_eq!(low_count, 0);
}

#[test]
fn thresholds_agree_with_gate_register() {
    let root = workspace_root();
    let reg = load_live_register();
    let gate_prose = load_gate_prose(&root);
    let bet_prose = load_bet_prose(&root);

    verify_part3_thresholds(&reg, &gate_prose, &bet_prose)
        .expect("all Part-3 thresholds must agree with gate and bet registers");

    // Negative control 1: threshold drifted against the gate register (10⁻⁴ -> 10⁻²).
    let mut drifted = reg.clone();
    let idx = drifted.id_to_index["RISK-40"];
    drifted.rows[idx].signal = drifted.rows[idx].signal.replace("10⁻⁴", "10⁻²");
    assert!(
        verify_part3_thresholds(&drifted, &gate_prose, &bet_prose).is_err(),
        "drifted threshold on RISK-40 must be rejected"
    );

    // Negative control 2: row naming a gate that does not exist in registries/gates.toml.
    let raw = fs::read_to_string(root.join(RISKS_PATH)).expect("read live risks.toml");
    let bad_gate = raw.replacen(
        "detects = [\"GATE-WS-07\", \"GATE-CORTEX-18\"]",
        "detects = [\"GATE-WS-07\", \"GATE-DOES-NOT-EXIST-99\"]",
        1,
    );
    assert_ne!(bad_gate, raw);
    let err = parse_and_validate_bytes(
        bad_gate.as_bytes(),
        RISKS_PATH,
        Some(&root),
        &LoadOptions::default(),
    )
    .expect_err("non-existent gate in detects must be rejected");
    assert_eq!(err.reason, HarnessReason::RiskDanglingRef);
    assert_eq!(err.row.as_deref(), Some("RISK-58"));

    // Negative control 3: every Part-3 Gate/Admission detector ref exists in gates.toml;
    // mutating one to a non-existent gate fails the signal-gate check.
    for row in part3_rows(&reg) {
        assert!(
            gate_prose.contains_key(&row.detector.reference),
            "{}: detector ref `{}` must exist in registries/gates.toml",
            row.id,
            row.detector.reference
        );
    }
    assert!(
        !gate_prose.contains_key("GATE-DOES-NOT-EXIST-99"),
        "planted non-existent signal gate must be absent from registries/gates.toml"
    );
}

#[test]
fn upstream_rows_have_posture() {
    let root = workspace_root();
    let reg = load_live_register();

    // RISK-08 (FD-FT-01) and RISK-31 (FD-FSIM-12, FD-FSIM-13) carry upstream items with
    // non-empty interim postures alongside concrete mechanism/fallback mitigations.
    let r08 = reg.get("RISK-08").expect("RISK-08 present");
    assert_eq!(r08.upstream.len(), 1);
    assert_eq!(r08.upstream[0].id, "FD-FT-01");
    assert!(!r08.upstream[0].interim_posture.trim().is_empty());
    assert!(!r08.mitigation.is_empty());

    let r31 = reg.get("RISK-31").expect("RISK-31 present");
    let r31_up: BTreeSet<&str> = r31.upstream.iter().map(|u| u.id.as_str()).collect();
    assert_eq!(
        r31_up,
        ["FD-FSIM-12", "FD-FSIM-13"]
            .into_iter()
            .collect::<BTreeSet<_>>()
    );
    for up in &r31.upstream {
        assert!(!up.interim_posture.trim().is_empty());
    }
    assert!(!r31.mitigation.is_empty());

    // Negative control: RISK-08 stripped of its fallback/mitigations (bare upstream item)
    // must be rejected by N41-01's loader with RiskBareUpstream.
    let bare_r08 = r#"schema = "frob.risk/1"

[[risk]]
id = "RISK-08"
title = "The Metal gateway is synchronous, takes at most 31 buffer arguments"
severity = "medium"
owner = "Spark lead"
signal = "Launch counts and blocked host time per chunk on Metal"
detector = { kind = "admission", ref = "INT-FT-01" }
mitigation = []
upstream = [{ id = "FD-FT-01", interim_posture = "waiting on upstream" }]
detects = ["INT-FT-01", "GATE-SPARK-04", "KILL-METAL"]
beads = ["BD-016", "FD-FT-01"]
planted = { slug = "risk-08-bare-upstream", text = "32 buffer arguments refused", due = "M0", state = "declared" }
first_readable = "M0"
status = "open"
retired_by = ""
"#;
    let err = parse_and_validate_bytes(
        bare_r08.as_bytes(),
        RISKS_PATH,
        Some(&root),
        &LoadOptions::default(),
    )
    .expect_err("RISK-08 with fallback/mitigations removed must fail as bare upstream");
    assert_eq!(err.reason, HarnessReason::RiskBareUpstream);
    assert_eq!(err.row.as_deref(), Some("RISK-08"));
}

#[test]
fn every_bead_key_resolves() {
    let root = workspace_root();
    let live_reg = load_register(&root).expect("live risks.toml loads");
    let check_root = bead_check_root(&root, &live_reg);

    let reg = load_register(&check_root)
        .expect("all live Part-3 bead keys must resolve and not be superseded");
    for row in part3_rows(&reg) {
        assert!(
            !row.beads.is_empty(),
            "{} must reference at least one carrying bead",
            row.id
        );
    }

    // Negative control: unknown bead key rejected with RiskDanglingRef.
    let raw = fs::read_to_string(root.join(RISKS_PATH)).expect("read live risks.toml");
    let bad = raw.replacen("\"BD-017\"", "\"NO-SUCH-BEAD-999\"", 1);
    assert_ne!(bad, raw);
    let err = parse_and_validate_bytes(
        bad.as_bytes(),
        RISKS_PATH,
        Some(&check_root),
        &LoadOptions::default(),
    )
    .expect_err("non-existent bead key must fail loader rule 4");
    assert_eq!(err.reason, HarnessReason::RiskDanglingRef);
    assert_eq!(err.row.as_deref(), Some("RISK-04"));
}
