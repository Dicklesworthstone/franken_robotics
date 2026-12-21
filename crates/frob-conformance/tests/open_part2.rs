#![deny(unsafe_code)]

//! Integration tests for `N41-OPEN2`: `registries/open.toml`, part 2 — the 16 open
//! questions of Kinesis (6), Phylum (5), and Traction (5).
//!
//! All tests filter to the three part-2 subsystems (`KIN`, `PHYLUM`, `TRAC`) so this
//! suite remains green both standalone and as `N41-OPEN3` through `N41-OPEN8` append
//! the remaining rows up to 161. Never deletes files or directories (COMMON.md 9b).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::exit::open::{
    Deadline, DecidedByKind, DefaultEffect, LoadOptions, Milestone, OPEN_PATH, OpenQuestionRow,
    OpenStatus, check_printout_matches, extract_bucket_set, load_register,
    parse_and_validate_bytes, workspace_root,
};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::reasons::HarnessReason;

const PART2_SUBSYSTEMS: &[&str] = &["KIN", "PHYLUM", "TRAC"];

const EXPECTED_PART2_IDS: &[&str] = &[
    "OPEN-KIN-1",
    "OPEN-KIN-2",
    "OPEN-KIN-3",
    "OPEN-KIN-4",
    "OPEN-KIN-5",
    "OPEN-KIN-6",
    "OPEN-PHYLUM-1",
    "OPEN-PHYLUM-2",
    "OPEN-PHYLUM-3",
    "OPEN-PHYLUM-4",
    "OPEN-PHYLUM-5",
    "OPEN-TRAC-1",
    "OPEN-TRAC-2",
    "OPEN-TRAC-3",
    "OPEN-TRAC-4",
    "OPEN-TRAC-5",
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
        .join(format!("open-part2-{label}-{nanos}-{seq}"));
    fs::create_dir_all(dir.join("registries")).expect("mkdir scratch registries");
    fs::create_dir_all(dir.join("docs/adr")).expect("mkdir scratch docs/adr");
    fs::create_dir_all(dir.join(".beads")).expect("mkdir scratch .beads");
    dir
}

