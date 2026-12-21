#![deny(unsafe_code)]

//! Counterexample catalogue validation and deterministic negative-control seeding suite
//! (`N38b-05`, Appendix N.1, N.35, §38.11, §38.14, `GATE-GAUNT-01`).
//!
//! Run unit tests:
//!   `cargo test -p frob-conformance --test seed_controls`
//! Run idempotent seeding tool (honors `FROB_SEED_ROOT` / `FROB_CONFORMANCE_ROOT`):
//!   `FROB_TEST_SEED=0 cargo test -p frob-conformance --test seed_controls -- --ignored seed`

#[path = "support/geometry_controls.rs"]
mod geometry_controls;

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{AllocationLedger, BlockStatus};
use frob_conformance::controls::{CONTROLS_PATH, ControlReason, check_registry, load_and_validate};
use frob_conformance::counterexamples::{
    CxValidationOptions, PLAN_TIME_CX_CHAPTERS, PLAN_TIME_CX_COUNT,
    PLAN_TIME_KA_STATED_CONTROL_COUNT, PLAN_TIME_SAME_AS_COUNT, PLAN_TIME_WORD_ONLY_COUNT,
    PLAN_TIME_WORD_ONLY_IDS, RULE_GATES_PATH, RuleGates, SEED_FINDINGS_PATH, SEED_MAP_PATH,
    SeedFindingKind, SeedFindings, SeedInput, SeedMap, ShortcutKind, THESIS_FIXTURES,
    classify_shortcut_text, control_kind_for_shortcut, merge_rows, seed_in_memory, seed_tree,
    validate, validate_report, workspace_root,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::known_answers::{PLAN_TIME_SEED_FIXTURE_PATH, is_no_stated_control};
use frob_conformance::pilots::load_register;
use frob_conformance::reasons::HarnessReason;
use frob_core::id::hash_blob;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlKind, ControlState, Controls, Counterexamples, KNOWN_ANSWERS_PATH,
    KnownAnswers,
};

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
    let dir = base.join("frob-n38b05").join(format!(
        "seed_controls-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn minimal_gates_toml(gate_ids: &[&str]) -> String {
    let mut out = String::from("schema = \"frob.gates/1\"\n");
    for gid in gate_ids {
        out.push_str(&format!(
            "\n[[gate]]\nid = \"{gid}\"\nclaim = \"known-answer\"\nclaim_id = \"{gid}\"\nsection = \"38.15\"\nthreshold = \"synthetic gate\"\nmilestone = \"M0\"\ntier = [\"G0:host\"]\ncontrols = []\n"
        ));
    }
    out
}

fn minimal_gates_with_controls(entries: &[(&str, &[&str], &str)]) -> String {
    let mut out = String::from("schema = \"frob.gates/1\"\n");
    for (gid, ctrls, status) in entries {
        let ctrl_list: Vec<String> = ctrls.iter().map(|c| format!("\"{c}\"")).collect();
        let measured = if *status == "pass" { "ok" } else { "" };
        out.push_str(&format!(
            "\n[[gate]]\nid = \"{gid}\"\nclaim = \"known-answer\"\nclaim_id = \"{gid}\"\nsection = \"38.15\"\nthreshold = \"synthetic gate\"\nmilestone = \"M0\"\ntier = [\"G0:host\"]\ncontrols = [{}]\n\n[[gate.part]]\nmilestone = \"M0\"\nstatus = \"{status}\"\nmeasured = \"{measured}\"\nevidence = []\nrecorded = {{ date = \"2026-11-24\", session = \"sess-1\", implemented_by = \"\" }}\n",
            ctrl_list.join(", ")
        ));
    }
    out
}

fn write_scratch_tree(
    dir: &Path,
    gates_toml: &str,
    rule_gates_toml: Option<&str>,
    cx_toml: &str,
    ka_toml: &str,
    controls_toml: Option<&str>,
    seed_map_toml: Option<&str>,
) {
    let write = |rel: &str, body: &str| {
        let p = dir.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).expect("mkdir");
        }
        fs::write(&p, body.as_bytes()).expect("write scratch file");
    };
    write(GATES_PATH, gates_toml);
    if let Some(rg) = rule_gates_toml {
        write(RULE_GATES_PATH, rg);
    }
    write(COUNTEREXAMPLES_PATH, cx_toml);
    write(KNOWN_ANSWERS_PATH, ka_toml);
    if let Some(c) = controls_toml {
        write(CONTROLS_PATH, c);
    }
    if let Some(sm) = seed_map_toml {
        write(SEED_MAP_PATH, sm);
    }
}

/// Build a complete, schema-valid 384-entry synthetic counterexample catalogue matching
/// the exact 33-chapter plan-time table (`384` entries, `17` word-only by `plan_case`,
/// `13` `same_as` entries), optionally omitting one chapter or appending extra entries.
fn build_complete_synthetic_catalogue(
    skip_chapter_bead: Option<&str>,
    cx243_supplied: bool,
    extra_entries_toml: &str,
) -> String {
    let word_only_set: BTreeSet<&str> = PLAN_TIME_WORD_ONLY_IDS.iter().copied().collect();
    // 13 distinct plan-time entries with `same_as` pointing to strictly earlier entries.
    let same_as_map: [(&str, &str); 13] = [
        ("CX-030", "CX-010"),
        ("CX-060", "CX-011"),
        ("CX-090", "CX-013"),
        ("CX-120", "CX-015"),
        ("CX-155", "CX-010"),
        ("CX-180", "CX-011"),
        ("CX-210", "CX-013"),
        ("CX-235", "CX-010"),
        ("CX-270", "CX-010"),
        ("CX-290", "CX-011"),
        ("CX-310", "CX-013"),
        ("CX-340", "CX-015"),
        ("CX-370", "CX-010"),
    ];

    let mut out = String::from("schema = \"frob.gauntlet.counterexamples/1\"\n");
    for ch in PLAN_TIME_CX_CHAPTERS {
        if skip_chapter_bead == Some(ch.bead) {
            continue;
        }
        for n in ch.start..=ch.end {
            let id = format!("CX-{n:03}");
            let is_word = word_only_set.contains(id.as_str());
            let plan_case = if is_word { "words" } else { "numbers" };
            let (numeric, supplied_by, plant_line) = if id == "CX-243" && cx243_supplied {
                (
                    true,
                    "N22c-04:fixture-16",
                    "plant = \"N22c-04:fixed-base-pullback\"",
                )
            } else if id == "CX-012" {
                (
                    false,
                    "",
                    "plant = \"N22c-27:list_untimely_assumption_as_monitored\"",
                )
            } else if is_word {
                (false, "", "plant = []")
            } else {
                (true, "", "")
            };
            let same_as = same_as_map
                .iter()
                .find_map(|&(k, v)| (k == id).then_some(v))
                .unwrap_or("");
            let plant_decl = if !plant_line.is_empty() {
                plant_line.to_owned()
            } else {
                format!("plant = \"{}:cx-{n:03}\"", ch.bead)
            };
            out.push_str(&format!(
                "\n[[cx]]\nid = \"{id}\"\nshortcut = \"shortcut for {id}\"\ncase = \"case for {id} fails with value {n}\"\nnumeric = {numeric}\nplan_case = \"{plan_case}\"\ncase_supplied_by = \"{supplied_by}\"\nrule = \"rule for {id}\"\nrule_ids = [\"GATE-SYN-01\"]\ndefined_in = \"§1\"\nsame_as = \"{same_as}\"\nlabel = \"DESIGN\"\ncontrol_kind = \"mutation\"\n{plant_decl}\n"
            ));
        }
    }
    if !extra_entries_toml.is_empty() {
        out.push('\n');
        out.push_str(extra_entries_toml);
    }
    out
}

// ============================================================================
// Seeding CLI entrypoint (`--ignored seed`)
// ============================================================================

#[test]
#[ignore = "CLI seeder invoked explicitly by seed_controls.sh via --ignored seed"]
#[allow(clippy::print_stdout)]
fn seed() {
    let root = workspace_root();
    let out = seed_tree(&root, None).unwrap_or_else(|e| panic!("seed_tree failed: {e}"));
    let ctrl_bytes = fs::read(root.join(CONTROLS_PATH)).unwrap_or_default();
    let ctrl_hash = hash_blob(&ctrl_bytes).to_hex();
    let obligations = out
        .controls
        .iter()
        .filter(|c| c.state == ControlState::Obligation)
        .count();
    println!(
        "seed_controls: plan_time={} appended={} pending={} controls={} obligations={} findings={} allocated={} noop={} controls_blake3={}",
        out.validation.plan_time_count,
        out.validation.appended_count,
        out.validation.pending_beads.len(),
        out.controls.len(),
        obligations,
        out.findings.findings.len(),
        out.newly_allocated_controls.len(),
        out.is_noop(),
        ctrl_hash
    );
}

// ============================================================================
// Unit tests from the N38b-05 Test Plan
// ============================================================================

#[test]
fn catalogue_counts() {
    let ws = scratch_dir("catalogue_counts");
    let toml = build_complete_synthetic_catalogue(None, false, "");
    let cxs = Counterexamples::parse_str(&toml, COUNTEREXAMPLES_PATH).expect("parse 384 rows");
    let report = validate(&cxs, &CxValidationOptions::for_root(&ws)).expect("valid 384 catalogue");

    assert_eq!(report.plan_time_count, PLAN_TIME_CX_COUNT);
    assert_eq!(report.plan_time_count, 384);
    assert_eq!(report.plan_time_word_only_count, PLAN_TIME_WORD_ONLY_COUNT);
    assert_eq!(report.plan_time_word_only_count, 17);
    assert_eq!(report.plan_time_same_as_count, PLAN_TIME_SAME_AS_COUNT);
    assert_eq!(report.plan_time_same_as_count, 13);
    assert_eq!(report.appended_count, 0);
    assert!(report.pending_chapters.is_empty());
    assert_eq!(report.chapters.len(), PLAN_TIME_CX_CHAPTERS.len());
    for ch in &report.chapters {
        assert!(!ch.pending);
        assert_eq!(ch.present, ch.expected);
    }

    // Drop one entry from Document control (1 instead of 2) -> `cx-count-mismatch`.
    let start = toml.find("[[cx]]\nid = \"CX-002\"").expect("find CX-002");
    let end = toml.find("[[cx]]\nid = \"CX-003\"").expect("find CX-003");
    let missing_one = format!("{}{}", &toml[..start], &toml[end..]);
    let cxs_bad = Counterexamples::parse_str(&missing_one, COUNTEREXAMPLES_PATH).expect("parse");
    let errs = validate(&cxs_bad, &CxValidationOptions::for_root(&ws))
        .expect_err("missing one row in Document control must fail");
    assert!(
        errs.iter()
            .any(|e| e.reason == HarnessReason::CxCountMismatch),
        "expected cx-count-mismatch, got {errs:?}"
    );
}

#[test]
fn chapter_pending_is_listed() {
    let ws = scratch_dir("chapter_pending");
    let toml = build_complete_synthetic_catalogue(Some("N18-CX"), false, "");
    let cxs = Counterexamples::parse_str(&toml, COUNTEREXAMPLES_PATH).expect("parse");
    let report = validate(&cxs, &CxValidationOptions::for_root(&ws))
        .expect("missing Traction chapter should list pending: N18-CX and pass other chapters");

    assert_eq!(report.pending_beads, vec!["N18-CX".to_owned()]);
    assert_eq!(
        report.format_pending_lines(),
        vec!["pending: N18-CX".to_owned()]
    );
    assert_eq!(report.plan_time_count, 384 - 17);
    let traction = report
        .chapters
        .iter()
        .find(|c| c.bead == "N18-CX")
        .expect("Traction row");
    assert!(traction.pending);
    assert_eq!(traction.present, 0);
}

