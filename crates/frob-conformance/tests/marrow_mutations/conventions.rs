//! Real operations for the M1–M6 fixtures. A control substitutes one
//! entry of Ops for all witnesses. No fixture inspects a mutation ID.

use super::Cell;
use frob_lie::{
    Frame, Isometry, Quat, ScrewJacobian, Se3, Se3Ops, So3, So3Tangent, Transform, Twist, TwistIn,
    Vec3, Wrench, WrenchIn,
    testkit::{Case, Group, LawId, LawSpec, Ops, Scalar},
};

enum Base {}
enum Tool {}
impl Frame for Base {}
impl Frame for Tool {}

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}
fn xyz(x: Vec3) -> [f64; 3] {
    [x.x, x.y, x.z]
}
fn translation(t: Vec3) -> Se3 {
    Se3::from_parts(So3::identity(), t).unwrap()
}
fn mirror() -> Isometry {
    Isometry::from_signed_axes([[1, 0, 0], [0, -1, 0], [0, 0, 1]]).unwrap()
}

// Discover the action on the actual 4 x 3 fixture. Independently transport
// every revolute axis, project it onto its destination joint, and check all
// three tensor maps. The two reflections reverse every one of these signs
// under M4, while the two proper rotations are unaffected.
fn quadruped_signs(ops: Ops) -> Cell {
    use frob_algebra::group::context::{Anchor, Direction};
    let design = frob_control::symmetry::fixtures::leg_design("quad-sym").unwrap();
    let body = design.mechanical();
    let sites = &body.layout().sites;
    let hips = [
        [310000, 160000, 0],
        [310000, -160000, 0],
        [-310000, 160000, 0],
        [-310000, -160000, 0],
    ];
    assert_eq!(sites.len(), hips.len());
    assert!(sites.iter().all(|s| s.joints.len() == 3));
    assert_eq!(design.elements().elements(), &[0, 1, 2, 3]);
    let axis = |d: Direction| {
        let mut components = [0.; 3];
        components[d.axis] = f64::from(d.sign);
        let [x, y, z] = components;
        Vec3::new(x, y, z)
    };
    let mut expected = Vec::with_capacity(48);
    let mut observed = Vec::with_capacity(48);
    for (g, [x, y]) in [[1, 1], [1, -1], [-1, 1], [-1, -1]].into_iter().enumerate() {
        let map = Isometry::from_signed_axes([[x, 0, 0], [0, y, 0], [0, 0, 1]]).unwrap();
        let (joints, motors) = body.coordinate_images(g).unwrap();
        let (sensors, commands) = design.channels(g).unwrap();
        assert_eq!(joints, motors);
        assert_eq!(commands, motors);
        assert_eq!(joints.perm.len(), 12);
        for (i, &j) in joints.perm.iter().enumerate() {
            let src = &sites[i / 3];
            let dst = &sites[j / 3];
            let hip = hips[i / 3];
            assert_eq!(src.at, Anchor::Grid(hip));
            assert_eq!(dst.at, Anchor::Grid(map.polar_exact(hip).unwrap()));
            assert_eq!(j % 3, i % 3);
            for offset in [0, 12] {
                assert_eq!(sensors.perm[i + offset], j + offset);
                assert_eq!(sensors.signs[i + offset], joints.signs[i]);
            }
            let mapped = (ops.axis)(map, axis(src.joints[i % 3].axis));
            expected.push(f64::from(joints.signs[i]));
            observed.push(mapped.dot(axis(dst.joints[j % 3].axis)));
        }
    }
    Cell::exact("quadruped_signs", expected, observed).source("joint-discovery")
}

