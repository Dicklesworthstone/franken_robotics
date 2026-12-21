#![deny(unsafe_code)]

//! Traction counterexample registry unit tests (`N18-CX`, Appendix N.15, §18.3–§18.20;
//! `CX-167..=CX-183` + late block `CX-582..=CX-585`, slugs `trac-arc`, `trac-resid`,
//! `trac-lambda`, `trac-mode`).
//!
//! Operates strictly on real workspace registries and isolated scratch copies (zero mocks,
//! zero `unsafe`, D0 deterministic, never mutates tracked files, never deletes files).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, RegistryKind, validate_ledger, validate_provisional_tags,
};
use frob_conformance::compendium::{
    d1, d3,
    d5::MatQ,
    rat::{r, ri},
};
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH,
    SEED_FINDINGS_PATH, SEED_MAP_PATH, join_tree, seed_tree, serialize_counterexamples_file,
    validate_report as validate_cx,
};
use frob_conformance::gates_v0::GATES_PATH;
use frob_conformance::pilots::{
    PilotStatus, RerunStatus, load_register as load_pilots, rerun_status_in,
};
use frob_conformance::reasons::HarnessReason;
use frob_contact::{Aabb3, VebBvh};
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlKind, ControlState, Controls, Counterexamples, KNOWN_ANSWERS_PATH,
    PlanCase,
};
use frob_lie::{LieAlgebra, LieGroup, Se2, Se2Tangent, So2};

const PLAN_TRACTION_IDS: [&str; 17] = [
    "CX-167", "CX-168", "CX-169", "CX-170", "CX-171", "CX-172", "CX-173", "CX-174", "CX-175",
    "CX-176", "CX-177", "CX-178", "CX-179", "CX-180", "CX-181", "CX-182", "CX-183",
];

const LATE_TRACTION_SLUGS: [&str; 4] = ["trac-arc", "trac-resid", "trac-lambda", "trac-mode"];

