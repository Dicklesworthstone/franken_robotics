//! Reflection parity and angular-sign controls (N13-02, T-16).
use frob_lie::{
    AxisConvention, Frame, Isometry, IsometryError, JointSign, LieAlgebra, Mat3, Parity, Quat, Se3,
    So3, Transform, Twist, TwistIn, Vec3, Wrench, WrenchIn,
};
use fs_rand::StreamKey;
use std::io::{self, Write};

enum Link {}
impl Frame for Link {}
type Pose = Transform<Link, Link>;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}
fn basis() -> [Vec3; 3] {
    [v(1., 0., 0.), v(0., 1., 0.), v(0., 0., 1.)]
}
fn sagittal() -> Isometry {
    Isometry::mirror_through_plane(basis()[1], 0.).unwrap()
}

fn ulp(a: f64, b: f64, floor: f64) -> f64 {
    let scale = a.abs().max(b.abs()).max(floor);
    assert!(a.is_finite() && b.is_finite() && scale.is_finite());
    (a - b).abs() / (scale.next_up() - scale)
}
fn worst<const N: usize>(a: [f64; N], b: [f64; N], scale: f64) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(x, y)| ulp(x, y, scale))
        .fold(0., f64::max)
}
fn xyz(u: Vec3) -> [f64; 3] {
    [u.x, u.y, u.z]
}
fn matrix_law(s: Isometry, r: So3) -> Mat3 {
    // This oracle uses three polar maps only. Reusing the quaternion
    // helper here could propagate exactly the same sign defect twice.
    s.matrix()
        .compose(r.matrix())
        .compose(s.matrix().transpose())
}

#[test]
fn sagittal_mirror_axes() {
    let [x, y, z] = basis();
    let s = sagittal();
    assert_eq!(s.parity(), Parity::Improper);
    assert_eq!(s.axial(y), y);
    assert_eq!(s.axial(x), x.scale(-1.));
    assert_eq!(s.axial(z), z.scale(-1.));
    assert_eq!(s.axial(y.scale(7.)), y.scale(7.));
    assert_eq!(s.twist(Twist::new(z, x)).angular.z, -1.);
    assert_eq!(s.polar(y), y.scale(-1.));
    let [pitch, roll, yaw] = [s.axial(y).y, s.axial(x).x, s.axial(z).z];
    writeln!(
        io::stdout().lock(),
        "sagittal pitch={pitch} roll={roll} yaw={yaw}"
    )
    .unwrap();
}

#[test]
fn coadjoint_spot_check() {
    let [x, y, z] = basis();
    let xi = Twist::new(x, y);
    let eta = Twist::new(y, z);
    let mu = Wrench::new(z, x);
    assert_eq!(xi.bracket(eta), Twist::new(z, y.scale(-1.)));
    assert_eq!(mu.pairing(xi.bracket(eta)), 1.);
    assert_eq!(xi.coad(mu), Wrench::new(y + z, Vec3::default()));
    assert_eq!(xi.coad(mu).pairing(eta), 1.);
}

#[test]
fn free_body_sign_check() {
    let omega = v(1., 1., 0.);
    let pi = v(1., 2., 0.);
    let zero = Vec3::default();
    let rate = Twist::new(omega, zero).coad(Wrench::new(pi, zero)).torque;
    assert_eq!(rate, v(0., 0., -1.));
    assert_eq!(omega.dot(rate), 0.);
    assert_eq!(omega.dot(rate.scale(-1.)), 0.);
    assert_eq!(rate + omega.cross(pi), zero);
    assert_eq!(omega.cross(pi) - rate, v(0., 0., 2.));
}

#[test]
fn wrench_reflection_with_offset() {
    let [x, y, z] = basis();
    let s = Isometry::mirror_through_plane(y, 0.5).unwrap();
    assert_eq!(s.point(y), Vec3::default());
    assert_eq!(s.wrench(Wrench::new(Vec3::default(), z)), Wrench::new(x, z));
    assert_eq!(
        s.twist(Twist::new(z, x)),
        Twist::new(z.scale(-1.), Vec3::default())
    );
}

