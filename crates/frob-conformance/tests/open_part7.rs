#![deny(unsafe_code)]

//! Integration tests for `N41-OPEN7`: `registries/open.toml`, part 7 — the 23 open
//! questions of Suite (6, one decided: `OPEN-SUITE-2`), Workspace (5), Numerics (4),
//! Performance (4), and Safety (4).
//!
//! All tests filter to the five part-7 codes (`SUITE`, `WS`, `NUM`, `PERF`, `SAFE`) so
//! this suite stays green as `N41-OPEN6` appends the remaining 27 rows. Nothing is deleted.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use frob_conformance::exit::open::{
    CONFIRMED_BY_GATE_REGISTER, Deadline, DecidedByKind, DefaultEffect, DueReading, LoadOptions,
    Milestone, OPEN_PATH, OpenQuestionRow, OpenRegister, OpenStatus, SETTLED_AT_ENTRY,
    check_explicit_fma_kernel_allowed, check_gate_pass_clean_tree_allowed, check_printout_matches,
    check_sandboxed_reward_term_allowed, due, load_register, parse_and_validate_bytes,
    workspace_root,
};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::reasons::HarnessReason;
use frob_core::registry::toml::{self, Value};

const PART7_CODES: &[&str] = &["SUITE", "WS", "NUM", "PERF", "SAFE"];

const EXPECTED_PART7_IDS: &[&str] = &[
    "OPEN-SUITE-1",
    "OPEN-SUITE-2",
    "OPEN-SUITE-3",
    "OPEN-SUITE-4",
    "OPEN-SUITE-5",
    "OPEN-SUITE-6",
    "OPEN-WS-1",
    "OPEN-WS-2",
    "OPEN-WS-3",
    "OPEN-WS-4",
    "OPEN-WS-5",
    "OPEN-NUM-1",
    "OPEN-NUM-2",
    "OPEN-NUM-3",
    "OPEN-NUM-4",
    "OPEN-PERF-1",
    "OPEN-PERF-2",
    "OPEN-PERF-3",
    "OPEN-PERF-4",
    "OPEN-SAFE-1",
    "OPEN-SAFE-2",
    "OPEN-SAFE-3",
    "OPEN-SAFE-4",
];

