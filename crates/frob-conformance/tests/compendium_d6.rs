#![deny(unsafe_code)]

//! Appendix D.6 law tests, known answers, and negative controls (`N12-46`).
//!
//! Covers all 15 rows of `registries/compendium/d6.toml`: all 20 named unit tests from
//! `N12-46`'s test plan plus 14 dedicated `d6_nc_*` negative controls (with Row 7's negative
//! control covered directly by `d6_shared_fault_bit_stays_three_quarters`). Every test emits
//! a `frob.testevidence/1` record when `FROB_TEST_EVIDENCE_DIR` is set so
//! `scripts/e2e/compendium_laws.sh` records one `assert` line per row and per control.

use frob_conformance::compendium::d6::{
    DockingQuery, FarkasVerdict, IntervalRat, PolarityPrediction, RegionVerdict,
    best_decision_rule_exact, classify_region_enclosure, docking_boundary_grid,
    docking_commands_for_gain, docking_first_command_interval, docking_query_feasible,
    docking_simulate, docking_single_world_feasible, docking_unseparated_min_pos_error,
    dominance_separate_enclosures, dominance_threshold_product, enumerate_basic_feasible_solutions,
    find_minimal_failing_ideal, galois_closure, galois_down, galois_up,
    is_one_minimal_failing_ideal, is_order_ideal, majority_independent_reads,
    majority_shared_fault_bit, midpoint_2d, mission_feasible_late_packet, paving_side_fraction,
    polarity_evaluate_twelve_moves, quantifier_order_finite, range_intervals_separate,
    range_observability_gramian_2d, range_squared_2d, shifted_feet_feasible,
    shifted_feet_positive_pair_force, smale_alpha_quadratic, stance_farkas_dual_witness,
    stance_foot1_min_force, stance_minimum_half_width, stance_passive_equal_springs,
    stance_solve_vertices, stance_standard_form, stance_support_polygon_only,
    three_pose_circumcentre, total_variation_distance, two_world_success_cap,
    verify_farkas_witness,
};
use frob_conformance::compendium::rat::{Rat, r, ri};
use frob_core::testkit::evidence::{
    EvidenceKind, EvidenceRecord, EvidenceStatus, emit_if_configured,
};

#[allow(clippy::too_many_arguments)]
fn emit_law(
    test_name: &str,
    row_name: &str,
    oracle: &str,
    passed: bool,
    observed: String,
    expected: String,
    tolerance: Option<&str>,
    unit: Option<&str>,
) {
    let mut rec = EvidenceRecord::new(
        EvidenceKind::Law,
        format!("D.6:{row_name}"),
        if passed {
            EvidenceStatus::Pass
        } else {
            EvidenceStatus::Fail
        },
    );
    rec.crate_name = "frob-conformance".to_owned();
    rec.test_name = test_name.to_owned();
    rec.site = Some(oracle.to_owned());
    rec.observed = Some(observed);
    rec.expected = Some(expected);
    rec.tolerance = tolerance.map(str::to_owned);
    rec.unit = unit.map(str::to_owned);
    rec.determinism = Some("D0".to_owned());
    emit_if_configured(&rec);
}

#[allow(clippy::too_many_arguments)]
fn emit_nc(
    test_name: &str,
    row_name: &str,
    oracle: &str,
    caught: bool,
    observed: String,
    expected: String,
    tolerance: Option<&str>,
    unit: Option<&str>,
) {
    let mut rec = EvidenceRecord::new(
        EvidenceKind::Nc,
        format!("D.6:{row_name}"),
        if caught {
            EvidenceStatus::Caught
        } else {
            EvidenceStatus::Missed
        },
    );
    rec.crate_name = "frob-conformance".to_owned();
    rec.test_name = test_name.to_owned();
    rec.site = Some(oracle.to_owned());
    rec.observed = Some(observed);
    rec.expected = Some(expected);
    rec.tolerance = tolerance.map(str::to_owned);
    rec.unit = unit.map(str::to_owned);
    rec.determinism = Some("D0".to_owned());
    emit_if_configured(&rec);
}

// =========================================================================
// Row 1: Feasible set of a mission query
// =========================================================================

#[test]
fn d6_quantifier_order_late_packet() {
    let u_max = r(3, 4);
    let q = mission_feasible_late_packet(&u_max);

    // Each individual world succeeds with its own open-loop command:
    let p_g1 = r(1, 2);
    let p_g2 = r(1, 4);
    let w1_ok = docking_single_world_feasible(&ri(1), &u_max, &p_g1, false);
    let w2_ok = docking_single_world_feasible(&ri(2), &u_max, &p_g2, false);

    // Yet no single open-loop command succeeds in both worlds simultaneously.
    let ok = w1_ok && w2_ok && q.forall_worlds_exists_policy && !q.exists_policy_forall_worlds;
    emit_law(
        "d6_quantifier_order_late_packet",
        "Feasible set of a mission query",
        "frob_conformance::compendium::d6::mission_feasible_late_packet",
        ok,
        format!(
            "exists_forall={} forall_exists={}",
            q.exists_policy_forall_worlds, q.forall_worlds_exists_policy
        ),
        "exists_forall=false forall_exists=true".to_owned(),
        None,
        None,
    );
    assert!(ok, "late-packet quantifier separation failed: {q:?}");
}

#[test]
fn d6_nc_quantifier_order_per_world() {
    // Planted bug: accepting per-world policies (∀w ∃π) as a joint policy (∃π ∀w).
    // Policy 0 succeeds only in world 0; policy 1 succeeds only in world 1.
    let matrix = vec![vec![true, false], vec![false, true]];
    let q = quantifier_order_finite(&matrix);
    let wrong_per_world_accept = q.forall_worlds_exists_policy;
    let true_joint_accept = q.exists_policy_forall_worlds;
    let caught = wrong_per_world_accept && !true_joint_accept;

    emit_nc(
        "d6_nc_quantifier_order_per_world",
        "Feasible set of a mission query",
        "frob_conformance::compendium::d6::mission_feasible_late_packet",
        caught,
        format!("per_world={wrong_per_world_accept} joint={true_joint_accept}"),
        "per-world evidence rejected as exists-forall".to_owned(),
        None,
        None,
    );
    assert!(
        caught,
        "swapped quantifier order must be distinguished from exists-forall"
    );
}

// =========================================================================
// Row 2: Inner and outer sandwich
// =========================================================================

