#![deny(unsafe_code)]

//! Negative controls for the seven thesis rows (`KA-009` to `KA-013`, `KA-015`, `KA-016`)
//! and tolerance decisions for the four rows printed `to set` (`KA-001`, `KA-003`, `KA-004`,
//! `KA-006`) (`N00-33`, Appendix M.1, M.4, M.6, M.37, §38.11, `GATE-GAUNT-01`, `GATE-GAUNT-02`).
//!
//! Run as:
//!   `cargo test -p frob-conformance --test ka_controls_part0_8`

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::control_runner::mutation::{
    MutationRoute, build_test_executable_once, check_manifest_declares_feature,
    resolve_mutation_route,
};
use frob_conformance::control_runner::{
    ControlRunnerConfig, ControlStatus, check_mutation_guard, run_controls_for_gate_default,
};
use frob_conformance::controls::{
    CONTROLS_PATH, check_registry, load_and_validate_with_known_answers, serialize_controls_file,
};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::known_answers::{
    CoveragePlanTime, Eligibility, ValidationOptions, check_changes_are_dated,
    compute_obligations_report_with_controls, is_no_stated_control, load_and_validate,
    load_derivation_file, load_plan_time_seed,
};
use frob_conformance::thesis::calc::{
    CODE_CLAIM_EXCEEDS_CEILING, CODE_DOMAIN, check_speed_claim, compute_per_decision, q_int,
    q_ratio, residual_ceiling,
};
use frob_conformance::tiers::Milestone;
use frob_core::testkit::registry::{ControlKind, ControlState, Controls, Tolerance};

/// Seven thesis mutation controls registered by `N00-33`.
const THESIS_CONTROLS: &[(&str, &str, &str, &str)] = &[
    (
        "NC-0665",
        "KA-009",
        "nc-0665",
        "frob-conformance::thesis::calc::restricted_mean",
    ),
    (
        "NC-0666",
        "KA-010",
        "nc-0666",
        "frob-conformance::thesis::calc::step_share_ceiling",
    ),
    (
        "NC-0667",
        "KA-011",
        "nc-0667",
        "frob-conformance::thesis::calc::cycle_ratio",
    ),
    (
        "NC-0668",
        "KA-012",
        "nc-0668",
        "frob-conformance::thesis::calc::turn_cap",
    ),
    (
        "NC-0669",
        "KA-013",
        "nc-0669",
        "frob-conformance::thesis::calc::compute_per_decision",
    ),
    (
        "NC-0670",
        "KA-015",
        "nc-0670",
        "frob-conformance::thesis::calc::pruning_cap",
    ),
    (
        "NC-0671",
        "KA-016",
        "nc-0671",
        "frob-conformance::thesis::calc::paired_gain",
    ),
];

/// Serialize nested Cargo control-runner builds within one test process so all
/// seven controls share one isolated `CARGO_TARGET_DIR` without lock contention.
static BUILD_LOCK: Mutex<()> = Mutex::new(());
static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root")
}

