#![deny(unsafe_code)]

//! Integration tests for `N41-OPEN3`: `registries/open.toml`, part 3 — the 19 open
//! questions of Habitat (8), Sensorium (5), and Spark (6).
//!
//! All tests filter to the three part-3 subsystems (`HAB`, `SENS`, `SPARK`) so this
//! suite remains green both standalone and as `N41-OPEN4` through `N41-OPEN8` append
//! the remaining rows up to 161. Never deletes files or directories (COMMON.md 9b).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::exit::open::{
    Deadline, DecidedByKind, DefaultEffect, LoadOptions, Milestone, OPEN_PATH, OpenQuestionRow,
    OpenStatus, check_device_claim_allowed, check_printout_matches, due, extract_bucket_set,
    load_register, parse_and_validate_bytes, workspace_root,
};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::reasons::HarnessReason;

const PART3_SUBSYSTEMS: &[&str] = &["HAB", "SENS", "SPARK"];

const EXPECTED_PART3_IDS: &[&str] = &[
    "OPEN-HAB-1",
    "OPEN-HAB-2",
    "OPEN-HAB-3",
    "OPEN-HAB-4",
    "OPEN-HAB-5",
    "OPEN-HAB-6",
    "OPEN-HAB-7",
    "OPEN-HAB-8",
    "OPEN-SENS-1",
    "OPEN-SENS-2",
    "OPEN-SENS-3",
    "OPEN-SENS-4",
    "OPEN-SENS-5",
    "OPEN-SPARK-1",
    "OPEN-SPARK-2",
    "OPEN-SPARK-3",
    "OPEN-SPARK-4",
    "OPEN-SPARK-5",
    "OPEN-SPARK-6",
];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-AzureCarp")
        .join(format!("open-part3-{label}-{nanos}-{seq}"));
    fs::create_dir_all(dir.join("registries")).expect("mkdir scratch registries");
    fs::create_dir_all(dir.join("docs/adr")).expect("mkdir scratch docs/adr");
    dir
}

fn part3_rows<'a>(rows: &'a [OpenQuestionRow]) -> Vec<&'a OpenQuestionRow> {
    rows.iter()
        .filter(|r| PART3_SUBSYSTEMS.contains(&r.subsystem_code()))
        .collect()
}

fn load_tracker_keys(root: &Path) -> BTreeSet<String> {
    let raw =
        fs::read_to_string(root.join(".beads/issues.jsonl")).expect("read .beads/issues.jsonl");
    let mut keys = BTreeSet::new();
    for line in raw.lines() {
        if line.contains("\"superseded\"") {
            continue;
        }
        if let Some(start) = line.find("\"title\":\"[") {
            let rest = &line[start + "\"title\":\"[".len()..];
            if let Some((key, _)) = rest.split_once(']') {
                keys.insert(key.to_owned());
            }
        }
    }
    keys
}

#[test]
fn nineteen_rows_load() {
    let root = workspace_root();
    let reg = load_register(&root).expect("registries/open.toml must load cleanly");
    let p3 = part3_rows(&reg.rows);
    assert_eq!(p3.len(), 19, "N41-OPEN3 must populate exactly 19 rows");

    for row in &p3 {
        assert_eq!(
            row.status,
            OpenStatus::Open,
            "all 19 part-3 rows are open at entry (got {:?} on `{}`)",
            row.status,
            row.id
        );
        assert!(!row.question.trim().is_empty());
        assert!(!row.owner.trim().is_empty());
        assert!(!row.default.trim().is_empty());
        assert!(!row.decided_by.reference.trim().is_empty());
        assert!(!row.blocks.is_empty());
        assert!(
            matches!(
                row.default_effect,
                DefaultEffect::RemovesClaim
                    | DefaultEffect::RemovesCapability
                    | DefaultEffect::LabelsResult
                    | DefaultEffect::Refuses
                    | DefaultEffect::KeepsConservativeValue
            ),
            "open row `{}` must have a fail-closed default_effect",
            row.id
        );
    }

    // Verify gate-linked milestones against registries/gates.toml.
    let gate_reg = GateRegistry::load(&root).expect("load registries/gates.toml");
    let expected_gates: &[(&str, &str, Milestone)] = &[
        ("OPEN-HAB-1", "GATE-HAB-02", Milestone::M3),
        ("OPEN-HAB-5", "GATE-HAB-03", Milestone::M5),
        ("OPEN-SENS-1", "GATE-SENS-04", Milestone::M2),
        ("OPEN-SPARK-3", "GATE-SPARK-10", Milestone::M2),
        ("OPEN-SPARK-4", "INT-CUDA-01", Milestone::M0),
        ("OPEN-SPARK-6", "GATE-SPARK-07", Milestone::M0),
    ];
    for &(open_id, gate_id, expected_m) in expected_gates {
        let open_row = reg.resolve(open_id).expect(open_id);
        assert_eq!(open_row.deadline, Deadline::Milestone(expected_m));
        let gate_row = gate_reg
            .get(gate_id)
            .unwrap_or_else(|| panic!("gate `{gate_id}` missing from registries/gates.toml"));
        let part_milestones: Vec<String> = gate_row
            .effective_parts()
            .into_iter()
            .map(|p| p.milestone)
            .collect();
        assert!(
            part_milestones.iter().any(|m| m == expected_m.as_str()),
            "`{open_id}` deadline `{expected_m}` not found in `{gate_id}` parts {part_milestones:?}"
        );
    }

    // Printout docs/delivery/open-questions.md matches fresh generation from registries/open.toml.
    check_printout_matches(&root)
        .expect("committed docs/delivery/open-questions.md must match registries/open.toml");
}