fn part7_rows(rows: &[OpenQuestionRow]) -> Vec<&OpenQuestionRow> {
    rows.iter()
        .filter(|r| PART7_CODES.contains(&r.subsystem_code()))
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
fn twenty_three_rows_load() {
    let root = workspace_root();
    let reg = load_register(&root).expect("registries/open.toml must load cleanly");
    let p7 = part7_rows(&reg.rows);
    assert_eq!(p7.len(), 23, "N41-OPEN7 must populate exactly 23 rows");

    let decided: Vec<&str> = p7
        .iter()
        .filter(|r| r.status == OpenStatus::Decided)
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(decided, ["OPEN-SUITE-2"], "one row is decided at entry");

    let open_count = p7.iter().filter(|r| r.status == OpenStatus::Open).count();
    assert_eq!(open_count, 22, "twenty-two rows are open at entry");

    for row in &p7 {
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

    // Round-4 review note #1 (S-24): explicit decided_by.kind on SUITE-1..6.
    for id in ["OPEN-SUITE-1", "OPEN-SUITE-4", "OPEN-SUITE-6"] {
        assert_eq!(
            reg.resolve(id).expect(id).decided_by.kind,
            DecidedByKind::Gate,
            "`{id}` must have decided_by.kind = gate"
        );
    }
    for id in ["OPEN-SUITE-2", "OPEN-SUITE-3", "OPEN-SUITE-5"] {
        assert_eq!(
            reg.resolve(id).expect(id).decided_by.kind,
            DecidedByKind::Owner,
            "`{id}` must have decided_by.kind = owner"
        );
    }

    // Every blocked gate cited in Part 7 exists in registries/gates.toml at or after deadline.
    let gate_reg = GateRegistry::load(&root).expect("load registries/gates.toml");
    for (open_id, gate_id, deadline_m) in [
        ("OPEN-SUITE-1", "INT-ASUP-01", Milestone::M0),
        ("OPEN-SUITE-2", "INT-TOOLCHAIN-01", Milestone::M0),
        ("OPEN-SUITE-2", "INT-FMCP-01", Milestone::M0),
        ("OPEN-SUITE-3", "INT-FSIM-01", Milestone::M0),
        ("OPEN-SUITE-4", "INT-TOOLCHAIN-01", Milestone::M0),
        ("OPEN-SUITE-5", "INT-FSIM-01", Milestone::M0),
        ("OPEN-SUITE-6", "INT-ASUP-01", Milestone::M0),
        ("OPEN-WS-2", "INT-FTUI-01", Milestone::M3),
        ("OPEN-NUM-2", "GATE-SPARK-16", Milestone::M2),
        ("OPEN-NUM-4", "GATE-SPARK-18", Milestone::M2),
        ("OPEN-PERF-1", "GATE-SPARK-03", Milestone::M2),
        ("OPEN-PERF-2", "GATE-SPARK-21", Milestone::M0),
        ("OPEN-SAFE-1", "GATE-SAFE-07", Milestone::M2),
        ("OPEN-SAFE-2", "GATE-SAFE-04", Milestone::M2),
        ("OPEN-SAFE-2", "GATE-SAFE-05", Milestone::M2),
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
    let p7 = part7_rows(&reg.rows);

    let actual: BTreeSet<&str> = p7.iter().map(|r| r.id.as_str()).collect();
    let expected: BTreeSet<&str> = EXPECTED_PART7_IDS.iter().copied().collect();
    assert_eq!(
        actual, expected,
        "part-7 identifiers must be SUITE-1..6, WS-1..5, NUM-1..4, PERF-1..4, SAFE-1..4"
    );

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for row in &p7 {
        *counts.entry(row.subsystem_code()).or_default() += 1;
    }
    assert_eq!(counts.get("SUITE"), Some(&6));
    assert_eq!(counts.get("WS"), Some(&5));
    assert_eq!(counts.get("NUM"), Some(&4));
    assert_eq!(counts.get("PERF"), Some(&4));
    assert_eq!(counts.get("SAFE"), Some(&4));
}

#[test]
fn suite_2_is_decided() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let suite2 = reg.resolve("OPEN-SUITE-2").expect("OPEN-SUITE-2");

    assert_eq!(suite2.status, OpenStatus::Decided);
    assert_eq!(suite2.owner, "Owner");
    assert_eq!(suite2.decided_by.kind, DecidedByKind::Owner);
    assert_eq!(suite2.adr, "docs/adr/ADR-OPEN-SUITE-2.md");
    assert_eq!(suite2.decision_bead, "N41-14");
    assert_eq!(suite2.blocks, vec!["INT-TOOLCHAIN-01", "INT-FMCP-01"]);
    assert_eq!(suite2.deadline, Deadline::Milestone(Milestone::M0));
    assert_eq!(suite2.asked_at, Some(Milestone::M0));
    assert!(SETTLED_AT_ENTRY.contains(&("OPEN-SUITE-2", OpenStatus::Decided)));

    let adr_text = fs::read_to_string(root.join(&suite2.adr))
        .expect("docs/adr/ADR-OPEN-SUITE-2.md must exist");
    assert!(adr_text.contains("2026-11-22"));
    assert!(adr_text.contains("Authority: Owner") && adr_text.contains("Signed by: Owner"));
    assert!(adr_text.contains("OPEN-SUITE-2") && adr_text.contains("OPEN-TETHER-1"));
    assert!(adr_text.contains("INT-TOOLCHAIN-01") && adr_text.contains("INT-FMCP-01"));

    // Negative control: reopening OPEN-SUITE-2 is rejected under rule 5.
    let raw = fs::read_to_string(root.join(OPEN_PATH)).expect("read registries/open.toml");
    let reopened = raw.replacen(
        "status = \"decided\"\nadr = \"docs/adr/ADR-OPEN-SUITE-2.md\"",
        "status = \"open\"\nadr = \"docs/adr/ADR-OPEN-SUITE-2.md\"",
        1,
    );
    assert_ne!(raw, reopened, "plant must flip OPEN-SUITE-2 to open");
    let err = parse_and_validate_bytes(
        reopened.as_bytes(),
        OPEN_PATH,
        Some(&root),
        &no_check_options(Some(reg)),
    )
    .expect_err("reopening a decided identifier must be refused under rule 5");
    assert_eq!(err.rule, 5);
    assert_eq!(err.reason, HarnessReason::OpenIdReused);
    assert_eq!(err.row.as_deref(), Some("OPEN-SUITE-2"));
}

#[test]
fn confirmed_rows_match_gate_register() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let p7 = part7_rows(&reg.rows);

    let confirmed: Vec<&str> = p7
        .iter()
        .filter(|r| r.confirmed_by_gate_register)
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(
        confirmed,
        ["OPEN-NUM-3", "OPEN-PERF-1"],
        "exactly OPEN-NUM-3 and OPEN-PERF-1 are confirmed_by_gate_register in Part 7"
    );
    for id in confirmed {
        assert!(
            CONFIRMED_BY_GATE_REGISTER.contains(&id),
            "`{id}` must be in CONFIRMED_BY_GATE_REGISTER"
        );
    }

    // OPEN-NUM-3 values (8 m, [−4, 4) m) agree with anchored-position contract (FROB-REF-249: 16 m = 2 * 8 m).
    let num3 = reg.resolve("OPEN-NUM-3").expect("OPEN-NUM-3");
    assert!(num3.default.contains("8 m") && num3.default.contains("[−4, 4) m"));
    let refusals_raw =
        fs::read_to_string(root.join("registries/refusals.toml")).expect("read refusals.toml");
    assert!(
        refusals_raw.contains("FROB-REF-249") && refusals_raw.contains("16 m"),
        "FROB-REF-249 must enforce the 16 m anchored offset bound (2 * 8 m cell side)"
    );

    // OPEN-PERF-1 values (0.67 and 0.33) agree with KILL-PARITY in registries/gates.toml and
    // tolerance = 0.67 in registries/perf_targets.toml.
    let perf1 = reg.resolve("OPEN-PERF-1").expect("OPEN-PERF-1");
    assert!(perf1.question.contains("0.67"));
    assert!(perf1.default.contains("0.33") && perf1.default.contains("KILL-PARITY"));

    let gate_reg = GateRegistry::load(&root).expect("load registries/gates.toml");
    assert!(
        gate_reg.is_kill_gate("KILL-PARITY"),
        "KILL-PARITY must be registered in registries/gates.toml"
    );
    let gates_bytes = fs::read(root.join("registries/gates.toml")).expect("read gates.toml");
    let gates_doc = toml::parse(&gates_bytes).expect("parse gates.toml");
    let gates_arr = gates_doc
        .get("gate")
        .and_then(Value::as_array)
        .expect("[[gate]] array");
    let kill_parity = gates_arr
        .iter()
        .filter_map(|sp| sp.value.as_table())
        .find(|t| t.get("id").and_then(Value::as_str) == Some("KILL-PARITY"))
        .expect("KILL-PARITY table in gates.toml");
    let trigger = kill_parity
        .get("trigger")
        .and_then(Value::as_str)
        .unwrap_or("");
    let fallback = kill_parity
        .get("fallback")
        .and_then(Value::as_str)
        .unwrap_or("");
    assert!(
        trigger.contains("0.33"),
        "KILL-PARITY trigger must state 0.33: {trigger}"
    );
    assert!(
        fallback.contains("0.33") && fallback.contains("0.67"),
        "KILL-PARITY fallback must state the 0.33..0.67 band: {fallback}"
    );

    let perf_targets = fs::read_to_string(root.join("registries/perf_targets.toml"))
        .expect("read registries/perf_targets.toml");
    assert!(
        perf_targets.contains("value = \"0.67\""),
        "registries/perf_targets.toml must state ratio_to_incumbent 0.67"
    );
}

#[test]
fn owner_rows() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let tracker_keys = load_tracker_keys(&root);

    let expected_owners: &[(&str, &str)] = &[
        ("OPEN-SUITE-2", "N41-14"),
        ("OPEN-SUITE-3", "N33c-33"),
        ("OPEN-SUITE-5", "N33c-34"),
        ("OPEN-SAFE-2", "N37-20"),
        ("OPEN-SAFE-3", "N37-09"),
        ("OPEN-SAFE-4", "N37-30"),
    ];

    let actual_owners: BTreeSet<&str> = part7_rows(&reg.rows)
        .into_iter()
        .filter(|r| r.owner == "Owner")
        .map(|r| r.id.as_str())
        .collect();
    let expected_set: BTreeSet<&str> = expected_owners.iter().map(|&(id, _)| id).collect();
    assert_eq!(
        actual_owners, expected_set,
        "Part 7 Owner rows must be SUITE-2, -3, -5 and SAFE-2, -3, -4"
    );

    for &(id, bead) in expected_owners {
        let row = reg.resolve(id).expect(id);
        assert_eq!(row.owner, "Owner", "`{id}` owner");
        assert_eq!(row.decided_by.kind, DecidedByKind::Owner, "`{id}` kind");
        assert_eq!(row.decision_bead, bead, "`{id}` decision_bead");
        assert!(
            tracker_keys.contains(bead),
            "`{bead}` on `{id}` must exist in tracker"
        );
    }

    // OPEN-SAFE-2..4 carry owner packet N41-11 and default cost in note.
    for (id, adr_id) in [
        ("OPEN-SAFE-2", "ADR-PROG-08"),
        ("OPEN-SAFE-3", "ADR-PROG-09"),
        ("OPEN-SAFE-4", "ADR-PROG-10"),
    ] {
        let row = reg.resolve(id).expect(id);
        assert!(row.note.contains("N41-11"), "`{id}` note names N41-11");
        assert!(row.note.contains(adr_id), "`{id}` note names {adr_id}");
        assert!(
            row.note.contains("default cost: "),
            "`{id}` note carries default cost"
        );
    }

    // AC4: Owner rows at M0 (OPEN-SUITE-3, OPEN-SUITE-5) appear in the M0 due listing with their
    // defaults and costs; OPEN-SUITE-2 reads as `answered`.
    let m0_due = due(&root, &reg, Milestone::M0).expect("due(M0) succeeds");
    let find_due = |id: &str| {
        m0_due
            .entries
            .iter()
            .find(|e| e.id == id)
            .unwrap_or_else(|| panic!("`{id}` must appear in due(M0)"))
    };
    assert_eq!(find_due("OPEN-SUITE-2").reading, DueReading::Answered);
    assert_eq!(find_due("OPEN-SUITE-3").reading, DueReading::Silent);
    assert_eq!(find_due("OPEN-SUITE-5").reading, DueReading::Silent);
    assert!(
        reg.resolve("OPEN-SUITE-3")
            .expect("OPEN-SUITE-3")
            .note
            .contains("default cost: a gate run waits for a clean tree")
    );
    assert!(
        reg.resolve("OPEN-SUITE-5")
            .expect("OPEN-SUITE-5")
            .note
            .contains("KILL-FSIM fires if the cold check exceeds the envelope")
    );
}

