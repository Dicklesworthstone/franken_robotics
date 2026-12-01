#![deny(unsafe_code)]

//! Integration tests for `N41-OPEN6`: `registries/open.toml`, part 6 — the 27 open
//! questions of Atelier (6, one confirmed: `OPEN-ATEL-4`), Chronicle (5), Ground (5),
//! Foundry (6), and Tether (5, one decided: `OPEN-TETHER-1`).
//!
//! Landing Part 6 completes all 161 rows of `registries/open.toml` (`check_complete`).
//! Nothing is deleted.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use frob_conformance::exit::open::{
    CONFIRMED_BY_GATE_REGISTER, Deadline, DecidedByKind, DefaultEffect, LoadOptions, Milestone,
    OPEN_PATH, OpenQuestionRow, OpenRegister, OpenStatus, SETTLED_AT_ENTRY, check_complete,
    check_ground_output_promotion_allowed, check_printed_part_fatigue_claim_allowed,
    check_printout_matches, load_register, parse_and_validate_bytes, workspace_root,
};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::reasons::HarnessReason;

const PART6_CODES: &[&str] = &["ATEL", "CHRON", "GROUND", "FOUNDRY", "TETHER"];

const EXPECTED_PART6_IDS: &[&str] = &[
    "OPEN-ATEL-1",
    "OPEN-ATEL-2",
    "OPEN-ATEL-3",
    "OPEN-ATEL-4",
    "OPEN-ATEL-5",
    "OPEN-ATEL-6",
    "OPEN-CHRON-1",
    "OPEN-CHRON-2",
    "OPEN-CHRON-3",
    "OPEN-CHRON-4",
    "OPEN-CHRON-5",
    "OPEN-GROUND-1",
    "OPEN-GROUND-2",
    "OPEN-GROUND-3",
    "OPEN-GROUND-4",
    "OPEN-GROUND-5",
    "OPEN-FOUNDRY-1",
    "OPEN-FOUNDRY-2",
    "OPEN-FOUNDRY-3",
    "OPEN-FOUNDRY-4",
    "OPEN-FOUNDRY-5",
    "OPEN-FOUNDRY-6",
    "OPEN-TETHER-1",
    "OPEN-TETHER-2",
    "OPEN-TETHER-3",
    "OPEN-TETHER-4",
    "OPEN-TETHER-5",
];

/// Four owner questions decided by two beads (ADR-writing bead as `decision_bead`,
/// companion bead named in `note` and rendered printout).
const DOUBLE_DECIDED_ROWS: &[(&str, &str, &str, &str)] = &[
    ("OPEN-CHRON-4", "N29b-12", "N41-11", "ADR-PROG-11"),
    ("OPEN-GROUND-2", "N30b-26", "N41-10", "ADR-PROG-07"),
    ("OPEN-FOUNDRY-2", "N41-13", "N31b-25", "ADR-PROG-14"),
    ("OPEN-TETHER-5", "N41-12", "N32a-34", "ADR-PROG-12"),
];

