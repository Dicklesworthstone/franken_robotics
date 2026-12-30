#![deny(unsafe_code)]

//! Integration tests for `N41-03`: the open-question register (`registries/open.toml`,
//! schema `frob.open/1`), the loader rules, append-only `registries/open.lock`,
//! default-ADR writer, `due(Mn)` query (including `per-row` obligation tracking),
//! `defaults-product` (`K41-16`, `K41-17`), deterministic Markdown printout
//! (`docs/delivery/open-questions.md`), and the compiled `open_questions` example target.
//!
//! Uses real fixture files under `tests/fixtures/open/` and scratch copies under
//! `${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-IndigoFalcon/` (never deletes any file or directory).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::exit::open::{
    ADOPTED_IDS, ALL_DEFAULTS_SEVEN_LIMITS, CONFIRMED_BY_GATE_REGISTER, Deadline, DecidedBy,
    DecidedByKind, DefaultEffect, DueReading, EXPECTED_ADOPTED_ROWS, EXPECTED_SUBSYSTEM_TABLE_ROWS,
    EXPECTED_TOTAL_ROWS, LoadOptions, Milestone, OPEN_LOCK_PATH, OPEN_PATH, OPEN_PRINTOUT_PATH,
    OPEN_TEMPLATE_PATH, OpenLock, OpenQuestionRow, OpenRegister, OpenStatus, SETTLED_AT_ENTRY,
    SIX_THAT_MATTER_IN_DUE_ORDER, check_complete, check_lock_matches, check_printout_matches,
    defaults_product, due, load_register, load_register_with_options, parse_and_validate_bytes,
    render_open_lock, render_open_questions_markdown, render_open_toml, run_cli, take_default,
    workspace_root,
};
use frob_conformance::exit::review::{
    AttachedCheckEntry, AttachedCheckStatus, execute_attached_check,
};
use frob_conformance::reasons::HarnessReason;
use frob_core::json::{Limits, admit};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-IndigoFalcon")
        .join(format!("n41-03-{label}-{nanos}-{seq}"));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn fixture_conforming_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/open/conforming.toml")
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write fixture file");
}

/// Seed a scratch workspace root with `subsystems.toml`, default ADR template,
/// owner ADRs for `OPEN-SUITE-2`/`OPEN-TETHER-1`, and a tracker export containing
/// all fixture bead keys.
fn seed_scratch_workspace(label: &str, open_toml: &str) -> PathBuf {
    let real = workspace_root();
    let dir = scratch_dir(label);

    fs::create_dir_all(dir.join("registries")).expect("mkdir registries");
    fs::create_dir_all(dir.join("docs/adr/templates")).expect("mkdir templates");
    fs::create_dir_all(dir.join("docs/delivery")).expect("mkdir delivery");

    fs::copy(
        real.join("registries/subsystems.toml"),
        dir.join("registries/subsystems.toml"),
    )
    .expect("copy subsystems.toml");
    fs::copy(real.join(OPEN_TEMPLATE_PATH), dir.join(OPEN_TEMPLATE_PATH))
        .expect("copy open-default.md template");

    write_file(
        &dir.join("docs/adr/ADR-SUITE-2-owner.md"),
        "# ADR-SUITE-2-owner\n\n- Authority: Owner\n- Signed by: Owner\n\nOne toolchain T for the whole build graph.\n",
    );
    write_file(
        &dir.join("docs/adr/ADR-TETHER-1-owner.md"),
        "# ADR-TETHER-1-owner\n\n- Authority: Owner\n- Signed by: Owner\n\nfrob-mcp is in the core graph.\n",
    );
    write_file(
        &dir.join("docs/adr/ADR-SKEL-02.md"),
        "# ADR-SKEL-02\n\nJSON is canonical; S-expression view is lossless and optional.\n",
    );
    write_file(
        &dir.join("docs/adr/ADR-WS-02.md"),
        "# ADR-WS-02\n\nfrob-cert is std-only and checks bundles.\n",
    );

    write_file(
        &dir.join("registries/tracker_beads.txt"),
        "N16a-16\nN16c-11\nN35-11\nN35-29\nN40-05\nN40-33\nN40-34\nN41-04\nN41-05\nN41-06\nN41-08\nN41-14\nN41-15\nBD-001\nBD-025\n",
    );
    write_file(&dir.join(OPEN_LOCK_PATH), "schema = \"frob.open.lock/1\"\n");
    write_file(&dir.join(OPEN_PATH), open_toml);
    dir
}

/// Build a conforming 161-row (`147` subsystem/program + `14` adopted) fixture register
/// carrying the exact 4 settled rows (`K41-13`), 4 gate-register-confirmed rows (`K41-14`),
/// and `OPEN-TENFOLD-1`/`OPEN-TENFOLD-2` aliases on `OPEN-PROG-2` (`K41-11`).
fn build_complete_161_register() -> OpenRegister {
    let base_bytes = fs::read(fixture_conforming_path()).expect("read conforming.toml");
    let mut reg = parse_and_validate_bytes(
        &base_bytes,
        "conforming.toml",
        None,
        &LoadOptions {
            verify_records: false,
            verify_decision_beads: false,
            verify_lock: false,
            current_milestone: None,
            previous: None,
        },
    )
    .expect("parse conforming.toml");

    // Ensure all 14 adopted rows (OPEN-GAUNT-2..8, OPEN-TENFOLD-3..9) exist.
    for &id in ADOPTED_IDS {
        if reg.id_to_index.contains_key(id) {
            continue;
        }
        let idx = reg.rows.len();
        reg.rows.push(OpenQuestionRow {
            id: id.to_owned(),
            question: format!("Adopted verification/ten-fold question {id}"),
            owner: "Gauntlet lead".to_owned(),
            default: format!("Fail-closed default for {id}: remove claim until measured"),
            default_effect: DefaultEffect::RemovesClaim,
            decided_by: DecidedBy {
                kind: DecidedByKind::Gate,
                reference: "GATE-GAUNT-01".to_owned(),
            },
            blocks: vec!["GATE-GAUNT-01".to_owned()],
            deadline: Deadline::Milestone(Milestone::M3),
            asked_at: Some(Milestone::M2),
            note: String::new(),
            tracked_by: String::new(),
            decision_bead: "N41-04".to_owned(),
            pending_decision_bead: false,
            status: OpenStatus::Open,
            adr: String::new(),
            decision_digest: String::new(),
            aliases: Vec::new(),
            confirmed_by_gate_register: false,
        });
        reg.id_to_index.insert(id.to_owned(), idx);
    }

    // Fill remaining subsystem rows up to 147 subsystem/program rows (total 161).
    let fill_codes = [
        "LEMMA", "MARROW", "SKEL", "SINEW", "KIN", "PHYLUM", "TRAC", "HAB", "SENS", "SPARK",
        "REFLEX", "CORTEX", "ARENA", "AUGUR", "NEMESIS", "AUTOPSY", "ATEL", "CHRON", "GROUND",
        "FOUNDRY", "TETHER", "SUITE", "WS", "NUM", "PERF", "SAFE",
    ];
    let mut seq = 100u32;
    while reg.rows.len() < EXPECTED_TOTAL_ROWS {
        let code = fill_codes[(seq as usize) % fill_codes.len()];
        let id = format!("OPEN-{code}-{seq}");
        seq += 1;
        if reg.id_to_index.contains_key(&id) {
            continue;
        }
        let idx = reg.rows.len();
        reg.rows.push(OpenQuestionRow {
            id: id.clone(),
            question: format!("Subsystem open question {id}"),
            owner: format!("{code} lead"),
            default: format!("Fail-closed conservative default for {id}"),
            default_effect: DefaultEffect::KeepsConservativeValue,
            decided_by: DecidedBy {
                kind: DecidedByKind::Measurement,
                reference: format!("measurement-{id}"),
            },
            blocks: vec!["M2 exit".to_owned()],
            deadline: Deadline::Milestone(Milestone::M2),
            asked_at: Some(Milestone::M1),
            note: String::new(),
            tracked_by: String::new(),
            decision_bead: "BD-025".to_owned(),
            pending_decision_bead: false,
            status: OpenStatus::Open,
            adr: String::new(),
            decision_digest: String::new(),
            aliases: Vec::new(),
            confirmed_by_gate_register: false,
        });
        reg.id_to_index.insert(id, idx);
    }
    reg
}

