#![deny(unsafe_code)]

//! Doctrine D-17 checks: every specialized construction or method experiment claiming an
//! advantage names a non-empty `generic_comparator`, includes it among competing arms at equal
//! resources, and ships `"generic"` on a tie (`N10a-02`, §9 D-17, `KA-033`, `CX-016`).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr printing (rule L-7).

use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::registry::toml::{self, Fields, Value as TomlValue};

use crate::constructions::{ConstructionRegister, ConstructionRow, ConstructionStatus};
use crate::doctrine::{DoctrineFinding, DoctrineReason};
use crate::gates_v0::{GateRegistry, parse_milestone_num};

/// Optional workspace-relative registry for registered method experiments (`FROB_LINT_ROOT` / E2E).
pub const METHOD_EXPERIMENTS_REL: &str = "crates/frob-conformance/registry/method_experiments.toml";

/// Outcome recorded for a registered method experiment (`N10a-02` §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ExperimentOutcome {
    SpecializedWins,
    Tie,
    GenericWins,
    Inconclusive,
}

impl ExperimentOutcome {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "specialized-wins" | "specialized" => Some(Self::SpecializedWins),
            "tie" => Some(Self::Tie),
            "generic-wins" | "generic" => Some(Self::GenericWins),
            "inconclusive" => Some(Self::Inconclusive),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SpecializedWins => "specialized-wins",
            Self::Tie => "tie",
            Self::GenericWins => "generic-wins",
            Self::Inconclusive => "inconclusive",
        }
    }
}

impl fmt::Display for ExperimentOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One competing arm in a registered method experiment (`N10a-02` §5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExperimentArm {
    pub name: String,
    pub is_generic_comparator: bool,
    /// Resource budget allocated to this arm (equal-resources check across competing arms).
    pub budget_units: u64,
}

/// One registered method experiment claiming an advantage for a specialized method (`N10a-02` §5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MethodExperiment {
    pub id: String,
    pub construction: String,
    pub claims_advantage: bool,
    pub generic_comparator: String,
    pub arms: Vec<ExperimentArm>,
    pub outcome: ExperimentOutcome,
    /// What ships (`"generic"` or `"specialized"`).
    pub ships: String,
}

/// Options governing D-17 checks over `constructions.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct D17Options {
    pub current_milestone: u32,
    /// When `true`, require non-empty `generic_comparator` on every active row regardless of
    /// whether its `SPEC-C-nn` contract has landed yet.
    pub strict_comparators: bool,
}

impl Default for D17Options {
    fn default() -> Self {
        Self {
            current_milestone: 0,
            strict_comparators: false,
        }
    }
}

/// Result of checking `constructions.toml` against D-17.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct D17ConstructionsReport {
    pub findings: Vec<DoctrineFinding>,
    /// Active rows whose `SPEC-C-nn` contract is not yet populated and whose gate is not yet due.
    pub pending_comparators: Vec<String>,
}

/// Check construction rows (`C-01`..`C-40`) for non-empty `generic_comparator` (`N10a-02` §5).
///
/// Any active row whose contract has landed (non-empty `contract`), or whose gate is due, or
/// when `opts.strict_comparators` is set, MUST carry a non-empty `generic_comparator`.
#[must_use]
pub fn check_construction_comparators(
    reg: &ConstructionRegister,
    gates: Option<&GateRegistry>,
    opts: D17Options,
) -> D17ConstructionsReport {
    let mut findings = Vec::new();
    let mut pending_comparators = Vec::new();

    for row in &reg.rows {
        if row.status != ConstructionStatus::Active {
            continue;
        }
        if row.generic_comparator.trim().is_empty() {
            let has_contract = !row.contract.trim().is_empty();
            let is_due = gates
                .and_then(|g| first_gate_milestone(row, g))
                .is_some_and(|m| opts.current_milestone >= m);
            if opts.strict_comparators || has_contract || is_due {
                findings.push(DoctrineFinding {
                    subject: row.id.clone(),
                    field: "generic_comparator".to_owned(),
                    reason: DoctrineReason::D17MissingComparator,
                    detail: format!(
                        "construction `{}` is missing a non-empty `generic_comparator` (D-17, CX-016)",
                        row.id
                    ),
                });
            } else {
                pending_comparators.push(row.id.clone());
            }
        }
    }

    D17ConstructionsReport {
        findings,
        pending_comparators,
    }
}