fn part2_rows(rows: &[OpenQuestionRow]) -> Vec<&OpenQuestionRow> {
    rows.iter()
        .filter(|r| PART2_SUBSYSTEMS.contains(&r.subsystem_code()))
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
fn sixteen_rows_load() {
    let root = workspace_root();
    let reg = load_register(&root).expect("registries/open.toml must load cleanly");
    let p2 = part2_rows(&reg.rows);
    assert_eq!(p2.len(), 16, "N41-OPEN2 must populate exactly 16 rows");

    for row in &p2 {
        assert_eq!(
            row.status,
            OpenStatus::Open,
            "all 16 part-2 rows are open at entry (got {:?} on `{}`)",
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

    // OPEN-KIN-6 enters open with empty `adr` and empty `decision_digest` (rule 9 write-once).
    let kin6 = reg.resolve("OPEN-KIN-6").expect("OPEN-KIN-6");
    assert!(kin6.adr.is_empty());
    assert!(kin6.decision_digest.is_empty());

    // Deadlines agree with the milestone of every gate named by part-2 rows.
    let gate_reg = GateRegistry::load(&root).expect("load registries/gates.toml");
    let expected_gates: &[(&str, &str, Milestone)] = &[
        ("OPEN-KIN-3", "GATE-KIN-07", Milestone::M2),
        ("OPEN-KIN-4", "GATE-TRAC-09", Milestone::M5),
        ("OPEN-KIN-6", "GATE-FID-01", Milestone::M2),
        ("OPEN-PHYLUM-3", "GATE-PHYLUM-03", Milestone::M2),
        ("OPEN-TRAC-2", "GATE-TRAC-04", Milestone::M2),
        ("OPEN-TRAC-4", "GATE-TRAC-10", Milestone::M2),
        ("OPEN-TRAC-5", "GATE-TRAC-06", Milestone::M1),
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
    let p2 = part2_rows(&reg.rows);

    let actual_ids: BTreeSet<&str> = p2.iter().map(|r| r.id.as_str()).collect();
    let expected_ids: BTreeSet<&str> = EXPECTED_PART2_IDS.iter().copied().collect();
    assert_eq!(
        actual_ids, expected_ids,
        "part-2 identifiers must match KIN-1..6, PHYLUM-1..5, TRAC-1..5"
    );

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for row in &p2 {
        *counts.entry(row.subsystem_code()).or_default() += 1;
    }
    assert_eq!(counts.get("KIN"), Some(&6));
    assert_eq!(counts.get("PHYLUM"), Some(&5));
    assert_eq!(counts.get("TRAC"), Some(&5));
}

#[test]
fn defaults_quote_known_numbers() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");

    let kin1 = reg.resolve("OPEN-KIN-1").expect("OPEN-KIN-1");
    assert!(kin1.default.contains("2 ms") && kin1.default.contains("4 iterations"));

    let kin3 = reg.resolve("OPEN-KIN-3").expect("OPEN-KIN-3");
    assert!(
        kin3.default.contains("C = 32")
            && kin3.default.contains("R = 160")
            && kin3.default.contains("C = 64")
            && kin3.default.contains("R = 320")
    );

    let kin5 = reg.resolve("OPEN-KIN-5").expect("OPEN-KIN-5");
    assert!(kin5.default.contains("16, 64 and 3"));

    let kin6 = reg.resolve("OPEN-KIN-6").expect("OPEN-KIN-6");
    assert!(kin6.default.contains("1%"));

    let phylum1 = reg.resolve("OPEN-PHYLUM-1").expect("OPEN-PHYLUM-1");
    assert_eq!(
        extract_bucket_set(&phylum1.default),
        Some(vec![12, 18, 24, 36, 48, 64])
    );
    assert!(phylum1.default.contains("25%"));
    assert!(phylum1.default.contains("FROB-REF-741"));

    let trac2 = reg.resolve("OPEN-TRAC-2").expect("OPEN-TRAC-2");
    assert!(trac2.default.contains("2a/3"));

    let trac4 = reg.resolve("OPEN-TRAC-4").expect("OPEN-TRAC-4");
    assert!(trac4.default.contains("0.05"));

    let trac5 = reg.resolve("OPEN-TRAC-5").expect("OPEN-TRAC-5");
    assert!(trac5.default.contains("30°"));

    // When an owning crate's contract declares one of these parameters, it cites the open item, and every line
    // that cites it carries the registered default. A contract that does not cite the item does not own it yet:
    // frob-contact's contract exists without OPEN-TRAC-4's bound, which no frob-contact code implements.
    let contract_checks: &[(&str, &str, &str)] = &[
        ("crates/frob-dyn/contract.toml", "OPEN-KIN-1", "2"),
        ("crates/frob-phylum/contract.toml", "OPEN-PHYLUM-1", "64"),
        ("crates/frob-contact/contract.toml", "OPEN-TRAC-4", "0.05"),
    ];
    for &(rel_path, open_id, expected_token) in contract_checks {
        let full = root.join(rel_path);
        if !full.is_file() {
            continue;
        }
        let text = fs::read_to_string(&full).expect("read owning crate contract");
        for line in text.lines().filter(|line| line.contains(open_id)) {
            assert!(
                line.contains(expected_token),
                "owning crate contract `{rel_path}` cites {open_id} without its default `{expected_token}`: {line}"
            );
        }
    }
}

#[test]
fn bucket_sets_agree_across_questions() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let phylum1 = reg.resolve("OPEN-PHYLUM-1").expect("OPEN-PHYLUM-1");
    assert!(
        phylum1.note.contains("OPEN-SPARK-3"),
        "OPEN-PHYLUM-1 must cross-reference OPEN-SPARK-3"
    );
    let expected = vec![12, 18, 24, 36, 48, 64];
    assert_eq!(extract_bucket_set(&phylum1.default), Some(expected.clone()));

    let raw = fs::read_to_string(root.join(OPEN_PATH)).expect("read registries/open.toml");

    // If OPEN-SPARK-3 is already populated in registries/open.toml (after N41-OPEN3),
    // verify the live pair matches; otherwise append a synthetic matching OPEN-SPARK-3.
    let opts_no_beads = LoadOptions {
        verify_records: false,
        verify_decision_beads: false,
        verify_lock: false,
        current_milestone: None,
        previous: None,
    };

    let mismatched_toml = if let Some(spark3) = reg.resolve("OPEN-SPARK-3") {
        assert_eq!(
            extract_bucket_set(&spark3.default),
            Some(expected),
            "live OPEN-SPARK-3 bucket set must equal OPEN-PHYLUM-1"
        );
        // Mutate the second occurrence of {12, 18, 24, 36, 48, 64} (on OPEN-SPARK-3) to diverge.
        let marker = "id = \"OPEN-SPARK-3\"";
        let idx = raw.find(marker).expect("OPEN-SPARK-3 in raw open.toml");
        let tail = raw[idx..].replacen("{12, 18, 24, 36, 48, 64}", "{12, 18, 24, 36, 48, 96}", 1);
        format!("{}{}", &raw[..idx], tail)
    } else {
        let matching = format!(
            "{raw}\n[[open]]\nid = \"OPEN-SPARK-3\"\n\
             question = \"The bucket set and the capacities of each reference workload\"\n\
             owner = \"Spark lead\"\n\
             default = \"Links {{12, 18, 24, 36, 48, 64}}, the same set as the mixed-batch chapter\"\n\
             default_effect = \"keeps-conservative-value\"\n\
             decided_by = {{ kind = \"gate\", ref = \"GATE-SPARK-10\" }}\n\
             blocks = [\"GATE-SPARK-10\"]\n\
             deadline = \"M2\"\nasked_at = \"M1\"\nnote = \"\"\ntracked_by = \"\"\n\
             decision_bead = \"N21b-18\"\npending_decision_bead = false\nstatus = \"open\"\n\
             adr = \"\"\ndecision_digest = \"\"\naliases = []\nconfirmed_by_gate_register = false\n"
        );
        let ok_reg =
            parse_and_validate_bytes(matching.as_bytes(), OPEN_PATH, Some(&root), &opts_no_beads)
                .expect("matching OPEN-PHYLUM-1 and OPEN-SPARK-3 bucket sets must load");
        assert_eq!(
            extract_bucket_set(&ok_reg.resolve("OPEN-SPARK-3").expect("spark3").default),
            Some(expected)
        );
        matching.replacen(
            "Links {12, 18, 24, 36, 48, 64}",
            "Links {12, 18, 24, 36, 48, 96}",
            1,
        )
    };

    let err = parse_and_validate_bytes(
        mismatched_toml.as_bytes(),
        OPEN_PATH,
        Some(&root),
        &opts_no_beads,
    )
    .expect_err("loader must refuse mismatched OPEN-PHYLUM-1 and OPEN-SPARK-3 bucket sets");
    assert_eq!(err.rule, 1);
    assert_eq!(err.reason, HarnessReason::OpenRuleBroken);
}

#[test]
fn decision_beads_resolve() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let p2 = part2_rows(&reg.rows);
    let tracker_keys = load_tracker_keys(&root);

    // Explicitly verify the four kept chapter-group decision beads (N41-OPEN2 AC2).
    let expected_kept: &[(&str, &str)] = &[
        ("OPEN-KIN-1", "N16a-16"),
        ("OPEN-KIN-3", "N16a-15"),
        ("OPEN-KIN-5", "N16a-09"),
        ("OPEN-TRAC-1", "N18b-37"),
    ];
    for &(open_id, bead_key) in expected_kept {
        let row = reg.resolve(open_id).expect(open_id);
        assert_eq!(row.decision_bead, bead_key);
        assert!(tracker_keys.contains(bead_key));
    }

    for row in &p2 {
        assert!(
            !row.decision_bead.trim().is_empty(),
            "part-2 row `{}` must name a decision_bead",
            row.id
        );
        assert!(
            tracker_keys.contains(&row.decision_bead),
            "decision_bead `{}` on `{}` must exist (and not be superseded) in .beads/issues.jsonl",
            row.decision_bead,
            row.id
        );
    }

    // Superseded decision bead key in a row must fail loader rule 7.
    let ws = scratch_dir("superseded-bead");
    let subs =
        fs::read_to_string(root.join("registries/subsystems.toml")).expect("read subsystems.toml");
    fs::write(ws.join("registries/subsystems.toml"), subs).expect("write subsystems.toml");
    fs::write(
        ws.join(".beads/issues.jsonl"),
        "{\"id\":\"frob-sup-1\",\"title\":\"[N16c-99] Superseded duplicate decision bead\",\"status\":\"superseded\"}\n",
    )
    .expect("write scratch issues.jsonl");
    let sup_toml = r#"schema = "frob.open/1"

[[open]]
id = "OPEN-KIN-1"
question = "The default physics step and Newton iteration budget"
owner = "Kinesis lead"
default = "2 ms; 4 iterations with warm start"
default_effect = "keeps-conservative-value"
decided_by = { kind = "measurement", ref = "The fidelity-throughput frontier at M2" }
blocks = ["M2 fidelity-throughput frontier"]
deadline = "M2"
asked_at = "M1"
note = ""
tracked_by = ""
decision_bead = "N16c-99"
pending_decision_bead = false
status = "open"
adr = ""
decision_digest = ""
aliases = []
confirmed_by_gate_register = false
"#;
    let err = parse_and_validate_bytes(
        sup_toml.as_bytes(),
        OPEN_PATH,
        Some(&ws),
        &LoadOptions::default(),
    )
    .expect_err("superseded decision_bead key must be rejected by rule 7");
    assert_eq!(err.rule, 7);
    assert_eq!(err.reason, HarnessReason::OpenNoDecisionBead);
}

#[test]
fn owner_rows() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");

    let phylum3 = reg.resolve("OPEN-PHYLUM-3").expect("OPEN-PHYLUM-3");
    assert_eq!(phylum3.owner, "Owner");
    assert_eq!(phylum3.decided_by.kind, DecidedByKind::Owner);
    assert_eq!(phylum3.deadline, Deadline::Milestone(Milestone::M2));
    assert_eq!(phylum3.asked_at, Some(Milestone::M1));

    let trac3 = reg.resolve("OPEN-TRAC-3").expect("OPEN-TRAC-3");
    assert_eq!(trac3.owner, "Project lead");
    assert_eq!(trac3.decided_by.kind, DecidedByKind::Owner);
    assert_eq!(trac3.deadline, Deadline::Milestone(Milestone::M4));
    assert_eq!(trac3.asked_at, Some(Milestone::M3));
    assert!(trac3.note.contains("OPEN-SINEW-1") && trac3.note.contains("OPEN-SENS-4"));
}