#[test]
fn pairing_from_point_and_force() {
    let [x, y, z] = basis();
    let xi = Twist::new(z, x);
    for d in [0., 0.5, -2.] {
        let s = Isometry::mirror_through_plane(y, d).unwrap();
        let load = Wrench::new(x.cross(y), y);
        let force = s.polar(y);
        // Even an erroneous T mapping BOTH axial quantities as polar
        // preserves the bilinear pairing. Recover the moment independently.
        let load2 = Wrench::new(s.point(x).cross(force), force);
        assert_eq!(load2.pairing(s.twist(xi)), load.pairing(xi));
        assert_eq!(load2, s.wrench(load));
    }
}

#[test]
fn parity_map_preserves_pairing_and_bracket() {
    let xi = Twist::new(v(1., 2., 3.), v(4., -2., 1.));
    let eta = Twist::new(v(7., -2., 0.), v(2., 3., -1.));
    let w = Wrench::new(v(2., -3., 1.), v(1., 7., -6.));
    for (i, n) in basis().into_iter().chain([v(1., 2., 2.)]).enumerate() {
        let s = Isometry::mirror_through_plane(n, 0.).unwrap();
        let limit = if i == 3 { 64. } else { 0. };
        let pair = ulp(s.wrench(w).pairing(s.twist(xi)), w.pairing(xi), 1.);
        let a = s.twist(xi).bracket(s.twist(eta));
        let b = s.twist(xi.bracket(eta));
        assert!(pair <= limit, "pair {i} {pair}");
        assert!(
            worst(a.to_array(), b.to_array(), 1.) <= limit,
            "bracket {i} {a:?} {b:?}"
        );
    }
}

#[test]
fn mirrored_revolute_polar_form_negates() {
    let [x, _, z] = basis();
    let s = sagittal();
    let hinge = s.mirror_joint(z, AxisConvention::PolarRevolute);
    assert_eq!(hinge.axis, z);
    assert_eq!(hinge.sign, JointSign::Negate);
    assert_eq!(
        hinge.sign.fields_to_negate(),
        ["coordinate", "limits", "encoder_sign", "gear_sign"]
    );
    assert_eq!(hinge.sign.limits([-2., 5.]), [-5., 2.]);
    assert_eq!(hinge.sign.apply(-1.), 1.);
    assert_eq!(hinge.sign.apply(24.), -24.);
    let slide = s.mirror_joint(x, AxisConvention::Prismatic);
    assert_eq!(slide.axis, s.polar(x));
    assert_eq!(slide.sign, JointSign::Keep);
    let screw = Twist::new(z, x + z.scale(0.25));
    let (image, keep) = s.mirror_screw(screw, AxisConvention::Axial);
    assert_eq!(keep, JointSign::Keep);
    assert_eq!(image.angular.dot(image.linear), -0.25);
    assert_eq!(
        s.mirror_screw(screw, AxisConvention::PolarRevolute),
        (image.scale(-1.), JointSign::Negate)
    );
}

#[test]
fn proper_isometry_matches_typed_maps() {
    let mut poses = vec![
        Se3::identity(),
        Se3::exp(Twist::new(v(0.2, 0.3, -0.4), v(0.4, 1.1, -0.2))).unwrap(),
    ];
    for axis in basis() {
        let r = So3::try_from_quat(Quat::from_axis_angle(axis, std::f64::consts::PI)).unwrap();
        poses.push(Se3::from_parts(r, v(-7., 2., 6.)).unwrap());
    }
    let xi = Twist::new(v(1., -2., 3.), v(-4., 1., 0.));
    let w = Wrench::new(xi.linear, xi.angular);
    for pose in poses {
        let g = Pose::new(pose);
        let s = Isometry::from_transform(g);
        let back: Pose = s.try_transform().unwrap();
        assert!(
            worst(
                back.raw().rotation().matrix().m,
                pose.rotation().matrix().m,
                1.
            ) <= 4.
        );
        assert!(worst(xyz(back.raw().translation()), xyz(pose.translation()), 1.) <= 4.);
        assert_eq!(
            s.twist(xi).to_array().map(f64::to_bits),
            g.twist_map()
                .apply(TwistIn::new(xi))
                .raw()
                .to_array()
                .map(f64::to_bits)
        );
        assert_eq!(
            s.wrench(w).to_array().map(f64::to_bits),
            g.wrench_pushforward()
                .apply(WrenchIn::new(w))
                .raw()
                .to_array()
                .map(f64::to_bits)
        );
    }
}

