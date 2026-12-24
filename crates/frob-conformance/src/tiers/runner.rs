#![deny(unsafe_code)]

//! Tier execution engine, same-run control runner, `GateReport` gate-line
//! computation, Reality-only `NoClaim` guard, and `harness = false` CLI entry
//! point (`N38a-02`).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use frob_core::id::hash_blob;
use frob_core::registry::toml::{self, Value as TomlValue};
use frob_core::stack::{BUILD_IDENTITY_MODE, BUILT_UNDER};
use frob_core::testkit::registry::{Controls, RelationRow, Relations};
use frob_core::testkit::{GateOutcome, GateReport, Threshold};

use crate::control_runner::mutation::MUTATION_CHILD;
use crate::control_runner::{ControlRunnerConfig, run_control_lines_default};
use crate::controls::CONTROLS_PATH;
use crate::gates_v0::{GATES_PATH, GateRegistry};
use crate::reasons::{HarnessReason, workspace_root as default_workspace_root};
use crate::relations;

use super::receipt::{
    GAUNTLET_RECEIPT_SCHEMA, GauntletReceipt, ReceiptControl, ReceiptCounts, ReceiptEntry,
    ReceiptError, ReceiptGate, ReceiptMeasured, format_text_summary_with_controls, write_receipt,
};
use super::select::{SelectError, select_entries};
use super::{
    ControlRunOutcome, Ctx, DeviceAvailability, Entry, Milestone, Outcome, ReducedCount, TierTable,
};

/// Options controlling one tier run.
#[derive(Debug, Clone)]
pub struct RunOptions {
    pub filter: Option<String>,
    pub extra_args: Vec<String>,
    pub seed: u64,
    pub milestone: Milestone,
    pub workspace_root: PathBuf,
    pub receipts_dir: PathBuf,
    pub count_override: Option<u64>,
    pub devices: DeviceAvailability,
    pub session: String,
}

impl RunOptions {
    /// Construct defaults from the process environment (`FROB_TEST_SEED`,
    /// `FROB_MILESTONE`, `FROB_REGISTRY_ROOT`/`FROB_CONFORMANCE_ROOT`,
    /// `FROB_GAUNTLET_RECEIPTS_DIR`, `E2E_DEVICES`, `FROB_SESSION_ID`/`AGENT_NAME`).
    #[must_use]
    pub fn from_env() -> Self {
        let root = default_workspace_root();
        let seed = env::var("FROB_TEST_SEED")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0);
        let milestone = env::var("FROB_MILESTONE")
            .ok()
            .and_then(|s| Milestone::parse(&s))
            .unwrap_or_else(|| default_milestone_from_gates(&root));
        let receipts_dir = env::var_os("FROB_GAUNTLET_RECEIPTS_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join("target/gauntlet/receipts"));
        let session = env::var("FROB_SESSION_ID")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| env::var("AGENT_NAME").ok().filter(|s| !s.trim().is_empty()))
            .or_else(|| env::var("USER").ok().filter(|s| !s.trim().is_empty()))
            .unwrap_or_else(|| "unknown-session".to_owned());
        Self {
            filter: None,
            extra_args: Vec::new(),
            seed,
            milestone,
            workspace_root: root,
            receipts_dir,
            count_override: None,
            devices: DeviceAvailability::from_env(),
            session,
        }
    }

    /// Construct isolated options rooted at `workspace_root` and writing receipts
    /// into `receipts_dir` (handy for unit tests).
    #[must_use]
    pub fn for_scratch(workspace_root: PathBuf, receipts_dir: PathBuf) -> Self {
        Self {
            filter: None,
            extra_args: Vec::new(),
            seed: 0,
            milestone: Milestone::M0,
            workspace_root,
            receipts_dir,
            count_override: None,
            devices: DeviceAvailability::CPU_ONLY,
            session: "test-session".to_owned(),
        }
    }
}

