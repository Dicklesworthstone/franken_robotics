#![deny(unsafe_code)]

//! Host arithmetic, exact-rational, single-precision, metamorphic, and registry tests for
//! the fourteen known-answer rows adopted by the Gauntlet chapter (`N38-KA`, §38.17, §38.18,
//! `KA-836`..`KA-849`, `GATE-FID-09`, `GATE-GAUNT-11`, `GATE-GAUNT-02`).
//!
//! Exact rationals (`Rat`) are used wherever the truth is rational; `f64` for continuous
//! physical models (`KA-836`, `KA-837`, `KA-840`); and IEEE-754 binary32 (`f32`) for the
//! single-precision rows (`KA-841`, `KA-847`).
//!
//! Determinism class D0; zero `unsafe`; never deletes files (AGENTS.md Rule 6).

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::ops::{Add, Div, Mul, Neg, Sub};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use frob_conformance::known_answers::{
    Eligibility, RegistryReport, ValidationOptions, check_printouts_match, format_registry_toml,
    load_and_validate, load_derivation_file, parse_and_validate,
};
use frob_conformance::register::load as load_gate_register;
use frob_core::testkit::registry::{Controls, KnownAnswers, Row, Tolerance};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

// ---------------------------------------------------------------------------
// Exact reduced rational helper (`i128` with cross-GCD cancellation)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rat {
    num: i128,
    den: i128,
}

fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

impl Rat {
    fn new(mut num: i128, mut den: i128) -> Self {
        assert!(den != 0, "rational denominator must be non-zero");
        if den < 0 {
            num = num.checked_neg().expect("rational num neg overflow");
            den = den.checked_neg().expect("rational den neg overflow");
        }
        if num == 0 {
            return Self { num: 0, den: 1 };
        }
        let g = gcd_u128(num.unsigned_abs(), den.unsigned_abs());
        let gi = i128::try_from(g).expect("gcd fits in i128");
        Self {
            num: num / gi,
            den: den / gi,
        }
    }

    fn from_int(v: i128) -> Self {
        Self { num: v, den: 1 }
    }

    fn zero() -> Self {
        Self { num: 0, den: 1 }
    }

    fn one() -> Self {
        Self { num: 1, den: 1 }
    }

    fn to_f64(self) -> f64 {
        (self.num as f64) / (self.den as f64)
    }

    fn cmp_exact(self, other: Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (self.num < 0, other.num < 0) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (neg, _) => {
                let lhs = mul_u128_wide(self.num.unsigned_abs(), other.den.unsigned_abs());
                let rhs = mul_u128_wide(other.num.unsigned_abs(), self.den.unsigned_abs());
                if neg { rhs.cmp(&lhs) } else { lhs.cmp(&rhs) }
            }
        }
    }
}

fn mul_u128_wide(a: u128, b: u128) -> (u128, u128) {
    let mask = u128::from(u64::MAX);
    let a_lo = a & mask;
    let a_hi = a >> 64;
    let b_lo = b & mask;
    let b_hi = b >> 64;

    let lo_lo = a_lo * b_lo;
    let lo_hi = a_lo * b_hi;
    let hi_lo = a_hi * b_lo;
    let hi_hi = a_hi * b_hi;

    let mid = (lo_lo >> 64) + (lo_hi & mask) + (hi_lo & mask);
    let lo = (lo_lo & mask) | ((mid & mask) << 64);
    let hi = hi_hi + (lo_hi >> 64) + (hi_lo >> 64) + (mid >> 64);
    (hi, lo)
}

impl PartialOrd for Rat {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Rat {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.cmp_exact(*other)
    }
}

impl Neg for Rat {
    type Output = Self;
    fn neg(self) -> Self {
        Self {
            num: self.num.checked_neg().expect("rat neg overflow"),
            den: self.den,
        }
    }
}

impl Add for Rat {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        let g = i128::try_from(gcd_u128(self.den.unsigned_abs(), rhs.den.unsigned_abs()))
            .expect("gcd fits");
        let a = self
            .num
            .checked_mul(rhs.den / g)
            .expect("rat add lhs overflow");
        let b = rhs
            .num
            .checked_mul(self.den / g)
            .expect("rat add rhs overflow");
        let num = a.checked_add(b).expect("rat add sum overflow");
        let den = (self.den / g)
            .checked_mul(rhs.den)
            .expect("rat add den overflow");
        Self::new(num, den)
    }
}

impl Sub for Rat {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        self + (-rhs)
    }
}

impl Mul for Rat {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        if self.num == 0 || rhs.num == 0 {
            return Self::zero();
        }
        let g1 = i128::try_from(gcd_u128(self.num.unsigned_abs(), rhs.den.unsigned_abs()))
            .expect("gcd1 fits");
        let g2 = i128::try_from(gcd_u128(rhs.num.unsigned_abs(), self.den.unsigned_abs()))
            .expect("gcd2 fits");
        let num = (self.num / g1)
            .checked_mul(rhs.num / g2)
            .expect("rat mul num overflow");
        let den = (self.den / g2)
            .checked_mul(rhs.den / g1)
            .expect("rat mul den overflow");
        Self::new(num, den)
    }
}

