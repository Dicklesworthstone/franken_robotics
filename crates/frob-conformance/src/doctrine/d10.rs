#![deny(unsafe_code)]

//! Doctrine D-10 checks: Frontier/Moonshot pilot lists, pilot record completeness,
//! ceiling-before-timing check against previous commit, funded-work-package check,
//! and speed-comparison ceiling/non-nested-work-set checks delegating strictly to
//! `crate::thesis::general_bound` (`N10a-02`, §9 D-10, `N00-17`, `N38a-09`).
//!
//! DESIGN: this module defines NO second copy of the ceiling formula (no function named
//! `speedup_bound`); every ceiling calculation calls `crate::thesis::general_bound`.
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr printing (rule L-7).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use frob_cert::bigint::BigInt;
use frob_cert::rational::Rational;
use frob_core::registry::toml::{self, Fields, Value as TomlValue};

use crate::constructions::{ConstructionRegister, ConstructionRow, ConstructionStatus};
use crate::doctrine::{DoctrineFinding, DoctrineReason};
use crate::gates_v0::{GateRegistry, parse_milestone_num};
use crate::pilots::schema::{
    PILOTS_PATH, PilotRecord, PilotRegister, PilotStatus, parse_register_raw,
};
use crate::thesis::{GeneralBoundResult, Q, Speedup, general_bound};

/// Optional workspace-relative registry for registered speed comparisons (`FROB_LINT_ROOT` / E2E).
pub const SPEED_COMPARISONS_REL: &str = "crates/frob-conformance/registry/speed_comparisons.toml";

/// Optional environment variable pointing to a previous-commit copy of `pilots.toml` for
/// ceiling-before-timing validation (`N10a-02` §4 & E2E script).
pub const PREVIOUS_PILOTS_ENV: &str = "FROB_PREVIOUS_PILOTS";

/// One multiplicative factor declared by a speed comparison (`N10a-02` §3, `CX-007`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeedFactor {
    pub name: String,
    /// Work set on which this factor was measured (must be non-empty).
    pub work_set: String,
    /// Optional work set of which `work_set` is a strict subset (e.g. post-prune survivors).
    pub subset_of: Option<String>,
    /// True if this factor prunes work from `work_set`.
    pub prunes_work: bool,
    /// Optional identifier of the reduced work set remaining after pruning.
    pub pruned_to: Option<String>,
    /// Claimed factor ratio (`> 0`).
    pub ratio: Q,
}

/// One registered speed comparison submitted under doctrine rule D-10 (`N10a-02` §3, `KA-001`, `CX-001`, `CX-007`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeedComparison {
    pub id: String,
    /// Strongest baseline on whose critical path `f`, `r`, `h` were measured.
    pub baseline: String,
    /// Improved fraction of matched wall time `f in [0, 1]`.
    pub f: Q,
    /// Improvement factor `r >= 1` or `Speedup::Infinite`.
    pub r: Speedup,
    /// Added relative overhead `h >= 0`.
    pub h: Q,
    /// Claimed overall speedup ratio (must not exceed `general_bound(f, r, h).ceiling`).
    pub claimed_ratio: Q,
    /// Optional breakdown of multiplied factors; no two may be measured on nested work sets.
    pub factors: Vec<SpeedFactor>,
}

/// Options controlling D-10 evaluation over `constructions.toml` and `pilots.toml`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct D10Options {
    /// Active milestone number (`0`..=`8`) used for the `N10a-01` first-gate grace rule.
    pub current_milestone: u32,
    /// When `true`, require non-empty `pilot` lists on every active F/M construction row
    /// immediately (disabling M0 grace; used for synthetic unit tests and post-M0 checks).
    pub strict_pilots: bool,
}

/// Output of checking `constructions.toml` against D-10 pilot-list rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct D10ConstructionsReport {
    pub findings: Vec<DoctrineFinding>,
    /// Active F/M rows whose `pilot` list is empty while before their first gate milestone.
    pub pending_pilots: Vec<String>,
}

