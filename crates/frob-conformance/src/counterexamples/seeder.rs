#![deny(unsafe_code)]

//! Deterministic, idempotent negative-control seeding engine (`N38b-05` Steps 1–6).
//!
//! Seeds `crates/frob-conformance/registry/controls.toml`, `registry/seed_map.toml`,
//! and `registry/seed_findings.toml` from `registry/counterexamples.toml` and the stated
//! control cells of `registry/known_answers.toml`.
//!
//! Writes ONLY records of seed forms `CX-nnn` and `KA-nnn` (`BD-025`, "Who writes a record");
//! never rewrites or deletes records of any other seed form (`GATE-…`, `RISK-…`, `MR-…`,
//! `CERT-…`, `INV-…`, `PO-…`, `SAFE-X…`, or permanent empty-seed records).
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::testkit::registry::{
    CONTROLS_PATH, COUNTEREXAMPLES_PATH, Control, ControlKind, ControlState, Controls,
    Counterexample, Counterexamples, KNOWN_ANSWERS_PATH, KnownAnswers, Plant, Row, Tolerance,
};

use crate::control_runner::detect_annex_workspace;
use crate::control_runner::mutation::{check_manifest_declares_feature, resolve_crate_and_feature};
use crate::controls::{
    extract_planted_numeric_from_expect, is_placeholder_target, kind_str, parse_nc_id,
    row_truth_rational, serialize_control, serialize_controls_file,
};
use crate::counterexamples::chapters::{
    classify_shortcut_text, cx_number, is_reserved_nc_num, reserved_nc_for_seed,
};
use crate::counterexamples::rule_gates::{RULE_GATES_PATH, RuleGates};
use crate::counterexamples::seed_files::{
    SEED_FINDINGS_PATH, SEED_MAP_PATH, SeedFindingKind, SeedFindingRecord, SeedFindings, SeedMap,
    merge_rows, serialize_counterexample, serialize_counterexamples_file,
};
use crate::counterexamples::validate::{
    CxValidationError, CxValidationOptions, CxValidationReport, is_cx_obligation, is_fact_label,
    validate,
};
use crate::gates_v0::GateRegistry;
use crate::known_answers::{format_registry_toml, format_row_toml, is_no_stated_control, row_key};
use crate::pilots::PilotRegister;
use crate::tiers::Milestone;

/// Error returned when seeding fails due to I/O, parse, or catalogue validation errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeedError {
    Io(String),
    Parse(String),
    Validation(Vec<CxValidationError>),
}

