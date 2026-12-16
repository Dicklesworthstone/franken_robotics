#![deny(unsafe_code)]
//! N12-CX. Exercise the seeder and the offline certificate auditor together.
use frob_conformance::{
    alloc::ALLOCATIONS_PATH,
    catalogue,
    compendium::{
        d6,
        rat::{r, ri},
    },
    control_runner::{
        ControlEval, ControlRunnerConfig, ControlStatus, evaluate_control_default, expect_matches,
        history::load_history, mutation, run_controls_for_gate_default,
    },
    controls::serialize_controls_file,
    counterexamples::{
        CxValidationOptions, JoinOptions, RULE_GATES_PATH, SEED_FINDINGS_PATH, SEED_MAP_PATH,
        SeedOutput, join_tree, seed_tree, validate,
    },
    gates_v0::GATES_PATH,
    pilots::load_register,
    review_log::load_bead_statuses,
    tiers::Milestone,
};
use frob_core::{
    registry::toml::{self, Value},
    testkit::registry::{
        CONTROLS_PATH, COUNTEREXAMPLES_PATH, Control, Controls, Counterexamples,
        KNOWN_ANSWERS_PATH, PlanCase, RELATIONS_PATH,
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::OnceLock,
};

const FIXTURE: &str = "fixtures/gauntlet/lemma_shortcuts.toml";
const MUTANTS: &str = "crates/frob-cert/tests/golden/mutants";
const SIZES: [usize; 10] = [2, 1, 4, 1, 1, 1, 1, 1, 1, 2];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}
fn log(line: impl std::fmt::Display) {
    writeln!(io::stdout().lock(), "{line}").unwrap();
}
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::var_os("FROB_CX_SCRATCH")
        .map_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")), PathBuf::from)
        .join(format!(
            "lemma-{name}-{}-{}",
            std::process::id(),
            std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
        ));
    fs::create_dir_all(&dir).unwrap();
    dir
}
fn seed_copy() -> (PathBuf, SeedOutput) {
    let ws = root();
    let dir = scratch("seed");
    for path in [
        ALLOCATIONS_PATH,
        COUNTEREXAMPLES_PATH,
        CONTROLS_PATH,
        KNOWN_ANSWERS_PATH,
        RELATIONS_PATH,
        GATES_PATH,
        RULE_GATES_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        "registries/risks.toml",
        "registries/certifiers.toml",
        "registries/safety.toml",
        "crates/frob-conformance/registry/certifiers.toml",
        "crates/frob-conformance/registry/safety.toml",
    ] {
        if ws.join(path).is_file() {
            fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
            fs::copy(ws.join(path), dir.join(path)).unwrap();
        }
    }
    let pilots = load_register(&ws).unwrap();
    let first = seed_tree(&dir, Some(&pilots)).unwrap();
    let bytes = fs::read(dir.join(CONTROLS_PATH)).unwrap();
    let second = seed_tree(&dir, Some(&pilots)).unwrap();
    assert!(second.is_noop());
    assert_eq!(first.seed_map, second.seed_map);
    assert_eq!(bytes, fs::read(dir.join(CONTROLS_PATH)).unwrap());
    let report = join_tree(&dir, JoinOptions::default()).unwrap();
    assert!(
        report.is_ok(),
        "{COUNTEREXAMPLES_PATH} {:?}",
        report.first_failure()
    );
    (dir, second)
}
fn bindings() -> &'static [Control] {
    static BINDS: OnceLock<Vec<Control>> = OnceLock::new();
    BINDS.get_or_init(|| {
        let (_, out) = seed_copy();
        let rows = Counterexamples::load(&root()).unwrap().0;
        let mut controls = Vec::new();
        for (offset, count) in SIZES.iter().enumerate() {
            let id = format!("CX-{}", 106 + offset);
            let row = rows.get(&id);
            assert!(row.is_some(), "{COUNTEREXAMPLES_PATH}: {id}");
            let row = row.unwrap();
            assert_eq!(row.plant.len(), *count, "{id}");
            let gate = if matches!(offset, 3 | 6 | 7 | 9) {
                "GATE-LEMMA-06"
            } else {
                "GATE-LEMMA-03"
            };
            for plant in &row.plant {
                let nc = out.seed_map.get(&id, &plant.id);
                assert!(
                    nc.is_some(),
                    "{COUNTEREXAMPLES_PATH}: {id} {} unresolved {gate}",
                    plant.id
                );
                let nc = nc.unwrap();
                let ctrl = out.controls.iter().find(|c| c.id == nc).unwrap();
                assert_eq!(ctrl.seed, id);
                assert_eq!(ctrl.kind, plant.kind.unwrap_or(row.control_kind));
                assert_eq!(
                    ctrl.target,
                    plant.target.as_ref().unwrap_or(&plant.id).as_str()
                );
                assert_eq!(
                    ctrl.expect,
                    plant.expect.as_ref().unwrap_or(&row.case).as_str()
                );
                assert_eq!(ctrl.due, row.due);
                assert!(ctrl.gate.iter().any(|g| g == gate), "{id} {gate} {nc}");
                controls.push(ctrl.clone());
            }
        }
        controls
    })
}
fn owners() -> &'static BTreeMap<String, String> {
    static STATUS: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    STATUS.get_or_init(|| load_bead_statuses(&root()).unwrap())
}