/// Compute the D-10 speedup ceiling strictly by delegating to `crate::thesis::general_bound`
/// after checking the D-10 domain rule `r >= 1` for finite speedups.
pub fn compute_d10_ceiling(f: &Q, r: &Speedup, h: &Q) -> Result<GeneralBoundResult, String> {
    if let Speedup::Finite(rv) = r {
        let one = Rational::one();
        if rv < &one {
            return Err(format!(
                "D-10 improvement factor r must satisfy r >= 1, got {rv}"
            ));
        }
    }
    general_bound(f, r, h).map_err(|e| e.to_string())
}

/// Check a registered [`SpeedComparison`] against D-10:
/// - `baseline` non-empty (strongest baseline's critical path);
/// - `f in [0, 1]`, `r >= 1` (or `Infinite`), `h >= 0`, via `thesis::general_bound`;
/// - `claimed_ratio <= ceiling` (`KA-001`, `CX-001`);
/// - every multiplied factor declares a non-empty `work_set`, and no two multiplied factors
///   are measured on nested work sets (`CX-007`).
pub fn check_speed_comparison(
    comp: &SpeedComparison,
) -> Result<GeneralBoundResult, Vec<DoctrineFinding>> {
    let mut findings = Vec::new();

    if comp.baseline.trim().is_empty() {
        findings.push(DoctrineFinding {
            subject: comp.id.clone(),
            field: "baseline".to_owned(),
            reason: DoctrineReason::D10MissingBaseline,
            detail:
                "speed comparison must name the strongest baseline whose critical path was measured"
                    .to_owned(),
        });
    }

    let bound = match compute_d10_ceiling(&comp.f, &comp.r, &comp.h) {
        Ok(b) => Some(b),
        Err(detail) => {
            findings.push(DoctrineFinding {
                subject: comp.id.clone(),
                field: "ceiling".to_owned(),
                reason: DoctrineReason::D10InvalidCeilingDomain,
                detail,
            });
            None
        }
    };

    if !comp.claimed_ratio.is_positive() {
        findings.push(DoctrineFinding {
            subject: comp.id.clone(),
            field: "claimed_ratio".to_owned(),
            reason: DoctrineReason::D10InvalidCeilingDomain,
            detail: format!(
                "claimed speedup ratio must be strictly positive, got {}",
                comp.claimed_ratio
            ),
        });
    }

    if let Some(ref b) = bound
        && comp.claimed_ratio > b.ceiling
    {
        findings.push(DoctrineFinding {
            subject: comp.id.clone(),
            field: "claimed_ratio".to_owned(),
            reason: DoctrineReason::D10ClaimExceedsCeiling,
            detail: format!(
                "claimed speedup {} exceeds D-10 general_bound ceiling {} (f={}, h={})",
                comp.claimed_ratio, b.ceiling, comp.f, comp.h
            ),
        });
    }

    // Check multiplied factor work sets for missing declarations or nested sets (`CX-007`).
    findings.extend(check_factor_work_sets(&comp.id, &comp.factors));

    if findings.is_empty() {
        Ok(bound.expect("bound is Some whenever findings is empty"))
    } else {
        Err(findings)
    }
}

