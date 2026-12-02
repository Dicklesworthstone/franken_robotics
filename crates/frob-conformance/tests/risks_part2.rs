#![deny(unsafe_code)]

//! Unit tests for `N41-RISK2` (`registries/risks.toml`, part 2: thesis,
//! ten-fold and program risks — 15 rows).
//!
//! Covers every named test of the `N41-RISK2` test plan (`fifteen_rows_load`,
//! `ids_match_expected_set`, `owner_rows_cite_open_questions`, `severity_counts`,
//! `every_bead_key_resolves`), the known-answer threshold agreement against
//! `registries/gates.toml`, and both required negative controls (drifted
//! threshold against the gate register; owner row with no open question).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use frob_conformance::exit::risks::{
    EXPECTED_PART_TALLIES, LoadOptions, Milestone, Mitigation, PLAN_FIRST_READABLE, RISKS_PATH,
    RiskRegister, RiskRow, Severity, SeverityTally, check_cross, check_printout_matches,
    load_register, parse_and_validate_bytes, tally_severities, workspace_root,
};
use frob_conformance::reasons::HarnessReason;
use frob_core::registry::toml::{self, Value};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

/// Exact 15 identifiers owned by `N41-RISK2` (Part 2).
const PART2_IDS: &[&str] = &[
    "RISK-09", "RISK-10", "RISK-25", "RISK-26", "RISK-27", "RISK-28", "RISK-29", "RISK-30",
    "RISK-33", "RISK-43", "RISK-46", "RISK-51", "RISK-52", "RISK-53", "RISK-59",
];

const PART2_HIGH_IDS: &[&str] = &[
    "RISK-10", "RISK-25", "RISK-26", "RISK-27", "RISK-28", "RISK-30", "RISK-33", "RISK-51",
    "RISK-53", "RISK-59",
];
const PART2_MEDIUM_IDS: &[&str] = &["RISK-09", "RISK-29", "RISK-43", "RISK-46", "RISK-52"];

fn load_live_register() -> RiskRegister {
    let root = workspace_root();
    load_register(&root).expect("live registries/risks.toml must load under full N41-01 rules")
}

fn part2_rows(reg: &RiskRegister) -> Vec<&RiskRow> {
    reg.rows
        .iter()
        .filter(|r| r.plan_part() == Some(2))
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
        "frob-risks-part2-beads-{}-{seq}",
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
    lines.push("!N00-07".to_owned());
    fs::write(reg_dir.join("tracker_beads.txt"), lines.join("\n") + "\n")
        .expect("write tracker_beads.txt");
    dir
}

/// Concatenate prose fields of a gate/kill table in `registries/gates.toml` (`threshold`, `trigger`, `fallback`).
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

fn row_prose(row: &RiskRow) -> String {
    let mut s = format!("{} {} {}", row.title, row.signal, row.planted.text);
    for m in &row.mitigation {
        s.push(' ');
        s.push_str(m.text());
    }
    s
}

/// Check that every `Owner`-owned Part-2 row cites an open question (or `registries/open.toml` for RISK-53).
fn verify_owner_open_citations(row: &RiskRow) -> Result<(), String> {
    if row.owner != "Owner" {
        return Ok(());
    }
    let cited_opens: BTreeSet<&str> = row
        .mitigation
        .iter()
        .filter_map(|m| match m {
            Mitigation::OwnerDefault { open, .. } => Some(open.as_str()),
            _ => None,
        })
        .collect();
    let prose = row_prose(row);
    let cites_register =
        prose.contains("registries/open.toml") || row.detector.reference == "registries/open.toml";
    if cited_opens.is_empty() && !cites_register {
        return Err(format!(
            "Owner row `{}` cites neither an OPEN-* question nor registries/open.toml",
            row.id
        ));
    }
    Ok(())
}

