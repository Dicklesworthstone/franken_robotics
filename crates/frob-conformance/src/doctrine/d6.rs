#![deny(unsafe_code)]

//! Doctrine D-6 checks: Moonshot cap of four, single-file queue rule, record completeness,
//! activation-needs-registered-pilot, queue-vs-pilot bookkeeping agreement, and critical-path
//! isolation (`N10a-02`, §9 D-6, `NAB-21`, `N40-05`, `N41-09`).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr printing (rule L-7).

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use crate::e2e::json::{self, JsonValue};
use frob_core::registry::ev_matrix::{
    EV_MATRIX_REL, EvMatrix, MOONSHOT_CAP, MOONSHOT_QUEUE_LEN, MoonshotQueueItem, QueueState,
    load as load_ev_matrix,
};
use frob_core::registry::toml::{self, Value as TomlValue};

use crate::doctrine::{DoctrineFinding, DoctrineReason};
use crate::ev_matrix::find_second_queue_copies;
use crate::pilots::schema::{PilotRecord, PilotRegister, PilotStatus, PilotTier};

/// Tracker export path scanned for critical-path Moonshot violations (`N10a-02` §2c).
pub const BEAD_GRAPH_REL: &str = ".beads/issues.jsonl";

/// Environment variable overriding the bead-graph export path for scratch/E2E runs.
pub const BEAD_GRAPH_ENV: &str = "FROB_BEAD_GRAPH";

/// Milestones whose exit reviews define the critical path (`N10a-02` §2c: M0..M5 and M7;
/// M6 and M8 are the frontier milestones and are excluded).
pub const CRITICAL_PATH_MILESTONES: &[&str] = &["M0", "M1", "M2", "M3", "M4", "M5", "M7"];

/// Hard doctrine D-6 maximum cap on concurrently active Moonshot (`[M]`) items.
pub const MAX_MOONSHOT_CAP: usize = MOONSHOT_CAP;

/// Stable Moonshot queue identifier (`"MQ-01"`..`"MQ-21"`).
pub type Id = String;

/// Error returned by [`moonshot_cap`] when the active count exceeds `cap` or when `cap > 4`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapExceeded {
    /// Requested cap passed to [`moonshot_cap`].
    pub cap: usize,
    /// Doctrine D-6 maximum (`4`).
    pub max_cap: usize,
    /// Sorted identifiers of all queue records currently with `state = "active"`.
    pub active: Vec<Id>,
    /// True iff `cap > MAX_MOONSHOT_CAP` (raising the cap above 4 requires amending D-6).
    pub cap_too_high: bool,
}

impl fmt::Display for CapExceeded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.cap_too_high {
            write!(
                f,
                "moonshot cap {} exceeds doctrine D-6 maximum of {} (raising the cap requires amending D-6)",
                self.cap, self.max_cap
            )
        } else {
            write!(
                f,
                "moonshot cap exceeded: {} active item(s) exceed cap of {} ({})",
                self.active.len(),
                self.cap,
                self.active.join(", ")
            )
        }
    }
}

impl std::error::Error for CapExceeded {}

/// The single workspace-wide D-6 Moonshot cap predicate (`N10a-02` §2a, `N40-05` step 11, `N41-09`).
///
/// - Rejects any `cap > 4` regardless of queue contents (raising the cap requires amending D-6;
///   an owner ADR for `OPEN-PROG-5` may only lower it to `0..=4`).
/// - Counts records with `state == QueueState::Active`; fails with [`CapExceeded`] naming every
///   active item identifier when `active.len() > cap`.
pub fn moonshot_cap(queue: &[MoonshotQueueItem], cap: usize) -> Result<(), CapExceeded> {
    let mut active: Vec<Id> = queue
        .iter()
        .filter(|q| q.state == QueueState::Active)
        .map(|q| q.id.clone())
        .collect();
    active.sort();
    if cap > MAX_MOONSHOT_CAP {
        return Err(CapExceeded {
            cap,
            max_cap: MAX_MOONSHOT_CAP,
            active,
            cap_too_high: true,
        });
    }
    if active.len() > cap {
        return Err(CapExceeded {
            cap,
            max_cap: MAX_MOONSHOT_CAP,
            active,
            cap_too_high: false,
        });
    }
    Ok(())
}

