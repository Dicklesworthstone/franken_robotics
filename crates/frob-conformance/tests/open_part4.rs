#![deny(unsafe_code)]

//! Integration tests for `N41-OPEN4`: `registries/open.toml`, part 4 — the 19 open
//! questions of Reflex (4), gaits (2), shields (2), Cortex (6) and Arena (5).
//!
//! All tests filter to the five part-4 codes (`REFLEX`, `GAIT`, `SHIELD`, `CORTEX`, `ARENA`)
//! so this suite stays green as `N41-OPEN5` through `N41-OPEN8` append the remaining rows.
//! Scratch workspaces live under `BIG_SCRATCH` or `TMPDIR`; nothing is deleted.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::exit::open::{
    CONFIRMED_BY_GATE_REGISTER, Deadline, DecidedByKind, DefaultEffect, DueReading, LoadOptions,
    Milestone, OPEN_LOCK_PATH, OPEN_PATH, OPEN_TEMPLATE_PATH, OpenQuestionRow, OpenStatus,
    check_family_policy_result_allowed, check_printout_matches, check_qualified_claim_allowed, due,
    load_register, parse_and_validate_bytes, take_default, workspace_root,
};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::reasons::HarnessReason;

const PART4_CODES: &[&str] = &["REFLEX", "GAIT", "SHIELD", "CORTEX", "ARENA"];

const EXPECTED_PART4_IDS: &[&str] = &[
    "OPEN-REFLEX-1",
    "OPEN-REFLEX-2",
    "OPEN-REFLEX-3",
    "OPEN-REFLEX-4",
    "OPEN-GAIT-1",
    "OPEN-GAIT-2",
    "OPEN-SHIELD-1",
    "OPEN-SHIELD-2",
    "OPEN-CORTEX-1",
    "OPEN-CORTEX-2",
    "OPEN-CORTEX-3",
    "OPEN-CORTEX-4",
    "OPEN-CORTEX-5",
    "OPEN-CORTEX-6",
    "OPEN-ARENA-1",
    "OPEN-ARENA-2",
    "OPEN-ARENA-3",
    "OPEN-ARENA-4",
    "OPEN-ARENA-5",
];

/// The owner rows of part 4 (§42.2): identifier and owner field.
const OWNER_ROWS: &[(&str, &str)] = &[
    ("OPEN-SHIELD-2", "Owner"),
    ("OPEN-CORTEX-1", "Owner"),
    ("OPEN-ARENA-3", "Project lead"),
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
        .join("frob-OliveCastle")
        .join(format!("open-part4-{label}-{nanos}-{seq}"));
    fs::create_dir_all(dir.join("registries")).expect("mkdir scratch registries");
    fs::create_dir_all(dir.join("docs/adr/templates")).expect("mkdir scratch docs/adr/templates");
    fs::create_dir_all(dir.join("docs/delivery")).expect("mkdir scratch docs/delivery");
    dir
}

fn part4_rows(rows: &[OpenQuestionRow]) -> Vec<&OpenQuestionRow> {
    rows.iter()
        .filter(|r| PART4_CODES.contains(&r.subsystem_code()))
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

/// The text of one `[[open]]` record of `raw`, from its `id` line up to the next record.
fn row_block<'a>(raw: &'a str, id: &str) -> &'a str {
    let marker = format!("id = \"{id}\"");
    let idx = raw.find(&marker).unwrap_or_else(|| panic!("{id} present"));
    let end = raw[idx + marker.len()..]
        .find("[[open]]")
        .map_or(raw.len(), |off| idx + marker.len() + off);
    &raw[idx..end]
}

/// The whitespace-delimited token just before `marker` in `text`, stripped of brackets.
fn number_before<'a>(text: &'a str, marker: &str) -> &'a str {
    let idx = text
        .find(marker)
        .unwrap_or_else(|| panic!("`{marker}` not found in `{text}`"));
    text[..idx]
        .split_whitespace()
        .last()
        .expect("a token before the marker")
        .trim_matches(|c: char| c == '(' || c == ',')
}

