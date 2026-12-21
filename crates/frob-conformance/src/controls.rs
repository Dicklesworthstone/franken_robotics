#![deny(unsafe_code)]

//! Negative-control registry validation, serialization, and gate check (`BD-025`).
//!
//! `frob_core::testkit::registry::Controls` is the single parser of
//! `crates/frob-conformance/registry/controls.toml` (STD-TEST: one reader per file).
//! This module owns the six loader validation rules, the canonical serializer, and
//! the `GATE-GAUNT-01` v0 registry check (including the milestone `due` filter from
//! `N38b-04` / BD-025 review note 8).

#[cfg(all(feature = "gauntlet-mutations", not(debug_assertions)))]
compile_error!(
    "frob-conformance feature `gauntlet-mutations` is forbidden in release builds \
     (`not(debug_assertions)`); see BD-025 / ADR-GAUNT-03"
);

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use frob_cert::bigint::BigInt;
use frob_cert::rational::Rational;
use frob_core::registry::toml::Value;
use frob_core::testkit::registry::{
    Control, ControlKind, ControlState, Controls, KNOWN_ANSWERS_PATH, KnownAnswers, Row, Safe,
    Tolerance,
};

use crate::gates_v0::{GatePartStatus, GateRegistry, GateRow, parse_milestone_num};

/// Canonical workspace-relative path of the negative-control registry.
pub const CONTROLS_PATH: &str = frob_core::testkit::registry::CONTROLS_PATH;

pub use crate::controls_print::{CONTROLS_PRINTOUT_PATH, ControlsPrintError, print};

/// Expected schema header for `registry/controls.toml`.
pub const CONTROLS_SCHEMA: &str = "frob.gauntlet.controls/1";

/// Typed validation and registry-check reasons (`N38-REF` / `BD-025`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ControlReason {
    // Loader reasons (12)
    OutOfOrder,
    Reused,
    Removed,
    Renumbered,
    NoGate,
    UnknownGate,
    KindNotClosed,
    FeatureMissing,
    FixtureMissing,
    DefectOrExpectEmpty,
    BoundaryNotControl,
    CannotFail,
    UnknownSeedForm,
    PermanentControlRemoved,
    // Registry check reasons (4)
    NoControl,
    DanglingControl,
    OneWayLink,
    UncaughtControl,
    // Raw TOML / schema parse failure outside the 12 loader reasons
    ParseError,
}

impl ControlReason {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OutOfOrder => "out-of-order",
            Self::Reused => "reused",
            Self::Removed => "removed",
            Self::Renumbered => "renumbered",
            Self::NoGate => "no-gate",
            Self::UnknownGate => "unknown-gate",
            Self::KindNotClosed => "kind-not-closed",
            Self::FeatureMissing => "feature-missing",
            Self::FixtureMissing => "fixture-missing",
            Self::DefectOrExpectEmpty => "defect-or-expect-empty",
            Self::BoundaryNotControl => "boundary-not-control",
            Self::CannotFail => "cannot-fail",
            Self::UnknownSeedForm => "unknown-seed-form",
            Self::PermanentControlRemoved => "permanent-control-removed",
            Self::NoControl => "no-control",
            Self::DanglingControl => "dangling-control",
            Self::OneWayLink => "one-way-link",
            Self::UncaughtControl => "uncaught-control",
            Self::ParseError => "parse-error",
        }
    }
}

impl fmt::Display for ControlReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One typed finding naming the record (`NC-nnnn` or `GATE-...`), reason, and detail.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ControlFinding {
    pub record: String,
    pub reason: ControlReason,
    pub detail: String,
}

impl fmt::Display for ControlFinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] {}: {}",
            self.reason.as_str(),
            self.record,
            self.detail
        )
    }
}

/// A gate part that has no due runnable control and therefore cannot pass yet.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct NotEligiblePart {
    pub gate_id: String,
    pub milestone: String,
    pub reason: String,
}

impl fmt::Display for NotEligiblePart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} ({}): not-eligible ({})",
            self.gate_id, self.milestone, self.reason
        )
    }
}

/// An obligation control reported beside its gate (does not support a pass on its own).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ObligationNote {
    pub gate_id: String,
    pub milestone: String,
    pub control_id: String,
}

impl fmt::Display for ObligationNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} ({}): obligation {}",
            self.gate_id, self.milestone, self.control_id
        )
    }
}

/// Deterministic report returned by [`check_registry`] (determinism class D0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryCheckReport {
    pub gates_checked: usize,
    pub controls_loaded: usize,
    pub findings: Vec<ControlFinding>,
    pub not_eligible: Vec<NotEligiblePart>,
    pub obligations: Vec<ObligationNote>,
}

impl RegistryCheckReport {
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.findings.is_empty()
    }

    /// Format a deterministic summary (D0; invariant to `[[gate]]` row order).
    #[must_use]
    pub fn format_summary(&self) -> String {
        let mut out = format!(
            "registry_check: gates={} controls={} findings={} not_eligible={} obligations={}\n",
            self.gates_checked,
            self.controls_loaded,
            self.findings.len(),
            self.not_eligible.len(),
            self.obligations.len()
        );
        for ne in &self.not_eligible {
            out.push_str(&format!("  {ne}\n"));
        }
        for ob in &self.obligations {
            out.push_str(&format!("  {ob}\n"));
        }
        for f in &self.findings {
            out.push_str(&format!("  FAIL {f}\n"));
        }
        out
    }
}

/// Returns `true` if `id` matches `NC-` plus exactly four ASCII digits.
#[must_use]
pub fn parse_nc_id(id: &str) -> Option<u32> {
    let digits = id.strip_prefix("NC-")?;
    if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u32>().ok()
}

/// Returns `true` if `target` is a seeding placeholder (`<bead>:<plant>` with one colon,
/// or `CX-<digits>`). Real Rust module paths contain `::` and are not placeholders.
#[must_use]
pub fn is_placeholder_target(target: &str) -> bool {
    let t = target.trim();
    if t.is_empty() || t.contains("::") || t.bytes().any(|b| b.is_ascii_whitespace()) {
        return false;
    }
    if let Some(digits) = t.strip_prefix("CX-") {
        return !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
    }
    let mut parts = t.split(':');
    let Some(bead) = parts.next() else {
        return false;
    };
    let Some(plant) = parts.next() else {
        return false;
    };
    if parts.next().is_some() || bead.is_empty() || plant.is_empty() {
        return false;
    }
    // Bead key starts with an uppercase letter and contains uppercase/lowercase letters, digits, or hyphens.
    let first_ok = bead.as_bytes()[0].is_ascii_uppercase();
    let bead_ok = bead.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let plant_ok = plant
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.');
    first_ok && bead_ok && plant_ok && bead.contains('-')
}

/// Checks Rule 6: admitted `seed` identifier forms (`BD-025`).
#[must_use]
pub fn is_valid_seed_form(seed: &str, permanent: bool) -> bool {
    if seed.is_empty() {
        return permanent;
    }
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let is_area = |s: &str| {
        !s.is_empty()
            && s.as_bytes()[0].is_ascii_uppercase()
            && s.bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    };

    if let Some(rest) = seed.strip_prefix("CX-") {
        return all_digits(rest);
    }
    if let Some(rest) = seed.strip_prefix("KA-") {
        return all_digits(rest);
    }
    if let Some(rest) = seed.strip_prefix("MR-C") {
        return all_digits(rest);
    }
    if let Some(rest) = seed.strip_prefix("MR-") {
        return all_digits(rest);
    }
    if let Some(rest) = seed.strip_prefix("CERT-") {
        return all_digits(rest);
    }
    if let Some(rest) = seed.strip_prefix("RISK-") {
        return all_digits(rest);
    }
    if let Some(rest) = seed.strip_prefix("SAFE-X") {
        return all_digits(rest);
    }
    for prefix in ["INV-", "PO-", "GATE-"] {
        if let Some(rest) = seed.strip_prefix(prefix) {
            if let Some((area, num)) = rest.split_once('-') {
                return is_area(area) && all_digits(num);
            }
            return false;
        }
    }
    false
}

