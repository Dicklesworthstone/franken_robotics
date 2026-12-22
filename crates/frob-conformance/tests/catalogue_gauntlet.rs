#![deny(unsafe_code)]

//! Counterexample catalogue tests for the Gauntlet chapter (`N38-CX`, §38.17, §38.18,
//! §38.11 rule 3, §38.6 rule 3, `CX-385`..`CX-400`, `GATE-GAUNT-01`, `GATE-FID-09`,
//! `GATE-GAUNT-11`).
//!
//! Verifies all sixteen counterexample entries, exact arithmetic and floating-point
//! reproductions of every shortcut against its row's truth and tolerance, BD-025's
//! `boundary-not-control` enforcement (`CX-399`), N38b-28's `cannot-fail` safe-side
//! enforcement (`CX-400`), idempotent seeding on scratch copies, PO-GAUNT-03 join
//! completeness, and single-control reuse across `KA-836`..`KA-849`.
//!
//! Determinism class D0; zero `unsafe`; never deletes files (AGENTS.md Rule 6).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::catalogue::{
    COUNTEREXAMPLES_PRINTOUT_PATH, print as print_counterexamples_md,
};
use frob_conformance::compendium::rat::Rat;
use frob_conformance::controls::{
    CONTROLS_PATH, ControlReason, check_planted_value_against_row,
    load_and_validate as load_and_validate_controls, load_and_validate_with_known_answers,
};
use frob_conformance::counterexamples::{
    CxValidationOptions, JoinOptions, RULE_GATES_PATH, SEED_FINDINGS_PATH, SEED_MAP_PATH,
    join_tree, seed_tree, validate as validate_cx,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::known_answers::{
    zero_failure_approx_floor_episodes, zero_failure_exact_episodes,
};
use frob_core::registry::toml::Value;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlCell, ControlKind, ControlState, Controls, Counterexamples,
    KNOWN_ANSWERS_PATH, KnownAnswers, PlanCase, RELATIONS_PATH, Row, Safe, Tolerance, Truth,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

// ---------------------------------------------------------------------------
// Expected specification table for CX-385 .. CX-400
// ---------------------------------------------------------------------------

struct GauntletCxSpec {
    id: &'static str,
    ka_id: Option<&'static str>,
    plant_id: &'static str,
    kind: ControlKind,
    gate: &'static str,
    due: &'static str,
    is_fact: bool,
    defined_in_prefix: &'static str,
    feature_or_fixture: &'static str,
}

const GAUNTLET_CX_SPECS: [GauntletCxSpec; 16] = [
    GauntletCxSpec {
        id: "CX-385",
        ka_id: Some("KA-836"),
        plant_id: "N38b-40:cx-385",
        kind: ControlKind::Mutation,
        gate: "GATE-FID-09",
        due: "M1",
        is_fact: false,
        defined_in_prefix: "§38.17",
        feature_or_fixture: "cx-385",
    },
    GauntletCxSpec {
        id: "CX-386",
        ka_id: Some("KA-837"),
        plant_id: "N38b-43:cx-386",
        kind: ControlKind::Mutation,
        gate: "GATE-FID-09",
        due: "M4",
        is_fact: false,
        defined_in_prefix: "§38.17",
        feature_or_fixture: "cx-386",
    },
    GauntletCxSpec {
        id: "CX-387",
        ka_id: Some("KA-838"),
        plant_id: "N38b-40:cx-387",
        kind: ControlKind::Mutation,
        gate: "GATE-FID-09",
        due: "M1",
        is_fact: false,
        defined_in_prefix: "§38.17",
        feature_or_fixture: "cx-387",
    },
    GauntletCxSpec {
        id: "CX-388",
        ka_id: Some("KA-839"),
        plant_id: "N38b-45:cx-388",
        kind: ControlKind::Mutation,
        gate: "GATE-FID-09",
        due: "M8",
        is_fact: true,
        defined_in_prefix: "§38.17",
        feature_or_fixture: "cx-388",
    },
    GauntletCxSpec {
        id: "CX-389",
        ka_id: Some("KA-840"),
        plant_id: "N38b-40:cx-389",
        kind: ControlKind::PlantedDesign,
        gate: "GATE-FID-09",
        due: "M1",
        is_fact: false,
        defined_in_prefix: "§38.17",
        feature_or_fixture: "cx-389",
    },
    GauntletCxSpec {
        id: "CX-390",
        ka_id: Some("KA-841"),
        plant_id: "N38b-41:cx-390",
        kind: ControlKind::Mutation,
        gate: "GATE-GAUNT-11",
        due: "M2",
        is_fact: true,
        defined_in_prefix: "§38.18",
        feature_or_fixture: "cx-390",
    },
    GauntletCxSpec {
        id: "CX-391",
        ka_id: Some("KA-842"),
        plant_id: "N38b-40:cx-391",
        kind: ControlKind::PlantedInput,
        gate: "GATE-GAUNT-11",
        due: "M1",
        is_fact: false,
        defined_in_prefix: "§38.18",
        feature_or_fixture: "cx-391",
    },
    GauntletCxSpec {
        id: "CX-392",
        ka_id: Some("KA-843"),
        plant_id: "N38b-41:cx-392",
        kind: ControlKind::PlantedInput,
        gate: "GATE-GAUNT-11",
        due: "M2",
        is_fact: false,
        defined_in_prefix: "§38.18",
        feature_or_fixture: "cx-392",
    },
    GauntletCxSpec {
        id: "CX-393",
        ka_id: Some("KA-844"),
        plant_id: "N38b-45:cx-393",
        kind: ControlKind::Mutation,
        gate: "GATE-GAUNT-11",
        due: "M8",
        is_fact: false,
        defined_in_prefix: "§38.18",
        feature_or_fixture: "cx-393",
    },
    GauntletCxSpec {
        id: "CX-394",
        ka_id: Some("KA-845"),
        plant_id: "N38b-39:cx-394",
        kind: ControlKind::Mutation,
        gate: "GATE-GAUNT-11",
        due: "M0",
        is_fact: false,
        defined_in_prefix: "§38.18",
        feature_or_fixture: "cx-394",
    },
    GauntletCxSpec {
        id: "CX-395",
        ka_id: Some("KA-846"),
        plant_id: "N38b-45:cx-395",
        kind: ControlKind::Mutation,
        gate: "GATE-GAUNT-11",
        due: "M8",
        is_fact: false,
        defined_in_prefix: "§38.18",
        feature_or_fixture: "cx-395",
    },
    GauntletCxSpec {
        id: "CX-396",
        ka_id: Some("KA-847"),
        plant_id: "N38b-43:cx-396",
        kind: ControlKind::Mutation,
        gate: "GATE-GAUNT-11",
        due: "M4",
        is_fact: false,
        defined_in_prefix: "§38.18",
        feature_or_fixture: "cx-396",
    },
    GauntletCxSpec {
        id: "CX-397",
        ka_id: Some("KA-848"),
        plant_id: "N38b-44:cx-397",
        kind: ControlKind::Mutation,
        gate: "GATE-GAUNT-11",
        due: "M6",
        is_fact: false,
        defined_in_prefix: "§38.18",
        feature_or_fixture: "cx-397",
    },
    GauntletCxSpec {
        id: "CX-398",
        ka_id: Some("KA-849"),
        plant_id: "N38b-42:cx-398",
        kind: ControlKind::Mutation,
        gate: "GATE-GAUNT-11",
        due: "M3",
        is_fact: false,
        defined_in_prefix: "§38.18",
        feature_or_fixture: "cx-398",
    },
    GauntletCxSpec {
        id: "CX-399",
        ka_id: None,
        plant_id: "N38b-04:cx-399",
        kind: ControlKind::PlantedInput,
        gate: "GATE-GAUNT-01",
        due: "M0",
        is_fact: false,
        defined_in_prefix: "§38.11",
        feature_or_fixture: "cx-399",
    },
    GauntletCxSpec {
        id: "CX-400",
        ka_id: None,
        plant_id: "N38b-04:cx-400",
        kind: ControlKind::Mutation,
        gate: "GATE-GAUNT-01",
        due: "M0",
        is_fact: false,
        defined_in_prefix: "§38.11",
        feature_or_fixture: "cx-400",
    },
];

// ---------------------------------------------------------------------------
// Workspace & scratch helpers
// ---------------------------------------------------------------------------

fn real_workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("locate workspace root")
}

fn active_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_GAUNTLET_CX_ROOT")
        && !ov.is_empty()
    {
        return PathBuf::from(ov);
    }
    real_workspace_root()
}