/// The token just after `marker` in `text`, parsed as a number.
fn number_after(text: &str, marker: &str) -> f64 {
    let idx = text
        .find(marker)
        .unwrap_or_else(|| panic!("`{marker}` not found in `{text}`"));
    text[idx + marker.len()..]
        .split_whitespace()
        .next()
        .expect("a token after the marker")
        .parse()
        .expect("a number after the marker")
}

#[test]
fn nineteen_rows_load() {
    let root = workspace_root();
    let reg = load_register(&root).expect("registries/open.toml must load cleanly");
    let p4 = part4_rows(&reg.rows);
    assert_eq!(p4.len(), 19, "N41-OPEN4 must populate exactly 19 rows");

    for row in &p4 {
        assert_eq!(
            row.status,
            OpenStatus::Open,
            "all 19 part-4 rows are open at entry (got {:?} on `{}`)",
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
        assert_eq!(
            row.asked_at,
            row.effective_asked_at(),
            "`{}` must be asked one milestone before its deadline",
            row.id
        );
    }

    // The two rows that block nothing: OPEN-GAIT-1 keeps the gait work's milestone,
    // OPEN-CORTEX-5 has no deadline.
    let gait1 = reg.resolve("OPEN-GAIT-1").expect("OPEN-GAIT-1");
    assert!(gait1.is_non_blocking());
    assert_eq!(gait1.deadline, Deadline::Milestone(Milestone::M4));
    let cortex5 = reg.resolve("OPEN-CORTEX-5").expect("OPEN-CORTEX-5");
    assert!(cortex5.is_non_blocking());
    assert_eq!(cortex5.deadline, Deadline::None);
    assert_eq!(cortex5.asked_at, None);

    // Rows whose deadline is the milestone of the gate they block.
    let gate_reg = GateRegistry::load(&root).expect("load registries/gates.toml");
    let gate_milestones = |gate_id: &str| -> Vec<Milestone> {
        gate_reg
            .get(gate_id)
            .unwrap_or_else(|| panic!("gate `{gate_id}` missing from registries/gates.toml"))
            .effective_parts()
            .into_iter()
            .map(|p| Milestone::parse(&p.milestone).expect("gate part milestone parses"))
            .collect()
    };
    let at_gate: &[(&str, &str, Milestone)] = &[
        ("OPEN-REFLEX-2", "GATE-REFLEX-04", Milestone::M3),
        ("OPEN-REFLEX-3", "GATE-REFLEX-05", Milestone::M3),
        ("OPEN-REFLEX-4", "GATE-REFLEX-06", Milestone::M4),
        ("OPEN-GAIT-2", "GATE-GAIT-02", Milestone::M4),
        ("OPEN-CORTEX-2", "GATE-CORTEX-07", Milestone::M2),
        ("OPEN-CORTEX-3", "GATE-CORTEX-13", Milestone::M4),
        ("OPEN-CORTEX-4", "GATE-CORTEX-16", Milestone::M3),
        ("OPEN-CORTEX-6", "GATE-CORTEX-05", Milestone::M2),
        ("OPEN-ARENA-4", "GATE-ARENA-06", Milestone::M2),
    ];
    for &(open_id, gate_id, m) in at_gate {
        let row = reg.resolve(open_id).expect(open_id);
        assert_eq!(row.deadline, Deadline::Milestone(m), "`{open_id}` deadline");
        assert!(
            row.blocks.iter().any(|b| b.contains(gate_id)),
            "`{open_id}` must block `{gate_id}`"
        );
        assert!(
            gate_milestones(gate_id).contains(&m),
            "`{open_id}` deadline `{m}` not among `{gate_id}`'s parts"
        );
    }
    // Owner rows decided a milestone before their gates: the numbers are fixed before the
    // data they judge exist.
    let before_gate: &[(&str, &[&str], Milestone)] = &[
        (
            "OPEN-SHIELD-2",
            &["GATE-SHIELD-03", "GATE-SHIELD-04"],
            Milestone::M3,
        ),
        ("OPEN-CORTEX-1", &["GATE-CORTEX-11"], Milestone::M3),
        ("OPEN-ARENA-3", &["GATE-QUAL-01"], Milestone::M2),
    ];
    for &(open_id, gates, m) in before_gate {
        let row = reg.resolve(open_id).expect(open_id);
        assert_eq!(row.deadline, Deadline::Milestone(m), "`{open_id}` deadline");
        for &gate_id in gates {
            assert!(
                row.blocks.iter().any(|b| b == gate_id),
                "`{open_id}` must block `{gate_id}`"
            );
            assert!(
                gate_milestones(gate_id).iter().all(|g| *g > m),
                "`{gate_id}` must be measured after `{open_id}` is due at `{m}`"
            );
        }
    }

    check_printout_matches(&root)
        .expect("committed docs/delivery/open-questions.md must match registries/open.toml");
}

#[test]
fn ids_match_expected_set() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let p4 = part4_rows(&reg.rows);

    let actual: BTreeSet<&str> = p4.iter().map(|r| r.id.as_str()).collect();
    let expected: BTreeSet<&str> = EXPECTED_PART4_IDS.iter().copied().collect();
    assert_eq!(
        actual, expected,
        "part-4 identifiers must be REFLEX-1..4, GAIT-1..2, SHIELD-1..2, CORTEX-1..6, ARENA-1..5"
    );

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for row in &p4 {
        *counts.entry(row.subsystem_code()).or_default() += 1;
    }
    assert_eq!(counts.get("REFLEX"), Some(&4));
    assert_eq!(counts.get("GAIT"), Some(&2));
    assert_eq!(counts.get("SHIELD"), Some(&2));
    assert_eq!(counts.get("CORTEX"), Some(&6));
    assert_eq!(counts.get("ARENA"), Some(&5));
}