fn seed_complete_161_workspace(label: &str) -> PathBuf {
    let reg = build_complete_161_register();
    let toml = render_open_toml(&reg);
    seed_scratch_workspace(label, &toml)
}

// ============================================================================
// Tests matching N41-03 Test Plan (K41-11..18, X41-18..21)
// ============================================================================

#[test]
fn loads_fixture_registry() {
    let raw = fs::read_to_string(fixture_conforming_path()).expect("read conforming.toml");
    let root = seed_scratch_workspace("loads-fixture", &raw);
    let reg = load_register(&root).expect("conforming fixture must load cleanly");
    assert!(reg.rows.len() >= 15);
    assert!(reg.resolve("OPEN-CORTEX-1").is_some());
    assert!(reg.resolve("OPEN-KIN-1").is_some());
}

#[test]
fn partial_register_loads_without_rule_8() {
    // Plain load applies rules 1..7 and 9 only so N41-OPEN1..8 can land incrementally,
    // including an empty seed register and partial live workspace registers.
    let empty_root = seed_scratch_workspace("empty-seed", "schema = \"frob.open/1\"\n");
    let empty_reg = load_register(&empty_root).expect("empty seed registries/open.toml must load");
    assert_eq!(empty_reg.rows.len(), 0);
    let err = check_complete(&empty_reg).expect_err("empty register must fail rule 8");
    assert_eq!(err.rule, 8);
    assert_eq!(err.reason, HarnessReason::OpenRuleBroken);

    let real = workspace_root();
    let live_reg = load_register(&real).expect("committed registries/open.toml must load cleanly");
    if live_reg.rows.len() < EXPECTED_TOTAL_ROWS {
        let live_err =
            check_complete(&live_reg).expect_err("partial live register must fail rule 8");
        assert_eq!(live_err.rule, 8);
        assert_eq!(live_err.reason, HarnessReason::OpenRuleBroken);
    }

    let raw = fs::read_to_string(fixture_conforming_path()).expect("read conforming.toml");
    let root = seed_scratch_workspace("partial", &raw);
    let partial = load_register(&root).expect("partial fixture must load cleanly");
    assert!(partial.rows.len() < EXPECTED_TOTAL_ROWS);
    let err2 = check_complete(&partial).expect_err("partial fixture must fail check --complete");
    assert_eq!(err2.reason, HarnessReason::OpenRuleBroken);
}

#[test]
fn complete_161_passes() {
    let root = seed_complete_161_workspace("complete-161");
    let reg = load_register(&root).expect("load 161-row fixture");
    let report = check_complete(&reg).expect("161-row fixture must pass check_complete (K41-11)");
    assert_eq!(report.total, EXPECTED_TOTAL_ROWS);
    assert_eq!(report.subsystem_table_count, EXPECTED_SUBSYSTEM_TABLE_ROWS);
    assert_eq!(report.adopted_count, EXPECTED_ADOPTED_ROWS);
}

#[test]
fn counts_147_plus_14() {
    let reg = build_complete_161_register();
    let adopted = reg.rows.iter().filter(|r| r.is_adopted()).count();
    let subsystem_table = reg.rows.len() - adopted;
    assert_eq!(subsystem_table, 147);
    assert_eq!(adopted, 14);
    assert_eq!(reg.rows.len(), 161);
}

#[test]
fn four_closed() {
    let reg = build_complete_161_register();
    for &(id, expected) in SETTLED_AT_ENTRY {
        let row = reg.resolve(id).expect("settled row present");
        assert_eq!(row.status, expected, "unexpected settled status for {id}");
    }
}

#[test]
fn four_confirmed_by_gate_register() {
    let reg = build_complete_161_register();
    let confirmed: Vec<&str> = reg
        .rows
        .iter()
        .filter(|r| r.confirmed_by_gate_register)
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(confirmed.len(), 4);
    for &id in CONFIRMED_BY_GATE_REGISTER {
        assert!(
            confirmed.contains(&id),
            "expected {id} in confirmed_by_gate_register"
        );
    }
}

#[test]
fn one_row_missing_fails_complete() {
    let mut reg = build_complete_161_register();
    let popped = reg.rows.pop().expect("pop last row");
    reg.id_to_index.remove(&popped.id);
    assert_eq!(reg.rows.len(), 160);
    let err = check_complete(&reg).expect_err("160 rows must fail rule 8");
    assert_eq!(err.rule, 8);
    assert_eq!(err.reason, HarnessReason::OpenRuleBroken);
}