#[test]
fn appended_counted_apart() {
    let ws = scratch_dir("appended_apart");
    let extra = r#"[[cx]]
id = "CX-385"
shortcut = "post-plan appended shortcut"
case = "appended case fails with 42"
numeric = true
plan_case = "numbers"
case_supplied_by = ""
rule = "post-plan rule"
rule_ids = ["GATE-SYN-01"]
defined_in = "§38"
same_as = ""
label = "DESIGN"
control_kind = "mutation"
plant = "N38-CX:late-case-1"
slug = "late-case-1"
"#;
    let toml = build_complete_synthetic_catalogue(None, false, extra);
    let cxs = Counterexamples::parse_str(&toml, COUNTEREXAMPLES_PATH).expect("parse");
    let report = validate(&cxs, &CxValidationOptions::for_root(&ws))
        .expect("385th entry with slug must not disturb plan-time counts");

    assert_eq!(report.plan_time_count, 384);
    assert_eq!(report.plan_time_word_only_count, 17);
    assert_eq!(report.plan_time_same_as_count, 13);
    assert_eq!(report.appended_count, 1);
    assert!(cxs.get("late-case-1").is_some());
}

#[test]
fn plant_required_for_runnable() {
    let ws = scratch_dir("plant_required");
    // Runnable mutation with empty plant -> rejected `plant-missing`.
    let runnable_empty = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "missing safety interlock"
case = "interlock fails to refuse unsafe state 1"
numeric = true
plan_case = "numbers"
rule = "GATE-SAFE-01"
rule_ids = ["GATE-SAFE-01"]
defined_in = "§37"
label = "DESIGN"
control_kind = "mutation"
plant = []
"#;
    let cxs = Counterexamples::parse_str(runnable_empty, COUNTEREXAMPLES_PATH).expect("parse");
    let errs = validate(&cxs, &CxValidationOptions::for_root(&ws))
        .expect_err("runnable entry without plant must fail");
    assert!(
        errs.iter()
            .any(|e| e.entry == "CX-384" && e.reason == HarnessReason::PlantMissing),
        "expected plant-missing on CX-384, got {errs:?}"
    );

    // Obligation (word-only, numeric = false) may leave plant empty.
    let obligation_empty = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "word-only safety obligation"
case = "stated in words only; fails safety audit"
numeric = false
plan_case = "words"
rule = "GATE-SAFE-01"
rule_ids = ["GATE-SAFE-01"]
defined_in = "§37"
label = "DESIGN"
control_kind = "mutation"
plant = []
"#;
    let cxs_obl =
        Counterexamples::parse_str(obligation_empty, COUNTEREXAMPLES_PATH).expect("parse");
    let rep = validate(&cxs_obl, &CxValidationOptions::for_root(&ws))
        .expect("obligation may leave plant empty");
    assert_eq!(rep.obligations, vec!["CX-384".to_owned()]);
}

#[test]
fn kind_by_shortcut() {
    // Explicit ShortcutKind table mapping.
    assert_eq!(
        control_kind_for_shortcut(ShortcutKind::WrongFormulaOrImplementation),
        ControlKind::Mutation
    );
    assert_eq!(
        control_kind_for_shortcut(ShortcutKind::WrongInferenceFromRightComputation),
        ControlKind::PlantedInput
    );
    assert_eq!(
        control_kind_for_shortcut(ShortcutKind::WrongScreenOrPrune),
        ControlKind::PlantedDesign
    );
    assert_eq!(
        control_kind_for_shortcut(ShortcutKind::WrongWorldAssumption),
        ControlKind::PlantedWorld
    );
    assert_eq!(
        control_kind_for_shortcut(ShortcutKind::WrongExperimentalProcedure),
        ControlKind::Aa
    );

    // Five canonical examples from N38b-05 Test Plan.
    assert_eq!(
        classify_shortcut_text("CX-262: Explicit Euler that updates current before wheel speed"),
        ControlKind::Mutation
    );
    assert_eq!(
        classify_shortcut_text("CX-015: A certificate offered with its quantifiers reordered"),
        ControlKind::PlantedInput
    );
    assert_eq!(
        classify_shortcut_text("CX-282: The third docking gain 33/32 aliases under bounded probe"),
        ControlKind::PlantedWorld
    );
    assert_eq!(
        classify_shortcut_text("The support-polygon screen wrongly accepted 1,596 bodies"),
        ControlKind::PlantedDesign
    );
    assert_eq!(
        classify_shortcut_text(
            "Peeking at a fixed-n test gives false-positive rate 13/256 after 8 looks"
        ),
        ControlKind::Aa
    );
}

#[test]
fn two_rules_two_controls() {
    let ws = scratch_dir("two_rules_two_controls");
    let gates_toml = minimal_gates_toml(&["GATE-BET-10", "GATE-AUGUR-01"]);
    // Include complete Bets (4) + Augur (18) chapters? No — use appended or full chapters:
    // Actually let's use exact chapters: Safety (1) won't work for CX-010/CX-270, so give complete
    // Bets (CX-010..CX-013, 4 rows) and Augur (CX-270..CX-287, 18 rows)!
    let mut cx_toml = String::from("schema = \"frob.gauntlet.counterexamples/1\"\n");
    for n in 10..=13 {
        let id = format!("CX-{n:03}");
        cx_toml.push_str(&format!(
            "\n[[cx]]\nid = \"{id}\"\nshortcut = \"midpoint shortcut {id}\"\ncase = \"midpoint counterexample fails at {n}\"\nnumeric = true\nplan_case = \"numbers\"\nrule = \"BET-{n}\"\nrule_ids = [\"GATE-BET-10\"]\ndefined_in = \"§4\"\nlabel = \"DESIGN\"\ncontrol_kind = \"planted-world\"\nplant = \"N00-CX:cx-{n:03}\"\n"
        ));
    }
    for n in 270..=287 {
        let id = format!("CX-{n:03}");
        let same_as = if n == 270 { "CX-010" } else { "" };
        cx_toml.push_str(&format!(
            "\n[[cx]]\nid = \"{id}\"\nshortcut = \"augur shortcut {id}\"\ncase = \"augur midpoint fails at {n}\"\nnumeric = true\nplan_case = \"numbers\"\nrule = \"AUGUR-{n}\"\nrule_ids = [\"GATE-AUGUR-01\"]\ndefined_in = \"§25\"\nsame_as = \"{same_as}\"\nlabel = \"DESIGN\"\ncontrol_kind = \"planted-world\"\nplant = \"N25-CX:cx-{n:03}\"\n"
        ));
    }
    write_scratch_tree(
        &ws,
        &gates_toml,
        None,
        &cx_toml,
        "schema = \"frob.gauntlet.known-answers/1\"\n",
        None,
        None,
    );

    let out = seed_tree(&ws, None).expect("seed two_rules_two_controls");
    let nc_10 = out
        .seed_map
        .get("CX-010", "N00-CX:cx-010")
        .expect("CX-010 mapped");
    let nc_270 = out
        .seed_map
        .get("CX-270", "N25-CX:cx-270")
        .expect("CX-270 mapped");
    assert_ne!(
        nc_10, nc_270,
        "CX-270 (same_as CX-010) must yield a second control"
    );
    let c10 = out.controls.iter().find(|c| c.id == nc_10).expect("c10");
    let c270 = out.controls.iter().find(|c| c.id == nc_270).expect("c270");
    assert_eq!(c10.gate, vec!["GATE-BET-10".to_owned()]);
    assert_eq!(c270.gate, vec!["GATE-AUGUR-01".to_owned()]);
}

#[test]
fn kill_decisions_survive_seeding_without_becoming_pass_gates() {
    use frob_conformance::counterexamples::{JoinOptions, join_tree};

    // A single-entry chapter isolates the two forms of gate binding used
    // by Phylum. No funding decision has pass status or milestone parts.
    let ws = scratch_dir("kill_targets");
    let gates = r#"schema = "frob.gates/1"
[[gate]]
id = "KILL-FAMILYLANE"
kind = "kill"
[[gate]]
id = "KILL-LIMBKERNEL"
kind = "kill"
"#;
    let cases = r#"schema = "frob.gauntlet.counterexamples/1"
[[cx]]
id = "CX-384"
shortcut = "Fund the kernel using a speedup on unmatched work"
case = "1000 seconds divided by 50 seconds is a gain of 20"
numeric = true
plan_case = "numbers"
rule = "Charge both arms for the same work"
rule_ids = ["KILL-FAMILYLANE"]
defined_in = "§17.6"
label = "DESIGN"
control_kind = "mutation"
plant = [
  { id = "N17a-11:cx-163" },
  { id = "N17b-28:cx-164-limb", gates = ["KILL-LIMBKERNEL"] },
]
"#;
    write_scratch_tree(
        &ws,
        gates,
        None,
        cases,
        "schema = \"frob.gauntlet.known-answers/1\"\n",
        None,
        None,
    );
    let seeded = seed_tree(&ws, None).unwrap();
    assert_eq!(seeded.controls.len(), 2);
    assert!(seed_tree(&ws, None).unwrap().is_noop());
    let register = GateRegistry::load(&ws).unwrap();
    let text = fs::read_to_string(ws.join(CONTROLS_PATH)).unwrap();
    let controls = load_and_validate(&text, CONTROLS_PATH, None, &register, &ws).unwrap();
    for (name, gate) in [
        ("N17a-11:cx-163", "KILL-FAMILYLANE"),
        ("N17b-28:cx-164-limb", "KILL-LIMBKERNEL"),
    ] {
        let id = seeded.seed_map.get("CX-384", name).unwrap();
        assert_eq!(controls.get(id).unwrap().gate, [gate]);
        assert!(register.is_kill_gate(gate));
        assert!(register.get(gate).is_none());
    }
    let join = join_tree(&ws, JoinOptions::default()).unwrap();
    assert!(join.is_ok(), "{:?}", join.first_failure());

    // A KILL- prefix alone must not authorize a control or a join.
    let unknown = text.replace("KILL-LIMBKERNEL", "KILL-UNREGISTERED");
    let errors = load_and_validate(&unknown, CONTROLS_PATH, None, &register, &ws).unwrap_err();
    assert!(
        errors
            .iter()
            .any(|e| e.reason == ControlReason::UnknownGate)
    );
    fs::write(ws.join(CONTROLS_PATH), unknown).unwrap();
    let join = join_tree(&ws, JoinOptions::default()).unwrap();
    assert!(join.has_reason(HarnessReason::RuleWithoutGate));
}

