//! Hand spectra, commuting randomized operators and mode-scheduled control.
#![forbid(unsafe_code)]

#[path = "support/symmetric.rs"]
mod symmetric;
use frob_algebra::{
    DenseMatrix,
    FiniteGroup::{C2, D2, Dn},
};
use frob_control::symmetry::{
    Error,
    reduce::{
        Coordinates, FullReason, LinearGain, LinearOperator, ReducedVsFull, ReductionKind, blocks,
    },
    stance::{StanceController, StanceState},
    use_group::{Gravity, UseGroup},
};
use frob_control::{PdGains, QuadrupedStanceController};
use frob_core::proof::Ratio;
use frob_core::qty::{Angle, AngularVelocity, Length, Ratio as Scalar};
use frob_core::refusal::RefusalCode;
use std::io::{self, Write};
use symmetric::{live, robot, stand};

fn c2() -> UseGroup {
    let obs = robot(C2, 1, |_| {});
    UseGroup::compute(&obs, live(&obs), &stand(2)).unwrap()
}

fn op(dim: usize, entries: &[f64]) -> LinearOperator {
    LinearOperator::measured(
        Coordinates::Contact,
        DenseMatrix::from_row_major(dim, dim, entries.to_vec()).unwrap(),
        Scalar::new(1e-13),
    )
    .unwrap()
}

fn failure(error: Error) -> Box<frob_core::refusal::Refusal> {
    let Error::Refused(r) = error else {
        panic!("wrong refusal kind: {error}")
    };
    assert_eq!(r.code, RefusalCode::FrobRef461);
    r
}

#[test]
fn reynolds_two_by_two() {
    let proof = c2();
    let sample = LinearGain::new(
        Coordinates::Joint,
        2,
        2,
        [4, 1, 3, 2].map(Ratio::from_int).to_vec(),
    )
    .unwrap();
    let direct = LinearGain::new(
        Coordinates::Joint,
        2,
        2,
        [3, 2, 2, 3].map(Ratio::from_int).to_vec(),
    )
    .unwrap();
    let (gain, report) = sample.verified(&proof, &direct).unwrap();
    assert_eq!(gain, direct);
    assert_eq!(gain.project(&proof).unwrap(), gain);
    assert_eq!(report.check, ReducedVsFull::Exact);
    assert_eq!(report.kind, ReductionKind::TiedGain);
    assert_eq!(
        failure(sample.verified(&proof, &sample).unwrap_err()).pointer,
        "/gain"
    );
    let a = Ratio::new(1, 3).unwrap();
    let b = Ratio::new(1, 7).unwrap();
    let sample = LinearGain::new(Coordinates::Joint, 2, 2, vec![a, b, a, b]).unwrap();
    let tied = sample.project(&proof).unwrap();
    assert_eq!(tied.entries(), &[Ratio::new(5, 21).unwrap(); 4]);
    assert_eq!(tied.project(&proof).unwrap(), tied);
    let wide = Ratio::new(1, i128::MIN).unwrap();
    let fixed = LinearGain::new(
        Coordinates::Joint,
        2,
        2,
        vec![
            wide,
            Ratio::from_int(i128::MIN),
            Ratio::from_int(i128::MIN),
            wide,
        ],
    )
    .unwrap();
    assert_eq!(fixed.project(&proof).unwrap(), fixed);
}

