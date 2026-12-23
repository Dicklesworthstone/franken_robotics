#![deny(unsafe_code)]

//! Doctrine rules D-6 (Moonshot cap of four), D-10 (pilot and speedup ceiling),
//! and D-17 (generic comparator; ties ship generic) (`N10a-02`, §9, `GATE-GAUNT-08`, `GATE-GAUNT-09`).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr printing (rule L-7).

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use frob_core::evidence::DetClass;
use frob_core::id::hash_blob;
use frob_core::registry::ev_matrix::{EV_MATRIX_REL, QueueState};
use frob_core::stack::{BUILD_IDENTITY_MODE, BUILT_UNDER};

use crate::constructions::{
    CONSTRUCTIONS_PATH, ConstructionRegister, detect_current_milestone, detect_exited_milestones,
    load_constructions,
};
use crate::gates_v0::GateRegistry;
use crate::pilots::schema::{PILOTS_PATH, PilotRegister, parse_register_raw};
use crate::tiers::receipt::{
    GAUNTLET_RECEIPT_SCHEMA, GauntletReceipt, ReceiptCounts, ReceiptEntry, ReceiptError,
    ReceiptMeasured, write_receipt,
};
use crate::tiers::{Site, Tier};

pub mod d10;
pub mod d17;
pub mod d4_d9;
pub mod d6;

pub use d6::{CapExceeded, MAX_MOONSHOT_CAP, moonshot_cap};

/// Typed finding reason emitted by D-6, D-10, and D-17 checks (`N10a-02`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DoctrineReason {
    // D-6
    D6SecondQueueFile,
    D6CapExceeded,
    D6CapAboveFour,
    D6RecordIncomplete,
    D6MissingKillGateAndFallback,
    D6FeatureFlagOnByDefault,
    D6ActiveMissingExpiryGate,
    D6ActiveMissingPilot,
    D6ActiveUnknownPilot,
    D6ActivePilotMissingFalsifier,
    D6ActivationProtocolAfterResult,
    D6FalsifiedItemActive,
    D6QueuePilotBookkeepingMismatch,
    D6MoonshotOnCriticalPath,
    // D-10
    D10MissingPilotList,
    D10UnknownPilot,
    D10PilotFieldMissing,
    D10UnknownKillGate,
    D10CeilingChangedAfterResult,
    D10FundedPackageMissingPassingPilot,
    D10MissingBaseline,
    D10InvalidCeilingDomain,
    D10ClaimExceedsCeiling,
    D10NestedFactorWorkSets,
    // D-17
    D17MissingComparator,
    D17ComparatorNotInArms,
    D17UnequalArmResources,
    D17TieMustShipGeneric,
}

impl DoctrineReason {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::D6SecondQueueFile => "d6.second-queue-file",
            Self::D6CapExceeded => "d6.moonshot-cap-exceeded",
            Self::D6CapAboveFour => "d6.moonshot-cap-above-four",
            Self::D6RecordIncomplete => "d6.record-incomplete",
            Self::D6MissingKillGateAndFallback => "d6.missing-kill-gate-and-fallback",
            Self::D6FeatureFlagOnByDefault => "d6.feature-flag-on-by-default",
            Self::D6ActiveMissingExpiryGate => "d6.active-missing-expiry-gate",
            Self::D6ActiveMissingPilot => "d6.active-missing-pilot",
            Self::D6ActiveUnknownPilot => "d6.active-unknown-pilot",
            Self::D6ActivePilotMissingFalsifier => "d6.active-pilot-missing-falsifier",
            Self::D6ActivationProtocolAfterResult => "d6.activation-protocol-after-result",
            Self::D6FalsifiedItemActive => "d6.falsified-item-active",
            Self::D6QueuePilotBookkeepingMismatch => "d6.queue-pilot-bookkeeping-mismatch",
            Self::D6MoonshotOnCriticalPath => "d6.moonshot-on-critical-path",
            Self::D10MissingPilotList => "d10.missing-pilot-list",
            Self::D10UnknownPilot => "d10.unknown-pilot",
            Self::D10PilotFieldMissing => "d10.pilot-field-missing",
            Self::D10UnknownKillGate => "d10.unknown-kill-gate",
            Self::D10CeilingChangedAfterResult => "d10.ceiling-changed-after-result",
            Self::D10FundedPackageMissingPassingPilot => "d10.funded-package-missing-passing-pilot",
            Self::D10MissingBaseline => "d10.missing-baseline",
            Self::D10InvalidCeilingDomain => "d10.invalid-ceiling-domain",
            Self::D10ClaimExceedsCeiling => "d10.claim-exceeds-ceiling",
            Self::D10NestedFactorWorkSets => "d10.nested-factor-work-sets",
            Self::D17MissingComparator => "d17.missing-generic-comparator",
            Self::D17ComparatorNotInArms => "d17.comparator-not-in-arms",
            Self::D17UnequalArmResources => "d17.unequal-arm-resources",
            Self::D17TieMustShipGeneric => "d17.tie-must-ship-generic",
        }
    }
}

