//! C-05. Body-frame, right-multiplied Cayley and exponential steps.
#![forbid(unsafe_code)]
#[path = "support/c05_flight.rs"]
mod flight;
#[path = "support/c05.rs"]
mod law;
#[path = "support/marrow.rs"]
pub mod marrow;

use flight::Step;
use frob_lie::{
    GaError, LieError, LieGroup, RotationChart, Se3, Twist, UNIT_TOLERANCE, Vec3, cayley_admitted,
    reference as r,
};
use fs_ad::{Dual64, gradient};
use marrow::TestF32 as F;
use std::io::Write;

fn seed() -> u64 {
    std::env::var("FROB_TEST_SEED").map_or(0, |s| s.parse().expect("decimal seed"))
}

#[test]
fn s1_cayley_orthogonal_exact() {
    let quarter = law::exact([0, 0, 1], 1, [0; 3]);
    assert_eq!(quarter.r, [[0, -2, 0], [2, 0, 0], [0, 0, 2]]);
    assert_eq!(quarter.d, 2);
    for (w, n, v) in law::samples(seed()) {
        let c = law::exact(w, n, v);
        assert!(c.proper(), "{w:?}/{n}: {c:?}");
        assert!(law::compare::<law::Host>(w, n, v), "host {w:?}/{n} {v:?}");
    }
    for angle in [0.125, 0.0625] {
        let error = law::pre_projection(
            angle,
            frob_core::planted!(frob_lie::planted::CATALOG, "nc-0471"),
        );
        assert!(
            error <= 4. * f64::EPSILON,
            "before projection at {angle}: {error}"
        );
    }
}

#[test]
fn s2_se3_cayley_group() {
    let fixture = law::exact([0, 0, 1], 1, [1, 0, 0]);
    assert_eq!(fixture.p, [1, 1, 0]);
    assert_eq!(fixture.d, 2);
    for (w, n, v) in law::samples(seed()) {
        let c = law::exact(w, n, v);
        assert!(c.proper() && c.translation(w, n, v), "{c:?}");
        // Test the complete homogeneous equation (2n I-X) C = 2n I+X.
        let [x, y, z] = w;
        let generator = [
            [0, -2 * z, 2 * y, n * v[0]],
            [2 * z, 0, -2 * x, n * v[1]],
            [-2 * y, 2 * x, 0, n * v[2]],
            [0; 4],
        ];
        let entry = |i: usize, j: usize| match (i, j) {
            (3, 3) => c.d,
            (3, _) => 0,
            (_, 3) => c.p[i],
            _ => c.r[i][j],
        };
        for (i, row) in generator.iter().enumerate() {
            for (j, &a) in row.iter().enumerate() {
                let product: i128 = (0..4).map(|k| row[k] * entry(k, j)).sum();
                assert_eq!(
                    2 * n * entry(i, j) - product,
                    c.d * (a + if i == j { 2 * n } else { 0 })
                );
            }
        }
    }
}

#[test]
fn s3_quaternion_norm() {
    for ([x, y, z], n, [a, b, c]) in law::samples(seed()) {
        assert!(law::norm_product([1, a, b, c], [n, x, y, z]));
    }
}

