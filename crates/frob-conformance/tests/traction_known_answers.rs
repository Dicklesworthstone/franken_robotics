#![deny(unsafe_code)]

//! Traction known-answer registry verification (`N18-KA`, §18.3–§18.20, Appendix M.17,
//! `GATE-TRAC-01`..`GATE-TRAC-12`, `GATE-GAUNT-02`).
//!
//! Covers all five named unit tests from `N18-KA`'s test plan:
//! - `ka_traction_registry_complete`
//! - `ka_traction_truths_recompute`
//! - `ka_traction_late_rows_recompute`
//! - `ka_traction_negative_controls_registered`
//! - `ka_traction_carriers_exist`
//!
//! Honors `FROB_N18_KA_ROOT` for isolated scratch negative controls run by
//! `scripts/e2e/traction_registry.sh` and `FROB_MILESTONE_EXIT=1` for M1 exit checks.
//! Never mutates committed files or deletes files/directories (AGENTS.md Rule 6).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, RegistryKind, validate_ledger, validate_provisional_tags,
};
use frob_conformance::compendium::d1::constant_twist_chord;
use frob_conformance::compendium::d5::MatQ;
use frob_conformance::compendium::rat::{r, ri};
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{
    RULE_GATES_PATH, SEED_FINDINGS_PATH, SEED_MAP_PATH, seed_tree,
};
use frob_conformance::gates_v0::GATES_PATH;
use frob_conformance::known_answers::{
    Eligibility, KNOWN_ANSWERS_PATH, ValidationOptions, load_and_validate, load_derivation_file,
    row_key,
};
use frob_conformance::pilots::PILOTS_PATH;
use frob_core::json::{self, Limits};
use frob_core::registry::toml::Value;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, KnownAnswers, RELATIONS_PATH, Row, Tolerance,
};
use frob_lie::{LieAlgebra, LieGroup, Se2, Se2Tangent, So2};

const IDMAP_PATH: &str = "planning/fable/beads/integration/load_state/main/idmap.json";
const TRAC_PLAN_START: u32 = 387;
const TRAC_PLAN_END: u32 = 425;
const TRAC_LATE_SLUGS: [&str; 4] = [
    "trac-ka-bound",
    "trac-ka-mode",
    "trac-ka-flops",
    "trac-ka-arc",
];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn real_workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root")
}

fn active_root() -> (PathBuf, bool) {
    if let Some(ov) = env::var_os("FROB_N18_KA_ROOT")
        && !ov.is_empty()
    {
        return (PathBuf::from(ov), true);
    }
    (real_workspace_root(), false)
}

fn at_exit() -> bool {
    env::var("FROB_MILESTONE_EXIT").is_ok_and(|s| s == "1" || s == "true")
}