#[test]
fn lemma_rows_106_to_115_present() -> Result<(), String> {
    let ws = root();
    let rows = Counterexamples::load(&ws).unwrap().0;
    let report = validate(&rows, &CxValidationOptions::for_root(&ws)).unwrap();
    let chapter = report.chapters.iter().find(|c| c.bead == "N12-CX").unwrap();
    assert_eq!(
        (chapter.expected, chapter.present, chapter.pending),
        (10, 10, false)
    );
    for n in 106..=115 {
        let id = format!("CX-{n}");
        let row = rows
            .get(&id)
            .ok_or_else(|| format!("{COUNTEREXAMPLES_PATH}: {id}"))?;
        assert!(
            row.numeric && row.plan_case == PlanCase::Numbers && row.case_supplied_by.is_empty()
        );
        assert_eq!(row.label, "DESIGN");
        assert!(row.defined_in.contains("§12.") && !row.rule_ids.is_empty());
        assert!(!row.shortcut.is_empty() && !row.case.is_empty() && !row.rule.is_empty());
    }
    assert_eq!(
        catalogue::print(&fs::read(ws.join(COUNTEREXAMPLES_PATH)).unwrap()).unwrap(),
        fs::read_to_string(ws.join(catalogue::COUNTEREXAMPLES_PRINTOUT_PATH)).unwrap()
    );
    Ok(())
}

#[test]
fn each_row_has_control() {
    let ws = root();
    let controls = bindings();
    assert_eq!(
        controls
            .iter()
            .map(|c| &c.id)
            .collect::<BTreeSet<_>>()
            .len(),
        15
    );
    let mutant = controls.iter().find(|c| c.feature.is_some()).unwrap();
    assert_eq!(mutant.seed, "CX-106");
    let route =
        mutation::resolve_mutation_route(&ws, mutant, &mutant.gate[0], "g0_laws", false).unwrap();
    mutation::check_manifest_declares_feature(&ws, "frob-cert", "shortcut-accept-on-hashes")
        .unwrap();
    let args = mutation::inspect_cargo_args(&ws, &route, false);
    assert!(
        args.ends_with(
            &[
                "-p",
                "frob-cert",
                "--features",
                "gauntlet-mutations,shortcut-accept-on-hashes",
                "--test",
                "schema",
                "--",
                "--exact",
                "unknown_kind_consistent_hashes_rejects"
            ]
            .map(String::from)
        ),
        "{args:?}"
    );
    assert!(expect_matches(
        &mutant.expect,
        &format!("failed\n{}\n", mutant.expect)
    ));
    assert!(!expect_matches(
        &mutant.expect,
        "expected Reject(kind.unknown, FROB-REF-823), got Unsupported"
    ));
}

#[test]
fn auditor_must_reject_the_exact_rule_and_field() -> Result<(), String> {
    let mut cfg = ControlRunnerConfig::new(root(), Milestone::M1);
    cfg.evidence_dir = None;
    let specimens: Vec<_> = bindings()
        .iter()
        .filter(|c| c.fixture.as_deref() == Some(FIXTURE))
        .collect();
    assert_eq!(specimens.len(), 7);
    for ctrl in &specimens {
        let result = evaluate_control_default(ctrl, &ctrl.gate[0], &cfg);
        let ControlEval::Failed { observed } = result else {
            return Err(format!("{}: {result:?}", ctrl.target));
        };
        assert_eq!(observed, ctrl.expect, "{}", ctrl.target);
        assert!(expect_matches(&ctrl.expect, &observed));
        assert!(!expect_matches(&ctrl.expect, &format!("{observed} extra")));
        // Exercise the production plantability checks and verdict classification too.
        let run = |c: &Control| {
            let one = Controls::parse_str(
                &serialize_controls_file(std::slice::from_ref(c)),
                CONTROLS_PATH,
            )
            .unwrap();
            let report = run_controls_for_gate_default(&c.gate[0], true, &one, &cfg);
            assert_eq!(report.lines.len(), 1);
            report.lines[0].status
        };
        assert_eq!(run(ctrl), ControlStatus::Caught);
        let mut other = (*ctrl).clone();
        other.expect.push_str(" wrong-field");
        assert_eq!(run(&other), ControlStatus::CaughtUnexpected);
        other.seed = "CX-999".into();
        assert!(
            matches!(evaluate_control_default(&other,&other.gate[0],&cfg),ControlEval::Stale{detail} if detail.contains("mismatched"))
        );
    }
    let dir = scratch("duplicate");
    fs::create_dir_all(dir.join(FIXTURE).parent().unwrap()).unwrap();
    fs::write(
        dir.join(FIXTURE),
        fs::read_to_string(root().join(FIXTURE)).unwrap().repeat(2),
    )
    .unwrap();
    let cfg = ControlRunnerConfig::new(dir, Milestone::M1);
    let first = specimens[0];
    assert!(
        matches!(evaluate_control_default(first,&first.gate[0],&cfg),ControlEval::Stale{detail} if detail.contains("duplicate"))
    );
    Ok(())
}

