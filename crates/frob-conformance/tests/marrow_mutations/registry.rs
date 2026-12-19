//! N38b-05 owns every registry write. Evaluate that seeder on the real
//! entries, compare the existing bindings if present, and label any
//! uncommitted projection distinctly in the campaign transcript.

use super::{MUTATIONS, fixtures};
use frob_conformance::{
    alloc::{ALLOCATIONS_PATH, AllocationLedger, RegistryKind, issue_pending, validate_ledger},
    controls::serialize_controls_file,
    counterexamples::{RuleGates, SeedFindings, SeedInput, SeedMap, SeedOutput, seed_in_memory},
    gates_v0::GateRegistry,
    known_answers::{KNOWN_ANSWERS_PATH, format_registry_toml},
    pilots::load_register,
};
use frob_core::testkit::registry::{ControlKind, Controls, Counterexamples, KnownAnswers};
use frob_lie::{Quat, Se3, Se3Ops, So3, Twist, Vec3};
use std::{collections::BTreeSet, io::Write as _, path::Path};

const M0: &str = "BD-010:ad-inverse";
const PAIRING: &str = "frob-lie::tests::laws_c02::s2_pairing_invariant";

// CX-020 names the planted defect, its existing C-02 test and its feature
// separately. The seeder preserves NC-0455's executable target. Require
// the concrete registration and verify the plant-to-NC map below.
fn plant(target: &str) -> &str {
    if target == PAIRING {
        "N13-18:M2"
    } else {
        target
    }
}
const SEEDS: [&[&str]; 8] = [
    &["CX-098", "CX-116"],
    &["CX-020"],
    &["KA-243"],
    &["CX-100"],
    &["KA-244"],
    &["KA-247"],
    &["CX-102"],
    &["KA-249"],
];

// Alongside the Marrow rows, N11-KA owns the motion and mirror examples.
const BINDINGS: &[(&str, &[(usize, &str)])] = &[
    // The pre-existing C-02 witness and KA-242 share NC-0455. Exercise
    // both the original power pairing and its full matrix identity.
    ("KA-041", &[(2, "coadjoint_power")]),
    ("KA-191", &[(1, "world_velocity")]),
    ("KA-192", &[(1, "coad_pair")]),
    ("KA-195", &[(4, "sagittal_yaw")]),
    ("KA-196", &[(4, "mirror_power")]),
    ("KA-200", &[(7, "curvature_so3")]),
    ("KA-229", &[(1, "free_body_rate")]),
    ("KA-239", &[]),
    ("KA-242", &[(2, "inverse_transpose")]),
    ("KA-243", &[(1, "coad_pair"), (3, "frame_inverse")]),
    ("KA-244", &[(3, "frame_power"), (5, "watts31")]),
    ("KA-245", &[(1, "spatial_rate")]),
    ("KA-247", &[(6, "bch_mixed")]),
    ("KA-248", &[(4, "mirrored_revolute")]),
    ("KA-249", &[(8, "C3-trace")]),
    ("KA-254", &[(7, "curvature_so3")]),
    (
        "KA-256",
        &[
            (2, "coadjoint_host"),
            (5, "twist_host"),
            (6, "bracket_host"),
        ],
    ),
    ("KA-258", &[(8, "C3-labelled")]),
];

