#![deny(unsafe_code)]

//! Integration tests for `N41-OPEN5`: `registries/open.toml`, part 5 — the 20 open
//! questions of Augur (11, one closed), Nemesis (5) and Autopsy (4).
//!
//! All tests filter to the three part-5 codes (`AUGUR`, `NEMESIS`, `AUTOPSY`) so this suite
//! stays green as `N41-OPEN6` through `N41-OPEN8` append the remaining rows. Nothing is deleted.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use frob_conformance::exit::open::{
    Deadline, DecidedByKind, DefaultEffect, LoadOptions, Milestone, OPEN_PATH, OpenQuestionRow,
    OpenRegister, OpenStatus, SETTLED_AT_ENTRY, check_certified_failure_rate_allowed,
    check_printout_matches, check_region_certificate_allowed, load_register,
    parse_and_validate_bytes, workspace_root,
};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::reasons::HarnessReason;

const PART5_CODES: &[&str] = &["AUGUR", "NEMESIS", "AUTOPSY"];

const EXPECTED_PART5_IDS: &[&str] = &[
    "OPEN-AUGUR-1",
    "OPEN-AUGUR-2",
    "OPEN-AUGUR-3",
    "OPEN-AUGUR-4",
    "OPEN-AUGUR-5",
    "OPEN-AUGUR-6",
    "OPEN-AUGUR-7",
    "OPEN-AUGUR-8",
    "OPEN-AUGUR-9",
    "OPEN-AUGUR-10",
    "OPEN-AUGUR-11",
    "OPEN-NEMESIS-1",
    "OPEN-NEMESIS-2",
    "OPEN-NEMESIS-3",
    "OPEN-NEMESIS-4",
    "OPEN-NEMESIS-5",
    "OPEN-AUTOPSY-1",
    "OPEN-AUTOPSY-2",
    "OPEN-AUTOPSY-3",
    "OPEN-AUTOPSY-4",
];

/// The five rows that block nothing, with the bead that carries each.
const NON_BLOCKING: &[(&str, &str)] = &[
    ("OPEN-AUGUR-11", "N25d-48"),
    ("OPEN-NEMESIS-4", "N26b-22"),
    ("OPEN-NEMESIS-5", "N26b-23"),
    ("OPEN-AUTOPSY-3", "N27b-22"),
    ("OPEN-AUTOPSY-4", "N27b-27"),
];

fn part5_rows(rows: &[OpenQuestionRow]) -> Vec<&OpenQuestionRow> {
    rows.iter()
        .filter(|r| PART5_CODES.contains(&r.subsystem_code()))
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

fn toml_files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            toml_files_under(&path, out);
        } else if path.extension().is_some_and(|e| e == "toml") {
            out.push(path);
        }
    }
}

#[test]
fn twenty_rows_load() {
    let root = workspace_root();
    let reg = load_register(&root).expect("registries/open.toml must load cleanly");
    let p5 = part5_rows(&reg.rows);
    assert_eq!(p5.len(), 20, "N41-OPEN5 must populate exactly 20 rows");

    let closed: Vec<&str> = p5
        .iter()
        .filter(|r| r.status == OpenStatus::Closed)
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(closed, ["OPEN-AUGUR-6"], "one row is closed at entry");

    for row in p5.iter().filter(|r| r.status != OpenStatus::Closed) {
        assert_eq!(
            row.status,
            OpenStatus::Open,
            "`{}` is open at entry",
            row.id
        );
        assert!(!row.question.trim().is_empty());
        assert!(!row.owner.trim().is_empty());
        assert!(!row.default.trim().is_empty());
        assert!(!row.decided_by.reference.trim().is_empty());
        assert!(!row.blocks.is_empty());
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
    }

    // Rows whose deadline is the milestone of the gate they block.
    let gate_reg = GateRegistry::load(&root).expect("load registries/gates.toml");
    for (open_id, gate_id, m) in [
        ("OPEN-AUGUR-1", "GATE-AUGUR-01", Milestone::M1),
        ("OPEN-AUGUR-2", "GATE-AUGUR-02", Milestone::M1),
        ("OPEN-AUGUR-3", "GATE-AUGUR-09", Milestone::M3),
        ("OPEN-NEMESIS-2", "GATE-NEMESIS-05", Milestone::M3),
        ("OPEN-AUTOPSY-2", "GATE-AUTOPSY-03", Milestone::M3),
    ] {
        let row = reg.resolve(open_id).expect(open_id);
        assert_eq!(row.deadline, Deadline::Milestone(m), "`{open_id}` deadline");
        assert!(
            row.blocks.iter().any(|b| b == gate_id),
            "`{open_id}` blocks `{gate_id}`"
        );
        let parts: Vec<String> = gate_reg
            .get(gate_id)
            .unwrap_or_else(|| panic!("gate `{gate_id}` missing from registries/gates.toml"))
            .effective_parts()
            .into_iter()
            .map(|p| p.milestone)
            .collect();
        assert!(
            parts.iter().any(|p| p == m.as_str()),
            "`{open_id}` deadline `{m}` not among `{gate_id}`'s parts {parts:?}"
        );
    }
    // OPEN-AUGUR-4 is due when KILL-AUGUR-TIE is decided.
    let augur4 = reg.resolve("OPEN-AUGUR-4").expect("OPEN-AUGUR-4");
    assert!(augur4.blocks.iter().any(|b| b == "KILL-AUGUR-TIE"));
    assert_eq!(augur4.deadline, Deadline::Milestone(Milestone::M3));

    check_printout_matches(&root)
        .expect("committed docs/delivery/open-questions.md must match registries/open.toml");
}