#[test]
fn ka_kill_gate_owner_and_tolerance_targets() {
    use frob_conformance::counterexamples::resolve_ka_gates;

    let ws = scratch_dir("ka_kill_targets");
    let gates = r#"schema = "frob.gates/1"
[[gate]]
id = "KILL-SINEW-ROTOR"
kind = "kill"
[[gate]]
id = "KILL-TOL-TARGET"
kind = "kill"
"#;
    let ka = r#"schema = "frob.gauntlet.known-answers/1"

[[ka]]
id = "KA-334"
section = "§15.13"
owner = "KILL-SINEW-ROTOR"
fixture = "rotor-hover"
same_as = ""
case = "Hover energy ledger closes"
truth = { kind = "text", value = "zero deficit" }
tolerance = { kind = "gate", id = "KILL-TOL-TARGET" }
tier = "G1"
sites = ["referee"]
control = { text = "(set: N15b-36) N15b-36:mutant-rotor-no-air-port", nc = [] }
derivation = "docs/derivations/rotor-hover.md"
label = "DESIGN"
due = "M6"
printed = ""
slug = ""
"#;
    write_scratch_tree(
        &ws,
        gates,
        None,
        "schema = \"frob.gauntlet.counterexamples/1\"\n",
        ka,
        None,
        None,
    );
    let reg = GateRegistry::load(&ws).expect("load gates");
    let rg = RuleGates::default();
    let (kas, _) = KnownAnswers::load(&ws).expect("load ka");
    let row = kas.get("KA-334").expect("KA-334");
    let resolved = resolve_ka_gates(row, &reg, &rg);
    assert_eq!(resolved, vec!["KILL-SINEW-ROTOR", "KILL-TOL-TARGET"]);
}

#[test]
fn rule_without_gate_is_finding() {
    let ws = scratch_dir("rule_without_gate");
    let gates_toml = minimal_gates_toml(&["GATE-SYN-01"]);
    let cx_toml = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "section with no gate"
case = "fails check 1"
numeric = true
plan_case = "numbers"
rule = "Unmapped section"
rule_ids = ["§99.9"]
defined_in = "§99.9"
label = "DESIGN"
control_kind = "mutation"
plant = "N37-CX:cx-384"
"#;
    write_scratch_tree(
        &ws,
        &gates_toml,
        None,
        cx_toml,
        "schema = \"frob.gauntlet.known-answers/1\"\n",
        None,
        None,
    );

    let out = seed_tree(&ws, None).expect("seed writes finding instead of failing");
    assert!(
        out.controls.is_empty(),
        "entry whose rule has no gate must NEVER be silently attached to an unrelated gate"
    );
    assert!(
        out.findings.findings.iter().any(|f| {
            f.entry == "CX-384"
                && f.reason == SeedFindingKind::RuleWithoutGate
                && f.rule == "§99.9"
                && f.dispositions == vec!["gate-added".to_owned(), "withdrawn".to_owned()]
        }),
        "expected rule-without-gate finding for CX-384, got {:?}",
        out.findings.findings
    );
    let reloaded = SeedFindings::load(&ws).expect("reload findings").0;
    assert_eq!(reloaded, out.findings);
}

#[test]
fn seeding_idempotent() {
    let ws = scratch_dir("idempotent");
    let gates_toml = minimal_gates_toml(&["GATE-SAFE-01"]);
    let cx_toml = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "skip safety gate"
case = "safety gate fails with FROB-REF-901"
numeric = true
plan_case = "numbers"
rule = "GATE-SAFE-01"
rule_ids = ["GATE-SAFE-01"]
defined_in = "§37"
label = "DESIGN"
control_kind = "mutation"
plant = "N37-CX:cx-384"
due = "M0"
"#;
    let ka_toml = r#"schema = "frob.gauntlet.known-answers/1"

[[ka]]
id = "KA-014"
section = "§9"
owner = "GATE-SAFE-01"
fixture = "thesis-ceilings"
same_as = ""
case = "Thesis ceiling check"
truth = { kind = "exact", value = 1 }
tolerance = { kind = "exact" }
tier = "G0"
sites = ["host"]
control = { text = "Claimed ratio above the ceiling is refused", nc = [] }
derivation = "docs/derivations/ceilings.md"
label = "DESIGN"
due = "M0"
printed = ""
slug = ""
"#;
    write_scratch_tree(&ws, &gates_toml, None, cx_toml, ka_toml, None, None);

    let r1 = seed_tree(&ws, None).expect("first seed");
    assert_eq!(r1.newly_allocated_controls.len(), 2);
    let b_ctrl_1 = fs::read(ws.join(CONTROLS_PATH)).expect("read controls 1");
    let b_ka_1 = fs::read(ws.join(KNOWN_ANSWERS_PATH)).expect("read known_answers 1");
    let b_map_1 = fs::read(ws.join(SEED_MAP_PATH)).expect("read seed_map 1");
    let b_find_1 = fs::read(ws.join(SEED_FINDINGS_PATH)).expect("read findings 1");

    let r2 = seed_tree(&ws, None).expect("second seed");
    assert!(r2.is_noop(), "second seeding must be a strict no-op");
    assert!(r2.newly_allocated_controls.is_empty());
    assert_eq!(
        b_ctrl_1,
        fs::read(ws.join(CONTROLS_PATH)).expect("read controls 2")
    );
    assert_eq!(
        b_ka_1,
        fs::read(ws.join(KNOWN_ANSWERS_PATH)).expect("read known_answers 2")
    );
    assert_eq!(
        b_map_1,
        fs::read(ws.join(SEED_MAP_PATH)).expect("read seed_map 2")
    );
    assert_eq!(
        b_find_1,
        fs::read(ws.join(SEED_FINDINGS_PATH)).expect("read findings 2")
    );
}

#[test]
fn append_one_entry_appends_one_control() {
    let ws = scratch_dir("append_one");
    let gates_toml = minimal_gates_toml(&["GATE-SAFE-01"]);
    let cx1 = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "first shortcut"
case = "first case fails with 1"
numeric = true
plan_case = "numbers"
rule = "GATE-SAFE-01"
rule_ids = ["GATE-SAFE-01"]
defined_in = "§37"
label = "DESIGN"
control_kind = "mutation"
plant = "N37-CX:cx-384"
"#;
    write_scratch_tree(
        &ws,
        &gates_toml,
        None,
        cx1,
        "schema = \"frob.gauntlet.known-answers/1\"\n",
        None,
        None,
    );
    let r1 = seed_tree(&ws, None).expect("seed 1");
    assert_eq!(r1.controls.len(), 1);
    let first_nc = r1.controls[0].id.clone();

    let cx2 = format!(
        "{cx1}\n[[cx]]\nid = \"CX-385\"\nshortcut = \"appended shortcut\"\ncase = \"appended case fails with 2\"\nnumeric = true\nplan_case = \"numbers\"\nrule = \"GATE-SAFE-01\"\nrule_ids = [\"GATE-SAFE-01\"]\ndefined_in = \"§37\"\nlabel = \"DESIGN\"\ncontrol_kind = \"mutation\"\nplant = \"N37-CX:cx-385\"\nslug = \"late-safety-1\"\n"
    );
    fs::write(ws.join(COUNTEREXAMPLES_PATH), cx2.as_bytes()).expect("write cx2");

    let r2 = seed_tree(&ws, None).expect("seed 2");
    assert_eq!(r2.controls.len(), 2);
    assert_eq!(r2.newly_allocated_controls.len(), 1);
    assert_eq!(r2.controls[0].id, first_nc, "earlier NC must never change");
}

#[test]
fn reserved_numbers_kept() {
    let ws = scratch_dir("reserved_numbers");
    let gates_toml = minimal_gates_toml(&["GATE-ARENA-04", "GATE-ARENA-05", "GATE-SAFE-01"]);
    // Complete Arena chapter (CX-259..CX-269, 11 entries) + Safety (CX-384).
    let mut cx_toml = String::from("schema = \"frob.gauntlet.counterexamples/1\"\n");
    for n in 259..=269 {
        let id = format!("CX-{n:03}");
        let is_269 = n == 269;
        let plant = if is_269 {
            "plant = []".to_owned()
        } else {
            format!("plant = \"BD-123:cx-{n:03}\"")
        };
        cx_toml.push_str(&format!(
            "\n[[cx]]\nid = \"{id}\"\nshortcut = \"arena shortcut {id}\"\ncase = \"arena case {id} fails at {n}\"\nnumeric = {}\nplan_case = \"{}\"\nrule = \"GATE-ARENA-04\"\nrule_ids = [\"GATE-ARENA-04\"]\ndefined_in = \"§24\"\nlabel = \"DESIGN\"\ncontrol_kind = \"mutation\"\n{plant}\n",
            !is_269,
            if is_269 { "words" } else { "numbers" }
        ));
    }
    let ka_toml = r#"schema = "frob.gauntlet.known-answers/1"

[[ka]]
id = "KA-612"
section = "§24"
owner = "GATE-ARENA-05"
fixture = "fixed-n-verdicts"
same_as = ""
case = "Tie verdict unreachable at n = 64"
truth = { kind = "exact", value = 0 }
tolerance = { kind = "exact" }
tier = "G0"
sites = ["host"]
control = { text = "N24b-01:eval-preanalyze-unreachable-tie: request for tie at n=64", nc = [], removed_check = "unreachable tie verdict refusal at n = 64" }
derivation = "docs/derivations/fixed-n-verdicts.md"
label = "DESIGN"
due = "M1"
printed = ""
slug = ""

[[ka]]
id = "KA-613"
section = "§24"
owner = "GATE-ARENA-05"
fixture = "fixed-n-power"
same_as = ""
case = "Fixed-n power table at n = 64"
truth = { kind = "exact", value = "0.117" }
tolerance = { kind = "exact" }
tier = "G0"
sites = ["host"]
control = { text = "N24b-01:eval-preanalyze-power mutant off-by-one tail", nc = [] }
derivation = "docs/derivations/fixed-n-verdicts.md"
label = "DESIGN"
due = "M1"
printed = ""
slug = ""
"#;
    write_scratch_tree(&ws, &gates_toml, None, &cx_toml, ka_toml, None, None);

    let out = seed_tree(&ws, None).expect("seed reserved numbers");
    assert_eq!(out.seed_map.get("CX-262", "BD-123:cx-262"), Some("NC-0412"));
    let ka612 = out
        .known_answers
        .iter()
        .find(|r| r.id == "KA-612")
        .expect("KA-612");
    let ka613 = out
        .known_answers
        .iter()
        .find(|r| r.id == "KA-613")
        .expect("KA-613");
    assert_eq!(ka612.control.nc, vec!["NC-0398".to_owned()]);
    assert_eq!(ka613.control.nc, vec!["NC-0399".to_owned()]);
    for c in &out.controls {
        if c.id == "NC-0412" {
            assert_eq!(c.seed, "CX-262");
        } else if c.id == "NC-0398" {
            assert_eq!(c.seed, "KA-612");
        } else if c.id == "NC-0399" {
            assert_eq!(c.seed, "KA-613");
        }
    }
}

