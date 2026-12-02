#![deny(unsafe_code)]

//! Conformance tests for the program goal register (`N00-22`, §6.1, `GOAL-01`..`GOAL-43`).

use std::fs;
use std::path::{Path, PathBuf};

use frob_conformance::goals::{
    GATES_REGISTRY_PATH, GOALS_REGISTRY_PATH, GatePartStatus, Goal, GoalRegister, GoalStatus,
    PARITY_CONCESSION_GOALS, Register, print, status, status_counts, validate_against_register,
    validate_bead_traceability, validate_bead_traceability_from_repo,
};
use frob_conformance::register::print::{GENERATED_VIEWS_PATH, parse_generated_registry};

fn workspace_root() -> PathBuf {
    if let Ok(override_root) = std::env::var("FROB_GOALS_ROOT")
        && !override_root.trim().is_empty()
    {
        return PathBuf::from(override_root);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("frob-conformance sits at crates/frob-conformance")
        .to_path_buf()
}

fn live_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("frob-conformance sits at crates/frob-conformance")
        .to_path_buf()
}

fn load_live_pair() -> (GoalRegister, Register) {
    let root = live_root();
    let goals = GoalRegister::from_path(&root.join(GOALS_REGISTRY_PATH))
        .expect("registries/goals.toml must load");
    let register = Register::from_path(&root.join(GATES_REGISTRY_PATH))
        .expect("registries/gates.toml must load");
    (goals, register)
}

#[test]
fn forty_three_goals() {
    let root = workspace_root();
    let goals_bytes = fs::read(root.join(GOALS_REGISTRY_PATH)).expect("read registries/goals.toml");
    let gates_bytes = fs::read(root.join(GATES_REGISTRY_PATH)).expect("read registries/gates.toml");

    let goals = GoalRegister::from_bytes(&goals_bytes).expect("goals.toml must parse cleanly");
    let register = Register::from_bytes(&gates_bytes).expect("gates.toml must parse cleanly");

    assert_eq!(goals.goals.len(), 43, "must have 43 goals GOAL-01..GOAL-43");
    for (idx, goal) in goals.goals.iter().enumerate() {
        let expected_id = format!("GOAL-{:02}", idx + 1);
        assert_eq!(
            goal.id, expected_id,
            "goals must be ordered GOAL-01..GOAL-43"
        );
    }

    let tiers = goals.tier_counts();
    assert_eq!(tiers.total, 43);
    assert_eq!(
        tiers.with_solid, 31,
        "31 goals must have a Solid tier in whole or in part"
    );
    assert_eq!(
        tiers.purely_frontier_or_moonshot, 12,
        "12 goals must be purely Frontier or Frontier-and-Moonshot"
    );
    let purely_fm: Vec<&str> = goals
        .goals
        .iter()
        .filter(|g| g.is_purely_frontier_or_moonshot())
        .map(|g| g.id.as_str())
        .collect();
    assert_eq!(
        purely_fm,
        vec![
            "GOAL-21", "GOAL-23", "GOAL-26", "GOAL-31", "GOAL-32", "GOAL-34", "GOAL-35", "GOAL-36",
            "GOAL-37", "GOAL-38", "GOAL-41", "GOAL-43",
        ]
    );

    if let Err(errs) = validate_against_register(&goals, &register, &root) {
        panic!("goal register traceability failed:\n{errs:#?}");
    }

    let bead_counts = validate_bead_traceability_from_repo(&goals, &root)
        .expect("every goal must be named by at least one open or closed bead");
    assert_eq!(bead_counts.len(), 43);

    // At M0 every goal is open.
    let counts = status_counts(&goals, &register);
    assert_eq!(counts.open, 43, "at M0 every goal must compute to open");
    assert_eq!(counts.met, 0);
    assert_eq!(counts.met_by_fallback, 0);
    assert_eq!(counts.withdrawn, 0);

    // README goal-status block must match generated output byte-for-byte.
    let readme = fs::read_to_string(root.join("README.md")).expect("read README.md");
    let (_, actual_block, _, _) =
        print::split_readme_goals_block(&readme).expect("README goals markers must exist");
    let expected_block = print::goal_table(&goals, &register);
    assert_eq!(
        actual_block, expected_block,
        "README.md goal-status block differs from goals::print::goal_table"
    );

    // Must be registered in N38b-20 generated.toml.
    let gen_bytes =
        fs::read(root.join(GENERATED_VIEWS_PATH)).expect("read registry/generated.toml");
    let gen_reg = parse_generated_registry(&gen_bytes).expect("parse generated.toml");
    let view = gen_reg
        .views
        .iter()
        .find(|v| v.id == "readme-goals-table")
        .expect("generated.toml must register readme-goals-table");
    assert_eq!(view.output, "README.md");
    assert_eq!(
        view.block_markers,
        vec!["<!-- goals:begin -->", "<!-- goals:end -->"]
    );
    assert_eq!(
        view.inputs,
        vec!["registries/goals.toml", "registries/gates.toml"]
    );
    assert_eq!(view.generator, "goals::print::goal_table");
    assert_eq!(view.xtask_generator, "goals-table");
    assert!(view.committed);
}