#[test]
fn default_that_adds_claim_rejected() {
    // X41-18: both `default_effect = "adds"` and claim-adding text "assume the catalogue price"
    // must be rejected with `open-default-adds-claim` (rule 2).
    let bad_effect = r#"
schema = "frob.open/1"
[[open]]
id = "OPEN-SKEL-2"
question = "Where card prices come from"
owner = "Project lead"
default = "Assume the catalogue price"
default_effect = "adds"
decided_by = { kind = "owner", ref = "Owner decision" }
blocks = ["M5 cost report"]
deadline = "M5"
asked_at = "M4"
decision_bead = "N41-13"
status = "open"
"#;
    let err1 = parse_and_validate_bytes(
        bad_effect.as_bytes(),
        OPEN_PATH,
        None,
        &LoadOptions {
            verify_records: false,
            verify_decision_beads: false,
            verify_lock: false,
            ..LoadOptions::default()
        },
    )
    .expect_err("default_effect = adds must fail");
    assert_eq!(err1.rule, 2);
    assert_eq!(err1.reason, HarnessReason::OpenDefaultAddsClaim);
    assert_eq!(err1.row.as_deref(), Some("OPEN-SKEL-2"));

    let bad_text = bad_effect.replace("default_effect = \"adds\"", "default_effect = \"none\"");
    let err2 = parse_and_validate_bytes(
        bad_text.as_bytes(),
        OPEN_PATH,
        None,
        &LoadOptions {
            verify_records: false,
            verify_decision_beads: false,
            verify_lock: false,
            ..LoadOptions::default()
        },
    )
    .expect_err("claim-adding default text must fail");
    assert_eq!(err2.rule, 2);
    assert_eq!(err2.reason, HarnessReason::OpenDefaultAddsClaim);
}

#[test]
fn asked_one_milestone_before() {
    // K41-18: deadline M2 -> asked_at M1; deadline M0 -> asked_at M0; mismatched asked_at fails rule 3.
    assert_eq!(Milestone::M2.asked_at_for_deadline(), Milestone::M1);
    assert_eq!(Milestone::M0.asked_at_for_deadline(), Milestone::M0);
    assert_eq!(Milestone::M8.asked_at_for_deadline(), Milestone::M7);

    let bad = r#"
schema = "frob.open/1"
[[open]]
id = "OPEN-KIN-1"
question = "Default physics step"
owner = "Kinesis lead"
default = "2 ms"
default_effect = "keeps-conservative-value"
decided_by = { kind = "measurement", ref = "M2 frontier" }
blocks = ["M2 frontier"]
deadline = "M2"
asked_at = "M2"
decision_bead = "N16a-16"
status = "open"
"#;
    let err = parse_and_validate_bytes(
        bad.as_bytes(),
        OPEN_PATH,
        None,
        &LoadOptions {
            verify_records: false,
            verify_decision_beads: false,
            verify_lock: false,
            ..LoadOptions::default()
        },
    )
    .expect_err("mismatched asked_at must fail rule 3");
    assert_eq!(err.rule, 3);
    assert_eq!(err.reason, HarnessReason::OpenRuleBroken);
}

#[test]
fn deadline_values() {
    let no_io = LoadOptions {
        verify_records: false,
        verify_decision_beads: false,
        verify_lock: false,
        ..LoadOptions::default()
    };

    // 1. `none` on a row whose `blocks` names a gate is rejected.
    let none_blocking = r#"
schema = "frob.open/1"
[[open]]
id = "OPEN-KIN-2"
question = "Sleeping and islands"
owner = "Kinesis lead"
default = "No islands"
default_effect = "keeps-conservative-value"
decided_by = { kind = "gate", ref = "GATE-KIN-07" }
blocks = ["GATE-KIN-07"]
deadline = "none"
decision_bead = "N16a-16"
status = "open"
"#;
    let err = parse_and_validate_bytes(none_blocking.as_bytes(), OPEN_PATH, None, &no_io)
        .expect_err("deadline none on gate-blocking row must fail");
    assert_eq!(err.rule, 3);
    assert_eq!(err.reason, HarnessReason::OpenRuleBroken);

    // 2. `none` on a `nothing` row loads cleanly.
    let none_ok = none_blocking.replace("blocks = [\"GATE-KIN-07\"]", "blocks = [\"nothing\"]");
    let reg = parse_and_validate_bytes(none_ok.as_bytes(), OPEN_PATH, None, &no_io)
        .expect("deadline none on non-blocking row must load");
    assert_eq!(reg.rows[0].asked_at, None);

    // 3. `per-row` with empty `tracked_by` is rejected.
    let per_row_no_track = r#"
schema = "frob.open/1"
[[open]]
id = "OPEN-GAUNT-2"
question = "Known-answer rows without tolerances"
owner = "Gauntlet lead"
default = "Not counted as passing"
default_effect = "removes-claim"
decided_by = { kind = "gate", ref = "GATE-GAUNT-01" }
blocks = ["GATE-GAUNT-01"]
deadline = "per-row"
tracked_by = ""
decision_bead = "N41-04"
status = "open"
"#;
    let err_pr = parse_and_validate_bytes(per_row_no_track.as_bytes(), OPEN_PATH, None, &no_io)
        .expect_err("per-row without tracked_by must fail");
    assert_eq!(err_pr.rule, 3);
    assert_eq!(err_pr.reason, HarnessReason::OpenRuleBroken);

    // 4. Commentary in `deadline` is rejected; moving commentary to `note` with `deadline = "M3"` loads.
    let commentary_in_deadline = r#"
schema = "frob.open/1"
[[open]]
id = "OPEN-CORTEX-1"
question = "Family policy envelope"
owner = "Owner"
default = "No pretraining"
default_effect = "removes-capability"
decided_by = { kind = "owner", ref = "Owner" }
blocks = ["GATE-CORTEX-11"]
deadline = "M3; M4 needs the answer on its first day"
decision_bead = "N40-34"
status = "open"
"#;
    let err_c =
        parse_and_validate_bytes(commentary_in_deadline.as_bytes(), OPEN_PATH, None, &no_io)
            .expect_err("commentary inside deadline must fail");
    assert_eq!(err_c.rule, 3);
    assert_eq!(err_c.reason, HarnessReason::OpenRuleBroken);

    let commentary_in_note = commentary_in_deadline.replace(
        "deadline = \"M3; M4 needs the answer on its first day\"",
        "deadline = \"M3\"\nasked_at = \"M2\"\nnote = \"M4 needs the answer on its first day\"",
    );
    // An open question of the owner also needs its place in the calendar (rule 10).
    let err_k = parse_and_validate_bytes(commentary_in_note.as_bytes(), OPEN_PATH, None, &no_io)
        .expect_err("a question the owner is never asked must fail");
    assert_eq!(
        (err_k.rule, err_k.row.as_deref()),
        (10, Some("OPEN-CORTEX-1"))
    );
    let commentary_in_note = format!(
        "{commentary_in_note}\n[[owner_input]]\nmilestone = \"M3\"\nquestion = \"OPEN-CORTEX-1\"\nask = \"Which envelope?\"\ncost_of_default = \"No family policy exists\"\n"
    );
    let reg_ok = parse_and_validate_bytes(commentary_in_note.as_bytes(), OPEN_PATH, None, &no_io)
        .expect("deadline M3 with commentary in note must load");
    assert_eq!(reg_ok.rows[0].deadline, Deadline::Milestone(Milestone::M3));
    assert_eq!(reg_ok.rows[0].note, "M4 needs the answer on its first day");
}

