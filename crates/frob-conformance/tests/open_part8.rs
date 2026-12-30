#![deny(unsafe_code)]

//! Integration tests for `N41-OPEN8`: `registries/open.toml`, part 8 — the 20 open
//! questions of Program (`OPEN-PROG-1..5`, `OPEN-GAUNT-1`), adopted Gauntlet
//! (`OPEN-GAUNT-2..8`), and adopted Ten-fold (`OPEN-TENFOLD-3..9`), plus the two
//! aliases (`OPEN-TENFOLD-1`, `OPEN-TENFOLD-2`) resolving to `OPEN-PROG-2`.
//!
//! All tests filter to the three part-8 codes (`PROG`, `GAUNT`, `TENFOLD`) so this
//! suite stays green as `N41-OPEN6` and `N41-OPEN7` append their remaining rows.
//! Nothing is deleted.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::exit::open::{
    ADOPTED_IDS, Deadline, DecidedByKind, DefaultEffect, LoadOptions, Milestone, OPEN_PATH,
    OpenQuestionRow, OpenRegister, OpenStatus, PROG_2_REQUIRED_ALIASES,
    check_independently_accepted_allowed, check_m3_exit_tenfold_4_allowed, check_printout_matches,
    load_register, parse_and_validate_bytes, take_default, workspace_root,
};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::known_answers::{Eligibility, ValidationOptions, load_and_validate};
use frob_conformance::reasons::HarnessReason;
use frob_core::testkit::registry::{Observed, Tolerance, assert_ka};

const PART8_CODES: &[&str] = &["PROG", "GAUNT", "TENFOLD"];

const EXPECTED_PART8_IDS: &[&str] = &[
    "OPEN-PROG-1",
    "OPEN-PROG-2",
    "OPEN-PROG-3",
    "OPEN-PROG-4",
    "OPEN-PROG-5",
    "OPEN-GAUNT-1",
    "OPEN-GAUNT-2",
    "OPEN-GAUNT-3",
    "OPEN-GAUNT-4",
    "OPEN-GAUNT-5",
    "OPEN-GAUNT-6",
    "OPEN-GAUNT-7",
    "OPEN-GAUNT-8",
    "OPEN-TENFOLD-3",
    "OPEN-TENFOLD-4",
    "OPEN-TENFOLD-5",
    "OPEN-TENFOLD-6",
    "OPEN-TENFOLD-7",
    "OPEN-TENFOLD-8",
    "OPEN-TENFOLD-9",
];

/// The ten owner rows in part 8, paired with their decision bead in unit N41.
const OWNER_ROWS: &[(&str, &str)] = &[
    ("OPEN-PROG-1", "N41-05"),
    ("OPEN-PROG-2", "N41-06"),
    ("OPEN-PROG-3", "N41-07"),
    ("OPEN-PROG-4", "N41-08"),
    ("OPEN-PROG-5", "N41-09"),
    ("OPEN-GAUNT-1", "N41-10"),
    ("OPEN-TENFOLD-3", "N41-15"),
    ("OPEN-TENFOLD-4", "N41-15"),
    ("OPEN-TENFOLD-6", "N41-15"),
    ("OPEN-TENFOLD-8", "N41-15"),
];