/// Fatal run error returned by [`run_tier`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    Selection(SelectError),
    Registry(String),
    NoClaimOnNonReality {
        entry_id: String,
        gate_id: String,
        claim: String,
    },
    Receipt(ReceiptError),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Selection(e) => write!(f, "{e}"),
            Self::Registry(e) => write!(f, "failed to load tier registry: {e}"),
            Self::NoClaimOnNonReality {
                entry_id,
                gate_id,
                claim,
            } => write!(
                f,
                "reason={}: entry `{entry_id}` returned NoClaim for gate `{gate_id}` whose claim is `{claim}` (only `reality` gates admit NoClaim)",
                HarnessReason::NoClaimOnNonReality.as_str()
            ),
            Self::Receipt(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for RunError {}

/// Completed tier execution output, including the written hash-named receipt.
#[derive(Debug, Clone)]
pub struct TierRunOutput {
    pub receipt: GauntletReceipt,
    pub receipt_path: PathBuf,
    pub receipt_hash: String,
    pub text_summary: String,
    pub has_failure: bool,
}

impl TierRunOutput {
    /// Formatted final stdout line mandated by `N38a-02`: `receipt: <path>`.
    #[must_use]
    pub fn receipt_stdout_line(&self) -> String {
        format!("receipt: {}", self.receipt_path.display())
    }
}

/// Run one entry at its site. A G3 entry is also held to its registered relation.
fn run_entry(
    entry: &Entry,
    relation: Option<&RelationRow>,
    opts: &RunOptions,
    count_override: Option<u64>,
    mutant: bool,
) -> (Outcome, Option<ReducedCount>) {
    let mut ctx = Ctx {
        seed: opts.seed,
        tier: entry.tier,
        site: entry.site,
        milestone: opts.milestone,
        workspace_root: opts.workspace_root.clone(),
        requested_count: count_override.or_else(|| {
            (relation.is_some() && entry.site == super::Site::Referee)
                .then_some(relations::REFEREE_COUNT)
        }),
        target_count: entry.target_count,
    };
    let reduced = ctx.reduced();
    let outcome = match entry.site.check_available(&opts.devices) {
        Ok(()) => {
            let result = (entry.run)(&mut ctx);
            match relation {
                Some(row) => relations::check_outcome(row, &ctx, mutant, result),
                None => result,
            }
        }
        Err(why) => Outcome::Skipped { why },
    };
    (outcome, reduced)
}

/// Result of [`run_entries_only`]: how the entries ended, and each one that failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntriesOnly {
    pub filter: String,
    pub counts: ReceiptCounts,
    pub failures: Vec<String>,
}

/// Run every selected entry once and nothing else.
///
/// The product suite calls this (`--entries-only`), so a red row shows without the hours of
/// planted builds that the controls need. No control runs, no gate line is computed and no
/// receipt is written: nothing here can be cited for a gate. Without a filter it selects the
/// rows of every milestone, not only the current one.
pub fn run_entries_only(table: &TierTable, opts: &RunOptions) -> Result<EntriesOnly, RunError> {
    let mut selection = opts.clone();
    if selection.filter.is_none() {
        selection.filter = Some(format!("due:{}", Milestone::M8.as_str()));
    }
    let mut rows = Relations::default();
    if table.tier() == super::Tier::G3Metamorphic {
        (rows, _) =
            Relations::load(&opts.workspace_root).map_err(|e| RunError::Registry(e.to_string()))?;
    }
    let selected = select_entries(table, &selection).map_err(RunError::Selection)?;
    let mut counts = ReceiptCounts::default();
    let mut failures = Vec::new();
    for entry in &selected.entries {
        let relation = rows.get(super::select::row_stem(entry.id));
        let (outcome, _) = run_entry(entry, relation, opts, selected.count_override, false);
        let failure = match outcome {
            Outcome::Pass { measured, .. } => match measured.filter(|m| !m.met) {
                None => {
                    counts.pass += 1;
                    continue;
                }
                Some(m) => {
                    counts.fail += 1;
                    format!(
                        "measured {}={} {} failed threshold {}",
                        m.name, m.value, m.unit, m.threshold
                    )
                }
            },
            Outcome::Fail { first_diff, .. } => {
                counts.fail += 1;
                first_diff
            }
            Outcome::Refused { code, detail } => {
                counts.refused += 1;
                format!("{code}: {detail}")
            }
            Outcome::Skipped { .. } => {
                counts.skipped += 1;
                continue;
            }
            Outcome::Obligation { .. } => {
                counts.obligations += 1;
                continue;
            }
            Outcome::NoClaim { .. } => continue,
        };
        failures.push(format!("{} [{}]: {failure}", entry.id, entry.site.as_str()));
    }
    Ok(EntriesOnly {
        filter: selected.filter_label,
        counts,
        failures,
    })
}

/// Execute `table` under `opts`, write the canonical hash-named receipt, and
/// return the structured result.
pub fn run_tier(table: &TierTable, opts: &RunOptions) -> Result<TierRunOutput, RunError> {
    run_with_peers(table, &[], opts)
}