#[test]
fn per_row_question_due_by_count() {
    let raw = fs::read_to_string(fixture_conforming_path()).expect("read conforming.toml");
    let root = seed_scratch_workspace("per-row-count", &raw);

    // Seed three obligations due by M1: two still open, one closed; none due at M0.
    write_file(
        &root.join("registries/open_obligations.toml"),
        r#"
schema = "frob.open.obligations/1"

[[obligation]]
id = "KA-0101"
question = "OPEN-GAUNT-2"
due_milestone = "M1"
status = "open"

[[obligation]]
id = "KA-0102"
question = "OPEN-GAUNT-2"
due_milestone = "M1"
status = "open"

[[obligation]]
id = "KA-0103"
question = "OPEN-GAUNT-2"
due_milestone = "M1"
status = "closed"
"#,
    );

    let reg = load_register(&root).expect("load register");

    // Absent from M0 listing when none is due at M0.
    let due_m0 = due(&root, &reg, Milestone::M0).expect("due M0");
    assert!(
        !due_m0.entries.iter().any(|e| e.id == "OPEN-GAUNT-2"),
        "OPEN-GAUNT-2 must be absent at M0 when 0 obligations are due"
    );

    // At M1, listed as `silent` with open count 2.
    let due_m1 = due(&root, &reg, Milestone::M1).expect("due M1");
    let g2 = due_m1
        .entries
        .iter()
        .find(|e| e.id == "OPEN-GAUNT-2")
        .expect("OPEN-GAUNT-2 listed at M1");
    assert_eq!(g2.reading, DueReading::Silent);
    assert_eq!(g2.open_obligations_count, Some(2));
    assert_eq!(g2.open_obligations, vec!["KA-0101", "KA-0102"]);

    // After `default OPEN-GAUNT-2 --exit M1` writes an ADR naming both open obligations,
    // `due(M1)` reads `defaulted`.
    let def = take_default(&root, "OPEN-GAUNT-2", Milestone::M1).expect("default per-row");
    assert_eq!(def.per_row_obligations, vec!["KA-0101", "KA-0102"]);
    let adr_text = fs::read_to_string(root.join(&def.adr_path)).expect("read default ADR");
    assert!(adr_text.contains("KA-0101") && adr_text.contains("KA-0102"));

    let reg2 = load_register(&root).expect("reload register");
    let due_m1_after = due(&root, &reg2, Milestone::M1).expect("due M1 after default");
    let g2_after = due_m1_after
        .entries
        .iter()
        .find(|e| e.id == "OPEN-GAUNT-2")
        .expect("OPEN-GAUNT-2 still listed at M1");
    assert_eq!(g2_after.reading, DueReading::Defaulted);
    assert_eq!(g2_after.open_obligations_count, Some(2));
}

#[test]
fn four_settled_by_identifier() {
    let mut reg = build_complete_161_register();
    check_complete(&reg).expect("4 settled at entry must pass");

    // Still passes when a fifth row becomes `decided` (rule 8 names identifiers, not total status count).
    let row = reg.resolve_mut("OPEN-SPARK-1").expect("OPEN-SPARK-1");
    row.status = OpenStatus::Decided;
    row.adr = "ADR-SPARK-01".to_owned();
    check_complete(&reg).expect("5th decided row must still pass check_complete");

    // Fails when OPEN-SKEL-1 is reset to `open`.
    let skel = reg.resolve_mut("OPEN-SKEL-1").expect("OPEN-SKEL-1");
    skel.status = OpenStatus::Open;
    let err = check_complete(&reg).expect_err("OPEN-SKEL-1 open must fail check_complete");
    assert_eq!(err.rule, 8);
    assert_eq!(err.row.as_deref(), Some("OPEN-SKEL-1"));
    assert_eq!(err.reason, HarnessReason::OpenRuleBroken);
}

#[test]
fn measurement_row_needs_record() {
    // X41-20: a measurement/gate-decided row marked `decided` with only an owner ADR (no gate/ledger
    // evidence record) must fail rule 4 with `open-closed-without-record`.
    let toml = r#"
schema = "frob.open/1"
[[open]]
id = "OPEN-KIN-1"
question = "Default physics step"
owner = "Kinesis lead"
default = "2 ms"
default_effect = "keeps-conservative-value"
decided_by = { kind = "gate", ref = "GATE-FID-01" }
blocks = ["M2 frontier"]
deadline = "M2"
asked_at = "M1"
decision_bead = "N16a-16"
status = "decided"
adr = "ADR-OWNER-PREFERENCE"
"#;
    let root = seed_scratch_workspace("meas-needs-rec", toml);
    write_file(
        &root.join("docs/adr/ADR-OWNER-PREFERENCE.md"),
        "# ADR-OWNER-PREFERENCE\n\nSigned by: Owner\n\nOwner says it is fine.\n",
    );
    // Gate register has GATE-FID-01 only as not-run (no measurement record).
    write_file(
        &root.join("registries/gates.toml"),
        r#"
schema = "frob.gates/1"
[[gate]]
id = "GATE-FID-01"
claim = "known-answer"
claim_id = "GATE-FID-01"
section = "16.1"
threshold = "1%"
milestone = "M2"
tier = ["G1:referee"]
controls = ["NC-0001"]
[[gate.part]]
milestone = "M2"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
"#,
    );

    let err = load_register(&root).expect_err("owner ADR alone must not close a gate-decided row");
    assert_eq!(err.rule, 4);
    assert_eq!(err.reason, HarnessReason::OpenClosedWithoutRecord);
    assert_eq!(err.row.as_deref(), Some("OPEN-KIN-1"));

    // Once GATE-FID-01 has a recorded measurement + evidence, the row loads cleanly.
    write_file(
        &root.join("registries/gates.toml"),
        r#"
schema = "frob.gates/1"
[[gate]]
id = "GATE-FID-01"
claim = "known-answer"
claim_id = "GATE-FID-01"
section = "16.1"
threshold = "1%"
milestone = "M2"
tier = ["G1:referee"]
controls = ["NC-0001"]
[[gate.part]]
milestone = "M2"
status = "pass"
measured = "0.4%"
evidence = ["seq:42"]
recorded = { date = "2026-11-30", session = "session:reviewer", implemented_by = "session:author" }
"#,
    );
    load_register(&root).expect("gate-decided row with recorded gate evidence must load");
}