impl fmt::Display for SeedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(s) => write!(f, "seed io error: {s}"),
            Self::Parse(s) => write!(f, "seed parse error: {s}"),
            Self::Validation(errs) => {
                writeln!(
                    f,
                    "counterexample validation failed ({} error(s)):",
                    errs.len()
                )?;
                for e in errs {
                    writeln!(f, "  {e}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for SeedError {}

/// In-memory input snapshot for [`seed_in_memory`].
#[derive(Debug, Clone)]
pub struct SeedInput<'a> {
    pub root: &'a Path,
    pub counterexamples: Counterexamples,
    pub known_answers: KnownAnswers,
    pub controls: Controls,
    pub gates: GateRegistry,
    pub rule_gates: RuleGates,
    pub seed_map: SeedMap,
    pub existing_findings: SeedFindings,
    pub pilots: Option<&'a PilotRegister>,
}

/// Complete deterministic output of one seeding run.
#[derive(Debug, Clone)]
pub struct SeedOutput {
    pub validation: CxValidationReport,
    pub counterexamples: Vec<Counterexample>,
    pub counterexamples_changed: bool,
    pub known_answers: Vec<Row>,
    pub known_answers_changed: bool,
    pub controls: Vec<Control>,
    pub controls_changed: bool,
    pub seed_map: SeedMap,
    pub seed_map_changed: bool,
    pub findings: SeedFindings,
    pub findings_changed: bool,
    pub newly_allocated_controls: Vec<String>,
}

impl SeedOutput {
    /// True if running the seeding mutated zero files.
    #[must_use]
    pub fn is_noop(&self) -> bool {
        !self.counterexamples_changed
            && !self.known_answers_changed
            && !self.controls_changed
            && !self.seed_map_changed
            && !self.findings_changed
    }
}

/// Run the six-step seeding algorithm completely in memory (D0, zero filesystem writes).
pub fn seed_in_memory(input: SeedInput<'_>) -> Result<SeedOutput, SeedError> {
    let SeedInput {
        root,
        counterexamples,
        known_answers,
        controls,
        gates,
        rule_gates,
        seed_map: prev_seed_map,
        existing_findings,
        pilots,
    } = input;

    // Step 1: Validate the counterexample catalogue before any allocation.
    let val_opts = match pilots {
        Some(p) => CxValidationOptions::with_pilots(root, p),
        None => CxValidationOptions::for_root(root),
    };
    let mut cx_rows: Vec<Counterexample> = counterexamples.all().to_vec();
    let initial_validation =
        validate(&counterexamples, &val_opts).map_err(SeedError::Validation)?;

    // Step 1.5 (Obligation (b), CX-012): if a non-numeric entry with empty `case_supplied_by`
    // and named plant(s) has a later entry with `same_as = <entry.id>`, `numeric = true`, and
    // a matching plant `id`, fill `case_supplied_by` with that later entry's `id` while leaving
    // `numeric` untouched.
    let mut counterexamples_changed = false;
    let mut step_1_5_promoted: BTreeSet<String> = BTreeSet::new();
    let cx_snapshot = cx_rows.clone();
    for cx in &mut cx_rows {
        if !cx.numeric && cx.case_supplied_by.trim().is_empty() && !cx.plant.is_empty() {
            let Some(my_num) = cx_number(&cx.id) else {
                continue;
            };
            let supplier = cx_snapshot.iter().find(|cand| {
                let same = cand.same_as.trim();
                let matches_cx = same == cx.id
                    || cx
                        .slug
                        .as_deref()
                        .map(str::trim)
                        .is_some_and(|s| !s.is_empty() && same == s);
                cx_number(&cand.id).is_some_and(|n| n > my_num)
                    && matches_cx
                    && cand.numeric
                    && cand
                        .plant
                        .iter()
                        .any(|cp| cx.plant.iter().any(|mp| mp.id == cp.id))
            });
            if let Some(sup) = supplier {
                cx.case_supplied_by = sup.id.clone();
                step_1_5_promoted.insert(cx.id.clone());
                counterexamples_changed = true;
            }
        }
    }

    // Recompute validation report if CX-012 (or another obligation) became runnable via Step 1.5.
    let validation = if counterexamples_changed {
        let updated_toml = serialize_counterexamples_file(&cx_rows);
        let updated_cxs = Counterexamples::parse_str(&updated_toml, COUNTEREXAMPLES_PATH)
            .map_err(|e| SeedError::Parse(e.to_string()))?;
        validate(&updated_cxs, &val_opts).map_err(SeedError::Validation)?
    } else {
        initial_validation
    };

    // Preserve previous findings dispositions keyed by (reason, entry, plant, rule).
    let mut prev_dispositions: BTreeMap<
        (SeedFindingKind, String, String, String),
        (String, String),
    > = BTreeMap::new();
    for f in &existing_findings.findings {
        if !f.disposition.is_empty() || !f.disposition_detail.is_empty() {
            prev_dispositions.insert(
                (f.reason, f.entry.clone(), f.plant.clone(), f.rule.clone()),
                (f.disposition.clone(), f.disposition_detail.clone()),
            );
        }
    }

    let orig_controls: Vec<Control> = controls.all().to_vec();
    let mut ctrl_by_id: BTreeMap<String, Control> = BTreeMap::new();
    let mut used_nums: BTreeSet<u32> = BTreeSet::new();
    let mut max_existing_num: u32 = 0;

    for c in &orig_controls {
        if let Some(num) = parse_nc_id(&c.id) {
            used_nums.insert(num);
            max_existing_num = max_existing_num.max(num);
        }
        ctrl_by_id.insert(c.id.clone(), c.clone());
    }

    let had_existing_controls = !orig_controls.is_empty();
    let mut allocator = NcAllocator::new(used_nums, max_existing_num, had_existing_controls);
    let mut seed_map = prev_seed_map.clone();
    let mut new_findings: Vec<SeedFindingRecord> = Vec::new();
    let mut newly_allocated: Vec<String> = Vec::new();

    // Index existing concrete plant_id -> NC (for Step 3 KA plant deduplication across CX & KA).
    let mut plant_to_nc: BTreeMap<String, String> = BTreeMap::new();
    for entry in seed_map.all() {
        if !entry.plant.is_empty()
            && !entry.plant.starts_with("ka:")
            && ctrl_by_id.contains_key(&entry.nc)
        {
            plant_to_nc.entry(entry.plant).or_insert(entry.nc);
        }
    }
    for c in ctrl_by_id.values() {
        if is_plant_id_form(&c.target) {
            plant_to_nc
                .entry(c.target.clone())
                .or_insert_with(|| c.id.clone());
        }
    }

    // ========================================================================
    // Step 2: Seed every CX entry in order (one control per plant).
    // ========================================================================
    for cx in &cx_rows {
        let is_obl = is_cx_obligation(cx);
        let default_gates = rule_gates.resolve_rule_ids(&cx.rule_ids, &gates);

        // One placeholder slot when `plant` is empty; otherwise each plant in list order.
        let synthetic_empty = Plant::default();
        let plants: Vec<&Plant> = if cx.plant.is_empty() {
            vec![&synthetic_empty]
        } else {
            cx.plant.iter().collect()
        };

        for p in &plants {
            let plant_gates = resolve_plant_gates(p, &default_gates, &gates);
            if plant_gates.is_empty() {
                let rule_desc = if !cx.rule_ids.is_empty() {
                    cx.rule_ids.join(", ")
                } else {
                    cx.rule.clone()
                };
                new_findings.push(SeedFindingRecord::rule_without_gate(
                    &cx.id, &p.id, rule_desc,
                ));
                continue;
            }

            let derived_kind = p.kind.unwrap_or(cx.control_kind);
            let derived_target = p
                .target
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    if !p.id.is_empty() {
                        p.id.clone()
                    } else {
                        cx.id.clone()
                    }
                });
            let derived_defect = p
                .defect
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| cx.shortcut.clone());
            let derived_expect = p
                .expect
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| cx.case.clone());

            let plant_suffix = derive_plant_suffix(&p.id, &cx.id);
            let derived_feature = if derived_kind == ControlKind::Mutation {
                Some(
                    p.feature
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| plant_suffix.clone()),
                )
            } else {
                None
            };
            let derived_fixture = if derived_kind != ControlKind::Mutation {
                Some(
                    p.fixture
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| plant_suffix.clone()),
                )
            } else {
                None
            };
            let derived_removed_check = p
                .removed_check
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let derived_due = cx
                .due
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let derived_state = if is_obl {
                ControlState::Obligation
            } else {
                ControlState::Runnable
            };

            // Locate existing NC:
            // (a) exact (cx.id, p.id) in seed_map
            // (b) single-plant upgrade from (cx.id, "") in seed_map
            // (c) pre-existing control in controls.toml with seed == cx.id (e.g. reserved NC-0412)
            let existing_nc: Option<String> = seed_map
                .get(&cx.id, &p.id)
                .map(str::to_owned)
                .or_else(|| {
                    if !p.id.is_empty() {
                        seed_map.upgrade_empty_plant(&cx.id, &p.id)
                    } else {
                        None
                    }
                })
                .or_else(|| {
                    find_existing_control_for_cx(
                        &ctrl_by_id,
                        &seed_map,
                        &cx.id,
                        &p.id,
                        &derived_target,
                        plants.len() == 1,
                    )
                });

            if let Some(nc_id) = existing_nc
                && let Some(existing) = ctrl_by_id.get_mut(&nc_id)
            {
                // Enforce immutability of kind & target (with one-time placeholder upgrade).
                if existing.kind != derived_kind {
                    new_findings.push(SeedFindingRecord::plant_changed(
                        &cx.id,
                        &p.id,
                        format!("kind={}", kind_str(existing.kind)),
                        format!("kind={}", kind_str(derived_kind)),
                    ));
                }
                if existing.target != derived_target {
                    let can_upgrade = existing.last_seen.is_none()
                        && ((existing.target == cx.id && derived_target != cx.id)
                            || (is_placeholder_target(&existing.target)
                                && !is_placeholder_target(&derived_target)));
                    if can_upgrade {
                        existing.target = derived_target.clone();
                    } else {
                        new_findings.push(SeedFindingRecord::plant_changed(
                            &cx.id,
                            &p.id,
                            format!("target={}", existing.target),
                            format!("target={derived_target}"),
                        ));
                    }
                }
                // Mutable fields refreshed on every seeding; gates are only added.
                merge_gates_additive(&mut existing.gate, &plant_gates);
                if existing.kind == ControlKind::Mutation {
                    if let Some(feat) = derived_feature {
                        existing.feature = Some(feat);
                    }
                    existing.fixture = None;
                } else {
                    if let Some(fx) = derived_fixture {
                        existing.fixture = Some(fx);
                    }
                    existing.feature = None;
                }
                if let Some(due) = derived_due.as_deref() {
                    refresh_due(&mut existing.due, due);
                }
                if derived_removed_check.is_some() {
                    existing.removed_check = derived_removed_check;
                }
                // On a registry-only scratch tree we cannot inspect workspace manifests or
                // fixtures to verify whether a previously demoted row is now plantable. Keep an
                // existing `Obligation` unless the catalogue entry itself carries explicit
                // promotion evidence in this pass (`FACT` with `rerun = true`, or a `same_as`
                // supplier resolved in Step 1.5 such as `CX-012`). Already-supplied `Words`
                // rows like `CX-243` keep their existing `Obligation` until a real workspace
                // confirms their switch exists; on a real workspace, Step 3.5 checks actual
                // plantability directly.
                let catalogue_promotion =
                    is_fact_label(&cx.label) || step_1_5_promoted.contains(&cx.id);
                if is_real_workspace(root)
                    || existing.state != ControlState::Obligation
                    || derived_state == ControlState::Obligation
                    || catalogue_promotion
                {
                    existing.state = derived_state;
                }

                seed_map.insert(&cx.id, &p.id, &nc_id);
                if !p.id.is_empty() {
                    plant_to_nc.entry(p.id.clone()).or_insert(nc_id);
                }
            } else {
                let nc_id = allocator.allocate_for_seed(&cx.id);
                let ctrl = Control {
                    id: nc_id.clone(),
                    seed: cx.id.clone(),
                    gate: plant_gates,
                    kind: derived_kind,
                    target: derived_target,
                    defect: derived_defect,
                    expect: derived_expect,
                    last_seen: None,
                    feature: derived_feature,
                    fixture: derived_fixture,
                    due: derived_due,
                    permanent: false,
                    state: derived_state,
                    removed_check: derived_removed_check,
                    registered: None,
                };
                ctrl_by_id.insert(nc_id.clone(), ctrl);
                seed_map.insert(&cx.id, &p.id, &nc_id);
                newly_allocated.push(nc_id.clone());
                if !p.id.is_empty() {
                    plant_to_nc.entry(p.id.clone()).or_insert(nc_id);
                }
            }
        }
    }

    // ========================================================================
    // Step 3: Seed every known-answer row whose control cell is stated.
    // ========================================================================
    let orig_ka: Vec<Row> = known_answers.all().to_vec();
    let mut ka_rows: Vec<Row> = orig_ka.clone();

    for row in &mut ka_rows {
        if is_no_stated_control(&row.control) {
            continue;
        }
        let ka_id = row_key(row).to_owned();
        let explicit_plants = extract_plant_ids(&row.control.text);
        let cell_gates = resolve_ka_gates(row, &gates, &rule_gates);

        // N35-KA states three N38a-16 mutations in prose. Resolve them against
        // the *actual* Step 2 plant before the ordinary single-cell allocator.
        if explicit_plants.is_empty()
            && let Some((cx_id, plant_id)) = shared_numerics_plant(row)
            && let Some(cx) = cx_rows.iter().find(|cx| cx.id == cx_id)
        {
            let plant = cx.plant.iter().find(|p| p.id == plant_id);
            let ctrl = seed_map
                .get(cx_id, plant_id)
                .and_then(|nc| ctrl_by_id.get(nc))
                .filter(|ctrl| {
                    ctrl.seed == cx_id
                        && ctrl.kind == ControlKind::Mutation
                        && ctrl.feature.as_deref() == plant_id.split_once(':').map(|(_, f)| f)
                        && plant.and_then(|p| p.target.as_deref()) == Some(ctrl.target.as_str())
                })
                .ok_or_else(|| {
                    SeedError::Parse(format!("{ka_id} cannot resolve {cx_id} plant {plant_id}"))
                })?;
            if row.control.nc.iter().any(|nc| nc != &ctrl.id)
                || seed_map
                    .all()
                    .iter()
                    .any(|e| e.seed == ka_id && e.nc != ctrl.id)
                || ctrl_by_id.values().any(|c| c.seed == ka_id)
            {
                return Err(SeedError::Parse(format!(
                    "{ka_id} conflicts with {} on {plant_id}",
                    ctrl.id
                )));
            }
            seed_map.insert(&ka_id, plant_id, &ctrl.id);
            if row.control.nc.is_empty() {
                row.control.nc.push(ctrl.id.clone());
            }
        }

        // First, preserve any already-recorded `control.nc` links and ensure seed_map & gates stay in sync.
        if !row.control.nc.is_empty() && explicit_plants.is_empty() {
            for nc_id in &row.control.nc {
                if let Some(ctrl) = ctrl_by_id.get_mut(nc_id) {
                    if is_seeder_owned_seed(&ctrl.seed) {
                        merge_gates_additive(&mut ctrl.gate, &cell_gates);
                        if let Some(ref rc) = row.control.removed_check
                            && !rc.trim().is_empty()
                        {
                            ctrl.removed_check = Some(rc.trim().to_owned());
                        }
                        refresh_due(&mut ctrl.due, &row.due);
                    }
                    if !seed_map.has_mapping_for_nc(&ka_id, nc_id) {
                        let pkey = if row.control.nc.len() == 1 && !row.fixture.trim().is_empty() {
                            format!("ka:{}", row.fixture.trim())
                        } else {
                            format!("ka:{}:{nc_id}", row.fixture.trim())
                        };
                        seed_map.insert(&ka_id, pkey, nc_id);
                    }
                }
            }
            continue;
        }

        if explicit_plants.is_empty() {
            // Single-control KA cell without explicit `<bead>:<plant>` identifier.
            let pkey = if !row.fixture.trim().is_empty() {
                format!("ka:{}", row.fixture.trim())
            } else {
                format!("ka:{ka_id}")
            };

            // Check if already mapped in seed_map or pre-existing in controls.toml by seed.
            let existing_nc = seed_map.get(&ka_id, &pkey).map(str::to_owned).or_else(|| {
                ctrl_by_id
                    .values()
                    .find(|c| c.seed == ka_id)
                    .map(|c| c.id.clone())
            });

            if let Some(nc_id) = existing_nc {
                if let Some(ctrl) = ctrl_by_id.get_mut(&nc_id)
                    && is_seeder_owned_seed(&ctrl.seed)
                {
                    merge_gates_additive(&mut ctrl.gate, &cell_gates);
                    if let Some(ref rc) = row.control.removed_check
                        && !rc.trim().is_empty()
                    {
                        ctrl.removed_check = Some(rc.trim().to_owned());
                    }
                    refresh_due(&mut ctrl.due, &row.due);
                }
                if !row.control.nc.contains(&nc_id) {
                    row.control.nc.push(nc_id.clone());
                }
                seed_map.insert(&ka_id, &pkey, &nc_id);
                continue;
            }

            if cell_gates.is_empty() || row.id.trim().is_empty() {
                let rule_desc = if row.id.trim().is_empty() {
                    format!("unnumbered late row `{ka_id}` awaits N38a-40 allocation")
                } else if !row.owner.trim().is_empty() {
                    row.owner.trim().to_owned()
                } else {
                    row.section.trim().to_owned()
                };
                new_findings.push(SeedFindingRecord::rule_without_gate(&ka_id, "", rule_desc));
                continue;
            }

            let kind = if row
                .control
                .removed_check
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            {
                ControlKind::PlantedInput
            } else {
                classify_shortcut_text(&row.control.text)
            };
            let nc_id = allocator.allocate_for_seed(&ka_id);
            let target = if !row.fixture.trim().is_empty() {
                row.fixture.trim().to_owned()
            } else {
                ka_id.clone()
            };
            let slug_token = ka_id.to_ascii_lowercase();
            let (feature, fixture) = if kind == ControlKind::Mutation {
                (Some(slug_token), None)
            } else {
                let fx = if !row.fixture.trim().is_empty() {
                    row.fixture.trim().to_owned()
                } else {
                    slug_token
                };
                (None, Some(fx))
            };
            let due = (!row.due.trim().is_empty()).then(|| row.due.trim().to_owned());
            let removed_check = row
                .control
                .removed_check
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            // Prose-only KA cells without an explicit plant identifier remain obligations until
            // a planting bead supplies a concrete plant/test.
            let state = ControlState::Obligation;

            let ctrl = Control {
                id: nc_id.clone(),
                seed: ka_id.clone(),
                gate: cell_gates,
                kind,
                target,
                defect: row.control.text.trim().to_owned(),
                expect: derive_ka_expect(&ka_id, row, row.control.text.trim()),
                last_seen: None,
                feature,
                fixture,
                due,
                permanent: false,
                state,
                removed_check,
                registered: None,
            };
            ctrl_by_id.insert(nc_id.clone(), ctrl);
            seed_map.insert(&ka_id, &pkey, &nc_id);
            newly_allocated.push(nc_id.clone());
            row.control.nc.push(nc_id);
        } else {
            // Multi-plant (or explicit single-plant) KA cell: resolve each plant separately in
            // the exact order named in the cell, reusing any existing control for that plant!
            let mut ordered_ncs = Vec::with_capacity(explicit_plants.len());
            for plant_id in &explicit_plants {
                let qualified = named_feature(&row.control.text, plant_id)?;
                let existing_nc = seed_map
                    .get(&ka_id, plant_id)
                    .map(str::to_owned)
                    .or_else(|| plant_to_nc.get(plant_id).cloned())
                    .or_else(|| seed_map.find_nc_by_plant(plant_id).map(str::to_owned))
                    .or_else(|| {
                        ctrl_by_id
                            .values()
                            .find(|c| c.target == *plant_id)
                            .map(|c| c.id.clone())
                    });

                if let Some(nc_id) = existing_nc {
                    if let Some(ctrl) = ctrl_by_id.get_mut(&nc_id)
                        && is_seeder_owned_seed(&ctrl.seed)
                    {
                        if let Some(feature) = qualified {
                            let suffix = derive_plant_suffix(plant_id, &ka_id);
                            if ctrl.kind != ControlKind::Mutation
                                || !matches!(ctrl.feature.as_deref(), Some(f) if f == suffix || f == feature)
                            {
                                return Err(SeedError::Parse(format!(
                                    "{ka_id} conflicts with {nc_id} Cargo feature on {plant_id}"
                                )));
                            }
                            ctrl.feature = Some(feature.to_owned());
                        }
                        merge_gates_additive(&mut ctrl.gate, &cell_gates);
                        if let Some(ref rc) = row.control.removed_check
                            && !rc.trim().is_empty()
                        {
                            ctrl.removed_check = Some(rc.trim().to_owned());
                        }
                    }
                    seed_map.insert(&ka_id, plant_id, &nc_id);
                    plant_to_nc.entry(plant_id.clone()).or_insert(nc_id.clone());
                    if !ordered_ncs.contains(&nc_id) {
                        ordered_ncs.push(nc_id);
                    }
                    continue;
                }

                if cell_gates.is_empty() || row.id.trim().is_empty() {
                    let rule_desc = if row.id.trim().is_empty() {
                        format!("unnumbered late row `{ka_id}` awaits N38a-40 allocation")
                    } else if !row.owner.trim().is_empty() {
                        row.owner.trim().to_owned()
                    } else {
                        row.section.trim().to_owned()
                    };
                    new_findings.push(SeedFindingRecord::rule_without_gate(
                        &ka_id, plant_id, rule_desc,
                    ));
                    continue;
                }

                let kind = if row
                    .control
                    .removed_check
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty())
                {
                    ControlKind::PlantedInput
                } else if is_named_mutant_plant(plant_id, &row.control.text) {
                    ControlKind::Mutation
                } else {
                    classify_shortcut_text(&row.control.text)
                };
                let nc_id = allocator.allocate_for_seed(&ka_id);
                let suffix = derive_plant_suffix(plant_id, &ka_id);
                let (feature, fixture) = if kind == ControlKind::Mutation {
                    (Some(qualified.map_or(suffix, str::to_owned)), None)
                } else if qualified.is_some() {
                    return Err(SeedError::Parse(format!(
                        "{ka_id} gives non-mutation {plant_id} a Cargo feature"
                    )));
                } else {
                    (None, Some(suffix))
                };
                let due = (!row.due.trim().is_empty()).then(|| row.due.trim().to_owned());
                let removed_check = row
                    .control
                    .removed_check
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let state = if matches!(row.tolerance, Tolerance::ToSet) {
                    ControlState::Obligation
                } else {
                    ControlState::Runnable
                };
                let defect = extract_plant_clause(&row.control.text, plant_id);
                let expect = derive_ka_expect(&ka_id, row, &defect);

                let ctrl = Control {
                    id: nc_id.clone(),
                    seed: ka_id.clone(),
                    gate: cell_gates.clone(),
                    kind,
                    target: plant_id.clone(),
                    defect,
                    expect,
                    last_seen: None,
                    feature,
                    fixture,
                    due,
                    permanent: false,
                    state,
                    removed_check,
                    registered: None,
                };
                ctrl_by_id.insert(nc_id.clone(), ctrl);
                seed_map.insert(&ka_id, plant_id, &nc_id);
                plant_to_nc.insert(plant_id.clone(), nc_id.clone());
                newly_allocated.push(nc_id.clone());
                if !ordered_ncs.contains(&nc_id) {
                    ordered_ncs.push(nc_id);
                }
            }

            // Preserve any existing NCs not already covered, keeping newly resolved plants in cell order.
            for existing_nc in &row.control.nc {
                if !ordered_ncs.contains(existing_nc) {
                    ordered_ncs.push(existing_nc.clone());
                    if ctrl_by_id.contains_key(existing_nc)
                        && !seed_map.has_mapping_for_nc(&ka_id, existing_nc)
                    {
                        let pkey = format!("ka:{}:{existing_nc}", row.fixture.trim());
                        seed_map.insert(&ka_id, pkey, existing_nc);
                    }
                }
            }
            row.control.nc = ordered_ncs;
        }
    }

    // Re-attach preserved dispositions to findings and deduplicate canonically.
    for f in &mut new_findings {
        if let Some((disp, detail)) =
            prev_dispositions.get(&(f.reason, f.entry.clone(), f.plant.clone(), f.rule.clone()))
        {
            f.disposition = disp.clone();
            f.disposition_detail = detail.clone();
        }
    }
    new_findings.sort();
    new_findings.dedup();
    let findings = SeedFindings {
        findings: new_findings,
    };

    // Step 3.5 (`RC2-43` honesty): on a real workspace (where crate manifests and fixtures live),
    // any control marked `runnable` whose mutation switch or fixture file is absent cannot run,
    // so the seeder transitions its state to `obligation`. Registry-only scratch trees without
    // workspace manifests keep their catalogue-derived state unchanged.
    if is_real_workspace(root) {
        for ctrl in ctrl_by_id.values_mut() {
            if ctrl.state == ControlState::Runnable
                && !control_is_plantable_in_workspace(root, ctrl)
            {
                ctrl.state = ControlState::Obligation;
            }
        }
    }

    // Sort controls strictly by NC-nnnn ascending (BD-025 Rule 1).
    let mut final_controls: Vec<Control> = ctrl_by_id.into_values().collect();
    final_controls.sort_by_key(|c| parse_nc_id(&c.id).unwrap_or(u32::MAX));

    let controls_changed = final_controls != orig_controls;
    let known_answers_changed = ka_rows.len() != orig_ka.len()
        || ka_rows.iter().zip(&orig_ka).any(|(a, b)| !a.eq_values(b));
    let seed_map_changed = seed_map != prev_seed_map;
    let findings_changed = findings != existing_findings;

    Ok(SeedOutput {
        validation,
        counterexamples: cx_rows,
        counterexamples_changed,
        known_answers: ka_rows,
        known_answers_changed,
        controls: final_controls,
        controls_changed,
        seed_map,
        seed_map_changed,
        findings,
        findings_changed,
        newly_allocated_controls: newly_allocated,
    })
}

