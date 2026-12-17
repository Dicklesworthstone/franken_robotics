#![deny(unsafe_code)]

//! Plan-time negative-control obligation list, boundary-behaviour replacement records,
//! first-15 alternate dispositions, and burn-down helpers (`N38b-28`, `OPEN-GAUNT-3`,
//! §38.16, §38.6 rule 3, §38.11 rule 3, Appendix M.1, M.37, `GATE-GAUNT-01`, `GATE-GAUNT-02`).
//!
//! Authority:
//! - Plan-time 325-row list & dispositions:
//!   `crates/frob-conformance/registry/control_obligations_plan_time.toml`
//! - Live negative-control registry:
//!   `crates/frob-conformance/registry/controls.toml`
//! - One canonical burn-down report:
//!   `target/gauntlet/obligations.json` (the `"control"` column of `N38b-49`, never a second report).
//!
//! Determinism class D0; zero `unsafe`; library functions print nothing (rule L-7).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::registry::toml::{self, Fields, Value as TomlValue};
use frob_core::testkit::registry::{ControlKind, Controls, Row};

use crate::controls::{control_passes_loader_rule, kind_str};
use crate::gates_v0::GateRegistry;
use crate::known_answers::validate::{is_boundary_only, is_no_stated_control};
use crate::known_answers::{PLAN_TIME_NO_CONTROL, ka_number, row_key};

/// Canonical workspace-relative path of the plan-time control-obligations data file.
pub const CONTROL_OBLIGATIONS_PLAN_TIME_PATH: &str =
    "crates/frob-conformance/registry/control_obligations_plan_time.toml";

/// Expected schema header of `control_obligations_plan_time.toml`.
pub const CONTROL_OBLIGATIONS_PLAN_TIME_SCHEMA: &str =
    "frob.gauntlet.control-obligations-plan-time/1";

/// Expected 29 per-chapter plan-time `none stated` row counts (`N38b-28` acceptance criterion 4).
pub const PLAN_TIME_CONTROL_OBLIGATION_CHAPTER_COUNTS: &[usize] = &[
    7, 7, 1, 72, 6, 6, 6, 7, 25, 11, 9, 24, 21, 35, 14, 4, 1, 11, 8, 2, 3, 1, 4, 4, 7, 1, 10, 15, 3,
];

/// Expected three boundary-behaviour rows replaced by registered mutations (not in the 325).
pub const BOUNDARY_REPLACEMENT_ROWS: &[(&str, &str, &str, &str, &str)] = &[
    (
        "KA-444",
        "GATE-HAB-07",
        "NC-0617",
        "film admission limit",
        "M6",
    ),
    (
        "KA-489",
        "GATE-SENS-09",
        "NC-0618",
        "success-set disjointness",
        "M1",
    ),
    (
        "KA-496",
        "GATE-SENS-11",
        "NC-0619",
        "graph-support check for fault localization",
        "M3",
    ),
];

/// Standard gravity used for KA-444 film-thickness limit checks (m/s²).
pub const STANDARD_GRAVITY_M_S2: f64 = 9.80665;

/// Structured error returned by `control_obligations_plan_time.toml` loading and audit checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlObligationsError {
    pub check: String,
    pub message: String,
}

impl ControlObligationsError {
    #[must_use]
    pub fn new(check: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            check: check.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for ControlObligationsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "control obligations check `{}` failed: {}",
            self.check, self.message
        )
    }
}

impl std::error::Error for ControlObligationsError {}

/// Plan-time `[totals]` block of `control_obligations_plan_time.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlObligationsTotals {
    pub rows: usize,
    pub chapters: usize,
    pub boundary_replacements: usize,
    pub first_fifteen_alternates: usize,
}

/// One chapter's plan-time `none stated` KA rows (`[[chapter]]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterControlObligations {
    pub name: String,
    pub section: String,
    pub owner_bead: String,
    pub control_bead: String,
    pub count: usize,
    pub rows: Vec<String>,
}

/// Recorded history and replacement mutation for one boundary-only row (`[[boundary_replacement]]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundaryReplacementRecord {
    pub ka: String,
    pub gate: String,
    pub nc: String,
    pub kind: String,
    pub due: String,
    pub mechanism_bead: String,
    pub removed_check: String,
    pub stated_boundary_text: String,
    pub history_flag: String,
    pub replacement: String,
}