#[test]
fn goal_without_gate_fails() {
    let root = live_root();
    let raw = fs::read_to_string(root.join(GOALS_REGISTRY_PATH)).expect("read goals.toml");
    let mutated = raw.replacen("gates = [\"GATE-NEMESIS-04\"]", "gates = []", 1);
    assert_ne!(mutated, raw, "fixture mutation must target GOAL-27");

    let err = GoalRegister::from_bytes(mutated.as_bytes())
        .expect_err("goal with empty gates must fail to load");
    let rendered = err.to_string();
    assert!(
        rendered.contains("GOAL-27"),
        "error must name offending goal id GOAL-27, got: {rendered}"
    );

    // Also confirm validate_against_register catches an in-memory goal with no gates.
    let (mut goals, register) = load_live_pair();
    let g27 = goals
        .goals
        .iter_mut()
        .find(|g| g.id == "GOAL-27")
        .expect("GOAL-27");
    g27.gates.clear();
    let errs = validate_against_register(&goals, &register, &root)
        .expect_err("validate_against_register must reject empty gates");
    assert!(
        errs.iter().any(|e| e.to_string().contains("GOAL-27")),
        "errors must name GOAL-27: {errs:?}"
    );
}

#[test]
fn goal_gate_must_exist() {
    let root = live_root();
    let (mut goals, register) = load_live_pair();

    let g01 = goals
        .goals
        .iter_mut()
        .find(|g| g.id == "GOAL-01")
        .expect("GOAL-01");
    g01.gates.push("GATE-DOES-NOT-EXIST-99".to_owned());

    let errs = validate_against_register(&goals, &register, &root)
        .expect_err("non-existent gate must fail traceability");
    assert!(
        errs.iter().any(|e| {
            let s = e.to_string();
            s.contains("GOAL-01") && s.contains("GATE-DOES-NOT-EXIST-99")
        }),
        "error must name both GOAL-01 and GATE-DOES-NOT-EXIST-99: {errs:?}"
    );

    // A listed gate scheduled earlier than the goal's first_milestone must also fail.
    let (mut goals2, register2) = load_live_pair();
    let g07 = goals2
        .goals
        .iter_mut()
        .find(|g| g.id == "GOAL-07")
        .expect("GOAL-07");
    g07.first_milestone = "M3".to_owned();
    let ms_errs = validate_against_register(&goals2, &register2, &root)
        .expect_err("gate scheduled before goal first_milestone must fail");
    assert!(
        ms_errs.iter().any(|e| e.to_string().contains("GOAL-07")),
        "milestone error must name GOAL-07: {ms_errs:?}"
    );
}

#[test]
fn goal_without_bead_fails() {
    let (goals, _) = load_live_pair();

    // Build a synthetic tracker export covering every goal except GOAL-30.
    let mut lines = Vec::new();
    for g in &goals.goals {
        if g.id == "GOAL-30" {
            continue;
        }
        lines.push(format!(
            "{{\"id\":\"frob-syn-{0}\",\"status\":\"open\",\"plan_refs\":[\"{0}\"],\"description\":\"Implements {0}\"}}",
            g.id
        ));
    }
    let synthetic_jsonl = lines.join("\n");

    let errs = validate_bead_traceability(&goals, &synthetic_jsonl)
        .expect_err("synthetic tracker export missing GOAL-30 must fail");
    assert_eq!(
        errs.len(),
        1,
        "expected exactly 1 missing goal, got: {errs:?}"
    );
    assert!(
        errs[0].to_string().contains("GOAL-30"),
        "error must name GOAL-30, got: {}",
        errs[0]
    );
}