fn scratch_dir(tag: &str) -> PathBuf {
    let base = env::var_os("FROB_KA_SCRATCH")
        .or_else(|| env::var_os("BIG_SCRATCH"))
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")));
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n18-ka")
        .join(format!("{tag}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn copy_rel(src_root: &Path, dst_root: &Path, rel: &str) {
    let src = src_root.join(rel);
    if !src.is_file() {
        return;
    }
    let dst = dst_root.join(rel);
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::copy(&src, &dst).expect("copy scratch file");
}

fn copy_dir_all(src: &Path, dst: &Path) {
    if !src.is_dir() {
        return;
    }
    fs::create_dir_all(dst).expect("mkdir scratch dir");
    for entry in fs::read_dir(src).expect("read dir") {
        let entry = entry.expect("dir entry");
        let p = entry.path();
        let target = dst.join(entry.file_name());
        if p.is_dir() {
            copy_dir_all(&p, &target);
        } else if p.is_file() {
            fs::copy(&p, &target).expect("copy scratch file");
        }
    }
}

fn stage_registry_tree(ws: &Path, tag: &str) -> PathBuf {
    let dst = scratch_dir(tag);
    for rel in [
        KNOWN_ANSWERS_PATH,
        ALLOCATIONS_PATH,
        CONTROLS_PATH,
        COUNTEREXAMPLES_PATH,
        RULE_GATES_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        RELATIONS_PATH,
        PILOTS_PATH,
        GATES_PATH,
        "crates/frob-conformance/registry/coverage_plan_time.toml",
        "registries/risks.toml",
        "registries/refusals.toml",
        "registries/invariants.toml",
        "registries/decisions.toml",
    ] {
        copy_rel(ws, &dst, rel);
    }
    copy_dir_all(&ws.join("docs/derivations"), &dst.join("docs/derivations"));
    // The pilot register refuses a result whose committed receipt is absent.
    copy_dir_all(&ws.join("docs/pilots"), &dst.join("docs/pilots"));
    copy_dir_all(&ws.join("receipts/pilots"), &dst.join("receipts/pilots"));
    dst
}

fn truth_text(row: &Row) -> Result<&str, String> {
    match &row.truth.value {
        Value::Str(s) => Ok(s.as_str()),
        other => Err(format!(
            "row `{}` expected string truth, got {other:?}",
            row_key(row)
        )),
    }
}

fn parse_printed_after(text: &str, prefix: &str, unit_marker: &str) -> Option<f64> {
    let start = text.find(prefix)? + prefix.len();
    let rest = &text[start..];
    let end = rest.find(unit_marker)?;
    let raw = rest[..end]
        .trim()
        .replace(',', "")
        .replace('−', "-")
        .replace(' ', "");
    let token = raw.rsplit('=').next()?.trim();
    token.parse::<f64>().ok()
}

// Each field has its own printed precision. The registry often gives both
// a coarse display value and a more precise parenthetical value.
fn check_decimal(
    row: &str,
    field: &str,
    printed: f64,
    exact: f64,
    places: i32,
) -> Result<(), String> {
    let scale = 10.0_f64.powi(places);
    let expected = (exact * scale).round() / scale;
    if !exact.is_finite() || printed != expected {
        return Err(format!(
            "{row} {field} mismatch: printed={printed} expected={expected} recomputed={exact}"
        ));
    }
    Ok(())
}

fn verify_rolling_drive(row: &Row) -> Result<(), String> {
    let theta = 32.0_f64;
    let (left, right, track) = (1., 1. + 6e-13, 0.5);
    let steps = 400;
    let dt = 1. / f64::from(steps);
    if !row.case.contains(
        "heading 32 rad, wheel speeds 1 and 1 + 6·10⁻¹³ m/s, track 0.5 m, 400 steps of 1/400 s",
    ) {
        return Err("KA-390 drive inputs differ from the admission case".into());
    }
    let v = (left + right) / 2.;
    let omega = (right - left) / track;
    // A difference of sines would lose the entire increment here.
    assert!(omega * dt > 0.);
    assert_eq!(theta + omega * dt, theta);
    let step = Se2::exp(Se2Tangent::new(omega * dt, [v * dt, 0.])).expect("wheel step");
    let heading = So2::from_angle(theta).expect("heading");
    let mut pose = Se2::from_parts(heading, [0.; 2]).expect("drive origin");
    for _ in 0..steps {
        pose = pose.compose(step).expect("compose rolling increment");
    }
    let [x, y] = pose.translation();
    let (dx, dy) = constant_twist_chord(v, omega, dt * f64::from(steps), theta);
    assert!((x - dx).hypot(y - dy) < 1e-13);
    let text = truth_text(row)?;
    let expected =
        format!("Translation about ({dx:.4}, {dy:.4}) m from the closed form ({dx:.8}, {dy:.8}) m");
    if text != expected {
        return Err(format!(
            "KA-390 displacement: expected {expected}, got {text}"
        ));
    }
    Ok(())
}

fn traction_late_ids(ws: &Path) -> Vec<String> {
    let ledger = AllocationLedger::load(ws).expect("load allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "N18-KA")
        .expect("N18-KA block must exist in allocations.toml");
    let first = blk.first.expect("N18-KA block must be issued (`first`)");
    let last = blk.last.expect("N18-KA block must be issued (`last`)");
    assert_eq!(blk.count, 4, "N18-KA block must request 4 numbers");
    assert_eq!(last - first + 1, 4, "N18-KA block width must equal 4");
    (first..=last).map(|n| format!("KA-{n}")).collect()
}

fn traction_all_ids(ws: &Path) -> Vec<String> {
    let mut ids: Vec<String> = (TRAC_PLAN_START..=TRAC_PLAN_END)
        .map(|n| format!("KA-{n}"))
        .collect();
    ids.extend(traction_late_ids(ws));
    ids
}

fn load_idmap_keys(path: &Path) -> Result<BTreeSet<String>, String> {
    let raw = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let doc = json::admit(&raw, &Limits::default())
        .map_err(|e| format!("parse {}: {e}", path.display()))?;
    let Some(members) = doc.root().as_object() else {
        return Err(format!("{} root must be a JSON object", path.display()));
    };
    Ok(members.iter().map(|m| m.name.clone()).collect())
}

fn check_carriers_against_graph(
    ws: &Path,
    rows: &[&Row],
    graph_keys: &BTreeSet<String>,
) -> Result<usize, String> {
    let mut verified = 0usize;
    for row in rows {
        let parsed = load_derivation_file(ws, &row.derivation)
            .map_err(|e| format!("load derivation `{}` for `{}`: {e}", row.derivation, row.id))?
            .ok_or_else(|| format!("missing derivation `{}` for `{}`", row.derivation, row.id))?;
        let mut found_for_row = 0usize;
        for entry in &parsed.front_matter.row_entries {
            if entry.id == row.id {
                let raw_carrier = entry
                    .carrier
                    .as_deref()
                    .or(parsed.front_matter.carrier.as_deref())
                    .ok_or_else(|| {
                        format!(
                            "derivation `{}` row `{}` missing `carrier`",
                            row.derivation, row.id
                        )
                    })?;
                for tok in raw_carrier.split(',') {
                    let key = tok.trim();
                    if key.is_empty() {
                        continue;
                    }
                    if !graph_keys.contains(key) {
                        return Err(format!(
                            "row `{}` derivation `{}` cites unknown carrier `{key}`",
                            row.id, row.derivation
                        ));
                    }
                    found_for_row += 1;
                    verified += 1;
                }
            }
        }
        if found_for_row == 0 {
            return Err(format!(
                "derivation `{}` does not list carrier keys for `{}`",
                row.derivation, row.id
            ));
        }
    }
    Ok(verified)
}

fn verify_plan_truths(ka: &KnownAnswers) -> Result<usize, String> {
    let mut checked = 0usize;
    let g = 9.81_f64;

    // KA-388: solid sphere rolling without slip: (5/7) * g * sin(10 deg) = 1.2168 m/s^2
    {
        let row = ka.get("KA-388").ok_or("missing KA-388")?;
        let txt = truth_text(row)?;
        let exact = (5.0 / 7.0) * g * 10.0_f64.to_radians().sin();
        let printed =
            parse_printed_after(txt, "α;", "m/s²").ok_or("KA-388 missing printed acceleration")?;
        check_decimal("KA-388", "acceleration", printed, exact, 4)?;
        checked += 1;
    }

    // KA-389: m_rim = 8 inscribed octagon perimeter deficit (~2.6%)
    {
        let row = ka.get("KA-389").ok_or("missing KA-389")?;
        let arc = std::f64::consts::FRAC_PI_4;
        let (x, y) = constant_twist_chord(1., 1., arc, 0.);
        let deficit_pct = (1. - x.hypot(y) / arc) * 100.;
        assert!((deficit_pct - 2.550_464_159_556_731).abs() < 1e-12);
        let printed = parse_printed_after(&row.control.text, "8), a", "% deficit")
            .ok_or("KA-389 missing octagon deficit")?;
        check_decimal("KA-389", "rim deficit", printed, deficit_pct, 1)?;
        let path = truth_text(row)?;
        if !path.contains("sinc(δ/2)·(cos(θ + δ/2), sin(θ + δ/2))") || !path.contains("sinc(0) = 1")
        {
            return Err("KA-389 missing midpoint chord or straight limit".into());
        }
        assert_eq!(constant_twist_chord(1., 0., arc, 0.), (arc, 0.));
        checked += 1;
    }

    // KA-390: near-straight differential drive. This does not discharge BD-033.
    {
        let row = ka.get("KA-390").ok_or("missing KA-390")?;
        verify_rolling_drive(row)?;
        checked += 2;
    }

    // KA-397: spinning uniform-pressure disk stop time (exact rationals: 50/327 and 100/981)
    {
        let t_exact_q = (ri(3) * r(5, 100) * ri(20)) / (ri(4) * r(5, 10) * r(981, 100));
        let t_mut_q = (r(5, 100) * ri(20)) / (ri(2) * r(5, 10) * r(981, 100));
        assert_eq!(t_exact_q, r(50, 327));
        assert_eq!(t_mut_q, r(100, 981));
        let t_exact = 50.0 / 327.0;
        let t_mut = 100.0 / 981.0;
        let row = ka.get("KA-397").ok_or("missing KA-397")?;
        let txt = truth_text(row)?;
        let printed =
            parse_printed_after(txt, "g):", "s (").ok_or("KA-397 missing printed stop time")?;
        check_decimal("KA-397", "stop_time", printed, t_exact, 3)?;
        let printed_mut = parse_printed_after(&row.control.text, "disk at", "s (")
            .ok_or("KA-397 missing mutant stop time")?;
        check_decimal("KA-397", "mutant_stop_time", printed_mut, t_mut, 3)?;
        checked += 2;
    }

    // KA-398: effective spin patch radius 2/3 and 3*pi/16
    {
        let hertz = 3.0 * std::f64::consts::PI / 16.0;
        assert!((hertz - 0.5890486).abs() < 1e-6);
        let row = ka.get("KA-398").ok_or("missing KA-398")?;
        let txt = truth_text(row)?;
        if !txt.contains("2a/3") || !txt.contains("3π·a/16") {
            return Err("KA-398 truth missing patch radius formulas".to_owned());
        }
        checked += 1;
    }

    // KA-400: thin ring sliding and spinning: 0.288 s (mutant 0.204 s)
    {
        let t_exact = 2.0_f64.sqrt() / (0.5 * g);
        let t_mut = 1.0 / (0.5 * g);
        let row = ka.get("KA-400").ok_or("missing KA-400")?;
        let txt = truth_text(row)?;
        let printed =
            parse_printed_after(txt, "g):", "s (").ok_or("KA-400 missing printed stop time")?;
        check_decimal("KA-400", "stop_time", printed, t_exact, 3)?;
        let printed_mut = parse_printed_after(&row.control.text, "stop at", "s /")
            .ok_or("KA-400 missing mutant stop time")?;
        check_decimal("KA-400", "mutant_stop_time", printed_mut, t_mut, 3)?;
        checked += 2;
    }

    // KA-403: backlash crossing (17.5 ms) and inelastic output speed (exact 1/12 = 0.083 rad/s)
    {
        let t_cross_ms = (0.5_f64.to_radians() * 10.0 / 5.0) * 1000.0;
        let j = r(1, 10_000);
        let n = ri(10);
        let w0 = ri(5);
        let i_out = r(5, 100);
        let w_out_q = ((&j * &n) * w0) / (((&j * &n) * n) + i_out);
        assert_eq!(w_out_q, r(1, 12));
        let row = ka.get("KA-403").ok_or("missing KA-403")?;
        let txt = truth_text(row)?;
        let printed_t = parse_printed_after(txt, "β·N/ω₀ =", "ms (")
            .ok_or("KA-403 missing printed crossing time")?;
        let printed_w = parse_printed_after(txt, "I_out) =", "rad/s (")
            .ok_or("KA-403 missing printed output speed")?;
        check_decimal("KA-403", "crossing_time_ms", printed_t, t_cross_ms, 1)?;
        check_decimal("KA-403", "output_speed", printed_w, 1.0 / 12.0, 3)?;
        checked += 2;
    }

    // KA-404: Stefan squeeze-film times (0.038 s, 2.3 s, 0.76 s)
    {
        let squeeze = |eta: f64, a: f64, load: f64| -> f64 {
            3.0 * std::f64::consts::PI * eta * a.powi(4) / (4.0 * load * 1e-5_f64.powi(2))
        };
        let t1 = squeeze(1e-3, 0.02, 100.0);
        let t2 = squeeze(60e-3, 0.02, 100.0);
        let t3 = squeeze(1e-3, 0.06, 400.0);
        let row = ka.get("KA-404").ok_or("missing KA-404")?;
        let txt = truth_text(row)?;
        let p1 = parse_printed_after(txt, "100 N:", "s (").ok_or("KA-404 missing water 2 cm")?;
        let p2 = parse_printed_after(txt, "same:", "s (").ok_or("KA-404 missing oil 2 cm")?;
        let p3 = parse_printed_after(txt, "400 N:", "s (").ok_or("KA-404 missing water 6 cm")?;
        check_decimal("KA-404", "water_2cm", p1, t1, 3)?;
        check_decimal("KA-404", "oil_2cm", p2, t2, 1)?;
        check_decimal("KA-404", "water_6cm", p3, t3, 2)?;
        for (field, prefix, time, places) in [
            ("water_2cm", "0.038 s (", t1, 4),
            ("oil_2cm", "2.3 s (", t2, 2),
            ("water_6cm", "0.76 s (", t3, 3),
        ] {
            let printed = parse_printed_after(txt, prefix, "s)")
                .ok_or_else(|| format!("KA-404 missing precise {field} time"))?;
            check_decimal("KA-404", field, printed, time, places)?;
        }
        checked += 6;
    }

    // KA-413: split-grip sole capacity (exact rationals: 0.525, 0.690, 867/1400 ≈ 0.619)
    {
        let mu_l = r(1, 4);
        let mu_h = r(4, 5);
        let cap = |z: i64, w: i64| {
            let f = r(1, 2) + r(z, w);
            (ri(1) - f.clone()) * mu_l.clone() + f * mu_h.clone()
        };
        assert_eq!(cap(0, 40), r(21, 40)); // 0.525
        assert_eq!(cap(12, 40), r(69, 100)); // 0.690
        assert_eq!(cap(12, 70), r(867, 1400)); // 0.619286
        let row = ka.get("KA-413").ok_or("missing KA-413")?;
        let txt = truth_text(row)?;
        let p0 = parse_printed_after(txt, "capacity", "·N at z = 0")
            .ok_or("KA-413 missing z=0 capacity")?;
        let p40 = parse_printed_after(txt, "z = 12 mm,", "·N for w = 40")
            .ok_or("KA-413 missing w=40 capacity")?;
        let p70 = parse_printed_after(txt, "w = 40 mm and", "·N for w = 70")
            .ok_or("KA-413 missing w=70 capacity")?;
        check_decimal("KA-413", "cap_z0", p0, 21.0 / 40.0, 3)?;
        check_decimal("KA-413", "cap_w40", p40, 69.0 / 100.0, 3)?;
        check_decimal("KA-413", "cap_w70", p70, 867.0 / 1400.0, 3)?;
        checked += 3;
    }

    // KA-415: Bekker plate sinkage = 19.6 mm (19.62 mm)
    {
        let z_mm = (20.0_f64 / (1.0 / 0.1 + 1500.0)).powf(1.0 / 1.1) * 1000.0;
        let row = ka.get("KA-415").ok_or("missing KA-415")?;
        let txt = truth_text(row)?;
        let pz =
            parse_printed_after(txt, "p = 20 kPa: z =", "mm (").ok_or("KA-415 missing sinkage")?;
        check_decimal("KA-415", "sinkage_mm", pz, z_mm, 1)?;
        checked += 1;
    }

    // KA-416: track thrust limit 389 N and 20% slip 293 N
    {
        let f_lim = 0.1 * 1000.0 + 500.0 * 30.0_f64.to_radians().tan();
        let f_20 = f_lim * (1.0 - (0.025 / (0.2 * 0.5)) * (1.0 - (-(0.2_f64 * 0.5) / 0.025).exp()));
        let row = ka.get("KA-416").ok_or("missing KA-416")?;
        let txt = truth_text(row)?;
        let plim = parse_printed_after(txt, "limit", "N (").ok_or("KA-416 missing limit thrust")?;
        let p20 =
            parse_printed_after(txt, "388.7 N),", "N (").ok_or("KA-416 missing 20% slip thrust")?;
        check_decimal("KA-416", "limit_N", plim, f_lim, 0)?;
        check_decimal("KA-416", "slip20_N", p20, f_20, 0)?;
        checked += 2;
    }

    // KA-418: two separated stations remove yaw. Translation along
    // the track remains free. The slip column is the planar Lie bracket.
    {
        let row = ka.get("KA-418").ok_or("missing KA-418")?;
        if truth_text(row)? != "v_y + a·ω = 0 and v_y − a·ω = 0 force ω = 0" {
            return Err("KA-418 no-slip station equations changed".into());
        }
        let yaw = Se2Tangent::new(1., [0., 0.]);
        let rows = [r(1, 4), r(-1, 4)].map(|x| {
            let station = Se2Tangent::new(0., [x.to_f64(), 0.]);
            assert_eq!(yaw.bracket(station).linear, [0., x.to_f64()]);
            vec![ri(0), ri(1), x]
        });
        let lateral = MatQ::from_rows(rows.into());
        assert_eq!(lateral.nullspace_basis(), [vec![ri(1), ri(0), ri(0)]]);
        checked += 1;
    }

    // KA-423: half-precision kappa = 4,801, kappa*u16 = 4801/2048 = 2.344 (2.34), mutant 4.688
    {
        let kappa = ri(1) + ri(48) * ri(100);
        assert_eq!(kappa, ri(4801));
        let ku16 = kappa.clone() * r(1, 2048);
        let ku16_mut = kappa * r(1, 1024);
        assert_eq!(ku16, r(4801, 2048));
        assert_eq!(ku16_mut, r(4801, 1024));
        assert_eq!(r(9 * 7, 27), r(7, 3));
        assert_eq!(r(9 * 6, 35), r(54, 35));
        assert_eq!(r(9 * 6, 18), ri(3));
        let row = ka.get("KA-423").ok_or("missing KA-423")?;
        let txt = truth_text(row)?;
        let p_k = parse_printed_after(txt, "48/0.01 =", "and").ok_or("KA-423 missing kappa")?;
        let p_ku =
            parse_printed_after(txt, "4,801/2,048 =", "(").ok_or("KA-423 missing kappa*u16")?;
        check_decimal("KA-423", "kappa", p_k, 4801.0, 0)?;
        check_decimal("KA-423", "kappa_u16", p_ku, 4801.0 / 2048.0, 3)?;
        checked += 2;
    }

    Ok(checked)
}

fn verify_late_truths(ws: &Path, ka: &KnownAnswers) -> Result<usize, String> {
    let late_ids = traction_late_ids(ws);
    let mut checked = 0usize;

    // 1. Response-batch bound at equality (exact rationals + norm check)
    {
        let row = ka
            .get(&late_ids[0])
            .ok_or_else(|| format!("missing {}", late_ids[0]))?;
        assert_eq!(row.slug, "trac-ka-bound");
        let x1 = r(101, 100);
        let x2 = r(99, 100);
        let r1 = ri(3) - (ri(2) * x1.clone() + x2.clone());
        let r2 = ri(3) - (x1.clone() + ri(2) * x2.clone());
        assert_eq!(r1, r(-1, 100));
        assert_eq!(r2, r(1, 100));
        let e1 = x1 - ri(1);
        let e2 = x2 - ri(1);
        assert_eq!((&e1 * &e1) + (&e2 * &e2), r(1, 5000));
        assert_eq!((&r1 * &r1) + (&r2 * &r2), r(1, 5000));
        let norm = (1.0_f64 / 5000.0).sqrt();
        let bad_bound = norm / 3.0;
        let txt = truth_text(row)?;
        let p_r =
            parse_printed_after(txt, "norm", "; true").ok_or("late bound missing residual norm")?;
        let p_e = parse_printed_after(txt, "error norm", ": the")
            .ok_or("late bound missing error norm")?;
        let p_bad = parse_printed_after(&row.control.text, "claims", "and")
            .ok_or("late bound missing lambda=3 mutant value")?;
        check_decimal(&row.id, "residual_norm", p_r, norm, 6)?;
        check_decimal(&row.id, "error_norm", p_e, norm, 6)?;
        check_decimal(&row.id, "mutant_lambda3", p_bad, bad_bound, 6)?;
        assert!(bad_bound < norm, "lambda=3 bound must violate true error");
        checked += 3;
    }

    // 2. Mode guard (exact integer N checks)
    {
        let row = ka
            .get(&late_ids[1])
            .ok_or_else(|| format!("missing {}", late_ids[1]))?;
        assert_eq!(row.slug, "trac-ka-mode");
        let mu_n: i64 = 5;
        assert_eq!(mu_n - 4, 1);
        assert_eq!(6 - mu_n, 1);
        let txt = truth_text(row)?;
        if !txt.contains("slack 1 N") || !txt.contains("net 1 N") {
            return Err(format!("{} missing exact 1 N slack/net values", row.id));
        }
        checked += 1;
    }

    // 3. Flop count of response batch (exact integer and rational arithmetic)
    {
        let row = ka
            .get(&late_ids[2])
            .ok_or_else(|| format!("missing {}", late_ids[2]))?;
        assert_eq!(row.slug, "trac-ka-flops");
        let n: i64 = 96;
        let factor = n * n * n / 3;
        let solve = 2 * n * n;
        let per_col = factor + solve;
        let all_64 = 64 * per_col;
        let batch_64 = factor + 64 * solve;
        assert_eq!(factor, 294_912);
        assert_eq!(solve, 18_432);
        assert_eq!(per_col, 313_344);
        assert_eq!(all_64, 20_054_016);
        assert_eq!(batch_64, 1_474_560);
        let ratio_64 = r(all_64, batch_64);
        assert_eq!(ratio_64, r(68, 5)); // 13.6 exact

        let first_ge_10 = (1_i64..=64)
            .find(|&m| r(m * per_col, factor + m * solve) >= ri(10))
            .expect("ratio reaches 10");
        assert_eq!(first_ge_10, 23);
        assert!(r(22 * per_col, factor + 22 * solve) < ri(10));
        assert!(r(23 * per_col, factor + 23 * solve) >= ri(10));

        let txt = truth_text(row)?;
        for expected in [
            "294,912",
            "18,432",
            "313,344",
            "20,054,016",
            "1,474,560",
            "13.6",
            "23 columns",
        ] {
            if !txt.contains(expected) {
                return Err(format!("{} missing exact value `{expected}`", row.id));
            }
        }
        checked += 7;
    }

    // 4. Swept arc sagitta and path-length dilation
    {
        let row = ka
            .get(&late_ids[3])
            .ok_or_else(|| format!("missing {}", late_ids[3]))?;
        assert_eq!(row.slug, "trac-ka-arc");
        let r_arm = 1.0_f64;
        let r_tip = 0.05_f64;
        let half_angle = 60.0_f64.to_radians();
        let x_end = r_arm * half_angle.cos();
        let y_end = r_arm * half_angle.sin();
        let padded_chord = x_end + r_tip;
        let sagitta = r_arm * (1.0 - half_angle.cos());
        let bound_x = x_end + sagitta + r_tip;
        let arc_len = r_arm * (2.0 * half_angle);
        let chord_len = 2.0 * y_end;
        let dilation = 0.5 * (arc_len * arc_len - chord_len * chord_len).sqrt();

        assert!((x_end - 0.5).abs() < 1e-12);
        assert!((y_end - 0.866_025_403_784).abs() < 1e-9);
        assert!((padded_chord - 0.55).abs() < 1e-12);
        assert!((sagitta - 0.5).abs() < 1e-12);
        assert!((bound_x - 1.05).abs() < 1e-12);
        assert!(padded_chord < 1.0 && bound_x > 1.0);
        assert!(dilation >= sagitta);
        assert!((dilation - 0.588_746_729).abs() < 1e-6);

        let txt = truth_text(row)?;
        let p_chord = parse_printed_after(txt, "reaches x =", "m;").ok_or("arc missing chord")?;
        let p_sag = parse_printed_after(txt, "cos(Δθ/2)) =", "m,").ok_or("arc missing sagitta")?;
        let p_bnd =
            parse_printed_after(txt, "bound reaches", "m and").ok_or("arc missing bound")?;
        let p_dil = parse_printed_after(txt, "‖B − A‖²) =", "m ≥").ok_or("arc missing dilation")?;
        check_decimal(&row.id, "padded_chord", p_chord, padded_chord, 2)?;
        check_decimal(&row.id, "sagitta", p_sag, sagitta, 1)?;
        check_decimal(&row.id, "bound_x", p_bnd, bound_x, 2)?;
        check_decimal(&row.id, "dilation", p_dil, dilation, 3)?;
        checked += 4;
    }

    Ok(checked)
}

// ---------------------------------------------------------------------------
// Test 1: ka_traction_registry_complete
// ---------------------------------------------------------------------------

#[test]
fn ka_traction_registry_complete() {
    let (ws, overridden) = active_root();
    assert!(
        !ws.join("crates/frob-conformance/registry/known_answers/traction.toml")
            .exists(),
        "N38a-12 one-file rule forbids registry/known_answers/traction.toml"
    );

    let opts = ValidationOptions::for_root(&ws);
    let (ka, report) = load_and_validate(&ws, &opts)
        .unwrap_or_else(|e| panic!("known_answers.toml failed validation: {e}"));
    assert!(
        ka.get("KA-999999").is_none(),
        "unknown KA number must not resolve"
    );

    let all_ids = traction_all_ids(&ws);
    assert_eq!(all_ids.len(), 43, "39 plan-time + 4 late Traction rows");
    for id in &all_ids {
        let row = ka
            .get(id)
            .unwrap_or_else(|| panic!("missing Traction row `{id}` in known_answers.toml"));
        assert!(!row.section.trim().is_empty(), "{id} empty section");
        assert!(!row.owner.trim().is_empty(), "{id} empty owner");
        assert!(!row.fixture.trim().is_empty(), "{id} empty fixture");
        assert!(!row.case.trim().is_empty(), "{id} empty case");
        assert!(!row.derivation.trim().is_empty(), "{id} empty derivation");
        assert!(
            ws.join(&row.derivation).is_file(),
            "{id} derivation file `{}` missing",
            row.derivation
        );
    }

    // Exact required fixture identities
    assert_eq!(
        ka.get("KA-403").expect("KA-403").fixture,
        "backlash-closure/contact-card"
    );
    assert_eq!(ka.get("KA-413").expect("KA-413").fixture, "quad-split-grip");
    if let Some(ka616) = ka.get("KA-616") {
        assert_eq!(ka616.same_as, "KA-413");
        assert_eq!(ka616.fixture, "quad-split-grip");
    }

    // Issued late block and zero trac-ka- tag leaks outside `slug`
    let ledger = AllocationLedger::load(&ws).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("allocations.toml must validate");
    let late_ids = traction_late_ids(&ws);
    for (id, expected_slug) in late_ids.iter().zip(TRAC_LATE_SLUGS) {
        let row = ka.get(id).expect("late Traction row");
        assert_eq!(row.slug, expected_slug, "{id} slug order mismatch");
        assert!(
            !row.fixture.contains("trac-ka-") && !row.derivation.contains("trac-ka-"),
            "{id} leaked provisional tag outside slug"
        );
        let deriv_text = fs::read_to_string(ws.join(&row.derivation)).expect("read derivation");
        assert!(
            !deriv_text.contains("trac-ka-"),
            "{id} derivation `{}` leaked provisional tag",
            row.derivation
        );
    }
    let current_milestone = if at_exit() { "M1" } else { "M0" };
    validate_provisional_tags(&ws, &ledger, current_milestone, &[])
        .unwrap_or_else(|e| panic!("provisional tag validation failed: {e:?}"));

    // Every Traction row report exists and none of KA-390/KA-398/KA-407/KA-424 is eligible
    let rep_by_key: BTreeMap<&str, _> = report.rows.iter().map(|r| (r.key.as_str(), r)).collect();
    for id in ["KA-390", "KA-398", "KA-407", "KA-424"] {
        let rr = rep_by_key.get(id).expect("row report");
        assert!(
            !rr.is_eligible(),
            "{id} must remain an obligation, never eligible"
        );
    }

    if !overridden {
        // Negative control 1: deleting KA-400 from a scratch copy must fail validation.
        let tmp = stage_registry_tree(&ws, "del-ka400");
        let ka_path = tmp.join(KNOWN_ANSWERS_PATH);
        let raw = fs::read_to_string(&ka_path).expect("read scratch known_answers.toml");
        let start = raw.find("[[ka]]\nid = \"KA-400\"").expect("find KA-400");
        let end = raw.find("[[ka]]\nid = \"KA-401\"").expect("find KA-401");
        let mutated = format!("{}{}", &raw[..start], &raw[end..]);
        fs::write(&ka_path, mutated).expect("write deleted-row scratch");
        let err = load_and_validate(&tmp, &ValidationOptions::for_root(&tmp))
            .expect_err("deleting KA-400 must fail validation");
        assert!(
            err.to_string().contains("KA-400") || err.to_string().contains("missing-number"),
            "unexpected error for deleted KA-400: {err}"
        );

        // Negative control 2: leaving a `trac-ka-` tag in a derivation at M1 exit fails
        // `provisional-tag-past-due`.
        let tmp_tag = stage_registry_tree(&ws, "tag-past-due");
        let deriv = tmp_tag.join("docs/derivations/traction-response-batch-bound.md");
        let mut body = fs::read_to_string(&deriv).expect("read scratch derivation");
        body.push_str("\nLeaked tag: trac-ka-bound\n");
        fs::write(&deriv, body).expect("write tag leak");
        let tmp_ledger = AllocationLedger::load(&tmp_tag).expect("load scratch ledger");
        let tag_err = validate_provisional_tags(&tmp_tag, &tmp_ledger, "M1", &[])
            .expect_err("leaked trac-ka-bound at M1 exit must fail");
        assert!(
            tag_err.iter().any(|v| {
                v.reason.as_str() == "provisional-tag-past-due" || v.tag.contains("trac-ka-bound")
            }),
            "unexpected tag leak error: {tag_err:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// Test 2: ka_traction_truths_recompute
// ---------------------------------------------------------------------------

#[test]
fn ka_traction_truths_recompute() {
    let (ws, overridden) = active_root();
    let (ka, _) = KnownAnswers::load(&ws).expect("load known_answers.toml");
    let count = verify_plan_truths(&ka).unwrap_or_else(|e| panic!("recompute failed: {e}"));
    assert_eq!(count, 26, "recomputed plan quantities");

    // A drift in the eighth decimal place used to survive the four-digit
    // substring checks. A non-finite value also survived the relative test.
    let mut changed = ka.get("KA-390").expect("KA-390").clone();
    let wrong = truth_text(&changed)
        .expect("drive truth")
        .replace("0.83422336", "0.83422337");
    changed.truth.value = Value::Str(wrong);
    let error = verify_rolling_drive(&changed).expect_err("changed drive displacement");
    assert!(error.contains("KA-390 displacement"));
    assert!(check_decimal("KA-404", "oil_2cm", f64::NAN, 2.26, 2).is_err());
    assert!(check_decimal("KA-404", "oil_2cm", 2.27, 2.26195, 2).is_err());

    if !overridden {
        // Negative control: mutating KA-400's 0.288 s truth to the mutant's 0.204 s must fail.
        let tmp = stage_registry_tree(&ws, "edit-ka400");
        let ka_path = tmp.join(KNOWN_ANSWERS_PATH);
        let raw = fs::read_to_string(&ka_path).expect("read scratch known_answers.toml");
        let edited = raw.replacen("0.288 s (0.2883 s)", "0.204 s (0.2039 s)", 1);
        assert_ne!(raw, edited, "expected KA-400 truth replacement");
        fs::write(&ka_path, edited).expect("write edited scratch");
        let (ka_bad, _) = KnownAnswers::load(&tmp).expect("load edited known_answers.toml");
        let err = verify_plan_truths(&ka_bad)
            .expect_err("mutating KA-400 truth 0.288 -> 0.204 must fail recompute");
        assert!(
            err.contains("KA-400"),
            "expected KA-400 in error, got: {err}"
        );
    }
}

// ---------------------------------------------------------------------------
// Test 3: ka_traction_late_rows_recompute
// ---------------------------------------------------------------------------

#[test]
fn ka_traction_late_rows_recompute() {
    let (ws, _) = active_root();
    let (ka, _) = KnownAnswers::load(&ws).expect("load known_answers.toml");
    let count =
        verify_late_truths(&ws, &ka).unwrap_or_else(|e| panic!("late recompute failed: {e}"));
    assert_eq!(count, 15, "expected all 15 late-row checks");
}

// ---------------------------------------------------------------------------
// Test 4: ka_traction_negative_controls_registered
// ---------------------------------------------------------------------------

#[test]
#[allow(clippy::print_stdout)] // prints the `traction_seed` lines scripts/e2e/traction_registry.sh reads
fn ka_traction_negative_controls_registered() {
    let (ws, _) = active_root();
    let tmp = stage_registry_tree(&ws, "seed-trac");

    let pass1 = seed_tree(&tmp, None).unwrap_or_else(|e| panic!("seed_tree pass 1 failed: {e}"));
    let seeded_ka_bytes_1 =
        fs::read(tmp.join(KNOWN_ANSWERS_PATH)).expect("read seeded known_answers.toml");
    let pass2 = seed_tree(&tmp, None).unwrap_or_else(|e| panic!("seed_tree pass 2 failed: {e}"));
    let seeded_ka_bytes_2 =
        fs::read(tmp.join(KNOWN_ANSWERS_PATH)).expect("read seeded known_answers.toml pass 2");
    assert_eq!(
        seeded_ka_bytes_1, seeded_ka_bytes_2,
        "seed_tree second pass must be byte-idempotent on known_answers.toml"
    );
    assert_eq!(
        pass1.controls.len(),
        pass2.controls.len(),
        "seed_tree second pass must produce identical control count"
    );
    assert!(pass2.is_noop(), "second seed changed registry data");

    let (ka_seeded, rep) = load_and_validate(&tmp, &ValidationOptions::for_root(&tmp))
        .unwrap_or_else(|e| panic!("seeded known_answers.toml failed validation: {e}"));
    let rep_by_key: BTreeMap<&str, _> = rep.rows.iter().map(|r| (r.key.as_str(), r)).collect();

    let all_ids = traction_all_ids(&tmp);
    let mut with_nc = 0usize;
    for id in &all_ids {
        let row = ka_seeded.get(id).expect("seeded Traction row");
        let rr = rep_by_key.get(id.as_str()).expect("seeded row report");
        let controls = &row.control.nc;
        for nc in controls {
            assert!(
                pass2.controls.iter().any(|c| c.id == *nc),
                "{id} missing {nc}"
            );
        }
        // The e2e audit needs the actual seeded IDs, including shared NCs.
        println!(
            "traction_seed\t{id}\t{}\t{}",
            rr.eligibility.label(),
            if controls.is_empty() {
                "none".to_owned()
            } else {
                controls.join(",")
            }
        );
        match id.as_str() {
            "KA-398" | "KA-424" => {
                assert!(row.control.nc.is_empty(), "{id} has no stated control");
                assert_eq!(
                    rr.eligibility,
                    Eligibility::ObligationControl,
                    "{id} must report obligation: control"
                );
                assert!(!rr.is_eligible(), "{id} must never be eligible");
            }
            "KA-390" | "KA-407" => {
                assert!(
                    !row.control.nc.is_empty(),
                    "{id} stated control must seed NC- identifier(s)"
                );
                assert_eq!(row.tolerance, Tolerance::ToSet);
                assert_eq!(
                    rr.eligibility,
                    Eligibility::ObligationTolerance,
                    "{id} must report obligation: tolerance"
                );
                assert!(!rr.is_eligible(), "{id} must never be eligible");
                with_nc += 1;
            }
            _ => {
                assert!(
                    !row.control.nc.is_empty(),
                    "{id} stated/owner-set control must resolve to NC- identifier(s)"
                );
                assert!(
                    row.control.nc.iter().all(|nc| nc.starts_with("NC-")),
                    "{id} control.nc must contain NC- identifiers: {:?}",
                    row.control.nc
                );
                assert!(
                    !rr.states.contains(&Eligibility::ObligationControl),
                    "{id} must not remain obligation: control after seeding"
                );
                with_nc += 1;
            }
        }
    }
    assert_eq!(
        with_nc, 41,
        "41 of 43 Traction rows must have registered NC- controls after seeding"
    );
}

// ---------------------------------------------------------------------------
// Test 5: ka_traction_carriers_exist
// ---------------------------------------------------------------------------

#[test]
fn ka_traction_carriers_exist() {
    let (ws, _) = active_root();
    let (ka, _) = KnownAnswers::load(&ws).expect("load known_answers.toml");
    let all_ids = traction_all_ids(&ws);
    let rows: Vec<&Row> = all_ids
        .iter()
        .map(|id| ka.get(id).expect("Traction row"))
        .collect();

    let idmap = load_idmap_keys(&real_workspace_root().join(IDMAP_PATH))
        .expect("load exported bead graph idmap.json");
    let verified = check_carriers_against_graph(&ws, &rows, &idmap)
        .unwrap_or_else(|e| panic!("carrier check failed: {e}"));
    assert!(verified >= 43, "expected at least one carrier per row");

    // Synthetic graph fixture negative control: removing BD-085 must fail loudly naming BD-085.
    let mut synthetic_graph = idmap;
    assert!(synthetic_graph.remove("BD-085"));
    let err = check_carriers_against_graph(&ws, &rows, &synthetic_graph)
        .expect_err("missing carrier BD-085 in synthetic graph must fail");
    assert!(
        err.contains("BD-085"),
        "expected missing carrier error to name BD-085, got: {err}"
    );
}