fn scratch_dir(tag: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base.join("frob-n38-cx").join(format!(
        "catalogue_gauntlet-{tag}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn clone_registries_to_scratch(src: &Path, dst: &Path) {
    for rel in [
        "franken-stack.lock",
        "Cargo.toml",
        GATES_PATH,
        RULE_GATES_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        RELATIONS_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        "crates/frob-conformance/registry/allocations.toml",
        "crates/frob-conformance/registry/pilots.toml",
        "crates/frob-conformance/registry/constructions.toml",
        "crates/frob-conformance/registry/bets.toml",
        "crates/frob-conformance/registry/obligations.toml",
        "crates/frob-conformance/registry/safety.toml",
        "registries/decisions.toml",
        "registries/refusals.toml",
        "registries/invariants.toml",
        "registries/risks.toml",
    ] {
        let from = src.join(rel);
        if from.is_file() {
            let to = dst.join(rel);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).expect("mkdir");
            }
            fs::copy(&from, &to).expect("copy registry file");
        }
    }
    #[cfg(unix)]
    for dir_rel in ["docs", "receipts", "fixtures"] {
        let from = src.join(dir_rel);
        let to = dst.join(dir_rel);
        if from.is_dir() && !to.exists() {
            std::os::unix::fs::symlink(&from, &to).expect("symlink read-only support dir");
        }
    }
}

fn synthetic_gate_toml(gate_id: &str, control_id: &str) -> String {
    format!(
        "schema = \"frob.gates/1\"\n\n\
         [[gate]]\n\
         id = \"{gate_id}\"\n\
         claim = \"known-answer\"\n\
         claim_id = \"{gate_id}\"\n\
         section = \"38.15\"\n\
         threshold = \"synthetic gate\"\n\
         milestone = \"M0\"\n\
         tier = [\"G0:host\"]\n\
         controls = [\"{control_id}\"]\n"
    )
}

// ---------------------------------------------------------------------------
// Shared arithmetic helpers for CX-385 .. CX-400
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct CRat {
    re: Rat,
    im: Rat,
}

impl CRat {
    fn new(re: Rat, im: Rat) -> Self {
        Self { re, im }
    }

    fn abs_sq(&self) -> Rat {
        &(&self.re * &self.re) + &(&self.im * &self.im)
    }

    fn add(&self, o: &Self) -> Self {
        Self::new(&self.re + &o.re, &self.im + &o.im)
    }

    fn mul(&self, o: &Self) -> Self {
        Self::new(
            &(&self.re * &o.re) - &(&self.im * &o.im),
            &(&self.re * &o.im) + &(&self.im * &o.re),
        )
    }

    fn scale(&self, s: &Rat) -> Self {
        Self::new(&self.re * s, &self.im * s)
    }
}

const CX385_I: f64 = 25.4;
const CX385_R0: f64 = 0.54;
const CX385_T0: f64 = 20.0;
const CX385_ALPHA: f64 = 0.00393;
const CX385_C: f64 = 140.0;
const CX385_G: f64 = 1.0 / 2.2;
const CX385_TAMB: f64 = 25.0;
const CX385_TLIM: f64 = 120.0;

fn thermal_runaway_times() -> (f64, f64, f64) {
    let p20 = CX385_I * CX385_I * CX385_R0;
    let s = p20 * CX385_ALPHA;
    let p_amb = p20 * (1.0 + CX385_ALPHA * (CX385_TAMB - CX385_T0));
    let lam = (s - CX385_G) / CX385_C;
    let theta_lim = CX385_TLIM - CX385_TAMB;
    let t_true = (1.0 + theta_lim * (s - CX385_G) / p_amb).ln() / lam;
    let t_ref25 = (1.0 + theta_lim * (s - CX385_G) / p20).ln() / lam;
    let t_const_r = -(CX385_C / CX385_G) * (1.0 - theta_lim * CX385_G / p_amb).ln();
    (t_true, t_ref25, t_const_r)
}

const CX386_KC: f64 = 0.41; // kN / m^1.5
const CX386_KPHI: f64 = 21.6; // kN / m^2.5
const CX386_L: f64 = 0.55; // m
const CX386_G: f64 = 9.81; // m / s^2

fn plate_sinkage_kpa_and_z(mass_kg: f64, width_m: f64, n: f64) -> (f64, f64) {
    let p_kpa = (mass_kg * CX386_G / (2.0 * CX386_L * width_m)) / 1000.0;
    let modulus = CX386_KC / width_m + CX386_KPHI;
    let z_m = (p_kpa / modulus).powf(1.0 / n);
    (p_kpa, z_m)
}

fn wheel_lip_geometry(radius_m: f64) -> (f64, f64, f64, f64) {
    let w = 25.0_f64;
    let h = 0.012_f64;
    let a = (2.0 * radius_m * h - h * h).sqrt();
    let b = radius_m - h;
    let torque = w * a;
    let mu_min = a / b;
    (a, b, torque, mu_min)
}

fn wheel_feasible(radius_m: f64, mu_avail: f64, torque_cap: f64) -> bool {
    let (_, _, torque, mu_min) = wheel_lip_geometry(radius_m);
    torque <= torque_cap && mu_avail >= mu_min
}

fn enumerate_contact_strata(group: &[[usize; 4]]) -> (usize, usize) {
    let mut states = Vec::with_capacity(81);
    for fl in 0u8..3 {
        for fr in 0u8..3 {
            for rl in 0u8..3 {
                for rr in 0u8..3 {
                    states.push([fl, fr, rl, rr]);
                }
            }
        }
    }
    let apply = |s: [u8; 4], p: [usize; 4]| [s[p[0]], s[p[1]], s[p[2]], s[p[3]]];
    let mut orbits: BTreeSet<Vec<[u8; 4]>> = BTreeSet::new();
    let mut trans_orbits: BTreeSet<Vec<([u8; 4], [u8; 4])>> = BTreeSet::new();
    for &s in &states {
        let mut orb: Vec<[u8; 4]> = group.iter().map(|&p| apply(s, p)).collect();
        orb.sort();
        orb.dedup();
        orbits.insert(orb);
        for foot in 0..4 {
            for next in 0u8..3 {
                if next != s[foot] {
                    let mut dst = s;
                    dst[foot] = next;
                    let mut torb: Vec<([u8; 4], [u8; 4])> = group
                        .iter()
                        .map(|&p| (apply(s, p), apply(dst, p)))
                        .collect();
                    torb.sort();
                    torb.dedup();
                    trans_orbits.insert(torb);
                }
            }
        }
    }
    (orbits.len(), trans_orbits.len())
}

fn centered_merge_var_f32(a: f32, b: f32) -> f32 {
    let n_a = 1.0_f32;
    let n_b = 1.0_f32;
    let n = n_a + n_b;
    let d = b - a;
    let s = d * d * (n_a * n_b / n);
    s / n
}

fn raw_moment_var_f32(a: f32, b: f32) -> f32 {
    let m2 = (a * a + b * b) / 2.0_f32;
    let mu = (a + b) / 2.0_f32;
    m2 - mu * mu
}

enum SmaleStats {
    K2 {
        beta_sq: Rat,
        gamma_sq: Rat,
        alpha_sq: Rat,
    },
    K3 {
        beta_sq: Rat,
        gamma_fourth: Rat,
        alpha_fourth: Rat,
    },
}

impl SmaleStats {
    fn beta_f64(&self) -> f64 {
        match self {
            Self::K2 { beta_sq, .. } | Self::K3 { beta_sq, .. } => beta_sq.to_f64().sqrt(),
        }
    }

    fn gamma_f64(&self) -> f64 {
        match self {
            Self::K2 { gamma_sq, .. } => gamma_sq.to_f64().sqrt(),
            Self::K3 { gamma_fourth, .. } => gamma_fourth.to_f64().powf(0.25),
        }
    }

    fn alpha_f64(&self) -> f64 {
        match self {
            Self::K2 { alpha_sq, .. } => alpha_sq.to_f64().sqrt(),
            Self::K3 { alpha_fourth, .. } => alpha_fourth.to_f64().powf(0.25),
        }
    }
}

fn smale_cubic_exact(z: &CRat) -> SmaleStats {
    let three = Rat::from_int(3);
    let z2 = z.mul(z);
    let z3 = z2.mul(z);
    let fz = z3.add(z);
    let fp = z2.scale(&three).add(&CRat::new(Rat::one(), Rat::zero()));
    let f2_half = z.scale(&three);

    let fp_sq = fp.abs_sq();
    let beta_sq = &fz.abs_sq() / &fp_sq;
    let g2_sq = &f2_half.abs_sq() / &fp_sq;
    let g3_fourth = &Rat::one() / &fp_sq;
    let g2_fourth = &g2_sq * &g2_sq;
    if g2_fourth >= g3_fourth {
        let alpha_sq = &beta_sq * &g2_sq;
        SmaleStats::K2 {
            beta_sq,
            gamma_sq: g2_sq,
            alpha_sq,
        }
    } else {
        let alpha_fourth = &(&beta_sq * &beta_sq) * &g3_fourth;
        SmaleStats::K3 {
            beta_sq,
            gamma_fourth: g3_fourth,
            alpha_fourth,
        }
    }
}