fn shared_control_target_dir() -> PathBuf {
    if let Some(dir) = env::var_os("FROB_N00_33_TARGET_DIR")
        .or_else(|| env::var_os("FROB_PLANTED_TARGET_DIR"))
        .filter(|v| !v.is_empty())
    {
        let p = PathBuf::from(dir);
        fs::create_dir_all(&p).expect("create shared planted target dir");
        if env::var_os("FROB_N00_33_TARGET_DIR").is_none()
            && let Some(prod) = env::var_os("CARGO_TARGET_DIR").filter(|v| !v.is_empty())
        {
            let prod_p = PathBuf::from(prod);
            let p_canon = p.canonicalize().unwrap_or_else(|_| p.clone());
            let prod_canon = prod_p.canonicalize().unwrap_or(prod_p);
            assert_ne!(
                p_canon, prod_canon,
                "FROB_PLANTED_TARGET_DIR must not share the product run's CARGO_TARGET_DIR"
            );
        }
        return p;
    }
    let base = env::var_os("RCH_TARGET_BASE")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let p = base.join(format!("frob-n00-33-ctrl-{}", std::process::id()));
    fs::create_dir_all(&p).expect("create isolated N00-33 target dir");
    p
}

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = base.join(format!(
        "frob-n00-33-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

/// Run the clean `g1_known_answers -- <ka_id>` carrier, then run `control_runner`
/// on `nc_id` (rebuilding with `--features gauntlet-mutations,<feature>`), and assert:
/// 1. Clean build passes (`exit 0`, entry outcome `pass`).
/// 2. Mutant build fails and is classified `ControlStatus::Caught` (never `CaughtUnexpected`).
/// 3. The mutant's observed output contains every expected wrong-value token.
fn verify_thesis_control_caught(nc_id: &str, ka_id: &str, expected_mutant_tokens: &[&str]) {
    let _guard = BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let root = workspace_root();
    let target_dir = shared_control_target_dir();
    let receipts_dir = scratch_dir(&format!("receipts-{ka_id}"));

    // 1. Clean run (no defect selected) of the exact row using the cached `--features planted`
    //    test binary must pass; Step 2 reuses the exact same build via `BUILD_CACHE` (RC2-43).
    let (exe, _) = build_test_executable_once(
        &root,
        "frob-conformance",
        "g1_known_answers",
        "planted",
        &target_dir,
        true,
    )
    .expect("build g1_known_answers once with --features planted");
    let clean_out = Command::new(&exe) // ubs:ignore - Cargo compiler-artifact test executable
        .arg(ka_id)
        .current_dir(root.join("crates/frob-conformance"))
        .env("CARGO_MANIFEST_DIR", root.join("crates/frob-conformance"))
        .env("CARGO_PKG_NAME", "frob-conformance")
        .env("FROB_TEST_SEED", "0")
        .env("FROB_GAUNTLET_RECEIPTS_DIR", &receipts_dir)
        .env_remove(frob_core::planted::ENV_VAR)
        .output()
        .expect("invoke g1_known_answers binary for clean baseline");
    let clean_stdout = String::from_utf8_lossy(&clean_out.stdout);
    let clean_stderr = String::from_utf8_lossy(&clean_out.stderr);
    assert!(
        clean_out.status.success(),
        "clean g1_known_answers -- {ka_id} failed:\nstdout:\n{clean_stdout}\nstderr:\n{clean_stderr}"
    );
    assert!(
        clean_stdout.contains(&format!("entry ka:{ka_id}@host [host]: pass")),
        "clean g1_known_answers -- {ka_id} missing pass entry line:\n{clean_stdout}"
    );

    // 2. Mutant build via N38b-04 control runner must be classified Caught (not CaughtUnexpected).
    let (controls, has_reg) = Controls::load(&root).expect("load controls.toml");
    assert!(has_reg, "controls.toml must exist");
    let ctrl = controls
        .get(nc_id)
        .unwrap_or_else(|| panic!("control {nc_id} missing from controls.toml"));
    assert_eq!(ctrl.seed, ka_id);

    let mut cfg = ControlRunnerConfig::new(root.clone(), Milestone::M0);
    cfg.tier_target = "g1_known_answers".to_owned();
    cfg.cargo_target_dir = Some(target_dir);
    cfg.offline = true;
    cfg.evidence_dir = None;

    let subset = Controls::parse_str(
        &serialize_controls_file(std::slice::from_ref(ctrl)),
        CONTROLS_PATH,
    )
    .expect("serialize single thesis control");
    let verdict = run_controls_for_gate_default("GATE-GAUNT-02", true, &subset, &cfg);
    assert_eq!(
        verdict.lines.len(),
        1,
        "expected exactly one control line for {nc_id}"
    );
    let line = &verdict.lines[0];
    assert_eq!(
        line.status,
        ControlStatus::Caught,
        "{nc_id} ({ka_id}) must be Caught (not CaughtUnexpected/Missed/Stale), got {:?}: observed={:?}, detail={:?}",
        line.status,
        line.observed,
        line.detail
    );
    for tok in expected_mutant_tokens {
        assert!(
            line.observed.contains(tok),
            "{nc_id} ({ka_id}) observed output must contain mutant value `{tok}`:\n{}",
            line.observed
        );
    }
}

/// Independent double-precision SE(2) exponential displacement for planar drive (`KA-003`).
fn se2_planar_displacement(theta0: f64, v: f64, omega: f64, dt: f64) -> (f64, f64) {
    let dtheta = omega * dt;
    let (a, b) = if dtheta.abs() < 1e-4 {
        let d2 = dtheta * dtheta;
        (
            1.0 - d2 / 6.0 + (d2 * d2) / 120.0,
            dtheta * (0.5 - d2 / 24.0 + (d2 * d2) / 720.0),
        )
    } else {
        (dtheta.sin() / dtheta, (1.0 - dtheta.cos()) / dtheta)
    };
    let (s, c) = theta0.sin_cos();
    let dx_body = v * dt * a;
    let dy_body = v * dt * b;
    (c * dx_body - s * dy_body, s * dx_body + c * dy_body)
}

// ============================================================================
// 1–7. One test per thesis negative control (`KA-009`..`KA-013`, `KA-015`, `KA-016`)
// ============================================================================

#[test]
fn control_ka009_dropped_censoring_is_caught() {
    verify_thesis_control_caught("NC-0665", "KA-009", &["10.00", "25/3"]);
}

#[test]
fn control_ka010_reciprocal_share_is_caught() {
    verify_thesis_control_caught("NC-0666", "KA-010", &["1.149", "100/87"]);
}

#[test]
fn control_ka011_turn_omitted_is_caught() {
    verify_thesis_control_caught("NC-0667", "KA-011", &["2.5", "5/2"]);
}

#[test]
fn control_ka012_numerator_without_t_is_caught() {
    verify_thesis_control_caught("NC-0668", "KA-012", &["5.0", "2.5"]);
}

#[test]
fn control_ka013_cheap_rung_ignored_is_caught() {
    // Also explicitly verify on the clean build: division by zero at c = 0, f = 0 is a refusal
    // (`CODE_DOMAIN`), never a huge number.
    let zero = q_int(0);
    let c_inc = q_int(410);
    let c_train = q_int(410);
    let refusal = compute_per_decision(&c_inc, &zero, &c_train, &zero).expect_err(
        "clean compute_per_decision at c=0, f=0 MUST return a refusal, not a huge number",
    );
    assert_eq!(refusal.code, CODE_DOMAIN);

    verify_thesis_control_caught("NC-0669", "KA-013", &["1000000000.0", "1/10", "10.00%"]);
}

#[test]
fn control_ka015_one_plus_p_is_caught() {
    verify_thesis_control_caught("NC-0670", "KA-015", &["1.16", "29/25"]);
}

#[test]
fn control_ka016_linear_rho_is_caught() {
    verify_thesis_control_caught("NC-0671", "KA-016", &["3.33", "5.56", "20.00"]);
}

// ============================================================================
// 8. seven_records_validate
// ============================================================================

#[test]
fn seven_records_validate() {
    let root = workspace_root();
    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");
    let (live_ka, _) =
        load_and_validate(&root, &ValidationOptions::for_root(&root)).expect("validate live KA");
    let controls_text = fs::read_to_string(root.join(CONTROLS_PATH)).expect("read controls.toml");

    // Passes BD-025 + N38b-28 loader with known-answer cross-checks.
    let controls = load_and_validate_with_known_answers(
        &controls_text,
        CONTROLS_PATH,
        None,
        &gates,
        Some(&live_ka),
        &root,
    )
    .unwrap_or_else(|errs| panic!("controls.toml failed BD-025/N38b-28 loader: {errs:?}"));

    // Bidirectional links with GATE-TENFOLD-09 and GATE-GAUNT-02 pass check_registry.
    let reg_report = check_registry(&gates, &controls);
    assert!(
        reg_report.is_ok(),
        "check_registry failed:\n{}",
        reg_report.format_summary()
    );

    let manifest_text =
        fs::read_to_string(root.join("crates/frob-conformance/Cargo.toml")).expect("read manifest");

    // Verify all seven records, manifest declarations, non-inclusion in umbrella, and routing.
    for &(nc_id, ka_id, feat, target) in THESIS_CONTROLS {
        let c = controls
            .get(nc_id)
            .unwrap_or_else(|| panic!("missing control {nc_id}"));
        assert_eq!(c.seed, ka_id, "{nc_id} seed");
        assert_eq!(c.kind, ControlKind::Mutation, "{nc_id} kind");
        assert_eq!(c.due.as_deref(), Some("M0"), "{nc_id} due");
        assert_eq!(c.state, ControlState::Runnable, "{nc_id} state");
        assert_eq!(c.target, target, "{nc_id} target");
        assert_eq!(c.feature.as_deref(), Some(feat), "{nc_id} feature");
        assert!(
            c.gate.iter().any(|g| g == "GATE-TENFOLD-09")
                && c.gate.iter().any(|g| g == "GATE-GAUNT-02"),
            "{nc_id} must register against both GATE-TENFOLD-09 and GATE-GAUNT-02, got {:?}",
            c.gate
        );

        check_manifest_declares_feature(&root, "frob-conformance", feat)
            .unwrap_or_else(|e| panic!("{nc_id} manifest feature check failed: {e}"));

        // Must live in src/planted.rs (selected via FROB_PLANTED), never as a per-defect
        // Cargo feature or inside `default` / `gauntlet-mutations`.
        assert!(
            !manifest_text.contains(&format!("{feat} =")),
            "{feat} must not remain as a per-defect Cargo feature after RC2-43 conversion"
        );
        assert!(
            manifest_text.contains("planted = ["),
            "frob-conformance/Cargo.toml must declare the single `planted` feature"
        );

        // Routes directly to `g1_known_answers -- KA-0nn`.
        let route = resolve_mutation_route(&root, c, "GATE-GAUNT-02", "g1_known_answers", false)
            .unwrap_or_else(|e| panic!("route {nc_id}: {e}"));
        assert_eq!(
            route,
            MutationRoute::WorkspaceTier {
                crate_name: "frob-conformance".to_owned(),
                feature: feat.to_owned(),
                tier_target: "g1_known_answers".to_owned(),
                gate_filter: ka_id.to_owned(),
            },
            "unexpected mutation route for {nc_id}"
        );
    }

    // Workspace-wide mutation guard (includes product binaries frob, frobd, frob-mcp, frob-verify).
    let guard_report = check_mutation_guard(&root, false).expect("run check_mutation_guard");
    assert!(
        guard_report.is_ok(),
        "check_mutation_guard violations:\n{}",
        guard_report
            .violations
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );

    // AC4 compile-fail probes (N38b-04 / RC2-43 guard): `planted` MUST fail to compile
    // (a) without `gauntlet-mutations` in debug, and (b) under release (`-O`, no debug_assertions).
    let lib_rs = root.join("crates/frob-conformance/src/lib.rs");
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let out_dir = scratch_dir("rustc-guard");

    // (a) Without umbrella (`gauntlet-mutations`), with debug_assertions enabled.
    let no_umbrella = Command::new(&rustc)
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "--crate-name",
            "frob_conformance_guard_no_umbrella",
            "-C",
            "debug-assertions=on",
            "--cfg",
            "feature=\"planted\"",
            "--out-dir",
        ])
        .arg(&out_dir)
        .arg(&lib_rs)
        .output()
        .expect("invoke rustc without umbrella");
    let stderr_a = String::from_utf8_lossy(&no_umbrella.stderr);
    assert!(
        !no_umbrella.status.success() && stderr_a.contains("requires `gauntlet-mutations`"),
        "compiling with planted alone (no umbrella) MUST fail with compile_error!; stderr:\n{stderr_a}"
    );

    // (b) Release profile (`-O`, debug_assertions off) even WITH umbrella.
    let release = Command::new(&rustc)
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "--crate-name",
            "frob_conformance_guard_release",
            "-O",
            "--cfg",
            "feature=\"gauntlet-mutations\"",
            "--cfg",
            "feature=\"planted\"",
            "--out-dir",
        ])
        .arg(&out_dir)
        .arg(&lib_rs)
        .output()
        .expect("invoke rustc release");
    let stderr_b = String::from_utf8_lossy(&release.stderr);
    assert!(
        !release.status.success() && stderr_b.contains("forbidden in release builds"),
        "compiling with planted under release (-O) MUST fail with compile_error!; stderr:\n{stderr_b}"
    );
}

