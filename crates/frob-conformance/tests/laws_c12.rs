//! Construction C-12 law suite (`SPEC-C-12`, `frob-spec-c-12-xhyt`).
//!
//! Specification-first (`N10a-01` §6): hosted in `frob-conformance` until `BD-054`
//! creates `frob-design`, which moves this unchanged suite and binds its production
//! types to `DesignSubject`.
//!
//! Every statement `C-12.S1`..`C-12.S8` and every isolated negative control
//! `NC-0525`..`NC-0539` is exercised deterministically (`FROB_TEST_SEED`, D0).

#![forbid(unsafe_code)]

#[path = "support/c12_model.rs"]
mod c12_model;

use std::collections::BTreeMap;
use std::io::Write;

use c12_model::{
    DesignRefusal, DesignSubject, DesignTerm, LeafKind, LeafSpec, Mutant, PortKind,
    ReferenceSubject, RigidTransform, SplitMix64, Wire, WiringSpec, algebraic_loop_term,
    apply_leaf_edit, check_random_wiring_power_zero, evaluate_two_stage_gear,
    mirror_equivalent_to_expanded, planted_port_defect_term, quadruped_mirror_and_expanded,
    random_design_term, simulate_motor_gear_link, verify_two_port_polynomial_checked,
    verify_two_port_polynomial_rejected_for_inequality,
};
use frob_conformance::compendium::rat::{Rat, r, ri};

const FUNCTOR_CASES: usize = 10_000;
const EDIT_SEQUENCES: usize = 1_000;
const EDIT_STEPS: usize = 8;

fn test_seed() -> u64 {
    std::env::var("FROB_TEST_SEED").map_or(0, |s| s.parse().expect("decimal FROB_TEST_SEED"))
}

fn check_functor_commutes<T, EvalFn, CompFn, CanonFn>(
    seed_salt: u64,
    subject: &ReferenceSubject,
    eval: EvalFn,
    compose: CompFn,
    canon: CanonFn,
) where
    EvalFn: Fn(&ReferenceSubject, &DesignTerm) -> Result<T, DesignRefusal>,
    CompFn: Fn(&ReferenceSubject, &WiringSpec, &[T]) -> Result<T, DesignRefusal>,
    CanonFn: Fn(&T) -> Vec<u8>,
{
    let mut rng = SplitMix64::new(test_seed() ^ seed_salt);
    for case in 0..FUNCTOR_CASES {
        let mut term = random_design_term(&mut rng, 4, case);
        if !matches!(term, DesignTerm::Compose { .. }) {
            // Ensure every trial exercises a genuine non-trivial composition & substitution.
            let c0 = term;
            let c1 = random_design_term(&mut rng, 2, case + 99_991);
            term = DesignTerm::Compose {
                wiring: WiringSpec {
                    label: format!("top_{case}"),
                    slot_mounts: vec![
                        RigidTransform::translation(50, -30, 10),
                        RigidTransform::translation(-50, 30, 20)
                            .compose(RigidTransform::rot_z_90()),
                    ],
                    wires: Vec::new(),
                    wiring_automorphism_mask: 0b0010,
                },
                children: vec![c0, c1],
            };
        }
        // Perform a random slot substitution before comparing F(compose) vs F(w)(F(t_i)).
        let replacement = random_design_term(&mut rng, 2, case + 555_555);
        let term = term.substitute_slot(0, replacement);

        let DesignTerm::Compose {
            ref wiring,
            ref children,
        } = term
        else {
            unreachable!("top term is Compose");
        };

        let lhs = eval(subject, &term).expect("valid random term");
        let child_imgs: Vec<T> = children
            .iter()
            .map(|ch| eval(subject, ch).expect("valid random child"))
            .collect();
        let rhs = compose(subject, wiring, &child_imgs).expect("valid composition");

        assert_eq!(
            canon(&lhs),
            canon(&rhs),
            "functor composition law failed at case {case}"
        );
    }
}