/// Passing D-6 Moonshot cap summary returned by [`moonshot_cap_status`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoonshotCapStatus {
    /// Sorted identifiers of all queue records currently with `state = "active"`.
    pub active: Vec<Id>,
    /// Hard Doctrine D-6 cap (`4`).
    pub cap: usize,
}

/// Evaluate the workspace-wide D-6 Moonshot cap at the doctrine maximum and return both the
/// sorted active identifiers and the cap so callers (such as exit reporting) hold no second
/// counter or cap constant.
pub fn moonshot_cap_status(queue: &[MoonshotQueueItem]) -> Result<MoonshotCapStatus, CapExceeded> {
    moonshot_cap(queue, MAX_MOONSHOT_CAP)?;
    let mut active: Vec<Id> = queue
        .iter()
        .filter(|q| q.state == QueueState::Active)
        .map(|q| q.id.clone())
        .collect();
    active.sort();
    Ok(MoonshotCapStatus {
        active,
        cap: MAX_MOONSHOT_CAP,
    })
}

/// Collect all Cargo features enabled in `[features] default = [...]` across the root manifest
/// and `crates/*/Cargo.toml` under `root`.
///
/// Returns a map `feature_name -> sorted list of relative Cargo.toml paths` that enable it by default.
pub fn default_enabled_cargo_features(root: &Path) -> BTreeMap<String, Vec<String>> {
    let mut enabled: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut manifests: Vec<PathBuf> = Vec::new();
    let root_toml = root.join("Cargo.toml");
    if root_toml.is_file() {
        manifests.push(root_toml);
    }
    let crates_dir = root.join("crates");
    if let Ok(rd) = fs::read_dir(&crates_dir) {
        let mut subdirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        subdirs.sort();
        for dir in subdirs {
            let m = dir.join("Cargo.toml");
            if m.is_file() {
                manifests.push(m);
            }
        }
    }
    for path in manifests {
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let Ok(doc) = toml::parse(&bytes) else {
            continue;
        };
        let Some(TomlValue::Table(features)) = doc.get("features") else {
            continue;
        };
        let Some(TomlValue::Array(defaults)) = features.get("default") else {
            continue;
        };
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        for item in defaults {
            if let TomlValue::Str(feat) = &item.value {
                let entry = enabled.entry(feat.clone()).or_default();
                if !entry.contains(&rel) {
                    entry.push(rel.clone());
                }
            }
        }
    }
    enabled
}

/// Check D-6 record completeness, single-file rule, cap, activation-needs-pilot, and
/// queue-vs-pilot bookkeeping agreement (`N10a-02` §2a, §2b, §2d, Considerations).
#[must_use]
pub fn check_moonshot_queue(
    root: &Path,
    queue: &[MoonshotQueueItem],
    pilots: &PilotRegister,
    cap: usize,
) -> Vec<DoctrineFinding> {
    let mut findings = Vec::new();

    // Single-file rule: no `moonshots.toml` anywhere under `root`.
    match find_second_queue_copies(root) {
        Ok(copies) => {
            for copy_rel in copies {
                findings.push(DoctrineFinding {
                    subject: copy_rel.clone(),
                    field: "moonshots.toml".to_owned(),
                    reason: DoctrineReason::D6SecondQueueFile,
                    detail: format!(
                        "forbidden second Moonshot queue file `{copy_rel}` exists; queue lives solely in `{EV_MATRIX_REL}`"
                    ),
                });
            }
        }
        Err(err) => {
            findings.push(DoctrineFinding {
                subject: root.display().to_string(),
                field: "moonshots.toml".to_owned(),
                reason: DoctrineReason::D6SecondQueueFile,
                detail: format!("failed scanning for duplicate Moonshot queue files: {err}"),
            });
        }
    }

    // Cap check through the single predicate `moonshot_cap`.
    if let Err(err) = moonshot_cap(queue, cap) {
        let reason = if err.cap_too_high {
            DoctrineReason::D6CapAboveFour
        } else {
            DoctrineReason::D6CapExceeded
        };
        findings.push(DoctrineFinding {
            subject: EV_MATRIX_REL.to_owned(),
            field: "moonshot_queue".to_owned(),
            reason,
            detail: err.to_string(),
        });
    }

    let default_features = default_enabled_cargo_features(root);

    // Per-record completeness and activation checks.
    for item in queue {
        findings.extend(check_queue_record(item, pilots, &default_features));
    }

    // Cross-register bookkeeping check: active queue records vs running tier-M pilots.
    findings.extend(check_queue_pilot_agreement(queue, pilots));

    findings
}