#[test]
fn non_blocking_rows_listed() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let tracker_keys = load_tracker_keys(&root);
    let p7 = part7_rows(&reg.rows);

    let non_blocking: BTreeSet<&str> = p7
        .iter()
        .filter(|r| r.is_non_blocking())
        .map(|r| r.id.as_str())
        .collect();
    let expected: BTreeSet<&str> = ["OPEN-NUM-1", "OPEN-NUM-3", "OPEN-PERF-3"]
        .into_iter()
        .collect();
    assert_eq!(
        non_blocking, expected,
        "Part 7 non-blocking rows must be OPEN-NUM-1, OPEN-NUM-3, OPEN-PERF-3"
    );

    // OPEN-NUM-1 and OPEN-PERF-3 have no decision_bead and appear as "carried in considerations".
    for id in ["OPEN-NUM-1", "OPEN-PERF-3"] {
        let row = reg.resolve(id).expect(id);
        assert_eq!(row.deadline, Deadline::None);
        assert_eq!(row.asked_at, None);
        assert!(row.decision_bead.is_empty());
        assert!(row.note.contains("Carried in considerations"));
    }
    let md = fs::read_to_string(root.join("docs/delivery/open-questions.md"))
        .expect("read docs/delivery/open-questions.md");
    for id in ["OPEN-NUM-1", "OPEN-PERF-3"] {
        let line = md
            .lines()
            .find(|l| l.starts_with(&format!("| {id} |")))
            .unwrap_or_else(|| panic!("`{id}` missing from open-questions.md"));
        assert!(
            line.ends_with("| carried in considerations |"),
            "`{id}` printout line must list carried in considerations: {line}"
        );
    }

    // Every blocking row in Part 7 names an existing non-superseded decision bead.
    for row in p7.iter().filter(|r| !r.is_non_blocking()) {
        assert!(!row.pending_decision_bead, "`{}` not pending", row.id);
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

#[test]
fn defaults_quote_known_numbers() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let row = |id: &str| reg.resolve(id).unwrap_or_else(|| panic!("{id}"));

    assert!(row("OPEN-SUITE-4").question.contains("64"));
    assert!(
        row("OPEN-SUITE-5")
            .default
            .contains("one hour, 16 GiB, 8 cores")
    );
    assert!(
        row("OPEN-NUM-2").question.contains("1%") && row("OPEN-NUM-2").question.contains("0.5%")
    );
    let gate_reg = GateRegistry::load(&root).expect("load registries/gates.toml");
    let g16 = gate_reg.get("GATE-SPARK-16").expect("GATE-SPARK-16");
    assert!(g16.threshold.contains("1%") && g16.threshold.contains("0.5%"));

    assert!(row("OPEN-NUM-3").default.contains("8 m"));
    assert!(row("OPEN-NUM-4").default.contains("0.1"));
    assert!(row("OPEN-PERF-1").question.contains("0.67"));
    assert!(row("OPEN-PERF-1").default.contains("0.33"));
    assert!(row("OPEN-SAFE-4").default.contains("30 days"));
}