fn twist([i, j, k, a, b, c]: [f64; 6]) -> Twist {
    Twist::new(Vec3::new(i, j, k), Vec3::new(a, b, c))
}
fn boundary() -> [[f64; 6]; 8] {
    let pi = std::f64::consts::PI;
    [
        [0.; 6],
        [1e-11, -2e-11, 1e-11, 0.2, 0., -1.],
        [0., 0., pi - 1e-7, 2., -1., 3.],
        [0., 0., pi + 1e-7, 2., -1., 3.],
        [0., pi - 0.01, 0., 0., 0., 1.],
        [0.2, -0.3, 0.5, 1e6, 2e6, -1e6],
        [0.5, 1., -0.25, 0.3, 0.4, 0.5],
        [0., 0., 0., 1e6, -1e6, 1.],
    ]
}
fn maps(x: [f64; 6], cay: bool) -> Se3 {
    if cay {
        <Se3 as LieGroup>::cay(twist(x))
    } else {
        <Se3 as LieGroup>::exp(twist(x))
    }
    .unwrap()
}
fn close(a: f64, b: f64, scale: f64) {
    assert!(
        (a - b).abs() <= 64. * f64::EPSILON * scale.max(a.abs()).max(b.abs()).max(1.),
        "{a:e} versus {b:e}, scale {scale}"
    );
}
fn check_identity(g: Se3, scale: f64) {
    let rotation = g.rotation();
    let q = rotation.as_quat();
    let p = g.translation();
    close(q.w.abs(), 1., 1.);
    for e in [q.x, q.y, q.z] {
        close(e, 0., 1.);
    }
    for e in [p.x, p.y, p.z] {
        close(e, 0., scale);
    }
}
fn size(x: [f64; 6]) -> f64 {
    x.into_iter().map(f64::abs).fold(1., f64::max)
}

fn inverse_pair(x: [f64; 6], cay: bool) {
    let a = maps(x, cay);
    let b = maps(x.map(|v| -v), cay);
    let scale = size(x);
    // Check the actual host retractions in (R,p) coordinates, even if
    // cancellation makes the product unsafe to wrap as a unit motor.
    let parts = |g: Se3| {
        let rotation = g.rotation();
        let q = rotation.as_quat();
        let p = g.translation();
        ([q.w, q.x, q.y, q.z], [p.x, p.y, p.z])
    };
    let (qa, pa) = parts(a);
    let (qb, pb) = parts(b);
    let ([s, i, j, k], p) = r::se3_compose(qa, pa, qb, pb);
    close(s.abs(), 1., 1.);
    for component in [i, j, k] {
        close(component, 0., 1.);
    }
    for component in p {
        close(component, 0., scale);
    }

    // In PGA, e0 (blade bit 0) is the only length-carrying direction.
    // Test every coefficient of the unprojected product against ±1.
    let raw = a.as_motor().compose(b.as_motor());
    close(raw.0.0[0].abs(), 1., 1.);
    for (blade, &value) in raw.0.0.iter().enumerate().skip(1) {
        close(value, 0., if blade & 1 == 0 { 1. } else { scale });
    }
    match LieGroup::compose(a, b) {
        Ok(g) => check_identity(g, scale),
        Err(LieError::Host(GaError::NotUnit {
            context,
            defect,
            tolerance,
        })) => {
            // fs-ga applies its absolute Study bound to the nearly zero
            // output translation. Require that exact refusal independently.
            assert_eq!(context, "SE(3) motor");
            assert_eq!(tolerance, UNIT_TOLERANCE);
            assert_eq!(scale, 2e6);
            let norm = raw.compose(&raw.reverse());
            let observed = norm
                .0
                .0
                .iter()
                .enumerate()
                .map(|(n, &v)| if n == 0 { (v - 1.).abs() } else { v.abs() })
                .fold(0_f64, f64::max);
            assert!(observed > tolerance);
            assert_eq!(defect, observed);
            close(defect, 0., scale);
        }
        Err(err) => panic!("inverse pair {x:?}, cay={cay}: {err:?}"),
    }
}

#[test]
fn s4_retraction_laws() {
    for (w, n, v) in law::samples(seed()) {
        let a = law::exact(w, n, v);
        let b = law::exact(w.map(|x| -x), n, v.map(|x| -x));
        for (i, row) in a.r.iter().enumerate() {
            assert_eq!(
                row.iter().zip(b.p).map(|(x, p)| x * p).sum::<i128>() + a.p[i] * b.d,
                0
            );
            for j in 0..3 {
                assert_eq!(
                    (0..3).map(|k| row[k] * b.r[k][j]).sum::<i128>(),
                    if i == j { a.d * b.d } else { 0 }
                );
            }
        }
    }
    for cay in [true, false] {
        check_identity(maps([0.; 6], cay), 1.);
        for x in boundary() {
            inverse_pair(x, cay);
        }
    }
}

