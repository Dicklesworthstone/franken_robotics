//! C-12 Gauntlet host rows (`KA-075`, `KA-076`, `KA-078`) and isolated controls.
//!
//! No referee or single-precision tier rollout is inferred from these host exact laws;
//! referee/batched energy balance closes at `BD-076` / `BD-208`.

#[path = "c12_model.rs"]
pub mod model;

use frob_conformance::compendium::rat::{r, ri};
use frob_conformance::tiers::{
    Budget, ControlRunOutcome, ControlSpec, Ctx, Entry, Measured, Milestone, Outcome, Site,
    TableError, Tier, TierTable,
};
use frob_core::testkit::CmpOp;
use model::{
    DesignSubject, DesignTerm, Mutant, ReferenceSubject, RigidTransform, SplitMix64, WiringSpec,
    algebraic_loop_term, check_random_wiring_power_zero, evaluate_two_stage_gear,
    mirror_equivalent_to_expanded, planted_port_defect_term, quadruped_mirror_and_expanded,
    random_design_term, simulate_motor_gear_link, verify_two_port_polynomial_checked,
    verify_two_port_polynomial_rejected_for_inequality,
};

const SKEL_02: &str = "GATE-SKEL-02";
const SINEW_02: &str = "GATE-SINEW-02";
const CHRON_03: &str = "GATE-CHRON-03";

fn check_five_functors(seed: u64, count: usize, mutant: Mutant) -> Result<usize, String> {
    let subject = ReferenceSubject::new(mutant);
    let mut rng = SplitMix64::new(seed ^ 0xC12_0075);
    for case in 0..count {
        let c0 = random_design_term(&mut rng, 2, case);
        let c1 = random_design_term(&mut rng, 2, case + 77_777);
        let wiring = WiringSpec {
            label: format!("ka75_{case}"),
            slot_mounts: vec![
                RigidTransform::translation(80, -40, 15),
                RigidTransform::translation(-80, 40, 25).compose(RigidTransform::rot_z_90()),
            ],
            wires: Vec::new(),
            wiring_automorphism_mask: 0b0010,
        };
        let term = DesignTerm::Compose {
            wiring: wiring.clone(),
            children: vec![c0.clone(), c1.clone()],
        };
        let k_lhs = subject.eval_kin(&term).map_err(|e| format!("{e:?}"))?;
        let k_rhs = subject.compose_kin(
            &wiring,
            &[
                subject.eval_kin(&c0).map_err(|e| format!("{e:?}"))?,
                subject.eval_kin(&c1).map_err(|e| format!("{e:?}"))?,
            ],
        );
        if k_lhs.to_canonical_bytes() != k_rhs.to_canonical_bytes() {
            return Err(format!("kinematic functor mismatch at case {case}"));
        }
        let d_lhs = subject.eval_dyn(&term).map_err(|e| format!("{e:?}"))?;
        let d_rhs = subject
            .compose_dyn(
                &wiring,
                &[
                    subject.eval_dyn(&c0).map_err(|e| format!("{e:?}"))?,
                    subject.eval_dyn(&c1).map_err(|e| format!("{e:?}"))?,
                ],
            )
            .map_err(|e| format!("{e:?}"))?;
        if d_lhs.to_canonical_bytes() != d_rhs.to_canonical_bytes() {
            return Err(format!("dynamic functor mismatch at case {case}"));
        }
        let g_lhs = subject.eval_geo(&term).map_err(|e| format!("{e:?}"))?;
        let g_rhs = subject.compose_geo(
            &wiring,
            &[
                subject.eval_geo(&c0).map_err(|e| format!("{e:?}"))?,
                subject.eval_geo(&c1).map_err(|e| format!("{e:?}"))?,
            ],
        );
        if g_lhs.to_canonical_bytes() != g_rhs.to_canonical_bytes() {
            return Err(format!("geometric functor mismatch at case {case}"));
        }
        let b_lhs = subject.eval_budget(&term).map_err(|e| format!("{e:?}"))?;
        let b_rhs = subject.compose_budget(
            &wiring,
            &[
                subject.eval_budget(&c0).map_err(|e| format!("{e:?}"))?,
                subject.eval_budget(&c1).map_err(|e| format!("{e:?}"))?,
            ],
        );
        if b_lhs.to_canonical_bytes() != b_rhs.to_canonical_bytes() {
            return Err(format!("budget functor mismatch at case {case}"));
        }
        let s_lhs = subject.eval_sym(&term).map_err(|e| format!("{e:?}"))?;
        let s_rhs = subject.compose_sym(
            &wiring,
            &[
                subject.eval_sym(&c0).map_err(|e| format!("{e:?}"))?,
                subject.eval_sym(&c1).map_err(|e| format!("{e:?}"))?,
            ],
        );
        if s_lhs.to_canonical_bytes() != s_rhs.to_canonical_bytes() {
            return Err(format!("symmetry functor mismatch at case {case}"));
        }
    }
    let (mir, exp) = quadruped_mirror_and_expanded();
    let m_img = subject.compile_full(&mir).map_err(|e| format!("{e:?}"))?;
    let e_img = subject.compile_full(&exp).map_err(|e| format!("{e:?}"))?;
    if !mirror_equivalent_to_expanded(&m_img, &e_img) {
        return Err("mirror quadruped diverged from hand-expanded form".into());
    }
    Ok(count)
}