/// Execute a tier with additional binding tables for cross-tier G1 selection.
pub fn run_with_peers(
    table: &TierTable,
    peers: &[TierTable],
    opts: &RunOptions,
) -> Result<TierRunOutput, RunError> {
    let g3 = table.tier() == super::Tier::G3Metamorphic;
    let mut selection = opts.clone();
    let mut mutant = None;
    if g3 && let Some(raw) = opts.filter.as_deref() {
        mutant = raw.strip_prefix("mutant:");
        let row = mutant.unwrap_or(raw);
        if row.starts_with("MR-") {
            selection.filter = Some(format!("mr:{row}"));
        }
        if mutant.is_some() {
            selection.count_override = Some(
                opts.count_override
                    .unwrap_or(relations::MUTATION_LIMIT)
                    .min(relations::MUTATION_LIMIT),
            );
        }
    }
    let started_ms = now_utc_ms();
    let started = format_utc_rfc3339_ms(started_ms);
    let timer = Instant::now();

    // Load registries/gates.toml when present on disk; fail closed if present but malformed.
    let gate_reg = if opts.workspace_root.join(GATES_PATH).exists() {
        Some(
            GateRegistry::load(&opts.workspace_root)
                .map_err(|e| RunError::Registry(format!("{GATES_PATH}: {e}")))?,
        )
    } else {
        None
    };

    let (controls, has_registry) = Controls::load(&opts.workspace_root)
        .map_err(|e| RunError::Registry(format!("{CONTROLS_PATH}: {e}")))?;
    if table.tier() == super::Tier::G1KnownAnswers && super::g1::is_registry_filter(opts) {
        let run = super::g1::execute(table, peers, opts, has_registry.then_some(&controls))?;
        return finish_run(table, opts, &controls, started, timer, run);
    }
    let mut rows = Relations::default();
    if g3 {
        (rows, _) =
            Relations::load(&opts.workspace_root).map_err(|e| RunError::Registry(e.to_string()))?;
        relations::validate(&rows, &controls).map_err(RunError::Registry)?;
        relations::check_bindings(&rows, table, opts.milestone).map_err(RunError::Registry)?;
        if let Some(id) = mutant
            && rows.get(id).is_none()
        {
            return Err(RunError::Registry(format!("reason=mutation-stale {id}")));
        }
    }
    let mut selected = match select_entries(table, &selection) {
        Ok(selected) => selected,
        Err(err @ SelectError::EmptySelection { .. }) => {
            if let Some(run) = unbound_known_answer(table, opts)? {
                return finish_run(table, opts, &controls, started, timer, run);
            }
            return Err(RunError::Selection(err));
        }
        Err(err) => return Err(RunError::Selection(err)),
    };
    if selection.filter != opts.filter
        && let Some(raw) = &opts.filter
    {
        selected.filter_label.clone_from(raw);
    }
    let mut config = ControlRunnerConfig::new(opts.workspace_root.clone(), opts.milestone);
    config.tier_target = table.tier().target_name().to_owned();
    let mutation_child = mutant.is_some()
        || (cfg!(feature = "gauntlet-mutations") && env::var_os(MUTATION_CHILD).is_some());

    let mut receipt_entries: Vec<ReceiptEntry> = Vec::with_capacity(selected.entries.len());
    let mut counts = ReceiptCounts::default();
    let mut has_failure = false;

    // Per-gate collected entry outcomes for GateReport construction.
    #[derive(Default)]
    struct GateEntryAcc {
        passed: bool,
        failed: bool,
        skipped_or_obligation: bool,
        no_claim_reason: Option<String>,
        any_non_no_claim: bool,
        reduced: bool,
        measurements: Vec<(String, String, String, String, bool)>,
    }
    let mut per_gate: BTreeMap<String, GateEntryAcc> = BTreeMap::new();

    for entry in &selected.entries {
        let relation = rows.get(super::select::row_stem(entry.id));
        let (outcome, reduced) = run_entry(
            entry,
            relation,
            opts,
            selected.count_override,
            mutant.is_some(),
        );

        // Enforce Reality-only NoClaim rule before updating any gate accumulator.
        if let Outcome::NoClaim { ref reason } = outcome {
            if reason.trim().is_empty() {
                return Err(RunError::NoClaimOnNonReality {
                    entry_id: entry.id.to_owned(),
                    gate_id: entry.gates.first().copied().unwrap_or("<none>").to_owned(),
                    claim: "<empty-reason>".to_owned(),
                });
            }
            if entry.gates.is_empty() {
                return Err(RunError::NoClaimOnNonReality {
                    entry_id: entry.id.to_owned(),
                    gate_id: "<none>".to_owned(),
                    claim: "<unregistered>".to_owned(),
                });
            }
            for &gate_id in entry.gates {
                let claim = gate_reg
                    .as_ref()
                    .and_then(|r| r.get(gate_id))
                    .map_or("<unregistered>", |g| g.claim.as_str());
                if claim != "reality" {
                    return Err(RunError::NoClaimOnNonReality {
                        entry_id: entry.id.to_owned(),
                        gate_id: gate_id.to_owned(),
                        claim: claim.to_owned(),
                    });
                }
            }
        }

        let (outcome_str, measured_rec, first_diff, det, synthetic) = match &outcome {
            Outcome::Pass {
                measured,
                determinism,
                synthetic,
            } => {
                let measured_failed = measured.as_ref().filter(|m| !m.met);
                let rec = measured.as_ref().map(|m| ReceiptMeasured {
                    class: m.class.clone(),
                    parity: m.parity.clone(),
                    name: m.name.clone(),
                    value: m.value.clone(),
                    unit: m.unit.clone(),
                    threshold: m.threshold.clone(),
                });
                if let Some(m) = measured_failed {
                    counts.fail += 1;
                    has_failure = true;
                    (
                        "fail",
                        rec,
                        Some(format!(
                            "measured {}={} {} failed threshold {}",
                            m.name, m.value, m.unit, m.threshold
                        )),
                        *determinism,
                        *synthetic,
                    )
                } else {
                    counts.pass += 1;
                    ("pass", rec, None, *determinism, *synthetic)
                }
            }
            Outcome::Fail {
                first_diff,
                measured,
                determinism,
                synthetic,
            } => {
                counts.fail += 1;
                has_failure = true;
                (
                    "fail",
                    measured.as_ref().map(|m| ReceiptMeasured {
                        class: m.class.clone(),
                        parity: m.parity.clone(),
                        name: m.name.clone(),
                        value: m.value.clone(),
                        unit: m.unit.clone(),
                        threshold: m.threshold.clone(),
                    }),
                    Some(first_diff.clone()),
                    *determinism,
                    *synthetic,
                )
            }
            Outcome::Refused { code, detail } => {
                counts.refused += 1;
                has_failure = true;
                (
                    "refused",
                    None,
                    Some(format!("{code}: {detail}")),
                    None,
                    false,
                )
            }
            Outcome::Skipped { why } => {
                counts.skipped += 1;
                ("skipped", None, Some(why.clone()), None, false)
            }
            Outcome::NoClaim { reason } => ("no-claim", None, Some(reason.clone()), None, false),
            Outcome::Obligation { reason } => {
                counts.obligations += 1;
                ("obligation", None, Some(reason.clone()), None, false)
            }
        };

        for &gate_id in entry.gates {
            let acc = per_gate.entry(gate_id.to_owned()).or_default();
            if reduced.is_some() {
                acc.reduced = true;
            }
            match &outcome {
                Outcome::Pass { measured, .. } => {
                    acc.passed = true;
                    acc.any_non_no_claim = true;
                    if let Some(m) = measured {
                        acc.measurements.push((
                            m.name.clone(),
                            m.value.clone(),
                            m.unit.clone(),
                            m.threshold.clone(),
                            m.met,
                        ));
                        if !m.met {
                            acc.failed = true;
                            has_failure = true;
                        }
                    }
                }
                Outcome::Fail { .. } | Outcome::Refused { .. } => {
                    acc.failed = true;
                    acc.any_non_no_claim = true;
                }
                Outcome::Skipped { .. } | Outcome::Obligation { .. } => {
                    acc.skipped_or_obligation = true;
                    acc.any_non_no_claim = true;
                }
                Outcome::NoClaim { reason } => {
                    acc.no_claim_reason = Some(reason.clone());
                }
            }
        }

        receipt_entries.push(ReceiptEntry {
            id: entry.id.to_owned(),
            site: entry.site,
            outcome: outcome_str.to_owned(),
            measured: measured_rec,
            first_diff,
            determinism: det,
            synthetic,
            reduced,
        });
    }

    // Run registered negative controls after entries for every touched non-NoClaim gate,
    // and compute every gate line strictly through `frob_core::testkit::GateReport`.
    let mut receipt_controls: Vec<ReceiptControl> = Vec::new();
    let mut receipt_gates: Vec<ReceiptGate> = Vec::with_capacity(per_gate.len());

    for (gate_id, acc) in &per_gate {
        // Pure NoClaim on a Reality gate: no control executed, no measured value.
        if let Some(ref reason) = acc.no_claim_reason
            && !acc.any_non_no_claim
        {
            let gate_line = GateReport::new(gate_id).no_claim(reason).finish();
            let line = canonical_gate_line_str(gate_line.outcome());
            receipt_gates.push(ReceiptGate {
                id: gate_id.clone(),
                line,
                reduced: acc.reduced.then_some(true),
            });
            continue;
        }

        let allowed: Option<BTreeSet<&str>> = gate_reg
            .as_ref()
            .and_then(|reg| reg.get(gate_id))
            .map(|row| row.controls.iter().map(String::as_str).collect());
        let start = receipt_controls.len();
        if gate_id == relations::GATE
            && !rows.all().is_empty()
            && allowed.as_ref().is_some_and(BTreeSet::is_empty)
        {
            return Err(RunError::Registry(format!(
                "{gate_id} has relations but no controls in {GATES_PATH}"
            )));
        }
        // A mutant reruns the entries only. It cannot plant another mutant or
        // earn a passing gate line without independent control observations.
        if !mutation_child && !allowed.as_ref().is_some_and(BTreeSet::is_empty) {
            if has_registry {
                let rows = controls.for_gate(gate_id);
                if let Some(ids) = &allowed
                    && let Some(id) = ids
                        .symmetric_difference(&rows.iter().map(|c| c.id.as_str()).collect())
                        .next()
                {
                    return Err(RunError::Registry(format!(
                        "{gate_id} and {id} must name each other in {GATES_PATH} and {CONTROLS_PATH}"
                    )));
                }
                let lines = run_control_lines_default(gate_id, rows, &config);
                receipt_controls.extend(lines.iter().map(|line| line.to_receipt_control()));
            } else {
                // Standalone tier tables without controls.toml supply their own
                // callbacks. A missing callback cannot be covered by a peer.
                let callbacks: BTreeMap<_, _> = table
                    .controls()
                    .iter()
                    .filter(|ctrl| ctrl.gate == gate_id)
                    .map(|ctrl| (ctrl.id, ctrl.run))
                    .collect();
                let ids = allowed.unwrap_or_else(|| callbacks.keys().copied().collect());
                for id in ids {
                    let outcome = callbacks.get(id).map_or(ControlRunOutcome::Stale, |run| {
                        run(&mut Ctx {
                            seed: opts.seed,
                            tier: table.tier(),
                            site: super::Site::Host,
                            milestone: opts.milestone,
                            workspace_root: opts.workspace_root.clone(),
                            requested_count: selected.count_override,
                            target_count: None,
                        })
                    });
                    receipt_controls.push(ReceiptControl {
                        id: id.to_owned(),
                        gate: gate_id.clone(),
                        outcome,
                    });
                }
            }
        }
        let gate_ctrl_results = &receipt_controls[start..];
        if gate_id == relations::GATE
            && gate_ctrl_results.iter().any(|c| {
                matches!(
                    c.outcome,
                    ControlRunOutcome::Stale | ControlRunOutcome::Obligation
                )
            })
        {
            has_failure = true;
        }

        // Build the sealed `GateLine` strictly through `frob_core::testkit::GateReport`.
        let mut report = GateReport::new(gate_id);
        if acc.failed {
            report = report.measured("entry_status", "0", "pass", Threshold::eq("1"));
        } else if acc.passed {
            report = report.measured("entry_status", "1", "pass", Threshold::eq("1"));
        }

        // A skipped site, obligation or partial NoClaim cannot earn a pass.
        let partial = (acc.skipped_or_obligation || acc.no_claim_reason.is_some()) && !acc.failed;
        for ctrl in gate_ctrl_results {
            if partial
                && !matches!(
                    ctrl.outcome,
                    ControlRunOutcome::Missed | ControlRunOutcome::Stale
                )
            {
                continue;
            }
            if let Some(go) = ctrl.outcome.to_gate_report_outcome() {
                report = if has_registry {
                    report.recorded_control(&ctrl.id, go)
                } else {
                    report.control(&ctrl.id, go)
                };
            }
        }

        let gate_line = report.finish();
        if matches!(gate_line.outcome(), GateOutcome::Fail) {
            has_failure = true;
        }
        let line = canonical_gate_line_str(gate_line.outcome());
        receipt_gates.push(ReceiptGate {
            id: gate_id.clone(),
            line,
            reduced: acc.reduced.then_some(true),
        });
    }

    finish_run(
        table,
        opts,
        &controls,
        started,
        timer,
        RunData {
            filter: selected.filter_label,
            entries: receipt_entries,
            controls: receipt_controls,
            gates: receipt_gates,
            counts,
            has_failure,
        },
    )
}