fn step_error<S: fs_ad::Real>(x: [S; 6]) -> f64 {
    let minus = x.map(|v| -v);
    let (q, p) = r::se3_cay(x);
    let mut peak = 0_f64;
    let mut observe = |diff: f64| {
        assert!(diff.is_finite(), "non-finite retraction residual");
        peak = peak.max(diff.abs());
    };
    for (a, b) in r::se3_cay_inv(q, p).into_iter().zip(x) {
        observe(a.value() - b.value());
    }
    for ((a, b), (c, d)) in [
        ((q, p), r::se3_cay(minus)),
        (r::se3_exp(x), r::se3_exp(minus)),
    ] {
        let (rotation, translation) = r::se3_compose(a, b, c, d);
        observe(rotation[0].value() - 1.);
        for v in rotation[1..].iter().chain(&translation) {
            observe(v.value());
        }
    }
    peak
}

#[test]
fn bounded_step_round_trips() {
    let mut state = seed();
    let mut peaks = [0_f64; 2];
    for sample in 0..1_000_000 {
        // ‖w‖ <= sqrt(3)/10, component scale one.
        let x = std::array::from_fn(|j| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let v = f64::from((state >> 32) as i32) / 2147483648.;
            if j < 3 { v / 10. } else { v }
        });
        let double = step_error(x) / f64::EPSILON;
        let single = step_error(x.map(|v| F(v as f32))) / f64::from(f32::EPSILON);
        assert!(
            double <= 64. && single <= 16.,
            "sample {sample} x={x:?} f64={double} f32={single}"
        );
        peaks[0] = peaks[0].max(double);
        peaks[1] = peaks[1].max(single);
    }
    writeln!(
        std::io::stdout(),
        "C05_STEP count=1000000 double={} single={}",
        peaks[0],
        peaks[1]
    )
    .unwrap();
}

#[test]
fn s5_round_trips() {
    for x in boundary() {
        let c = maps(x, true);
        let inv = <Se3 as LieGroup>::cay_inv(c).unwrap().to_array();
        let (q, p) = r::se3_cay(x);
        let (q32, p32) = r::se3_cay(x.map(|v| F(v as f32)));
        let back32 = r::se3_cay_inv(q32, p32);
        for sign in [1., -1.] {
            let back = r::se3_cay_inv(q.map(|v| sign * v), p);
            for i in 0..6 {
                close(inv[i], x[i], size(x));
                close(back[i], x[i], size(x));
                assert!(
                    (f64::from(back32[i].0) - x[i]).abs()
                        <= 16. * f64::from(f32::EPSILON) * size(x)
                );
            }
        }
        let g = maps(x, false);
        let log = <Se3 as LieGroup>::log(g);
        if (x[2] - std::f64::consts::PI).abs() < frob_lie::charts::LOG_CUT_MARGIN_RAD {
            // Both sides are inside the principal cut exclusion margin.
            assert_eq!(log.unwrap_err().refusal_code(), Some("FROB-REF-213"));
            let chart = RotationChart::covering(g.rotation());
            let local = chart.log_pose(g).unwrap();
            let restored = chart
                .restore_pose(<Se3 as LieGroup>::exp(local).unwrap())
                .unwrap();
            check_identity(
                LieGroup::compose(LieGroup::inverse(g).unwrap(), restored).unwrap(),
                size(x),
            );
        } else {
            for (a, b) in log.unwrap().to_array().into_iter().zip(x) {
                close(a, b, size(x));
            }
        }
    }
}

