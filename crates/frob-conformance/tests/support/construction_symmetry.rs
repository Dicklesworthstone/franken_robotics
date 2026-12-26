//! Exact finite-group and gait observations shared by the three tier runners.
use super::{Ctx, MatQ, Outcome, exact, r, ri};
use frob_conformance::compendium::d5::{self, PlanarTwoBodyParams};

fn mirror_checks(params: &PlanarTwoBodyParams) -> (bool, bool) {
    let x = d5::PlanarTwoBodyState {
        q: [r(2, 3), r(-1, 4)],
        v: [r(1, 5), r(-1, 3)],
    };
    let u = d5::PlanarTwoBodyControl { u: [ri(2), ri(-1)] };
    let mirrored = d5::mirror_state(&x);
    let swap = MatQ::from_ints(&[&[0, 1], &[1, 0]]);
    let mass = d5::planar_two_body_mass_matrix(params, &x.q);
    let full = d5::planar_two_body_step(params, &mirrored, &d5::mirror_control(&u));
    let reduced = d5::mirror_state(&d5::planar_two_body_step(params, &x, &u));
    (
        swap.mul(&mass).mul(&swap.transpose())
            == d5::planar_two_body_mass_matrix(params, &mirrored.q),
        full == reduced,
    )
}

pub(super) fn dynamics(_: &mut Ctx) -> Outcome {
    let checks = mirror_checks(&PlanarTwoBodyParams::symmetric());
    exact(
        "mass and step equivariance",
        format!("{checks:?}"),
        "(true, true)",
    )
}

pub(super) fn payload(_: &mut Ctx) -> Outcome {
    let symmetric = mirror_checks(&PlanarTwoBodyParams::symmetric());
    let loaded = mirror_checks(&PlanarTwoBodyParams::with_one_sided_payload(ri(2)));
    exact(
        "unloaded and loaded mirror admissibility",
        format!("{symmetric:?},{loaded:?}"),
        "(true, true),(false, false)",
    )
}

pub(super) fn axes(_: &mut Ctx) -> Outcome {
    let p = d5::sagittal_reflection_p();
    let u = [ri(1), ri(2), ri(3)];
    let v = [ri(4), ri(-1), ri(2)];
    if !d5::check_axial_cross_equivariance(&p, &u, &v, |a| d5::axial_image_under_reflection(&p, a))
        || d5::check_axial_cross_equivariance(&p, &u, &v, d5::wrong_parity_flip_all)
        || d5::check_axial_cross_equivariance(&p, &u, &v, d5::wrong_parity_flip_none)
    {
        return Outcome::fail("axial parity failed to distinguish the two wrong mirror maps");
    }
    exact(
        "mirrored roll, pitch, yaw",
        format!("{:?}", d5::axial_image_under_reflection(&p, &u)),
        "[-1, 2, -3]",
    )
}

pub(super) fn lidar(_: &mut Ctx) -> Outcome {
    let group = d5::group_c2_x_c2_feet();
    // The first two feet are front left and front right. A sensor changes
    // the admissible group to the setwise stabilizer of these two labels.
    let stabilizer: Vec<_> = group
        .elements
        .iter()
        .filter(|g| g.apply(0) < 2 && g.apply(1) < 2)
        .collect();
    if !stabilizer
        .iter()
        .any(|g| g.apply(0) == 1 && g.apply(2) == 3)
    {
        return Outcome::fail("front lidar lost left-right reflection");
    }
    exact(
        "mechanical and observation group orders",
        format!("{},{}", group.order(), stabilizer.len()),
        "4,2",
    )
}

pub(super) fn latch(_: &mut Ctx) -> Outcome {
    let mut winners = Vec::new();
    for a in [false, true] {
        for b in [false, true] {
            if a ^ b {
                winners.push([a, b]);
            }
        }
    }
    let swap = |x: &[bool; 2]| [x[1], x[0]];
    let fixed = winners.iter().filter(|x| swap(x) == **x).count();
    // Push forward the uniform law, retaining multiplicities.
    let mut reflected = winners.iter().map(swap).collect::<Vec<_>>();
    reflected.sort();
    exact(
        "winners, deterministic fixed winners, invariant fair law",
        format!("{},{fixed},{}", winners.len(), reflected == winners),
        "2,0,true",
    )
}

// On the regular C_n representation, write roots of unity as exponents.
// For prime n a sum vanishes iff all residue counts are equal. On mode k,
// P_j acts by (1/n) sum_g zeta^(kg-jg). The trace of rho(h) P_j is the
// coefficient of the identity in the shifted sum, times n.
fn fourier(n: usize, conjugate: bool) -> bool {
    let generator = d5::Perm::new((0..n).map(|x| (x + 1) % n).collect());
    let group = d5::FiniteGroup::from_generators(n, &[generator]);
    let exponent = |g| group.elements[if conjugate { group.inv(g) } else { g }].apply(0);
    for j in 0..n {
        for k in 0..n {
            let mut counts = vec![0; n];
            for (g, action) in group.elements.iter().enumerate() {
                counts[(k * action.apply(0) + j * exponent(g)) % n] += 1;
            }
            if j == k {
                if counts[0] != n {
                    return false;
                }
            } else if counts.iter().any(|&m| m != 1) {
                return false;
            }
        }
        for (h, action) in group.elements.iter().enumerate() {
            let Some(g) = (0..group.order()).find(|&g| group.mul(h, g) == group.identity_idx)
            else {
                return false;
            };
            if j * exponent(g) % n != j * action.apply(0) % n {
                return false;
            }
        }
    }
    true
}