/// Parse `controls.toml` via the single parser (`frob_core::testkit::registry::Controls`)
/// and run all loader validation rules against `previous`, `gates`, and `workspace_root`.
///
/// When `workspace_root` contains `crates/frob-conformance/registry/known_answers.toml`,
/// Rule 3 (`cannot-fail`, `N38b-28`) is also enforced against those known-answer rows.
pub fn load_and_validate(
    toml_text: &str,
    file: &str,
    previous: Option<&Controls>,
    gates: &GateRegistry,
    workspace_root: &Path,
) -> Result<Controls, Vec<ControlFinding>> {
    let loaded_ka = if workspace_root.join(KNOWN_ANSWERS_PATH).is_file() {
        match KnownAnswers::load(workspace_root) {
            Ok((ka, _)) => Some(ka),
            Err(err) => {
                return Err(vec![ControlFinding {
                    record: KNOWN_ANSWERS_PATH.to_owned(),
                    reason: ControlReason::ParseError,
                    detail: format!(
                        "failed to parse present known-answers registry `{KNOWN_ANSWERS_PATH}`: {err}"
                    ),
                }]);
            }
        }
    } else {
        None
    };
    load_and_validate_with_known_answers(
        toml_text,
        file,
        previous,
        gates,
        loaded_ka.as_ref(),
        workspace_root,
    )
}

/// Parse `controls.toml` via the single parser and run all loader validation rules,
/// including `N38b-28` Rule 3 (`cannot-fail`) against `known_answers` when supplied.
pub fn load_and_validate_with_known_answers(
    toml_text: &str,
    file: &str,
    previous: Option<&Controls>,
    gates: &GateRegistry,
    known_answers: Option<&KnownAnswers>,
    workspace_root: &Path,
) -> Result<Controls, Vec<ControlFinding>> {
    let controls = match Controls::parse_str(toml_text, file) {
        Ok(c) => c,
        Err(err) => {
            let reason = classify_parse_error(&err.message);
            let record = err.row.clone().unwrap_or_else(|| file.to_owned());
            return Err(vec![ControlFinding {
                record,
                reason,
                detail: err.to_string(),
            }]);
        }
    };
    let findings =
        validate_with_known_answers(&controls, previous, gates, known_answers, workspace_root);
    if findings.is_empty() {
        Ok(controls)
    } else {
        Err(findings)
    }
}

fn classify_parse_error(msg: &str) -> ControlReason {
    if msg.contains("duplicate id") {
        ControlReason::Reused
    } else if msg.contains("out-of-order id") || msg.contains("invalid id") {
        ControlReason::OutOfOrder
    } else if msg.contains("unknown control kind") {
        ControlReason::KindNotClosed
    } else {
        ControlReason::ParseError
    }
}

/// Validate parsed `Controls` rows against Rules 1–6 of `BD-025`.
#[must_use]
pub fn validate(
    controls: &Controls,
    previous: Option<&Controls>,
    gates: &GateRegistry,
    workspace_root: &Path,
) -> Vec<ControlFinding> {
    validate_with_known_answers(controls, previous, gates, None, workspace_root)
}

/// Validate parsed `Controls` rows against Rules 1–6 of `BD-025` plus `N38b-28` Rule 3
/// (`cannot-fail` against `known_answers` when provided).
#[must_use]
pub fn validate_with_known_answers(
    controls: &Controls,
    previous: Option<&Controls>,
    gates: &GateRegistry,
    known_answers: Option<&KnownAnswers>,
    workspace_root: &Path,
) -> Vec<ControlFinding> {
    let mut findings = Vec::new();

    // The latest recorded part determines which plants must already exist.
    // N40-10 `blocked` parts with `detail = "claim-reading: <bead>"` record no measurement
    // (same predicate as `check_registry`), so they do not force future-milestone plants to
    // exist before the claim reading and planting beads land.
    let mut active_gates = BTreeMap::new();
    let mut active_controls = BTreeMap::<&str, u32>::new();
    for gate in gates.all() {
        let milestone = gate
            .parts
            .iter()
            .filter(|part| {
                !part.status.is_not_run()
                    && !(part.status == GatePartStatus::Blocked
                        && claim_reading_block(part.detail.as_deref()).is_some())
            })
            .filter_map(|part| parse_milestone_num(&part.milestone))
            .max();
        if let Some(milestone) = milestone {
            active_gates.insert(gate.id.as_str(), milestone);
            for control_id in &gate.controls {
                active_controls
                    .entry(control_id.as_str())
                    .and_modify(|latest| *latest = (*latest).max(milestone))
                    .or_insert(milestone);
            }
        }
    }

    // Rule 1a: NC-nnnn format, uniqueness, strictly increasing order.
    let mut seen = BTreeSet::new();
    let mut prev_num: Option<u32> = None;
    let mut current_by_id: BTreeMap<&str, &Control> = BTreeMap::new();
    for c in controls.all() {
        match parse_nc_id(&c.id) {
            None => findings.push(ControlFinding {
                record: c.id.clone(),
                reason: ControlReason::OutOfOrder,
                detail: format!(
                    "control id `{}` does not match `NC-nnnn` (four digits)",
                    c.id
                ),
            }),
            Some(num) => {
                if !seen.insert(c.id.as_str()) {
                    findings.push(ControlFinding {
                        record: c.id.clone(),
                        reason: ControlReason::Reused,
                        detail: format!("duplicate control id `{}`", c.id),
                    });
                } else if let Some(prev) = prev_num
                    && num <= prev
                {
                    findings.push(ControlFinding {
                        record: c.id.clone(),
                        reason: ControlReason::OutOfOrder,
                        detail: format!(
                            "control id `{}` is not strictly greater than NC-{prev:04}",
                            c.id
                        ),
                    });
                } else {
                    prev_num = Some(num);
                }
            }
        }
        current_by_id.insert(c.id.as_str(), c);
    }

    // Rule 1b & N38b-04 Rule 5: diff against previous commit (append-only; one-time
    // placeholder target replacement; permanent controls cannot be deleted or detached).
    if let Some(prev) = previous {
        for old in prev.all() {
            match current_by_id.get(old.id.as_str()) {
                None => {
                    if old.permanent {
                        findings.push(ControlFinding {
                            record: old.id.clone(),
                            reason: ControlReason::PermanentControlRemoved,
                            detail: format!(
                                "permanent control `{}` from previous commit cannot be deleted",
                                old.id
                            ),
                        });
                    } else {
                        findings.push(ControlFinding {
                            record: old.id.clone(),
                            reason: ControlReason::Removed,
                            detail: format!(
                                "control `{}` from previous commit was removed",
                                old.id
                            ),
                        });
                    }
                }
                Some(new) => {
                    if old.permanent {
                        if !new.permanent {
                            findings.push(ControlFinding {
                                record: old.id.clone(),
                                reason: ControlReason::PermanentControlRemoved,
                                detail: format!(
                                    "permanent control `{}` cannot clear `permanent = true`",
                                    old.id
                                ),
                            });
                        }
                        for old_gate in &old.gate {
                            if !new.gate.iter().any(|g| g == old_gate) {
                                findings.push(ControlFinding {
                                    record: old.id.clone(),
                                    reason: ControlReason::PermanentControlRemoved,
                                    detail: format!(
                                        "permanent control `{}` cannot be detached from gate `{old_gate}`",
                                        old.id
                                    ),
                                });
                            }
                        }
                    }
                    if new.seed != old.seed {
                        findings.push(ControlFinding {
                            record: old.id.clone(),
                            reason: ControlReason::Renumbered,
                            detail: format!(
                                "control `{}` changed seed from `{}` to `{}`",
                                old.id, old.seed, new.seed
                            ),
                        });
                    }
                    if new.kind != old.kind {
                        findings.push(ControlFinding {
                            record: old.id.clone(),
                            reason: ControlReason::Renumbered,
                            detail: format!(
                                "control `{}` changed kind from `{}` to `{}`",
                                old.id,
                                kind_str(old.kind),
                                kind_str(new.kind)
                            ),
                        });
                    }
                    if new.target != old.target {
                        let placeholder_upgrade = old.last_seen.is_none()
                            && is_placeholder_target(&old.target)
                            && !is_placeholder_target(&new.target);
                        if !placeholder_upgrade {
                            findings.push(ControlFinding {
                                record: old.id.clone(),
                                reason: ControlReason::Renumbered,
                                detail: format!(
                                    "control `{}` changed target from `{}` to `{}` (not an eligible one-time placeholder replacement)",
                                    old.id, old.target, new.target
                                ),
                            });
                        }
                    }
                }
            }
        }
    }

    // Rules 2–6 per control row.
    for c in controls.all() {
        // Rule 2: gate non-empty and every entry exists in registries/gates.toml.
        if c.gate.is_empty() {
            findings.push(ControlFinding {
                record: c.id.clone(),
                reason: ControlReason::NoGate,
                detail: "control `gate` list is empty".to_owned(),
            });
        } else {
            for gid in &c.gate {
                if !gates.is_control_target(gid) {
                    findings.push(ControlFinding {
                        record: c.id.clone(),
                        reason: ControlReason::UnknownGate,
                        detail: format!("gate `{gid}` is absent from `registries/gates.toml`"),
                    });
                }
            }
        }

        // Rule 3: mutation names a feature; other four kinds name a fixture.
        // A plant must exist if it is due for any part with a recorded status.
        let active_gate = active_controls
            .get(c.id.as_str())
            .into_iter()
            .chain(
                c.gate
                    .iter()
                    .filter_map(|gate| active_gates.get(gate.as_str())),
            )
            .any(|milestone| !is_control_deferred_for_part(c, Some(*milestone)));

        match c.kind {
            ControlKind::Mutation => match c.feature.as_deref().map(str::trim) {
                None | Some("") => findings.push(ControlFinding {
                    record: c.id.clone(),
                    reason: ControlReason::FeatureMissing,
                    detail: "mutation control requires a non-empty `feature` field".to_owned(),
                }),
                Some(feat) if active_gate => {
                    if let Err(why) = verify_crate_declares_feature(workspace_root, &c.target, feat)
                    {
                        findings.push(ControlFinding {
                            record: c.id.clone(),
                            reason: ControlReason::FeatureMissing,
                            detail: why,
                        });
                    }
                }
                Some(_) => {}
            },
            ControlKind::PlantedInput
            | ControlKind::PlantedDesign
            | ControlKind::PlantedWorld
            | ControlKind::Aa => match c.fixture.as_deref().map(str::trim) {
                None | Some("") => findings.push(ControlFinding {
                    record: c.id.clone(),
                    reason: ControlReason::FixtureMissing,
                    detail: format!(
                        "{} control requires a non-empty `fixture` field",
                        kind_str(c.kind)
                    ),
                }),
                Some(fx) if active_gate => {
                    if let Err(why) = verify_fixture_exists_with_header(workspace_root, fx) {
                        findings.push(ControlFinding {
                            record: c.id.clone(),
                            reason: ControlReason::FixtureMissing,
                            detail: why,
                        });
                    }
                }
                Some(_) => {}
            },
        }

        // Rule 4: defect and expect non-empty; expect states an observable.
        if c.defect.trim().is_empty()
            || c.expect.trim().is_empty()
            || !expect_states_observable(&c.expect)
        {
            findings.push(ControlFinding {
                record: c.id.clone(),
                reason: ControlReason::DefectOrExpectEmpty,
                detail: "`defect` and `expect` must be non-empty and `expect` must state an observable (value, refusal code, or failing row)".to_owned(),
            });
        }

        // Rule 5: a control is a defect, not a boundary (BD-025 + N38b-28 rule 1).
        let no_removed_check = c
            .removed_check
            .as_deref()
            .is_none_or(|s| s.trim().is_empty());
        if no_removed_check
            && ((c.kind == ControlKind::PlantedInput
                && (defect_restates_boundary_refusal(&c.defect)
                    || expect_is_product_boundary_refusal(&c.expect)))
                || expect_is_bare_or_direct_boundary_refusal(&c.expect))
        {
            findings.push(ControlFinding {
                record: c.id.clone(),
                reason: ControlReason::BoundaryNotControl,
                detail: format!(
                    "reason=boundary-not-control control `{}` ({}) restates a product boundary refusal without naming `removed_check`",
                    c.id, c.seed
                ),
            });
        }

        // Rule 3 of N38b-28 (`cannot-fail`): when a control is seeded by a known-answer row
        // with a scalar numeric truth, `expect` MUST state a single unambiguous planted numeric
        // observation that lies strictly on the unsafe side (if `safe` is declared) and outside
        // the row's tolerance. Missing or ambiguous reports are rejected rather than bypassed.
        // Rows with prose truths are checked dynamically by running the control.
        if let Some(ka) = known_answers
            && c.seed.starts_with("KA-")
            && let Some(row) = ka.get(&c.seed)
            && let Err(finding) = check_control_against_scalar_row(c, row)
        {
            findings.push(finding);
        }

        // Rule 6: seed form closed.
        if !is_valid_seed_form(&c.seed, c.permanent) {
            findings.push(ControlFinding {
                record: c.id.clone(),
                reason: ControlReason::UnknownSeedForm,
                detail: format!(
                    "unrecognized seed form `{}` (permanent={})",
                    c.seed, c.permanent
                ),
            });
        }
    }

    findings.sort();
    findings.dedup();
    findings
}

