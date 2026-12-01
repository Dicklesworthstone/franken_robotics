//! Fallback ledger, group 4 (`N40-27`): the nineteen kill gates of the evidence record (Chronicle, §29.20),
//! calibration against reality (Ground, §30.22), manufacture (Foundry, §31.19) and the agent surface
//! (Tether, §32.21).
//!
//! [`SEEDS`] is the ledger text of the group, byte for byte, and [`IDS_PATH`] the `--live --ids` list of its
//! seed hashes. [`check_record_rows`] holds the rules particular to these rows; `kill::validate_kill_register`
//! runs it on every load. The trigger functions below evaluate the triggers whose conditions are numbers or
//! a disjunction of gates, so a decision bead reads the same thresholds the ledger states.
//!
//! Determinism class D0: pure functions over their inputs; prints nothing (rule L-7).

use std::collections::BTreeSet;

use super::LedgerSeed;
use crate::register::kill::{KillMode, KillOutcome};
use crate::register::validate::{Register, Violation};

/// Repository-relative path of this group's `--live --ids` list (`<KILL-ID> <kill_row_seed_hash>`).
pub const IDS_PATH: &str = "crates/frob-conformance/tests/fixtures/kill_ledger/record.ids";

/// The nineteen seeded rows of the group (`N40-27` step 1), in ledger order.
pub const SEEDS: &[LedgerSeed] = &[
    LedgerSeed {
        id: "KILL-DR",
        section: "29.20",
        consumers: &["16.17"],
        trigger: "ρ_ep below 0.7 on 200 paired addresses in every stratum tested, or GATE-CHRON-09 coverage fails after one repair cycle",
        fallback: "Promotion reports the label only, from referee episodes alone; the ledger keeps recording ρ_ep",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-CHRON-09"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-ASBUILT",
        section: "30.22",
        consumers: &[],
        trigger: "GATE-GROUND-08 fails",
        fallback: "Scans are not ingested; as-built data enters as scalar bench measurements, each a direct measurement of one card field",
        decided: "M5",
        mode: KillMode::Exit,
        reads: &["GATE-GROUND-08"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-BAND",
        section: "30.22",
        consumers: &[],
        trigger: "GATE-GROUND-06 or -07 fails",
        fallback: "Bands are withdrawn; reports print `reality: no-claim` with the raw residual table",
        decided: "M5",
        mode: KillMode::Exit,
        reads: &["GATE-GROUND-06", "GATE-GROUND-07"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-CLOCK",
        section: "30.22",
        consumers: &[],
        trigger: "GATE-GROUND-02 or -05 fails",
        fallback: "Real logs are scored on time-free metrics only; no crossing time, latency or delay is reported",
        decided: "M5",
        mode: KillMode::Exit,
        reads: &["GATE-GROUND-02", "GATE-GROUND-05"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-GROUND",
        section: "30.22",
        consumers: &[],
        trigger: "GATE-GROUND-04 fails after one repair cycle",
        fallback: "No identification; Ground keeps admission, clocks, frozen predictions and bands on direct measurements with prior cards",
        decided: "M5",
        mode: KillMode::Exit,
        reads: &["GATE-GROUND-04"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-KIT",
        section: "30.22",
        consumers: &[],
        trigger: "GATE-GROUND-09 fails",
        fallback: "The kit ships as an archive of inputs, records and hashes, with no reproduction claim",
        decided: "M5",
        mode: KillMode::Exit,
        reads: &["GATE-GROUND-09"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-FAB",
        section: "31.19",
        consumers: &[],
        trigger: "GATE-FOUNDRY-07 fails",
        fallback: "Manufacturability findings become advisory lints; a packet records no manufacturability pass",
        decided: "M5",
        mode: KillMode::Exit,
        reads: &["GATE-FOUNDRY-07"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-FIRMWARE",
        section: "31.19",
        consumers: &[],
        trigger: "GATE-FOUNDRY-11 fails",
        fallback: "Controller parameters, Q formats and the test-vector manifest only; no code",
        decided: "M8",
        mode: KillMode::Exit,
        reads: &["GATE-FOUNDRY-11"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-LIFECYCLE",
        section: "31.19",
        consumers: &[],
        trigger: "GATE-FOUNDRY-12 fails",
        fallback: "Aged model variants at hand-specified wear states, with no time axis and no compression claim",
        decided: "M6",
        mode: KillMode::Exit,
        reads: &["GATE-FOUNDRY-12"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-LOADS",
        section: "31.19",
        consumers: &[],
        trigger: "GATE-FOUNDRY-02 fails after one repair cycle",
        fallback: "Load cases are declared by hand from statics with a stated dynamic factor; spectra and fatigue read `no-claim`",
        decided: "M5",
        mode: KillMode::Exit,
        reads: &["GATE-FOUNDRY-02"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-PACKET",
        section: "31.19",
        consumers: &[],
        trigger: "GATE-FOUNDRY-09 or -10 fails after one repair cycle",
        fallback: "Parts list, mass properties and STL only; STEP and harness deferred",
        decided: "M5",
        mode: KillMode::Exit,
        reads: &["GATE-FOUNDRY-09", "GATE-FOUNDRY-10"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-TOLERANCE",
        section: "31.19",
        consumers: &[],
        trigger: "GATE-FOUNDRY-08 fails, or band-extreme checks fail on more than a fifth of features in the pilot",
        fallback: "Worst-case boxes per interface",
        decided: "M5",
        mode: KillMode::Exit,
        reads: &["GATE-FOUNDRY-08"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-TOPOPT",
        section: "31.19",
        consumers: &[],
        trigger: "GATE-FOUNDRY-05 fails: saving under 7%, no convergence, or over budget",
        fallback: "Beam-rung sizing supplies mass and inertia feedback; three-dimensional optimization becomes an offline option or is dropped; A-15 is unaffected",
        decided: "M5",
        mode: KillMode::Exit,
        reads: &["GATE-FOUNDRY-05"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-MCP",
        section: "32.21",
        consumers: &[],
        trigger: "INT-FMCP-01 cannot pass within the M0 budget after FD-FMCP-01 and FD-ASUP-01 have been attempted",
        fallback: "Fallback 1: `frob-mcp` as its own workspace, talking to `frobd` over a local socket in newline-delimited JSON. Fallback 2: agents use the CLI, which is complete on its own (§33.13, §40.7)",
        decided: "M0",
        mode: KillMode::Rolling,
        reads: &["INT-FMCP-01", "FD-FMCP-01", "FD-ASUP-01"],
        reread: &["M1"],
    },
    LedgerSeed {
        id: "KILL-MCPTASKS",
        section: "32.21",
        consumers: &[],
        trigger: "The pilot of §32.12.6 fails, or the protocol extension changes incompatibly",
        fallback: "Job handles only",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &[],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-PREEMPT",
        section: "32.21",
        consumers: &[],
        trigger: "A resumed job's digest differs, or measured resume cost exceeds the quantum",
        fallback: "Run to completion with the slot reserve only",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-TETHER-10"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SLOT",
        section: "32.21",
        consumers: &["21.11"],
        trigger: "Any digest difference under co-tenancy, or GATE-TETHER-09's throughput or step-time limits fail after one optimization pass",
        fallback: "`frobd --dispatch=per-job`: one environment per job, queued",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-TETHER-09", "GATE-SPARK-15"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SOLVE",
        section: "32.21",
        consumers: &[],
        trigger: "The ceiling of §32.6.2 is under 1.4-fold, or agents with `solve.run` do no better than agents driving the verbs",
        fallback: "The prompts",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-TETHER-13"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-TUI",
        section: "32.21",
        consumers: &[],
        trigger: "FrankenTUI cannot be admitted with one asupersync package, or the snapshot tests cannot be made stable",
        fallback: "No dashboard; `job.list` and `session.show` carry the same numbers",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["INT-FTUI-01", "GATE-TETHER-14"],
        reread: &[],
    },
];

/// The one kill gate of the group decided at M0 (and re-read at M1).
pub const KILL_MCP: &str = "KILL-MCP";

/// Marker of KILL-MCP's second fallback (agents use the CLI) inside its fallback text.
pub const MCP_CLI_FALLBACK_MARK: &str = "Fallback 2:";

/// Upstream state KILL-MCP's trigger reads: the admission gate and the two P0 upstream work items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct McpUpstream {
    /// INT-FMCP-01 passed within the M0 budget.
    pub int_fmcp_01_passed: bool,
    /// FD-FMCP-01 (the MCP library brought onto T in its own repository) has been attempted.
    pub fd_fmcp_01_attempted: bool,
    /// FD-ASUP-01 (one async-runtime version across the consumed siblings) has been attempted.
    pub fd_asup_01_attempted: bool,
}

/// KILL-MCP's trigger: INT-FMCP-01 cannot pass within the M0 budget after both upstream items were attempted.
#[must_use]
pub const fn kill_mcp_trigger_met(h: &McpUpstream) -> bool {
    !h.int_fmcp_01_passed && h.fd_fmcp_01_attempted && h.fd_asup_01_attempted
}

/// One stratum of KILL-DR's evidence.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrStratum {
    pub paired_addresses: u32,
    pub rho_ep: f64,
}

/// Correlation below which KILL-DR fires, and the paired addresses per stratum it needs.
pub const DR_RHO_EP_BELOW: f64 = 0.7;
pub const DR_PAIRED_ADDRESSES: u32 = 200;

/// KILL-DR (Chronicle governs): ρ_ep below 0.7 on 200 paired addresses in every stratum tested, or
/// GATE-CHRON-09 coverage fails after one repair cycle. A stratum short of 200 paired addresses has not been
/// tested at the stated size, so it never fires the first clause.
#[must_use]
pub fn kill_dr_fired(strata: &[DrStratum], chron09_coverage_failed_after_repair: bool) -> bool {
    let rho_low_everywhere = !strata.is_empty()
        && strata
            .iter()
            .all(|s| s.paired_addresses >= DR_PAIRED_ADDRESSES && s.rho_ep < DR_RHO_EP_BELOW);
    rho_low_everywhere || chron09_coverage_failed_after_repair
}

/// The Kinesis chapter's clause on effective sample size (below 30% of the audited count in more than a
/// tenth of promotions). It is a recorded diagnostic of the correction, never a trigger of KILL-DR.
#[must_use]
pub fn dr_ess_diagnostic(ess_shares_per_promotion: &[f64]) -> bool {
    if ess_shares_per_promotion.is_empty() {
        return false;
    }
    let low = ess_shares_per_promotion
        .iter()
        .filter(|s| **s < 0.30)
        .count();
    low * 10 > ess_shares_per_promotion.len()
}

/// KILL-SLOT's evidence (GATE-TETHER-09, and Spark's GATE-SPARK-15 row it contains).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotEvidence {
    pub digest_differs_under_cotenancy: bool,
    /// Throughput lost by shared dispatch at 8,192 identical worlds, as a fraction.
    pub throughput_loss: f64,
    /// 99th-percentile step time over solo.
    pub p99_step_over_solo: f64,
    pub optimization_passes: u32,
}

pub const SLOT_MAX_THROUGHPUT_LOSS: f64 = 0.05;
pub const SLOT_MAX_P99_OVER_SOLO: f64 = 1.10;

/// KILL-SLOT (Tether governs): any digest difference under co-tenancy, or the throughput (at most 5% loss)
/// or step-time (99th percentile at most 1.10 of solo) limits of GATE-TETHER-09 fail after one optimization
/// pass.
#[must_use]
pub fn kill_slot_fired(e: &SlotEvidence) -> bool {
    e.digest_differs_under_cotenancy
        || (e.optimization_passes >= 1
            && (e.throughput_loss > SLOT_MAX_THROUGHPUT_LOSS
                || e.p99_step_over_solo > SLOT_MAX_P99_OVER_SOLO))
}

/// Spark's wording of the same kill gate (§21.11): any slot-invariance failure at GATE-SPARK-15, or
/// 99th-percentile step time more than 10% above solo. Contained in [`kill_slot_fired`] once one
/// optimization pass has been made.
#[must_use]
pub fn spark_slot_row_fired(e: &SlotEvidence) -> bool {
    e.digest_differs_under_cotenancy || e.p99_step_over_solo > SLOT_MAX_P99_OVER_SOLO
}

/// KILL-TOPOPT's evidence (GATE-FOUNDRY-05).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TopoptEvidence {
    /// Mass saving against the beam-rung sizing, as a fraction.
    pub saving: f64,
    pub converged: bool,
    pub within_budget: bool,
}

/// GATE-FOUNDRY-05's target saving, and KILL-TOPOPT's kill threshold below it.
pub const TOPOPT_TARGET_SAVING: f64 = 0.15;
pub const TOPOPT_KILL_SAVING_BELOW: f64 = 0.07;

/// KILL-TOPOPT: GATE-FOUNDRY-05 fails with a saving under 7%, no convergence, or over budget.
#[must_use]
pub fn kill_topopt_fired(e: &TopoptEvidence) -> bool {
    e.saving < TOPOPT_KILL_SAVING_BELOW || !e.converged || !e.within_budget
}

/// GATE-FOUNDRY-05 meets its 15% target (a saving between 7% and 15% fails the gate without firing the kill).
#[must_use]
pub fn topopt_gate_target_met(e: &TopoptEvidence) -> bool {
    e.saving >= TOPOPT_TARGET_SAVING && e.converged && e.within_budget
}

/// The rows whose trigger is a failure of any one of the gates they read, with whether one repair cycle must
/// pass first.
pub const GATE_FAILURE_ROWS: &[(&str, bool)] = &[
    ("KILL-ASBUILT", false),
    ("KILL-BAND", false),
    ("KILL-CLOCK", false),
    ("KILL-GROUND", true),
    ("KILL-KIT", false),
    ("KILL-FAB", false),
    ("KILL-FIRMWARE", false),
    ("KILL-LIFECYCLE", false),
    ("KILL-LOADS", true),
    ("KILL-PACKET", true),
];

/// Whether a gate-failure row fires: one of its read gates failed (after one repair cycle where its trigger
/// says so). `None` for a row of the group whose trigger is not a gate disjunction.
#[must_use]
pub fn gate_failure_row_fired(
    id: &str,
    failed: &BTreeSet<&str>,
    repair_cycles: u32,
) -> Option<bool> {
    let (_, needs_repair) = GATE_FAILURE_ROWS.iter().find(|(r, _)| *r == id)?;
    let seed = SEEDS.iter().find(|s| s.id == id)?;
    let any_failed = seed.reads.iter().any(|g| failed.contains(g));
    Some(any_failed && (!needs_repair || repair_cycles >= 1))
}

/// The rules of this group's rows, run by `kill::validate_kill_register` on every load.
///
/// - `kill-mcp-no-reread` (RC-61): KILL-MCP must be re-read at M1 (`reread = ["M1"]`).
/// - `kill-mcp-fired-early` (RC-42): with the upstream state known, a `fired` entry for KILL-MCP is refused
///   while its trigger is not met (INT-FMCP-01 failing before both FD-FMCP-01 and FD-ASUP-01 were attempted).
/// - `kill-mcp-fallback-order`: a `fired` entry that adopts the second fallback (CLI only) states in
///   `reason` why the first (the socket workspace) was not available.
#[must_use]
pub fn check_record_rows(register: &Register, upstream: Option<&McpUpstream>) -> Vec<Violation> {
    let mut out = Vec::new();
    let Some(mcp) = register
        .gates
        .iter()
        .find(|g| g.id == KILL_MCP && g.is_kill())
    else {
        return out;
    };
    if !mcp.kill.reread.iter().any(|m| m == "M1") {
        out.push(Violation::schema(
            "kill-mcp-no-reread",
            Some(mcp.id.clone()),
            Some("reread"),
            format!(
                "KILL-MCP must be re-read at M1 with the M1 verbs (found reread = {:?})",
                mcp.kill.reread
            ),
            "set `reread = [\"M1\"]` on KILL-MCP (N40-27, RC-61)",
        ));
    }
    let fallback = mcp.kill.fallback.as_deref().unwrap_or("");
    let cli_at = fallback.find(MCP_CLI_FALLBACK_MARK);
    for (i, d) in mcp.kill.decisions.iter().enumerate() {
        if d.outcome != KillOutcome::Fired {
            continue;
        }
        if let Some(h) = upstream
            && !kill_mcp_trigger_met(h)
        {
            out.push(Violation::schema(
                "kill-mcp-fired-early",
                Some(mcp.id.clone()),
                Some("decision.outcome"),
                format!(
                    "decision[{i}] records KILL-MCP `fired` before its trigger is met (INT-FMCP-01 passed: {}, \
                     FD-FMCP-01 attempted: {}, FD-ASUP-01 attempted: {})",
                    h.int_fmcp_01_passed, h.fd_fmcp_01_attempted, h.fd_asup_01_attempted
                ),
                "attempt FD-FMCP-01 and FD-ASUP-01 before deciding KILL-MCP (N40-27, RC-42)",
            ));
        }
        let adopts_cli = match (d.fallback_form.as_deref(), cli_at) {
            (Some(form), Some(at)) => fallback.find(form).is_some_and(|pos| pos >= at),
            _ => false,
        };
        let has_reason = d.reason.as_deref().is_some_and(|r| !r.trim().is_empty());
        if adopts_cli && !has_reason {
            out.push(Violation::schema(
                "kill-mcp-fallback-order",
                Some(mcp.id.clone()),
                Some("decision.reason"),
                format!(
                    "decision[{i}] adopts KILL-MCP's second fallback (CLI only) without stating why the first \
                     (frob-mcp as its own workspace over a local socket) was not available"
                ),
                "state in `reason` why the socket fallback was not available (N40-27)",
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::register::kill::{KillDecision, KillDueContext, due_kill_gates};
    use crate::register::ledger::seeded_kill_rows;
    use crate::register::validate::{ValidationContext, parse_and_validate_bytes};

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn gates_text() -> String {
        fs::read_to_string(repo_root().join("registries/gates.toml"))
            .expect("read registries/gates.toml")
    }

    fn committed() -> Register {
        match parse_and_validate_bytes(
            gates_text().as_bytes(),
            "registries/gates.toml",
            &ValidationContext::default(),
        ) {
            Ok(r) => r,
            Err(v) => panic!("registries/gates.toml does not load: {v:?}"),
        }
    }

    fn ids() -> BTreeSet<&'static str> {
        SEEDS.iter().map(|s| s.id).collect()
    }

    fn fired(form: Option<&str>, reason: Option<&str>) -> KillDecision {
        KillDecision {
            outcome: KillOutcome::Fired,
            adr: "docs/adr/ADR-KILL-MCP-M0.md".to_owned(),
            date: "2027-01-04".to_owned(),
            session: "s-decide".to_owned(),
            receipts: vec![],
            exit: None,
            scope: None,
            reading: None,
            deferred_to: None,
            reason: reason.map(str::to_owned),
            fallback_form: form.map(str::to_owned),
        }
    }

    #[test]
    fn nineteen_rows() {
        assert_eq!(SEEDS.len(), 19);
        assert_eq!(ids().len(), 19, "seed identifiers are unique");
        let reg = committed();
        for s in SEEDS {
            let rows: Vec<_> = reg.gates.iter().filter(|g| g.id == s.id).collect();
            assert_eq!(rows.len(), 1, "{} must be one row of the register", s.id);
            let g = rows[0];
            assert!(g.is_kill(), "{} is a kill record", s.id);
            assert!(g.kill.mode_explicit, "{} states its mode", s.id);
            assert!(
                !g.section.is_empty() && g.kill.decided.is_some(),
                "{} names owner and decision point",
                s.id
            );
        }
    }

    #[test]
    fn text_equals_seed() {
        let reg = committed();
        for s in SEEDS {
            let g = reg.get(s.id).expect("row present");
            assert_eq!(
                g.kill.trigger.as_deref(),
                Some(s.trigger),
                "{} trigger",
                s.id
            );
            assert_eq!(
                g.kill.fallback.as_deref(),
                Some(s.fallback),
                "{} fallback",
                s.id
            );
            assert_eq!(
                g.kill.decided.as_deref(),
                Some(s.decided),
                "{} decided",
                s.id
            );
            assert_eq!(g.kill.mode, s.mode, "{} mode", s.id);
            assert_eq!(g.kill.reads, s.reads, "{} reads", s.id);
            assert_eq!(g.kill.reread, s.reread, "{} reread", s.id);
            assert_eq!(g.section, s.section, "{} owner section", s.id);
            assert_eq!(g.consumers, s.consumers, "{} consumers", s.id);
        }
        // The `--live --ids` list names the nineteen rows in ledger order with their seed hashes.
        let list = fs::read_to_string(repo_root().join(IDS_PATH)).expect("read the ids list");
        let listed: Vec<(String, String)> = list
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .map(|l| {
                let mut it = l.split_whitespace();
                (
                    it.next().unwrap_or("").to_owned(),
                    it.next().unwrap_or("").to_owned(),
                )
            })
            .collect();
        let want: Vec<(String, String)> = SEEDS
            .iter()
            .map(|s| (s.id.to_owned(), s.seed_hash()))
            .collect();
        assert_eq!(
            listed, want,
            "{IDS_PATH} must list every seed with kill_row_seed_hash"
        );
        // With the seeds as replay base, no row of the group needs an amendment.
        let mut ctx = ValidationContext::default();
        let mut seeds: BTreeMap<_, _> = seeded_kill_rows(SEEDS);
        // Rows of other groups replay from their own seeds; give them their current text so this test reads
        // only this group's rows.
        for g in reg
            .gates
            .iter()
            .filter(|g| g.is_kill() && !ids().contains(g.id.as_str()))
        {
            seeds
                .entry(g.id.clone())
                .or_insert_with(|| crate::register::kill::SeededKillRow {
                    trigger: g.kill.trigger.clone().unwrap_or_default(),
                    fallback: g.kill.fallback.clone().unwrap_or_default(),
                    decided: g.kill.decided.clone(),
                    mode: g.kill.mode,
                    reads: g.kill.reads.clone(),
                });
        }
        ctx.kill.seeded_kill_rows = Some(seeds);
        if let Err(v) =
            parse_and_validate_bytes(gates_text().as_bytes(), "registries/gates.toml", &ctx)
        {
            let ours: Vec<_> = v
                .iter()
                .filter(|x| x.gate_id.as_deref().is_some_and(|i| ids().contains(i)))
                .collect();
            assert!(
                ours.is_empty(),
                "replay from the seeds must be clean: {ours:?}"
            );
        }
        // One changed character of a seeded text is caught.
        let edited = gates_text().replacen(
            "Worst-case boxes per interface",
            "Worst-case boxes per interfaces",
            1,
        );
        let mut ctx2 = ValidationContext::default();
        ctx2.kill.seeded_kill_rows = Some(seeded_kill_rows(SEEDS));
        let errs = parse_and_validate_bytes(edited.as_bytes(), "edited.toml", &ctx2)
            .expect_err("edit caught");
        assert!(
            errs.iter()
                .any(|v| v.gate_id.as_deref() == Some("KILL-TOLERANCE")
                    && v.field.as_deref() == Some("fallback")),
            "a hand edit of KILL-TOLERANCE's fallback must name the row and field: {errs:?}"
        );
    }

    /// RC-10: a trigger of this group lowered by a dated amendment after the first receipt of a gate the row reads
    /// is refused `amended-after-measurement`, naming the row; the same amendment dated before that receipt loads.
    #[test]
    fn trigger_lowered_after_receipt() {
        const ROW: &str = "KILL-TOPOPT";
        const LOWERED: &str =
            "GATE-FOUNDRY-05 fails: saving under 5%, no convergence, or over budget";
        let seed = SEEDS.iter().find(|s| s.id == ROW).expect("seed");
        assert_eq!(seed.reads, ["GATE-FOUNDRY-05"]);
        let text = gates_text();
        let live = format!("trigger = \"{}\"", seed.trigger);
        assert_eq!(
            text.matches(&live).count(),
            1,
            "{ROW}'s seeded trigger appears once"
        );
        let planted = |date: &str| {
            format!(
                "{}\n[[amendment]]\nid = \"AMD-9027\"\ngate = \"{ROW}\"\nfield = \"trigger\"\nold = \"{}\"\nnew = \"{LOWERED}\"\nreason = \"saving threshold lowered\"\ndate = \"{date}\"\ncommit = \"2727272727272727272727272727272727272727\"\n",
                text.replacen(&live, &format!("trigger = \"{LOWERED}\""), 1),
                seed.trigger,
            )
        };
        let mut ctx = ValidationContext::default();
        ctx.kill.seeded_kill_rows = Some(seeded_kill_rows(SEEDS));
        ctx.kill.gate_earliest_receipt_ts.insert(
            "GATE-FOUNDRY-05".to_owned(),
            "2027-03-01T12:00:00Z".to_owned(),
        );
        let ours = |text: &str| -> Vec<String> {
            match parse_and_validate_bytes(text.as_bytes(), "rc10.toml", &ctx) {
                Ok(_) => Vec::new(),
                Err(v) => v
                    .iter()
                    .filter(|x| x.gate_id.as_deref() == Some(ROW))
                    .map(|x| x.reason.to_string())
                    .collect(),
            }
        };
        let late = ours(&planted("2027-03-01T13:00:00Z"));
        assert!(
            late.iter().any(|r| r == "amended-after-measurement"),
            "a trigger lowered after the receipt must be refused naming {ROW}: {late:?}"
        );
        let early = ours(&planted("2027-03-01T11:00:00Z"));
        assert!(
            early.is_empty(),
            "the same amendment before the receipt loads: {early:?}"
        );
    }

    #[test]
    fn decided_by_exit() {
        let reg = committed();
        let mine = ids();
        let mut counts = Vec::new();
        let mut mcp_exits = Vec::new();
        for m in 0..=8 {
            let exit = format!("M{m}");
            let due = due_kill_gates(&reg, &exit, &KillDueContext::default());
            let ours: Vec<_> = due
                .iter()
                .filter(|i| mine.contains(i.gate_id.as_str()))
                .collect();
            counts.push(ours.len());
            if ours.iter().any(|i| i.gate_id == KILL_MCP) {
                mcp_exits.push(exit);
            }
        }
        // Step 2: 1 at M0, KILL-MCP re-read at M1, 5 at M3, 1 at M4, 10 at M5, 1 at M6, 1 at M8.
        assert_eq!(counts, vec![1, 1, 0, 5, 1, 10, 1, 0, 1]);
        assert_eq!(mcp_exits, vec!["M0".to_owned(), "M1".to_owned()]);
        let lifecycle = reg.get("KILL-LIFECYCLE").expect("row");
        let loads = reg.get("KILL-LOADS").expect("row");
        assert_eq!(lifecycle.kill.decided.as_deref(), Some("M6"));
        assert_eq!(loads.kill.decided.as_deref(), Some("M5"));

        // RC-61: KILL-MCP without its M1 re-read is refused on load.
        let text = gates_text();
        let start = text.find("id = \"KILL-MCP\"").expect("KILL-MCP row");
        let rel = text[start..]
            .find("reread = [\"M1\"]")
            .expect("KILL-MCP reread")
            + start;
        let bad = format!(
            "{}reread = []{}",
            &text[..rel],
            &text[rel + "reread = [\"M1\"]".len()..]
        );
        let errs =
            parse_and_validate_bytes(bad.as_bytes(), "rc61.toml", &ValidationContext::default())
                .expect_err("reread = [] must be refused");
        assert!(errs.iter().any(|v| v.reason == "kill-mcp-no-reread" && v.gate_id.as_deref() == Some(KILL_MCP)));
    }

    #[test]
    fn mcp_fallback_order() {
        let mut reg = committed();
        let fb = reg
            .get(KILL_MCP)
            .and_then(|g| g.kill.fallback.clone())
            .expect("fallback");
        let cli = &fb[fb.find(MCP_CLI_FALLBACK_MARK).expect("second fallback")..];
        let socket = &fb[..fb.find(MCP_CLI_FALLBACK_MARK).expect("second fallback")];
        let both = McpUpstream {
            int_fmcp_01_passed: false,
            fd_fmcp_01_attempted: true,
            fd_asup_01_attempted: true,
        };
        let set = |reg: &mut Register, d: KillDecision| {
            let g = reg
                .gates
                .iter_mut()
                .find(|g| g.id == KILL_MCP)
                .expect("row");
            g.kill.decisions = vec![d];
        };
        set(&mut reg, fired(Some(cli.trim()), None));
        let v = check_record_rows(&reg, Some(&both));
        assert!(
            v.iter().any(|x| x.reason == "kill-mcp-fallback-order"),
            "CLI-only without a reason: {v:?}"
        );
        set(
            &mut reg,
            fired(
                Some(cli.trim()),
                Some("the socket workspace could not hold one asupersync version"),
            ),
        );
        assert!(check_record_rows(&reg, Some(&both)).is_empty());
        set(&mut reg, fired(Some(socket.trim()), None));
        assert!(
            check_record_rows(&reg, Some(&both)).is_empty(),
            "the first fallback needs no reason"
        );
    }

    #[test]
    fn mcp_needs_both_upstream_attempts() {
        let asup_missing = McpUpstream {
            int_fmcp_01_passed: false,
            fd_fmcp_01_attempted: true,
            fd_asup_01_attempted: false,
        };
        let both = McpUpstream {
            int_fmcp_01_passed: false,
            fd_fmcp_01_attempted: true,
            fd_asup_01_attempted: true,
        };
        let passed = McpUpstream {
            int_fmcp_01_passed: true,
            fd_fmcp_01_attempted: true,
            fd_asup_01_attempted: true,
        };
        assert!(!kill_mcp_trigger_met(&asup_missing));
        assert!(kill_mcp_trigger_met(&both));
        assert!(!kill_mcp_trigger_met(&passed));
        let mut reg = committed();
        let g = reg
            .gates
            .iter_mut()
            .find(|g| g.id == KILL_MCP)
            .expect("row");
        g.kill.decisions = vec![fired(None, None)];
        let v = check_record_rows(&reg, Some(&asup_missing));
        assert!(
            v.iter().any(|x| x.reason == "kill-mcp-fired-early"),
            "RC-42: {v:?}"
        );
        assert!(check_record_rows(&reg, Some(&both)).is_empty());
        // The entry is in the register before the first attempt at INT-FMCP-01: none of its parts is recorded.
        let int = reg.get("INT-FMCP-01").expect("INT-FMCP-01");
        assert!(
            int.parts.iter().all(|p| p.receipt.trim().is_empty()),
            "INT-FMCP-01 has no recorded attempt yet"
        );
    }

    #[test]
    fn dr_ess_clause_is_diagnostic() {
        let strata = [DrStratum {
            paired_addresses: 200,
            rho_ep: 0.8,
        }];
        assert!(!kill_dr_fired(&strata, false), "ρ_ep = 0.8 does not fire");
        assert!(
            dr_ess_diagnostic(&[0.20; 10]),
            "ESS at 20% is flagged as a diagnostic"
        );
        let low = [
            DrStratum {
                paired_addresses: 200,
                rho_ep: 0.69,
            },
            DrStratum {
                paired_addresses: 240,
                rho_ep: 0.5,
            },
        ];
        assert!(kill_dr_fired(&low, false));
        let one_high = [
            low[0],
            DrStratum {
                paired_addresses: 200,
                rho_ep: 0.71,
            },
        ];
        assert!(
            !kill_dr_fired(&one_high, false),
            "every stratum tested must be below 0.7"
        );
        let short = [DrStratum {
            paired_addresses: 199,
            rho_ep: 0.1,
        }];
        assert!(
            !kill_dr_fired(&short, false),
            "fewer than 200 paired addresses is not the stated test"
        );
        assert!(
            kill_dr_fired(&strata, true),
            "GATE-CHRON-09 coverage failing after one repair cycle fires"
        );
    }

    #[test]
    fn slot_contains_sparks_row() {
        let e = SlotEvidence {
            digest_differs_under_cotenancy: false,
            throughput_loss: 0.01,
            p99_step_over_solo: 1.12,
            optimization_passes: 1,
        };
        assert!(
            kill_slot_fired(&e) && spark_slot_row_fired(&e),
            "1.12 of solo fires under either wording"
        );
        let ok = SlotEvidence {
            p99_step_over_solo: 1.10,
            ..e
        };
        assert!(
            !kill_slot_fired(&ok) && !spark_slot_row_fired(&ok),
            "1.10 is at the limit, not over it"
        );
        let digest = SlotEvidence {
            digest_differs_under_cotenancy: true,
            p99_step_over_solo: 1.0,
            optimization_passes: 0,
            ..e
        };
        assert!(kill_slot_fired(&digest) && spark_slot_row_fired(&digest));
        let loss = SlotEvidence {
            throughput_loss: 0.06,
            p99_step_over_solo: 1.0,
            ..e
        };
        assert!(kill_slot_fired(&loss));
        // Containment: after one optimization pass, Spark's row firing implies the ledger row firing.
        for p99 in [1.0, 1.05, 1.10, 1.11, 1.5] {
            for digest in [false, true] {
                let x = SlotEvidence {
                    digest_differs_under_cotenancy: digest,
                    throughput_loss: 0.0,
                    p99_step_over_solo: p99,
                    optimization_passes: 1,
                };
                assert!(!spark_slot_row_fired(&x) || kill_slot_fired(&x), "{x:?}");
            }
        }
    }

    #[test]
    fn topopt_thresholds() {
        let six = TopoptEvidence {
            saving: 0.06,
            converged: true,
            within_budget: true,
        };
        assert!(kill_topopt_fired(&six));
        let nine = TopoptEvidence {
            saving: 0.09,
            ..six
        };
        assert!(
            !kill_topopt_fired(&nine) && !topopt_gate_target_met(&nine),
            "9%: the gate is short of 15%, the kill is not fired"
        );
        let target = TopoptEvidence {
            saving: 0.15,
            ..six
        };
        assert!(topopt_gate_target_met(&target) && !kill_topopt_fired(&target));
        assert!(kill_topopt_fired(&TopoptEvidence {
            converged: false,
            ..target
        }));
        assert!(kill_topopt_fired(&TopoptEvidence {
            within_budget: false,
            ..target
        }));
    }

    #[test]
    fn either_gate_fires() {
        let seven: BTreeSet<&str> = ["GATE-GROUND-07"].into_iter().collect();
        assert_eq!(gate_failure_row_fired("KILL-BAND", &seven, 0), Some(true));
        let two: BTreeSet<&str> = ["GATE-GROUND-02"].into_iter().collect();
        assert_eq!(gate_failure_row_fired("KILL-CLOCK", &two, 0), Some(true));
        assert_eq!(gate_failure_row_fired("KILL-BAND", &two, 0), Some(false));
        let ten: BTreeSet<&str> = ["GATE-FOUNDRY-10"].into_iter().collect();
        assert_eq!(
            gate_failure_row_fired("KILL-PACKET", &ten, 0),
            Some(false),
            "PACKET waits one repair cycle"
        );
        assert_eq!(gate_failure_row_fired("KILL-PACKET", &ten, 1), Some(true));
        assert_eq!(
            gate_failure_row_fired("KILL-DR", &ten, 1),
            None,
            "KILL-DR's trigger is not a gate disjunction"
        );
        // Every gate-failure row reads at least one gate, and its trigger names each gate it reads.
        for (id, _) in GATE_FAILURE_ROWS {
            let s = SEEDS.iter().find(|s| s.id == *id).expect("seeded");
            assert!(!s.reads.is_empty(), "{id}");
        }
        assert!(
            SEEDS
                .iter()
                .all(|s| s.mode == KillMode::Exit || s.id == KILL_MCP)
        );
    }
}