pub(super) fn cells(ops: Ops) -> Vec<Cell> {
    let mut out = Vec::new();
    let z = Vec3::default();
    let ex = v(1., 0., 0.);
    let ey = v(0., 1., 0.);
    let ez = v(0., 0., 1.);

    // M1. Inertia diag(1,2,3), body angular velocity (1,1,0).
    let omega = v(1., 1., 0.);
    let body = Twist::new(omega, z);
    let pi = v(1., 2., 0.);
    let angular = Wrench::new(pi, z);
    let rate = (ops.coad)(body, angular);
    out.push(Cell::exact(
        "free_body_rate",
        [0., 0., -1.],
        xyz(rate.torque),
    ));
    let eta = Twist::new(ez, z);
    out.push(
        Cell::exact(
            "coad_pair",
            angular.pairing(body.bracket(eta)),
            rate.pairing(eta),
        )
        .source("dual-pairing"),
    );
    out.push(
        Cell::exact("spatial_rate", [0.; 3], xyz(omega.cross(pi) + rate.torque))
            .source("momentum-derivative"),
    );
    let dv = (ops.coad)(Twist::new(ey, z), Wrench::new(z, ez)).force;
    out.push(
        Cell::exact("world_velocity", [0.; 3], xyz(ey.cross(ez) + dv))
            .source("velocity-derivative"),
    );
    out.push(Cell::exact("energy_blind", 0., omega.dot(rate.torque)).blind());

    // M2. The group coadjoint and the inverse transpose are tested at a
    // nonzero moment arm. The fs-ga oracle uses the underlying host motor.
    let g = translation(ex);
    let f = Wrench::new(z, ez);
    let x = Twist::new(ey, z);
    let pushed = (ops.coadjoint)(g, f);
    out.push(
        Cell::exact(
            "coadjoint_host",
            f.transform_by(&g).to_array().map(f64::to_bits),
            pushed.to_array().map(f64::to_bits),
        )
        .source("fs-ga"),
    );
    out.push(Cell::exact(
        "coadjoint_hand",
        [0., -1., 0.],
        xyz(pushed.torque),
    ));
    out.push(
        Cell::exact(
            "coadjoint_power",
            f.pairing(x),
            pushed.pairing(g.adjoint_twist(x)),
        )
        .source("dual-pairing"),
    );
    out.push(
        Cell::exact(
            "inverse_transpose",
            f.to_array(),
            g.adjoint().transpose().apply_wrench(pushed).to_array(),
        )
        .source("matrix-inverse"),
    );

    // M3 and M5. Load changing frame at the tool and the two revolute
    // screws are independent sites: either wrong map destroys virtual work.
    let screws = ScrewJacobian::<Base>::new(vec![
        TwistIn::new((ops.twist)(ez, z)),
        TwistIn::new((ops.twist)(ez, v(0., -0.4, 0.))),
    ])
    .unwrap();
    let tool = translation(v(0.4, 0.3, 0.));
    let load = (ops.move_load)(tool, Wrench::new(z, ex.scale(10.))).unwrap();
    let forces = screws.transpose_apply(WrenchIn::new(load)).unwrap();
    out.push(Cell::exact(
        "two_link",
        vec![-3., -3.],
        forces.as_slice().to_vec(),
    ));
    out.push(
        Cell::near(
            "two_link_power",
            -0.3,
            forces.power(&[0.2, -0.1]).unwrap().value(),
            4. * f64::EPSILON,
        )
        .source("virtual-work"),
    );
    let change = Transform::<Base, Tool>::new(g);
    let moved = (ops.move_load)(g, f).unwrap();
    let motion = change.twist_map().apply(TwistIn::new(x)).raw();
    out.push(
        Cell::exact("frame_power", f.pairing(x), moved.pairing(motion)).source("typed-pairing"),
    );
    let back = change
        .wrench_pullback()
        .apply(WrenchIn::new(moved))
        .unwrap()
        .raw();
    out.push(
        Cell::exact("frame_inverse", f.to_array(), back.to_array()).source("frame-round-trip"),
    );

    // M4. Only the mirrored revolute axis is planted. Reflecting both
    // primal and dual incorrectly would hide this defect in the pairing.
    let s = mirror();
    let axis = (ops.axis)(s, ez);
    out.push(Cell::exact("sagittal_yaw", [0., 0., -1.], xyz(axis)));
    out.push(quadruped_signs(ops));
    let quarter =
        |a: Vec3| So3::exp(So3Tangent::new(a.scale(std::f64::consts::FRAC_PI_2))).unwrap();
    let conjugated = s.polar(quarter(ez).rotate(ex).unwrap());
    let turned = quarter(axis).rotate(s.polar(ex)).unwrap();
    out.push(
        Cell::near(
            "mirrored_revolute",
            conjugated.y,
            turned.y,
            16. * f64::EPSILON,
        )
        .source("group-conjugacy"),
    );
    let torque = Wrench::new(ez, z);
    out.push(
        Cell::exact(
            "mirror_power",
            torque.pairing(eta),
            s.wrench(torque).pairing(Twist::new(axis, z)),
        )
        .source("axial-duality"),
    );

    // M5. These components are deliberately ordered to give 31 W.
    let pair = Wrench::new(ez.scale(2.), ex.scale(3.));
    let original = Twist::new(ez.scale(5.), ex.scale(7.));
    let q = (ops.twist)(original.angular, original.linear);
    out.push(
        Cell::exact(
            "twist_host",
            original.to_array().map(f64::to_bits),
            q.to_array().map(f64::to_bits),
        )
        .source("fs-ga"),
    );
    out.push(Cell::exact("watts31", 31., pair.pairing(q)));
    let x_host = Twist::new(ex, z);
    let y_host = Twist::new(ey, z);
    let encoded = (ops.twist)(ex, z);
    out.push(
        Cell::exact(
            "twist_bracket",
            x_host.bracket(y_host).to_array(),
            (ops.bracket)(encoded, (ops.twist)(ey, z)).to_array(),
        )
        .source("generator-commutator"),
    );

    // M6. Independent BCH and adjoint-series witnesses, including one
    // genuinely blind membership-in-a-subalgebra check.
    let bracket = (ops.bracket)(x_host, y_host);
    out.push(
        Cell::exact(
            "bracket_host",
            x_host.bracket(y_host).to_array().map(f64::to_bits),
            bracket.to_array().map(f64::to_bits),
        )
        .source("fs-ga"),
    );
    let h = 1. / 1024.;
    let product = So3::exp(So3Tangent::new(ex.scale(h)))
        .unwrap()
        .compose(So3::exp(So3Tangent::new(ey.scale(h))).unwrap())
        .unwrap();
    let observed = 0.5 * h * h * bracket.angular.z;
    out.push(
        Cell::near(
            "bch_mixed",
            product.log().angular.z,
            observed,
            h * h * h * h,
        )
        .source("ordered-exponential"),
    );
    let u = Twist::new(ex.scale(0.25), z);
    let target = Se3::exp(u).unwrap().adjoint_twist(y_host);
    let mut series = y_host;
    for i in (1..=16).rev() {
        let term = (ops.bracket)(u, series);
        series = Twist::new(y_host.angular + term.angular.scale(1. / f64::from(i)), z);
    }
    out.push(
        Cell::near(
            "adjoint_series",
            target.angular.z,
            series.angular.z,
            32. * f64::EPSILON,
        )
        .source("adjoint-series"),
    );
    out.push(
        Cell::exact(
            "closure_blind",
            ([0.; 3], 1.),
            (xyz(bracket.linear), bracket.angular.norm()),
        )
        .blind(),
    );
    out
}

