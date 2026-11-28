#![deny(unsafe_code)]

//! Unit and conformance tests for the `N25e-13` exact-rational utility-bracket pilot.
//!
//! Run as `cargo test -p frob-conformance --test pilot_utility_bracket`.
//! Determinism class D0; zero `unsafe`; never deletes files or directories.

use frob_conformance::utility_bracket::{
    ControllerProvenance, Design, Rat, RelaxationMode, Scenario, dp_payload_feasible,
    family_designs, family_scenarios, force_cap_binds_case, force_quantum,
    frozen_controller_feasible, gravity, max_quanta, relaxation_upper_bound, run_family_pilot,
    solve_grid_optimum, sqrt3_lower, sqrt3_upper, worked_case,
};
use frob_core::json::{self, Limits as JsonLimits};

#[test]
fn energy_balance_worked_case() {
    // Verify rational sqrt(3) enclosure brackets sqrt(3) strictly outward.
    let lo = sqrt3_lower();
    let hi = sqrt3_upper();
    assert!(lo * lo < Rat::from_int(3));
    assert!(hi * hi > Rat::from_int(3));

    let (d, s) = worked_case();
    let (mc, pc, uc) = relaxation_upper_bound(d, s, RelaxationMode::Complete, Rat::one());
    let (mi, pi, ui) = relaxation_upper_bound(d, s, RelaxationMode::IncompleteNoRunUp, Rat::one());

    // Exact closed-form denominators: g*h = 19.62 = 981/50; v^2/2 = 9/8 = 1.125;
    // 19.62 - 1.125 = 18.495 = 3699/200.
    assert_eq!(mc, Rat::from_int(300) / Rat::new(3699, 200));
    assert_eq!(mc.format_decimal_nearest(4), "16.2206");
    assert_eq!(pc.format_decimal_nearest(2), "6.22");
    assert_eq!(uc.format_decimal_nearest(3), "0.622");

    // Incomplete: 300 / 19.62 = 15.2905... kg -> p = 5.29 kg -> U = 0.529.
    assert_eq!(mi, Rat::from_int(300) / Rat::new(981, 50));
    assert_eq!(mi.format_decimal_nearest(4), "15.2905");
    assert_eq!(pi.format_decimal_nearest(2), "5.29");
    assert_eq!(ui.format_decimal_nearest(3), "0.529");
}

#[test]
fn run_up_feasible() {
    let (d, s) = worked_case();
    let payload = Rat::from_int(6);
    let m_total = d.body_mass + payload;
    assert_eq!(m_total, Rat::from_int(16));

    // Climb potential energy: 16 * 9.81 * 2 = 313.92 J.
    let climb_energy = m_total * gravity() * s.height;
    assert_eq!(climb_energy, Rat::new(31_392, 100));

    // Available energy with run-up: 300 + (1/2) * 16 * (3/2)^2 = 300 + 18 = 318 J.
    let available = d.stored_energy + m_total * s.v_max * s.v_max / Rat::from_int(2);
    assert_eq!(available, Rat::from_int(318));
    assert!(climb_energy <= available);

    assert!(
        dp_payload_feasible(d, s, payload),
        "p = 6 kg must be feasible on discretized plant with run-up"
    );
    assert!(
        frozen_controller_feasible(d, s, payload),
        "frozen controller must also achieve p = 6 kg on worked case"
    );
}