/// Check that multiplied speed factors declare work sets and that no two factors are measured
/// on nested work sets (e.g., pruning ratio × speedup on work already removed, `CX-007`).
#[must_use]
pub fn check_factor_work_sets(comp_id: &str, factors: &[SpeedFactor]) -> Vec<DoctrineFinding> {
    let mut findings = Vec::new();
    let mut subset_edges: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut factor_sets: Vec<(&str, &str, bool)> = Vec::new();

    for fac in factors {
        if !fac.ratio.is_positive() {
            findings.push(DoctrineFinding {
                subject: comp_id.to_owned(),
                field: format!("factors.{}.ratio", fac.name),
                reason: DoctrineReason::D10InvalidCeilingDomain,
                detail: format!(
                    "factor `{}` ratio must be strictly positive, got {}",
                    fac.name, fac.ratio
                ),
            });
        }
        let ws = fac.work_set.trim();
        if ws.is_empty() {
            findings.push(DoctrineFinding {
                subject: comp_id.to_owned(),
                field: format!("factors.{}", fac.name),
                reason: DoctrineReason::D10NestedFactorWorkSets,
                detail: format!("factor `{}` does not declare its `work_set`", fac.name),
            });
            continue;
        }
        factor_sets.push((fac.name.as_str(), ws, fac.prunes_work));
        if let Some(ref parent) = fac.subset_of {
            let p = parent.trim();
            if !p.is_empty() {
                subset_edges.entry(ws).or_default().insert(p);
            }
        }
        if fac.prunes_work
            && let Some(ref reduced) = fac.pruned_to
        {
            let r = reduced.trim();
            if !r.is_empty() {
                subset_edges.entry(r).or_default().insert(ws);
            }
        }
    }

    // Detect any pair of multiplied factors whose work sets are identical (double-counted
    // over a pruning step) or related by strict inclusion (transitively nested).
    for i in 0..factor_sets.len() {
        for j in (i + 1)..factor_sets.len() {
            let (name_a, set_a, prunes_a) = factor_sets[i];
            let (name_b, set_b, prunes_b) = factor_sets[j];
            let a_in_b = is_ancestor_set(set_a, set_b, &subset_edges);
            let b_in_a = is_ancestor_set(set_b, set_a, &subset_edges);
            let same_with_prune = set_a == set_b && (prunes_a || prunes_b);
            if a_in_b || b_in_a || same_with_prune {
                findings.push(DoctrineFinding {
                    subject: comp_id.to_owned(),
                    field: "factors".to_owned(),
                    reason: DoctrineReason::D10NestedFactorWorkSets,
                    detail: format!(
                        "multiplied factors `{name_a}` (work_set `{set_a}`) and `{name_b}` (work_set `{set_b}`) have nested or overlapping pruned work sets (CX-007)"
                    ),
                });
            }
        }
    }

    findings
}

fn is_ancestor_set(
    child: &str,
    target_parent: &str,
    edges: &BTreeMap<&str, BTreeSet<&str>>,
) -> bool {
    let mut visited: BTreeSet<&str> = BTreeSet::new();
    let mut stack: Vec<&str> = vec![child];
    while let Some(cur) = stack.pop() {
        if let Some(parents) = edges.get(cur) {
            for &p in parents {
                if p == target_parent {
                    return true;
                }
                if visited.insert(p) {
                    stack.push(p);
                }
            }
        }
    }
    false
}

/// Check construction register rows (`C-01`..`C-40`) against D-10 (`N10a-02` §4):
/// - Every `pilot` entry on any active row must exist in `pilots.toml` (always enforced).
/// - Every active row whose `tier` contains `"F"` or `"M"` must have a non-empty `pilot` list
///   when `opts.strict_pilots` is true or the row's first gate milestone is due (otherwise
///   recorded honestly in `pending_pilots`).
/// - Tier `["S"]` alone may leave `pilot = []`.
#[must_use]
pub fn check_construction_pilots(
    reg: &ConstructionRegister,
    pilots: &PilotRegister,
    gates: Option<&GateRegistry>,
    opts: D10Options,
) -> D10ConstructionsReport {
    let mut findings = Vec::new();
    let mut pending_pilots = Vec::new();

    for row in &reg.rows {
        if row.status != ConstructionStatus::Active {
            continue;
        }
        let has_upper = row.tier.iter().any(|t| t == "F" || t == "M");
        for pid in &row.pilot {
            let trimmed = pid.trim();
            if trimmed.is_empty() || pilots.get(trimmed).is_none() {
                findings.push(DoctrineFinding {
                    subject: row.id.clone(),
                    field: "pilot".to_owned(),
                    reason: DoctrineReason::D10UnknownPilot,
                    detail: format!(
                        "construction `{}` names pilot `{pid}` which is absent from `{PILOTS_PATH}`",
                        row.id
                    ),
                });
            }
        }

        if has_upper && row.pilot.is_empty() {
            let is_due = gates
                .and_then(|g| first_gate_milestone(row, g))
                .is_some_and(|m| opts.current_milestone >= m);
            if opts.strict_pilots || is_due {
                findings.push(DoctrineFinding {
                    subject: row.id.clone(),
                    field: "pilot".to_owned(),
                    reason: DoctrineReason::D10MissingPilotList,
                    detail: format!(
                        "upper-tier construction `{}` (tier {:?}) has empty `pilot` list",
                        row.id, row.tier
                    ),
                });
            } else {
                pending_pilots.push(row.id.clone());
            }
        }
    }

    D10ConstructionsReport {
        findings,
        pending_pilots,
    }
}