/// Disposition status of one of the first-15 alternate proposals (`N38b-28`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlternateDispositionKind {
    SameAsOwner,
    Registered,
    Declined,
}

impl AlternateDispositionKind {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "same-as-owner" => Some(Self::SameAsOwner),
            "registered" => Some(Self::Registered),
            "declined" => Some(Self::Declined),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SameAsOwner => "same-as-owner",
            Self::Registered => "registered",
            Self::Declined => "declined",
        }
    }
}

/// One alternate-control disposition entry (`[[alternate_disposition]]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlternateDispositionRecord {
    pub ka: String,
    pub owner_bead: String,
    pub differs_from_owner: bool,
    pub kind: String,
    pub defect: String,
    pub disposition: AlternateDispositionKind,
    pub date: String,
    pub nc: Option<String>,
    pub note: String,
}

/// Complete parsed `crates/frob-conformance/registry/control_obligations_plan_time.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlObligationsPlanTime {
    pub schema: String,
    pub totals: ControlObligationsTotals,
    pub chapters: Vec<ChapterControlObligations>,
    pub boundary_replacements: Vec<BoundaryReplacementRecord>,
    pub alternate_dispositions: Vec<AlternateDispositionRecord>,
}

impl ControlObligationsPlanTime {
    /// Load `crates/frob-conformance/registry/control_obligations_plan_time.toml` from `root`.
    pub fn load(root: &Path) -> Result<Self, ControlObligationsError> {
        let path = root.join(CONTROL_OBLIGATIONS_PLAN_TIME_PATH);
        let bytes = fs::read(&path).map_err(|e| {
            ControlObligationsError::new(
                "load_control_obligations_plan_time",
                format!("failed reading `{}`: {e}", path.display()),
            )
        })?;
        Self::parse_bytes(&bytes, CONTROL_OBLIGATIONS_PLAN_TIME_PATH)
    }

    /// Parse `control_obligations_plan_time.toml` bytes in the strict `frob_core::registry::toml` subset.
    pub fn parse_bytes(bytes: &[u8], file: &str) -> Result<Self, ControlObligationsError> {
        let root = toml::parse(bytes).map_err(|e| {
            ControlObligationsError::new(
                "parse_control_obligations_plan_time",
                format!("{file}: {e}"),
            )
        })?;
        let mut top = Fields::new(root, "control_obligations_plan_time");
        let schema = top.require_str("schema").map_err(|e| {
            ControlObligationsError::new(
                "parse_control_obligations_plan_time",
                format!("{file}: {e}"),
            )
        })?;
        if schema != CONTROL_OBLIGATIONS_PLAN_TIME_SCHEMA {
            return Err(top.fail(ControlObligationsError::new(
                "parse_control_obligations_plan_time",
                format!(
                    "{file}: unexpected schema `{schema}` (expected `{CONTROL_OBLIGATIONS_PLAN_TIME_SCHEMA}`)"
                ),
            )));
        }

        let totals_tbl = top.require_table("totals").map_err(|e| {
            ControlObligationsError::new(
                "parse_control_obligations_plan_time",
                format!("{file}: {e}"),
            )
        })?;
        let totals = parse_totals(totals_tbl, file).map_err(|e| top.fail(e))?;

        let raw_chapters = top.require_array("chapter").map_err(|e| {
            ControlObligationsError::new(
                "parse_control_obligations_plan_time",
                format!("{file}: {e}"),
            )
        })?;
        let mut chapters = Vec::with_capacity(raw_chapters.len());
        for (idx, sp) in raw_chapters.into_iter().enumerate() {
            let TomlValue::Table(tbl) = sp.value else {
                return Err(top.fail(ControlObligationsError::new(
                    "parse_control_obligations_plan_time",
                    format!("{file}: chapter[{idx}] expected table"),
                )));
            };
            chapters.push(parse_chapter(tbl, idx, file).map_err(|e| top.fail(e))?);
        }

        let raw_boundary = top.require_array("boundary_replacement").map_err(|e| {
            ControlObligationsError::new(
                "parse_control_obligations_plan_time",
                format!("{file}: {e}"),
            )
        })?;
        let mut boundary_replacements = Vec::with_capacity(raw_boundary.len());
        for (idx, sp) in raw_boundary.into_iter().enumerate() {
            let TomlValue::Table(tbl) = sp.value else {
                return Err(top.fail(ControlObligationsError::new(
                    "parse_control_obligations_plan_time",
                    format!("{file}: boundary_replacement[{idx}] expected table"),
                )));
            };
            boundary_replacements
                .push(parse_boundary_replacement(tbl, idx, file).map_err(|e| top.fail(e))?);
        }

        let raw_alts = top.require_array("alternate_disposition").map_err(|e| {
            ControlObligationsError::new(
                "parse_control_obligations_plan_time",
                format!("{file}: {e}"),
            )
        })?;
        let mut alternate_dispositions = Vec::with_capacity(raw_alts.len());
        for (idx, sp) in raw_alts.into_iter().enumerate() {
            let TomlValue::Table(tbl) = sp.value else {
                return Err(top.fail(ControlObligationsError::new(
                    "parse_control_obligations_plan_time",
                    format!("{file}: alternate_disposition[{idx}] expected table"),
                )));
            };
            alternate_dispositions
                .push(parse_alternate_disposition(tbl, idx, file).map_err(|e| top.fail(e))?);
        }

        top.finish().map_err(|e| {
            ControlObligationsError::new(
                "parse_control_obligations_plan_time",
                format!("{file}: {e}"),
            )
        })?;

        Ok(Self {
            schema,
            totals,
            chapters,
            boundary_replacements,
            alternate_dispositions,
        })
    }

