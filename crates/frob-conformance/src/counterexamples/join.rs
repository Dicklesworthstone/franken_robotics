#![deny(unsafe_code)]

//! PO-GAUNT-03 seeding completeness join (`crates/frob-conformance/tests/seed_join.rs`, `N38b-05`).
//!
//! Performs:
//! 1. Left-join `counterexamples.toml` -> `seed_map.toml` -> `controls.toml` -> `gates.toml`
//!    (one join row per plant; entries accounted for as `rule-without-gate` findings are reported
//!    separately and not treated as silent omissions).
//! 2. Left-join stated control cells of `known_answers.toml` -> `controls.toml` -> `gates.toml`
//!    (one join row per plant of a multi-plant cell).
//! 3. Reverse seed check: every control in `controls.toml` resolves its `seed` in its owning
//!    registry across all ten `BD-025` admitted seed forms (`CX-nnn`, `KA-nnn`, `MR-nn`/`MR-Cnn`,
//!    `CERT-nn`, `INV-…`/`PO-…` via `rule_gates.toml`, `RISK-nn` via `registries/risks.toml`,
//!    `SAFE-Xnn`, `GATE-…` via `gates.toml`, or permanent empty seed).
//! 4. Seed-map integrity: every `(seed, plant) -> nc` row resolves to an existing control and
//!    entry, and no concrete mutation plant maps to two distinct controls.
//!
//! Typed failure reasons (`N38-REF`): `unmatched-seed`, `orphan-control`, `rule-without-gate`.
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::registry::toml::{self, Value};
use frob_core::testkit::registry::{
    Control, ControlKind, Controls, Counterexamples, KnownAnswers, Relations,
};

use crate::counterexamples::chapters::{
    PLAN_TIME_CX_CHAPTERS, PLAN_TIME_CX_MAX_ID, chapter_for_cx_num, cx_number,
};
use crate::counterexamples::rule_gates::RuleGates;
use crate::counterexamples::seed_files::{SeedFindings, SeedMap};
use crate::counterexamples::seeder::extract_plant_ids;
use crate::gates_v0::GateRegistry;
use crate::known_answers::{
    PLAN_TIME_CHAPTERS, PLAN_TIME_MAX_ID, is_no_stated_control, ka_number, row_key,
};
use crate::reasons::HarnessReason;

/// Workspace-relative paths of auxiliary registries resolved by the PO-GAUNT-03 join.
pub const RISKS_PATH: &str = "registries/risks.toml";
pub const CERTIFIERS_PATH: &str = "crates/frob-conformance/registry/certifiers.toml";
pub const SAFETY_CATALOGUE_PATH: &str = "crates/frob-conformance/registry/safety.toml";

/// One typed PO-GAUNT-03 join finding.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct JoinFinding {
    pub record: String,
    pub reason: HarnessReason,
    pub detail: String,
}

impl JoinFinding {
    #[must_use]
    pub fn new(
        record: impl Into<String>,
        reason: HarnessReason,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            record: record.into(),
            reason,
            detail: detail.into(),
        }
    }
}

impl fmt::Display for JoinFinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "reason={} {}: {}",
            self.reason.as_str(),
            self.record,
            self.detail
        )
    }
}

/// Complete deterministic report produced by [`join_in_memory`] / [`join_tree`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinReport {
    pub cx_join_rows: usize,
    pub ka_join_rows: usize,
    pub controls_checked: usize,
    pub finding_exemptions: usize,
    pub pending_chapter_controls: Vec<String>,
    pub findings: Vec<JoinFinding>,
}

impl JoinReport {
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.findings.is_empty()
    }

    #[must_use]
    pub fn has_reason(&self, reason: HarnessReason) -> bool {
        self.findings.iter().any(|f| f.reason == reason)
    }

    #[must_use]
    pub fn first_failure(&self) -> Option<&JoinFinding> {
        self.findings.first()
    }

    #[must_use]
    pub fn format_summary(&self) -> String {
        let mut out = format!(
            "seed_join: cx_rows={} ka_rows={} controls={} findings_exempt={} pending_chapter_controls={} errors={}\n",
            self.cx_join_rows,
            self.ka_join_rows,
            self.controls_checked,
            self.finding_exemptions,
            self.pending_chapter_controls.len(),
            self.findings.len(),
        );
        for f in &self.findings {
            out.push_str(&format!("  FAIL {f}\n"));
        }
        out
    }
}