#[test]
fn planted_shortcut_fails_control() {
    let ws = root();
    let history = load_history(&ws).unwrap();
    let live = Controls::load(&ws).unwrap().0;
    let rows = Counterexamples::load(&ws).unwrap().0;
    let mut pending = BTreeSet::new();
    for n in 106..=115 {
        let id = format!("CX-{n}");
        let mut results = Vec::new();
        for ctrl in bindings().iter().filter(|c| c.seed == id) {
            let recorded = live.get(&ctrl.id).is_some_and(|old| {
                old.seed == ctrl.seed
                    && old.target == ctrl.target
                    && old.kind == ctrl.kind
                    && old.feature == ctrl.feature
                    && old.fixture == ctrl.fixture
                    && old.expect == ctrl.expect
            });
            let missing = ctrl.fixture.as_ref().is_some_and(|f| !ws.join(f).is_file());
            let state = if missing {
                let plant = rows
                    .get(&id)
                    .unwrap()
                    .plant
                    .iter()
                    .find(|p| p.target.as_ref().unwrap_or(&p.id) == &ctrl.target)
                    .unwrap();
                let (owner, _) = plant.id.split_once(':').unwrap();
                assert_ne!(
                    owners().get(owner).map(String::as_str),
                    Some("closed"),
                    "{id} missing {}",
                    ctrl.target
                );
                pending.insert(n);
                format!("stale pending: {owner} {}", ctrl.due.as_deref().unwrap())
            } else {
                "runnable".to_owned()
            };
            for gate in &ctrl.gate {
                let latest = history
                    .iter()
                    .rev()
                    .find(|h| recorded && h.id == ctrl.id && &h.gate == gate)
                    .map_or("never run", |h| h.outcome.as_str());
                assert!(
                    !matches!(latest, "missed" | "caught-unexpected"),
                    "{id} {} {gate} {latest}",
                    ctrl.id
                );
                results.push(format!(
                    "{} {} {gate} {state} latest={latest}",
                    ctrl.id, ctrl.target
                ));
            }
        }
        if n == 109 && owners().get("N12-17").is_none_or(|s| s != "closed") {
            pending.insert(n);
            results.push("energy budget pending: N12-17 M4".into());
        }
        assert!(!results.is_empty(), "{id}");
        log(format_args!("LEMMA_ROW {id} {}", results.join(" | ")));
    }
    log(format_args!(
        "LEMMA_COUNTS entries={} controls={} pending={}",
        SIZES.len(),
        bindings().len(),
        pending.len()
    ));
}

#[test]
fn cross_refs_have_mutants() -> Result<(), String> {
    // A mention in a description alone does not count. Replay the corresponding file.
    let dir = root().join(MUTANTS);
    let manifest = toml::parse(&fs::read(dir.join("expected.toml")).unwrap()).unwrap();
    let corpus = manifest.get("mutant").and_then(Value::as_array).unwrap();
    for (id, owner, milestone) in [
        ("CX-037", "N12-05", "M1"),
        ("CX-045", "N12-05", "M1"),
        ("CX-075", "N12-07", "M1"),
        ("CX-077", "N12-03", "M0"),
        ("CX-096", "N12-17", "M4"),
        ("CX-097", "N12-17", "M4"),
        ("CX-109", "N12-17", "M4"),
    ] {
        let mut found = false;
        for entry in corpus {
            let Value::Table(row) = &entry.value else {
                return Err(format!("invalid mutant in {MUTANTS}"));
            };
            let field = |name: &str| row.get(name).and_then(Value::as_str).unwrap();
            let desc = field("description");
            if !desc
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                .any(|s| s == id)
                || (id == "CX-109" && !desc.to_ascii_lowercase().contains("energy"))
            {
                continue;
            }
            let bytes = fs::read(dir.join(field("file"))).unwrap();
            let frob_cert::Verdict::Reject {
                rule,
                path,
                refusal,
                ..
            } = frob_cert::audit_bytes(&bytes).verdict
            else {
                return Err(format!("{id} {} expected reject", field("file")));
            };
            assert_eq!(
                (rule, path.as_str(), refusal.unwrap_or("")),
                (field("rule"), field("path"), field("refusal")),
                "{id}"
            );
            log(format_args!("LEMMA_CROSS {id} {} {rule}", field("file")));
            found = true;
        }
        if !found {
            assert!(
                id != "CX-077" && owners().get(owner).is_none_or(|s| s != "closed"),
                "{id}: missing {owner} mutant in {MUTANTS}"
            );
            log(format_args!(
                "LEMMA_CROSS {id} pending: {owner} {milestone}"
            ));
        }
    }
    Ok(())
}