/// Run the v0 `GATE-GAUNT-01` registry check (BD-025 + Review Note 8 due filter).
///
/// Output is strictly deterministic (class D0) and invariant to the row ordering
/// of `[[gate]]` in `registries/gates.toml`.
#[must_use]
pub fn check_registry(gates: &GateRegistry, controls: &Controls) -> RegistryCheckReport {
    let mut gates_by_id: BTreeMap<&str, &GateRow> = BTreeMap::new();
    for g in gates.all() {
        gates_by_id.insert(g.id.as_str(), g);
    }

    let mut controls_by_id: BTreeMap<&str, &Control> = BTreeMap::new();
    for c in controls.all() {
        controls_by_id.insert(c.id.as_str(), c);
    }

    let mut findings = Vec::new();
    let mut not_eligible = Vec::new();
    let mut obligations = Vec::new();

    for (gate_id, gate) in &gates_by_id {
        // Bidirectional link integrity (gate -> control) for every gate regardless of status.
        for cid in &gate.controls {
            match controls_by_id.get(cid.as_str()) {
                None => findings.push(ControlFinding {
                    record: (*gate_id).to_owned(),
                    reason: ControlReason::DanglingControl,
                    detail: format!("gate `{gate_id}` lists missing control `{cid}`"),
                }),
                Some(ctrl) => {
                    if !ctrl.gate.iter().any(|g| g == *gate_id) {
                        findings.push(ControlFinding {
                            record: (*gate_id).to_owned(),
                            reason: ControlReason::OneWayLink,
                            detail: format!(
                                "gate `{gate_id}` lists `{cid}`, but `{cid}` does not list `{gate_id}`"
                            ),
                        });
                    }
                }
            }
        }

        // Per-part evaluation with N38b-04 / Review Note 8 milestone `due` filter.
        for part in gate.effective_parts() {
            let part_m = parse_milestone_num(&part.milestone);
            let mut due_runnable: Vec<&Control> = Vec::new();
            let mut due_obligation: Vec<&Control> = Vec::new();
            let mut deferred_count = 0usize;

            for cid in &gate.controls {
                let Some(&ctrl) = controls_by_id.get(cid.as_str()) else {
                    continue;
                };
                if is_control_deferred_for_part(ctrl, part_m) {
                    deferred_count += 1;
                    continue;
                }
                match ctrl.state {
                    ControlState::Runnable => due_runnable.push(ctrl),
                    ControlState::Obligation => {
                        due_obligation.push(ctrl);
                        obligations.push(ObligationNote {
                            gate_id: (*gate_id).to_owned(),
                            milestone: part.milestone.clone(),
                            control_id: ctrl.id.clone(),
                        });
                    }
                }
            }

            let claim_block = claim_reading_block(part.detail.as_deref());
            match part.status {
                GatePartStatus::NotRun => {
                    if due_runnable.is_empty() {
                        let reason = if gate.controls.is_empty() {
                            "no listed controls".to_owned()
                        } else if deferred_count > 0 && due_obligation.is_empty() {
                            format!(
                                "all {deferred_count} listed control(s) due after {}",
                                part.milestone
                            )
                        } else {
                            "only obligation controls due at this milestone".to_owned()
                        };
                        not_eligible.push(NotEligiblePart {
                            gate_id: (*gate_id).to_owned(),
                            milestone: part.milestone.clone(),
                            reason,
                        });
                    }
                }
                GatePartStatus::Pass => {
                    if due_runnable.is_empty() {
                        let reason_detail = if gate.controls.is_empty() {
                            format!(
                                "gate `{gate_id}` ({}) has status `pass` with empty `controls`",
                                part.milestone
                            )
                        } else if !due_obligation.is_empty() {
                            format!(
                                "gate `{gate_id}` ({}) has status `pass` with only `obligation` controls and no due `runnable` control",
                                part.milestone
                            )
                        } else {
                            format!(
                                "gate `{gate_id}` ({}) has status `pass` with no control due at or before {}",
                                part.milestone, part.milestone
                            )
                        };
                        findings.push(ControlFinding {
                            record: (*gate_id).to_owned(),
                            reason: ControlReason::NoControl,
                            detail: reason_detail,
                        });
                    } else {
                        for ctrl in &due_runnable {
                            if let Err(msg) = check_control_caught_for_part(ctrl, &part) {
                                findings.push(ControlFinding {
                                    record: (*gate_id).to_owned(),
                                    reason: ControlReason::UncaughtControl,
                                    detail: format!(
                                        "gate `{gate_id}` ({}) control `{}`: {msg}",
                                        part.milestone, ctrl.id
                                    ),
                                });
                            }
                        }
                    }
                }
                GatePartStatus::Blocked
                    if due_runnable.is_empty()
                        && due_obligation.is_empty()
                        && claim_block.is_some() =>
                {
                    // N40-10's fail-closed state for an unconfirmed claim reading: nothing was
                    // measured and the part cannot pass, so, like `not-run` under BD-025, it is listed
                    // as not eligible instead of failing the structural half of INV-GAUNT-02.
                    let bead = claim_block.unwrap_or("");
                    not_eligible.push(NotEligiblePart {
                        gate_id: (*gate_id).to_owned(),
                        milestone: part.milestone.clone(),
                        reason: format!("blocked: claim reading pending ({bead})"),
                    });
                }
                _ => {
                    // Non-not-run statuses (fail, killed, blocked, no-claim, superseded):
                    // structural half of INV-GAUNT-02 with due filter.
                    if due_runnable.is_empty() && due_obligation.is_empty() {
                        findings.push(ControlFinding {
                            record: (*gate_id).to_owned(),
                            reason: ControlReason::NoControl,
                            detail: format!(
                                "gate `{gate_id}` ({}) has status `{}` without a due control",
                                part.milestone,
                                part.status.as_str()
                            ),
                        });
                    }
                }
            }
        }
    }

    // Bidirectional link integrity (control -> gate) for controls pointing at existing gates.
    for ctrl in controls.all() {
        for gid in &ctrl.gate {
            if let Some(gate) = gates_by_id.get(gid.as_str())
                && !gate.controls.iter().any(|c| c == &ctrl.id)
            {
                findings.push(ControlFinding {
                    record: gate.id.clone(),
                    reason: ControlReason::OneWayLink,
                    detail: format!(
                        "control `{}` lists gate `{}`, but `{}` does not list `{}`",
                        ctrl.id, gate.id, gate.id, ctrl.id
                    ),
                });
            }
        }
    }

    findings.sort();
    findings.dedup();
    not_eligible.sort();
    not_eligible.dedup();
    obligations.sort();
    obligations.dedup();

    RegistryCheckReport {
        gates_checked: gates_by_id.len(),
        controls_loaded: controls.all().len(),
        findings,
        not_eligible,
        obligations,
    }
}