/// `(id_or_slug, expected_kind, primary_plant_id, is_fact)`
const EXPECTED_TABLE: [(&str, ControlKind, &str, bool); 21] = [
    ("CX-167", ControlKind::Mutation, "N18a-03:cx-167", false),
    ("CX-168", ControlKind::PlantedWorld, "N18a-03:cx-168", false),
    ("CX-169", ControlKind::Mutation, "N18a-13:cx-169", false),
    ("CX-170", ControlKind::PlantedDesign, "BD-232:cx-170", false),
    ("CX-171", ControlKind::Mutation, "BD-167:cx-171", false),
    (
        "CX-172",
        ControlKind::Mutation,
        "BD-084:mutant-backlash-deadzone",
        false,
    ),
    ("CX-173", ControlKind::PlantedDesign, "BD-245:cx-173", false),
    ("CX-174", ControlKind::Mutation, "N18b-25:cx-174", false),
    ("CX-175", ControlKind::Mutation, "BD-156:cx-175", false),
    ("CX-176", ControlKind::PlantedInput, "N18b-27:cx-176", true),
    ("CX-177", ControlKind::Mutation, "BD-230:cx-177", false),
    ("CX-178", ControlKind::Mutation, "BD-230:cx-178", false),
    ("CX-179", ControlKind::Mutation, "N18b-32:cx-179", false),
    ("CX-180", ControlKind::Mutation, "N18b-22:cx-180", false),
    ("CX-181", ControlKind::Mutation, "N18a-21:cx-181", false),
    ("CX-182", ControlKind::PlantedInput, "BD-033:cx-182", true),
    ("CX-183", ControlKind::Mutation, "N18a-14:cx-183", false),
    ("trac-arc", ControlKind::Mutation, "N18b-43:trac-arc", false),
    (
        "trac-resid",
        ControlKind::Mutation,
        "N18b-40:trac-resid",
        false,
    ),
    (
        "trac-lambda",
        ControlKind::Mutation,
        "N18b-40:trac-lambda",
        false,
    ),
    (
        "trac-mode",
        ControlKind::Mutation,
        "N18b-40:trac-mode",
        false,
    ),
];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn workspace_root() -> PathBuf {
    for var in ["FROB_N18_CX_ROOT", "FROB_CONFORMANCE_ROOT"] {
        if let Some(ov) = env::var_os(var)
            && !ov.is_empty()
        {
            return PathBuf::from(ov);
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root")
}

fn scratch_dir(tag: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n18-cx")
        .join(format!("{tag}-{}-{seq}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn stage_registry_tree(src: &Path, dst: &Path) {
    for rel in [
        "franken-stack.lock",
        "Cargo.toml",
        GATES_PATH,
        "registries/risks.toml",
        "registries/decisions.toml",
        "registries/refusals.toml",
        "registries/invariants.toml",
        CERTIFIERS_PATH,
        SAFETY_CATALOGUE_PATH,
        ALLOCATIONS_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        RULE_GATES_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        "crates/frob-conformance/registry/relations.toml",
        "crates/frob-conformance/registry/pilots.toml",
        "crates/frob-conformance/registry/constructions.toml",
        "crates/frob-conformance/registry/bets.toml",
        "crates/frob-conformance/registry/obligations.toml",
        "crates/frob-conformance/registry/carried_v02.toml",
        "crates/frob-conformance/registry/control_history.ndjson",
        "crates/frob-conformance/registry/control_reviews.toml",
    ] {
        let s = src.join(rel);
        if s.is_file() {
            let d = dst.join(rel);
            if let Some(p) = d.parent() {
                fs::create_dir_all(p).expect("mkdir parent");
            }
            fs::copy(&s, &d).expect("copy registry file");
        }
    }
    #[cfg(unix)]
    for dir_rel in ["docs", "receipts", "fixtures"] {
        let from = src.join(dir_rel);
        let to = dst.join(dir_rel);
        if from.is_dir() && !to.exists() {
            std::os::unix::fs::symlink(&from, &to).expect("symlink support dir");
        }
    }
}

fn late_traction_ids(root: &Path) -> Vec<String> {
    let ledger = AllocationLedger::load(root).expect("load allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Cx && b.owner == "N18-CX")
        .expect("N18-CX block in allocations.toml");
    let first = blk.first.expect("N18-CX first issued");
    let last = blk.last.expect("N18-CX last issued");
    assert_eq!(blk.count, 4);
    assert_eq!(last - first + 1, 4);
    (first..=last).map(|n| format!("CX-{n:03}")).collect()
}

// The moving primitive and its witness bounds are in metres.
fn tip([x, y]: [f64; 2], radius: f64) -> Aabb3 {
    Aabb3::new(
        [x - radius, y - radius, -radius],
        [x + radius, y + radius, radius],
    )
}

#[test]
fn cx167_enclosures() {
    for (gap, remaining) in [(6, -2), (8, 0), (10, 2)] {
        assert_eq!(gap - 2 * 4, remaining);
        let distance = f64::from(gap) / 1000.;
        // Both nominal centres are separated. Touching enclosures still
        // require a narrow-phase check, not a clearance certificate.
        assert!(!tip([0., 0.], 0.).overlaps(tip([distance, 0.], 0.)));
        assert_eq!(
            tip([0., 0.], 0.004).overlaps(tip([distance, 0.], 0.004)),
            remaining <= 0
        );
    }
}

#[test]
fn cx169_thin_barrier() {
    let travel_mm = 5.0_f64 * 2.0; // 5 m/s * 2 ms = 10 mm
    let clear_mm = 1.0_f64 + 4.0 + 2.0; // 1 mm gap + 2*2 mm diameter + 2 mm plate = 7 mm
    let beyond_mm = travel_mm - clear_mm;
    assert!((travel_mm - 10.0).abs() < 1e-12);
    assert!((clear_mm - 7.0).abs() < 1e-12);
    assert!((beyond_mm - 3.0).abs() < 1e-12);
    let plate = Aabb3::new([0.003, -0.01, -0.01], [0.005, 0.01, 0.01]);
    let ball = |t: f64| tip([5. * t, 0.], 0.002);
    let (start, end) = (ball(0.), ball(0.002));
    assert!(!start.overlaps(plate) && !end.overlaps(plate));
    assert!(ball(0.001).overlaps(plate));
    // Exercise the tree path, including a near miss on a parallel track.
    let mut boxes = vec![plate, start.union(end)];
    for lane in 1..=16 {
        let y = f64::from(lane) * 0.013;
        boxes.push(tip([0., y], 0.002).union(tip([0.010, y], 0.002)));
    }
    assert_eq!(VebBvh::build(&boxes).query_overlapping_pairs(), [(0, 1)]);
}

#[test]
fn cx170_thin_plate() {
    // Section through a trilinear cell. The signed field is constant in
    // the other coordinates, so this interpolation is exact for the grid.
    let spacing = ri(20);
    let signed_mm = |x: i64| ri((x - 10).abs() - 1);
    let interpolated = (signed_mm(0) + signed_mm(20)) / ri(2);
    assert_eq!(signed_mm(10), ri(-1));
    assert_eq!(interpolated, ri(9));
    assert!(ri(2) < ri(2) * spacing);
}

#[test]
fn cx171_coupling() {
    let cone_factor = d3::cone4d_coupled_tangential_fraction(0.25, 5., 0.05);
    let spin = d3::cone4d_coupled_spin_fraction(0.25, 5., 0.05);
    assert!((cone_factor - spin).abs() < 1e-14);
    assert!((cone_factor.hypot(spin) - 1.).abs() < 1e-14);
    // mu*N=5 N. A 3-4-5 triangle in (tangent, torque/r) is on
    // the surface. Two independent saturated rows lie outside it.
    let radius = r(1, 20);
    let admissible = |slide, torsion| {
        let f = d3::Cone4Force {
            n: ri(10),
            t1: ri(slide),
            t2: ri(0),
            spin: &ri(torsion) * &radius,
        };
        d3::in_cone4d_exact(&f, &r(1, 2), &radius)
    };
    assert!(admissible(3, 4) && admissible(5, 0) && admissible(0, 5));
    assert!(!admissible(5, 5));
    let indep_mag = 1.0_f64.hypot(1.);
    let excess_pct = (indep_mag - 1.0) * 100.0;
    #[expect(clippy::approx_constant, reason = "pins CX-171's printed 0.7071")]
    let printed_cone = 0.7071;
    assert!(((cone_factor * 10_000.0).round() / 10_000.0 - printed_cone).abs() < 1e-12);
    assert!(((excess_pct).round() - 41.0).abs() < 1e-12);
}

#[test]
fn cx172_backlash() {
    let j = 1.0e-4_f64;
    let n = 10.0_f64;
    let omega0 = 5.0_f64;
    let beta_rad = 0.5_f64.to_radians();
    let i_out = 0.05_f64;

    let t_cross = beta_rad * n / omega0;
    let omega_out = j * n * omega0 / (j * n * n + i_out);
    assert!(((t_cross * 100_000.0).round() / 100_000.0 - 0.01745).abs() < 1e-12);
    assert!(((omega_out * 10_000.0).round() / 10_000.0 - 0.0833).abs() < 1e-12);
    // Measure the gap in turns to keep both flanks rational.
    let beta = r(1, 720);
    let released = d3::backlash_step(&ri(0), &r(1, 2880), &beta);
    assert_eq!(released, ri(0));
    for direction in [-1, 1] {
        let motor = r(direction, 720);
        let out = d3::backlash_step(&released, &motor, &beta);
        assert_eq!(out, r(direction, 1440));
        let (upper, lower) = if direction > 0 {
            (ri(0), ri(1))
        } else {
            (ri(1), ri(0))
        };
        assert!(d3::backlash_complementarity_holds(
            &out, &motor, &beta, &upper, &lower
        ));
        assert!(!d3::backlash_complementarity_holds(
            &released, &motor, &beta, &upper, &lower
        ));
    }
}

#[test]
fn cx173_skid() {
    // v_y +/- a*omega = 0. Coincident stations are the control:
    // they constrain lateral translation but cannot constrain yaw.
    let yaw = Se2Tangent::new(1., [0., 0.]);
    for a in [ri(0), r(1, 10), r(1, 4), ri(1), r(1, 1_000_000_000)] {
        let rows = MatQ::from_rows(vec![vec![ri(1), a.clone()], vec![ri(1), -&a]]);
        let kernel = rows.nullspace_basis();
        if a.is_zero() {
            assert_eq!(kernel, [vec![ri(0), ri(1)]]);
        } else {
            assert!(kernel.is_empty());
            assert_eq!(
                rows.inv()
                    .expect("independent stations")
                    .mul_vec(&[ri(0), ri(0)]),
                [ri(0), ri(0)]
            );
        }
        let slip = rows.mul_vec(&[ri(0), ri(1)]);
        for (x, vy) in [a.to_f64(), -a.to_f64()].into_iter().zip(slip) {
            let station = Se2Tangent::new(0., [x, 0.]);
            assert_eq!(yaw.bracket(station).linear, [0., vy.to_f64()]);
        }
        assert_eq!(rows.rank(), if a.is_zero() { 1 } else { 2 });
    }
}

#[test]
fn cx175_unscaled_tolerance() {
    let h1 = 1.0_f64;
    let h2 = 1.0e-8_f64;
    let r = [0.0_f64, 1.0e-7];
    let tol = 1.0e-6_f64;

    let unscaled_norm = (r[0] * r[0] + r[1] * r[1]).sqrt();
    assert!(unscaled_norm < tol);

    let err = [r[0] / h1, r[1] / h2];
    assert!((err[1] - 10.0).abs() < 1e-12);

    // Diagonally scaled variables S = diag(1, 10^4): scaled gradient S*r = (0, 10^-3) fails tol.
    let s = [1.0_f64, 1.0e4];
    let scaled_grad_norm = ((s[0] * r[0]).powi(2) + (s[1] * r[1]).powi(2)).sqrt();
    assert!((scaled_grad_norm - 1.0e-3).abs() < 1e-15);
    assert!(scaled_grad_norm > tol);
}

#[test]
fn cx176_half() {
    let kappa = 1.0_f64 + 48.0 / 0.01;
    let u16 = 2.0_f64.powi(-11);
    assert!((kappa - 4_801.0).abs() < 1e-12);
    assert!(((kappa * u16 * 1000.0).round() / 1000.0 - 2.344).abs() < 1e-12);
    assert!(kappa * u16 >= 1.0);

    // Refinement cost 9k/n: (k=7, n=27) -> 63/27; (k=6, n=35) -> 54/35; (k=6, n=18) -> 54/18.
    assert!(((63.0_f64 / 27.0 * 10.0).round() / 10.0 - 2.3).abs() < 1e-12);
    assert!(((54.0_f64 / 35.0 * 10.0).round() / 10.0 - 1.5).abs() < 1e-12);
    assert!((54.0_f64 / 18.0 - 3.0).abs() < 1e-12);
}

#[test]
fn cx177_stefan() {
    let squeeze = |eta: f64, radius: f64, load: f64| -> f64 {
        let h = 10.0e-6_f64;
        let t = d3::squeeze_film_time_from_thick(h, load, eta, radius);
        // Starting at 2h removes one quarter of the infinite-film time.
        let film = d3::squeeze_film_thickness(2. * h, load, eta, radius, 0.75 * t);
        assert!((film.thickness_m / h - 1.).abs() < 1e-14);
        assert!(film.dh_dt_mps < 0.);
        t
    };
    let t_water_2cm = squeeze(1.0e-3, 0.02, 100.0);
    let t_oil_2cm = squeeze(60.0e-3, 0.02, 100.0);
    let t_water_6cm = squeeze(1.0e-3, 0.06, 400.0);
    assert!(((t_water_2cm * 10_000.0).round() / 10_000.0 - 0.0377).abs() < 1e-12);
    assert!(((t_oil_2cm * 100.0).round() / 100.0 - 2.26).abs() < 1e-12);
    assert!(((t_water_6cm * 1000.0).round() / 1000.0 - 0.763).abs() < 1e-12);
}

#[test]
fn cx178_boundary_lubrication() {
    let sigma = 10e-6;
    let film = |h| d3::squeeze_film_mu_eff(h, sigma, 0.25, 0.8, 0.001, 1., 100., 0.02, (0., 1.));
    assert_eq!(film(0.).mu_eff, 0.8);
    for h in [sigma, sigma / 2., sigma / 1000.] {
        assert_eq!(film(h).mu_eff, 0.25);
    }
    let transition = film(2. * sigma);
    assert!((transition.psi - 0.5).abs() < 1e-14);
    assert!(transition.mu_eff > 0. && transition.mu_eff < 0.25);
}

#[test]
fn cx179_strip() {
    let cap = |z: f64, w: f64| -> f64 {
        let hi = (0.5 + z / w).clamp(0.0, 1.0);
        hi * 0.8 + (1.0 - hi) * 0.25
    };
    assert!(((cap(0.0, 40.0) * 1000.0).round() / 1000.0 - 0.525).abs() < 1e-12);
    assert!(((cap(12.0, 40.0) * 1000.0).round() / 1000.0 - 0.690).abs() < 1e-12);
    assert!(((cap(12.0, 70.0) * 1000.0).round() / 1000.0 - 0.619).abs() < 1e-12);
    assert!(cap(12.0, 40.0) > cap(12.0, 70.0));
}

#[test]
fn cx181_associated_separation() {
    // A 3-4-5 slide saturates friction. Only the *shifted* velocity
    // belongs to the dual cone. Treating it as physical opens the gap.
    let mu = r(1, 2);
    let force = d3::Cone3::new(ri(10), ri(-3), ri(-4));
    let sliding = d3::Cone3::new(ri(0), ri(3), ri(4));
    let shifted = d3::Cone3::new(&mu * &ri(5), ri(3), ri(4));
    assert!(d3::in_friction_cone_exact(&force, &mu));
    assert!(!d3::in_dual_friction_cone_exact(&sliding, &mu));
    assert!(d3::in_dual_friction_cone_exact(&shifted, &mu));
    assert_eq!(force.dot(&sliding), ri(-25));
    assert_eq!(force.dot(&shifted), ri(0));
    assert_eq!(shifted.sub(&sliding).n, r(5, 2));
}

fn assert_cx182_chord() {
    let theta = 32.0_f64;
    let start = Se2::from_parts(So2::from_angle(theta).expect("initial heading"), [0.; 2])
        .expect("initial pose");
    let track = 0.5;
    let dt = 1. / 400.;
    let near = 1. + 6e-13;
    // The naive difference of sines loses the whole chord at this
    // heading. This arithmetic control makes no claim about BD-033.
    let delta = (near - 1.) / track * dt;
    assert!(delta > 0.);
    assert_eq!(theta + delta, theta);
    for (left, right) in [
        (1., near),
        (near, 1.),
        (1., 1.),
        (0.5, 1.5),
        (1.5, 0.5),
        (-1., 1.),
    ] {
        let v = 0.5 * (left + right);
        let omega = (right - left) / track;
        let step = Se2::exp(Se2Tangent::new(omega * dt, [v * dt, 0.])).expect("body step");
        let mut pose = start;
        for _ in 0..400 {
            pose = pose.compose(step).expect("integrate body twist");
        }
        let [x, y] = pose.translation();
        let (dx, dy) = d1::constant_twist_chord(v, omega, 1., theta);
        let [c, s] = pose.unit_complex();
        let (sin, cos) = (theta + omega).sin_cos();
        assert!(
            (x - dx).hypot(y - dy) < 1e-13,
            "wheels ({left},{right}), got ({x},{y}), expected ({dx},{dy})"
        );
        assert!((c - cos).hypot(s - sin) < 1e-13);
        if (left, right) == (1., near) {
            assert_eq!(format!("{x:.5},{y:.5}"), "0.83422,0.55143");
        }
    }
}

#[test]
fn cx182_chord() {
    assert_cx182_chord();
}

#[test]
fn cx_182_heading_chord_sine_cancellation() {
    assert_cx182_chord();
}

#[test]
fn arc() {
    let r = 1.0_f64;
    let radius = 0.05_f64;
    let dtheta = 120.0_f64.to_radians();
    let x_end = r * (dtheta / 2.0).cos();
    let padded_chord = x_end + radius;
    let sagitta = r * (1.0 - (dtheta / 2.0).cos());
    let true_bound = padded_chord + sagitta;
    assert!((padded_chord - 0.55).abs() < 1e-12);
    assert!((sagitta - 0.50).abs() < 1e-12);
    assert!((true_bound - 1.05).abs() < 1e-12);
    assert!(padded_chord < 1.0 && true_bound > 1.0);

    let at = |angle| {
        let pose = Se2::exp(Se2Tangent::new(angle, [0., 0.])).expect("planar rotation");
        tip(pose.transform_point([r, 0.]).expect("rotating tip"), radius)
    };
    let chord = at(-dtheta / 2.).union(at(dtheta / 2.));
    let obstacle = tip([1., 0.], 0.001);
    assert!(!chord.overlaps(obstacle));
    assert!(at(0.).overlaps(obstacle));
    let mut swept = chord;
    swept.max[0] += sagitta;
    assert!((swept.max[0] - true_bound).abs() < 1e-14);
    assert!(swept.overlaps(obstacle));
    for i in -60..=60 {
        let sample = at(f64::from(i).to_radians());
        for axis in 0..3 {
            assert!(sample.min[axis] >= swept.min[axis] - 1e-14);
            assert!(sample.max[axis] <= swept.max[axis] + 1e-14);
        }
    }
}

#[test]
fn resid() {
    let x_hat = 1.0_f32 / 3.0_f32;
    let computed_resid = 1.0_f32 - 3.0_f32 * x_hat;
    assert_eq!(computed_resid, 0.0_f32);
    let true_err = ((x_hat as f64) - 1.0_f64 / 3.0_f64).abs();
    let rho = 2.0_f64 * (f32::EPSILON as f64); // 2 * 2^-23 = 2.384e-7
    let bound = rho / 3.0_f64;
    assert!(((true_err * 1.0e11).round() / 100.0 - 9.93).abs() < 0.02);
    assert!(((rho * 1.0e9).round() / 100.0 - 2.38).abs() < 0.02);
    assert!(((bound * 1.0e10).round() / 100.0 - 7.95).abs() < 0.02);
    assert!(true_err <= bound);
}

#[test]
fn lambda() {
    // H = [[2,1],[1,2]], b = (3,3), exact x = (1,1), x_hat = (1.01, 0.99).
    let r0 = 3.0_f64 - (2.0 * 1.01 + 0.99);
    let r1 = 3.0_f64 - (1.01 + 2.0 * 0.99);
    let r_norm = (r0 * r0 + r1 * r1).sqrt();
    let e_norm = ((1.01_f64 - 1.0).powi(2) + (0.99_f64 - 1.0).powi(2)).sqrt();
    let bad_bound = r_norm / 3.0;
    assert!(((r_norm * 100_000.0).round() / 100_000.0 - 0.01414).abs() < 1e-12);
    assert!(((e_norm * 100_000.0).round() / 100_000.0 - 0.01414).abs() < 1e-12);
    assert!(((bad_bound * 100_000.0).round() / 100_000.0 - 0.00471).abs() < 1e-12);
    assert!(bad_bound < e_norm);
}

#[test]
fn mode() {
    use frob_contact::LorentzImpulse;
    let stick_limit = 5.0_f64;
    let load_stick = 4.0_f64;
    let load_slide = 6.0_f64;
    assert!(load_stick <= stick_limit);
    assert!(load_slide > stick_limit);
    assert!((load_slide - stick_limit - 1.0).abs() < 1e-12);
    for (load, admissible) in [(load_stick, true), (stick_limit, true), (load_slide, false)] {
        let reaction = LorentzImpulse::new(10., -load, 0.);
        assert_eq!(reaction.in_lorentz_cone(0.5, 0.), admissible);
    }
}

#[test]
fn cx_traction_kinds_plants() {
    let root = workspace_root();
    let (cxs, found) = Counterexamples::load(&root).expect("load counterexamples.toml");
    assert!(found);

    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("allocations.toml valid");
    let late_ids = late_traction_ids(&root);
    assert_eq!(late_ids.len(), 4);
    for (id, slug) in late_ids.iter().zip(LATE_TRACTION_SLUGS) {
        let row = cxs.get(id).unwrap_or_else(|| panic!("missing {id}"));
        assert_eq!(row.slug.as_deref(), Some(slug));
    }

    let rep = validate_cx(&cxs, &CxValidationOptions::for_root(&root));
    assert!(rep.is_ok(), "validation errors: {:?}", rep.errors);
    let ch = rep
        .chapters
        .iter()
        .find(|c| c.bead == "N18-CX")
        .expect("N18-CX chapter");
    assert_eq!(ch.present, 17);
    assert_eq!(ch.expected, 17);
    validate_provisional_tags(&root, &ledger, "M1", &[])
        .unwrap_or_else(|e| panic!("provisional tags past due: {e:?}"));

    for (key, exp_kind, exp_plant, is_fact) in EXPECTED_TABLE {
        let row = cxs
            .get(key)
            .or_else(|| {
                late_ids
                    .iter()
                    .find_map(|id| cxs.get(id).filter(|r| r.slug.as_deref() == Some(key)))
            })
            .unwrap_or_else(|| panic!("missing Traction entry `{key}`"));
        assert_eq!(row.control_kind, exp_kind, "{key}: control_kind mismatch");
        assert!(
            row.plant.iter().any(|p| p.id == exp_plant),
            "{key}: missing plant `{exp_plant}` in {:?}",
            row.plant
        );
        for p in &row.plant {
            assert!(
                p.id.contains(':'),
                "{key}: plant `{}` missing carrier",
                p.id
            );
        }
        if is_fact {
            assert!(row.label.starts_with("FACT "), "{key}: expected FACT label");
        } else {
            assert_eq!(row.label, "DESIGN", "{key}: expected DESIGN label");
        }
    }

    // Round-4 Note #2: CX-169 has per-gate plants for GATE-TRAC-06 and GATE-TRAC-03;
    // CX-168 is word-only obligation naming N18a-03; CX-170 names thin_routes = [];
    // CX-175 is plan_case=words with numeric=true and case_supplied_by.
    let cx169 = cxs.get("CX-169").expect("CX-169");
    assert_eq!(cx169.plant.len(), 2, "CX-169 must have 2 per-gate plants");
    for (plant_id, feature, gate) in [
        ("N18a-13:cx-169", "cx-169", "GATE-TRAC-06"),
        (
            "BD-166:margin-base-only-endpoint-only-thin",
            "margin-base-only",
            "GATE-TRAC-03",
        ),
    ] {
        let plant = cx169
            .plant
            .iter()
            .find(|p| p.id == plant_id)
            .expect("CX-169 carrier");
        assert_eq!(plant.feature.as_deref(), Some(feature));
        assert_eq!(plant.gates.as_ref().expect("CX-169 gate"), &[gate]);
    }
    let backlash = cxs.get("CX-172").expect("CX-172");
    assert_eq!(
        backlash.plant[0].feature.as_deref(),
        Some("mutant-backlash-deadzone")
    );
    let cx168 = cxs.get("CX-168").expect("CX-168");
    assert_eq!(cx168.plan_case, PlanCase::Words);
    assert!(!cx168.numeric);
    assert!(cx168.rule.contains("N18a-03"));
    let cx170 = cxs.get("CX-170").expect("CX-170");
    assert!(cx170.case.contains("thin_routes = []"));
    let cx175 = cxs.get("CX-175").expect("CX-175");
    assert_eq!(cx175.plan_case, PlanCase::Words);
    assert!(cx175.numeric);
    assert!(!cx175.case_supplied_by.trim().is_empty());

    // CX-182 FACT + rerun=false + INT-FSIM-05 + same_as="CX-029".
    let cx182 = cxs.get("CX-182").expect("CX-182");
    assert_eq!(cx182.rerun, Some(false));
    assert_eq!(cx182.same_as, "CX-029");
    assert!(cx182.rule_ids.iter().any(|r| r == "INT-FSIM-05"));

    // Only a reproduced pilot with its own receipt can discharge CX-176.
    let pilots = load_pilots(&root).expect("load pilots.toml");
    let st19 = rerun_status_in(&pilots, "PILOT-PT-19", Some(&root), None).expect("PILOT-PT-19");
    let cx176 = cxs.get("CX-176").expect("CX-176");
    assert!(cx176.label.contains("PILOT-PT-19"));
    assert_eq!(cx176.rerun, Some(st19 == RerunStatus::Reproduced));
    if st19 == RerunStatus::Reproduced {
        assert!(!cx176.rerun_receipt.is_empty());
        assert!(
            pilots
                .get("PILOT-PT-19")
                .expect("registered pilot")
                .results
                .iter()
                .any(|result| result.receipt == cx176.rerun_receipt)
        );
    } else {
        assert!(cx176.rerun_receipt.is_empty());
    }

    // Negative control 1: CX-176 with rerun=true while PILOT-PT-19 reads `differs` fails validation.
    let mut differs_pilots = pilots.clone();
    let pt19 = differs_pilots.get_mut("PILOT-PT-19").expect("PILOT-PT-19");
    pt19.status = PilotStatus::Differs;
    let mut bad176 = cxs.all().to_vec();
    let r176 = bad176
        .iter_mut()
        .find(|r| r.id == "CX-176")
        .expect("CX-176");
    r176.rerun = Some(true);
    r176.rerun_receipt =
        "blake3:0000000000000000000000000000000000000000000000000000000000000000".to_owned();
    let parsed176 = Counterexamples::parse_str(
        &serialize_counterexamples_file(&bad176),
        COUNTEREXAMPLES_PATH,
    )
    .expect("parse bad176");
    let rep176 = validate_cx(
        &parsed176,
        &CxValidationOptions::with_pilots(&root, &differs_pilots),
    );
    assert!(
        rep176
            .errors
            .iter()
            .any(|e| e.entry == "CX-176" && e.reason == HarnessReason::RerunDisagreesWithPilot),
        "CX-176 rerun=true against differs PILOT-PT-19 must fail, got {:?}",
        rep176.errors
    );

    // Negative control 2: CX-182 relabelled DESIGN while carrying rerun=false fails either at strict parse
    // time (`rerun` permitted on FACT entries only) or at validation (`FactWithoutRerun`).
    let mut bad182 = cxs.all().to_vec();
    bad182
        .iter_mut()
        .find(|r| r.id == "CX-182")
        .expect("CX-182")
        .label = "DESIGN".to_owned();
    match Counterexamples::parse_str(
        &serialize_counterexamples_file(&bad182),
        COUNTEREXAMPLES_PATH,
    ) {
        Err(err) => {
            assert_eq!(
                err.row.as_deref(),
                Some("CX-182"),
                "parse-time refusal for relabelled DESIGN CX-182 must name CX-182: {err}"
            );
            assert!(
                err.message.contains("FACT"),
                "parse-time refusal for relabelled DESIGN CX-182 must cite the FACT-only rerun rule: {err}"
            );
        }
        Ok(parsed182) => {
            let rep182 = validate_cx(&parsed182, &CxValidationOptions::for_root(&root));
            assert!(
                rep182.has_reason(HarnessReason::FactWithoutRerun),
                "relabelled DESIGN CX-182 with rerun=false must fail FactWithoutRerun, got {:?}",
                rep182.errors
            );
        }
    }

    // Negative control 3: unallocated number outside N18-CX block fails UnallocatedNumber.
    let mut bad_num = cxs.all().to_vec();
    let last_late = late_ids.last().expect("last late id");
    bad_num
        .iter_mut()
        .find(|r| r.id == *last_late)
        .expect("late row")
        .id = "CX-998".to_owned();
    let parsed_num = Counterexamples::parse_str(
        &serialize_counterexamples_file(&bad_num),
        COUNTEREXAMPLES_PATH,
    )
    .expect("parse unallocated");
    let rep_num = validate_cx(&parsed_num, &CxValidationOptions::for_root(&root));
    assert!(rep_num.has_reason(HarnessReason::UnallocatedNumber));

    // Seeding idempotency & join on scratch copy (22 controls for 21 rows because CX-169 has 2 per-gate plants).
    let tmp = scratch_dir("seed-traction");
    stage_registry_tree(&root, &tmp);
    let p1 = seed_tree(&tmp, None).expect("seed_tree 1");
    let b1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read controls 1");
    let p2 = seed_tree(&tmp, None).expect("seed_tree 2");
    let b2 = fs::read(tmp.join(CONTROLS_PATH)).expect("read controls 2");
    assert!(p2.is_noop());
    assert_eq!(b1, b2);
    assert_eq!(p1.controls.len(), p2.controls.len());

    let (controls, _) = Controls::load(&tmp).expect("load seeded controls");
    for id in PLAN_TRACTION_IDS
        .iter()
        .map(|s| (*s).to_owned())
        .chain(late_ids)
    {
        let matched: Vec<_> = controls.all().iter().filter(|c| c.seed == id).collect();
        let expected_n = if id == "CX-169" { 2 } else { 1 };
        assert_eq!(
            matched.len(),
            expected_n,
            "expected {expected_n} control(s) for {id}"
        );
        let row = cxs.get(&id).expect("registered Traction row");
        let obligation = matches!(id.as_str(), "CX-168" | "CX-182")
            || (id == "CX-176" && st19 != RerunStatus::Reproduced);
        for plant in &row.plant {
            let nc = p2.seed_map.get(&id, &plant.id).expect("plant has an NC");
            assert_eq!(p1.seed_map.get(&id, &plant.id), Some(nc));
            let control = matched
                .iter()
                .find(|c| c.id == nc)
                .expect("seeded NC for this plant");
            assert_eq!(control.kind, row.control_kind);
            assert_eq!(
                control.state == ControlState::Obligation,
                obligation,
                "{id} {nc}"
            );
            let gates = plant.gates.as_ref().expect("explicit Traction gates");
            assert!(
                !gates.is_empty() && gates.iter().all(|gate| control.gate.contains(gate)),
                "{id} {nc} gates"
            );
            if id == "CX-169" {
                assert_eq!(
                    &control.gate, gates,
                    "crossed transactional and lockstep controls"
                );
                assert_eq!(control.feature, plant.feature);
            }
        }
    }
    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree");
    assert!(join.is_ok(), "join findings: {:?}", join.findings);
}