/// Verify that numeric thresholds repeated in Part-2 risk signals/mitigations agree with `registries/gates.toml`.
fn verify_threshold_agreement(
    reg: &RiskRegister,
    gate_prose: &BTreeMap<String, String>,
) -> Result<(), String> {
    // Signal thresholds must appear in `row.signal` itself so signal drift cannot hide behind mitigation text.
    let signal_checks: &[(&str, &str, &str)] = &[
        ("RISK-30", "KILL-PARITY", "0.67"),
        ("RISK-30", "KILL-PARITY", "0.33"),
        ("RISK-30", "GATE-CORTEX-05", "1.25"),
        ("RISK-26", "KILL-TENFOLD-TIE", "1.5"),
        ("RISK-27", "GATE-ATEL-07", "0.5"),
        ("RISK-27", "GATE-ATEL-07", "0.7"),
        ("RISK-27", "GATE-REFLEX-04", "0.5"),
        ("RISK-27", "GATE-REFLEX-04", "0.7"),
        ("RISK-46", "GATE-SPARK-20", "1.25"),
        ("RISK-46", "KILL-SHARD", "1.25"),
    ];
    for &(risk_id, gate_id, token) in signal_checks {
        let row = reg
            .get(risk_id)
            .ok_or_else(|| format!("missing risk `{risk_id}`"))?;
        if !row.signal.contains(token) {
            return Err(format!(
                "risk `{risk_id}` signal is missing threshold `{token}` from `{gate_id}`"
            ));
        }
        let gtext = gate_prose
            .get(gate_id)
            .ok_or_else(|| format!("missing gate `{gate_id}` in registries/gates.toml"))?;
        if !gtext.contains(token) {
            return Err(format!(
                "gate `{gate_id}` in registries/gates.toml does not match threshold `{token}`"
            ));
        }
    }
    let prose_checks: &[(&str, &str, &str)] = &[
        ("RISK-51", "GATE-TENFOLD-10", "32"),
        ("RISK-59", "GATE-TENFOLD-10", "1.8215"),
        ("RISK-59", "GATE-TENFOLD-10", "0.78568"),
    ];
    for &(risk_id, gate_id, token) in prose_checks {
        let row = reg
            .get(risk_id)
            .ok_or_else(|| format!("missing risk `{risk_id}`"))?;
        let rtext = row_prose(row);
        if !rtext.contains(token) {
            return Err(format!(
                "risk `{risk_id}` prose is missing threshold `{token}` from `{gate_id}`"
            ));
        }
        let gtext = gate_prose
            .get(gate_id)
            .ok_or_else(|| format!("missing gate `{gate_id}` in registries/gates.toml"))?;
        if !gtext.contains(token) {
            return Err(format!(
                "gate `{gate_id}` in registries/gates.toml does not match threshold `{token}`"
            ));
        }
    }
    // Finite-suite family count (24) and population family count (32) both appear in RISK-51 & RISK-59.
    for risk_id in ["RISK-51", "RISK-59"] {
        let row = reg
            .get(risk_id)
            .ok_or_else(|| format!("missing risk `{risk_id}`"))?;
        let rtext = row_prose(row);
        for tok in ["24", "32"] {
            if !rtext.contains(tok) {
                return Err(format!("risk `{risk_id}` must state family count `{tok}`"));
            }
        }
    }
    Ok(())
}

#[test]
fn fifteen_rows_load() {
    let root = workspace_root();
    let reg = load_live_register();
    let p2 = part2_rows(&reg);
    assert_eq!(
        p2.len(),
        15,
        "Part 2 of registries/risks.toml must hold exactly 15 rows"
    );

    for row in &p2 {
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
            .expect("Part 2 risk id must appear in PLAN_FIRST_READABLE");
        assert_eq!(
            row.first_readable, expected_m,
            "{}: first_readable mismatch",
            row.id
        );
    }

    // RISK-59 carries GATE-WS-07 and first_readable M3.
    let r59 = reg.get("RISK-59").expect("RISK-59 present");
    assert!(
        r59.detects.iter().any(|d| d == "GATE-WS-07"),
        "RISK-59 must list GATE-WS-07 in detects"
    );
    assert_eq!(r59.first_readable, Milestone::M3);

    // RISK-10 and RISK-53 use literal `review-listing` as required by N41-RISK2.
    for id in ["RISK-10", "RISK-53"] {
        let row = reg.get(id).expect("review-listing row present");
        assert_eq!(row.detects, vec!["review-listing"]);
    }

    // Cross-register check against registries/open.toml passes cleanly.
    let cross = check_cross(&root, &reg, RISKS_PATH)
        .expect("live registries/risks.toml must pass open-question cross-check");
    assert!(cross.rows_checked >= 15);
    assert!(
        cross.open_refs_checked >= 8,
        "Part 2 adds 8 OPEN-* references across mitigations and RISK-10 detector"
    );

    // Threshold agreement with registries/gates.toml + negative control for drifted threshold.
    let gate_prose = load_gate_prose(&root);
    verify_threshold_agreement(&reg, &gate_prose)
        .expect("all Part-2 repeated thresholds must agree with registries/gates.toml");

    let mut drifted = reg.clone();
    let idx = drifted.id_to_index["RISK-30"];
    drifted.rows[idx].signal = drifted.rows[idx].signal.replace("0.67", "0.75");
    assert!(
        verify_threshold_agreement(&drifted, &gate_prose).is_err(),
        "drifted threshold (0.67 -> 0.75) against gate register must be rejected"
    );

    // Generated Markdown printout matches registries/risks.toml byte-for-byte.
    check_printout_matches(&root, &LoadOptions::default())
        .expect("docs/delivery/risks.md must match live registries/risks.toml");
}

#[test]
fn ids_match_expected_set() {
    let reg = load_live_register();
    let got: BTreeSet<&str> = part2_rows(&reg)
        .into_iter()
        .map(|r| r.id.as_str())
        .collect();
    let expected: BTreeSet<&str> = PART2_IDS.iter().copied().collect();
    assert_eq!(
        got, expected,
        "Part 2 risk IDs must match the exact 15-ID set from N41-RISK2"
    );
}