fn is_control_deferred_for_part(ctrl: &Control, part_milestone: Option<u32>) -> bool {
    let (Some(pm), Some(due_str)) = (part_milestone, ctrl.due.as_deref()) else {
        return false;
    };
    parse_milestone_num(due_str).is_some_and(|dm| dm > pm)
}

fn check_control_caught_for_part(
    ctrl: &Control,
    part: &crate::gates_v0::GatePart,
) -> Result<(), String> {
    let Some(ls) = &ctrl.last_seen else {
        return Err("missing `last_seen` record".to_owned());
    };
    if !ls.caught {
        return Err("`last_seen.caught` is false".to_owned());
    }
    if ls.session.trim().is_empty() || ls.date.trim().is_empty() {
        return Err("`last_seen` has empty `session` or `date`".to_owned());
    }
    if !part.recorded.session.trim().is_empty() && ls.session != part.recorded.session {
        return Err(format!(
            "`last_seen.session` `{}` does not match gate part recorded session `{}`",
            ls.session, part.recorded.session
        ));
    }
    Ok(())
}

/// Canonical TOML serializer for one `[[control]]` record (used by `control_roundtrip`).
#[must_use]
pub fn serialize_control(c: &Control) -> String {
    let mut out = String::new();
    out.push_str("[[control]]\n");
    push_str_kv(&mut out, "id", &c.id);
    push_str_kv(&mut out, "seed", &c.seed);
    out.push_str("gate = [");
    for (i, g) in c.gate.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        push_escaped_str(&mut out, g);
    }
    out.push_str("]\n");
    push_str_kv(&mut out, "kind", kind_str(c.kind));
    push_str_kv(&mut out, "target", &c.target);
    push_str_kv(&mut out, "defect", &c.defect);
    push_str_kv(&mut out, "expect", &c.expect);
    if let Some(ls) = &c.last_seen {
        out.push_str("last_seen = { caught = ");
        out.push_str(if ls.caught { "true" } else { "false" });
        out.push_str(", session = ");
        push_escaped_str(&mut out, &ls.session);
        out.push_str(", date = ");
        push_escaped_str(&mut out, &ls.date);
        out.push_str(" }\n");
    }
    if let Some(f) = &c.feature {
        push_str_kv(&mut out, "feature", f);
    }
    if let Some(fx) = &c.fixture {
        push_str_kv(&mut out, "fixture", fx);
    }
    if let Some(d) = &c.due {
        push_str_kv(&mut out, "due", d);
    }
    if c.permanent {
        out.push_str("permanent = true\n");
    }
    if c.state == ControlState::Obligation {
        push_str_kv(&mut out, "state", "obligation");
    }
    if let Some(rc) = &c.removed_check {
        push_str_kv(&mut out, "removed_check", rc);
    }
    if let Some(reg) = c.registered {
        out.push_str(if reg {
            "registered = true\n"
        } else {
            "registered = false\n"
        });
    }
    out
}

/// Canonical TOML serializer for an entire `controls.toml` document.
#[must_use]
pub fn serialize_controls_file(controls: &[Control]) -> String {
    let mut out = format!("schema = \"{CONTROLS_SCHEMA}\"\n");
    for c in controls {
        out.push('\n');
        out.push_str(&serialize_control(c));
    }
    out
}

#[must_use]
pub const fn kind_str(kind: ControlKind) -> &'static str {
    match kind {
        ControlKind::Mutation => "mutation",
        ControlKind::PlantedInput => "planted-input",
        ControlKind::PlantedDesign => "planted-design",
        ControlKind::PlantedWorld => "planted-world",
        ControlKind::Aa => "a-a",
    }
}

fn push_str_kv(out: &mut String, key: &str, val: &str) {
    out.push_str(key);
    out.push_str(" = ");
    push_escaped_str(out, val);
    out.push('\n');
}