#[test]
fn s6_derivatives() {
    for x in boundary() {
        for cay in [true, false] {
            let matrix = if cay {
                <Se3 as LieGroup>::dcay(twist(x))
            } else {
                <Se3 as LieGroup>::dexp(twist(x))
            }
            .unwrap();
            let (q, _) = if cay { r::se3_cay(x) } else { r::se3_exp(x) };
            let inv = r::quat_conjugate(q).map(Dual64::<6>::constant);
            for i in 0..6 {
                let (_, row) = gradient(x, |z| {
                    let (u, p) = if cay { r::se3_cay(z) } else { r::se3_exp(z) };
                    if i < 3 {
                        r::quat_mul(inv, u)[i + 1] * Dual64::constant(2.)
                    } else {
                        r::so3_rotate(inv, p)[i - 3]
                    }
                });
                for (j, b) in row.into_iter().enumerate() {
                    let a = matrix.m[6 * i + j];
                    close(a, b, if i >= 3 && j < 3 { size(x) } else { 1. });
                    if x == [0.; 6] {
                        assert_eq!(a, if i == j { 1. } else { 0. });
                    }
                }
            }
        }
        // Apply exp(ad_x) to each basis column using iterated brackets.
        let ad = <Se3 as LieGroup>::adjoint(maps(x, false));
        for j in 0..6 {
            let mut term = [0.; 6];
            term[j] = 1.;
            let mut sum = term;
            for k in 1..=44 {
                term = r::se3_bracket(x, term).map(|v| v / f64::from(k));
                for i in 0..6 {
                    sum[i] += term[i];
                }
            }
            for (i, b) in sum.into_iter().enumerate() {
                close(
                    ad.m[6 * i + j],
                    b,
                    if i >= 3 && j < 3 { size(x) } else { 1. },
                );
            }
        }
    }
}

#[test]
fn s7_cayley_angle() {
    // For the planar subgroup tan(theta/2) = sin(theta)/(1+cos(theta)).
    for ([a, _, _], n, _) in law::samples(seed()) {
        let c = law::exact([0, 0, a], n, [0; 3]);
        assert_eq!(n * c.r[1][0], a * (c.d + c.r[0][0]));
        let angle = 2. * a as f64 / n as f64;
        let q = r::so3_cay([0., 0., angle]);
        close(2. * q[3].atan2(q[0]), 2. * (angle / 2.).atan(), 1.);
    }
    let c = law::exact([0, 0, 1], 10, [0; 3]);
    assert_eq!((c.r[0][0], c.r[1][0], c.d), (99, 20, 101));
    assert_eq!(99 * 99 + 20 * 20, 101 * 101);
    let theta = law::planar_angle(frob_core::planted!(frob_lie::planted::CATALOG, "cx-025"));
    close(theta, 2. * 0.1_f64.atan(), 1.);
    let lag = (0.2 - theta) / 0.2;
    assert_eq!((10_000. * lag).round(), 33.);
}

#[test]
fn s8_admission_bound() {
    // Fixed units of 2^-55 span both sides of the exact equality
    // vector. All three squared integer coordinates fit in u128.
    let unit = 1. / (1_u64 << 55) as f64;
    let budget = 5_764_607_523_034_235_u128 << 53;
    let mut fallback = 0;
    for offset in [
        -1_000_000_000_000_i64,
        -4,
        -3,
        -2,
        -1,
        0,
        1,
        2,
        3,
        4,
        1_000_000_000_000,
    ] {
        let xyz = [
            23595_i64 << 26,
            81338_i64 << 26,
            (107374149_i64 << 26) + offset,
        ];
        let exact = xyz
            .map(|v| u128::from(v.unsigned_abs()).pow(2))
            .iter()
            .sum::<u128>();
        assert_eq!(exact == budget, offset == 0);
        let [x, y, z] = xyz.map(|v| v as f64 * unit);
        let sum = (x as f32).powi(2) + (y as f32).powi(2) + (z as f32).powi(2);
        // Three normal products, input rounding and two additions.
        let guarded = if (sum - 0.04).abs() <= 8. * f32::EPSILON * 0.04 {
            fallback += 1;
            exact <= budget
        } else {
            sum < 0.04
        };
        assert_eq!(guarded, exact <= budget);
        assert_eq!(
            cayley_admitted(Vec3::new(x, y, z), 1.).unwrap(),
            guarded,
            "offset={offset}"
        );
    }
    assert_eq!(fallback, 9);
    // h/10 rounds up, so 2*(h/10) fails the stored-bound test.
    for (a, expected) in [(0.25, 2), (0.61, 4), (2., 11)] {
        let input = if frob_core::planted!(frob_lie::planted::CATALOG, "nc-0476") {
            0.2_f64.next_down()
        } else {
            a
        };
        assert_eq!(law::refused_substeps(input), Some(expected), "angle={a}");
    }
    writeln!(
        std::io::stdout(),
        "C05_BOUND code=FROB-REF-212 angle=0.61 count={} fallback={fallback}",
        law::refused_substeps(0.61).unwrap()
    )
    .unwrap();
}