fn mat3_mul(a: &[[Rat; 3]; 3], b: &[[Rat; 3]; 3]) -> [[Rat; 3]; 3] {
    std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            let mut acc = Rat::zero();
            for k in 0..3 {
                acc = &acc + &(&a[i][k] * &b[k][j]);
            }
            acc
        })
    })
}

fn mat3_vec(a: &[[Rat; 3]; 3], v: &[Rat; 3]) -> [Rat; 3] {
    std::array::from_fn(|i| &(&(&a[i][0] * &v[0]) + &(&a[i][1] * &v[1])) + &(&a[i][2] * &v[2]))
}

fn cayley_se3_exact(w: &[Rat; 3], v: &[Rat; 3]) -> ([[Rat; 3]; 3], [Rat; 3]) {
    let half = Rat::new(1, 2);
    let hw = [&w[0] * &half, &w[1] * &half, &w[2] * &half];
    let minus = [
        [Rat::one(), hw[2].clone(), -&hw[1]],
        [-&hw[2], Rat::one(), hw[0].clone()],
        [hw[1].clone(), -&hw[0], Rat::one()],
    ];
    let plus = [
        [Rat::one(), -&hw[2], hw[1].clone()],
        [hw[2].clone(), Rat::one(), -&hw[0]],
        [-&hw[1], hw[0].clone(), Rat::one()],
    ];
    let m00 = &(&minus[1][1] * &minus[2][2]) - &(&minus[1][2] * &minus[2][1]);
    let m01 = &(&minus[1][0] * &minus[2][2]) - &(&minus[1][2] * &minus[2][0]);
    let m02 = &(&minus[1][0] * &minus[2][1]) - &(&minus[1][1] * &minus[2][0]);
    let det = &(&(&minus[0][0] * &m00) - &(&minus[0][1] * &m01)) + &(&minus[0][2] * &m02);
    let inv = [
        [
            &m00 / &det,
            &(&(&minus[0][2] * &minus[2][1]) - &(&minus[0][1] * &minus[2][2])) / &det,
            &(&(&minus[0][1] * &minus[1][2]) - &(&minus[0][2] * &minus[1][1])) / &det,
        ],
        [
            &(&(&minus[1][2] * &minus[2][0]) - &(&minus[1][0] * &minus[2][2])) / &det,
            &(&(&minus[0][0] * &minus[2][2]) - &(&minus[0][2] * &minus[2][0])) / &det,
            &(&(&minus[0][2] * &minus[1][0]) - &(&minus[0][0] * &minus[1][2])) / &det,
        ],
        [
            &m02 / &det,
            &(&(&minus[0][1] * &minus[2][0]) - &(&minus[0][0] * &minus[2][1])) / &det,
            &(&(&minus[0][0] * &minus[1][1]) - &(&minus[0][1] * &minus[1][0])) / &det,
        ],
    ];
    (mat3_mul(&inv, &plus), mat3_vec(&inv, v))
}

fn cross_rat(a: &[Rat; 3], b: &[Rat; 3]) -> [Rat; 3] {
    [
        &(&a[1] * &b[2]) - &(&a[2] * &b[1]),
        &(&a[2] * &b[0]) - &(&a[0] * &b[2]),
        &(&a[0] * &b[1]) - &(&a[1] * &b[0]),
    ]
}

fn ad_pure_translation(p: &[Rat; 3], omega: &[Rat; 3], v: &[Rat; 3]) -> ([Rat; 3], [Rat; 3]) {
    let pxw = cross_rat(p, omega);
    (
        omega.clone(),
        [&pxw[0] + &v[0], &pxw[1] + &v[1], &pxw[2] + &v[2]],
    )
}

fn zero_failure_floor_exact(delta: f64, p_star: f64) -> u64 {
    let exact = delta.ln() / (-p_star).ln_1p();
    exact.floor() as u64
}

// ===========================================================================
// 1. Named unit tests: cx_385 .. cx_398 (reproduce shortcut vs truth > tol)
// ===========================================================================

#[test]
fn cx_385() {
    let (t_true, t_ref25, t_const_r) = thermal_runaway_times();
    let tol = 0.1_f64; // KA-836 abs tolerance (0.1 s)

    assert!((t_true - 33.49).abs() < 0.01, "t_true={t_true}");
    assert!((t_ref25 - 34.08).abs() < 0.01, "t_ref25={t_ref25}");
    assert!((t_const_r - 39.92).abs() < 0.01, "t_const_r={t_const_r}");
    assert!(
        (t_ref25 - t_true).abs() > tol,
        "R0-at-25C shortcut must exceed 0.1 s tolerance"
    );
    assert!(
        (t_const_r - t_true).abs() > tol,
        "constant-R shortcut must exceed 0.1 s tolerance"
    );

    let (cxs, _) = Counterexamples::load(&real_workspace_root()).expect("load counterexamples");
    let row = cxs.get("CX-385").expect("CX-385 present");
    assert!(row.case.contains("33.49") && row.case.contains("34.08") && row.case.contains("39.92"));
}

#[test]
fn cx_386() {
    let tol = 1e-5_f64; // KA-837 abs tolerance (1e-5 m)
    let cases = [
        (45.0, 0.08, 0.035234, 0.091646),
        (75.0, 0.08, 0.097872, 0.190127),
        (75.0, 0.12, 0.049643, 0.117076),
    ];
    for (m, b, exp_true, exp_wrong) in cases {
        let (_, z_true) = plate_sinkage_kpa_and_z(m, b, 0.5);
        let (_, z_wrong) = plate_sinkage_kpa_and_z(m, b, 0.7);
        assert!(
            (z_true - exp_true).abs() < tol,
            "m={m} b={b} n=0.5: z={z_true}"
        );
        assert!(
            (z_wrong - exp_wrong).abs() < tol,
            "m={m} b={b} n=0.7: z={z_wrong}"
        );
        assert!(
            (z_wrong - z_true).abs() > tol,
            "n=0.7 shortcut must exceed 1e-5 m tolerance"
        );
    }

    let (cxs, _) = Counterexamples::load(&real_workspace_root()).expect("load counterexamples");
    let row = cxs.get("CX-386").expect("CX-386 present");
    assert!(
        row.case.contains("9.16") && !row.case.contains("9.17"),
        "CX-386 must record unrounded 9.16 cm, never rounded 9.17 cm"
    );
}

#[test]
fn cx_387() {
    let mech_group: [[usize; 4]; 4] = [[0, 1, 2, 3], [1, 0, 3, 2], [2, 3, 0, 1], [3, 2, 1, 0]];
    let obs_subgroup: [[usize; 4]; 2] = [[0, 1, 2, 3], [1, 0, 3, 2]];

    let (mech_strata, mech_trans) = enumerate_contact_strata(&mech_group);
    let (obs_strata, obs_trans) = enumerate_contact_strata(&obs_subgroup);

    assert_eq!((mech_strata, mech_trans), (27, 162));
    assert_eq!((obs_strata, obs_trans), (45, 324));
    assert_ne!(
        mech_strata, obs_strata,
        "mechanical group differs from exact 45 strata"
    );
    assert_ne!(
        mech_trans, obs_trans,
        "mechanical group differs from exact 324 transitions"
    );

    let (cxs, _) = Counterexamples::load(&real_workspace_root()).expect("load counterexamples");
    let row = cxs.get("CX-387").expect("CX-387 present");
    assert!(row.rule_ids.iter().any(|r| r == "GATE-FID-09"));
    assert!(row.rule_ids.iter().any(|r| r == "C-16"));
    assert!(row.rule_ids.iter().any(|r| r == "C-09"));
}