// A bare KA number selects its declared tier even before its carrier lands.
// Preserve the unsuccessful exit for a missing implementation, but give the
// caller a receipt distinguishing each unbound site from a misspelled ID.
// Native carriers, site/gate filters and G1 registry accounting take precedence.
fn unbound_known_answer(table: &TierTable, opts: &RunOptions) -> Result<Option<RunData>, RunError> {
    let Some(id) = opts.filter.as_deref().filter(|s| s.starts_with("KA-")) else {
        return Ok(None);
    };
    let (registry, _) = frob_core::testkit::registry::KnownAnswers::load(&opts.workspace_root)
        .map_err(|e| RunError::Registry(e.to_string()))?;
    let Some(row) = registry
        .get(id)
        .filter(|r| r.id == id && r.tier == table.tier().code())
    else {
        return Ok(None);
    };
    let mut entries = Vec::new();
    let mut counts = ReceiptCounts::default();
    for name in &row.sites {
        let site = super::Site::parse(name)
            .ok_or_else(|| RunError::Registry(format!("{id}: unknown site {name}")))?;
        entries.push(ReceiptEntry {
            id: format!("ka:{id}@{name}"),
            site,
            outcome: "obligation".into(),
            first_diff: Some(format!("unbound: {id}@{name} due {}", row.due)),
            measured: None,
            determinism: None,
            synthetic: false,
            reduced: None,
        });
        counts.obligations += 1;
    }
    entries.sort_by_key(|entry| entry.site.rank());
    if entries.is_empty() || entries.windows(2).any(|pair| pair[0].site == pair[1].site) {
        return Err(RunError::Registry(format!("{id}: empty or duplicate site")));
    }
    Ok(Some(RunData {
        filter: id.to_owned(),
        entries,
        controls: Vec::new(),
        gates: Vec::new(),
        counts,
        has_failure: true,
    }))
}