/// Run seeding against a workspace/scratch directory on disk, writing updated files ONLY when
/// their canonical serialized bytes change (guaranteeing byte-level idempotency on re-run).
pub fn seed_tree(root: &Path, pilots: Option<&PilotRegister>) -> Result<SeedOutput, SeedError> {
    let (counterexamples, _) =
        Counterexamples::load(root).map_err(|e| SeedError::Parse(e.to_string()))?;
    let (known_answers, _) =
        KnownAnswers::load(root).map_err(|e| SeedError::Parse(e.to_string()))?;
    let (controls, _) = Controls::load(root).map_err(|e| SeedError::Parse(e.to_string()))?;
    let gates = GateRegistry::load(root).map_err(|e| SeedError::Parse(e.to_string()))?;
    let (mut rule_gates, rg_exists) =
        RuleGates::load(root).map_err(|e| SeedError::Parse(e.to_string()))?;
    if !rg_exists {
        rule_gates = RuleGates::derive_from_workspace(root, &gates);
    }
    let (seed_map, _) = SeedMap::load(root).map_err(|e| SeedError::Parse(e.to_string()))?;
    let (existing_findings, _) =
        SeedFindings::load(root).map_err(|e| SeedError::Parse(e.to_string()))?;

    let cx_text = |r: &Counterexample| (r.id.clone(), serialize_counterexample(r));
    let ka_text = |r: &Row| (row_key(r).to_owned(), format_row_toml(r));
    let nc_text = |r: &Control| (r.id.clone(), serialize_control(r));
    let cx_before: Vec<_> = counterexamples.all().iter().map(cx_text).collect();
    let ka_before: Vec<_> = known_answers.all().iter().map(ka_text).collect();
    let nc_before: Vec<_> = controls.all().iter().map(nc_text).collect();

    let output = seed_in_memory(SeedInput {
        root,
        counterexamples,
        known_answers,
        controls,
        gates,
        rule_gates: rule_gates.clone(),
        seed_map,
        existing_findings,
        pilots,
    })?;

    if !rg_exists {
        write_if_changed(&root.join(RULE_GATES_PATH), &rule_gates.to_canonical_toml())?;
    }
    if output.counterexamples_changed {
        write_rows(
            &root.join(COUNTEREXAMPLES_PATH),
            "[[cx]]",
            &cx_before,
            &output
                .counterexamples
                .iter()
                .map(cx_text)
                .collect::<Vec<_>>(),
            || serialize_counterexamples_file(&output.counterexamples),
        )?;
    }
    if output.known_answers_changed {
        write_rows(
            &root.join(KNOWN_ANSWERS_PATH),
            "[[ka]]",
            &ka_before,
            &output.known_answers.iter().map(ka_text).collect::<Vec<_>>(),
            || format_registry_toml(&output.known_answers),
        )?;
    }
    if output.controls_changed || !root.join(CONTROLS_PATH).is_file() {
        write_rows(
            &root.join(CONTROLS_PATH),
            "[[control]]",
            &nc_before,
            &output.controls.iter().map(nc_text).collect::<Vec<_>>(),
            || serialize_controls_file(&output.controls),
        )?;
    }
    if output.seed_map_changed || !root.join(SEED_MAP_PATH).is_file() {
        write_if_changed(
            &root.join(SEED_MAP_PATH),
            &output.seed_map.to_canonical_toml(),
        )?;
    }
    if output.findings_changed || !root.join(SEED_FINDINGS_PATH).is_file() {
        write_if_changed(
            &root.join(SEED_FINDINGS_PATH),
            &output.findings.to_canonical_toml(),
        )?;
    }

    Ok(output)
}