#[test]
fn s1_functor_laws_kinematic() {
    let mutant = if frob_core::planted!(frob_conformance::planted::CATALOG, "nc-0525") {
        Mutant::SkipKinMount
    } else {
        Mutant::None
    };
    let subject = ReferenceSubject::new(mutant);
    check_functor_commutes(
        0xC12_0001,
        &subject,
        |s, t| s.eval_kin(t),
        |s, w, cs| Ok(s.compose_kin(w, cs)),
        |img| img.to_canonical_bytes(),
    );
    writeln!(
        std::io::stdout(),
        "C12_FUNCTOR kind=kinematic cases={FUNCTOR_CASES}"
    )
    .unwrap();
}

#[test]
fn s1_functor_laws_dynamic() {
    let mutant = if frob_core::planted!(frob_conformance::planted::CATALOG, "nc-0526") {
        Mutant::DropDynStoredEnergy
    } else {
        Mutant::None
    };
    let subject = ReferenceSubject::new(mutant);
    check_functor_commutes(
        0xC12_0002,
        &subject,
        |s, t| s.eval_dyn(t),
        |s, w, cs| s.compose_dyn(w, cs),
        |img| img.to_canonical_bytes(),
    );
    writeln!(
        std::io::stdout(),
        "C12_FUNCTOR kind=dynamic cases={FUNCTOR_CASES}"
    )
    .unwrap();
}

#[test]
fn s1_functor_laws_geometric() {
    let mutant = if frob_core::planted!(frob_conformance::planted::CATALOG, "nc-0527") {
        Mutant::SkipGeoTransform
    } else {
        Mutant::None
    };
    let subject = ReferenceSubject::new(mutant);
    check_functor_commutes(
        0xC12_0003,
        &subject,
        |s, t| s.eval_geo(t),
        |s, w, cs| Ok(s.compose_geo(w, cs)),
        |img| img.to_canonical_bytes(),
    );
    writeln!(
        std::io::stdout(),
        "C12_FUNCTOR kind=geometric cases={FUNCTOR_CASES}"
    )
    .unwrap();
}

#[test]
fn s1_functor_laws_budget() {
    let mutant = if frob_core::planted!(frob_conformance::planted::CATALOG, "nc-0528") {
        Mutant::DropBudgetPower
    } else {
        Mutant::None
    };
    let subject = ReferenceSubject::new(mutant);
    check_functor_commutes(
        0xC12_0004,
        &subject,
        |s, t| s.eval_budget(t),
        |s, w, cs| Ok(s.compose_budget(w, cs)),
        |img| img.to_canonical_bytes(),
    );
    writeln!(
        std::io::stdout(),
        "C12_FUNCTOR kind=budget cases={FUNCTOR_CASES}"
    )
    .unwrap();
}

#[test]
fn s1_functor_laws_symmetry() {
    let mutant = if frob_core::planted!(frob_conformance::planted::CATALOG, "nc-0529") {
        Mutant::DropSymWiringAuto
    } else {
        Mutant::None
    };
    let subject = ReferenceSubject::new(mutant);
    check_functor_commutes(
        0xC12_0005,
        &subject,
        |s, t| s.eval_sym(t),
        |s, w, cs| Ok(s.compose_sym(w, cs)),
        |img| img.to_canonical_bytes(),
    );
    writeln!(
        std::io::stdout(),
        "C12_FUNCTOR kind=symmetry cases={FUNCTOR_CASES}"
    )
    .unwrap();
}

#[test]
fn s2_wiring_power_zero() {
    let mutant = if frob_core::planted!(frob_conformance::planted::CATALOG, "nc-0530") {
        Mutant::FlipDiracWireSign
    } else {
        Mutant::None
    };
    let residual = check_random_wiring_power_zero(test_seed(), 1_000, mutant);
    assert!(
        residual.is_zero(),
        "internal Dirac port power sum must vanish identically, got {residual}"
    );
    let trace = evaluate_two_stage_gear(mutant);
    assert!(
        trace.wire_power.is_zero(),
        "internal gear-train shaft wire power must be 0, got {}",
        trace.wire_power
    );
    writeln!(std::io::stdout(), "C12_DIRAC wires=1000 residual=0").unwrap();
}