pub(super) struct RunData {
    pub filter: String,
    pub entries: Vec<ReceiptEntry>,
    pub controls: Vec<ReceiptControl>,
    pub gates: Vec<ReceiptGate>,
    pub counts: ReceiptCounts,
    pub has_failure: bool,
}

fn finish_run(
    table: &TierTable,
    opts: &RunOptions,
    controls: &Controls,
    started: String,
    timer: Instant,
    run: RunData,
) -> Result<TierRunOutput, RunError> {
    let wall_ms = u64::try_from(timer.elapsed().as_millis()).unwrap_or(u64::MAX);
    let (commit, dirty) = git_commit_and_dirty_ro(&opts.workspace_root);
    let toolchain = read_toolchain_channel(&opts.workspace_root);
    let fingerprint = host_fingerprint_hex();
    let profile = if cfg!(debug_assertions) {
        "debug".to_owned()
    } else {
        "release".to_owned()
    };

    let receipt = GauntletReceipt {
        schema: GAUNTLET_RECEIPT_SCHEMA.to_owned(),
        tier: table.tier(),
        filter: run.filter,
        commit,
        dirty,
        toolchain,
        fingerprint,
        seed: opts.seed,
        profile,
        started,
        wall_ms,
        entries: run.entries,
        controls: run.controls,
        gates: run.gates,
        counts: run.counts,
        session: opts.session.clone(),
        stack_receipt: BUILT_UNDER.receipt.to_string(),
        stack_dev: BUILT_UNDER.dev,
        build_identity: BUILD_IDENTITY_MODE.to_owned(),
        planted: frob_core::planted::active_spec().map(str::to_owned),
    };

    let mut text_summary = format_text_summary_with_controls(&receipt, controls);

    // N38b-49: every G1 known-answer account regenerates `target/gauntlet/obligations.json`
    // through the canonical burn-down function and prints the burn-down table BEFORE sealing the
    // receipt when the full coverage inputs exist in `workspace_root` (skipped inside mutation
    // children and minimal synthetic scratch workspaces). Write/reconciliation errors fail the run.
    let mutation_child =
        cfg!(feature = "gauntlet-mutations") && env::var_os(MUTATION_CHILD).is_some();
    if !mutation_child
        && receipt.counts.known_answers.is_some()
        && crate::known_answers::coverage::has_obligations_inputs(&opts.workspace_root)
    {
        let oblig_ms = receipt
            .filter
            .strip_prefix("due:")
            .and_then(Milestone::parse)
            .unwrap_or(opts.milestone);
        let written = crate::known_answers::coverage::write_obligations_report(
            &opts.workspace_root,
            oblig_ms.as_str(),
        )
        .map_err(|e| {
            RunError::Receipt(ReceiptError::Io(format!("write obligations report: {e}")))
        })?;
        text_summary.push('\n');
        text_summary.push_str(
            &crate::known_answers::coverage::render_obligations_markdown_table(&written.report),
        );
    }

    let (receipt_path, receipt_hash) =
        write_receipt(&opts.receipts_dir, &receipt).map_err(RunError::Receipt)?;

    Ok(TierRunOutput {
        receipt,
        receipt_path,
        receipt_hash,
        text_summary,
        has_failure: run.has_failure,
    })
}