fn part6_rows(rows: &[OpenQuestionRow]) -> Vec<&OpenQuestionRow> {
    rows.iter()
        .filter(|r| PART6_CODES.contains(&r.subsystem_code()))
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

fn no_check_options(previous: Option<OpenRegister>) -> LoadOptions {
    LoadOptions {
        verify_records: false,
        verify_decision_beads: false,
        verify_lock: false,
        current_milestone: None,
        previous,
    }
}

#[test]
fn twenty_seven_rows_load() {
    let root = workspace_root();
    let reg = load_register(&root).expect("registries/open.toml must load cleanly");
    let p6 = part6_rows(&reg.rows);
    assert_eq!(p6.len(), 27, "N41-OPEN6 must populate exactly 27 rows");

    let decided: Vec<&str> = p6
        .iter()
        .filter(|r| r.status == OpenStatus::Decided)
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(decided, ["OPEN-TETHER-1"], "one row is decided at entry");

    let open_count = p6.iter().filter(|r| r.status == OpenStatus::Open).count();
    assert_eq!(open_count, 26, "twenty-six rows are open at entry");

    let confirmed: Vec<&str> = p6
        .iter()
        .filter(|r| r.confirmed_by_gate_register)
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(
        confirmed,
        ["OPEN-ATEL-4"],
        "exactly OPEN-ATEL-4 has confirmed_by_gate_register = true in Part 6"
    );
    assert!(CONFIRMED_BY_GATE_REGISTER.contains(&"OPEN-ATEL-4"));

    for row in &p6 {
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
            "`{}` must have a fail-closed default_effect",
            row.id
        );
        assert_eq!(
            row.asked_at,
            row.effective_asked_at(),
            "`{}` asked_at",
            row.id
        );
    }

    // Blocked gates present in registries/gates.toml have milestones at or after deadline.
    let gate_reg = GateRegistry::load(&root).expect("load registries/gates.toml");
    for (open_id, gate_id, deadline_m) in [
        ("OPEN-ATEL-1", "GATE-ATEL-13", Milestone::M3),
        ("OPEN-ATEL-2", "GATE-ATEL-07", Milestone::M3),
        ("OPEN-ATEL-3", "GATE-ATEL-12", Milestone::M1),
        ("OPEN-ATEL-3", "GATE-ATEL-15", Milestone::M1),
        ("OPEN-CHRON-2", "GATE-CHRON-04", Milestone::M2),
        ("OPEN-CHRON-3", "GATE-CHRON-10", Milestone::M1),
        ("OPEN-CHRON-4", "GATE-CHRON-12", Milestone::M2),
        ("OPEN-GROUND-1", "GATE-GROUND-10", Milestone::M5),
        ("OPEN-GROUND-3", "GATE-GROUND-10", Milestone::M5),
        ("OPEN-FOUNDRY-1", "GATE-FOUNDRY-04", Milestone::M5),
        ("OPEN-FOUNDRY-5", "GATE-FOUNDRY-12", Milestone::M6),
        ("OPEN-FOUNDRY-6", "GATE-FOUNDRY-11", Milestone::M8),
        ("OPEN-TETHER-1", "INT-FMCP-01", Milestone::M0),
        ("OPEN-TETHER-2", "GATE-TETHER-12", Milestone::M3),
        ("OPEN-TETHER-3", "GATE-TETHER-13", Milestone::M4),
        ("OPEN-TETHER-4", "GATE-TETHER-10", Milestone::M3),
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
        if let Some(gate) = gate_reg.get(gate_id) {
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
    }

    // With Part 6 landed alongside Parts 1..5, 7, 8, rule 8 completeness passes (161/161).
    let complete = check_complete(&reg)
        .expect("complete 161-row open-question register must pass check_complete");
    assert_eq!(complete.total, 161);
    assert_eq!(complete.subsystem_table_count, 147);
    assert_eq!(complete.adopted_count, 14);
    assert_eq!(complete.settled_checked.len(), 4);
    assert_eq!(complete.confirmed_checked.len(), 4);

    check_printout_matches(&root)
        .expect("committed docs/delivery/open-questions.md must match registries/open.toml");
}

#[test]
fn ids_match_expected_set() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let p6 = part6_rows(&reg.rows);

    let actual: BTreeSet<&str> = p6.iter().map(|r| r.id.as_str()).collect();
    let expected: BTreeSet<&str> = EXPECTED_PART6_IDS.iter().copied().collect();
    assert_eq!(
        actual, expected,
        "part-6 identifiers must be ATEL-1..6, CHRON-1..5, GROUND-1..5, FOUNDRY-1..6, TETHER-1..5"
    );

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for row in &p6 {
        *counts.entry(row.subsystem_code()).or_default() += 1;
    }
    assert_eq!(counts.get("ATEL"), Some(&6));
    assert_eq!(counts.get("CHRON"), Some(&5));
    assert_eq!(counts.get("GROUND"), Some(&5));
    assert_eq!(counts.get("FOUNDRY"), Some(&6));
    assert_eq!(counts.get("TETHER"), Some(&5));
}