#[test]
fn ids_match_expected_set() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let p3 = part3_rows(&reg.rows);

    let actual_ids: BTreeSet<&str> = p3.iter().map(|r| r.id.as_str()).collect();
    let expected_ids: BTreeSet<&str> = EXPECTED_PART3_IDS.iter().copied().collect();
    assert_eq!(
        actual_ids, expected_ids,
        "part-3 identifiers must match HAB-1..8, SENS-1..5, SPARK-1..6"
    );

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for row in &p3 {
        *counts.entry(row.subsystem_code()).or_default() += 1;
    }
    assert_eq!(counts.get("HAB"), Some(&8));
    assert_eq!(counts.get("SENS"), Some(&5));
    assert_eq!(counts.get("SPARK"), Some(&6));
}

#[test]
fn owner_rows() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");

    for id in ["OPEN-SPARK-1", "OPEN-SPARK-2", "OPEN-SPARK-5"] {
        let row = reg.resolve(id).expect(id);
        assert_eq!(row.owner, "Owner", "`{id}` must have owner `Owner`");
        assert_eq!(row.decided_by.kind, DecidedByKind::Owner);
    }

    let spark1 = reg.resolve("OPEN-SPARK-1").expect("OPEN-SPARK-1");
    assert_eq!(spark1.deadline, Deadline::Milestone(Milestone::M0));
    assert_eq!(spark1.asked_at, Some(Milestone::M0));
    assert!(
        spark1.blocks.iter().any(|b| b.contains("M2 exit")),
        "OPEN-SPARK-1 blocks must name the M2 exit"
    );

    let spark2 = reg.resolve("OPEN-SPARK-2").expect("OPEN-SPARK-2");
    assert_eq!(spark2.deadline, Deadline::Milestone(Milestone::M0));
    assert_eq!(spark2.asked_at, Some(Milestone::M0));
    for gate in [
        "GATE-SPARK-03",
        "GATE-SPARK-04",
        "GATE-SPARK-20",
        "GATE-SPARK-21",
    ] {
        assert!(
            spark2.blocks.iter().any(|b| b == gate),
            "OPEN-SPARK-2 must block `{gate}`"
        );
    }

    let spark5 = reg.resolve("OPEN-SPARK-5").expect("OPEN-SPARK-5");
    assert_eq!(spark5.deadline, Deadline::Milestone(Milestone::M2));
    assert_eq!(spark5.asked_at, Some(Milestone::M1));
    assert!(spark5.blocks.iter().any(|b| b == "KILL-METAL"));
}