#[test]
fn dp_matches_closed_form_lossless() {
    // 1. Worked case: E = 300 J, F_max = 120 N, h = 2 m -> q = 1.875 J, 160 quanta = 300 J exact.
    let (wk_d, wk_s) = worked_case();
    let q_wk = force_quantum(wk_d, wk_s);
    assert_eq!(q_wk, Rat::new(15, 8)); // 1.875 J
    assert_eq!(max_quanta(wk_d, wk_s), 160);
    let (wk_ok, wk_p_star, wk_u_star) =
        solve_grid_optimum(Rat::one(), |p| dp_payload_feasible(wk_d, wk_s, p));
    assert!(wk_ok);
    assert_eq!(wk_p_star, Rat::new(622, 100));
    assert_eq!(wk_u_star, Rat::new(622, 1000));

    // 2. Quantized stored energy case: E = 200 J, F_max = 120 N, h = 1 m ->
    //    q = 120/128 = 15/16 = 0.9375 J; floor(200 / 0.9375) = 213 quanta = 199.6875 J.
    let q_design = Design {
        index: 0,
        body_mass: Rat::from_int(10),
        stored_energy: Rat::from_int(200),
        force_cap: Rat::from_int(120),
    };
    let q_scenario = Scenario {
        index: 0,
        height: Rat::from_int(1),
        v_max: Rat::zero(),
        rolling_c: Rat::zero(),
    };
    let q_step = force_quantum(q_design, q_scenario);
    assert_eq!(q_step, Rat::new(15, 16));
    let quanta = max_quanta(q_design, q_scenario);
    assert_eq!(quanta, 213);
    let spendable_e = q_step * Rat::from_int(quanta as i128);
    assert_eq!(spendable_e, Rat::new(3195, 16)); // 199.6875 J

    // Check every c = 0 pair where force cap does not bind: DP optimum equals grid floor
    // of energy-balance payload using spendable quantized energy floor(E/q)*q, and complete
    // upper bound (computed with E) always bounds U*.
    let designs = family_designs();
    let scenarios = family_scenarios();
    let mut checked = 0usize;
    for &s in &scenarios {
        if s.rolling_c != Rat::zero() {
            continue;
        }
        for &d in &designs {
            let force_work = d.force_cap * s.height * Rat::from_int(2);
            if force_work < d.stored_energy {
                continue;
            }
            let q = force_quantum(d, s);
            let q_max = max_quanta(d, s);
            let e_spend = q * Rat::from_int(q_max as i128);
            let denom = gravity() * s.height - s.v_max * s.v_max / Rat::from_int(2);
            let p_closed_raw = e_spend / denom - d.body_mass;
            let expected_hundredths = if p_closed_raw.is_negative() {
                None
            } else {
                let fl = (p_closed_raw * Rat::from_int(100)).floor_int().min(1000);
                Some(Rat::new(fl, 100))
            };

            let (dp_ok, dp_p, dp_u) =
                solve_grid_optimum(Rat::one(), |p| dp_payload_feasible(d, s, p));
            let (_, _, u_comp) = relaxation_upper_bound(d, s, RelaxationMode::Complete, Rat::one());

            // Also verify force-cap doesn't choke intermediate segments before comparing.
            let min_seg_drive = d.force_cap * (s.height / Rat::from_int(32));
            let seg_grav = (d.body_mass + dp_p) * gravity() * (s.height / Rat::from_int(64));
            if min_seg_drive >= seg_grav {
                match expected_hundredths {
                    None => assert!(!dp_ok, "expected infeasible for {:?} {:?}", d.id(), s.id()),
                    Some(exp_p) => {
                        assert!(dp_ok);
                        assert_eq!(
                            dp_p,
                            exp_p,
                            "lossless DP mismatch for {} {}",
                            d.id(),
                            s.id()
                        );
                    }
                }
            }
            if dp_ok {
                assert!(
                    dp_u <= u_comp,
                    "complete bound must dominate DP optimum on {} {}",
                    d.id(),
                    s.id()
                );
            }
            checked += 1;
        }
    }
    assert!(checked > 100, "must verify substantial lossless subset");
}

#[test]
fn force_cap_binds() {
    let (design, scenario) = force_cap_binds_case();
    let denom = gravity() * scenario.height - scenario.v_max * scenario.v_max / Rat::from_int(2);
    assert_eq!(denom, Rat::new(3699, 200)); // 18.495

    // Energy-only payload would allow 300 / 18.495 - 12 = 4.2206... kg.
    let p_energy_only = design.stored_energy / denom - design.body_mass;
    assert_eq!(p_energy_only.format_decimal_nearest(2), "4.22");

    // Force cap F_max * 2h = 60 * 4 = 240 J allows M <= 240 / 18.495 = 12.97648... kg -> p <= 0.9765 kg.
    let (m_max, p_cap, u_comp) =
        relaxation_upper_bound(design, scenario, RelaxationMode::Complete, Rat::one());
    assert_eq!(m_max, Rat::from_int(240) / denom);
    assert_eq!(m_max.format_decimal_nearest(3), "12.976");
    assert_eq!(u_comp.format_decimal_nearest(4), "0.0976");
    assert!(p_cap < Rat::from_int(1));

    let (ok, p_star, u_star) =
        solve_grid_optimum(Rat::one(), |p| dp_payload_feasible(design, scenario, p));
    assert!(ok);
    assert!(p_star <= Rat::new(97, 100));
    assert!(p_star < p_energy_only);
    assert!(u_star <= u_comp);
}

#[test]
fn no_false_stop_complete() {
    let designs = family_designs();
    let scenarios = family_scenarios();
    assert_eq!(designs.len() * scenarios.len(), 576);

    let run = run_family_pilot(
        &designs,
        &scenarios,
        Rat::one(),
        ControllerProvenance::Frozen,
    );
    assert_eq!(run.pairs.len(), 576);
    assert_eq!(run.upper_below_optimum_complete, 0);
    assert_eq!(run.lower_above_optimum, 0);
    assert!(
        run.false_stops_complete.is_empty(),
        "complete relaxation must have zero false stops, got {}",
        run.false_stops_complete.len()
    );
    assert!(!run.worked_complete_false_stop_vs_060);
    assert!(!run.falsifier_triggered_complete);
    assert!(run.passes_soundness(RelaxationMode::Complete));
    assert!(run.first_violating_pair(RelaxationMode::Complete).is_none());
    assert!(run.sound_stops_complete > 0);
}