/// Write the rows that changed into the file at `path`, or the whole file from `fresh` when there
/// is none yet. See [`merge_rows`] for what stays.
fn write_rows(
    path: &Path,
    header: &str,
    before: &[(String, String)],
    after: &[(String, String)],
    fresh: impl FnOnce() -> String,
) -> Result<bool, SeedError> {
    let Ok(old) = fs::read_to_string(path) else {
        return write_if_changed(path, &fresh());
    };
    let merged = merge_rows(&old, header, before, after).ok_or_else(|| {
        SeedError::Parse(format!(
            "{}: expected {} `{header}` lines, one per row",
            path.display(),
            before.len()
        ))
    })?;
    write_if_changed(path, &merged)
}

fn write_if_changed(path: &Path, content: &str) -> Result<bool, SeedError> {
    if let Ok(existing) = fs::read_to_string(path)
        && existing == content
    {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| SeedError::Io(format!("create_dir_all {}: {e}", parent.display())))?;
    }
    fs::write(path, content.as_bytes())
        .map_err(|e| SeedError::Io(format!("write {}: {e}", path.display())))?;
    Ok(true)
}

struct NcAllocator {
    used: BTreeSet<u32>,
    next_num: u32,
}

impl NcAllocator {
    fn new(used: BTreeSet<u32>, max_existing: u32, had_existing: bool) -> Self {
        let next_num = if had_existing {
            max_existing.saturating_add(1).max(1)
        } else {
            1
        };
        Self { used, next_num }
    }

