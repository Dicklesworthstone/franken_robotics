#![deny(unsafe_code)]
//! N13-CX. Exercise the allocator, seeder and gate-control runner on isolated copies.
#[path = "../../frob-lie/tests/support/c02.rs"]
pub mod c02;
#[path = "support/cx_marrow.rs"]
pub mod marrow;

use frob_conformance::{
    alloc::{ALLOCATIONS_PATH, validate_provisional_tags},
    catalogue,
    control_runner::{
        ControlRunnerConfig, ControlStatus, history::load_history, run_controls_for_gate_default,
    },
    controls::{is_placeholder_target, kind_str, serialize_controls_file},
    counterexamples::{
        JoinOptions, RULE_GATES_PATH, SEED_FINDINGS_PATH, SEED_MAP_PATH, join_tree, seed_tree,
        serialize_counterexamples_file,
    },
    gates_v0::GATES_PATH,
    pilots::load_register,
    tiers::Milestone,
};
use frob_core::testkit::registry::{
    CONTROLS_PATH, COUNTEREXAMPLES_PATH, Control, Controls, KNOWN_ANSWERS_PATH, RELATIONS_PATH,
};
use frob_lie::Se3;
use marrow::{Chapter, GATES, PLANTS, chapter};
use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn workspace(c: &Chapter) -> PathBuf {
    let src = root();
    let base = std::env::var_os("FROB_CX_SCRATCH")
        .map_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")), PathBuf::from);
    fs::create_dir_all(&base).unwrap();
    let dir = base.join(format!(
        "marrow-{}-{}",
        std::process::id(),
        std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    for rel in [
        GATES_PATH,
        RULE_GATES_PATH,
        CONTROLS_PATH,
        KNOWN_ANSWERS_PATH,
        RELATIONS_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        "registries/risks.toml",
        "registries/certifiers.toml",
        "registries/safety.toml",
        "crates/frob-conformance/registry/certifiers.toml",
        "crates/frob-conformance/registry/safety.toml",
    ] {
        if !src.join(rel).is_file() {
            continue;
        }
        fs::create_dir_all(dir.join(rel).parent().unwrap()).unwrap();
        fs::copy(src.join(rel), dir.join(rel)).unwrap();
    }
    fs::write(dir.join(ALLOCATIONS_PATH), c.ledger.to_canonical_toml()).unwrap();
    fs::write(
        dir.join(COUNTEREXAMPLES_PATH),
        serialize_counterexamples_file(c.rows.all()),
    )
    .unwrap();
    dir
}

fn seeded() -> Vec<Control> {
    let c = chapter(&root(), false).unwrap();
    let dir = workspace(&c);
    let pilots = load_register(&root()).unwrap();
    let first = seed_tree(&dir, Some(&pilots)).unwrap();
    let bytes = fs::read(dir.join(CONTROLS_PATH)).unwrap();
    let out = seed_tree(&dir, Some(&pilots)).unwrap();
    assert!(out.is_noop());
    assert_eq!(bytes, fs::read(dir.join(CONTROLS_PATH)).unwrap());
    let join = join_tree(&dir, JoinOptions::default()).unwrap();
    assert!(
        join.is_ok(),
        "{COUNTEREXAMPLES_PATH} {:?}",
        join.first_failure()
    );
    let mut slice = Vec::new();
    for (i, id) in c.ids.iter().enumerate() {
        let matches: Vec<_> = out
            .controls
            .iter()
            .filter(|ctrl| &ctrl.seed == id)
            .collect();
        assert_eq!(matches.len(), 1, "{COUNTEREXAMPLES_PATH}: {id}");
        let ctrl = matches[0];
        assert_eq!(first.seed_map.get(id, PLANTS[i]), Some(ctrl.id.as_str()));
        assert_eq!(out.seed_map.get(id, PLANTS[i]), Some(ctrl.id.as_str()));
        let row = c.rows.get(id).unwrap();
        assert_eq!(ctrl.kind, row.control_kind);
        assert_eq!(ctrl.expect, row.case);
        assert_eq!(ctrl.defect, row.shortcut);
        assert_eq!(ctrl.due, row.due);
        assert_eq!(
            ctrl.gate,
            GATES[i]
                .iter()
                .map(|n| format!("GATE-MARROW-{n:02}"))
                .collect::<Vec<_>>()
        );
        if let Some(f) = &ctrl.fixture {
            assert_eq!(Some(f), row.plant[0].fixture.as_ref());
            frob_conformance::control_runner::verify_synthetic_fixture(&root(), f).unwrap();
        } else {
            // A known answer that shares the plant may name the feature with its crate.
            let feature = ctrl.feature.as_deref().and_then(|f| f.rsplit('/').next());
            assert_eq!(feature, PLANTS[i].split_once(':').map(|p| p.1));
        }
        slice.push(ctrl.clone());
    }
    slice
}

#[test]
fn cx_registry_marrow_complete() {
    assert_eq!(seeded().len(), 10);
    let raw = fs::read(root().join(COUNTEREXAMPLES_PATH)).unwrap();
    assert_eq!(
        catalogue::print(&raw).unwrap(),
        fs::read_to_string(root().join(catalogue::COUNTEREXAMPLES_PRINTOUT_PATH)).unwrap()
    );
}

#[test]
fn cx_entries_have_kind_and_plant() {
    let c = chapter(&root(), false).unwrap();
    for (i, id) in c.ids.iter().enumerate() {
        let row = c.rows.get(id).unwrap();
        assert_eq!(row.plant[0].id, PLANTS[i]);
        assert!(!matches!(
            row.plant[0].id.as_str(),
            "N13-18:M3" | "N13-18:M4"
        ));
    }
    // A different layer using one map for both twists and wrenches is already
    // caught at M0. That coverage cannot wait for the M1 sign mutation.
    use c02::Maps;
    let controls = Controls::load(&root()).unwrap().0;
    let early = controls.get("NC-0455").unwrap();
    assert_eq!(early.due.as_deref(), Some("M0"));
    assert_eq!(early.gate, ["GATE-MARROW-01"]);
    assert_eq!(early.seed, "CX-020");
    assert!(c02::power(Se3::motion, Se3::load));
    assert!(!c02::power(Se3::motion, c02::wrong_map));
}

#[test]
fn cx_marrow_numbers() {
    marrow::numbers(&root()).unwrap();
}

// Materialize the named block in an E2E scratch copy only. The live issuer
// and its operator remain responsible for committing the resulting mapping.
#[test]
#[ignore = "registry_n13_cx.sh only, requires a fresh scratch registry"]
fn preview_issued_chapter() {
    let c = chapter(&root(), false).unwrap();
    let tree = PathBuf::from(std::env::var_os("FROB_SEED_ROOT").unwrap())
        .canonicalize()
        .unwrap();
    assert_ne!(tree, root());
    for rel in [ALLOCATIONS_PATH, COUNTEREXAMPLES_PATH] {
        let p = tree.join(rel);
        assert_eq!(p.canonicalize().unwrap(), p);
        assert_eq!(fs::read(&p).unwrap(), fs::read(root().join(rel)).unwrap());
    }
    if c.pending {
        fs::write(tree.join(ALLOCATIONS_PATH), c.ledger.to_canonical_toml()).unwrap();
        fs::write(
            tree.join(COUNTEREXAMPLES_PATH),
            serialize_counterexamples_file(c.rows.all()),
        )
        .unwrap();
    }
    assert_eq!(chapter(&tree, true).unwrap().ids, c.ids);
    writeln!(
        io::stdout().lock(),
        "MARROW_PREVIEW {} pending={}",
        c.ids[9],
        c.pending
    )
    .unwrap();
}

#[test]
fn cx_blind_fixture_documented() {
    marrow::free_body().unwrap();
    let c = chapter(&root(), false).unwrap();
    let text = &c.rows.get("CX-116").unwrap().case;
    assert!(
        text.contains("energy check stays green")
            && text.contains("ω·π̇=0")
            && text.contains("(0,0,2)")
    );
}

#[test]
fn cx_late_slug_mapped() {
    let ws = root();
    let c = chapter(&ws, false).unwrap();
    if c.pending {
        assert!(matches!(chapter(&ws,true),Err(e) if e.contains("provisional-tag-past-due")));
    }
    if marrow::exit_required(&ws).unwrap() {
        chapter(&ws, true).unwrap();
        validate_provisional_tags(&ws, &c.ledger, "M1", &[]).unwrap();
    }
    let dir = workspace(&c);
    let mapped = fs::read_to_string(dir.join(COUNTEREXAMPLES_PATH)).unwrap();
    assert!(mapped.contains(&format!("id = \"{}\"", c.ids[9])));
    assert!(!mapped.contains("id = \"turn-count-is-state\""));
    // Other registries keep their own due tags in this copy; none may be a counterexample's.
    let late = validate_provisional_tags(&dir, &c.ledger, "M1", &[]).err();
    assert!(
        !late
            .iter()
            .flatten()
            .any(|t| t.file == COUNTEREXAMPLES_PATH),
        "{late:?}"
    );
    let bad = mapped.replace(
        &format!("id = \"{}\"", c.ids[9]),
        "id = \"turn-count-is-state\"",
    );
    fs::write(dir.join(COUNTEREXAMPLES_PATH), bad).unwrap();
    assert!(frob_core::testkit::registry::Counterexamples::load(&dir).is_err());
    writeln!(io::stdout().lock(), "MARROW_REJECT unresolved-slug").unwrap();
}

#[test]
fn cx_controls_fire() {
    let ws = root();
    let history = load_history(&ws).unwrap();
    let live = Controls::load(&ws).unwrap().0;
    let mut caught = 0;
    let mut missed = 0;
    let mut never = 0;
    let mut pending = 0;
    for (i, ctrl) in seeded().iter().enumerate() {
        // A prospective NC number must never inherit observations from an
        // unrelated live seed. Only established bindings have history.
        let recorded = live.get(&ctrl.id).filter(|old| {
            old.seed == ctrl.seed && old.target == ctrl.target && old.gate == ctrl.gate
        });
        let seen: Vec<_> = history
            .iter()
            .filter(|h| recorded.is_some() && h.id == ctrl.id && ctrl.gate.contains(&h.gate))
            .collect();
        let last = seen
            .iter()
            .rev()
            .find(|h| h.outcome == "caught")
            .map_or("never", |h| h.receipt.as_str());
        if seen.is_empty() {
            never += 1;
        } else if ctrl.gate.iter().all(|g| {
            seen.iter()
                .rev()
                .find(|h| &h.gate == g)
                .is_some_and(|h| h.outcome == "caught")
        }) {
            caught += 1;
        } else {
            missed += 1;
        }
        // A plant named only by its Bead waits, unless its feature names the crate that builds it.
        let waiting = is_placeholder_target(&ctrl.target)
            && !ctrl.feature.as_deref().is_some_and(|f| f.contains('/'));
        pending += usize::from(waiting);
        let milestone = Milestone::parse(marrow::DUE[i]).unwrap();
        let mut config = ControlRunnerConfig::new(ws.clone(), milestone);
        config.evidence_dir = None;
        let single = Controls::parse_str(
            &serialize_controls_file(std::slice::from_ref(ctrl)),
            CONTROLS_PATH,
        )
        .unwrap();
        for gate in &ctrl.gate {
            let report = run_controls_for_gate_default(gate, true, &single, &config);
            assert_eq!(report.lines.len(), 1);
            use frob_core::testkit::{GateOutcome, NotEligibleReason};
            let line = &report.lines[0];
            if waiting {
                assert_eq!(line.status, ControlStatus::Stale, "{gate} {line:?}");
                assert!(matches!(
                    report.gate_line.outcome(),
                    GateOutcome::NotEligible(NotEligibleReason::StaleControl(id)) if id == &ctrl.id
                ));
            } else {
                assert_eq!(line.status, ControlStatus::Caught, "{gate} {line:?}");
                assert_eq!(*report.gate_line.outcome(), GateOutcome::Pass);
            }
        }
        writeln!(
            io::stdout().lock(),
            "MARROW_ROW {} {} {} {} {} last_caught={} pending={waiting}",
            ctrl.seed,
            ctrl.id,
            kind_str(ctrl.kind),
            PLANTS[i],
            ctrl.gate.join(","),
            last
        )
        .unwrap();
    }
    assert_eq!(caught + missed + never, 10);
    writeln!(io::stdout().lock(),"MARROW_COUNTS entries=9+1 controls=10 caught={caught} missed={missed} never={never} pending={pending}").unwrap();
}