#[test]
fn ids_match_expected_set() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let p5 = part5_rows(&reg.rows);

    let actual: BTreeSet<&str> = p5.iter().map(|r| r.id.as_str()).collect();
    let expected: BTreeSet<&str> = EXPECTED_PART5_IDS.iter().copied().collect();
    assert_eq!(
        actual, expected,
        "part-5 identifiers must be AUGUR-1..11, NEMESIS-1..5, AUTOPSY-1..4"
    );

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for row in &p5 {
        *counts.entry(row.subsystem_code()).or_default() += 1;
    }
    assert_eq!(counts.get("AUGUR"), Some(&11));
    assert_eq!(counts.get("NEMESIS"), Some(&5));
    assert_eq!(counts.get("AUTOPSY"), Some(&4));
}

#[test]
fn augur_6_is_tombstoned() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let augur6 = reg.resolve("OPEN-AUGUR-6").expect("OPEN-AUGUR-6");

    assert_eq!(augur6.status, OpenStatus::Closed);
    assert_eq!(augur6.adr, "ADR-WS-02");
    assert_eq!(augur6.decided_by.kind, DecidedByKind::Adr);
    assert_eq!(augur6.decided_by.reference, "ADR-WS-02");
    assert_eq!(augur6.default_effect, DefaultEffect::None);
    assert!(augur6.is_non_blocking());
    assert_eq!(augur6.deadline, Deadline::None);
    assert!(augur6.default.contains("`frob-cert`") && augur6.default.contains("`frob-lemma`"));
    assert!(augur6.note.contains("tombstoned"));
    assert!(SETTLED_AT_ENTRY.contains(&("OPEN-AUGUR-6", OpenStatus::Closed)));
}

#[test]
fn second_question_under_augur_6_rejected() {
    // Negative control: a second question under the retired identifier OPEN-AUGUR-6.
    let root = workspace_root();
    let prev = load_register(&root).expect("load the live register as the previous state");
    let raw = fs::read_to_string(root.join(OPEN_PATH)).expect("read registries/open.toml");

    let reused = raw.replacen(
        "question = \"Where the standard-library-only checking code lives, and who writes bundles\"",
        "question = \"Which crate hosts the mission planner\"",
        1,
    );
    assert_ne!(raw, reused, "the plant must change OPEN-AUGUR-6's question");
    let err = parse_and_validate_bytes(
        reused.as_bytes(),
        OPEN_PATH,
        Some(&root),
        &no_check_options(Some(prev.clone())),
    )
    .expect_err("a second question under a closed identifier must be refused");
    assert_eq!(err.rule, 5);
    assert_eq!(err.reason, HarnessReason::OpenIdReused);
    assert_eq!(err.row.as_deref(), Some("OPEN-AUGUR-6"));

    let reopened = raw.replacen(
        "status = \"closed\"\nadr = \"ADR-WS-02\"",
        "status = \"open\"\nadr = \"ADR-WS-02\"",
        1,
    );
    assert_ne!(raw, reopened, "the plant must reopen OPEN-AUGUR-6");
    let err = parse_and_validate_bytes(
        reopened.as_bytes(),
        OPEN_PATH,
        Some(&root),
        &no_check_options(Some(prev)),
    )
    .expect_err("reopening a closed identifier must be refused");
    assert_eq!(err.rule, 5);
    assert_eq!(err.reason, HarnessReason::OpenIdReused);
}