/// The three `per-row` rows in part 8, paired with their expected `tracked_by` query.
const PER_ROW_ROWS: &[(&str, &str)] = &[
    ("OPEN-GAUNT-2", "known-answers:missing-tolerance"),
    ("OPEN-GAUNT-3", "known-answers:missing-control"),
    ("OPEN-GAUNT-6", "reconciliation:flagged-unreconciled"),
];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn part8_rows(rows: &[OpenQuestionRow]) -> Vec<&OpenQuestionRow> {
    rows.iter()
        .filter(|r| PART8_CODES.contains(&r.subsystem_code()))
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

/// Extract the literal committed `[[open]]` blocks for Part 8 from `registries/open.toml`, with the
/// `[[owner_input]]` rows that name one of its questions (loader rule 10 wants an open question of
/// the owner in the calendar), into a standalone `frob.open/1` TOML document containing no other part.
fn extract_part8_only_toml(root: &Path) -> String {
    let raw = fs::read_to_string(root.join(OPEN_PATH)).expect("read registries/open.toml");
    let mut out = String::from("schema = \"frob.open/1\"\n");
    for block in raw.split("\n[[open]]\n").skip(1) {
        let trimmed = block.trim_end();
        let first_line = trimmed.lines().next().unwrap_or("");
        let is_part8 = PART8_CODES
            .iter()
            .any(|code| first_line.starts_with(&format!("id = \"OPEN-{code}-")));
        if is_part8 {
            out.push_str("\n[[open]]\n");
            // Strip any trailing section banner belonging to a subsequent part.
            for line in trimmed.lines() {
                if line.starts_with("# =====") || line.starts_with("# Part ") {
                    break;
                }
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    for block in raw.split("\n[[owner_input]]\n").skip(1) {
        let row = block.split("\n[[").next().unwrap_or(block).trim_end();
        let is_part8 = PART8_CODES
            .iter()
            .any(|code| row.contains(&format!("\nquestion = \"OPEN-{code}-")));
        if is_part8 {
            out.push_str("\n[[owner_input]]\n");
            out.push_str(row);
            out.push('\n');
        }
    }
    out
}

fn scratch_workspace(tag: &str, open_toml: &str, real_root: &Path) -> PathBuf {
    let n = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "open-part8-{tag}-{}-{n}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(dir.join("registries")).expect("mkdir registries");
    fs::create_dir_all(dir.join("docs/adr/templates")).expect("mkdir docs/adr/templates");
    fs::create_dir_all(dir.join("docs/delivery")).expect("mkdir docs/delivery");
    fs::write(dir.join(OPEN_PATH), open_toml.as_bytes()).expect("write scratch open.toml");
    fs::copy(
        real_root.join("registries/subsystems.toml"),
        dir.join("registries/subsystems.toml"),
    )
    .expect("copy subsystems.toml");
    fs::copy(
        real_root.join("registries/open.lock"),
        dir.join("registries/open.lock"),
    )
    .expect("copy open.lock");
    let tracker_keys = load_tracker_keys(real_root);
    let mut bead_list = String::new();
    for k in &tracker_keys {
        bead_list.push_str(k);
        bead_list.push('\n');
    }
    fs::write(dir.join("registries/tracker_beads.txt"), bead_list).expect("write tracker_beads");
    let tpl = real_root.join("docs/adr/templates/open-default.md");
    if tpl.is_file() {
        fs::copy(&tpl, dir.join("docs/adr/templates/open-default.md"))
            .expect("copy open-default.md");
    }
    dir
}

fn strict_plain_options() -> LoadOptions {
    LoadOptions {
        verify_records: true,
        verify_decision_beads: true,
        verify_lock: true,
        current_milestone: None,
        previous: None,
    }
}

#[test]
fn twenty_rows_two_aliases() {
    let root = workspace_root();
    let reg = load_register(&root).expect("registries/open.toml must load cleanly");
    let p8 = part8_rows(&reg.rows);
    assert_eq!(p8.len(), 20, "N41-OPEN8 must populate exactly 20 rows");

    let mut alias_count = 0usize;
    for row in &p8 {
        assert_eq!(
            row.status,
            OpenStatus::Open,
            "`{}` must be open at entry",
            row.id
        );
        assert!(!row.question.trim().is_empty(), "`{}` question", row.id);
        assert!(!row.owner.trim().is_empty(), "`{}` owner", row.id);
        assert!(!row.default.trim().is_empty(), "`{}` default", row.id);
        assert!(
            !row.decided_by.reference.trim().is_empty(),
            "`{}` decided_by.ref",
            row.id
        );
        assert!(!row.blocks.is_empty(), "`{}` blocks", row.id);
        assert_ne!(
            row.default_effect,
            DefaultEffect::None,
            "open row `{}` must have a fail-closed default_effect",
            row.id
        );
        assert_eq!(
            row.asked_at,
            row.effective_asked_at(),
            "`{}` asked_at",
            row.id
        );
        assert!(row.adr.is_empty(), "`{}` adr empty at entry", row.id);
        assert!(
            row.decision_digest.is_empty(),
            "`{}` decision_digest empty at entry",
            row.id
        );
        alias_count += row.aliases.len();
    }
    assert_eq!(
        alias_count, 2,
        "N41-OPEN8 must carry exactly two aliases (OPEN-TENFOLD-1 and OPEN-TENFOLD-2 on OPEN-PROG-2)"
    );

    // Every blocking gate cited in Part 8 that exists in registries/gates.toml has a milestone
    // at or after the question's deadline.
    let gate_reg = GateRegistry::load(&root).expect("load registries/gates.toml");
    for (open_id, gate_id, deadline_m) in [
        ("OPEN-PROG-2", "GATE-TENFOLD-05", Milestone::M2),
        ("OPEN-PROG-4", "GATE-CORTEX-12", Milestone::M1),
        ("OPEN-PROG-4", "GATE-ATEL-07", Milestone::M1),
        ("OPEN-GAUNT-1", "GATE-GROUND-10", Milestone::M5),
        ("OPEN-GAUNT-4", "GATE-GAUNT-05", Milestone::M0),
        ("OPEN-TENFOLD-3", "GATE-TENFOLD-04", Milestone::M2),
        ("OPEN-TENFOLD-4", "GATE-TENFOLD-06", Milestone::M2),
        ("OPEN-TENFOLD-4", "GATE-TENFOLD-07", Milestone::M2),
        ("OPEN-TENFOLD-5", "GATE-TENFOLD-04", Milestone::M3),
        ("OPEN-TENFOLD-7", "GATE-TENFOLD-01", Milestone::M0),
    ] {
        let row = reg.resolve(open_id).expect(open_id);
        assert_eq!(
            row.deadline,
            Deadline::Milestone(deadline_m),
            "`{open_id}` deadline"
        );
        assert!(
            row.blocks.iter().any(|b| b == gate_id),
            "`{open_id}` must list `{gate_id}` in blocks"
        );
        let gate = gate_reg
            .get(gate_id)
            .unwrap_or_else(|| panic!("gate `{gate_id}` missing from registries/gates.toml"));
        let max_gate_m = gate
            .effective_parts()
            .into_iter()
            .filter_map(|p| Milestone::parse(&p.milestone))
            .max()
            .unwrap_or_else(|| panic!("gate `{gate_id}` has no parseable milestone"));
        assert!(
            deadline_m <= max_gate_m,
            "`{open_id}` deadline {deadline_m} must not be after `{gate_id}` milestone {max_gate_m}"
        );
    }

    check_printout_matches(&root)
        .expect("committed docs/delivery/open-questions.md must match registries/open.toml");
}

#[test]
fn ids_match_expected_set() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let p8 = part8_rows(&reg.rows);

    let actual: BTreeSet<&str> = p8.iter().map(|r| r.id.as_str()).collect();
    let expected: BTreeSet<&str> = EXPECTED_PART8_IDS.iter().copied().collect();
    assert_eq!(
        actual, expected,
        "part-8 identifiers must be PROG-1..5, GAUNT-1..8, TENFOLD-3..9"
    );

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for row in &p8 {
        *counts.entry(row.subsystem_code()).or_default() += 1;
    }
    assert_eq!(counts.get("PROG"), Some(&5));
    assert_eq!(counts.get("GAUNT"), Some(&8));
    assert_eq!(counts.get("TENFOLD"), Some(&7));

    // All 14 adopted rows from §38 and §39 live in Part 8.
    for &adopted_id in ADOPTED_IDS {
        assert!(
            actual.contains(adopted_id),
            "adopted row `{adopted_id}` must be defined in Part 8"
        );
    }
    // Aliases must never appear as primary row IDs.
    for &alias in PROG_2_REQUIRED_ALIASES {
        assert!(
            !actual.contains(alias),
            "alias `{alias}` must not be a primary row ID"
        );
    }
}

#[test]
fn part_loads_alone() {
    let root = workspace_root();
    let standalone_toml = extract_part8_only_toml(&root);
    let scratch = scratch_workspace("alone", &standalone_toml, &root);

    let reg = load_register(&scratch).expect(
        "Part 8 alone must pass plain load (rules 1..7, 9 and 10) with no other part present",
    );
    assert_eq!(reg.rows.len(), 20, "standalone Part 8 holds 20 rows");
    assert_eq!(
        reg.alias_to_id.len(),
        2,
        "standalone Part 8 holds 2 aliases"
    );
    assert_eq!(
        reg.resolve("OPEN-TENFOLD-1").map(|r| r.id.as_str()),
        Some("OPEN-PROG-2")
    );
    assert_eq!(
        reg.resolve("OPEN-TENFOLD-2").map(|r| r.id.as_str()),
        Some("OPEN-PROG-2")
    );
}

#[test]
fn per_row_rows_have_tracked_by() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let p8 = part8_rows(&reg.rows);

    let per_row_ids: BTreeSet<&str> = p8
        .iter()
        .filter(|r| r.deadline == Deadline::PerRow)
        .map(|r| r.id.as_str())
        .collect();
    let expected_per_row: BTreeSet<&str> = PER_ROW_ROWS.iter().map(|&(id, _)| id).collect();
    assert_eq!(
        per_row_ids, expected_per_row,
        "exactly OPEN-GAUNT-2, OPEN-GAUNT-3, OPEN-GAUNT-6 have deadline = per-row"
    );

    for &(id, expected_query) in PER_ROW_ROWS {
        let row = reg.resolve(id).expect(id);
        assert_eq!(row.deadline, Deadline::PerRow, "`{id}` deadline");
        assert_eq!(row.asked_at, None, "`{id}` per-row asked_at must be empty");
        assert_eq!(
            row.tracked_by, expected_query,
            "`{id}` tracked_by query must match"
        );
        assert!(!row.tracked_by.trim().is_empty());
    }

    assert!(
        reg.resolve("OPEN-GAUNT-2")
            .expect("OPEN-GAUNT-2")
            .blocks
            .iter()
            .any(|b| b == "GATE-GAUNT-02")
    );
    assert!(
        reg.resolve("OPEN-GAUNT-3")
            .expect("OPEN-GAUNT-3")
            .blocks
            .iter()
            .any(|b| b == "GATE-GAUNT-01")
    );

    // OPEN-TENFOLD-9 is the single non-blocking `deadline = "none"` row in Part 8.
    let tenfold9 = reg.resolve("OPEN-TENFOLD-9").expect("OPEN-TENFOLD-9");
    assert!(tenfold9.is_non_blocking());
    assert_eq!(tenfold9.deadline, Deadline::None);
    assert_eq!(tenfold9.asked_at, None);
    assert!(tenfold9.decision_bead.is_empty());
    assert!(
        tenfold9.note.contains("N39a-21")
            && tenfold9.note.contains("N39b-07")
            && tenfold9.note.contains("BD-430")
    );

    // Negative control: clearing `tracked_by` on a `per-row` row fails rule 3 on plain load.
    let broken = extract_part8_only_toml(&root).replacen(
        "tracked_by = \"known-answers:missing-tolerance\"",
        "tracked_by = \"\"",
        1,
    );
    let err = parse_and_validate_bytes(
        broken.as_bytes(),
        OPEN_PATH,
        Some(&root),
        &strict_plain_options(),
    )
    .expect_err("per-row question with empty tracked_by must fail load");
    assert_eq!(err.rule, 3);
    assert_eq!(err.reason, HarnessReason::OpenRuleBroken);
    assert_eq!(err.row.as_deref(), Some("OPEN-GAUNT-2"));
}

#[test]
fn aliases_resolve_to_prog_2() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");

    let prog2 = reg.resolve("OPEN-PROG-2").expect("OPEN-PROG-2");
    assert_eq!(prog2.id, "OPEN-PROG-2");
    assert_eq!(
        prog2.aliases,
        vec!["OPEN-TENFOLD-1".to_owned(), "OPEN-TENFOLD-2".to_owned()]
    );

    for &alias in PROG_2_REQUIRED_ALIASES {
        let resolved = reg
            .resolve(alias)
            .unwrap_or_else(|| panic!("alias `{alias}` must resolve"));
        assert_eq!(
            resolved.id, "OPEN-PROG-2",
            "alias `{alias}` must resolve to OPEN-PROG-2"
        );
    }

    // Negative control: adding a primary row colliding with alias `OPEN-TENFOLD-1` fails rule 5.
    let mut colliding = extract_part8_only_toml(&root);
    colliding.push_str(
        "\n[[open]]\n\
         id = \"OPEN-TENFOLD-1\"\n\
         question = \"Duplicate primary row colliding with alias\"\n\
         owner = \"Owner\"\n\
         default = \"Refused\"\n\
         default_effect = \"refuses\"\n\
         decided_by = { kind = \"owner\", ref = \"N41-06\" }\n\
         blocks = [\"GATE-TENFOLD-05\"]\n\
         deadline = \"M2\"\n\
         asked_at = \"M1\"\n\
         note = \"\"\n\
         tracked_by = \"\"\n\
         decision_bead = \"N41-06\"\n\
         pending_decision_bead = false\n\
         status = \"open\"\n\
         adr = \"\"\n\
         decision_digest = \"\"\n\
         aliases = []\n\
         confirmed_by_gate_register = false\n",
    );
    let err = parse_and_validate_bytes(
        colliding.as_bytes(),
        OPEN_PATH,
        Some(&root),
        &strict_plain_options(),
    )
    .expect_err("primary ID colliding with an alias must be refused under rule 5");
    assert_eq!(err.rule, 5);
    assert_eq!(err.reason, HarnessReason::OpenIdReused);
}

#[test]
fn owner_rows_link_to_this_unit() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let tracker_keys = load_tracker_keys(&root);

    let actual_owners: BTreeSet<&str> = part8_rows(&reg.rows)
        .into_iter()
        .filter(|r| r.owner == "Owner")
        .map(|r| r.id.as_str())
        .collect();
    let expected_owners: BTreeSet<&str> = OWNER_ROWS.iter().map(|&(id, _)| id).collect();
    assert_eq!(
        actual_owners, expected_owners,
        "part 8 must have the exact ten Owner rows"
    );

    for &(id, expected_bead) in OWNER_ROWS {
        let row = reg.resolve(id).expect(id);
        assert_eq!(row.owner, "Owner", "`{id}` owner");
        assert_eq!(
            row.decided_by.kind,
            DecidedByKind::Owner,
            "`{id}` decided_by.kind must be owner"
        );
        assert!(
            row.decision_bead.starts_with("N41-"),
            "`{id}` decision_bead `{}` must belong to unit N41",
            row.decision_bead
        );
        assert_eq!(row.decision_bead, expected_bead, "`{id}` decision_bead");
        assert!(
            !row.pending_decision_bead,
            "`{id}` decision bead must not be pending"
        );
        assert!(
            row.note.contains("default cost: "),
            "`{id}` note must carry the cost of its default: {}",
            row.note
        );
    }

    // Every non-empty decision_bead in Part 8 exists (and is not superseded) in the tracker.
    for row in part8_rows(&reg.rows) {
        assert!(!row.pending_decision_bead, "`{}` not pending", row.id);
        if !row.decision_bead.is_empty() {
            assert!(
                tracker_keys.contains(&row.decision_bead),
                "decision_bead `{}` on `{}` must exist in .beads/issues.jsonl",
                row.decision_bead,
                row.id
            );
        }
    }

    // OPEN-PROG-1 records its M0 deadline and its second asking before the M7 pin freeze.
    let prog1 = reg.resolve("OPEN-PROG-1").expect("OPEN-PROG-1");
    assert_eq!(prog1.deadline, Deadline::Milestone(Milestone::M0));
    assert_eq!(prog1.asked_at, Some(Milestone::M0));
    assert!(prog1.note.contains("M7 pin freeze") && prog1.note.contains("require OPEN-PROG-1"));

    // Exact ten-fold constants carried on OPEN-TENFOLD-8 and OPEN-TENFOLD-3 for N41-04 cross-check.
    let tenfold8 = reg.resolve("OPEN-TENFOLD-8").expect("OPEN-TENFOLD-8");
    for needle in [
        "thresholds 3 and 10",
        "guard floor 5",
        "tie factor 1.5",
        "margin 0.05",
        "four confirmatory cells",
    ] {
        assert!(
            tenfold8.question.contains(needle),
            "OPEN-TENFOLD-8 question must carry `{needle}`"
        );
    }
    let tenfold3 = reg.resolve("OPEN-TENFOLD-3").expect("OPEN-TENFOLD-3");
    assert!(tenfold3.default.contains("40 device-hours per stratum"));
    assert!(tenfold3.default.contains("rival: internally advocated"));
}

