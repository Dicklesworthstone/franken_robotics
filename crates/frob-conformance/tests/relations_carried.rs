//! §38.7 carried relations. Host witnesses exercise the arithmetic and the C-12
//! reference model. Only owner entries in G3 can earn site coverage.
#![forbid(unsafe_code)]

#[path = "support/c02.rs"]
mod c02;
#[path = "support/c12_model.rs"]
mod c12_model;

use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::path::Path;

use c12_model::{
    DesignTerm, LeafKind, Mutant, ReferenceSubject, mirror_equivalent_to_expanded,
    quadruped_mirror_and_expanded,
};
use frob_conformance::control_runner::{
    ControlEval, ControlRunnerConfig, ControlStatus, check_manifest_declares_feature,
    mutation::resolve_crate_and_feature, run_controls_for_gate,
};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::relations::{self, GATE};
use frob_conformance::tiers::{Milestone, builtins};
use frob_core::id::hash_blob;
use frob_core::testkit::registry::{ControlKind, Controls, Relations};
use frob_lie::{Se3, Se3Ops, So3, So3Tangent, Twist, Vec3, Wrench, cay_step};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}

fn registry() -> (Relations, Controls) {
    let (rows, present) = Relations::load(root()).unwrap();
    assert!(present);
    let (controls, present) = Controls::load(root()).unwrap();
    assert!(present);
    relations::validate(&rows, &controls).unwrap();
    (rows, controls)
}

#[test]
fn carried_eleven_registered() {
    let (rows, _) = registry();
    let ids: Vec<_> = rows
        .all()
        .iter()
        .filter(|r| r.id.starts_with("MR-C"))
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(
        ids,
        (1..=11).map(|i| format!("MR-C{i:02}")).collect::<Vec<_>>()
    );
    let mut printout = String::from(
        "# Carried metamorphic relations\n\n| Relation | Statement | Source | Sites | Comparison | Mutation | Control | Feature |\n|---|---|---|---|---|---|---|---|\n",
    );
    for id in ids {
        let row = rows.get(id).unwrap();
        assert_eq!(row.due, "M2");
        assert_eq!(row.mutations.len(), 1);
        let m = &row.mutations[0];
        writeln!(
            printout,
            "| {id} | {} | {} | {} | {:?}. {} | {} | {} | {} |",
            row.statement,
            row.source.join(", "),
            row.sites.join(", "),
            row.compare,
            row.bound,
            m.text,
            m.control,
            m.feature
        )
        .unwrap();
    }
    assert_eq!(
        printout,
        std::fs::read_to_string(root().join("docs/gauntlet/relations_carried.md")).unwrap()
    );
}

#[test]
fn each_mutation_has_feature() {
    let (rows, controls) = registry();
    let gates = GateRegistry::load(root()).unwrap();
    let gate = gates.get(GATE).unwrap();
    let table = c02::extend(builtins::g3_table().unwrap()).unwrap();
    let mut config = ControlRunnerConfig::new(root().to_owned(), Milestone::M2);
    config.evidence_dir = None;
    config.tier_target = "g3_metamorphic".to_owned();
    // Run the real plantability preflight. The test never launches a build
    // and never credits a control that passed the preflight as caught.
    let verdict = run_controls_for_gate(GATE, true, &controls, &config, |_, _| {
        ControlEval::DidNotFail {
            detail: "preflight only".into(),
        }
    });
    let mut missing = Vec::new();
    for row in rows.all().iter().filter(|r| r.id.starts_with("MR-C")) {
        for m in &row.mutations {
            let c = controls.get(&m.control).unwrap();
            assert_eq!(c.kind, ControlKind::Mutation);
            assert_eq!(c.seed, row.id);
            assert_eq!(c.defect, m.text);
            assert_eq!(c.due.as_deref(), Some(row.due.as_str()));
            assert_eq!(
                c.expect,
                format!(
                    "{} reports at least one violation on {}",
                    row.id,
                    row.sites.join(", ")
                )
            );
            assert!(gate.controls.contains(&c.id));
            let (owner, feature) = resolve_crate_and_feature(c).unwrap();
            assert_eq!(feature, c.id.to_ascii_lowercase());
            let declared = check_manifest_declares_feature(root(), &owner, &feature);
            for site in &row.sites {
                let id = format!("{}@{site}", row.entry);
                if let Some(entry) = table.get(&id) {
                    assert!(entry.controls.contains(&c.id.as_str()));
                    assert!(declared.is_ok(), "{id}: {declared:?}");
                } else {
                    missing.push(id);
                }
            }
            if declared.is_err() {
                let line = verdict.lines.iter().find(|line| line.id == c.id).unwrap();
                assert_eq!(line.status, ControlStatus::Stale, "{line:?}");
            }
        }
    }
    let check = relations::check_bindings(&rows, &table, Milestone::M2);
    if missing.is_empty() {
        check.unwrap();
    } else {
        let message = check.unwrap_err();
        assert!(message.starts_with("reason=due-unbound "));
        for id in missing {
            assert!(message.contains(&id), "{message} omitted {id}");
        }
    }
}