/// Check every record of `pilots.toml` for D-10 mandatory fields (`protocol`, `falsifier`,
/// `ceiling`, `fallback.ships`, `fallback.kill_gate`, `cost`, `tool.name`, `tool.pin`)
/// and check ceiling-before-timing against `previous` (`N10a-02` §4).
#[must_use]
pub fn check_pilot_records(
    pilots: &PilotRegister,
    previous: Option<&PilotRegister>,
    gates: Option<&GateRegistry>,
) -> Vec<DoctrineFinding> {
    let mut findings = Vec::new();

    for rec in pilots.all() {
        findings.extend(check_single_pilot_fields(rec, gates));
    }

    if let Some(prev) = previous {
        findings.extend(check_ceiling_before_timing(pilots, prev));
    }

    findings
}

/// Validate mandatory D-10 fields on a single [`PilotRecord`].
#[must_use]
pub fn check_single_pilot_fields(
    rec: &PilotRecord,
    gates: Option<&GateRegistry>,
) -> Vec<DoctrineFinding> {
    let mut findings = Vec::new();

    let mut req = |field: &str, val: &str| {
        if val.trim().is_empty() {
            findings.push(DoctrineFinding {
                subject: rec.id.clone(),
                field: field.to_owned(),
                reason: DoctrineReason::D10PilotFieldMissing,
                detail: format!(
                    "pilot `{}` is missing required D-10 field `{field}`",
                    rec.id
                ),
            });
        }
    };

    req("protocol.path", &rec.protocol.path);
    // `N38a-09` permits pre-freeze `status = "registered"` placeholders with no results yet
    // (e.g. `PILOT-SKEL-01`, `PILOT-SKEL-05`) to leave `protocol.blake3` and `protocol.frozen`
    // empty until the pilot starts running or records a result.
    if rec.status != PilotStatus::Registered || !rec.results.is_empty() {
        req("protocol.blake3", &rec.protocol.blake3);
        req("protocol.frozen", &rec.protocol.frozen);
    }
    req("falsifier", &rec.falsifier);
    req("ceiling.statement", &rec.ceiling.statement);
    req("ceiling.value", &rec.ceiling.value);
    req("ceiling.basis", &rec.ceiling.basis);
    req("fallback.ships", &rec.fallback.ships);
    req("fallback.kill_gate", &rec.fallback.kill_gate);
    req("cost.cpu_core_h", &rec.cost.cpu_core_h);
    req("cost.gpu_h", &rec.cost.gpu_h);
    req("cost.wall_h", &rec.cost.wall_h);
    req("cost.envelope", &rec.cost.envelope);
    req("tool.name", &rec.tool.name);
    req("tool.pin", &rec.tool.pin);

    let kg = rec.fallback.kill_gate.trim();
    if !kg.is_empty()
        && kg != "to-register"
        && kg != "none"
        && let Some(g) = gates
        && g.get(kg).is_none()
        && !g.is_kill_gate(kg)
    {
        findings.push(DoctrineFinding {
            subject: rec.id.clone(),
            field: "fallback.kill_gate".to_owned(),
            reason: DoctrineReason::D10UnknownKillGate,
            detail: format!(
                "pilot `{}` names `fallback.kill_gate = \"{kg}\"` which is absent from `registries/gates.toml` (expected a gate id or `to-register`)",
                rec.id
            ),
        });
    }

    findings
}

