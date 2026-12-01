#![deny(unsafe_code)]

//! Integration tests for `N41-OPEN1`: `registries/open.toml`, part 1 — the 17 open
//! questions of Lemma (6), Marrow (3), Skeleton (4, one closed), and Sinew (4).
//!
//! All tests filter to the four part-1 subsystems (`LEMMA`, `MARROW`, `SKEL`, `SINEW`) so
//! this suite remains green both standalone and as `N41-OPEN2` through `N41-OPEN8` append
//! the remaining rows up to 161. Never deletes files or directories (COMMON.md 9b).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::exit::open::{
    Deadline, DefaultEffect, LoadOptions, Milestone, OPEN_PATH, OpenQuestionRow, OpenStatus,
    check_printout_matches, load_register, parse_and_validate_bytes, workspace_root,
};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::reasons::HarnessReason;

const PART1_SUBSYSTEMS: &[&str] = &["LEMMA", "MARROW", "SKEL", "SINEW"];

const EXPECTED_PART1_IDS: &[&str] = &[
    "OPEN-LEMMA-1",
    "OPEN-LEMMA-2",
    "OPEN-LEMMA-3",
    "OPEN-LEMMA-4",
    "OPEN-LEMMA-5",
    "OPEN-LEMMA-6",
    "OPEN-MARROW-1",
    "OPEN-MARROW-2",
    "OPEN-MARROW-3",
    "OPEN-SKEL-1",
    "OPEN-SKEL-2",
    "OPEN-SKEL-3",
    "OPEN-SKEL-4",
    "OPEN-SINEW-1",
    "OPEN-SINEW-2",
    "OPEN-SINEW-3",
    "OPEN-SINEW-4",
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
        .join(format!("open-part1-{label}-{nanos}-{seq}"));
    fs::create_dir_all(dir.join("registries")).expect("mkdir scratch registries");
    fs::create_dir_all(dir.join("docs/adr")).expect("mkdir scratch docs/adr");
    dir
}

fn part1_rows<'a>(rows: &'a [OpenQuestionRow]) -> Vec<&'a OpenQuestionRow> {
    rows.iter()
        .filter(|r| PART1_SUBSYSTEMS.contains(&r.subsystem_code()))
        .collect()
}

fn load_tracker_keys(root: &Path) -> BTreeSet<String> {
    let raw =
        fs::read_to_string(root.join(".beads/issues.jsonl")).expect("read .beads/issues.jsonl");
    let mut keys = BTreeSet::new();
    for line in raw.lines() {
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
fn seventeen_rows_load() {
    let root = workspace_root();
    let reg = load_register(&root).expect("registries/open.toml must load cleanly");
    let p1 = part1_rows(&reg.rows);
    assert_eq!(p1.len(), 17, "N41-OPEN1 must populate exactly 17 rows");

    let closed_count = p1.iter().filter(|r| r.status == OpenStatus::Closed).count();
    let open_count = p1.iter().filter(|r| r.status == OpenStatus::Open).count();
    assert_eq!(
        closed_count, 1,
        "exactly 1 row (OPEN-SKEL-1) is closed at entry"
    );
    assert_eq!(open_count, 16, "exactly 16 rows are open at entry");

    for row in &p1 {
        assert!(!row.id.trim().is_empty());
        assert!(!row.question.trim().is_empty());
        assert!(!row.owner.trim().is_empty());
        assert!(!row.default.trim().is_empty());
        assert!(!row.decided_by.reference.trim().is_empty());
        assert!(!row.blocks.is_empty());
    }

    // Printout docs/delivery/open-questions.md matches fresh generation from registries/open.toml.
    check_printout_matches(&root)
        .expect("committed docs/delivery/open-questions.md must match registries/open.toml");
}

#[test]
fn ids_match_expected_set() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let p1 = part1_rows(&reg.rows);

    let actual_ids: BTreeSet<&str> = p1.iter().map(|r| r.id.as_str()).collect();
    let expected_ids: BTreeSet<&str> = EXPECTED_PART1_IDS.iter().copied().collect();
    assert_eq!(
        actual_ids, expected_ids,
        "part-1 identifiers must match LEMMA-1..6, MARROW-1..3, SKEL-1..4, SINEW-1..4"
    );

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for row in &p1 {
        *counts.entry(row.subsystem_code()).or_default() += 1;
    }
    assert_eq!(counts.get("LEMMA"), Some(&6));
    assert_eq!(counts.get("MARROW"), Some(&3));
    assert_eq!(counts.get("SKEL"), Some(&4));
    assert_eq!(counts.get("SINEW"), Some(&4));
}

#[test]
fn skel_1_is_tombstoned() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let skel1 = reg
        .resolve("OPEN-SKEL-1")
        .expect("OPEN-SKEL-1 must exist in registries/open.toml");

    assert_eq!(skel1.status, OpenStatus::Closed);
    assert_eq!(skel1.adr, "ADR-SKEL-02");
    assert_eq!(skel1.default_effect, DefaultEffect::None);
    assert!(skel1.is_non_blocking());
    assert_eq!(skel1.deadline, Deadline::None);

    // Negative control 1: entering a second question under OPEN-SKEL-1 must fail rule 5 (OpenIdReused).
    let raw = fs::read_to_string(root.join(OPEN_PATH)).expect("read registries/open.toml");
    let reused = format!(
        "{raw}\n[[open]]\nid = \"OPEN-SKEL-1\"\nquestion = \"Reused identifier attempt\"\n\
         owner = \"Skeleton lead\"\ndefault = \"Removed\"\ndefault_effect = \"removes-capability\"\n\
         decided_by = {{ kind = \"adr\", ref = \"ADR-SKEL-99\" }}\nblocks = [\"nothing\"]\n\
         deadline = \"none\"\nasked_at = \"\"\nnote = \"\"\ntracked_by = \"\"\n\
         decision_bead = \"\"\npending_decision_bead = false\nstatus = \"open\"\nadr = \"\"\n\
         decision_digest = \"\"\naliases = []\nconfirmed_by_gate_register = false\n"
    );
    let err = parse_and_validate_bytes(
        reused.as_bytes(),
        OPEN_PATH,
        Some(&root),
        &LoadOptions::default(),
    )
    .expect_err("reusing tombstoned OPEN-SKEL-1 must be refused");
    assert_eq!(err.rule, 5);
    assert_eq!(err.reason, HarnessReason::OpenIdReused);
}

