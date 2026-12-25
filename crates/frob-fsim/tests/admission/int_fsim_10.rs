//! INT-FSIM-10. Only smooth fixed points and cyclic symmetry are in scope.

use frob_core::{
    json::{self, Limits},
    planted,
};
use fs_ad::{Dual64, Real, gradcheck, ift_gradient};
use fs_symmetry::{CyclicGroup, cyclic_residual, symmetrize};
use std::collections::BTreeSet;
use std::process::Command;

use crate::record::{Draw, Fact, Report, Source, Threshold, Worst, seed};

const IFT: Source = Source {
    path: "../frankensim/crates/fs-ad/src/ift.rs",
    text: include_str!("../../../../../frankensim/crates/fs-ad/src/ift.rs"),
};
const CYCLIC: Source = Source {
    path: "../frankensim/crates/fs-symmetry/src/lib.rs",
    text: include_str!("../../../../../frankensim/crates/fs-symmetry/src/lib.rs"),
};
const SCOPE: &str = "Scope of this test: cyclic groups only, no contact-event derivatives.";
const EPS: f64 = 1e-12;
const FD: f64 = 1e-7;
const POINT: [f64; 2] = [30. / 11., 40. / 11.];
const EXPECTED: [f64; 2] = [700. / 121., 200. / 121.];
type D = Dual64<1>;

fn implicit(
    residual: impl Fn(&[D], &[D]) -> Vec<D>,
    point: [f64; 2],
    parameters: &[f64],
) -> [Vec<f64>; 2] {
    std::array::from_fn(|i| {
        let (g, report) = ift_gradient(&residual, &|x, _| x[i], &point, parameters)
            .expect("nonsingular I - dF/dx");
        assert!(
            report.primal_residual <= EPS && report.adjoint_residual <= EPS,
            "point={point:?} parameters={parameters:?} residuals={},{}",
            report.primal_residual,
            report.adjoint_residual
        );
        assert_eq!(g.len(), parameters.len());
        g
    })
}

#[derive(Clone, Copy)]
enum Sensitivity {
    Implicit,
    Partial,
    Negated,
}

fn active() -> Sensitivity {
    if planted!(frob_fsim::planted::CATALOG, "nc-2825") {
        Sensitivity::Partial
    } else if planted!(frob_fsim::planted::CATALOG, "nc-2826") {
        Sensitivity::Negated
    } else {
        Sensitivity::Implicit
    }
}

fn linear(mode: Sensitivity) -> [f64; 2] {
    let jac = implicit(
        |x, p| {
            vec![
                x[0] - (p[0] * x[0] + D::constant(0.1) * x[1] + p[1]),
                x[1] - (D::constant(0.2) * x[0] + D::constant(0.3) * x[1] + D::constant(2.)),
            ]
        },
        POINT,
        &[0.5, 1.],
    );
    // Varying b1 alone gives the first column of the inverse, independently of x*.
    for (i, expected) in [70. / 33., 20. / 33.].into_iter().enumerate() {
        assert!(
            (jac[i][1] - expected).abs() <= EPS,
            "dx{i}/db1={} expected={expected}",
            jac[i][1]
        );
    }
    let g = jac.map(|row| row[0]);
    match mode {
        Sensitivity::Implicit => g,
        Sensitivity::Partial => [POINT[0], 0.],
        Sensitivity::Negated => g.map(|x| -x),
    }
}

fn relative(got: f64, expected: f64) -> f64 {
    assert!(
        expected.is_finite() && expected != 0. && got.is_finite(),
        "actual={got} expected={expected}"
    );
    ((got - expected) / expected).abs()
}

fn check_hand() -> f64 {
    let [x, y] = linear(active());
    let error = relative(x, EXPECTED[0]).max(relative(y, EXPECTED[1]));
    assert!(
        error <= EPS,
        "fsim10 fixed-point derivative ({x:.6},{y:.6}) expected (700/121,200/121)"
    );
    error
}

#[test]
fn fsim10_linear_fixed_point_closed_form() {
    check_hand();
}

// Each two iterations contract by at most 0.45. A fixed iteration count
// makes the plus and minus evaluations independent of stopping decisions.
fn nonlinear(theta: D) -> [D; 2] {
    let mut x = [D::constant(0.); 2];
    for _ in 0..128 {
        x = [theta * x[1].cos(), D::constant(0.5) * x[0].sin()];
    }
    x
}

fn nonlinear_error(index: u32) -> f64 {
    let theta = Draw::new(100, index).between(0.1, 0.9);
    let point = nonlinear(D::constant(theta)).map(|x| x.re);
    let g = implicit(
        |x, p| {
            vec![
                x[0] - p[0] * x[1].cos(),
                x[1] - D::constant(0.5) * x[0].sin(),
            ]
        },
        point,
        &[theta],
    );
    let mut worst = 0.0_f64;
    for (i, row) in g.iter().enumerate() {
        let diff = gradcheck(|p| nonlinear(p[0])[i], [theta], FD);
        assert!(
            diff.pass && diff.fd.len() == 1 && diff.grad.len() == 1,
            "case_index={index} theta={theta} grad={:?} fd={:?}",
            diff.grad,
            diff.fd
        );
        let error = relative(row[0], diff.fd[0]);
        assert!(
            error <= FD && relative(row[0], diff.grad[0]) <= EPS,
            "case_index={index} theta={theta} coordinate={i} ift={} central={} dual={}",
            row[0],
            diff.fd[0],
            diff.grad[0]
        );
        worst = worst.max(error);
    }
    worst
}

