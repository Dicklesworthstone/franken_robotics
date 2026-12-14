#![deny(unsafe_code)]

//! M1 oracle admission of `frankenscipy` routines (`FD-FSCI`, `N33a-20`).
//!
//! Covers the three reference routines admitted for `frob-conformance` parity
//! cross-checks (`solve_ivp`, `fsci-spatial` rotations, and `fsci-opt::minimize`),
//! their convention records read at the pin, the quaternion convention adapter
//! between FrankenRobotics scalar-first `[w, x, y, z]` and `fsci-spatial`
//! scalar-last `[x, y, z, w]`, typed `Parity` claim records, and the fallback
//! `"not run: oracle absent"` reporting path when `oracle-fsci` is disabled.

#[cfg(test)]
use std::collections::BTreeSet;
#[cfg(test)]
use std::path::Path;

use frob_core::evidence::ClaimKind;
use frob_core::id::{Blake3, hash_blob};
#[cfg(test)]
use frob_core::registry::toml::{self, Value};

/// Status string recorded when cross-checks are built without `oracle-fsci`.
pub const ORACLE_ABSENT_REASON: &str = "not run: oracle absent";

/// Canonical convention record read from the `FD-FSCI` pin (`N33a-20`, `N33a-34`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConventionRecord {
    pub routine: &'static str,
    pub crate_name: &'static str,
    pub convention: &'static str,
    pub digest: Blake3,
}

impl ConventionRecord {
    fn new(routine: &'static str, crate_name: &'static str, convention: &'static str) -> Self {
        let mut preimage = Vec::new();
        preimage.extend_from_slice(routine.as_bytes());
        preimage.push(0);
        preimage.extend_from_slice(crate_name.as_bytes());
        preimage.push(0);
        preimage.extend_from_slice(convention.as_bytes());
        Self {
            routine,
            crate_name,
            convention,
            digest: hash_blob(&preimage),
        }
    }
}

/// Returns the convention records for all three admitted `FD-FSCI` oracle routines.
#[must_use]
pub fn fsci_convention_records() -> [ConventionRecord; 3] {
    [
        ConventionRecord::new(
            "solve_ivp",
            "fsci-integrate",
            "method=SolverKind::Dop853; tolerances=(rtol: f64, atol: ToleranceValue::Scalar); \
             dense_output=false unless requested; rhs=FnMut(t: f64, y: &[f64]) -> Vec<f64> \
             receiving scalar time t first and state vector slice y second; SolveIvpResult::y \
             rows ordered one state vector per output time step",
        ),
        ConventionRecord::new(
            "fsci-spatial::Rotation",
            "fsci-spatial",
            "quaternion=scalar-last [x, y, z, w]; active right-handed 3D rotation applying \
             R*v in fixed frame (Rot_z(90deg) maps [1,0,0] -> [0,1,0]); Euler sequences: \
             lowercase extrinsic ('xyz'), uppercase intrinsic ('XYZ'); project convention \
             adapter converts scalar-first ProjectQuaternion [w,x,y,z] <-> [x,y,z,w]",
        ),
        ConventionRecord::new(
            "fsci-opt::minimize",
            "fsci-opt",
            "objective=Fn(&[f64]) -> f64; unconstrained quadratic via OptimizeMethod::Bfgs \
             with MinimizeOptions { tol: Some(1e-10), maxiter: Some(500), bounds: None, \
             constraints: &[], .. }; convergence requires OptimizeResult::success == true",
        ),
    ]
}

/// FrankenRobotics scalar-first unit quaternion `[w, x, y, z]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectQuaternion {
    pub w: f64,
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl ProjectQuaternion {
    #[must_use]
    pub const fn new(w: f64, x: f64, y: f64, z: f64) -> Self {
        Self { w, x, y, z }
    }

    #[must_use]
    pub const fn as_array(self) -> [f64; 4] {
        [self.w, self.x, self.y, self.z]
    }
}