#[test]
fn tenfold_4_blocks_m3_exit() {
    let root = workspace_root();
    let mut reg = load_register(&root).expect("load registries/open.toml");
    let row = reg.resolve("OPEN-TENFOLD-4").expect("OPEN-TENFOLD-4");

    assert_eq!(row.blocks, vec!["GATE-TENFOLD-06", "GATE-TENFOLD-07"]);
    assert_eq!(row.deadline, Deadline::Milestone(Milestone::M2));
    assert_eq!(row.asked_at, Some(Milestone::M1));
    assert_eq!(row.default_effect, DefaultEffect::Refuses);
    assert!(
        row.default.contains("not run") && row.default.contains("M3 does not exit"),
        "OPEN-TENFOLD-4 default must leave the gate `not run` and block M3 exit: {}",
        row.default
    );

    // Negative control: M3 exit attempted with OPEN-TENFOLD-4 at its default and no gate record
    // is blocked with `open-default-blocks-exit` naming OPEN-TENFOLD-4 and GATE-TENFOLD-06.
    let err_open = check_m3_exit_tenfold_4_allowed(&reg, false)
        .expect_err("M3 exit must be blocked while OPEN-TENFOLD-4 is open and gate has no record");
    assert_eq!(err_open.reason, HarnessReason::OpenDefaultBlocksExit);
    assert_eq!(err_open.row.as_deref(), Some("OPEN-TENFOLD-4"));
    assert!(err_open.message.contains("OPEN-TENFOLD-4"));
    assert!(err_open.message.contains("GATE-TENFOLD-06"));

    // Taking the default on a scratch copy writes the default ADR and marks the row `defaulted`,
    // and M3 exit STILL remains blocked until the partial gate has a record.
    let scratch = scratch_workspace("tenfold4-default", &extract_part8_only_toml(&root), &root);
    let def = take_default(&scratch, "OPEN-TENFOLD-4", Milestone::M2)
        .expect("taking OPEN-TENFOLD-4 default at M2 succeeds");
    assert_eq!(def.status_after, OpenStatus::Defaulted);
    assert!(scratch.join(&def.adr_path).is_file());
    let reg_after_default =
        load_register(&scratch).expect("reload scratch register after taking default");
    let err_defaulted = check_m3_exit_tenfold_4_allowed(&reg_after_default, false)
        .expect_err("defaulted OPEN-TENFOLD-4 with no gate record must still block M3 exit");
    assert_eq!(err_defaulted.reason, HarnessReason::OpenDefaultBlocksExit);
    assert_eq!(err_defaulted.row.as_deref(), Some("OPEN-TENFOLD-4"));

    // An approval (`decided`) with NO gate record still does NOT clear the block.
    reg.resolve_mut("OPEN-TENFOLD-4")
        .expect("OPEN-TENFOLD-4")
        .status = OpenStatus::Decided;
    let err_approved_unrun = check_m3_exit_tenfold_4_allowed(&reg, false)
        .expect_err("approval with no GATE-TENFOLD-06 record must NOT clear M3 exit");
    assert_eq!(
        err_approved_unrun.reason,
        HarnessReason::OpenDefaultBlocksExit
    );
    assert_eq!(err_approved_unrun.row.as_deref(), Some("OPEN-TENFOLD-4"));

    // Once the partial gate has a record (either default-class strata measured and others
    // `not run` with reason per N41-15, or approval followed by the run), the block clears.
    check_m3_exit_tenfold_4_allowed(&reg_after_default, true)
        .expect("default-class strata recorded clears the M3 exit block");
    check_m3_exit_tenfold_4_allowed(&reg, true)
        .expect("approval plus recorded gate clears the M3 exit block");

    // Empty register fails closed too.
    let empty = OpenRegister::default();
    let err_absent = check_m3_exit_tenfold_4_allowed(&empty, false)
        .expect_err("missing OPEN-TENFOLD-4 with no gate record must fail closed");
    assert_eq!(err_absent.reason, HarnessReason::OpenDefaultBlocksExit);
}