#[test]
fn cx_388() {
    // Near-real conjugate pair z = 1 +/- 1e-7 i with certified ball radius 1e-8.
    let im = Rat::new(1, 10_000_000);
    let cert_radius = Rat::new(1, 100_000_000);
    let im_tol = Rat::new(1, 1_000_000);

    // Conjugate balls B(z, r) and B(conj(z), r) are disjoint iff |Im(z)| > r => 0 real roots.
    let true_real_count_for_pair = usize::from(!(im > cert_radius));
    let shortcut_real_count_for_pair = if im < im_tol { 2 } else { 0 };
    assert_eq!(true_real_count_for_pair, 0);
    assert_eq!(shortcut_real_count_for_pair, 2);
    assert_ne!(
        shortcut_real_count_for_pair, true_real_count_for_pair,
        "tolerance shortcut must disagree with exact conjugate-ball count"
    );

    // Saturation benchmarks: Stewart-Gough 40 real roots, 6R serial 16 real roots.
    let stewart_gough_real = 40usize;
    let serial_6r_real = 16usize;
    assert_ne!(stewart_gough_real + shortcut_real_count_for_pair, 40);
    assert_ne!(serial_6r_real + shortcut_real_count_for_pair, 16);

    let (cxs, _) = Counterexamples::load(&real_workspace_root()).expect("load counterexamples");
    let row = cxs.get("CX-388").expect("CX-388 present");
    assert!(row.label.starts_with("FACT"));
    assert_eq!(row.rerun, Some(false));
}

#[test]
fn cx_389() {
    let (_, _, m60, mu60) = wheel_lip_geometry(0.060);
    let (_, _, m75, mu75) = wheel_lip_geometry(0.075);

    // With mu = 0.70 and torque cap 1.2 N*m: only 75 mm is feasible; torque-only admits both.
    let true_admit_60 = wheel_feasible(0.060, 0.70, 1.2);
    let true_admit_75 = wheel_feasible(0.075, 0.70, 1.2);
    let shortcut_admit_60 = m60 <= 1.2;
    let shortcut_admit_75 = m75 <= 1.2;

    assert!(!true_admit_60 && true_admit_75);
    assert!(shortcut_admit_60 && shortcut_admit_75);
    assert_ne!(
        shortcut_admit_60, true_admit_60,
        "torque-only shortcut wrongly admits r = 60 mm wheel (mu_min={mu60} > 0.70, r75 mu_min={mu75})"
    );
}

#[test]
fn cx_390() {
    for (a, b) in [(4095.0_f32, 4097.0_f32), (8191.0_f32, 8193.0_f32)] {
        let true_var = centered_merge_var_f32(a, b);
        let raw_var = raw_moment_var_f32(a, b);
        assert_eq!(true_var.to_bits(), 1.0_f32.to_bits());
        assert_eq!(raw_var.to_bits(), 0.0_f32.to_bits());
        assert_ne!(
            raw_var.to_bits(),
            true_var.to_bits(),
            "raw variance shortcut must differ from bit-exact 1.0f32 on ({a}, {b})"
        );
    }
    // Verify the underlying single-precision representability loss directly:
    // 4096^2 + 1 = 16,777,217 rounds to 16,777,216 in f32; 8192^2 + 1 = 67,108,865 rounds to 67,108,864.
    assert_eq!((4096.0_f32 * 4096.0_f32 + 1.0_f32) as u64, 16_777_216);
    assert_eq!((8192.0_f32 * 8192.0_f32 + 1.0_f32) as u64, 67_108_864);

    let (cxs, _) = Counterexamples::load(&real_workspace_root()).expect("load counterexamples");
    let row = cxs.get("CX-390").expect("CX-390 present");
    assert!(row.label.starts_with("FACT"));
    assert_eq!(row.rerun, Some(false));
}

#[test]
fn cx_391() {
    let base_lo = Rat::new(60, 100);
    let base_hi = Rat::new(60, 100);
    let cand_lo = Rat::new(2, 100);
    let cand_hi = Rat::new(2 + 98, 100);
    let complete_case_rate = Rat::new(2, 2);

    assert_eq!(cand_lo, Rat::new(1, 50));
    assert_eq!(cand_hi, Rat::one());
    assert_eq!(complete_case_rate, Rat::one());

    // Exact interval verdict: intervals [0.60, 0.60] and [0.02, 1.00] overlap => no preference.
    let intervals_overlap = cand_lo <= base_hi && base_lo <= cand_hi;
    assert!(
        intervals_overlap,
        "overlapping intervals give no preference"
    );
    let true_prefers_candidate = cand_lo > base_hi;
    let shortcut_prefers_candidate = complete_case_rate > base_hi;
    assert!(!true_prefers_candidate);
    assert!(shortcut_prefers_candidate);
    assert_ne!(shortcut_prefers_candidate, true_prefers_candidate);
}

#[test]
fn cx_392() {
    let offset = |i: usize, j: usize| i + j; // strides (1, 1) on 2x2 view
    assert_eq!(offset(0, 1), 1);
    assert_eq!(offset(1, 0), 1);

    let mut seen = BTreeSet::new();
    let mut max_off = 0usize;
    let mut injective = true;
    for i in 0..2 {
        for j in 0..2 {
            let off = offset(i, j);
            max_off = max_off.max(off);
            if !seen.insert(off) {
                injective = false;
            }
        }
    }
    let bounds_only_admits = max_off < 3;
    assert!(bounds_only_admits, "bounds-only check admits view");
    assert!(!injective, "injectivity check refuses aliased view");
    assert_ne!(bounds_only_admits, injective);

    // Order-dependent stores of 7 and 11 leave distinct results at offset 1.
    let mut buf_ab = [0i32; 3];
    buf_ab[offset(0, 1)] = 7;
    buf_ab[offset(1, 0)] = 11;
    let mut buf_ba = [0i32; 3];
    buf_ba[offset(1, 0)] = 11;
    buf_ba[offset(0, 1)] = 7;
    assert_eq!(buf_ab[1], 11);
    assert_eq!(buf_ba[1], 7);
    assert_ne!(buf_ab[1], buf_ba[1]);
}

#[test]
fn cx_393() {
    let z = CRat::new(Rat::new(1, 1000), Rat::new(1001, 1000));
    let stats_z = smale_cubic_exact(&z);
    let beta = stats_z.beta_f64();
    let gamma = stats_z.gamma_f64();
    let alpha = stats_z.alpha_f64();
    let SmaleStats::K2 {
        gamma_sq, alpha_sq, ..
    } = stats_z
    else {
        panic!("expected k=2 term to dominate at z = 0.001 + 1.001i");
    };
    let bound = 1.0 / (20.0 * gamma);

    assert!((beta - 0.001412).abs() < 5e-6, "beta={beta}");
    assert!((gamma - 1.4970).abs() < 5e-4, "gamma={gamma}");
    assert!((alpha - 0.002114).abs() < 5e-6, "alpha={alpha}");
    assert!((bound - 0.03340).abs() < 5e-5, "1/(20*gamma)={bound}");

    // Certifies +i at z (alpha < 0.03), but ||z - Re z|| = 1.001 >> 1/(20*gamma) = 0.03340.
    let dist_exceeds =
        &(&(&Rat::from_int(20) * &z.im) * &(&Rat::from_int(20) * &z.im)) * &gamma_sq > Rat::one();
    assert!(alpha_sq < Rat::new(9, 10_000));
    assert!(dist_exceeds);
    let true_is_real = !dist_exceeds;

    // Shortcut evaluating alpha at Re z = 0.001 certifies 0 (a different root) and falsely calls +i real.
    let re_z = CRat::new(Rat::new(1, 1000), Rat::zero());
    let stats_re = smale_cubic_exact(&re_z);
    let SmaleStats::K3 { alpha_fourth, .. } = stats_re else {
        panic!("expected k=3 term at Re z = 0.001");
    };
    let shortcut_is_real = alpha_fourth < Rat::new(81, 100_000_000);
    assert!(!true_is_real);
    assert!(shortcut_is_real);
    assert_ne!(shortcut_is_real, true_is_real);
}

fn assert_cx394_cayley_se3() {
    let w = [Rat::zero(), Rat::zero(), Rat::from_int(2)];
    let v = [Rat::one(), Rat::zero(), Rat::zero()];
    let (r, p_true) = cayley_se3_exact(&w, &v);

    let expected_r = [
        [Rat::zero(), Rat::from_int(-1), Rat::zero()],
        [Rat::one(), Rat::zero(), Rat::zero()],
        [Rat::zero(), Rat::zero(), Rat::one()],
    ];
    let expected_p = [Rat::new(1, 2), Rat::new(1, 2), Rat::zero()];
    assert_eq!(r, expected_r);
    assert_eq!(p_true, expected_p);

    // Shortcut pairs cay(w_hat) with v unchanged => (1, 0, 0) != (1/2, 1/2, 0).
    let p_shortcut = v.clone();
    assert_ne!(p_shortcut, p_true);

    // Differential check: coupled SE(3) Cayley produces positive y-component at small eps,
    // whereas unpaired (cay(w_hat), v) leaves y = 0 identically.
    let eps = Rat::new(1, 1000);
    let (_, p_eps) = cayley_se3_exact(
        &[Rat::zero(), Rat::zero(), &w[2] * &eps],
        &[&v[0] * &eps, Rat::zero(), Rat::zero()],
    );
    assert!(p_eps[1] > Rat::zero());
}

