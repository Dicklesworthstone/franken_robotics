//! Differentiate the retractions, not their closed-form Jacobians.
//! Compute q* dq and R^T dp with the frame held fixed at the primal point.

use super::*;
use frob_lie::{Mat6, reference as r};
use fs_ad::Dual64;

#[cfg(feature = "testkit")]
use super::marrow::TestF32;
#[cfg(feature = "testkit")]
use frob_lie::testkit::{Case, Group, LawId, Residual};

#[cfg(feature = "testkit")]
fn single_vector<const N: usize>(a: [TestF32; N], b: [f64; N], unit: bool) -> Residual {
    let scale = if unit {
        1.
    } else {
        a.iter()
            .map(|x| x.0.abs())
            .chain(b.iter().map(|x| x.abs() as f32))
            .fold(0f32, f32::max)
    };
    a.into_iter()
        .zip(b)
        .enumerate()
        .fold(Residual::exact(0, 0), |acc, (component, (u, v))| {
            acc.worst(Residual {
                component,
                ..Residual::single(u.0, v, scale)
            })
        })
}

#[cfg(feature = "testkit")]
fn single_pose(a: ([TestF32; 4], [TestF32; 3]), b: ([f64; 4], [f64; 3])) -> Residual {
    // Permit either representative of a rotation, including w=0.
    let q = if a
        .0
        .iter()
        .zip(b.0)
        .map(|(u, v)| f64::from(u.0) * v)
        .sum::<f64>()
        < 0.
    {
        b.0.map(|v| -v)
    } else {
        b.0
    };
    single_vector(a.0, q, true).worst(single_vector(a.1, b.1, false))
}

/// Run the generic kernels twice on identical binary32 inputs. Each
/// column is a spatial point, the planar subgroup restricts z to zero,
/// and a revolute joint is the z rotation with no translation.
#[cfg(feature = "testkit")]
pub(super) fn single(c: Case) -> super::operations::Verdict {
    let columns = match c.group {
        Group::Extended(n) => n,
        Group::Product => 2,
        Group::DynProduct => 13,
        _ => 1,
    };
    let lower = |x: f64| TestF32(x as f32);
    let widen = |x: TestF32| f64::from(x.0);
    let mut result = Residual::exact(0, 0);
    for i in 0..columns {
        let joint = i > 0 && matches!(c.group, Group::Product | Group::DynProduct);
        let planar = joint || c.group == Group::Se2;
        let offset = if joint { 3 * i } else { 0 };
        let p = |j| {
            let v = c.translation(3 * i + j);
            if joint {
                [0.; 3]
            } else if planar {
                [v.x, v.y, 0.]
            } else {
                [v.x, v.y, v.z]
            }
        };
        let q = |j| -> Result<[f64; 4], LieError> {
            if planar {
                let theta = c.so2(offset + j)?.principal_angle_rad();
                Ok(r::so3_exp([0., 0., theta]))
            } else {
                let q = c.raw_quat(j);
                Ok([q.w, q.x, q.y, q.z])
            }
        };
        if c.law == LawId::Retraction {
            let t = c.twist(offset)?.angular;
            let [u, v, w] = p(0);
            let x = if planar {
                [0., 0., t.z, u, v, w]
            } else {
                [t.x, t.y, t.z, u, v, w]
            };
            let a = x.map(lower);
            result = result.worst(single_pose(r::se3_cay(a), r::se3_cay(a.map(widen))));
        } else {
            let (a, b) = (q(0)?.map(lower), q(1)?.map(lower));
            let (x, y) = (p(0).map(lower), p(1).map(lower));
            let (f, g, u, v) = (a.map(widen), b.map(widen), x.map(widen), y.map(widen));
            result = result
                .worst(single_pose(
                    r::se3_compose(a, x, b, y),
                    r::se3_compose(f, u, g, v),
                ))
                .worst(single_pose(r::se3_inverse(a, x), r::se3_inverse(f, u)))
                .worst(single_vector(
                    r::se3_transform_point(a, x, y),
                    r::se3_transform_point(f, u, v),
                    false,
                ));
        }
    }
    Ok(result)
}

#[cfg(feature = "testkit")]
#[test]
fn generic_single_uses_marrow_fixture() {
    let data = marrow::load_fixture();
    assert!(data.path.is_file());
    assert_eq!(data.records_blake3.len(), 64);
    assert_eq!(data.records.len(), 1000);
    assert_eq!(
        data.records[marrow::EXPECTED_BOUNDARY_COUNT].len(),
        marrow::FIELDS_PER_RECORD
    );
    let mut worst = 0_f64;
    for row in &data.records {
        let q: [TestF32; 4] = core::array::from_fn(|i| TestF32(f64::from_bits(row[i]) as f32));
        let p = [TestF32(1.), TestF32(0.), TestF32(0.)];
        let actual = r::se3_inverse(q, p);
        let expected = r::se3_inverse(q.map(|u| f64::from(u.0)), [1., 0., 0.]);
        worst = worst.max(single_pose(actual, expected).ulp);
    }
    assert!(worst <= 16., "binary32 inverse: {worst} ulp");
}

