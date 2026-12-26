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
    AliasReason, DockingPointVerdict, TwoBranchThreshold, exact_command_bound_threshold,
    exact_commands_for_gain, exact_docking_error_threshold, replay_three_ticks,
    solve_docking_family, solve_docking_point, verify_emitted_policy,
};
use frob_mission::rat::{rat_abs, rat_add, rat_div, rat_mul, rat_neg, rat_sub};
use frob_mission::stance::{
    BoxLpOutcome, StanceFarkasCertificateSpec, StancePerLoadWitness, normalized_rect_matrix,
    solve_box_lp_exact, solve_stance_family,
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

#[test]
fn stance_per_world_exists_asymmetric_half_width_repro_and_joint_consistency() {
    // Regression for frob-stance-family-feasibility-4q78l:
    // Asymmetric foot capacities `[250, 50, 250, 50]` require `m_y = P_y / b >= 200`, so the
    // widest stance `b = 1/4` fails while narrower stances `b in [3/40, 1/10]` carry every load
    // corner. Both joint and reversed quantifiers must succeed (never false-exclude reversed).
    let (spec, q_order, budget) = parse_stance_doc(&[
        "half_length=1/3",
        "half_width=1/20..1/4",
        "weight=400",
        "capacity=250,50,250,50",
        "floor=0",
        "px=-10..10",
        "py=20..30",
        "quantifiers=forall-loads-exists-stance",
    ]);
    assert_eq!(q_order, QuantifierOrder::PerWorldExists);

    let joint = solve_stance_family(&spec, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert_eq!(joint.included.len(), 1);
    assert_eq!(joint.included[0].interval.lo, q(3, 40));
    assert_eq!(joint.included[0].interval.hi, q(1, 10));
    assert!(joint.included[0].interval.lo_closed);
    assert!(joint.included[0].interval.hi_closed);

    let rev = solve_stance_family(&spec, q_order, budget).unwrap();
    assert!(!rev.budget_exhausted);
    assert!(rev.safe_mode.is_none());
    assert_eq!(rev.included.len(), 1);
    assert!(rev.excluded.is_empty());
    assert!(rev.undecided.is_empty());
    assert_eq!(rev.included[0].parameter, "half_width_m");
    assert_eq!(
        rev.included[0].interval,
        spec.half_width_m.as_closed_interval()
    );
    assert_per_load_witnesses_valid(&spec, &rev.per_load_witnesses);
    for w in &rev.per_load_witnesses {
        assert!(
            w.chosen_half_width_m < q(1, 4),
            "b = 1/4 is infeasible under asymmetric capacities; solver must choose a narrower stance"
        );
    }

    // Strict quantifier separation over varying `half_width_m`:
    // With `P_y in [15, 45]`, `P_y = 15` requires `b in [1/20, 3/40]` while `P_y = 45` requires
    // `b in [9/80, 9/40]`, which are disjoint (`3/40 < 9/80`). Joint is empty; reversed succeeds
    // with genuinely distinct `chosen_half_width_m` per load corner.
    let (spec_sep, q_sep, _) = parse_stance_doc(&[
        "half_length=1/3",
        "half_width=1/20..1/4",
        "weight=400",
        "capacity=250,50,250,50",
        "floor=0",
        "px=-10..10",
        "py=15..45",
        "quantifiers=forall-loads-exists-stance",
    ]);
    let joint_sep =
        solve_stance_family(&spec_sep, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert!(joint_sep.included.is_empty());
    assert!(!joint_sep.excluded.is_empty());

    let rev_sep = solve_stance_family(&spec_sep, q_sep, None).unwrap();
    assert_eq!(rev_sep.included.len(), 1);
    assert!(rev_sep.excluded.is_empty());
    assert!(rev_sep.undecided.is_empty());
    assert_per_load_witnesses_valid(&spec_sep, &rev_sep.per_load_witnesses);
    assert!(
        rev_sep.per_load_witnesses[1].chosen_half_width_m
            < rev_sep.per_load_witnesses[0].chosen_half_width_m,
        "P_y=15 corner must pick a narrower stance (<= 3/40) than P_y=45 corner (>= 9/80)"
    );
}

#[test]
fn stance_per_world_exists_asymmetric_center_shift_feasible_and_infeasible() {
    // Front/rear asymmetric capacities `[250, 250, 50, 50]` require `m_x >= 200`, so the naive
    // guess `dx = P_x / W` (`m_x = 0`) fails even though `dx <= P_x/400 - 1/6` succeeds across
    // `P_y in [-10, 10]` (crossing 0).
    let (spec, q_order, _) = parse_stance_doc(&[
        "half_width=1/4",
        "center_shift_x=-1/4..1/4",
        "capacity=250,250,50,50",
        "floor=0",
        "px=20..30",
        "py=-10..10",
        "quantifiers=forall-loads-exists-stance",
    ]);
    let rev = solve_stance_family(&spec, q_order, None).unwrap();
    assert!(!rev.budget_exhausted);
    assert_eq!(rev.included.len(), 1);
    assert!(rev.excluded.is_empty());
    assert!(rev.undecided.is_empty());
    assert_eq!(rev.included[0].parameter, "center_shift_x_m");
    assert_eq!(
        rev.included[0].interval,
        spec.center_shift_x_m.as_closed_interval()
    );
    assert_per_load_witnesses_valid(&spec, &rev.per_load_witnesses);
    for w in &rev.per_load_witnesses {
        let ideal_dx = rat_div(w.load_corner[0], spec.weight_newton).unwrap();
        assert!(
            w.chosen_center_shift_x_m < ideal_dx,
            "asymmetric front/rear capacities require negative shift away from naive P_x / W"
        );
    }

    // Strict quantifier separation over asymmetric `center_shift_x_m`:
    // With `P_x in [-50, 50]`, `P_x = -50` needs `dx in [-11/24, -7/24]` while `P_x = 50` needs
    // `dx in [-5/24, -1/24]` (disjoint). Joint excludes all of `[-1/2, 0]`; reversed succeeds.
    let (spec_sep, q_sep, _) = parse_stance_doc(&[
        "half_width=1/4",
        "center_shift_x=-1/2..0",
        "capacity=250,250,50,50",
        "floor=0",
        "px=-50..50",
        "py=-10..10",
        "quantifiers=forall-loads-exists-stance",
    ]);
    let joint_sep =
        solve_stance_family(&spec_sep, QuantifierOrder::JointForAllWorlds, None).unwrap();
    assert!(joint_sep.included.is_empty());
    assert!(!joint_sep.excluded.is_empty());

    let rev_sep = solve_stance_family(&spec_sep, q_sep, None).unwrap();
    assert_eq!(rev_sep.included.len(), 1);
    assert!(rev_sep.excluded.is_empty());
    assert_per_load_witnesses_valid(&spec_sep, &rev_sep.per_load_witnesses);
    assert!(
        rev_sep.per_load_witnesses[2].chosen_center_shift_x_m
            < rev_sep.per_load_witnesses[0].chosen_center_shift_x_m,
        "P_x=-50 corner must pick a more negative center_shift_x than P_x=50 corner"
    );

    // Genuinely infeasible `center_shift_x in [0, 1/4]`: `m_x <= 90 < 200` for every `dx in [0, 1/4]`.
    let (spec_inf, q_inf, _) = parse_stance_doc(&[
        "half_width=1/4",
        "center_shift_x=0..1/4",
        "capacity=250,250,50,50",
        "floor=0",
        "px=20..30",
        "py=-10..10",
        "quantifiers=forall-loads-exists-stance",
    ]);
    let rev_inf = solve_stance_family(&spec_inf, q_inf, None).unwrap();
    assert!(rev_inf.included.is_empty());
    assert!(rev_inf.undecided.is_empty());
    assert_eq!(rev_inf.excluded.len(), 1);
    let exc = &rev_inf.excluded[0];
    assert_eq!(exc.parameter, "center_shift_x_m");
    assert_eq!(exc.interval, spec_inf.center_shift_x_m.as_closed_interval());
    let StanceFarkasCertificateSpec::Fixed {
        multipliers, gap, ..
    } = &exc.farkas
    else {
        panic!("expected Fixed Farkas certificate for center_shift_x_m exclusion");
    };
    assert!(*gap > Ratio::zero());
    for dx_pt in [q(0, 1), q(1, 8), q(1, 4)] {
        let g = farkas_gap_at_design(
            &spec_inf,
            exc.failing_load_corner,
            q(1, 4),
            dx_pt,
            multipliers,
        );
        assert!(
            g >= *gap && g > Ratio::zero(),
            "Farkas dual must strictly separate across full dx interval (dx={dx_pt}, gap={g})"
        );
    }
}

#[test]
fn stance_per_world_exists_asymmetric_force_floors_feasible_and_infeasible() {
    // Asymmetric force floors `[140, 0, 140, 0]` enforce `f_0 + f_2 >= 280`, so `m_y >= 160`.
    // At `b = 1/4`, `P_y / b <= 120 < 160` fails, but narrower stances in `[1/20, 1/4]` succeed.
    let (spec, q_order, _) = parse_stance_doc(&[
        "half_width=1/20..1/4",
        "capacity=200",
        "floor=140,0,140,0",
        "px=-10..10",
        "py=20..30",
        "quantifiers=forall-loads-exists-stance",
    ]);
    let rev = solve_stance_family(&spec, q_order, None).unwrap();
    assert!(!rev.budget_exhausted);
    assert_eq!(rev.included.len(), 1);
    assert!(rev.excluded.is_empty());
    assert!(rev.undecided.is_empty());
    assert_per_load_witnesses_valid(&spec, &rev.per_load_witnesses);
    for w in &rev.per_load_witnesses {
        assert!(w.chosen_half_width_m < q(1, 4));
    }

    // Restricting to `half_width in [1/4, 1/3]` (`v in [3, 4]`) forces `P_y * v <= 120 < 160`,
    // which is genuinely infeasible across the entire interval with a single affine Farkas dual.
    let (spec_inf, q_inf, _) = parse_stance_doc(&[
        "half_width=1/4..1/3",
        "capacity=200",
        "floor=140,0,140,0",
        "px=-10..10",
        "py=20..30",
        "quantifiers=forall-loads-exists-stance",
    ]);
    let rev_inf = solve_stance_family(&spec_inf, q_inf, None).unwrap();
    assert!(rev_inf.included.is_empty());
    assert!(rev_inf.undecided.is_empty());
    assert_eq!(rev_inf.excluded.len(), 1);
    let exc = &rev_inf.excluded[0];
    assert_eq!(exc.parameter, "half_width_m");
    assert_eq!(exc.interval, spec_inf.half_width_m.as_closed_interval());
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
    assert_eq!(parameter_name, "v");
    assert_eq!(v_interval.lo, q(3, 1));
    assert_eq!(v_interval.hi, q(4, 1));
    assert!(v_interval.lo_closed && v_interval.hi_closed);
    assert!(*gap_at_lower_v > Ratio::zero() && *gap_at_upper_v > Ratio::zero());
    assert_eq!(
        offset.as_slice(),
        &[
            spec_inf.weight_newton,
            rat_div(exc.failing_load_corner[0], spec_inf.half_length_m).unwrap(),
            Ratio::zero(),
        ]
    );
    assert_eq!(
        slope.as_slice(),
        &[Ratio::zero(), Ratio::zero(), exc.failing_load_corner[1]]
    );
    assert_eq!(
        farkas_gap_at_design(
            &spec_inf,
            exc.failing_load_corner,
            q(1, 3),
            Ratio::zero(),
            multipliers
        ),
        *gap_at_lower_v
    );
    assert_eq!(
        farkas_gap_at_design(
            &spec_inf,
            exc.failing_load_corner,
            q(1, 4),
            Ratio::zero(),
            multipliers
        ),
        *gap_at_upper_v
    );
    assert!(
        farkas_gap_at_design(
            &spec_inf,
            exc.failing_load_corner,
            q(2, 7),
            Ratio::zero(),
            multipliers
        ) > Ratio::zero()
    );
}

#[test]
fn stance_per_world_exists_point_and_py_crossing_zero_cases() {
    // 1. Point stance feasible (`b = 1/10`).
    let (pt_ok_spec, q_ok, _) = parse_stance_doc(&[
        "half_width=1/10",
        "capacity=250,50,250,50",
        "floor=0",
        "px=-10..10",
        "py=20..30",
        "quantifiers=forall-loads-exists-stance",
    ]);
    let pt_ok = solve_stance_family(&pt_ok_spec, q_ok, None).unwrap();
    assert_eq!(pt_ok.included.len(), 1);
    assert!(pt_ok.excluded.is_empty());
    assert_per_load_witnesses_valid(&pt_ok_spec, &pt_ok.per_load_witnesses);
    for w in &pt_ok.per_load_witnesses {
        assert_eq!(w.chosen_half_width_m, q(1, 10));
        assert_eq!(w.chosen_center_shift_x_m, Ratio::zero());
    }

    // 2. Point stance infeasible (`b = 1/4`).
    let (pt_bad_spec, q_bad, _) = parse_stance_doc(&[
        "half_width=1/4",
        "capacity=250,50,250,50",
        "floor=0",
        "px=-10..10",
        "py=20..30",
        "quantifiers=forall-loads-exists-stance",
    ]);
    let pt_bad = solve_stance_family(&pt_bad_spec, q_bad, None).unwrap();
    assert!(pt_bad.included.is_empty());
    assert_eq!(pt_bad.excluded.len(), 1);
    let StanceFarkasCertificateSpec::Fixed {
        multipliers, gap, ..
    } = &pt_bad.excluded[0].farkas
    else {
        panic!("expected Fixed Farkas certificate for point stance exclusion");
    };
    assert!(*gap > Ratio::zero());
    assert_eq!(
        farkas_gap_at_design(
            &pt_bad_spec,
            pt_bad.excluded[0].failing_load_corner,
            q(1, 4),
            Ratio::zero(),
            multipliers
        ),
        *gap
    );

    // 3. `P_y` crossing 0, feasible (`cap = [220, 110, 220, 110]` gives `m_y in [-40, 400]`).
    let (cross_ok_spec, q_cross_ok, _) = parse_stance_doc(&[
        "half_width=1/20..1/4",
        "capacity=220,110,220,110",
        "floor=0",
        "px=-10..10",
        "py=-10..30",
        "quantifiers=forall-loads-exists-stance",
    ]);
    let cross_ok = solve_stance_family(&cross_ok_spec, q_cross_ok, None).unwrap();
    assert_eq!(cross_ok.included.len(), 1);
    assert!(cross_ok.excluded.is_empty());
    assert_per_load_witnesses_valid(&cross_ok_spec, &cross_ok.per_load_witnesses);
    // Independently check interior `P_y = 0` slices remain feasible at `b = 1/4`.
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
        assert!(
            matches!(out, BoxLpOutcome::Feasible(_)),
            "interior P_y=0 must be feasible at P_x={px}"
        );
    }

    // 4. `P_y` crossing 0, genuinely infeasible (`cap = [250, 50, 250, 50]` requires `m_y >= 200`,
    //    so `P_y = -10` fails for every positive `b` in `[1/20, 1/4]`).
    let (cross_bad_spec, q_cross_bad, _) = parse_stance_doc(&[
        "half_width=1/20..1/4",
        "capacity=250,50,250,50",
        "floor=0",
        "px=-10..10",
        "py=-10..30",
        "quantifiers=forall-loads-exists-stance",
    ]);
    let cross_bad = solve_stance_family(&cross_bad_spec, q_cross_bad, None).unwrap();
    assert!(cross_bad.included.is_empty());
    assert_eq!(cross_bad.excluded.len(), 1);
    assert!(cross_bad.excluded[0].failing_load_corner[1] < Ratio::zero());
    let StanceFarkasCertificateSpec::AffineInverseWidth {
        v_interval,
        multipliers,
        gap_at_lower_v,
        gap_at_upper_v,
        ..
    } = &cross_bad.excluded[0].farkas
    else {
        panic!("expected AffineInverseWidth Farkas certificate");
    };
    assert_eq!((v_interval.lo, v_interval.hi), (q(4, 1), q(20, 1)));
    assert!(*gap_at_lower_v > Ratio::zero() && *gap_at_upper_v > Ratio::zero());
    assert_eq!(
        farkas_gap_at_design(
            &cross_bad_spec,
            cross_bad.excluded[0].failing_load_corner,
            q(1, 4),
            Ratio::zero(),
            multipliers
        ),
        *gap_at_lower_v
    );
    assert_eq!(
        farkas_gap_at_design(
            &cross_bad_spec,
            cross_bad.excluded[0].failing_load_corner,
            q(1, 20),
            Ratio::zero(),
            multipliers
        ),
        *gap_at_upper_v
    );
    assert!(
        farkas_gap_at_design(
            &cross_bad_spec,
            cross_bad.excluded[0].failing_load_corner,
            q(1, 10),
            Ratio::zero(),
            multipliers
        ) > Ratio::zero()
    );

    // 5. `P_y = 0` boundary corner genuinely infeasible (zero `v` column in extended 3x5 LP).
    let (py0_bad_spec, q_py0_bad, _) = parse_stance_doc(&[
        "half_width=1/20..1/4",
        "capacity=250,50,250,50",
        "floor=0",
        "px=-10..10",
        "py=0..30",
        "quantifiers=forall-loads-exists-stance",
    ]);
    let py0_bad = solve_stance_family(&py0_bad_spec, q_py0_bad, None).unwrap();
    assert!(py0_bad.included.is_empty());
    assert_eq!(py0_bad.excluded.len(), 1);
    assert_eq!(py0_bad.excluded[0].failing_load_corner[1], Ratio::zero());
    let StanceFarkasCertificateSpec::AffineInverseWidth {
        v_interval,
        multipliers,
        gap_at_lower_v,
        gap_at_upper_v,
        ..
    } = &py0_bad.excluded[0].farkas
    else {
        panic!("expected AffineInverseWidth Farkas certificate for P_y=0 exclusion");
    };
    assert_eq!((v_interval.lo, v_interval.hi), (q(4, 1), q(20, 1)));
    assert!(*gap_at_lower_v > Ratio::zero());
    assert_eq!(*gap_at_lower_v, *gap_at_upper_v);
    for b_pt in [q(1, 20), q(1, 10), q(1, 4)] {
        assert_eq!(
            farkas_gap_at_design(
                &py0_bad_spec,
                py0_bad.excluded[0].failing_load_corner,
                b_pt,
                Ratio::zero(),
                multipliers
            ),
            *gap_at_lower_v
        );
    }

    // 6. Positive `P_y` genuinely infeasible across full `half_width in [1/5, 1/4]` (`v in [4, 5]`).
    let (pos_bad_spec, q_pos_bad, _) = parse_stance_doc(&[
        "half_width=1/5..1/4",
        "capacity=250,50,250,50",
        "floor=0",
        "px=-10..10",
        "py=20..30",
        "quantifiers=forall-loads-exists-stance",
    ]);
    let pos_bad = solve_stance_family(&pos_bad_spec, q_pos_bad, None).unwrap();
    assert!(pos_bad.included.is_empty());
    assert_eq!(pos_bad.excluded.len(), 1);
    let StanceFarkasCertificateSpec::AffineInverseWidth {
        v_interval,
        multipliers,
        gap_at_lower_v,
        gap_at_upper_v,
        ..
    } = &pos_bad.excluded[0].farkas
    else {
        panic!("expected AffineInverseWidth Farkas certificate");
    };
    assert_eq!((v_interval.lo, v_interval.hi), (q(4, 1), q(5, 1)));
    assert!(*gap_at_lower_v > Ratio::zero() && *gap_at_upper_v > Ratio::zero());
    assert_eq!(
        farkas_gap_at_design(
            &pos_bad_spec,
            pos_bad.excluded[0].failing_load_corner,
            q(1, 4),
            Ratio::zero(),
            multipliers
        ),
        *gap_at_lower_v
    );
    assert_eq!(
        farkas_gap_at_design(
            &pos_bad_spec,
            pos_bad.excluded[0].failing_load_corner,
            q(1, 5),
            Ratio::zero(),
            multipliers
        ),
        *gap_at_upper_v
    );
    assert!(
        farkas_gap_at_design(
            &pos_bad_spec,
            pos_bad.excluded[0].failing_load_corner,
            q(2, 9),
            Ratio::zero(),
            multipliers
        ) > Ratio::zero()
    );
}

#[test]
fn stance_per_world_exists_budget_exhaustion_preserves_undecided_parameter() {
    for budget_opt in ["budget_steps=0", "budget_steps=1"] {
        let (hw_spec, hw_q, hw_budget) = parse_stance_doc(&[
            "half_width=1/20..1/4",
            "capacity=250,50,250,50",
            "floor=0",
            "px=-10..10",
            "py=20..30",
            "quantifiers=forall-loads-exists-stance",
            budget_opt,
        ]);
        let hw_res = solve_stance_family(&hw_spec, hw_q, hw_budget).unwrap();
        assert!(hw_res.budget_exhausted);
        assert_eq!(
            hw_res.safe_mode,
            Some(SafeModeOutcome::PreserveUnresolvedRemainder)
        );
        assert!(hw_res.included.is_empty());
        assert!(hw_res.excluded.is_empty());
        assert_eq!(hw_res.undecided.len(), 1);
        assert_eq!(hw_res.undecided[0].parameter, "half_width_m");
        assert_eq!(
            hw_res.undecided[0].interval,
            hw_spec.half_width_m.as_closed_interval()
        );

        let (dx_spec, dx_q, dx_budget) = parse_stance_doc(&[
            "half_width=1/4",
            "center_shift_x=-1/4..1/4",
            "capacity=250,250,50,50",
            "floor=0",
            "px=20..30",
            "py=-10..10",
            "quantifiers=forall-loads-exists-stance",
            budget_opt,
        ]);
        let dx_res = solve_stance_family(&dx_spec, dx_q, dx_budget).unwrap();
        assert!(dx_res.budget_exhausted);
        assert_eq!(
            dx_res.safe_mode,
            Some(SafeModeOutcome::PreserveUnresolvedRemainder)
        );
        assert!(dx_res.included.is_empty());
        assert!(dx_res.excluded.is_empty());
        assert_eq!(dx_res.undecided.len(), 1);
        assert_eq!(dx_res.undecided[0].parameter, "center_shift_x_m");
        assert_eq!(
            dx_res.undecided[0].interval,
            dx_spec.center_shift_x_m.as_closed_interval()
        );
    }
}