#[test]
fn cx_394() {
    assert_cx394_cayley_se3();
}

#[test]
fn cx_394_se3_cayley_coupling() {
    assert_cx394_cayley_se3();
}

#[test]
fn cx_395() {
    let a = (Rat::zero(), Rat::one());
    let e = (Rat::zero(), Rat::new(1, 10));
    let neg_e = (-&e.1, -&e.0);
    let erode = |cell: &(Rat, Rat), err: &(Rat, Rat)| (&cell.0 - &err.0, &cell.1 - &err.1);

    let truth = erode(&a, &neg_e);
    let shortcut = erode(&a, &e);
    assert_eq!(truth, (Rat::new(1, 10), Rat::one()));
    assert_eq!(shortcut, (Rat::zero(), Rat::new(9, 10)));
    assert_ne!(shortcut, truth);

    // Shortcut admits 0.05 (whose measurement can be -0.05 < 0) and rejects 0.95.
    let x_unsafe = Rat::new(1, 20);
    assert!(x_unsafe >= shortcut.0 && x_unsafe <= shortcut.1);
    assert!(&x_unsafe - &e.1 < a.0);

    let x_valid = Rat::new(19, 20);
    assert!(x_valid > shortcut.1);
    assert!(&x_valid - &e.1 >= a.0 && &x_valid - &e.0 <= a.1);
}

#[test]
fn cx_396() {
    let h = 3.0_f32;
    let b = 1.0_f32;
    let x_hat = b / h;
    let r_hat = b - h * x_hat;

    assert_eq!(x_hat.to_bits(), 0x3EAAAAAB_u32);
    assert_eq!(r_hat.to_bits(), 0.0_f32.to_bits());

    let true_err = (f64::from(x_hat) - 1.0_f64 / 3.0_f64).abs();
    let u = 2.0_f64.powi(-24);
    let gamma_2 = (2.0 * u) / (1.0 - 2.0 * u);
    let rho = gamma_2 * (f64::from(h.abs()) * f64::from(x_hat.abs()) + f64::from(b.abs()));
    let true_bound = (f64::from(r_hat.abs()) + rho) / 3.0_f64;
    let shortcut_bound = f64::from(r_hat.abs()) / 3.0_f64;

    assert!((true_err - 9.934e-9).abs() < 1e-11, "true_err={true_err:e}");
    assert!((rho - 2.384e-7).abs() < 1e-9, "rho={rho:e}");
    assert!(
        (true_bound - 7.947e-8).abs() < 1e-10,
        "bound={true_bound:e}"
    );
    assert_eq!(shortcut_bound, 0.0);
    assert!(true_bound > true_err);
    assert!(shortcut_bound < true_err);
    // Relative discrepancy is 100%, far exceeding KA-847's 2-significant-digit tolerance.
    assert!((true_bound - shortcut_bound).abs() / true_bound > 0.5);
}

#[test]
fn cx_397() {
    let h_l = Rat::one();
    let h_r = Rat::zero();
    let h_l3 = &(&h_l * &h_l) * &h_l;
    let h_r3 = &(&h_r * &h_r) * &h_r;

    let arith = &(&h_l3 + &h_r3) / &Rat::from_int(2);
    let harm = &(&(&Rat::from_int(2) * &h_l3) * &h_r3) / &(&h_l3 + &h_r3);
    let geom_sq = &h_l3 * &h_r3;

    assert_eq!(arith, Rat::new(1, 2));
    assert_eq!(harm, Rat::zero());
    assert_eq!(geom_sq, Rat::zero());

    // Relative error is 100% > 2% (KA-848 rel = 0.02 tolerance).
    let rel_err = (&arith - &harm).abs();
    let tol = &arith * &Rat::new(2, 100);
    assert!(rel_err > tol);
}

#[test]
fn cx_398() {
    let p_12 = [Rat::one(), Rat::zero(), Rat::zero()];
    let p_21 = [-&p_12[0], -&p_12[1], -&p_12[2]];
    let delta1_w = [Rat::zero(), Rat::zero(), Rat::new(1, 100)];
    let delta1_v = [Rat::zero(), Rat::zero(), Rat::zero()];

    let (_, av_true) = ad_pure_translation(&p_21, &delta1_w, &delta1_v);
    let r12_v_true = [-&av_true[0], -&av_true[1], -&av_true[2]];
    let (_, av_wrong) = ad_pure_translation(&p_12, &delta1_w, &delta1_v);
    let r12_v_wrong = [-&av_wrong[0], -&av_wrong[1], -&av_wrong[2]];

    assert_eq!(r12_v_true, [Rat::zero(), Rat::new(-1, 100), Rat::zero()]);
    assert_eq!(r12_v_wrong, [Rat::zero(), Rat::new(1, 100), Rat::zero()]);
    assert_ne!(
        r12_v_wrong, r12_v_true,
        "Ad(T_12) shortcut flips sign on exact KA-849 linear residual"
    );
}

// ===========================================================================
// 2. CX-399 & CX-400 loader rule enforcement + precision/count tests
// ===========================================================================

#[test]
fn cx_399_boundary_rejected() {
    let ws = real_workspace_root();
    let gates =
        GateRegistry::parse_str(&synthetic_gate_toml("GATE-GAUNT-01", "NC-9399"), GATES_PATH)
            .expect("parse synthetic gate");

    // All three boundary behaviours cited by CX-399 must be rejected `boundary-not-control`
    // by BD-025's control loader when `removed_check` is absent.
    for (defect, expect) in [
        (
            "A 4 mm film of water is refused at the 2.5 mm stability limit",
            "request is refused with FROB-REF-307",
        ),
        (
            "with a 29 m budget the witness is rejected at the limit",
            "witness is rejected",
        ),
        (
            "a tree refuses localization at the limit",
            "a tree refuses localization",
        ),
    ] {
        let bad_toml = format!(
            "schema = \"frob.gauntlet.controls/1\"\n\n\
             [[control]]\n\
             id = \"NC-9399\"\n\
             seed = \"CX-399\"\n\
             gate = [\"GATE-GAUNT-01\"]\n\
             kind = \"planted-input\"\n\
             target = \"N38b-04:cx-399\"\n\
             defect = \"{defect}\"\n\
             expect = \"{expect}\"\n\
             fixture = \"cx-399\"\n\
             due = \"M0\"\n\
             state = \"runnable\"\n"
        );
        let errs = load_and_validate_controls(&bad_toml, CONTROLS_PATH, None, &gates, &ws)
            .expect_err("boundary-only control without removed_check must be rejected");
        assert!(
            errs.iter()
                .any(|f| f.reason == ControlReason::BoundaryNotControl && f.record == "NC-9399"),
            "expected boundary-not-control for `{defect}`, got {errs:?}"
        );
    }

    // Conversely, a real defect naming `removed_check` (and CX-399's own seeded meta-control
    // targeting BD-025's loader) is accepted cleanly.
    let good_toml = "schema = \"frob.gauntlet.controls/1\"\n\n\
         [[control]]\n\
         id = \"NC-9399\"\n\
         seed = \"CX-399\"\n\
         gate = [\"GATE-GAUNT-01\"]\n\
         kind = \"planted-input\"\n\
         target = \"frob-conformance::controls::load_and_validate\"\n\
         defect = \"remove stability limit check so 4 mm film is accepted\"\n\
         expect = \"fails to refuse 4 mm film instead of FROB-REF-307\"\n\
         fixture = \"cx-399\"\n\
         removed_check = \"film thickness stability limit check (2.5 mm)\"\n\
         due = \"M0\"\n\
         state = \"runnable\"\n";
    load_and_validate_controls(good_toml, CONTROLS_PATH, None, &gates, &ws)
        .expect("control naming removed_check must pass BD-025 loader");
}