/// Enforce D-10 ceiling-before-timing (`N10a-02` §4): if `previous` already held at least one
/// `[[pilot.result]]` for a pilot record, changing its `ceiling` in `current` is refused.
/// Changing `ceiling` before any result existed in `previous` is allowed.
#[must_use]
pub fn check_ceiling_before_timing(
    current: &PilotRegister,
    previous: &PilotRegister,
) -> Vec<DoctrineFinding> {
    let mut findings = Vec::new();
    for prev_rec in previous.all() {
        if prev_rec.results.is_empty() {
            continue;
        }
        if let Some(curr_rec) = current.get(&prev_rec.id)
            && curr_rec.ceiling != prev_rec.ceiling
        {
            findings.push(DoctrineFinding {
                subject: curr_rec.id.clone(),
                field: "ceiling".to_owned(),
                reason: DoctrineReason::D10CeilingChangedAfterResult,
                detail: format!(
                    "pilot `{}` changed `ceiling` after a `[[pilot.result]]` already existed in the previous commit (was value={:?}/statement={:?}, now value={:?}/statement={:?})",
                    curr_rec.id,
                    prev_rec.ceiling.value,
                    prev_rec.ceiling.statement,
                    curr_rec.ceiling.value,
                    curr_rec.ceiling.statement
                ),
            });
        }
    }
    findings
}

/// Check that every funded work package has a pilot record with at least one result whose
/// falsifier did not hold (`N10a-02` §4).
#[must_use]
pub fn check_funded_work_packages(
    funded_wps: &[String],
    pilots: &PilotRegister,
) -> Vec<DoctrineFinding> {
    let mut findings = Vec::new();
    for wp in funded_wps {
        let matching: Vec<&PilotRecord> = pilots
            .all()
            .iter()
            .filter(|p| p.work_package == *wp && p.tier.is_upper())
            .collect();
        if matching.is_empty() {
            findings.push(DoctrineFinding {
                subject: wp.clone(),
                field: "work_package".to_owned(),
                reason: DoctrineReason::D10FundedPackageMissingPassingPilot,
                detail: format!(
                    "funded work package `{wp}` has no registered upper-tier pilot in `{PILOTS_PATH}`"
                ),
            });
            continue;
        }
        for rec in matching {
            let falsified = rec.status == PilotStatus::FalsifierHolds
                || rec
                    .results
                    .iter()
                    .any(|r| r.verdict == PilotStatus::FalsifierHolds);
            let passed = !falsified
                && rec.results.iter().any(|r| {
                    matches!(
                        r.verdict,
                        PilotStatus::FalsifierRejected | PilotStatus::Reproduced
                    )
                });
            if !passed {
                findings.push(DoctrineFinding {
                    subject: wp.clone(),
                    field: "pilot".to_owned(),
                    reason: DoctrineReason::D10FundedPackageMissingPassingPilot,
                    detail: format!(
                        "funded work package `{wp}` pilot `{}` lacks a recorded result whose falsifier did not hold (status `{}`)",
                        rec.id, rec.status
                    ),
                });
            }
        }
    }
    findings
}

/// Parse raw `pilots.toml` bytes without rejecting records whose D-10 fields are under test.
pub fn parse_pilots_bytes(bytes: &[u8], file: &str) -> Result<PilotRegister, String> {
    parse_register_raw(bytes, file).map_err(|e| e.to_string())
}

/// Load a previous-commit snapshot of `pilots.toml`, honoring `FROB_PREVIOUS_PILOTS` first,
/// else falling back to `git show HEAD~1:crates/frob-conformance/registry/pilots.toml` when
/// running inside a git checkout.
pub fn load_previous_pilots(root: &Path) -> Result<Option<PilotRegister>, String> {
    if let Some(override_path) = env::var_os(PREVIOUS_PILOTS_ENV).filter(|v| !v.is_empty()) {
        let p = PathBuf::from(override_path);
        let bytes = fs::read(&p).map_err(|e| format!("failed to read `{}`: {e}", p.display()))?;
        let reg =
            parse_register_raw(&bytes, &p.display().to_string()).map_err(|e| e.to_string())?;
        return Ok(Some(reg));
    }
    // Also check for a sibling `pilots.previous.toml` placed inside a scratch `FROB_LINT_ROOT`.
    let scratch_prev = root.join("crates/frob-conformance/registry/pilots.previous.toml");
    if scratch_prev.is_file() {
        let bytes = fs::read(&scratch_prev)
            .map_err(|e| format!("failed to read `{}`: {e}", scratch_prev.display()))?;
        let reg = parse_register_raw(&bytes, "pilots.previous.toml").map_err(|e| e.to_string())?;
        return Ok(Some(reg));
    }
    if !root.join(".git").exists() {
        return Ok(None);
    }
    let out = Command::new("git")
        .args(["show", &format!("HEAD~1:{PILOTS_PATH}")])
        .current_dir(root)
        .output();
    let Ok(out) = out else {
        return Ok(None);
    };
    if !out.status.success() {
        return Ok(None);
    }
    let reg = parse_register_raw(&out.stdout, &format!("HEAD~1:{PILOTS_PATH}"))
        .map_err(|e| e.to_string())?;
    Ok(Some(reg))
}