    fn allocate_for_seed(&mut self, seed: &str) -> String {
        if let Some(reserved) = reserved_nc_for_seed(seed)
            && let Some(num) = parse_nc_id(reserved)
            && !self.used.contains(&num)
        {
            self.used.insert(num);
            return reserved.to_owned();
        }
        loop {
            let n = self.next_num;
            self.next_num = self.next_num.saturating_add(1);
            if is_reserved_nc_num(n) || self.used.contains(&n) {
                continue;
            }
            self.used.insert(n);
            return format!("NC-{n:04}");
        }
    }
}

fn resolve_plant_gates(
    plant: &Plant,
    default_gates: &[String],
    gates: &GateRegistry,
) -> Vec<String> {
    if let Some(ref explicit) = plant.gates
        && !explicit.is_empty()
    {
        let mut out: Vec<String> = explicit
            .iter()
            .map(|g| g.trim().to_owned())
            .filter(|g| !g.is_empty() && gates.is_control_target(g))
            .collect();
        out.sort();
        out.dedup();
        return out;
    }
    default_gates.to_vec()
}

fn find_existing_control_for_cx(
    ctrl_by_id: &BTreeMap<String, Control>,
    seed_map: &SeedMap,
    cx_id: &str,
    plant_id: &str,
    derived_target: &str,
    single_plant: bool,
) -> Option<String> {
    let used_for_cx: BTreeSet<String> = seed_map
        .all()
        .into_iter()
        .filter(|e| e.seed == cx_id)
        .map(|e| e.nc)
        .collect();

    // First match by exact target or plant_id among controls with this seed.
    if let Some(c) = ctrl_by_id.values().find(|c| {
        c.seed == cx_id
            && !used_for_cx.contains(&c.id)
            && ((!plant_id.is_empty() && c.target == plant_id) || c.target == derived_target)
    }) {
        return Some(c.id.clone());
    }
    // Single-plant entry can also adopt a pre-committed control carrying its seed (e.g. NC-0412 for CX-262).
    if single_plant
        && let Some(c) = ctrl_by_id
            .values()
            .find(|c| c.seed == cx_id && !used_for_cx.contains(&c.id))
    {
        return Some(c.id.clone());
    }
    None
}