#[test]
fn owner_row_closes_by_owner_adr() {
    let toml = r#"
schema = "frob.open/1"
[[open]]
id = "OPEN-SPARK-1"
question = "Ratify ADR-SPARK-01"
owner = "Owner"
default = "GPU results are labelled exploratory"
default_effect = "labels-result"
decided_by = { kind = "owner", ref = "Owner decision" }
blocks = ["M2 exit"]
deadline = "M0"
asked_at = "M0"
decision_bead = "N40-33"
status = "decided"
adr = "ADR-SPARK-01-owner"
"#;
    let root = seed_scratch_workspace("owner-closes", toml);
    write_file(
        &root.join("docs/adr/ADR-SPARK-01-owner.md"),
        "# ADR-SPARK-01-owner\n\n- Signed by: Owner\n\nRatified.\n",
    );
    let reg = load_register(&root).expect("owner row closed by owner ADR must load");
    assert_eq!(reg.rows[0].status, OpenStatus::Decided);

    // Without owner signature in the ADR, it must be rejected.
    write_file(
        &root.join("docs/adr/ADR-SPARK-01-owner.md"),
        "# ADR-SPARK-01-owner\n\nUnsigned draft notes.\n",
    );
    let err = load_register(&root).expect_err("unsigned ADR must not close owner row");
    assert_eq!(err.rule, 4);
    assert_eq!(err.reason, HarnessReason::OpenClosedWithoutRecord);
}

#[test]
fn tombstone_not_reused() {
    // X41-21: a second question entered under retired tombstone OPEN-SKEL-1 fails with `open-id-reused`.
    let raw = fs::read_to_string(fixture_conforming_path()).expect("read conforming.toml");
    let dup = format!(
        "{raw}\n[[open]]\nid = \"OPEN-SKEL-1\"\nquestion = \"A reused question\"\nowner = \"Skeleton lead\"\ndefault = \"Refuse\"\ndefault_effect = \"refuses\"\ndecided_by = {{ kind = \"adr\", ref = \"ADR-NEW\" }}\nblocks = [\"nothing\"]\ndeadline = \"none\"\nstatus = \"open\"\n"
    );
    let root = seed_scratch_workspace("tombstone-reused", &dup);
    let err = load_register(&root).expect_err("reusing tombstone OPEN-SKEL-1 must fail");
    assert_eq!(err.rule, 5);
    assert_eq!(err.reason, HarnessReason::OpenIdReused);
    assert_eq!(err.row.as_deref(), Some("OPEN-SKEL-1"));
}

#[test]
fn alias_resolves_once() {
    let raw = fs::read_to_string(fixture_conforming_path()).expect("read conforming.toml");
    let root = seed_scratch_workspace("alias-once", &raw);
    let reg = load_register(&root).expect("load fixture");

    assert_eq!(
        reg.resolve("OPEN-TENFOLD-1").map(|r| r.id.as_str()),
        Some("OPEN-PROG-2")
    );
    assert_eq!(
        reg.resolve("OPEN-TENFOLD-2").map(|r| r.id.as_str()),
        Some("OPEN-PROG-2")
    );

    // Planting a second row claiming alias OPEN-TENFOLD-1 fails with `open-id-reused`.
    let dup_alias = format!(
        "{raw}\n[[open]]\nid = \"OPEN-PROG-5\"\nquestion = \"Moonshot order\"\nowner = \"Owner\"\ndefault = \"None before pilot\"\ndefault_effect = \"removes-capability\"\ndecided_by = {{ kind = \"owner\", ref = \"Owner\" }}\nblocks = [\"M6\"]\ndeadline = \"M5\"\nasked_at = \"M4\"\ndecision_bead = \"N41-05\"\nstatus = \"open\"\naliases = [\"OPEN-TENFOLD-1\"]\n"
    );
    let root2 = seed_scratch_workspace("alias-dup", &dup_alias);
    let err = load_register(&root2).expect_err("duplicate alias must fail");
    assert_eq!(err.rule, 5);
    assert_eq!(err.reason, HarnessReason::OpenIdReused);
}

#[test]
fn decision_digest_write_once() {
    let digest_a = "a".repeat(64);
    let digest_b = "b".repeat(64);

    let make_toml = |status: &str, digest: &str| {
        format!(
            r#"
schema = "frob.open/1"
[[open]]
id = "OPEN-KIN-6"
question = "The created-energy bound per law and step"
owner = "Kinesis lead"
default = "1% of actuator work per episode"
default_effect = "keeps-conservative-value"
decided_by = {{ kind = "adr", ref = "ADR-KIN-OPEN-6" }}
blocks = ["GATE-FID-01"]
deadline = "M2"
asked_at = "M1"
decision_bead = "N16c-11"
status = "{status}"
adr = "ADR-KIN-OPEN-6"
decision_digest = "{digest}"
"#
        )
    };

    // 1. Decided row with first 64-hex digest loads and regenerated open.lock gains its pair.
    let root = seed_scratch_workspace("digest-lock", &make_toml("decided", &digest_a));
    write_file(
        &root.join("docs/adr/ADR-KIN-OPEN-6.md"),
        "# ADR-KIN-OPEN-6\n\nBound table frozen.\n",
    );
    let reg = load_register(&root).expect("decided row with first digest must load");
    let lock_text = render_open_lock(None, &reg).expect("render open.lock");
    assert!(lock_text.contains("OPEN-KIN-6") && lock_text.contains(&digest_a));
    write_file(&root.join(OPEN_LOCK_PATH), &lock_text);
    let locked_before = OpenLock::load_optional(&root).expect("load open.lock");
    check_lock_matches(&root, &reg, Some(&locked_before)).expect("matching lock passes");

    // 2. Same row with a second, different digest fails with `open-rule-broken` naming both digests.
    write_file(&root.join(OPEN_PATH), &make_toml("decided", &digest_b));
    let err_change = load_register(&root).expect_err("changed decision_digest must fail rule 9");
    assert_eq!(err_change.rule, 9);
    assert_eq!(err_change.reason, HarnessReason::OpenRuleBroken);
    assert_eq!(err_change.row.as_deref(), Some("OPEN-KIN-6"));
    assert!(
        err_change.message.contains(&digest_a) && err_change.message.contains(&digest_b),
        "error must name both locked and new digest: {}",
        err_change.message
    );

    // 3. Digest on an `open` row fails rule 9.
    write_file(&root.join(OPEN_PATH), &make_toml("open", &digest_a));
    let err_open = load_register(&root).expect_err("digest on open row must fail rule 9");
    assert_eq!(err_open.rule, 9);
    assert_eq!(err_open.reason, HarnessReason::OpenRuleBroken);

    // 4. 63-character hex digest fails rule 9.
    let short_digest = "a".repeat(63);
    write_file(&root.join(OPEN_PATH), &make_toml("decided", &short_digest));
    let err_short = load_register(&root).expect_err("63-char digest must fail rule 9");
    assert_eq!(err_short.rule, 9);
    assert_eq!(err_short.reason, HarnessReason::OpenRuleBroken);

    // 5. Lock with a pair removed fails generated-file comparison.
    write_file(&root.join(OPEN_PATH), &make_toml("decided", &digest_a));
    write_file(
        &root.join(OPEN_LOCK_PATH),
        "schema = \"frob.open.lock/1\"\n",
    );
    let err_removed = check_lock_matches(&root, &reg, Some(&locked_before))
        .expect_err("open.lock with removed pair must fail");
    assert_eq!(err_removed.rule, 9);
    assert_eq!(err_removed.reason, HarnessReason::OpenRuleBroken);
}