#[test]
fn decision_beads_resolve() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let p1 = part1_rows(&reg.rows);
    let tracker_keys = load_tracker_keys(&root);

    let mut blocking_count = 0usize;
    for row in &p1 {
        if row.status == OpenStatus::Closed {
            assert!(
                row.note.contains("BD-057") && tracker_keys.contains("BD-057"),
                "OPEN-SKEL-1 note must reference BD-057"
            );
            continue;
        }
        if row.is_non_blocking() {
            // The two rows that block nothing name the bead(s) whose considerations carry them.
            match row.id.as_str() {
                "OPEN-MARROW-2" => {
                    assert!(row.note.contains("N13-13") && row.note.contains("BD-056"));
                    assert!(tracker_keys.contains("N13-13"));
                    assert!(tracker_keys.contains("BD-056"));
                }
                "OPEN-SKEL-4" => {
                    assert!(row.note.contains("BD-055"));
                    assert!(tracker_keys.contains("BD-055"));
                }
                other => panic!("unexpected non-blocking open row `{other}` in part 1"),
            }
        } else {
            blocking_count += 1;
            assert!(
                !row.decision_bead.trim().is_empty(),
                "blocking row `{}` must name a decision_bead",
                row.id
            );
            assert!(
                tracker_keys.contains(&row.decision_bead),
                "decision_bead `{}` on `{}` must exist in .beads/issues.jsonl",
                row.decision_bead,
                row.id
            );
        }
    }
    assert_eq!(blocking_count, 14, "expected 14 blocking rows in N41-OPEN1");

    // Negative control 3: a blocking row with its decision_bead removed must fail rule 7.
    let raw = fs::read_to_string(root.join(OPEN_PATH)).expect("read registries/open.toml");
    let mutated = raw.replacen("decision_bead = \"N12-23\"", "decision_bead = \"\"", 1);
    assert_ne!(
        raw, mutated,
        "plant must remove decision_bead from OPEN-LEMMA-1"
    );
    let err = parse_and_validate_bytes(
        mutated.as_bytes(),
        OPEN_PATH,
        Some(&root),
        &LoadOptions::default(),
    )
    .expect_err("blocking row with empty decision_bead must fail rule 7");
    assert_eq!(err.rule, 7);
    assert_eq!(err.reason, HarnessReason::OpenNoDecisionBead);
}