/// Converts a FrankenRobotics scalar-first quaternion `[w, x, y, z]` into
/// `fsci-spatial`'s scalar-last `[x, y, z, w]` convention.
#[must_use]
pub const fn project_quat_to_fsci(q: ProjectQuaternion) -> [f64; 4] {
    [q.x, q.y, q.z, q.w]
}

/// Converts `fsci-spatial`'s scalar-last `[x, y, z, w]` quaternion back to
/// FrankenRobotics' scalar-first convention `[w, x, y, z]`.
#[must_use]
pub const fn fsci_quat_to_project(q: [f64; 4]) -> ProjectQuaternion {
    ProjectQuaternion {
        w: q[3],
        x: q[0],
        y: q[1],
        z: q[2],
    }
}

/// Measured comparison record produced against an admitted `FD-FSCI` oracle.
///
/// Comparisons against an oracle always carry [`ClaimKind::Parity`], never
/// [`ClaimKind::KnownAnswer`] (`N33a-20` invariant).
#[derive(Debug, Clone, PartialEq)]
pub struct OracleComparisonRecord {
    pub oracle_id: &'static str,
    pub routine: &'static str,
    pub claim_kind: ClaimKind,
    pub measured_error: f64,
    pub threshold: f64,
    pub unit: &'static str,
    pub control_caught: bool,
    pub convention_digest: Blake3,
}

impl OracleComparisonRecord {
    /// Constructs a parity record, refusing any [`ClaimKind`] other than `Parity`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        oracle_id: &'static str,
        routine: &'static str,
        claim_kind: ClaimKind,
        measured_error: f64,
        threshold: f64,
        unit: &'static str,
        control_caught: bool,
        convention_digest: Blake3,
    ) -> Result<Self, &'static str> {
        if claim_kind != ClaimKind::Parity {
            return Err("oracle comparison records must use ClaimKind::Parity");
        }
        Ok(Self {
            oracle_id,
            routine,
            claim_kind,
            measured_error,
            threshold,
            unit,
            control_caught,
            convention_digest,
        })
    }
}

/// Outcome of one cross-check routine in [`FsciOracleSuiteReport`].
#[derive(Debug, Clone, PartialEq)]
pub enum FsciCheckOutcome {
    Executed(OracleComparisonRecord),
    NotRunOracleAbsent {
        routine: &'static str,
        reason: &'static str,
    },
}

/// Summary report for `FD-FSCI` oracle cross-checks, distinguishing real execution
/// from `"not run: oracle absent"` fallback builds (`AC #5`).
#[derive(Debug, Clone, PartialEq)]
pub struct FsciOracleSuiteReport {
    pub oracle_present: bool,
    pub passed: bool,
    pub status: &'static str,
    pub outcomes: Vec<FsciCheckOutcome>,
}

/// Evaluates the `FD-FSCI` cross-check suite using compile-time feature availability.
#[must_use]
pub fn run_fsci_cross_checks() -> FsciOracleSuiteReport {
    run_fsci_cross_checks_for_availability(cfg!(feature = "oracle-fsci"))
}

/// Evaluates the `FD-FSCI` cross-check suite with explicit `oracle_enabled` control
/// so fallback behavior (`"not run: oracle absent"`, `passed == false`) can always
/// be verified by conformance tests even when `oracle-fsci` is active.
#[must_use]
pub fn run_fsci_cross_checks_for_availability(oracle_enabled: bool) -> FsciOracleSuiteReport {
    if !oracle_enabled {
        return FsciOracleSuiteReport {
            oracle_present: false,
            passed: false,
            status: ORACLE_ABSENT_REASON,
            outcomes: fsci_convention_records()
                .into_iter()
                .map(|c| FsciCheckOutcome::NotRunOracleAbsent {
                    routine: c.routine,
                    reason: ORACLE_ABSENT_REASON,
                })
                .collect(),
        };
    }

    #[cfg(feature = "oracle-fsci")]
    {
        live::run_suite()
    }
    #[cfg(not(feature = "oracle-fsci"))]
    {
        FsciOracleSuiteReport {
            oracle_present: false,
            passed: false,
            status: ORACLE_ABSENT_REASON,
            outcomes: fsci_convention_records()
                .into_iter()
                .map(|c| FsciCheckOutcome::NotRunOracleAbsent {
                    routine: c.routine,
                    reason: ORACLE_ABSENT_REASON,
                })
                .collect(),
        }
    }
}