#[test]
fn blocking_row_needs_decision_bead() {
    let missing_bead = r#"
schema = "frob.open/1"
[[open]]
id = "OPEN-KIN-3"
question = "Final contact capacities"
owner = "Kinesis lead"
default = "Table of 16.6; overflow flagged"
default_effect = "keeps-conservative-value"
decided_by = { kind = "gate", ref = "GATE-KIN-07" }
blocks = ["GATE-KIN-07"]
deadline = "M2"
asked_at = "M1"
decision_bead = ""
status = "open"
"#;
    let root = seed_scratch_workspace("blocking-no-bead", missing_bead);
    let err = load_register(&root).expect_err("blocking row without decision_bead must fail");
    assert_eq!(err.rule, 7);
    assert_eq!(err.reason, HarnessReason::OpenNoDecisionBead);

    // Non-existent bead in tracker export also fails rule 7.
    let unknown_bead = missing_bead.replace("decision_bead = \"\"", "decision_bead = \"NOPE-999\"");
    let root2 = seed_scratch_workspace("blocking-unknown-bead", &unknown_bead);
    let err2 = load_register(&root2).expect_err("unknown decision_bead must fail");
    assert_eq!(err2.rule, 7);
    assert_eq!(err2.reason, HarnessReason::OpenNoDecisionBead);

    // `pending_decision_bead = true` passes before `asked_at`, fails at `asked_at`.
    let pending = missing_bead.replace(
        "decision_bead = \"\"",
        "decision_bead = \"BD-001\"\npending_decision_bead = true",
    );
    let root3 = seed_scratch_workspace("pending-bead", &pending);
    load_register_with_options(
        &root3,
        &LoadOptions {
            current_milestone: Some(Milestone::M0),
            ..LoadOptions::default()
        },
    )
    .expect("pending_decision_bead passes before asked_at (M1)");
    let err3 = load_register_with_options(
        &root3,
        &LoadOptions {
            current_milestone: Some(Milestone::M1),
            ..LoadOptions::default()
        },
    )
    .expect_err("pending_decision_bead must fail at asked_at (M1)");
    assert_eq!(err3.rule, 7);
    assert_eq!(err3.reason, HarnessReason::OpenNoDecisionBead);
}

#[test]
fn non_blocking_row_may_omit() {
    let raw = fs::read_to_string(fixture_conforming_path()).expect("read conforming.toml");
    let root = seed_scratch_workspace("non-blocking", &raw);
    let reg = load_register(&root).expect("load fixture with non-blocking OPEN-MARROW-2");
    let marrow2 = reg.resolve("OPEN-MARROW-2").expect("OPEN-MARROW-2");
    assert!(marrow2.is_non_blocking());
    assert!(marrow2.decision_bead.is_empty());

    let md = render_open_questions_markdown(&reg);
    assert!(
        md.contains("carried in considerations"),
        "printout must list non-blocking rows with empty decision_bead as carried in considerations"
    );
}

#[test]
fn default_adr_names_removed_capability() {
    let raw = fs::read_to_string(fixture_conforming_path()).expect("read conforming.toml");
    let root = seed_scratch_workspace("default-cortex1", &raw);
    let res = take_default(&root, "OPEN-CORTEX-1", Milestone::M3)
        .expect("defaulting OPEN-CORTEX-1 at M3 must succeed");
    assert_eq!(res.status_after, OpenStatus::Defaulted);
    assert!(
        res.removed_capability
            .to_ascii_lowercase()
            .contains("family policies"),
        "removed capability must name family policies: {}",
        res.removed_capability
    );
    let adr_text = fs::read_to_string(root.join(&res.adr_path)).expect("read generated ADR");
    assert!(adr_text.contains("OPEN-CORTEX-1"));
    assert!(adr_text.to_ascii_lowercase().contains("family policies"));
    assert!(adr_text.contains(&res.result_label));
    assert!(adr_text.contains("GATE-CORTEX-11"));
}

#[test]
fn due_reports_three_readings() {
    // At the M2 exit:
    // - OPEN-SUITE-2 (deadline M0, decided) -> `answered`
    // - OPEN-SPARK-1 (deadline M0, defaulted via take_default) -> `defaulted` with removed capability
    // - OPEN-PROG-2 (deadline M2, open with no ADR) -> `silent` (X41-19)
    let raw = fs::read_to_string(fixture_conforming_path()).expect("read conforming.toml");
    let root = seed_scratch_workspace("due-three", &raw);
    take_default(&root, "OPEN-SPARK-1", Milestone::M0).expect("default OPEN-SPARK-1");

    let reg = load_register(&root).expect("reload register");
    let report = due(&root, &reg, Milestone::M2).expect("due(M2)");

    let suite2 = report
        .entries
        .iter()
        .find(|e| e.id == "OPEN-SUITE-2")
        .expect("OPEN-SUITE-2 in due(M2)");
    assert_eq!(suite2.reading, DueReading::Answered);
    assert!(suite2.adr.is_some());

    let spark1 = report
        .entries
        .iter()
        .find(|e| e.id == "OPEN-SPARK-1")
        .expect("OPEN-SPARK-1 in due(M2)");
    assert_eq!(spark1.reading, DueReading::Defaulted);
    assert!(spark1.removed_capability.is_some());
    assert!(spark1.adr.is_some());

    let prog2 = report
        .entries
        .iter()
        .find(|e| e.id == "OPEN-PROG-2")
        .expect("OPEN-PROG-2 in due(M2)");
    assert_eq!(prog2.reading, DueReading::Silent);
    assert!(prog2.adr.is_none());

    // `none` row is never listed.
    assert!(!report.entries.iter().any(|e| e.id == "OPEN-MARROW-2"));
    // `closed` row is never listed.
    assert!(!report.entries.iter().any(|e| e.id == "OPEN-SKEL-1"));
}