#[test]
fn owner_rows_cite_open_questions() {
    let reg = load_live_register();
    let owner_ids: BTreeSet<&str> = part2_rows(&reg)
        .into_iter()
        .filter(|r| r.owner == "Owner")
        .map(|r| r.id.as_str())
        .collect();
    let expected_owners: BTreeSet<&str> = ["RISK-10", "RISK-43", "RISK-52", "RISK-53"]
        .into_iter()
        .collect();
    assert_eq!(
        owner_ids, expected_owners,
        "Owner-owned Part 2 rows must be exactly RISK-10, -43, -52, -53"
    );

    let opens_of = |id: &str| -> BTreeSet<&str> {
        reg.get(id)
            .expect("owner row present")
            .mitigation
            .iter()
            .filter_map(|m| match m {
                Mitigation::OwnerDefault { open, .. } => Some(open.as_str()),
                _ => None,
            })
            .collect()
    };

    assert!(opens_of("RISK-10").contains("OPEN-SPARK-2"));
    assert!(opens_of("RISK-43").contains("OPEN-GAUNT-1"));
    assert!(opens_of("RISK-43").contains("OPEN-GROUND-2"));
    assert!(opens_of("RISK-52").contains("OPEN-PROG-1"));
    assert!(opens_of("RISK-52").contains("OPEN-PROG-2"));

    let r53 = reg.get("RISK-53").expect("RISK-53 present");
    assert_eq!(r53.detector.reference, "registries/open.toml");
    assert!(r53.signal.contains("registries/open.toml"));

    for id in &expected_owners {
        verify_owner_open_citations(reg.get(id).expect("owner row"))
            .expect("every Owner row must pass open-question citation check");
    }

    // Negative control: an Owner row stripped of its open-question citations must fail.
    let mut bad_owner = reg.get("RISK-10").expect("RISK-10").clone();
    bad_owner.mitigation = vec![Mitigation::Mechanism {
        text: "no open question cited".to_owned(),
        gate: "GATE-WS-01".to_owned(),
    }];
    bad_owner.detector.reference = "manual-check".to_owned();
    bad_owner.signal = "no open question cited".to_owned();
    assert!(
        verify_owner_open_citations(&bad_owner).is_err(),
        "Owner row with no open question must be rejected"
    );
}

#[test]
fn severity_counts() {
    let reg = load_live_register();
    let p2 = part2_rows(&reg);
    let pairs: Vec<(&str, Severity)> = p2.iter().map(|r| (r.id.as_str(), r.severity)).collect();
    let tally = tally_severities(&pairs);

    assert_eq!(
        tally,
        SeverityTally {
            high: 10,
            medium: 5,
            low: 0,
        }
    );
    assert_eq!(tally, EXPECTED_PART_TALLIES[1]);

    let high_ids: BTreeSet<&str> = p2
        .iter()
        .filter(|r| r.severity == Severity::High)
        .map(|r| r.id.as_str())
        .collect();
    let med_ids: BTreeSet<&str> = p2
        .iter()
        .filter(|r| r.severity == Severity::Medium)
        .map(|r| r.id.as_str())
        .collect();
    let low_count = p2.iter().filter(|r| r.severity == Severity::Low).count();

    assert_eq!(high_ids, PART2_HIGH_IDS.iter().copied().collect());
    assert_eq!(med_ids, PART2_MEDIUM_IDS.iter().copied().collect());
    assert_eq!(low_count, 0);
}

#[test]
fn every_bead_key_resolves() {
    let root = workspace_root();
    let live_reg = load_register(&root).expect("live risks.toml loads");
    let check_root = bead_check_root(&root, &live_reg);

    let reg = load_register(&check_root)
        .expect("all live Part-2 bead keys must resolve and not be superseded");
    for row in part2_rows(&reg) {
        assert!(
            !row.beads.is_empty(),
            "{} must reference at least one carrying bead",
            row.id
        );
        for b in &row.beads {
            assert_ne!(
                b, "N00-07",
                "{}: superseded key N00-07 must not appear (superseded by N38a-09)",
                row.id
            );
        }
    }

    // Negative control: unknown bead key rejected with RiskDanglingRef.
    let raw = fs::read_to_string(root.join(RISKS_PATH)).expect("read live risks.toml");
    let bad = raw.replacen("\"BD-216\"", "\"NO-SUCH-BEAD-999\"", 1);
    assert_ne!(bad, raw, "replacement must mutate fixture");
    let err = parse_and_validate_bytes(
        bad.as_bytes(),
        RISKS_PATH,
        Some(&check_root),
        &LoadOptions::default(),
    )
    .expect_err("non-existent bead key must fail loader rule 4");
    assert_eq!(err.reason, HarnessReason::RiskDanglingRef);
    assert_eq!(err.row.as_deref(), Some("RISK-09"));
}