/// Parse an exact rational from a string (`"3/4"`, `"0.97"`, `"40"`, `"1.464"`).
pub fn parse_rational_str(raw: &str) -> Result<Q, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("empty rational string".to_owned());
    }
    if let Some((num_s, den_s)) = s.split_once('/') {
        let num = parse_bigint_signed(num_s.trim())?;
        let den = parse_bigint_signed(den_s.trim())?;
        return Rational::new(num, den).map_err(|e| format!("invalid rational `{s}`: {e}"));
    }
    if let Some((int_s, frac_s)) = s.split_once('.') {
        let neg = int_s.starts_with('-');
        let int_digits = int_s.trim_start_matches(['+', '-']);
        if frac_s.is_empty() || !frac_s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("invalid decimal `{s}`"));
        }
        if !int_digits.is_empty() && !int_digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("invalid decimal `{s}`"));
        }
        let mut combined = String::with_capacity(int_digits.len() + frac_s.len() + 1);
        if neg {
            combined.push('-');
        }
        if int_digits.is_empty() {
            combined.push('0');
        } else {
            combined.push_str(int_digits);
        }
        combined.push_str(frac_s);
        let num = parse_bigint_signed(&combined)?;
        let den = BigInt::from_u64(10)
            .pow_u32(frac_s.len() as u32)
            .map_err(|e| format!("decimal denominator overflow for `{s}`: {e}"))?;
        return Rational::new(num, den).map_err(|e| format!("invalid decimal `{s}`: {e}"));
    }
    let num = parse_bigint_signed(s)?;
    Rational::from_bigint(num).map_err(|e| format!("invalid integer rational `{s}`: {e}"))
}

fn parse_bigint_signed(s: &str) -> Result<BigInt, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err("empty integer".to_owned());
    }
    let neg = s.starts_with('-');
    let digits = s.trim_start_matches(['+', '-']);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("invalid integer `{s}`"));
    }
    let mut acc = BigInt::zero();
    let ten = BigInt::from_u64(10);
    for b in digits.bytes() {
        let d = BigInt::from_u64(u64::from(b - b'0'));
        acc = acc
            .mul(&ten)
            .and_then(|v| v.add(&d))
            .map_err(|e| format!("integer overflow parsing `{s}`: {e}"))?;
    }
    Ok(if neg { acc.negate() } else { acc })
}