/// Entry point for `harness = false` tier test binaries (`tests/g0_laws.rs`..
/// `tests/g5_determinism.rs`).
///
/// Supports:
/// - `FROB_TEST_SEED=<seed> cargo test -p frob-conformance --test <tier> -- <filter>`
/// - `--count <N>` (reduced-count execution)
/// - `--receipts-dir <dir>` (override receipt output directory)
/// - `--list` (list registered entry IDs and exit 0)
/// - `--entries-only` (run the rows without controls, gate lines or a receipt)
/// - Ignores benign Cargo/libtest flags (`--nocapture`, `--show-output`, `--exact`, `--quiet`)
///
/// Always prints `receipt: <path>` as the exact last line of stdout on a completed run,
/// and exits `0` on clean run or `101` on failure/error (never exit `1`, per `N38-REF`).
pub fn tier_main(table: &TierTable) -> ExitCode {
    tier_main_with_peers(table, &[])
}

/// G1 may execute a known answer whose registered carrier belongs to another tier.
pub fn tier_main_with_peers(table: &TierTable, peers: &[TierTable]) -> ExitCode {
    let raw_args: Vec<String> = env::args().skip(1).collect();
    let mut opts = RunOptions::from_env();
    let mut list_only = false;
    let mut entries_only = false;

    let mut i = 0usize;
    while i < raw_args.len() {
        let arg = &raw_args[i];
        match arg.as_str() {
            "--list" => {
                list_only = true;
                i += 1;
            }
            "--entries-only" => {
                entries_only = true;
                i += 1;
            }
            "--nocapture" | "--show-output" | "--exact" | "--quiet" | "--ignored"
            | "--include-ignored" => {
                i += 1;
            }
            "--format" | "--color" | "--test-threads" | "--logfile" => {
                i += 2;
            }
            a if a.starts_with("--format=")
                || a.starts_with("--color=")
                || a.starts_with("--test-threads=")
                || a.starts_with("--logfile=") =>
            {
                i += 1;
            }
            "--count" => {
                use std::io::{self, Write};
                let Some(val) = raw_args.get(i + 1) else {
                    let _ = writeln!(
                        io::stderr(),
                        "tier_main: `--count` requires a positive integer"
                    );
                    return ExitCode::from(101);
                };
                match val.parse::<u64>() {
                    Ok(n) if n > 0 => opts.count_override = Some(n),
                    _ => {
                        let _ =
                            writeln!(io::stderr(), "tier_main: invalid `--count` value `{val}`");
                        return ExitCode::from(101);
                    }
                }
                i += 2;
            }
            a if a.starts_with("--count=") => {
                use std::io::{self, Write};
                let val = &a["--count=".len()..];
                match val.parse::<u64>() {
                    Ok(n) if n > 0 => opts.count_override = Some(n),
                    _ => {
                        let _ =
                            writeln!(io::stderr(), "tier_main: invalid `--count` value `{val}`");
                        return ExitCode::from(101);
                    }
                }
                i += 1;
            }
            "--receipts-dir" => {
                use std::io::{self, Write};
                let Some(val) = raw_args.get(i + 1).filter(|s| !s.trim().is_empty()) else {
                    let _ = writeln!(
                        io::stderr(),
                        "tier_main: `--receipts-dir` requires a non-empty path"
                    );
                    return ExitCode::from(101);
                };
                opts.receipts_dir = PathBuf::from(val);
                i += 2;
            }
            a if a.starts_with("--receipts-dir=") => {
                use std::io::{self, Write};
                let val = &a["--receipts-dir=".len()..];
                if val.trim().is_empty() {
                    let _ = writeln!(
                        io::stderr(),
                        "tier_main: `--receipts-dir` requires a non-empty path"
                    );
                    return ExitCode::from(101);
                }
                opts.receipts_dir = PathBuf::from(val);
                i += 1;
            }
            _ => {
                if opts.filter.is_none() && !arg.starts_with('-') {
                    opts.filter = Some(arg.clone());
                } else {
                    opts.extra_args.push(arg.clone());
                }
                i += 1;
            }
        }
    }

    if list_only {
        use std::io::{self, Write};
        let mut stdout = io::stdout();
        for e in table.entries() {
            let _ = writeln!(stdout, "{}: test", e.id);
        }
        return ExitCode::SUCCESS;
    }

    if entries_only {
        return entries_only_main(table, &opts);
    }

    match run_with_peers(table, peers, &opts) {
        Ok(out) => {
            use std::io::{self, Write};
            let mut stdout = io::stdout();
            let _ = write!(stdout, "{}", out.text_summary);
            // Display relative path when under workspace_root so scripts see
            // `receipt: target/gauntlet/receipts/<hash>.json`, or full path when outside.
            let display_path = out
                .receipt_path
                .strip_prefix(&opts.workspace_root)
                .unwrap_or(&out.receipt_path);
            let _ = writeln!(stdout, "receipt: {}", display_path.display());
            if out.has_failure {
                ExitCode::from(101)
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(err) => {
            use std::io::{self, Write};
            let _ = writeln!(io::stderr(), "tier {}: {err}", table.tier().target_name());
            ExitCode::from(101)
        }
    }
}

fn entries_only_main(table: &TierTable, opts: &RunOptions) -> ExitCode {
    use std::io::{self, Write};
    match run_entries_only(table, opts) {
        Ok(run) => {
            let mut stdout = io::stdout();
            let c = &run.counts;
            let _ = writeln!(
                stdout,
                "entries only: tier={} filter={} pass={} fail={} refused={} skipped={} obligations={}; no control ran, no receipt",
                table.tier().code(),
                run.filter,
                c.pass,
                c.fail,
                c.refused,
                c.skipped,
                c.obligations
            );
            // Last, because the suite prints the last line of a failed program.
            for failure in &run.failures {
                let _ = writeln!(stdout, "  entry {failure}");
            }
            if run.failures.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(101)
            }
        }
        Err(err) => {
            let _ = writeln!(io::stderr(), "tier {}: {err}", table.tier().target_name());
            ExitCode::from(101)
        }
    }
}

pub(super) fn canonical_gate_line_str(outcome: &GateOutcome) -> String {
    match outcome {
        GateOutcome::Pass => "pass".to_owned(),
        GateOutcome::Fail => "fail".to_owned(),
        GateOutcome::NotEligible(_) => HarnessReason::NotEligible.as_str().to_owned(),
        GateOutcome::NoClaim(reason) => format!("no-claim: {reason}"),
    }
}

fn default_milestone_from_gates(root: &Path) -> Milestone {
    let Ok(reg) = GateRegistry::load(root) else {
        return Milestone::M0;
    };
    reg.all()
        .iter()
        .filter_map(|g| Milestone::parse(&g.milestone))
        .min()
        .unwrap_or(Milestone::M0)
}

fn git_commit_and_dirty_ro(root: &Path) -> (String, bool) {
    let rev = Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "0000000000000000000000000000000000000000".to_owned());

    let dirty = Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(root)
        .args(["status", "--porcelain", "--untracked-files=no"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .is_some_and(|o| !o.stdout.iter().all(u8::is_ascii_whitespace));

    (rev, dirty)
}

fn read_toolchain_channel(root: &Path) -> String {
    let path = root.join("rust-toolchain.toml");
    let Ok(bytes) = fs::read(&path) else {
        return "unknown".to_owned();
    };
    let Ok(tbl) = toml::parse(&bytes) else {
        return "unknown".to_owned();
    };
    tbl.get("toolchain")
        .and_then(TomlValue::as_table)
        .and_then(|t| t.get("channel"))
        .and_then(TomlValue::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown")
        .to_owned()
}

fn host_fingerprint_hex() -> String {
    let cpus = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let payload = format!(
        "frob.host.fp/1|os={}|arch={}|cpus={}",
        env::consts::OS,
        env::consts::ARCH,
        cpus
    );
    hash_blob(payload.as_bytes()).to_hex()
}

fn now_utc_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn format_utc_rfc3339_ms(ms: u64) -> String {
    let secs = ms / 1000;
    let millis = ms % 1000;
    let days = secs / 86_400;
    let sod = secs % 86_400;
    let h = sod / 3600;
    let m = (sod % 3600) / 60;
    let s = sod % 60;
    let (y, mo, d) = civil_from_days(days as i64);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}.{millis:03}Z")
}

/// Howard Hinnant's civil-from-days algorithm (UTC Gregorian calendar).
const fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}