fn push_escaped_str(out: &mut String, val: &str) {
    out.push('"');
    for ch in val.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The bead named by an N40-10 claim-reading block (`detail = "claim-reading: <bead>"`), if any.
fn claim_reading_block(detail: Option<&str>) -> Option<&str> {
    let bead = detail?.trim().strip_prefix("claim-reading:")?.trim();
    (!bead.is_empty()).then_some(bead)
}

fn expect_states_observable(expect: &str) -> bool {
    if expect.bytes().any(|b| b.is_ascii_digit()) || expect.contains("FROB-REF-") {
        return true;
    }
    let lower = expect.to_ascii_lowercase();
    const OBSERVABLE_TOKENS: &[&str] = &[
        "fail",
        "refus",
        "reject",
        "catch",
        "caught",
        "error",
        "panic",
        "non-zero",
        "nonzero",
        "exit",
        "abort",
        "exceed",
        "mismatch",
        "diverg",
        "report",
        "no-control",
        "dangling-control",
        "one-way-link",
        "uncaught-control",
        "boundary-not-control",
        "unknown-target",
        "invalid",
        "missing",
        "violation",
        "drift",
        "stale",
        "obligation",
        "not-eligible",
        "false",
        "true",
    ];
    OBSERVABLE_TOKENS.iter().any(|tok| lower.contains(tok))
}

fn defect_restates_boundary_refusal(defect: &str) -> bool {
    let lower = defect.to_ascii_lowercase();
    const PHRASES: &[&str] = &[
        "is refused",
        "refused at",
        "refuses at",
        "is rejected",
        "rejected at",
        "rejects at",
        "refusal at the limit",
    ];
    PHRASES.iter().any(|p| lower.contains(p))
}

fn expect_is_product_boundary_refusal(expect: &str) -> bool {
    if expect.contains("FROB-REF-") {
        return true;
    }
    let lower = expect.to_ascii_lowercase();
    lower.contains("request is refused")
        || lower.contains("refused at the limit")
        || lower.contains("returns product refusal")
}

/// Detects a bare or direct boundary-refusal expectation (`N38b-28` Rule 1) on any control
/// kind when `removed_check` is omitted — e.g. `expect = "FROB-REF-307"` or `"A 4 mm film of
/// water is refused with FROB-REF-307"` — while still allowing genuine mutation controls whose
/// `expect` states that a defect causes unsound acceptance where a `FROB-REF-nnn` refusal was
/// required (such as `NC-0430` and `CX-106`'s `"expected Reject(kind.unknown, FROB-REF-823), got Accept"`).
fn expect_is_bare_or_direct_boundary_refusal(expect: &str) -> bool {
    let trimmed = expect.trim().trim_matches('`').trim();
    if is_bare_ref_code(trimmed) {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    const DEFECT_CUES: &[&str] = &[
        "accepted where",
        "admitted where",
        "fail to refuse",
        "fails to refuse",
        "fail to reject",
        "fails to reject",
        "fail to raise",
        "fails to raise",
        "fail to fire",
        "fails to fire",
        "not refused",
        "bypasses",
        "without refusal",
        "instead of",
        "fails:",
        "must fail",
        "failed",
        "got accept",
    ];
    if trimmed.contains("FROB-REF-") {
        return !DEFECT_CUES.iter().any(|cue| lower.contains(cue));
    }
    const DIRECT_BOUNDARY: &[&str] = &[
        "refused at the limit",
        "refused or sub-cycled",
        "witness is rejected",
        "refuses localization",
        "request is refused",
    ];
    DIRECT_BOUNDARY.iter().any(|p| lower.contains(p))
        && !DEFECT_CUES.iter().any(|cue| lower.contains(cue))
}

fn is_bare_ref_code(s: &str) -> bool {
    s.strip_prefix("FROB-REF-")
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

/// Result of checking a planted numeric control value against a known-answer row (`N38b-28` Rule 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule3Gap {
    pub record: String,
    pub row_id: String,
    pub planted: String,
    pub truth: String,
    pub gap_exact: String,
    pub gap_decimal: String,
    pub tolerance: String,
}

impl fmt::Display for Rule3Gap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} ({}): planted {} vs truth {} (gap {} ≈ {}, outside {})",
            self.record,
            self.row_id,
            self.planted,
            self.truth,
            self.gap_exact,
            self.gap_decimal,
            self.tolerance
        )
    }
}

/// Parse an integer (optionally comma-grouped thousands like `29,957`), decimal (`7.70`),
/// scientific notation (`1e-4`), or exact fraction (`100/13`) into a canonical [`Rational`].
#[must_use]
pub fn parse_exact_rational(raw: &str) -> Option<Rational> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some((num_s, den_s)) = s.split_once('/') {
        if den_s.contains('/') {
            return None;
        }
        let a = parse_decimal_or_int_rational(num_s.trim())?;
        let b = parse_decimal_or_int_rational(den_s.trim())?;
        if b.is_zero() {
            return None;
        }
        return a.div(&b).ok();
    }
    parse_decimal_or_int_rational(s)
}

fn strip_thousands_commas(s: &str) -> Option<String> {
    if !s.contains(',') {
        return Some(s.to_owned());
    }
    let parts: Vec<&str> = s.split(',').collect();
    if parts.len() < 2 {
        return None;
    }
    if parts[0].is_empty() || parts[0].len() > 3 || !parts[0].bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    for p in &parts[1..] {
        if p.len() != 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    Some(parts.concat())
}

fn parse_decimal_or_int_rational(s: &str) -> Option<Rational> {
    let (neg, rest) = if let Some(r) = s.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (false, r)
    } else {
        (false, s)
    };
    if rest.is_empty() {
        return None;
    }
    let (mant, exp10): (&str, i32) = match rest.find(['e', 'E']) {
        Some(idx) => {
            let exp_s = &rest[idx + 1..];
            let exp = exp_s.parse::<i32>().ok()?;
            (&rest[..idx], exp)
        }
        None => (rest, 0),
    };
    let (int_part, frac_part) = match mant.split_once('.') {
        Some((a, b)) => {
            if b.contains('.') || b.contains(',') || !b.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            (a, b)
        }
        None => (mant, ""),
    };
    let clean_int = if int_part.is_empty() {
        if frac_part.is_empty() {
            return None;
        }
        String::new()
    } else {
        strip_thousands_commas(int_part)?
    };
    if !clean_int.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let digits = format!("{clean_int}{frac_part}");
    if digits.is_empty() {
        return None;
    }
    let trimmed_digits = digits.trim_start_matches('0');
    if trimmed_digits.is_empty() {
        return Some(Rational::zero());
    }
    let mag = BigInt::parse_strict(trimmed_digits).ok()?;
    let signed_mag = if neg { mag.negate() } else { mag };
    let net_exp = exp10.checked_sub(i32::try_from(frac_part.len()).ok()?)?;
    if net_exp >= 0 {
        let pow = BigInt::from_i64(10)
            .pow_u32(u32::try_from(net_exp).ok()?)
            .ok()?;
        let num = signed_mag.mul(&pow).ok()?;
        Rational::new(num, BigInt::one()).ok()
    } else {
        let pow = BigInt::from_i64(10)
            .pow_u32(u32::try_from(-net_exp).ok()?)
            .ok()?;
        Rational::new(signed_mag, pow).ok()
    }
}

/// Format a non-negative [`Rational`] to `places` decimal places using pure integer arithmetic (D0).
#[must_use]
pub fn format_rational_decimal(r: &Rational, places: u32) -> String {
    let neg = r.is_negative();
    let abs_r = r.abs();
    let Ok(scale) = BigInt::from_i64(10).pow_u32(places) else {
        return r.to_slash_string();
    };
    let Ok(scaled_num) = abs_r.num().mul(&scale) else {
        return r.to_slash_string();
    };
    let Ok((q, rem)) = scaled_num.div_rem_trunc(abs_r.den()) else {
        return r.to_slash_string();
    };
    let Ok(two_rem) = rem.mul(&BigInt::from_i64(2)) else {
        return r.to_slash_string();
    };
    let rounded = if two_rem >= *abs_r.den() {
        q.add(&BigInt::one()).unwrap_or(q)
    } else {
        q
    };
    let digits = rounded.to_decimal_string();
    let p = places as usize;
    let sign = if neg && !rounded.is_zero() { "-" } else { "" };
    if p == 0 {
        return format!("{sign}{digits}");
    }
    if digits.len() <= p {
        let zeros = "0".repeat(p - digits.len());
        format!("{sign}0.{zeros}{digits}")
    } else {
        let split = digits.len() - p;
        format!("{sign}{}.{}", &digits[..split], &digits[split..])
    }
}

/// Extract a scalar exact rational from a known-answer row's `truth.value`, if numeric.
#[must_use]
pub fn row_truth_rational(row: &Row) -> Option<(String, Rational)> {
    match &row.truth.value {
        Value::Int(n) => Some((n.to_string(), Rational::from_i64(*n))),
        Value::Str(s) => parse_exact_rational(s).map(|r| (s.trim().to_owned(), r)),
        _ => None,
    }
}

/// Result of extracting the planted numeric observation from a control's `expect` string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlantedNumericObservation {
    /// Exactly one unambiguous planted numeric value was extracted.
    Single(String),
    /// No planted numeric value could be extracted from `expect`.
    Missing,
    /// Multiple distinct numeric candidates appeared in the planted-value clause.
    Ambiguous(Vec<String>),
}