#[test]
fn tether_1_is_decided() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let tether1 = reg.resolve("OPEN-TETHER-1").expect("OPEN-TETHER-1");

    assert_eq!(tether1.status, OpenStatus::Decided);
    assert_eq!(tether1.owner, "Tether lead");
    assert_eq!(tether1.decided_by.kind, DecidedByKind::Owner);
    assert_eq!(tether1.adr, "docs/adr/ADR-OPEN-SUITE-2.md");
    assert_eq!(tether1.decision_bead, "N41-14");
    assert_eq!(tether1.blocks, vec!["INT-FMCP-01"]);
    assert_eq!(tether1.deadline, Deadline::Milestone(Milestone::M0));
    assert_eq!(tether1.asked_at, Some(Milestone::M0));
    assert!(SETTLED_AT_ENTRY.contains(&("OPEN-TETHER-1", OpenStatus::Decided)));

    let adr_text = fs::read_to_string(root.join(&tether1.adr))
        .expect("docs/adr/ADR-OPEN-SUITE-2.md must exist");
    assert!(adr_text.contains("2026-11-22"));
    assert!(adr_text.contains("OPEN-TETHER-1") && adr_text.contains("OPEN-SUITE-2"));
    assert!(adr_text.contains("Signed by: Owner"));

    // Negative control: reopening OPEN-TETHER-1 is rejected under rule 5.
    let raw = fs::read_to_string(root.join(OPEN_PATH)).expect("read registries/open.toml");
    let tether1_pos = raw
        .find("id = \"OPEN-TETHER-1\"")
        .expect("OPEN-TETHER-1 in open.toml");
    let (head, tail) = raw.split_at(tether1_pos);
    let mutated_tail = tail.replacen(
        "status = \"decided\"\nadr = \"docs/adr/ADR-OPEN-SUITE-2.md\"",
        "status = \"open\"\nadr = \"docs/adr/ADR-OPEN-SUITE-2.md\"",
        1,
    );
    assert_ne!(tail, mutated_tail, "plant must flip OPEN-TETHER-1 to open");
    let reopened = format!("{head}{mutated_tail}");
    let err = parse_and_validate_bytes(
        reopened.as_bytes(),
        OPEN_PATH,
        Some(&root),
        &no_check_options(Some(reg)),
    )
    .expect_err("reopening decided OPEN-TETHER-1 must fail rule 5");
    assert_eq!(err.rule, 5);
    assert_eq!(err.reason, HarnessReason::OpenIdReused);
    assert_eq!(err.row.as_deref(), Some("OPEN-TETHER-1"));
}

#[test]
fn pending_decision_marker_fails_at_asked_milestone() {
    // Negative control: a row with `pending_decision_bead = true` still set at its `asked_at`
    // milestone (or later) fails rule 7 with `open-no-decision-bead`.
    let root = workspace_root();
    let raw = fs::read_to_string(root.join(OPEN_PATH)).expect("read registries/open.toml");
    let atel1_pos = raw
        .find("id = \"OPEN-ATEL-1\"")
        .expect("OPEN-ATEL-1 in open.toml");
    let (head, tail) = raw.split_at(atel1_pos);
    let mutated_tail = tail.replacen(
        "pending_decision_bead = false",
        "pending_decision_bead = true",
        1,
    );
    assert_ne!(
        tail, mutated_tail,
        "plant must set pending_decision_bead = true on OPEN-ATEL-1"
    );
    let planted = format!("{head}{mutated_tail}");

    // OPEN-ATEL-1 has deadline M3 -> asked_at M2. Before M2 (at M1) it is allowed.
    let opts_m1 = LoadOptions {
        verify_records: false,
        verify_decision_beads: false,
        verify_lock: false,
        current_milestone: Some(Milestone::M1),
        previous: None,
    };
    parse_and_validate_bytes(planted.as_bytes(), OPEN_PATH, Some(&root), &opts_m1)
        .expect("pending_decision_bead before asked_at milestone is tolerated");

    // At M2 (asked_at) and M3 (deadline) it MUST fail rule 7.
    for ms in [Milestone::M2, Milestone::M3] {
        let opts = LoadOptions {
            verify_records: false,
            verify_decision_beads: false,
            verify_lock: false,
            current_milestone: Some(ms),
            previous: None,
        };
        let err = parse_and_validate_bytes(planted.as_bytes(), OPEN_PATH, Some(&root), &opts)
            .expect_err("pending_decision_bead at or past asked_at must fail rule 7");
        assert_eq!(err.rule, 7, "rule 7 at {ms}");
        assert_eq!(
            err.reason,
            HarnessReason::OpenNoDecisionBead,
            "reason at {ms}"
        );
        assert_eq!(err.row.as_deref(), Some("OPEN-ATEL-1"), "row at {ms}");
    }
}