#[test]
fn s9_membership_residual() {
    for (single, name) in [(false, "f64"), (true, "f32")] {
        let m = law::membership(
            single,
            !frob_core::planted!(frob_lie::planted::CATALOG, "nc-0472"),
            seed(),
        )
        .unwrap();
        writeln!(
            std::io::stdout(),
            "C05_{name} steps=10000000 peak={} free={}",
            m.peak_ulp,
            m.free_ratio
        )
        .unwrap();
    }
}

#[test]
fn s10_free_flight() {
    let method = if frob_core::planted!(frob_lie::planted::CATALOG, "nc-0473") {
        Step::WrongSign
    } else if frob_core::planted!(frob_lie::planted::CATALOG, "nc-0474") {
        Step::OffGroup
    } else {
        Step::Cayley
    };
    let s = flight::sweep(method).unwrap();
    assert!(s.momentum <= 1e-12, "momentum {s:?}");
    assert!(
        s.second_order() && s.reverse <= 1e-10 && s.energy_span <= 4e-6,
        "energy, order or reversal {s:?}"
    );
    let f = flight::million_steps().unwrap();
    writeln!(std::io::stdout(),
        "C05_FLIGHT steps=1000000 momentum={} membership={} span={} drift={} limit={} order0={} order1={} reverse={} stage_span={} stage_drift={} stage_limit={}",
        f.max_momentum,f.max_membership,f.energy_span,f.drift,f.drift_limit,s.orders[0],s.orders[1],s.reverse,f.stage_span,f.stage_drift,f.stage_limit).unwrap();
}

#[test]
fn flight_controls_discriminate() {
    let wrong = flight::sweep(Step::WrongSign).unwrap();
    assert!(
        wrong.momentum <= 1e-12
            && wrong.reverse > 1e-10
            && wrong.energy_span > 4e-6
            && !wrong.second_order(),
        "{wrong:?}"
    );
    let additive = flight::sweep(Step::OffGroup).unwrap();
    assert!(additive.momentum > 1e-12, "{additive:?}");
}

#[test]
fn small_angle_polynomials() {
    // Common denominator (28+j)! for the first 15 terms. On 0..=5
    // their magnitudes decrease beyond term 1. At z=4 the first
    // omitted term of the 12-term polynomial is < 2^-56 for all j,
    // at most half the smallest local ulp of these three coefficients.
    let fact = |k: u32| (1..=i128::from(k)).product::<i128>();
    for z in [1_i128, 4, 5] {
        let theta = (z as f64).sqrt();
        let (_, p) = r::se3_exp([0., 0., theta, 1., 0., 0.]);
        let measured = [p[0], p[1] / theta, (1. - p[0]) / z as f64];
        for j in 1..=3 {
            let den = fact(28 + j);
            let term = |k: u32| (-z).pow(k) * (den / fact(2 * k + j));
            let num = (0..=14).map(term).sum::<i128>();
            close(measured[(j - 1) as usize], num as f64 / den as f64, 1.);
            if z == 4 {
                assert!(term(12).abs() * (1_i128 << 56) < den);
                let short = (0..12).map(term).sum::<i128>();
                assert!((short - num).abs() * (1_i128 << 56) < den);
            }
        }
    }
}