/// Extract the planted numeric observation from a control's `expect` string, handling both bare
/// numeric values and punctuated reported-value cues (`reports:`, `reports =`, `reports ->`,
/// `gives:`, `returns:`, `yields:`, `computes:`, `planted:`, `value:`, `->`, `→`, etc.).
///
/// Multiple distinct numeric values in the planted-value clause return
/// [`PlantedNumericObservation::Ambiguous`] instead of silently picking one.
#[must_use]
pub fn parse_planted_numeric_observation(expect: &str) -> PlantedNumericObservation {
    let trimmed = expect.trim();
    if trimmed.is_empty() {
        return PlantedNumericObservation::Missing;
    }
    if let Some(tok) = clean_numeric_token(trimmed) {
        return PlantedNumericObservation::Single(tok);
    }

    // 1. Explicit report cues anywhere in `expect` ALWAYS take precedence over unrelated
    //    context numbers (e.g. "at sample 1 where 100/13 is true, reports: 7.70").
    //    Truth-qualified noun/arrow cues ("expected value:", "truth ->") are excluded so
    //    reference values are never confused with planted reports.
    let mut candidates: Vec<(String, Rational)> = Vec::new();
    collect_cue_candidates(trimmed, &mut candidates);
    if !candidates.is_empty() {
        return classify_candidates(candidates);
    }

    // 2. Without any explicit report cue, only accept a cue-less leading numeric observation
    //    before the first comparator (e.g. "7.70 instead of 100/13" or "x=7.70 vs 100/13"),
    //    never an arbitrary embedded context number like "at sample 1 where 100/13 is true".
    let (lhs, _rhs) = split_before_comparator(trimmed);
    let lhs_trimmed = lhs.trim();
    if let Some(first_tok) = lhs_trimmed.split_whitespace().next()
        && extract_token_numeric(first_tok).is_some()
    {
        collect_clause_candidates(lhs_trimmed, &mut candidates);
        if !candidates.is_empty() {
            return classify_candidates(candidates);
        }
    }

    PlantedNumericObservation::Missing
}

/// Extract a single unambiguous planted numeric observable from a control's `expect` string.
/// Returns `None` when no planted numeric observation is found or when multiple distinct values
/// appear ambiguously.
#[must_use]
pub fn extract_planted_numeric_from_expect(expect: &str) -> Option<String> {
    match parse_planted_numeric_observation(expect) {
        PlantedNumericObservation::Single(tok) => Some(tok),
        PlantedNumericObservation::Missing | PlantedNumericObservation::Ambiguous(_) => None,
    }
}

fn classify_candidates(mut candidates: Vec<(String, Rational)>) -> PlantedNumericObservation {
    match candidates.len() {
        0 => PlantedNumericObservation::Missing,
        1 => PlantedNumericObservation::Single(candidates.remove(0).0),
        _ => PlantedNumericObservation::Ambiguous(candidates.into_iter().map(|(s, _)| s).collect()),
    }
}

fn push_unique_candidate(out: &mut Vec<(String, Rational)>, tok: String) {
    if let Some(rat) = parse_exact_rational(&tok)
        && !out.iter().any(|(_, existing)| *existing == rat)
    {
        out.push((tok, rat));
    }
}

fn is_comparator_keyword(raw_tok: &str) -> bool {
    let norm = raw_tok
        .trim_matches(['(', ')', '[', ']', '{', '}', ',', ';', ':', '"', '\'', '`'])
        .to_ascii_lowercase();
    matches!(
        norm.as_str(),
        "where"
            | "against"
            | "vs"
            | "vs."
            | "versus"
            | "instead"
            | "compared"
            | "true"
            | "truth"
            | "required"
            | "expected"
            | "when"
            | "while"
            | "than"
            | "!="
            | "=="
            | "<"
            | ">"
            | "<="
            | ">="
    )
}

fn split_before_comparator(text: &str) -> (&str, &str) {
    let mut in_tok = false;
    let mut tok_start = 0usize;
    for (idx, ch) in text.char_indices() {
        if ch.is_whitespace() {
            if in_tok {
                if is_comparator_keyword(&text[tok_start..idx]) {
                    return (&text[..tok_start], &text[tok_start..]);
                }
                in_tok = false;
            }
        } else if !in_tok {
            tok_start = idx;
            in_tok = true;
        }
    }
    if in_tok && is_comparator_keyword(&text[tok_start..]) {
        return (&text[..tok_start], &text[tok_start..]);
    }
    (text, "")
}

fn extract_token_numeric(raw_tok: &str) -> Option<String> {
    if let Some(tok) = clean_numeric_token(raw_tok) {
        return Some(tok);
    }
    let (_, rhs) = raw_tok
        .split_once('=')
        .or_else(|| raw_tok.split_once(':'))
        .filter(|(lhs, rhs)| {
            !lhs.is_empty()
                && !rhs.is_empty()
                && lhs
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        })?;
    clean_numeric_token(rhs)
}

fn collect_clause_candidates(slice: &str, out: &mut Vec<(String, Rational)>) {
    for raw_tok in slice.split_whitespace() {
        if is_comparator_keyword(raw_tok) {
            break;
        }
        if let Some(tok) = extract_token_numeric(raw_tok) {
            push_unique_candidate(out, tok);
        }
        if raw_tok.ends_with(';') || raw_tok.ends_with('.') {
            break;
        }
    }
}

fn preceded_by_truth_qualifier(prefix: &str) -> bool {
    let before = prefix.trim_end_matches([' ', '\t']);
    if before.is_empty() || before.ends_with([',', ';', '.', '(', ')', '[', ']', ':']) {
        return false;
    }
    let word = before
        .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        word.as_str(),
        "true" | "truth" | "expected" | "required" | "exact" | "reference" | "correct"
    )
}

fn collect_cue_candidates(slice: &str, out: &mut Vec<(String, Rational)>) {
    const REPORT_VERB_CUES: &[&str] = &[
        "reports",
        "report",
        "gives",
        "returns",
        "yields",
        "computes",
        "planted",
        "outputs",
        "produces",
        "predicts",
        "prints",
        "emits",
        "reads",
        "measures",
        "estimates",
        "observed",
    ];
    const NOUN_CUES: &[&str] = &["value", "result"];

    let lower = slice.to_ascii_lowercase();
    let mut pos = 0usize;
    let mut prev_char: Option<char> = None;

    while pos < slice.len() {
        let rest_slice = &slice[pos..];
        let rest_lower = &lower[pos..];

        // Standalone arrow cue (`->` or `→`), skipped when immediately qualified as a truth target
        // (e.g. `truth -> 100/13`).
        let arrow_len = if rest_slice.starts_with("->") {
            Some(2)
        } else if rest_slice.starts_with('→') {
            Some('→'.len_utf8())
        } else {
            None
        };
        if let Some(alen) = arrow_len {
            let after_arrow = consume_cue_separators(&slice[pos + alen..]);
            if !preceded_by_truth_qualifier(&slice[..pos]) {
                collect_clause_candidates(after_arrow, out);
            }
            let consumed = slice.len() - after_arrow.len();
            prev_char = slice[..consumed].chars().next_back();
            pos = consumed;
            continue;
        }

        // Word-boundary cue followed by at least one separator (`whitespace`, `:`, `=`, `->`, `→`).
        let at_word_start = prev_char.is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
        if at_word_start {
            let matched = REPORT_VERB_CUES
                .iter()
                .find(|c| rest_lower.starts_with(*c))
                .map(|c| (*c, false))
                .or_else(|| {
                    NOUN_CUES
                        .iter()
                        .find(|c| rest_lower.starts_with(*c))
                        .map(|c| (*c, true))
                });
            if let Some((cue, is_noun)) = matched {
                let after_word = &slice[pos + cue.len()..];
                let after_sep = consume_cue_separators(after_word);
                if after_sep.len() < after_word.len() {
                    if !is_noun || !preceded_by_truth_qualifier(&slice[..pos]) {
                        collect_clause_candidates(after_sep, out);
                    }
                    let consumed = slice.len() - after_sep.len();
                    prev_char = slice[..consumed].chars().next_back();
                    pos = consumed;
                    continue;
                }
            }
        }

        let Some(ch) = rest_slice.chars().next() else {
            break;
        };
        prev_char = Some(ch);
        pos += ch.len_utf8();
    }
}

fn consume_cue_separators(mut rest: &str) -> &str {
    loop {
        if let Some(r) = rest.strip_prefix("->") {
            rest = r;
        } else if let Some(r) = rest.strip_prefix('→') {
            rest = r;
        } else if let Some(ch) = rest.chars().next()
            && (ch.is_whitespace() || matches!(ch, ':' | '=' | '—' | '–'))
        {
            rest = &rest[ch.len_utf8()..];
        } else {
            break;
        }
    }
    rest
}

fn clean_numeric_token(raw: &str) -> Option<String> {
    let stripped = raw
        .trim()
        .trim_matches(['(', ')', '[', ']', '"', '\'', '`'])
        .trim_end_matches(['.', ';', ':', ',', 'x', '×', 'X']);
    if stripped.is_empty() || !stripped.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    parse_exact_rational(stripped).map(|_| stripped.to_owned())
}