#[test]
fn s3_algebraic_loop_refused() {
    let mutant = if frob_core::planted!(frob_conformance::planted::CATALOG, "nc-0531") {
        Mutant::SkipAlgebraicLoopCheck
    } else {
        Mutant::None
    };
    let subject = ReferenceSubject::new(mutant);

    // Ring of two ideal transformers without storage -> refused with FROB-REF-108.
    let loop_term = algebraic_loop_term(false);
    let err = subject
        .eval_dyn(&loop_term)
        .expect_err("algebraic loop must be refused");
    assert_eq!(err.code(), "FROB-REF-108");
    match err {
        DesignRefusal::FrobRef108 {
            reason, repairs, ..
        } => {
            assert_eq!(reason, "algebraic-loop");
            assert!(!repairs.is_empty());
        }
        other => panic!("expected FrobRef108, got {other:?}"),
    }

    // Inserting one storage/compliance element on the ring breaks the loop and is accepted.
    let fixed_term = algebraic_loop_term(true);
    let ok = subject
        .eval_dyn(&fixed_term)
        .expect("ring with storage element must be accepted");
    assert!(ok.has_storage);
    assert_eq!(ok.internal_wires, 3);
}

#[test]
fn s4_gear_law() {
    let plus_bug = frob_core::planted!(frob_conformance::planted::CATALOG, "nc-0532");
    if let Err(err) = verify_two_port_polynomial_checked(false, plus_bug) {
        panic!("symbolic T-15 transformer identity e1*f1 + e2*f2 = 0 must certify: {err:?}");
    }
    // Negative control self-check (healthy build confirms plus-sign mutant fails specifically on polynomial inequality).
    if !plus_bug {
        assert!(
            verify_two_port_polynomial_rejected_for_inequality(false),
            "transformer plus-sign mutant must be rejected with PolyIdentityCheckFailed"
        );
    }

    let mutant = if plus_bug {
        Mutant::GearPlusSign
    } else {
        Mutant::None
    };
    let trace = evaluate_two_stage_gear(mutant);
    assert_eq!(trace.stage1_out_flow, ri(21));
    assert_eq!(trace.stage1_out_effort, r(-2, 3));
    assert_eq!(trace.composite_ratio, r(15, 2));
    assert_eq!(trace.stage2_out_flow, r(-105, 2));
    assert_eq!(trace.stage2_out_effort, r(4, 15));
    assert!(trace.stage1_power.is_zero());
    assert!(trace.wire_power.is_zero());
    assert!(trace.stage2_power.is_zero());
    assert!(trace.total_external_power.is_zero());
    writeln!(
        std::io::stdout(),
        "C12_GEAR ratio={} power=0",
        trace.composite_ratio
    )
    .unwrap();
}

#[test]
fn s4_gyrator_law() {
    let plus_bug = frob_core::planted!(frob_conformance::planted::CATALOG, "nc-0533");
    if let Err(err) = verify_two_port_polynomial_checked(true, plus_bug) {
        panic!("symbolic gyrator identity e1*f1 + e2*f2 = 0 must certify: {err:?}");
    }
    if !plus_bug {
        assert!(
            verify_two_port_polynomial_rejected_for_inequality(true),
            "gyrator plus-sign mutant must be rejected with PolyIdentityCheckFailed"
        );
    }

    // Exact rational motor gyrator check: k = 1/2, f1 = 3, f2 = 7/4.
    let k = r(1, 2);
    let f1 = ri(3);
    let f2 = r(7, 4);
    let e2 = &k * &f1;
    let e1 = if plus_bug { &k * &f2 } else { -(&k * &f2) };
    let power = &(&e1 * &f1) + &(&e2 * &f2);
    assert!(power.is_zero(), "gyrator power must vanish, got {power}");
}