#[test]
fn blocks_two_by_two() {
    let matrix = LinearOperator::exact(
        Coordinates::Contact,
        2,
        [2, 1, 1, 2].map(Ratio::from_int).to_vec(),
    )
    .unwrap();
    let report = blocks(&c2(), &matrix).unwrap();
    assert_eq!(report.blocks.len(), 2);
    for (i, (name, sign, eigenvalue)) in [("trivial(+)", 1., 3.), ("sign(-)", -1., 1.)]
        .into_iter()
        .enumerate()
    {
        let block = &report.blocks[i];
        assert_eq!(block.label, name);
        assert_eq!(block.spectrum.len(), 1);
        assert!((block.spectrum[0].real.value() - eigenvalue).abs() < 1e-12);
        assert_eq!(block.spectrum[0].imaginary.value(), 0.);
        let q = &block.basis;
        assert!((q.get(0, 0).abs() - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-14);
        assert!((q.get(1, 0) - sign * q.get(0, 0)).abs() < 1e-14);
    }
}

#[test]
fn noncommuting_refused() {
    let r = failure(blocks(&c2(), &op(2, &[2., 1., 1., 2.5])).unwrap_err());
    assert!(r.pointer.contains("/group/1/commutator"));
    assert!(r.observed.contains("0.5"));
    // A nonzero defect smaller than binary64 resolution is still a defect.
    let tiny = Ratio::new((1_i128 << 70) + 1, 1_i128 << 70).unwrap();
    let exact = LinearOperator::exact(
        Coordinates::Contact,
        2,
        vec![Ratio::one(), Ratio::zero(), Ratio::zero(), tiny],
    )
    .unwrap();
    assert!(
        failure(blocks(&c2(), &exact).unwrap_err())
            .pointer
            .contains("/commutator")
    );
}

#[test]
fn c2xc2_four_legs() {
    let obs = robot(D2, 1, |_| {});
    let proof = UseGroup::compute(&obs, live(&obs), &stand(4)).unwrap();
    let (a, b, c, d) = (5., 1., 2., 0.5);
    let report = blocks(
        &proof,
        &op(4, &[a, b, c, d, b, a, d, c, c, d, a, b, d, c, b, a]),
    )
    .unwrap();
    assert_eq!(report.blocks.len(), 4);
    for (label, eigenvalue) in [("++", 8.5), ("-+", 5.5), ("+-", 3.5), ("--", 2.5)] {
        let block = report.blocks.iter().find(|b| b.label == label).unwrap();
        assert_eq!(block.spectrum.len(), 1);
        assert!((block.spectrum[0].real.value() - eigenvalue).abs() < 1e-12);
    }
}

#[test]
fn unstable_block_named() {
    let report = blocks(&c2(), &op(2, &[0.9, -0.3, -0.3, 0.9])).unwrap();
    let unstable: Vec<_> = report
        .blocks
        .iter()
        .filter(|b| b.outside_unit_circle())
        .map(|b| b.label.as_str())
        .collect();
    assert_eq!(unstable, ["sign(-)"]);
}

#[test]
fn complex_poles_and_multiset_multiplicity_survive_a_change_of_basis() {
    // A direct sum of two quarter turns on corresponding (x,y) axes.
    let obs = robot(C2, 2, |_| {});
    let proof = UseGroup::compute(&obs, live(&obs), &stand(2)).unwrap();
    // The mirrored x screw changes sign. The mirrored y screw does not.
    let matrix = LinearOperator::measured(
        Coordinates::Joint,
        DenseMatrix::from_row_major(
            4,
            4,
            vec![
                0., -1., 0., 0., 1., 0., 0., 0., 0., 0., 0., 1., 0., 0., -1., 0.,
            ],
        )
        .unwrap(),
        Scalar::new(0.),
    )
    .unwrap();
    let report = blocks(&proof, &matrix).unwrap();
    assert_eq!(report.blocks.len(), 2);
    for block in &report.blocks {
        assert_eq!(block.spectrum.len(), 2);
        for sign in [-1., 1.] {
            assert!(block.spectrum.iter().any(
                |z| z.real.value().abs() < 1e-12 && (z.imaginary.value() - sign).abs() < 1e-12
            ));
        }
    }
}

#[test]
fn random_dihedral_block_spectra_match_the_full_operator() {
    let mut seed = 0x3811_07d3_u64;
    let mut rand = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((seed >> 56) as f64 - 128.) / 256.
    };
    for n in 2..=6 {
        let obs = robot(Dn(n), 1, |_| {});
        let proof = UseGroup::compute(&obs, live(&obs), &stand(n)).unwrap();
        for _ in 0..16 {
            let raw: Vec<_> = (0..n * n).map(|_| rand()).collect();
            let mut invariant = vec![0.; n * n];
            // Independent average over rotations and flips of indices.
            for turn in 0..n {
                for sign in [1, n - 1] {
                    for i in 0..n {
                        for j in 0..n {
                            let r = (turn + sign * i) % n;
                            let c = (turn + sign * j) % n;
                            invariant[r * n + c] += raw[i * n + j] / (2 * n) as f64;
                        }
                    }
                }
            }
            let r = blocks(&proof, &op(n, &invariant)).unwrap();
            assert_eq!(r.kind, ReductionKind::Isotypic);
            assert_eq!(r.blocks.iter().map(|b| b.spectrum.len()).sum::<usize>(), n);
            let ReducedVsFull::Numerical { maximum, tolerance } = r.check else {
                panic!("missing comparison")
            };
            assert!(maximum <= tolerance && tolerance.value() <= 1e-12);
        }
    }
}