/// Check one `[[moonshot_queue]]` record against D-6 completeness (`N10a-02` §2b, §2d).
#[must_use]
pub fn check_queue_record(
    item: &MoonshotQueueItem,
    pilots: &PilotRegister,
    default_features: &BTreeMap<String, Vec<String>>,
) -> Vec<DoctrineFinding> {
    let mut findings = Vec::new();

    if item.item.trim().is_empty() {
        findings.push(DoctrineFinding {
            subject: item.id.clone(),
            field: "item".to_owned(),
            reason: DoctrineReason::D6RecordIncomplete,
            detail: "moonshot_queue record has empty `item` description".to_owned(),
        });
    }
    if item.pilot.trim().is_empty() {
        findings.push(DoctrineFinding {
            subject: item.id.clone(),
            field: "pilot".to_owned(),
            reason: DoctrineReason::D6RecordIncomplete,
            detail: "moonshot_queue record has empty `pilot` description".to_owned(),
        });
    }
    if item.kill_gate.trim().is_empty() && item.fallback.trim().is_empty() {
        findings.push(DoctrineFinding {
            subject: item.id.clone(),
            field: "kill_gate/fallback".to_owned(),
            reason: DoctrineReason::D6MissingKillGateAndFallback,
            detail: "moonshot_queue record must carry a non-empty `kill_gate` or `fallback`"
                .to_owned(),
        });
    }

    let flag = item.feature_flag.trim();
    if flag.is_empty() {
        findings.push(DoctrineFinding {
            subject: item.id.clone(),
            field: "feature_flag".to_owned(),
            reason: DoctrineReason::D6RecordIncomplete,
            detail: "moonshot_queue record must name a Cargo `feature_flag` that is off by default"
                .to_owned(),
        });
    } else if let Some(manifests) = default_features.get(flag) {
        findings.push(DoctrineFinding {
            subject: item.id.clone(),
            field: "feature_flag".to_owned(),
            reason: DoctrineReason::D6FeatureFlagOnByDefault,
            detail: format!(
                "feature flag `{flag}` is enabled in `[features].default` of {}",
                manifests.join(", ")
            ),
        });
    }

    // Active-record additional requirements (§2b & §2d).
    if item.state == QueueState::Active {
        if item.expiry_gate.trim().is_empty() {
            findings.push(DoctrineFinding {
                subject: item.id.clone(),
                field: "expiry_gate".to_owned(),
                reason: DoctrineReason::D6ActiveMissingExpiryGate,
                detail: "active moonshot_queue record must carry a non-empty `expiry_gate`"
                    .to_owned(),
            });
        }
        let pid = item.pilot_id.trim();
        if pid.is_empty() {
            findings.push(DoctrineFinding {
                subject: item.id.clone(),
                field: "pilot_id".to_owned(),
                reason: DoctrineReason::D6ActiveMissingPilot,
                detail: "active moonshot_queue record has empty `pilot_id`".to_owned(),
            });
        } else {
            match pilots.get(pid) {
                None => {
                    findings.push(DoctrineFinding {
                        subject: item.id.clone(),
                        field: "pilot_id".to_owned(),
                        reason: DoctrineReason::D6ActiveUnknownPilot,
                        detail: format!(
                            "active moonshot_queue record cites `pilot_id = \"{pid}\"` which does not exist in `pilots.toml`"
                        ),
                    });
                }
                Some(pilot) => {
                    findings.extend(check_active_pilot_link(&item.id, pilot));
                }
            }
        }
    }

    findings
}