#[test]
fn gate_pass_on_dirty_tree_refused_regardless_of_suite_3() {
    // Negative control: a gate PASS recorded on a dirty sibling tree is refused whatever the
    // answer to OPEN-SUITE-3.
    let root = workspace_root();
    let mut reg = load_register(&root).expect("load registries/open.toml");

    check_gate_pass_clean_tree_allowed(&reg, false).expect("clean tree allows gate PASS");
    for status in [OpenStatus::Open, OpenStatus::Defaulted, OpenStatus::Decided] {
        reg.resolve_mut("OPEN-SUITE-3")
            .expect("OPEN-SUITE-3")
            .status = status;
        let err = check_gate_pass_clean_tree_allowed(&reg, true)
            .expect_err("dirty sibling tree must refuse gate PASS for every OPEN-SUITE-3 status");
        assert_eq!(err.rule, 2);
        assert_eq!(err.reason, HarnessReason::OpenDefaultAddsClaim);
        assert_eq!(err.row.as_deref(), Some("OPEN-SUITE-3"));
    }
}

#[test]
fn explicit_fma_refused_while_num_1_at_default() {
    // Negative control: a kernel with an explicit fused multiply-add admitted while OPEN-NUM-1
    // is at its default (refused by the dialect lint, FROB-REF-251).
    let root = workspace_root();
    let mut reg = load_register(&root).expect("load registries/open.toml");

    let err_open = check_explicit_fma_kernel_allowed(&reg)
        .expect_err("explicit FMA must be refused while OPEN-NUM-1 is open");
    assert_eq!(err_open.rule, 2);
    assert_eq!(err_open.reason, HarnessReason::OpenDefaultAddsClaim);
    assert_eq!(err_open.row.as_deref(), Some("OPEN-NUM-1"));
    assert!(err_open.message.contains("FROB-REF-251"));

    reg.resolve_mut("OPEN-NUM-1").expect("OPEN-NUM-1").status = OpenStatus::Defaulted;
    check_explicit_fma_kernel_allowed(&reg)
        .expect_err("explicit FMA must be refused while OPEN-NUM-1 is defaulted");

    reg.resolve_mut("OPEN-NUM-1").expect("OPEN-NUM-1").status = OpenStatus::Decided;
    check_explicit_fma_kernel_allowed(&reg)
        .expect("explicit FMA allowed only once OPEN-NUM-1 is decided");

    let empty = OpenRegister::default();
    check_explicit_fma_kernel_allowed(&empty).expect_err("missing OPEN-NUM-1 fails closed");

    let refusals_raw =
        fs::read_to_string(root.join("registries/refusals.toml")).expect("read refusals.toml");
    assert!(
        refusals_raw.contains("FROB-REF-251") && refusals_raw.contains("fused multiply-add"),
        "FROB-REF-251 must register the dialect lint ban on fused multiply-add"
    );
}