#[test]
fn s5_energy_balance_exact() {
    let mutant = if frob_core::planted!(frob_conformance::planted::CATALOG, "nc-0534") {
        Mutant::ExplicitEulerEnergy
    } else if frob_core::planted!(frob_conformance::planted::CATALOG, "nc-0535") {
        Mutant::DoubleBookThermalHeat
    } else {
        Mutant::None
    };

    // 1. Standard motor-gear-link chain with viscous dissipation: exact zero residual on all 10 steps.
    let steps = simulate_motor_gear_link(10, false, mutant);
    assert_eq!(steps.len(), 10);
    for s in &steps {
        assert!(
            s.residual.is_zero(),
            "step {} energy balance residual must be 0, got {}",
            s.step,
            s.residual
        );
    }
    // Velocity strictly accelerates from 0 under net drive tau_drive (3/8) > tau_load (1/4).
    assert!(steps[9].omega_next > Rat::zero());

    // 2. Thermal storage node: heat enters stored energy (never double-booked as dissipated).
    let thermal_steps = simulate_motor_gear_link(10, true, mutant);
    for s in &thermal_steps {
        assert!(s.thermal_stored > Rat::zero());
        assert!(
            s.residual.is_zero(),
            "thermal-storage step {} residual must be 0 (deficit indicates double-booking), got {}",
            s.step,
            s.residual
        );
    }
    writeln!(
        std::io::stdout(),
        "C12_ENERGY steps=10 residual=0 thermal_residual=0"
    )
    .unwrap();
}

#[test]
fn s6_reversed_port_refused() {
    let mutant = if frob_core::planted!(frob_conformance::planted::CATALOG, "nc-0536") {
        Mutant::IgnoreReversedPortSign
    } else if frob_core::planted!(frob_conformance::planted::CATALOG, "nc-0537") {
        Mutant::IgnoreDuplicatePowerPort
    } else {
        Mutant::None
    };
    let subject = ReferenceSubject::new(mutant);

    // 1. Reversed port sign -> FROB-REF-108 with ranked repairs.
    let rev = planted_port_defect_term(false);
    let err = subject
        .eval_dyn(&rev)
        .expect_err("reversed port sign must be refused");
    assert_eq!(err.code(), "FROB-REF-108");

    // 2. Duplicated power port -> FROB-REF-108 with ranked repairs.
    let dup = planted_port_defect_term(true);
    let err2 = subject
        .eval_dyn(&dup)
        .expect_err("copied power port must be refused");
    assert_eq!(err2.code(), "FROB-REF-108");

    // 3. Port kind mismatch -> FROB-REF-101.
    let mismatch = DesignTerm::Compose {
        wiring: WiringSpec {
            label: "kind_mismatch".into(),
            slot_mounts: vec![RigidTransform::IDENTITY, RigidTransform::IDENTITY],
            wires: vec![Wire {
                from_child: 0,
                from_port: "elec_out".into(),
                to_child: 1,
                to_port: "shaft_in".into(),
                force_same_orientation: false,
            }],
            wiring_automorphism_mask: 0,
        },
        children: vec![
            DesignTerm::Leaf(LeafSpec {
                id: "t".into(),
                kind: LeafKind::Torso,
                mass_delta_g: 0,
                power_delta_mw: 0,
                stored_delta_mj: 0,
                mount: RigidTransform::IDENTITY,
            }),
            DesignTerm::Leaf(LeafSpec {
                id: "g".into(),
                kind: LeafKind::GearStage,
                mass_delta_g: 0,
                power_delta_mw: 0,
                stored_delta_mj: 0,
                mount: RigidTransform::IDENTITY,
            }),
        ],
    };
    let err3 = subject
        .eval_dyn(&mismatch)
        .expect_err("port kind mismatch must be refused");
    assert_eq!(err3.code(), "FROB-REF-101");
    assert!(matches!(
        err3,
        DesignRefusal::FrobRef101 {
            lhs: PortKind::Electrical,
            rhs: PortKind::Shaft,
            ..
        }
    ));
}