#[test]
fn d6_midpoint_infeasible_841_800() {
    let a = (ri(0), r(19, 10)); // (0, 1.9)
    let b = (r(9, 10), ri(1)); // (0.9, 1)
    let fa = shifted_feet_positive_pair_force(&a.0, &a.1);
    let fb = shifted_feet_positive_pair_force(&b.0, &b.1);
    let mid = midpoint_2d((&a.0, &a.1), (&b.0, &b.1));
    let fmid = shifted_feet_positive_pair_force(&mid.0, &mid.1);

    let ok = fa == r(19, 20)
        && fb == r(19, 20)
        && shifted_feet_feasible(&a.0, &a.1)
        && shifted_feet_feasible(&b.0, &b.1)
        && mid == (r(9, 20), r(29, 20))
        && fmid == r(841, 800)
        && !shifted_feet_feasible(&mid.0, &mid.1);

    emit_law(
        "d6_midpoint_infeasible_841_800",
        "Inner and outer sandwich",
        "frob_conformance::compendium::d6::shifted_feet_positive_pair_force",
        ok,
        format!("f_a={fa} f_b={fb} f_mid={fmid}"),
        "f_a=19/20 f_b=19/20 f_mid=841/800 (>1 infeasible)".to_owned(),
        None,
        Some("N"),
    );
    assert!(ok, "shifted-feet midpoint must be 841/800 N > 1 N");
}

#[test]
fn d6_nc_inner_outer_convex_hull() {
    // Planted bug: admitting the convex hull of two feasible witnesses as inner.
    let a = (ri(0), r(19, 10));
    let b = (r(9, 10), ri(1));
    let hull_admits_midpoint =
        shifted_feet_feasible(&a.0, &a.1) && shifted_feet_feasible(&b.0, &b.1);
    let mid = midpoint_2d((&a.0, &a.1), (&b.0, &b.1));
    let midpoint_actually_feasible = shifted_feet_feasible(&mid.0, &mid.1);
    let caught = hull_admits_midpoint && !midpoint_actually_feasible;

    emit_nc(
        "d6_nc_inner_outer_convex_hull",
        "Inner and outer sandwich",
        "frob_conformance::compendium::d6::shifted_feet_positive_pair_force",
        caught,
        format!("hull_admits={hull_admits_midpoint} exact_feasible={midpoint_actually_feasible}"),
        "convex hull falsely admits infeasible midpoint 841/800".to_owned(),
        None,
        Some("N"),
    );
    assert!(caught, "convex hull must be rejected on non-convex F");
}

// =========================================================================
// Row 3: Monotonicity and polarity
// =========================================================================

#[test]
fn d6_polarity_twelve_moves_docking() {
    let moves = polarity_evaluate_twelve_moves();
    assert_eq!(moves.len(), 12);

    // Every "Survives" prediction must keep the base verdict.
    let survives_all_hold = moves.iter().all(|m| {
        m.prediction != PolarityPrediction::Survives || m.evaluated_included == m.base_included
    });

    let find = |lbl: &str| {
        moves
            .iter()
            .find(|m| m.label == lbl)
            .unwrap_or_else(|| panic!("missing move {lbl}"))
    };

    // Specific DESIGN assertions from N12-46 Row 3:
    // - inclusion survives W-shrinks (eps=1/8), Pi-grows (U=1), A-weakens (tol=1/100)
    // - inclusion is withdrawn when A strengthens (v2 >= 0)
    // - exclusion survives W-grows (eps=1/2), Pi-shrinks (U=1/2), A-strengthens (v2 >= 0),
    //   AND on fresh evaluation also survives A-weakens (tol=1/100 < 1/3) and Pi-grows (U=1, equality)
    let in_a_str = find("in:A-strengthens(v2>=0)");
    let ex_a_weak = find("ex:A-weakens(tol=1/100)");
    let min_err_2 = docking_unseparated_min_pos_error(&[ri(1), ri(2)]).expect("2-gain error");

    // Enlarging W by third hidden gain 33/32:
    // - reverses inclusion at (3/4, 1/64);
    // - keeps exclusion at (3/4, 3/8);
    // - reading (65/64)*p lies inside both [p - 1/64, p + 1/64] and [(33/32)*p - 1/64, (33/32)*p + 1/64]
    //   for every feasible p <= 5/8;
    // - least worst-case terminal error across {1, 33/32} is 1/65 m.
    let q3_in = DockingQuery {
        u_max: r(3, 4),
        eps: r(1, 64),
        gains: vec![ri(1), r(33, 32), ri(2)],
        packet_on_time: true,
        pos_tol: Rat::zero(),
        require_v2_nonneg: false,
    };
    let q3_ex = DockingQuery {
        eps: r(3, 8),
        ..q3_in.clone()
    };
    let q2_in_small_eps = DockingQuery {
        gains: vec![ri(1), ri(2)],
        ..q3_in.clone()
    };
    let min_err_33_32 =
        docking_unseparated_min_pos_error(&[ri(1), r(33, 32)]).expect("33/32 error");

    // Verify shared reading (65/64)*p lies within +/- 1/64 of both 1*p and (33/32)*p at p = 5/8.
    let p_max = r(5, 8);
    let y_shared = &r(65, 64) * &p_max;
    let shared_ok = (&y_shared - &p_max).abs() <= r(1, 64)
        && (&y_shared - &(&r(33, 32) * &p_max)).abs() <= r(1, 64);

    let ok = survives_all_hold
        && find("in:W-shrinks(eps=1/8)").evaluated_included
        && find("in:Pi-grows(U=1)").evaluated_included
        && find("in:A-weakens(tol=1/100)").evaluated_included
        && !in_a_str.evaluated_included
        && in_a_str.prediction == PolarityPrediction::MustRecheck
        && !ex_a_weak.evaluated_included
        && ex_a_weak.prediction == PolarityPrediction::MustRecheck
        && min_err_2 == r(1, 3)
        && docking_query_feasible(&q2_in_small_eps)
        && !docking_query_feasible(&q3_in)
        && !docking_query_feasible(&q3_ex)
        && shared_ok
        && min_err_33_32 == r(1, 65);

    emit_law(
        "d6_polarity_twelve_moves_docking",
        "Monotonicity and polarity",
        "frob_conformance::compendium::d6::polarity_evaluate_twelve_moves",
        ok,
        format!("moves=12 min_err_2={min_err_2} min_err_33_32={min_err_33_32}"),
        "all 12 polarity moves + 3rd gain 33/32 error=1/65 verified".to_owned(),
        None,
        Some("m"),
    );
    assert!(ok, "polarity twelve moves or 33/32 gain check failed");
}