#[test]
fn cx_400_safe_side_flagged() {
    let ws = real_workspace_root();
    let exact = zero_failure_exact_episodes(0.05, 1e-4);
    let safe_side_approx = zero_failure_approx_floor_episodes(0.05, 1e-4);
    let unsafe_side_floor = zero_failure_floor_exact(0.05, 1e-4);
    assert_eq!(exact, 29_956);
    assert_eq!(safe_side_approx, 29_957);
    assert_eq!(unsafe_side_floor, 29_955);
    assert!(safe_side_approx >= exact);

    // (1 - 1e-4)^29,955 = 0.0500041 > 0.05 (violates delta = 0.05), while 29,956 and 29,957 stay <= 0.05.
    let p_tail_29955 = (1.0_f64 - 1e-4_f64).powi(29_955);
    let p_tail_29956 = (1.0_f64 - 1e-4_f64).powi(29_956);
    let p_tail_29957 = (1.0_f64 - 1e-4_f64).powi(29_957);
    assert!(
        (p_tail_29955 - 0.0500041).abs() < 1e-7,
        "(1 - 1e-4)^29955 = {p_tail_29955:.9}"
    );
    assert!(p_tail_29955 > 0.05, "29,955 must fail delta = 0.05");
    assert!(p_tail_29956 <= 0.05, "29,956 must satisfy delta = 0.05");
    assert!(p_tail_29957 <= 0.05, "29,957 errs on the safe side");

    // N38b-28 Rule 3 (`cannot-fail`): 29,957 >= 29,956 is rejected, 29,955 is accepted.
    let counting_row = Row {
        id: "KA-998".to_owned(),
        section: "§38.11".to_owned(),
        owner: "GATE-GAUNT-01".to_owned(),
        fixture: "zero-failure-count".to_owned(),
        same_as: String::new(),
        case: "zero-failure episode count at delta = 0.05, p_star = 1e-4".to_owned(),
        truth: Truth {
            kind: "exact".to_owned(),
            value: Value::Int(29_956),
        },
        tolerance: Tolerance::Exact,
        tier: "G0".to_owned(),
        sites: vec!["host".to_owned()],
        control: ControlCell {
            text: "undercount by 1 (29,955)".to_owned(),
            nc: Vec::new(),
            removed_check: None,
        },
        derivation: String::new(),
        label: "DESIGN".to_owned(),
        due: "M0".to_owned(),
        printed: String::new(),
        slug: String::new(),
        amendment: String::new(),
        formula: String::new(),
        constants: std::collections::BTreeMap::new(),
        safe: Some(Safe::Higher),
    };

    let err = check_planted_value_against_row("NC-9400", "29,957", &counting_row)
        .expect_err("safe-side 29,957 >= 29,956 must be flagged cannot-fail");
    assert_eq!(err.reason, ControlReason::CannotFail);
    assert!(
        err.detail.contains("29,957") && err.detail.contains("29956"),
        "cannot-fail must print both numbers: {}",
        err.detail
    );

    let ok = check_planted_value_against_row("NC-9400", "29,955", &counting_row)
        .expect("unsafe-side 29,955 < 29,956 must be accepted");
    assert_eq!(ok.gap_exact, "1");

    // Full control loader enforcement via `load_and_validate_with_known_answers`.
    let gates =
        GateRegistry::parse_str(&synthetic_gate_toml("GATE-GAUNT-01", "NC-9400"), GATES_PATH)
            .expect("parse gate");
    let ka_toml = "schema = \"frob.gauntlet.known-answers/1\"\n\n\
         [[ka]]\n\
         id = \"KA-998\"\n\
         section = \"§38.11\"\n\
         owner = \"GATE-GAUNT-01\"\n\
         fixture = \"zero-failure-count\"\n\
         same_as = \"\"\n\
         case = \"zero-failure episode count at delta = 0.05, p_star = 1e-4\"\n\
         truth = { kind = \"exact\", value = 29956 }\n\
         tolerance = { kind = \"exact\" }\n\
         tier = \"G0\"\n\
         sites = [\"host\"]\n\
         control = { text = \"undercount by 1 (29,955)\", nc = [] }\n\
         derivation = \"\"\n\
         label = \"DESIGN\"\n\
         due = \"M0\"\n\
         printed = \"\"\n\
         slug = \"\"\n\
         safe = \"higher\"\n";
    let ka = KnownAnswers::parse_str(ka_toml, "synthetic_ka.toml").expect("parse synthetic KA");

    let ctrl_safe_side = "schema = \"frob.gauntlet.controls/1\"\n\n\
         [[control]]\n\
         id = \"NC-9400\"\n\
         seed = \"KA-998\"\n\
         gate = [\"GATE-GAUNT-01\"]\n\
         kind = \"mutation\"\n\
         target = \"N38b-04:cx-400\"\n\
         defect = \"use floor(ln(1/delta)/p_star) = 29,957\"\n\
         expect = \"reports 29,957 episodes where 29956 is required\"\n\
         feature = \"cx-400\"\n\
         due = \"M0\"\n\
         state = \"runnable\"\n";
    let loader_errs = load_and_validate_with_known_answers(
        ctrl_safe_side,
        CONTROLS_PATH,
        None,
        &gates,
        Some(&ka),
        &ws,
    )
    .expect_err("loader must reject safe-side 29,957 control");
    assert!(
        loader_errs
            .iter()
            .any(|f| f.reason == ControlReason::CannotFail
                && f.detail.contains("29,957")
                && f.detail.contains("29956")),
        "expected CannotFail printing 29,957 and 29956, got {loader_errs:?}"
    );

    let ctrl_unsafe_side = ctrl_safe_side.replace(
        "reports 29,957 episodes where 29956 is required",
        "reports 29,955 episodes where 29956 is required",
    );
    load_and_validate_with_known_answers(
        &ctrl_unsafe_side,
        CONTROLS_PATH,
        None,
        &gates,
        Some(&ka),
        &ws,
    )
    .expect("unsafe-side 29,955 control must pass loader");
}

#[test]
fn cx_386_widths() {
    // 45 kg on 8 cm wide tracks gives p = 5.01648 kPa and z = 3.52 cm (n = 0.5).
    let (p_45_8_kpa, z_45_8_n05) = plate_sinkage_kpa_and_z(45.0, 0.08, 0.5);
    assert!(
        (p_45_8_kpa - 5.01648).abs() < 1e-5,
        "p_45_8_kpa={p_45_8_kpa:.6}"
    );
    assert!(
        (z_45_8_n05 - 0.035234).abs() < 1e-5,
        "z_45_8_n05={z_45_8_n05:.6}"
    );
    assert_eq!(format!("{:.2}", z_45_8_n05 * 100.0), "3.52");

    // n = 0.7 computed from unrounded p gives 0.091646, 0.190127, 0.117076 m (to 1e-5 m)
    // and prints 9.16, 19.01, 11.71 cm.
    let expected = [
        (45.0, 0.08, 0.091646_f64, "9.16"),
        (75.0, 0.08, 0.190127_f64, "19.01"),
        (75.0, 0.12, 0.117076_f64, "11.71"),
    ];
    for (m, b, exp_m, exp_cm) in expected {
        let (_, z_m) = plate_sinkage_kpa_and_z(m, b, 0.7);
        assert!(
            (z_m - exp_m).abs() < 1e-5,
            "m={m} b={b}: z_m={z_m:.6} expected {exp_m:.6}"
        );
        assert_eq!(format!("{:.2}", z_m * 100.0), exp_cm);
    }

    // Rounding p to 5.017 kPa before raising to 1/0.7 produces 0.091660 m -> prints 9.17 cm,
    // which exceeds the 1e-5 m tolerance against unrounded 0.091646 m and is rejected.
    let mod8 = CX386_KC / 0.08 + CX386_KPHI;
    let z_from_rounded_p = (5.017_f64 / mod8).powf(1.0 / 0.7);
    let (_, z_from_unrounded_p) = plate_sinkage_kpa_and_z(45.0, 0.08, 0.7);
    assert_eq!(format!("{:.2}", z_from_rounded_p * 100.0), "9.17");
    assert_ne!(
        format!("{:.2}", z_from_rounded_p * 100.0),
        format!("{:.2}", z_from_unrounded_p * 100.0)
    );
    assert!(
        (z_from_rounded_p - z_from_unrounded_p).abs() > 1e-5,
        "prematurely rounded pressure shifts sinkage beyond 1e-5 m"
    );
}

#[test]
fn cx_389_radii() {
    let (a60, b60, m60, mu60) = wheel_lip_geometry(0.060);
    let (a75, b75, m75, mu75) = wheel_lip_geometry(0.075);

    assert!(
        (a60 * 1000.0 - 36.000).abs() < 5e-4,
        "a60_mm={:.6}",
        a60 * 1000.0
    );
    assert!((b60 * 1000.0 - 48.0).abs() < 1e-9);
    assert!((m60 - 0.900).abs() < 5e-4, "m60={m60:.6}");
    assert!((mu60 - 0.7500).abs() < 5e-5, "mu60={mu60:.6}");

    assert!(
        (a75 * 1000.0 - 40.694).abs() < 5e-4,
        "a75_mm={:.6}",
        a75 * 1000.0
    );
    assert!((b75 * 1000.0 - 63.0).abs() < 1e-9);
    assert!((m75 - 1.017).abs() < 5e-4, "m75={m75:.6}");
    assert!((mu75 - 0.6459).abs() < 5e-5, "mu75={mu75:.6}");
}