pub(super) fn representations(_: &mut Ctx) -> Outcome {
    let group = d5::group_d3();
    let rho = group.regular_representation();
    let characters = d5::d3_irreducible_characters(&group);
    let mut sum = MatQ::zero(group.order(), group.order());
    let mut traces = Vec::new();
    for (name, degree, chi) in &characters {
        let p = d5::isotypic_projector(&group, &rho, chi, *degree);
        if p.mul(&p) != p || !p.mul(&sum).is_zero() {
            return Outcome::fail(format!("{name} isotypic projector"));
        }
        for (other, _, psi) in &characters {
            let expected = if name == other { ri(6) } else { ri(0) };
            if d5::character_orthogonality_sum(&group, chi, psi) != expected {
                return Outcome::fail(format!("nonorthogonal D3 characters {name} and {other}"));
            }
        }
        for (action, value) in rho.iter().zip(chi) {
            if action.mul(&p).trace() != &ri(*degree as i64) * value {
                return Outcome::fail(format!("incorrect trace on {name}"));
            }
        }
        traces.push(p.trace());
        sum = sum.add(&p);
    }
    if sum != MatQ::eye(6) {
        return Outcome::fail("incomplete D3 decomposition");
    }
    for n in [3, 5, 7] {
        if !fourier(n, true) || fourier(n, false) {
            return Outcome::fail(format!("C{n} conjugate mode not distinguished"));
        }
    }
    let rep = d5::c3_lattice_representation();
    let w = MatQ::from_ints(&[&[2, 3], &[-1, 5]]);
    let projected = d5::reynolds_project(&rep, &rep, &w);
    let (a, b) = (&projected.data[0][0], &projected.data[1][0]);
    if b.is_zero()
        || !d5::is_equivariant_matrix(&rep, &rep, &projected)
        || d5::reynolds_project(&rep, &rep, &projected) != projected
        || d5::reynolds_project_no_inverse(&rep, &rep, &w) == projected
        || projected != d5::c3_commutant_lattice_matrix(a, b)
        || !d5::is_complex_block_form_sqrt3(&d5::c3_commutant_orthonormal_block(a, b))
    {
        return Outcome::fail(format!("C3 Reynolds block {projected:?}"));
    }
    exact("D3 isotypic dimensions", format!("{traces:?}"), "[1, 1, 4]")
}

pub(super) fn gaits(_: &mut Ctx) -> Outcome {
    let group = d5::group_z4_x_z2();
    let cyclic = d5::enumerate_hk_pairs(&group);
    let normal = d5::enumerate_normal_pairs_unfiltered(&group);
    let full = |pairs: &[d5::HkPair]| pairs.iter().filter(|p| p.h.len() == group.order()).count();
    let c2 = d5::enumerate_hk_pairs(&d5::group_c2());
    exact(
        "subgroups, cyclic/full, normal/full, C2 pairs",
        format!(
            "{},{}/{},{}/{},{}",
            group.subgroups().len(),
            cyclic.len(),
            full(&cyclic),
            normal.len(),
            full(&normal),
            c2.len()
        ),
        "8,23/6,26/8,3",
    )
}

pub(super) fn trot(_: &mut Ctx) -> Outcome {
    // The registered matrix is on the two diagonal pairs. Build it from
    // the specified flight, stance and double-stance times.
    let (flight, stance, overlap) = (r(1, 5), r(3, 10), r(1, 20));
    let period = &flight + &stance;
    let offset = &flight + &overlap;
    let a = vec![
        vec![Some(period.clone()), Some(offset.clone())],
        vec![Some(&period + &offset), Some(period)],
    ];
    let Some((lambda, phases)) = d5::maxplus_eigenvector(&a) else {
        return Outcome::fail("no critical cycle for the trot");
    };
    let Some(largest) = d5::maxplus_wrong_max_entry(&a) else {
        return Outcome::fail("empty trot schedule");
    };
    if !d5::maxplus_verify_eigenpair(&a, &lambda, &phases)
        || d5::maxplus_verify_eigenpair(&a, &largest, &phases)
    {
        return Outcome::fail(format!("period {lambda} vs largest entry {largest}"));
    }
    // Also exercise the four-contact constructor. The two diagonal
    // groups must have the same clock before and after lifting.
    let lifted = d5::maxplus_trot_schedule_matrix(&stance, &flight, &overlap);
    let feet = [
        phases[0].clone(),
        phases[0].clone(),
        phases[1].clone(),
        phases[1].clone(),
    ];
    if !d5::maxplus_verify_eigenpair(&lifted, &lambda, &feet) {
        return Outcome::fail(format!(
            "four-foot clock disagrees with {lambda} s at {feet:?}"
        ));
    }
    exact(
        "stride, phases and maximum entry (s)",
        format!("{lambda},{phases:?},{largest}"),
        "1/2,[0, 1/4],3/4",
    )
}