impl fmt::Display for DoctrineReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One typed finding emitted by a D-6, D-10, or D-17 doctrine check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctrineFinding {
    pub subject: String,
    pub field: String,
    pub reason: DoctrineReason,
    pub detail: String,
}

impl fmt::Display for DoctrineFinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] {} ({}): {}",
            self.reason, self.subject, self.field, self.detail
        )
    }
}

/// BLAKE3 content hashes of every registry read during a D-6/D-10/D-17 funding check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryHashes {
    pub ev_matrix_blake3: String,
    pub constructions_blake3: String,
    pub pilots_blake3: String,
    pub speed_comparisons_blake3: Option<String>,
    pub method_experiments_blake3: Option<String>,
}

/// Full tree report produced by [`check_funding_tree`] across D-6, D-10, and D-17.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctrineFundingReport {
    pub milestone: u32,
    pub cap: usize,
    pub active_moonshots: usize,
    pub queue_items: usize,
    pub hashes: RegistryHashes,
    pub d6_findings: Vec<DoctrineFinding>,
    pub d10_findings: Vec<DoctrineFinding>,
    pub d17_findings: Vec<DoctrineFinding>,
    pub pending_pilots: Vec<String>,
    pub pending_comparators: Vec<String>,
    pub critical_path: d6::CriticalPathOutcome,
    pub moonshot_table: String,
    pub comparator_table: String,
}

impl DoctrineFundingReport {
    /// Total failing findings across D-6 (registry/queue), D-10, and D-17.
    #[must_use]
    pub fn total_registry_findings(&self) -> usize {
        self.d6_findings.len() + self.d10_findings.len() + self.d17_findings.len()
    }

    /// True iff D-6 (queue), D-10, and D-17 produced zero registry findings.
    #[must_use]
    pub fn registries_ok(&self) -> bool {
        self.total_registry_findings() == 0
    }

    /// Deterministic one-line summary + findings block for `--nocapture` and E2E scripts.
    #[must_use]
    pub fn format_summary(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "doctrine_funding_summary: milestone=M{} active_moonshots={} cap={} queue_items={} d6_failing={} d10_failing={} d17_failing={} ev_matrix_blake3={} constructions_blake3={} pilots_blake3={}",
            self.milestone,
            self.active_moonshots,
            self.cap,
            self.queue_items,
            self.d6_findings.len(),
            self.d10_findings.len(),
            self.d17_findings.len(),
            self.hashes.ev_matrix_blake3,
            self.hashes.constructions_blake3,
            self.hashes.pilots_blake3,
        ));
        if let Some(ref h) = self.hashes.speed_comparisons_blake3 {
            out.push_str(&format!(" speed_comparisons_blake3={h}"));
        }
        if let Some(ref h) = self.hashes.method_experiments_blake3 {
            out.push_str(&format!(" method_experiments_blake3={h}"));
        }
        out.push('\n');
        for f in self
            .d6_findings
            .iter()
            .chain(self.d10_findings.iter())
            .chain(self.d17_findings.iter())
        {
            out.push_str(&format!("  FAIL {f}\n"));
        }
        match &self.critical_path {
            d6::CriticalPathOutcome::Skipped { notice, .. } => {
                out.push_str(&format!("  NOTE {notice}\n"));
            }
            d6::CriticalPathOutcome::Checked {
                exits_checked,
                violations,
                ..
            } => {
                out.push_str(&format!(
                    "  CRITICAL_PATH exits_checked={} violations={}\n",
                    exits_checked.len(),
                    violations.len()
                ));
                for v in violations {
                    out.push_str(&format!("  CRITICAL_PATH_VIOLATION {v}\n"));
                }
            }
        }
        out
    }

    /// Combined deterministic status report printing both the Moonshot queue table and the
    /// generic-comparator table (`N10a-02` AC8).
    #[must_use]
    pub fn format_status_report(&self) -> String {
        let mut out = String::new();
        out.push_str("# Doctrine D-6 / D-10 / D-17 Status Report\n\n");
        out.push_str(&format!(
            "- Milestone: `M{}`\n- `{EV_MATRIX_REL}`: `blake3:{}`\n- `{CONSTRUCTIONS_PATH}`: `blake3:{}`\n- `{PILOTS_PATH}`: `blake3:{}`\n\n",
            self.milestone,
            self.hashes.ev_matrix_blake3,
            self.hashes.constructions_blake3,
            self.hashes.pilots_blake3,
        ));
        out.push_str(&self.moonshot_table);
        out.push('\n');
        out.push_str(&self.comparator_table);
        out
    }
}