#[test]
fn word_only_is_obligation() {
    let ws = scratch_dir("word_only_obligation");
    // Complete Autopsy chapter (CX-296..CX-301, 6 entries; CX-301 word-only).
    let mut cx_toml = String::from("schema = \"frob.gauntlet.counterexamples/1\"\n");
    for n in 296..=301 {
        let id = format!("CX-{n:03}");
        let is_301 = n == 301;
        cx_toml.push_str(&format!(
            "\n[[cx]]\nid = \"{id}\"\nshortcut = \"{}\"\ncase = \"{}\"\nnumeric = {}\nplan_case = \"{}\"\nrule = \"GATE-AUTO-01\"\nrule_ids = [\"{}\"]\ndefined_in = \"§27\"\nlabel = \"DESIGN\"\ncontrol_kind = \"planted-input\"\nplant = {}\n",
            if is_301 { "attribution cited as an established cause" } else { "autopsy shortcut" },
            if is_301 { "attribution fails without counterfactual proof" } else { "autopsy case fails with 1" },
            !is_301,
            if is_301 { "words" } else { "numbers" },
            if is_301 { "GATE-AUTO-301" } else { "GATE-AUTO-01" },
            if is_301 { "[]".to_owned() } else { format!("\"N27-CX:cx-{n:03}\"") }
        ));
    }
    let gates_toml = minimal_gates_toml(&["GATE-AUTO-01", "GATE-AUTO-301"]);
    write_scratch_tree(
        &ws,
        &gates_toml,
        None,
        &cx_toml,
        "schema = \"frob.gauntlet.known-answers/1\"\n",
        None,
        None,
    );

    let out = seed_tree(&ws, None).expect("seed Autopsy");
    let nc_301 = out.seed_map.get("CX-301", "").expect("CX-301 seeded");
    let c301 = out.controls.iter().find(|c| c.id == nc_301).expect("c301");
    assert_eq!(c301.state, ControlState::Obligation);

    // Check BD-025 gate eligibility: a gate whose only control is CX-301 is NOT eligible.
    let gate_doc = minimal_gates_with_controls(&[("GATE-AUTO-301", &[nc_301], "not-run")]);
    let gates_reg = GateRegistry::parse_str(&gate_doc, GATES_PATH).expect("parse gate");
    let ctrls_reg = Controls::load(&ws).expect("load controls").0;
    let report = check_registry(&gates_reg, &ctrls_reg);
    assert!(
        report
            .not_eligible
            .iter()
            .any(|ne| ne.gate_id == "GATE-AUTO-301"),
        "word-only obligation CX-301 must make no gate eligible: {report:?}"
    );
}

#[test]
fn word_only_count_by_plan_case() {
    let ws = scratch_dir("word_only_plan_case");
    // CX-243 has `numeric = true`, `plan_case = "words"`, `case_supplied_by = "N22c-04:fixture-16"`.
    let toml = build_complete_synthetic_catalogue(None, true, "");
    let cxs = Counterexamples::parse_str(&toml, COUNTEREXAMPLES_PATH).expect("parse");
    let report = validate(&cxs, &CxValidationOptions::for_root(&ws))
        .expect("CX-243 supplied must keep plan_case word-only count at 17");
    assert_eq!(report.plan_time_word_only_count, 17);
    assert!(
        report.runnable.iter().any(|id| id == "CX-243"),
        "CX-243 must now be runnable"
    );
    assert!(
        !report.obligations.iter().any(|id| id == "CX-243"),
        "CX-243 must no longer be an obligation"
    );
}

#[test]
fn cx012_supplied_by_same_as() {
    let ws = scratch_dir("cx012_same_as");
    let gates_toml = minimal_gates_toml(&["GATE-SHIELD-01", "GATE-SHIELD-03", "GATE-SHIELD-06"]);
    let rule_gates_toml = r#"schema = "frob.gauntlet.rule-gates/1"

[[rule]]
id = "BET-25"
gates = ["GATE-SHIELD-01", "GATE-SHIELD-03"]
source = "bets.toml"
"#;

    // 1. Bets chapter (CX-010..CX-013, 4 entries) with CX-012 as N00-CX writes it:
    //    numeric = false, plan_case = "numbers", empty case_supplied_by, plant named.
    let base_cx = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-010"
shortcut = "midpoint check"
case = "midpoint fails with 0.5"
numeric = true
plan_case = "numbers"
rule = "GATE-SHIELD-01"
rule_ids = ["GATE-SHIELD-01"]
defined_in = "§4"
label = "DESIGN"
control_kind = "planted-world"
plant = "N00-CX:cx-010"

[[cx]]
id = "CX-011"
shortcut = "coupled bus additive peak"
case = "two-tick schedule pruned wrongly at 1 A"
numeric = true
plan_case = "numbers"
rule = "GATE-SHIELD-01"
rule_ids = ["GATE-SHIELD-01"]
defined_in = "§4"
label = "DESIGN"
control_kind = "planted-design"
plant = "N00-CX:cx-011"

[[cx]]
id = "CX-012"
shortcut = "pre-slip aliasing omitted from energy budget"
case = "two friction worlds with identical pre-slip histories fail safety margin"
numeric = false
plan_case = "numbers"
case_supplied_by = ""
rule = "BET-25 and GATE-SHIELD-06"
rule_ids = ["BET-25", "GATE-SHIELD-06"]
defined_in = "§4"
label = "DESIGN"
control_kind = "planted-world"
plant = "N22c-27:list_untimely_assumption_as_monitored"

[[cx]]
id = "CX-013"
shortcut = "omitted law band"
case = "band issued on omitted-law case fails coverage 0"
numeric = true
plan_case = "numbers"
rule = "GATE-SHIELD-01"
rule_ids = ["GATE-SHIELD-01"]
defined_in = "§4"
label = "DESIGN"
control_kind = "planted-world"
plant = "N00-CX:cx-013"
"#;
    write_scratch_tree(
        &ws,
        &gates_toml,
        Some(rule_gates_toml),
        base_cx,
        "schema = \"frob.gauntlet.known-answers/1\"\n",
        None,
        None,
    );

    let r1 = seed_tree(&ws, None).expect("seed CX-012 initial");
    assert_eq!(r1.validation.plan_time_word_only_count, 0);
    let nc_012 = r1
        .seed_map
        .get("CX-012", "N22c-27:list_untimely_assumption_as_monitored")
        .expect("CX-012 mapped")
        .to_owned();
    let c012_r1 = r1.controls.iter().find(|c| c.id == nc_012).expect("c012");
    assert_eq!(c012_r1.state, ControlState::Obligation);
    assert_eq!(
        c012_r1.gate,
        vec![
            "GATE-SHIELD-01".to_owned(),
            "GATE-SHIELD-03".to_owned(),
            "GATE-SHIELD-06".to_owned()
        ]
    );
    assert!(!r1.counterexamples_changed);

    // 2. Append `reflex-intersample` (`same_as = "CX-012"`, `numeric = true`, OTHER plant):
    //    must supply NOTHING to CX-012; CX-012 stays obligation.
    let with_intersample = format!(
        "{base_cx}\n[[cx]]\nid = \"CX-385\"\nshortcut = \"drop intersample term\"\ncase = \"intersample excursion exceeds 0.05\"\nnumeric = true\nplan_case = \"numbers\"\nrule = \"GATE-SHIELD-06\"\nrule_ids = [\"GATE-SHIELD-06\"]\ndefined_in = \"§22\"\nsame_as = \"CX-012\"\nlabel = \"DESIGN\"\ncontrol_kind = \"mutation\"\nplant = \"N22c-27:drop_intersample_term\"\nslug = \"reflex-intersample\"\n"
    );
    fs::write(ws.join(COUNTEREXAMPLES_PATH), with_intersample.as_bytes()).expect("write");
    let r2 = seed_tree(&ws, None).expect("seed with intersample");
    let c012_r2 = r2
        .controls
        .iter()
        .find(|c| c.id == nc_012)
        .expect("c012 r2");
    assert_eq!(
        c012_r2.state,
        ControlState::Obligation,
        "reflex-intersample with another plant must NOT supply CX-012"
    );
    assert!(!r2.counterexamples_changed);
    let nc_inter = r2
        .seed_map
        .get("CX-385", "N22c-27:drop_intersample_term")
        .expect("intersample has its own control");
    assert_ne!(nc_inter, nc_012);

    // 3. Append `reflex-untimely` (`same_as = "CX-012"`, `numeric = true`, SAME plant):
    //    seeding fills CX-012's `case_supplied_by = "CX-386"`, keeps `numeric = false`,
    //    promotes CX-012 to `runnable` with the SAME NC number & gates, AND gives
    //    `reflex-untimely` its own control (two rules, two controls).
    let with_untimely = format!(
        "{with_intersample}\n[[cx]]\nid = \"CX-386\"\nshortcut = \"list untimely assumption as monitored\"\ncase = \"pre-slip two-friction worlds diverge by 0.12 m\"\nnumeric = true\nplan_case = \"numbers\"\nrule = \"GATE-SHIELD-06\"\nrule_ids = [\"GATE-SHIELD-06\"]\ndefined_in = \"§22\"\nsame_as = \"CX-012\"\nlabel = \"DESIGN\"\ncontrol_kind = \"mutation\"\nplant = \"N22c-27:list_untimely_assumption_as_monitored\"\nslug = \"reflex-untimely\"\n"
    );
    fs::write(ws.join(COUNTEREXAMPLES_PATH), with_untimely.as_bytes()).expect("write");
    let r3 = seed_tree(&ws, None).expect("seed with reflex-untimely");
    assert!(
        r3.counterexamples_changed,
        "seeding must write case_supplied_by on CX-012"
    );

    let cx_reloaded = Counterexamples::load(&ws).expect("reload cx").0;
    let cx012 = cx_reloaded.get("CX-012").expect("CX-012");
    assert_eq!(cx012.case_supplied_by, "CX-386");
    assert!(!cx012.numeric, "CX-012 numeric stays unchanged (false)");

    let c012_r3 = r3
        .controls
        .iter()
        .find(|c| c.id == nc_012)
        .expect("c012 r3");
    assert_eq!(
        c012_r3.state,
        ControlState::Runnable,
        "CX-012 becomes runnable"
    );
    assert_eq!(
        c012_r3.gate,
        vec![
            "GATE-SHIELD-01".to_owned(),
            "GATE-SHIELD-03".to_owned(),
            "GATE-SHIELD-06".to_owned()
        ]
    );
    let nc_untimely = r3
        .seed_map
        .get("CX-386", "N22c-27:list_untimely_assumption_as_monitored")
        .expect("reflex-untimely has its own control");
    assert_ne!(nc_untimely, nc_012, "two rules, two controls");

    // Re-running seeding now must be a strict no-op.
    let r4 = seed_tree(&ws, None).expect("re-seed idempotent");
    assert!(r4.is_noop());
}

