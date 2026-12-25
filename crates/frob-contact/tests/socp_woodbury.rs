#![forbid(unsafe_code)]

//! Owned integration tests for `frob-contact` Lorentz-cone SOCP, Woodbury Delassus,
//! and Cache-Oblivious vEB BVH broadphase (`RCB-07B`).

use frob_algebra::{DenseMatrix, solve_dense};
use frob_contact::{
    Aabb3, ContactProblem, ContactSolverError, LorentzImpulse, VebBvh, WoodburyError,
    brute_force_pairs, project_lorentz_cone, solve_lorentz_socp, woodbury_rank1_update,
};

#[test]
fn lorentz_cone_is_isotropic_across_all_36_headings_unlike_pyramid() {
    let mu = 0.70;
    let mut ref_norm: Option<f64> = None;
    for deg in (0..360).step_by(10) {
        let th = (deg as f64).to_radians();
        let prob = ContactProblem {
            v_free: [-1.0, 2.5 * th.cos(), 2.5 * th.sin()],
            delassus: [[0.5, 0.0, 0.0], [0.0, 0.5, 0.0], [0.0, 0.0, 0.5]],
            mu,
            restitution: 0.0,
        };
        let sol = solve_lorentz_socp(prob, 200, 1e-12).expect("SOCP solve");
        assert!(sol.impulse.in_lorentz_cone(mu, 1e-10));
        assert!(sol.friction_dissipation_j >= 0.0);
        assert!(sol.impact_dissipation_j >= 0.0);
        let t_norm = sol.impulse.tangent_norm();
        if let Some(rn) = ref_norm {
            assert!(
                (t_norm - rn).abs() < 1e-10,
                "heading {deg} deg anisotropy: {t_norm} vs {rn}"
            );
        } else {
            ref_norm = Some(t_norm);
        }
    }
}

#[test]
fn woodbury_rank1_update_matches_direct_dense_inverse_to_1e12() {
    let mut a = DenseMatrix::zeros(3, 3);
    let rows = [[4.0, 0.5, -0.2], [0.5, 3.0, 0.4], [-0.2, 0.4, 2.5]];
    for (i, r) in rows.iter().enumerate() {
        for (j, &v) in r.iter().enumerate() {
            a.set(i, j, v);
        }
    }
    // Build A^{-1} column by column via dense solve
    let mut a_inv = DenseMatrix::zeros(3, 3);
    for c in 0..3 {
        let mut e = [0.0; 3];
        e[c] = 1.0;
        let col = solve_dense(&a, &e).expect("inv col");
        for (r, &v) in col.iter().enumerate() {
            a_inv.set(r, c, v);
        }
    }
    let u = [0.6, -0.3, 0.9];
    let v = [0.4, 0.7, -0.2];
    let updated_inv = woodbury_rank1_update(&a_inv, &u, &v).expect("woodbury update");

    // Verify (A + u v^T) * updated_inv == I to < 1e-12
    let mut a_plus = a.clone();
    for (i, &ui) in u.iter().enumerate() {
        for (j, &vj) in v.iter().enumerate() {
            a_plus.set(i, j, a_plus.get(i, j) + ui * vj);
        }
    }
    let prod = a_plus.matmul(&updated_inv).expect("prod");
    let err = prod
        .sub(&DenseMatrix::identity(3))
        .expect("diff")
        .frobenius_norm();
    assert!(err < 1e-12, "woodbury err = {err:e}");
}