    /// Return the ordered per-chapter counts across all listed chapters.
    #[must_use]
    pub fn chapter_counts(&self) -> Vec<usize> {
        self.chapters.iter().map(|c| c.count).collect()
    }

    /// Return all plan-time KA identifiers listed across the 29 chapters.
    #[must_use]
    pub fn all_row_ids(&self) -> Vec<String> {
        self.chapters
            .iter()
            .flat_map(|c| c.rows.iter().cloned())
            .collect()
    }
}

/// Verify that `data` matches the exact 325 `none stated` rows and 29 per-chapter counts of
/// `plan_time_rows`, excludes the three boundary rows, and records valid dispositions for all
/// nine differing alternates (`N38b-28` acceptance criteria 3 and 4).
pub fn verify_plan_time_list_matches_registry(
    data: &ControlObligationsPlanTime,
    plan_time_rows: &[Row],
    controls: &Controls,
    gates: &GateRegistry,
    workspace_root: &Path,
) -> Result<(), ControlObligationsError> {
    let mut errs = Vec::new();

    if data.totals.rows != PLAN_TIME_NO_CONTROL {
        errs.push(format!(
            "totals.rows={} != {PLAN_TIME_NO_CONTROL}",
            data.totals.rows
        ));
    }
    if data.totals.chapters != PLAN_TIME_CONTROL_OBLIGATION_CHAPTER_COUNTS.len()
        || data.chapters.len() != PLAN_TIME_CONTROL_OBLIGATION_CHAPTER_COUNTS.len()
    {
        errs.push(format!(
            "chapters len={} (totals.chapters={}), expected {}",
            data.chapters.len(),
            data.totals.chapters,
            PLAN_TIME_CONTROL_OBLIGATION_CHAPTER_COUNTS.len()
        ));
    }

    let counts = data.chapter_counts();
    if counts != PLAN_TIME_CONTROL_OBLIGATION_CHAPTER_COUNTS {
        errs.push(format!(
            "chapter counts {:?} != expected {:?}",
            counts, PLAN_TIME_CONTROL_OBLIGATION_CHAPTER_COUNTS
        ));
    }

    let mut listed = BTreeSet::new();
    for ch in &data.chapters {
        if ch.rows.len() != ch.count {
            errs.push(format!(
                "chapter `{}` rows.len()={} != count={}",
                ch.name,
                ch.rows.len(),
                ch.count
            ));
        }
        for id in &ch.rows {
            if !listed.insert(id.clone()) {
                errs.push(format!("duplicate KA id `{id}` in chapter `{}`", ch.name));
            }
        }
    }

    let expected_from_seed: BTreeSet<String> = plan_time_rows
        .iter()
        .filter(|r| is_no_stated_control(&r.control))
        .map(|r| row_key(r).to_owned())
        .collect();

    if listed != expected_from_seed {
        let extra: Vec<&String> = listed.difference(&expected_from_seed).collect();
        let missing: Vec<&String> = expected_from_seed.difference(&listed).collect();
        errs.push(format!(
            "plan-time row set differs from plan_time_835.toml: extra={extra:?}, missing={missing:?}"
        ));
    }

    for &(ka, _, _, _, _) in BOUNDARY_REPLACEMENT_ROWS {
        if listed.contains(ka) {
            errs.push(format!(
                "boundary row `{ka}` must not be counted among the 325 `none stated` rows"
            ));
        }
    }

    // Verify all 3 boundary replacement history records.
    if data.boundary_replacements.len() != BOUNDARY_REPLACEMENT_ROWS.len() {
        errs.push(format!(
            "boundary_replacements len={} != {}",
            data.boundary_replacements.len(),
            BOUNDARY_REPLACEMENT_ROWS.len()
        ));
    }
    let pt_by_id: BTreeMap<&str, &Row> = plan_time_rows.iter().map(|r| (row_key(r), r)).collect();
    for &(ka, exp_gate, exp_nc, exp_rc, exp_due) in BOUNDARY_REPLACEMENT_ROWS {
        match data.boundary_replacements.iter().find(|b| b.ka == ka) {
            None => errs.push(format!("missing boundary_replacement entry for `{ka}`")),
            Some(rec) => {
                if rec.gate != exp_gate
                    || rec.nc != exp_nc
                    || rec.kind != "mutation"
                    || rec.removed_check != exp_rc
                    || rec.due != exp_due
                    || rec.history_flag != "boundary-only"
                {
                    errs.push(format!(
                        "boundary_replacement `{ka}` mismatch: got gate={} nc={} kind={} rc={} due={} flag={}",
                        rec.gate, rec.nc, rec.kind, rec.removed_check, rec.due, rec.history_flag
                    ));
                }
                if let Some(pt_row) = pt_by_id.get(ka)
                    && !is_boundary_only(&pt_row.control)
                {
                    errs.push(format!(
                        "plan-time control text of `{ka}` was expected to flag as boundary-only"
                    ));
                }
            }
        }
    }

    // Verify all 15 first-row alternates and the 9 differing dispositions.
    if data.alternate_dispositions.len() != 15 {
        errs.push(format!(
            "alternate_dispositions len={} != 15",
            data.alternate_dispositions.len()
        ));
    }
    let differing: Vec<&AlternateDispositionRecord> = data
        .alternate_dispositions
        .iter()
        .filter(|a| a.differs_from_owner)
        .collect();
    if differing.len() != 9 {
        errs.push(format!(
            "expected 9 differing alternates among first 15 rows, found {}",
            differing.len()
        ));
    }
    for alt in &differing {
        if !is_valid_iso_date(&alt.date) {
            errs.push(format!(
                "differing alternate `{}` has invalid ISO date `{}`",
                alt.ka, alt.date
            ));
        }
        if alt.note.trim().is_empty() {
            errs.push(format!("differing alternate `{}` has empty note", alt.ka));
        }
        match alt.disposition {
            AlternateDispositionKind::Registered => {
                let Some(ref nc_id) = alt.nc else {
                    errs.push(format!(
                        "registered alternate `{}` omits `nc` identifier",
                        alt.ka
                    ));
                    continue;
                };
                match controls.get(nc_id) {
                    None => errs.push(format!(
                        "registered alternate `{}` names missing control `{nc_id}`",
                        alt.ka
                    )),
                    Some(ctrl) => {
                        if ctrl.seed != alt.ka {
                            errs.push(format!(
                                "registered alternate `{}` control `{nc_id}` has seed `{}`",
                                alt.ka, ctrl.seed
                            ));
                        }
                        if kind_str(ctrl.kind) != alt.kind {
                            errs.push(format!(
                                "registered alternate `{}` control `{nc_id}` kind `{}` != `{}`",
                                alt.ka,
                                kind_str(ctrl.kind),
                                alt.kind
                            ));
                        }
                        if !control_passes_loader_rule(ctrl, gates, None, workspace_root) {
                            errs.push(format!(
                                "registered alternate `{}` control `{nc_id}` fails loader rule",
                                alt.ka
                            ));
                        }
                    }
                }
            }
            AlternateDispositionKind::Declined => {}
            AlternateDispositionKind::SameAsOwner => {
                errs.push(format!(
                    "differing alternate `{}` cannot carry disposition `same-as-owner`",
                    alt.ka
                ));
            }
        }
    }

    if errs.is_empty() {
        Ok(())
    } else {
        Err(ControlObligationsError::new(
            "plan_time_list_matches_registry",
            errs.join("; "),
        ))
    }
}