/// Enforce `N38b-28` Rule 3 (`cannot-fail`) for a control seeded by a known-answer row.
///
/// When `row` has a scalar numeric truth (`row_truth_rational(row).is_some()`), `control.expect`
/// MUST provide a single unambiguous planted numeric observation that lies outside `row.tolerance`
/// and strictly on the unsafe side when `row.safe` is declared. Missing or ambiguous planted
/// reports are rejected with [`ControlReason::CannotFail`] instead of bypassed.
/// Returns `Ok(None)` when `row` has a non-scalar prose truth.
pub fn check_control_against_scalar_row(
    control: &Control,
    row: &Row,
) -> Result<Option<Rule3Gap>, ControlFinding> {
    let Some((truth_str, _)) = row_truth_rational(row) else {
        return Ok(None);
    };
    let row_id = if !row.id.is_empty() {
        row.id.as_str()
    } else {
        row.slug.as_str()
    };
    match parse_planted_numeric_observation(&control.expect) {
        PlantedNumericObservation::Single(planted) => {
            check_planted_value_against_row(&control.id, &planted, row).map(Some)
        }
        PlantedNumericObservation::Missing => Err(ControlFinding {
            record: control.id.clone(),
            reason: ControlReason::CannotFail,
            detail: format!(
                "reason=cannot-fail control `{}` on scalar row `{row_id}` (truth {truth_str}) must state an explicit planted numeric observation in `expect`",
                control.id
            ),
        }),
        PlantedNumericObservation::Ambiguous(candidates) => Err(ControlFinding {
            record: control.id.clone(),
            reason: ControlReason::CannotFail,
            detail: format!(
                "reason=cannot-fail control `{}` on scalar row `{row_id}` (truth {truth_str}) has ambiguous planted numeric observations [{}] in `expect`",
                control.id,
                candidates.join(", ")
            ),
        }),
    }
}

/// Enforce `N38b-28` Rule 3 (`cannot-fail`) for a planted value against a known-answer row:
/// - If `row.safe` is declared (`higher` or `lower`), the planted value MUST lie strictly on the
///   unsafe side; otherwise rejected with `ControlReason::CannotFail` printing both numbers.
/// - The planted value MUST differ from the row's truth by strictly more than `row.tolerance`;
///   otherwise rejected with `ControlReason::CannotFail` printing both numbers.
pub fn check_planted_value_against_row(
    record_id: &str,
    planted: &str,
    row: &Row,
) -> Result<Rule3Gap, ControlFinding> {
    let row_id = if !row.id.is_empty() {
        row.id.as_str()
    } else {
        row.slug.as_str()
    };
    let Some(planted_rat) = parse_exact_rational(planted) else {
        return Err(ControlFinding {
            record: record_id.to_owned(),
            reason: ControlReason::CannotFail,
            detail: format!(
                "reason=cannot-fail planted value `{planted}` on `{row_id}` is not a valid exact number"
            ),
        });
    };
    let Some((truth_str, truth_rat)) = row_truth_rational(row) else {
        return Err(ControlFinding {
            record: record_id.to_owned(),
            reason: ControlReason::CannotFail,
            detail: format!(
                "reason=cannot-fail row `{row_id}` truth `{:?}` is not a scalar number for planted value `{planted}`",
                row.truth.value
            ),
        });
    };

    // 1. Safe-direction check (`safe = "higher"` / `safe = "lower"`, N38b-28 & N38b-57).
    if let Some(safe_dir) = row.safe {
        match safe_dir {
            Safe::Higher if planted_rat >= truth_rat => {
                return Err(ControlFinding {
                    record: record_id.to_owned(),
                    reason: ControlReason::CannotFail,
                    detail: format!(
                        "reason=cannot-fail planted value {planted} is on the safe side (safe=higher) of truth {truth_str} ({planted} >= {truth_str} on {row_id})"
                    ),
                });
            }
            Safe::Lower if planted_rat <= truth_rat => {
                return Err(ControlFinding {
                    record: record_id.to_owned(),
                    reason: ControlReason::CannotFail,
                    detail: format!(
                        "reason=cannot-fail planted value {planted} is on the safe side (safe=lower) of truth {truth_str} ({planted} <= {truth_str} on {row_id})"
                    ),
                });
            }
            _ => {}
        }
    }

    // 2. Tolerance check: |planted - truth| must strictly exceed the row's tolerance.
    let gap = planted_rat
        .sub(&truth_rat)
        .map_err(|e| ControlFinding {
            record: record_id.to_owned(),
            reason: ControlReason::CannotFail,
            detail: format!(
                "reason=cannot-fail exact arithmetic overflow comparing {planted} against {truth_str}: {e}"
            ),
        })?
        .abs();

    let tol_bound: Rational = match &row.tolerance {
        Tolerance::Exact | Tolerance::Gate(_) | Tolerance::ToSet => Rational::zero(),
        Tolerance::Abs(q) => parse_exact_rational(q)
            .ok_or_else(|| ControlFinding {
                record: record_id.to_owned(),
                reason: ControlReason::CannotFail,
                detail: format!("reason=cannot-fail invalid abs tolerance `{q}` on `{row_id}`"),
            })?
            .abs(),
        Tolerance::Rel(q) => {
            let rel = parse_exact_rational(q)
                .ok_or_else(|| ControlFinding {
                    record: record_id.to_owned(),
                    reason: ControlReason::CannotFail,
                    detail: format!("reason=cannot-fail invalid rel tolerance `{q}` on `{row_id}`"),
                })?
                .abs();
            rel.mul(&truth_rat.abs()).map_err(|e| ControlFinding {
                record: record_id.to_owned(),
                reason: ControlReason::CannotFail,
                detail: format!("reason=cannot-fail tolerance overflow on `{row_id}`: {e}"),
            })?
        }
        Tolerance::PrintedDigits(n) => {
            let pow10 = BigInt::from_i64(10)
                .pow_u32(*n)
                .and_then(|p| p.mul(&BigInt::from_i64(2)))
                .map_err(|e| ControlFinding {
                    record: record_id.to_owned(),
                    reason: ControlReason::CannotFail,
                    detail: format!(
                        "reason=cannot-fail printed-digits({n}) overflow on `{row_id}`: {e}"
                    ),
                })?;
            Rational::new(BigInt::one(), pow10).map_err(|e| ControlFinding {
                record: record_id.to_owned(),
                reason: ControlReason::CannotFail,
                detail: format!("reason=cannot-fail printed-digits({n}) error on `{row_id}`: {e}"),
            })?
        }
    };

    if gap <= tol_bound {
        let gap_dec = format_rational_decimal(&gap, 4);
        let truth_dec = format_rational_decimal(&truth_rat, 4);
        return Err(ControlFinding {
            record: record_id.to_owned(),
            reason: ControlReason::CannotFail,
            detail: format!(
                "reason=cannot-fail planted value {planted} lies within tolerance {} of truth {truth_str} (≈ {truth_dec}, gap {} ≈ {gap_dec} on {row_id})",
                row.tolerance,
                gap.to_slash_string(),
            ),
        });
    }

    Ok(Rule3Gap {
        record: record_id.to_owned(),
        row_id: row_id.to_owned(),
        planted: planted.trim().to_owned(),
        truth: truth_str,
        gap_exact: gap.to_slash_string(),
        gap_decimal: format_rational_decimal(&gap, 4),
        tolerance: row.tolerance.to_string(),
    })
}

/// Check whether a single `Control` passes all `N38b-28` loader rules against `gates`
/// (and optionally its seeded `KnownAnswers` row).
#[must_use]
pub fn control_passes_loader_rule(
    control: &Control,
    gates: &GateRegistry,
    row: Option<&Row>,
    workspace_root: &Path,
) -> bool {
    let single = Controls::parse_str(
        &serialize_controls_file(std::slice::from_ref(control)),
        CONTROLS_PATH,
    );
    let Ok(ctrls) = single else {
        return false;
    };
    let findings = validate(&ctrls, None, gates, workspace_root);
    if !findings.is_empty() {
        return false;
    }
    if let Some(ka_row) = row
        && check_control_against_scalar_row(control, ka_row).is_err()
    {
        return false;
    }
    true
}

