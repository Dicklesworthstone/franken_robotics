//! Exercise the real allocator and runner together. A narrow registry
//! refresh must use the same NCs as a seed of the entire catalogue.

use frob_conformance::{
    alloc::{ALLOCATIONS_PATH, AllocationLedger, RegistryKind, issue_pending, validate_ledger},
    control_runner::{
        ControlEval, ControlRunnerConfig, evaluate_control_default, expect_matches,
        mutation::{
            MutationRoute, crate_uses_planted, inspect_cargo_args, is_compile_time_feature_defect,
            resolve_mutation_route,
        },
    },
    controls::{CONTROLS_PATH, serialize_controls_file},
    counterexamples::{RuleGates, SeedFindings, SeedInput, SeedMap, seed_in_memory},
    gates_v0::GateRegistry,
    known_answers::{KNOWN_ANSWERS_PATH, format_registry_toml},
    pilots::load_register,
    tiers::Milestone,
};
use frob_core::testkit::registry::{
    ControlKind, ControlState, Controls, Counterexamples, KnownAnswers,
};
use std::{collections::BTreeSet, io::Write as _, path::Path};

// Mirror N13-KA's issue_pending, without mutating the workspace or
// assigning any NCs to the still provisional turn-counter rows by hand.
fn complete_ka_input(root: &Path) -> KnownAnswers {
    let known = KnownAnswers::load(root).unwrap().0;
    let mut allocations = AllocationLedger::load(root).unwrap();
    validate_ledger(&allocations, ALLOCATIONS_PATH).unwrap();
    if !allocations
        .blocks
        .iter()
        .any(|b| b.registry == RegistryKind::Ka && b.owner == "N13-KA" && b.is_pending())
    {
        return known;
    }
    issue_pending(&mut allocations, ALLOCATIONS_PATH).unwrap();
    let blocks = allocations.issued_blocks_for_owner(RegistryKind::Ka, "N13-KA");
    assert_eq!(blocks.len(), 1);
    let block = blocks[0];
    assert_eq!(block.tags, ["turn-A", "turn-B", "turn-C", "turn-D"]);
    let mut rows = known.all().to_vec();
    for (i, slug) in block.tags.iter().enumerate() {
        let row = rows.iter_mut().find(|r| r.slug == *slug).unwrap();
        assert!(row.id.is_empty());
        row.id = RegistryKind::Ka.format_id(block.first.unwrap() + i as u64);
        row.slug.clear();
    }
    KnownAnswers::parse_str(&format_registry_toml(&rows), KNOWN_ANSWERS_PATH).unwrap()
}

// Full catalogue rows, including the aliases that share an executable
// mutation. Neither the allocation nor its order comes from this list.
const BINDINGS: &[(&str, &str, &str)] = &[
    ("CX-021", "SPEC-C-03:cx-021", "frob-conformance"),
    ("CX-022", "SPEC-C-03:cx-022", "frob-conformance"),
    ("CX-032", "SPEC-C-09:cx-032", "frob-algebra"),
    ("CX-034", "SPEC-C-10:cx-034", "frob-gait"),
    ("CX-035", "SPEC-C-10:cx-035", "frob-gait"),
    ("KA-043", "SPEC-C-03:ka-043", "frob-algebra"),
    ("KA-044", "SPEC-C-03:ka-044", "frob-algebra"),
    ("KA-045", "SPEC-C-03:ka-045", "frob-algebra"),
    ("KA-046", "SPEC-C-03:ka-046", "frob-algebra"),
    ("KA-066", "SPEC-C-09:ka-066", "frob-algebra"),
    ("KA-067", "SPEC-C-09:ka-067", "frob-conformance"),
    ("KA-068", "SPEC-C-09:ka-068", "frob-algebra"),
    ("KA-069", "SPEC-C-09:ka-069", "frob-algebra"),
    ("KA-070", "SPEC-C-09:ka-070", "frob-algebra"),
    ("KA-071", "SPEC-C-09:ka-071", "frob-algebra"),
    ("KA-072", "SPEC-C-10:ka-072", "frob-gait"),
    ("KA-073", "SPEC-C-10:ka-073", "frob-gait"),
    ("KA-077", "N10a-11:ka-077", "frob-design"),
    ("KA-079", "N10a-11:ka-079", "frob-design"),
    ("KA-080", "N10a-11:ka-080", "frob-design"),
    ("CX-122", "N13-14:cx-122", "frob-conformance"),
    ("KA-251", "N13-14:cx-122", "frob-conformance"),
    ("KA-249", "N13-18:M8", "frob-conformance"),
    ("KA-258", "N13-18:M8", "frob-conformance"),
];