#[test]
fn veb_bvh_matches_brute_force_identically_and_falls_back_below_16() {
    // < 16 bodies uses brute-force fallback
    let small: Vec<Aabb3> = (0..8)
        .map(|i| {
            let x = (i as f64) * 0.4;
            Aabb3::new([x, 0.0, 0.0], [x + 0.6, 1.0, 1.0])
        })
        .collect();
    let bvh_small = VebBvh::build(&small);
    assert!(bvh_small.uses_brute_force_fallback());
    assert_eq!(
        bvh_small.query_overlapping_pairs(),
        brute_force_pairs(&small)
    );

    // 40 bodies uses vEB layout and matches brute-force pairs identically
    let many: Vec<Aabb3> = (0..40)
        .map(|i| {
            let x = ((i * 7) % 13) as f64 * 0.5;
            let y = ((i * 5) % 11) as f64 * 0.5;
            let z = ((i * 3) % 7) as f64 * 0.5;
            Aabb3::new([x, y, z], [x + 0.75, y + 0.75, z + 0.75])
        })
        .collect();
    let bvh_many = VebBvh::build(&many);
    assert!(!bvh_many.uses_brute_force_fallback());
    assert!(bvh_many.node_count() >= many.len());
    assert_eq!(bvh_many.query_overlapping_pairs(), brute_force_pairs(&many));
}

#[test]
fn lorentz_socp_fails_closed_on_nonfinite_velocity_offdiagonal_delassus_and_tol() {
    let valid_delassus = [[0.5, 0.0, 0.0], [0.0, 0.5, 0.0], [0.0, 0.0, 0.5]];

    let nan_vel = ContactProblem {
        v_free: [f64::NAN, 0.0, 0.0],
        delassus: valid_delassus,
        mu: 0.5,
        restitution: 0.0,
    };
    assert!(matches!(
        solve_lorentz_socp(nan_vel, 50, 1e-9),
        Err(ContactSolverError::NonFiniteInput { field: "v_free" })
    ));

    let nan_offdiag = ContactProblem {
        v_free: [-1.0, 0.5, 0.0],
        delassus: [[0.5, f64::NAN, 0.0], [0.0, 0.5, 0.0], [0.0, 0.0, 0.5]],
        mu: 0.5,
        restitution: 0.0,
    };
    assert!(matches!(
        solve_lorentz_socp(nan_offdiag, 50, 1e-9),
        Err(ContactSolverError::NonFiniteInput { field: "delassus" })
    ));

    let valid_prob = ContactProblem {
        v_free: [-1.0, 0.5, 0.0],
        delassus: valid_delassus,
        mu: 0.5,
        restitution: 0.0,
    };
    assert!(matches!(
        solve_lorentz_socp(valid_prob, 50, f64::NAN),
        Err(ContactSolverError::NonFiniteInput { field: "tol" })
    ));
}

