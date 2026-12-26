#![forbid(unsafe_code)]

//! Unit tests for exact docking and stance mission solvers (`RC2-24`, `BD-129`, `BD-130`):
//! - Independent brute-force verification on small games and stance grids
//! - All 10 required Known Answers (KA-023, 025, 026, 036, 098, 099, 103, 105, 205, 224)
//! - Strict vs weak boundary behavior (`eps = 5/16` and `b = 3/14 m`)
//! - Quantifier reversal on both docking and stance with plain-English echo verification
//! - Budget stop (`SafeModeOutcome::PreserveUnresolvedRemainder`)
//! - Out-of-range refusals (never clamped) and negative control #2 (merged observations)

use frob_core::proof::Ratio;
use frob_mission::SafeModeOutcome;
use frob_mission::doc::{
    DockingSpec, ExactMissionDoc, MissionBody, MissionTemplate, ParamRange, QuantifierOrder,
    StanceSpec,
};
use frob_mission::docking::{
    AliasReason, DockingPointVerdict, DockingPolicyWitness, ObservationBranch, TwoBranchThreshold,
    WorldTrajectory, exact_command_bound_threshold, exact_commands_for_gain,
    exact_docking_error_threshold, replay_three_ticks, rest_terminal_error_lb_pair,
    rest_terminal_error_lb_single, solve_docking_family, solve_docking_point,
    uniform_separation_margin_inf_for_cell, uniform_winning_probe_set_for_cell,
    verify_emitted_policy, verify_emitted_policy_on_cell,
};
use frob_mission::rat::{
    RatInterval, RatIntervalSet, rat_abs, rat_add, rat_div, rat_inv, rat_mul, rat_neg, rat_sub,
};
use frob_mission::stance::{
    BoxLpOutcome, StanceFarkasCertificateSpec, StancePerLoadWitness, StanceSolveResult,
    normalized_rect_matrix, solve_box_lp_exact, solve_stance_family,
};

fn q(n: i128, d: i128) -> Ratio {
    Ratio::new(n, d).expect("valid rational")
}

/// Independent brute-force oracle for 2-gain docking over a rational grid of candidate probes.
/// Checks whether ANY candidate probe `p` on a 1/128-resolution grid inside `[-U, U]` yields
/// valid `|u_k| <= U` commands for both gains AND strictly separated readings when `t_arr <= 1`.
fn brute_force_docking_two_gain(g1: Ratio, g2: Ratio, u: Ratio, eps: Ratio, t_arr: Ratio) -> bool {
    if t_arr > Ratio::one() {
        return false;
    }
    let steps = 256_i128;
    for k in -steps..=steps {
        let frac = q(k, steps);
        let p = rat_mul(u, frac).unwrap();
        let c1 = exact_commands_for_gain(g1, p).unwrap();
        let c2 = exact_commands_for_gain(g2, p).unwrap();
        let ok1 = c1.iter().all(|&c| rat_abs(c).unwrap() <= u);
        let ok2 = c2.iter().all(|&c| rat_abs(c).unwrap() <= u);
        if !(ok1 && ok2) {
            continue;
        }
        let v1 = rat_mul(g1, p).unwrap();
        let v2 = rat_mul(g2, p).unwrap();
        let r1_hi = rat_add(v1, eps).unwrap();
        let r1_lo = rat_sub(v1, eps).unwrap();
        let r2_hi = rat_add(v2, eps).unwrap();
        let r2_lo = rat_sub(v2, eps).unwrap();
        if r1_hi < r2_lo || r2_hi < r1_lo {
            return true;
        }
    }
    false
}

#[test]
fn docking_solver_matches_brute_force_grid_and_exact_strictness_boundary() {
    let gains = [q(1, 1), q(2, 1)];
    for u in [q(1, 2), q(5, 8), q(3, 4), q(7, 8), q(1, 1)] {
        let eps_star = exact_docking_error_threshold(&gains, u).unwrap().unwrap();
        // Exact closed formula for {1, 2}: eps* = (U + 1/2) / 4.
        let expected_star = rat_div(rat_add(u, q(1, 2)).unwrap(), q(4, 1)).unwrap();
        assert_eq!(eps_star, expected_star);

        for eps in [
            q(0, 1),
            q(1, 16),
            q(1, 8),
            q(3, 16),
            q(1, 4),
            q(5, 16),
            q(3, 8),
            q(1, 2),
        ] {
            let mut steps = 0;
            let v = solve_docking_point(
                &gains,
                u,
                eps,
                q(1, 1),
                false,
                QuantifierOrder::JointForAllWorlds,
                &mut steps,
                None,
            )
            .unwrap();
            let solver_ok = matches!(v, DockingPointVerdict::Included(_));
            let bf_ok = brute_force_docking_two_gain(gains[0], gains[1], u, eps, q(1, 1));
            assert_eq!(
                solver_ok,
                eps < eps_star,
                "exact strictness mismatch at U={u}, eps={eps}, eps*={eps_star}"
            );
            assert_eq!(solver_ok, bf_ok, "brute-force mismatch at U={u}, eps={eps}");
            if let DockingPointVerdict::Included(wit) = v {
                verify_emitted_policy(&gains, u, eps, q(1, 1), &wit)
                    .expect("emitted policy must replay cleanly for every gain and error endpoint");
                for traj in &wit.trajectories {
                    let (pos, vel) = replay_three_ticks(traj.gain, &traj.commands).unwrap();
                    assert_eq!(pos, Ratio::one());
                    assert_eq!(vel, Ratio::zero());
                    assert!(traj.commands.iter().all(|&c| rat_abs(c).unwrap() <= u));
                }
            }
        }
    }
}