fn check_active_pilot_link(mq_id: &str, pilot: &PilotRecord) -> Vec<DoctrineFinding> {
    let mut findings = Vec::new();

    if pilot.tier != PilotTier::M {
        findings.push(DoctrineFinding {
            subject: mq_id.to_owned(),
            field: "pilot_id".to_owned(),
            reason: DoctrineReason::D6QueuePilotBookkeepingMismatch,
            detail: format!(
                "active `{mq_id}` references pilot `{}` with tier `{}` (expected Moonshot tier `M`)",
                pilot.id, pilot.tier
            ),
        });
    }

    if pilot.falsifier.trim().is_empty() {
        findings.push(DoctrineFinding {
            subject: mq_id.to_owned(),
            field: "pilot_id".to_owned(),
            reason: DoctrineReason::D6ActivePilotMissingFalsifier,
            detail: format!(
                "pilot `{}` referenced by active `{mq_id}` has an empty `falsifier`",
                pilot.id
            ),
        });
    }

    if !pilot.protocol.is_registered() {
        findings.push(DoctrineFinding {
            subject: mq_id.to_owned(),
            field: "pilot_id".to_owned(),
            reason: DoctrineReason::D6ActivationProtocolAfterResult,
            detail: format!(
                "pilot `{}` referenced by active `{mq_id}` lacks a registered frozen protocol hash/date",
                pilot.id
            ),
        });
    } else {
        let reg_hash = pilot.protocol.normalized_hash();
        for (idx, res) in pilot.results.iter().enumerate() {
            let res_hash = res.normalized_protocol_hash();
            if reg_hash.is_none() || reg_hash != res_hash {
                findings.push(DoctrineFinding {
                    subject: mq_id.to_owned(),
                    field: "pilot_id".to_owned(),
                    reason: DoctrineReason::D6ActivationProtocolAfterResult,
                    detail: format!(
                        "pilot `{}` result[{idx}] `protocol_blake3` `{}` does not match registered protocol `{}`",
                        pilot.id, res.protocol_blake3, pilot.protocol.blake3
                    ),
                });
            }
            let date_ord = compare_iso_dates(&res.date, &pilot.protocol.frozen);
            let seq_bad = res.ledger_seq.as_deref().is_some_and(|rs| {
                compare_seq_str(rs, &pilot.protocol.ledger_seq) != Ordering::Greater
            });
            if date_ord == Ordering::Less || seq_bad {
                findings.push(DoctrineFinding {
                    subject: mq_id.to_owned(),
                    field: "pilot_id".to_owned(),
                    reason: DoctrineReason::D6ActivationProtocolAfterResult,
                    detail: format!(
                        "pilot `{}` protocol registration (frozen `{}`, seq `{}`) does not predate result[{idx}] (date `{}`, seq `{}`)",
                        pilot.id,
                        pilot.protocol.frozen,
                        pilot.protocol.ledger_seq,
                        res.date,
                        res.ledger_seq.as_deref().unwrap_or("<none>")
                    ),
                });
            }
        }
    }

    let falsifier_held = pilot.status == PilotStatus::FalsifierHolds
        || pilot
            .results
            .iter()
            .any(|r| r.verdict == PilotStatus::FalsifierHolds);
    if falsifier_held {
        findings.push(DoctrineFinding {
            subject: mq_id.to_owned(),
            field: "state".to_owned(),
            reason: DoctrineReason::D6FalsifiedItemActive,
            detail: format!(
                "active `{mq_id}` references pilot `{}` whose falsifier held; queue state must be `falsified`, not `active`",
                pilot.id
            ),
        });
    }

    findings
}

/// Compare active `[[moonshot_queue]]` records against tier-`M` records with `status = "running"`
/// in `pilots.toml` (`N10a-02` Considerations).
#[must_use]
pub fn check_queue_pilot_agreement(
    queue: &[MoonshotQueueItem],
    pilots: &PilotRegister,
) -> Vec<DoctrineFinding> {
    let mut active_by_pilot: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut active_without_pilot: Vec<String> = Vec::new();
    for item in queue {
        if item.state == QueueState::Active {
            let pid = item.pilot_id.trim();
            if pid.is_empty() {
                active_without_pilot.push(item.id.clone());
            } else {
                active_by_pilot
                    .entry(pid.to_owned())
                    .or_default()
                    .push(item.id.clone());
            }
        }
    }

    let running_m_pilots: BTreeSet<String> = pilots
        .all()
        .iter()
        .filter(|p| p.tier == PilotTier::M && p.status == PilotStatus::Running)
        .map(|p| p.id.clone())
        .collect();

    let mut only_in_queue: Vec<String> = Vec::new();
    let mut shared_pilots: Vec<String> = Vec::new();
    for (pid, mq_ids) in &active_by_pilot {
        if mq_ids.len() > 1 {
            shared_pilots.push(format!("{pid} shared by [{}]", mq_ids.join(", ")));
        }
        // An active Moonshot item whose tier-M pilot already finished with `falsifier-rejected`
        // remains active until its expiry gate; only flag bookkeeping mismatch when the pilot
        // is not tier-M, is still registered/unstarted or missing, or when a running tier-M pilot
        // is absent from the active queue.
        let is_post_pilot_active = pilots
            .get(pid)
            .is_some_and(|p| p.tier == PilotTier::M && p.status == PilotStatus::FalsifierRejected);
        if !running_m_pilots.contains(pid) && !is_post_pilot_active {
            for mq_id in mq_ids {
                only_in_queue.push(format!("{mq_id} (pilot {pid})"));
            }
        }
    }
    for mq_id in active_without_pilot {
        only_in_queue.push(format!("{mq_id} (no pilot_id)"));
    }

    let only_in_pilots: Vec<String> = running_m_pilots
        .iter()
        .filter(|pid| !active_by_pilot.contains_key(pid.as_str()))
        .cloned()
        .collect();

    let mut findings = Vec::new();
    if !only_in_queue.is_empty() || !only_in_pilots.is_empty() || !shared_pilots.is_empty() {
        findings.push(DoctrineFinding {
            subject: EV_MATRIX_REL.to_owned(),
            field: "moonshot_queue/pilots".to_owned(),
            reason: DoctrineReason::D6QueuePilotBookkeepingMismatch,
            detail: format!(
                "bookkeeping mismatch between active Moonshot queue items and running tier-M pilots (only in queue: [{}]; only in pilots.toml: [{}]; duplicate pilot_id: [{}])",
                only_in_queue.join(", "),
                only_in_pilots.join(", "),
                shared_pilots.join(", ")
            ),
        });
    }
    findings
}

