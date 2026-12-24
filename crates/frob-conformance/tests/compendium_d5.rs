#![deny(unsafe_code)]

//! Appendix D.5 law tests, known answers, and negative controls (`N12-45`).
//!
//! Covers all 10 rows of `registries/compendium/d5.toml`: all 19 named unit tests from
//! `N12-45`'s test plan plus 8 dedicated `d5_nc_*` negative controls (with Row 1's negative
//! control exercised by `d5_wrong_parity_table_fails` and Row 10's negative control exercised
//! by `d5_kleene_nonmonotone_control`). Every test emits a `frob.testevidence/1` record when
//! `FROB_TEST_EVIDENCE_DIR` is set so `scripts/e2e/compendium_laws.sh` logs one `assert` line
//! per row and per control.

use frob_conformance::compendium::d5::{
    DimVec, MatQ, PlanarTwoBodyControl, PlanarTwoBodyParams, PlanarTwoBodyState, QSqrt3,
    WreathGroup, axial_image_under_reflection, brute_force_lfp_chain_product,
    brute_force_orbit_count, burnside_orbit_count, c3_commutant_det, c3_commutant_lattice_matrix,
    c3_commutant_orthonormal_block, c3_lattice_generator, c3_lattice_representation,
    c3_scalar_only_projection, canonical_derived_scales, canonical_orbit_representative, chain_le,
    character_orthogonality_sum, check_axial_cross_equivariance, check_full_similarity,
    check_geometric_similarity_only, constant_density_torque_scaling, d3_irreducible_characters,
    delay_group_scaling_ratio, delay_group_scaling_ratio_squared, dimensionless_group_basis,
    dimensionless_group_count, enumerate_hk_pairs, enumerate_normal_pairs_unfiltered, group_c2,
    group_c2_x_c2_feet, group_d3, group_d6_hexapod, group_sagittal_mirror_hexapod, group_z4_x_z2,
    is_complex_block_form_q, is_complex_block_form_sqrt3, is_equivariant_matrix,
    is_monotone_chain_product, isotypic_projector, isotypic_projector_omit_degree,
    kleene_lfp_chain_product, maxplus_eigenvalue, maxplus_eigenvector, maxplus_is_irreducible,
    maxplus_shift_entries, maxplus_trot_schedule_matrix, maxplus_verify_eigenpair,
    maxplus_wrong_max_entry, mirror_control, mirror_q, mirror_state, planar_two_body_mass_matrix,
    planar_two_body_step, reynolds_project, reynolds_project_no_inverse, sagittal_reflection_p,
    scale_factor_mlt, wreath_ports_admissible, wreath_product_orbit_count, wreath_product_order,
    wrong_parity_flip_all, wrong_parity_flip_none,
};
use frob_conformance::compendium::rat::{Rat, r, ri, vec3};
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
        format!("D.5:{row_name}"),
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