#[test]
fn reflex_2_confirmed_pair_matches_gate_register() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");

    let reflex2 = reg.resolve("OPEN-REFLEX-2").expect("OPEN-REFLEX-2");
    assert!(reflex2.confirmed_by_gate_register);
    assert!(CONFIRMED_BY_GATE_REGISTER.contains(&"OPEN-REFLEX-2"));
    for row in part4_rows(&reg.rows) {
        if row.id != "OPEN-REFLEX-2" {
            assert!(
                !row.confirmed_by_gate_register,
                "only OPEN-REFLEX-2 of part 4 is confirmed by the gate register (`{}`)",
                row.id
            );
        }
    }

    // Known answers: the question names both pairs, and the default is the stricter one.
    assert!(reflex2.question.contains("(0.7, 0.5)") && reflex2.question.contains("(0.6, 0.3)"));
    let row_pair = (
        number_before(&reflex2.default, " to select"),
        number_before(&reflex2.default, " to discard"),
    );
    assert_eq!(row_pair, ("0.7", "0.5"));

    let gate_reg = GateRegistry::load(&root).expect("load registries/gates.toml");
    let threshold = &gate_reg
        .get("GATE-REFLEX-04")
        .expect("GATE-REFLEX-04 in registries/gates.toml")
        .threshold;
    let gate_pair = (
        number_before(threshold, " lets the rung select"),
        number_before(threshold, " lets it discard"),
    );
    assert_eq!(
        row_pair, gate_pair,
        "OPEN-REFLEX-2's default must equal GATE-REFLEX-04's pair"
    );
}

