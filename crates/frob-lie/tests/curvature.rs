#![forbid(unsafe_code)]
//! N13-05. Signs are checked against ordered products, a dyadic area
//! integral and a rational calculation independent of the host bracket.

use frob_lie::connection::{Connection, ConnectionError, curvature_at, holonomy, small_loop};
use frob_lie::{ExtendedPose, LieGroup, Product, Se2, Se3, So2, So3, So3Tangent, Vec3};
use fs_ad::Real;
use std::io::Write as _;

#[path = "curvature/exact.rs"]
mod exact;
#[cfg(feature = "testkit")]
#[path = "curvature/law.rs"]
mod law;

const SIDE: f64 = 1. / 1024.;
const AREA: f64 = SIDE * SIDE;
const LIMIT: f64 = 1. / 256.;

fn log_fixture(name: &str, measured: f64, expected: f64, relative: f64, bound: f64) {
    writeln!(std::io::stdout().lock(),
        "curvature_fixture {name} measured={measured:e} expected={expected:e} relative={relative:e} threshold={bound:e}")
        .expect("write curvature fixture");
}

fn rectangle(x: f64, y: f64) -> [[f64; 2]; 5] {
    [[0., 0.], [x, 0.], [x, y], [0., y], [0., 0.]]
}

fn close(x: f64, y: f64) {
    let scale = x.abs().max(y.abs()).max(1.);
    assert!(
        (x - y).abs() <= 64. * (scale.next_up() - scale),
        "left={x:e} right={y:e}"
    );
}
fn close_rotation(a: So3, b: So3) {
    for (x, y) in a.matrix().m.into_iter().zip(b.matrix().m) {
        close(x, y);
    }
}

struct Axes;
impl Connection<So3> for Axes {
    const SHAPE_DIM: usize = 2;
    fn eval<S: Real>(&self, _: &[S]) -> Vec<[S; 3]> {
        let (z, o) = (S::zero(), S::one());
        vec![[o, z, z], [z, o, z]]
    }
}

struct Planar;
impl Connection<Se2> for Planar {
    const SHAPE_DIM: usize = 2;
    fn eval<S: Real>(&self, _: &[S]) -> Vec<[S; 3]> {
        let (z, o) = (S::zero(), S::one());
        vec![[o, z, z], [z, o, z]]
    }
}

/// The x-translation subgroup of SE(2) realizes (R,+) without wrapping.
struct Line;
impl Connection<Se2> for Line {
    const SHAPE_DIM: usize = 2;
    fn eval<S: Real>(&self, s: &[S]) -> Vec<[S; 3]> {
        let z = S::zero();
        vec![[z; 3], [z, s[0], z]]
    }
}

#[test]
fn curvature_sign_so3_constant() {
    let table = curvature_at(&Axes, &[0.; 2]).unwrap();
    assert_eq!(table[0][1].angular, Vec3::new(0., 0., -1.));
    assert_eq!(table[1][0].angular, Vec3::new(0., 0., 1.));
    assert_eq!(table[1][1].angular, Vec3::default());
    let prediction = small_loop(&Axes, &[0.; 2], 0, 1, AREA)
        .unwrap()
        .log()
        .angular;
    let (full, half) = holonomy(&Axes, &rectangle(SIDE, SIDE)).unwrap();
    close_rotation(full, half);
    let actual = full.log().angular;
    let expected = Vec3::new(0., 0., AREA);
    let relative = (actual - expected).norm() / AREA;
    assert!(relative < LIMIT && (prediction - expected).norm() < 8. * f64::EPSILON * AREA);
    log_fixture("so3", actual.z, AREA, relative, LIMIT);
    let doubled = holonomy(&Axes, &rectangle(2. * SIDE, 2. * SIDE))
        .unwrap()
        .0
        .log()
        .angular;
    assert!((doubled.z / actual.z - 4.).abs() < 8. * AREA);
}