#[test]
fn double_decided_rows_listed() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let tracker_keys = load_tracker_keys(&root);
    let md = fs::read_to_string(root.join("docs/delivery/open-questions.md"))
        .expect("read docs/delivery/open-questions.md");

    for &(id, adr_bead, companion_bead, adr_id) in DOUBLE_DECIDED_ROWS {
        let row = reg.resolve(id).expect(id);
        assert_eq!(
            row.decision_bead, adr_bead,
            "`{id}` decision_bead must be the ADR-writing bead `{adr_bead}`"
        );
        assert!(
            row.note.contains(companion_bead),
            "`{id}` note must name companion bead `{companion_bead}`: {}",
            row.note
        );
        assert!(
            row.note.contains(adr_id),
            "`{id}` note must name `{adr_id}`: {}",
            row.note
        );
        assert!(
            tracker_keys.contains(adr_bead),
            "`{adr_bead}` on `{id}` must exist in tracker"
        );
        assert!(
            tracker_keys.contains(companion_bead),
            "`{companion_bead}` on `{id}` must exist in tracker"
        );
        let line = md
            .lines()
            .find(|l| l.starts_with(&format!("| {id} |")))
            .unwrap_or_else(|| panic!("`{id}` missing from docs/delivery/open-questions.md"));
        assert!(
            line.contains(adr_bead) && line.contains(companion_bead),
            "`{id}` printout row must show both `{adr_bead}` and `{companion_bead}`: {line}"
        );
    }
}