/// Check a registered [`MethodExperiment`] against D-17 (`N10a-02` §5, `CX-016`):
/// - When `claims_advantage` is true: non-empty `generic_comparator`, competing arms include
///   the generic comparator and a specialized arm at equal positive resource budgets.
/// - Whenever `outcome == Tie` (or `GenericWins`): `ships` MUST equal `"generic"`.
#[must_use]
pub fn check_method_experiment(exp: &MethodExperiment) -> Vec<DoctrineFinding> {
    let mut findings = Vec::new();

    if exp.claims_advantage {
        if exp.generic_comparator.trim().is_empty() {
            findings.push(DoctrineFinding {
                subject: exp.id.clone(),
                field: "generic_comparator".to_owned(),
                reason: DoctrineReason::D17MissingComparator,
                detail: format!(
                    "method experiment `{}` claims an advantage with an empty `generic_comparator` (CX-016)",
                    exp.id
                ),
            });
        }
        let has_generic_arm = exp.arms.iter().any(|a| a.is_generic_comparator);
        let has_specialized_arm = exp.arms.iter().any(|a| !a.is_generic_comparator);
        if !has_generic_arm || !has_specialized_arm {
            findings.push(DoctrineFinding {
                subject: exp.id.clone(),
                field: "arms".to_owned(),
                reason: DoctrineReason::D17ComparatorNotInArms,
                detail: format!(
                    "method experiment `{}` competing arms must include both the generic comparator and a specialized arm",
                    exp.id
                ),
            });
        } else if let Some(first_budget) = exp.arms.first().map(|a| a.budget_units) {
            if first_budget == 0 || exp.arms.iter().any(|a| a.budget_units != first_budget) {
                findings.push(DoctrineFinding {
                    subject: exp.id.clone(),
                    field: "arms".to_owned(),
                    reason: DoctrineReason::D17UnequalArmResources,
                    detail: format!(
                        "method experiment `{}` arms do not share equal positive resources: {:?}",
                        exp.id,
                        exp.arms
                            .iter()
                            .map(|a| (a.name.as_str(), a.budget_units))
                            .collect::<Vec<_>>()
                    ),
                });
            }
        }
    }

    if matches!(
        exp.outcome,
        ExperimentOutcome::Tie | ExperimentOutcome::GenericWins
    ) && exp.ships.trim() != "generic"
    {
        findings.push(DoctrineFinding {
            subject: exp.id.clone(),
            field: "ships".to_owned(),
            reason: DoctrineReason::D17TieMustShipGeneric,
            detail: format!(
                "method experiment `{}` recorded outcome `{}` with `ships = \"{}\"` (D-17 requires `ships = \"generic\"` on a tie, CX-016)",
                exp.id, exp.outcome, exp.ships
            ),
        });
    }

    findings
}

/// Check all registered method experiments.
#[must_use]
pub fn check_method_experiments(exps: &[MethodExperiment]) -> Vec<DoctrineFinding> {
    let mut findings = Vec::new();
    for exp in exps {
        findings.extend(check_method_experiment(exp));
    }
    findings
}

