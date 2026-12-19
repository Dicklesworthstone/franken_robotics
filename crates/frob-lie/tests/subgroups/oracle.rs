//! Body derivative from a dual-number product of homogeneous transforms.
//! The inverse of the primal product is held constant. At the identity,
//! twice the vector part of the quaternion derivative is the angular rate.
use super::*;
use frob_lie::reference;
use fs_ad::Dual;

pub fn derivative(map: &JointMap, q: &[f64]) -> Vec<[f64; 6]> {
    type D = Dual<f64, 6>;
    assert_eq!(map.generators().len(), q.len());
    let mut rotation = [1., 0., 0., 0.].map(D::constant);
    let mut position = [D::constant(0.); 3];
    for (i, axis) in map.generators().enumerate() {
        let x = D::variable(q[i], i);
        let screw = axis.to_array().map(|a| x * D::constant(a));
        let (r, p) = reference::se3_exp(screw);
        (rotation, position) = reference::se3_compose(rotation, position, r, p);
    }
    let (r, p) = reference::se3_inverse(rotation.map(|v| v.re), position.map(|v| v.re));
    let (body, linear) =
        reference::se3_compose(r.map(D::constant), p.map(D::constant), rotation, position);
    (0..q.len())
        .map(|i| {
            std::array::from_fn(|k| {
                if k < 3 {
                    2. * body[k + 1].eps[i]
                } else {
                    linear[k - 3].eps[i]
                }
            })
        })
        .collect()
}

// All twelve canonical bases have mutually orthogonal generator columns,
// including the signed axial translation of a nonzero-pitch screw.
pub fn project(map: &JointMap, x: [f64; 6]) -> [f64; 6] {
    let mut result = [0.; 6];
    for column in map.generators() {
        let s = column.to_array();
        let dot = |a: [f64; 6]| a.iter().zip(s).map(|(a, b)| a * b).sum::<f64>();
        let c = dot(x) / dot(s);
        for (y, k) in result.iter_mut().zip(s) {
            *y += c * k;
        }
    }
    result
}