#[test]
fn tiny_lower_coupling_can_move_a_pole_outside_the_unit_circle() {
    for (family, n, start) in [(C2, 2, 0), (D2, 4, 1)] {
        let obs = robot(family, 1, |_| {});
        let mut scene = stand(n);
        scene.conditions.twist.linear[0] = 1;
        scene.conditions.twist.angular[2] = 1;
        let proof = UseGroup::compute(&obs, live(&obs), &scene).unwrap();
        assert_eq!(proof.selected().elements(), [0]);
        for exponent in [54, 128, 480] {
            let mut matrix = DenseMatrix::zeros(n, n);
            matrix.set(start, start, 0.5);
            matrix.set(start + 1, start + 1, 0.5);
            matrix.set(start, start + 1, 2_f64.powi(exponent));
            matrix.set(start + 1, start, 2_f64.powi(-exponent));
            let measured =
                LinearOperator::measured(Coordinates::Contact, matrix, Scalar::new(0.)).unwrap();
            let report = blocks(&proof, &measured).unwrap();
            let full = &report.blocks[0];
            assert!(full.outside_unit_circle());
            for expected in [1.5, -0.5] {
                assert!(full.spectrum.iter().any(
                    |z| z.imaginary.value() == 0. && (z.real.value() - expected).abs() < 1e-12
                ));
            }
        }
    }
}

#[test]
fn upper_corner_and_two_lower_couplings_form_a_single_unstable_cycle() {
    let obs = robot(Dn(3), 1, |_| {});
    let mut scene = stand(3);
    scene.conditions.twist.linear[0] = 1;
    scene.conditions.twist.angular[2] = 1;
    let proof = UseGroup::compute(&obs, live(&obs), &scene).unwrap();
    assert_eq!(proof.selected().elements(), [0]);
    for exponent in [54, 128, 480] {
        let high = 2_f64.powi(exponent);
        let low = 2_f64.powi(-exponent);
        let matrix = op(3, &[0.5, 0., high, 1., 0.5, 0., 0., low, 0.5]);
        let report = blocks(&proof, &matrix).unwrap();
        let full = &report.blocks[0];
        assert!(full.outside_unit_circle());
        assert_eq!(full.spectrum.len(), 3);
        for (re, im) in [(1.5, 0.), (0., 3_f64.sqrt() / 2.), (0., -3_f64.sqrt() / 2.)] {
            assert!(
                full.spectrum
                    .iter()
                    .any(|z| (z.real.value() - re).hypot(z.imaginary.value() - im) < 1e-12)
            );
        }
    }
}

#[test]
fn one_way_feedthrough_cannot_hide_an_unstable_diagonal_component() {
    let obs = robot(Dn(5), 1, |_| {});
    let mut scene = stand(5);
    scene.conditions.twist.linear[0] = 1;
    scene.conditions.twist.angular[2] = 1;
    let proof = UseGroup::compute(&obs, live(&obs), &scene).unwrap();
    assert_eq!(proof.selected().elements(), [0]);
    // The central cycle has characteristic (z-.5)^3 - 1. The incoming
    // and outgoing edges mask its imbalance while adding only two .5
    // poles. Include a noncontiguous permutation of the same graph.
    for exponent in [54, 128, 480] {
        let h = 2_f64.powi(exponent);
        for p in [[0, 1, 2, 3, 4], [2, 4, 1, 0, 3]] {
            let mut a = vec![0.; 25];
            for i in 0..5 {
                a[i * 6] = 0.5;
            }
            for (i, j, x) in [
                (0, 1, h),
                (0, 2, 1.),
                (1, 3, h),
                (2, 1, 1.),
                (3, 2, 1. / h),
                (3, 4, h),
            ] {
                a[p[i] * 5 + p[j]] = x;
            }
            let report = blocks(&proof, &op(5, &a)).unwrap();
            let full = &report.blocks[0];
            assert!(full.outside_unit_circle());
            assert_eq!(full.spectrum.len(), 5);
            assert_eq!(
                full.spectrum
                    .iter()
                    .filter(|z| z.real.value() == 0.5 && z.imaginary.value() == 0.)
                    .count(),
                2
            );
            assert!(
                full.spectrum
                    .iter()
                    .any(|z| (z.real.value() - 1.5).hypot(z.imaginary.value()) < 1e-12)
            );
            if exponent == 54 {
                // Closing the loop forms one strongly connected component.
                // Perron monotonicity preserves the unstable lower bound.
                a[p[4] * 5 + p[0]] = 2_f64.powi(-300);
                outside_or_unresolved(&proof, &op(5, &a));
            }
        }
    }
}