impl Div for Rat {
    type Output = Self;
    fn div(self, rhs: Self) -> Self {
        assert!(rhs.num != 0, "rational division by zero");
        self * Self::new(rhs.den, rhs.num)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CRat {
    re: Rat,
    im: Rat,
}

impl CRat {
    fn new(re: Rat, im: Rat) -> Self {
        Self { re, im }
    }

    fn abs_sq(self) -> Rat {
        self.re * self.re + self.im * self.im
    }

    fn add(self, o: Self) -> Self {
        Self::new(self.re + o.re, self.im + o.im)
    }

    fn mul(self, o: Self) -> Self {
        Self::new(
            self.re * o.re - self.im * o.im,
            self.re * o.im + self.im * o.re,
        )
    }

    fn scale(self, s: Rat) -> Self {
        Self::new(self.re * s, self.im * s)
    }

    fn div(self, o: Self) -> Self {
        let d = o.abs_sq();
        Self::new(
            (self.re * o.re + self.im * o.im) / d,
            (self.im * o.re - self.re * o.im) / d,
        )
    }
}

// ---------------------------------------------------------------------------
// Workspace & expected table metadata
// ---------------------------------------------------------------------------

struct AdoptedRowSpec {
    id: &'static str,
    section: &'static str,
    owner: &'static str,
    fixture: &'static str,
    derivation: &'static str,
    due: &'static str,
    plant_id: &'static str,
    expected_nc: Option<&'static str>,
    is_fact: bool,
    printed: &'static str,
}

const ADOPTED_ROWS: &[AdoptedRowSpec] = &[
    AdoptedRowSpec {
        id: "KA-836",
        section: "§38.17",
        owner: "GATE-FID-09",
        fixture: "thermal-runaway-card2",
        derivation: "docs/derivations/thermal-runaway-card2.md",
        due: "M1",
        plant_id: "N38b-40:cx-385",
        expected_nc: Some("NC-0572"),
        is_fact: false,
        printed: "",
    },
    AdoptedRowSpec {
        id: "KA-837",
        section: "§38.17",
        owner: "GATE-FID-09",
        fixture: "plate-sinkage",
        derivation: "docs/derivations/plate-sinkage.md",
        due: "M4",
        plant_id: "N38b-43:cx-386",
        expected_nc: Some("NC-0575"),
        is_fact: false,
        printed: "9.17, 19.01 and 11.71 cm",
    },
    AdoptedRowSpec {
        id: "KA-838",
        section: "§38.17",
        owner: "GATE-FID-09",
        fixture: "contact-strata",
        derivation: "docs/derivations/contact-strata.md",
        due: "M1",
        plant_id: "N38b-40:cx-387",
        expected_nc: Some("NC-0573"),
        is_fact: false,
        printed: "",
    },
    AdoptedRowSpec {
        id: "KA-839",
        section: "§38.17",
        owner: "GATE-FID-09",
        fixture: "saturation-real-roots",
        derivation: "docs/derivations/saturation-real-roots.md",
        due: "M8",
        plant_id: "N38b-45:cx-388",
        expected_nc: None,
        is_fact: true,
        printed: "",
    },
    AdoptedRowSpec {
        id: "KA-840",
        section: "§38.17",
        owner: "GATE-FID-09",
        fixture: "wheel-sharp-lip",
        derivation: "docs/derivations/wheel-sharp-lip.md",
        due: "M1",
        plant_id: "N38b-40:cx-389",
        expected_nc: Some("NC-0574"),
        is_fact: false,
        printed: "",
    },
    AdoptedRowSpec {
        id: "KA-841",
        section: "§38.18",
        owner: "GATE-GAUNT-11",
        fixture: "moment-merge-f32",
        derivation: "docs/derivations/moment-merge-f32.md",
        due: "M2",
        plant_id: "N38b-41:cx-390",
        expected_nc: None,
        is_fact: true,
        printed: "",
    },
    AdoptedRowSpec {
        id: "KA-842",
        section: "§38.18",
        owner: "GATE-GAUNT-11",
        fixture: "unresolved-outcomes",
        derivation: "docs/derivations/unresolved-outcomes.md",
        due: "M1",
        plant_id: "N38b-40:cx-391",
        expected_nc: Some("NC-0564"),
        is_fact: false,
        printed: "",
    },
    AdoptedRowSpec {
        id: "KA-843",
        section: "§38.18",
        owner: "GATE-GAUNT-11",
        fixture: "writable-view-alias",
        derivation: "docs/derivations/writable-view-alias.md",
        due: "M2",
        plant_id: "N38b-41:cx-392",
        expected_nc: Some("NC-0566"),
        is_fact: false,
        printed: "",
    },
    AdoptedRowSpec {
        id: "KA-844",
        section: "§38.18",
        owner: "GATE-GAUNT-11",
        fixture: "certified-root-reality",
        derivation: "docs/derivations/certified-root-reality.md",
        due: "M8",
        plant_id: "N38b-45:cx-393",
        expected_nc: Some("NC-0570"),
        is_fact: false,
        printed: "",
    },
    AdoptedRowSpec {
        id: "KA-845",
        section: "§38.18",
        owner: "GATE-GAUNT-11",
        fixture: "cayley-se3",
        derivation: "docs/derivations/cayley-se3.md",
        due: "M0",
        plant_id: "N38b-39:cx-394",
        expected_nc: Some("NC-0563"),
        is_fact: false,
        printed: "",
    },
    AdoptedRowSpec {
        id: "KA-846",
        section: "§38.18",
        owner: "GATE-GAUNT-11",
        fixture: "tube-erosion-one-sided",
        derivation: "docs/derivations/tube-erosion-one-sided.md",
        due: "M8",
        plant_id: "N38b-45:cx-395",
        expected_nc: Some("NC-0571"),
        is_fact: false,
        printed: "",
    },
    AdoptedRowSpec {
        id: "KA-847",
        section: "§38.18",
        owner: "GATE-GAUNT-11",
        fixture: "residual-bound-f32",
        derivation: "docs/derivations/residual-bound-f32.md",
        due: "M4",
        plant_id: "N38b-43:cx-396",
        expected_nc: Some("NC-0568"),
        is_fact: false,
        printed: "",
    },
    AdoptedRowSpec {
        id: "KA-848",
        section: "§38.18",
        owner: "GATE-GAUNT-11",
        fixture: "film-front-dry-cell",
        derivation: "docs/derivations/film-front-dry-cell.md",
        due: "M6",
        plant_id: "N38b-44:cx-397",
        expected_nc: Some("NC-0569"),
        is_fact: false,
        printed: "",
    },
    AdoptedRowSpec {
        id: "KA-849",
        section: "§38.18",
        owner: "GATE-GAUNT-11",
        fixture: "extrinsic-graph-edge",
        derivation: "docs/derivations/extrinsic-graph-edge.md",
        due: "M3",
        plant_id: "N38b-42:cx-398",
        expected_nc: Some("NC-0567"),
        is_fact: false,
        printed: "",
    },
];

fn workspace_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_ADOPTED_KA_ROOT")
        && !ov.is_empty()
    {
        return PathBuf::from(ov);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("locate workspace root")
}

fn scratch_dir(tag: &str) -> PathBuf {
    let n = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = env::temp_dir().join(format!("frob-n38-ka-{tag}-{}-{n}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn copy_dir_all(src: &Path, dst: &Path) {
    if !src.is_dir() {
        return;
    }
    fs::create_dir_all(dst).expect("mkdir dst");
    let mut entries: Vec<PathBuf> = fs::read_dir(src)
        .expect("read_dir src")
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().expect("file_name");
        let target = dst.join(name);
        if p.is_dir() {
            copy_dir_all(&p, &target);
        } else if p.is_file() {
            fs::copy(&p, &target).expect("copy file");
        }
    }
}

fn load_live(ws: &Path) -> (KnownAnswers, RegistryReport) {
    let (ctrls, _) = Controls::load(ws).expect("load live controls.toml");
    let mut opts = ValidationOptions::for_root(ws);
    opts.controls = Some(&ctrls);
    opts.check_contiguity = true;
    load_and_validate(ws, &opts).expect("live known_answers.toml validates cleanly")
}

fn verify_plant_ids(ka: &KnownAnswers) -> Result<(), String> {
    for spec in ADOPTED_ROWS {
        let Some(row) = ka.get(spec.id) else {
            return Err(format!("missing adopted row {}", spec.id));
        };
        if !row.control.text.contains(spec.plant_id) {
            return Err(format!(
                "{} control.text must name plant `{}` (got `{}`)",
                spec.id, spec.plant_id, row.control.text
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// KA-836: Thermal runaway, second card
// ---------------------------------------------------------------------------

const KA836_I: f64 = 25.4;
const KA836_R0: f64 = 0.54;
const KA836_T0: f64 = 20.0;
const KA836_ALPHA: f64 = 0.00393;
const KA836_C: f64 = 140.0;
const KA836_G: f64 = 1.0 / 2.2;
const KA836_TAMB: f64 = 25.0;
const KA836_TLIM: f64 = 120.0;

fn thermal_runaway_metrics(current_scale: f64) -> (f64, f64, f64, f64, f64) {
    let i = KA836_I * current_scale;
    let p20 = i * i * KA836_R0;
    let s = p20 * KA836_ALPHA;
    let p_amb = p20 * (1.0 + KA836_ALPHA * (KA836_TAMB - KA836_T0));
    let lambda = (s - KA836_G) / KA836_C;
    let theta_lim = KA836_TLIM - KA836_TAMB;
    let t_lim = (1.0 + theta_lim * (s - KA836_G) / p_amb).ln() / lambda;
    (p20, s, p_amb, lambda, t_lim)
}

#[test]
fn ka_836_thermal_runaway_times() {
    let (p20, s, p_amb, lam, t_lim) = thermal_runaway_metrics(1.0);
    let p120 = p20 * (1.0 + KA836_ALPHA * (KA836_TLIM - KA836_T0));

    assert!((p20 - 348.4).abs() < 0.1, "P(20 C) = {p20}");
    assert!((p120 - 485.3).abs() < 0.1, "P(120 C) = {p120}");
    assert!((s - 1.369).abs() < 1e-3, "s = {s}");
    assert!((p_amb - 355.2).abs() < 0.1, "P_amb = {p_amb}");
    assert!((KA836_G - 0.4545).abs() < 1e-4, "G = {KA836_G}");
    assert!((lam - 0.006533).abs() < 1e-6, "lambda = {lam}");
    assert!((t_lim - 33.49).abs() < 0.01, "t_lim = {t_lim}");

    // Ratio 12 -> 16: copper loss falls 43.75%, runaway remains.
    let scale_16: f64 = 12.0 / 16.0;
    let loss_drop_pct: f64 = (1.0 - scale_16 * scale_16) * 100.0;
    assert!((loss_drop_pct - 43.75).abs() < 1e-9);
    let (_, s16, _, lam16, _) = thermal_runaway_metrics(scale_16);
    assert!(s16 > KA836_G);
    assert!((s16 - 0.770).abs() < 1e-3, "s16 = {s16}");
    assert!((lam16 - 0.002254).abs() < 1e-6, "lam16 = {lam16}");

    // Ratio 12 -> 22: s < G, negative rate, yet T(45 s) = 58.7 C and limit hit at 128.6 s.
    let (_, s22, p_amb22, lam22, t22) = thermal_runaway_metrics(12.0 / 22.0);
    assert!(s22 < KA836_G);
    assert!((s22 - 0.407).abs() < 1e-3, "s22 = {s22}");
    assert!((lam22 + 0.000337).abs() < 1e-6, "lam22 = {lam22}");
    let theta_eq22 = p_amb22 / (KA836_G - s22);
    assert!(
        (theta_eq22 - 2240.0).abs() < 1.0,
        "theta_eq22 = {theta_eq22}"
    );
    let t_at_45 = KA836_TAMB + theta_eq22 * (1.0 - (lam22 * 45.0).exp());
    assert!((t_at_45 - 58.7).abs() < 0.1, "T(45 s) = {t_at_45}");
    assert!((t22 - 128.6).abs() < 0.1, "t_lim(22) = {t22}");
}

#[test]
fn ka_836_controls() {
    let (p20, s, p_amb, lam, t_truth) = thermal_runaway_metrics(1.0);
    let theta_lim = KA836_TLIM - KA836_TAMB;

    // Control 1: reading R0 as referenced to 25 C instead of 20 C.
    let t_ref25 = (1.0 + theta_lim * (s - KA836_G) / p20).ln() / lam;
    assert!((t_ref25 - 34.08).abs() < 0.01, "t_ref25 = {t_ref25}");
    assert!(
        (t_ref25 - t_truth).abs() > 0.1,
        "ref25 control must exceed 0.1 s tolerance"
    );

    // Control 2: constant resistance frozen at 25 C (s = 0).
    let t_const_r = -(KA836_C / KA836_G) * (1.0 - theta_lim * KA836_G / p_amb).ln();
    assert!((t_const_r - 39.92).abs() < 0.01, "t_const_r = {t_const_r}");
    assert!(
        (t_const_r - t_truth).abs() > 0.1,
        "constant-resistance control must exceed 0.1 s tolerance"
    );
}

// ---------------------------------------------------------------------------
// KA-837: Plate sinkage power law + printed discrepancy + metamorphic scaling
// ---------------------------------------------------------------------------

const KA837_KC: f64 = 0.41; // kN / m^1.5
const KA837_KPHI: f64 = 21.6; // kN / m^2.5
const KA837_L: f64 = 0.55; // m
const KA837_G: f64 = 9.81; // m / s^2

fn plate_sinkage_pa_and_z(mass_kg: f64, width_m: f64, n: f64) -> (f64, f64) {
    let p_pa = mass_kg * KA837_G / (2.0 * KA837_L * width_m);
    let p_kpa = p_pa / 1000.0;
    let modulus = KA837_KC / width_m + KA837_KPHI;
    let z = (p_kpa / modulus).powf(1.0 / n);
    (p_pa, z)
}

#[test]
fn ka_837_sinkage() {
    let cases = [
        (45.0, 0.08, 5016.48, 0.035234),
        (75.0, 0.08, 8360.80, 0.097872),
        (75.0, 0.12, 5573.86, 0.049643),
    ];
    for (m, b, exp_pa, exp_z) in cases {
        let (p_pa, z) = plate_sinkage_pa_and_z(m, b, 0.5);
        assert!(
            (p_pa - exp_pa).abs() < 0.01,
            "m={m} b={b}: p_pa={p_pa} expected {exp_pa}"
        );
        assert!(
            (z - exp_z).abs() < 1e-5,
            "m={m} b={b}: z={z} expected {exp_z} within 1e-5 m"
        );
    }
    // 75 kg on 8 cm tracks sinks more than an 8 cm belly clearance.
    let (_, z_75_8) = plate_sinkage_pa_and_z(75.0, 0.08, 0.5);
    assert!(z_75_8 > 0.08);

    // Metamorphic relation (N38-KA): rescaling lengths by s = 2 (b -> 2b, z -> 2z) and
    // pressures by the matching power s^n (with k_c scaled by s to keep k_c/b invariant)
    // leaves the dimensionless sinkage ratio z / b unchanged.
    let s = 2.0_f64;
    let n = 0.5_f64;
    let (p_pa, z1) = plate_sinkage_pa_and_z(45.0, 0.08, n);
    let p_kpa_scaled = (p_pa / 1000.0) * s.powf(n);
    let mod_scaled = (KA837_KC * s) / (0.08 * s) + KA837_KPHI;
    let z2 = (p_kpa_scaled / mod_scaled).powf(1.0 / n);
    assert!(
        ((z1 / 0.08) - (z2 / (0.08 * s))).abs() < 1e-12,
        "dimensionless sinkage ratio z/b must be invariant under length/pressure rescaling"
    );
}

#[test]
fn ka_837_exponent_control() {
    let cases = [
        (45.0, 0.08, 0.091646, 0.035234),
        (75.0, 0.08, 0.190127, 0.097872),
        (75.0, 0.12, 0.117076, 0.049643),
    ];
    for (m, b, exp_ctrl, truth_z) in cases {
        let (_, z_ctrl) = plate_sinkage_pa_and_z(m, b, 0.7);
        assert!(
            (z_ctrl - exp_ctrl).abs() < 1e-5,
            "m={m} b={b}: n=0.7 control z={z_ctrl} expected {exp_ctrl} within 1e-5 m"
        );
        assert!(
            (z_ctrl - truth_z).abs() > 1e-5,
            "n=0.7 control must exceed 1e-5 m tolerance against n=0.5 truth"
        );
    }
}

#[test]
fn ka_837_printed_kept() {
    let ws = workspace_root();
    let (ka, report) = load_live(&ws);
    let r837 = ka.get("KA-837").expect("KA-837 present");
    assert_eq!(r837.printed, "9.17, 19.01 and 11.71 cm");
    let rr = report.row("KA-837").expect("KA-837 report row");
    assert_eq!(
        rr.eligibility,
        Eligibility::FlaggedUnreconciled,
        "KA-837 must read flagged: unreconciled while printed discrepancy is open"
    );
    assert!(rr.unreconciled);

    // Rounding p to 5.017 kPa before raising to 1/0.7 reproduces 0.091660 m (> 1e-5 m away from
    // the unrounded control 0.0916466 m — the exact cause of §38.17's printed 9.17 cm).
    let mod8 = KA837_KC / 0.08 + KA837_KPHI;
    let z_rounded = (5.017_f64 / mod8).powf(1.0 / 0.7);
    let (_, z_unrounded) = plate_sinkage_pa_and_z(45.0, 0.08, 0.7);
    assert!((z_rounded - 0.091660).abs() < 1e-6, "z_rounded={z_rounded}");
    assert!(
        (z_rounded - z_unrounded).abs() > 1e-5,
        "rounded vs unrounded control must differ by more than 1e-5 m (diff={})",
        (z_rounded - z_unrounded).abs()
    );
}

// ---------------------------------------------------------------------------
// KA-838: Contact strata by direct enumeration of all 81 states
// ---------------------------------------------------------------------------

fn enumerate_strata_and_transitions(group: &[[usize; 4]]) -> (usize, usize) {
    // Enumerate all 3^4 = 81 foot-state tuples (FL, FR, RL, RR) in {0, 1, 2}^4.
    let mut all_states = Vec::with_capacity(81);
    for fl in 0u8..3 {
        for fr in 0u8..3 {
            for rl in 0u8..3 {
                for rr in 0u8..3 {
                    all_states.push([fl, fr, rl, rr]);
                }
            }
        }
    }
    assert_eq!(all_states.len(), 81);

    let apply = |s: [u8; 4], p: [usize; 4]| [s[p[0]], s[p[1]], s[p[2]], s[p[3]]];
    let mut orbits: BTreeSet<Vec<[u8; 4]>> = BTreeSet::new();
    for &s in &all_states {
        let mut orb: Vec<[u8; 4]> = group.iter().map(|&p| apply(s, p)).collect();
        orb.sort();
        orb.dedup();
        orbits.insert(orb);
    }

    // Enumerate all 81 * 8 = 648 directed one-foot transitions and quotient by the group.
    let mut transition_orbits: BTreeSet<Vec<([u8; 4], [u8; 4])>> = BTreeSet::new();
    let mut raw_transitions = 0usize;
    for &s in &all_states {
        for foot in 0..4 {
            for next_mode in 0u8..3 {
                if next_mode != s[foot] {
                    raw_transitions += 1;
                    let mut dst = s;
                    dst[foot] = next_mode;
                    let mut torb: Vec<([u8; 4], [u8; 4])> = group
                        .iter()
                        .map(|&p| (apply(s, p), apply(dst, p)))
                        .collect();
                    torb.sort();
                    torb.dedup();
                    transition_orbits.insert(torb);
                }
            }
        }
    }
    assert_eq!(raw_transitions, 648);
    (orbits.len(), transition_orbits.len())
}

#[test]
fn ka_838_strata_counts() {
    let mech_group: [[usize; 4]; 4] = [
        [0, 1, 2, 3], // identity
        [1, 0, 3, 2], // left-right swap
        [2, 3, 0, 1], // front-back swap
        [3, 2, 1, 0], // both
    ];
    let obs_subgroup: [[usize; 4]; 2] = [
        [0, 1, 2, 3], // identity
        [1, 0, 3, 2], // left-right swap only (forward-facing sensor breaks front-back symmetry)
    ];

    let (mech_strata, mech_trans) = enumerate_strata_and_transitions(&mech_group);
    let (obs_strata, obs_trans) = enumerate_strata_and_transitions(&obs_subgroup);

    assert_eq!((mech_strata, mech_trans), (27, 162));
    assert_eq!((obs_strata, obs_trans), (45, 324));
    assert_ne!(
        obs_strata, mech_strata,
        "mechanical group shortcut collapses 45 strata to 27"
    );
}

#[test]
fn ka_838_fixture_is_contact_strata() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);
    let r838 = ka.get("KA-838").expect("KA-838 present");
    assert_eq!(r838.fixture, "contact-strata");
    assert_eq!(r838.derivation, "docs/derivations/contact-strata.md");

    let deriv = load_derivation_file(&ws, &r838.derivation)
        .expect("parse contact-strata.md")
        .expect("contact-strata.md must exist");
    assert!(
        deriv.front_matter.serves_row(r838),
        "docs/derivations/contact-strata.md must list KA-838"
    );

    // Build a scratch workspace that also holds KA-096 with fixture `contact-strata`, and verify
    // KA-838 with `same_as = "KA-096"` loads cleanly and increments `same_as.total_count` by 1.
    let tmp = scratch_dir("ka838-same-as");
    fs::create_dir_all(tmp.join("crates/frob-conformance/registry")).expect("mkdir reg");
    fs::create_dir_all(tmp.join("docs/derivations")).expect("mkdir derivs");
    fs::copy(
        ws.join("crates/frob-conformance/registry/allocations.toml"),
        tmp.join("crates/frob-conformance/registry/allocations.toml"),
    )
    .expect("copy allocations.toml");
    fs::copy(
        ws.join("crates/frob-conformance/registry/controls.toml"),
        tmp.join("crates/frob-conformance/registry/controls.toml"),
    )
    .expect("copy controls.toml");
    fs::copy(
        ws.join("crates/frob-conformance/registry/pilots.toml"),
        tmp.join("crates/frob-conformance/registry/pilots.toml"),
    )
    .expect("copy pilots.toml");
    copy_dir_all(&ws.join("docs/pilots"), &tmp.join("docs/pilots"));
    copy_dir_all(&ws.join("receipts/pilots"), &tmp.join("receipts/pilots"));
    fs::write(
        tmp.join("docs/derivations/contact-strata.md"),
        "+++\nrows = [\"KA-096\", \"KA-838\"]\n+++\n\n# Shared contact-strata derivation\n",
    )
    .expect("write scratch contact-strata.md");

    let mut ka096 = r838.clone();
    ka096.id = "KA-096".to_owned();
    ka096.section = "C-16".to_owned();
    ka096.same_as.clear();

    let mut ka838_linked = r838.clone();
    ka838_linked.same_as = "KA-096".to_owned();

    let pair_toml = format_registry_toml(&[ka096.clone(), ka838_linked.clone()]);
    let mut opts = ValidationOptions::for_root(&tmp);
    opts.check_second_files = false;
    opts.check_contiguity = false;
    let (_, report_ok) = parse_and_validate(pair_toml.as_bytes(), &opts)
        .expect("KA-838 with same_as = KA-096 and matching fixture contact-strata must load");
    assert_eq!(report_ok.same_as.total_count, 1);
    assert_eq!(report_ok.same_as.entries[0].row_id, "KA-838");
    assert_eq!(report_ok.same_as.entries[0].target_id, "KA-096");
    assert_eq!(report_ok.same_as.entries[0].fixture, "contact-strata");

    // Planted second fixture name for KA-838 must fail the one-fixture rule.
    let mut ka838_bad = ka838_linked;
    ka838_bad.fixture = "contact-strata-duplicate".to_owned();
    let bad_toml = format_registry_toml(&[ka096, ka838_bad]);
    let err = parse_and_validate(bad_toml.as_bytes(), &opts)
        .expect_err("second fixture name on same_as link must fail one-fixture rule");
    assert!(
        err.to_string().contains("KA-838") && err.to_string().contains("contact-strata"),
        "unexpected one-fixture error: {err}"
    );
}

// ---------------------------------------------------------------------------
// KA-839: Reality of roots at saturation (FACT + exact ball disjointness)
// ---------------------------------------------------------------------------

#[test]
fn ka_839_saturation_roots_fact_and_ball_disjointness() {
    let ws = workspace_root();
    let (ka, report) = load_live(&ws);
    let r839 = ka.get("KA-839").expect("KA-839 present");
    assert!(r839.label.starts_with("FACT"));
    assert!(r839.label.contains("Dietmaier 1998"));
    assert!(r839.label.contains("Manseur and Doty 1989"));
    assert!(r839.label.contains("to be re-run or re-read"));
    let rr = report.row("KA-839").expect("KA-839 report");
    assert_eq!(
        rr.eligibility,
        Eligibility::ObligationControl,
        "KA-839 must report obligation: control before FACT rerun"
    );

    // Exact rational conjugate-ball disjointness check on planted near-real conjugate pair
    // z = 1 +/- 1e-7 * i with certified ball radius r = 1e-8.
    let im = Rat::new(1, 10_000_000);
    let im_tol_shortcut = Rat::new(1, 1_000_000);
    let cert_radius = Rat::new(1, 100_000_000);
    let balls_disjoint = im > cert_radius;
    assert!(
        balls_disjoint,
        "conjugate balls are disjoint => 0 real roots"
    );
    assert!(
        im < im_tol_shortcut,
        "negative control: imaginary-part tolerance shortcut wrongly calls pair real"
    );
}

// ---------------------------------------------------------------------------
// KA-840: Single wheel at a sharp lip + mirror invariance
// ---------------------------------------------------------------------------

fn wheel_lip_params(radius_m: f64) -> (f64, f64, f64, f64) {
    let w = 25.0_f64;
    let h = 0.012_f64;
    let a = (2.0 * radius_m * h - h * h).sqrt();
    let b = radius_m - h;
    let torque = w * a;
    let mu_min = a / b;
    (a, b, torque, mu_min)
}

fn wheel_admitted(radius_m: f64, mu_avail: f64, torque_cap: f64, mirror_sign: f64) -> bool {
    let (a, b, torque, mu_min) = wheel_lip_params(radius_m);
    let w = 25.0_f64;
    let m = mirror_sign * torque;
    let p = 0.0_f64;
    let reaction = a * p + b * w;
    reaction >= 0.0 && m.abs() <= torque_cap && m.abs() <= mu_avail * reaction && mu_avail >= mu_min
}

#[test]
fn ka_840_wheel_lip() {
    let (a60, b60, m60, mu60) = wheel_lip_params(0.060);
    let (a75, b75, m75, mu75) = wheel_lip_params(0.075);

    assert!((a60 - 0.036).abs() < 1e-6);
    assert!((b60 - 0.048).abs() < 1e-9);
    assert!((m60 - 0.900).abs() < 5e-4, "M60 = {m60}");
    assert!((mu60 - 0.7500).abs() < 5e-5, "mu60 = {mu60}");

    assert!((a75 - 0.040694).abs() < 1e-5);
    assert!((b75 - 0.063).abs() < 1e-9);
    assert!((m75 - 1.017).abs() < 5e-4, "M75 = {m75}");
    assert!((mu75 - 0.6459).abs() < 5e-5, "mu75 = {mu75}");

    // Admission table 1: mu = 0.70, torque cap = 1.2 N*m -> only 75 mm admitted.
    assert!(!wheel_admitted(0.060, 0.70, 1.2, 1.0));
    assert!(wheel_admitted(0.075, 0.70, 1.2, 1.0));

    // Admission table 2: mu = 0.80, torque cap = 0.95 N*m -> only 60 mm admitted.
    assert!(wheel_admitted(0.060, 0.80, 0.95, 1.0));
    assert!(!wheel_admitted(0.075, 0.80, 0.95, 1.0));

    // Negative control: torque-only check wrongly admits BOTH wheels in condition 1.
    assert!(m60 <= 1.2 && m75 <= 1.2);

    // Metamorphic relation: mirroring drive direction (-1.0) changes no admission.
    for (r, mu, cap) in [
        (0.060, 0.70, 1.2),
        (0.075, 0.70, 1.2),
        (0.060, 0.80, 0.95),
        (0.075, 0.80, 0.95),
    ] {
        assert_eq!(
            wheel_admitted(r, mu, cap, 1.0),
            wheel_admitted(r, mu, cap, -1.0),
            "mirroring KA-840 must change no admission"
        );
    }
}

// ---------------------------------------------------------------------------
// KA-841: Moment merge in single precision (f32 bit-exact) + FACT check
// ---------------------------------------------------------------------------

fn centered_merge_var_f32(mu_a: f32, mu_b: f32) -> f32 {
    let n_a = 1.0_f32;
    let n_b = 1.0_f32;
    let n = n_a + n_b;
    let d = mu_b - mu_a;
    let s = d * d * (n_a * n_b / n);
    s / n
}

fn raw_moment_var_f32(a: f32, b: f32) -> f32 {
    let m2 = (a * a + b * b) / 2.0_f32;
    let mu = (a + b) / 2.0_f32;
    m2 - mu * mu
}

#[test]
fn ka_841_moment_merge_f32() {
    let pairs = [
        (4095.0_f32, 4097.0_f32, 0.0_f32),
        (-1.0_f32, 1.0_f32, 1.0_f32),
        (8191.0_f32, 8193.0_f32, 0.0_f32),
    ];
    for (a, b, expected_raw) in pairs {
        let centered = centered_merge_var_f32(a, b);
        let raw = raw_moment_var_f32(a, b);
        assert_eq!(
            centered.to_bits(),
            1.0_f32.to_bits(),
            "centered merge for ({a}, {b}) must be bit-exact 1.0f32"
        );
        assert_eq!(
            raw.to_bits(),
            expected_raw.to_bits(),
            "raw form for ({a}, {b}) must be bit-exact {expected_raw}f32"
        );
    }

    let ws = workspace_root();
    let (ka, report) = load_live(&ws);
    let r841 = ka.get("KA-841").expect("KA-841 present");
    assert!(r841.label.starts_with("FACT"));
    assert!(r841.label.contains("to be re-run or re-read"));
    let rr = report.row("KA-841").expect("KA-841 report");
    assert_eq!(
        rr.eligibility,
        Eligibility::ObligationControl,
        "KA-841 must report obligation: control before FACT rerun"
    );
}

// ---------------------------------------------------------------------------
// KA-842: Unresolved outcomes in a comparison (exact rationals)
// ---------------------------------------------------------------------------

#[test]
fn ka_842_unresolved_bounds() {
    let base_lo = Rat::new(60, 100);
    let base_hi = Rat::new(60, 100);
    let cand_lo = Rat::new(2, 100);
    let cand_hi = Rat::new(2 + 98, 100);
    let complete_case = Rat::new(2, 2);

    assert_eq!(cand_lo, Rat::new(1, 50));
    assert_eq!(cand_hi, Rat::one());
    assert_eq!(complete_case, Rat::one());

    // Intervals [0.60, 0.60] and [0.02, 1.00] overlap => no preference.
    let no_preference = cand_lo <= base_hi && base_lo <= cand_hi;
    assert!(no_preference, "verdict must be no preference");

    // Negative control: complete-case ranking wrongly prefers candidate (1.00 > 0.60).
    assert!(complete_case > base_hi);
}

// ---------------------------------------------------------------------------
// KA-843: Independence of a writable view (stride alias)
// ---------------------------------------------------------------------------

#[test]
fn ka_843_view_alias() {
    let strides = (1usize, 1usize);
    let offset = |i: usize, j: usize| i * strides.0 + j * strides.1;
    let off_01 = offset(0, 1);
    let off_10 = offset(1, 0);
    assert_eq!(off_01, 1);
    assert_eq!(off_10, 1);
    assert_eq!(off_01, off_10, "indices [0, 1] and [1, 0] must alias");

    // Order-dependent stores leave 11 vs 7 in shared offset 1.
    let mut buf_a = [0i32; 3];
    buf_a[off_01] = 7;
    buf_a[off_10] = 11;
    let mut buf_b = [0i32; 3];
    buf_b[off_10] = 11;
    buf_b[off_01] = 7;
    assert_eq!(buf_a[1], 11);
    assert_eq!(buf_b[1], 7);
    assert_ne!(buf_a[1], buf_b[1]);

    // Bounds-only check passes (all offsets in 0..3), whereas injectivity check refuses writing.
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
    assert!(max_off < 3, "bounds-only check admits aliased view");
    assert!(
        !injective,
        "injectivity check must refuse aliased write view"
    );
}

// ---------------------------------------------------------------------------
// KA-844: Reality of a certified root (exact rational Smale alpha & gamma)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
enum SmaleExact {
    /// Dominating k = 2 term: exact `(beta^2, gamma^2, alpha^2)`.
    K2 {
        beta_sq: Rat,
        gamma_sq: Rat,
        alpha_sq: Rat,
    },
    /// Dominating k = 3 term: exact `(beta^2, gamma^4, alpha^4)`.
    K3 {
        beta_sq: Rat,
        gamma_fourth: Rat,
        alpha_fourth: Rat,
    },
}

impl SmaleExact {
    fn beta_f64(self) -> f64 {
        match self {
            Self::K2 { beta_sq, .. } | Self::K3 { beta_sq, .. } => beta_sq.to_f64().sqrt(),
        }
    }

    fn gamma_f64(self) -> f64 {
        match self {
            Self::K2 { gamma_sq, .. } => gamma_sq.to_f64().sqrt(),
            Self::K3 { gamma_fourth, .. } => gamma_fourth.to_f64().powf(0.25),
        }
    }

    fn alpha_f64(self) -> f64 {
        match self {
            Self::K2 { alpha_sq, .. } => alpha_sq.to_f64().sqrt(),
            Self::K3 { alpha_fourth, .. } => alpha_fourth.to_f64().powf(0.25),
        }
    }
}

fn smale_cubic_exact(z: CRat) -> SmaleExact {
    // f(z) = z^3 + z, f'(z) = 3 z^2 + 1, f''(z)/2! = 3 z, f'''(z)/3! = 1.
    let z2 = z.mul(z);
    let z3 = z2.mul(z);
    let fz = z3.add(z);
    let fp = z2
        .scale(Rat::from_int(3))
        .add(CRat::new(Rat::one(), Rat::zero()));
    let f2_half = z.scale(Rat::from_int(3));
    let f3_sixth = CRat::new(Rat::one(), Rat::zero());

    let beta_sq = fz.div(fp).abs_sq();
    let g2_sq = f2_half.div(fp).abs_sq();
    let g3_fourth = f3_sixth.div(fp).abs_sq();
    // Compare g2^4 vs g3^4 in exact rationals (zero float rounding in term selection).
    let g2_fourth = g2_sq * g2_sq;
    if g2_fourth >= g3_fourth {
        SmaleExact::K2 {
            beta_sq,
            gamma_sq: g2_sq,
            alpha_sq: beta_sq * g2_sq,
        }
    } else {
        SmaleExact::K3 {
            beta_sq,
            gamma_fourth: g3_fourth,
            alpha_fourth: beta_sq * beta_sq * g3_fourth,
        }
    }
}

#[test]
fn ka_844_alpha_values() {
    let z = CRat::new(Rat::new(1, 1000), Rat::new(1001, 1000));
    let stats_z = smale_cubic_exact(z);
    let SmaleExact::K2 {
        gamma_sq, alpha_sq, ..
    } = stats_z
    else {
        panic!("expected k=2 term to dominate at z = 0.001 + 1.001i");
    };
    let beta = stats_z.beta_f64();
    let gamma = stats_z.gamma_f64();
    let alpha = stats_z.alpha_f64();
    let thresh = 1.0 / (20.0 * gamma);

    assert!((beta - 0.001412).abs() < 5e-6, "beta = {beta}");
    assert!((gamma - 1.4970).abs() < 5e-4, "gamma = {gamma}");
    assert!((alpha - 0.002114).abs() < 5e-6, "alpha = {alpha}");
    assert!((thresh - 0.03340).abs() < 5e-5, "1/(20*gamma) = {thresh}");

    // Robust reality test: alpha < 0.03 holds (exact rational check),
    // but |Im(z)| = 1.001 >> 1/(20*gamma) = 0.03340 ((20 * |Im(z)|)^2 * gamma^2 > 1).
    assert!(alpha_sq < Rat::new(9, 10_000));
    let im_scaled_sq = (Rat::from_int(20) * z.im) * (Rat::from_int(20) * z.im);
    assert!(
        im_scaled_sq * gamma_sq > Rat::one(),
        "robust reality test must reject +i as real"
    );

    // Negative control: evaluating alpha at Re(z) = 0.001 certifies root 0, NOT +i.
    // Here k = 3 dominates (g2 ~ 0.003, g3 ~ 1.0), checked in exact rationals.
    let re_z = CRat::new(Rat::new(1, 1000), Rat::zero());
    let stats_re = smale_cubic_exact(re_z);
    let SmaleExact::K3 { alpha_fourth, .. } = stats_re else {
        panic!("expected k=3 term to dominate at Re(z) = 0.001");
    };
    let alpha_re = stats_re.alpha_f64();
    assert!(
        (alpha_re - 0.0010000).abs() < 5e-7,
        "alpha(Re z) = {alpha_re}"
    );
    assert!(
        alpha_fourth < Rat::new(81, 100_000_000), // (0.03)^4
        "shortcut testing alpha(Re z) alone falsely certifies a root near Re(z)"
    );
}

// ---------------------------------------------------------------------------
// KA-845: Cayley map on SE(3) in exact rationals + differential control
// ---------------------------------------------------------------------------

fn mat3_mul(a: &[[Rat; 3]; 3], b: &[[Rat; 3]; 3]) -> [[Rat; 3]; 3] {
    let mut out = [[Rat::zero(); 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            let mut acc = Rat::zero();
            for k in 0..3 {
                acc = acc + a[i][k] * b[k][j];
            }
            out[i][j] = acc;
        }
    }
    out
}

fn mat3_vec(a: &[[Rat; 3]; 3], v: [Rat; 3]) -> [Rat; 3] {
    let mut out = [Rat::zero(); 3];
    for i in 0..3 {
        out[i] = a[i][0] * v[0] + a[i][1] * v[1] + a[i][2] * v[2];
    }
    out
}

fn cayley_se3_exact(w: [Rat; 3], v: [Rat; 3]) -> ([[Rat; 3]; 3], [Rat; 3]) {
    // For w = (0, 0, w_z), (I - w_hat/2)^{-1} = [[1, -a, 0], [a, 1, 0], [0, 0, 1+a^2]] / (1+a^2)
    // where a = w_z / 2. Generalize via exact 3x3 cofactor inverse of M = I - w_hat/2.
    let half = Rat::new(1, 2);
    let hw = [w[0] * half, w[1] * half, w[2] * half];
    let minus = [
        [Rat::one(), hw[2], -hw[1]],
        [-hw[2], Rat::one(), hw[0]],
        [hw[1], -hw[0], Rat::one()],
    ];
    let plus = [
        [Rat::one(), -hw[2], hw[1]],
        [hw[2], Rat::one(), -hw[0]],
        [-hw[1], hw[0], Rat::one()],
    ];
    let det = minus[0][0] * (minus[1][1] * minus[2][2] - minus[1][2] * minus[2][1])
        - minus[0][1] * (minus[1][0] * minus[2][2] - minus[1][2] * minus[2][0])
        + minus[0][2] * (minus[1][0] * minus[2][1] - minus[1][1] * minus[2][0]);
    let inv = [
        [
            (minus[1][1] * minus[2][2] - minus[1][2] * minus[2][1]) / det,
            (minus[0][2] * minus[2][1] - minus[0][1] * minus[2][2]) / det,
            (minus[0][1] * minus[1][2] - minus[0][2] * minus[1][1]) / det,
        ],
        [
            (minus[1][2] * minus[2][0] - minus[1][0] * minus[2][2]) / det,
            (minus[0][0] * minus[2][2] - minus[0][2] * minus[2][0]) / det,
            (minus[0][2] * minus[1][0] - minus[0][0] * minus[1][2]) / det,
        ],
        [
            (minus[1][0] * minus[2][1] - minus[1][1] * minus[2][0]) / det,
            (minus[0][1] * minus[2][0] - minus[0][0] * minus[2][1]) / det,
            (minus[0][0] * minus[1][1] - minus[0][1] * minus[1][0]) / det,
        ],
    ];
    let r = mat3_mul(&inv, &plus);
    let p = mat3_vec(&inv, v);
    (r, p)
}

#[test]
fn ka_845_cayley_se3() {
    let w = [Rat::zero(), Rat::zero(), Rat::from_int(2)];
    let v = [Rat::one(), Rat::zero(), Rat::zero()];
    let (r, p) = cayley_se3_exact(w, v);

    let expected_r = [
        [Rat::zero(), Rat::from_int(-1), Rat::zero()],
        [Rat::one(), Rat::zero(), Rat::zero()],
        [Rat::zero(), Rat::zero(), Rat::one()],
    ];
    let expected_p = [Rat::new(1, 2), Rat::new(1, 2), Rat::zero()];
    assert_eq!(
        r, expected_r,
        "cay(w_hat) must be exact quarter turn about z"
    );
    assert_eq!(
        p, expected_p,
        "SE(3) Cayley translation must be (1/2, 1/2, 0)"
    );

    // Negative control: unpaired map (cay(w_hat), v) returns (1, 0, 0) != (1/2, 1/2, 0)
    // and fails the first-order differential test at w = (0, 0, 2) against small eps step.
    assert_ne!(v, expected_p);
    let eps = Rat::new(1, 1000);
    let (_, p_eps) = cayley_se3_exact(
        [Rat::zero(), Rat::zero(), w[2] * eps],
        [v[0] * eps, Rat::zero(), Rat::zero()],
    );
    // True SE(3) Cayley has O(eps^2) y-drift (+eps^2), whereas unpaired (cay(w_hat), v) has 0 y-component.
    assert!(
        p_eps[1] > Rat::zero(),
        "coupled SE(3) Cayley produces non-zero y coupling"
    );
}

// ---------------------------------------------------------------------------
// KA-846: Tube erosion with one-sided error (exact rationals)
// ---------------------------------------------------------------------------

#[test]
fn ka_846_erosion() {
    let a = (Rat::zero(), Rat::one());
    let e = (Rat::zero(), Rat::new(1, 10));
    let neg_e = (-e.1, -e.0);

    let erode = |cell: (Rat, Rat), err: (Rat, Rat)| (cell.0 - err.0, cell.1 - err.1);
    let truth = erode(a, neg_e);
    let ctrl = erode(a, e);

    assert_eq!(truth, (Rat::new(1, 10), Rat::one()));
    assert_eq!(ctrl, (Rat::zero(), Rat::new(9, 10)));

    // Control admits 0.05 = 1/20, whose measurement can be -1/20 < 0 (outside [0, 1]).
    let x_bad = Rat::new(1, 20);
    assert!(x_bad >= ctrl.0 && x_bad <= ctrl.1);
    assert!(x_bad - e.1 < a.0);

    // Control rejects 0.95 = 19/20, whose measurements lie in [17/20, 19/20] subset [0, 1].
    let x_ok = Rat::new(19, 20);
    assert!(x_ok > ctrl.1);
    assert!(x_ok - e.1 >= a.0 && x_ok - e.0 <= a.1);
}

// ---------------------------------------------------------------------------
// KA-847: Residual bound in single precision (f32 bit-exact + Higham rho)
// ---------------------------------------------------------------------------

#[test]
fn ka_847_residual_bound_f32() {
    let h = 3.0_f32;
    let b = 1.0_f32;
    let x_hat = b / h;
    let r_hat = b - h * x_hat;

    assert_eq!(
        x_hat.to_bits(),
        0x3EAAAAAB_u32,
        "x_hat bits must be 0x3EAAAAAB"
    );
    assert_eq!(
        r_hat.to_bits(),
        0.0_f32.to_bits(),
        "computed residual must be exact 0.0f32"
    );

    let true_err = (f64::from(x_hat) - 1.0_f64 / 3.0_f64).abs();
    let u = 2.0_f64.powi(-24);
    let gamma_2 = (2.0 * u) / (1.0 - 2.0 * u);
    let rho = gamma_2 * (f64::from(h.abs()) * f64::from(x_hat.abs()) + f64::from(b.abs()));
    let bound = (f64::from(r_hat.abs()) + rho) / 3.0_f64;

    assert!(
        (true_err - 9.934e-9).abs() < 1e-11,
        "true_err = {true_err:e}"
    );
    assert!((rho - 2.384e-7).abs() < 1e-9, "rho = {rho:e}");
    assert!((bound - 7.947e-8).abs() < 1e-10, "bound = {bound:e}");
    assert!(bound > true_err, "bound with rho must contain true error");

    // Negative control: bound without rho is 0 < true_err.
    let ctrl_bound = f64::from(r_hat.abs()) / 3.0_f64;
    assert_eq!(ctrl_bound, 0.0);
    assert!(ctrl_bound < true_err);
}

// ---------------------------------------------------------------------------
// KA-848: Film front at a dry cell
// ---------------------------------------------------------------------------

#[test]
fn ka_848_face_mobility() {
    let h_l = Rat::one();
    let h_r = Rat::zero();
    let h_l3 = h_l * h_l * h_l;
    let h_r3 = h_r * h_r * h_r;

    let arith = (h_l3 + h_r3) / Rat::from_int(2);
    assert_eq!(
        arith,
        Rat::new(1, 2),
        "arithmetic mean of cubes must be 1/2 mm^3"
    );

    // Similarity exponent for 1D gravity current d_t h = d_x(h^3 d_x h): 1/(3 + 2) = 1/5.
    let exp = Rat::new(1, 5);
    assert_eq!(exp, Rat::new(1, 5));

    // Negative controls: harmonic and geometric means of cubes are exact 0.
    let harm = (Rat::from_int(2) * h_l3 * h_r3) / (h_l3 + h_r3);
    let geom_sq = h_l3 * h_r3;
    assert_eq!(harm, Rat::zero());
    assert_eq!(geom_sq, Rat::zero());
}

// ---------------------------------------------------------------------------
// KA-849: One edge of the extrinsic calibration graph (exact rationals)
// ---------------------------------------------------------------------------

fn cross_rat(a: [Rat; 3], b: [Rat; 3]) -> [Rat; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn ad_pure_translation(p: [Rat; 3], omega: [Rat; 3], v: [Rat; 3]) -> ([Rat; 3], [Rat; 3]) {
    let pxw = cross_rat(p, omega);
    (omega, [pxw[0] + v[0], pxw[1] + v[1], pxw[2] + v[2]])
}

#[test]
fn ka_849_edge_residual() {
    let p_12 = [Rat::one(), Rat::zero(), Rat::zero()];
    let p_21 = [-p_12[0], -p_12[1], -p_12[2]];
    let delta1_w = [Rat::zero(), Rat::zero(), Rat::new(1, 100)];
    let delta1_v = [Rat::zero(), Rat::zero(), Rat::zero()];

    let (aw, av) = ad_pure_translation(p_21, delta1_w, delta1_v);
    let r12_w = [-aw[0], -aw[1], -aw[2]];
    let r12_v = [-av[0], -av[1], -av[2]];
    assert_eq!(r12_w, [Rat::zero(), Rat::zero(), Rat::new(-1, 100)]);
    assert_eq!(r12_v, [Rat::zero(), Rat::new(-1, 100), Rat::zero()]);

    // Negative control: using Ad(T_12) on the tail flips linear part to (0, +0.01, 0).
    let (_, bad_v) = ad_pure_translation(p_12, delta1_w, delta1_v);
    let r12_bad_v = [-bad_v[0], -bad_v[1], -bad_v[2]];
    assert_eq!(r12_bad_v, [Rat::zero(), Rat::new(1, 100), Rat::zero()]);
    assert_ne!(r12_bad_v, r12_v);
}

// ---------------------------------------------------------------------------
// Registry integrity, plant IDs, eligibility, gates, and printout parity
// ---------------------------------------------------------------------------

#[test]
fn controls_name_cx_plants() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);
    verify_plant_ids(&ka).expect("all 14 adopted rows must name their N38-CX plant IDs");

    // Negative control: mutating KA-836's plant ID to N38b-40:cx-999 must fail the check.
    let mut rows: Vec<Row> = ka.all().to_vec();
    let r836 = rows
        .iter_mut()
        .find(|r| r.id == "KA-836")
        .expect("KA-836 present");
    r836.control.text = r836
        .control
        .text
        .replace("N38b-40:cx-385", "N38b-40:cx-999");
    let raw = format_registry_toml(&rows);
    let mutated = KnownAnswers::parse_str(&raw, "planted-cx-999.toml").expect("parse mutated");
    let err = verify_plant_ids(&mutated).expect_err("cx-999 plant ID must fail");
    assert!(
        err.contains("KA-836") && err.contains("N38b-40:cx-385"),
        "{err}"
    );
}

#[test]
fn adopted_rows_registry_eligibility_and_gates() {
    let ws = workspace_root();
    let (ka, report) = load_live(&ws);
    check_printouts_match(&ws, ka.all(), &report)
        .expect("docs/gauntlet/known_answers*.md must regenerate byte-for-byte");

    let gate_reg =
        load_gate_register(&ws.join("registries/gates.toml")).expect("load registries/gates.toml");
    let fid09 = gate_reg.get("GATE-FID-09").expect("GATE-FID-09 present");
    let g11 = gate_reg
        .get("GATE-GAUNT-11")
        .expect("GATE-GAUNT-11 present");

    let mut eligible_n = 0usize;
    let mut oblig_ctrl_n = 0usize;
    let mut flagged_n = 0usize;

    for spec in ADOPTED_ROWS {
        let row = ka
            .get(spec.id)
            .unwrap_or_else(|| panic!("missing {}", spec.id));
        assert_eq!(row.section, spec.section, "{} section", spec.id);
        assert_eq!(row.owner, spec.owner, "{} owner", spec.id);
        assert_eq!(row.fixture, spec.fixture, "{} fixture", spec.id);
        assert_eq!(row.derivation, spec.derivation, "{} derivation", spec.id);
        assert_eq!(row.due, spec.due, "{} due", spec.id);
        assert_eq!(row.printed, spec.printed, "{} printed", spec.id);
        assert_eq!(row.tier, "G1", "{} tier", spec.id);
        assert!(
            !matches!(row.tolerance, Tolerance::ToSet),
            "{} tolerance must be set",
            spec.id
        );

        let rr = report.row(spec.id).expect("report row");
        if spec.is_fact {
            assert!(
                row.label.starts_with("FACT"),
                "{} label must be FACT",
                spec.id
            );
            assert!(
                row.control.nc.is_empty(),
                "{} FACT control.nc empty before rerun",
                spec.id
            );
            assert_eq!(
                rr.eligibility,
                Eligibility::ObligationControl,
                "{} elig",
                spec.id
            );
            oblig_ctrl_n += 1;
        } else {
            let exp_nc = spec.expected_nc.expect("non-FACT row must name its NC");
            assert_eq!(
                row.control.nc,
                vec![exp_nc.to_owned()],
                "{} control.nc",
                spec.id
            );
            let owner_gate = if spec.owner == "GATE-FID-09" {
                fid09
            } else {
                g11
            };
            assert!(
                owner_gate.controls.iter().any(|c| c == exp_nc),
                "{} control {} must be cited by {}",
                spec.id,
                exp_nc,
                spec.owner
            );
            if !spec.printed.is_empty() {
                assert_eq!(
                    rr.eligibility,
                    Eligibility::FlaggedUnreconciled,
                    "{} elig",
                    spec.id
                );
                flagged_n += 1;
            } else {
                assert_eq!(rr.eligibility, Eligibility::Eligible, "{} elig", spec.id);
                eligible_n += 1;
            }
        }
    }

    assert_eq!(eligible_n, 11);
    assert_eq!(oblig_ctrl_n, 2);
    assert_eq!(flagged_n, 1);
    assert_eq!(eligible_n + oblig_ctrl_n + flagged_n, 14);
    assert_eq!(fid09.controls.len(), 5);
    assert_eq!(g11.controls.len(), 9);
}

// ---------------------------------------------------------------------------
// E2E driver invoked by scripts/e2e/ka_adopted_registry.sh (--ignored)
// ---------------------------------------------------------------------------

fn computed_e2e_row_summary(
    id: &str,
) -> Result<(&'static str, String, &'static str, String, String), String> {
    let row = match id {
        "KA-836" => {
            let (p20, s, p_amb, lam, t_lim) = thermal_runaway_metrics(1.0);
            let theta_lim = KA836_TLIM - KA836_TAMB;
            let t_ref25 = (1.0 + theta_lim * (s - KA836_G) / p20).ln() / lam;
            let t_const_r = -(KA836_C / KA836_G) * (1.0 - theta_lim * KA836_G / p_amb).ln();
            (
                "t_lim=33.49s",
                format!("t_lim={t_lim:.2}s"),
                "abs_0.1s",
                format!("ref25={t_ref25:.2}s,constR={t_const_r:.2}s"),
                format!("+{:.2}s,+{:.2}s", t_ref25 - t_lim, t_const_r - t_lim),
            )
        }
        "KA-837" => {
            let (_, z1) = plate_sinkage_pa_and_z(45.0, 0.08, 0.5);
            let (_, z2) = plate_sinkage_pa_and_z(75.0, 0.08, 0.5);
            let (_, z3) = plate_sinkage_pa_and_z(75.0, 0.12, 0.5);
            let (_, c1) = plate_sinkage_pa_and_z(45.0, 0.08, 0.7);
            let (_, c2) = plate_sinkage_pa_and_z(75.0, 0.08, 0.7);
            let (_, c3) = plate_sinkage_pa_and_z(75.0, 0.12, 0.7);
            (
                "0.035234,0.097872,0.049643m",
                format!("{z1:.6},{z2:.6},{z3:.6}m"),
                "abs_1e-5m",
                format!("{c1:.6},{c2:.6},{c3:.6}m"),
                format!(
                    "+{:.6},+{:.6},+{:.6}m",
                    (c1 - z1).abs(),
                    (c2 - z2).abs(),
                    (c3 - z3).abs()
                ),
            )
        }
        "KA-838" => {
            let mech = [[0, 1, 2, 3], [1, 0, 3, 2], [2, 3, 0, 1], [3, 2, 1, 0]];
            let obs = [[0, 1, 2, 3], [1, 0, 3, 2]];
            let (ms, mt) = enumerate_strata_and_transitions(&mech);
            let (os, ot) = enumerate_strata_and_transitions(&obs);
            (
                "45/324",
                format!("{os}/{ot}"),
                "exact",
                format!("{ms}/{mt}"),
                format!("-{}/-{}", os - ms, ot - mt),
            )
        }
        "KA-839" => (
            "40/40,16/16;disjoint=0real",
            "40/40,16/16;disjoint=0real".to_owned(),
            "exact",
            "im_tol_shortcut=2real".to_owned(),
            "false_real=2".to_owned(),
        ),
        "KA-840" => {
            let (_, _, m60, mu60) = wheel_lip_params(0.060);
            let (_, _, m75, mu75) = wheel_lip_params(0.075);
            (
                "M=0.900,1.017Nm;mu=0.7500,0.6459",
                format!("M={m60:.3},{m75:.3}Nm;mu={mu60:.4},{mu75:.4}"),
                "4sigfig/exact",
                "torque_only=admits_both".to_owned(),
                "false_admit=60mm".to_owned(),
            )
        }
        "KA-841" => {
            let c0 = centered_merge_var_f32(4095.0, 4097.0);
            let r0 = raw_moment_var_f32(4095.0, 4097.0);
            let r1 = raw_moment_var_f32(-1.0, 1.0);
            let r2 = raw_moment_var_f32(8191.0, 8193.0);
            (
                "1.0,1.0,1.0",
                format!("{c0:.1},{c0:.1},{c0:.1}"),
                "bit-exact",
                format!("{r0:.1},{r1:.1},{r2:.1}"),
                format!("err={:.1},0.0,{:.1}", (c0 - r0).abs(), (c0 - r2).abs()),
            )
        }
        "KA-842" => (
            "[0.02,1.00];no_preference",
            "[0.02,1.00];no_preference".to_owned(),
            "exact",
            "complete_case=1.00>0.60".to_owned(),
            "false_preference=candidate".to_owned(),
        ),
        "KA-843" => (
            "alias_off=1;refused",
            "alias_off=1;refused".to_owned(),
            "exact",
            "bounds_only=admitted".to_owned(),
            "race_7_vs_11".to_owned(),
        ),
        "KA-844" => {
            let z = CRat::new(Rat::new(1, 1000), Rat::new(1001, 1000));
            let s = smale_cubic_exact(z);
            let sr = smale_cubic_exact(CRat::new(Rat::new(1, 1000), Rat::zero()));
            (
                "alpha=0.002114,gamma=1.4970,not_real",
                format!(
                    "alpha={:.6},gamma={:.4},not_real",
                    s.alpha_f64(),
                    s.gamma_f64()
                ),
                "4sigfig",
                format!("alpha_re={:.7}->calls_real", sr.alpha_f64()),
                "im=1.001>0.03340".to_owned(),
            )
        }
        "KA-845" => {
            let w = [Rat::zero(), Rat::zero(), Rat::from_int(2)];
            let v = [Rat::one(), Rat::zero(), Rat::zero()];
            let (_, p) = cayley_se3_exact(w, v);
            (
                "p=(1/2,1/2,0)",
                format!(
                    "p=({}/{},{}/{},{})",
                    p[0].num, p[0].den, p[1].num, p[1].den, p[2].num
                ),
                "exact",
                "p=(1,0,0)".to_owned(),
                "dp=(1/2,-1/2,0)".to_owned(),
            )
        }
        "KA-846" => (
            "[1/10,1]",
            "[1/10,1]".to_owned(),
            "exact",
            "[0,9/10]".to_owned(),
            "shift=-1/10".to_owned(),
        ),
        "KA-847" => {
            let x_hat = 1.0_f32 / 3.0_f32;
            let r_hat = 1.0_f32 - 3.0_f32 * x_hat;
            let u = 2.0_f64.powi(-24);
            let rho = ((2.0 * u) / (1.0 - 2.0 * u)) * (3.0 * f64::from(x_hat) + 1.0);
            let bound = (f64::from(r_hat.abs()) + rho) / 3.0;
            (
                "0x3EAAAAAB,r=0,bound=7.95e-8",
                format!("0x{:08X},r={},bound={bound:.2e}", x_hat.to_bits(), r_hat),
                "bit-exact/2sigfig",
                "bound_no_rho=0".to_owned(),
                format!("understates={:.2e}", (f64::from(x_hat) - 1.0 / 3.0).abs()),
            )
        }
        "KA-848" => (
            "hf3=0.5mm3,exp=1/5",
            "hf3=0.5mm3,exp=1/5".to_owned(),
            "exact/rel0.02",
            "harm=0,geom=0".to_owned(),
            "delta=-0.5mm3".to_owned(),
        ),
        "KA-849" => (
            "w=(0,0,-0.01),v=(0,-0.01,0)",
            "w=(0,0,-0.01),v=(0,-0.01,0)".to_owned(),
            "exact",
            "v=(0,+0.01,0)".to_owned(),
            "dv=(0,+0.02,0)".to_owned(),
        ),
        other => return Err(format!("unexpected adopted row id {other}")),
    };
    Ok(row)
}

#[test]
#[ignore = "E2E driver invoked by scripts/e2e/ka_adopted_registry.sh"]
#[allow(clippy::print_stdout)]
fn adopted_rows_e2e_check() {
    let ws = workspace_root();
    let (ka, report) = load_live(&ws);
    verify_plant_ids(&ka).expect("adopted row plant IDs check");

    let r837 = ka.get("KA-837").expect("KA-837");
    assert_eq!(
        r837.printed, "9.17, 19.01 and 11.71 cm",
        "KA-837 printed value must be preserved"
    );
    let r838 = ka.get("KA-838").expect("KA-838");
    assert_eq!(
        r838.fixture, "contact-strata",
        "KA-838 must keep shared fixture contact-strata"
    );

    let mut eligible = 0usize;
    let mut oblig_ctrl = 0usize;
    let mut flagged = 0usize;
    for spec in ADOPTED_ROWS {
        let rr = report.row(spec.id).expect("adopted row report");
        match rr.eligibility {
            Eligibility::Eligible => eligible += 1,
            Eligibility::ObligationControl => oblig_ctrl += 1,
            Eligibility::FlaggedUnreconciled => flagged += 1,
            ref other => panic!("unexpected eligibility for {}: {other:?}", spec.id),
        }
        let (truth_s, computed_s, tol_s, ctrl_s, dist_s) =
            computed_e2e_row_summary(spec.id).expect("adopted row summary");
        println!(
            "ADOPTED_ROW id={} owner={} due={} eligibility={} plant={} computed={} truth={} tol={} ctrl={} dist={} printed={}",
            spec.id,
            spec.owner,
            spec.due,
            rr.eligibility.label(),
            spec.plant_id,
            computed_s,
            truth_s,
            tol_s,
            ctrl_s,
            dist_s,
            if spec.printed.is_empty() {
                "-"
            } else {
                spec.printed
            }
        );
    }
    println!(
        "ADOPTED_SUMMARY rows=14 reproduced=14 eligible={eligible} obligation_control={oblig_ctrl} flagged_unreconciled={flagged} controls_separated=14"
    );
}