// ============================================================================
// 9. tolerances_set_for_001_003_004_006
// ============================================================================

#[test]
fn tolerances_set_for_001_003_004_006() {
    let root = workspace_root();
    let (ka, _) =
        load_and_validate(&root, &ValidationOptions::for_root(&root)).expect("validate live KA");

    // --- KA-001: exact rational 8428/5757, +/- 0.005 on printed 1.46, withdrawn 1.43 outside ---
    let ka001 = ka.get("KA-001").expect("KA-001 present");
    assert_eq!(
        ka001.tolerance,
        Tolerance::PrintedDigits(2),
        "KA-001 tolerance must be printed-digits(2) (+/- 0.005)"
    );
    let exact_001 =
        residual_ceiling(&q_ratio(8428, 10).unwrap(), &q_ratio(5757, 10).unwrap()).unwrap();
    assert_eq!(exact_001, q_ratio(8428, 5757).unwrap());
    let tol_001 = q_ratio(5, 1000).unwrap();
    let err_146 = exact_001.sub(&q_ratio(146, 100).unwrap()).unwrap().abs();
    let err_143 = exact_001.sub(&q_ratio(143, 100).unwrap()).unwrap().abs();
    assert!(
        err_146 <= tol_001,
        "1.46 must lie within 0.005 of 8428/5757"
    );
    assert!(
        err_143 > tol_001,
        "withdrawn 1.43 must lie outside 0.005 of 8428/5757"
    );
    check_speed_claim(&q_ratio(1345, 1000).unwrap(), &exact_001)
        .expect("warm 1.345 <= 8428/5757 passes");
    let refused = check_speed_claim(&q_ratio(147, 100).unwrap(), &exact_001)
        .expect_err("above-ceiling 1.47 must be refused");
    assert_eq!(refused.code, CODE_CLAIM_EXCEEDS_CEILING);

    // Agree with REC-01 in the reconciliation register whenever it is present on disk.
    for rel in [
        "registries/reconciliation.toml",
        "crates/frob-conformance/registry/reconciliation.toml",
    ] {
        let p = root.join(rel);
        if p.is_file() {
            let txt = fs::read_to_string(&p).expect("read reconciliation register");
            assert!(
                txt.contains("REC-01") && txt.contains("8428/5757") && txt.contains("1.46"),
                "{rel} REC-01 must agree with KA-001 exact truth 8428/5757 and printed 1.46"
            );
        }
    }
    let deriv_001 = fs::read_to_string(root.join(&ka001.derivation)).expect("read KA-001 deriv");
    assert!(deriv_001.contains("REC-01") && deriv_001.contains("8428/5757"));

    // --- KA-003: absolute 1e-9 m per component vs independent SE(2) exponential ---
    let ka003 = ka.get("KA-003").expect("KA-003 present");
    assert_eq!(
        ka003.tolerance,
        Tolerance::Abs("1e-9".to_owned()),
        "KA-003 tolerance must be abs 1e-9 m"
    );
    let theta0 = 32.0_f64;
    let v_l = 1.0_f64;
    let v_r = 1.0_f64 + 6.0e-13_f64;
    let v = 0.5 * (v_l + v_r);
    let omega = (v_r - v_l) / 0.5;
    let (ox, oy) = se2_planar_displacement(theta0, v, omega, 1.0);
    let (mut x, mut y, mut th) = (0.0_f64, 0.0_f64, theta0);
    let dt = 1.0 / 400.0;
    for _ in 0..400 {
        let (dx, dy) = se2_planar_displacement(th, v, omega, dt);
        x += dx;
        y += dy;
        th += omega * dt;
    }
    assert!((x - ox).abs() <= 1.0e-9 && (y - oy).abs() <= 1.0e-9);
    assert!((x - 0.834).abs() <= 5.0e-4 && (y - 0.551).abs() <= 5.0e-4);
    // Reported zero-translation defect fails far outside 1e-9 m.
    assert!((0.0 - ox).abs() > 1.0e-9 && (0.0 - oy).abs() > 1.0e-9);

    // --- KA-004: exact 1.0 bitwise in tensor precision ---
    let ka004 = ka.get("KA-004").expect("KA-004 present");
    assert_eq!(
        ka004.tolerance,
        Tolerance::Exact,
        "KA-004 tolerance must be exact (1.0 bitwise)"
    );
    let log_pi = |o: f64| -> f64 { -0.5 * (0.3 - (0.05 + 0.4 * o)).powi(2) };
    let ratio_clean = (log_pi(0.25) - log_pi(0.25)).exp();
    assert_eq!(ratio_clean.to_bits(), 1.0_f64.to_bits());
    assert_eq!((ratio_clean as f32).to_bits(), 1.0_f32.to_bits());
    let ratio_defect: f64 = 1.582459;
    assert_ne!(ratio_defect.to_bits(), 1.0_f64.to_bits());

    // --- KA-006: relative 1e-12 vs central finite difference (h = 1e-2), non-zero ---
    // L_V(b) is quadratic in b so central difference has zero truncation error at any step,
    // and h = 1e-2 avoids f64 cancellation roundoff (rel_err ~ 6.9e-16 << 1e-12).
    let ka006 = ka.get("KA-006").expect("KA-006 present");
    assert_eq!(
        ka006.tolerance,
        Tolerance::Rel("1e-12".to_owned()),
        "KA-006 tolerance must be rel 1e-12"
    );
    let samples: &[(f64, f64)] = &[(-1.0, 0.4), (0.5, 1.1), (1.5, 0.9), (2.0, -0.3)];
    let w = 0.7_f64;
    let b = -0.2_f64;
    let loss = |bias: f64| -> f64 {
        samples
            .iter()
            .map(|&(sx, target)| {
                let err = (w * sx + bias) - target;
                0.5 * err * err
            })
            .sum::<f64>()
            / (samples.len() as f64)
    };
    let g_analytic = samples
        .iter()
        .map(|&(sx, target)| (w * sx + b) - target)
        .sum::<f64>()
        / (samples.len() as f64);
    let h = 1.0e-2_f64;
    let g_fd = (loss(b + h) - loss(b - h)) / (2.0 * h);
    assert!(g_analytic.abs() > 0.0 && g_fd.abs() > 0.0);
    let rel_err = (g_analytic - g_fd).abs() / g_fd.abs();
    assert!(
        rel_err <= 1.0e-12,
        "analytic critic bias gradient must agree with central difference to 1e-12, got {rel_err:.3e}"
    );
    // Planted zero gradient fails cleanly.
    let planted_zero = 0.0_f64;
    let planted_rel_err = (planted_zero - g_fd).abs() / g_fd.abs();
    assert!(
        planted_zero == 0.0 && planted_rel_err > 1.0e-12,
        "planted zero gradient must fail KA-006 tolerance (rel_err={planted_rel_err})"
    );
}