fn outside_or_unresolved(proof: &UseGroup, op: &LinearOperator) {
    match blocks(proof, op) {
        Ok(r) => assert!(r.blocks.iter().any(|b| b.outside_unit_circle())),
        Err(Error::Invalid("unresolved unit-circle classification")) => (),
        Err(e) => panic!("unexpected spectral failure {e:?}"),
    }
}

#[test]
fn weak_return_edge_in_an_irreducible_matrix_requires_a_stability_bound() {
    let obs = robot(D2, 1, |_| {});
    let mut scene = stand(4);
    scene.conditions.twist.linear[0] = 1;
    scene.conditions.twist.angular[2] = 1;
    let proof = UseGroup::compute(&obs, live(&obs), &scene).unwrap();
    assert_eq!(proof.selected().elements(), [0]);
    for p in [54, 64, 80, 92] {
        let d = 0.5 - 2_f64.powi(-p / 2 - 5);
        let tiny = 2_f64.powi(-p);
        // With no reverse edge, the positive root is
        // d+sqrt(.25+gap^2+sqrt(tiny/8)). Adding the positive edge
        // cannot decrease the spectral radius of a nonnegative matrix.
        for (gap, reverse) in [(0., 0.), (2_f64.powi(-20), 2_f64.powi(-90))] {
            assert!(d + (0.25 + gap * gap + (tiny / 8.).sqrt()).sqrt() > 1.);
            let a = [
                d + gap,
                0.5,
                0.,
                0.5,
                0.5,
                d - gap,
                reverse,
                0.,
                0.,
                tiny,
                d + gap,
                0.5,
                0.,
                0.,
                0.5,
                d - gap,
            ];
            outside_or_unresolved(&proof, &op(4, &a));
        }
    }
}

#[test]
fn sub_tolerance_rounding_cannot_hide_an_outside_pole_in_the_projected_basis() {
    // In the normalized C2 basis, two rounded multiplies by 1/sqrt(2)
    // can erase the one-ULP step across the stability boundary.
    let a = 1_f64.next_up();
    let operator = op(2, &[a, 0., 0., a]);
    match blocks(&c2(), &operator) {
        Ok(report) => assert!(report.blocks.iter().all(|b| b.outside_unit_circle())),
        Err(error) => assert_eq!(failure(error).pointer, "/blocks/spectrum"),
    }
    // Binary-exact, stochastic rows of norm one are nonexpansive.
    let neutral = blocks(&c2(), &op(2, &[0.5; 4])).unwrap();
    assert!(neutral.blocks.iter().all(|b| !b.outside_unit_circle()));
}

#[test]
fn transient_amplification_can_still_certify_a_stable_operator() {
    let obs = robot(C2, 1, |_| {});
    let mut scene = stand(2);
    scene.conditions.twist.linear[0] = 1;
    scene.conditions.twist.angular[2] = 1;
    let proof = UseGroup::compute(&obs, live(&obs), &scene).unwrap();
    assert_eq!(proof.selected().elements(), [0]);
    let report = blocks(&proof, &op(2, &[0.4, 1.2, 0.05, 0.4])).unwrap();
    let full = &report.blocks[0];
    assert!(!full.outside_unit_circle());
    for sign in [-1., 1.] {
        let target = 0.4 + sign * 0.06_f64.sqrt();
        assert!(
            full.spectrum
                .iter()
                .any(|z| (z.real.value() - target).abs() < 1e-12)
        );
    }
    let h = 2_f64.powi(480);
    let skew = blocks(&proof, &op(2, &[0., h, 0.25 / h, 0.])).unwrap();
    let full = &skew.blocks[0];
    assert!(!full.outside_unit_circle());
    for pole in [-0.5, 0.5] {
        assert!(
            full.spectrum
                .iter()
                .any(|z| (z.real.value() - pole).abs() < 1e-12)
        );
    }
}