fn frame_power(g: Se3, x: Twist, w: Wrench) -> (f64, f64, f64) {
    let moved = g.adjoint_twist(x);
    let wrong = g.adjoint_twist(Twist::new(w.torque, w.force));
    (
        w.pairing(x),
        g.coadjoint_wrench(w).pairing(moved),
        Wrench::new(wrong.angular, wrong.linear).pairing(moved),
    )
}

#[test]
fn mr_c03_power_invariant() {
    let pose = |angular, translation| {
        Se3::from_parts(So3::exp(So3Tangent::new(angular)).unwrap(), translation).unwrap()
    };
    let (power, transformed, wrong) = frame_power(
        pose(Vec3::new(0., 0., 0.7), Vec3::new(1., -2., 0.5)),
        Twist::new(Vec3::new(0.1, 0.2, 0.3), Vec3::new(0.4, 0.5, 0.6)),
        Wrench::new(Vec3::new(1., 2., 3.), Vec3::new(4., 5., 6.)),
    );
    assert!((power - 9.1).abs() < 1e-14);
    assert!((transformed - power).abs() <= 1e-12 * power.abs());
    assert!((wrong - power).abs() > 1e-12 * power.abs());
    for case in 0..1_000 {
        let mut rng = relations::generator("MR-C03", 189, case);
        let mut vector = |stream| {
            let mut component = || 2. * rng.f64_unit(stream) - 1.;
            Vec3::new(component(), component(), component())
        };
        let g = pose(vector(0), vector(1));
        let x = Twist::new(vector(2), vector(3));
        let w = Wrench::new(vector(4), vector(5));
        let (before, after, _) = frame_power(g, x, w);
        // Unit mass and unit principal moments at the original origin.
        // Transport momentum as a covector when the origin moves.
        let momentum = Wrench::new(x.angular, x.linear);
        let (twice_energy, moved_energy, _) = frame_power(g, x, momentum);
        assert!((moved_energy - twice_energy).abs() <= 1e-12 * twice_energy);
        assert!(
            (after - before).abs() <= 1e-12 * before.abs(),
            "case={case} {before} -> {after}"
        );
    }
}

#[test]
fn mr_c04_period_scales_by_two() {
    let period = |length: f64, gravity: f64| std::f64::consts::TAU * (length / gravity).sqrt();
    let reference = period(1., 9.81);
    assert_eq!(period(4., 9.81).to_bits(), (2. * reference).to_bits());
    // L x4, T x2 happens to preserve the numerical value of g. Change
    // units a second time to distinguish dimensioned gravity from 9.81.
    assert_eq!(period(8., 19.62).to_bits(), (2. * reference).to_bits());
    assert_ne!(period(8., 9.81).to_bits(), (2. * reference).to_bits());
}

#[test]
fn mr_c05_observed_order() {
    let order = |name: &str, [a, b, c]: [f64; 3]| {
        let p = ((a - b).abs() / (b - c).abs()).log2();
        writeln!(
            io::stdout(),
            "MR-C05 integrator={name} observed_order={p} declared_order=2"
        )
        .unwrap();
        p
    };
    let good = order("reference", [4e-4, 1e-4, 2.5e-5]);
    let bad = order("first-order-stage", [4e-4, 2e-4, 1e-4]);
    assert!((good - 2.).abs() < 1e-12);
    assert!((bad - 1.).abs() < 1e-12 && (bad - 2.).abs() > 0.2);
    // The real SO(3) step is second order for constant angular velocity.
    let yaw = [8_u32, 16, 32].map(|steps| {
        let mut g = So3::identity();
        let velocity = So3Tangent::new(Vec3::new(0., 0., 1.));
        for _ in 0..steps {
            g = cay_step(g, velocity, 1. / f64::from(steps)).unwrap();
        }
        g.log().angular.z
    });
    assert!((order("so3-cayley", yaw) - 2.).abs() <= 0.2);
}