#[test]
fn false_stop_incomplete() {
    let designs = family_designs();
    let scenarios = family_scenarios();
    let run = run_family_pilot(
        &designs,
        &scenarios,
        Rat::one(),
        ControllerProvenance::Frozen,
    );
    assert!(
        run.worked_incomplete_false_stop_vs_060,
        "incomplete relaxation must issue a false stop on worked case against L_c = 0.60"
    );
    assert!(
        !run.false_stops_incomplete.is_empty(),
        "incomplete relaxation must produce at least one false stop across the 576-pair family"
    );
    assert!(
        run.first_violating_pair(RelaxationMode::IncompleteNoRunUp)
            .is_some(),
        "incomplete relaxation must name the first violating pair"
    );
    assert!(
        !run.passes_soundness(RelaxationMode::IncompleteNoRunUp),
        "incomplete relaxation must fail soundness check"
    );
}

#[test]
fn frozen_controller_below_optimum() {
    let designs = family_designs();
    let scenarios = family_scenarios();
    let run = run_family_pilot(
        &designs,
        &scenarios,
        Rat::one(),
        ControllerProvenance::Frozen,
    );
    assert_eq!(run.lower_above_optimum, 0);
    for pair in &run.pairs {
        if pair.frozen_feasible {
            assert!(
                pair.dp_feasible && pair.l_utility <= pair.u_star,
                "frozen controller exceeded DP optimum on {} {}",
                pair.design.id(),
                pair.scenario.id()
            );
        }
    }

    // Second negative control: a controller tuned after seeing the scenario must be flagged.
    let tuned = run_family_pilot(
        &designs[..2],
        &scenarios[..2],
        Rat::one(),
        ControllerProvenance::TunedAfterSeeingScenario,
    );
    assert!(!tuned.controller_provenance_valid);
    assert!(!tuned.passes_soundness(RelaxationMode::Complete));
}

#[test]
fn metamorphic_scaling_and_zero_vmax() {
    // 1. Scaling E, F_max, m_b, and the payload grid uniformly by k = 2 leaves every
    //    utility ratio U*, L, U_complete, U_incomplete, and label identical.
    let k = Rat::from_int(2);
    let base_designs = family_designs();
    let scaled_designs: Vec<Design> = base_designs.iter().map(|d| d.scaled(k)).collect();
    let scenarios = family_scenarios();

    let sub_d_base = &base_designs[..6];
    let sub_d_scaled = &scaled_designs[..6];
    let sub_s = &scenarios[..6];

    let r_base = run_family_pilot(sub_d_base, sub_s, Rat::one(), ControllerProvenance::Frozen);
    let r_scaled = run_family_pilot(sub_d_scaled, sub_s, k, ControllerProvenance::Frozen);

    assert_eq!(r_base.pairs.len(), r_scaled.pairs.len());
    for (a, b) in r_base.pairs.iter().zip(r_scaled.pairs.iter()) {
        assert_eq!(a.dp_feasible, b.dp_feasible);
        assert_eq!(a.p_star * k, b.p_star);
        assert_eq!(a.u_star, b.u_star);
        assert_eq!(a.l_utility, b.l_utility);
        assert_eq!(a.u_complete, b.u_complete);
        assert_eq!(a.u_incomplete, b.u_incomplete);
        assert_eq!(a.label_complete, b.label_complete);
        assert_eq!(a.label_incomplete, b.label_incomplete);
    }
    assert_eq!(r_base.sound_stops_complete, r_scaled.sound_stops_complete);
    assert_eq!(
        r_base.false_stops_incomplete.len(),
        r_scaled.false_stops_incomplete.len()
    );

    // 2. When v_max == 0, complete and incomplete relaxations coincide identically.
    for &s in &scenarios {
        if s.v_max != Rat::zero() {
            continue;
        }
        for &d in &base_designs {
            let (_, _, uc) = relaxation_upper_bound(d, s, RelaxationMode::Complete, Rat::one());
            let (_, _, ui) =
                relaxation_upper_bound(d, s, RelaxationMode::IncompleteNoRunUp, Rat::one());
            assert_eq!(uc, ui, "v_max = 0 must make both relaxations identical");
        }
    }
}

#[test]
fn report_determinism_d0() {
    let designs = family_designs();
    let scenarios = family_scenarios();
    let r1 = run_family_pilot(
        &designs,
        &scenarios,
        Rat::one(),
        ControllerProvenance::Frozen,
    );
    let r2 = run_family_pilot(
        &designs,
        &scenarios,
        Rat::one(),
        ControllerProvenance::Frozen,
    );

    let j1 = r1.to_canonical_json().expect("first JSON render");
    let j2 = r2.to_canonical_json().expect("second JSON render");
    assert_eq!(
        j1, j2,
        "pilot_utility_bracket.json must be D0 byte-identical"
    );
    json::admit(j1.as_bytes(), &JsonLimits::default()).expect("strict JSON admission");

    let m1 = r1.render_markdown_report();
    let m2 = r2.render_markdown_report();
    assert_eq!(
        m1, m2,
        "utility_bracket.md report must be D0 byte-identical"
    );
    assert!(m1.contains("stage_speedup = 1 / ((1 - x) + y)"));
    assert!(m1.contains("313.92 J"));
    assert!(m1.contains("318.00 J"));
}