#[test]
fn plant_removed_check_copied() {
    let ws = scratch_dir("removed_check");
    let gates_toml = minimal_gates_toml(&["GATE-TRAC-04"]);
    let gates = GateRegistry::parse_str(&gates_toml, GATES_PATH).expect("parse gates");

    // 1. CX planted-input with `expect` stating product refusal + `removed_check` -> accepted.
    let cx_with_rc = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "skip film thickness refusal"
case = "4 mm film request is refused (FROB-REF-301)"
numeric = true
plan_case = "numbers"
rule = "GATE-TRAC-04"
rule_ids = ["GATE-TRAC-04"]
defined_in = "§18"
label = "DESIGN"
control_kind = "planted-input"
plant = [{ id = "N18-CX:cx-176", expect = "request is refused (FROB-REF-301)", removed_check = "film thickness limit" }]
"#;
    let ka_with_rc = r#"schema = "frob.gauntlet.known-answers/1"

[[ka]]
id = "KA-401"
section = "§18"
owner = "GATE-TRAC-04"
fixture = "film-4mm"
same_as = ""
case = "4 mm film thickness limit"
truth = { kind = "text", value = "refused" }
tolerance = { kind = "exact" }
tier = "G1"
sites = ["host"]
control = { text = "request is refused at 4 mm film thickness", nc = [], removed_check = "film thickness limit" }
derivation = "docs/derivations/film.md"
label = "DESIGN"
due = "M1"
printed = ""
slug = ""
"#;
    write_scratch_tree(&ws, &gates_toml, None, cx_with_rc, ka_with_rc, None, None);
    let out = seed_tree(&ws, None).expect("seed with removed_check");
    let ctrl_toml = fs::read_to_string(ws.join(CONTROLS_PATH)).expect("read controls");
    let loaded = load_and_validate(&ctrl_toml, CONTROLS_PATH, None, &gates, &ws)
        .expect("BD-025 loader must accept controls carrying removed_check");
    assert_eq!(loaded.all().len(), 2);
    for c in loaded.all() {
        assert_eq!(c.removed_check.as_deref(), Some("film thickness limit"));
    }
    assert_eq!(out.controls.len(), 2);

    // 2. Same plant WITHOUT `removed_check` -> BD-025 loader rejects `boundary-not-control`.
    let ws2 = scratch_dir("removed_check_missing");
    let cx_no_rc = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "skip film thickness refusal"
case = "4 mm film request is refused (FROB-REF-301)"
numeric = true
plan_case = "numbers"
rule = "GATE-TRAC-04"
rule_ids = ["GATE-TRAC-04"]
defined_in = "§18"
label = "DESIGN"
control_kind = "planted-input"
plant = [{ id = "N18-CX:cx-176", expect = "request is refused (FROB-REF-301)" }]
"#;
    let ka_no_rc = r#"schema = "frob.gauntlet.known-answers/1"

[[ka]]
id = "KA-401"
section = "§18"
owner = "GATE-TRAC-04"
fixture = "film-4mm"
same_as = ""
case = "4 mm film thickness limit"
truth = { kind = "text", value = "refused" }
tolerance = { kind = "exact" }
tier = "G1"
sites = ["host"]
control = { text = "request is refused at 4 mm film thickness", nc = [] }
derivation = "docs/derivations/film.md"
label = "DESIGN"
due = "M1"
printed = ""
slug = ""
"#;
    write_scratch_tree(&ws2, &gates_toml, None, cx_no_rc, ka_no_rc, None, None);
    let _ = seed_tree(&ws2, None).expect("seed without removed_check");
    let ctrl_toml2 = fs::read_to_string(ws2.join(CONTROLS_PATH)).expect("read controls 2");
    let errs = load_and_validate(&ctrl_toml2, CONTROLS_PATH, None, &gates, &ws2)
        .expect_err("without removed_check BD-025 must reject boundary-not-control");
    assert!(
        errs.iter()
            .filter(|f| f.reason == ControlReason::BoundaryNotControl)
            .count()
            == 2,
        "both CX and KA controls without removed_check must fail boundary-not-control, got {errs:?}"
    );
}

#[test]
fn multi_plant_cell_one_control_per_plant() {
    let ws = scratch_dir("multi_plant_ka");
    let gates_toml = minimal_gates_toml(&["GATE-MARROW-01", "GATE-MARROW-04"]);
    // CX-384 pre-seeds plant `N13-18:M1`.
    let cx_toml = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "wrong adjoint sign"
case = "adjoint sign fails with -1"
numeric = true
plan_case = "numbers"
rule = "GATE-MARROW-01"
rule_ids = ["GATE-MARROW-01"]
defined_in = "§13"
label = "DESIGN"
control_kind = "mutation"
plant = "N13-18:M1"
"#;
    // KA-243 names two plants: `N13-18:M1` (already seeded by CX) and `N13-18:M2` (new).
    // KA-244 names `N13-18:M2` again -> must reuse the exact NC allocated for KA-243!
    let ka_toml = r#"schema = "frob.gauntlet.known-answers/1"

[[ka]]
id = "KA-243"
section = "§13"
owner = "GATE-MARROW-01"
fixture = "marrow-adj"
same_as = ""
case = "Adjoint invariance"
truth = { kind = "exact", value = 0 }
tolerance = { kind = "exact" }
tier = "G0"
sites = ["host"]
control = { text = "N13-18:M1 (flip bracket sign); N13-18:M2 (transpose adjoint)", nc = [] }
derivation = "docs/derivations/marrow.md"
label = "DESIGN"
due = "M1"
printed = ""
slug = ""

[[ka]]
id = "KA-244"
section = "§13"
owner = "GATE-MARROW-01"
fixture = "marrow-adj-2"
same_as = ""
case = "Second row exercising M2"
truth = { kind = "exact", value = 1 }
tolerance = { kind = "exact" }
tier = "G0"
sites = ["host"]
control = { text = "N13-18:M2 (transpose adjoint) caught by GATE-MARROW-04", nc = [] }
derivation = "docs/derivations/marrow.md"
label = "DESIGN"
due = "M1"
printed = ""
slug = ""
"#;
    write_scratch_tree(&ws, &gates_toml, None, cx_toml, ka_toml, None, None);

    let out = seed_tree(&ws, None).expect("seed multi-plant KA");
    // Exactly 2 controls total (M1 from CX-384, M2 from KA-243); M2 is reused by KA-244.
    assert_eq!(out.controls.len(), 2, "no mutation may have two controls");
    let nc_m1 = out
        .seed_map
        .get("CX-384", "N13-18:M1")
        .expect("M1 from CX")
        .to_owned();
    let nc_m2 = out
        .seed_map
        .get("KA-243", "N13-18:M2")
        .expect("M2 from KA-243")
        .to_owned();
    assert_ne!(nc_m1, nc_m2);

    let ka243 = out
        .known_answers
        .iter()
        .find(|r| r.id == "KA-243")
        .expect("KA-243");
    let ka244 = out
        .known_answers
        .iter()
        .find(|r| r.id == "KA-244")
        .expect("KA-244");
    assert_eq!(ka243.control.nc, vec![nc_m1, nc_m2.clone()]);
    assert_eq!(ka244.control.nc, vec![nc_m2]);
}

#[test]
fn ka_control_gets_cell_gates() {
    let ws = scratch_dir("ka_cell_gates");
    let gates_toml = minimal_gates_toml(&["GATE-MARROW-01", "GATE-MARROW-04"]);
    let ka_toml = r#"schema = "frob.gauntlet.known-answers/1"

[[ka]]
id = "KA-244"
section = "§13"
owner = "GATE-MARROW-01"
fixture = "marrow-pairing"
same_as = ""
case = "Pairing invariance"
truth = { kind = "exact", value = 0 }
tolerance = { kind = "exact" }
tier = "G0"
sites = ["host"]
control = { text = "N13-18:M3 (transpose sign) caught by GATE-MARROW-04", nc = [] }
derivation = "docs/derivations/marrow.md"
label = "DESIGN"
due = "M1"
printed = ""
slug = ""
"#;
    write_scratch_tree(
        &ws,
        &gates_toml,
        None,
        "schema = \"frob.gauntlet.counterexamples/1\"\n",
        ka_toml,
        None,
        None,
    );

    let out = seed_tree(&ws, None).expect("seed KA-244");
    assert_eq!(out.controls.len(), 1);
    let ctrl = &out.controls[0];
    assert!(ctrl.gate.iter().any(|g| g == "GATE-MARROW-01"));
    assert!(ctrl.gate.iter().any(|g| g == "GATE-MARROW-04"));
}

#[test]
fn fact_entry_obligation_until_rerun() {
    let ws = scratch_dir("fact_rerun");
    let gates_toml = minimal_gates_toml(&["GATE-SAFE-01"]);

    // 1. FACT entry without `rerun` field -> rejected `fact-without-rerun`.
    let missing_rerun = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "upstream defect"
case = "upstream returns 0 instead of 1"
numeric = true
plan_case = "numbers"
rule = "GATE-SAFE-01"
rule_ids = ["GATE-SAFE-01"]
defined_in = "§37"
label = "FACT (FrankenSim commit 483d09c6)"
control_kind = "mutation"
plant = "N37-CX:cx-384"
"#;
    let cxs_bad = Counterexamples::parse_str(missing_rerun, COUNTEREXAMPLES_PATH).expect("parse");
    let errs = validate(&cxs_bad, &CxValidationOptions::for_root(&ws))
        .expect_err("FACT without rerun must be rejected");
    assert!(
        errs.iter()
            .any(|e| e.entry == "CX-384" && e.reason == HarnessReason::FactWithoutRerun),
        "expected fact-without-rerun, got {errs:?}"
    );

    // 2. FACT entry with `rerun = false` -> obligation, makes no gate eligible.
    let fact_unrun = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "upstream defect"
case = "upstream returns 0 instead of 1"
numeric = true
plan_case = "numbers"
rule = "GATE-SAFE-01"
rule_ids = ["GATE-SAFE-01"]
defined_in = "§37"
label = "FACT (FrankenSim commit 483d09c6)"
rerun = false
rerun_receipt = ""
control_kind = "mutation"
plant = "N37-CX:cx-384"
"#;
    write_scratch_tree(
        &ws,
        &gates_toml,
        None,
        fact_unrun,
        "schema = \"frob.gauntlet.known-answers/1\"\n",
        None,
        None,
    );
    let r1 = seed_tree(&ws, None).expect("seed unrun FACT");
    let nc = r1
        .seed_map
        .get("CX-384", "N37-CX:cx-384")
        .expect("mapped")
        .to_owned();
    assert_eq!(r1.controls[0].state, ControlState::Obligation);

    let gate_doc = minimal_gates_with_controls(&[("GATE-SAFE-01", &[&nc], "not-run")]);
    let gates_reg = GateRegistry::parse_str(&gate_doc, GATES_PATH).expect("parse gate");
    let ctrls_reg = Controls::load(&ws).expect("load controls").0;
    let rep = check_registry(&gates_reg, &ctrls_reg);
    assert!(rep.not_eligible.iter().any(|n| n.gate_id == "GATE-SAFE-01"));

    // 3. With `rerun = true` and `rerun_receipt` -> runnable with the SAME NC number.
    let fact_rerun = fact_unrun
        .replace("rerun = false", "rerun = true")
        .replace(
            "rerun_receipt = \"\"",
            "rerun_receipt = \"blake3:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\"",
        );
    fs::write(ws.join(COUNTEREXAMPLES_PATH), fact_rerun.as_bytes()).expect("write rerun");
    let r2 = seed_tree(&ws, None).expect("seed reproduced FACT");
    assert_eq!(r2.controls.len(), 1);
    assert_eq!(r2.controls[0].id, nc, "NC number must be preserved");
    assert_eq!(r2.controls[0].state, ControlState::Runnable);
}