#[test]
fn c3_yaw_keeps_rotation_pairs_without_inventing_a_mirror() {
    let obs = robot(Dn(6), 1, |_| {});
    let mut scene = stand(6);
    scene.conditions.twist.angular[2] = 1;
    for i in [1, 3, 5] {
        scene.mode[i].loaded = false;
    }
    let proof = UseGroup::compute(&obs, live(&obs), &scene).unwrap();
    assert_eq!(proof.selected().elements(), [0, 2, 4]);
    // Two independent directed three-cycles. A mirror would reverse
    // both directions and fail to commute with this operator.
    let mut rotation = vec![0.; 36];
    for i in 0..6 {
        rotation[((i + 2) % 6) * 6 + i] = 1.;
    }
    let matrix = op(6, &rotation);
    let report = blocks(&proof, &matrix).unwrap();
    assert_eq!(report.elements, [0, 2, 4]);
    assert_eq!(report.blocks.len(), 2);
    assert_eq!(report.blocks[0].spectrum.len(), 2);
    assert_eq!(report.blocks[1].label, "pair-1");
    let pair = &report.blocks[1].spectrum;
    assert_eq!(pair.len(), 4);
    for sign in [-1., 1.] {
        assert_eq!(
            pair.iter()
                .filter(|z| (z.real.value() + 0.5).abs() < 1e-12
                    && (z.imaginary.value() - sign * 3_f64.sqrt() / 2.).abs() < 1e-12)
                .count(),
            2
        );
    }
    scene.conditions.twist.angular[2] = 0;
    let mirrors = UseGroup::compute(&obs, live(&obs), &scene).unwrap();
    assert!(
        failure(blocks(&mirrors, &matrix).unwrap_err())
            .pointer
            .contains("/commutator")
    );
}

fn nominal() -> QuadrupedStanceController {
    let gain = PdGains { kp: 24., kd: 1.25 };
    QuadrupedStanceController::new(gain, gain, gain)
}

fn measured(tilt: f64) -> Gravity {
    let (s, c) = tilt.to_radians().sin_cos();
    Gravity::measured([0., -s, -c].map(Scalar::new))
}

fn state(tick: u64) -> StanceState {
    StanceState {
        q: std::array::from_fn(|j| Angle::new(0.001 * (j as f64 + tick as f64))),
        qd: std::array::from_fn(|j| AngularVelocity::new(0.02 * j as f64)),
        reference: [Angle::new(0.1); 12],
    }
}

#[test]
fn untie_on_slope() {
    let obs = robot(D2, 3, |_| {});
    let mut scene = stand(4);
    let flat = UseGroup::compute(&obs, live(&obs), &scene).unwrap();
    let nominal = nominal();
    let height = Length::new(0.25);
    let level = nominal.schedule(&flat, height).unwrap();
    let left = 0;
    let right = 3 * 12 + 3;
    assert_eq!(level.gain().entries()[left], level.gain().entries()[right]);
    scene.conditions.gravity = measured(10.);
    let side = UseGroup::compute(&obs, live(&obs), &scene).unwrap();
    assert_eq!(side.selected().elements(), [0, 2]);
    let mut tilted = nominal.schedule(&side, height).unwrap();
    let gains = tilted.gain().entries();
    assert!(gains[left] < gains[right]);
    assert_ne!(level.report().controller, tilted.report().controller);
    let factor = |x: Ratio| x.numer() as f64 / x.denom() as f64;
    let expected = 1. - 0.25 / 0.16 * 10_f64.to_radians().tan();
    assert!((6. * factor(gains[left]) - expected).abs() <= 0.5e-6);
    assert_eq!(gains[0], gains[6 * 12 + 6]);
    writeln!(
        io::stdout().lock(),
        "slope_deg=10 retained={:?} left={:?} right={:?}",
        side.selected().elements(),
        gains[left],
        gains[right]
    )
    .unwrap();
    let out = tilted.command(&side, live(&obs), &state(1), 1).unwrap();
    assert!(out.refusal.is_none() && out.difference <= out.tolerance);
    scene.conditions.gravity = measured(0.01);
    let near = UseGroup::compute(&obs, live(&obs), &scene).unwrap();
    let mut projected = nominal.schedule(&near, height).unwrap();
    let out = projected.command(&near, live(&obs), &state(2), 2).unwrap();
    assert!(out.refusal.is_none() && out.difference <= out.tolerance);
    assert!(out.gravity_effect.value() > 1e-7);
}