#[test]
fn curvature_curl_abelian_exact() {
    let page = curvature_at(&Line, &[3., -7.]).unwrap();
    assert_eq!(page[0][1].linear, [1., 0.]);
    assert_eq!(page[1][0].linear, [-1., 0.]);
    let triangle = [[0., 0.], [0.5, 0.], [0., 0.25], [0., 0.]];
    let quad = rectangle(0.5, 0.25);
    // 64 distinct vertices on a dyadic parabola, closed by a chord.
    let polygon: Vec<_> = (0..64)
        .chain([0])
        .map(|i| {
            let x = f64::from(i) / 64.;
            [x, x * x]
        })
        .collect();
    for (name, path) in [
        ("rectangle", quad.as_slice()),
        ("triangle", triangle.as_slice()),
        ("polygon", polygon.as_slice()),
    ] {
        let area = 0.5
            * path
                .windows(2)
                .map(|edge| edge[0][0] * edge[1][1] - edge[1][0] * edge[0][1])
                .sum::<f64>();
        assert!(area > 0.);
        let (coarse, fine) = holonomy(&Line, path).unwrap();
        for pose in [
            coarse,
            fine,
            small_loop(&Line, &[0.; 2], 0, 1, area).unwrap(),
        ] {
            assert_eq!(pose.unit_complex(), [1., 0.]);
            assert_eq!(pose.translation(), [-area, 0.]);
        }
        log_fixture(name, coarse.translation()[0], -area, 0., 0.);
    }
}

#[test]
fn curvature_se2_constant() {
    let (g, h) = holonomy(&Planar, &rectangle(SIDE, SIDE)).unwrap();
    let expected = small_loop(&Planar, &[0.; 2], 0, 1, AREA).unwrap();
    assert_eq!(expected.translation(), [0., AREA]);
    let [x, y] = g.translation();
    let relative = (x * x + (y - AREA) * (y - AREA)).sqrt() / AREA;
    assert!(relative < LIMIT);
    for pose in [g, h] {
        close(pose.unit_complex()[0], 1.);
        close(pose.unit_complex()[1], 0.);
        close(pose.translation()[1], y);
    }
    log_fixture("se2", y, AREA, relative, LIMIT);
}

#[test]
fn holonomy_ordering_right() {
    let g = holonomy(&Axes, &rectangle(SIDE, SIDE)).unwrap().0;
    let ex = So3::exp(So3Tangent::new(Vec3::new(-SIDE, 0., 0.))).unwrap();
    let ey = So3::exp(So3Tangent::new(Vec3::new(0., -SIDE, 0.))).unwrap();
    let legs = [ex, ey, ex.inverse(), ey.inverse()];
    let right = legs
        .iter()
        .fold(So3::identity(), |g, &step| g.compose(step).unwrap());
    let left = legs
        .iter()
        .fold(So3::identity(), |g, &step| step.compose(g).unwrap());
    close_rotation(g, right);
    assert!(g.log().angular.z > AREA * (1. - LIMIT));
    assert!(left.log().angular.z < -AREA * (1. - LIMIT));
    let big = holonomy(&Axes, &rectangle(1., 1.)).unwrap().0.log().angular;
    let approximation = small_loop(&Axes, &[0.; 2], 0, 1, 1.).unwrap().log().angular;
    let discrepancy = (big - approximation).norm() / approximation.norm();
    assert!(discrepancy > 0.10);
    log_fixture("large", big.z, approximation.z, discrepancy, 0.10);
}

#[test]
fn holonomy_loop_reversal_inverts() {
    let mut path = [[0., 0.], [0.25, -0.75], [1., 0.3], [-0.7, 1.], [0., 0.]];
    let (a, b) = holonomy(&Axes, &path).unwrap();
    path.reverse();
    let (x, y) = holonomy(&Axes, &path).unwrap();
    close_rotation(a.inverse(), x);
    close_rotation(b.inverse(), y);
}

#[test]
fn holonomy_refinement_reports_error() {
    struct Quadratic;
    impl Connection<Se2> for Quadratic {
        const SHAPE_DIM: usize = 2;
        fn eval<S: Real>(&self, s: &[S]) -> Vec<[S; 3]> {
            let z = S::zero();
            vec![[z; 3], [z, s[0] * s[1] * s[1], z]]
        }
    }
    let (coarse, fine) = holonomy(&Quadratic, &rectangle(1., 1.)).unwrap();
    let x = coarse.translation()[0];
    let y = fine.translation()[0];
    assert_eq!((x, y), (-0.25, -0.3125));
    close((x + 1. / 3.) / (y + 1. / 3.), 4.);
    assert_eq!(
        curvature_at(&Quadratic, &[2., 3.]).unwrap()[0][1].linear,
        [9., 0.]
    );
}