#[test]
fn decision_beads_resolve() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let tracker_keys = load_tracker_keys(&root);

    for row in part5_rows(&reg.rows) {
        assert!(
            !row.pending_decision_bead,
            "`{}` names an existing bead",
            row.id
        );
        assert!(
            tracker_keys.contains(&row.decision_bead),
            "decision_bead `{}` on `{}` must exist (and not be superseded) in .beads/issues.jsonl",
            row.decision_bead,
            row.id
        );
    }
    for &(id, bead) in NON_BLOCKING {
        let row = reg.resolve(id).expect(id);
        assert!(row.is_non_blocking(), "`{id}` blocks nothing");
        assert_eq!(
            row.decision_bead, bead,
            "`{id}` names the bead that carries it"
        );
    }
    let blocking: Vec<&str> = part5_rows(&reg.rows)
        .into_iter()
        .filter(|r| r.status != OpenStatus::Closed && r.is_non_blocking())
        .map(|r| r.id.as_str())
        .collect();
    let expected: Vec<&str> = NON_BLOCKING.iter().map(|&(id, _)| id).collect();
    assert_eq!(
        blocking, expected,
        "exactly the five non-blocking rows block nothing"
    );

    assert_eq!(
        reg.resolve("OPEN-AUGUR-3")
            .expect("OPEN-AUGUR-3")
            .decision_bead,
        "N25b-08"
    );
    let shared = |id: &str| reg.resolve(id).expect(id).decision_bead.clone();
    assert_eq!(shared("OPEN-AUTOPSY-1"), shared("OPEN-AUTOPSY-2"));
}

#[test]
fn owner_rows() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");

    for (id, owner) in [
        ("OPEN-AUGUR-4", "Owner"),
        ("OPEN-AUGUR-10", "Owner"),
        ("OPEN-NEMESIS-3", "Project lead"),
    ] {
        let row = reg.resolve(id).expect(id);
        assert_eq!(row.owner, owner, "`{id}` owner");
        assert_eq!(
            row.decided_by.kind,
            DecidedByKind::Owner,
            "`{id}` is the owner's decision"
        );
        let Deadline::Milestone(deadline) = row.deadline else {
            panic!("`{id}` must have a milestone deadline");
        };
        let asked = deadline.asked_at_for_deadline();
        assert_eq!(row.asked_at, Some(asked));
        assert!(
            row.note.contains(&format!(
                "Asked of the owner at {asked}, one milestone before its {deadline} deadline"
            )),
            "`{id}` must record when it is asked: {}",
            row.note
        );
        assert!(
            row.note.contains("default cost: "),
            "`{id}` must carry the cost of its default: {}",
            row.note
        );
    }
    let augur4 = reg.resolve("OPEN-AUGUR-4").expect("OPEN-AUGUR-4");
    assert!(
        augur4
            .note
            .contains("unresolved that a general solver would close")
    );
    let augur10 = reg.resolve("OPEN-AUGUR-10").expect("OPEN-AUGUR-10");
    assert_eq!(augur10.deadline, Deadline::Milestone(Milestone::M6));
    assert!(augur10.note.contains("nothing on the critical path"));
    let nemesis3 = reg.resolve("OPEN-NEMESIS-3").expect("OPEN-NEMESIS-3");
    assert!(nemesis3.note.contains("the lowest certified rate is 10⁻⁵"));
}