#[test]
fn improper_not_a_transform() {
    let s = sagittal();
    assert!(matches!(
        s.try_transform::<Link, Link>(),
        Err(IsometryError::Improper)
    ));
    let t = Isometry::mirror_through_plane(basis()[0], 0.5).unwrap();
    let proper = s.compose(t).unwrap();
    assert_eq!(proper.parity(), Parity::Proper);
    let p: Pose = proper.try_transform().unwrap();
    assert_eq!(p.raw().rotation().matrix(), proper.matrix());
    assert_eq!(s.inverse().unwrap(), s);
    let a = v(5., -9., -2.);
    assert_eq!(proper.point(a), s.point(t.point(a)));
    assert_eq!(proper.inverse().unwrap().point(proper.point(a)), a);
}

#[test]
fn signed_axes_checked_without_float_rounding() {
    let mut count = [0; 2];
    for perm in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        for mask in 0..8 {
            let mut rows = [[0i8; 3]; 3];
            for (i, row) in rows.iter_mut().enumerate() {
                row[perm[i]] = if mask & (1 << i) == 0 { 1 } else { -1 };
            }
            let s = Isometry::from_signed_axes(rows).unwrap();
            count[usize::from(s.parity() == Parity::Improper)] += 1;
            let [x, y, _] = basis();
            assert_eq!(s.polar(x).cross(s.polar(y)), s.axial(x.cross(y)));
            let input = [i64::MAX, -(1 << 55) + 3, -17];
            let expected = core::array::from_fn(|i| input[perm[i]] * i64::from(rows[i][perm[i]]));
            assert_eq!(s.polar_exact(input), Some(expected));
            assert_eq!(
                s.axial_exact(input),
                Some(expected.map(|q| q * i64::from(s.parity().sign())))
            );
        }
    }
    assert_eq!(count, [24, 24]);
    let s = sagittal();
    assert_eq!(s.polar_exact([1, i64::MIN, 3]), None);
    assert_eq!(s.axial_exact([1, i64::MIN, 3]), Some([-1, i64::MIN, -3]));
    assert_eq!(s.axial_exact([i64::MIN, 2, 3]), None);
    let oblique = Isometry::mirror_through_plane(v(1., 2., 2.), 0.).unwrap();
    assert_eq!(oblique.polar_exact([0; 3]), None);
    assert_eq!(oblique.axial_exact([0; 3]), None);
    for bad in [
        [[0; 3]; 3],
        [[1, 0, 0], [1, 0, 0], [0, 0, 1]],
        [[1, 1, 0], [0, 0, 0], [0, 0, 1]],
        [[1, 0, 0], [0, -128, 0], [0, 0, 1]],
    ] {
        assert_eq!(
            Isometry::from_signed_axes(bad),
            Err(IsometryError::NotSignedAxes)
        );
    }
}

#[test]
fn checked_orthogonal_boundaries() {
    let zero = Vec3::default();
    let check = |p, t| Isometry::from_orthogonal(p, t, Parity::Proper);
    let mut p = Mat3::identity();
    assert_eq!(check(p, zero).unwrap().parity(), Parity::Proper);
    assert_eq!(
        check(sagittal().matrix(), zero),
        Err(IsometryError::WrongParity)
    );
    assert_eq!(check(p, v(0., f64::NAN, 0.)), Err(IsometryError::NonFinite));
    p.m[1] = 4. * f64::EPSILON;
    assert!(check(p, zero).is_ok());
    p.m[1] = p.m[1].next_up();
    assert_eq!(check(p, zero), Err(IsometryError::NotOrthogonal));
    p.m[1] = f64::MAX;
    assert_eq!(check(p, zero), Err(IsometryError::NotOrthogonal));
    p.m[1] = f64::NAN;
    assert_eq!(check(p, zero), Err(IsometryError::NonFinite));
    assert_eq!(
        Isometry::mirror_through_plane(zero, 1.),
        Err(IsometryError::ZeroNormal)
    );
    for k in [1., -1., f64::from_bits(1), f64::MAX / 4.] {
        let s = Isometry::mirror_through_plane(v(0., k, 0.), k).unwrap();
        assert_eq!(s.point(v(3., 1., 5.)), v(3., 1., 5.));
        assert_eq!(s.point(zero), v(0., 2., 0.));
    }
}