#[test]
fn a_body_frame_change_conjugates_both_predictions() {
    struct Rotated;
    impl Connection<So3> for Rotated {
        const SHAPE_DIM: usize = 2;
        fn eval<S: Real>(&self, _: &[S]) -> Vec<[S; 3]> {
            let (z, o) = (S::zero(), S::one());
            vec![[z, o, z], [z, z, o]]
        }
    }
    let frame = So3::try_from_quat(frob_lie::Quat {
        w: 0.5,
        x: 0.5,
        y: 0.5,
        z: 0.5,
    })
    .unwrap();
    let path = rectangle(0.5, 0.3);
    let (a, b) = holonomy(&Axes, &path).unwrap();
    let (x, y) = holonomy(&Rotated, &path).unwrap();
    let c = small_loop(&Axes, &[0.; 2], 0, 1, 0.15).unwrap();
    let z = small_loop(&Rotated, &[0.; 2], 0, 1, 0.15).unwrap();
    for (g, h) in [(a, x), (b, y), (c, z)] {
        close_rotation(
            frame.compose(g).unwrap().compose(frame.inverse()).unwrap(),
            h,
        );
    }
}

#[test]
fn mixed_and_extended_coordinates_keep_their_declared_order() {
    type Robot = Product<Se3, So2>;
    struct Mixed;
    impl Connection<Robot> for Mixed {
        const SHAPE_DIM: usize = 3;
        fn eval<S: Real>(&self, s: &[S]) -> Vec<([S; 6], [S; 1])> {
            let z = S::zero();
            vec![
                ([z; 6], [s[2]]),
                ([z; 6], [z]),
                ([z, z, z, z, s[1], z], [z]),
            ]
        }
    }
    let table = curvature_at(&Mixed, &[4., 5., 6.]).unwrap();
    assert_eq!(table[1][2].0.linear, Vec3::new(0., 1., 0.));
    assert_eq!(table[2][0].1.0, 1.);
    assert_eq!(table[2][1].1.0, 0.);
    struct Columns;
    impl Connection<ExtendedPose<2>> for Columns {
        const SHAPE_DIM: usize = 2;
        fn eval<S: Real>(&self, s: &[S]) -> Vec<([S; 3], [[S; 3]; 2])> {
            let z = [S::zero(); 3];
            vec![(z, [z, z]), (z, [z, [s[0], z[0], z[0]]])]
        }
    }
    let (a, b) = holonomy(&Columns, &rectangle(0.5, 0.25)).unwrap();
    for pose in [a, b] {
        assert_eq!(
            pose.columns(),
            &[Vec3::default(), Vec3::new(-0.125, 0., 0.)]
        );
    }
}

#[test]
fn collapsed_midpoints_cannot_certify_a_zero_displacement() {
    struct Shifted(f64);
    impl Connection<So2> for Shifted {
        const SHAPE_DIM: usize = 2;
        fn eval<S: Real>(&self, s: &[S]) -> Vec<[S; 1]> {
            vec![
                [S::from_f64(0.125) * s[1] * (s[0] - S::from_f64(self.0))],
                [S::zero()],
            ]
        }
    }
    let (coarse, fine) = holonomy(&Shifted(0.), &rectangle(2., 1.)).unwrap();
    close(coarse.principal_angle_rad(), 0.25);
    close(fine.principal_angle_rad(), 0.25);
    let origin = 2_f64.powi(53);
    let translated = |width| rectangle(width, 1.).map(|[x, y]| [x + origin, y]);
    for width in [2., 4.] {
        assert_eq!(
            holonomy(&Shifted(origin), &translated(width)),
            Err(ConnectionError::Resolution { axis: 0 })
        );
    }
    let (a, b) = holonomy(&Shifted(origin), &[[origin, 1.]; 2]).unwrap();
    assert_eq!((a, b), (So2::identity(), So2::identity()));
}