#[test]
fn pilot_entry_agrees_with_register() {
    let real_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf();
    let real_reg = load_register(&real_root).expect("load live pilots.toml");
    // The one-row copy omits every other chapter, so validate it against the live ledger
    // with filled and closed blocks downgraded to reserved (N39-CX fills CX-401..CX-427).
    let mut allocations = AllocationLedger::load(&real_root).expect("load live allocations.toml");
    for block in &mut allocations.blocks {
        if matches!(block.status, BlockStatus::Filled | BlockStatus::Closed) {
            block.status = BlockStatus::Reserved;
        }
    }
    let pt06_orig = real_reg
        .get("PILOT-PT-06")
        .expect("PILOT-PT-06 present in live register")
        .clone();
    let valid_receipt = pt06_orig
        .results
        .first()
        .expect("PILOT-PT-06 has recorded result")
        .receipt
        .clone();

    let cx_rerun_true = format!(
        r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "docking third gain alias"
case = "561 docking cells fail alias boundary"
numeric = true
plan_case = "numbers"
rule = "GATE-GAUNT-08"
rule_ids = ["GATE-GAUNT-08"]
defined_in = "§25"
label = "FACT (PILOT-PT-06)"
rerun = true
rerun_receipt = "{valid_receipt}"
control_kind = "planted-world"
plant = "N25-CX:cx-384"
"#
    );
    let cxs = Counterexamples::parse_str(&cx_rerun_true, COUNTEREXAMPLES_PATH).expect("parse");

    // 1. Record is `registered` (no results) + CX has `rerun = true` -> refused `rerun-disagrees-with-pilot`.
    let mut reg_registered = real_reg.clone();
    for p in &mut reg_registered.pilots {
        if p.id == "PILOT-PT-06" {
            p.status = frob_conformance::pilots::PilotStatus::Registered;
            p.results.clear();
        }
    }
    let errs_reg = validate(
        &cxs,
        &CxValidationOptions {
            allocations: Some(&allocations),
            ..CxValidationOptions::with_pilots(&real_root, &reg_registered)
        },
    )
    .expect_err("registered pilot + rerun=true must fail");
    assert!(
        errs_reg.iter().any(|e| {
            e.entry == "CX-384"
                && e.reason == HarnessReason::RerunDisagreesWithPilot
                && e.detail.contains("PILOT-PT-06")
        }),
        "expected rerun-disagrees-with-pilot naming PILOT-PT-06, got {errs_reg:?}"
    );

    // 2. Record is `reproduced` + matching `rerun_receipt` -> loads cleanly.
    let rep_ok = validate(
        &cxs,
        &CxValidationOptions {
            allocations: Some(&allocations),
            ..CxValidationOptions::with_pilots(&real_root, &real_reg)
        },
    )
    .expect("reproduced pilot + matching receipt must load");
    assert_eq!(rep_ok.runnable, vec!["CX-384".to_owned()]);

    // 3. Record is `differs` + CX has `rerun = true` -> refused `rerun-disagrees-with-pilot`.
    let mut reg_differs = real_reg;
    for p in &mut reg_differs.pilots {
        if p.id == "PILOT-PT-06" {
            p.status = frob_conformance::pilots::PilotStatus::Differs;
            for r in &mut p.results {
                r.verdict = frob_conformance::pilots::PilotStatus::Differs;
            }
        }
    }
    let errs_diff = validate(
        &cxs,
        &CxValidationOptions {
            allocations: Some(&allocations),
            ..CxValidationOptions::with_pilots(&real_root, &reg_differs)
        },
    )
    .expect_err("differs pilot + rerun=true must fail");
    assert!(
        errs_diff
            .iter()
            .any(|e| e.entry == "CX-384" && e.reason == HarnessReason::RerunDisagreesWithPilot),
        "expected rerun-disagrees-with-pilot on differs, got {errs_diff:?}"
    );
}

#[test]
fn seeded_fields_filled() {
    let ws = scratch_dir("seeded_fields_filled");
    let gates_toml = minimal_gates_toml(&["GATE-SYN-01"]);
    let gates = GateRegistry::parse_str(&gates_toml, GATES_PATH).expect("parse gates");
    let cx_toml = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "wrong subgroup composition"
case = "Sarrus 6R fails mobility 1"
numeric = true
plan_case = "numbers"
rule = "GATE-SYN-01"
rule_ids = ["GATE-SYN-01"]
defined_in = "§13"
label = "DESIGN"
control_kind = "mutation"
plant = "SPEC-C-01:cx-019"

[[cx]]
id = "CX-385"
shortcut = "doorway narrower than body"
case = "passage fails with collision 1"
numeric = true
plan_case = "numbers"
rule = "GATE-SYN-01"
rule_ids = ["GATE-SYN-01"]
defined_in = "§19"
label = "DESIGN"
control_kind = "planted-world"
plant = "N19-CX:cx-385"
slug = "syn-world-1"

[[cx]]
id = "CX-386"
shortcut = "word-only planted input without plant"
case = "stated in words only; audit fails"
numeric = false
plan_case = "words"
rule = "GATE-SYN-01"
rule_ids = ["GATE-SYN-01"]
defined_in = "§27"
label = "DESIGN"
control_kind = "planted-input"
plant = []
slug = "syn-word-only-1"
"#;
    write_scratch_tree(
        &ws,
        &gates_toml,
        None,
        cx_toml,
        "schema = \"frob.gauntlet.known-answers/1\"\n",
        None,
        None,
    );

    let out = seed_tree(&ws, None).expect("seed");
    assert_eq!(out.controls.len(), 3);

    let c1 = out
        .controls
        .iter()
        .find(|c| c.seed == "CX-384")
        .expect("CX-384");
    assert_eq!(c1.target, "SPEC-C-01:cx-019");
    assert_eq!(c1.defect, "wrong subgroup composition");
    assert_eq!(c1.expect, "Sarrus 6R fails mobility 1");
    assert_eq!(c1.feature.as_deref(), Some("cx-019"));
    assert_eq!(c1.fixture, None);

    let c2 = out
        .controls
        .iter()
        .find(|c| c.seed == "CX-385")
        .expect("CX-385");
    assert_eq!(c2.fixture.as_deref(), Some("cx-385"));
    assert_eq!(c2.feature, None);

    let c3 = out
        .controls
        .iter()
        .find(|c| c.seed == "CX-386")
        .expect("CX-386");
    assert_eq!(c3.state, ControlState::Obligation);
    assert_eq!(c3.target, "CX-386");
    assert_eq!(c3.fixture.as_deref(), Some("cx-386"));
    assert_eq!(c3.feature, None);

    // BD-025's validator must accept the entire seeded `controls.toml`.
    let raw = fs::read_to_string(ws.join(CONTROLS_PATH)).expect("read controls");
    load_and_validate(&raw, CONTROLS_PATH, None, &gates, &ws)
        .expect("BD-025 validate must accept seeded controls.toml");
}

#[test]
fn plant_list_one_control_per_plant() {
    let ws = scratch_dir("plant_list");
    let gates_toml = minimal_gates_toml(&["GATE-WS-01", "GATE-WS-02", "GATE-WS-03"]);
    let cx_toml = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "layer order and key sort shortcuts"
case = "three distinct workspace violations fail"
numeric = true
plan_case = "numbers"
rule = "Workspace contracts"
rule_ids = ["GATE-WS-01"]
defined_in = "§34"
label = "DESIGN"
control_kind = "planted-input"
plant = [
  { id = "N34-18:p1-input", kind = "planted-input", target = "frob-core::ws::check_a", defect = "defect a", expect = "check_a fails with 1", gates = ["GATE-WS-01"], fixture = "fixtures/ws_a.toml" },
  { id = "N34-18:p2-input", kind = "planted-input", target = "frob-core::ws::check_b", defect = "defect b", expect = "check_b fails with 2", gates = ["GATE-WS-02"], fixture = "fixtures/ws_b.toml" },
  { id = "N34-18:p3-mut", kind = "mutation", target = "frob-core::ws::writer", defect = "writer skips key sort", expect = "canonical hash mismatch fails", gates = ["GATE-WS-03"], feature = "writer-no-key-sort" }
]
"#;
    write_scratch_tree(
        &ws,
        &gates_toml,
        None,
        cx_toml,
        "schema = \"frob.gauntlet.known-answers/1\"\n",
        None,
        None,
    );

    let r1 = seed_tree(&ws, None).expect("seed 3-plant entry");
    assert_eq!(r1.controls.len(), 3);
    assert_eq!(r1.controls[0].target, "frob-core::ws::check_a");
    assert_eq!(r1.controls[0].gate, vec!["GATE-WS-01".to_owned()]);
    assert_eq!(r1.controls[1].target, "frob-core::ws::check_b");
    assert_eq!(r1.controls[1].gate, vec!["GATE-WS-02".to_owned()]);
    assert_eq!(r1.controls[2].kind, ControlKind::Mutation);
    assert_eq!(
        r1.controls[2].feature.as_deref(),
        Some("writer-no-key-sort")
    );
    assert_eq!(r1.controls[2].gate, vec!["GATE-WS-03".to_owned()]);

    // Re-seeding is a no-op.
    let r2 = seed_tree(&ws, None).expect("re-seed");
    assert!(r2.is_noop());

    // Appending a fourth plant appends exactly one control.
    let cx4 = cx_toml.replace(
        "feature = \"writer-no-key-sort\" }\n]",
        "feature = \"writer-no-key-sort\" },\n  { id = \"N34-18:p4-input\", kind = \"planted-input\", target = \"frob-core::ws::check_d\", defect = \"defect d\", expect = \"check_d fails with 4\", gates = [\"GATE-WS-01\"], fixture = \"fixtures/ws_d.toml\" }\n]",
    );
    fs::write(ws.join(COUNTEREXAMPLES_PATH), cx4.as_bytes()).expect("write 4 plants");
    let r3 = seed_tree(&ws, None).expect("seed 4-plant entry");
    assert_eq!(r3.controls.len(), 4);
    assert_eq!(r3.newly_allocated_controls.len(), 1);
}

#[test]
fn plant_string_short_form() {
    let ws_a = scratch_dir("short_form_str");
    let ws_b = scratch_dir("short_form_tbl");
    let gates_toml = minimal_gates_toml(&["GATE-MARROW-01"]);

    let make = |plant_line: &str| {
        format!(
            r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "transpose adjoint"
case = "adjoint fails with 1"
numeric = true
plan_case = "numbers"
rule = "GATE-MARROW-01"
rule_ids = ["GATE-MARROW-01"]
defined_in = "§13"
label = "DESIGN"
control_kind = "mutation"
{plant_line}
"#
        )
    };
    write_scratch_tree(
        &ws_a,
        &gates_toml,
        None,
        &make("plant = \"N13-18:M2\""),
        "schema = \"frob.gauntlet.known-answers/1\"\n",
        None,
        None,
    );
    write_scratch_tree(
        &ws_b,
        &gates_toml,
        None,
        &make("plant = [{ id = \"N13-18:M2\" }]"),
        "schema = \"frob.gauntlet.known-answers/1\"\n",
        None,
        None,
    );

    seed_tree(&ws_a, None).expect("seed string form");
    seed_tree(&ws_b, None).expect("seed table form");

    assert_eq!(
        fs::read(ws_a.join(CONTROLS_PATH)).expect("read a"),
        fs::read(ws_b.join(CONTROLS_PATH)).expect("read b"),
        "plant string short form and one-element table list must seed byte-identical controls"
    );
}

#[test]
fn entry_due_copied() {
    let ws = scratch_dir("entry_due_copied");
    let gates_toml = minimal_gates_toml(&["GATE-SYN-01"]);
    let cx_toml = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "deferred check"
case = "fails at 2"
numeric = true
plan_case = "numbers"
rule = "GATE-SYN-01"
rule_ids = ["GATE-SYN-01"]
defined_in = "§37"
label = "DESIGN"
control_kind = "mutation"
plant = [{ id = "N37-CX:p1" }, { id = "N37-CX:p2" }]
due = "M2"
"#;
    write_scratch_tree(
        &ws,
        &gates_toml,
        None,
        cx_toml,
        "schema = \"frob.gauntlet.known-answers/1\"\n",
        None,
        None,
    );
    let out = seed_tree(&ws, None).expect("seed due");
    assert_eq!(out.controls.len(), 2);
    for c in &out.controls {
        assert_eq!(c.due.as_deref(), Some("M2"));
    }
}