#[test]
fn defaults_product_lists_seven_limits() {
    let report = defaults_product();
    assert_eq!(report.seven_limits.len(), 7);
    assert_eq!(report.seven_limits.len(), ALL_DEFAULTS_SEVEN_LIMITS.len());
    let joined = report.seven_limits.join(" | ").to_ascii_lowercase();
    for needle in [
        "cpu-first",
        "exploratory gpu",
        "no family policy",
        "cheap rungs",
        "assumed norms",
        "no reality claim",
        "self-adjudicated",
        "private repository",
    ] {
        assert!(
            joined.contains(needle),
            "missing limit `{needle}` in `{joined}`"
        );
    }
    assert_eq!(
        report.exits_in_default_state,
        vec!["M0", "M1", "M2", "M3", "M4", "M5", "M7"]
    );
}

#[test]
fn six_that_matter_in_due_order() {
    // K41-16: fixed due order (OPEN-PROG-1 placed last by M7 pin freeze, not sorted by deadline).
    let report = defaults_product();
    let ids: Vec<&str> = report.six_that_matter.iter().map(|q| q.id).collect();
    assert_eq!(
        ids,
        vec![
            "OPEN-SPARK-1",
            "OPEN-SPARK-2",
            "OPEN-PROG-4",
            "OPEN-PROG-2",
            "OPEN-CORTEX-1",
            "OPEN-PROG-1",
        ]
    );
    assert_eq!(SIX_THAT_MATTER_IN_DUE_ORDER.len(), 6);
}

#[test]
fn printout_is_generated() {
    // Committed docs/delivery/open-questions.md matches fresh generation from registries/open.toml.
    let real = workspace_root();
    check_printout_matches(&real)
        .expect("committed docs/delivery/open-questions.md must match fresh generation");

    // Regenerates byte-identically on the conforming fixture too.
    let raw = fs::read_to_string(fixture_conforming_path()).expect("read conforming.toml");
    let root = seed_scratch_workspace("printout-gen", &raw);
    let reg = load_register(&root).expect("load fixture");
    let first = render_open_questions_markdown(&reg);
    let second = render_open_questions_markdown(&reg);
    assert_eq!(first, second, "printout must be D0 byte-identical");
    write_file(&root.join(OPEN_PRINTOUT_PATH), &first);
    check_printout_matches(&root).expect("fresh printout must match");

    // Hand-edited printout fails check_printout_matches.
    write_file(
        &root.join(OPEN_PRINTOUT_PATH),
        &format!("{first}\n<!-- hand edit -->\n"),
    );
    let err = check_printout_matches(&root).expect_err("hand-edited printout must fail");
    assert_eq!(err.reason, HarnessReason::OpenRuleBroken);
}