/// Auxiliary ID sets loaded from sibling registries for non-`CX`/`KA` seed resolution.
#[derive(Debug, Clone, Default)]
pub struct AuxiliaryRegistries {
    pub relations: Relations,
    pub risk_ids: BTreeSet<String>,
    pub certifier_ids: BTreeSet<String>,
    pub safety_ids: BTreeSet<String>,
}

impl AuxiliaryRegistries {
    /// Load `relations.toml`, `registries/risks.toml`, optional `certifiers.toml`, and optional
    /// `safety.toml` from `root`.
    pub fn load(root: &Path) -> Result<Self, String> {
        let (relations, _) = Relations::load(root).map_err(|e| e.to_string())?;
        let risk_ids = load_id_set(&root.join(RISKS_PATH), "risk")?;
        let certifier_ids = load_id_set_any(
            &[
                root.join(CERTIFIERS_PATH),
                root.join("registries/certifiers.toml"),
            ],
            "certifier",
        )?;
        let safety_ids = load_id_set_any(
            &[
                root.join(SAFETY_CATALOGUE_PATH),
                root.join("registries/safety.toml"),
            ],
            "safety",
        )?;
        Ok(Self {
            relations,
            risk_ids,
            certifier_ids,
            safety_ids,
        })
    }
}

/// Options controlling the PO-GAUNT-03 join.
#[derive(Debug, Clone, Copy)]
pub struct JoinOptions {
    /// When `true`, a pre-committed control whose `seed` is `CX-nnn` (`1..=384`) or `KA-nnn`
    /// (`1..=835`) inside a chapter that has entered ZERO rows so far is reported in
    /// `pending_chapter_controls` instead of failing `orphan-control`. Once a chapter enters any
    /// row (or for any out-of-range/non-plan-time seed), missing seeds always fail `orphan-control`.
    pub allow_pending_chapter_seeds: bool,
}

impl Default for JoinOptions {
    fn default() -> Self {
        Self {
            allow_pending_chapter_seeds: true,
        }
    }
}