#[test]
fn kin_1_decided_without_frontier_record_rejected() {
    // Negative control 1 from N41-OPEN2: OPEN-KIN-1 marked `decided` with an ADR but
    // no recorded frontier measurement must fail rule 4 (OpenClosedWithoutRecord).
    let real = workspace_root();
    let ws = scratch_dir("kin1-no-frontier");
    let subs =
        fs::read_to_string(real.join("registries/subsystems.toml")).expect("read subsystems.toml");
    fs::write(ws.join("registries/subsystems.toml"), subs).expect("write subsystems.toml");
    fs::write(
        ws.join("docs/adr/ADR-KIN-1-fake.md"),
        "# ADR-KIN-1\n\nSigned by: Owner\n",
    )
    .expect("write fake ADR");

    let raw = fs::read_to_string(real.join(OPEN_PATH)).expect("read registries/open.toml");
    let marker = "id = \"OPEN-KIN-1\"";
    let idx = raw.find(marker).expect("OPEN-KIN-1 present");
    let next_row = raw[idx + marker.len()..]
        .find("[[open]]")
        .map_or(raw.len(), |off| idx + marker.len() + off);
    let mut kin1_block = raw[idx..next_row].to_owned();
    kin1_block = kin1_block.replacen("status = \"open\"", "status = \"decided\"", 1);
    kin1_block = kin1_block.replacen("adr = \"\"", "adr = \"ADR-KIN-1-fake\"", 1);
    let mutated = format!("schema = \"frob.open/1\"\n\n[[open]]\n{kin1_block}");
    fs::write(ws.join(OPEN_PATH), &mutated).expect("write mutated open.toml");

    let opts = LoadOptions {
        verify_records: true,
        verify_decision_beads: false,
        verify_lock: false,
        current_milestone: None,
        previous: None,
    };
    let err = parse_and_validate_bytes(mutated.as_bytes(), OPEN_PATH, Some(&ws), &opts)
        .expect_err("OPEN-KIN-1 decided without a frontier record must fail rule 4");
    assert_eq!(err.rule, 4);
    assert_eq!(err.reason, HarnessReason::OpenClosedWithoutRecord);
}