#[test]
fn deadline_matches_gate_milestone() {
    let root = workspace_root();
    let open_reg = load_register(&root).expect("load registries/open.toml");
    let gate_reg = GateRegistry::load(&root).expect("load registries/gates.toml");

    // Explicit known-answer gate milestone assertions named in N41-OPEN1 test plan plus
    // all other gate-linked part-1 rows.
    let expected_links: &[(&str, &str, Milestone)] = &[
        ("OPEN-LEMMA-1", "INT-FLN-01", Milestone::M5),
        ("OPEN-LEMMA-2", "GATE-LEMMA-05", Milestone::M5),
        ("OPEN-LEMMA-3", "GATE-LEMMA-05", Milestone::M5),
        ("OPEN-LEMMA-4", "GATE-LEMMA-04", Milestone::M4),
        ("OPEN-LEMMA-6", "GATE-LEMMA-02", Milestone::M5),
        ("OPEN-MARROW-1", "GATE-MARROW-01", Milestone::M1),
        ("OPEN-MARROW-3", "GATE-MARROW-05", Milestone::M2),
        ("OPEN-SINEW-2", "GATE-SINEW-04", Milestone::M2),
        ("OPEN-SINEW-3", "GATE-SINEW-05", Milestone::M1),
    ];

    for &(open_id, gate_id, expected_m) in expected_links {
        let open_row = open_reg
            .resolve(open_id)
            .unwrap_or_else(|| panic!("missing `{open_id}`"));
        assert_eq!(
            open_row.deadline,
            Deadline::Milestone(expected_m),
            "`{open_id}` deadline must be `{expected_m}`"
        );
        assert!(
            open_row.blocks.iter().any(|b| b == gate_id),
            "`{open_id}` must list `{gate_id}` in blocks"
        );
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
}

#[test]
fn no_default_adds_claim() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let p1 = part1_rows(&reg.rows);

    for row in &p1 {
        if row.status == OpenStatus::Closed {
            assert_eq!(row.default_effect, DefaultEffect::None);
        } else {
            assert!(
                matches!(
                    row.default_effect,
                    DefaultEffect::RemovesClaim
                        | DefaultEffect::RemovesCapability
                        | DefaultEffect::LabelsResult
                        | DefaultEffect::Refuses
                        | DefaultEffect::KeepsConservativeValue
                ),
                "open row `{}` must have a fail-closed default_effect, found {:?}",
                row.id,
                row.default_effect
            );
        }
    }

    // Negative control: substituting a claim-adding default_effect must fail rule 2.
    let raw = fs::read_to_string(root.join(OPEN_PATH)).expect("read registries/open.toml");
    let mutated = raw.replacen(
        "default_effect = \"removes-claim\"",
        "default_effect = \"adds-claim\"",
        1,
    );
    assert_ne!(raw, mutated);
    let err = parse_and_validate_bytes(
        mutated.as_bytes(),
        OPEN_PATH,
        Some(&root),
        &LoadOptions::default(),
    )
    .expect_err("adds-claim default_effect must be rejected by rule 2");
    assert_eq!(err.rule, 2);
    assert_eq!(err.reason, HarnessReason::OpenDefaultAddsClaim);
}

#[test]
fn lemma_1_decided_without_admission_record_rejected() {
    // Negative control 2 from N41-OPEN1: OPEN-LEMMA-1 marked `decided` with an ADR but
    // no INT-FLN-01 admission record under receipts/admissions/INT-FLN-01 must fail rule 4.
    let real = workspace_root();
    let ws = scratch_dir("lemma1-no-admission");
    let subs =
        fs::read_to_string(real.join("registries/subsystems.toml")).expect("read subsystems.toml");
    fs::write(ws.join("registries/subsystems.toml"), subs).expect("write subsystems.toml");
    fs::write(
        ws.join("docs/adr/ADR-LEMMA-1-fake.md"),
        "# ADR-LEMMA-1\n\nSigned by: Owner\n",
    )
    .expect("write fake ADR");

    let raw = fs::read_to_string(real.join(OPEN_PATH)).expect("read registries/open.toml");
    // Isolate OPEN-LEMMA-1 into a single-row register so this scratch-workspace test stays
    // independent of unrelated `decided` rows added by N41-OPEN6/7.
    let marker = "id = \"OPEN-LEMMA-1\"";
    let idx = raw.find(marker).expect("OPEN-LEMMA-1 present");
    let next_row = raw[idx + marker.len()..]
        .find("[[open]]")
        .map_or(raw.len(), |off| idx + marker.len() + off);
    let mut lemma1_block = raw[idx..next_row].to_owned();
    lemma1_block = lemma1_block.replacen("status = \"open\"", "status = \"decided\"", 1);
    lemma1_block = lemma1_block.replacen("adr = \"\"", "adr = \"ADR-LEMMA-1-fake\"", 1);
    let mutated = format!("schema = \"frob.open/1\"\n\n[[open]]\n{lemma1_block}");
    fs::write(ws.join(OPEN_PATH), &mutated).expect("write mutated open.toml");

    let opts = LoadOptions {
        verify_records: true,
        verify_decision_beads: false,
        verify_lock: false,
        current_milestone: None,
        previous: None,
    };
    let err = parse_and_validate_bytes(mutated.as_bytes(), OPEN_PATH, Some(&ws), &opts).expect_err(
        "OPEN-LEMMA-1 marked decided without INT-FLN-01 admission record must fail rule 4",
    );
    assert_eq!(err.rule, 4);
    assert_eq!(err.reason, HarnessReason::OpenClosedWithoutRecord);
}