/// Parse an optional `method_experiments.toml` file (schema `frob.doctrine.method-experiments/1`).
pub fn parse_method_experiments_bytes(
    bytes: &[u8],
    path_label: &str,
) -> Result<Vec<MethodExperiment>, String> {
    let root = toml::parse(bytes).map_err(|e| e.with_path(path_label))?;
    let mut rf = Fields::new(root, path_label);
    let schema = rf
        .require_str("schema")
        .map_err(|e| e.with_path(path_label))?;
    if schema != "frob.doctrine.method-experiments/1" {
        return Err(format!(
            "{path_label}: expected schema `frob.doctrine.method-experiments/1`, got `{schema}`"
        ));
    }
    let rows = rf
        .optional_array("experiment")
        .map_err(|e| e.with_path(path_label))?
        .unwrap_or_default();
    rf.finish().map_err(|e| e.with_path(path_label))?;

    let mut out = Vec::with_capacity(rows.len());
    for (idx, item) in rows.into_iter().enumerate() {
        let ctx = format!("{path_label}: experiment[{idx}]");
        let tbl = match item.value {
            TomlValue::Table(t) => t,
            _ => return Err(format!("{ctx}: expected table")),
        };
        let mut f = Fields::new(tbl, &ctx);
        let id = f.require_str("id").map_err(|e| e.with_path(&ctx))?;
        let construction = f
            .optional_str("construction")
            .map_err(|e| e.with_path(&ctx))?
            .unwrap_or_default();
        let claims_advantage = f
            .optional_bool("claims_advantage")
            .map_err(|e| e.with_path(&ctx))?
            .unwrap_or(true);
        let generic_comparator = f
            .require_str("generic_comparator")
            .map_err(|e| e.with_path(&ctx))?;
        let outcome_raw = f.require_str("outcome").map_err(|e| e.with_path(&ctx))?;
        let outcome = ExperimentOutcome::parse(&outcome_raw)
            .ok_or_else(|| format!("{ctx}: unknown outcome `{outcome_raw}`"))?;
        let ships = f.require_str("ships").map_err(|e| e.with_path(&ctx))?;
        let raw_arms = f
            .optional_array("arms")
            .map_err(|e| e.with_path(&ctx))?
            .unwrap_or_default();
        f.finish().map_err(|e| e.with_path(&ctx))?;

        let mut arms = Vec::with_capacity(raw_arms.len());
        for (ai, arm_item) in raw_arms.into_iter().enumerate() {
            let actx = format!("{ctx}.arms[{ai}]");
            let atbl = match arm_item.value {
                TomlValue::Table(t) => t,
                _ => return Err(format!("{actx}: expected table")),
            };
            let mut af = Fields::new(atbl, &actx);
            let name = af.require_str("name").map_err(|e| e.with_path(&actx))?;
            let is_generic_comparator = af
                .optional_bool("is_generic_comparator")
                .map_err(|e| e.with_path(&actx))?
                .unwrap_or(false);
            let budget_i64 = af
                .require_int("budget_units")
                .map_err(|e| e.with_path(&actx))?;
            let budget_units = u64::try_from(budget_i64)
                .map_err(|_| format!("{actx}: budget_units must be non-negative"))?;
            af.finish().map_err(|e| e.with_path(&actx))?;
            arms.push(ExperimentArm {
                name,
                is_generic_comparator,
                budget_units,
            });
        }

        out.push(MethodExperiment {
            id,
            construction,
            claims_advantage,
            generic_comparator,
            arms,
            outcome,
            ships,
        });
    }
    Ok(out)
}

/// Load optional `crates/frob-conformance/registry/method_experiments.toml` under `root`.
pub fn load_optional_method_experiments(
    root: &Path,
) -> Result<Option<(Vec<MethodExperiment>, Vec<u8>)>, String> {
    let path = root.join(METHOD_EXPERIMENTS_REL);
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = fs::read(&path).map_err(|e| format!("failed to read `{}`: {e}", path.display()))?;
    let rows = parse_method_experiments_bytes(&bytes, METHOD_EXPERIMENTS_REL)?;
    Ok(Some((rows, bytes)))
}

/// Render the deterministic D-17 generic-comparator table for test output and status reports
/// (`N10a-02` §5 & AC8).
#[must_use]
pub fn format_comparator_table(
    reg: &ConstructionRegister,
    experiments: &[MethodExperiment],
) -> String {
    let mut out = String::new();
    out.push_str("## Generic Comparators (D-17)\n\n");
    out.push_str("| Construction | Tier | Status | Generic Comparator |\n");
    out.push_str("|---|---|---|---|\n");
    for row in &reg.rows {
        let tier = row.tier.join(",");
        let comp = if row.generic_comparator.trim().is_empty() {
            "(pending)"
        } else {
            row.generic_comparator.trim()
        };
        out.push_str(&format!(
            "| `{}` | `{}` | `{}` | {} |\n",
            row.id,
            tier,
            row.status.as_str(),
            comp
        ));
    }

    if !experiments.is_empty() {
        out.push_str("\n### Registered Method Experiments (D-17)\n\n");
        out.push_str("| Experiment | Construction | Generic Comparator | Outcome | Ships |\n");
        out.push_str("|---|---|---|---|---|\n");
        for exp in experiments {
            let c = if exp.construction.trim().is_empty() {
                "—"
            } else {
                exp.construction.trim()
            };
            out.push_str(&format!(
                "| `{}` | {} | {} | `{}` | `{}` |\n",
                exp.id, c, exp.generic_comparator, exp.outcome, exp.ships
            ));
        }
    }
    out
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