#[test]
fn owner_rows_link_to_this_unit() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let tracker_keys = load_tracker_keys(&root);

    // AC4: the five owner rows link to N41-10, N41-11, N41-12, N41-13, and N41-14.
    let expected_links: &[(&str, &str)] = &[
        ("OPEN-GROUND-2", "N41-10"),
        ("OPEN-CHRON-4", "N41-11"),
        ("OPEN-TETHER-5", "N41-12"),
        ("OPEN-FOUNDRY-2", "N41-13"),
        ("OPEN-TETHER-1", "N41-14"),
    ];
    for &(id, n41_bead) in expected_links {
        let row = reg.resolve(id).expect(id);
        assert_eq!(
            row.decided_by.kind,
            DecidedByKind::Owner,
            "`{id}` must have decided_by.kind = owner"
        );
        let linked = row.decision_bead == n41_bead
            || row.note.contains(n41_bead)
            || row.decided_by.reference.contains(n41_bead);
        assert!(linked, "`{id}` must link to `{n41_bead}`");
        assert!(
            tracker_keys.contains(n41_bead),
            "`{n41_bead}` must exist in tracker"
        );
    }

    // The four open owner rows carry default costs in `note`.
    for &(id, _, _, _) in DOUBLE_DECIDED_ROWS {
        let row = reg.resolve(id).expect(id);
        assert!(
            row.note.contains("default cost: "),
            "`{id}` must record default cost in note: {}",
            row.note
        );
    }

    // Every blocking row in Part 6 names an existing live decision bead (none pending).
    for row in part6_rows(&reg.rows) {
        assert!(!row.pending_decision_bead, "`{}` not pending", row.id);
        if row.id == "OPEN-GROUND-4" {
            assert!(row.is_non_blocking());
            assert_eq!(row.deadline, Deadline::None);
            assert!(row.decision_bead.is_empty());
            assert!(row.note.contains("N30b-09") && row.note.contains("N30b-08"));
        } else {
            assert!(
                !row.decision_bead.trim().is_empty(),
                "`{}` must name a decision_bead",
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
}

#[test]
fn defaults_quote_known_numbers() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let row = |id: &str| reg.resolve(id).unwrap_or_else(|| panic!("{id}"));

    let chron2 = row("OPEN-CHRON-2");
    assert!(chron2.default.contains("256 control ticks") && chron2.default.contains("2 s"));

    let chron4 = row("OPEN-CHRON-4");
    assert!(chron4.default.contains("30 days") && chron4.default.contains("64 GB"));

    let ground3 = row("OPEN-GROUND-3");
    assert!(ground3.default.contains("90 days") && ground3.default.contains("200 operating hours"));

    assert!(row("OPEN-FOUNDRY-6").default.contains("2 s"));

    let tether3 = row("OPEN-TETHER-3");
    assert!(tether3.default.contains("5,000") && tether3.default.contains("30,000"));

    let tether4 = row("OPEN-TETHER-4");
    for needle in ["5%", "64", "5 s", "600 s"] {
        assert!(
            tether4.default.contains(needle),
            "OPEN-TETHER-4 default must quote `{needle}`: {}",
            tether4.default
        );
    }
}

#[test]
fn ground_output_above_estimated_refused_while_ground_5_at_default() {
    // Negative control: a Ground output labelled above `Estimated` while OPEN-GROUND-5 is at
    // its default.
    let root = workspace_root();
    let mut reg = load_register(&root).expect("load registries/open.toml");

    check_ground_output_promotion_allowed(&reg, "Estimated")
        .expect("Estimated is allowed at the default");
    for promoted in ["Tested", "Certified", "Qualified", "Proved"] {
        let err = check_ground_output_promotion_allowed(&reg, promoted).expect_err(
            "Ground output above Estimated must be refused while OPEN-GROUND-5 is open",
        );
        assert_eq!(err.rule, 2);
        assert_eq!(err.reason, HarnessReason::OpenDefaultAddsClaim);
        assert_eq!(err.row.as_deref(), Some("OPEN-GROUND-5"));
    }

    reg.resolve_mut("OPEN-GROUND-5")
        .expect("OPEN-GROUND-5")
        .status = OpenStatus::Defaulted;
    check_ground_output_promotion_allowed(&reg, "Certified").expect_err(
        "Ground output above Estimated must be refused while OPEN-GROUND-5 is defaulted",
    );

    reg.resolve_mut("OPEN-GROUND-5")
        .expect("OPEN-GROUND-5")
        .status = OpenStatus::Decided;
    check_ground_output_promotion_allowed(&reg, "Certified")
        .expect("Ground output promotion allowed once OPEN-GROUND-5 is decided");

    let empty = OpenRegister::default();
    check_ground_output_promotion_allowed(&empty, "Certified")
        .expect_err("missing OPEN-GROUND-5 fails closed");
}

#[test]
fn printed_part_fatigue_claim_refused_while_foundry_4_at_default() {
    // Negative control: a fatigue claim on a printed part while OPEN-FOUNDRY-4 is at its default.
    let root = workspace_root();
    let mut reg = load_register(&root).expect("load registries/open.toml");

    let err_open = check_printed_part_fatigue_claim_allowed(&reg)
        .expect_err("printed-part fatigue claim must be refused while OPEN-FOUNDRY-4 is open");
    assert_eq!(err_open.rule, 2);
    assert_eq!(err_open.reason, HarnessReason::OpenDefaultAddsClaim);
    assert_eq!(err_open.row.as_deref(), Some("OPEN-FOUNDRY-4"));

    reg.resolve_mut("OPEN-FOUNDRY-4")
        .expect("OPEN-FOUNDRY-4")
        .status = OpenStatus::Defaulted;
    check_printed_part_fatigue_claim_allowed(&reg)
        .expect_err("printed-part fatigue claim must be refused while OPEN-FOUNDRY-4 is defaulted");

    reg.resolve_mut("OPEN-FOUNDRY-4")
        .expect("OPEN-FOUNDRY-4")
        .status = OpenStatus::Decided;
    check_printed_part_fatigue_claim_allowed(&reg)
        .expect("printed-part fatigue claim allowed once OPEN-FOUNDRY-4 is decided");

    let empty = OpenRegister::default();
    check_printed_part_fatigue_claim_allowed(&empty)
        .expect_err("missing OPEN-FOUNDRY-4 fails closed");
}