#[test]
fn docking_known_answers_ka023_025_026_036_098_099_103_105_205() {
    // KA-023: U = 3/4, eps = 0, on-time -> probe = 1/4, g=1: (1/4, 1/2, -3/4), g=2: (1/4, 0, -1/4).
    let ka023 = solve_docking_family(
        &DockingSpec::default_fixture(),
        QuantifierOrder::JointForAllWorlds,
        None,
    )
    .unwrap();
    assert_eq!(ka023.included.len(), 1);
    assert!(ka023.excluded.is_empty());
    let DockingPointVerdict::Included(w23) = &ka023.included[0].verdict else {
        panic!("KA-023 must be included");
    };
    assert_eq!(w23.probe, q(1, 4));
    assert_eq!(w23.trajectories[0].commands, [q(1, 4), q(1, 2), q(-3, 4)]);
    assert_eq!(w23.trajectories[1].commands, [q(1, 4), q(0, 1), q(-1, 4)]);

    // KA-025 & KA-205: packet arrives late (t=3 > 1) -> excluded (`LatePacket`).
    let mut late = DockingSpec::default_fixture();
    late.packet_arrival_time = q(3, 1);
    let ka025 = solve_docking_family(&late, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert!(ka025.included.is_empty());
    assert_eq!(ka025.excluded.len(), 1);
    let DockingPointVerdict::Excluded(r25) = &ka025.excluded[0].verdict else {
        panic!("KA-025 must be excluded");
    };
    assert_eq!(r25.reason, AliasReason::LatePacket);
    assert_eq!((r25.gain_a, r25.gain_b), (q(1, 1), q(2, 1)));
    assert_eq!(r25.worst_case_position_error_lb_m, q(1, 3));

    // KA-098 & KA-105: Reversed quantifiers on late packet (`forall worlds exists policy`)
    // flips answer to INCLUDED (F(V) strict subset of intersection of F({w})), and echo differs!
    let ka098_rev = solve_docking_family(&late, QuantifierOrder::PerWorldExists, None).unwrap();
    assert_eq!(ka098_rev.included.len(), 1);
    assert!(ka098_rev.excluded.is_empty());
    assert_ne!(ka025.quantifier_echo, ka098_rev.quantifier_echo);
    assert!(ka098_rev.quantifier_echo.contains("REVERSED"));

    // KA-026 & KA-036: third gain 33/32 admitted at eps = 1/64 -> excluded on (1, 33/32),
    // worst-case position error lower bound == 1/65 m.
    let mut g3 = DockingSpec::default_fixture();
    g3.gains = vec![q(1, 1), q(33, 32), q(2, 1)];
    g3.reading_error = ParamRange::point(q(1, 64));
    let ka026 = solve_docking_family(&g3, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert!(ka026.included.is_empty());
    assert_eq!(ka026.excluded.len(), 1);
    let DockingPointVerdict::Excluded(r26) = &ka026.excluded[0].verdict else {
        panic!("KA-026 must be excluded");
    };
    assert_eq!(r26.reason, AliasReason::ObservationOverlap);
    assert_eq!((r26.gain_a, r26.gain_b), (q(1, 1), q(33, 32)));
    assert_eq!(r26.worst_case_position_error_lb_m, q(1, 65));

    // KA-099: Strictness at U = 3/4, eps = 5/16 -> residual == 0 -> EXCLUDED, witness reading 15/16.
    let mut boundary = DockingSpec::default_fixture();
    boundary.reading_error = ParamRange::point(q(5, 16));
    let ka099 = solve_docking_family(&boundary, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert!(ka099.included.is_empty());
    assert_eq!(ka099.excluded.len(), 1);
    let DockingPointVerdict::Excluded(r99) = &ka099.excluded[0].verdict else {
        panic!("KA-099 must be excluded at exact boundary eps = 5/16");
    };
    assert_eq!(r99.separation_residual, Ratio::zero());
    assert_eq!(r99.witness_probe, q(5, 8));
    assert_eq!(r99.shared_reading, q(15, 16));
    assert_eq!(r99.worst_case_position_error_lb_m, Ratio::zero());

    // Range split across eps in [0, 1/2] splits cleanly at open/closed boundary 5/16.
    let mut range_spec = DockingSpec::default_fixture();
    range_spec.reading_error = ParamRange::new(q(0, 1), q(1, 2), "/eps").unwrap();
    let split =
        solve_docking_family(&range_spec, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert_eq!(split.included.len(), 1);
    assert_eq!(split.excluded.len(), 1);
    assert_eq!(split.included[0].interval.hi, q(5, 16));
    assert!(!split.included[0].interval.hi_closed);
    assert_eq!(split.excluded[0].interval.lo, q(5, 16));
    assert!(split.excluded[0].interval.lo_closed);
    let DockingPointVerdict::Excluded(r_split) = &split.excluded[0].verdict else {
        panic!("expected excluded cell on [5/16, 1/2]");
    };
    assert_eq!(r_split.worst_case_position_error_lb_m, Ratio::zero());
    assert!(
        r_split.explanation.contains("representative point only"),
        "range cell explanation must scope numeric bound to representative point: {}",
        r_split.explanation
    );

    // KA-103: Polarity on eps < (U + 1/2)/4.
    let check_dock = |u: Ratio, eps: Ratio| -> bool {
        let mut s = 0;
        matches!(
            solve_docking_point(
                &[q(1, 1), q(2, 1)],
                u,
                eps,
                q(1, 1),
                false,
                QuantifierOrder::JointForAllWorlds,
                &mut s,
                None
            )
            .unwrap(),
            DockingPointVerdict::Included(_)
        )
    };
    // Inclusion at (3/4, 1/4) survives eps falling to 1/8 and U rising to 1.
    assert!(check_dock(q(3, 4), q(1, 4)));
    assert!(check_dock(q(3, 4), q(1, 8)));
    assert!(check_dock(q(1, 1), q(1, 4)));
    // Exclusion at (3/4, 3/8) survives eps rising to 1/2 and U falling to 1/2.
    assert!(!check_dock(q(3, 4), q(3, 8)));
    assert!(!check_dock(q(3, 4), q(1, 2)));
    assert!(!check_dock(q(1, 2), q(3, 8)));
    // Opposite moves flip (recheck required):
    assert!(!check_dock(q(3, 4), q(3, 8))); // eps rising from 1/4
    assert!(!check_dock(q(1, 2), q(1, 4))); // U falling from 3/4
    assert!(check_dock(q(3, 4), q(1, 8))); // eps falling from 3/8
    assert!(check_dock(q(1, 1), q(5, 16))); // U rising from 3/4 at eps=5/16
}

#[test]
fn docking_negative_control_merged_observations_makes_docking_impossible() {
    let mut merged = DockingSpec::default_fixture();
    merged.merge_observations = true;
    let res = solve_docking_family(&merged, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert!(res.included.is_empty());
    assert_eq!(res.excluded.len(), 1);
    let DockingPointVerdict::Excluded(refut) = &res.excluded[0].verdict else {
        panic!("merged observations must exclude docking");
    };
    assert_eq!(refut.reason, AliasReason::MergedObservations);
    assert_eq!(refut.worst_case_position_error_lb_m, q(1, 3));
}

fn best_rest_terminal_error_for_probe(
    ga: Ratio,
    gb: Ratio,
    u: Ratio,
    eps: Ratio,
    t_arr: Ratio,
    merged: bool,
    p: Ratio,
) -> Ratio {
    let neg_u = rat_neg(u).unwrap();
    let u1_lo = neg_u.max(rat_sub(neg_u, p).unwrap());
    let u1_hi = u.min(rat_sub(u, p).unwrap());
    let dg = rat_sub(gb, ga).unwrap();
    let two_eps = rat_add(eps, eps).unwrap();
    let separates =
        !merged && t_arr <= Ratio::one() && rat_mul(dg, rat_abs(p).unwrap()).unwrap() > two_eps;
    let two_p = rat_add(p, p).unwrap();
    if separates {
        let mut worst = Ratio::zero();
        for g in [ga, gb] {
            let u1_ideal = rat_sub(rat_inv(g).unwrap(), two_p).unwrap();
            let u1 = u1_ideal.max(u1_lo).min(u1_hi);
            let u2 = rat_neg(rat_add(p, u1).unwrap()).unwrap();
            let (x3, v3) = replay_three_ticks(g, &[p, u1, u2]).unwrap();
            assert_eq!(v3, Ratio::zero());
            let err = rat_abs(rat_sub(x3, Ratio::one()).unwrap()).unwrap();
            worst = worst.max(err);
        }
        worst
    } else {
        let s_star = rat_div(q(2, 1), rat_add(ga, gb).unwrap()).unwrap();
        let u1_ideal = rat_sub(s_star, two_p).unwrap();
        let u1 = u1_ideal.max(u1_lo).min(u1_hi);
        let u2 = rat_neg(rat_add(p, u1).unwrap()).unwrap();
        let (xa, va) = replay_three_ticks(ga, &[p, u1, u2]).unwrap();
        let (xb, vb) = replay_three_ticks(gb, &[p, u1, u2]).unwrap();
        assert_eq!(va, Ratio::zero());
        assert_eq!(vb, Ratio::zero());
        rat_abs(rat_sub(xa, Ratio::one()).unwrap())
            .unwrap()
            .max(rat_abs(rat_sub(xb, Ratio::one()).unwrap()).unwrap())
    }
}

#[test]
fn docking_excluded_rest_terminal_error_bounds_and_constructive_counterexamples() {
    // 1. Single-world & reversed-quantifier empty interval: g=3/4, U=1/2.
    // Controls (1/2, 0, -1/2) attain x3=3/4, v3=0 -> error 1/4 (never hard-coded 1).
    let single_cmds = [q(1, 2), q(0, 1), q(-1, 2)];
    assert!(single_cmds.iter().all(|&c| rat_abs(c).unwrap() <= q(1, 2)));
    assert_eq!(
        replay_three_ticks(q(3, 4), &single_cmds).unwrap(),
        (q(3, 4), q(0, 1))
    );
    assert_eq!(
        rest_terminal_error_lb_single(q(3, 4), q(1, 2)).unwrap(),
        q(1, 4)
    );
    assert_eq!(
        rest_terminal_error_lb_single(q(1, 1), q(0, 1)).unwrap(),
        q(1, 1)
    );
    assert_eq!(
        rest_terminal_error_lb_single(q(1, 1), q(3, 4)).unwrap(),
        q(0, 1)
    );

    for (gains, quantifiers) in [
        (vec![q(3, 4)], QuantifierOrder::JointForAllWorlds),
        (vec![q(3, 4)], QuantifierOrder::PerWorldExists),
        (vec![q(3, 4), q(2, 1)], QuantifierOrder::PerWorldExists),
    ] {
        let mut steps = 0;
        let v = solve_docking_point(
            &gains,
            q(1, 2),
            q(0, 1),
            q(1, 1),
            false,
            quantifiers,
            &mut steps,
            None,
        )
        .unwrap();
        let DockingPointVerdict::Excluded(refut) = v else {
            panic!("expected excluded verdict for {gains:?} under {quantifiers:?}");
        };
        assert_eq!(refut.reason, AliasReason::EmptyProbeIntersection);
        assert_eq!(refut.worst_case_position_error_lb_m, q(1, 4));
    }

    // 2. KA-099 constructive separating counterexample: G={1,2}, U=3/4, eps=5/16, on-time.
    // Exact docking is strictly excluded, yet p=41/64 strictly separates and reaches rest with
    // error 1/16 < 1/3; p -> (5/8)+ drives the rest-terminal error infimum to 0 without attaining 0.
    let p99 = q(41, 64);
    let c99_g1 = [p99, q(-9, 32), q(-23, 64)];
    let c99_g2 = [p99, q(-3, 4), q(7, 64)];
    assert!(c99_g1.iter().all(|&c| rat_abs(c).unwrap() <= q(3, 4)));
    assert!(c99_g2.iter().all(|&c| rat_abs(c).unwrap() <= q(3, 4)));
    assert!(
        rat_add(rat_mul(q(1, 1), p99).unwrap(), q(5, 16)).unwrap()
            < rat_sub(rat_mul(q(2, 1), p99).unwrap(), q(5, 16)).unwrap()
    );
    assert_eq!(
        replay_three_ticks(q(1, 1), &c99_g1).unwrap(),
        (q(1, 1), q(0, 1))
    );
    assert_eq!(
        replay_three_ticks(q(2, 1), &c99_g2).unwrap(),
        (q(17, 16), q(0, 1))
    );
    for denom in [64_i128, 256, 1024] {
        let p_seq = rat_add(q(5, 8), q(1, denom)).unwrap();
        let err = best_rest_terminal_error_for_probe(
            q(1, 1),
            q(2, 1),
            q(3, 4),
            q(5, 16),
            q(1, 1),
            false,
            p_seq,
        );
        assert_eq!(err, q(4, denom));
    }

    // 3. Empty probe intersection with strictly separating probes:
    // (a) Single gain empty + second gain: {1/2, 4}, U=1/2, eps=0 -> 9/17 < 7/9 via p=15/34.
    let p_e1 = q(15, 34);
    let c_e1_a = [p_e1, q(1, 17), q(-1, 2)];
    let c_e1_b = [p_e1, q(-1, 2), q(1, 17)];
    assert!(c_e1_a.iter().all(|&c| rat_abs(c).unwrap() <= q(1, 2)));
    assert!(c_e1_b.iter().all(|&c| rat_abs(c).unwrap() <= q(1, 2)));
    assert_eq!(
        replay_three_ticks(q(1, 2), &c_e1_a).unwrap(),
        (q(8, 17), q(0, 1))
    );
    assert_eq!(
        replay_three_ticks(q(4, 1), &c_e1_b).unwrap(),
        (q(26, 17), q(0, 1))
    );
    let mut s = 0;
    let v_e1 = solve_docking_point(
        &[q(1, 2), q(4, 1)],
        q(1, 2),
        q(0, 1),
        q(1, 1),
        false,
        QuantifierOrder::JointForAllWorlds,
        &mut s,
        None,
    )
    .unwrap();
    let DockingPointVerdict::Excluded(r_e1) = v_e1 else {
        panic!("expected excluded for {{1/2, 4}}, U=1/2");
    };
    assert_eq!(r_e1.reason, AliasReason::EmptyProbeIntersection);
    assert_eq!(r_e1.worst_case_position_error_lb_m, q(9, 17));

    // (b) Both per-world intervals nonempty yet disjoint: {1, 4}, U=1/2, eps=0 -> 1/9 < 3/5 via p=7/18.
    let p_e2 = q(7, 18);
    let c_e2_a = [p_e2, q(1, 9), q(-1, 2)];
    let c_e2_b = [p_e2, q(-1, 2), q(1, 9)];
    assert!(c_e2_a.iter().all(|&c| rat_abs(c).unwrap() <= q(1, 2)));
    assert!(c_e2_b.iter().all(|&c| rat_abs(c).unwrap() <= q(1, 2)));
    assert_eq!(
        replay_three_ticks(q(1, 1), &c_e2_a).unwrap(),
        (q(8, 9), q(0, 1))
    );
    assert_eq!(
        replay_three_ticks(q(4, 1), &c_e2_b).unwrap(),
        (q(10, 9), q(0, 1))
    );
    let v_e2 = solve_docking_point(
        &[q(1, 1), q(4, 1)],
        q(1, 2),
        q(0, 1),
        q(1, 1),
        false,
        QuantifierOrder::JointForAllWorlds,
        &mut s,
        None,
    )
    .unwrap();
    let DockingPointVerdict::Excluded(r_e2) = v_e2 else {
        panic!("expected excluded for {{1, 4}}, U=1/2");
    };
    assert_eq!(r_e2.reason, AliasReason::EmptyProbeIntersection);
    assert_eq!(r_e2.worst_case_position_error_lb_m, q(1, 9));

    // (c) Empty probe intersection under late packet, merged channel, or all-alias eps=1 -> 7/9.
    for (eps, arr, merged) in [
        (q(0, 1), q(2, 1), false),
        (q(0, 1), q(1, 1), true),
        (q(1, 1), q(1, 1), false),
    ] {
        let v = solve_docking_point(
            &[q(1, 2), q(4, 1)],
            q(1, 2),
            eps,
            arr,
            merged,
            QuantifierOrder::JointForAllWorlds,
            &mut s,
            None,
        )
        .unwrap();
        let DockingPointVerdict::Excluded(r) = v else {
            panic!("expected excluded");
        };
        assert_eq!(r.worst_case_position_error_lb_m, q(7, 9));
    }

    // 4. Separating vs all-alias threshold sides, alias-beats-separating crossover, and cap-binding.
    // At {1, 2}, U=3/4, eps=23/64: p_sep=23/32 < 3/4 separates with error >= 3/8, yet aliasing
    // controls (0, 2/3, -2/3) attain 1/3 < 3/8!
    let alias_cmds = [q(0, 1), q(2, 3), q(-2, 3)];
    assert!(alias_cmds.iter().all(|&c| rat_abs(c).unwrap() <= q(3, 4)));
    assert_eq!(
        replay_three_ticks(q(1, 1), &alias_cmds).unwrap(),
        (q(2, 3), q(0, 1))
    );
    assert_eq!(
        replay_three_ticks(q(2, 1), &alias_cmds).unwrap(),
        (q(4, 3), q(0, 1))
    );

    let pair_table: [(Ratio, Ratio, Ratio, Ratio, Ratio, bool, Ratio); 10] = [
        // KA-099 strict boundary (separating infimum 0)
        (q(1, 1), q(2, 1), q(3, 4), q(5, 16), q(1, 1), false, q(0, 1)),
        // Separating beats alias (1/4 < 1/3)
        (
            q(1, 1),
            q(2, 1),
            q(3, 4),
            q(11, 32),
            q(1, 1),
            false,
            q(1, 4),
        ),
        // Exact crossover tie (1/3 == 1/3)
        (
            q(1, 1),
            q(2, 1),
            q(3, 4),
            q(17, 48),
            q(1, 1),
            false,
            q(1, 3),
        ),
        // Separating exists (3/8) but alias beats it (1/3 < 3/8)
        (
            q(1, 1),
            q(2, 1),
            q(3, 4),
            q(23, 64),
            q(1, 1),
            false,
            q(1, 3),
        ),
        // Exact all-alias boundary (dg*U == 2*eps)
        (q(1, 1), q(2, 1), q(3, 4), q(3, 8), q(1, 1), false, q(1, 3)),
        // Strictly all-alias (dg*U < 2*eps)
        (q(1, 1), q(2, 1), q(3, 4), q(1, 2), q(1, 1), false, q(1, 3)),
        // Cap-binding all-alias late/merged/on-time: {1/4, 1/2}, U=1/2 -> 1 - 2*(1/4)*(1/2) = 3/4 > 1/3
        (q(1, 4), q(1, 2), q(1, 2), q(0, 1), q(3, 1), false, q(3, 4)),
        (q(1, 4), q(1, 2), q(1, 2), q(0, 1), q(1, 1), true, q(3, 4)),
        (q(1, 4), q(1, 2), q(1, 2), q(1, 16), q(1, 1), false, q(3, 4)),
        // Single-empty + large gain: {3/4, 4}, U=1/2, eps=0 -> 11/35 > 1/4
        (
            q(3, 4),
            q(4, 1),
            q(1, 2),
            q(0, 1),
            q(1, 1),
            false,
            q(11, 35),
        ),
    ];
    for (ga, gb, u, eps, arr, merged, expected_lb) in pair_table {
        let computed = rest_terminal_error_lb_pair(ga, gb, u, eps, arr, merged).unwrap();
        assert_eq!(
            computed, expected_lb,
            "pair LB mismatch for ({ga}, {gb}), U={u}, eps={eps}, arr={arr}, merged={merged}"
        );
        let v = solve_docking_point(
            &[ga, gb],
            u,
            eps,
            arr,
            merged,
            QuantifierOrder::JointForAllWorlds,
            &mut s,
            None,
        )
        .unwrap();
        let DockingPointVerdict::Excluded(r) = v else {
            panic!(
                "expected excluded for ({ga}, {gb}), U={u}, eps={eps}, arr={arr}, merged={merged}"
            );
        };
        assert_eq!(r.worst_case_position_error_lb_m, expected_lb);

        // Independent soundness check over a rational probe grid in [-U, U].
        for k in -16_i128..=16 {
            let p = rat_mul(u, q(k, 16)).unwrap();
            let err = best_rest_terminal_error_for_probe(ga, gb, u, eps, arr, merged, p);
            assert!(
                err >= expected_lb,
                "probe {p} beat claimed LB {expected_lb} with {err} on ({ga}, {gb}), U={u}, eps={eps}"
            );
        }
    }

    // 5. Open upper command_bound range [1/2, 2/3) on {3/4, 1}, eps=0:
    // representative U=7/12 has exact LB 1/8, while interior U=11/18 has smaller LB 1/12,
    // so explanation must explicitly scope the numeric bound to the representative point.
    let mut u_range = DockingSpec::default_fixture();
    u_range.gains = vec![q(3, 4), q(1, 1)];
    u_range.command_bound = ParamRange::new(q(1, 2), q(3, 4), "/u").unwrap();
    u_range.reading_error = ParamRange::point(q(0, 1));
    let u_res = solve_docking_family(&u_range, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert_eq!(u_res.excluded.len(), 1);
    assert_eq!(u_res.excluded[0].representative_u, q(7, 12));
    let DockingPointVerdict::Excluded(r_ur) = &u_res.excluded[0].verdict else {
        panic!("expected excluded cell on [1/2, 2/3)");
    };
    assert_eq!(r_ur.worst_case_position_error_lb_m, q(1, 8));
    assert_eq!(
        rest_terminal_error_lb_pair(q(3, 4), q(1, 1), q(11, 18), q(0, 1), q(1, 1), false).unwrap(),
        q(1, 12)
    );
    assert!(
        r_ur.explanation.contains("representative point only")
            && r_ur.explanation.contains("[1/2, 2/3)"),
        "range cell explanation must disclaim uniformity over [1/2, 2/3): {}",
        r_ur.explanation
    );
}

fn fm_1d_feasible(constraints: &[(Ratio, Ratio, bool)]) -> bool {
    let mut lo: Option<(Ratio, bool)> = None;
    let mut hi: Option<(Ratio, bool)> = None;
    for &(a, b, strict) in constraints {
        if a.is_zero() {
            let ok = if strict {
                Ratio::zero() < b
            } else {
                Ratio::zero() <= b
            };
            if !ok {
                return false;
            }
        } else if a > Ratio::zero() {
            let v = rat_div(b, a).unwrap();
            let tighter = match hi {
                None => true,
                Some((cur, cur_s)) => v < cur || (v == cur && strict && !cur_s),
            };
            if tighter {
                hi = Some((v, strict));
            }
        } else {
            let v = rat_div(b, a).unwrap();
            let tighter = match lo {
                None => true,
                Some((cur, cur_s)) => v > cur || (v == cur && strict && !cur_s),
            };
            if tighter {
                lo = Some((v, strict));
            }
        }
    }
    if let (Some((l, ls)), Some((h, hs))) = (lo, hi)
        && (l > h || (l == h && (ls || hs)))
    {
        return false;
    }
    true
}

fn fm_project_last(constraints: &[(Vec<Ratio>, Ratio, bool)]) -> Vec<(Vec<Ratio>, Ratio, bool)> {
    let mut zero_c = Vec::new();
    let mut pos_c = Vec::new();
    let mut neg_c = Vec::new();
    for (coeffs, rhs, strict) in constraints {
        let (&a, rest) = coeffs.split_last().expect("non-empty row");
        if a.is_zero() {
            zero_c.push((rest.to_vec(), *rhs, *strict));
        } else if a > Ratio::zero() {
            let norm: Vec<Ratio> = rest.iter().map(|&c| rat_div(c, a).unwrap()).collect();
            pos_c.push((norm, rat_div(*rhs, a).unwrap(), *strict));
        } else {
            let na = rat_neg(a).unwrap();
            let norm: Vec<Ratio> = rest.iter().map(|&c| rat_div(c, na).unwrap()).collect();
            neg_c.push((norm, rat_div(*rhs, na).unwrap(), *strict));
        }
    }
    let mut out = zero_c;
    for (pc, pr, ps) in &pos_c {
        for (nc, nr, ns) in &neg_c {
            let sum_c: Vec<Ratio> = pc
                .iter()
                .zip(nc.iter())
                .map(|(&p, &n)| rat_add(p, n).unwrap())
                .collect();
            out.push((sum_c, rat_add(*pr, *nr).unwrap(), *ps || *ns));
        }
    }
    out
}

fn fm_feasible(constraints: Vec<(Vec<Ratio>, Ratio, bool)>, nvars: usize) -> bool {
    let mut cur = constraints;
    for _ in 0..(nvars - 1) {
        cur = fm_project_last(&cur);
        // Deduplicate exact identical rows, preferring strict when tied.
        let mut dedup: Vec<(Vec<Ratio>, Ratio, bool)> = Vec::with_capacity(cur.len());
        for row in cur {
            if let Some(existing) = dedup.iter_mut().find(|e| e.0 == row.0 && e.1 == row.1) {
                existing.2 |= row.2;
            } else {
                dedup.push(row);
            }
        }
        cur = dedup;
    }
    let c1: Vec<(Ratio, Ratio, bool)> = cur.into_iter().map(|(c, rhs, s)| (c[0], rhs, s)).collect();
    fm_1d_feasible(&c1)
}

/// Independent exact-rational linear-inequality oracle (Fourier-Motzkin projection over
/// primitive commands `(u_0, u_{1a}, u_{1b})` with `u_2 = -(u_0 + u_1)` and `x_3 = g*(2*u_0 + u_1)`).
/// Checks shared, positive-separating, AND negative-separating probe regimes without using
/// any closed-form bound formula.
fn fm_rest_terminal_pair_feasible(
    gains: [Ratio; 2],
    u: Ratio,
    eps: Ratio,
    t_arr: Ratio,
    merged: bool,
    t: Ratio,
    strict_t: bool,
) -> bool {
    let [ga, gb] = gains;
    let z = Ratio::zero();
    let one = Ratio::one();
    let neg_one = q(-1, 1);
    let two_ga = rat_add(ga, ga).unwrap();
    let two_gb = rat_add(gb, gb).unwrap();
    let neg_ga = rat_neg(ga).unwrap();
    let neg_gb = rat_neg(gb).unwrap();
    let neg_two_ga = rat_neg(two_ga).unwrap();
    let neg_two_gb = rat_neg(two_gb).unwrap();
    let one_plus_t = rat_add(one, t).unwrap();
    let t_minus_one = rat_sub(t, one).unwrap();

    // Regime A: shared (u0, u1)
    let shared = vec![
        (vec![one, z], u, false),
        (vec![neg_one, z], u, false),
        (vec![z, one], u, false),
        (vec![z, neg_one], u, false),
        (vec![one, one], u, false),
        (vec![neg_one, neg_one], u, false),
        (vec![two_ga, ga], one_plus_t, strict_t),
        (vec![neg_two_ga, neg_ga], t_minus_one, strict_t),
        (vec![two_gb, gb], one_plus_t, strict_t),
        (vec![neg_two_gb, neg_gb], t_minus_one, strict_t),
    ];
    if fm_feasible(shared, 2) {
        return true;
    }
    if merged || t_arr > one {
        return false;
    }

    let dg = rat_sub(gb, ga).unwrap();
    let neg_dg = rat_neg(dg).unwrap();
    let neg_two_eps = rat_neg(rat_add(eps, eps).unwrap()).unwrap();
    for sep_coeff in [neg_dg, dg] {
        // sep_coeff == -dg => dg*u0 > 2*eps (positive probe)
        // sep_coeff == +dg => -dg*u0 > 2*eps (negative probe)
        let sep = vec![
            (vec![one, z, z], u, false),
            (vec![neg_one, z, z], u, false),
            (vec![sep_coeff, z, z], neg_two_eps, true),
            (vec![z, one, z], u, false),
            (vec![z, neg_one, z], u, false),
            (vec![one, one, z], u, false),
            (vec![neg_one, neg_one, z], u, false),
            (vec![two_ga, ga, z], one_plus_t, strict_t),
            (vec![neg_two_ga, neg_ga, z], t_minus_one, strict_t),
            (vec![z, z, one], u, false),
            (vec![z, z, neg_one], u, false),
            (vec![one, z, one], u, false),
            (vec![neg_one, z, neg_one], u, false),
            (vec![two_gb, z, gb], one_plus_t, strict_t),
            (vec![neg_two_gb, z, neg_gb], t_minus_one, strict_t),
        ];
        if fm_feasible(sep, 3) {
            return true;
        }
    }
    false
}

#[test]
fn docking_independent_fm_oracle_and_reversed_open_upper_regressions() {
    // 1. Independent Fourier-Motzkin oracle verifies exact infimum property across shared,
    // positive-separating, AND negative-separating probe regimes (including p_sep < U/2):
    //   - strict `< lb` is INFEASIBLE (soundness),
    //   - `<= lb + 1/1_000_000` is FEASIBLE (exact infimum tightness).
    let eps_nudge = q(1, 1_000_000);
    let fm_cases = [
        // KA-099: infimum 0, NOT attained
        (
            q(1, 1),
            q(2, 1),
            q(3, 4),
            q(5, 16),
            q(1, 1),
            false,
            q(0, 1),
            false,
        ),
        // {1/2, 4}, U=1/2, eps=0: attained at p=15/34 -> 9/17
        (
            q(1, 2),
            q(4, 1),
            q(1, 2),
            q(0, 1),
            q(1, 1),
            false,
            q(9, 17),
            true,
        ),
        // {1, 4}, U=1/2, eps=0: attained at p=7/18 -> 1/9
        (
            q(1, 1),
            q(4, 1),
            q(1, 2),
            q(0, 1),
            q(1, 1),
            false,
            q(1, 9),
            true,
        ),
        // KA-026: all-alias -> attained 1/65
        (
            q(1, 1),
            q(33, 32),
            q(3, 4),
            q(1, 64),
            q(1, 1),
            false,
            q(1, 65),
            true,
        ),
        // Separating beats alias (infimum 1/4, open at p_sep=11/16)
        (
            q(1, 1),
            q(2, 1),
            q(3, 4),
            q(11, 32),
            q(1, 1),
            false,
            q(1, 4),
            false,
        ),
        // Crossover tie (alias attains 1/3)
        (
            q(1, 1),
            q(2, 1),
            q(3, 4),
            q(17, 48),
            q(1, 1),
            false,
            q(1, 3),
            true,
        ),
        // Alias beats separating (1/3 < 3/8, alias attains 1/3)
        (
            q(1, 1),
            q(2, 1),
            q(3, 4),
            q(23, 64),
            q(1, 1),
            false,
            q(1, 3),
            true,
        ),
        // Open-upper vs closed U*=7/10 boundary at eps=3/10: U=7/10 -> 0 (unattained), U=3/5 -> 1/3 (attained)
        (
            q(1, 1),
            q(2, 1),
            q(7, 10),
            q(3, 10),
            q(1, 1),
            false,
            q(0, 1),
            false,
        ),
        (
            q(1, 1),
            q(2, 1),
            q(3, 5),
            q(3, 10),
            q(1, 1),
            false,
            q(1, 3),
            true,
        ),
        // Cap-binding late & merged
        (
            q(1, 4),
            q(1, 2),
            q(1, 2),
            q(0, 1),
            q(3, 1),
            false,
            q(3, 4),
            true,
        ),
        (
            q(1, 4),
            q(1, 2),
            q(1, 2),
            q(0, 1),
            q(1, 1),
            true,
            q(3, 4),
            true,
        ),
        // Negative-probe regime p_sep < U/2 (verify negative separating probes never beat LB)
        (
            q(10, 1),
            q(20, 1),
            q(1, 1),
            q(1, 1),
            q(1, 1),
            false,
            q(0, 1),
            true,
        ),
        (
            q(1, 2),
            q(10, 1),
            q(1, 1),
            q(1, 1),
            q(1, 1),
            false,
            q(9, 41),
            true,
        ),
        // U=0 boundary
        (
            q(1, 1),
            q(2, 1),
            q(0, 1),
            q(0, 1),
            q(1, 1),
            false,
            q(1, 1),
            true,
        ),
    ];
    assert_eq!(fm_cases.len(), 14);
    for (ga, gb, u, eps, arr, merged, expected_lb, expect_attained) in fm_cases {
        let lb = rest_terminal_error_lb_pair(ga, gb, u, eps, arr, merged).unwrap();
        assert_eq!(lb, expected_lb);
        assert!(
            !fm_rest_terminal_pair_feasible([ga, gb], u, eps, arr, merged, lb, true),
            "FM soundness violation: strict < {lb} feasible for ({ga}, {gb}), U={u}, eps={eps}"
        );
        let lb_plus = rat_add(lb, eps_nudge).unwrap();
        assert!(
            fm_rest_terminal_pair_feasible([ga, gb], u, eps, arr, merged, lb_plus, false),
            "FM tightness violation: <= {lb} + 1e-6 infeasible for ({ga}, {gb}), U={u}, eps={eps}"
        );
        assert_eq!(
            fm_rest_terminal_pair_feasible([ga, gb], u, eps, arr, merged, lb, false),
            expect_attained,
            "FM attainment mismatch for ({ga}, {gb}), U={u}, eps={eps}, lb={lb}"
        );
    }

    // 2. Reversed-quantifier (`PerWorldExists`) docking over `command_bound` and `reading_error` ranges.
    let mut rev_u = DockingSpec::default_fixture();
    rev_u.gains = vec![q(3, 4), q(2, 1)];
    rev_u.command_bound = ParamRange::new(q(1, 2), q(3, 4), "/u").unwrap();
    rev_u.reading_error = ParamRange::point(q(0, 1));
    let rev_u_res = solve_docking_family(&rev_u, QuantifierOrder::PerWorldExists, None).unwrap();
    assert_eq!(rev_u_res.excluded.len(), 1);
    assert_eq!(rev_u_res.included.len(), 1);
    assert!(rev_u_res.undecided.is_empty());
    assert_eq!(rev_u_res.excluded[0].interval.lo, q(1, 2));
    assert_eq!(rev_u_res.excluded[0].interval.hi, q(2, 3));
    assert!(!rev_u_res.excluded[0].interval.hi_closed);
    assert_eq!(rev_u_res.excluded[0].representative_u, q(7, 12));
    let DockingPointVerdict::Excluded(r_rev_u) = &rev_u_res.excluded[0].verdict else {
        panic!("expected excluded per-world cell on [1/2, 2/3)");
    };
    assert_eq!((r_rev_u.gain_a, r_rev_u.gain_b), (q(3, 4), q(3, 4)));
    assert_eq!(r_rev_u.worst_case_position_error_lb_m, q(1, 8));
    assert!(r_rev_u.explanation.contains("representative point only"));
    // Interior U=11/18 in [1/2, 2/3) attains strictly smaller error 1/12 < 1/8.
    assert_eq!(
        rest_terminal_error_lb_single(q(3, 4), q(11, 18)).unwrap(),
        q(1, 12)
    );
    // Included [2/3, 3/4] trajectories at rep_u=2/3 dominate every U in [2/3, 3/4].
    assert_eq!(rev_u_res.included[0].interval.lo, q(2, 3));
    assert!(rev_u_res.included[0].interval.lo_closed);
    let DockingPointVerdict::IncludedPerWorld(pw_inc) = &rev_u_res.included[0].verdict else {
        panic!("expected IncludedPerWorld on [2/3, 3/4]");
    };
    assert_eq!(pw_inc.trajectories.len(), 2);
    for t in &pw_inc.trajectories {
        assert!(t.commands.iter().all(|&c| rat_abs(c).unwrap() <= q(2, 3)));
        assert_eq!(
            replay_three_ticks(t.gain, &t.commands).unwrap(),
            (q(1, 1), q(0, 1))
        );
    }

    // Reversed-quantifier `reading_error` ranges: excluded when 2*g_min*U < 1 (lb=1/4), included
    // even beyond joint eps*=5/16 when 2*g_min*U >= 1.
    let mut rev_eps_exc = DockingSpec::default_fixture();
    rev_eps_exc.gains = vec![q(3, 4), q(2, 1)];
    rev_eps_exc.command_bound = ParamRange::point(q(1, 2));
    rev_eps_exc.reading_error = ParamRange::new(q(0, 1), q(1, 4), "/eps").unwrap();
    let rev_ee = solve_docking_family(&rev_eps_exc, QuantifierOrder::PerWorldExists, None).unwrap();
    assert_eq!(rev_ee.excluded.len(), 1);
    let DockingPointVerdict::Excluded(r_ee) = &rev_ee.excluded[0].verdict else {
        panic!("expected excluded per-world eps range");
    };
    assert_eq!(r_ee.worst_case_position_error_lb_m, q(1, 4));

    let mut rev_eps_inc = DockingSpec::default_fixture();
    rev_eps_inc.reading_error = ParamRange::new(q(0, 1), q(1, 2), "/eps").unwrap();
    let rev_ei = solve_docking_family(&rev_eps_inc, QuantifierOrder::PerWorldExists, None).unwrap();
    assert_eq!(rev_ei.included.len(), 1);
    assert!(rev_ei.excluded.is_empty());

    // 3. Open-upper boundary regression (#57045):
    // (a) On {1, 2}, U in [1/2, 1], eps = 3/10, exact threshold U*=7/10 is CLOSED on excluded
    // side so `solve_docking_family` emits closed [1/2, 7/10] at rep_u=7/10 with sound LB=0
    // (never open [1/2, 7/10) at midpoint 3/5 where LB jumps to 1/3 despite U=27/40 achieving 3/20).
    let mut u_closed = DockingSpec::default_fixture();
    u_closed.command_bound = ParamRange::new(q(1, 2), q(1, 1), "/u").unwrap();
    u_closed.reading_error = ParamRange::point(q(3, 10));
    let uc_res = solve_docking_family(&u_closed, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert_eq!(uc_res.excluded.len(), 1);
    assert_eq!(uc_res.excluded[0].interval.hi, q(7, 10));
    assert!(uc_res.excluded[0].interval.hi_closed);
    assert_eq!(uc_res.excluded[0].representative_u, q(7, 10));
    let DockingPointVerdict::Excluded(r_uc) = &uc_res.excluded[0].verdict else {
        panic!("expected closed excluded cell [1/2, 7/10]");
    };
    assert_eq!(r_uc.worst_case_position_error_lb_m, Ratio::zero());
    // Constructive replay at interior U=27/40 in (3/5, 7/10): p=5/8 separates (5/8 > 3/5) and
    // achieves rest-terminal error 3/20 << 1/3 (proving midpoint 3/5 bound 1/3 is false on (3/5, 7/10)).
    let p_int = q(5, 8);
    let c_int_1 = [p_int, q(-1, 4), q(-3, 8)];
    let c_int_2 = [p_int, q(-27, 40), q(1, 20)];
    assert!(c_int_1.iter().all(|&c| rat_abs(c).unwrap() <= q(27, 40)));
    assert!(c_int_2.iter().all(|&c| rat_abs(c).unwrap() <= q(27, 40)));
    assert_eq!(
        replay_three_ticks(q(1, 1), &c_int_1).unwrap(),
        (q(1, 1), q(0, 1))
    );
    assert_eq!(
        replay_three_ticks(q(2, 1), &c_int_2).unwrap(),
        (q(23, 20), q(0, 1))
    );
}

#[test]
fn stance_parametric_solver_finds_exact_3_14_boundary_and_matches_grid() {
    let spec = StanceSpec::default_fixture();
    let res = solve_stance_family(&spec, QuantifierOrder::JointForAllWorlds, None).unwrap();

    assert!(!res.budget_exhausted);
    assert_eq!(res.exact_boundary_m, Some(q(3, 14)));
    assert_eq!(res.boundary_included, Some(true));
    assert_eq!(res.included.len(), 1);
    assert_eq!(res.excluded.len(), 1);
    assert!(res.undecided.is_empty());

    // Included region: [3/14, 3/10] (closed at 3/14!)
    let inc = &res.included[0];
    assert_eq!(inc.interval.lo, q(3, 14));
    assert_eq!(inc.interval.hi, q(3, 10));
    assert!(inc.interval.lo_closed);
    assert!(inc.interval.hi_closed);

    // Excluded region: [1/6, 3/14) (open at 3/14!)
    let exc = &res.excluded[0];
    assert_eq!(exc.interval.lo, q(1, 6));
    assert_eq!(exc.interval.hi, q(3, 14));
    assert!(exc.interval.lo_closed);
    assert!(!exc.interval.hi_closed);

    // Independent grid check across 29 rational half-widths in [1/6, 3/10].
    let a_mat = normalized_rect_matrix();
    for num in 10..=25_i128 {
        let b = q(num, 60);
        if b < q(1, 6) || b > q(3, 10) {
            continue;
        }
        let v = rat_div(Ratio::one(), b).unwrap();
        let mut all_ok = true;
        for px in [-60_i128, 60] {
            for py in [-30_i128, 30] {
                let rhs = [
                    q(400, 1),
                    rat_div(q(px, 1), q(1, 3)).unwrap(),
                    rat_mul(q(py, 1), v).unwrap(),
                ];
                let mut steps = 0;
                let out = solve_box_lp_exact(
                    &a_mat,
                    &rhs,
                    &spec.force_floors_newton,
                    &spec.capacities_newton,
                    &mut steps,
                    None,
                )
                .unwrap();
                if !matches!(out, BoxLpOutcome::Feasible(_)) {
                    all_ok = false;
                }
            }
        }
        assert_eq!(all_ok, b >= q(3, 14), "grid check disagreement at b={b}");
    }
}

#[test]
fn stance_quantifier_reversal_flips_shifted_family_and_echoes_difference() {
    // Planted stance case: center shift dx in [-1/4, 1/4], load P_x in [-90, 90], W = 400,
    // a = 1/3, b = 1/4, capacity = 160.
    // - Joint (`exists dx forall loads`): max(|P_x - 400*dx|) >= 90 => P_x'/a >= 270 =>
    //   front pair needs (400+270)/2 = 335 > 320 -> EVERY dx EXCLUDED!
    // - Reversed (`forall loads exists dx`): picking dx = P_x / 400 makes P_x' = 0 -> INCLUDED!
    let mut spec = StanceSpec::default_fixture();
    spec.half_width_m = ParamRange::point(q(1, 4));
    spec.center_shift_x_m = ParamRange::new(q(-1, 4), q(1, 4), "/dx").unwrap();
    spec.load_px = [q(-90, 1), q(90, 1)];
    spec.load_py = [q(-10, 1), q(10, 1)];

    let joint = solve_stance_family(&spec, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert!(joint.included.is_empty());
    assert!(!joint.excluded.is_empty());

    let rev = solve_stance_family(&spec, QuantifierOrder::PerWorldExists, None).unwrap();
    assert_eq!(rev.included.len(), 1);
    assert!(rev.excluded.is_empty());
    assert_ne!(joint.quantifier_echo, rev.quantifier_echo);
    assert!(rev.quantifier_echo.contains("REVERSED"));
}

#[test]
fn ka224_polarity_all_twelve_moves_on_docking_and_stance() {
    // 6 surviving + 6 must-recheck moves across docking and stance (PO-LEMMA-03 / KA-224).
    let dock_ok = |gains: &[Ratio], u: Ratio, eps: Ratio| -> bool {
        let mut s = 0;
        matches!(
            solve_docking_point(
                gains,
                u,
                eps,
                q(1, 1),
                false,
                QuantifierOrder::JointForAllWorlds,
                &mut s,
                None
            )
            .unwrap(),
            DockingPointVerdict::Included(_)
        )
    };
    let stance_ok = |b: Ratio, cap: Ratio, py_max: Ratio| -> bool {
        let mut spec = StanceSpec::default_fixture();
        spec.half_width_m = ParamRange::point(b);
        spec.capacities_newton = [cap; 4];
        spec.load_py = [q(-py_max.numer(), py_max.denom() as i128), py_max];
        let res = solve_stance_family(&spec, QuantifierOrder::JointForAllWorlds, None).unwrap();
        !res.included.is_empty() && res.excluded.is_empty()
    };

    // Docking inclusion base: gains {1,2}, U=3/4, eps=1/4 -> true.
    assert!(dock_ok(&[q(1, 1), q(2, 1)], q(3, 4), q(1, 4)));
    // Surviving moves for inclusion: shrink world set, shrink eps, grow U.
    assert!(dock_ok(&[q(1, 1)], q(3, 4), q(1, 4)));
    assert!(dock_ok(&[q(1, 1), q(2, 1)], q(3, 4), q(1, 8)));
    assert!(dock_ok(&[q(1, 1), q(2, 1)], q(1, 1), q(1, 4)));
    // Must-recheck (flip) moves for inclusion: grow world set, grow eps, shrink U.
    assert!(!dock_ok(&[q(1, 1), q(33, 32), q(2, 1)], q(3, 4), q(1, 4)));
    assert!(!dock_ok(&[q(1, 1), q(2, 1)], q(3, 4), q(3, 8)));
    assert!(!dock_ok(&[q(1, 1), q(2, 1)], q(1, 2), q(1, 4)));

    // Stance inclusion base: b=1/4, cap=160, py=30 -> true; exclusion base: b=1/6, cap=160, py=30 -> false.
    assert!(stance_ok(q(1, 4), q(160, 1), q(30, 1)));
    assert!(!stance_ok(q(1, 6), q(160, 1), q(30, 1)));
    // Surviving moves for stance inclusion: grow b, grow cap, shrink load box.
    assert!(stance_ok(q(3, 10), q(160, 1), q(30, 1)));
    assert!(stance_ok(q(1, 4), q(200, 1), q(30, 1)));
    assert!(stance_ok(q(1, 4), q(160, 1), q(20, 1)));
    // Surviving moves for stance exclusion: shrink b, shrink cap, grow load box.
    assert!(!stance_ok(q(1, 8), q(160, 1), q(30, 1)));
    assert!(!stance_ok(q(1, 6), q(140, 1), q(30, 1)));
    assert!(!stance_ok(q(1, 6), q(160, 1), q(40, 1)));
}

#[test]
fn budget_stop_returns_partial_certified_and_honest_undecided_remainder() {
    // Docking range with tiny budget stops cleanly and marks remainder Undecided.
    let mut d = DockingSpec::default_fixture();
    d.reading_error = ParamRange::new(q(0, 1), q(1, 2), "/eps").unwrap();
    let d_res = solve_docking_family(&d, QuantifierOrder::JointForAllWorlds, Some(3)).unwrap();
    assert!(d_res.budget_exhausted);
    assert_eq!(
        d_res.safe_mode,
        Some(SafeModeOutcome::PreserveUnresolvedRemainder)
    );
    assert!(!d_res.undecided.is_empty());

    // Stance range with tight budget certifies excluded region first and marks remainder Undecided.
    let s = StanceSpec::default_fixture();
    let s_res = solve_stance_family(&s, QuantifierOrder::JointForAllWorlds, Some(10)).unwrap();
    assert!(s_res.budget_exhausted);
    assert_eq!(
        s_res.safe_mode,
        Some(SafeModeOutcome::PreserveUnresolvedRemainder)
    );
    assert!(
        !s_res.excluded.is_empty(),
        "excluded region certified before budget hit"
    );
    assert!(
        !s_res.undecided.is_empty(),
        "remainder preserved honestly as undecided"
    );
}

#[test]
fn mission_doc_refuses_out_of_range_inputs_without_clamping_and_roundtrips() {
    // Out of range command_bound > 1 refused, never clamped.
    let err =
        ExactMissionDoc::from_template(MissionTemplate::Docking, &["command_bound=2".to_owned()])
            .unwrap_err();
    assert_eq!(err.pointer, "/docking/command_bound");
    assert!(err.observed.contains('2'));

    // Negative reading_error refused.
    let err2 = ExactMissionDoc::from_template(
        MissionTemplate::Docking,
        &["reading_error=-1/4".to_owned()],
    )
    .unwrap_err();
    assert_eq!(err2.pointer, "/docking/reading_error");

    // Packet arriving before t=1 refused.
    let err3 = ExactMissionDoc::from_template(
        MissionTemplate::Docking,
        &["packet_arrival=1/2".to_owned()],
    )
    .unwrap_err();
    assert_eq!(err3.pointer, "/docking/packet_arrival_time");

    // Non-positive half_width refused.
    let err4 =
        ExactMissionDoc::from_template(MissionTemplate::Stance, &["half_width=0..3/10".to_owned()])
            .unwrap_err();
    assert_eq!(err4.pointer, "/stance/half_width_m");

    // Canonical JSON round-trip preserves exact rationals and quantifiers.
    let doc = ExactMissionDoc::from_template(
        MissionTemplate::Stance,
        &["half_width=1/6..3/10".to_owned(), "weight=400".to_owned()],
    )
    .unwrap();
    let bytes = doc.to_canonical_bytes().unwrap();
    let parsed = ExactMissionDoc::parse_json_bytes(bytes.as_bytes()).unwrap();
    assert_eq!(doc, parsed);
    assert!(matches!(parsed.body, MissionBody::Stance(_)));
}

#[test]
fn docking_three_gain_policy_uses_three_branches_and_rejects_bogus_two_branch() {
    // Regression for MistyBirch counterexample #1: gains {1, 3/2, 2}, U=3/4, eps=0, on-time.
    // A 2-branch threshold policy CANNOT dock all 3 gains (middle reading 3/8 fails replay).
    let gains = [q(1, 1), q(3, 2), q(2, 1)];
    let u = q(3, 4);
    let eps = q(0, 1);
    let mut steps = 0;
    let verdict = solve_docking_point(
        &gains,
        u,
        eps,
        q(1, 1),
        false,
        QuantifierOrder::JointForAllWorlds,
        &mut steps,
        None,
    )
    .unwrap();
    let DockingPointVerdict::Included(wit) = verdict else {
        panic!("3-gain on-time eps=0 docking must be mathematically solvable with 3 branches");
    };
    assert!(
        wit.two_branch.is_none(),
        "must never emit a 2-branch threshold policy for 3 distinct gains"
    );
    assert_eq!(wit.branches.len(), 3);
    verify_emitted_policy(&gains, u, eps, q(1, 1), &wit).unwrap();
    // Execute emitted policy directly on all 3 gains (including middle reading g=3/2 -> r=3/8).
    for &g in &gains {
        let r = rat_mul(g, wit.probe).unwrap();
        let cmds = wit.commands_for_reading(r, q(1, 1));
        assert!(cmds.iter().all(|&c| rat_abs(c).unwrap() <= u));
        assert_eq!(replay_three_ticks(g, &cmds).unwrap(), (q(1, 1), q(0, 1)));
    }
    // Constructing a bogus 2-branch witness on {1, 3/2, 2} MUST be rejected by verify_emitted_policy!
    let mut bogus = wit;
    bogus.two_branch = Some(TwoBranchThreshold {
        threshold: q(3, 8),
        without_packet: [q(0, 1), q(0, 1)],
        reading_le: [q(1, 2), q(-3, 4)],
        reading_gt: [q(0, 1), q(-1, 4)],
    });
    assert!(
        verify_emitted_policy(&gains, u, eps, q(1, 1), &bogus).is_err(),
        "bogus 2-branch policy on {{1, 3/2, 2}} must fail emitted-policy verification"
    );
}

#[test]
fn docking_command_bound_range_enforces_singleton_and_multi_gain_lower_bounds() {
    // Regression for MistyBirch counterexample #2a: singleton gain {3/4}, U in [1/2, 3/4], eps=0.
    // Exact threshold is U >= 1/(2*g) = 2/3 (excluded [1/2, 2/3) open, included [2/3, 3/4] closed).
    let (u_star_s, exc_closed_s) =
        exact_command_bound_threshold(&[q(3, 4)], q(0, 1), QuantifierOrder::JointForAllWorlds)
            .unwrap();
    assert_eq!(u_star_s, q(2, 3));
    assert!(!exc_closed_s);

    let mut singleton_spec = DockingSpec::default_fixture();
    singleton_spec.gains = vec![q(3, 4)];
    singleton_spec.command_bound = ParamRange::new(q(1, 2), q(3, 4), "/u").unwrap();
    singleton_spec.reading_error = ParamRange::point(q(0, 1));
    let s_res =
        solve_docking_family(&singleton_spec, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert_eq!(s_res.excluded.len(), 1);
    assert_eq!(s_res.included.len(), 1);
    assert_eq!(s_res.excluded[0].interval.lo, q(1, 2));
    assert_eq!(s_res.excluded[0].interval.hi, q(2, 3));
    assert!(s_res.excluded[0].interval.lo_closed);
    assert!(!s_res.excluded[0].interval.hi_closed);
    assert_eq!(s_res.included[0].interval.lo, q(2, 3));
    assert_eq!(s_res.included[0].interval.hi, q(3, 4));
    assert!(s_res.included[0].interval.lo_closed);
    assert!(s_res.included[0].interval.hi_closed);
    assert_eq!(s_res.included[0].representative_u, q(2, 3));

    // Regression for MistyBirch counterexample #2b: multi-gain {3/4, 1}, U in [1/2, 3/4], eps=0.
    // Here 1/(2*g_min) = 2/3 strictly exceeds (2/g_min - 1/g_max)/3 = 5/9.
    let (u_star_m, exc_closed_m) = exact_command_bound_threshold(
        &[q(3, 4), q(1, 1)],
        q(0, 1),
        QuantifierOrder::JointForAllWorlds,
    )
    .unwrap();
    assert_eq!(u_star_m, q(2, 3));
    assert!(!exc_closed_m);

    let mut multi_spec = DockingSpec::default_fixture();
    multi_spec.gains = vec![q(3, 4), q(1, 1)];
    multi_spec.command_bound = ParamRange::new(q(1, 2), q(3, 4), "/u").unwrap();
    multi_spec.reading_error = ParamRange::point(q(0, 1));
    let m_res =
        solve_docking_family(&multi_spec, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert_eq!(m_res.excluded.len(), 1);
    assert_eq!(m_res.included.len(), 1);
    assert_eq!(m_res.excluded[0].interval.hi, q(2, 3));
    assert!(!m_res.excluded[0].interval.hi_closed);
    assert_eq!(m_res.included[0].interval.lo, q(2, 3));
    assert!(m_res.included[0].interval.lo_closed);
    assert_eq!(m_res.included[0].representative_u, q(2, 3));

    // Verify grid points across [1/2, 3/4] agree with U >= 2/3 for both singleton and {3/4, 1}.
    for k in 12..=18_i128 {
        let u = q(k, 24);
        let mut st1 = 0;
        let v1 = solve_docking_point(
            &[q(3, 4)],
            u,
            q(0, 1),
            q(1, 1),
            false,
            QuantifierOrder::JointForAllWorlds,
            &mut st1,
            None,
        )
        .unwrap();
        assert_eq!(matches!(v1, DockingPointVerdict::Included(_)), u >= q(2, 3));
        let mut st2 = 0;
        let v2 = solve_docking_point(
            &[q(3, 4), q(1, 1)],
            u,
            q(0, 1),
            q(1, 1),
            false,
            QuantifierOrder::JointForAllWorlds,
            &mut st2,
            None,
        )
        .unwrap();
        assert_eq!(matches!(v2, DockingPointVerdict::Included(_)), u >= q(2, 3));
    }

    // Polarity dominance check on reading_error range [0, 1/4]: single emitted policy works at
    // BOTH eps=0 and eps=1/4 (representative must be 1/4, never 0!).
    let mut eps_range = DockingSpec::default_fixture();
    eps_range.reading_error = ParamRange::new(q(0, 1), q(1, 4), "/eps").unwrap();
    let er_res =
        solve_docking_family(&eps_range, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert_eq!(er_res.included.len(), 1);
    assert_eq!(er_res.included[0].representative_eps, q(1, 4));
    let DockingPointVerdict::Included(wit) = &er_res.included[0].verdict else {
        panic!("expected included policy");
    };
    verify_emitted_policy(&[q(1, 1), q(2, 1)], q(3, 4), q(1, 4), q(1, 1), wit).unwrap();
    verify_emitted_policy(&[q(1, 1), q(2, 1)], q(3, 4), q(0, 1), q(1, 1), wit).unwrap();
}

#[test]
fn docking_open_endpoints_cover_interior_without_false_witnesses() {
    // Regression for MistyBirch #54538 case 1:
    // On-time gains {1, 2}, U = 3/4, eps = 0..5/16 -> included [0, 5/16) must emit the
    // max-separator policy (p = 5/8, threshold = 15/16), NOT the zero-error p = 1/4 policy!
    let mut eps_open = DockingSpec::default_fixture();
    eps_open.reading_error = ParamRange::new(q(0, 1), q(5, 16), "/eps").unwrap();
    let e_res = solve_docking_family(&eps_open, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert_eq!(e_res.included.len(), 1);
    assert_eq!(e_res.excluded.len(), 1);
    assert_eq!(e_res.included[0].interval.lo, q(0, 1));
    assert_eq!(e_res.included[0].interval.hi, q(5, 16));
    assert!(!e_res.included[0].interval.hi_closed);
    assert_eq!(e_res.included[0].representative_eps, q(5, 32));
    let DockingPointVerdict::Included(ewit) = &e_res.included[0].verdict else {
        panic!("expected included witness on [0, 5/16)");
    };
    assert_eq!(ewit.probe, q(5, 8));
    assert_eq!(ewit.two_branch.as_ref().unwrap().threshold, q(15, 16));
    // Verify emitted policy at interior points including MistyBirch's g=1, eps=1/4, r=1/2
    // and arbitrarily close to 5/16!
    for eps_pt in [q(0, 1), q(1, 8), q(1, 4), q(31, 100), q(3124, 10000)] {
        verify_emitted_policy(&[q(1, 1), q(2, 1)], q(3, 4), eps_pt, q(1, 1), ewit).unwrap();
    }
    let cmds_g1_r_half = ewit.commands_for_reading(q(1, 2), q(1, 1));
    assert_eq!(
        replay_three_ticks(q(1, 1), &cmds_g1_r_half).unwrap(),
        (q(1, 1), q(0, 1))
    );

    // Regression for MistyBirch #54538 case 2:
    // On-time gains {1, 2}, eps = 3/10, U = 1/2..1 -> strict threshold U* = 7/10 (open on
    // included side). No constant policy covers (7/10, 1] uniformly (e.g. U=1 policy fails
    // at U=3/4). So [1/2, 7/10] is excluded, (7/10, 17/20) is honestly undecided, and
    // [17/20, 1] is uniformly included by ONE policy that succeeds at every U in [17/20, 1]!
    let mut u_open = DockingSpec::default_fixture();
    u_open.command_bound = ParamRange::new(q(1, 2), q(1, 1), "/u").unwrap();
    u_open.reading_error = ParamRange::point(q(3, 10));
    let u_res = solve_docking_family(&u_open, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert!(!u_res.budget_exhausted);
    assert_eq!(u_res.excluded.len(), 1);
    assert_eq!(u_res.excluded[0].interval.lo, q(1, 2));
    assert_eq!(u_res.excluded[0].interval.hi, q(7, 10));
    assert!(u_res.excluded[0].interval.hi_closed);
    assert_eq!(u_res.undecided.len(), 1);
    assert_eq!(u_res.undecided[0].interval.lo, q(7, 10));
    assert_eq!(u_res.undecided[0].interval.hi, q(17, 20));
    assert!(!u_res.undecided[0].interval.lo_closed);
    assert!(!u_res.undecided[0].interval.hi_closed);
    assert_eq!(u_res.included.len(), 1);
    assert_eq!(u_res.included[0].interval.lo, q(17, 20));
    assert_eq!(u_res.included[0].interval.hi, q(1, 1));
    assert!(u_res.included[0].interval.lo_closed);
    assert!(u_res.included[0].interval.hi_closed);
    assert_eq!(u_res.included[0].representative_u, q(17, 20));
    let DockingPointVerdict::Included(uwit) = &u_res.included[0].verdict else {
        panic!("expected included witness on [17/20, 1]");
    };
    // Single emitted policy MUST verify at EVERY interior U in [17/20, 1]!
    for u_pt in [q(17, 20), q(9, 10), q(19, 20), q(1, 1)] {
        verify_emitted_policy(&[q(1, 1), q(2, 1)], u_pt, q(3, 10), q(1, 1), uwit).unwrap();
    }
}

#[test]
fn docking_full_cell_uniform_sets_margins_and_infima_for_open_endpoints() {
    // 1. {3/4, 1}, eps = 0, U = [1/2, 3/4]: excluded [1/2, 2/3) separates representative LB 1/8
    // at U = 7/12 from exact cell infimum 0 at U_hi = 2/3; included [2/3, 3/4] is uniform.
    let mut u_3_4 = DockingSpec::default_fixture();
    u_3_4.gains = vec![q(3, 4), q(1, 1)];
    u_3_4.command_bound = ParamRange::new(q(1, 2), q(3, 4), "/u").unwrap();
    u_3_4.reading_error = ParamRange::point(q(0, 1));
    let res_3_4 = solve_docking_family(&u_3_4, QuantifierOrder::JointForAllWorlds, None).unwrap();
    let DockingPointVerdict::Excluded(refut_3_4) = &res_3_4.excluded[0].verdict else {
        panic!("expected excluded [1/2, 2/3)");
    };
    assert_eq!(res_3_4.excluded[0].representative_u, q(7, 12));
    assert_eq!(refut_3_4.worst_case_position_error_lb_m, q(1, 8));
    assert_eq!(refut_3_4.cell_worst_case_position_error_lb_m, Ratio::zero());
    let DockingPointVerdict::Included(wit_3_4) = &res_3_4.included[0].verdict else {
        panic!("expected included [2/3, 3/4]");
    };
    assert_eq!(
        wit_3_4.uniform_winning_probe_set.pieces,
        vec![RatInterval::point(q(2, 3))]
    );
    assert_eq!(wit_3_4.uniform_separation_margin_inf, Some(q(1, 6)));
    verify_emitted_policy_on_cell(
        &[q(3, 4), q(1, 1)],
        res_3_4.included[0].interval,
        RatInterval::point(Ratio::zero()),
        Ratio::one(),
        wit_3_4,
    )
    .unwrap();
    assert!(
        verify_emitted_policy_on_cell(
            &[q(3, 4), q(1, 1)],
            RatInterval::closed(q(1, 2), q(3, 4)).unwrap(),
            RatInterval::point(Ratio::zero()),
            Ratio::one(),
            wit_3_4,
        )
        .is_err()
    );

    // 2. {1, 2}, eps = 3/10: closed [1/2, 7/10] has cell infimum 0 while closed [1/2, 3/5]
    // attains cell infimum 1/3; included [17/20, 1] fails full-cell verification on (7/10, 1].
    let mut u_3_10 = DockingSpec::default_fixture();
    u_3_10.command_bound = ParamRange::new(q(1, 2), q(1, 1), "/u").unwrap();
    u_3_10.reading_error = ParamRange::point(q(3, 10));
    let res_3_10 = solve_docking_family(&u_3_10, QuantifierOrder::JointForAllWorlds, None).unwrap();
    let DockingPointVerdict::Excluded(refut_710) = &res_3_10.excluded[0].verdict else {
        panic!("expected excluded [1/2, 7/10]");
    };
    assert_eq!(refut_710.worst_case_position_error_lb_m, Ratio::zero());
    assert_eq!(refut_710.cell_worst_case_position_error_lb_m, Ratio::zero());
    let DockingPointVerdict::Included(wit_1720) = &res_3_10.included[0].verdict else {
        panic!("expected included [17/20, 1]");
    };
    assert!(
        verify_emitted_policy_on_cell(
            &[q(1, 1), q(2, 1)],
            RatInterval::new(q(7, 10), q(1, 1), false, true).unwrap(),
            RatInterval::point(q(3, 10)),
            Ratio::one(),
            wit_1720,
        )
        .is_err()
    );

    let mut u_3_5 = DockingSpec::default_fixture();
    u_3_5.command_bound = ParamRange::new(q(1, 2), q(3, 5), "/u").unwrap();
    u_3_5.reading_error = ParamRange::point(q(3, 10));
    let res_3_5 = solve_docking_family(&u_3_5, QuantifierOrder::JointForAllWorlds, None).unwrap();
    let DockingPointVerdict::Excluded(refut_35) = &res_3_5.excluded[0].verdict else {
        panic!("expected excluded [1/2, 3/5]");
    };
    assert_eq!(refut_35.worst_case_position_error_lb_m, q(1, 3));
    assert_eq!(refut_35.cell_worst_case_position_error_lb_m, q(1, 3));

    // 3. Open-upper reading_error [0, 5/16) on {1, 2}, U = 3/4:
    // uniform winning probe set is [5/8, 5/8] (excludes 1/2!) and uniform margin infimum is 0
    // (NOT midpoint (5/16, 5/8] / 5/16!).
    let mut eps_spec = DockingSpec::default_fixture();
    eps_spec.reading_error = ParamRange::new(q(0, 1), q(1, 2), "/eps").unwrap();
    let res_eps =
        solve_docking_family(&eps_spec, QuantifierOrder::JointForAllWorlds, None).unwrap();
    let inc_eps = &res_eps.included[0];
    let DockingPointVerdict::Included(wit_eps) = &inc_eps.verdict else {
        panic!("expected included [0, 5/16)");
    };
    assert_eq!(wit_eps.probe, q(5, 8));
    assert_eq!(wit_eps.separation_margin, Some(q(5, 16)));
    assert_eq!(wit_eps.uniform_separation_margin_inf, Some(Ratio::zero()));
    assert!(wit_eps.winning_probe_set.contains(q(1, 2)));
    assert_eq!(
        wit_eps.uniform_winning_probe_set.pieces,
        vec![RatInterval::point(q(5, 8))]
    );
    assert!(!wit_eps.uniform_winning_probe_set.contains(q(1, 2)));
    verify_emitted_policy_on_cell(
        &[q(1, 1), q(2, 1)],
        RatInterval::point(q(3, 4)),
        inc_eps.interval,
        Ratio::one(),
        wit_eps,
    )
    .unwrap();
    assert!(
        verify_emitted_policy_on_cell(
            &[q(1, 1), q(2, 1)],
            RatInterval::point(q(3, 4)),
            RatInterval::closed(Ratio::zero(), q(5, 16)).unwrap(),
            Ratio::one(),
            wit_eps,
        )
        .is_err()
    );

    // 4. Direct eps = 1/4 at probe = 1/2 regression for gains {1, 2}, U = 3/4:
    let gains = [q(1, 1), q(2, 1)];
    let u_pt = RatInterval::point(q(3, 4));
    let iv_1_4_open = RatInterval::new(Ratio::zero(), q(1, 4), true, false).unwrap();
    let iv_1_4_closed = RatInterval::closed(Ratio::zero(), q(1, 4)).unwrap();
    let set_open = uniform_winning_probe_set_for_cell(&gains, u_pt, iv_1_4_open).unwrap();
    let set_closed = uniform_winning_probe_set_for_cell(&gains, u_pt, iv_1_4_closed).unwrap();
    assert_eq!(
        set_open.pieces,
        vec![RatInterval::closed(q(1, 2), q(5, 8)).unwrap()]
    );
    assert!(set_open.contains(q(1, 2)));
    assert_eq!(
        set_closed.pieces,
        vec![RatInterval::new(q(1, 2), q(5, 8), false, true).unwrap()]
    );
    assert!(!set_closed.contains(q(1, 2)));
    assert_eq!(
        uniform_separation_margin_inf_for_cell(&gains, q(1, 2), q(1, 4)).unwrap(),
        Some(Ratio::zero())
    );
    let mid_probe_wit = DockingPolicyWitness {
        probe: q(1, 2),
        branches: vec![
            ObservationBranch {
                max_reading: Some(q(3, 4)),
                commands: [Ratio::zero(), q(-1, 2)],
            },
            ObservationBranch {
                max_reading: None,
                commands: [q(-1, 2), Ratio::zero()],
            },
        ],
        two_branch: Some(TwoBranchThreshold {
            threshold: q(3, 4),
            without_packet: [Ratio::zero(); 2],
            reading_le: [Ratio::zero(), q(-1, 2)],
            reading_gt: [q(-1, 2), Ratio::zero()],
        }),
        winning_probe_set: RatIntervalSet::from_interval(RatInterval::point(q(1, 2))),
        uniform_winning_probe_set: set_open,
        trajectories: vec![
            WorldTrajectory {
                gain: q(1, 1),
                commands: [q(1, 2), Ratio::zero(), q(-1, 2)],
                reading_interval: [q(3, 8), q(5, 8)],
                terminal_position: Ratio::one(),
                terminal_velocity: Ratio::zero(),
            },
            WorldTrajectory {
                gain: q(2, 1),
                commands: [q(1, 2), q(-1, 2), Ratio::zero()],
                reading_interval: [q(7, 8), q(9, 8)],
                terminal_position: Ratio::one(),
                terminal_velocity: Ratio::zero(),
            },
        ],
        separation_margin: Some(q(1, 4)),
        uniform_separation_margin_inf: Some(Ratio::zero()),
    };
    verify_emitted_policy_on_cell(&gains, u_pt, iv_1_4_open, Ratio::one(), &mid_probe_wit).unwrap();
    assert!(
        verify_emitted_policy_on_cell(&gains, u_pt, iv_1_4_closed, Ratio::one(), &mid_probe_wit)
            .is_err()
    );
    assert!(
        verify_emitted_policy_on_cell(&gains, u_pt, inc_eps.interval, Ratio::one(), &mid_probe_wit)
            .is_err()
    );

    // 5. Reversed {3/4, 2}, U = [1/2, 3/4]: excluded [1/2, 2/3) separates rep LB 1/8 from cell infimum 0.
    let mut rev_u = DockingSpec::default_fixture();
    rev_u.gains = vec![q(3, 4), q(2, 1)];
    rev_u.command_bound = ParamRange::new(q(1, 2), q(3, 4), "/u").unwrap();
    rev_u.reading_error = ParamRange::point(Ratio::zero());
    let res_rev = solve_docking_family(&rev_u, QuantifierOrder::PerWorldExists, None).unwrap();
    let DockingPointVerdict::Excluded(refut_rev) = &res_rev.excluded[0].verdict else {
        panic!("expected excluded per-world [1/2, 2/3)");
    };
    assert_eq!(refut_rev.worst_case_position_error_lb_m, q(1, 8));
    assert_eq!(refut_rev.cell_worst_case_position_error_lb_m, Ratio::zero());

    // 6. Small-epsilon margin partitions:
    // (a) reading_error = [0, 319/1024] (5/16 - 1/1024): single closed included cell with
    //     uniform margin infimum 1/512 and uniform winning probe set (319/512, 5/8].
    let mut eps_small_in = DockingSpec::default_fixture();
    eps_small_in.reading_error = ParamRange::new(Ratio::zero(), q(319, 1024), "/eps").unwrap();
    let res_es_in =
        solve_docking_family(&eps_small_in, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert_eq!(res_es_in.included.len(), 1);
    assert!(res_es_in.excluded.is_empty());
    let DockingPointVerdict::Included(wit_es_in) = &res_es_in.included[0].verdict else {
        panic!("expected included [0, 319/1024]");
    };
    assert_eq!(wit_es_in.uniform_separation_margin_inf, Some(q(1, 512)));
    assert_eq!(
        wit_es_in.uniform_winning_probe_set.pieces,
        vec![RatInterval::new(q(319, 512), q(5, 8), false, true).unwrap()]
    );

    // (b) reading_error = [0, 321/1024] (5/16 + 1/1024): splits into open [0, 5/16) (infimum 0)
    //     plus closed [5/16, 321/1024] (cell_lb 0).
    let mut eps_small_split = DockingSpec::default_fixture();
    eps_small_split.reading_error = ParamRange::new(Ratio::zero(), q(321, 1024), "/eps").unwrap();
    let res_es_sp =
        solve_docking_family(&eps_small_split, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert_eq!(res_es_sp.included.len(), 1);
    assert_eq!(res_es_sp.excluded.len(), 1);
    assert!(!res_es_sp.included[0].interval.hi_closed);
    assert_eq!(res_es_sp.included[0].interval.hi, q(5, 16));
    assert_eq!(res_es_sp.excluded[0].interval.lo, q(5, 16));
    assert_eq!(res_es_sp.excluded[0].interval.hi, q(321, 1024));

    // (c) command_bound = [1/2, 1997/3000] (2/3 - 1/1000) on {3/4, 1}, eps = 0:
    //     single closed excluded cell with positive cell infimum 3/2000.
    let mut u_small_exc = DockingSpec::default_fixture();
    u_small_exc.gains = vec![q(3, 4), Ratio::one()];
    u_small_exc.command_bound = ParamRange::new(q(1, 2), q(1997, 3000), "/u").unwrap();
    u_small_exc.reading_error = ParamRange::point(Ratio::zero());
    let res_us_exc =
        solve_docking_family(&u_small_exc, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert!(res_us_exc.included.is_empty());
    assert_eq!(res_us_exc.excluded.len(), 1);
    let DockingPointVerdict::Excluded(refut_us_exc) = &res_us_exc.excluded[0].verdict else {
        panic!("expected excluded [1/2, 1997/3000]");
    };
    assert_eq!(refut_us_exc.cell_worst_case_position_error_lb_m, q(3, 2000));

    // 7. Negative cell-verifier checks: out-of-bound `without_packet` and non-catch-all branches reject.
    let mut bad_wp = mid_probe_wit.clone();
    bad_wp.two_branch.as_mut().unwrap().without_packet = [q(2, 1), Ratio::zero()];
    assert!(
        verify_emitted_policy_on_cell(&gains, u_pt, iv_1_4_open, Ratio::one(), &bad_wp).is_err()
    );
    let mut bad_branches = mid_probe_wit;
    bad_branches.branches.last_mut().unwrap().max_reading = Some(q(2, 1));
    assert!(
        verify_emitted_policy_on_cell(&gains, u_pt, iv_1_4_open, Ratio::one(), &bad_branches)
            .is_err()
    );
}

fn parse_stance_doc(overrides: &[&str]) -> (StanceSpec, QuantifierOrder, Option<usize>) {
    let owned: Vec<String> = overrides.iter().map(|s| (*s).to_owned()).collect();
    let doc = ExactMissionDoc::from_template(MissionTemplate::Stance, &owned)
        .expect("valid stance mission overrides");
    let bytes = doc.to_canonical_bytes().expect("canonical mission bytes");
    let parsed = ExactMissionDoc::parse_json_bytes(bytes.as_bytes()).expect("round-trip parse");
    assert_eq!(doc, parsed);
    let MissionBody::Stance(spec) = parsed.body else {
        panic!("expected stance mission body");
    };
    (*spec, parsed.quantifiers, parsed.budget_steps)
}

fn assert_per_load_witnesses_valid(spec: &StanceSpec, witnesses: &[StancePerLoadWitness]) {
    assert_eq!(witnesses.len(), 4, "must witness all 4 load-box corners");
    let expected_corners = [
        [spec.load_px[1], spec.load_py[1]],
        [spec.load_px[1], spec.load_py[0]],
        [spec.load_px[0], spec.load_py[1]],
        [spec.load_px[0], spec.load_py[0]],
    ];
    for (w, expected_corner) in witnesses.iter().zip(expected_corners.iter()) {
        assert_eq!(w.load_corner, *expected_corner);
        let b = w.chosen_half_width_m;
        let dx = w.chosen_center_shift_x_m;
        assert!(
            b > Ratio::zero() && b >= spec.half_width_m.lo && b <= spec.half_width_m.hi,
            "chosen half_width_m={b} outside [{}..{}]",
            spec.half_width_m.lo,
            spec.half_width_m.hi
        );
        assert!(
            dx >= spec.center_shift_x_m.lo && dx <= spec.center_shift_x_m.hi,
            "chosen center_shift_x_m={dx} outside [{}..{}]",
            spec.center_shift_x_m.lo,
            spec.center_shift_x_m.hi
        );
        for (j, (&fj, (&fl, &cap))) in w
            .forces_newton
            .iter()
            .zip(
                spec.force_floors_newton
                    .iter()
                    .zip(spec.capacities_newton.iter()),
            )
            .enumerate()
        {
            assert!(
                fj >= fl && fj <= cap,
                "force[{j}]={fj} outside [{fl}..{cap}]"
            );
        }
        let x_hi = rat_add(dx, spec.half_length_m).unwrap();
        let x_lo = rat_sub(dx, spec.half_length_m).unwrap();
        let nb = rat_neg(b).unwrap();
        let coords = [[x_hi, b], [x_hi, nb], [x_lo, b], [x_lo, nb]];
        let mut sum_f = Ratio::zero();
        let mut sum_px = Ratio::zero();
        let mut sum_py = Ratio::zero();
        for (coord, &fj) in coords.iter().zip(w.forces_newton.iter()) {
            sum_f = rat_add(sum_f, fj).unwrap();
            sum_px = rat_add(sum_px, rat_mul(coord[0], fj).unwrap()).unwrap();
            sum_py = rat_add(sum_py, rat_mul(coord[1], fj).unwrap()).unwrap();
        }
        assert_eq!(sum_f, spec.weight_newton, "vertical equilibrium failed");
        assert_eq!(sum_px, w.load_corner[0], "x moment equilibrium failed");
        assert_eq!(sum_py, w.load_corner[1], "y moment equilibrium failed");
    }
}

fn farkas_gap_at_design(
    spec: &StanceSpec,
    corner: [Ratio; 2],
    b: Ratio,
    dx: Ratio,
    dual: &[Ratio],
) -> Ratio {
    let a_mat = normalized_rect_matrix();
    let shifted_px = rat_sub(corner[0], rat_mul(spec.weight_newton, dx).unwrap()).unwrap();
    let rhs = [
        spec.weight_newton,
        rat_div(shifted_px, spec.half_length_m).unwrap(),
        rat_div(corner[1], b).unwrap(),
    ];
    let mut beta = Ratio::zero();
    for (j, (&fl, &cap)) in spec
        .force_floors_newton
        .iter()
        .zip(spec.capacities_newton.iter())
        .enumerate()
    {
        let mut zj = Ratio::zero();
        for (i, row) in a_mat.iter().enumerate() {
            zj = rat_add(zj, rat_mul(dual[i], row[j]).unwrap()).unwrap();
        }
        let contrib = if zj >= Ratio::zero() {
            rat_mul(zj, cap).unwrap()
        } else {
            rat_mul(zj, fl).unwrap()
        };
        beta = rat_add(beta, contrib).unwrap();
    }
    let mut y_dot_d = Ratio::zero();
    for (&yi, &di) in dual.iter().zip(rhs.iter()) {
        y_dot_d = rat_add(y_dot_d, rat_mul(yi, di).unwrap()).unwrap();
    }
    rat_sub(y_dot_d, beta).unwrap()
}

fn solve_per_load_doc(overrides: &[&str]) -> (StanceSpec, StanceSolveResult) {
    let (spec, q_order, budget) = parse_stance_doc(overrides);
    assert_eq!(q_order, QuantifierOrder::PerWorldExists);
    let res = solve_stance_family(&spec, q_order, budget).unwrap();
    (spec, res)
}

fn expected_param_interval(spec: &StanceSpec, param: &str) -> RatInterval {
    if param == "center_shift_x_m" {
        spec.center_shift_x_m.as_closed_interval()
    } else {
        spec.half_width_m.as_closed_interval()
    }
}

fn assert_per_load_included(
    overrides: &[&str],
    expected_param: &str,
) -> (StanceSpec, StanceSolveResult) {
    let (spec, res) = solve_per_load_doc(overrides);
    assert!(!res.budget_exhausted);
    assert!(res.safe_mode.is_none());
    assert_eq!(res.included.len(), 1);
    assert!(res.excluded.is_empty());
    assert!(res.undecided.is_empty());
    assert_eq!(res.included[0].parameter, expected_param);
    assert_eq!(
        res.included[0].interval,
        expected_param_interval(&spec, expected_param)
    );
    assert_per_load_witnesses_valid(&spec, &res.per_load_witnesses);
    (spec, res)
}

fn assert_per_load_excluded_affine_width(
    overrides: &[&str],
    sample_b: Ratio,
) -> (StanceSpec, StanceSolveResult) {
    let (spec, res) = solve_per_load_doc(overrides);
    assert!(!res.budget_exhausted);
    assert!(res.safe_mode.is_none());
    assert!(res.included.is_empty());
    assert!(res.undecided.is_empty());
    assert_eq!(res.excluded.len(), 1);
    let exc = &res.excluded[0];
    assert_eq!(exc.parameter, "half_width_m");
    assert_eq!(exc.interval, spec.half_width_m.as_closed_interval());
    let StanceFarkasCertificateSpec::AffineInverseWidth {
        parameter_name,
        offset,
        slope,
        v_interval,
        multipliers,
        gap_at_lower_v,
        gap_at_upper_v,
        ..
    } = &exc.farkas
    else {
        panic!("expected AffineInverseWidth Farkas certificate for half_width_m exclusion");
    };
    let dx = spec.center_shift_x_m.lo;
    let v_lo = rat_inv(spec.half_width_m.hi).unwrap();
    let v_hi = rat_inv(spec.half_width_m.lo).unwrap();
    let shifted_px = rat_sub(
        exc.failing_load_corner[0],
        rat_mul(spec.weight_newton, dx).unwrap(),
    )
    .unwrap();
    assert_eq!(parameter_name, "v");
    assert_eq!((v_interval.lo, v_interval.hi), (v_lo, v_hi));
    assert!(v_interval.lo_closed && v_interval.hi_closed);
    assert!(*gap_at_lower_v > Ratio::zero() && *gap_at_upper_v > Ratio::zero());
    assert_eq!(
        offset.as_slice(),
        &[
            spec.weight_newton,
            rat_div(shifted_px, spec.half_length_m).unwrap(),
            Ratio::zero(),
        ]
    );
    assert_eq!(
        slope.as_slice(),
        &[Ratio::zero(), Ratio::zero(), exc.failing_load_corner[1]]
    );
    assert_eq!(
        farkas_gap_at_design(
            &spec,
            exc.failing_load_corner,
            spec.half_width_m.hi,
            dx,
            multipliers
        ),
        *gap_at_lower_v
    );
    assert_eq!(
        farkas_gap_at_design(
            &spec,
            exc.failing_load_corner,
            spec.half_width_m.lo,
            dx,
            multipliers
        ),
        *gap_at_upper_v
    );
    let mid_gap = farkas_gap_at_design(&spec, exc.failing_load_corner, sample_b, dx, multipliers);
    assert!(
        mid_gap > Ratio::zero(),
        "interior Farkas gap must be strictly positive at b={sample_b} (gap={mid_gap})"
    );
    if exc.failing_load_corner[1].is_zero() {
        assert_eq!(*gap_at_lower_v, *gap_at_upper_v);
        assert_eq!(mid_gap, *gap_at_lower_v);
    }
    (spec, res)
}

fn assert_per_load_excluded_fixed(
    overrides: &[&str],
    expected_param: &str,
    sample_designs: &[(Ratio, Ratio)],
) -> (StanceSpec, StanceSolveResult) {
    let (spec, res) = solve_per_load_doc(overrides);
    assert!(!res.budget_exhausted);
    assert!(res.safe_mode.is_none());
    assert!(res.included.is_empty());
    assert!(res.undecided.is_empty());
    assert_eq!(res.excluded.len(), 1);
    let exc = &res.excluded[0];
    assert_eq!(exc.parameter, expected_param);
    assert_eq!(exc.interval, expected_param_interval(&spec, expected_param));
    let StanceFarkasCertificateSpec::Fixed {
        multipliers, gap, ..
    } = &exc.farkas
    else {
        panic!("expected Fixed Farkas certificate for {expected_param} exclusion");
    };
    assert!(*gap > Ratio::zero());
    let gaps: Vec<Ratio> = sample_designs
        .iter()
        .map(|&(b, dx)| {
            let g = farkas_gap_at_design(&spec, exc.failing_load_corner, b, dx, multipliers);
            assert!(
                g >= *gap && g > Ratio::zero(),
                "Farkas dual must strictly separate at b={b}, dx={dx} (gap={g}, reported={gap})"
            );
            g
        })
        .collect();
    assert_eq!(gaps.into_iter().min(), Some(*gap));
    (spec, res)
}

#[test]
fn stance_per_world_exists_asymmetric_half_width_repro_and_joint_consistency() {
    // Regression for frob-stance-family-feasibility-4q78l:
    // Asymmetric foot capacities `[250, 50, 250, 50]` require `m_y = P_y / b >= 200`, so the
    // widest stance `b = 1/4` fails while narrower stances `b in [3/40, 1/10]` carry every load
    // corner. Both joint and reversed quantifiers must succeed (never false-exclude reversed).
    let (spec, rev) = assert_per_load_included(
        &[
            "half_length=1/3",
            "half_width=1/20..1/4",
            "weight=400",
            "capacity=250,50,250,50",
            "floor=0",
            "px=-10..10",
            "py=20..30",
            "quantifiers=forall-loads-exists-stance",
        ],
        "half_width_m",
    );
    let joint = solve_stance_family(&spec, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert_eq!(joint.included.len(), 1);
    assert_eq!(joint.included[0].interval.lo, q(3, 40));
    assert_eq!(joint.included[0].interval.hi, q(1, 10));
    assert!(joint.included[0].interval.lo_closed && joint.included[0].interval.hi_closed);
    assert!(
        rev.per_load_witnesses
            .iter()
            .all(|w| w.chosen_half_width_m < q(1, 4))
    );

    // Strict quantifier separation over varying `half_width_m`:
    // With `P_y in [15, 45]`, `P_y = 15` needs `b in [1/20, 3/40]` while `P_y = 45` needs
    // `b in [9/80, 9/40]` (disjoint). Joint is empty; reversed picks distinct widths per corner.
    let (spec_sep, rev_sep) = assert_per_load_included(
        &[
            "half_length=1/3",
            "half_width=1/20..1/4",
            "weight=400",
            "capacity=250,50,250,50",
            "floor=0",
            "px=-10..10",
            "py=15..45",
            "quantifiers=forall-loads-exists-stance",
        ],
        "half_width_m",
    );
    let joint_sep =
        solve_stance_family(&spec_sep, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert!(joint_sep.included.is_empty() && !joint_sep.excluded.is_empty());
    assert!(
        rev_sep.per_load_witnesses[1].chosen_half_width_m
            < rev_sep.per_load_witnesses[0].chosen_half_width_m
    );
}

#[test]
fn stance_per_world_exists_asymmetric_center_shift_feasible_and_infeasible() {
    // Front/rear asymmetric capacities `[250, 250, 50, 50]` require `m_x >= 200`, so naive
    // `dx = P_x / W` (`m_x = 0`) fails even though `dx <= P_x/400 - 1/6` succeeds across `P_y=0`.
    let (spec, rev) = assert_per_load_included(
        &[
            "half_width=1/4",
            "center_shift_x=-1/4..1/4",
            "capacity=250,250,50,50",
            "floor=0",
            "px=20..30",
            "py=-10..10",
            "quantifiers=forall-loads-exists-stance",
        ],
        "center_shift_x_m",
    );
    for w in &rev.per_load_witnesses {
        assert!(w.chosen_center_shift_x_m < rat_div(w.load_corner[0], spec.weight_newton).unwrap());
    }

    // Strict quantifier separation over asymmetric `center_shift_x_m` (`P_x = -50` vs `P_x = 50`).
    let (spec_sep, rev_sep) = assert_per_load_included(
        &[
            "half_width=1/4",
            "center_shift_x=-1/2..0",
            "capacity=250,250,50,50",
            "floor=0",
            "px=-50..50",
            "py=-10..10",
            "quantifiers=forall-loads-exists-stance",
        ],
        "center_shift_x_m",
    );
    let joint_sep =
        solve_stance_family(&spec_sep, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert!(joint_sep.included.is_empty() && !joint_sep.excluded.is_empty());
    assert!(
        rev_sep.per_load_witnesses[2].chosen_center_shift_x_m
            < rev_sep.per_load_witnesses[0].chosen_center_shift_x_m
    );

    // Genuinely infeasible `center_shift_x in [0, 1/4]` (`m_x <= 90 < 200` on whole interval).
    assert_per_load_excluded_fixed(
        &[
            "half_width=1/4",
            "center_shift_x=0..1/4",
            "capacity=250,250,50,50",
            "floor=0",
            "px=20..30",
            "py=-10..10",
            "quantifiers=forall-loads-exists-stance",
        ],
        "center_shift_x_m",
        &[(q(1, 4), q(0, 1)), (q(1, 4), q(1, 8)), (q(1, 4), q(1, 4))],
    );
}

#[test]
fn stance_per_world_exists_asymmetric_force_floors_feasible_and_infeasible() {
    // Asymmetric force floors `[140, 0, 140, 0]` enforce `m_y >= 160`: `b = 1/4` fails while
    // narrower stances in `[1/20, 1/4]` succeed, and `[1/4, 1/3]` is genuinely infeasible.
    let (_, rev) = assert_per_load_included(
        &[
            "half_width=1/20..1/4",
            "capacity=200",
            "floor=140,0,140,0",
            "px=-10..10",
            "py=20..30",
            "quantifiers=forall-loads-exists-stance",
        ],
        "half_width_m",
    );
    assert!(
        rev.per_load_witnesses
            .iter()
            .all(|w| w.chosen_half_width_m < q(1, 4))
    );

    assert_per_load_excluded_affine_width(
        &[
            "half_width=1/4..1/3",
            "capacity=200",
            "floor=140,0,140,0",
            "px=-10..10",
            "py=20..30",
            "quantifiers=forall-loads-exists-stance",
        ],
        q(2, 7),
    );
}

#[test]
fn stance_per_world_exists_point_and_py_crossing_zero_cases() {
    // Point stance feasible (`b = 1/10`) and infeasible (`b = 1/4`).
    let (_, pt_ok) = assert_per_load_included(
        &[
            "half_width=1/10",
            "capacity=250,50,250,50",
            "floor=0",
            "px=-10..10",
            "py=20..30",
            "quantifiers=forall-loads-exists-stance",
        ],
        "half_width_m",
    );
    for w in &pt_ok.per_load_witnesses {
        assert_eq!(w.chosen_half_width_m, q(1, 10));
        assert_eq!(w.chosen_center_shift_x_m, Ratio::zero());
    }
    assert_per_load_excluded_fixed(
        &[
            "half_width=1/4",
            "capacity=250,50,250,50",
            "floor=0",
            "px=-10..10",
            "py=20..30",
            "quantifiers=forall-loads-exists-stance",
        ],
        "half_width_m",
        &[(q(1, 4), Ratio::zero())],
    );

    // `P_y` crossing 0, feasible (`cap = [220, 110, 220, 110]` gives `m_y in [-40, 400]`).
    let (cross_ok_spec, _) = assert_per_load_included(
        &[
            "half_width=1/20..1/4",
            "capacity=220,110,220,110",
            "floor=0",
            "px=-10..10",
            "py=-10..30",
            "quantifiers=forall-loads-exists-stance",
        ],
        "half_width_m",
    );
    let a_mat = normalized_rect_matrix();
    for px in [q(-10, 1), Ratio::zero(), q(10, 1)] {
        let rhs = [
            cross_ok_spec.weight_newton,
            rat_div(px, cross_ok_spec.half_length_m).unwrap(),
            Ratio::zero(),
        ];
        let mut steps = 0;
        let out = solve_box_lp_exact(
            &a_mat,
            &rhs,
            &cross_ok_spec.force_floors_newton,
            &cross_ok_spec.capacities_newton,
            &mut steps,
            None,
        )
        .unwrap();
        assert!(matches!(out, BoxLpOutcome::Feasible(_)));
    }

    // Table-driven genuinely infeasible `half_width_m` cases:
    // (1) `P_y` crossing 0 (`P_y = -10` fails), (2) `P_y = 0` boundary corner fails (zero slope),
    // (3) positive `P_y` fails on restricted `[1/5, 1/4]`.
    let infeasible_cases: [(&str, &str, Ratio, i8); 3] = [
        ("half_width=1/20..1/4", "py=-10..30", q(1, 10), -1),
        ("half_width=1/20..1/4", "py=0..30", q(1, 10), 0),
        ("half_width=1/5..1/4", "py=20..30", q(2, 9), 1),
    ];
    for (hw_opt, py_opt, sample_b, expected_py_sign) in infeasible_cases {
        let (_, res) = assert_per_load_excluded_affine_width(
            &[
                hw_opt,
                "capacity=250,50,250,50",
                "floor=0",
                "px=-10..10",
                py_opt,
                "quantifiers=forall-loads-exists-stance",
            ],
            sample_b,
        );
        let py = res.excluded[0].failing_load_corner[1];
        match expected_py_sign {
            -1 => assert!(py < Ratio::zero()),
            0 => assert_eq!(py, Ratio::zero()),
            _ => assert!(py > Ratio::zero()),
        }
    }
}

#[test]
fn stance_per_world_exists_budget_exhaustion_preserves_undecided_parameter() {
    let cases: [(&str, &[&str]); 2] = [
        (
            "half_width_m",
            &[
                "half_width=1/20..1/4",
                "capacity=250,50,250,50",
                "floor=0",
                "px=-10..10",
                "py=20..30",
                "quantifiers=forall-loads-exists-stance",
            ],
        ),
        (
            "center_shift_x_m",
            &[
                "half_width=1/4",
                "center_shift_x=-1/4..1/4",
                "capacity=250,250,50,50",
                "floor=0",
                "px=20..30",
                "py=-10..10",
                "quantifiers=forall-loads-exists-stance",
            ],
        ),
    ];
    for (expected_param, base_overrides) in cases {
        for budget_opt in ["budget_steps=0", "budget_steps=1"] {
            let mut overrides = base_overrides.to_vec();
            overrides.push(budget_opt);
            let (spec, res) = solve_per_load_doc(&overrides);
            assert!(res.budget_exhausted);
            assert_eq!(
                res.safe_mode,
                Some(SafeModeOutcome::PreserveUnresolvedRemainder)
            );
            assert!(res.included.is_empty());
            assert!(res.excluded.is_empty());
            assert_eq!(res.undecided.len(), 1);
            assert_eq!(res.undecided[0].parameter, expected_param);
            assert_eq!(
                res.undecided[0].interval,
                expected_param_interval(&spec, expected_param)
            );
        }
    }
}