/// Returns `true` when `row` has at least one registered NC record in `controls` with
/// `seed = "KA-nnn"`, passing the loader's rule, and naming the row's gate (`N38b-28` meta-test rule).
#[must_use]
pub fn row_has_valid_registered_control(
    row: &Row,
    controls: &Controls,
    gates: &GateRegistry,
    workspace_root: &Path,
) -> bool {
    let key = row_key(row);
    let required_gate = (!row.owner.trim().is_empty() && row.owner.trim().starts_with("GATE-"))
        .then_some(row.owner.trim());
    controls.all().iter().any(|c| {
        if c.seed != key {
            return false;
        }
        if let Some(req) = required_gate {
            if !c.gate.iter().any(|g| g == req) {
                return false;
            }
        } else if c.gate.is_empty() {
            return false;
        }
        control_passes_loader_rule(c, gates, Some(row), workspace_root)
    })
}

/// Compute the explicit advected-film thickness stability limit `h_max` in millimetres (`KA-444`,
/// §19.10.3, `N19b-08`, `N38b-28`):
/// - `include_three_quarters = true`:  `h_max = (3 * ν * Δx² / (4 * g * Δt))^(1/3)` → `2.48 mm`
///   for water (`ν = 1.0e-6 m²/s`, `Δx = 0.02 m`, `Δt = 0.002 s`, `g = 9.80665 m/s²`).
/// - `include_three_quarters = false`: `(ν * Δx² / (g * Δt))^(1/3)` → `2.73 mm` (the `N38b-28`
///   "factor 3/4 dropped" control, outside the half-unit tolerance of printed `2.5 mm`).
#[must_use]
pub fn film_h_max_mm(
    nu_m2_s: f64,
    dx_m: f64,
    dt_s: f64,
    g_m_s2: f64,
    include_three_quarters: bool,
) -> f64 {
    let factor = if include_three_quarters { 0.75 } else { 1.0 };
    let h_m = (factor * nu_m2_s * dx_m * dx_m / (g_m_s2 * dt_s)).cbrt();
    h_m * 1000.0
}