/// Refuse counting any known-answer row toward `gate_id` unless at least one registered NC
/// record with `seed = row_id` (or referenced in `row.control.nc`) exists in `controls`,
/// passes the loader's rule, and names `gate_id` (`N38b-28` Acceptance Criterion 5).
pub fn check_gate_row_has_registered_control(
    gate_id: &str,
    row: &Row,
    controls: &Controls,
    gates: &GateRegistry,
    workspace_root: &Path,
) -> Result<Vec<String>, String> {
    let row_id = if !row.id.is_empty() {
        row.id.as_str()
    } else {
        row.slug.as_str()
    };
    let matching: Vec<String> = controls
        .all()
        .iter()
        .filter(|c| {
            (c.seed == row_id || row.control.nc.iter().any(|id| id == &c.id))
                && c.gate.iter().any(|g| g == gate_id)
                && control_passes_loader_rule(c, gates, Some(row), workspace_root)
        })
        .map(|c| c.id.clone())
        .collect();
    if matching.is_empty() {
        Err(format!(
            "reason=not-eligible row `{row_id}` has no registered control for gate `{gate_id}`"
        ))
    } else {
        Ok(matching)
    }
}

fn verify_crate_declares_feature(
    workspace_root: &Path,
    target: &str,
    feature: &str,
) -> Result<(), String> {
    let (crate_name, feat_name) = if let Some((c, f)) = feature.split_once('/') {
        (c.trim().replace('_', "-"), f.trim().to_owned())
    } else {
        let inferred = target
            .split("::")
            .next()
            .unwrap_or("")
            .trim()
            .replace('_', "-");
        (inferred, feature.trim().to_owned())
    };
    if crate_name.is_empty() || feat_name.is_empty() {
        return Err(format!(
            "cannot resolve target crate for mutation feature `{feature}` (target `{target}`)"
        ));
    }

    let manifest_path = find_crate_manifest(workspace_root, &crate_name).ok_or_else(|| {
        format!("target crate `{crate_name}` manifest not found for mutation feature `{feat_name}`")
    })?;
    let content = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("failed to read `{}`: {e}", manifest_path.display()))?;
    let features = parse_manifest_feature_names(&content);
    if features.contains(&feat_name) {
        Ok(())
    } else {
        Err(format!(
            "mutation feature `{feat_name}` is not declared under [features] in `{}`",
            manifest_path.display()
        ))
    }
}

fn find_crate_manifest(workspace_root: &Path, crate_name: &str) -> Option<std::path::PathBuf> {
    let direct = workspace_root
        .join("crates")
        .join(crate_name)
        .join("Cargo.toml");
    if direct.is_file() {
        return Some(direct);
    }
    let crates_dir = workspace_root.join("crates");
    let rd = fs::read_dir(crates_dir).ok()?;
    let mut dirs: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    dirs.sort();
    for dir in dirs {
        let m = dir.join("Cargo.toml");
        if !m.is_file() {
            continue;
        }
        if let Ok(txt) = fs::read_to_string(&m)
            && parse_manifest_package_name(&txt).as_deref() == Some(crate_name)
        {
            return Some(m);
        }
    }
    None
}

fn parse_manifest_package_name(content: &str) -> Option<String> {
    let mut in_pkg = false;
    for raw in content.lines() {
        let line = strip_toml_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_pkg = line == "[package]";
            continue;
        }
        if in_pkg
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == "name"
        {
            return Some(v.trim().trim_matches('"').trim_matches('\'').to_owned());
        }
    }
    None
}

fn parse_manifest_feature_names(content: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut in_features = false;
    for raw in content.lines() {
        let line = strip_toml_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_features = line == "[features]";
            continue;
        }
        if in_features && let Some((k, _)) = line.split_once('=') {
            let key = k.trim().trim_matches('"').trim_matches('\'');
            if !key.is_empty() {
                names.insert(key.to_owned());
            }
        }
    }
    names
}

fn strip_toml_comment(line: &str) -> &str {
    let (mut in_dq, mut in_sq, mut esc) = (false, false, false);
    for (i, b) in line.bytes().enumerate() {
        if esc {
            esc = false;
            continue;
        }
        if in_dq {
            if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_dq = false;
            }
        } else if in_sq {
            if b == b'\'' {
                in_sq = false;
            }
        } else if b == b'"' {
            in_dq = true;
        } else if b == b'\'' {
            in_sq = true;
        } else if b == b'#' {
            return &line[..i];
        }
    }
    line
}

fn verify_fixture_exists_with_header(
    workspace_root: &Path,
    fixture_rel: &str,
) -> Result<(), String> {
    let rel = Path::new(fixture_rel);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(format!(
            "fixture path `{fixture_rel}` must be workspace-relative without `..`"
        ));
    }
    let path = workspace_root.join(rel);
    if !path.is_file() {
        return Err(format!("fixture file `{fixture_rel}` does not exist"));
    }
    let content = fs::read_to_string(&path)
        .map_err(|e| format!("failed to read fixture `{fixture_rel}`: {e}"))?;
    if has_fixture_kind_header(&content) {
        Ok(())
    } else {
        Err(format!(
            "fixture `{fixture_rel}` must begin with a kind header (`synthetic`, `oracle`, or `recorded`)"
        ))
    }
}

fn has_fixture_kind_header(content: &str) -> bool {
    let head = content
        .lines()
        .take(8)
        .collect::<Vec<_>>()
        .join("\n")
        .to_ascii_lowercase();
    if head.contains("\"synthetic\":true") || head.contains("\"synthetic\": true") {
        return true;
    }
    for kind in ["synthetic", "oracle", "recorded"] {
        if head.contains(&format!("# {kind}"))
            || head.contains(&format!("#{kind}"))
            || head.contains(&format!("// {kind}"))
            || head.contains(&format!("kind: {kind}"))
            || head.contains(&format!("kind:{kind}"))
            || head.contains(&format!("kind = \"{kind}\""))
            || head.contains(&format!("fixture: {kind}"))
            || head.contains(&format!("fixture_kind = \"{kind}\""))
            || head.contains(&format!("\"kind\":\"{kind}\""))
            || head.contains(&format!("\"kind\": \"{kind}\""))
            || head.contains(&format!("\"fixture_kind\":\"{kind}\""))
            || head.contains(&format!("\"fixture_kind\": \"{kind}\""))
            || head.contains(&format!("\"origin\":\"{kind}\""))
            || head.contains(&format!("\"origin\": \"{kind}\""))
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_target_detection() {
        assert!(is_placeholder_target("BD-123:cx-262"));
        assert!(is_placeholder_target("N16b-15:plant-a"));
        assert!(is_placeholder_target("CX-301"));
        assert!(!is_placeholder_target("frob-actuate::stage::integrate"));
        assert!(!is_placeholder_target(
            "crates/frob-conformance/tests/registry_check.rs"
        ));
        assert!(!is_placeholder_target(""));
    }

    #[test]
    fn seed_form_unit_cases() {
        for good in [
            "CX-262",
            "KA-501",
            "MR-14",
            "MR-C07",
            "CERT-07",
            "INV-CHRON-14",
            "PO-GAUNT-03",
            "RISK-37",
            "SAFE-X01",
            "GATE-GAUNT-10",
        ] {
            assert!(
                is_valid_seed_form(good, false),
                "expected valid seed `{good}`"
            );
        }
        assert!(is_valid_seed_form("", true));
        assert!(!is_valid_seed_form("", false));
        for bad in [
            "BUG-7",
            "cx-262",
            "MR-X07",
            "INV-bad-1",
            "GATE-10",
            "SAFE-01",
        ] {
            assert!(
                !is_valid_seed_form(bad, false),
                "expected invalid seed `{bad}`"
            );
        }
    }

    #[test]
    fn bare_or_direct_boundary_refusal_distinguishes_unsound_accept() {
        for allowed in [
            "expected Reject(kind.unknown, FROB-REF-823), got Accept",
            "the `.npz` traversal row of GATE-WM-01 fails: the member is accepted where `FROB-REF-513` is required",
            "eval.preanalyze fails to refuse unreachable tie verdict at n = 64 (FROB-REF-532)",
        ] {
            assert!(
                !expect_is_bare_or_direct_boundary_refusal(allowed),
                "genuine unsound-acceptance defect expectation must be allowed: `{allowed}`"
            );
        }

        for rejected in [
            "FROB-REF-307",
            "`FROB-REF-823`",
            "A 4 mm film of water is refused with FROB-REF-307",
            "lemma reject kind.unknown proof.kind FROB-REF-823",
            "expected Accept, got Reject(kind.unknown, FROB-REF-823)",
            "request is refused",
        ] {
            assert!(
                expect_is_bare_or_direct_boundary_refusal(rejected),
                "bare or direct boundary refusal without defect cue must be rejected: `{rejected}`"
            );
        }
    }
}