#[test]
fn sandboxed_reward_term_refused_while_safe_3_at_default() {
    // Negative control: a custom reward term in a sandbox while OPEN-SAFE-3 is at its default.
    let root = workspace_root();
    let mut reg = load_register(&root).expect("load registries/open.toml");

    let err_open = check_sandboxed_reward_term_allowed(&reg)
        .expect_err("sandboxed custom reward term must be refused while OPEN-SAFE-3 is open");
    assert_eq!(err_open.rule, 2);
    assert_eq!(err_open.reason, HarnessReason::OpenDefaultAddsClaim);
    assert_eq!(err_open.row.as_deref(), Some("OPEN-SAFE-3"));

    reg.resolve_mut("OPEN-SAFE-3").expect("OPEN-SAFE-3").status = OpenStatus::Defaulted;
    check_sandboxed_reward_term_allowed(&reg)
        .expect_err("sandboxed custom reward term must be refused while OPEN-SAFE-3 is defaulted");

    reg.resolve_mut("OPEN-SAFE-3").expect("OPEN-SAFE-3").status = OpenStatus::Decided;
    check_sandboxed_reward_term_allowed(&reg)
        .expect("sandboxed custom reward term allowed once OPEN-SAFE-3 is decided");

    let empty = OpenRegister::default();
    check_sandboxed_reward_term_allowed(&empty).expect_err("missing OPEN-SAFE-3 fails closed");
}