#[test]
fn independently_accepted_refused_while_prog_2_at_default() {
    // Negative control: a result worded "independently accepted" while OPEN-PROG-2 is at default.
    let root = workspace_root();
    let mut reg = load_register(&root).expect("load registries/open.toml");

    let err_open = check_independently_accepted_allowed(&reg)
        .expect_err("independently accepted must be refused while OPEN-PROG-2 is open");
    assert_eq!(err_open.rule, 2);
    assert_eq!(err_open.reason, HarnessReason::OpenDefaultAddsClaim);
    assert_eq!(err_open.row.as_deref(), Some("OPEN-PROG-2"));

    reg.resolve_mut("OPEN-TENFOLD-1")
        .expect("alias OPEN-TENFOLD-1 resolves mutably to OPEN-PROG-2")
        .status = OpenStatus::Defaulted;
    let err_defaulted = check_independently_accepted_allowed(&reg)
        .expect_err("independently accepted must be refused while OPEN-PROG-2 is defaulted");
    assert_eq!(err_defaulted.reason, HarnessReason::OpenDefaultAddsClaim);

    reg.resolve_mut("OPEN-TENFOLD-2")
        .expect("alias OPEN-TENFOLD-2 resolves mutably to OPEN-PROG-2")
        .status = OpenStatus::Decided;
    check_independently_accepted_allowed(&reg)
        .expect("independently accepted is allowed once OPEN-PROG-2 is decided");

    let empty = OpenRegister::default();
    let err_absent = check_independently_accepted_allowed(&empty)
        .expect_err("register without OPEN-PROG-2 must fail closed");
    assert_eq!(err_absent.reason, HarnessReason::OpenDefaultAddsClaim);
}