#[test]
fn mr_c07_negative_zero_padding() {
    let sum = |values: &[f64]| values.iter().copied().reduce(|a, b| a + b).unwrap();
    let active = sum(&[-0.]);
    let neutral = sum(&[-0., -0.]);
    let wrong = sum(&[-0., 0.]);
    assert_eq!(active.to_bits(), (-0.0_f64).to_bits());
    assert_eq!(neutral.to_bits(), active.to_bits());
    assert_eq!(wrong.to_bits(), 0.0_f64.to_bits());
    assert_eq!(active, wrong);
    assert_ne!(
        hash_blob(&active.to_le_bytes()),
        hash_blob(&wrong.to_le_bytes())
    );
}

#[test]
fn batch_normalization_couples_worlds() {
    let centered = |xs: &[f64]| {
        let mean = xs.iter().sum::<f64>() / f64::from(u32::try_from(xs.len()).unwrap());
        xs.iter().map(|x| x - mean).collect::<Vec<_>>()
    };
    assert_eq!(centered(&[1., 3.]), [-1., 1.]);
    assert_eq!(centered(&[1.]), [0.]);
}

#[test]
fn mr_c10_edit_inverse_identity() {
    let (_, mut quad) = quadruped_mirror_and_expanded();
    let hash = |term: &DesignTerm| term.content_hash(Mutant::None);
    let original = hash(&quad);
    let adjust = |term: &mut DesignTerm, delta| {
        let DesignTerm::Compose { children, .. } = term else {
            panic!("expected quadruped")
        };
        let DesignTerm::Leaf(torso) = &mut children[0] else {
            panic!("expected torso")
        };
        assert_eq!(torso.kind, LeafKind::Torso);
        torso.mass_delta_g += delta;
    };
    adjust(&mut quad, 125);
    assert_ne!(hash(&quad), original);
    adjust(&mut quad, -125);
    assert_eq!(hash(&quad), original);
    // Reinserting the restored torso last must preserve its slot. Dropping
    // the slot key and consuming insertion order changes the design.
    let DesignTerm::Compose { wiring, children } = quad else {
        panic!("expected quadruped")
    };
    let mut members: Vec<_> = children.into_iter().enumerate().collect();
    members.rotate_left(1);
    let rebuild = |members: &[(usize, DesignTerm)]| DesignTerm::Compose {
        wiring: wiring.clone(),
        children: members.iter().map(|(_, child)| child.clone()).collect(),
    };
    assert_ne!(hash(&rebuild(&members)), original);
    members.sort_by_key(|(slot, _)| *slot);
    assert_eq!(hash(&rebuild(&members)), original);
}

#[test]
fn mr_c11_mirror_equals_expansion() {
    let subject = ReferenceSubject::new(Mutant::None);
    let (mirror, explicit) = quadruped_mirror_and_expanded();
    let built = subject.compile_full(&mirror).unwrap();
    let expanded = subject.compile_full(&explicit).unwrap();
    assert!(mirror_equivalent_to_expanded(&built, &expanded));

    // A revolute axis is axial. For the front-left hip axis +x, reflection
    // across y reverses it, while reflection across x preserves it.
    let mut actual = Vec::new();
    let mut expected = Vec::new();
    for hip in built
        .kin
        .bodies
        .iter()
        .filter(|b| b.kind == LeafKind::HipMotor)
    {
        let tf = hip.world_tf;
        actual.push((tf.trans_mm, tf.det() * tf.rot[0][0]));
    }
    for hip in expanded
        .kin
        .bodies
        .iter()
        .filter(|b| b.kind == LeafKind::HipMotor)
    {
        let p = hip.world_tf.trans_mm;
        expected.push((p, if p[1] > 0 { 1 } else { -1 }));
    }
    actual.sort_unstable();
    expected.sort_unstable();
    assert_eq!(actual.len(), 4);
    assert_eq!(actual, expected);
    let digest = |axes: &[([i64; 3], i8)]| {
        let mut bytes = Vec::new();
        for (p, axis) in axes {
            for coord in p {
                bytes.extend(coord.to_le_bytes());
            }
            bytes.extend(axis.to_le_bytes());
        }
        hash_blob(&bytes)
    };
    assert_eq!(digest(&actual), digest(&expected));
    for (_, axis) in &mut actual {
        *axis = 1;
    }
    assert_ne!(digest(&actual), digest(&expected));
}