// ============================================================================
// 10. no_obligation_rows_left_in_001_to_016
// ============================================================================

#[test]
fn no_obligation_rows_left_in_001_to_016() {
    let root = workspace_root();
    let (ka, report) =
        load_and_validate(&root, &ValidationOptions::for_root(&root)).expect("validate live KA");

    for num in 1..=16u32 {
        let id = format!("KA-{num:03}");
        let row = ka
            .get(&id)
            .unwrap_or_else(|| panic!("{id} missing from live known_answers.toml"));
        assert!(
            !matches!(row.tolerance, Tolerance::ToSet),
            "{id} must not remain `to set`"
        );
        assert!(
            !is_no_stated_control(&row.control),
            "{id} must not remain `none stated`"
        );
    }

    // All seven thesis rows are now fully eligible for GATE-GAUNT-02.
    for &(nc_id, ka_id, _, _) in THESIS_CONTROLS {
        let row = ka.get(ka_id).expect("thesis row present");
        assert_eq!(row.control.nc, vec![nc_id]);
        let rr = report.row(ka_id).expect("row report present");
        assert!(
            rr.is_eligible(),
            "{ka_id} must be eligible for GATE-GAUNT-02 after N00-33, got {:?}",
            rr.states
        );
        assert_eq!(rr.eligibility, Eligibility::Eligible);
    }

    // Coverage burn-down reconciles and reports zero tolerance/control obligations in KA-001..KA-016.
    let exp = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
    let pt_ka = load_plan_time_seed(&root).expect("load plan_time_835.toml");
    let audit = check_changes_are_dated(&exp, pt_ka.all(), ka.all())
        .expect("compute dated tolerance closures audit");
    let (controls, _) = Controls::load(&root).expect("load controls.toml");
    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");
    let oblig = compute_obligations_report_with_controls(
        &root,
        Milestone::M0,
        &exp,
        pt_ka.all(),
        ka.all(),
        audit.tolerance_closures.len(),
        &controls,
        &gates,
    )
    .expect("compute obligations report");
    oblig
        .check_coverage_reconciliation()
        .expect("obligations burn-down must reconcile with coverage_plan_time.toml");
    for num in 1..=16u32 {
        let id = format!("KA-{num:03}");
        assert!(
            !oblig.entries.iter().any(|e| {
                e.row == id && e.columns.iter().any(|c| c == "tolerance" || c == "control")
            }),
            "{id} must have zero tolerance/control obligations in burn-down report"
        );
    }
}