// The allocator can repair an omitted row in memory. Check the published
// inputs separately so the calibration below can still print a repair.
#[test]
fn published_geometry_bindings_are_complete() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let map = SeedMap::load(&root).unwrap().0;
    let controls = Controls::load(&root).unwrap().0;
    let answers = KnownAnswers::load(&root).unwrap().0;
    let gates = GateRegistry::load(&root).unwrap();
    let mut ids = BTreeSet::new();
    for &(seed, plant, _) in BINDINGS {
        let id = map
            .get(seed, plant)
            .unwrap_or_else(|| panic!("missing seed mapping for {seed} / {plant}"));
        let ctrl = controls
            .get(id)
            .unwrap_or_else(|| panic!("{seed} / {plant} refers to missing {id}"));
        assert_eq!(ctrl.state, ControlState::Runnable, "{seed} / {id}");
        assert_eq!(ctrl.target, plant, "{seed} / {id}");
        assert!(!ctrl.gate.is_empty(), "{id} has no gate");
        for name in &ctrl.gate {
            let gate = gates.get(name).unwrap_or_else(|| panic!("missing {name}"));
            assert!(gate.controls.contains(&ctrl.id), "{name} omits {id}");
        }
        if seed.starts_with("KA-") {
            assert_eq!(answers.get(seed).unwrap().control.nc, [id], "{seed}");
        }
        ids.insert(id);
    }
    assert_eq!(ids.len(), 22, "two pairs of seeds share their controls");
    let normality = controls.get("NC-2882").unwrap();
    assert_eq!(normality.target, "SPEC-C-10:skip-normality");
    assert_eq!(normality.state, ControlState::Runnable);
    assert!(
        gates
            .get("GATE-ATEL-02")
            .unwrap()
            .controls
            .contains(&normality.id)
    );
    let route = resolve_mutation_route(&root, normality, "GATE-ATEL-02", "g1_known_answers", false)
        .unwrap();
    assert!(
        matches!(route, MutationRoute::LawSuite { test_target, test_name: Some(name), .. }
        if test_target == "laws_c10" && name == "s1_enumeration_complete")
    );
}