fn emit_nc(
    test_name: &str,
    row_name: &str,
    oracle: &str,
    caught: bool,
    observed: String,
    expected: String,
) {
    let mut rec = EvidenceRecord::new(
        EvidenceKind::Nc,
        format!("D.5:{row_name}"),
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
    rec.determinism = Some("D0".to_owned());
    emit_if_configured(&rec);
}

// ============================================================================
// Row 1: Equivariance of the dynamics
// ============================================================================

#[test]
fn d5_equivariance_mirrored_fixture() {
    let params = PlanarTwoBodyParams::symmetric();
    let rho = MatQ::from_ints(&[&[0, 1], &[1, 0]]);
    let rho_t = rho.transpose();

    let cases = [
        (
            PlanarTwoBodyState {
                q: [r(3, 5), r(-7, 10)],
                v: [r(1, 2), r(-4, 3)],
            },
            PlanarTwoBodyControl {
                u: [r(5, 4), r(-2, 3)],
            },
        ),
        (
            PlanarTwoBodyState {
                q: [r(-2, 7), r(9, 4)],
                v: [r(-3, 5), r(11, 6)],
            },
            PlanarTwoBodyControl {
                u: [r(-1, 3), r(7, 2)],
            },
        ),
        (
            PlanarTwoBodyState {
                q: [r(1, 2), r(-1, 3)],
                v: [r(-2, 3), r(3, 4)],
            },
            PlanarTwoBodyControl {
                u: [r(2, 5), r(-5, 6)],
            },
        ),
    ];

    for (x, u) in &cases {
        // Inertia equivariance: ρ(g) · M(q) · ρ(g)ᵀ == M(ρ(g) · q).
        let lhs_m = rho
            .mul(&planar_two_body_mass_matrix(&params, &x.q))
            .mul(&rho_t);
        let rhs_m = planar_two_body_mass_matrix(&params, &mirror_q(&x.q));
        assert_eq!(lhs_m, rhs_m, "mass matrix must satisfy ρ M(q) ρᵀ = M(ρ q)");

        // Step equivariance: f(ρ_X x, ρ_U u) == ρ_X f(x, u) across 2 composed exact-rational
        // steps (kept at 2 steps because the nonlinear degree-11 rational map grows bit-length
        // by ~11x per step in exact BigNat arithmetic).
        let mut x_orig = x.clone();
        let mut x_mir = mirror_state(x);
        let u_mir = mirror_control(u);
        for _ in 0..2 {
            x_orig = planar_two_body_step(&params, &x_orig, u);
            x_mir = planar_two_body_step(&params, &x_mir, &u_mir);
            assert_eq!(
                x_mir,
                mirror_state(&x_orig),
                "step dynamics must commute with mirror action"
            );
        }
    }

    // Axial-vector parity law under sagittal reflection P = diag(1, -1, 1): a ↦ -P·a.
    let p = sagittal_reflection_p();
    let ex = vec3(ri(1), ri(0), ri(0));
    let ey = vec3(ri(0), ri(1), ri(0));
    let ez = vec3(ri(0), ri(0), ri(1));
    assert_eq!(
        axial_image_under_reflection(&p, &ex),
        vec3(ri(-1), ri(0), ri(0)),
        "roll axis flips under sagittal mirror"
    );
    assert_eq!(
        axial_image_under_reflection(&p, &ey),
        vec3(ri(0), ri(1), ri(0)),
        "pitch axis is preserved under sagittal mirror"
    );
    assert_eq!(
        axial_image_under_reflection(&p, &ez),
        vec3(ri(0), ri(0), ri(-1)),
        "yaw axis flips under sagittal mirror"
    );

    let u_vec = vec3(r(2, 3), r(-5, 4), r(7, 2));
    let v_vec = vec3(r(-1, 2), r(3, 5), r(4, 3));
    assert!(
        check_axial_cross_equivariance(&p, &u_vec, &v_vec, |a| {
            axial_image_under_reflection(&p, a)
        }),
        "(P u) × (P v) must equal -P(u × v)"
    );

    emit_law(
        "d5_equivariance_mirrored_fixture",
        "Equivariance of the dynamics",
        "frob_conformance::compendium::d5::planar_two_body_step",
        true,
        "2-step mirror equivariance across 3 nonlinear states + inertia + axial (-P a) exact"
            .into(),
        "f(rho_X x, rho_U u) == rho_X f(x, u) and rho M(q) rho^T == M(rho q)".into(),
        None,
        None,
    );
}

#[test]
fn d5_wrong_parity_table_fails() {
    let p = sagittal_reflection_p();
    let ex = vec3(ri(1), ri(0), ri(0));
    let ey = vec3(ri(0), ri(1), ri(0));
    let ez = vec3(ri(0), ri(0), ri(1));

    // Wrong parity table 1: flips all three axes (fails on pitch axis e_y and cross product).
    assert_ne!(
        wrong_parity_flip_all(&ey),
        axial_image_under_reflection(&p, &ey),
        "flip-all parity table must disagree on pitch axis e_y"
    );
    let u_vec = vec3(ri(1), ri(2), ri(3));
    let v_vec = vec3(ri(-2), ri(1), ri(5));
    let flip_all_cross_ok =
        check_axial_cross_equivariance(&p, &u_vec, &v_vec, wrong_parity_flip_all);
    assert!(
        !flip_all_cross_ok,
        "flip-all parity must violate cross-product equivariance"
    );

    // Wrong parity table 2: flips none of the axes (fails on roll e_x and yaw e_z).
    assert_ne!(
        wrong_parity_flip_none(&ex),
        axial_image_under_reflection(&p, &ex),
        "flip-none parity table must disagree on roll axis e_x"
    );
    assert_ne!(
        wrong_parity_flip_none(&ez),
        axial_image_under_reflection(&p, &ez),
        "flip-none parity table must disagree on yaw axis e_z"
    );
    let flip_none_cross_ok =
        check_axial_cross_equivariance(&p, &u_vec, &v_vec, wrong_parity_flip_none);
    assert!(
        !flip_none_cross_ok,
        "flip-none parity must violate cross-product equivariance"
    );

    // One-sided payload breaks both mass-matrix and dynamics equivariance.
    let asym = PlanarTwoBodyParams::with_one_sided_payload(ri(2));
    let rho = MatQ::from_ints(&[&[0, 1], &[1, 0]]);
    let x = PlanarTwoBodyState {
        q: [r(1, 2), r(-1, 3)],
        v: [r(1, 4), r(-1, 5)],
    };
    let u = PlanarTwoBodyControl { u: [ri(3), ri(-1)] };
    let lhs_m = rho.mul(&planar_two_body_mass_matrix(&asym, &x.q)).mul(&rho);
    let rhs_m = planar_two_body_mass_matrix(&asym, &mirror_q(&x.q));
    assert_ne!(
        lhs_m, rhs_m,
        "one-sided payload must break inertia equivariance"
    );

    let step_mir = planar_two_body_step(&asym, &mirror_state(&x), &mirror_control(&u));
    let mir_step = mirror_state(&planar_two_body_step(&asym, &x, &u));
    assert_ne!(
        step_mir, mir_step,
        "one-sided payload must break dynamics equivariance"
    );

    emit_nc(
        "d5_wrong_parity_table_fails",
        "Equivariance of the dynamics",
        "frob_conformance::compendium::d5::planar_two_body_step",
        true,
        "flip-all=false, flip-none=false, one-sided-payload=broken".into(),
        "wrong parity tables and asymmetric payload both violate equivariance".into(),
    );
}

// ============================================================================
// Row 2: Reynolds projection
// ============================================================================

#[test]
fn d5_reynolds_idempotent_and_equivariant() {
    // Test across C2 (swap), C3 (lattice rotation), and D3 (permutation on R^3).
    let c2_rep = vec![MatQ::eye(2), MatQ::from_ints(&[&[0, 1], &[1, 0]])];
    let w2 = MatQ::from_rows(vec![vec![r(3, 2), r(-5, 4)], vec![r(7, 3), r(1, 5)]]);
    let p_c2 = reynolds_project(&c2_rep, &c2_rep, &w2);
    assert!(is_equivariant_matrix(&c2_rep, &c2_rep, &p_c2));
    assert_eq!(reynolds_project(&c2_rep, &c2_rep, &p_c2), p_c2);

    let c3_rep = c3_lattice_representation();
    let p_c3 = reynolds_project(&c3_rep, &c3_rep, &w2);
    assert!(is_equivariant_matrix(&c3_rep, &c3_rep, &p_c3));
    assert_eq!(reynolds_project(&c3_rep, &c3_rep, &p_c3), p_c3);

    // Distinct rho_out (D3 natural 3D) and rho_in (D3 sign 1D): invariant linear maps R -> R^3.
    let d3 = group_d3();
    let d3_nat: Vec<MatQ> = d3.elements.iter().map(|p| p.perm_matrix()).collect();
    let chars = d3_irreducible_characters(&d3);
    let d3_triv: Vec<MatQ> = chars[0]
        .2
        .iter()
        .map(|v| MatQ::from_rows(vec![vec![v.clone()]]))
        .collect();
    let w3x1 = MatQ::from_rows(vec![vec![ri(1)], vec![ri(4)], vec![ri(-2)]]);
    let p_3x1 = reynolds_project(&d3_nat, &d3_triv, &w3x1);
    assert!(is_equivariant_matrix(&d3_nat, &d3_triv, &p_3x1));
    assert_eq!(reynolds_project(&d3_nat, &d3_triv, &p_3x1), p_3x1);
    // Average of (1, 4, -2) is (1, 1, 1).
    assert_eq!(
        p_3x1,
        MatQ::from_rows(vec![vec![ri(1)], vec![ri(1)], vec![ri(1)]])
    );

    // On D3 natural -> natural, verify equivariance, idempotence, and fixed-point property.
    let w3 = MatQ::from_ints(&[&[1, 2, 3], &[4, 5, 6], &[7, 8, 10]]);
    let p_d3 = reynolds_project(&d3_nat, &d3_nat, &w3);
    assert!(is_equivariant_matrix(&d3_nat, &d3_nat, &p_d3));
    assert_eq!(reynolds_project(&d3_nat, &d3_nat, &p_d3), p_d3);

    emit_law(
        "d5_reynolds_idempotent_and_equivariant",
        "Reynolds projection",
        "frob_conformance::compendium::d5::reynolds_project",
        true,
        "equivariant, idempotent, and fixes equivariant maps on C2, C3, D3".into(),
        "P(W) equivariant, P(P(W)) = P(W), P(W_eq) = W_eq".into(),
        None,
        None,
    );
}

#[test]
fn d5_reynolds_c2_example() {
    let c2_rep = vec![MatQ::eye(2), MatQ::from_ints(&[&[0, 1], &[1, 0]])];
    let samples = [
        (ri(2), ri(5), ri(7), ri(10)),
        (r(-3, 4), r(1, 6), r(5, 3), r(11, 8)),
    ];
    for (a, b, c, d) in samples {
        let w = MatQ::from_rows(vec![vec![a.clone(), b.clone()], vec![c.clone(), d.clone()]]);
        let diag = &(&a + &d) * &r(1, 2);
        let off = &(&b + &c) * &r(1, 2);
        let expected = MatQ::from_rows(vec![vec![diag.clone(), off.clone()], vec![off, diag]]);
        let proj = reynolds_project(&c2_rep, &c2_rep, &w);
        assert_eq!(
            proj, expected,
            "C2 swap Reynolds formula must match exact KA"
        );
    }

    emit_law(
        "d5_reynolds_c2_example",
        "Reynolds projection",
        "frob_conformance::compendium::d5::reynolds_project",
        true,
        "[[(a+d)/2, (b+c)/2], [(b+c)/2, (a+d)/2]] exact".into(),
        "[[(a+d)/2, (b+c)/2], [(b+c)/2, (a+d)/2]]".into(),
        None,
        None,
    );
}

#[test]
fn d5_nc_reynolds_no_inverse() {
    // C3 has non-self-inverse elements (M^-1 = M^2 != M).
    let c3_rep = c3_lattice_representation();
    let w = MatQ::from_ints(&[&[1, 0], &[0, 0]]);

    let good = reynolds_project(&c3_rep, &c3_rep, &w);
    let bad = reynolds_project_no_inverse(&c3_rep, &c3_rep, &w);

    assert!(is_equivariant_matrix(&c3_rep, &c3_rep, &good));
    assert!(
        !is_equivariant_matrix(&c3_rep, &c3_rep, &bad),
        "averaging with rho_in(g) instead of rho_in(g)^-1 must fail equivariance on C3"
    );
    assert_ne!(bad, good);

    emit_nc(
        "d5_nc_reynolds_no_inverse",
        "Reynolds projection",
        "frob_conformance::compendium::d5::reynolds_project",
        true,
        "reynolds_project_no_inverse equivariant=false on C3".into(),
        "omitting rho_in(g)^-1 breaks equivariance for non-self-inverse element of C3".into(),
    );
}

// ============================================================================
// Row 3: Isotypic projector
// ============================================================================

#[test]
fn d5_isotypic_projectors_resolve_identity() {
    // KA: C2 acting on R^2 by swap: P_+ = 1/2 [[1,1],[1,1]], P_- = 1/2 [[1,-1],[-1,1]].
    let c2 = group_c2();
    let c2_rep: Vec<MatQ> = c2.elements.iter().map(|p| p.perm_matrix()).collect();
    let chi_plus = vec![ri(1), ri(1)];
    let chi_minus = vec![ri(1), ri(-1)];
    let p_plus = isotypic_projector(&c2, &c2_rep, &chi_plus, 1);
    let p_minus = isotypic_projector(&c2, &c2_rep, &chi_minus, 1);

    let expected_plus = MatQ::from_rows(vec![vec![r(1, 2), r(1, 2)], vec![r(1, 2), r(1, 2)]]);
    let expected_minus = MatQ::from_rows(vec![vec![r(1, 2), r(-1, 2)], vec![r(-1, 2), r(1, 2)]]);
    assert_eq!(p_plus, expected_plus);
    assert_eq!(p_minus, expected_minus);
    assert_eq!(p_plus.mul(&p_plus), p_plus);
    assert_eq!(p_minus.mul(&p_minus), p_minus);
    assert!(p_plus.mul(&p_minus).is_zero());
    assert!(p_minus.mul(&p_plus).is_zero());
    assert_eq!(p_plus.add(&p_minus), MatQ::eye(2));

    // Full D3 regular representation (dim 6) where all three irreps (1D, 1D, 2D) appear.
    let d3 = group_d3();
    let reg = d3.regular_representation();
    let chars = d3_irreducible_characters(&d3);
    let projs: Vec<MatQ> = chars
        .iter()
        .map(|(_, deg, chi)| isotypic_projector(&d3, &reg, chi, *deg))
        .collect();

    let mut sum = MatQ::zero(6, 6);
    for (i, pi) in projs.iter().enumerate() {
        assert_eq!(pi.mul(pi), *pi, "projector {i} must be idempotent");
        assert!(!pi.is_zero(), "regular representation contains every irrep");
        for (j, pj) in projs.iter().enumerate() {
            if i != j {
                assert!(
                    pi.mul(pj).is_zero(),
                    "projectors {i},{j} must be orthogonal"
                );
            }
        }
        sum = sum.add(pi);
    }
    assert_eq!(sum, MatQ::eye(6), "isotypic projectors must sum to I_6");
    // Traces equal d_chi^2 in the regular representation: 1, 1, 4.
    assert_eq!(projs[0].trace(), ri(1));
    assert_eq!(projs[1].trace(), ri(1));
    assert_eq!(projs[2].trace(), ri(4));

    emit_law(
        "d5_isotypic_projectors_resolve_identity",
        "Isotypic projector",
        "frob_conformance::compendium::d5::isotypic_projector",
        true,
        "C2 KA exact; D3 regular traces=(1,1,4), idempotent, orthogonal, sum=I_6".into(),
        "P_i^2=P_i, P_i P_j=0, sum P_i = I".into(),
        None,
        None,
    );
}

#[test]
fn d5_character_orthogonality_d3() {
    let d3 = group_d3();
    let chars = d3_irreducible_characters(&d3);
    let order = ri(i64::try_from(d3.order()).expect("order fits"));

    // Sum of squares of degrees equals |D3| = 6: 1^2 + 1^2 + 2^2 = 6.
    let deg_sq_sum: usize = chars.iter().map(|(_, d, _)| d * d).sum();
    assert_eq!(deg_sq_sum, d3.order());

    // First orthogonality relation: Σ_g χ_i(g) χ_j(g)^* = |Γ| δ_{ij}.
    for (i, (ni, _, ci)) in chars.iter().enumerate() {
        for (j, (nj, _, cj)) in chars.iter().enumerate() {
            let ip = character_orthogonality_sum(&d3, ci, cj);
            let expected = if i == j { order.clone() } else { Rat::zero() };
            assert_eq!(
                ip, expected,
                "character inner sum <{ni}, {nj}> must equal |D3|*delta"
            );
        }
    }

    emit_law(
        "d5_character_orthogonality_d3",
        "Isotypic projector",
        "frob_conformance::compendium::d5::isotypic_projector",
        true,
        "D3 3x3 character orthogonality matrix = 6*I_3".into(),
        "sum_g chi_i(g) chi_j(g)* = |D3| * delta_ij".into(),
        None,
        None,
    );
}

#[test]
fn d5_nc_isotypic_omit_degree() {
    let d3 = group_d3();
    let d3_nat: Vec<MatQ> = d3.elements.iter().map(|p| p.perm_matrix()).collect();
    let chars = d3_irreducible_characters(&d3);
    let (_, deg_std, chi_std) = &chars[2];
    assert_eq!(*deg_std, 2);

    let p_good = isotypic_projector(&d3, &d3_nat, chi_std, *deg_std);
    let p_bad = isotypic_projector_omit_degree(&d3, &d3_nat, chi_std);

    assert_eq!(p_good.mul(&p_good), p_good);
    assert_ne!(
        p_bad.mul(&p_bad),
        p_bad,
        "omitting d_chi = 2 must break idempotence for the 2D irrep of D3"
    );
    assert_eq!(p_bad.mul(&p_bad), p_bad.scale(&r(1, 2)));

    emit_nc(
        "d5_nc_isotypic_omit_degree",
        "Isotypic projector",
        "frob_conformance::compendium::d5::isotypic_projector",
        true,
        "P_bad^2 = (1/2) P_bad != P_bad on D3 2D irrep".into(),
        "omitting d_chi breaks idempotence for 2D irrep of D3".into(),
    );
}

// ============================================================================
// Row 4: Complex-type block
// ============================================================================

#[test]
fn d5_complex_type_block_c3() {
    let m = c3_lattice_generator();
    let m2 = m.mul(&m);
    let m3 = m2.mul(&m);
    assert_eq!(m3, MatQ::eye(2), "M^3 must equal I");

    let c3_rep = c3_lattice_representation();

    // Commutant {a*I + b*M} is 2D, commutative, positive-determinant (isomorphic to C),
    // and captures the Reynolds average of arbitrary 2x2 matrices.
    let pairs = [
        (ri(2), ri(3)),
        (r(-5, 2), r(7, 4)),
        (ri(0), ri(1)),
        (r(1, 3), r(-2, 5)),
    ];
    for (a, b) in &pairs {
        let c_lat = c3_commutant_lattice_matrix(a, b);
        assert!(is_equivariant_matrix(&c3_rep, &c3_rep, &c_lat));
        let det = c3_commutant_det(a, b);
        assert!(
            det.is_pos(),
            "det(a I + b M) = a^2 - ab + b^2 must be > 0 for (a,b) != (0,0)"
        );
        assert_eq!(det, &(&(a * a) - &(a * b)) + &(b * b));

        // In the lattice basis, when b != 0, the commutant is NOT of [[alpha, -beta], [beta, alpha]] form.
        if !b.is_zero() {
            assert!(
                !is_complex_block_form_q(&c_lat),
                "lattice-basis commutant must NOT be falsely expected to have [[a,-b],[b,a]] form"
            );
        }

        // In the orthonormal basis T = [[1, -1/2], [0, sqrt(3)/2]] over Q(sqrt(3)),
        // a*I + b*M becomes [[a - b/2, -(sqrt(3)/2)*b], [(sqrt(3)/2)*b, a - b/2]].
        let block = c3_commutant_orthonormal_block(a, b);
        assert!(
            is_complex_block_form_sqrt3(&block),
            "orthonormal basis must produce exact [[alpha, -beta], [beta, alpha]] block"
        );
        let alpha = QSqrt3::from_rat(a - &(b * &r(1, 2)));
        let beta = QSqrt3::new(Rat::zero(), b * &r(1, 2));
        assert_eq!(block[0][0], alpha);
        assert_eq!(block[1][1], alpha);
        assert_eq!(block[0][1], beta.neg());
        assert_eq!(block[1][0], beta);
    }

    // Commutativity of the commutant algebra.
    let c1 = c3_commutant_lattice_matrix(&r(2, 3), &r(-5, 7));
    let c2 = c3_commutant_lattice_matrix(&r(-1, 4), &r(9, 5));
    assert_eq!(c1.mul(&c2), c2.mul(&c1));

    // Reynolds average of arbitrary W lies in {a*I + b*M}.
    let w_arb = MatQ::from_rows(vec![vec![r(3, 2), r(-7, 5)], vec![r(11, 3), r(4, 9)]]);
    let avg = reynolds_project(&c3_rep, &c3_rep, &w_arb);
    let a_fit = avg.data[0][0].clone();
    let b_fit = avg.data[1][0].clone();
    assert_eq!(avg, c3_commutant_lattice_matrix(&a_fit, &b_fit));

    emit_law(
        "d5_complex_type_block_c3",
        "Complex-type block",
        "frob_conformance::compendium::d5::c3_commutant_orthonormal_block",
        true,
        "M^3=I, det=a^2-ab+b^2>0, T(aI+bM)T^-1=[[a-b/2,-sqrt(3)/2*b],[sqrt(3)/2*b,a-b/2]]".into(),
        "2D complex-type block exact in Q(sqrt(3)), non-block in lattice basis".into(),
        None,
        None,
    );
}

#[test]
fn d5_nc_complex_scalar_block_forced() {
    // Forcing b = 0 (scalar block a*I) loses one of the two free parameters of the C3 commutant.
    let c3_rep = c3_lattice_representation();
    let equivariant_m = c3_commutant_lattice_matrix(&ri(1), &ri(2));
    assert!(is_equivariant_matrix(&c3_rep, &c3_rep, &equivariant_m));
    assert_eq!(
        reynolds_project(&c3_rep, &c3_rep, &equivariant_m),
        equivariant_m
    );

    let forced_scalar = c3_scalar_only_projection(&equivariant_m);
    assert_ne!(
        forced_scalar, equivariant_m,
        "scalar-only block (b = 0) must fail to represent C3-equivariant a*I + b*M with b != 0"
    );

    emit_nc(
        "d5_nc_complex_scalar_block_forced",
        "Complex-type block",
        "frob_conformance::compendium::d5::c3_commutant_orthonormal_block",
        true,
        "scalar projection != I + 2M (drops b parameter)".into(),
        "scalar block (b=0) loses one free parameter of C3 commutant".into(),
    );
}

// ============================================================================
// Row 5: H/K theorem
// ============================================================================

#[test]
fn d5_hk_pairs_c2() {
    let c2 = group_c2();
    let subs = c2.subgroups();
    assert_eq!(subs.len(), 2, "C2 has exactly 2 subgroups: 1 and C2");

    let pairs = enumerate_hk_pairs(&c2);
    assert_eq!(pairs.len(), 3, "C2 has exactly 3 (H, K) pairs");
    let sizes: Vec<(usize, usize)> = pairs.iter().map(|p| (p.h.len(), p.k.len())).collect();
    assert_eq!(
        sizes,
        vec![(1, 1), (2, 1), (2, 2)],
        "C2 pairs must be (1,1), (C2,1), (C2,C2)"
    );

    emit_law(
        "d5_hk_pairs_c2",
        "H/K theorem",
        "frob_conformance::compendium::d5::enumerate_hk_pairs",
        true,
        "3 pairs: (1,1), (C2,1), (C2,C2)".into(),
        "(C2,C2), (C2,1), (1,1)".into(),
        None,
        None,
    );
}

#[test]
fn d5_hk_pairs_z4xz2() {
    let g = group_z4_x_z2();
    assert_eq!(g.order(), 8);

    let subs = g.subgroups();
    assert_eq!(subs.len(), 8, "Z4 x Z2 must have exactly 8 subgroups");

    let whole: Vec<usize> = (0..g.order()).collect();
    let trivial = vec![g.identity_idx];

    let pairs = enumerate_hk_pairs(&g);
    // Every admitted pair must satisfy K normal in H and H/K cyclic.
    for p in &pairs {
        assert!(g.is_normal_subgroup(&p.h, &p.k));
        assert!(g.quotient_is_cyclic(&p.h, &p.k));
    }
    // Crucially, (whole group, 1) is EXCLUDED because Z4 x Z2 is not cyclic!
    assert!(
        !pairs.iter().any(|p| p.h == whole && p.k == trivial),
        "(Z4 x Z2, 1) must be excluded since Z4 x Z2 is non-cyclic"
    );
    // Exact count: 26 normal pairs minus 3 non-cyclic quotients = 23 admissible pairs.
    let all_normal = enumerate_normal_pairs_unfiltered(&g);
    assert_eq!(all_normal.len(), 26);
    assert_eq!(pairs.len(), 23);

    emit_law(
        "d5_hk_pairs_z4xz2",
        "H/K theorem",
        "frob_conformance::compendium::d5::enumerate_hk_pairs",
        true,
        "8 subgroups, 23 admissible (H,K) pairs, (Z4xZ2, 1) excluded".into(),
        "8 subgroups; (whole, 1) excluded; all 23 admitted pairs have cyclic H/K".into(),
        None,
        None,
    );
}

#[test]
fn d5_nc_hk_noncyclic_quotient() {
    let g = group_z4_x_z2();
    let whole: Vec<usize> = (0..g.order()).collect();
    let trivial = vec![g.identity_idx];

    // Unfiltered normal-pair enumeration wrongly accepts non-cyclic quotients.
    let unfiltered = enumerate_normal_pairs_unfiltered(&g);
    let filtered = enumerate_hk_pairs(&g);
    assert!(
        unfiltered.iter().any(|p| p.h == whole && p.k == trivial),
        "unfiltered normal pairs include non-cyclic (Z4 x Z2, 1)"
    );
    assert!(!g.quotient_is_cyclic(&whole, &trivial));
    let rejected: Vec<_> = unfiltered
        .iter()
        .filter(|p| !filtered.contains(p))
        .collect();
    // Exactly 3 excluded pairs: (Z4xZ2, 1), (Z4xZ2, <(2,0)>), and (V4, 1).
    assert_eq!(rejected.len(), 3);
    for p in rejected {
        assert!(!g.quotient_is_cyclic(&p.h, &p.k));
    }

    emit_nc(
        "d5_nc_hk_noncyclic_quotient",
        "H/K theorem",
        "frob_conformance::compendium::d5::enumerate_hk_pairs",
        true,
        "3 non-cyclic quotients (incl. (Z4xZ2,1)) rejected".into(),
        "pairs with non-cyclic quotient H/K must be rejected".into(),
    );
}

// ============================================================================
// Row 6: Max-plus eigenproblem
// ============================================================================

#[test]
fn d5_maxplus_two_cycle_mean_4() {
    // KA 1: A = [[-inf, 3], [5, -inf]] has cycle mean (3 + 5)/2 = 4 = lambda.
    let a = vec![vec![None, Some(ri(3))], vec![Some(ri(5)), None]];
    assert!(maxplus_is_irreducible(&a));
    let lambda = maxplus_eigenvalue(&a).expect("cycle exists");
    assert_eq!(lambda, ri(4), "maximum cycle mean must be (3+5)/2 = 4");

    let (eig_val, eig_vec) = maxplus_eigenvector(&a).expect("eigenvector exists");
    assert_eq!(eig_val, ri(4));
    assert!(
        maxplus_verify_eigenpair(&a, &eig_val, &eig_vec),
        "A otimes x must equal lambda otimes x"
    );
    assert_eq!(eig_vec, vec![ri(0), ri(1)]);

    // KA 2: 4-leg quadruped trot schedule (Lopes et al.):
    // Case A: stance + flight dominates. Both self-loops are critical,
    // and the second diagonal can follow anywhere in [1/5, 3/10].
    let trot_stance = maxplus_trot_schedule_matrix(&r(3, 10), &r(1, 5), &Rat::zero());
    assert!(maxplus_is_irreducible(&trot_stance));
    let (stride_a, phase_a) = maxplus_eigenvector(&trot_stance).expect("trot eigenpair");
    assert_eq!(
        stride_a,
        r(1, 2),
        "one leg needs 3/10 s on the ground followed by 1/5 s in flight"
    );
    assert!(maxplus_verify_eigenpair(&trot_stance, &stride_a, &phase_a));
    assert_eq!(phase_a[0], phase_a[1]);
    assert_eq!(phase_a[2], phase_a[3]);
    let delay = &phase_a[2] - &phase_a[0];
    assert!((r(1, 5)..=r(3, 10)).contains(&delay));
    for d in [r(1, 5), r(1, 4), r(3, 10)] {
        let x = [ri(0), ri(0), d.clone(), d];
        assert!(maxplus_verify_eigenpair(&trot_stance, &stride_a, &x));
        assert!(!maxplus_verify_eigenpair(&trot_stance, &r(3, 5), &x));
    }

    // Case B: both flights must finish, each taking 2/5 s.
    let trot_swing = maxplus_trot_schedule_matrix(&r(3, 10), &r(2, 5), &Rat::zero());
    let (stride_b, phase_b) = maxplus_eigenvector(&trot_swing).expect("swing trot eigenpair");
    assert_eq!(
        stride_b,
        r(4, 5),
        "two 2/5 s flights cannot fit into a 7/10 s period"
    );
    assert_eq!(phase_b, [ri(0), ri(0), r(2, 5), r(2, 5)]);
    assert!(maxplus_verify_eigenpair(&trot_swing, &stride_b, &phase_b));
    assert!(!maxplus_verify_eigenpair(&trot_swing, &r(7, 10), &phase_b));

    emit_law(
        "d5_maxplus_two_cycle_mean_4",
        "Max-plus eigenproblem",
        "frob_conformance::compendium::d5::maxplus_eigenvalue",
        true,
        format!("2-cycle lambda={lambda} (x=[0,1]); trot strides {stride_a} and {stride_b} exact"),
        "lambda=4 and trot eigenvalue equals hand stride period".into(),
        None,
        None,
    );
}

#[test]
fn trot_matrix_matches_lift_then_fly_for_both_diagonals() {
    use frob_conformance::compendium::d5::maxplus_mat_vec;

    // Construct event times directly. This also checks the order in
    // which the two pairs see an old versus a new touchdown.
    for (g, f, delta, expected) in [
        (r(3, 10), r(1, 5), r(1, 20), r(1, 2)),
        (r(2, 5), r(1, 5), r(1, 20), r(3, 5)),
        (r(1, 5), r(3, 10), ri(0), r(3, 5)),
        (r(2, 5), r(3, 10), ri(0), r(7, 10)),
    ] {
        let a = maxplus_trot_schedule_matrix(&g, &f, &delta);
        assert_eq!(maxplus_eigenvalue(&a), Some(expected));
        for delay in [ri(-1), ri(0), r(1, 4), r(7, 20), ri(1)] {
            let left = r(2, 3);
            let right = &left + &delay;
            let lift_a = (&left + &g).max(&right + &delta);
            let next_a = &lift_a + &f;
            let lift_b = (&right + &g).max(&next_a + &delta);
            let next_b = &lift_b + &f;
            let input = [left.clone(), left, right.clone(), right].map(Some);
            let want = [next_a.clone(), next_a, next_b.clone(), next_b].map(Some);
            assert_eq!(
                maxplus_mat_vec(&a, &input),
                want,
                "g={g} f={f} delta={delta} delay={delay}"
            );
        }
    }
}

#[test]
fn d5_maxplus_shift_invariance() {
    let a = vec![
        vec![None, Some(r(3, 2)), Some(ri(1))],
        vec![Some(r(5, 2)), None, Some(r(7, 4))],
        vec![Some(ri(2)), Some(r(1, 3)), None],
    ];
    let (lam0, x0) = maxplus_eigenvector(&a).expect("eigenpair");
    assert!(maxplus_verify_eigenpair(&a, &lam0, &x0));

    for shift in [ri(3), r(-7, 5), r(11, 4)] {
        let shifted = maxplus_shift_entries(&a, &shift);
        let lam_s = maxplus_eigenvalue(&shifted).expect("shifted eigenvalue");
        assert_eq!(
            lam_s,
            &lam0 + &shift,
            "adding c to every entry must add c to lambda"
        );
        assert!(
            maxplus_verify_eigenpair(&shifted, &lam_s, &x0),
            "eigenvector x must remain valid under uniform entry shift"
        );
    }

    emit_law(
        "d5_maxplus_shift_invariance",
        "Max-plus eigenproblem",
        "frob_conformance::compendium::d5::maxplus_eigenvalue",
        true,
        "lambda(A + c) == lambda(A) + c for shifts 3, -7/5, 11/4".into(),
        "lambda(A + c) = lambda(A) + c".into(),
        None,
        None,
    );
}

#[test]
fn d5_nc_maxplus_max_entry() {
    let a = vec![vec![None, Some(ri(3))], vec![Some(ri(5)), None]];
    let true_lambda = maxplus_eigenvalue(&a).expect("true eigenvalue");
    let wrong_lambda = maxplus_wrong_max_entry(&a).expect("max entry");

    assert_eq!(true_lambda, ri(4));
    assert_eq!(wrong_lambda, ri(5));
    assert_ne!(wrong_lambda, true_lambda);

    // Verify no vector x = [0, t] can satisfy A otimes x = 5 otimes x.
    // Equation 1: 5 + 0 = 5 + t => t = 0; Equation 0: 3 + t = 5 + 0 => t = 2 != 0.
    for t in [ri(0), ri(1), ri(2), r(1, 2)] {
        assert!(!maxplus_verify_eigenpair(&a, &wrong_lambda, &[ri(0), t]));
    }

    emit_nc(
        "d5_nc_maxplus_max_entry",
        "Max-plus eigenproblem",
        "frob_conformance::compendium::d5::maxplus_eigenvalue",
        true,
        "max_entry=5 != true_lambda=4, fails A otimes x = 5 otimes x".into(),
        "maximum entry (5) is not the max-plus eigenvalue (4)".into(),
    );
}

// ============================================================================
// Row 7: Similarity rescaling
// ============================================================================

#[test]
fn d5_pendulum_one_group() {
    // Quantities (T, l, g, m) with MLT exponents:
    // T: [0,0,1], l: [0,1,0], g: [0,1,-2], m: [1,0,0].
    let dims: Vec<DimVec> = vec![
        [ri(0), ri(0), ri(1)],  // T
        [ri(0), ri(1), ri(0)],  // l
        [ri(0), ri(1), ri(-2)], // g
        [ri(1), ri(0), ri(0)],  // m
    ];
    let count = dimensionless_group_count(&dims);
    assert_eq!(count, 1, "pendulum (T, l, g, m) has n=4, r=3 => 1 group");

    let basis = dimensionless_group_basis(&dims);
    assert_eq!(basis.len(), 1);
    // Normalize basis vector so T has exponent 1 => [1, -1/2, 1/2, 0] (i.e. T * sqrt(g/l)).
    let v = &basis[0];
    assert!(!v[0].is_zero());
    let norm: Vec<Rat> = v.iter().map(|e| e / &v[0]).collect();
    assert_eq!(norm, vec![ri(1), r(-1, 2), r(1, 2), ri(0)]);

    // Verify exact invariance of Pi^2 = T^2 * g / l under arbitrary (alpha_M, alpha_L, alpha_T),
    // including power-of-two gravity-fixing scaling (2, 4, 2).
    let s_t = scale_factor_mlt(&ri(2), &ri(4), &ri(2), [0, 0, 1]);
    let s_l = scale_factor_mlt(&ri(2), &ri(4), &ri(2), [0, 1, 0]);
    let s_g = scale_factor_mlt(&ri(2), &ri(4), &ri(2), [0, 1, -2]);
    assert_eq!(
        s_g,
        ri(1),
        "gravity must be fixed under (alpha_M=2, alpha_L=4, alpha_T=2)"
    );
    assert_eq!(
        &(&s_t * &s_t) * &(&s_g / &s_l),
        ri(1),
        "Pi^2 must be invariant"
    );

    emit_law(
        "d5_pendulum_one_group",
        "Similarity rescaling",
        "frob_conformance::compendium::d5::dimensionless_group_count",
        true,
        "n-r = 4-3 = 1; normalized exponents [1, -1/2, 1/2, 0] = T*sqrt(g/l)".into(),
        "1 dimensionless group T*sqrt(g/l)".into(),
        None,
        None,
    );
}

#[test]
fn d5_scaling_torque_lambda_4() {
    for lambda in [ri(2), r(3, 2), r(1, 2)] {
        let sc = constant_density_torque_scaling(&lambda);
        assert_eq!(sc.mass_ratio, lambda.powu(3), "mass scales as lambda^3");
        assert_eq!(
            sc.static_torque_ratio,
            lambda.powu(4),
            "static joint torque scales as lambda^4"
        );
        assert_eq!(
            sc.torque_group_ratio,
            &Rat::one() / &lambda,
            "volume-scaled motor torque group falls as 1/lambda"
        );
    }

    // Explicit lambda = 2 check: mass x8, static torque x16, torque group halved (1/2).
    let at_2 = constant_density_torque_scaling(&ri(2));
    assert_eq!(at_2.mass_ratio, ri(8));
    assert_eq!(at_2.static_torque_ratio, ri(16));
    assert_eq!(at_2.torque_group_ratio, r(1, 2));

    emit_law(
        "d5_scaling_torque_lambda_4",
        "Similarity rescaling",
        "frob_conformance::compendium::d5::dimensionless_group_count",
        true,
        "at lambda=2: mass x8, torque x16, tau_max/(m0 g l0) x 1/2".into(),
        "mass ~ lambda^3, static torque ~ lambda^4, torque group ~ 1/lambda".into(),
        None,
        None,
    );
}

#[test]
fn d5_delay_group_scaling() {
    // At one quarter of the size (lambda = 1/4), delay group t_d/t_0 = lambda^(-1/2) doubles.
    let at_quarter = delay_group_scaling_ratio(&r(1, 4)).expect("1/4 is a rational square");
    assert_eq!(at_quarter, ri(2), "delay group must double at 1/4 size");

    // At 4x the size (lambda = 4), delay group halves.
    let at_four = delay_group_scaling_ratio(&ri(4)).expect("4 is a rational square");
    assert_eq!(at_four, r(1, 2));

    // General rational lambda: squared delay-group ratio is exact 1/lambda.
    for lambda in [ri(2), r(1, 4), r(9, 16)] {
        assert_eq!(
            delay_group_scaling_ratio_squared(&lambda),
            &Rat::one() / &lambda
        );
    }

    emit_law(
        "d5_delay_group_scaling",
        "Similarity rescaling",
        "frob_conformance::compendium::d5::dimensionless_group_count",
        true,
        "lambda=1/4 -> delay group x2; lambda=4 -> x1/2; squared ratio = 1/lambda".into(),
        "delay group ~ lambda^(-1/2), doubles at lambda=1/4".into(),
        None,
        None,
    );
}

#[test]
fn d5_derived_scales() {
    // Choose exact rational-square (l0, g): m0 = 5, l0 = 1/4, g = 9 => t0 = 1/6, sqrt(g*l0) = 3/2.
    let m0 = ri(5);
    let l0 = r(1, 4);
    let g = ri(9);
    let sc = canonical_derived_scales(&m0, &l0, &g).expect("exact rational derived scales");

    assert_eq!(sc.time, r(1, 6));
    assert_eq!(sc.force, ri(45)); // m0 * g = 45
    assert_eq!(sc.torque, r(45, 4)); // m0 * g * l0 = 45/4
    assert_eq!(sc.power, r(135, 2)); // m0 * g * sqrt(g * l0) = 45 * 3/2
    assert_eq!(sc.stiffness, ri(180)); // m0 * g / l0 = 45 / (1/4)
    assert_eq!(sc.linear_momentum, r(15, 2)); // m0 * sqrt(g * l0) = 5 * 3/2
    assert_eq!(sc.angular_momentum, r(15, 8)); // m0 * l0 * sqrt(g * l0) = 5/4 * 3/2

    // Dimensional scaling check under power-of-two gravity-fixing factor (alpha_M=2, alpha_L=4, alpha_T=2).
    let am = ri(2);
    let al = ri(4);
    let at = ri(2);
    let sc_scaled = canonical_derived_scales(&(&m0 * &am), &(&l0 * &al), &g)
        .expect("scaled derived scales exact");

    assert_eq!(
        &sc_scaled.time / &sc.time,
        scale_factor_mlt(&am, &al, &at, [0, 0, 1])
    );
    assert_eq!(
        &sc_scaled.force / &sc.force,
        scale_factor_mlt(&am, &al, &at, [1, 1, -2])
    );
    assert_eq!(
        &sc_scaled.torque / &sc.torque,
        scale_factor_mlt(&am, &al, &at, [1, 2, -2])
    );
    assert_eq!(
        &sc_scaled.power / &sc.power,
        scale_factor_mlt(&am, &al, &at, [1, 2, -3])
    );
    assert_eq!(
        &sc_scaled.stiffness / &sc.stiffness,
        scale_factor_mlt(&am, &al, &at, [1, 0, -2])
    );
    assert_eq!(
        &sc_scaled.linear_momentum / &sc.linear_momentum,
        scale_factor_mlt(&am, &al, &at, [1, 1, -1])
    );
    assert_eq!(
        &sc_scaled.angular_momentum / &sc.angular_momentum,
        scale_factor_mlt(&am, &al, &at, [1, 2, -1])
    );

    emit_law(
        "d5_derived_scales",
        "Similarity rescaling",
        "frob_conformance::compendium::d5::dimensionless_group_count",
        true,
        "all 6 derived scales + power-of-two (2,4,2) homogeneity exact".into(),
        "force, torque, power, stiffness, linear_momentum, angular_momentum exact".into(),
        None,
        None,
    );
}

#[test]
fn d5_nc_similarity_geometric_only() {
    // Design B is Design A scaled by lambda = 4 at constant density with volume-scaled motor
    // and fixed latency: geometric ratios match identically, dynamic groups differ.
    let design_a_tagged = vec![
        ("link_ratio_thigh_shank", true, r(5, 4)),
        ("mass_fraction_trunk", true, r(3, 5)),
        ("tau_max/(m0*g*l0)", false, ri(2)),
        ("t_d/t0", false, r(1, 20)),
    ];
    let design_b_tagged = vec![
        ("link_ratio_thigh_shank", true, r(5, 4)),
        ("mass_fraction_trunk", true, r(3, 5)),
        ("tau_max/(m0*g*l0)", false, r(1, 2)), // fell by 1/4
        ("t_d/t0", false, r(1, 40)),           // fell by 1/2
    ];

    // Geometric-only check wrongly reports similar = true.
    assert!(check_geometric_similarity_only(
        &design_a_tagged,
        &design_b_tagged
    ));

    // Full similarity check reports NOT similar and names the exact differing groups.
    let a_full: Vec<(&str, Rat)> = design_a_tagged
        .iter()
        .map(|(n, _, v)| (*n, v.clone()))
        .collect();
    let b_full: Vec<(&str, Rat)> = design_b_tagged
        .iter()
        .map(|(n, _, v)| (*n, v.clone()))
        .collect();
    let verdict = check_full_similarity(&a_full, &b_full);
    assert!(
        !verdict.similar,
        "matching only geometric ratios must be reported as not similar"
    );
    assert_eq!(
        verdict.differing_groups,
        vec!["tau_max/(m0*g*l0)".to_owned(), "t_d/t0".to_owned()]
    );

    emit_nc(
        "d5_nc_similarity_geometric_only",
        "Similarity rescaling",
        "frob_conformance::compendium::d5::dimensionless_group_count",
        true,
        "geometric_only=true vs full_similarity=false differing=[tau_max/(m0*g*l0), t_d/t0]".into(),
        "matching only geometric ratios is reported as not similar".into(),
    );
}

// ============================================================================
// Row 8: Burnside counting
// ============================================================================

#[test]
fn d5_burnside_86185_500500_92() {
    let d6 = group_d6_hexapod();
    assert_eq!(d6.order(), 12);

    // KA 1: 10 types on 6 hexapod slots under D6 => 86,185.
    let count_d6_10 = burnside_orbit_count(&d6, 10);
    assert_eq!(count_d6_10, 86_185);

    // KA 2: 10 types on 6 hexapod slots under sagittal mirror alone => 500,500.
    let sagittal = group_sagittal_mirror_hexapod();
    assert_eq!(sagittal.order(), 2);
    let count_sag_10 = burnside_orbit_count(&sagittal, 10);
    assert_eq!(count_sag_10, 500_500);

    // KA 3: 3 types on 6 hexapod slots under D6 => 92, confirmed by brute-force enumeration.
    let count_d6_3 = burnside_orbit_count(&d6, 3);
    assert_eq!(count_d6_3, 92);
    let brute_d6_3 = brute_force_orbit_count(&d6, 3);
    assert_eq!(
        brute_d6_3, 92,
        "brute-force orbit count must match Burnside 92"
    );

    // Extra cross-check: 4 feet with 3 states under C2 x C2 => 27, confirmed by brute force.
    let v4 = group_c2_x_c2_feet();
    assert_eq!(burnside_orbit_count(&v4, 3), 27);
    assert_eq!(brute_force_orbit_count(&v4, 3), 27);

    // Reduction factor is strictly bounded by |Gamma|.
    assert!(1_000_000u128 <= count_d6_10 * 12);
    assert!(1_000_000u128 <= count_sag_10 * 2);

    emit_law(
        "d5_burnside_86185_500500_92",
        "Burnside counting",
        "frob_conformance::compendium::d5::burnside_orbit_count",
        true,
        "D6(k=10)=86185, sagittal(k=10)=500500, D6(k=3)=92 (brute=92), V4(k=3)=27".into(),
        "86185, 500500, 92 (brute-force confirmed)".into(),
        None,
        None,
    );
}

#[test]
fn d5_nc_burnside_mech_with_lidar() {
    // With a front-only lidar fitted, Gamma_obs is only the sagittal mirror (order 2),
    // NOT Gamma_mech = D6 (order 12).
    let gamma_mech = group_d6_hexapod();
    let gamma_obs = group_sagittal_mirror_hexapod();

    let mech_count = burnside_orbit_count(&gamma_mech, 10);
    let obs_count = burnside_orbit_count(&gamma_obs, 10);
    assert_eq!(mech_count, 86_185);
    assert_eq!(obs_count, 500_500);
    assert_ne!(
        mech_count, obs_count,
        "counting with Gamma_mech when front-only lidar is fitted undercounts distinct closed loops"
    );

    // Concrete witness: placing a heavy actuator at front-left slot 0 vs rear-left slot 2.
    // D6 merges them into one orbit, while Gamma_obs (sagittal mirror swapping 0<->5, 1<->4, 2<->3)
    // keeps them in distinct closed-loop orbits.
    let front_heavy = [1, 0, 0, 0, 0, 0];
    let rear_heavy = [0, 0, 1, 0, 0, 0];
    assert_eq!(
        canonical_orbit_representative(&gamma_mech, &front_heavy),
        canonical_orbit_representative(&gamma_mech, &rear_heavy),
        "Gamma_mech wrongly merges front-heavy and rear-heavy assignments"
    );
    assert_ne!(
        canonical_orbit_representative(&gamma_obs, &front_heavy),
        canonical_orbit_representative(&gamma_obs, &rear_heavy),
        "Gamma_obs (sagittal mirror) distinguishes front-heavy from rear-heavy"
    );

    emit_nc(
        "d5_nc_burnside_mech_with_lidar",
        "Burnside counting",
        "frob_conformance::compendium::d5::burnside_orbit_count",
        true,
        "Gamma_mech=86185 vs Gamma_obs=500500; front/rear witness merged by D6, distinct in C2"
            .into(),
        "counting with Gamma_mech under front-only lidar merges distinct closed-loop orbits".into(),
    );
}

// ============================================================================
// Row 9: Wreath product
// ============================================================================

#[test]
fn d5_wreath_order_8_count_6() {
    let k_mod = group_c2();
    let h_hub = group_c2();

    // Port-invariance preconditions must pass before wreath product is used.
    assert!(wreath_ports_admissible(&k_mod, &[7, 7], &h_hub, &[1, 1]));
    // Asymmetric port invariants or hub decorations are rejected.
    assert!(!wreath_ports_admissible(&k_mod, &[7, 8], &h_hub, &[1, 1]));
    assert!(!wreath_ports_admissible(&k_mod, &[7, 7], &h_hub, &[1, 2]));

    // Order |C2 wr C2| = |C2|^2 * |C2| = 8.
    let wr = WreathGroup::new(k_mod.clone(), h_hub.clone());
    assert_eq!(wreath_product_order(k_mod.order(), h_hub.order(), 2), 8);
    assert_eq!(wr.order(), 8);

    // Verify group action homomorphism (g2 * g1) · a == g2 · (g1 · a) exhaustively on a sample.
    let sample = [(0usize, 0usize), (2usize, 1usize)];
    for g1 in &wr.elements {
        for g2 in &wr.elements {
            let prod = wr.compose(g2, g1);
            assert_eq!(
                wr.act_on_assignment(&prod, &sample),
                wr.act_on_assignment(g2, &wr.act_on_assignment(g1, &sample))
            );
        }
    }

    // KA: (4k^2 + 4k)/8 = (k^2 + k)/2 for k = 1..=5, specifically 6 for k = 3 (vs 36 raw).
    for k in 1u64..=5 {
        let count = wreath_product_orbit_count(&k_mod, &h_hub, k);
        let expected = u128::from((k * k + k) / 2);
        assert_eq!(
            count, expected,
            "C2 wr C2 orbit count for k={k} must be (k^2+k)/2"
        );
    }
    let count_3 = wreath_product_orbit_count(&k_mod, &h_hub, 3);
    let brute_3 = wr.brute_force_orbit_count(3);
    assert_eq!(count_3, 6);
    assert_eq!(
        brute_3, 6,
        "brute-force over 36 raw assignments must yield 6 orbits"
    );

    emit_law(
        "d5_wreath_order_8_count_6",
        "Wreath product",
        "frob_conformance::compendium::d5::wreath_product_orbit_count",
        true,
        "|C2 wr C2|=8, k=3 -> 6 orbits (brute=6) of 36 raw; general (k^2+k)/2 exact".into(),
        "order 8, count 6 for k=3 against 36 raw assignments".into(),
        None,
        None,
    );
}

#[test]
fn d5_nc_wreath_direct_product_overcounts() {
    let k_mod = group_c2();
    let h_hub = group_c2();

    let wreath = WreathGroup::new(k_mod.clone(), h_hub.clone());
    let direct = WreathGroup::direct_product_subgroup(k_mod, h_hub);

    assert_eq!(wreath.order(), 8);
    assert_eq!(direct.order(), 4, "direct product C2 x C2 has order 4");

    let wreath_k3 = wreath.orbit_count(3);
    let direct_k3 = direct.orbit_count(3);
    let direct_brute_k3 = direct.brute_force_orbit_count(3);

    assert_eq!(wreath_k3, 6);
    assert_eq!(direct_k3, 12);
    assert_eq!(direct_brute_k3, 12);
    assert!(
        direct_k3 > wreath_k3,
        "using direct product K x H (order 4) must overcount relative to wreath product (order 8)"
    );

    emit_nc(
        "d5_nc_wreath_direct_product_overcounts",
        "Wreath product",
        "frob_conformance::compendium::d5::wreath_product_orbit_count",
        true,
        "direct KxH order=4 gives 12 orbits > wreath 6 orbits at k=3".into(),
        "direct product K x H overcounts (12 vs 6)".into(),
    );
}

// ============================================================================
// Row 10: Kleene iteration
// ============================================================================

#[test]
fn d5_kleene_lfp_product_of_chains() {
    // Fixture 1: 3-chain co-design lattice {0..3} x {0..4} x {0..2} (60 elements, height sum = 9)
    // with multiple fixed points: Kleene must converge non-decreasingly to the LEAST fixed point.
    let heights = [3usize, 4, 2];
    let f_codesign = |x: &[usize]| -> Vec<usize> {
        let y0 = (x[1] / 2).clamp(1, 3);
        let y1 = (x[0] + x[2]).min(4);
        let y2 = usize::from(x[1] >= 2).max(usize::from(x[0] >= 3)).min(2);
        vec![y0, y1, y2]
    };

    assert!(is_monotone_chain_product(&heights, f_codesign));
    let trace = kleene_lfp_chain_product(&heights, f_codesign);
    let brute = brute_force_lfp_chain_product(&heights, f_codesign);

    assert!(
        trace.non_decreasing,
        "Kleene iterates must be non-decreasing"
    );
    for w in trace.iterates.windows(2) {
        assert!(chain_le(&w[0], &w[1]));
    }
    let steps = trace.steps_to_converge.expect("must converge");
    assert!(
        steps <= trace.height_sum,
        "convergence steps {steps} must be <= height sum {}",
        trace.height_sum
    );
    assert_eq!(trace.fixed_point, brute);
    // Confirm the map has a strictly larger fixed point too ([3, 4, 1] -> [2, 4, 1] no, check [3, 4, 2] -> [2, 4, 1]).
    // Build a second fixture that explicitly has multiple fixed points: f(x) = [max(1, x0), max(x0, x1)].
    let heights2 = [3usize, 3];
    let f_multi = |x: &[usize]| -> Vec<usize> { vec![x[0].max(1), x[0].max(x[1])] };
    assert!(is_monotone_chain_product(&heights2, f_multi));
    let trace2 = kleene_lfp_chain_product(&heights2, f_multi);
    let brute2 = brute_force_lfp_chain_product(&heights2, f_multi);
    assert_eq!(trace2.fixed_point, Some(vec![1, 1]));
    assert_eq!(trace2.fixed_point, brute2);
    // [3, 3] is also a fixed point, strictly above the LFP [1, 1].
    assert_eq!(f_multi(&[3, 3]), vec![3, 3]);
    assert!(chain_le(&[1, 1], &[3, 3]));

    // Fixture 3: tight worst-case chain step hitting exact height sum bound.
    let heights3 = [2usize, 2];
    let f_tight = |x: &[usize]| -> Vec<usize> {
        if x[0] < 2 {
            vec![x[0] + 1, x[1]]
        } else if x[1] < 2 {
            vec![2, x[1] + 1]
        } else {
            vec![2, 2]
        }
    };
    assert!(is_monotone_chain_product(&heights3, f_tight));
    let trace3 = kleene_lfp_chain_product(&heights3, f_tight);
    assert_eq!(trace3.fixed_point, Some(vec![2, 2]));
    assert_eq!(trace3.steps_to_converge, Some(trace3.height_sum));
    assert_eq!(
        trace3.fixed_point,
        brute_force_lfp_chain_product(&heights3, f_tight)
    );

    emit_law(
        "d5_kleene_lfp_product_of_chains",
        "Kleene iteration",
        "frob_conformance::compendium::d5::kleene_lfp_chain_product",
        true,
        format!(
            "codesign lfp={:?} in {steps}/{} steps; multi-fp lfp=[1,1]; tight=4/4",
            trace.fixed_point, trace.height_sum
        ),
        "non-decreasing, stationary within sum of chain heights, equals brute-force LFP".into(),
        None,
        None,
    );
}

#[test]
fn d5_kleene_nonmonotone_control() {
    // Non-monotone map f(0) = 1, f(1) = 0 on the two-element chain {0, 1}.
    let heights = [1usize];
    let f_flip = |x: &[usize]| -> Vec<usize> { vec![1 - x[0]] };

    assert!(
        !is_monotone_chain_product(&heights, f_flip),
        "flip map must be detected as non-monotone"
    );
    let trace = kleene_lfp_chain_product(&heights, f_flip);
    assert!(
        !trace.non_decreasing,
        "Kleene sequence 0 -> 1 -> 0 must flag violation of monotonicity"
    );
    assert_eq!(
        trace.fixed_point, None,
        "oscillating flip map must not report a fixed point"
    );
    assert_eq!(trace.iterates, vec![vec![0], vec![1], vec![0]]);
    assert_eq!(
        brute_force_lfp_chain_product(&heights, f_flip),
        None,
        "flip map has no fixed point on {{0, 1}}"
    );

    emit_nc(
        "d5_kleene_nonmonotone_control",
        "Kleene iteration",
        "frob_conformance::compendium::d5::kleene_lfp_chain_product",
        true,
        "f(0)=1, f(1)=0: monotone=false, iterates=[0,1,0], lfp=None".into(),
        "non-monotone flip map oscillates and has no fixed point".into(),
    );
}