#[test]
fn fsim10_nonlinear_vs_gradcheck_100() {
    let worst = Worst::over(100, nonlinear_error);
    assert_eq!(worst, Worst::over(100, nonlinear_error), "seed={}", seed());
    let report = Report {
        gate: "int-fsim-10",
        measured: vec![
            Threshold::at_most("ift_rel_err", check_hand(), EPS, "1"),
            Threshold::at_most("nonlinear_rel_err", worst.error, FD, "1"),
            Threshold::count("contractions", 100, "==", 100, "cases"),
            Threshold::count("cyclic_orders", check_groups(), "==", 4, "groups"),
        ],
        facts: vec![
            Fact {
                fact: "scope",
                path: CYCLIC.at("pub struct CyclicGroup"),
                value: SCOPE.into(),
            },
            Fact {
                fact: "implicit",
                path: IFT.at("pub fn ift_gradient<"),
                value: format!(
                    "seed={} nonlinear case_index={} theta={}. First test at M0, re-run at first production use (BD-243).",
                    seed(),
                    worst.case,
                    Draw::new(100, worst.case).between(0.1, 0.9)
                ),
            },
        ],
    };
    report.print();
}

fn check_groups() -> usize {
    let mut checked = 0;
    for n in [2, 3, 4, 6] {
        let group = CyclicGroup::new(n);
        assert_eq!(group.n, n);
        let (a, b) = group.character(1, 1);
        let (mut x, mut y) = (1.0_f64, 0.0_f64);
        for step in 0..n {
            let (u, v) = group.character(1, step);
            assert!((x - u).hypot(y - v) <= EPS, "C{n} generator power {step}");
            if step != 0 {
                assert!((x - 1.).hypot(y) > EPS, "early return at {step}/{n}");
            }
            (x, y) = (a * x - b * y, b * x + a * y);
        }
        assert!((x - 1.).hypot(y) <= EPS, "C{n} generator failed to close");
        // Three independent orbits. Enumerate permutations of sectors
        // directly, instead of using the character projection twice.
        let v: Vec<_> = (0..3 * n).map(|i| ((i + 1) * (i + 2)) as f64).collect();
        let (symmetric, remainder) = symmetrize(&v, n).expect("complete sectors");
        let mut sum = vec![0.; v.len()];
        let mut orbit = v.clone();
        for _ in 0..n {
            for (s, t) in sum.iter_mut().zip(&orbit) {
                *s += t;
            }
            orbit.rotate_left(3);
        }
        assert_eq!(orbit, v);
        for i in 0..v.len() {
            let expected = sum[i] / n as f64;
            assert!((symmetric[i] - expected).abs() <= EPS);
            assert!((remainder[i] - (v[i] - expected)).abs() <= EPS);
        }
        assert!(cyclic_residual(&symmetric, n).expect("projection").is_exact);
        assert!(!cyclic_residual(&v, n).expect("original field").is_exact);
        checked += 1;
    }
    checked
}

#[test]
fn fsim10_cyclic_generator_order() {
    assert_eq!(check_groups(), 4);
}

#[test]
fn fsim10_scope_recorded() {
    assert!(SCOPE.contains("cyclic groups only") && SCOPE.contains("no contact-event derivatives"));
    assert!(CYCLIC.at("pub fn symmetrize(").contains("fs-symmetry"));
    assert!(IFT.at("pub fn ift_gradient<").contains("fs-ad"));
}

#[test]
fn fsim10_mutants_caught() {
    for (mode, want) in [
        (Sensitivity::Partial, [POINT[0], 0.]),
        (Sensitivity::Negated, EXPECTED.map(|x| -x)),
    ] {
        for (i, v) in linear(mode).into_iter().enumerate() {
            assert!(
                (v - want[i]).abs() <= EPS && relative(v, EXPECTED[i]) > EPS,
                "i={i} actual={v} expected={}",
                EXPECTED[i]
            );
        }
    }
}

#[test]
fn admission_lane_features_not_default() {
    // PATH shim, metadata only. Walk aliases such as optimize-race too.
    // Cargo and the G1 runner both work inside the live workspace. The
    // build worker's CARGO_MANIFEST_DIR may not exist on this host.
    let result = Command::new("cargo")
        .args([
            "metadata",
            "--locked",
            "--offline",
            "--no-deps",
            "--format-version",
            "1",
        ])
        .output()
        .expect("cargo metadata for the admission lane");
    assert!(
        result.status.success(),
        "metadata failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let document = json::admit(&result.stdout, &Limits::default()).expect("metadata JSON");
    let features = document
        .value()
        .get("packages")
        .and_then(|p| p.as_array())
        .expect("workspace packages")
        .iter()
        .find(|p| p.get("name").and_then(|n| n.as_str()) == Some("frob-fsim"))
        .and_then(|p| p.get("features"))
        .expect("frob-fsim features");
    let mut queue = vec!["default"];
    let mut seen = BTreeSet::new();
    while let Some(name) = queue.pop() {
        if !seen.insert(name) {
            continue;
        }
        for next in features
            .get(name)
            .and_then(|v| v.as_array())
            .expect("feature members")
        {
            let child = next.as_str().expect("feature name");
            if features.get(child).is_some() {
                queue.push(child);
            }
        }
    }
    for name in ["actuation", "optimize"] {
        assert!(
            features.get(name).is_some() && !seen.contains(name),
            "invalid default membership {name}: {seen:?}"
        );
    }
    assert!(seen.contains("geometry") && seen.contains("referee"));
}