fn seeded(root: &Path) -> SeedOutput {
    let mut known = KnownAnswers::load(root).unwrap().0;
    let mut allocations = AllocationLedger::load(root).unwrap();
    validate_ledger(&allocations, ALLOCATIONS_PATH).unwrap();
    // Resolve the same four still-provisional turn-counter rows as
    // N13-KA. Never assign identifiers directly in the shared workspace.
    if allocations
        .blocks
        .iter()
        .any(|b| b.registry == RegistryKind::Ka && b.owner == "N13-KA" && b.is_pending())
    {
        issue_pending(&mut allocations, ALLOCATIONS_PATH).unwrap();
        let blocks = allocations.issued_blocks_for_owner(RegistryKind::Ka, "N13-KA");
        assert_eq!(blocks.len(), 1);
        let block = blocks[0];
        assert_eq!(block.tags, ["turn-A", "turn-B", "turn-C", "turn-D"]);
        let mut rows = known.all().to_vec();
        for (i, slug) in block.tags.iter().enumerate() {
            let row = rows
                .iter_mut()
                .find(|r| r.slug == *slug)
                .expect("N13-KA turn row");
            assert!(row.id.is_empty());
            row.id = RegistryKind::Ka.format_id(block.first.unwrap() + i as u64);
            row.slug.clear();
        }
        known = KnownAnswers::parse_str(&format_registry_toml(&rows), KNOWN_ANSWERS_PATH).unwrap();
    }
    let gates = GateRegistry::load(root).unwrap();
    let (mut rule_gates, exists) = RuleGates::load(root).unwrap();
    if !exists {
        rule_gates = RuleGates::derive_from_workspace(root, &gates);
    }
    let pilots = load_register(root).unwrap();
    seed_in_memory(SeedInput {
        root,
        known_answers: known,
        counterexamples: Counterexamples::load(root).unwrap().0,
        controls: Controls::load(root).unwrap().0,
        gates,
        rule_gates,
        seed_map: SeedMap::load(root).unwrap().0,
        existing_findings: SeedFindings::load(root).unwrap().0,
        pilots: Some(&pilots),
    })
    .expect("N38b-05 admission of Marrow controls")
}

// A read-only view for reconciling a staged registry. Keep canonical bytes
// and row order, including the exact output of the N38b-05 allocator. A
// projection cannot change any registry file or qualify a gate.
fn print_projection(output: &SeedOutput) {
    if std::env::var("FROB_MARROW_PRINT_SEEDS").as_deref() != Ok("1") {
        return;
    }
    let controls = output
        .controls
        .iter()
        .filter(|row| row.gate.iter().any(|g| g.starts_with("GATE-MARROW-")))
        .cloned()
        .collect::<Vec<_>>();
    let ids = controls
        .iter()
        .map(|c| c.id.as_str())
        .collect::<BTreeSet<_>>();
    let answers = output
        .known_answers
        .iter()
        .filter(|row| row.control.nc.iter().any(|nc| ids.contains(nc.as_str())))
        .cloned()
        .collect::<Vec<_>>();
    let mut map = SeedMap::default();
    for entry in output.seed_map.all() {
        if ids.contains(entry.nc.as_str()) {
            map.insert(entry.seed, entry.plant, entry.nc);
        }
    }
    let mut stdout = std::io::stdout().lock();
    for (file, bytes) in [
        ("controls", serialize_controls_file(&controls)),
        ("known_answers", format_registry_toml(&answers)),
        ("seed_map", map.to_canonical_toml()),
    ] {
        let digest = frob_core::id::hash_blob(bytes.as_bytes()).to_hex();
        writeln!(
            stdout,
            "marrow_projection {file} bytes={} blake3={digest}",
            bytes.len()
        )
        .expect("write canonical projection header");
        for line in bytes.lines() {
            writeln!(stdout, "marrow_toml {file} {line}").expect("write projected row");
        }
    }
}