/// Evaluate D-6, D-10, and D-17 across all registries under `root` (`N10a-02`).
pub fn check_funding_tree(root: &Path, cap: usize) -> Result<DoctrineFundingReport, String> {
    let exited = detect_exited_milestones(root);
    let milestone = detect_current_milestone(root, &exited);

    let (ev_matrix, ev_bytes) = d6::load_ev_matrix_with_bytes(root)?;
    let ev_matrix_blake3 = hash_blob(&ev_bytes).to_hex();

    let constructions: ConstructionRegister =
        load_constructions(root).map_err(|e| e.to_string())?;
    let constructions_blake3 = constructions.content_blake3.clone();

    let pilots_path = root.join(PILOTS_PATH);
    let pilots_bytes = fs::read(&pilots_path)
        .map_err(|e| format!("failed to read `{}`: {e}", pilots_path.display()))?;
    let pilots_blake3 = hash_blob(&pilots_bytes).to_hex();
    let pilots: PilotRegister =
        parse_register_raw(&pilots_bytes, PILOTS_PATH).map_err(|e| e.to_string())?;

    let gates = GateRegistry::load(root).ok();
    let previous_pilots = d10::load_previous_pilots(root)?;

    let d6_findings = d6::check_moonshot_queue(root, &ev_matrix.moonshot_queue, &pilots, cap);

    let d10_opts = d10::D10Options {
        current_milestone: milestone,
        strict_pilots: false,
    };
    let d10_cons =
        d10::check_construction_pilots(&constructions, &pilots, gates.as_ref(), d10_opts);
    let mut d10_findings = d10_cons.findings;
    d10_findings.extend(d10::check_pilot_records(
        &pilots,
        previous_pilots.as_ref(),
        gates.as_ref(),
    ));

    let (speed_comparisons_blake3, speed_findings) =
        match d10::load_optional_speed_comparisons(root)? {
            Some((comps, bytes)) => {
                let h = hash_blob(&bytes).to_hex();
                let mut f = Vec::new();
                for comp in &comps {
                    if let Err(errs) = d10::check_speed_comparison(comp) {
                        f.extend(errs);
                    }
                }
                (Some(h), f)
            }
            None => (None, Vec::new()),
        };
    d10_findings.extend(speed_findings);

    let d17_opts = d17::D17Options {
        current_milestone: milestone,
        strict_comparators: false,
    };
    let d17_cons = d17::check_construction_comparators(&constructions, gates.as_ref(), d17_opts);
    let mut d17_findings = d17_cons.findings;

    let (method_experiments_blake3, experiments) =
        match d17::load_optional_method_experiments(root)? {
            Some((exps, bytes)) => {
                let h = hash_blob(&bytes).to_hex();
                d17_findings.extend(d17::check_method_experiments(&exps));
                (Some(h), exps)
            }
            None => (None, Vec::new()),
        };

    let critical_path = d6::check_critical_path(root)?;

    let active_moonshots = ev_matrix
        .moonshot_queue
        .iter()
        .filter(|q| q.state == QueueState::Active)
        .count();
    let moonshot_table = d6::format_moonshot_table(&ev_matrix.moonshot_queue, cap);
    let comparator_table = d17::format_comparator_table(&constructions, &experiments);

    Ok(DoctrineFundingReport {
        milestone,
        cap,
        active_moonshots,
        queue_items: ev_matrix.moonshot_queue.len(),
        hashes: RegistryHashes {
            ev_matrix_blake3,
            constructions_blake3,
            pilots_blake3,
            speed_comparisons_blake3,
            method_experiments_blake3,
        },
        d6_findings,
        d10_findings,
        d17_findings,
        pending_pilots: d10_cons.pending_pilots,
        pending_comparators: d17_cons.pending_comparators,
        critical_path,
        moonshot_table,
        comparator_table,
    })
}