/// Exact zero-failure episode count `n = ceil(ln(delta) / ln(1 - p_star))` (`N38b-28`, `N38b-57`).
/// At `delta = 0.05`, `p_star = 1e-4` this returns `29_956`.
#[must_use]
pub fn zero_failure_exact_episodes(delta: f64, p_star: f64) -> u64 {
    let exact = delta.ln() / (-p_star).ln_1p();
    exact.ceil() as u64
}

/// Rounded-down approximation `floor(ln(1 / delta) / p_star)` (`N38b-28`, `N38b-57`).
/// At `delta = 0.05`, `p_star = 1e-4` this returns `29_957 >= 29_956` (safe side -> `cannot-fail`).
#[must_use]
pub fn zero_failure_approx_floor_episodes(delta: f64, p_star: f64) -> u64 {
    let approx = (1.0 / delta).ln() / p_star;
    approx.floor() as u64
}

/// Verified boundary-behaviour replacement record returned by
/// [`verify_boundary_replacements_in_registries`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedBoundaryReplacement {
    pub ka: String,
    pub nc: String,
    pub gate: String,
    pub removed_check: String,
    pub due: String,
}

/// Helper verifying the three boundary replacement controls (`NC-0617..NC-0619`) exist in
/// `controls`, have `kind = mutation`, match their expected `removed_check` and `due` milestone,
/// and link bidirectionally with their gate in `gates`.
pub fn verify_boundary_replacements_in_registries(
    controls: &Controls,
    gates: &GateRegistry,
    workspace_root: &Path,
) -> Result<Vec<VerifiedBoundaryReplacement>, ControlObligationsError> {
    let mut verified = Vec::with_capacity(BOUNDARY_REPLACEMENT_ROWS.len());
    let mut errs = Vec::new();

    for &(ka, exp_gate, exp_nc, exp_rc, exp_due) in BOUNDARY_REPLACEMENT_ROWS {
        let Some(ctrl) = controls.get(exp_nc) else {
            errs.push(format!(
                "missing replacement control `{exp_nc}` for boundary row `{ka}`"
            ));
            continue;
        };
        if ctrl.seed != ka {
            errs.push(format!("control `{exp_nc}` seed `{}` != `{ka}`", ctrl.seed));
        }
        if ctrl.kind != ControlKind::Mutation {
            errs.push(format!(
                "control `{exp_nc}` ({ka}) kind `{}` != `mutation`",
                kind_str(ctrl.kind)
            ));
        }
        if ctrl.removed_check.as_deref() != Some(exp_rc) {
            errs.push(format!(
                "control `{exp_nc}` ({ka}) removed_check {:?} != Some(`{exp_rc}`)",
                ctrl.removed_check
            ));
        }
        if ctrl.due.as_deref() != Some(exp_due) {
            errs.push(format!(
                "control `{exp_nc}` ({ka}) due {:?} != Some(`{exp_due}`)",
                ctrl.due
            ));
        }
        if !ctrl.gate.iter().any(|g| g == exp_gate) {
            errs.push(format!(
                "control `{exp_nc}` ({ka}) gate {:?} does not name `{exp_gate}`",
                ctrl.gate
            ));
        }
        match gates.get(exp_gate) {
            None => errs.push(format!(
                "gate `{exp_gate}` absent from registries/gates.toml"
            )),
            Some(g) if !g.controls.iter().any(|c| c == exp_nc) => errs.push(format!(
                "gate `{exp_gate}` does not list replacement control `{exp_nc}`"
            )),
            Some(_) => {}
        }
        if !control_passes_loader_rule(ctrl, gates, None, workspace_root) {
            errs.push(format!(
                "replacement control `{exp_nc}` ({ka}) fails control loader rule"
            ));
        }
        verified.push(VerifiedBoundaryReplacement {
            ka: ka.to_owned(),
            nc: exp_nc.to_owned(),
            gate: exp_gate.to_owned(),
            removed_check: exp_rc.to_owned(),
            due: exp_due.to_owned(),
        });
    }

    if errs.is_empty() {
        Ok(verified)
    } else {
        Err(ControlObligationsError::new(
            "boundary_rows_replaced",
            errs.join("; "),
        ))
    }
}