#[test]
fn status_met_requires_all_gates_pass() {
    let (goals, mut register) = load_live_pair();
    let g10 = goals.get("GOAL-10").expect("GOAL-10");
    assert_eq!(status(g10, &register), GoalStatus::Open);

    // Pass all but the last gate: must stay open.
    for gate_id in &g10.gates[..g10.gates.len() - 1] {
        assert!(register.set_latest_part_status(gate_id, GatePartStatus::Pass, None));
    }
    assert_eq!(
        status(g10, &register),
        GoalStatus::Open,
        "GOAL-10 must stay open when one gate has not passed"
    );

    // Pass the final gate: now met.
    let last = g10.gates.last().expect("last gate");
    assert!(register.set_latest_part_status(last, GatePartStatus::Pass, None));
    assert_eq!(status(g10, &register), GoalStatus::Met);
}

#[test]
fn status_met_by_fallback_names_kill_gate() {
    let (goals, mut register) = load_live_pair();
    let g23 = goals.get("GOAL-23").expect("GOAL-23");

    // GATE-CORTEX-11 killed by KILL-FAMILY, GATE-CORTEX-12 and -13 pass.
    assert!(register.set_latest_part_status(
        "GATE-CORTEX-11",
        GatePartStatus::Killed,
        Some("KILL-FAMILY"),
    ));
    assert!(register.set_latest_part_status("GATE-CORTEX-12", GatePartStatus::Pass, None));
    assert!(register.set_latest_part_status("GATE-CORTEX-13", GatePartStatus::Pass, None));

    let st = status(g23, &register);
    match &st {
        GoalStatus::MetByFallback {
            kill_gate,
            fallback,
        } => {
            assert_eq!(kill_gate, "KILL-FAMILY");
            assert!(
                fallback.contains("specialists with inheritance from the nearest parent"),
                "fallback must describe KILL-FAMILY's fallback, got: {fallback}"
            );
        }
        other => panic!("expected MetByFallback, got {other:?}"),
    }

    let rendered = print::goal_table(&goals, &register);
    let g23_line = rendered
        .lines()
        .find(|l| l.starts_with("| `GOAL-23` |"))
        .expect("GOAL-23 row in rendered table");
    assert!(
        g23_line.contains("met-by-fallback(`KILL-FAMILY`)"),
        "GOAL-23 row must show met-by-fallback(`KILL-FAMILY`): {g23_line}"
    );
    assert!(
        g23_line.contains("specialists with inheritance from the nearest parent"),
        "GOAL-23 row must print under the fallback's name: {g23_line}"
    );
}

#[test]
fn status_killed_and_not_run_stays_open() {
    let (goals, mut register) = load_live_pair();
    let g23 = goals.get("GOAL-23").expect("GOAL-23");

    // GATE-CORTEX-11 killed by KILL-FAMILY, GATE-CORTEX-12 pass, GATE-CORTEX-13 not-run.
    assert!(register.set_latest_part_status(
        "GATE-CORTEX-11",
        GatePartStatus::Killed,
        Some("KILL-FAMILY"),
    ));
    assert!(register.set_latest_part_status("GATE-CORTEX-12", GatePartStatus::Pass, None));
    assert!(register.set_latest_part_status("GATE-CORTEX-13", GatePartStatus::NotRun, None));

    assert_eq!(
        status(g23, &register),
        GoalStatus::Open,
        "goal with one killed gate and one not-run gate must stay open"
    );

    let rendered = print::goal_table(&goals, &register);
    let g23_line = rendered
        .lines()
        .find(|l| l.starts_with("| `GOAL-23` |"))
        .expect("GOAL-23 row in rendered table");
    assert!(
        g23_line.contains("| open |"),
        "GOAL-23 row with a not-run gate must print open: {g23_line}"
    );
}

#[test]
fn superseded_gate_read_through() {
    let (goals, mut register) = load_live_pair();
    let g11 = goals.get("GOAL-11").expect("GOAL-11");
    assert_eq!(g11.gates, vec!["GATE-CHRON-03"]);

    // Supersede GATE-CHRON-03 by GATE-CHRON-04 (which is initially not-run -> Open).
    assert!(register.set_latest_part_status(
        "GATE-CHRON-03",
        GatePartStatus::Superseded,
        Some("superseded by GATE-CHRON-04"),
    ));
    assert_eq!(status(g11, &register), GoalStatus::Open);

    // Passing the successor gate GATE-CHRON-04 makes GOAL-11 Met via read-through.
    assert!(register.set_latest_part_status("GATE-CHRON-04", GatePartStatus::Pass, None));
    assert_eq!(status(g11, &register), GoalStatus::Met);

    // Cycle in superseded links must terminate safely as Open.
    assert!(register.set_latest_part_status(
        "GATE-CHRON-04",
        GatePartStatus::Superseded,
        Some("superseded by GATE-CHRON-03"),
    ));
    assert_eq!(status(g11, &register), GoalStatus::Open);
}