fn find_existing_example(exe: &Path, bin_name: &str) -> Option<PathBuf> {
    // Walk up from the test executable so both classic (`<target>/<profile>/deps/<bin>`)
    // and nightly build-dir-new-layout (`<target>/<profile>/build/<pkg>/<hash>/out/<bin>`)
    // resolve `<target>/<profile>/examples/<bin_name>`.
    for ancestor in exe.ancestors().skip(1).take(6) {
        let candidate = ancestor.join("examples").join(bin_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(target_dir) = env::var_os("CARGO_TARGET_DIR") {
        let base = PathBuf::from(target_dir);
        for profile in ["debug", "release"] {
            let candidate = base.join(profile).join("examples").join(bin_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn find_or_build_open_questions_example() -> PathBuf {
    let bin_name = if cfg!(windows) {
        "open_questions.exe"
    } else {
        "open_questions"
    };
    let exe = env::current_exe().expect("current test exe");
    if let Some(found) = find_existing_example(&exe, bin_name) {
        return found;
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let output = Command::new("cargo")
        .args([
            "build",
            "--offline",
            "--quiet",
            "--message-format=json",
            "--manifest-path",
            &manifest.to_string_lossy(),
            "-p",
            "frob-conformance",
            "--example",
            "open_questions",
        ])
        .output()
        .expect("invoke cargo build for open_questions example");
    assert!(
        output.status.success(),
        "building open_questions example failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    for line in output.stdout.split(|&b| b == b'\n') {
        if line.is_empty() {
            continue;
        }
        let Ok(doc) = admit(line, &Limits::default()) else {
            continue;
        };
        let val = doc.value();
        if val.get("reason").and_then(|v| v.as_str()) != Some("compiler-artifact") {
            continue;
        }
        if val
            .get("target")
            .and_then(|t| t.get("name"))
            .and_then(|v| v.as_str())
            != Some("open_questions")
        {
            continue;
        }
        if let Some(path) = val.get("executable").and_then(|v| v.as_str()) {
            let candidate = PathBuf::from(path);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    find_existing_example(&exe, bin_name).unwrap_or_else(|| {
        panic!(
            "expected compiled open_questions example near {}",
            exe.display()
        )
    })
}

#[test]
fn open_questions_example_target() {
    // Test in-process CLI entrypoint + real compiled `open_questions` example binary.
    let root_161 = seed_complete_161_workspace("cli-161");
    let bin = find_or_build_open_questions_example();

    // 1. `check --complete` exits 0 on 161-row fixture and emits valid JSON.
    let out_ok = Command::new(&bin)
        .args([
            "check",
            "--complete",
            "--root",
            &root_161.to_string_lossy(),
            "--json",
        ])
        .output()
        .expect("run open_questions check --complete");
    assert_eq!(
        out_ok.status.code(),
        Some(0),
        "check --complete must exit 0; stdout={} stderr={}",
        String::from_utf8_lossy(&out_ok.stdout),
        String::from_utf8_lossy(&out_ok.stderr)
    );
    let admitted = admit(&out_ok.stdout, &Limits::default()).expect("valid JSON");
    assert_eq!(
        admitted.value().get("ok").and_then(|v| v.as_bool()),
        Some(true)
    );
    assert_eq!(
        admitted
            .value()
            .get("row_count")
            .and_then(|v| v.as_int53().ok()),
        Some(161)
    );

    // 2. `check --complete` exits 1 when one row is removed.
    let mut reg_160 = build_complete_161_register();
    let popped = reg_160.rows.pop().expect("pop row");
    reg_160.id_to_index.remove(&popped.id);
    let root_160 = seed_scratch_workspace("cli-160", &render_open_toml(&reg_160));
    let out_fail = Command::new(&bin)
        .args([
            "check",
            "--complete",
            "--root",
            &root_160.to_string_lossy(),
            "--json",
        ])
        .output()
        .expect("run open_questions check --complete on 160 rows");
    assert_eq!(out_fail.status.code(), Some(1));
    let admitted_fail = admit(&out_fail.stdout, &Limits::default()).expect("valid error JSON");
    assert_eq!(
        admitted_fail.value().get("reason").and_then(|v| v.as_str()),
        Some("open-rule-broken")
    );

    // 3. `due --exit M0` exits 0 even with `silent` rows and prints readings.
    let out_due = Command::new(&bin)
        .args([
            "due",
            "--exit",
            "M0",
            "--root",
            &root_161.to_string_lossy(),
            "--json",
        ])
        .output()
        .expect("run open_questions due --exit M0");
    assert_eq!(out_due.status.code(), Some(0));
    let admitted_due = admit(&out_due.stdout, &Limits::default()).expect("valid due JSON");
    assert_eq!(
        admitted_due.value().get("exit").and_then(|v| v.as_str()),
        Some("M0")
    );
    assert!(
        admitted_due
            .value()
            .get("answered")
            .and_then(|v| v.as_int53().ok())
            .unwrap_or(0)
            >= 2
    );
    assert!(
        admitted_due
            .value()
            .get("silent")
            .and_then(|v| v.as_int53().ok())
            .unwrap_or(0)
            >= 1
    );

    // 4. `default OPEN-SPARK-1 --exit M0` writes the ADR and updates status to `defaulted`.
    let out_def = Command::new(&bin)
        .args([
            "default",
            "OPEN-SPARK-1",
            "--exit",
            "M0",
            "--root",
            &root_161.to_string_lossy(),
            "--json",
        ])
        .output()
        .expect("run open_questions default OPEN-SPARK-1 --exit M0");
    assert_eq!(
        out_def.status.code(),
        Some(0),
        "default failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out_def.stdout),
        String::from_utf8_lossy(&out_def.stderr)
    );
    let admitted_def = admit(&out_def.stdout, &Limits::default()).expect("valid default JSON");
    let adr_rel = admitted_def
        .value()
        .get("adr_path")
        .and_then(|v| v.as_str())
        .expect("adr_path");
    assert!(root_161.join(adr_rel).is_file());

    // 5. `defaults-product --json` exits 0 with 7 limits and 6 priority questions.
    let out_dp = Command::new(&bin)
        .args(["defaults-product", "--json"])
        .output()
        .expect("run open_questions defaults-product");
    assert_eq!(out_dp.status.code(), Some(0));
    let admitted_dp =
        admit(&out_dp.stdout, &Limits::default()).expect("valid defaults-product JSON");
    assert_eq!(
        admitted_dp
            .value()
            .get("seven_limits")
            .and_then(|v| v.as_array())
            .map(<[_]>::len),
        Some(7)
    );
    assert_eq!(
        admitted_dp
            .value()
            .get("six_that_matter")
            .and_then(|v| v.as_array())
            .map(<[_]>::len),
        Some(6)
    );

    // 6. Unknown subcommand `nope` exits 2 with usage on stderr.
    let out_nope = Command::new(&bin)
        .args(["nope"])
        .output()
        .expect("run open_questions nope");
    assert_eq!(out_nope.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out_nope.stderr).contains("usage: open_questions"),
        "unknown subcommand must print usage to stderr"
    );

    // Also exercise in-process run_cli error code 2 for empty args.
    let mut out = Vec::new();
    let mut err = Vec::new();
    assert_eq!(run_cli(&[], &mut out, &mut err), Err(2));
}

#[test]
fn owner_calendar_runs_in_the_exit_runner() {
    // N40-35: the exit runner starts the compiled subcommand and propagates the questions it blocks on.
    let raw = fs::read_to_string(fixture_conforming_path()).expect("read conforming.toml");
    let root = seed_scratch_workspace("calendar-runner", &raw);
    fs::copy(
        workspace_root().join("registries/gates.toml"),
        root.join("registries/gates.toml"),
    )
    .expect("copy gates.toml");
    let entry = AttachedCheckEntry {
        id: "owner-calendar".to_owned(),
        owner: "N40-35".to_owned(),
        step: 10,
        command: format!(
            "{} calendar",
            find_or_build_open_questions_example().display()
        ),
        since: Milestone::M0,
        after: None,
    };
    let blocked = |exit| -> Vec<String> {
        let run = execute_attached_check(&root, exit, &entry);
        assert!(
            !matches!(run.status, AttachedCheckStatus::NotRun { .. }),
            "{:?}",
            run.status
        );
        let blocks = run.propagated_blocks();
        assert!(blocks.iter().all(|b| b.owner == "N40-35"));
        blocks.into_iter().map(|b| b.item_id).collect()
    };

    let due_at_m0 = ["OPEN-SPARK-1", "OPEN-SPARK-2", "OPEN-PROG-1"];
    assert_eq!(blocked(Milestone::M0), due_at_m0);
    assert!(blocked(Milestone::M2).contains(&"OPEN-SPARK-1".to_owned()));
    for id in due_at_m0 {
        take_default(&root, id, Milestone::M0).expect("take the default");
    }
    assert_eq!(blocked(Milestone::M0), [""; 0]);
    let at_m2 = blocked(Milestone::M2);
    assert!(at_m2.contains(&"OPEN-PROG-2".to_owned()));
    assert!(
        due_at_m0
            .iter()
            .all(|id| !at_m2.contains(&(*id).to_owned()))
    );

    // A tree without a question register: the check could not run, and the runner says so.
    let run = execute_attached_check(&root.join("docs"), Milestone::M0, &entry);
    assert!(matches!(run.status, AttachedCheckStatus::NotRun { .. }));
}