#[test]
fn mode_switch_check() {
    let obs = robot(D2, 3, |_| {});
    let mut scene = stand(4);
    let mut control = StanceController::new(nominal(), Length::new(0.25));
    let base = UseGroup::compute(&obs, live(&obs), &scene).unwrap();
    let mut stale = nominal().schedule(&base, Length::new(0.25)).unwrap();
    let mut modes = Vec::new();
    for t in 0..10 {
        if t == 5 {
            scene.mode[1].loaded = false;
            scene.mode[2].loaded = false;
        }
        let sample = state(t);
        let output = control.tick(&obs, live(&obs), &scene, &sample, t).unwrap();
        let proof = UseGroup::compute(&obs, live(&obs), &scene).unwrap();
        let report = control.schedule().unwrap().report();
        assert_eq!(report.group, proof.id());
        assert!(output.refusal.is_none() && output.difference <= output.tolerance);
        // Independently evaluate the current PD design in mechanical
        // joint order. The right-hand side is never orbit-averaged.
        let raw = nominal().propose_stance(
            &sample.q.map(Angle::value),
            &sample.qd.map(AngularVelocity::value),
            &sample.reference.map(Angle::value),
            t,
        );
        for (j, &torque) in output.proposed.inner().torques_nm.iter().enumerate() {
            let weight = if t >= 5 && (j / 3 == 0 || j / 3 == 3) {
                2.
            } else {
                1.
            };
            assert!((torque - raw.inner().torques_nm[j] * weight / 6.).abs() < 1e-12);
        }
        modes.push(report.group);
        writeln!(
            io::stdout().lock(),
            "tick={t} group={:?} max_nm={} tolerance_nm={}",
            proof.selected().elements(),
            output.difference.value(),
            output.tolerance.value()
        )
        .unwrap();
        let mutant = stale.command(&proof, live(&obs), &sample, t).unwrap();
        if t < 5 {
            assert!(mutant.refusal.is_none());
        } else {
            let refusal = mutant.refusal.unwrap();
            assert_eq!(refusal.code, RefusalCode::FrobRef461);
            assert!(refusal.pointer.contains("/tick/5/mode/"));
            assert_eq!(mutant.proposed, output.unrestricted);
        }
    }
    assert_eq!(modes[0], modes[4]);
    assert_ne!(modes[4], modes[5]);
    assert_eq!(modes[5], modes[9]);
    assert!(
        stale
            .command(&base, live(&obs), &state(10), 10)
            .unwrap()
            .refusal
            .is_some()
    );
}

#[test]
fn identity_is_a_full_calculation_not_an_error() {
    let obs = robot(D2, 1, |_| {});
    let mut scene = stand(4);
    scene.conditions.twist.linear[0] = 100;
    scene.conditions.twist.angular[2] = 200;
    let proof = UseGroup::compute(&obs, live(&obs), &scene).unwrap();
    assert_eq!(proof.selected().elements(), [0]);
    let m = LinearOperator::measured(
        Coordinates::Contact,
        DenseMatrix::identity(4),
        Scalar::new(0.),
    )
    .unwrap();
    let r = blocks(&proof, &m).unwrap();
    assert_eq!(r.kind, ReductionKind::Full(FullReason::Identity));
    assert_eq!(r.blocks.len(), 1);
    assert_eq!(r.blocks[0].operator, DenseMatrix::identity(4));
    let mut extreme = DenseMatrix::zeros(4, 4);
    extreme.set(0, 1, 1e300);
    extreme.set(1, 0, 1e-300);
    let op = LinearOperator::measured(Coordinates::Contact, extreme, Scalar::new(0.)).unwrap();
    assert!(blocks(&proof, &op).is_err());
}

#[test]
fn stale_observation_precedes_context_and_invalid_state_cannot_issue_commands() {
    let obs = robot(D2, 3, |_| {});
    let scene = stand(4);
    let base = UseGroup::compute(&obs, live(&obs), &scene).unwrap();
    let mut law = nominal().schedule(&base, Length::new(0.25)).unwrap();
    let other = robot(D2, 3, |o| o.actuators.reverse());
    let fresh = UseGroup::compute(&other, live(&other), &scene).unwrap();
    let err = law.command(&fresh, live(&other), &state(0), 0).unwrap_err();
    let Error::Refused(r) = err else {
        panic!("missing stale acquisition refusal")
    };
    assert_eq!(r.code, RefusalCode::FrobRef443);
    let mut invalid = state(1);
    invalid.q[3] = Angle::new(f64::NAN);
    let mut control = StanceController::new(nominal(), Length::new(0.25));
    control
        .tick(&obs, live(&obs), &scene, &state(0), 0)
        .unwrap();
    assert!(control.tick(&obs, live(&obs), &scene, &invalid, 1).is_err());
    assert!(control.schedule().is_none());
    let mut impossible = scene.clone();
    impossible.mode[0].slipping = true;
    assert!(
        control
            .tick(&obs, live(&obs), &impossible, &state(2), 2)
            .is_err()
    );
    assert!(control.schedule().is_none());
}