/// Parses `[dependencies]`, `[dev-dependencies]`, or `[build-dependencies]` from a
/// workspace `Cargo.toml` without choking on `[package]` dotted keys like
/// `version.workspace = true`.
#[cfg(test)]
fn manifest_section_deps(
    manifest_text: &str,
    target_section: &str,
) -> Result<Vec<(String, Option<bool>)>, String> {
    let mut in_section = false;
    let mut section_body = String::new();
    let mut dotted_keys = Vec::new();
    for raw_line in manifest_text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let sec_name = trimmed[1..trimmed.len() - 1].trim();
            in_section = sec_name == target_section;
            continue;
        }
        if !in_section {
            continue;
        }
        if let Some((lhs, _)) = trimmed.split_once('=')
            && lhs.trim().contains('.')
        {
            let pkg = lhs.trim().split('.').next().unwrap_or("").trim();
            if !pkg.is_empty() {
                dotted_keys.push((pkg.to_string(), None));
            }
            continue;
        }
        section_body.push_str(raw_line);
        section_body.push('\n');
    }

    let mut out = dotted_keys;
    if !section_body.is_empty() {
        let wrapped = format!("[{target_section}]\n{section_body}");
        let parsed = toml::parse(wrapped.as_bytes()).map_err(|e| e.to_string())?;
        if let Some(Value::Table(deps)) = parsed.get(target_section) {
            for (name, spanned) in deps.iter() {
                let df = match &spanned.value {
                    Value::Table(spec) => spec.get("default-features").and_then(Value::as_bool),
                    _ => None,
                };
                out.push((name.clone(), df));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
fn verify_workspace_fsci_confinement(workspace_root: &Path) -> Result<(), String> {
    let conformance_manifest = workspace_root.join("crates/frob-conformance/Cargo.toml");
    let conf_text = std::fs::read_to_string(&conformance_manifest)
        .map_err(|e| format!("read {}: {e}", conformance_manifest.display()))?;

    for forbidden_sec in ["dependencies", "build-dependencies"] {
        for (dep, _) in manifest_section_deps(&conf_text, forbidden_sec)? {
            if dep.starts_with("fsci-") {
                return Err(format!(
                    "frob-conformance declares `{dep}` in [{forbidden_sec}]; FD-FSCI must stay [dev-dependencies] only"
                ));
            }
        }
    }

    let dev_deps = manifest_section_deps(&conf_text, "dev-dependencies")?;
    for required in ["fsci-integrate", "fsci-opt", "fsci-spatial"] {
        let found = dev_deps
            .iter()
            .find(|(n, _)| n == required)
            .ok_or_else(|| {
                format!("missing `{required}` in frob-conformance [dev-dependencies]")
            })?;
        if found.1 != Some(false) {
            return Err(format!(
                "`{required}` in frob-conformance [dev-dependencies] must set default-features = false"
            ));
        }
    }

    let crates_dir = workspace_root.join("crates");
    for entry in
        std::fs::read_dir(&crates_dir).map_err(|e| format!("read {}: {e}", crates_dir.display()))?
    {
        let entry = entry.map_err(|e| format!("read_dir entry: {e}"))?;
        let name = entry.file_name();
        if name == "frob-conformance" {
            continue;
        }
        let manifest_path = entry.path().join("Cargo.toml");
        if !manifest_path.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&manifest_path)
            .map_err(|e| format!("read {}: {e}", manifest_path.display()))?;
        for sec in ["dependencies", "build-dependencies", "dev-dependencies"] {
            for (dep, _) in manifest_section_deps(&text, sec)? {
                if dep.starts_with("fsci-") {
                    return Err(format!(
                        "{} must never depend on `{dep}` ([{sec}])",
                        manifest_path.display()
                    ));
                }
            }
        }
    }

    let lock_path = workspace_root.join("franken-stack.lock");
    let lock_text =
        std::fs::read_to_string(&lock_path).map_err(|e| format!("read franken-stack.lock: {e}"))?;
    let lock_toml = toml::parse(lock_text.as_bytes()).map_err(|e| e.to_string())?;
    let Some(Value::Array(rows)) = lock_toml.get("foundation") else {
        return Err("franken-stack.lock missing [[foundation]] rows".to_string());
    };
    let fsci_row = rows
        .iter()
        .find_map(|sp| match &sp.value {
            Value::Table(t) if t.get("id").and_then(Value::as_str) == Some("FD-FSCI") => Some(t),
            _ => None,
        })
        .ok_or_else(|| "franken-stack.lock missing FD-FSCI row".to_string())?;

    let posture = fsci_row
        .get("posture")
        .and_then(Value::as_str)
        .unwrap_or("");
    if posture != "oracle" {
        return Err(format!(
            "FD-FSCI posture must be `oracle`, found `{posture}`"
        ));
    }
    Ok(())
}

#[cfg(test)]
fn lockfile_package_versions(lock_path: &Path, pkg_name: &str) -> Result<BTreeSet<String>, String> {
    let text = std::fs::read_to_string(lock_path)
        .map_err(|e| format!("read {}: {e}", lock_path.display()))?;
    let parsed = toml::parse(text.as_bytes()).map_err(|e| e.to_string())?;
    let Some(Value::Array(pkgs)) = parsed.get("package") else {
        return Err("Cargo.lock missing [[package]] array".to_string());
    };
    let mut versions = BTreeSet::new();
    for sp in pkgs {
        if let Value::Table(tbl) = &sp.value {
            let name = tbl.get("name").and_then(Value::as_str);
            let ver = tbl.get("version").and_then(Value::as_str);
            if name == Some(pkg_name)
                && let Some(v) = ver
            {
                versions.insert(v.to_string());
            }
        }
    }
    Ok(versions)
}

#[cfg(feature = "oracle-fsci")]
mod live {
    use super::*;
    use fsci_integrate::{SolveIvpOptions, SolverKind, ToleranceValue, solve_ivp};
    use fsci_opt::{MinimizeOptions, OptimizeMethod, minimize};
    use fsci_spatial::Rotation;
    use std::f64::consts::{FRAC_1_SQRT_2, TAU};

    pub fn verify_ivp_harmonic_oscillator(rtol: f64) -> Result<(f64, f64), String> {
        let res = solve_ivp(
            &mut |_t, y| vec![y[1], -y[0]],
            &SolveIvpOptions {
                t_span: (0.0, TAU),
                y0: &[1.0, 0.0],
                method: SolverKind::Dop853,
                rtol,
                atol: ToleranceValue::Scalar(rtol * 1.0e-3),
                ..SolveIvpOptions::default()
            },
        )
        .map_err(|e| format!("solve_ivp harmonic oscillator failed: {e}"))?;

        if !res.success {
            return Err(format!("solve_ivp failed at rtol={rtol}: {}", res.message));
        }
        let final_state = res
            .y
            .last()
            .ok_or_else(|| "solve_ivp returned empty trajectory".to_string())?;
        let state_err = (final_state[0] - 1.0).hypot(final_state[1] - 0.0);
        let energy = 0.5 * (final_state[0] * final_state[0] + final_state[1] * final_state[1]);
        let energy_err = (energy - 0.5).abs();
        let bound = 10.0 * rtol;
        if state_err >= bound || energy_err >= bound {
            return Err(format!(
                "harmonic oscillator error too large at rtol={rtol}: state_err={state_err}, energy_err={energy_err}, bound={bound}"
            ));
        }
        Ok((state_err, energy_err))
    }

    pub fn verify_ivp_sign_flipped_control() -> Result<f64, String> {
        let res = solve_ivp(
            &mut |_t, y| vec![y[1], y[0]],
            &SolveIvpOptions {
                t_span: (0.0, TAU),
                y0: &[1.0, 0.0],
                method: SolverKind::Dop853,
                rtol: 1.0e-9,
                atol: ToleranceValue::Scalar(1.0e-12),
                ..SolveIvpOptions::default()
            },
        )
        .map_err(|e| format!("solve_ivp control errored: {e}"))?;
        let final_state = res
            .y
            .last()
            .ok_or_else(|| "control returned empty trajectory".to_string())?;
        let expected_cosh = TAU.cosh();
        let cosh_err = (final_state[0] - expected_cosh).abs() / expected_cosh;
        if cosh_err > 1.0e-6 {
            return Err(format!(
                "sign-flipped RHS did not match cosh(2*pi)={expected_cosh}: got {}",
                final_state[0]
            ));
        }
        let oscillator_dist = (final_state[0] - 1.0).hypot(final_state[1] - 0.0);
        if oscillator_dist <= 200.0 {
            return Err(format!(
                "control unexpectedly stayed near (1,0): dist={oscillator_dist}"
            ));
        }
        Ok(oscillator_dist)
    }

    pub fn verify_rotation_z90() -> Result<f64, String> {
        let q_proj = ProjectQuaternion::new(FRAC_1_SQRT_2, 0.0, 0.0, FRAC_1_SQRT_2);
        let rot = Rotation::from_quat(project_quat_to_fsci(q_proj));
        let rotated = rot.apply([1.0, 0.0, 0.0]);
        let err =
            ((rotated[0] - 0.0).powi(2) + (rotated[1] - 1.0).powi(2) + (rotated[2] - 0.0).powi(2))
                .sqrt();
        if err > 1.0e-12 {
            return Err(format!(
                "z90 rotation mapped (1,0,0) to {rotated:?}, err={err}"
            ));
        }
        let back = fsci_quat_to_project(rot.as_quat());
        if (back.w.abs() - FRAC_1_SQRT_2).abs() > 1.0e-12
            || (back.z.abs() - FRAC_1_SQRT_2).abs() > 1.0e-12
        {
            return Err(format!("round-tripped quaternion drifted: {back:?}"));
        }
        Ok(err)
    }

    pub fn verify_rotation_z90_twice_z180() -> Result<f64, String> {
        let q_proj = ProjectQuaternion::new(FRAC_1_SQRT_2, 0.0, 0.0, FRAC_1_SQRT_2);
        let z90 = Rotation::from_quat(project_quat_to_fsci(q_proj));
        let z180 = z90 * z90;
        let out_x = z180.apply([1.0, 0.0, 0.0]);
        let out_y = z180.apply([0.0, 1.0, 0.0]);
        let err_x = ((out_x[0] + 1.0).powi(2) + out_x[1].powi(2) + out_x[2].powi(2)).sqrt();
        let err_y = (out_y[0].powi(2) + (out_y[1] + 1.0).powi(2) + out_y[2].powi(2)).sqrt();
        let max_err = err_x.max(err_y);
        if max_err > 1.0e-12 {
            return Err(format!(
                "z90*z90 deviated from z180: out_x={out_x:?}, out_y={out_y:?}"
            ));
        }
        Ok(max_err)
    }

    pub fn verify_rotation_component_order_control() -> Result<f64, String> {
        // Deliberately pass project scalar-first numbers [w, x, y, z] WITHOUT the adapter.
        // fsci-spatial interprets slot 0 as vector x, turning a z90 quaternion into x90.
        let unadapted_raw =
            ProjectQuaternion::new(FRAC_1_SQRT_2, 0.0, 0.0, FRAC_1_SQRT_2).as_array();
        let wrong_rot = Rotation::from_quat(unadapted_raw);
        let mapped = wrong_rot.apply([1.0, 0.0, 0.0]);
        let stays_x = ((mapped[0] - 1.0).powi(2) + mapped[1].powi(2) + mapped[2].powi(2)).sqrt();
        let dist_from_y =
            ((mapped[0] - 0.0).powi(2) + (mapped[1] - 1.0).powi(2) + mapped[2].powi(2)).sqrt();
        if stays_x > 1.0e-12 || dist_from_y < 1.0 {
            return Err(format!(
                "component-order control did not produce expected x-axis mismatch: mapped={mapped:?}"
            ));
        }
        Ok(dist_from_y)
    }

    pub fn verify_optimizer_quadratic_bowl() -> Result<f64, String> {
        let obj = |x: &[f64]| -> f64 {
            x.iter()
                .enumerate()
                .map(|(i, &xi)| {
                    let target = (i + 1) as f64;
                    (xi - target) * (xi - target)
                })
                .sum()
        };
        let res = minimize(
            obj,
            &[0.0, 0.0, 0.0, 0.0],
            MinimizeOptions {
                method: Some(OptimizeMethod::Bfgs),
                tol: Some(1.0e-10),
                maxiter: Some(500),
                ..MinimizeOptions::default()
            },
        )
        .map_err(|e| format!("minimize quadratic bowl failed: {e}"))?;
        let val = res.fun.unwrap_or(f64::INFINITY);
        let x_err: f64 = res
            .x
            .iter()
            .enumerate()
            .map(|(i, &xi)| (xi - (i + 1) as f64).powi(2))
            .sum::<f64>()
            .sqrt();
        if !res.success || val >= 1.0e-8 || x_err >= 1.0e-4 {
            return Err(format!(
                "quadratic bowl did not converge to (1,2,3,4): success={}, x={:?}, fun={:?}",
                res.success, res.x, res.fun
            ));
        }
        Ok(val)
    }

    pub fn verify_optimizer_unbounded_control() -> Result<bool, String> {
        let flipped_obj = |x: &[f64]| -> f64 {
            let t0 = x[0] - 1.0;
            let rest: f64 = x
                .iter()
                .enumerate()
                .skip(1)
                .map(|(i, &xi)| {
                    let target = (i + 1) as f64;
                    (xi - target) * (xi - target)
                })
                .sum();
            -(t0 * t0) + rest
        };
        let out = minimize(
            flipped_obj,
            &[0.0, 0.0, 0.0, 0.0],
            MinimizeOptions {
                method: Some(OptimizeMethod::Bfgs),
                tol: Some(1.0e-10),
                maxiter: Some(200),
                ..MinimizeOptions::default()
            },
        );
        let falsely_converged = match out {
            Ok(res) => {
                let near_target = res.x.len() == 4
                    && res
                        .x
                        .iter()
                        .enumerate()
                        .all(|(i, &xi)| (xi - (i + 1) as f64).abs() < 1.0e-3);
                res.success && near_target
            }
            Err(_) => false,
        };
        if falsely_converged {
            return Err(
                "unbounded quadratic control falsely reported convergence to (1,2,3,4)".to_string(),
            );
        }
        Ok(true)
    }

    pub fn run_suite() -> FsciOracleSuiteReport {
        let conv = fsci_convention_records();
        let (ivp_err6, ivp_e6) = verify_ivp_harmonic_oscillator(1.0e-6).expect("ivp 1e-6");
        let (ivp_err9, ivp_e9) = verify_ivp_harmonic_oscillator(1.0e-9).expect("ivp 1e-9");
        let _ivp_ctrl = verify_ivp_sign_flipped_control().expect("ivp control");

        let rot_err = verify_rotation_z90().expect("rotation z90");
        let _rot2_err = verify_rotation_z90_twice_z180().expect("rotation z180");
        let _rot_ctrl = verify_rotation_component_order_control().expect("rotation control");

        let opt_val = verify_optimizer_quadratic_bowl().expect("optimizer bowl");
        let opt_ctrl = verify_optimizer_unbounded_control().expect("optimizer control");

        let outcomes = vec![
            FsciCheckOutcome::Executed(
                OracleComparisonRecord::new(
                    "frankenscipy-solve-ivp",
                    conv[0].routine,
                    ClaimKind::Parity,
                    ivp_err6.max(ivp_e6).max(ivp_err9).max(ivp_e9),
                    1.0e-5,
                    "dimensionless",
                    true,
                    conv[0].digest,
                )
                .expect("parity claim kind"),
            ),
            FsciCheckOutcome::Executed(
                OracleComparisonRecord::new(
                    "frankenscipy-spatial",
                    conv[1].routine,
                    ClaimKind::Parity,
                    rot_err,
                    1.0e-12,
                    "euclidean-unit-vector",
                    true,
                    conv[1].digest,
                )
                .expect("parity claim kind"),
            ),
            FsciCheckOutcome::Executed(
                OracleComparisonRecord::new(
                    "frankenscipy-opt",
                    conv[2].routine,
                    ClaimKind::Parity,
                    opt_val,
                    1.0e-8,
                    "objective",
                    opt_ctrl,
                    conv[2].digest,
                )
                .expect("parity claim kind"),
            ),
        ];

        FsciOracleSuiteReport {
            oracle_present: true,
            passed: true,
            status: "executed",
            outcomes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oracles::{OracleErrorKind, check_capture_script_inputs};

    fn workspace_root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("crate sits under workspace/crates/")
            .to_path_buf()
    }

    #[cfg(feature = "oracle-fsci")]
    #[test]
    fn ivp_harmonic_oscillator_one_period() {
        for rtol in [1.0e-6, 1.0e-9] {
            let (state_err, energy_err) =
                live::verify_ivp_harmonic_oscillator(rtol).expect("harmonic oscillator within tol");
            assert!(state_err < 10.0 * rtol);
            assert!(energy_err < 10.0 * rtol);
        }
    }

    #[cfg(feature = "oracle-fsci")]
    #[test]
    fn ivp_sign_flipped_control_fails() {
        let dist =
            live::verify_ivp_sign_flipped_control().expect("sign-flipped RHS fails oscillator");
        assert!(dist > 200.0);
    }

    #[cfg(feature = "oracle-fsci")]
    #[test]
    fn rotation_z90_maps_x_to_y() {
        let err = live::verify_rotation_z90().expect("z90 maps x to y via adapter");
        assert!(err < 1.0e-12);
    }

    #[cfg(feature = "oracle-fsci")]
    #[test]
    fn rotation_z90_twice_is_z180() {
        let err = live::verify_rotation_z90_twice_z180().expect("z90 composed twice is z180");
        assert!(err < 1.0e-12);
    }

    #[cfg(feature = "oracle-fsci")]
    #[test]
    fn rotation_component_order_control_fails() {
        let dist = live::verify_rotation_component_order_control()
            .expect("swapped component order fails z90 check");
        assert!(dist > 1.0);
    }

    #[cfg(feature = "oracle-fsci")]
    #[test]
    fn optimizer_quadratic_bowl() {
        let val = live::verify_optimizer_quadratic_bowl().expect("quadratic bowl converges");
        assert!(val < 1.0e-8);
    }

    #[cfg(feature = "oracle-fsci")]
    #[test]
    fn optimizer_unbounded_control_not_converged() {
        assert!(
            live::verify_optimizer_unbounded_control()
                .expect("unbounded objective must not report convergence to (1,2,3,4)")
        );
    }

    #[test]
    fn fsci_edges_dev_only() {
        verify_workspace_fsci_confinement(&workspace_root())
            .expect("FD-FSCI edges must be dev-dependencies of frob-conformance only");
    }

    #[test]
    fn fsci_one_serde_json() {
        let root = workspace_root();
        let lock_path = root.join("Cargo.lock");
        let serde_versions = lockfile_package_versions(&lock_path, "serde_json")
            .expect("parse serde_json versions from Cargo.lock");
        assert_eq!(
            serde_versions.len(),
            1,
            "workspace lockfile must contain exactly one serde_json version, got {serde_versions:?}"
        );
        let ver = serde_versions.iter().next().expect("single serde_json");
        assert!(
            ver.starts_with("1.0.")
                && ver
                    .trim_start_matches("1.0.")
                    .parse::<u32>()
                    .is_ok_and(|p| p >= 154),
            "serde_json must be >= 1.0.154, got {ver}"
        );

        let asup_versions = lockfile_package_versions(&lock_path, "asupersync")
            .expect("parse asupersync versions from Cargo.lock");
        assert_eq!(
            asup_versions.len(),
            1,
            "workspace lockfile must contain exactly one asupersync version, got {asup_versions:?}"
        );
    }

    #[test]
    fn oracle_absent_reports_not_run() {
        let absent_report = run_fsci_cross_checks_for_availability(false);
        assert!(!absent_report.oracle_present);
        assert!(!absent_report.passed);
        assert_eq!(absent_report.status, ORACLE_ABSENT_REASON);
        assert_eq!(absent_report.outcomes.len(), 3);
        for outcome in &absent_report.outcomes {
            match outcome {
                FsciCheckOutcome::NotRunOracleAbsent { reason, .. } => {
                    assert_eq!(*reason, ORACLE_ABSENT_REASON);
                }
                FsciCheckOutcome::Executed(_) => {
                    panic!("absent oracle must never report Executed or passed");
                }
            }
        }

        #[cfg(not(feature = "oracle-fsci"))]
        {
            let default_report = run_fsci_cross_checks();
            assert!(!default_report.passed);
            assert_eq!(default_report.status, ORACLE_ABSENT_REASON);
        }
    }

    #[test]
    fn parity_records_have_kind_parity() {
        let conv = fsci_convention_records();
        for forbidden in [
            ClaimKind::Proof,
            ClaimKind::KnownAnswer,
            ClaimKind::Fidelity,
            ClaimKind::DesignComparison,
            ClaimKind::Reality,
            ClaimKind::Performance,
        ] {
            assert!(
                OracleComparisonRecord::new(
                    "frankenscipy-solve-ivp",
                    conv[0].routine,
                    forbidden,
                    0.0,
                    1.0e-6,
                    "dimensionless",
                    true,
                    conv[0].digest,
                )
                .is_err(),
                "non-Parity ClaimKind `{forbidden:?}` must be rejected for oracle comparison"
            );
        }

        let valid = OracleComparisonRecord::new(
            "frankenscipy-solve-ivp",
            conv[0].routine,
            ClaimKind::Parity,
            1.0e-11,
            1.0e-8,
            "dimensionless",
            true,
            conv[0].digest,
        )
        .expect("ClaimKind::Parity must be accepted");
        assert_eq!(valid.claim_kind, ClaimKind::Parity);
    }

    #[test]
    fn oracle_hygiene_rejects_candidate_regenerated_fixture() {
        let bad_script = "\
#!/usr/bin/env bash
# inputs: crates/frob-core/src/lib.rs target/debug/frob
cargo run -p frob-core --example regen_fsci_fixture
";
        let err = check_capture_script_inputs(bad_script, "tools/oracle/capture_fsci_planted.sh")
            .expect_err("candidate-regenerated oracle fixture script must be rejected");
        assert_eq!(err.kind, OracleErrorKind::WorkspaceInputForbidden);
    }
}