/// One bead vertex parsed from a `.beads/issues.jsonl` export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BeadNode {
    pub id: String,
    pub key: String,
    pub labels: BTreeSet<String>,
    /// Blocking dependency target IDs (`type == "blocks"`).
    pub blocks_deps: Vec<String>,
}

/// One D-6 critical-path violation: a non-pilot `moonshot`-labelled bead reachable in the
/// ancestor set of an exit review for M0..M5 or M7.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CriticalPathViolation {
    pub bead_key: String,
    pub bead_id: String,
    pub exit_milestone: String,
    pub exit_key: String,
    pub path: Vec<String>,
}

impl fmt::Display for CriticalPathViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "moonshot bead `{}` ({}) is in critical-path ancestor set of {} exit `{}` (path: {})",
            self.bead_key,
            self.bead_id,
            self.exit_milestone,
            self.exit_key,
            self.path.join(" -> ")
        )
    }
}

/// Result of running the D-6 critical-path check (`N10a-02` §2c).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CriticalPathOutcome {
    /// Export file was not present; skipped with a deterministic printed notice.
    Skipped { path: String, notice: String },
    /// Export file was parsed and scanned across all critical-path exit reviews found.
    Checked {
        path: String,
        beads_scanned: usize,
        exits_checked: Vec<(String, String)>,
        violations: Vec<CriticalPathViolation>,
    },
}