#[test]
fn calibrated_controls() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let pilots = load_register(&root).unwrap();
    let input = SeedInput {
        root: &root,
        counterexamples: Counterexamples::load(&root).unwrap().0,
        known_answers: complete_ka_input(&root),
        controls: Controls::load(&root).unwrap().0,
        gates: GateRegistry::load(&root).unwrap(),
        rule_gates: RuleGates::load(&root).unwrap().0,
        seed_map: SeedMap::load(&root).unwrap().0,
        existing_findings: SeedFindings::load(&root).unwrap().0,
        pilots: Some(&pilots),
    };
    let full = seed_in_memory(input.clone()).unwrap();
    let mut ids = BTreeSet::new();
    let mut map = input.seed_map.clone();
    for &(seed, plant, owner) in BINDINGS {
        let id = full
            .seed_map
            .get(seed, plant)
            .unwrap_or_else(|| panic!("unbound {seed}"));
        let ctrl = full.controls.iter().find(|c| c.id == id).unwrap();
        assert_eq!(ctrl.state, ControlState::Runnable);
        assert_eq!(ctrl.target, plant);
        assert!(!ctrl.gate.is_empty());
        if matches!(seed, "CX-021" | "CX-022") {
            assert_eq!(ctrl.kind, ControlKind::PlantedDesign);
            let config = ControlRunnerConfig::new(root.clone(), Milestone::M1);
            for gate in &ctrl.gate {
                let outcome = evaluate_control_default(ctrl, gate, &config);
                let ControlEval::Failed { observed } = outcome else {
                    panic!("{seed} not caught: {outcome:?}")
                };
                assert!(
                    expect_matches(&ctrl.expect, &observed),
                    "{seed}: {observed}"
                );
                assert_eq!(ctrl.expect, observed, "{seed} exact quantities");
            }
            if let Some(shipped) = input.controls.get(id) {
                assert_eq!(shipped, ctrl)
            }
            map.insert(seed, plant, id);
            ids.insert(id);
            continue;
        }
        assert_eq!(ctrl.kind, ControlKind::Mutation);
        let suffix = plant.split_once(':').unwrap().1;
        assert_eq!(
            ctrl.feature.as_deref().unwrap(),
            format!("{owner}/{suffix}")
        );
        for gate in &ctrl.gate {
            let tier = match seed {
                "KA-077" | "KA-080" => "g1_known_answers",
                _ => "g3_metamorphic",
            };
            let route = resolve_mutation_route(&root, ctrl, gate, tier, false).unwrap();
            let args = inspect_cargo_args(&root, &route, false);
            let runtime_planted = crate_uses_planted(&root, owner)
                && !is_compile_time_feature_defect(&root, owner, suffix);
            let (expected, target) = if owner == "frob-gait" {
                assert!(runtime_planted);
                let MutationRoute::LawSuite {
                    test_name: Some(test),
                    ..
                } = &route
                else {
                    panic!("unfiltered gait mutation {plant}");
                };
                assert!(args.windows(2).any(|a| a == ["--", test.as_str()]));
                ("planted".to_owned(), "laws_c10")
            } else if owner == "frob-design" {
                let MutationRoute::LawSuite {
                    test_name: Some(test),
                    ..
                } = &route
                else {
                    panic!("unfiltered budget mutation {plant}");
                };
                assert!(args.windows(2).any(|a| a == ["--", test.as_str()]));
                (
                    if runtime_planted {
                        "planted".to_owned()
                    } else {
                        suffix.to_owned()
                    },
                    "laws_c12_budget",
                )
            } else if owner == "frob-algebra" {
                assert!(matches!(route, MutationRoute::LawSuite { .. }));
                (
                    if runtime_planted {
                        "planted".to_owned()
                    } else {
                        suffix.to_owned()
                    },
                    if plant.starts_with("SPEC-C-03:") {
                        "laws_c03"
                    } else {
                        "laws_c09"
                    },
                )
            } else {
                assert!(
                    matches!(&route, MutationRoute::WorkspaceTier { gate_filter, .. } if gate_filter == "GATE-MARROW-02")
                );
                (
                    if runtime_planted {
                        "planted".to_owned()
                    } else {
                        format!("gauntlet-mutations,{suffix}")
                    },
                    "g1_known_answers",
                )
            };
            assert!(
                args.windows(2).any(|a| a == ["--features", &expected]),
                "{args:?}"
            );
            assert!(args.windows(2).any(|a| a == ["--test", target]));
        }
        if seed.starts_with("KA-") {
            let answer = full.known_answers.iter().find(|r| r.id == seed).unwrap();
            assert_eq!(answer.control.nc, [id]);
        }
        if let Some(shipped) = input.controls.get(id) {
            assert_eq!(shipped, ctrl);
        }
        map.insert(seed, plant, id);
        ids.insert(id);
    }
    assert_eq!(ids.len(), 22);
    for entry in input.seed_map.all() {
        assert_eq!(map.get(&entry.seed, &entry.plant), Some(entry.nc.as_str()));
    }

    let controls = full
        .controls
        .iter()
        .filter(|c| ids.contains(c.id.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    let answers = full
        .known_answers
        .iter()
        .filter(|r| BINDINGS.iter().any(|(seed, ..)| *seed == r.id))
        .cloned()
        .collect::<Vec<_>>();
    let mut merged = input.controls.all().to_vec();
    merged.extend(
        controls
            .iter()
            .filter(|c| input.controls.get(&c.id).is_none())
            .cloned(),
    );
    let mut ka = input.known_answers.all().to_vec();
    for row in &answers {
        *ka.iter_mut().find(|r| r.id == row.id).unwrap() = row.clone();
    }
    // Exercise the actual subset reload. This must not allocate a second
    // control for any of the selected plants, even when a CX owns the row.
    let replay = seed_in_memory(SeedInput {
        controls: Controls::parse_str(&serialize_controls_file(&merged), CONTROLS_PATH).unwrap(),
        known_answers: KnownAnswers::parse_str(&format_registry_toml(&ka), KNOWN_ANSWERS_PATH)
            .unwrap(),
        seed_map: map.clone(),
        ..input
    })
    .unwrap();
    for c in &controls {
        assert_eq!(replay.controls.iter().find(|r| r.id == c.id), Some(c));
        assert!(!replay.newly_allocated_controls.contains(&c.id));
    }
    for &(seed, plant, _) in BINDINGS {
        assert_eq!(replay.seed_map.get(seed, plant), map.get(seed, plant));
    }

    // Owner-formatted rows for a scoped refresh. This test is read-only.
    let mut log = std::io::stdout().lock();
    for (name, bytes) in [
        ("controls", serialize_controls_file(&controls)),
        ("known_answers", format_registry_toml(&answers)),
        ("seed_map", map.to_canonical_toml()),
    ] {
        let digest = frob_core::id::hash_blob(bytes.as_bytes()).to_hex();
        writeln!(
            log,
            "geometry_seed {name} bytes={} blake3={digest}",
            bytes.len()
        )
        .unwrap();
        for line in bytes.lines() {
            writeln!(log, "geometry_toml {name} {line}").unwrap();
        }
    }
}