fn random(seed: u64, tile: u32) -> (Vec3, Vec3, Vec3, Vec3, Vec3, Vec3) {
    let mut rng = StreamKey {
        seed,
        kernel: u32::from_le_bytes(*b"MIRR"),
        tile,
    }
    .stream();
    let mut coord = || 2. * rng.next_f64() - 1.;
    let mut vec = || v(coord(), coord(), coord());
    (vec(), vec(), vec(), vec(), vec(), vec())
}

fn law_seed() -> u64 {
    std::env::var("FROB_TEST_SEED").map_or(0, |s| s.parse().unwrap())
}

#[test]
fn mirrored_revolute_keeps_coordinate() {
    let seed = law_seed();
    let mut peak = 0_f64;
    for i in 0..10_000 {
        let (n, a, b, origin, _, _) = random(seed, i);
        let axis = a.scale(1. / a.norm());
        let theta = b.x * std::f64::consts::PI;
        let s = Isometry::mirror_through_plane(n, b.y * n.norm()).unwrap();
        let rot = |u, q| So3::try_from_quat(Quat::from_axis_angle(u, q)).unwrap();
        let r = rot(axis, theta);
        let expected = matrix_law(s, r);
        let hinge = s.mirror_joint(axis, AxisConvention::Axial);
        assert_eq!(hinge.sign, JointSign::Keep);
        let polar = s.mirror_joint(axis, AxisConvention::PolarRevolute);
        assert_eq!(polar.sign, JointSign::Negate);
        // Hinge rotates about an arbitrary fixed point, not only the origin.
        let g = Pose::new(Se3::from_parts(r, origin - r.matrix().apply(origin)).unwrap());
        let conjugate = s.conjugate(g).unwrap().raw();
        let image_origin = s.point(origin);
        let offset = image_origin - expected.apply(image_origin);
        peak = peak.max(worst(xyz(conjugate.translation()), xyz(offset), 4.));
        for got in [
            rot(hinge.axis, theta),
            rot(polar.axis, polar.sign.apply(theta)),
            conjugate.rotation(),
        ] {
            peak = peak.max(worst(got.matrix().m, expected.m, 1.));
        }
        assert!(
            peak <= 64.,
            "seed={seed} i={i} peak={peak} {s:?} {axis:?} {theta:?}"
        );
    }
    writeln!(
        io::stdout().lock(),
        "reflection_law id=joint cases=10000 seed={seed} worst_ulp={peak} tol=64"
    )
    .unwrap();
}

#[test]
fn quaternion_image() {
    let s = Isometry::mirror_through_plane(v(1., 2., 2.), -0.5).unwrap();
    let q = Quat::from_axis_angle(v(0., 0.6, 0.8), 1.31);
    for sign in [1., -1.] {
        let q = Quat {
            w: q.w * sign,
            x: q.x * sign,
            y: q.y * sign,
            z: q.z * sign,
        };
        let mapped = s.quaternion(q);
        assert_eq!(mapped.w.to_bits(), q.w.to_bits());
        let r = So3::try_from_quat(q).unwrap();
        let actual = So3::try_from_quat(mapped).unwrap().matrix();
        assert!(worst(matrix_law(s, r).m, actual.m, 1.) <= 8.);
    }
    let inertia = Mat3 {
        m: [2., 0.25, 0., 0.25, 1., 0., 0., 0., 3.],
    };
    let moment = v(0.1, -0.7, 0.2);
    let image = s.rotational_inertia(inertia);
    assert!(
        worst(
            xyz(image.apply(s.axial(moment))),
            xyz(s.axial(inertia.apply(moment))),
            1.
        ) <= 8.
    );
}

fn positive_definite(j: [[f64; 4]; 4]) {
    let mut l = [[0.; 4]; 4];
    for r in 0..4 {
        for c in 0..=r {
            assert_eq!(j[r][c], j[c][r]);
            let d = j[r][c] - (0..c).map(|k| l[r][k] * l[c][k]).sum::<f64>();
            if r == c {
                assert!(d > 0.);
                l[r][c] = fs_math::det::sqrt(d);
            } else {
                l[r][c] = d / l[c][c];
            }
        }
    }
}