/// Parse a JSONL bead-graph export (`.beads/issues.jsonl` format) and check that no bead
/// carrying label `moonshot` (unless also labelled `pilot`) appears in the ancestor set of
/// the exit reviews for M0..M5 or M7 (`N10a-02` §2c).
pub fn check_critical_path_jsonl(
    bytes: &[u8],
    path_label: &str,
) -> Result<CriticalPathOutcome, String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|e| format!("{path_label}: invalid UTF-8 in bead export: {e}"))?;
    let mut nodes: BTreeMap<String, BeadNode> = BTreeMap::new();
    let mut key_to_id: BTreeMap<String, String> = BTreeMap::new();

    for (idx, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let val = json::parse_strict(line)
            .map_err(|e| format!("{path_label}:{}: invalid JSON: {e}", idx + 1))?;
        let Some(id) = val.get("id").and_then(JsonValue::as_str) else {
            continue;
        };
        let title = val.get("title").and_then(JsonValue::as_str).unwrap_or("");
        let ext_ref = val
            .get("external_ref")
            .and_then(JsonValue::as_str)
            .filter(|s| !s.trim().is_empty());
        let key = ext_ref
            .map(str::to_owned)
            .or_else(|| extract_bracket_key(title))
            .unwrap_or_else(|| id.to_owned());

        let labels: BTreeSet<String> = val
            .get("labels")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(JsonValue::as_str)
                    .map(str::to_ascii_lowercase)
                    .collect()
            })
            .unwrap_or_default();

        let mut blocks_deps: Vec<String> = Vec::new();
        if let Some(deps) = val.get("dependencies").and_then(JsonValue::as_array) {
            for dep in deps {
                let dep_type = dep
                    .get("type")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("blocks");
                if dep_type == "blocks"
                    && let Some(target) = dep.get("depends_on_id").and_then(JsonValue::as_str)
                {
                    blocks_deps.push(target.to_owned());
                }
            }
        }
        // Also accept simple `deps: ["KEY", ...]` arrays in minimal synthetic fixtures.
        if let Some(deps) = val.get("deps").and_then(JsonValue::as_array) {
            for dep in deps {
                if let Some(target) = dep.as_str() {
                    blocks_deps.push(target.to_owned());
                }
            }
        }

        key_to_id.insert(key.clone(), id.to_owned());
        nodes.insert(
            id.to_owned(),
            BeadNode {
                id: id.to_owned(),
                key,
                labels,
                blocks_deps,
            },
        );
    }

    // Identify critical-path milestone exit reviews (M0..M5 and M7; exclude M6 and M8).
    let mut exits: Vec<(String, String, String)> = Vec::new();
    for node in nodes.values() {
        if !node.labels.contains("exit-review") {
            continue;
        }
        // Skip subsystem-only exit reviews (e.g., autopsy-only) when identifying milestone exits.
        if node.labels.contains("autopsy") {
            continue;
        }
        for &ms in CRITICAL_PATH_MILESTONES {
            if node.labels.contains(&ms.to_ascii_lowercase()) {
                exits.push((ms.to_owned(), node.key.clone(), node.id.clone()));
                break;
            }
        }
    }
    exits.sort();

    let mut violations: Vec<CriticalPathViolation> = Vec::new();
    for (ms, exit_key, exit_id) in &exits {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut parent_map: BTreeMap<String, String> = BTreeMap::new();
        let mut queue: VecDeque<String> = VecDeque::new();
        seen.insert(exit_id.clone());
        queue.push_back(exit_id.clone());

        while let Some(cur_id) = queue.pop_front() {
            let Some(node) = nodes.get(&cur_id) else {
                continue;
            };
            let is_moonshot = node.labels.contains("moonshot");
            let is_pilot = node.labels.contains("pilot");
            if is_moonshot && !is_pilot {
                let path = reconstruct_path(&nodes, &parent_map, exit_id, &cur_id);
                violations.push(CriticalPathViolation {
                    bead_key: node.key.clone(),
                    bead_id: node.id.clone(),
                    exit_milestone: ms.clone(),
                    exit_key: exit_key.clone(),
                    path,
                });
            }
            let mut next_ids: Vec<String> = node
                .blocks_deps
                .iter()
                .filter_map(|raw| {
                    if nodes.contains_key(raw) {
                        Some(raw.clone())
                    } else {
                        key_to_id.get(raw).cloned()
                    }
                })
                .collect();
            next_ids.sort();
            next_ids.dedup();
            for next_id in next_ids {
                if seen.insert(next_id.clone()) {
                    parent_map.insert(next_id.clone(), cur_id.clone());
                    queue.push_back(next_id);
                }
            }
        }
    }

    violations.sort_by(|a, b| {
        (&a.exit_milestone, &a.bead_key, &a.bead_id).cmp(&(
            &b.exit_milestone,
            &b.bead_key,
            &b.bead_id,
        ))
    });

    Ok(CriticalPathOutcome::Checked {
        path: path_label.to_owned(),
        beads_scanned: nodes.len(),
        exits_checked: exits.into_iter().map(|(m, k, _)| (m, k)).collect(),
        violations,
    })
}

/// Locate and run the D-6 critical-path check under `root`.
///
/// Honors `FROB_BEAD_GRAPH` when set and non-empty; otherwise checks `root/.beads/issues.jsonl`.
/// When absent, returns [`CriticalPathOutcome::Skipped`] with a printed notice.
pub fn check_critical_path(root: &Path) -> Result<CriticalPathOutcome, String> {
    let path = env::var_os(BEAD_GRAPH_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join(BEAD_GRAPH_REL));
    if !path.is_file() {
        return Ok(CriticalPathOutcome::Skipped {
            path: path.display().to_string(),
            notice: format!(
                "d6_critical_path skipped: bead graph export `{}` is not present",
                path.display()
            ),
        });
    }
    let bytes = fs::read(&path)
        .map_err(|e| format!("failed to read bead export `{}`: {e}", path.display()))?;
    check_critical_path_jsonl(&bytes, &path.display().to_string())
}