#[test]
fn lorentz_projection_woodbury_socp_and_aabb_handle_extreme_scales_and_nonfinite_guards() {
    // 1. project_lorentz_cone stays finite and inside cone even at huge mu = 1e200 and extreme raw scale
    let huge_mu = project_lorentz_cone(LorentzImpulse::new(1.0, 2.0, 0.0), 1e200);
    assert!(huge_mu.fn_n.is_finite() && huge_mu.ft1.is_finite() && huge_mu.ft2.is_finite());
    assert!(huge_mu.in_lorentz_cone(1e200, 1e-9));

    let extreme_raw = project_lorentz_cone(LorentzImpulse::new(0.0, 1e308, 1e308), 1.0);
    assert!(
        extreme_raw.fn_n.is_finite() && extreme_raw.ft1.is_finite() && extreme_raw.ft2.is_finite()
    );
    assert!(extreme_raw.in_lorentz_cone(1.0, 1e295));

    // Non-finite projection inputs fail closed to zero impulse; negative mu rejected by in_lorentz_cone
    assert_eq!(
        project_lorentz_cone(LorentzImpulse::new(f64::NAN, 1.0, 0.0), 0.5),
        LorentzImpulse::new(0.0, 0.0, 0.0)
    );
    assert!(!LorentzImpulse::new(1.0, 0.0, 0.0).in_lorentz_cone(-0.1, 1.0));

    // 2. woodbury_rank1_update rejects outer-product overflow even when v^T A^{-1} u == 0
    let id = DenseMatrix::identity(2);
    assert!(matches!(
        woodbury_rank1_update(&id, &[1e200, 0.0], &[0.0, 1e200]),
        Err(WoodburyError::SingularUpdate { .. })
    ));

    // 3. solve_lorentz_socp does not stall on stiff Delassus (1e-18) or overflow w_frob at 1e200
    let stiff = ContactProblem {
        v_free: [-1e-18, 2.5e-18, 0.0],
        delassus: [[1e-18, 0.0, 0.0], [0.0, 1e-18, 0.0], [0.0, 0.0, 1e-18]],
        mu: 0.7,
        restitution: 0.0,
    };
    let sol_stiff = solve_lorentz_socp(stiff, 200, 1e-12).expect("stiff SOCP solve");
    assert!(sol_stiff.impulse.in_lorentz_cone(0.7, 1e-9));
    assert!(sol_stiff.impulse.tangent_norm() > 0.5);

    // 4. Aabb3::center stays finite at extreme coordinates
    let huge_box = Aabb3::new([1e308, -1e308, 0.0], [1e308, 1e308, 0.0]);
    assert!(huge_box.center(0).is_finite());
    assert!(huge_box.center(1).is_finite());

    // 5. solve_lorentz_socp rejects asymmetric or indefinite Delassus matrices and converges cleanly
    //    on strongly anisotropic SPD Delassus matrices (W_nn >> W_tt).
    let asymmetric = ContactProblem {
        v_free: [-1.0, 0.5, 0.0],
        delassus: [[1.0, 0.2, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        mu: 0.5,
        restitution: 0.0,
    };
    assert!(matches!(
        solve_lorentz_socp(asymmetric, 50, 1e-9),
        Err(ContactSolverError::NonFiniteInput {
            field: "delassus_asymmetric"
        })
    ));

    let indefinite = ContactProblem {
        v_free: [-1.0, 0.5, 0.0],
        delassus: [[1.0, 2.0, 0.0], [2.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        mu: 0.5,
        restitution: 0.0,
    };
    assert!(matches!(
        solve_lorentz_socp(indefinite, 50, 1e-9),
        Err(ContactSolverError::NonFiniteInput {
            field: "delassus_not_spd"
        })
    ));

    let aniso = ContactProblem {
        v_free: [-100.0, 1.0, 0.0],
        delassus: [[1.0e6, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        mu: 0.5,
        restitution: 0.0,
    };
    let sol_aniso = solve_lorentz_socp(aniso, 100, 1e-12).expect("anisotropic SPD solve");
    assert!(sol_aniso.v_post[0].abs() < 1e-9);
    assert!(sol_aniso.impulse.in_lorentz_cone(0.5, 1e-12));
    assert!((sol_aniso.impulse.fn_n - 1.0e-4).abs() < 1e-10);
    assert!((sol_aniso.impulse.ft1 + 5.0e-5).abs() < 1e-10);

    // 6. Intermediate overflow in dissipation or Delassus product must return solution_overflow
    //    rather than masking Inf - Inf = NaN to 0.0 via .max(0.0).
    let overflow_diss = ContactProblem {
        v_free: [-1e200, 1e200, 0.0],
        delassus: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        mu: 0.5,
        restitution: 0.0,
    };
    assert!(matches!(
        solve_lorentz_socp(overflow_diss, 50, 1e-12),
        Err(ContactSolverError::NonFiniteInput {
            field: "solution_overflow"
        })
    ));
}

/// The foot Delassus matrix of `frob-learn`'s quadruped plant (`plant.rs`): body mass
/// 8 + 4 * 0.22 kg, yaw inertia from the same file, half of each per stance foot.
fn quadruped_foot_delassus(x: f64, y: f64) -> [[f64; 3]; 3] {
    let mass = 8.0 + 4.0 * 0.22;
    let inertia =
        8.0 * (0.65 * 0.65 + 0.35 * 0.35) / 12.0 + 4.0 * 0.22 * (0.26 * 0.26 + 0.19 * 0.19);
    let (m, j) = (2.0 / mass, 2.0 / inertia);
    [
        [m, 0.0, 0.0],
        [0.0, m + j * y * y, -j * x * y],
        [0.0, -j * x * y, m + j * x * x],
    ]
}

#[test]
fn quadruped_plant_feet_converge_to_1e11_within_64_iterations() {
    // RC2-07: a fixed step of 0.5 / D left these 2.5e-9 short of the plant's 1e-11 after its
    // 64 iterations. Every foot, sixteen tangential headings, sticking and sliding friction.
    let mut worst = 0.0_f64;
    for &(x, y) in &[(0.26, 0.19), (0.26, -0.19), (-0.26, 0.19), (-0.26, -0.19)] {
        for heading in 0..16 {
            let angle = f64::from(heading) * std::f64::consts::TAU / 16.0;
            for &(speed, mu) in &[(0.02, 2.0), (0.3, 0.1), (0.64, 0.8)] {
                let prob = ContactProblem {
                    v_free: [-0.0025 * 9.81, speed * angle.cos(), speed * angle.sin()],
                    delassus: quadruped_foot_delassus(x, y),
                    mu,
                    restitution: 0.0,
                };
                let sol = solve_lorentz_socp(prob, 64, 1e-11).expect("plant contact solve");
                assert!(
                    sol.residual <= 1e-11,
                    "foot ({x}, {y}) heading {heading} speed {speed} mu {mu}: residual {:e} after {} iterations",
                    sol.residual,
                    sol.iterations
                );
                assert!(sol.impulse.fn_n > 0.0);
                assert!(sol.impulse.in_lorentz_cone(mu, 1e-12));
                worst = worst.max(sol.residual);
            }
        }
    }
    assert!(worst <= 1e-11);
}

#[test]
fn coupled_spd_delassus_reports_convergence_honestly() {
    // On normal-tangential coupled Delassus matrices this Alart-Curnier scheme does not always
    // converge (about 40 % of the cases below, with the adaptive step or a fixed 0.5 alike;
    // RC2-07 hand-off). What the solver promises is that it says so: finite output, and a
    // residual at or below `tol` only for an impulse that satisfies Signorini and Coulomb.
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
    };
    let (mut converged, mut not_converged) = (0, 0);
    for case in 0..300 {
        let a = [
            [next(), next(), next()],
            [next(), next(), next()],
            [next(), next(), next()],
        ];
        let scale = [
            1.0,
            10f64.powf(3.0 * (next() + 1.0)),
            10f64.powf(3.0 * (next() + 1.0)),
        ];
        let mut w = [[0.0; 3]; 3];
        for i in 0..3 {
            for k in 0..3 {
                let dot: f64 = (0..3).map(|l| a[i][l] * a[k][l]).sum();
                let ridge = if i == k { 1.0 } else { 0.0 };
                w[i][k] = (dot + ridge) * scale[i].sqrt() * scale[k].sqrt();
            }
        }
        let mu = 0.2 + 0.8 * (next() + 1.0) / 2.0;
        let prob = ContactProblem {
            v_free: [-(next().abs() + 0.1), next(), next()],
            delassus: w,
            mu,
            restitution: 0.0,
        };
        let sol = solve_lorentz_socp(prob, 2_000, 1e-12).expect("SPD solve");
        assert!(
            sol.residual.is_finite() && sol.v_post.iter().all(|v| v.is_finite()),
            "case {case}"
        );
        assert!(sol.impulse.fn_n >= 0.0, "case {case}");
        if sol.residual <= 1e-12 {
            converged += 1;
            assert!(sol.impulse.in_lorentz_cone(mu, 1e-9), "case {case}");
            let v_n = sol.v_post[0];
            assert!(
                v_n >= -1e-6,
                "case {case}: converged with penetration velocity {v_n}"
            );
            assert!(
                sol.impulse.fn_n * v_n.max(0.0) <= 1e-6,
                "case {case}: pushes while separating"
            );
        } else {
            not_converged += 1;
            assert_eq!(
                sol.iterations, 2_000,
                "case {case}: stopped early without converging"
            );
        }
    }
    assert!(converged > 0 && converged + not_converged == 300);
}

/// `project_lorentz_cone` against an exact reference (RC2-07). Inputs, `mu` and outputs are read as
/// exact dyadic integers in units of `2^(u - 64)`, where `u` is at least 260 bits below the largest
/// input; the reference projects with exact integer comparisons for the region and a floor square
/// root for the boundary case, so it is good to at least 260 bits. Each output component must be
/// within 16 ulps of the largest input component (plus 2 subnormal ulps): the projection is
/// 1-Lipschitz, so an input rounding error cannot be amplified beyond that.
mod cone_reference {
    use frob_contact::{LorentzImpulse, project_lorentz_cone};
    use frob_core::exact::Int;

    const GUARD: usize = 64;

    /// `x = mantissa * 2^exponent` exactly.
    fn decompose(x: f64) -> (bool, u64, i32) {
        let bits = x.to_bits();
        let biased = ((bits >> 52) & 0x7ff) as i32;
        let fraction = bits & ((1_u64 << 52) - 1);
        let (mantissa, exponent) = if biased == 0 {
            (fraction, -1074)
        } else {
            (fraction | (1_u64 << 52), biased - 1075)
        };
        (bits >> 63 != 0, mantissa, exponent)
    }

    /// `x / 2^unit`, truncated toward zero (exact whenever `x` has no bit below `2^unit`).
    fn to_fixed(x: f64, unit: i32) -> Int {
        let (negative, mantissa, exponent) = decompose(x);
        let m = Int::from(mantissa);
        let magnitude = if exponent >= unit {
            m.times_pow2((exponent - unit) as usize)
        } else {
            m.trunc_pow2((unit - exponent) as usize)
        };
        if negative { -&magnitude } else { magnitude }
    }

    fn isqrt(n: &Int) -> Int {
        if n.is_zero() {
            return Int::zero();
        }
        let shift = (n.bit_len().saturating_sub(62) + 1) & !1;
        let top = n.trunc_pow2(shift).magnitude_u64().expect("62-bit head");
        let start = (top as f64).sqrt().ceil() as u64 + 2;
        let mut x = Int::from(start).times_pow2(shift / 2);
        loop {
            let (q, _) = n.div_rem(&x).expect("x > 0");
            let y = (&x + &q).trunc_pow2(1);
            if y >= x {
                return x;
            }
            x = y;
        }
    }

    /// Units exponent `u`: 260 bits below the largest input, and no input bit below it.
    fn unit_for(raw: LorentzImpulse) -> i32 {
        let parts = [raw.fn_n, raw.ft1, raw.ft2];
        let mut top = i32::MIN;
        let mut low = i32::MAX;
        for x in parts.into_iter().filter(|x| *x != 0.0) {
            let (_, m, e) = decompose(x);
            top = top.max(e + 63 - m.leading_zeros() as i32);
            low = low.min(e + m.trailing_zeros() as i32);
        }
        if top == i32::MIN {
            // All three parts are zero: any unit represents them exactly.
            return 0;
        }
        (top - 260).min(low)
    }

    /// Exact projection in units of `2^(u - GUARD)`, and which region decided it.
    fn reference(raw: LorentzImpulse, mu: f64, u: i32) -> ([Int; 3], &'static str) {
        let x = to_fixed(raw.fn_n, u);
        let a1 = to_fixed(raw.ft1, u);
        let a2 = to_fixed(raw.ft2, u);
        let (_, mm, me) = decompose(mu);
        let (mn, k) = if me >= 0 {
            (Int::from(mm).times_pow2(me as usize), 0)
        } else {
            (Int::from(mm), me.unsigned_abs() as usize)
        };
        let t2 = &(&a1 * &a1) + &(&a2 * &a2);
        let x2 = &x * &x;
        let mn2 = &mn * &mn;
        let lift = |v: &Int| v.times_pow2(GUARD);
        if !x.is_negative() && t2.times_pow2(2 * k) <= &mn2 * &x2 {
            return ([lift(&x), lift(&a1), lift(&a2)], "inside");
        }
        if !x.is_positive() && &mn2 * &t2 <= x2.times_pow2(2 * k) {
            return ([Int::zero(), Int::zero(), Int::zero()], "polar");
        }
        // Boundary: a = (x + mu t) / (1 + mu^2), tangent = a_i * mu a / t.
        let t = isqrt(&t2.times_pow2(2 * GUARD));
        let num = &x.times_pow2(GUARD + 2 * k) + &(&mn * &t).times_pow2(k);
        let den = &Int::one().times_pow2(2 * k) + &mn2;
        let a = num.div_rem(&den).expect("den > 0").0;
        let mu_a = &mn * &a;
        let t_k = t.times_pow2(k);
        let f1 = (&lift(&a1) * &mu_a).div_rem(&t_k).expect("t > 0").0;
        let f2 = (&lift(&a2) * &mu_a).div_rem(&t_k).expect("t > 0").0;
        ([a, f1, f2], "boundary")
    }

    fn check(case: &str, raw: LorentzImpulse, mu: f64) -> &'static str {
        let u = unit_for(raw);
        let (want, region) = reference(raw, mu, u);
        let got = project_lorentz_cone(raw, mu);
        let unit = u - GUARD as i32;
        let n = [raw.fn_n, raw.ft1, raw.ft2]
            .into_iter()
            .map(|x| to_fixed(x, unit).abs())
            .max()
            .expect("three parts");
        let subnormal_ulps = if -1074 - unit >= 0 {
            Int::from(2_u64).times_pow2((-1074 - unit) as usize)
        } else {
            Int::zero()
        };
        let tol = &(&n.times_pow2(4).trunc_pow2(52) + &subnormal_ulps) + &Int::from(4_u64);
        for (name, g, w) in [
            ("fn", got.fn_n, &want[0]),
            ("ft1", got.ft1, &want[1]),
            ("ft2", got.ft2, &want[2]),
        ] {
            assert!(
                g.is_finite(),
                "{case}: {name} not finite for {raw:?} mu {mu}"
            );
            let err = (&to_fixed(g, unit) - w).abs();
            assert!(
                err <= tol,
                "{case} ({region}): {name} = {g:e} is {err} units from the exact value {w} (tolerance {tol}) for {raw:?} mu {mu}"
            );
        }
        region
    }

    #[test]
    fn projection_matches_exact_reference_on_10000_random_inputs() {
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut unit = || (next() >> 11) as f64 / (1_u64 << 53) as f64;
        let mut regions = std::collections::BTreeMap::new();
        for case in 0..10_000 {
            let base = (unit() * 2000.0) as i32 - 1000;
            let mut part = |zero_chance: f64| {
                if unit() < zero_chance {
                    return 0.0;
                }
                let sign = if unit() < 0.5 { -1.0 } else { 1.0 };
                sign * (1.0 + unit()) * 2f64.powi(base - (unit() * 40.0) as i32)
            };
            let raw = LorentzImpulse::new(part(0.02), part(0.05), part(0.05));
            let mu = (1.0 + unit()) * 2f64.powi((unit() * 20.0) as i32 - 10);
            *regions
                .entry(check(&format!("case {case}"), raw, mu))
                .or_insert(0) += 1;
        }
        for region in ["inside", "polar", "boundary"] {
            assert!(
                regions.get(region).copied().unwrap_or(0) >= 500,
                "too few {region} cases: {regions:?}"
            );
        }
    }

    #[test]
    fn projection_matches_exact_reference_at_both_ends_of_the_f64_range() {
        let max = f64::MAX;
        let tiny = f64::from_bits(1); // 2^-1074
        let cases = [
            (LorentzImpulse::new(0.0, max, 0.0), 1.0, "boundary"),
            (LorentzImpulse::new(0.0, max, max), 1.0, "boundary"),
            (
                LorentzImpulse::new(-max / 4.0, max, -max / 2.0),
                0.6,
                "boundary",
            ),
            (LorentzImpulse::new(max, max, 0.0), 1.0, "inside"),
            (LorentzImpulse::new(-max, max, 0.0), 1.0, "polar"),
            (
                LorentzImpulse::new(max / 4.0, max / 4.0, max / 4.0),
                0.5,
                "boundary",
            ),
            (
                LorentzImpulse::new(7.0 * tiny, 3.0 * tiny, -5.0 * tiny),
                0.3,
                "boundary",
            ),
            (
                LorentzImpulse::new(-9.0 * tiny, 2.0 * tiny, 0.0),
                2.0,
                "polar",
            ),
            (LorentzImpulse::new(tiny, 0.0, tiny), 1.5, "inside"),
            (
                LorentzImpulse::new(f64::MIN_POSITIVE, f64::MIN_POSITIVE, -f64::MIN_POSITIVE),
                0.3,
                "boundary",
            ),
            (
                LorentzImpulse::new(3.0 * tiny, max / 8.0, -max / 8.0),
                0.7,
                "boundary",
            ),
            (LorentzImpulse::new(-max / 8.0, tiny, 0.0), 0.7, "polar"),
            (LorentzImpulse::new(max / 8.0, tiny, tiny), 0.7, "inside"),
        ];
        for (i, (raw, mu, region)) in cases.into_iter().enumerate() {
            assert_eq!(
                check(&format!("extreme {i}"), raw, mu),
                region,
                "extreme {i}: {raw:?} mu {mu}"
            );
        }
    }
}

#[test]
fn stiff_delassus_does_not_stop_prematurely_and_dissipation_conserves_work_energy() {
    // 1. Stiff SPD Delassus (1e13, condition number 3): unscaled impulse step previously broke at
    //    iteration 1 with 50% normal penetration (v_post[0] = -0.5 m/s).
    let stiff = ContactProblem {
        v_free: [-1.0, 1.0, 0.0],
        delassus: [
            [1.0e13, 5.0e12, 0.0],
            [5.0e12, 1.0e13, 0.0],
            [0.0, 0.0, 1.0e13],
        ],
        mu: 1.0,
        restitution: 0.0,
    };
    let sol_stiff = solve_lorentz_socp(stiff, 400, 1.0e-12).expect("stiff solve");
    assert!(sol_stiff.residual <= 1.0e-12);
    assert!(
        sol_stiff.v_post[0].abs() < 1.0e-9 && sol_stiff.v_post[1].abs() < 1.0e-9,
        "stiff contact left penetration/slip: {:?}",
        sol_stiff.v_post
    );

    // 2. Coupled-tangent stiff sticking (W_tt ~ 1e14): must converge to v_post = [0, 0, 0].
    let stiff_tan = ContactProblem {
        v_free: [-1.0, 1.0, 0.0],
        delassus: [
            [1.0, 0.0, 0.0],
            [0.0, 1.0e14, 5.0e13],
            [0.0, 5.0e13, 1.0e14],
        ],
        mu: 1.0,
        restitution: 0.0,
    };
    let sol_tan = solve_lorentz_socp(stiff_tan, 400, 1.0e-12).expect("stiff tangent solve");
    assert!(sol_tan.residual <= 1.0e-12);
    assert!(
        sol_tan.v_post.iter().all(|v| v.abs() < 1.0e-9),
        "stiff tangent sticking left residual slip: {:?}",
        sol_tan.v_post
    );

    // 3. Coupled normal-tangential Delassus (W[0][1] = 0.8): exact kinetic energy lost is 5/8 = 0.625 J.
    //    Independent .max(0.0) clamping previously inflated total dissipation to 5/6 = 0.8333 J (+33.3%).
    let coupled = ContactProblem {
        v_free: [-1.0, -0.5, 0.0],
        delassus: [[1.0, 0.8, 0.0], [0.8, 1.0, 0.0], [0.0, 0.0, 1.0]],
        mu: 1.0,
        restitution: 0.0,
    };
    let sol_c = solve_lorentz_socp(coupled, 500, 1.0e-13).expect("coupled solve");
    assert!(sol_c.residual <= 1.0e-13);
    assert!(sol_c.impact_dissipation_j >= 0.0 && sol_c.friction_dissipation_j >= 0.0);
    let total_diss = sol_c.impact_dissipation_j + sol_c.friction_dissipation_j;
    assert!(
        (total_diss - 0.625).abs() < 1.0e-11,
        "work-energy dissipation violated: got {total_diss}, expected 0.625"
    );
}