fn require_nonneg_usize(
    fields: &mut Fields,
    key: &str,
    ctx: &str,
    file: &str,
) -> Result<usize, ControlObligationsError> {
    let raw = fields.require_int(key).map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {ctx}: {e}"),
        )
    })?;
    usize::try_from(raw).map_err(|_| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {ctx}.{key} must be non-negative, got {raw}"),
        )
    })
}

fn parse_totals(
    tbl: toml::Table,
    file: &str,
) -> Result<ControlObligationsTotals, ControlObligationsError> {
    let mut f = Fields::new(tbl, "totals");
    let rows = require_nonneg_usize(&mut f, "rows", "totals", file).map_err(|e| f.fail(e))?;
    let chapters =
        require_nonneg_usize(&mut f, "chapters", "totals", file).map_err(|e| f.fail(e))?;
    let boundary_replacements =
        require_nonneg_usize(&mut f, "boundary_replacements", "totals", file)
            .map_err(|e| f.fail(e))?;
    let first_fifteen_alternates =
        require_nonneg_usize(&mut f, "first_fifteen_alternates", "totals", file)
            .map_err(|e| f.fail(e))?;
    f.finish().map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    Ok(ControlObligationsTotals {
        rows,
        chapters,
        boundary_replacements,
        first_fifteen_alternates,
    })
}