#[test]
fn m0_listing_starts_with_spark_1_and_2() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let report = due(&root, &reg, Milestone::M0).expect("due(M0) must succeed");

    assert!(
        report.entries.len() >= 2,
        "M0 due listing must contain at least OPEN-SPARK-1 and OPEN-SPARK-2"
    );
    assert_eq!(
        report.entries[0].id, "OPEN-SPARK-1",
        "M0 due listing must start with OPEN-SPARK-1"
    );
    assert_eq!(
        report.entries[1].id, "OPEN-SPARK-2",
        "M0 due listing must place OPEN-SPARK-2 second"
    );
    assert_eq!(report.entries[0].owner, "Owner");
    assert_eq!(report.entries[1].owner, "Owner");

    // Verify their defaults and default costs are recorded on the rows and removed_capability().
    let spark1 = reg.resolve("OPEN-SPARK-1").expect("OPEN-SPARK-1");
    assert!(spark1.default.to_ascii_lowercase().contains("exploratory"));
    assert!(spark1.removed_capability().contains("no-GPU"));

    let spark2 = reg.resolve("OPEN-SPARK-2").expect("OPEN-SPARK-2");
    assert!(spark2.default.contains("E0") && spark2.default.contains("16 GiB"));
    assert!(spark2.removed_capability().contains("above-E0"));
}

#[test]
fn decision_beads_resolve() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let p3 = part3_rows(&reg.rows);
    let tracker_keys = load_tracker_keys(&root);

    // Explicitly verify the five kept chapter-group decision beads (N41-OPEN3 AC3).
    let expected_kept: &[(&str, &str)] = &[
        ("OPEN-SENS-1", "N20a-12"),
        ("OPEN-SENS-4", "N20a-32"),
        ("OPEN-SPARK-3", "N21b-18"),
        ("OPEN-SPARK-4", "N21b-03"),
        ("OPEN-SPARK-5", "N21b-09"),
    ];
    for &(open_id, bead_key) in expected_kept {
        let row = reg.resolve(open_id).expect(open_id);
        assert_eq!(row.decision_bead, bead_key);
        assert!(tracker_keys.contains(bead_key));
    }

    for row in &p3 {
        assert!(
            !row.decision_bead.trim().is_empty(),
            "part-3 row `{}` must name a decision_bead",
            row.id
        );
        assert!(
            tracker_keys.contains(&row.decision_bead),
            "decision_bead `{}` on `{}` must exist (and not be superseded) in .beads/issues.jsonl",
            row.decision_bead,
            row.id
        );
    }
}

#[test]
fn bucket_sets_agree_across_questions() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let phylum1 = reg.resolve("OPEN-PHYLUM-1").expect("OPEN-PHYLUM-1");
    let spark3 = reg.resolve("OPEN-SPARK-3").expect("OPEN-SPARK-3");

    let expected = Some(vec![12, 18, 24, 36, 48, 64]);
    assert_eq!(extract_bucket_set(&phylum1.default), expected);
    assert_eq!(extract_bucket_set(&spark3.default), expected);
    assert!(spark3.note.contains("OPEN-PHYLUM-1"));

    // Negative control: altering OPEN-SPARK-3's bucket set must be refused by the loader.
    let raw = fs::read_to_string(root.join(OPEN_PATH)).expect("read registries/open.toml");
    let marker = "id = \"OPEN-SPARK-3\"";
    let idx = raw.find(marker).expect("OPEN-SPARK-3 present");
    let mutated_tail = raw[idx..].replacen(
        "Links {12, 18, 24, 36, 48, 64}",
        "Links {12, 18, 24, 36, 48, 128}",
        1,
    );
    assert_ne!(&raw[idx..], mutated_tail);
    let mutated = format!("{}{}", &raw[..idx], mutated_tail);

    let err = parse_and_validate_bytes(
        mutated.as_bytes(),
        OPEN_PATH,
        Some(&root),
        &LoadOptions {
            verify_records: false,
            verify_decision_beads: false,
            verify_lock: false,
            current_milestone: None,
            previous: None,
        },
    )
    .expect_err("mismatched OPEN-SPARK-3 and OPEN-PHYLUM-1 bucket sets must fail");
    assert_eq!(err.rule, 1);
    assert_eq!(err.reason, HarnessReason::OpenRuleBroken);
}