#[test]
fn to_set_ka_row_not_counted_as_passing() {
    // Negative control (OPEN-GAUNT-2): a known-answer row with tolerance `to set` must never be
    // counted as passing.
    let root = workspace_root();
    let opts = ValidationOptions::for_root(&root);
    let (ka, report) =
        load_and_validate(&root, &opts).expect("load and validate live known_answers.toml");

    let to_set_row = ka
        .all()
        .iter()
        .find(|row| matches!(row.tolerance, Tolerance::ToSet))
        .expect("at least one live `to set` row remains in known_answers.toml");
    assert_eq!(to_set_row.tolerance, Tolerance::ToSet);

    let rr = report
        .rows
        .iter()
        .find(|r| r.key == to_set_row.id)
        .expect("selected `to set` row in validation report");
    assert!(
        !rr.is_eligible(),
        "a `to set` known-answer row ({}) must not be eligible for a gate",
        to_set_row.id
    );
    assert_eq!(rr.eligibility, Eligibility::ObligationTolerance);

    let res = assert_ka(to_set_row, "host", Observed::Exact("0".to_owned()));
    assert_ne!(
        res.within_tolerance,
        Some(true),
        "assert_ka on a `to set` row ({}) must never return passing (Some(true))",
        to_set_row.id
    );
}