#[test]
fn d6_nc_polarity_intersect_per_world() {
    // Intersecting per-world answers F({1}) ∩ F({2}) on the late packet is non-empty at U = 3/4,
    // whereas the joint answer F({1, 2}) is empty.
    let u = r(3, 4);
    let f_g1 = docking_query_feasible(&DockingQuery {
        u_max: u.clone(),
        eps: Rat::zero(),
        gains: vec![ri(1)],
        packet_on_time: false,
        pos_tol: Rat::zero(),
        require_v2_nonneg: false,
    });
    let f_g2 = docking_query_feasible(&DockingQuery {
        u_max: u.clone(),
        eps: Rat::zero(),
        gains: vec![ri(2)],
        packet_on_time: false,
        pos_tol: Rat::zero(),
        require_v2_nonneg: false,
    });
    let f_joint = docking_query_feasible(&DockingQuery {
        u_max: u,
        eps: Rat::zero(),
        gains: vec![ri(1), ri(2)],
        packet_on_time: false,
        pos_tol: Rat::zero(),
        require_v2_nonneg: false,
    });
    let caught = (f_g1 && f_g2) && !f_joint;
    emit_nc(
        "d6_nc_polarity_intersect_per_world",
        "Monotonicity and polarity",
        "frob_conformance::compendium::d6::polarity_evaluate_twelve_moves",
        caught,
        format!("per_world_intersection={} joint={f_joint}", f_g1 && f_g2),
        "strict inclusion F(V) subseteq cap F({w})".to_owned(),
        None,
        None,
    );
    assert!(caught);
}

// =========================================================================
// Row 4: Design–world duality
// =========================================================================

#[test]
fn d6_galois_connection_finite_relation() {
    // Deterministic pseudorandom 8x8 relation between 8 closed loops and 8 worlds.
    let rel: [u8; 8] = [0xD3, 0x5A, 0xE7, 0x29, 0x9C, 0x6F, 0xB1, 0x4E];

    // Verify Galois equivalence V ⊆ X↑  <=>  X ⊆ V↓ across ALL 256 x 256 = 65,536 subset pairs.
    let mut galois_ok = true;
    for x in 0u16..=255 {
        let xm = x as u8;
        let x_up = galois_up(&rel, xm);
        for v in 0u16..=255 {
            let vm = v as u8;
            let v_down = galois_down(&rel, vm);
            let lhs = (vm & x_up) == vm;
            let rhs = (xm & v_down) == xm;
            if lhs != rhs {
                galois_ok = false;
                break;
            }
        }
        if !galois_ok {
            break;
        }
    }

    // Verify closure operator C(X) = (X↑)↓ is extensive, monotone, and idempotent on all 256 subsets.
    let mut closure_ok = true;
    for x in 0u16..=255 {
        let xm = x as u8;
        let cx = galois_closure(&rel, xm);
        // Extensive: X ⊆ C(X)
        if (xm & cx) != xm {
            closure_ok = false;
            break;
        }
        // Idempotent: C(C(X)) = C(X)
        if galois_closure(&rel, cx) != cx {
            closure_ok = false;
            break;
        }
    }
    // Monotone: X ⊆ Y => C(X) ⊆ C(Y) (check all subset pairs by adding one bit)
    for x in 0u16..=255 {
        let xm = x as u8;
        let cx = galois_closure(&rel, xm);
        for bit in 0..8 {
            let ym = xm | (1u8 << bit);
            let cy = galois_closure(&rel, ym);
            if (cx & cy) != cx {
                closure_ok = false;
                break;
            }
        }
        if !closure_ok {
            break;
        }
    }

    let ok = galois_ok && closure_ok;
    emit_law(
        "d6_galois_connection_finite_relation",
        "Design–world duality",
        "frob_conformance::compendium::d6::galois_closure",
        ok,
        format!("galois_65536={galois_ok} closure_256={closure_ok}"),
        "galois_65536=true closure_256=true".to_owned(),
        None,
        None,
    );
    assert!(ok, "Galois connection or closure axioms failed");
}

#[test]
fn d6_nc_galois_existential_controller() {
    // With an existential controller per design on the late-packet fixture:
    // design d passes {w1} alone and passes {w2} alone, so d ∈ {w1}↓ ∩ {w2}↓,
    // yet d fails {w1, w2} jointly, breaking V ⊆ X↑ <=> X ⊆ V↓.
    let q = mission_feasible_late_packet(&r(3, 4));
    let in_w1_and_w2_individually = q.forall_worlds_exists_policy;
    let in_joint = q.exists_policy_forall_worlds;
    let caught = in_w1_and_w2_individually && !in_joint;

    emit_nc(
        "d6_nc_galois_existential_controller",
        "Design–world duality",
        "frob_conformance::compendium::d6::galois_closure",
        caught,
        format!("per_world={in_w1_and_w2_individually} joint={in_joint}"),
        "existential controller breaks Galois equivalence on late-packet fixture".to_owned(),
        None,
        None,
    );
    assert!(caught);
}

// =========================================================================
// Row 5: Docking boundary
// =========================================================================

#[test]
fn d6_docking_grid_344_217_9() {
    let summary = docking_boundary_grid(false);
    let ok = summary.total_cells == 561
        && summary.admitted == 344
        && summary.excluded == 217
        && summary.boundary_excluded == 9
        && summary.late_packet_admitted == 0;

    emit_law(
        "d6_docking_grid_344_217_9",
        "Docking boundary",
        "frob_conformance::compendium::d6::docking_boundary_grid",
        ok,
        format!(
            "total={} admitted={} excluded={} boundary={} late={}",
            summary.total_cells,
            summary.admitted,
            summary.excluded,
            summary.boundary_excluded,
            summary.late_packet_admitted
        ),
        "total=561 admitted=344 excluded=217 boundary=9 late=0".to_owned(),
        None,
        None,
    );
    assert!(ok, "docking grid mismatch: {summary:?}");
}

#[test]
fn d6_docking_witness_quarter_probe() {
    let p_quarter = r(1, 4);
    let (u1_1, u2_1, u3_1) = docking_commands_for_gain(&ri(1), &p_quarter);
    let (u1_2, u2_2, u3_2) = docking_commands_for_gain(&ri(2), &p_quarter);
    let t1 = docking_simulate(&ri(1), &u1_1, &u2_1, &u3_1);
    let t2 = docking_simulate(&ri(2), &u1_2, &u2_2, &u3_2);

    // At U = 3/4, feasible first-command interval is [1/4, 5/8], so p = 5/8 tolerates eps < 5/16,
    // and at equality eps = 5/16 both worlds can report y = 15/16.
    let u = r(3, 4);
    let (p_lo, p_hi) = docking_first_command_interval(&[ri(1), ri(2)], &u, false)
        .expect("feasible interval at U=3/4");
    let eps_eq = r(5, 16);
    let y_collide = r(15, 16);
    let y1_hi = &(&ri(1) * &p_hi) + &eps_eq;
    let y2_lo = &(&ri(2) * &p_hi) - &eps_eq;

    let ok = (u1_1, u2_1, u3_1) == (r(1, 4), r(1, 2), r(-3, 4))
        && (u1_2, u2_2, u3_2) == (r(1, 4), ri(0), r(-1, 4))
        && t1.x3 == ri(1)
        && t1.v3.is_zero()
        && t2.x3 == ri(1)
        && t2.v3.is_zero()
        && p_lo == r(1, 4)
        && p_hi == r(5, 8)
        && y1_hi == y_collide
        && y2_lo == y_collide;

    emit_law(
        "d6_docking_witness_quarter_probe",
        "Docking boundary",
        "frob_conformance::compendium::d6::docking_boundary_grid",
        ok,
        format!("p_interval=[{p_lo},{p_hi}] collide={y1_hi}"),
        "p_interval=[1/4,5/8] collide=15/16".to_owned(),
        None,
        None,
    );
    assert!(ok, "docking witness verification failed");
}