// ============================================================================
// 11. north_star_rows_owed_by_n00p1_13
// ============================================================================

#[test]
fn north_star_rows_owed_by_n00p1_13() {
    let root = workspace_root();
    let (ka, report) =
        load_and_validate(&root, &ValidationOptions::for_root(&root)).expect("validate live KA");

    let mut owed_in_unit: Vec<String> = Vec::new();
    for num in 1..=32u32 {
        let id = format!("KA-{num:03}");
        let row = ka.get(&id).unwrap_or_else(|| panic!("{id} missing"));
        if matches!(row.tolerance, Tolerance::ToSet) || is_no_stated_control(&row.control) {
            owed_in_unit.push(id);
        }
    }

    let expected = vec![
        "KA-019".to_owned(),
        "KA-020".to_owned(),
        "KA-021".to_owned(),
        "KA-023".to_owned(),
        "KA-024".to_owned(),
        "KA-025".to_owned(),
        "KA-026".to_owned(),
    ];
    assert_eq!(
        owed_in_unit, expected,
        "unit U00 (KA-001..KA-032) must have exactly the 7 North-Star rows owed by N00p1-13"
    );

    let expected_set: BTreeSet<&str> = expected.iter().map(String::as_str).collect();
    for id in &expected {
        let row = ka.get(id).expect("North-Star row present");
        assert_eq!(row.due, "M1", "{id} must be due at M1");

        let df = load_derivation_file(&root, &row.derivation)
            .unwrap_or_else(|e| panic!("load derivation for {id}: {e}"))
            .unwrap_or_else(|| panic!("missing derivation for {id}"));
        let entry = df
            .front_matter
            .row_entries
            .iter()
            .find(|e| e.id == *id)
            .unwrap_or_else(|| panic!("missing [[row]] for {id} in {}", row.derivation));
        assert_eq!(
            entry.owing.as_deref(),
            Some("N00p1-13"),
            "{id} derivation must name owing = \"N00p1-13\""
        );

        let rr = report.row(id).expect("row report present");
        assert!(
            !rr.is_eligible(),
            "{id} must not be counted by GATE-GAUNT-02 before N00p1-13 closes"
        );
        assert_eq!(rr.eligibility, Eligibility::ObligationControl);
    }

    // Confirm no other row in KA-001..KA-032 still names an `owing` bead in its derivation.
    for num in 1..=32u32 {
        let id = format!("KA-{num:03}");
        if expected_set.contains(id.as_str()) {
            continue;
        }
        let row = ka.get(&id).expect("row present");
        let df = load_derivation_file(&root, &row.derivation)
            .expect("parse deriv")
            .expect("deriv exists");
        if let Some(entry) = df.front_matter.row_entries.iter().find(|e| e.id == id) {
            assert_eq!(
                entry.owing, None,
                "{id} is not one of the 7 N00p1-13 rows and must not declare `owing`"
            );
        }
    }
}