#[test]
fn withdrawn_by_missing_adr_fails() {
    let root = live_root();
    let (mut goals, register) = load_live_pair();

    let missing_adr = "docs/adr/ADR-NONEXISTENT-GOAL-WITHDRAWAL.md";
    let g42 = goals
        .goals
        .iter_mut()
        .find(|g| g.id == "GOAL-42")
        .expect("GOAL-42");
    g42.withdrawn_by = Some(missing_adr.to_owned());

    let errs = validate_against_register(&goals, &register, &root)
        .expect_err("withdrawn_by pointing to missing ADR must fail");
    assert!(
        errs.iter().any(|e| {
            let s = e.to_string();
            s.contains("GOAL-42") && s.contains(missing_adr)
        }),
        "error must name GOAL-42 and missing ADR path: {errs:?}"
    );

    // An existing ADR path under docs/adr/ passes validation and produces Withdrawn status.
    let existing_adr = "docs/adr/spark-routes-not-taken.md";
    assert!(root.join(existing_adr).is_file(), "fixture ADR must exist");
    let g42_ok = Goal {
        withdrawn_by: Some(existing_adr.to_owned()),
        ..goals.get("GOAL-42").expect("GOAL-42").clone()
    };
    let mut goals_ok = goals.clone();
    if let Some(slot) = goals_ok.goals.iter_mut().find(|g| g.id == "GOAL-42") {
        *slot = g42_ok.clone();
    }
    validate_against_register(&goals_ok, &register, &root)
        .expect("withdrawn_by pointing to existing ADR must pass validation");
    assert_eq!(
        status(&g42_ok, &register),
        GoalStatus::Withdrawn {
            adr: existing_adr.to_owned()
        }
    );
}

#[test]
fn frontier_goal_without_kill_reader_fails() {
    let root = live_root();
    let (goals, mut register) = load_live_pair();

    // Remove all kill rows reading GATE-SPARK-13 (GOAL-41's sole gate).
    register.remove_kill_readers_for("GATE-SPARK-13");

    let errs = validate_against_register(&goals, &register, &root)
        .expect_err("Frontier goal GOAL-41 without a kill reader must fail");
    assert!(
        errs.iter().any(|e| e.to_string().contains("GOAL-41")),
        "error must name GOAL-41: {errs:?}"
    );
}

#[test]
fn parity_concession_kept_in_rendering() {
    let (goals, register) = load_live_pair();
    let rendered = print::goal_table(&goals, &register);

    if let Err(errs) = print::check_parity_concessions(&rendered, &goals, &register) {
        panic!("parity concessions missing from goal_table rendering: {errs:?}");
    }

    // Confirm GOAL-12 specifically keeps its concession verbatim.
    let g12_line = rendered
        .lines()
        .find(|l| l.starts_with("| `GOAL-12` |"))
        .expect("GOAL-12 line");
    assert!(
        g12_line.contains(
            "This is parity with the best incumbent actuator models and is not claimed as new"
        ),
        "GOAL-12 rendering must preserve its parity concession: {g12_line}"
    );

    // Stripping GOAL-12's parity concession must be caught by check_parity_concessions.
    let stripped = rendered.replace(PARITY_CONCESSION_GOALS[2].1, "New actuator modeling");
    let errs = print::check_parity_concessions(&stripped, &goals, &register)
        .expect_err("stripped GOAL-12 parity concession must fail guard");
    assert!(
        errs.iter().any(|e| e.contains("GOAL-12")),
        "guard failure must name GOAL-12: {errs:?}"
    );
}

#[test]
fn hand_typed_status_field_rejected() {
    let root = live_root();
    let raw = fs::read_to_string(root.join(GOALS_REGISTRY_PATH)).expect("read goals.toml");
    let mutated = raw.replacen(
        "first_milestone = \"M1\"\n",
        "first_milestone = \"M1\"\nstatus = \"met\"\n",
        1,
    );
    assert_ne!(mutated, raw, "fixture mutation must add status field");

    let err = GoalRegister::from_bytes(mutated.as_bytes())
        .expect_err("hand-typed status field in goals.toml must fail as unknown field");
    let msg = err.to_string();
    assert!(
        msg.contains("status") || msg.contains("unknown"),
        "error must flag unknown field `status`, got: {msg}"
    );
}