#[test]
fn d6_nc_docking_equality_admitted() {
    let strict = docking_boundary_grid(false);
    let inclusive = docking_boundary_grid(true);
    let caught = inclusive.admitted == strict.admitted + 9
        && inclusive.boundary_excluded == 0
        && strict.boundary_excluded == 9;

    emit_nc(
        "d6_nc_docking_equality_admitted",
        "Docking boundary",
        "frob_conformance::compendium::d6::docking_boundary_grid",
        caught,
        format!(
            "inclusive_admitted={} strict_admitted={}",
            inclusive.admitted, strict.admitted
        ),
        "equality must be excluded (9 boundary cells)".to_owned(),
        None,
        None,
    );
    assert!(caught);
}

// =========================================================================
// Row 6: Two-world success cap
// =========================================================================

#[test]
fn d6_two_world_cap_attained() {
    // Three-outcome reading with distinct distributions P and Q.
    let p = vec![r(1, 2), r(1, 3), r(1, 6)];
    let q = vec![r(1, 6), r(1, 3), r(1, 2)];
    let cap = two_world_success_cap(&p, &q);
    let (best, _) = best_decision_rule_exact(&p, &q);
    let tv = total_variation_distance(&p, &q);

    // Identical laws -> 1/2; disjoint supports -> 1.
    let cap_same = two_world_success_cap(&p, &p);
    let (best_same, _) = best_decision_rule_exact(&p, &p);
    let p_disj = vec![r(1, 2), r(1, 2), ri(0)];
    let q_disj = vec![ri(0), ri(0), ri(1)];
    let cap_disj = two_world_success_cap(&p_disj, &q_disj);
    let (best_disj, _) = best_decision_rule_exact(&p_disj, &q_disj);

    let ok = tv == r(1, 3)
        && cap == r(2, 3)
        && best == cap
        && cap_same == r(1, 2)
        && best_same == r(1, 2)
        && cap_disj == ri(1)
        && best_disj == ri(1);

    emit_law(
        "d6_two_world_cap_attained",
        "Two-world success cap",
        "frob_conformance::compendium::d6::two_world_success_cap",
        ok,
        format!("best={best} cap={cap} same={cap_same} disj={cap_disj}"),
        "best=cap=2/3 same=1/2 disj=1".to_owned(),
        None,
        None,
    );
    assert!(ok);
}

#[test]
fn d6_nc_two_world_above_cap() {
    let p = vec![r(1, 2), r(1, 3), r(1, 6)];
    let q = vec![r(1, 6), r(1, 3), r(1, 2)];
    let cap = two_world_success_cap(&p, &q);
    let claimed = r(3, 4); // strictly above 2/3
    let caught = claimed > cap;

    emit_nc(
        "d6_nc_two_world_above_cap",
        "Two-world success cap",
        "frob_conformance::compendium::d6::two_world_success_cap",
        caught,
        format!("claimed={claimed} cap={cap}"),
        "claimed success above (1+TV)/2 rejected".to_owned(),
        None,
        None,
    );
    assert!(caught);
}

// =========================================================================
// Row 7: Majority of repeated reads
// =========================================================================

#[test]
fn d6_majority_27_32_459_512_3807_4096() {
    let q = r(3, 4);
    let m3 = majority_independent_reads(3, &q);
    let m5 = majority_independent_reads(5, &q);
    let m7 = majority_independent_reads(7, &q);
    let ok = m3 == r(27, 32) && m5 == r(459, 512) && m7 == r(3807, 4096);

    emit_law(
        "d6_majority_27_32_459_512_3807_4096",
        "Majority of repeated reads",
        "frob_conformance::compendium::d6::majority_independent_reads",
        ok,
        format!("n3={m3} n5={m5} n7={m7}"),
        "n3=27/32 n5=459/512 n7=3807/4096".to_owned(),
        None,
        None,
    );
    assert!(ok, "majority fractions mismatch: {m3}, {m5}, {m7}");
}

#[test]
fn d6_shared_fault_bit_stays_three_quarters() {
    let q = r(3, 4);
    let mut all_stay_q = true;
    let mut indep_overstates = true;
    for n in [3u32, 5, 7, 9] {
        let dep = majority_shared_fault_bit(n, &q);
        let ind = majority_independent_reads(n, &q);
        if dep != q {
            all_stay_q = false;
        }
        if ind <= dep {
            indep_overstates = false;
        }
    }
    let caught = all_stay_q && indep_overstates;

    emit_nc(
        "d6_shared_fault_bit_stays_three_quarters",
        "Majority of repeated reads",
        "frob_conformance::compendium::d6::majority_independent_reads",
        caught,
        format!("shared_fault_stays_3_4={all_stay_q} indep_overstates={indep_overstates}"),
        "dependent reads stay at 3/4 for all n".to_owned(),
        None,
        None,
    );
    assert!(caught);
}

// =========================================================================
// Row 8: Observability Gramian
// =========================================================================