/// Write a hash-named G0 Gauntlet receipt (`frob.gauntlet.receipt/1`, `N38a-02`) naming the
/// commit and the BLAKE3 content hashes of every registry read (`N10a-02` Technical Approach).
pub fn write_doctrine_funding_receipt(
    root: &Path,
    receipts_dir: &Path,
    report: &DoctrineFundingReport,
    include_critical_path_in_outcome: bool,
    wall_ms: u64,
    session: &str,
) -> Result<(GauntletReceipt, PathBuf, String), ReceiptError> {
    let (commit, dirty) = git_commit_and_dirty_ro(root);
    let toolchain = read_toolchain_channel(root);
    let fingerprint = host_fingerprint_hex();
    let profile = if cfg!(debug_assertions) {
        "debug".to_owned()
    } else {
        "release".to_owned()
    };

    let cp_fail = include_critical_path_in_outcome
        && matches!(
            &report.critical_path,
            d6::CriticalPathOutcome::Checked { violations, .. } if !violations.is_empty()
        );
    let d6_ok = report.d6_findings.is_empty() && !cp_fail;
    let d10_ok = report.d10_findings.is_empty();
    let d17_ok = report.d17_findings.is_empty();

    let mut entries = vec![
        ReceiptEntry {
            id: "doctrine:d6".to_owned(),
            site: Site::Host,
            outcome: if d6_ok { "pass" } else { "fail" }.to_owned(),
            measured: Some(ReceiptMeasured {
                class: None,
                parity: None,
                name: "ev_matrix_blake3".to_owned(),
                value: report.hashes.ev_matrix_blake3.clone(),
                unit: "blake3".to_owned(),
                threshold: format!(
                    "active_moonshots={} cap={} queue_items={} failing=0",
                    report.active_moonshots, report.cap, report.queue_items
                ),
            }),
            first_diff: report
                .d6_findings
                .first()
                .map(ToString::to_string)
                .or_else(|| {
                    if !cp_fail {
                        return None;
                    }
                    match &report.critical_path {
                        d6::CriticalPathOutcome::Checked { violations, .. } => {
                            violations.first().map(ToString::to_string)
                        }
                        d6::CriticalPathOutcome::Skipped { .. } => None,
                    }
                }),
            determinism: Some(DetClass::D0Exact),
            synthetic: false,
            reduced: None,
        },
        ReceiptEntry {
            id: "doctrine:d10".to_owned(),
            site: Site::Host,
            outcome: if d10_ok { "pass" } else { "fail" }.to_owned(),
            measured: Some(ReceiptMeasured {
                class: None,
                parity: None,
                name: "pilots_blake3".to_owned(),
                value: report.hashes.pilots_blake3.clone(),
                unit: "blake3".to_owned(),
                threshold: format!(
                    "constructions_blake3={} pending_pilots={} failing=0",
                    report.hashes.constructions_blake3,
                    report.pending_pilots.len()
                ),
            }),
            first_diff: report.d10_findings.first().map(ToString::to_string),
            determinism: Some(DetClass::D0Exact),
            synthetic: false,
            reduced: None,
        },
        ReceiptEntry {
            id: "doctrine:d17".to_owned(),
            site: Site::Host,
            outcome: if d17_ok { "pass" } else { "fail" }.to_owned(),
            measured: Some(ReceiptMeasured {
                class: None,
                parity: None,
                name: "constructions_blake3".to_owned(),
                value: report.hashes.constructions_blake3.clone(),
                unit: "blake3".to_owned(),
                threshold: format!(
                    "pending_comparators={} failing=0",
                    report.pending_comparators.len()
                ),
            }),
            first_diff: report.d17_findings.first().map(ToString::to_string),
            determinism: Some(DetClass::D0Exact),
            synthetic: false,
            reduced: None,
        },
    ];

    if let Some(ref h) = report.hashes.speed_comparisons_blake3 {
        entries.push(ReceiptEntry {
            id: "doctrine:d10:speed_comparisons".to_owned(),
            site: Site::Host,
            outcome: if d10_ok { "pass" } else { "fail" }.to_owned(),
            measured: Some(ReceiptMeasured {
                class: None,
                parity: None,
                name: "speed_comparisons_blake3".to_owned(),
                value: h.clone(),
                unit: "blake3".to_owned(),
                threshold: "failing=0".to_owned(),
            }),
            first_diff: report.d10_findings.first().map(ToString::to_string),
            determinism: Some(DetClass::D0Exact),
            synthetic: false,
            reduced: None,
        });
    }
    if let Some(ref h) = report.hashes.method_experiments_blake3 {
        entries.push(ReceiptEntry {
            id: "doctrine:d17:method_experiments".to_owned(),
            site: Site::Host,
            outcome: if d17_ok { "pass" } else { "fail" }.to_owned(),
            measured: Some(ReceiptMeasured {
                class: None,
                parity: None,
                name: "method_experiments_blake3".to_owned(),
                value: h.clone(),
                unit: "blake3".to_owned(),
                threshold: "failing=0".to_owned(),
            }),
            first_diff: report.d17_findings.first().map(ToString::to_string),
            determinism: Some(DetClass::D0Exact),
            synthetic: false,
            reduced: None,
        });
    }

    let pass = entries.iter().filter(|e| e.outcome == "pass").count() as u64;
    let fail = entries.iter().filter(|e| e.outcome != "pass").count() as u64;
    let counts = ReceiptCounts {
        known_answers: None,
        pass,
        fail,
        refused: 0,
        skipped: u64::from(matches!(
            report.critical_path,
            d6::CriticalPathOutcome::Skipped { .. }
        )),
        obligations: (report.pending_pilots.len() + report.pending_comparators.len()) as u64,
    };

    let receipt = GauntletReceipt {
        schema: GAUNTLET_RECEIPT_SCHEMA.to_owned(),
        tier: Tier::G0Laws,
        filter: "d6 d10 d17".to_owned(),
        commit,
        dirty,
        toolchain,
        fingerprint,
        seed: 0,
        profile,
        started: utc_now_iso8601(),
        wall_ms,
        entries,
        controls: Vec::new(),
        gates: Vec::new(),
        counts,
        session: session.to_owned(),
        stack_receipt: BUILT_UNDER.receipt.to_string(),
        stack_dev: BUILT_UNDER.dev,
        build_identity: BUILD_IDENTITY_MODE.to_owned(),
        planted: frob_core::planted::active_spec().map(str::to_owned),
    };

    let (path, hash) = write_receipt(receipts_dir, &receipt)?;
    Ok((receipt, path, hash))
}

fn git_commit_and_dirty_ro(root: &Path) -> (String, bool) {
    let head = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_owned());
    let dirty = Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=no"])
        .current_dir(root)
        .output()
        .ok()
        .is_some_and(|o| o.status.success() && !o.stdout.is_empty());
    (head, dirty)
}

fn read_toolchain_channel(root: &Path) -> String {
    let tc_path = root.join("rust-toolchain.toml");
    if let Ok(text) = fs::read_to_string(&tc_path) {
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("channel")
                && let Some((_, rhs)) = rest.split_once('=')
            {
                let v = rhs.trim().trim_matches('"').trim_matches('\'');
                if !v.is_empty() {
                    return v.to_owned();
                }
            }
        }
    }
    "unknown".to_owned()
}

fn host_fingerprint_hex() -> String {
    let raw = format!(
        "os={} arch={} family={}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::env::consts::FAMILY
    );
    hash_blob(raw.as_bytes()).to_hex()
}

fn utc_now_iso8601() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let h = rem / 3_600;
    let m = (rem % 3_600) / 60;
    let s = rem % 60;
    let z = days as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = if mo <= 2 { y + 1 } else { y };
    format!("{yr:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}