#[test]
fn cx_400_counts() {
    let delta = 0.05_f64;
    let p_star = 1e-4_f64;

    let ceil_exact = (delta.ln() / (-p_star).ln_1p()).ceil() as u64;
    let floor_approx = ((1.0 / delta).ln() / p_star).floor() as u64;
    let floor_exact = (delta.ln() / (-p_star).ln_1p()).floor() as u64;

    assert_eq!(ceil_exact, 29_956);
    assert_eq!(zero_failure_exact_episodes(delta, p_star), 29_956);
    assert_eq!(floor_approx, 29_957);
    assert_eq!(zero_failure_approx_floor_episodes(delta, p_star), 29_957);
    assert_eq!(floor_exact, 29_955);
    assert_eq!(zero_failure_floor_exact(delta, p_star), 29_955);
}

// ===========================================================================
// 3. Seeding, join completeness, printout parity, and KA-836..KA-849 reuse
// ===========================================================================

#[test]
fn sixteen_entries_seeded() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load live counterexamples.toml");
    let report = validate_cx(&cxs, &CxValidationOptions::for_root(&ws))
        .expect("live counterexamples.toml must validate cleanly");
    assert!(report.is_ok());

    // Confirm docs/registers/COUNTEREXAMPLES.md matches catalogue::print byte-for-byte.
    let cx_raw = fs::read(ws.join(COUNTEREXAMPLES_PATH)).expect("read counterexamples.toml");
    let rendered = print_counterexamples_md(&cx_raw).expect("render COUNTEREXAMPLES.md");
    let committed = fs::read_to_string(ws.join(COUNTEREXAMPLES_PRINTOUT_PATH))
        .expect("read COUNTEREXAMPLES.md");
    assert_eq!(
        committed, rendered,
        "docs/registers/COUNTEREXAMPLES.md drifted from counterexamples.toml"
    );

    // Check all 16 records exist with exact metadata, no slug, and FACT rerun = false on CX-388 & CX-390.
    for spec in &GAUNTLET_CX_SPECS {
        let entry = cxs
            .get(spec.id)
            .unwrap_or_else(|| panic!("missing {}", spec.id));
        assert!(entry.numeric, "{} must be numeric", spec.id);
        assert_eq!(entry.plan_case, PlanCase::Numbers, "{} plan_case", spec.id);
        assert!(
            entry.case_supplied_by.is_empty(),
            "{} case_supplied_by",
            spec.id
        );
        assert!(entry.same_as.is_empty(), "{} same_as", spec.id);
        assert!(
            entry.slug.as_deref().is_none_or(|s| s.trim().is_empty()),
            "{} was numbered from a reserved block and must keep no slug",
            spec.id
        );
        assert!(
            entry.defined_in.starts_with(spec.defined_in_prefix),
            "{} defined_in `{}` should start with `{}`",
            spec.id,
            entry.defined_in,
            spec.defined_in_prefix
        );
        assert_eq!(entry.control_kind, spec.kind, "{} control_kind", spec.id);
        assert_eq!(entry.due.as_deref(), Some(spec.due), "{} due", spec.id);
        assert!(
            entry.rule_ids.iter().any(|r| r == spec.gate),
            "{} rule_ids {:?} must contain {}",
            spec.id,
            entry.rule_ids,
            spec.gate
        );
        assert_eq!(entry.plant.len(), 1, "{} must declare 1 plant", spec.id);
        assert_eq!(entry.plant[0].id, spec.plant_id, "{} plant id", spec.id);
        if spec.is_fact {
            assert!(entry.label.starts_with("FACT"), "{} must be FACT", spec.id);
            assert_eq!(
                entry.rerun,
                Some(false),
                "{} FACT must carry rerun=false",
                spec.id
            );
        } else {
            assert_eq!(entry.label, "DESIGN", "{} must be DESIGN", spec.id);
            assert_eq!(entry.rerun, None, "{} DESIGN must omit rerun", spec.id);
        }
    }

    // Seed twice on an isolated scratch copy and verify 16 seeded NCs, exact gates/kinds,
    // obligations on CX-388 & CX-390, BD-025 loader cleanliness, D0 idempotency, and PO-GAUNT-03 join.
    let tmp = scratch_dir("sixteen_seeded");
    clone_registries_to_scratch(&ws, &tmp);
    let r1 = seed_tree(&tmp, None).expect("seed scratch pass 1");
    let r2 = seed_tree(&tmp, None).expect("seed scratch pass 2");
    assert!(
        r2.is_noop(),
        "second seeding pass must be a strict D0 no-op"
    );

    let ctrl_by_id: BTreeMap<&str, _> = r1.controls.iter().map(|c| (c.id.as_str(), c)).collect();
    for spec in &GAUNTLET_CX_SPECS {
        let nc_id = r1
            .seed_map
            .get(spec.id, spec.plant_id)
            .unwrap_or_else(|| panic!("{} ({}) missing in seed_map", spec.id, spec.plant_id));
        let ctrl = ctrl_by_id
            .get(nc_id)
            .unwrap_or_else(|| panic!("{} mapped to missing control {nc_id}", spec.id));
        assert_eq!(ctrl.seed, spec.id, "{} seeded control seed", spec.id);
        assert_eq!(ctrl.kind, spec.kind, "{} seeded control kind", spec.id);
        assert_eq!(
            ctrl.gate,
            vec![spec.gate.to_owned()],
            "{} seeded control gate",
            spec.id
        );
        assert_eq!(
            ctrl.due.as_deref(),
            Some(spec.due),
            "{} seeded due",
            spec.id
        );
        let expected_state = if spec.is_fact {
            ControlState::Obligation
        } else {
            ControlState::Runnable
        };
        assert_eq!(ctrl.state, expected_state, "{} seeded state", spec.id);
        if spec.kind == ControlKind::Mutation {
            assert_eq!(
                ctrl.feature.as_deref(),
                Some(spec.feature_or_fixture),
                "{} seeded feature",
                spec.id
            );
        } else {
            assert_eq!(
                ctrl.fixture.as_deref(),
                Some(spec.feature_or_fixture),
                "{} seeded fixture",
                spec.id
            );
        }
    }

    // PO-GAUNT-03 completeness join must pass on the seeded scratch tree.
    let join_rep = join_tree(&tmp, JoinOptions::default()).expect("run join_tree");
    assert!(
        join_rep.is_ok(),
        "PO-GAUNT-03 join failed after seeding CX-385..CX-400:\n{}",
        join_rep.format_summary()
    );

    // BD-025 control loader must accept the entire seeded controls.toml.
    let gates = GateRegistry::load(&tmp).expect("load gates");
    let ctrl_raw = fs::read_to_string(tmp.join(CONTROLS_PATH)).expect("read seeded controls.toml");
    load_and_validate_controls(&ctrl_raw, CONTROLS_PATH, None, &gates, &ws)
        .expect("BD-025 loader must accept seeded controls including CX-385..CX-400");
}

#[test]
fn adopted_rows_reuse_cx_controls() {
    let ws = real_workspace_root();
    let tmp = scratch_dir("adopted_reuse");
    clone_registries_to_scratch(&ws, &tmp);

    let r1 = seed_tree(&tmp, None).expect("seed scratch");
    let (ka, _) = KnownAnswers::load(&tmp).expect("reload seeded known_answers.toml");

    let mut cx_ncs = BTreeMap::new();
    for spec in &GAUNTLET_CX_SPECS {
        let Some(ka_id) = spec.ka_id else {
            continue;
        };
        let cx_nc = r1
            .seed_map
            .get(spec.id, spec.plant_id)
            .unwrap_or_else(|| panic!("missing CX seed_map for {}", spec.id));
        let ka_nc = r1
            .seed_map
            .get(ka_id, spec.plant_id)
            .unwrap_or_else(|| panic!("missing KA seed_map for {ka_id} ({})", spec.plant_id));
        assert_eq!(
            ka_nc, cx_nc,
            "{ka_id} must reuse {}'s NC ({cx_nc}) for plant {}",
            spec.id, spec.plant_id
        );

        let ka_row = ka
            .get(ka_id)
            .unwrap_or_else(|| panic!("missing row {ka_id}"));
        assert!(
            ka_row.control.nc.iter().any(|id| id == cx_nc),
            "{ka_id} control.nc {:?} must list {}'s seeded NC {cx_nc}",
            ka_row.control.nc,
            spec.id
        );

        // No control in controls.toml may carry `seed = KA-836..KA-849` with this plant.
        let dup_ka_controls: Vec<_> = r1
            .controls
            .iter()
            .filter(|c| {
                c.seed == ka_id
                    && (c.target == spec.plant_id
                        || c.feature.as_deref() == Some(spec.feature_or_fixture)
                        || c.fixture.as_deref() == Some(spec.feature_or_fixture))
            })
            .map(|c| c.id.clone())
            .collect();
        assert!(
            dup_ka_controls.is_empty(),
            "{ka_id} gained duplicate KA-seeded control(s) {dup_ka_controls:?} for plant {}",
            spec.plant_id
        );
        cx_ncs.insert(ka_id, cx_nc.to_owned());
    }
    assert_eq!(
        cx_ncs.len(),
        14,
        "all 14 adopted rows KA-836..KA-849 must reuse CX controls"
    );
}