#[test]
fn mirror_twice_identity() {
    let j = [
        [4., 1., 1., 1.],
        [1., 3., 0.5, 1.],
        [1., 0.5, 2., 0.25],
        [1., 1., 0.25, 2.],
    ];
    positive_definite(j);
    let xi = Twist::new(v(0.5, 1., -0.5), v(1., 0., -2.));
    let w = Wrench::new(xi.linear, xi.angular);
    for n in basis().into_iter().chain([v(1., 2., 2.)]) {
        let s = Isometry::mirror_through_plane(n, 0.5).unwrap();
        let image = s.pseudo_inertia(j);
        positive_definite(image);
        assert_eq!(image[3][3], j[3][3]);
        let expected = s.polar(v(1., 1., 0.25)) + s.translation().scale(2.);
        assert!(worst(xyz(expected), [image[0][3], image[1][3], image[2][3]], 1.) <= 4.);
        let back = s.pseudo_inertia(image);
        for (a, b) in back.into_iter().zip(j) {
            assert!(worst(a, b, 1.) <= 4., "{a:?} {b:?}");
        }
        assert!(worst(s.twist(s.twist(xi)).to_array(), xi.to_array(), 1.) <= 4.);
        assert!(worst(s.wrench(s.wrench(w)).to_array(), w.to_array(), 1.) <= 4.);
    }
}
#[test]
fn no_unbounded_drift_or_spurious_offset_overflow() {
    // A rounded near-unit matrix is admissible at input. Squaring amplifies
    // this defect even though each input was independently admissible.
    let mut p = Mat3::identity();
    p.m[0] = 1_f64.next_up();
    let s = Isometry::from_orthogonal(p, Vec3::default(), Parity::Proper).unwrap();
    let squared = s.compose(s).unwrap();
    assert_eq!(squared.compose(squared), Err(IsometryError::NotOrthogonal));
    let normal = v(0.75, 0.75, 0.75);
    let t = Isometry::mirror_through_plane(normal, f64::MAX)
        .unwrap()
        .translation();
    assert!(worst(xyz(t), [(8. / 9.) * f64::MAX; 3], 1.) <= 2.);
    let tiny = f64::from_bits(1);
    let t = Isometry::mirror_through_plane(v(1.5, 0., 0.), tiny)
        .unwrap()
        .translation();
    assert_eq!(t.x, tiny);
    assert_eq!(
        Isometry::mirror_through_plane(basis()[0], f64::MAX),
        Err(IsometryError::NonFinite)
    );
}

fn max_abs<const N: usize>(values: [f64; N]) -> f64 {
    values.into_iter().map(f64::abs).fold(0., f64::max)
}

fn vector_error<const N: usize>(lhs: [f64; N], rhs: [f64; N]) -> f64 {
    worst(lhs, rhs, max_abs(lhs).max(max_abs(rhs)))
}

fn power_error(w: Wrench, x: Twist, u: Wrench, y: Twist) -> f64 {
    // The six pair products can nearly cancel. Use their infinity norm
    // in the two charts, as for the other vector contractions.
    let scale = |a: Wrench, b: Twist| {
        a.to_array()
            .into_iter()
            .zip(b.to_array())
            .map(|(f, v)| (f * v).abs())
            .fold(0., f64::max)
    };
    ulp(w.pairing(x), u.pairing(y), scale(w, x).max(scale(u, y)))
}