#[test]
fn s7_mirror_equals_expanded() {
    let mutant = if frob_core::planted!(frob_conformance::planted::CATALOG, "nc-0538") {
        Mutant::OmitMirrorReflection
    } else {
        Mutant::None
    };
    let subject = ReferenceSubject::new(mutant);
    let (mirrored, expanded) = quadruped_mirror_and_expanded();
    let m_img = subject.compile_full(&mirrored).expect("compile mirrored");
    let e_img = subject.compile_full(&expanded).expect("compile expanded");

    assert!(
        mirror_equivalent_to_expanded(&m_img, &e_img),
        "mirror-built quadruped must equal hand-expanded form under all five functors"
    );
    // Verify parity record actually distinguishes reflected legs while placements match!
    let reflected_bodies = m_img.kin.bodies.iter().filter(|b| b.parity_flipped).count();
    assert!(
        reflected_bodies > 0,
        "mirrored quadruped must record non-trivial parity on singly-reflected legs"
    );
    writeln!(
        std::io::stdout(),
        "C12_MIRROR bodies={} reflected={reflected_bodies}",
        m_img.kin.bodies.len()
    )
    .unwrap();
}

#[test]
fn s8_incremental_equals_full() {
    let mutant = if frob_core::planted!(frob_conformance::planted::CATALOG, "nc-0539") {
        Mutant::StaleIncrementalKey
    } else {
        Mutant::None
    };
    let subject = ReferenceSubject::new(mutant);
    let mut rng = SplitMix64::new(test_seed() ^ 0xC12_0008);
    let mut total_hits = 0usize;
    let mut total_misses = 0usize;

    for seq in 0..EDIT_SEQUENCES {
        let mut term = random_design_term(&mut rng, 3, seq + 10_000);
        // Ensure a multi-child root so single-leaf edits genuinely hit unchanged siblings.
        if !matches!(term, DesignTerm::Compose { .. }) {
            let other = random_design_term(&mut rng, 2, seq + 20_000);
            term = DesignTerm::Compose {
                wiring: WiringSpec {
                    label: format!("inc_{seq}"),
                    slot_mounts: vec![
                        RigidTransform::translation(100, 0, 0),
                        RigidTransform::translation(-100, 0, 0),
                    ],
                    wires: Vec::new(),
                    wiring_automorphism_mask: 0,
                },
                children: vec![term, other],
            };
        }
        let mut memo = BTreeMap::new();
        let (init_inc, _, _) = subject
            .compile_incremental(&term, &mut memo)
            .expect("initial incremental compile");
        let init_full = subject.compile_full(&term).expect("initial full compile");
        assert_eq!(
            init_inc.to_canonical_bytes(),
            init_full.to_canonical_bytes()
        );

        for step in 0..EDIT_STEPS {
            term = apply_leaf_edit(&term, &mut rng);
            let (inc, hits, misses) = subject
                .compile_incremental(&term, &mut memo)
                .expect("incremental compile");
            let full = subject.compile_full(&term).expect("full compile");
            total_hits += hits;
            total_misses += misses;
            assert_eq!(
                inc.to_canonical_bytes(),
                full.to_canonical_bytes(),
                "incremental != full at seq={seq} step={step}"
            );
        }
    }
    assert!(
        total_hits > 0,
        "incremental compilation must reuse unchanged subterms across edit sequences"
    );
    writeln!(
        std::io::stdout(),
        "C12_INCREMENTAL sequences={EDIT_SEQUENCES} steps={EDIT_STEPS} hits={total_hits} misses={total_misses}"
    )
    .unwrap();
}