/// Run the PO-GAUNT-03 join over in-memory registries (D0).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn join_in_memory(
    cxs: &Counterexamples,
    ka: &KnownAnswers,
    controls: &Controls,
    gates: &GateRegistry,
    rule_gates: &RuleGates,
    seed_map: &SeedMap,
    seed_findings: &SeedFindings,
    aux: &AuxiliaryRegistries,
    opts: JoinOptions,
) -> JoinReport {
    let mut findings = Vec::new();
    let mut cx_join_rows = 0usize;
    let mut ka_join_rows = 0usize;
    let mut finding_exemptions = 0usize;
    let mut pending_chapter_controls = Vec::new();

    let ctrl_by_id: BTreeMap<&str, &Control> =
        controls.all().iter().map(|c| (c.id.as_str(), c)).collect();
    let cx_by_id: BTreeMap<&str, _> = cxs.all().iter().map(|c| (c.id.as_str(), c)).collect();
    let ka_by_key: BTreeMap<&str, _> = ka.all().iter().map(|r| (row_key(r), r)).collect();

    // Determine which plan-time CX and KA chapters currently have zero rows entered.
    let present_cx_nums: BTreeSet<u64> = cxs
        .all()
        .iter()
        .filter_map(|c| cx_number(&c.id))
        .filter(|&n| n <= PLAN_TIME_CX_MAX_ID)
        .collect();
    let present_ka_nums: BTreeSet<u64> = ka
        .all()
        .iter()
        .filter_map(|r| ka_number(&r.id))
        .filter(|&n| n <= PLAN_TIME_MAX_ID)
        .collect();

    let is_cx_chapter_pending = |num: u64| -> bool {
        if !opts.allow_pending_chapter_seeds || num == 0 || num > PLAN_TIME_CX_MAX_ID {
            return false;
        }
        chapter_for_cx_num(num)
            .is_some_and(|ch| present_cx_nums.range(ch.start..=ch.end).next().is_none())
    };
    let is_ka_chapter_pending = |num: u64| -> bool {
        if !opts.allow_pending_chapter_seeds || num == 0 || num > PLAN_TIME_MAX_ID {
            return false;
        }
        PLAN_TIME_CHAPTERS
            .iter()
            .find(|&&(s, e, _)| num >= s && num <= e)
            .is_some_and(|&(s, e, _)| present_ka_nums.range(s..=e).next().is_none())
    };
    let _ = PLAN_TIME_CX_CHAPTERS;

    // ------------------------------------------------------------------------
    // Leg 1: Left-join catalogue -> seed_map -> controls -> gates
    // ------------------------------------------------------------------------
    for cx in cxs.all() {
        let plant_ids: Vec<&str> = if cx.plant.is_empty() {
            vec![""]
        } else {
            cx.plant.iter().map(|p| p.id.as_str()).collect()
        };

        for plant_id in plant_ids {
            cx_join_rows += 1;
            let Some(nc_id) = seed_map.get(&cx.id, plant_id) else {
                if seed_findings.has_rule_without_gate(&cx.id, plant_id) {
                    finding_exemptions += 1;
                } else {
                    findings.push(JoinFinding::new(
                        format!("{}:{}", cx.id, plant_id),
                        HarnessReason::UnmatchedSeed,
                        format!(
                            "catalogue entry `{}` (plant `{plant_id}`) has no mapping in `seed_map.toml`",
                            cx.id
                        ),
                    ));
                }
                continue;
            };
            let Some(ctrl) = ctrl_by_id.get(nc_id) else {
                findings.push(JoinFinding::new(
                    format!("{}:{}", cx.id, plant_id),
                    HarnessReason::UnmatchedSeed,
                    format!(
                        "seed map points `{}` (plant `{plant_id}`) to missing control `{nc_id}`",
                        cx.id
                    ),
                ));
                continue;
            };
            check_control_gates(&format!("{}->{nc_id}", cx.id), ctrl, gates, &mut findings);
        }
    }

    // ------------------------------------------------------------------------
    // Leg 2: Left-join stated KA control cells -> controls -> gates
    //        (one join row per plant of a multi-plant cell)
    // ------------------------------------------------------------------------
    for row in ka.all() {
        if is_no_stated_control(&row.control) {
            continue;
        }
        let key = row_key(row);
        let explicit_plants = extract_plant_ids(&row.control.text);

        if explicit_plants.is_empty() {
            ka_join_rows += 1;
            if row.control.nc.is_empty() {
                if seed_findings.has_rule_without_gate(key, "") {
                    finding_exemptions += 1;
                } else {
                    findings.push(JoinFinding::new(
                        key,
                        HarnessReason::UnmatchedSeed,
                        format!(
                            "known-answer row `{key}` states a negative control but has empty `control.nc` and no `rule-without-gate` finding"
                        ),
                    ));
                }
                continue;
            }
            for nc_id in &row.control.nc {
                let in_seed_map = seed_map
                    .all()
                    .iter()
                    .any(|e| e.seed == key && e.nc == *nc_id);
                if !in_seed_map {
                    findings.push(JoinFinding::new(
                        format!("{key}->{nc_id}"),
                        HarnessReason::UnmatchedSeed,
                        format!(
                            "known-answer row `{key}` -> `{nc_id}` has no corresponding row in `seed_map.toml`"
                        ),
                    ));
                    continue;
                }
                let Some(ctrl) = ctrl_by_id.get(nc_id.as_str()) else {
                    findings.push(JoinFinding::new(
                        key,
                        HarnessReason::UnmatchedSeed,
                        format!("known-answer row `{key}` references missing control `{nc_id}`"),
                    ));
                    continue;
                };
                check_control_gates(&format!("{key}->{nc_id}"), ctrl, gates, &mut findings);
            }
        } else {
            // Multi-plant (or explicit plant) cell: one join row per plant!
            for plant_id in &explicit_plants {
                ka_join_rows += 1;
                let mapped_nc = seed_map.get(key, plant_id);
                let Some(nc_id) = mapped_nc else {
                    if seed_findings.has_rule_without_gate(key, plant_id) {
                        finding_exemptions += 1;
                    } else {
                        findings.push(JoinFinding::new(
                            format!("{key}:{plant_id}"),
                            HarnessReason::UnmatchedSeed,
                            format!(
                                "multi-plant known-answer row `{key}` plant `{plant_id}` has no mapping in `seed_map.toml`"
                            ),
                        ));
                    }
                    continue;
                };
                if !row.control.nc.iter().any(|x| x == nc_id) {
                    findings.push(JoinFinding::new(
                        format!("{key}:{plant_id}"),
                        HarnessReason::UnmatchedSeed,
                        format!(
                            "known-answer row `{key}` plant `{plant_id}` mapped to `{nc_id}` is missing from `control.nc`"
                        ),
                    ));
                    continue;
                }
                let Some(ctrl) = ctrl_by_id.get(nc_id) else {
                    findings.push(JoinFinding::new(
                        format!("{key}:{plant_id}"),
                        HarnessReason::UnmatchedSeed,
                        format!(
                            "known-answer row `{key}` plant `{plant_id}` points to missing control `{nc_id}`"
                        ),
                    ));
                    continue;
                };
                check_control_gates(
                    &format!("{key}:{plant_id}->{nc_id}"),
                    ctrl,
                    gates,
                    &mut findings,
                );
            }
            // Also verify every NC listed directly in `row.control.nc` exists and has valid gates.
            for nc_id in &row.control.nc {
                let in_seed_map = seed_map
                    .all()
                    .iter()
                    .any(|e| e.seed == key && e.nc == *nc_id);
                if !in_seed_map {
                    findings.push(JoinFinding::new(
                        format!("{key}->{nc_id}"),
                        HarnessReason::UnmatchedSeed,
                        format!(
                            "known-answer row `{key}` -> `{nc_id}` has no corresponding row in `seed_map.toml`"
                        ),
                    ));
                    continue;
                }
                let Some(ctrl) = ctrl_by_id.get(nc_id.as_str()) else {
                    findings.push(JoinFinding::new(
                        key,
                        HarnessReason::UnmatchedSeed,
                        format!("known-answer row `{key}` references missing control `{nc_id}`"),
                    ));
                    continue;
                };
                check_control_gates(&format!("{key}->{nc_id}"), ctrl, gates, &mut findings);
            }
        }
    }

    // ------------------------------------------------------------------------
    // Leg 3: Reverse check — every control's `seed` resolves in its registry,
    //        and every control has at least one existing gate.
    // ------------------------------------------------------------------------
    let mut mutation_plant_to_nc: BTreeMap<&str, &str> = BTreeMap::new();
    for ctrl in controls.all() {
        check_control_gates(&ctrl.id, ctrl, gates, &mut findings);

        // Ensure no concrete mutation plant has two distinct controls (`N38b-05` AC7).
        if ctrl.kind == ControlKind::Mutation
            && crate::counterexamples::seeder::is_plant_id_form(&ctrl.target)
            && let Some(&prev_nc) = mutation_plant_to_nc.get(ctrl.target.as_str())
            && prev_nc != ctrl.id
        {
            // Two distinct CX rules may legitimately share a fixture/plant (`two_rules_two_controls`);
            // KA-seeded controls must never duplicate a mutation plant.
            let prev_ctrl = ctrl_by_id.get(prev_nc);
            let both_cx = prev_ctrl.is_some_and(|p| p.seed.starts_with("CX-"))
                && ctrl.seed.starts_with("CX-")
                && prev_ctrl.is_some_and(|p| p.seed != ctrl.seed);
            if !both_cx {
                findings.push(JoinFinding::new(
                    &ctrl.id,
                    HarnessReason::OrphanControl,
                    format!(
                        "duplicate mutation control `{}` for plant `{}` (already owned by `{prev_nc}`)",
                        ctrl.id, ctrl.target
                    ),
                ));
            }
        } else if ctrl.kind == ControlKind::Mutation
            && crate::counterexamples::seeder::is_plant_id_form(&ctrl.target)
        {
            mutation_plant_to_nc.insert(ctrl.target.as_str(), ctrl.id.as_str());
        }

        resolve_control_seed(
            ctrl,
            &cx_by_id,
            &ka_by_key,
            gates,
            rule_gates,
            aux,
            is_cx_chapter_pending,
            is_ka_chapter_pending,
            &mut pending_chapter_controls,
            &mut findings,
        );
    }

    // ------------------------------------------------------------------------
    // Leg 4: Seed-map reverse integrity (no dangling NC or entry in seed_map.toml).
    // ------------------------------------------------------------------------
    for entry in seed_map.all() {
        if !ctrl_by_id.contains_key(entry.nc.as_str()) {
            findings.push(JoinFinding::new(
                format!("{}:{}", entry.seed, entry.plant),
                HarnessReason::UnmatchedSeed,
                format!(
                    "`seed_map.toml` entry ({}, {}) references missing control `{}`",
                    entry.seed, entry.plant, entry.nc
                ),
            ));
        }
        let seed_exists = if entry.seed.starts_with("CX-") {
            cx_by_id.contains_key(entry.seed.as_str())
                || cx_number(&entry.seed).is_some_and(is_cx_chapter_pending)
        } else if entry.seed.starts_with("KA-") {
            ka_by_key.contains_key(entry.seed.as_str())
                || ka_number(&entry.seed).is_some_and(is_ka_chapter_pending)
        } else {
            ka_by_key.contains_key(entry.seed.as_str())
        };
        if !seed_exists {
            findings.push(JoinFinding::new(
                &entry.nc,
                HarnessReason::OrphanControl,
                format!(
                    "`seed_map.toml` references missing seed entry `{}` (mapped to `{}`)",
                    entry.seed, entry.nc
                ),
            ));
        }
    }

    pending_chapter_controls.sort();
    pending_chapter_controls.dedup();
    findings.sort();
    findings.dedup();

    JoinReport {
        cx_join_rows,
        ka_join_rows,
        controls_checked: controls.all().len(),
        finding_exemptions,
        pending_chapter_controls,
        findings,
    }
}