fn parse_chapter(
    tbl: toml::Table,
    idx: usize,
    file: &str,
) -> Result<ChapterControlObligations, ControlObligationsError> {
    let ctx = format!("chapter[{idx}]");
    let mut f = Fields::new(tbl, ctx.clone());
    let name = f.require_str("name").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let section = f.require_str("section").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let owner_bead = f.require_str("owner_bead").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let control_bead = f.require_str("control_bead").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let count = require_nonneg_usize(&mut f, "count", &ctx, file).map_err(|e| f.fail(e))?;
    let raw_rows = f.require_array("rows").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let mut rows = Vec::with_capacity(raw_rows.len());
    for (ridx, sp) in raw_rows.into_iter().enumerate() {
        let TomlValue::Str(s) = sp.value else {
            return Err(f.fail(ControlObligationsError::new(
                "parse_control_obligations_plan_time",
                format!("{file}: {ctx}.rows[{ridx}] expected string"),
            )));
        };
        if ka_number(&s).is_none() {
            return Err(f.fail(ControlObligationsError::new(
                "parse_control_obligations_plan_time",
                format!("{file}: {ctx}.rows[{ridx}] invalid KA id `{s}`"),
            )));
        }
        rows.push(s);
    }
    f.finish().map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    Ok(ChapterControlObligations {
        name,
        section,
        owner_bead,
        control_bead,
        count,
        rows,
    })
}

fn parse_boundary_replacement(
    tbl: toml::Table,
    idx: usize,
    file: &str,
) -> Result<BoundaryReplacementRecord, ControlObligationsError> {
    let ctx = format!("boundary_replacement[{idx}]");
    let mut f = Fields::new(tbl, ctx);
    let ka = f.require_str("ka").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let gate = f.require_str("gate").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let nc = f.require_str("nc").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let kind = f.require_str("kind").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let due = f.require_str("due").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let mechanism_bead = f.require_str("mechanism_bead").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let removed_check = f.require_str("removed_check").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let stated_boundary_text = f.require_str("stated_boundary_text").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let history_flag = f.require_str("history_flag").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let replacement = f.require_str("replacement").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    f.finish().map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    Ok(BoundaryReplacementRecord {
        ka,
        gate,
        nc,
        kind,
        due,
        mechanism_bead,
        removed_check,
        stated_boundary_text,
        history_flag,
        replacement,
    })
}

fn parse_alternate_disposition(
    tbl: toml::Table,
    idx: usize,
    file: &str,
) -> Result<AlternateDispositionRecord, ControlObligationsError> {
    let ctx = format!("alternate_disposition[{idx}]");
    let mut f = Fields::new(tbl, ctx.clone());
    let ka = f.require_str("ka").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let owner_bead = f.require_str("owner_bead").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let differs_from_owner = f.require_bool("differs_from_owner").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let kind = f.require_str("kind").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let defect = f.require_str("defect").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let disp_raw = f.require_str("disposition").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let Some(disposition) = AlternateDispositionKind::parse(&disp_raw) else {
        return Err(f.fail(ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {ctx}.disposition unknown value `{disp_raw}`"),
        )));
    };
    let date = f.require_str("date").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let nc = f.opt_str("nc").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    let note = f.require_str("note").map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    f.finish().map_err(|e| {
        ControlObligationsError::new(
            "parse_control_obligations_plan_time",
            format!("{file}: {e}"),
        )
    })?;
    Ok(AlternateDispositionRecord {
        ka,
        owner_bead,
        differs_from_owner,
        kind,
        defect,
        disposition,
        date,
        nc,
        note,
    })
}

fn is_valid_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let Ok(year) = s[0..4].parse::<u32>() else {
        return false;
    };
    let Ok(month) = s[5..7].parse::<u32>() else {
        return false;
    };
    let Ok(day) = s[8..10].parse::<u32>() else {
        return false;
    };
    (2020..=2100).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day)
}