fn is_seeder_owned_seed(seed: &str) -> bool {
    seed.starts_with("CX-") || seed.starts_with("KA-")
}

// The N35-CX cross references are broader than plant identity. Only these
// three prose cells name the very same target and mutation (MR-01/03/07).
fn shared_numerics_plant(row: &Row) -> Option<(&'static str, &'static str)> {
    match (row.id.as_str(), row.fixture.as_str(), row.owner.as_str()) {
        ("KA-787", "num-frozen-normalizer", "GATE-SPARK-15") => {
            Some(("CX-368", "N35-15:normalizer-in-segment"))
        }
        ("KA-793", "num-addressed-streams", "GATE-SPARK-15") => {
            Some(("CX-371", "N35-24:sequential-stream"))
        }
        ("KA-796", "num-cholesky-power2-scale", "GATE-SPARK-18") => {
            Some(("CX-372", "N35-30:chol-scale-by-ten"))
        }
        _ => None,
    }
}

fn merge_gates_additive(existing: &mut Vec<String>, extra: &[String]) {
    for g in extra {
        if !existing.iter().any(|x| x == g) {
            existing.push(g.clone());
        }
    }
}

/// Derive the Cargo feature or fixture stem from a plant `id` (`SPEC-C-01:cx-019` -> `cx-019`),
/// or fall back to lowercase `cx-<nnn>` / `ka-<nnn>`.
#[must_use]
pub fn derive_plant_suffix(plant_id: &str, entry_id: &str) -> String {
    if let Some((_, after)) = plant_id.split_once(':') {
        let trimmed = after.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    entry_id.trim().to_ascii_lowercase()
}

/// Extract explicit `<BEAD>:<plant>` identifiers from a known-answer control cell text
/// (preserving first-seen order, deduplicated). Ignores Rust `::` paths.
#[must_use]
pub fn extract_plant_ids(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split(|c: char| {
        c.is_ascii_whitespace()
            || matches!(
                c,
                ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}' | '"' | '\'' | '`'
            )
    }) {
        let tok = raw.trim_end_matches(['.', '!', '?']);
        if is_plant_id_form(tok) && !out.iter().any(|x| x == tok) {
            out.push(tok.to_owned());
        }
    }
    out
}

/// True if `tok` has the exact form `<BEAD>:<plant>` (single colon, known bead prefix, non-empty plant).
#[must_use]
pub fn is_plant_id_form(tok: &str) -> bool {
    if tok.contains("::") {
        return false;
    }
    let Some((bead, plant)) = tok.split_once(':') else {
        return false;
    };
    if bead.is_empty() || plant.is_empty() || plant.contains(':') {
        return false;
    }
    let valid_bead = (bead.starts_with('N')
        && bead.len() >= 3
        && bead.as_bytes()[1].is_ascii_digit()
        && bead.contains('-'))
        || bead.starts_with("BD-")
        || bead.starts_with("SPEC-")
        || bead.starts_with("UWM-")
        || bead.starts_with("NEG-")
        || bead.starts_with("FD-");
    let bead_chars = bead.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let plant_chars = plant
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.');
    valid_bead && bead_chars && plant_chars
}

/// Extract explicit gate IDs (`GATE-…`, `INT-…`) named in `text` that exist in `gates`.
#[must_use]
pub fn extract_gate_ids_from_text(text: &str, gates: &GateRegistry) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
        if (raw.starts_with("GATE-") || raw.starts_with("INT-"))
            && gates.get(raw).is_some()
            && !out.iter().any(|x| x == raw)
        {
            out.push(raw.to_owned());
        }
    }
    out
}

/// Resolve all gates for a known-answer row: its owner gate (direct or via `rule_gates.toml`),
/// any gate explicitly named in `row.control.text`, any gate tolerance target, and (when `owner`
/// resolves to nothing) rule tokens in `row.section`.
#[must_use]
pub fn resolve_ka_gates(row: &Row, gates: &GateRegistry, rule_gates: &RuleGates) -> Vec<String> {
    let mut resolved = BTreeSet::new();

    // 1. Owner field (gate ID directly or rule ID in `rule_gates.toml`).
    let owner = row.owner.trim();
    if !owner.is_empty() {
        for g in rule_gates.resolve_rule_ids(&[owner.to_owned()], gates) {
            resolved.insert(g);
        }
    }

    // 2. Gates explicitly named in `control.text` (e.g. `GATE-MARROW-04` for KA-244).
    for g in extract_gate_ids_from_text(&row.control.text, gates) {
        resolved.insert(g);
    }

    // 3. Gate tolerance target (e.g. `tolerance = { kind = "gate", id = "GATE-SPARK-02" }`,
    //    or a registered kill row `KILL-…`).
    if let Tolerance::Gate(ref gid) = row.tolerance
        && gates.is_control_target(gid)
    {
        resolved.insert(gid.clone());
    }

    // 4. Fallback to rule tokens in `row.section` ONLY when `owner` resolved to nothing.
    if resolved.is_empty() {
        let section_tokens: Vec<String> = row
            .section
            .split(|c: char| c.is_ascii_whitespace() || c == ',' || c == ';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        for g in rule_gates.resolve_rule_ids(&section_tokens, gates) {
            resolved.insert(g);
        }
    }

    resolved.into_iter().collect()
}