#[test]
fn mutation_rows_bound() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let output = seeded(&root);
    print_projection(&output);
    let controls = Controls::load(&root).unwrap().0;
    let known = KnownAnswers::load(&root).unwrap().0;
    let mut bound = true;
    for (i, seeds) in SEEDS.iter().enumerate() {
        let target = format!("N13-18:M{}", i + 1);
        let records = output
            .controls
            .iter()
            .filter(|r| plant(&r.target) == target)
            .collect::<Vec<_>>();
        let expected = seeds.iter().copied().collect::<BTreeSet<_>>();
        assert_eq!(records.len(), expected.len(), "{target}");
        assert_eq!(
            records
                .iter()
                .map(|r| r.seed.as_str())
                .collect::<BTreeSet<_>>(),
            expected
        );
        for record in records {
            assert_eq!(record.kind, ControlKind::Mutation);
            if target == "N13-18:M2" {
                assert_eq!(record.id, "NC-0455");
                assert_eq!(record.target, PAIRING);
                assert_eq!(record.feature.as_deref(), Some("cx-020"));
                assert_eq!(record.due.as_deref(), Some("M0"));
            } else {
                assert_eq!(record.target, target);
            }
            for gate in [
                "GATE-MARROW-04",
                if i == 7 {
                    "GATE-MARROW-02"
                } else {
                    "GATE-MARROW-01"
                },
            ] {
                assert!(
                    record.gate.iter().any(|g| g == gate),
                    "{target} missing {gate}"
                );
            }
            assert_eq!(
                output.seed_map.get(&record.seed, &target),
                Some(record.id.as_str())
            );
            if let Some(current) = controls.get(&record.id) {
                assert_eq!(current.target, record.target);
                assert_eq!(current.seed, record.seed);
                assert_eq!(current.kind, record.kind);
                assert_eq!(current.feature, record.feature);
                if current.gate != record.gate {
                    // The existing C-02 control predates GATE-MARROW-04.
                    // Its additive cross-gate link is still provisional.
                    assert_eq!(current.id, "NC-0455");
                    assert_eq!(current.gate, ["GATE-MARROW-01"]);
                    bound = false;
                }
            } else {
                bound = false;
            }
        }
    }
    let baseline = fixtures(0, 0, 0);
    let matrix = (1..=MUTATIONS.len())
        .map(|i| fixtures(i, 0, 0))
        .collect::<Vec<_>>();
    let mut verified = 0;
    for &(id, required) in BINDINGS {
        let row = output.known_answers.iter().find(|k| k.id == id).unwrap();
        let links = row
            .control
            .nc
            .iter()
            .map(|nc| {
                output
                    .controls
                    .iter()
                    .find(|c| c.id == *nc)
                    .expect("dangling seeded control")
            })
            .collect::<Vec<_>>();
        let linked = links
            .iter()
            .map(|c| plant(&c.target))
            .filter(|id| id.starts_with("N13-18:"))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let expected = required
            .iter()
            .map(|(i, _)| format!("N13-18:M{i}"))
            .collect::<BTreeSet<_>>();
        assert_eq!(linked.len(), expected.len(), "{id}");
        assert_eq!(
            linked.into_iter().collect::<BTreeSet<_>>(),
            expected,
            "{id}"
        );
        for &(i, name) in required {
            let neutral = baseline.iter().find(|c| c.fixture == name).unwrap();
            let mutated = matrix[i - 1].iter().find(|c| c.fixture == name).unwrap();
            assert!(
                neutral.passed && !mutated.passed,
                "{id} not caught by {name}"
            );
            verified += 1;
        }
        if id == "KA-256" {
            let m0 = links.iter().find(|c| c.target == M0).unwrap();
            assert_eq!(m0.seed, id);
            assert_eq!(m0.due.as_deref(), Some("M0"));
            assert_eq!(m0.feature.as_deref(), Some("ad-inverse"));
            assert!(m0.gate.iter().any(|g| g == "GATE-MARROW-01"));
        }
        let committed = &known.get(id).unwrap().control.nc;
        if committed.is_empty() {
            bound = false;
        } else {
            assert_eq!(committed, &row.control.nc, "{id}");
        }
    }
    let expected_rows = BINDINGS.iter().map(|&(id, _)| id).collect::<BTreeSet<_>>();
    for row in &output.known_answers {
        if row.control.nc.iter().any(|nc| {
            output
                .controls
                .iter()
                .any(|c| c.id == *nc && plant(&c.target).starts_with("N13-18:"))
        }) {
            assert!(
                expected_rows.contains(row.id.as_str()),
                "untested mutation binding {}",
                row.id
            );
        }
    }
    writeln!(
        std::io::stdout().lock(),
        "marrow_bindings columns=8 records=9 rows={} values={} committed={bound}",
        BINDINGS.len(),
        verified
    )
    .expect("write seeder result");
}

#[test]
fn m0_inverse_adjoint_parity_control() {
    let g = Se3::from_parts(
        So3::try_from_quat(Quat {
            w: 1.,
            x: 0.,
            y: 0.,
            z: 0.,
        })
        .unwrap(),
        Vec3::new(1., 0., 0.),
    )
    .unwrap();
    let x = Twist::new(Vec3::new(0., 1., 0.), Vec3::default());
    let good = x.transform_by(&g);
    let bad = g.inverse().unwrap().adjoint_twist(x);
    assert_eq!(g.adjoint_twist(x), good);
    assert_eq!((good.linear.z, bad.linear.z), (1., -1.));
}