#[test]
fn reflections_law() {
    let n = std::env::var("MARROW_LAW_CASES").map_or(1_000_000, |s| s.parse::<u32>().unwrap());
    assert!((6..=1_000_000).contains(&n));
    let seed = law_seed();
    let names = [
        "motion_twice",
        "load_twice",
        "inertia_twice",
        "pairing",
        "bracket",
        "proper",
        "joint_axis",
    ];
    let mut peaks = [(0_f64, 0_u32); 7];
    for i in 0..n {
        let (normal, a, b, c, d, e) = random(seed, i);
        let normal = match i {
            0..=2 => basis()[i as usize],
            3 => v(1., 2., 2.),
            4 => v(1., 1., 0.),
            5 => v(-1., 0., -1.),
            _ => normal,
        };
        let offset = if i < 3 { 0. } else { 0.5 * e.z * normal.norm() };
        let s = Isometry::mirror_through_plane(normal, offset).unwrap();
        let x = Twist::new(a, b);
        let y = Twist::new(c, d);
        let w = Wrench::new(e, normal);
        let mx = s.twist(x);
        let mw = s.wrench(w);
        let mut check = |k: usize, error: f64, lhs: [f64; 6], rhs: [f64; 6]| {
            assert!(
                error <= 64.,
                "{} seed={seed} i={i} ulp={error} matrix={:x?} t={:x?} x={:x?} y={:x?} w={:x?} lhs={:x?} rhs={:x?}",
                names[k],
                s.matrix().m.map(f64::to_bits),
                xyz(s.translation()).map(f64::to_bits),
                x.to_array().map(f64::to_bits),
                y.to_array().map(f64::to_bits),
                w.to_array().map(f64::to_bits),
                lhs.map(f64::to_bits),
                rhs.map(f64::to_bits)
            );
            if error > peaks[k].0 {
                peaks[k] = (error, i);
            }
        };
        let twice = s.twist(mx).to_array();
        check(0, vector_error(twice, x.to_array()), twice, x.to_array());
        let twice = s.wrench(mw).to_array();
        check(1, vector_error(twice, w.to_array()), twice, w.to_array());
        // Homogeneous second moment with strictly positive central
        // covariance. Include translation, off-diagonal entries and mass.
        let z = [d.x, d.y, d.z, 1.];
        let j: [[f64; 4]; 4] = core::array::from_fn(|r| {
            core::array::from_fn(|c| {
                z[r] * z[c] + if r == c && r < 3 { 1. + a.x.abs() } else { 0. }
            })
        });
        let image = s.pseudo_inertia(j);
        assert_eq!(image[3][3], j[3][3]);
        let back = s.pseudo_inertia(image);
        let scale = j.into_iter().chain(back).map(max_abs).fold(0., f64::max);
        for (one, two) in back.into_iter().zip(j) {
            let row = |[x, y, z, w]: [f64; 4]| [x, y, z, w, 0., 0.];
            check(2, worst(one, two, scale), row(one), row(two));
        }
        let axis = a.scale(1. / a.norm());
        let angle = b.z * std::f64::consts::PI;
        let rotation = So3::try_from_quat(Quat::from_axis_angle(axis, angle)).unwrap();
        let g = Pose::new(Se3::from_parts(rotation, e).unwrap());
        let proper = Isometry::from_transform(g);
        for iso in [s, proper] {
            let im = iso.twist(x);
            let du = iso.wrench(w);
            check(
                3,
                power_error(w, x, du, im),
                [du.pairing(im); 6],
                [w.pairing(x); 6],
            );
            let left = iso.twist(x.bracket(y)).to_array();
            let right = im.bracket(iso.twist(y)).to_array();
            check(4, vector_error(left, right), left, right);
        }
        let twist = g.twist_map().apply(TwistIn::new(x)).raw();
        let load = g.wrench_pushforward().apply(WrenchIn::new(w)).raw();
        let same = |u: [f64; 6], v: [f64; 6]| {
            if u.map(f64::to_bits) == v.map(f64::to_bits) {
                0.
            } else {
                f64::INFINITY
            }
        };
        let lhs = proper.twist(x).to_array();
        let rhs = proper.wrench(w).to_array();
        check(5, same(lhs, twist.to_array()), lhs, twist.to_array());
        check(5, same(rhs, load.to_array()), rhs, load.to_array());
        let joint = s.mirror_joint(axis, AxisConvention::Axial);
        assert_eq!(joint.sign, JointSign::Keep);
        // Compare the *operator* on every axis, including cases in which
        // the input direction is parallel to the hinge. Its derivative
        // at the origin must be the axial image as well.
        let actual = So3::try_from_quat(Quat::from_axis_angle(joint.axis, angle))
            .unwrap()
            .matrix();
        let expected = matrix_law(s, rotation);
        for unit in basis() {
            let u = s.polar(axis.cross(unit));
            let v = joint.axis.cross(s.polar(unit));
            let left = Twist::new(actual.apply(unit), u).to_array();
            let right = Twist::new(expected.apply(unit), v).to_array();
            check(6, worst(left, right, 1.), left, right);
        }
    }
    for (law, (peak, i)) in names.into_iter().zip(peaks) {
        writeln!(io::stdout().lock(),"reflection_law id={law} cases={n} boundary=6 seed={seed} worst_ulp={peak} worst_case={i} tol=64").unwrap();
    }
}