#[test]
fn defaults_quote_known_numbers() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");

    let hab2 = reg.resolve("OPEN-HAB-2").expect("OPEN-HAB-2");
    assert!(hab2.question.contains("42%") && hab2.default.contains("42%"));

    let hab3 = reg.resolve("OPEN-HAB-3").expect("OPEN-HAB-3");
    assert!(
        hab3.default.contains("2 cm")
            && hab3.default.contains("16 cm")
            && hab3.default.contains("8 cm")
    );

    let sens2 = reg.resolve("OPEN-SENS-2").expect("OPEN-SENS-2");
    assert!(sens2.default.contains("2⁴⁰"));

    let spark2 = reg.resolve("OPEN-SPARK-2").expect("OPEN-SPARK-2");
    assert!(spark2.default.contains("16 GiB") && spark2.default.contains("8 cores"));
}

#[test]
fn device_performance_claim_refused_while_spark_1_at_default() {
    // Negative control 1 from N41-OPEN3: a device Performance (or Parity) claim while
    // OPEN-SPARK-1 is at its default (`open` or `defaulted`) must be refused.
    let root = workspace_root();
    let mut reg = load_register(&root).expect("load registries/open.toml");

    let err = check_device_claim_allowed(&reg, "Performance")
        .expect_err("device Performance claim must be refused while OPEN-SPARK-1 is open");
    assert_eq!(err.rule, 2);
    assert_eq!(err.reason, HarnessReason::OpenDefaultAddsClaim);
    assert_eq!(err.row.as_deref(), Some("OPEN-SPARK-1"));

    // Also refused when OPEN-SPARK-1 is `defaulted`.
    reg.resolve_mut("OPEN-SPARK-1")
        .expect("OPEN-SPARK-1")
        .status = OpenStatus::Defaulted;
    let err2 = check_device_claim_allowed(&reg, "Parity")
        .expect_err("device Parity claim must be refused while OPEN-SPARK-1 is defaulted");
    assert_eq!(err2.reason, HarnessReason::OpenDefaultAddsClaim);

    // Exploratory label / non-Performance claims remain allowed; Performance allowed once decided.
    check_device_claim_allowed(&reg, "exploratory").expect("exploratory results remain allowed");
    reg.resolve_mut("OPEN-SPARK-1")
        .expect("OPEN-SPARK-1")
        .status = OpenStatus::Decided;
    check_device_claim_allowed(&reg, "Performance")
        .expect("device Performance claim allowed once OPEN-SPARK-1 is decided");
}

#[test]
fn spark_6_decided_without_fingerprint_record_rejected() {
    // Negative control 2 from N41-OPEN3: OPEN-SPARK-6 marked `decided` with an ADR but
    // no recorded GATE-SPARK-07 hardware fingerprint evidence must fail rule 4.
    let real = workspace_root();
    let ws = scratch_dir("spark6-no-fingerprint");
    let subs =
        fs::read_to_string(real.join("registries/subsystems.toml")).expect("read subsystems.toml");
    fs::write(ws.join("registries/subsystems.toml"), subs).expect("write subsystems.toml");
    fs::write(
        ws.join("docs/adr/ADR-SPARK-6-fake.md"),
        "# ADR-SPARK-6\n\nSigned by: Owner\n",
    )
    .expect("write fake ADR");

    let raw = fs::read_to_string(real.join(OPEN_PATH)).expect("read registries/open.toml");
    let marker = "id = \"OPEN-SPARK-6\"";
    let idx = raw.find(marker).expect("OPEN-SPARK-6 present");
    let next_row = raw[idx + marker.len()..]
        .find("[[open]]")
        .map_or(raw.len(), |off| idx + marker.len() + off);
    let mut spark6_block = raw[idx..next_row].to_owned();
    spark6_block = spark6_block.replacen("status = \"open\"", "status = \"decided\"", 1);
    spark6_block = spark6_block.replacen("adr = \"\"", "adr = \"ADR-SPARK-6-fake\"", 1);
    let mutated = format!("schema = \"frob.open/1\"\n\n[[open]]\n{spark6_block}");
    fs::write(ws.join(OPEN_PATH), &mutated).expect("write mutated open.toml");

    let opts = LoadOptions {
        verify_records: true,
        verify_decision_beads: false,
        verify_lock: false,
        current_milestone: None,
        previous: None,
    };
    let err = parse_and_validate_bytes(mutated.as_bytes(), OPEN_PATH, Some(&ws), &opts)
        .expect_err("OPEN-SPARK-6 decided without a GATE-SPARK-07 fingerprint record must fail");
    assert_eq!(err.rule, 4);
    assert_eq!(err.reason, HarnessReason::OpenClosedWithoutRecord);
}