// The random family uses small exactly representable translations and
// signed-permutation rotations. Its power identities have zero rounding
// allowance. Every case is visited, even after the first discrepancy.
pub(super) fn random(ops: Ops, seed: u64, count: u32) -> Vec<Cell> {
    let mut spec = LawSpec::new(LawId::Pairing, Group::Se3, Scalar::F64);
    spec.seed = seed;
    spec.ops = ops;
    let mut misses = [0_u32; 6];
    let mut first = [None; 6];
    let mirror = mirror();
    for i in 0..count {
        let mut stream = Case::at(spec, i).stream(0, 50);
        let mut draw = || {
            v(
                (7. * stream.next_f64()).floor() - 3.,
                (7. * stream.next_f64()).floor() - 3.,
                (7. * stream.next_f64()).floor() - 3.,
            )
        };
        let a = Twist::new(draw(), draw());
        let b = Twist::new(draw(), draw());
        let f = Wrench::new(draw(), draw());
        let q = Quat {
            w: 0.5,
            x: 0.5,
            y: if i % 2 == 0 { 0.5 } else { -0.5 },
            z: 0.5,
        };
        let g = Se3::from_parts(So3::try_from_quat(q).unwrap(), draw()).unwrap();
        let moved = g.adjoint_twist(a);
        let reference = f.pairing(a);
        let reflected = Twist::new((ops.axis)(mirror, a.angular), mirror.polar(a.linear));
        let checks = [
            (f.pairing(a.bracket(b)), (ops.coad)(a, f).pairing(b)),
            (reference, (ops.coadjoint)(g, f).pairing(moved)),
            (reference, (ops.move_load)(g, f).unwrap().pairing(moved)),
            (reference, mirror.wrench(f).pairing(reflected)),
            (reference, f.pairing((ops.twist)(a.angular, a.linear))),
            (f.pairing(a.bracket(b)), f.pairing((ops.bracket)(a, b))),
        ];
        for (j, (expect, observed)) in checks.into_iter().enumerate() {
            if expect != observed {
                misses[j] += 1;
                first[j].get_or_insert((i, expect, observed));
            }
        }
    }
    [
        "random_coad",
        "random_coadjoint",
        "random_transport",
        "random_mirror",
        "random_twist",
        "random_bracket",
    ]
    .into_iter()
    .enumerate()
    .map(|(i, name)| {
        Cell::exact(name, 0_u32, misses[i])
            .source("integer-power")
            .random(count, first[i])
    })
    .collect()
}