#[test]
fn default_changed_without_adr_rejected() {
    // Negative control 2 from N41-OPEN2: changing a recorded default in registries/open.toml
    // without an ADR (compared against the last recorded register state) must be refused.
    let real = workspace_root();
    let prev_reg = load_register(&real).expect("load current live register as previous state");
    let raw = fs::read_to_string(real.join(OPEN_PATH)).expect("read registries/open.toml");

    let mutated = raw.replacen(
        "default = \"2 ms; 4 iterations with warm start\"",
        "default = \"1 ms; 8 iterations with warm start\"",
        1,
    );
    assert_ne!(raw, mutated, "plant must alter OPEN-KIN-1 default");

    let opts = LoadOptions {
        verify_records: true,
        verify_decision_beads: false,
        verify_lock: false,
        current_milestone: None,
        previous: Some(prev_reg.clone()),
    };
    let err = parse_and_validate_bytes(mutated.as_bytes(), OPEN_PATH, Some(&real), &opts)
        .expect_err("changing OPEN-KIN-1 default without an ADR must be refused");
    assert_eq!(err.rule, 4);
    assert_eq!(err.reason, HarnessReason::OpenClosedWithoutRecord);

    // Positive control: recording an existing ADR allows the documented default update.
    let ws = scratch_dir("default-changed-with-adr");
    let subs =
        fs::read_to_string(real.join("registries/subsystems.toml")).expect("read subsystems.toml");
    fs::write(ws.join("registries/subsystems.toml"), subs).expect("write subsystems.toml");
    fs::write(
        ws.join("docs/adr/ADR-KIN-1-step.md"),
        "# ADR-KIN-1-step\n\nUpdates OPEN-KIN-1 default.\n",
    )
    .expect("write real ADR");

    let marker = "id = \"OPEN-KIN-1\"";
    let idx = mutated.find(marker).expect("OPEN-KIN-1 present");
    let next_row = mutated[idx + marker.len()..]
        .find("[[open]]")
        .map_or(mutated.len(), |off| idx + marker.len() + off);
    let mut kin1_block = mutated[idx..next_row].to_owned();
    kin1_block = kin1_block.replacen("adr = \"\"", "adr = \"ADR-KIN-1-step\"", 1);
    let with_adr = format!("schema = \"frob.open/1\"\n\n[[open]]\n{kin1_block}");

    let opts_with_prev = LoadOptions {
        verify_records: true,
        verify_decision_beads: false,
        verify_lock: false,
        current_milestone: None,
        previous: Some(prev_reg),
    };
    parse_and_validate_bytes(with_adr.as_bytes(), OPEN_PATH, Some(&ws), &opts_with_prev)
        .expect("default change accompanied by an existing ADR must load");
}