#[test]
fn d6_range_anchor_ambiguity() {
    let a1 = (ri(-1), ri(0));
    let a2 = (ri(1), ri(0));
    let a3 = (ri(0), ri(2));
    let p_pos = (ri(0), ri(1));
    let p_neg = (ri(0), ri(-1));

    let anchors2 = [(&a1.0, &a1.1), (&a2.0, &a2.1)];
    let w_pos = range_observability_gramian_2d((&p_pos.0, &p_pos.1), &anchors2).expect("W(0,1)");
    let w_neg = range_observability_gramian_2d((&p_neg.0, &p_neg.1), &anchors2).expect("W(0,-1)");
    let eye = [[ri(1), ri(0)], [ri(0), ri(1)]];

    // Both points yield identical squared ranges (2, 2) to anchors a1, a2.
    let same_r1 = range_squared_2d((&p_pos.0, &p_pos.1), (&a1.0, &a1.1)) == ri(2)
        && range_squared_2d((&p_neg.0, &p_neg.1), (&a1.0, &a1.1)) == ri(2);
    let same_r2 = range_squared_2d((&p_pos.0, &p_pos.1), (&a2.0, &a2.1)) == ri(2)
        && range_squared_2d((&p_neg.0, &p_neg.1), (&a2.0, &a2.1)) == ri(2);

    // Third anchor at (0, 2) reads exact distance 1 from (0, 1) and 3 from (0, -1).
    let r3_pos = range_squared_2d((&p_pos.0, &p_pos.1), (&a3.0, &a3.1))
        .exact_sqrt()
        .expect("sqrt(1)");
    let r3_neg = range_squared_2d((&p_neg.0, &p_neg.1), (&a3.0, &a3.1))
        .exact_sqrt()
        .expect("sqrt(9)");

    let sep_below_1 = range_intervals_separate(&r3_pos, &r3_neg, &r(99, 100));
    let sep_at_1 = range_intervals_separate(&r3_pos, &r3_neg, &ri(1));

    let ok = w_pos == eye
        && w_neg == eye
        && same_r1
        && same_r2
        && r3_pos == ri(1)
        && r3_neg == ri(3)
        && sep_below_1
        && !sep_at_1;

    emit_law(
        "d6_range_anchor_ambiguity",
        "Observability Gramian",
        "frob_conformance::compendium::d6::range_observability_gramian_2d",
        ok,
        format!(
            "W==I={} r3=({r3_pos},{r3_neg}) sep(0.99)={sep_below_1} sep(1)={sep_at_1}",
            w_pos == eye && w_neg == eye
        ),
        "W=I at both points, r3=(1,3), separates iff eps<1".to_owned(),
        None,
        None,
    );
    assert!(ok);
}

#[test]
fn d6_nc_observability_local_rank_as_distinguishable() {
    // Full local rank (W = I, det = 1) does NOT imply global distinguishability on two anchors.
    let a1 = (ri(-1), ri(0));
    let a2 = (ri(1), ri(0));
    let p_pos = (ri(0), ri(1));
    let p_neg = (ri(0), ri(-1));
    let anchors2 = [(&a1.0, &a1.1), (&a2.0, &a2.1)];
    let w = range_observability_gramian_2d((&p_pos.0, &p_pos.1), &anchors2).expect("W");
    let local_full_rank = &(&w[0][0] * &w[1][1]) - &(&w[0][1] * &w[1][0]) > Rat::zero();
    let globally_identical = range_squared_2d((&p_pos.0, &p_pos.1), (&a1.0, &a1.1))
        == range_squared_2d((&p_neg.0, &p_neg.1), (&a1.0, &a1.1))
        && range_squared_2d((&p_pos.0, &p_pos.1), (&a2.0, &a2.1))
            == range_squared_2d((&p_neg.0, &p_neg.1), (&a2.0, &a2.1));
    let caught = local_full_rank && globally_identical;

    emit_nc(
        "d6_nc_observability_local_rank_as_distinguishable",
        "Observability Gramian",
        "frob_conformance::compendium::d6::range_observability_gramian_2d",
        caught,
        format!("local_full_rank={local_full_rank} global_ambiguity={globally_identical}"),
        "full local rank is insufficient for global distinguishability".to_owned(),
        None,
        None,
    );
    assert!(caught);
}

// =========================================================================
// Row 9: Region certificate
// =========================================================================

#[test]
fn d6_paving_side_fractions() {
    // 10^4 boxes -> 13 bisections (2^13 = 8192 <= 10^4 < 16384 = 2^14).
    let s20 = paving_side_fraction(13, 20);
    let s10 = paving_side_fraction(13, 10);
    let exp20 = 2.0_f64.powf(-13.0 / 20.0); // 0.637280... ≈ 0.64
    let exp10 = 2.0_f64.powf(-13.0 / 10.0); // 0.406126... ≈ 0.41

    let ok = (s20 - exp20).abs() <= 1e-12
        && (s10 - exp10).abs() <= 1e-12
        && (s20 - 0.64).abs() < 0.005
        && (s10 - 0.41).abs() < 0.005;

    emit_law(
        "d6_paving_side_fractions",
        "Region certificate",
        "frob_conformance::compendium::d6::classify_region_enclosure",
        ok,
        format!("d20={s20:.6} d10={s10:.6}"),
        "d20=0.637280 (~0.64) d10=0.406126 (~0.41)".to_owned(),
        Some("1e-6"),
        None,
    );
    assert!(ok);
}

#[test]
fn d6_enclosure_contains_samples() {
    // Constraint c(x, y) = x*y - 1 <= 0 on three boxes: feasible, infeasible, undecided.
    let eval_c = |x: &Rat, y: &Rat| &(x * y) - &ri(1);
    let enc_c = |bx: &IntervalRat, by: &IntervalRat| bx.mul(by).sub(&IntervalRat::point(ri(1)));

    let boxes = [
        (
            IntervalRat::new(r(1, 4), r(1, 2)),
            IntervalRat::new(r(1, 2), ri(1)),
            RegionVerdict::Feasible,
        ),
        (
            IntervalRat::new(r(3, 2), ri(2)),
            IntervalRat::new(ri(1), r(3, 2)),
            RegionVerdict::Infeasible,
        ),
        (
            IntervalRat::new(r(1, 2), r(3, 2)),
            IntervalRat::new(r(1, 2), r(3, 2)),
            RegionVerdict::Undecided,
        ),
    ];

    let mut all_ok = true;
    for (bx, by, expected_verdict) in &boxes {
        let enc = enc_c(bx, by);
        if classify_region_enclosure(&enc) != *expected_verdict {
            all_ok = false;
        }
        // Sample 5x5 exact rational grid inside the box; every exact value must lie in `enc`.
        for ix in 0..=4_i64 {
            let tx = r(ix, 4);
            let x = &bx.lo + &(&(&bx.hi - &bx.lo) * &tx);
            for iy in 0..=4_i64 {
                let ty = r(iy, 4);
                let y = &by.lo + &(&(&by.hi - &by.lo) * &ty);
                let val = eval_c(&x, &y);
                if !enc.contains(&val) {
                    all_ok = false;
                }
            }
        }
    }

    emit_law(
        "d6_enclosure_contains_samples",
        "Region certificate",
        "frob_conformance::compendium::d6::classify_region_enclosure",
        all_ok,
        format!("all_75_exact_samples_enclosed={all_ok}"),
        "all 75 exact samples lie inside interval enclosure".to_owned(),
        None,
        None,
    );
    assert!(all_ok);
}