/// A plant such as N13-18:M8 can serve several KA rows. Its identity
/// survives a change of owning crate. Allow the cell to supply the
/// runner's explicit crate/feature spelling immediately after that plant,
/// without guessing a crate from the bead name or changing the suffix.
fn named_feature<'a>(text: &'a str, plant: &str) -> Result<Option<&'a str>, SeedError> {
    let mut selected = None;
    for (i, _) in text.match_indices(plant) {
        if text[..i].ends_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) {
            continue;
        }
        let rest = &text[i + plant.len()..];
        let Some(rest) = rest.strip_prefix(" (feature ") else {
            continue;
        };
        let Some((name, _)) = rest.split_once(')') else {
            return Err(SeedError::Parse(format!(
                "unclosed Cargo feature on {plant}"
            )));
        };
        let Some((owner, suffix)) = name.split_once('/') else {
            return Err(SeedError::Parse(format!(
                "unqualified Cargo feature on {plant}"
            )));
        };
        if owner.is_empty()
            || !owner
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            || suffix != derive_plant_suffix(plant, "")
            || selected.is_some_and(|prior| prior != name)
        {
            return Err(SeedError::Parse(format!(
                "inconsistent Cargo feature {name} on {plant}"
            )));
        }
        selected = Some(name);
    }
    Ok(selected)
}

#[test]
fn cargo_owner_distinguishes_absence_from_a_conflicting_or_malformed_alias() {
    let plant = "N13-18:M8";
    let read = |text| named_feature(text, plant);
    for text in [
        "N13-18:M8 and N13-18:M7 (feature frob-lie/M7)",
        "N13-18:M8 and OTHER-N13-18:M8 (feature frob-lie/M8)",
    ] {
        assert_eq!(read(text).unwrap(), None);
    }
    assert_eq!(
        read("N13-18:M8 (feature frob-conformance/M8)").unwrap(),
        Some("frob-conformance/M8")
    );
    for text in [
        "N13-18:M8 (feature frob-conformance/M8",
        "N13-18:M8 (feature M8)",
        "N13-18:M8 (feature /M8)",
        "N13-18:M8 (feature frob-conformance/M7)",
        "N13-18:M8 (feature other,M7/M8)",
        "N13-18:M8 (feature ../bad/M8)",
        "N13-18:M8 (feature frob-lie/M8) N13-18:M8 (feature frob-conformance/M8)",
    ] {
        assert!(read(text).is_err(), "{text}");
    }
}

fn is_named_mutant_plant(plant_id: &str, cell_text: &str) -> bool {
    let lower_text = cell_text.to_ascii_lowercase();
    if lower_text.contains("mutant") || lower_text.contains("mutation") {
        return true;
    }
    if let Some((_, suffix)) = plant_id.split_once(':') {
        // E.g. `N13-18:M1`, `N13-18:M2`, `SPEC-C-01:cx-019`
        let is_m_num = (suffix.starts_with('M') || suffix.starts_with('m'))
            && suffix.len() >= 2
            && suffix[1..].bytes().all(|b| b.is_ascii_digit());
        if is_m_num || suffix.to_ascii_lowercase().contains("mut") {
            return true;
        }
    }
    false
}

/// A plant may be due before the row that exercises it (N38b-28 sets
/// NC-0618 to M1, while KA-489 is due at M3). Reseeding can bring the
/// obligation forward, but cannot postpone it.
fn refresh_due(due: &mut Option<String>, stated: &str) {
    let stated = stated.trim();
    if stated.is_empty() {
        return;
    }
    if let Some(existing) = due.as_deref().and_then(Milestone::parse)
        && Milestone::parse(stated).is_none_or(|new| existing <= new)
    {
        return;
    }
    *due = Some(stated.to_owned());
}

/// Use the same tokens as the allocator, so M1 cannot select M10's clause.
/// Where a cell describes several plants together, retain the full context
/// and identify which plant this control exercises.
fn extract_plant_clause(cell_text: &str, plant_id: &str) -> String {
    let cell = cell_text.trim();
    for clause in cell.split(';').map(str::trim) {
        let plants = extract_plant_ids(clause);
        if plants == [plant_id] {
            return clause.to_owned();
        }
        if plants.iter().any(|p| p == plant_id)
            && let Some(sentence) = clause
                .split_inclusive(". ")
                .map(str::trim)
                .find(|s| extract_plant_ids(s) == [plant_id])
        {
            return sentence.to_owned();
        }
    }
    format!("{plant_id}: {cell}")
}

fn derive_ka_expect(ka_id: &str, row: &Row, control_text: &str) -> String {
    if row_truth_rational(row).is_some()
        && let Some(planted) = extract_planted_numeric_from_expect(control_text)
    {
        return format!("{ka_id} fails: reports {planted} outside the row's tolerance");
    }
    format!("{ka_id} fails: the observed value leaves the row's tolerance about its truth")
}

/// True when `root` is a real Cargo workspace containing `crates/frob-conformance/Cargo.toml`
/// (as opposed to an isolated registry-only scratch tree used by unit tests).
fn is_real_workspace(root: &Path) -> bool {
    root.join("Cargo.toml").is_file() && root.join("crates/frob-conformance/Cargo.toml").is_file()
}

fn fixture_file_exists(root: &Path, fx: &str) -> bool {
    let trimmed = fx.trim();
    if trimmed.is_empty() {
        return false;
    }
    root.join(trimmed).is_file() || root.join("crates/frob-conformance").join(trimmed).is_file()
}

/// True when `ctrl` can actually be planted against the crates and fixtures present under `root`.
/// Annex targets are dispatched through external drivers and are not checked against workspace crates.
#[must_use]
pub fn control_is_plantable_in_workspace(root: &Path, ctrl: &Control) -> bool {
    if detect_annex_workspace(&ctrl.target).is_some() {
        return true;
    }
    match ctrl.kind {
        ControlKind::Mutation => {
            let Ok((crate_name, feat_name)) = resolve_crate_and_feature(ctrl) else {
                return false;
            };
            check_manifest_declares_feature(root, &crate_name, &feat_name).is_ok()
        }
        ControlKind::PlantedInput
        | ControlKind::PlantedDesign
        | ControlKind::PlantedWorld
        | ControlKind::Aa => {
            if let Some(row) = crate::fixtures::shortcuts::row_of_target(&ctrl.target) {
                return fixture_file_exists(root, &row.path());
            }
            ctrl.fixture
                .as_deref()
                .is_some_and(|fx| fixture_file_exists(root, fx))
        }
    }
}

