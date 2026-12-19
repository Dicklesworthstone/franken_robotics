//! Three independent bracket-sign witnesses, with the same truncated
//! matrix product as the geometry suite for the T-20 rational identity.
use super::Cell;
use frob_lie::{
    LieGroup, Se2, Se2Tangent, So3, So3Tangent, Vec3,
    connection::{ConnectionAlgebra, curvature_form_with_ops},
    testkit::Ops,
};

#[path = "../../../frob-lie/tests/curvature/exact.rs"]
mod exact;

pub(super) const AREA: f64 = 1. / 1_048_576.;

pub(super) fn cells(ops: Ops) -> [Cell; 3] {
    let x = So3Tangent::new(Vec3::new(1., 0., 0.));
    let y = So3Tangent::new(Vec3::new(0., 1., 0.));
    let z = So3Tangent::new(Vec3::default());
    let k = curvature_form_with_ops(x, y, z, z, ops);
    let rotation = So3::exp(k.scaled(-AREA)).unwrap().log().angular.z;
    let w = Se2Tangent::new(1., [0., 0.]);
    let v = Se2Tangent::new(0., [1., 0.]);
    let zero = Se2Tangent::new(0., [0., 0.]);
    let k = curvature_form_with_ops(w, v, zero, zero, ops);
    let translation = Se2::exp(k.scaled(-AREA)).unwrap().translation()[1];
    let (ordered, predicted) =
        exact::coefficients(0, 0, |a, b, c, d| curvature_form_with_ops(a, b, c, d, ops));
    [
        Cell::near("curvature_so3", AREA, rotation, 8. * f64::EPSILON * AREA),
        Cell::exact("curvature_se2", AREA, translation).source("planar-generator"),
        Cell::exact("curvature_series", ordered, predicted).source("rational-series"),
    ]
}