#[test]
fn d6_nc_region_inward_enclosure() {
    // True constraint c(x) = x - 1 <= 0 on box [101/100, 102/100] has true enclosure [1/100, 2/100]
    // (Infeasible: every point violates c(x) <= 0).
    let true_enc = IntervalRat::new(r(1, 100), r(2, 100));
    // Planted inward-rounded enclosure shrinks upper bound by 3/100 -> [-1/100, -1/100].
    let inward_enc = IntervalRat::new(r(-1, 100), r(-1, 100));

    let true_verdict = classify_region_enclosure(&true_enc);
    let inward_verdict = classify_region_enclosure(&inward_enc);
    let caught =
        true_verdict == RegionVerdict::Infeasible && inward_verdict == RegionVerdict::Feasible;

    emit_nc(
        "d6_nc_region_inward_enclosure",
        "Region certificate",
        "frob_conformance::compendium::d6::classify_region_enclosure",
        caught,
        format!("true={true_verdict:?} inward={inward_verdict:?}"),
        "inward-rounded enclosure wrongly accepts infeasible box".to_owned(),
        None,
        None,
    );
    assert!(caught);
}

// =========================================================================
// Row 10: Farkas witness
// =========================================================================

#[test]
fn d6_farkas_tiny_and_stance() {
    // 1. Tiny system: x1 + x2 = -1 with x >= 0, witness y = [1].
    let m_tiny = vec![vec![ri(1), ri(1)]];
    let r_tiny = vec![ri(-1)];
    let y_tiny = vec![ri(1)];
    let tiny_ok = verify_farkas_witness(&m_tiny, &r_tiny, &y_tiny)
        == FarkasVerdict::InfeasibleCertified
        && enumerate_basic_feasible_solutions(&m_tiny, &r_tiny).is_empty();

    // 2. Stance dual at b = 1/5 m (requires 165 N > 160 N).
    let a = r(1, 3);
    let b = r(1, 5);
    let (m_st, r_st) = stance_standard_form(&a, &b, &ri(400), &ri(60), &ri(30), &ri(160));
    let y_st = stance_farkas_dual_witness(&a, &b);
    let stance_dual_ok = verify_farkas_witness(&m_st, &r_st, &y_st)
        == FarkasVerdict::InfeasibleCertified
        && enumerate_basic_feasible_solutions(&m_st, &r_st).is_empty();

    // 3. Law: a feasible system (b = 1/4 m) has vertices and rejects the candidate dual witness.
    let b_feas = r(1, 4);
    let (m_ok, r_ok) = stance_standard_form(&a, &b_feas, &ri(400), &ri(60), &ri(30), &ri(160));
    let y_ok = stance_farkas_dual_witness(&a, &b_feas);
    let feas_has_no_witness = !enumerate_basic_feasible_solutions(&m_ok, &r_ok).is_empty()
        && verify_farkas_witness(&m_ok, &r_ok, &y_ok) == FarkasVerdict::Unknown;

    let ok = tiny_ok && stance_dual_ok && feas_has_no_witness;
    emit_law(
        "d6_farkas_tiny_and_stance",
        "Farkas witness",
        "frob_conformance::compendium::d6::verify_farkas_witness",
        ok,
        format!(
            "tiny={tiny_ok} stance_dual={stance_dual_ok} feas_no_witness={feas_has_no_witness}"
        ),
        "tiny=true stance_dual=true feas_no_witness=true".to_owned(),
        None,
        None,
    );
    assert!(ok);
}

#[test]
fn d6_nc_farkas_non_strict_witness() {
    // Non-strict witness (r^T y == 0) must be refused as Unknown, never InfeasibleCertified.
    let m = vec![vec![ri(1), ri(1)]];
    let r_zero = vec![ri(0)];
    let y_non_strict = vec![ri(1)]; // M^T y = [1, 1] >= 0, r^T y = 0 (NOT < 0)
    let v1 = verify_farkas_witness(&m, &r_zero, &y_non_strict);

    // At the exact boundary b = 3/14 m, stance dual gives r^T y = 160 - 160 = 0 (NOT < 0).
    let a = r(1, 3);
    let b = r(3, 14);
    let (m_st, r_st) = stance_standard_form(&a, &b, &ri(400), &ri(60), &ri(30), &ri(160));
    let y_st = stance_farkas_dual_witness(&a, &b);
    let v2 = verify_farkas_witness(&m_st, &r_st, &y_st);

    let caught = v1 == FarkasVerdict::Unknown && v2 == FarkasVerdict::Unknown;
    emit_nc(
        "d6_nc_farkas_non_strict_witness",
        "Farkas witness",
        "frob_conformance::compendium::d6::verify_farkas_witness",
        caught,
        format!("zero_rhs={v1:?} boundary_3_14={v2:?}"),
        "non-strict r^T y == 0 rejected as Unknown".to_owned(),
        None,
        None,
    );
    assert!(caught);
}

// =========================================================================
// Row 11: Stance family
// =========================================================================

#[test]
fn d6_stance_minimum_three_fourteenths() {
    let a = r(1, 3);
    let w = ri(400);
    let mx = ri(60);
    let my = ri(30);
    let cap = ri(160);

    let b_min = stance_minimum_half_width(&a, &mx, &my, &cap).expect("b_min");
    let verts_min = stance_solve_vertices(&a, &b_min, &w, &mx, &my, &cap);
    let expected_alloc = [ri(160), ri(130), ri(110), ri(0)];

    // At b = 1/5 m: infeasible by vertex enumeration, foot-1 min force is 165 N vs 160 N cap.
    let b_bad = r(1, 5);
    let verts_bad = stance_solve_vertices(&a, &b_bad, &w, &mx, &my, &cap);
    let f1_req = stance_foot1_min_force(&a, &b_bad, &mx, &my);

    let ok = b_min == r(3, 14)
        && verts_min == vec![expected_alloc]
        && verts_bad.is_empty()
        && f1_req == ri(165);

    emit_law(
        "d6_stance_minimum_three_fourteenths",
        "Stance family",
        "frob_conformance::compendium::d6::stance_solve_vertices",
        ok,
        format!("b_min={b_min} alloc={verts_min:?} f1_at_0.20={f1_req}"),
        "b_min=3/14 alloc=(160,130,110,0) f1_at_0.20=165".to_owned(),
        None,
        Some("m"),
    );
    assert!(ok);
}