#[test]
fn removed_control_fails_check() {
    let (dir, mut out) = seed_copy();
    let plant = "N12-34:reject-query.prefix";
    let nc = out.seed_map.get("CX-107", plant).unwrap();
    let before = out.controls.len();
    out.controls.retain(|c| c.id != nc);
    assert_eq!(out.controls.len() + 1, before);
    fs::write(
        dir.join(CONTROLS_PATH),
        serialize_controls_file(&out.controls),
    )
    .unwrap();
    let report = join_tree(&dir, JoinOptions::default()).unwrap();
    assert!(!report.is_ok());
    let finding = report
        .findings
        .iter()
        .find(|f| {
            f.record == format!("CX-107:{plant}")
                && f.detail.contains("missing control")
                && f.detail.contains(nc)
        })
        .unwrap();
    log(format_args!("LEMMA_REJECT removed-control {finding}"));
}

#[test]
fn cx_108_swapped_ports_moment() {
    let forces = [160, 130, 110, 0];
    let moment = |[a, b, c, d]: [i64; 4]| {
        (
            a + b + c + d,
            r(a + b - c - d, 3),
            r(3 * (a - b + c - d), 14),
        )
    };
    let (total, px, py) = moment(forces);
    assert_eq!(total, 400);
    assert_eq!((&px, &py), (&ri(60), &ri(30)));
    assert_eq!((&py, &(&ri(0) - &px)), (&ri(30), &ri(-60)));
    let mut swapped = forces;
    swapped.swap(1, 2);
    let (weight, wrong, _) = moment(swapped);
    assert_eq!(weight, total);
    assert_eq!(wrong, r(140, 3));
    assert_ne!(wrong, px);
    assert!(forces.iter().any(|f| *f < 1));
    let (a, b) = (r(1, 3), r(3, 14));
    assert_eq!(
        d6::stance_minimum_half_width(&a, &px, &py, &ri(160)),
        Some(b.clone())
    );
    assert_eq!(d6::stance_foot1_min_force(&a, &b, &px, &py), ri(160));
    assert!(d6::stance_foot1_min_force(&a, &r(1, 5), &px, &py) > ri(160));
    assert_eq!(
        d6::stance_passive_equal_springs(&a, &b, &ri(total), &px, &py)[0],
        ri(180)
    );
}

#[test]
fn cx_111_f32_reassociation() {
    let [a, b, c] = std::hint::black_box([1.0e8_f32, -1.0e8, 1.0]);
    assert_eq!(((a + b) + c).to_bits(), 1_f32.to_bits());
    assert_eq!((a + (b + c)).to_bits(), 0_f32.to_bits());
    let x = std::hint::black_box(16_777_216_f32);
    assert_eq!(((x + c) - x).to_bits(), 0_f32.to_bits());
    let exact = ri(1 << 24);
    assert_eq!(&(&exact + &ri(1)) - &exact, ri(1));
}

#[test]
fn cx_113_articulated_drift_changes_area() {
    // q' = q + hp/(1+q), p' = p. The lower row of the Jacobian is (0,1).
    let (q, p, h) = (ri(0), ri(1), r(1, 4));
    let mass = &ri(1) + &q;
    let determinant = &ri(1) - &(&(&h * &p) / &(&mass * &mass));
    assert_eq!(determinant, r(3, 4));
    assert_ne!(determinant, ri(1));
}

#[test]
fn cx_114_docking_bound_at_three_quarters() {
    let mut q = d6::DockingQuery {
        u_max: r(3, 4),
        eps: r(1, 4),
        gains: vec![ri(1), ri(2)],
        packet_on_time: true,
        pos_tol: ri(0),
        require_v2_nonneg: false,
    };
    assert!(d6::docking_query_feasible(&q));
    q.packet_on_time = false;
    assert!(!d6::docking_query_feasible(&q));
    q.packet_on_time = true;
    let p = &(&q.u_max + &r(1, 2)) / &ri(2);
    q.eps = &p / &ri(2);
    assert_eq!(q.eps, r(5, 16));
    assert_eq!(&p + &q.eps, r(15, 16));
    assert_eq!(&(&ri(2) * &p) - &q.eps, r(15, 16));
    assert!(!d6::docking_query_feasible(&q));
}