#[test]
fn due_moves_only_forward() {
    let ws = scratch_dir("due_moves_only_forward");
    let catalogue = |due: &str| {
        format!(
            r#"schema = "frob.gauntlet.counterexamples/1"
[[cx]]
id = "CX-384"
shortcut = "deferred check"
case = "fails at 2"
numeric = true
plan_case = "numbers"
rule = "GATE-SYN-01"
rule_ids = ["GATE-SYN-01"]
defined_in = "§37"
label = "DESIGN"
control_kind = "mutation"
plant = "N37-CX:p1"
due = "{due}"
"#
        )
    };
    write_scratch_tree(
        &ws,
        &minimal_gates_toml(&["GATE-SYN-01"]),
        None,
        &catalogue("M2"),
        "schema = \"frob.gauntlet.known-answers/1\"\n",
        None,
        None,
    );
    for (stated, expected) in [("M2", "M2"), ("M4", "M2"), ("M1", "M1"), ("M3", "M1")] {
        fs::write(ws.join(COUNTEREXAMPLES_PATH), catalogue(stated)).expect("write catalogue");
        let out = seed_tree(&ws, None).expect("seed");
        assert_eq!(out.controls.len(), 1);
        assert_eq!(out.controls[0].due.as_deref(), Some(expected), "{stated}");
    }
    assert!(seed_tree(&ws, None).expect("replay").is_noop());
}

#[test]
fn each_plant_has_its_own_defect() {
    for (text, expected) in [
        (
            "Mutation N13-18:M1 raises the normal component. Mutation N13-18:M2 reverses the sign.",
            [
                "Mutation N13-18:M1 raises the normal component.",
                "Mutation N13-18:M2 reverses the sign.",
            ],
        ),
        (
            "Elimination drops a term (plants N13-18:M1, N13-18:M2)",
            [
                "N13-18:M1: Elimination drops a term (plants N13-18:M1, N13-18:M2)",
                "N13-18:M2: Elimination drops a term (plants N13-18:M1, N13-18:M2)",
            ],
        ),
        (
            "friction disabled; a wrong coefficient (plant N13-18:M1, N13-18:M2)",
            [
                "N13-18:M1: friction disabled; a wrong coefficient (plant N13-18:M1, N13-18:M2)",
                "N13-18:M2: friction disabled; a wrong coefficient (plant N13-18:M1, N13-18:M2)",
            ],
        ),
        (
            "N13-18:M10 drops a term; N13-18:M1 reverses the sign",
            ["N13-18:M10 drops a term", "N13-18:M1 reverses the sign"],
        ),
    ] {
        let ws = scratch_dir("each_plant_has_its_own_defect");
        let ka = format!(
            r#"schema = "frob.gauntlet.known-answers/1"
[[ka]]
id = "KA-243"
section = "§13"
owner = "GATE-SYN-01"
fixture = "syn"
same_as = ""
case = "Two plants"
truth = {{ kind = "exact", value = 0 }}
tolerance = {{ kind = "exact" }}
tier = "G0"
sites = ["host"]
control = {{ text = "{text}", nc = [] }}
derivation = "docs/derivations/marrow.md"
label = "DESIGN"
due = "M1"
printed = ""
slug = ""
"#
        );
        write_scratch_tree(
            &ws,
            &minimal_gates_toml(&["GATE-SYN-01"]),
            None,
            "schema = \"frob.gauntlet.counterexamples/1\"\n",
            &ka,
            None,
            None,
        );
        let out = seed_tree(&ws, None).expect("seed two plants");
        let defects: Vec<_> = out.controls.iter().map(|c| c.defect.as_str()).collect();
        assert_eq!(defects, expected, "{text}");
        assert!(seed_tree(&ws, None).expect("replay").is_noop());
    }
}

#[test]
fn target_written_once() {
    let ws = scratch_dir("target_written_once");
    let gates_toml = minimal_gates_toml(&["GATE-SYN-01"]);

    // 1. Seed with placeholder target `N37-CX:p1`.
    let cx1 = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "wrong formula"
case = "fails with 1"
numeric = true
plan_case = "numbers"
rule = "GATE-SYN-01"
rule_ids = ["GATE-SYN-01"]
defined_in = "§37"
label = "DESIGN"
control_kind = "mutation"
plant = "N37-CX:p1"
"#;
    write_scratch_tree(
        &ws,
        &gates_toml,
        None,
        cx1,
        "schema = \"frob.gauntlet.known-answers/1\"\n",
        None,
        None,
    );
    let r1 = seed_tree(&ws, None).expect("seed 1");
    assert_eq!(r1.controls[0].target, "N37-CX:p1");

    // 2. Placeholder target becomes the planting bead's real code path on next seeding.
    let cx2 = cx1.replace(
        "plant = \"N37-CX:p1\"",
        "plant = [{ id = \"N37-CX:p1\", target = \"frob-safety::guard::check\" }]",
    );
    fs::write(ws.join(COUNTEREXAMPLES_PATH), cx2.as_bytes()).expect("write cx2");
    let r2 = seed_tree(&ws, None).expect("seed 2");
    assert_eq!(r2.controls[0].target, "frob-safety::guard::check");
    assert!(r2.findings.findings.is_empty());

    // 3. A second change of that concrete target is NOT applied and appears as `plant-changed`.
    let cx3 = cx2.replace("frob-safety::guard::check", "frob-safety::guard::other");
    fs::write(ws.join(COUNTEREXAMPLES_PATH), cx3.as_bytes()).expect("write cx3");
    let r3 = seed_tree(&ws, None).expect("seed 3");
    assert_eq!(
        r3.controls[0].target, "frob-safety::guard::check",
        "concrete target must never be overwritten"
    );
    assert!(
        r3.findings.findings.iter().any(|f| {
            f.entry == "CX-384"
                && f.plant == "N37-CX:p1"
                && f.reason == SeedFindingKind::PlantChanged
                && f.old_value.contains("frob-safety::guard::check")
                && f.new_value.contains("frob-safety::guard::other")
                && f.dispositions == vec!["restored".to_owned(), "new-plant".to_owned()]
        }),
        "expected plant-changed finding, got {:?}",
        r3.findings.findings
    );
}

#[test]
fn case_supplied_without_same_as() {
    let ws = scratch_dir("case_supplied_no_same_as");
    // Build complete Sensorium (200..215, 16) + Numerics (364..373, 10) chapters.
    let make_doc = |cx215_supplier: &str, cx371_numeric: bool| -> String {
        let mut out = String::from("schema = \"frob.gauntlet.counterexamples/1\"\n");
        for n in 200..=215 {
            let id = format!("CX-{n:03}");
            let (numeric, plan_case, sup, plant) = if n == 215 {
                (false, "words", cx215_supplier, "plant = \"N20-CX:cx-215\"")
            } else {
                (true, "numbers", "", "plant = \"N20-CX:p\"")
            };
            out.push_str(&format!(
                "\n[[cx]]\nid = \"{id}\"\nshortcut = \"sensorium {id}\"\ncase = \"case fails at {n}\"\nnumeric = {numeric}\nplan_case = \"{plan_case}\"\ncase_supplied_by = \"{sup}\"\nrule = \"GATE-SENS-01\"\nrule_ids = [\"GATE-SENS-01\"]\ndefined_in = \"§20\"\nlabel = \"DESIGN\"\ncontrol_kind = \"mutation\"\n{plant}\n"
            ));
        }
        for n in 364..=373 {
            let id = format!("CX-{n:03}");
            let numeric = if n == 371 { cx371_numeric } else { true };
            out.push_str(&format!(
                "\n[[cx]]\nid = \"{id}\"\nshortcut = \"numerics {id}\"\ncase = \"case fails at {n}\"\nnumeric = {numeric}\nplan_case = \"numbers\"\nrule = \"GATE-NUM-01\"\nrule_ids = [\"GATE-NUM-01\"]\ndefined_in = \"§35\"\nlabel = \"DESIGN\"\ncontrol_kind = \"mutation\"\nplant = \"N35-CX:cx-{n:03}\"\n"
            ));
        }
        out
    };

    // 1. Valid: CX-215 supplied by later numeric CX-371 with NO `same_as`.
    let good = Counterexamples::parse_str(&make_doc("CX-371", true), COUNTEREXAMPLES_PATH)
        .expect("parse good");
    let rep = validate(&good, &CxValidationOptions::for_root(&ws))
        .expect("CX-215 supplied by CX-371 without same_as must load");
    assert!(rep.runnable.iter().any(|id| id == "CX-215"));

    // 2. Invalid: naming an earlier entry (CX-200) -> `case-supplier-invalid`.
    let earlier = Counterexamples::parse_str(&make_doc("CX-200", true), COUNTEREXAMPLES_PATH)
        .expect("parse earlier");
    let errs_early = validate(&earlier, &CxValidationOptions::for_root(&ws))
        .expect_err("earlier case_supplied_by must fail");
    assert!(
        errs_early
            .iter()
            .any(|e| e.entry == "CX-215" && e.reason == HarnessReason::CaseSupplierInvalid)
    );

    // 3. Invalid: naming a later entry with `numeric = false` -> `case-supplier-invalid`.
    let non_num = Counterexamples::parse_str(&make_doc("CX-371", false), COUNTEREXAMPLES_PATH)
        .expect("parse non-numeric supplier");
    let errs_nn = validate(&non_num, &CxValidationOptions::for_root(&ws))
        .expect_err("non-numeric case_supplied_by must fail");
    assert!(
        errs_nn
            .iter()
            .any(|e| e.entry == "CX-215" && e.reason == HarnessReason::CaseSupplierInvalid)
    );
}

#[test]
fn same_as_count_plan_time_only() {
    let ws = scratch_dir("same_as_plan_time");
    let extra = r#"[[cx]]
id = "CX-385"
shortcut = "appended overlap with CX-002"
case = "appended case fails with 385"
numeric = true
plan_case = "numbers"
rule = "GATE-SYN-01"
rule_ids = ["GATE-SYN-01"]
defined_in = "§39"
same_as = "CX-002"
label = "DESIGN"
control_kind = "mutation"
plant = "N39-CX:late-overlap-1"
slug = "late-overlap-1"

[[cx]]
id = "CX-386"
shortcut = "second appended overlap"
case = "appended case fails with 386"
numeric = true
plan_case = "numbers"
rule = "GATE-SYN-01"
rule_ids = ["GATE-SYN-01"]
defined_in = "§41"
same_as = "CX-002"
label = "DESIGN"
control_kind = "mutation"
plant = "N41-CX:late-overlap-2"
slug = "late-overlap-2"
"#;
    let toml = build_complete_synthetic_catalogue(None, false, extra);
    let cxs = Counterexamples::parse_str(&toml, COUNTEREXAMPLES_PATH).expect("parse");
    let report = validate(&cxs, &CxValidationOptions::for_root(&ws))
        .expect("appended same_as entries must not disturb plan-time count of 13");
    assert_eq!(report.plan_time_count, 384);
    assert_eq!(report.plan_time_same_as_count, 13);
    assert_eq!(report.appended_count, 2);
    assert_eq!(report.appended_same_as_count, 2);
}