// ===========================================================================
// 4. E2E verifier invoked by `scripts/e2e/registry_n38_cx.sh`
// ===========================================================================

fn verify_gauntlet_cx_tree(
    root: &Path,
) -> Result<(usize, usize, usize, BTreeMap<String, usize>), String> {
    let (cxs, _) =
        Counterexamples::load(root).map_err(|e| format!("load counterexamples.toml: {e}"))?;
    let gates = GateRegistry::load(root).map_err(|e| format!("load registries/gates.toml: {e}"))?;

    // 1. Catalogue schema + plant + allocation validation (catches `drop-plant`).
    let val_rep = validate_cx(&cxs, &CxValidationOptions::for_root(root))
        .map_err(|errs| format!("counterexamples validation failed: {errs:?}"))?;
    if !val_rep.is_ok() {
        return Err(format!("validation errors: {:?}", val_rep.errors));
    }

    // 2. Verify all 16 entries exist, name real gates (catches `unknown-gate`), and CX-386 keeps
    //    the unrounded 9.16 cm literal (catches `digit-changed`).
    for spec in &GAUNTLET_CX_SPECS {
        let entry = cxs
            .get(spec.id)
            .ok_or_else(|| format!("missing entry {}", spec.id))?;
        if entry.plant.is_empty() {
            return Err(format!(
                "reason=plant-missing {}: plant list is empty",
                spec.id
            ));
        }
        for rid in &entry.rule_ids {
            if (rid.starts_with("GATE-") || rid.starts_with("KILL-") || rid.starts_with("INT-"))
                && !gates.is_control_target(rid)
            {
                return Err(format!(
                    "reason=unknown-gate {}: rule_ids names unknown gate `{rid}`",
                    spec.id
                ));
            }
        }
        for p in &entry.plant {
            if let Some(ref pgates) = p.gates {
                for g in pgates {
                    if !gates.is_control_target(g) {
                        return Err(format!(
                            "reason=unknown-gate {}: plant `{}` names unknown gate `{g}`",
                            spec.id, p.id
                        ));
                    }
                }
            }
        }
    }

    let cx386 = cxs.get("CX-386").ok_or("missing CX-386")?;
    let (_, z_45_8_n07) = plate_sinkage_kpa_and_z(45.0, 0.08, 0.7);
    let expected_cm = format!("{:.2}", z_45_8_n07 * 100.0);
    if expected_cm != "9.16" || !cx386.case.contains("9.16") || cx386.case.contains("9.17") {
        return Err(format!(
            "plant=digit-changed CX-386: expected unrounded `{expected_cm}` cm (not 9.17) in case `{}`",
            cx386.case
        ));
    }

    // 3. Seed an isolated sub-scratch cloned from `root` (never mutating the caller's live tree).
    let tmp = scratch_dir("e2e_verify");
    clone_registries_to_scratch(root, &tmp);
    let r1 = seed_tree(&tmp, None).map_err(|e| format!("seed_tree pass 1 failed: {e}"))?;
    let r2 = seed_tree(&tmp, None).map_err(|e| format!("seed_tree pass 2 failed: {e}"))?;
    if !r2.is_noop() {
        return Err("second seeding pass was not a no-op".to_owned());
    }
    if !r1.findings.findings.is_empty() {
        for f in &r1.findings.findings {
            if GAUNTLET_CX_SPECS.iter().any(|s| s.id == f.entry) {
                return Err(format!("seeding finding on {}: {f:?}", f.entry));
            }
        }
    }

    // 4. Verify all 16 seeded controls, gate counts, obligation count, and single-control reuse
    //    across KA-836..KA-849 (catches `second-control` with seed KA-840 and CX-389's plant).
    let (ka, _) = KnownAnswers::load(&tmp).map_err(|e| format!("load seeded KA: {e}"))?;
    let ctrl_by_id: BTreeMap<&str, _> = r1.controls.iter().map(|c| (c.id.as_str(), c)).collect();
    let mut gate_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut obligations = 0usize;
    let mut reused = 0usize;

    for spec in &GAUNTLET_CX_SPECS {
        let cx_nc = r1
            .seed_map
            .get(spec.id, spec.plant_id)
            .ok_or_else(|| format!("reason=unmatched-seed {}: not mapped in seed_map", spec.id))?;
        let ctrl = ctrl_by_id
            .get(cx_nc)
            .ok_or_else(|| format!("missing seeded control {cx_nc} for {}", spec.id))?;
        if ctrl.state == ControlState::Obligation {
            obligations += 1;
        }
        for g in &ctrl.gate {
            *gate_counts.entry(g.clone()).or_insert(0) += 1;
        }

        if let Some(ka_id) = spec.ka_id {
            let ka_nc = r1
                .seed_map
                .get(ka_id, spec.plant_id)
                .ok_or_else(|| format!("missing seed_map for {ka_id}:{}", spec.plant_id))?;
            if ka_nc != cx_nc {
                return Err(format!(
                    "plant=second-control {ka_id}: mapped to {ka_nc} instead of {}'s control {cx_nc}",
                    spec.id
                ));
            }
            let ka_row = ka
                .get(ka_id)
                .ok_or_else(|| format!("missing known-answer row {ka_id}"))?;
            if !ka_row.control.nc.iter().any(|id| id == cx_nc) {
                return Err(format!(
                    "plant=second-control {ka_id}: control.nc {:?} omits {}'s {cx_nc}",
                    ka_row.control.nc, spec.id
                ));
            }
            for c in &r1.controls {
                if c.seed == ka_id
                    && (c.target == spec.plant_id
                        || c.feature.as_deref() == Some(spec.feature_or_fixture)
                        || c.fixture.as_deref() == Some(spec.feature_or_fixture))
                {
                    return Err(format!(
                        "plant=second-control {ka_id}: duplicate control `{}` shares plant `{}` with {}",
                        c.id, spec.plant_id, spec.id
                    ));
                }
            }
            reused += 1;
        }
    }

    // Also reject any raw controls.toml duplicate even if it wasn't mapped in seed_map.
    let (raw_controls, _) = Controls::load(root).map_err(|e| format!("load controls.toml: {e}"))?;
    for spec in &GAUNTLET_CX_SPECS {
        if let Some(ka_id) = spec.ka_id {
            for c in raw_controls.all() {
                if c.seed == ka_id
                    && (c.target == spec.plant_id
                        || c.feature.as_deref() == Some(spec.feature_or_fixture)
                        || c.fixture.as_deref() == Some(spec.feature_or_fixture))
                {
                    return Err(format!(
                        "plant=second-control {ka_id}: raw controls.toml has duplicate `{}` on plant `{}`",
                        c.id, spec.plant_id
                    ));
                }
            }
        }
    }

    // 5. Run PO-GAUNT-03 join on the seeded scratch tree.
    let join_rep = join_tree(&tmp, JoinOptions::default())?;
    if !join_rep.is_ok() {
        return Err(format!(
            "PO-GAUNT-03 join failed:\n{}",
            join_rep.format_summary()
        ));
    }

    Ok((GAUNTLET_CX_SPECS.len(), reused, obligations, gate_counts))
}

#[test]
#[ignore = "E2E verifier invoked by scripts/e2e/registry_n38_cx.sh via --ignored gauntlet_cx_e2e_check"]
#[allow(clippy::print_stdout)]
fn gauntlet_cx_e2e_check() {
    let root = active_root();
    match verify_gauntlet_cx_tree(&root) {
        Ok((entries, reused, obligations, gate_counts)) => {
            for gate in ["GATE-GAUNT-01", "GATE-FID-09", "GATE-GAUNT-11"] {
                let cnt = gate_counts.get(gate).copied().unwrap_or(0);
                println!("GAUNTLET_CX_GATE gate={gate} controls={cnt}");
            }
            println!(
                "GAUNTLET_CX_SUMMARY entries={entries} controls_seeded={entries} controls_reused={reused} obligations={obligations} gates_covered={}",
                gate_counts.len()
            );
        }
        Err(msg) => {
            panic!(
                "gauntlet_cx_e2e_check failed (scratch={}): {msg}",
                root.display()
            );
        }
    }
}