/// Load `registries/ev_matrix.toml` under `root` and return `(EvMatrix, raw_bytes)`.
pub fn load_ev_matrix_with_bytes(root: &Path) -> Result<(EvMatrix, Vec<u8>), String> {
    let path = root.join(EV_MATRIX_REL);
    let bytes = fs::read(&path).map_err(|e| format!("failed to read `{}`: {e}", path.display()))?;
    let matrix = load_ev_matrix(&path).map_err(|e| e.to_string())?;
    Ok((matrix, bytes))
}

/// Verify plan-time baseline shape of `[[moonshot_queue]]`: 21 items (`MQ-01..MQ-21`),
/// 20 `queued` and `MQ-21` `deferred`.
#[must_use]
pub fn is_plan_time_queue_shape(queue: &[MoonshotQueueItem]) -> bool {
    if queue.len() != MOONSHOT_QUEUE_LEN {
        return false;
    }
    let queued = queue
        .iter()
        .filter(|q| q.state == QueueState::Queued)
        .count();
    let deferred_mq21 = queue
        .iter()
        .any(|q| q.id == "MQ-21" && q.state == QueueState::Deferred);
    queued == 20 && deferred_mq21
}

/// Render the deterministic D-6 Moonshot queue table for test output and status reports (`N10a-02` AC8).
#[must_use]
pub fn format_moonshot_table(queue: &[MoonshotQueueItem], cap: usize) -> String {
    let mut rows: Vec<&MoonshotQueueItem> = queue.iter().collect();
    rows.sort_by_key(|q| (q.order, q.id.as_str()));
    let active_count = rows
        .iter()
        .filter(|q| q.state == QueueState::Active)
        .count();

    let mut out = String::new();
    out.push_str(&format!(
        "## Moonshot Queue (D-6: active {active_count} / {cap})\n\n"
    ));
    out.push_str("| Order | ID | State | Milestone | Feature Flag | Kill Gate / Fallback | Expiry Gate | Pilot ID |\n");
    out.push_str("|---|---|---|---|---|---|---|---|\n");
    for q in rows {
        let gate_or_fb = if !q.kill_gate.trim().is_empty() {
            q.kill_gate.trim()
        } else {
            q.fallback.trim()
        };
        let ms = if q.milestone.trim().is_empty() {
            "—"
        } else {
            q.milestone.trim()
        };
        let exp = if q.expiry_gate.trim().is_empty() {
            "—"
        } else {
            q.expiry_gate.trim()
        };
        let pid = if q.pilot_id.trim().is_empty() {
            "—"
        } else {
            q.pilot_id.trim()
        };
        out.push_str(&format!(
            "| {} | `{}` | `{}` | {} | `{}` | {} | {} | {} |\n",
            q.order, q.id, q.state, ms, q.feature_flag, gate_or_fb, exp, pid
        ));
    }
    out
}

fn extract_bracket_key(title: &str) -> Option<String> {
    let rest = title.trim_start().strip_prefix('[')?;
    let (key, _) = rest.split_once(']')?;
    let key = key.trim();
    if key.is_empty() {
        None
    } else {
        Some(key.to_owned())
    }
}

fn reconstruct_path(
    nodes: &BTreeMap<String, BeadNode>,
    parent_map: &BTreeMap<String, String>,
    start_id: &str,
    target_id: &str,
) -> Vec<String> {
    let mut chain: Vec<String> = Vec::new();
    let mut cur = target_id;
    let mut guard = 0usize;
    while guard <= nodes.len() {
        let label = nodes
            .get(cur)
            .map_or_else(|| cur.to_owned(), |n| n.key.clone());
        chain.push(label);
        if cur == start_id {
            break;
        }
        match parent_map.get(cur) {
            Some(prev) => cur = prev.as_str(),
            None => break,
        }
        guard += 1;
    }
    chain.reverse();
    chain
}

fn compare_iso_dates(a: &str, b: &str) -> Ordering {
    a.trim().cmp(b.trim())
}

fn compare_seq_str(a: &str, b: &str) -> Ordering {
    match (a.trim().parse::<u64>(), b.trim().parse::<u64>()) {
        (Ok(x), Ok(y)) => x.cmp(&y),
        _ => a.trim().cmp(b.trim()),
    }
}