#[test]
fn thesis_five_fixtures_and_ka_510_known_answers() {
    let ws = scratch_dir("thesis_and_510");
    // Verify the 5 thesis fixtures resolve (CX-010, CX-011, CX-013, CX-015 runnable; CX-012 obligation).
    let toml = build_complete_synthetic_catalogue(None, false, "");
    let cxs = Counterexamples::parse_str(&toml, COUNTEREXAMPLES_PATH).expect("parse 384");
    let gates = GateRegistry::parse_str(&minimal_gates_toml(&["GATE-SYN-01"]), GATES_PATH)
        .expect("parse gates");
    let out = seed_in_memory(SeedInput {
        root: &ws,
        counterexamples: cxs,
        known_answers: KnownAnswers::default(),
        controls: Controls::default(),
        gates,
        rule_gates: RuleGates::default(),
        seed_map: SeedMap::default(),
        existing_findings: SeedFindings::default(),
        pilots: None,
    })
    .expect("seed 384");

    assert_eq!(THESIS_FIXTURES.len(), 5);
    for &(cx_id, _desc) in THESIS_FIXTURES {
        let ctrl = out
            .controls
            .iter()
            .find(|c| c.seed == cx_id)
            .unwrap_or_else(|| panic!("thesis fixture {cx_id} must resolve to a control"));
        if cx_id == "CX-012" {
            assert_eq!(ctrl.state, ControlState::Obligation);
        } else {
            assert_eq!(ctrl.state, ControlState::Runnable);
        }
    }

    // Verify known answer: 510 stated control cells in the 835-row Appendix M seed fixture.
    let real_root = workspace_root();
    let seed_bytes =
        fs::read(real_root.join(PLAN_TIME_SEED_FIXTURE_PATH)).expect("read plan_time_835.toml");
    let ka_835 = KnownAnswers::parse_bytes(&seed_bytes, PLAN_TIME_SEED_FIXTURE_PATH)
        .expect("parse plan_time_835.toml");
    assert_eq!(ka_835.all().len(), 835);
    let stated = ka_835
        .all()
        .iter()
        .filter(|r| !is_no_stated_control(&r.control))
        .count();
    assert_eq!(stated, PLAN_TIME_KA_STATED_CONTROL_COUNT);
    assert_eq!(stated, 510);

    // Also confirm unknown field in counterexamples.toml is rejected naming file and entry.
    let unknown_field = r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-384"
shortcut = "s"
case = "fails 1"
numeric = true
plan_case = "numbers"
rule = "r"
rule_ids = ["GATE-SYN-01"]
defined_in = "§37"
label = "DESIGN"
control_kind = "mutation"
plant = "N37-CX:p"
bogus_key = "nope"
"#;
    let err = Counterexamples::parse_str(unknown_field, COUNTEREXAMPLES_PATH)
        .expect_err("unknown field must fail");
    let msg = err.to_string();
    assert!(
        msg.contains("counterexamples.toml") && msg.contains("CX-384"),
        "got {msg}"
    );

    // Confirm live committed counterexamples.toml validates cleanly.
    let (live_cxs, _) = Counterexamples::load(&real_root).expect("load live counterexamples");
    let live_rep = validate_report(&live_cxs, &CxValidationOptions::for_root(&real_root));
    assert!(
        live_rep.is_ok(),
        "live counterexamples.toml validation failed: {:?}",
        live_rep.errors
    );
}

/// The comment and amendment lines of a registry file, sorted.
fn notes(path: &Path) -> Vec<String> {
    let text = fs::read_to_string(path).expect("read registry");
    let note = |l: &&str| l.starts_with('#') || l.starts_with("amendment = ");
    let mut out: Vec<String> = text.lines().filter(note).map(str::to_owned).collect();
    out.sort();
    out
}

#[test]
fn merge_rows_changes_only_the_changed_row() {
    let row = |id: &str, v: &str| (id.to_owned(), format!("[[r]]\nid = \"{id}\"\nv = {v}\n"));
    let old = "# head\nschema = \"s\"\n\n# above a\n[[r]]\nid = \"a\"\nv   =  1\n\n\
               [[r]]\n# in b\nid = \"b\"\n# why v\nv = 2\n# after b\n";
    let before = [row("a", "1"), row("b", "2")];
    let after = [row("a", "1"), row("b", "3"), row("c", "4")];
    assert_eq!(
        merge_rows(old, "[[r]]", &before, &after).as_deref(),
        Some(
            "# head\nschema = \"s\"\n\n# above a\n[[r]]\nid = \"a\"\nv   =  1\n\n\
             [[r]]\n# in b\nid = \"b\"\n# why v\nv = 3\n# after b\n\n\
             [[r]]\nid = \"c\"\nv = 4\n"
        )
    );
    assert_eq!(
        merge_rows(old, "[[r]]", &before, &before).as_deref(),
        Some(old)
    );
    // A file whose rows the parser counted differently is not rewritten.
    assert_eq!(merge_rows(old, "[[r]]", &before[..1], &after), None);
}

#[test]
fn seeded_controls_pass_bd025_loader() {
    let target_root = if env::var_os("FROB_SEED_ROOT")
        .or_else(|| env::var_os("FROB_CONFORMANCE_ROOT"))
        .is_some()
    {
        workspace_root()
    } else {
        // Clone the live repository's registries into an isolated scratch copy and seed twice.
        let src = workspace_root();
        let ws = scratch_dir("live_bd025_loader");
        for rel in [
            "franken-stack.lock",
            "Cargo.toml",
            GATES_PATH,
            RULE_GATES_PATH,
            COUNTEREXAMPLES_PATH,
            KNOWN_ANSWERS_PATH,
            CONTROLS_PATH,
            "crates/frob-conformance/registry/relations.toml",
            "crates/frob-conformance/registry/certifiers.toml",
            "crates/frob-conformance/registry/safety.toml",
            SEED_MAP_PATH,
            SEED_FINDINGS_PATH,
            "crates/frob-conformance/registry/pilots.toml",
            "crates/frob-conformance/registry/constructions.toml",
            "crates/frob-conformance/registry/bets.toml",
            "crates/frob-conformance/registry/obligations.toml",
            "registries/decisions.toml",
            "registries/refusals.toml",
            "registries/invariants.toml",
            "registries/risks.toml",
        ] {
            let from = src.join(rel);
            if from.is_file() {
                let to = ws.join(rel);
                if let Some(parent) = to.parent() {
                    fs::create_dir_all(parent).expect("mkdir");
                }
                fs::copy(&from, &to).expect("copy live registry");
            }
        }
        #[cfg(unix)]
        for dir_rel in ["docs", "receipts"] {
            let from = src.join(dir_rel);
            let to = ws.join(dir_rel);
            if from.is_dir() && !to.exists() {
                std::os::unix::fs::symlink(&from, &to).expect("symlink read-only support dir");
            }
        }
        let r1 = seed_tree(&ws, None).expect("seed live scratch pass 1");
        // N38b-28 assigns this boundary replacement to the M1 mechanism.
        // The linked Sensorium answer is due at M3 and must not delay it.
        let boundary = r1
            .controls
            .iter()
            .find(|c| c.id == "NC-0618")
            .expect("KA-489 disjointness mutation");
        assert_eq!(boundary.seed, "KA-489");
        assert_eq!(boundary.due.as_deref(), Some("M1"));
        for rel in [COUNTEREXAMPLES_PATH, KNOWN_ANSWERS_PATH, CONTROLS_PATH] {
            assert_eq!(
                notes(&ws.join(rel)),
                notes(&src.join(rel)),
                "seeding must keep the comments and amendments of {rel}"
            );
        }
        let r2 = seed_tree(&ws, None).expect("seed live scratch pass 2");
        assert!(
            r2.is_noop(),
            "second seeding pass on live scratch must be a no-op"
        );
        assert!(!r1.controls.is_empty());
        ws
    };

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf();
    let gates = GateRegistry::load(&target_root).expect("load gates.toml");
    let ctrl_raw =
        fs::read_to_string(target_root.join(CONTROLS_PATH)).expect("read seeded controls.toml");
    let validated = load_and_validate(&ctrl_raw, CONTROLS_PATH, None, &gates, &repo_root)
        .unwrap_or_else(|findings| {
            let rendered: Vec<String> = findings.iter().map(ToString::to_string).collect();
            panic!(
                "BD-025 loader rejected seeded controls.toml under {}:\n{}",
                target_root.display(),
                rendered.join("\n")
            );
        });
    assert!(
        !validated.all().is_empty(),
        "seeded controls.toml must contain controls"
    );
}

#[test]
fn scalar_ka_seeding_preserves_planted_numeric_observation_and_rejects_missing() {
    use frob_conformance::controls::load_and_validate_with_known_answers;

    let gates_toml = minimal_gates_toml(&["GATE-SYN-01"]);
    let cx_toml = "schema = \"frob.gauntlet.counterexamples/1\"\n";
    let ka_ok = "schema = \"frob.gauntlet.known-answers/1\"\n\n\
         [[ka]]\n\
         id = \"KA-587\"\n\
         section = \"§23\"\n\
         owner = \"GATE-SYN-01\"\n\
         fixture = \"cortex-shard\"\n\
         same_as = \"\"\n\
         case = \"global mean vs mean of shard means\"\n\
         truth = { kind = \"rational\", value = \"1/4\" }\n\
         tolerance = { kind = \"exact\" }\n\
         tier = \"G0\"\n\
         sites = [\"host\"]\n\
         control = { text = \"Mean of per-shard means gives 1/2 instead of 1/4 (N23a-19)\", nc = [] }\n\
         derivation = \"\"\n\
         label = \"DESIGN\"\n\
         due = \"M2\"\n\
         printed = \"\"\n\
         slug = \"\"\n";

    let ws_ok = scratch_dir("scalar_ka_ok");
    write_scratch_tree(&ws_ok, &gates_toml, None, cx_toml, ka_ok, None, None);
    let _ = seed_tree(&ws_ok, None).expect("seed scalar KA with explicit planted value");
    let gates = GateRegistry::load(&ws_ok).expect("load gates");
    let (ka_parsed, _) = KnownAnswers::load(&ws_ok).expect("load ka");
    let ctrl_raw = fs::read_to_string(ws_ok.join(CONTROLS_PATH)).expect("read controls");
    let validated = load_and_validate_with_known_answers(
        &ctrl_raw,
        CONTROLS_PATH,
        None,
        &gates,
        Some(&ka_parsed),
        &ws_ok,
    )
    .expect("seeded scalar KA control with planted 1/2 must pass BD-025 Rule 3");
    let seeded = validated
        .all()
        .iter()
        .find(|c| c.seed == "KA-587")
        .expect("seeded KA-587 control");
    assert!(
        seeded.expect.contains("1/2"),
        "expected seeded expect to preserve planted numeric value 1/2, got: {}",
        seeded.expect
    );

    // Negative control: scalar KA row whose control text states NO planted numeric observation
    // must still fail BD-025 Rule 3 (`CannotFail`) — seeder never fabricates a number.
    let ka_missing = ka_ok.replace(
        "Mean of per-shard means gives 1/2 instead of 1/4 (N23a-19)",
        "Mean of per-shard means disagrees with truth (N23a-19)",
    );
    let ws_bad = scratch_dir("scalar_ka_missing");
    write_scratch_tree(&ws_bad, &gates_toml, None, cx_toml, &ka_missing, None, None);
    let _ = seed_tree(&ws_bad, None).expect("seed scalar KA without planted number");
    let (ka_bad, _) = KnownAnswers::load(&ws_bad).expect("load bad ka");
    let bad_raw = fs::read_to_string(ws_bad.join(CONTROLS_PATH)).expect("read bad controls");
    let findings = load_and_validate_with_known_answers(
        &bad_raw,
        CONTROLS_PATH,
        None,
        &gates,
        Some(&ka_bad),
        &ws_bad,
    )
    .expect_err("scalar KA row without planted numeric observation must fail CannotFail");
    assert!(
        findings
            .iter()
            .any(|f| f.reason == ControlReason::CannotFail),
        "expected CannotFail, got: {findings:?}"
    );
}