/// Parse an optional `speed_comparisons.toml` file (schema `frob.doctrine.speed-comparisons/1`).
pub fn parse_speed_comparisons_bytes(
    bytes: &[u8],
    path_label: &str,
) -> Result<Vec<SpeedComparison>, String> {
    let root = toml::parse(bytes).map_err(|e| e.with_path(path_label))?;
    let mut rf = Fields::new(root, path_label);
    let schema = rf
        .require_str("schema")
        .map_err(|e| e.with_path(path_label))?;
    if schema != "frob.doctrine.speed-comparisons/1" {
        return Err(format!(
            "{path_label}: expected schema `frob.doctrine.speed-comparisons/1`, got `{schema}`"
        ));
    }
    let rows = rf
        .opt_array("comparison")
        .map_err(|e| e.with_path(path_label))?
        .unwrap_or_default();
    rf.finish().map_err(|e| e.with_path(path_label))?;

    let mut out = Vec::with_capacity(rows.len());
    for (idx, item) in rows.into_iter().enumerate() {
        let ctx = format!("{path_label}: comparison[{idx}]");
        let tbl = match item.value {
            TomlValue::Table(t) => t,
            _ => return Err(format!("{ctx}: expected table")),
        };
        let mut f = Fields::new(tbl, &ctx);
        let id = f.require_str("id").map_err(|e| e.with_path(&ctx))?;
        let baseline = f.require_str("baseline").map_err(|e| e.with_path(&ctx))?;
        let f_raw = f.require_str("f").map_err(|e| e.with_path(&ctx))?;
        let r_raw = f.require_str("r").map_err(|e| e.with_path(&ctx))?;
        let h_raw = f.require_str("h").map_err(|e| e.with_path(&ctx))?;
        let claimed_raw = f
            .require_str("claimed_ratio")
            .map_err(|e| e.with_path(&ctx))?;
        let raw_factors = f
            .opt_array("factors")
            .map_err(|e| e.with_path(&ctx))?
            .unwrap_or_default();
        f.finish().map_err(|e| e.with_path(&ctx))?;

        let f_q = parse_rational_str(&f_raw)?;
        let r_val = if matches!(r_raw.trim(), "inf" | "infinity" | "∞") {
            Speedup::Infinite
        } else {
            Speedup::Finite(parse_rational_str(&r_raw)?)
        };
        let h_q = parse_rational_str(&h_raw)?;
        let claimed_q = parse_rational_str(&claimed_raw)?;

        let mut factors = Vec::with_capacity(raw_factors.len());
        for (fi, fac_item) in raw_factors.into_iter().enumerate() {
            let fctx = format!("{ctx}.factors[{fi}]");
            let ftbl = match fac_item.value {
                TomlValue::Table(t) => t,
                _ => return Err(format!("{fctx}: expected table")),
            };
            let mut ff = Fields::new(ftbl, &fctx);
            let name = ff.require_str("name").map_err(|e| e.with_path(&fctx))?;
            let work_set = ff.require_str("work_set").map_err(|e| e.with_path(&fctx))?;
            let subset_of = ff.opt_str("subset_of").map_err(|e| e.with_path(&fctx))?;
            let prunes_work = ff
                .opt_bool("prunes_work")
                .map_err(|e| e.with_path(&fctx))?
                .unwrap_or(false);
            let pruned_to = ff.opt_str("pruned_to").map_err(|e| e.with_path(&fctx))?;
            let ratio_raw = ff.require_str("ratio").map_err(|e| e.with_path(&fctx))?;
            ff.finish().map_err(|e| e.with_path(&fctx))?;
            factors.push(SpeedFactor {
                name,
                work_set,
                subset_of,
                prunes_work,
                pruned_to,
                ratio: parse_rational_str(&ratio_raw)?,
            });
        }

        out.push(SpeedComparison {
            id,
            baseline,
            f: f_q,
            r: r_val,
            h: h_q,
            claimed_ratio: claimed_q,
            factors,
        });
    }
    Ok(out)
}

/// Parsed speed-comparison rows together with the raw file bytes for content hashing.
pub type LoadedSpeedComparisons = (Vec<SpeedComparison>, Vec<u8>);

/// Load optional `crates/frob-conformance/registry/speed_comparisons.toml` under `root`.
pub fn load_optional_speed_comparisons(
    root: &Path,
) -> Result<Option<LoadedSpeedComparisons>, String> {
    let path = root.join(SPEED_COMPARISONS_REL);
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = fs::read(&path).map_err(|e| format!("failed to read `{}`: {e}", path.display()))?;
    let rows = parse_speed_comparisons_bytes(&bytes, SPEED_COMPARISONS_REL)?;
    Ok(Some((rows, bytes)))
}

fn first_gate_milestone(row: &ConstructionRow, gates: &GateRegistry) -> Option<u32> {
    let mut earliest: Option<u32> = None;
    let mut consider = |m: u32| {
        earliest = Some(earliest.map_or(m, |cur| cur.min(m)));
    };
    for gid in &row.gates {
        if let Some(g) = gates.get(gid)
            && let Some(m) = parse_milestone_num(&g.milestone)
        {
            consider(m);
        }
    }
    if !row.payoff.gate.is_empty()
        && let Some(g) = gates.get(&row.payoff.gate)
        && let Some(m) = parse_milestone_num(&g.milestone)
    {
        consider(m);
    }
    if !row.payoff.by.is_empty()
        && let Some(m) = parse_milestone_num(&row.payoff.by)
    {
        consider(m);
    }
    earliest
}