#[test]
fn reflex_2_looser_pair_without_adr_rejected() {
    // Negative control: OPEN-REFLEX-2 edited to the looser pair with no ADR is refused when
    // compared against the last recorded register state.
    let real = workspace_root();
    let prev = load_register(&real).expect("load the live register as the previous state");
    let raw = fs::read_to_string(real.join(OPEN_PATH)).expect("read registries/open.toml");
    let mutated = raw.replacen(
        "The stricter pair (0.7 to select, 0.5 to discard)",
        "The looser pair (0.6 to select, 0.3 to discard)",
        1,
    );
    assert_ne!(raw, mutated, "the plant must alter OPEN-REFLEX-2's default");

    let opts = LoadOptions {
        verify_records: true,
        verify_decision_beads: false,
        verify_lock: false,
        current_milestone: None,
        previous: Some(prev),
    };
    let err = parse_and_validate_bytes(mutated.as_bytes(), OPEN_PATH, Some(&real), &opts)
        .expect_err("the looser pair without an ADR must be refused");
    assert_eq!(err.rule, 4);
    assert_eq!(err.reason, HarnessReason::OpenClosedWithoutRecord);
    assert_eq!(err.row.as_deref(), Some("OPEN-REFLEX-2"));
}

#[test]
fn cortex_5_discounts() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let cortex5 = reg.resolve("OPEN-CORTEX-5").expect("OPEN-CORTEX-5");

    let beta = number_after(&cortex5.default, "β = ");
    let kappa = number_after(&cortex5.default, "κ = ");
    let dt_ms = number_before(&cortex5.default, " ms");
    assert!((beta - 0.5025).abs() < 1e-12 && (kappa - 2.565).abs() < 1e-12);
    assert_eq!(dt_ms, "20");
    let dt = 0.02_f64;

    // β·Δt = 0.01005 and κ·Δt = 0.0513, the exponents the row's note quotes.
    assert!((beta * dt - 0.01005).abs() < 1e-12);
    assert!((kappa * dt - 0.0513).abs() < 1e-12);
    assert!(cortex5.note.contains("−0.01005") && cortex5.note.contains("−0.0513"));

    let gamma = (-beta * dt).exp();
    let lambda = (-kappa * dt).exp();
    assert!((gamma - 0.990_000_3).abs() < 1e-7, "γ = {gamma}");
    assert!((lambda - 0.949_993_6).abs() < 1e-7, "λ = {lambda}");
    // To three significant figures: 0.990 and 0.950.
    assert_eq!(format!("{gamma:.3}"), "0.990");
    assert_eq!(format!("{lambda:.3}"), "0.950");
    assert!(cortex5.default.contains("γ = 0.99") && cortex5.default.contains("λ = 0.95"));
}

#[test]
fn owner_rows() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");

    for &(id, owner) in OWNER_ROWS {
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
                "at {asked}, one milestone before its {deadline} deadline"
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

    let shield2 = reg.resolve("OPEN-SHIELD-2").expect("OPEN-SHIELD-2");
    assert_eq!(shield2.default, "α = 10⁻³ and a budget of 10⁻³ per episode");
    assert!(shield2.note.contains("999"));

    let cortex1 = reg.resolve("OPEN-CORTEX-1").expect("OPEN-CORTEX-1");
    assert_eq!(cortex1.default, "No pretraining");
    assert!(
        cortex1
            .note
            .contains("M4 needs the answer on its first day")
    );
    assert!(cortex1.note.contains("60 GPU-hours") && cortex1.note.contains("200 designs"));
    assert!(cortex1.removed_capability().contains("family policies"));
    assert_eq!(
        cortex1.result_label(),
        "no-family-policy (specialists-only)"
    );

    let arena3 = reg.resolve("OPEN-ARENA-3").expect("OPEN-ARENA-3");
    assert!(arena3.note.starts_with("A question for the owner"));
    assert!(arena3.default.contains("20 requests at 256 clusters"));
    assert!(arena3.question.contains("`qual:admin`"));
}