#[test]
fn d6_stance_passive_springs() {
    let a = r(1, 3);
    let b = r(1, 4);
    let w = ri(400);
    let mx = ri(60);
    let my = ri(30);
    let cap = ri(160);

    // Active vertices at b = 1/4 m are [150, 140, 110, 0] and [160, 130, 100, 10];
    // their exact midpoint is the interior active allocation (155, 135, 105, 5) N!
    let verts = stance_solve_vertices(&a, &b, &w, &mx, &my, &cap);
    assert_eq!(verts.len(), 2, "expected 2 active stance vertices at b=1/4");
    let half = r(1, 2);
    let active_mid = [
        &(&verts[0][0] + &verts[1][0]) * &half,
        &(&verts[0][1] + &verts[1][1]) * &half,
        &(&verts[0][2] + &verts[1][2]) * &half,
        &(&verts[0][3] + &verts[1][3]) * &half,
    ];
    let passive = stance_passive_equal_springs(&a, &b, &w, &mx, &my);

    let ok = active_mid == [ri(155), ri(135), ri(105), ri(5)]
        && active_mid.iter().all(|f| !f.is_neg() && *f <= cap)
        && passive == [ri(175), ri(115), ri(85), ri(25)]
        && passive[0] > cap;

    emit_law(
        "d6_stance_passive_springs",
        "Stance family",
        "frob_conformance::compendium::d6::stance_solve_vertices",
        ok,
        format!("active={active_mid:?} passive={passive:?}"),
        "active=(155,135,105,5) passive=(175,115,85,25)".to_owned(),
        None,
        Some("N"),
    );
    assert!(ok);
}

#[test]
fn d6_nc_stance_support_polygon_only() {
    // At b = 1/5 m, CoM (0.15, 0.075) is well inside [-1/3, 1/3] x [-1/5, 1/5] and 400 <= 640 N,
    // so support-polygon + total-capacity wrongly ACCEPTS while the exact stance model REJECTS.
    let a = r(1, 3);
    let b = r(1, 5);
    let naive_ok = stance_support_polygon_only(&a, &b, &ri(400), &ri(60), &ri(30), &ri(160));
    let exact_ok = !stance_solve_vertices(&a, &b, &ri(400), &ri(60), &ri(30), &ri(160)).is_empty();
    let caught = naive_ok && !exact_ok;

    emit_nc(
        "d6_nc_stance_support_polygon_only",
        "Stance family",
        "frob_conformance::compendium::d6::stance_solve_vertices",
        caught,
        format!("naive_support_polygon={naive_ok} exact_stance={exact_ok}"),
        "support-polygon + total-capacity accepts infeasible b=1/5".to_owned(),
        None,
        None,
    );
    assert!(caught);
}

// =========================================================================
// Row 12: Dominance by unreachability
// =========================================================================

#[test]
fn d6_dominance_surface_parameter() {
    let rep = dominance_threshold_product(&r(3, 5), &r(2, 5));
    let ok = rep.reachable_pairs == vec![(false, false), (false, true), (true, true)]
        && rep.b_dominates_a
        && rep.b_gain_measure == r(1, 5);

    emit_law(
        "d6_dominance_surface_parameter",
        "Dominance by unreachability",
        "frob_conformance::compendium::d6::dominance_threshold_product",
        ok,
        format!(
            "pairs={:?} dominates={} gain={}",
            rep.reachable_pairs, rep.b_dominates_a, rep.b_gain_measure
        ),
        "pairs=[(0,0),(0,1),(1,1)] dominates=true gain=1/5".to_owned(),
        None,
        None,
    );
    assert!(ok);
}

#[test]
fn d6_nc_dominance_separate_enclosures() {
    let joint = dominance_threshold_product(&r(3, 5), &r(2, 5));
    let separate = dominance_separate_enclosures(&r(3, 5), &r(2, 5));
    // Separate enclosures spuriously admit (true, false).
    let separate_admits_10 = separate.contains(&(true, false));

    // Tied branches control: if A succeeds for z >= 1/5 and B succeeds for z >= 2/5, evaluating
    // only tied endpoints z = 0 and z = 1 misses (1, 0), whereas joint product catches (1, 0).
    let flipped = dominance_threshold_product(&r(1, 5), &r(2, 5));
    let tied_only_misses_10 = [ri(0), ri(1)]
        .iter()
        .all(|z| !(*z >= r(1, 5) && !(*z >= r(2, 5))));

    let caught =
        joint.b_dominates_a && separate_admits_10 && !flipped.b_dominates_a && tied_only_misses_10;

    emit_nc(
        "d6_nc_dominance_separate_enclosures",
        "Dominance by unreachability",
        "frob_conformance::compendium::d6::dominance_threshold_product",
        caught,
        format!("separate_admits_10={separate_admits_10} tied_misses_10={tied_only_misses_10}"),
        "separate enclosures admit impossible (1,0) and tied branches hide real (1,0)".to_owned(),
        None,
        None,
    );
    assert!(caught);
}

// =========================================================================
// Row 13: Smale's α-test
// =========================================================================

#[test]
fn d6_alpha_test_sqrt2() {
    // f(x) = x^2 - 2
    let a = ri(1);
    let b = ri(0);
    let c = ri(-2);

    let r1 = smale_alpha_quadratic(&a, &b, &c, &r(17, 12)).expect("z = 17/12");
    let r2 = smale_alpha_quadratic(&a, &b, &c, &ri(1)).expect("z = 1");

    let ok = r1.beta == r(1, 408)
        && r1.gamma == r(6, 17)
        && r1.alpha == r(1, 1156)
        && r1.certified_quadratic
        && r1.certified_robust_real
        && r2.alpha == r(1, 4)
        && !r2.certified_quadratic
        && !r2.certified_robust_real;

    emit_law(
        "d6_alpha_test_sqrt2",
        "Smale's α-test",
        "frob_conformance::compendium::d6::smale_alpha_quadratic",
        ok,
        format!(
            "z=17/12:(beta={},gamma={},alpha={},cert={}) z=1:(alpha={},cert={})",
            r1.beta, r1.gamma, r1.alpha, r1.certified_quadratic, r2.alpha, r2.certified_quadratic
        ),
        "z=17/12:(1/408,6/17,1/1156,true) z=1:(1/4,false)".to_owned(),
        None,
        None,
    );
    assert!(ok);
}