/// Load all registries under `root` and execute the PO-GAUNT-03 join.
pub fn join_tree(root: &Path, opts: JoinOptions) -> Result<JoinReport, String> {
    let (cxs, _) = Counterexamples::load(root).map_err(|e| e.to_string())?;
    let (ka, _) = KnownAnswers::load(root).map_err(|e| e.to_string())?;
    let (controls, _) = Controls::load(root).map_err(|e| e.to_string())?;
    let gates = GateRegistry::load(root).map_err(|e| e.to_string())?;
    let (mut rule_gates, rg_exists) = RuleGates::load(root).map_err(|e| e.to_string())?;
    if !rg_exists {
        rule_gates = RuleGates::derive_from_workspace(root, &gates);
    }
    let (seed_map, _) = SeedMap::load(root).map_err(|e| e.to_string())?;
    let (seed_findings, _) = SeedFindings::load(root).map_err(|e| e.to_string())?;
    let aux = AuxiliaryRegistries::load(root)?;

    Ok(join_in_memory(
        &cxs,
        &ka,
        &controls,
        &gates,
        &rule_gates,
        &seed_map,
        &seed_findings,
        &aux,
        opts,
    ))
}

fn check_control_gates(
    label: &str,
    ctrl: &Control,
    gates: &GateRegistry,
    findings: &mut Vec<JoinFinding>,
) {
    if ctrl.gate.is_empty() {
        findings.push(JoinFinding::new(
            label,
            HarnessReason::RuleWithoutGate,
            format!("control `{}` has an empty `gate` list", ctrl.id),
        ));
        return;
    }
    for gid in &ctrl.gate {
        if !gates.is_control_target(gid) {
            findings.push(JoinFinding::new(
                label,
                HarnessReason::RuleWithoutGate,
                format!(
                    "control `{}` names gate `{gid}` which does not exist in `registries/gates.toml`",
                    ctrl.id
                ),
            ));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_control_seed<FCx, FKa>(
    ctrl: &Control,
    cx_by_id: &BTreeMap<&str, &frob_core::testkit::registry::Counterexample>,
    ka_by_key: &BTreeMap<&str, &frob_core::testkit::registry::Row>,
    gates: &GateRegistry,
    rule_gates: &RuleGates,
    aux: &AuxiliaryRegistries,
    is_cx_pending: FCx,
    is_ka_pending: FKa,
    pending_out: &mut Vec<String>,
    findings: &mut Vec<JoinFinding>,
) where
    FCx: Fn(u64) -> bool,
    FKa: Fn(u64) -> bool,
{
    let seed = ctrl.seed.trim();
    if seed.is_empty() {
        if !ctrl.permanent {
            findings.push(JoinFinding::new(
                &ctrl.id,
                HarnessReason::OrphanControl,
                format!(
                    "control `{}` has empty `seed` without `permanent = true`",
                    ctrl.id
                ),
            ));
        }
        return;
    }

    if seed.starts_with("CX-") {
        if cx_by_id.contains_key(seed) {
            return;
        }
        if cx_number(seed).is_some_and(is_cx_pending) {
            pending_out.push(format!("{}:{seed}", ctrl.id));
            return;
        }
        findings.push(JoinFinding::new(
            &ctrl.id,
            HarnessReason::OrphanControl,
            format!(
                "control `{}` names missing counterexample `{seed}` in `counterexamples.toml`",
                ctrl.id
            ),
        ));
        return;
    }

    if seed.starts_with("KA-") {
        if ka_by_key.contains_key(seed) {
            return;
        }
        if ka_number(seed).is_some_and(is_ka_pending) {
            pending_out.push(format!("{}:{seed}", ctrl.id));
            return;
        }
        findings.push(JoinFinding::new(
            &ctrl.id,
            HarnessReason::OrphanControl,
            format!(
                "control `{}` names missing known-answer row `{seed}` in `known_answers.toml`",
                ctrl.id
            ),
        ));
        return;
    }

    if seed.starts_with("MR-") {
        if aux.relations.get(seed).is_none() {
            findings.push(JoinFinding::new(
                &ctrl.id,
                HarnessReason::OrphanControl,
                format!(
                    "control `{}` names missing metamorphic relation `{seed}` in `relations.toml`",
                    ctrl.id
                ),
            ));
        }
        return;
    }

    if seed.starts_with("CERT-") {
        if !aux.certifier_ids.contains(seed) {
            findings.push(JoinFinding::new(
                &ctrl.id,
                HarnessReason::OrphanControl,
                format!(
                    "control `{}` names missing certifier `{seed}` in certifier register",
                    ctrl.id
                ),
            ));
        }
        return;
    }

    if seed.starts_with("INV-") || seed.starts_with("PO-") {
        if rule_gates.get(seed).is_none() {
            findings.push(JoinFinding::new(
                &ctrl.id,
                HarnessReason::OrphanControl,
                format!(
                    "control `{}` names `{seed}` which does not resolve in `rule_gates.toml`",
                    ctrl.id
                ),
            ));
        }
        return;
    }

    if seed.starts_with("RISK-") {
        if !aux.risk_ids.contains(seed) {
            findings.push(JoinFinding::new(
                &ctrl.id,
                HarnessReason::OrphanControl,
                format!(
                    "control `{}` names missing risk `{seed}` in `registries/risks.toml`",
                    ctrl.id
                ),
            ));
        }
        return;
    }

    if seed.starts_with("SAFE-X") {
        if !aux.safety_ids.contains(seed) {
            findings.push(JoinFinding::new(
                &ctrl.id,
                HarnessReason::OrphanControl,
                format!(
                    "control `{}` names missing safety entry `{seed}` in safety catalogue",
                    ctrl.id
                ),
            ));
        }
        return;
    }

    if seed.starts_with("GATE-") || seed.starts_with("INT-") {
        if gates.get(seed).is_none() {
            findings.push(JoinFinding::new(
                &ctrl.id,
                HarnessReason::OrphanControl,
                format!(
                    "control `{}` names missing gate `{seed}` in `registries/gates.toml`",
                    ctrl.id
                ),
            ));
        }
        return;
    }

    findings.push(JoinFinding::new(
        &ctrl.id,
        HarnessReason::OrphanControl,
        format!("control `{}` has unrecognized seed `{seed}`", ctrl.id),
    ));
}

fn load_id_set_any(
    paths: &[std::path::PathBuf],
    array_key: &str,
) -> Result<BTreeSet<String>, String> {
    let mut ids = BTreeSet::new();
    for p in paths {
        if p.is_file() {
            for id in load_id_set(p, array_key)? {
                ids.insert(id);
            }
        }
    }
    Ok(ids)
}

fn load_id_set(path: &Path, array_key: &str) -> Result<BTreeSet<String>, String> {
    if !path.is_file() {
        return Ok(BTreeSet::new());
    }
    let bytes = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let root = toml::parse(&bytes).map_err(|e| format!("parse {}: {e}", path.display()))?;
    let mut ids = BTreeSet::new();
    if let Some(Value::Array(arr)) = root.get(array_key) {
        for sp in arr {
            if let Value::Table(tbl) = &sp.value
                && let Some(id) = tbl.get("id").and_then(Value::as_str)
            {
                let trimmed = id.trim();
                if !trimmed.is_empty() {
                    ids.insert(trimmed.to_owned());
                }
            }
        }
    }
    Ok(ids)
}