fn ka_075(ctx: &mut Ctx) -> Outcome {
    match check_five_functors(ctx.seed, 256, Mutant::None) {
        Ok(n) => Outcome::pass(Measured::exact(
            "functor_cases",
            n.to_string(),
            "cases",
            "256",
        )),
        Err(e) => Outcome::fail(e),
    }
}

fn ka_076(ctx: &mut Ctx) -> Outcome {
    let dirac = check_random_wiring_power_zero(ctx.seed, 256, Mutant::None);
    if !dirac.is_zero() {
        return Outcome::fail(format!("dirac power residual {dirac}"));
    }
    let subject = ReferenceSubject::new(Mutant::None);
    if subject.eval_dyn(&algebraic_loop_term(false)).is_ok() {
        return Outcome::fail("algebraic loop accepted");
    }
    if subject.eval_dyn(&planted_port_defect_term(false)).is_ok() {
        return Outcome::fail("reversed port sign accepted");
    }
    for step in simulate_motor_gear_link(10, false, Mutant::None)
        .into_iter()
        .chain(simulate_motor_gear_link(10, true, Mutant::None))
    {
        if !step.residual.is_zero() {
            return Outcome::fail(format!("step {} residual {}", step.step, step.residual));
        }
    }
    Outcome::pass(Measured::bounded(
        "energy_residual",
        "0",
        "relative",
        CmpOp::Le,
        "1e-9",
        true,
    ))
}

fn ka_078(_: &mut Ctx) -> Outcome {
    if let Err(err) = verify_two_port_polynomial_checked(false, false) {
        return Outcome::fail(format!("symbolic transformer identity failed: {err:?}"));
    }
    if let Err(err) = verify_two_port_polynomial_checked(true, false) {
        return Outcome::fail(format!("symbolic gyrator identity failed: {err:?}"));
    }
    let trace = evaluate_two_stage_gear(Mutant::None);
    if trace.stage1_out_flow != ri(21)
        || trace.stage1_out_effort != r(-2, 3)
        || trace.composite_ratio != r(15, 2)
        || !trace.total_external_power.is_zero()
    {
        return Outcome::fail(format!("two-stage gear trace mismatch: {trace:?}"));
    }
    Outcome::pass(Measured::exact("gear_power", "0", "W", "0"))
}

fn detect(caught: bool) -> ControlRunOutcome {
    if caught {
        ControlRunOutcome::Caught
    } else {
        ControlRunOutcome::Missed
    }
}

const G0_CONTROLS: &[ControlSpec] = &[
    ControlSpec {
        id: "NC-0525",
        gate: SKEL_02,
        run: |ctx| detect(check_five_functors(ctx.seed, 16, Mutant::SkipKinMount).is_err()),
    },
    ControlSpec {
        id: "NC-0532",
        gate: SKEL_02,
        run: |_| {
            detect(
                verify_two_port_polynomial_rejected_for_inequality(false)
                    && !evaluate_two_stage_gear(Mutant::GearPlusSign)
                        .total_external_power
                        .is_zero(),
            )
        },
    },
];

const G1_CONTROLS: &[ControlSpec] = &[
    ControlSpec {
        id: "NC-0534",
        gate: SINEW_02,
        run: |_| {
            detect(
                simulate_motor_gear_link(10, false, Mutant::ExplicitEulerEnergy)
                    .iter()
                    .any(|s| !s.residual.is_zero()),
            )
        },
    },
    ControlSpec {
        id: "NC-0535",
        gate: CHRON_03,
        run: |_| {
            detect(
                simulate_motor_gear_link(10, true, Mutant::DoubleBookThermalHeat)
                    .iter()
                    .any(|s| !s.residual.is_zero()),
            )
        },
    },
    ControlSpec {
        id: "NC-0536",
        gate: SINEW_02,
        run: |_| {
            let healthy = ReferenceSubject::new(Mutant::None);
            let mutated = ReferenceSubject::new(Mutant::IgnoreReversedPortSign);
            let rev = planted_port_defect_term(false);
            detect(healthy.eval_dyn(&rev).is_err() && mutated.eval_dyn(&rev).is_ok())
        },
    },
];

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let tier = base.tier();
    let mut rows = base.entries().to_vec();
    let controls = match tier {
        Tier::G0Laws => {
            rows.push(Entry {
                id: "ka:KA-075@host",
                tier,
                site: Site::Host,
                gates: &[SKEL_02],
                controls: &["NC-0525"],
                milestone: Milestone::M1,
                budget: Budget::DEFAULT,
                target_count: None,
                run: ka_075,
            });
            rows.push(Entry {
                id: "ka:KA-078@host",
                tier,
                site: Site::Host,
                gates: &[SKEL_02],
                controls: &["NC-0532"],
                milestone: Milestone::M1,
                budget: Budget::DEFAULT,
                target_count: None,
                run: ka_078,
            });
            G0_CONTROLS
        }
        Tier::G1KnownAnswers => {
            rows.push(Entry {
                id: "ka:KA-076@host",
                tier,
                site: Site::Host,
                gates: &[SINEW_02, CHRON_03],
                controls: &["NC-0534", "NC-0535", "NC-0536"],
                milestone: Milestone::M1,
                budget: Budget::DEFAULT,
                target_count: None,
                run: ka_076,
            });
            G1_CONTROLS
        }
        _ => return Ok(base),
    };
    TierTable::new(tier, &rows)?
        .with_controls(base.controls())
        .with_controls(controls)
        .with_extensions(base.extensions())
}