#[test]
fn decision_beads_resolve() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load registries/open.toml");
    let tracker_keys = load_tracker_keys(&root);

    // Where two units had drafted a decision bead, the row names the one the chapter group kept.
    let kept: &[(&str, &str)] = &[
        ("OPEN-SHIELD-1", "N22b-17"),
        ("OPEN-SHIELD-2", "N22b-27"),
        ("OPEN-CORTEX-1", "N23b-24"),
        ("OPEN-CORTEX-2", "N23b-25"),
        ("OPEN-CORTEX-3", "N23a-29"),
    ];
    for &(open_id, bead) in kept {
        assert_eq!(reg.resolve(open_id).expect(open_id).decision_bead, bead);
    }
    // Shared decision beads.
    for (a, b) in [
        ("OPEN-GAIT-1", "OPEN-GAIT-2"),
        ("OPEN-ARENA-1", "OPEN-ARENA-2"),
        ("OPEN-CORTEX-2", "OPEN-CORTEX-5"),
    ] {
        assert_eq!(
            reg.resolve(a).expect(a).decision_bead,
            reg.resolve(b).expect(b).decision_bead,
            "`{a}` and `{b}` share a decision bead"
        );
    }

    for row in part4_rows(&reg.rows) {
        assert!(
            !row.pending_decision_bead,
            "`{}` must name an existing bead",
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
fn family_policy_result_refused_while_cortex_1_at_default() {
    // Negative control: a result labelled as from a family policy while OPEN-CORTEX-1 is at
    // its default (no pretraining).
    let root = workspace_root();
    let mut reg = load_register(&root).expect("load registries/open.toml");

    let err = check_family_policy_result_allowed(&reg)
        .expect_err("a family-policy result must be refused while OPEN-CORTEX-1 is open");
    assert_eq!(err.rule, 2);
    assert_eq!(err.reason, HarnessReason::OpenDefaultAddsClaim);
    assert_eq!(err.row.as_deref(), Some("OPEN-CORTEX-1"));

    reg.resolve_mut("OPEN-CORTEX-1")
        .expect("OPEN-CORTEX-1")
        .status = OpenStatus::Defaulted;
    check_family_policy_result_allowed(&reg)
        .expect_err("a family-policy result must be refused while OPEN-CORTEX-1 is defaulted");

    reg.resolve_mut("OPEN-CORTEX-1")
        .expect("OPEN-CORTEX-1")
        .status = OpenStatus::Decided;
    check_family_policy_result_allowed(&reg)
        .expect("a family-policy result is allowed once the owner has decided an envelope");

    // A register without the row fails closed.
    let raw = fs::read_to_string(root.join(OPEN_PATH)).expect("read registries/open.toml");
    let only_reflex3 = format!(
        "schema = \"frob.open/1\"\n\n[[open]]\n{}",
        row_block(&raw, "OPEN-REFLEX-3")
    );
    let opts = LoadOptions {
        verify_records: false,
        verify_decision_beads: false,
        verify_lock: false,
        current_milestone: None,
        previous: None,
    };
    let small = parse_and_validate_bytes(only_reflex3.as_bytes(), OPEN_PATH, Some(&root), &opts)
        .expect("a one-row register loads");
    let err = check_family_policy_result_allowed(&small)
        .expect_err("a register without OPEN-CORTEX-1 must refuse a family-policy result");
    assert_eq!(err.reason, HarnessReason::OpenDefaultAddsClaim);
}

#[test]
fn qualified_result_refused_without_sealed_family() {
    // Negative control: a result called `qualified` with no sealed family on record.
    let root = workspace_root();
    let mut reg = load_register(&root).expect("load registries/open.toml");

    let err = check_qualified_claim_allowed(&reg, 0)
        .expect_err("`qualified` must be refused with no sealed family on record");
    assert_eq!(err.rule, 2);
    assert_eq!(err.reason, HarnessReason::OpenDefaultAddsClaim);
    assert_eq!(err.row.as_deref(), Some("OPEN-ARENA-3"));
    check_qualified_claim_allowed(&reg, 1).expect("one sealed family on record allows the label");

    // The owner's decision sizes the families; it does not stand in for one.
    reg.resolve_mut("OPEN-ARENA-3")
        .expect("OPEN-ARENA-3")
        .status = OpenStatus::Decided;
    check_qualified_claim_allowed(&reg, 0)
        .expect_err("a decided OPEN-ARENA-3 still needs a sealed family on record");
}

#[test]
fn cortex_1_m3_walk() {
    // The M3 walk on a scratch copy: OPEN-CORTEX-1 at its default produces the default ADR,
    // the M3 due list reads it `defaulted`, and the M4 variant has no family policy.
    let real = workspace_root();
    let ws = scratch_dir("cortex1-m3");
    for rel in [
        "registries/subsystems.toml",
        OPEN_PATH,
        OPEN_LOCK_PATH,
        OPEN_TEMPLATE_PATH,
    ] {
        fs::copy(real.join(rel), ws.join(rel)).unwrap_or_else(|e| panic!("copy {rel}: {e}"));
    }
    let live = load_register(&real).expect("load the live register");
    for row in &live.rows {
        let adr = row.adr.trim();
        if adr.is_empty() {
            continue;
        }
        let candidates = [
            PathBuf::from(adr),
            PathBuf::from("docs/adr").join(adr),
            PathBuf::from("docs/adr").join(format!("{adr}.md")),
        ];
        if let Some(rel) = candidates.into_iter().find(|p| real.join(p).is_file()) {
            let dst = ws.join(&rel);
            if !dst.is_file() {
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent).expect("mkdir scratch ADR parent");
                }
                fs::copy(real.join(&rel), &dst)
                    .unwrap_or_else(|e| panic!("copy {}: {e}", rel.display()));
            }
        }
    }
    let beads: BTreeSet<&str> = live
        .rows
        .iter()
        .map(|r| r.decision_bead.as_str())
        .filter(|b| !b.is_empty())
        .collect();
    let tracker: String = beads.iter().map(|b| format!("{b}\n")).collect();
    fs::write(ws.join("registries/tracker_beads.txt"), tracker).expect("write tracker_beads.txt");

    let res = take_default(&ws, "OPEN-CORTEX-1", Milestone::M3)
        .expect("defaulting OPEN-CORTEX-1 at M3 must succeed");
    assert_eq!(res.status_after, OpenStatus::Defaulted);
    assert_eq!(res.adr_path, "docs/adr/ADR-OPEN-CORTEX-1-M3-default.md");
    assert_eq!(res.result_label, "no-family-policy (specialists-only)");
    let adr = fs::read_to_string(ws.join(&res.adr_path)).expect("read the default ADR");
    for needle in [
        "OPEN-CORTEX-1",
        "family policies",
        "specialists and inheritance",
        "GATE-CORTEX-11",
        "no-family-policy (specialists-only)",
    ] {
        assert!(adr.contains(needle), "default ADR must contain `{needle}`");
    }

    let reg = load_register(&ws).expect("the defaulted scratch register loads");
    let cortex1 = reg.resolve("OPEN-CORTEX-1").expect("OPEN-CORTEX-1");
    assert_eq!(cortex1.status, OpenStatus::Defaulted);
    assert_eq!(cortex1.adr, res.adr_path);

    let report = due(&ws, &reg, Milestone::M3).expect("due(M3) must succeed");
    let entry = report
        .entries
        .iter()
        .find(|e| e.id == "OPEN-CORTEX-1")
        .expect("OPEN-CORTEX-1 is due at M3");
    assert_eq!(entry.reading, DueReading::Defaulted);
    assert!(
        entry
            .removed_capability
            .as_deref()
            .is_some_and(|c| c.contains("family policies")),
        "the M3 reading must name the removed capability: {:?}",
        entry.removed_capability
    );
    // M4 then exits in its variant with no family policy.
    check_family_policy_result_allowed(&reg)
        .expect_err("no family-policy result after OPEN-CORTEX-1 is defaulted at M3");
}