#[test]
fn defaults_quote_known_numbers() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let row = |id: &str| reg.resolve(id).unwrap_or_else(|| panic!("{id}")).clone();

    assert!(row("OPEN-AUGUR-3").default.contains("above six parameters"));
    assert!(
        row("OPEN-AUGUR-7")
            .default
            .starts_with("Exit 2 with `resolution-unmet`")
    );
    let nemesis3 = row("OPEN-NEMESIS-3");
    assert!(nemesis3.default.contains("10⁻⁵") && nemesis3.default.contains("10⁻⁶"));
    assert!(nemesis3.note.contains("2,995,731"));
    // The zero-failure rule: n = ln(1/δ) / -ln(1 - p) at δ = 0.05, p = 10⁻⁶.
    let n = 20.0_f64.ln() / -(-1e-6_f64).ln_1p();
    assert!(n > 2_995_730.0 && n <= 2_995_731.0, "n = {n}");
    assert!(row("OPEN-NEMESIS-4").question.contains("10⁶"));
    let autopsy1 = row("OPEN-AUTOPSY-1");
    assert!(
        autopsy1.default.contains("8 replicates at 10⁻¹²")
            && autopsy1.default.contains("8 at 10⁻⁷")
    );
    assert!(row("OPEN-AUTOPSY-3").default.contains("at most 2 s"));
}

#[test]
fn certified_rate_below_1e5_refused_while_nemesis_3_at_default() {
    // Negative control: a certified failure rate of 10⁻⁶ recorded while OPEN-NEMESIS-3 is at
    // its default.
    let root = workspace_root();
    let mut reg = load_register(&root).expect("load registries/open.toml");

    let err = check_certified_failure_rate_allowed(&reg, 1e-6)
        .expect_err("a certified 10⁻⁶ must be refused while OPEN-NEMESIS-3 is open");
    assert_eq!(err.rule, 2);
    assert_eq!(err.reason, HarnessReason::OpenDefaultAddsClaim);
    assert_eq!(err.row.as_deref(), Some("OPEN-NEMESIS-3"));
    check_certified_failure_rate_allowed(&reg, 1e-5).expect("10⁻⁵ is certifiable at the default");
    check_certified_failure_rate_allowed(&reg, 1e-4).expect("10⁻⁴ is certifiable at the default");

    reg.resolve_mut("OPEN-NEMESIS-3")
        .expect("OPEN-NEMESIS-3")
        .status = OpenStatus::Defaulted;
    check_certified_failure_rate_allowed(&reg, 1e-6)
        .expect_err("a certified 10⁻⁶ must be refused while OPEN-NEMESIS-3 is defaulted");
    reg.resolve_mut("OPEN-NEMESIS-3")
        .expect("OPEN-NEMESIS-3")
        .status = OpenStatus::Decided;
    check_certified_failure_rate_allowed(&reg, 1e-6)
        .expect("a certified 10⁻⁶ is allowed once the owner has ruled on the envelope");
}

#[test]
fn region_certificate_over_six_parameters_refused_while_augur_3_at_default() {
    // Negative control: a region certificate over seven parameters while OPEN-AUGUR-3 is at
    // its default.
    let root = workspace_root();
    let mut reg = load_register(&root).expect("load registries/open.toml");

    let err = check_region_certificate_allowed(&reg, 7)
        .expect_err("seven parameters must be refused while OPEN-AUGUR-3 is open");
    assert_eq!(err.rule, 2);
    assert_eq!(err.reason, HarnessReason::OpenDefaultAddsClaim);
    assert_eq!(err.row.as_deref(), Some("OPEN-AUGUR-3"));
    check_region_certificate_allowed(&reg, 6).expect("six parameters are within the default");

    reg.resolve_mut("OPEN-AUGUR-3")
        .expect("OPEN-AUGUR-3")
        .status = OpenStatus::Decided;
    check_region_certificate_allowed(&reg, 7)
        .expect("seven parameters are allowed once the measurement has decided the question");
}

#[test]
fn one_file_for_augur_rows() {
    // The Augur chapter's register battery (N25d-48) and this register read the same records:
    // no TOML file other than registries/open.toml defines an OPEN-AUGUR row.
    let root = workspace_root();
    let mut files = Vec::new();
    toml_files_under(&root.join("registries"), &mut files);
    toml_files_under(&root.join("crates"), &mut files);
    let open = root.join(OPEN_PATH);
    let mut defining = Vec::new();
    for path in files {
        if path == open || path.components().any(|c| c.as_os_str() == "target") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if text.contains("id = \"OPEN-AUGUR-") {
            defining.push(path.display().to_string());
        }
    }
    let fixtures_only: Vec<&String> = defining
        .iter()
        .filter(|p| !p.contains("/tests/fixtures/"))
        .collect();
    assert!(
        fixtures_only.is_empty(),
        "OPEN-AUGUR rows must live only in registries/open.toml; also defined in {fixtures_only:?}"
    );
}