#[test]
fn d6_nc_alpha_floating_residual() {
    // f(x) = (x - 1)^2 + 10^-8 = x^2 - 2x + (1 + 10^-8) has NO real root, yet at z = 1 + 10^-5
    // its residual |f(z)| = 1.01e-10 is tiny. A residual-only test falsely accepts it, while
    // Smale's exact alpha-test gives alpha = (10^-10 + 10^-8) / (4 * 10^-10) = 101/4 > 0.157671
    // and rejects it!
    let a = ri(1);
    let b = ri(-2);
    let c = r(100_000_001, 100_000_000);
    let z = r(100_001, 100_000);

    let fz = &(&(&a * &(&z * &z)) + &(&b * &z)) + &c;
    let residual_looks_small = fz.abs() < r(1, 1_000_000);
    let alpha_res = smale_alpha_quadratic(&a, &b, &c, &z).expect("non-zero derivative");
    let caught = residual_looks_small && !alpha_res.certified_quadratic;

    emit_nc(
        "d6_nc_alpha_floating_residual",
        "Smale's α-test",
        "frob_conformance::compendium::d6::smale_alpha_quadratic",
        caught,
        format!(
            "residual_small={residual_looks_small} alpha={}",
            alpha_res.alpha
        ),
        "small residual on rootless polynomial rejected by Smale alpha-test".to_owned(),
        None,
        None,
    );
    assert!(caught);
}

// =========================================================================
// Row 14: Three-pose dyad
// =========================================================================

#[test]
fn d6_three_pose_circumcentre() {
    let p1 = (ri(1), ri(0));
    let p2 = (ri(0), ri(1));
    let p3 = (ri(-1), ri(0));
    let pivot = three_pose_circumcentre((&p1.0, &p1.1), (&p2.0, &p2.1), (&p3.0, &p3.1))
        .expect("non-collinear circumcentre");
    let ok = pivot.center == (ri(0), ri(0)) && pivot.radius_sq == ri(1);

    emit_law(
        "d6_three_pose_circumcentre",
        "Three-pose dyad",
        "frob_conformance::compendium::d6::three_pose_circumcentre",
        ok,
        format!(
            "O=({},{}) R^2={}",
            pivot.center.0, pivot.center.1, pivot.radius_sq
        ),
        "O=(0,0) R^2=1".to_owned(),
        None,
        None,
    );
    assert!(ok);
}

#[test]
fn d6_nc_three_pose_collinear() {
    let p1 = (ri(0), ri(0));
    let p2 = (ri(1), ri(1));
    let p3 = (ri(2), ri(2));
    let res = three_pose_circumcentre((&p1.0, &p1.1), (&p2.0, &p2.1), (&p3.0, &p3.1));
    let caught = matches!(res, Err(ref det) if det.is_zero());

    emit_nc(
        "d6_nc_three_pose_collinear",
        "Three-pose dyad",
        "frob_conformance::compendium::d6::three_pose_circumcentre",
        caught,
        format!("collinear_result={res:?}"),
        "Err(0) degenerate determinant for collinear poses".to_owned(),
        None,
        None,
    );
    assert!(caught);
}

// =========================================================================
// Row 15: Minimal failing ideal
// =========================================================================

#[test]
fn d6_minimal_ideal_3_6() {
    // 8 edits indexed 0..8 (representing edits 1..8); failure holds iff edits 3 and 6 (bits 2 and 5)
    // are both present.
    let prereqs = [0u32; 8];
    let target = (1u32 << 2) | (1u32 << 5);
    let fails = |mask: u32| (mask & target) == target;

    let full = 0xFFu32;
    let found = find_minimal_failing_ideal(full, &prereqs, fails).expect("minimal failing ideal");
    let ok = found == target && is_one_minimal_failing_ideal(found, &prereqs, fails);

    emit_law(
        "d6_minimal_ideal_3_6",
        "Minimal failing ideal",
        "frob_conformance::compendium::d6::find_minimal_failing_ideal",
        ok,
        format!("found_mask=0x{found:02x}"),
        format!("expected_mask=0x{target:02x} ({{3, 6}})"),
        None,
        None,
    );
    assert!(ok);
}

#[test]
fn d6_non_monotone_grease_rug() {
    // Edit 1 (bit 0) = grease patch; edit 2 (bit 1) = rug over grease patch (prereq: bit 0).
    // {1} fails; {1, 2} passes (rug masks grease); empty set passes.
    let prereqs = [0u32, 1u32 << 0];
    let fails = |mask: u32| mask == (1u32 << 0);

    let grease_only = 1u32 << 0;
    let grease_and_rug = (1u32 << 0) | (1u32 << 1);

    let ideal_check = is_order_ideal(grease_only, &prereqs)
        && is_order_ideal(grease_and_rug, &prereqs)
        && !is_order_ideal(1u32 << 1, &prereqs);
    let non_monotone = fails(grease_only) && !fails(grease_and_rug);
    let found = find_minimal_failing_ideal(grease_only, &prereqs, fails).expect("grease ideal");
    let ok = ideal_check
        && non_monotone
        && found == grease_only
        && is_one_minimal_failing_ideal(found, &prereqs, fails);

    emit_law(
        "d6_non_monotone_grease_rug",
        "Minimal failing ideal",
        "frob_conformance::compendium::d6::find_minimal_failing_ideal",
        ok,
        format!("found=0x{found:02x} non_monotone={non_monotone}"),
        "found={1}, {1,2} passes (non-monotone)".to_owned(),
        None,
        None,
    );
    assert!(ok);
}

#[test]
fn d6_nc_minimal_ideal_not_minimum() {
    // Two disjoint failing ideals: A = {1, 2, 3} (size 3, 1-minimal) and B = {4, 5} (size 2,
    // global minimum). Starting from A returns A (1-minimal, NOT minimum cardinality 2), proving
    // a 1-minimal ideal must never be reported as a minimum-size ideal.
    let prereqs = [0u32; 5];
    let ideal_a = (1u32 << 0) | (1u32 << 1) | (1u32 << 2);
    let ideal_b = (1u32 << 3) | (1u32 << 4);
    let fails = |mask: u32| (mask & ideal_a) == ideal_a || (mask & ideal_b) == ideal_b;

    let found_from_a = find_minimal_failing_ideal(ideal_a, &prereqs, fails).expect("ideal A");
    let found_from_b = find_minimal_failing_ideal(ideal_b, &prereqs, fails).expect("ideal B");
    let caught = found_from_a == ideal_a
        && is_one_minimal_failing_ideal(found_from_a, &prereqs, fails)
        && found_from_a.count_ones() == 3
        && found_from_b.count_ones() == 2;

    emit_nc(
        "d6_nc_minimal_ideal_not_minimum",
        "Minimal failing ideal",
        "frob_conformance::compendium::d6::find_minimal_failing_ideal",
        caught,
        format!(
            "one_minimal_size={} global_min_size={}",
            found_from_a.count_ones(),
            found_from_b.count_ones()
        ),
        "1-minimal ideal (size 3) is distinct from global minimum (size 2)".to_owned(),
        None,
        None,
    );
    assert!(caught);
}