pub(super) fn body_jacobian(x: Twist, cayley: bool) -> Mat6 {
    let v = x.to_array();
    let input: [Dual64<6>; 6] = core::array::from_fn(|i| Dual64::variable(v[i], i));
    let (q, p) = if cayley {
        r::se3_cay(input)
    } else {
        r::se3_exp(input)
    };
    let inverse = r::quat_conjugate(q.map(|x| x.re)).map(Dual64::<6>::constant);
    let local = r::quat_mul(inverse, q);
    let translation = r::so3_rotate(inverse, p);
    Mat6 {
        m: core::array::from_fn(|i| {
            let (row, j) = (i / 6, i % 6);
            if row < 3 {
                2. * local[row + 1].eps[j]
            } else {
                translation[row - 3].eps[j]
            }
        }),
    }
}

pub(super) fn planar_jacobian(x: Se2Tangent, cayley: bool) -> Mat3 {
    let [vx, vy] = x.linear;
    let m = body_jacobian(
        Twist::new(Vec3::new(0., 0., x.angular), Vec3::new(vx, vy, 0.)),
        cayley,
    );
    let plane = [2, 3, 4];
    Mat3 {
        m: core::array::from_fn(|k| m.m[6 * plane[k / 3] + plane[k % 3]]),
    }
}

#[test]
fn se2_body_differentials_match_duals() {
    for w in [-3.1, -0.5, -1e-11, 0., 1e-9, 0.25, 2., 3., 7.] {
        let x = planar(w);
        for (cayley, actual) in [(false, Se2::dexp(x)), (true, Se2::dcay(x))] {
            let expected = planar_jacobian(x, cayley);
            for (a, b) in actual.unwrap().m.into_iter().zip(expected.m) {
                close(a, b);
            }
        }
    }
}

#[test]
fn extended_column_coupling_matches_all_duals_and_inverse() {
    let angular = Vec3::new(0.25, 1.25, -0.5);
    let x = ExtendedTangent::new(
        angular,
        [Vec3::new(1., -0.125, 0.75), Vec3::new(0.45, -1., 0.3)],
    );
    for (cayley, actual, inverse) in [
        (false, ExtendedPose::dexp(x), ExtendedPose::dexp_inv(x)),
        (true, ExtendedPose::dcay(x), ExtendedPose::dcay_inv(x)),
    ] {
        let actual = actual.unwrap();
        let recovered = inverse.unwrap().apply(actual.apply(x));
        vector(recovered.angular, angular);
        for (i, v) in x.linear.into_iter().enumerate() {
            vector(recovered.linear[i], v);
            let expected = body_jacobian(Twist::new(angular, v), cayley);
            for (op, offset) in [
                (actual.angular, 0),
                (actual.coupling[i], 18),
                (actual.linear, 21),
            ] {
                for (k, value) in op.m.into_iter().enumerate() {
                    close(value, expected.m[offset + 6 * (k / 3) + k % 3]);
                }
            }
        }
    }
}

#[test]
fn extended_full_turn_preserves_transverse_remainders() {
    let tau = std::f64::consts::TAU;
    for w in [tau.next_down(), tau, tau.next_up()] {
        let angular = Vec3::new(0., 0., w);
        let columns = [Vec3::new(33., 0., 0.), Vec3::new(0., -9., 0.)];
        let pose = ExtendedPose::exp(ExtendedTangent::new(angular, columns)).unwrap();
        for (linear, translated) in columns.into_iter().zip(pose.columns()) {
            let host = Se3::exp(Twist::new(angular, linear)).unwrap().translation();
            let expected = host.norm();
            assert!(expected > 0. && expected < 1e-13);
            assert!((*translated - host).norm() <= 8. * f64::EPSILON * expected);
        }
    }
}

#[test]
fn extended_single_column_matches_host_coordinates() {
    for w in [0., 6e-13, 0.01, 1., 3.] {
        let x = Twist::new(Vec3::new(0., w, 0.), Vec3::new(-0.5, 1., 0.75));
        let y = ExtendedTangent::new(x.angular, [x.linear]);
        for (host, ext) in [
            (Se3::exp(x).unwrap(), ExtendedPose::exp(y).unwrap()),
            (Se3::cay(x).unwrap(), ExtendedPose::cay(y).unwrap()),
        ] {
            vector(host.translation(), ext.columns()[0]);
            for (a, b) in host
                .rotation()
                .matrix()
                .m
                .into_iter()
                .zip(ext.rotation().matrix().m)
            {
                close(a, b);
            }
        }
    }
}