#[test]
fn real_workspace_seeding_demotes_unplantable_controls_to_obligation() {
    use std::time::{SystemTime, UNIX_EPOCH};

    let base = std::env::temp_dir().join(format!(
        "frob-seeder-plantability-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    fs::create_dir_all(base.join("crates/frob-demo/src")).expect("mkdir demo");
    fs::create_dir_all(base.join("crates/frob-conformance/fixtures")).expect("mkdir conf");
    fs::write(base.join("Cargo.toml"), "[workspace]\nmembers = []\n").expect("root Cargo.toml");
    fs::write(
        base.join("crates/frob-conformance/Cargo.toml"),
        "[package]\nname = \"frob-conformance\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .expect("conf Cargo.toml");
    fs::write(
        base.join("crates/frob-demo/Cargo.toml"),
        "[package]\nname = \"frob-demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[features]\nconformance = []\nplanted = [\"conformance\"]\n",
    )
    .expect("demo Cargo.toml");
    fs::write(
        base.join("crates/frob-demo/src/planted.rs"),
        "pub const CATALOG: frob_core::planted::Catalog = frob_core::planted::Catalog::new(\"frob-demo\", &[\"live-bug\"], &[]);\n",
    )
    .expect("demo planted.rs");
    fs::write(
        base.join("crates/frob-conformance/fixtures/live.toml"),
        "# synthetic\nvalue = 1\n",
    )
    .expect("live fixture");

    let mk =
        |id: &str, kind: ControlKind, target: &str, feat: Option<&str>, fx: Option<&str>| Control {
            id: id.to_owned(),
            seed: "CX-001".to_owned(),
            gate: vec!["GATE-DEMO-01".to_owned()],
            kind,
            target: target.to_owned(),
            defect: "d".to_owned(),
            expect: "fails with 1".to_owned(),
            last_seen: None,
            feature: feat.map(str::to_owned),
            fixture: fx.map(str::to_owned),
            due: Some("M0".to_owned()),
            permanent: false,
            state: ControlState::Runnable,
            removed_check: None,
            registered: None,
        };

    assert!(is_real_workspace(&base));
    assert!(control_is_plantable_in_workspace(
        &base,
        &mk(
            "NC-0001",
            ControlKind::Mutation,
            "frob-demo::op",
            Some("live-bug"),
            None,
        ),
    ));
    assert!(!control_is_plantable_in_workspace(
        &base,
        &mk(
            "NC-0002",
            ControlKind::Mutation,
            "frob-demo::op",
            Some("missing-bug"),
            None,
        ),
    ));
    assert!(control_is_plantable_in_workspace(
        &base,
        &mk(
            "NC-0003",
            ControlKind::PlantedInput,
            "frob-demo::op",
            None,
            Some("fixtures/live.toml"),
        ),
    ));
    assert!(!control_is_plantable_in_workspace(
        &base,
        &mk(
            "NC-0004",
            ControlKind::PlantedInput,
            "frob-demo::op",
            None,
            Some("fixtures/missing.toml"),
        ),
    ));
    assert!(control_is_plantable_in_workspace(
        &base,
        &mk(
            "NC-0005",
            ControlKind::Mutation,
            "annex:spark::op",
            Some("spark-bug"),
            None,
        ),
    ));
}

#[test]
fn registry_only_reseed_keeps_demoted_obligation_row() {
    use std::time::{SystemTime, UNIX_EPOCH};

    let base = std::env::temp_dir().join(format!(
        "frob-seeder-regonly-obl-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let reg = base.join("crates/frob-conformance/registry");
    fs::create_dir_all(&reg).expect("mkdir registry");
    fs::create_dir_all(base.join("registries")).expect("mkdir registries");
    assert!(
        !is_real_workspace(&base),
        "scratch dir without Cargo.toml must be treated as registry-only"
    );

    fs::write(
        base.join("registries/gates.toml"),
        r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-DEMO-01"
kind = "convergence"
claim = "known-answer"
claim_id = "clm:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
section = "38.15"
threshold = "demo"
milestone = "M1"
tier = ["G0:host"]
controls = ["NC-0500", "NC-0501"]

[[gate.part]]
milestone = "M1"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
"#,
    )
    .expect("write gates.toml");
    fs::write(
        reg.join("rule_gates.toml"),
        "schema = \"frob.gauntlet.rule-gates/1\"\n",
    )
    .expect("write rule_gates.toml");
    fs::write(
        reg.join("known_answers.toml"),
        "schema = \"frob.gauntlet.known-answers/1\"\n",
    )
    .expect("write known_answers.toml");
    // Complete 2-entry "Document control" chapter (CX-001..=CX-002) so chapter validation passes.
    fs::write(
        reg.join("counterexamples.toml"),
        r#"schema = "frob.gauntlet.counterexamples/1"

[[cx]]
id = "CX-001"
shortcut = "demoted unplantable control"
case = "fails with norm drift"
numeric = true
plan_case = "numbers"
rule = "GATE-DEMO-01"
rule_ids = ["GATE-DEMO-01"]
defined_in = "§0.1"
label = "DESIGN"
control_kind = "mutation"
due = "M2"
plant = [
  { id = "N00-01:missing-switch", target = "frob-demo::op", defect = "demoted unplantable control", expect = "fails with norm drift", gates = ["GATE-DEMO-01"], feature = "missing-switch" },
]

[[cx]]
id = "CX-002"
shortcut = "live plantable control"
case = "fails with live drift"
numeric = true
plan_case = "numbers"
rule = "GATE-DEMO-01"
rule_ids = ["GATE-DEMO-01"]
defined_in = "§0.2"
label = "DESIGN"
control_kind = "mutation"
due = "M2"
plant = [
  { id = "N00-02:live-switch", target = "frob-demo::op2", defect = "live plantable control", expect = "fails with live drift", gates = ["GATE-DEMO-01"], feature = "live-switch" },
]
"#,
    )
    .expect("write counterexamples.toml");
    fs::write(
        reg.join("controls.toml"),
        r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0500"
seed = "CX-001"
gate = ["GATE-DEMO-01"]
kind = "mutation"
target = "frob-demo::op"
defect = "demoted unplantable control"
expect = "fails with norm drift"
feature = "missing-switch"
due = "M2"
state = "obligation"

[[control]]
id = "NC-0501"
seed = "CX-002"
gate = ["GATE-DEMO-01"]
kind = "mutation"
target = "frob-demo::op2"
defect = "live plantable control"
expect = "fails with live drift"
feature = "live-switch"
due = "M2"
state = "runnable"
"#,
    )
    .expect("write controls.toml");
    fs::write(
        reg.join("seed_map.toml"),
        r#"schema = "frob.gauntlet.seed-map/1"

[[entry]]
seed = "CX-001"
plant = "N00-01:missing-switch"
nc = "NC-0500"

[[entry]]
seed = "CX-002"
plant = "N00-02:live-switch"
nc = "NC-0501"
"#,
    )
    .expect("write seed_map.toml");
    fs::write(
        reg.join("seed_findings.toml"),
        "schema = \"frob.gauntlet.seed-findings/1\"\n",
    )
    .expect("write seed_findings.toml");

    let out = seed_tree(&base, None).expect("reseed registry-only tree");
    let ctrl_demoted = out
        .controls
        .iter()
        .find(|c| c.id == "NC-0500")
        .expect("NC-0500 present");
    let ctrl_live = out
        .controls
        .iter()
        .find(|c| c.id == "NC-0501")
        .expect("NC-0501 present");
    assert_eq!(
        ctrl_demoted.state,
        ControlState::Obligation,
        "registry-only reseed must not promote a demoted obligation row without workspace evidence"
    );
    assert_eq!(
        ctrl_live.state,
        ControlState::Runnable,
        "registry-only reseed must keep already-runnable rows runnable"
    );
    assert!(
        out.is_noop(),
        "reseeding an already-demoted registry-only tree must be a no-op"
    );
}