#[test]
fn shape_and_nonfinite_errors_refuse_before_applying_motion() {
    use ConnectionError::*;
    assert!(matches!(curvature_at(&Line, &[1.]), Err(Dimension { .. })));
    assert!(matches!(
        small_loop(&Line, &[0.; 2], 0, 0, 1.),
        Err(Plane { .. })
    ));
    assert!(matches!(
        small_loop(&Line, &[0.; 2], 0, 2, 1.),
        Err(Plane { .. })
    ));
    assert_eq!(small_loop(&Line, &[0.; 2], 1, 0, f64::NAN), Err(NonFinite));
    assert_eq!(holonomy(&Line, &[[0., 0.], [1., 2.]]), Err(OpenPath));
    assert_eq!(holonomy(&Line, &[[1., 2.]]), Err(OpenPath));
    assert_eq!(
        holonomy(&Line, &[[0., 0.], [f64::INFINITY, 1.], [0., 0.]]),
        Err(NonFinite)
    );
    struct Bad(bool);
    impl Connection<Se2> for Bad {
        const SHAPE_DIM: usize = 2;
        fn eval<S: Real>(&self, s: &[S]) -> Vec<[S; 3]> {
            if self.0 {
                vec![[S::zero(); 3]]
            } else {
                vec![[s[0].sqrt(); 3]; 2]
            }
        }
    }
    assert!(matches!(
        curvature_at(&Bad(true), &[0.; 2]),
        Err(Dimension { .. })
    ));
    assert!(matches!(
        holonomy(&Bad(true), &[[0.; 2]; 2]),
        Err(Dimension { .. })
    ));
    assert_eq!(curvature_at(&Bad(false), &[0.; 2]), Err(NonFinite));
}

#[cfg(feature = "testkit")]
#[test]
fn m7_curvature_sign_values() {
    use frob_lie::{
        connection::{curvature_form_with_ops, small_loop_with_ops},
        testkit::{MutationId, Ops, with_mutation},
    };
    let predictions = |ops| {
        let a = small_loop_with_ops(&Axes, &[0.; 2], 0, 1, AREA, ops).unwrap();
        let b = small_loop_with_ops(&Planar, &[0.; 2], 0, 1, AREA, ops).unwrap();
        let (ordered, predicted) =
            exact::coefficients(0, 0, |a, b, c, d| curvature_form_with_ops(a, b, c, d, ops));
        (a.log().angular.z, b.translation()[1], ordered == predicted)
    };
    let good = predictions(Ops::default());
    let bad = with_mutation(MutationId::CurvatureSign, predictions);
    assert!((good.0 / AREA - 1.).abs() < f64::EPSILON * 8.);
    assert!((bad.0 / AREA + 1.).abs() < f64::EPSILON * 8.);
    assert_eq!((good.1, bad.1), (AREA, -AREA));
    assert!(good.2 && !bad.2);
    assert_eq!(good, predictions(Ops::default()));
    writeln!(
        std::io::stdout().lock(),
        "curvature_m7 so3={:e} mutant_so3={:e} se2={:e} mutant_se2={:e} exact={} mutant_exact={}",
        good.0,
        bad.0,
        good.1,
        bad.1,
        good.2,
        bad.2
    )
    .expect("record three M7 catches");
}

#[test]
fn the_curvature_sign_has_one_implementation() {
    use std::{fs, path::Path};
    fn visit(dir: &Path, hits: &mut Vec<std::path::PathBuf>) {
        for item in fs::read_dir(dir).unwrap() {
            let item = item.unwrap();
            let path = item.path();
            if item.file_type().unwrap().is_dir() {
                visit(&path, hits);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let code = fs::read_to_string(&path).unwrap();
                let tokens = code.split_whitespace().collect::<String>();
                if tokens.contains("fncurvature_form<")
                    || tokens.contains("fncurvature_form(")
                    || tokens.contains("a_i.bracket(a_j)")
                {
                    hits.push(path);
                }
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut hits = Vec::new();
    for item in fs::read_dir(root).unwrap() {
        let item = item.unwrap();
        let src = item.path().join("src");
        if item.file_name().to_string_lossy().starts_with("frob-") && src.is_dir() {
            visit(&src, &mut hits);
        }
    }
    assert_eq!(hits, [root.join("frob-lie/src/connection.rs")]);
}
