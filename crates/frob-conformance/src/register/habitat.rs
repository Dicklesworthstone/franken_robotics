#![deny(unsafe_code)]

//! Habitat chapter gate register audit and consistency checks (`N19c-29`, §19.19,
//! §40.2, §40.4, §40.6, §40.8, §40.9).
//!
//! Covers all 16 Habitat convergence/fidelity/performance/design-comparison/reality
//! gates (`GATE-HAB-01`..`GATE-HAB-16`) and 11 Habitat kill gates (`KILL-LIVING`,
//! `KILL-ADVECT`, `KILL-SLOSH`, `KILL-PROXY`, `KILL-DRESSING`, `KILL-INGEST`,
//! `KILL-FCLEAR`, `KILL-RETROFIT`, `KILL-POOL`, `KILL-BANK-BREADTH`, `KILL-FARFIELD`).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr writes (rule L-7).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use frob_core::canon::{CanonError, Canonical, CanonicalBytes, Value as CanonValue, to_canonical};
use frob_core::contract::{ClaimKind, GateDecl, GateRole, read_gate_decls};
use frob_core::testkit::registry::Controls;

use crate::register::kill::{DECISION_ADR_DIR, KillMode, KillOutcome, adr_exists};
use crate::register::milestones::MilestoneId;
use crate::register::row::{Claim, Status};
use crate::register::validate::{GateRow, Kind, Register};

/// Repository-relative path to Habitat's crate contract holding the 16 owner declarations.
pub const HABITAT_CONTRACT_TOML_REL: &str = "crates/frob-scene/contract.toml";

/// Canonical report schema identifier.
pub const HABITAT_REPORT_SCHEMA: &str = "frob.register.habitat/1";

/// Ordered list of the 16 Habitat gate identifiers (`GATE-HAB-01`..`GATE-HAB-16`).
pub const HABITAT_GATE_IDS: [&str; 16] = [
    "GATE-HAB-01",
    "GATE-HAB-02",
    "GATE-HAB-03",
    "GATE-HAB-04",
    "GATE-HAB-05",
    "GATE-HAB-06",
    "GATE-HAB-07",
    "GATE-HAB-08",
    "GATE-HAB-09",
    "GATE-HAB-10",
    "GATE-HAB-11",
    "GATE-HAB-12",
    "GATE-HAB-13",
    "GATE-HAB-14",
    "GATE-HAB-15",
    "GATE-HAB-16",
];

/// Ordered list of the 11 Habitat kill-gate identifiers.
pub const HABITAT_KILL_IDS: [&str; 11] = [
    "KILL-LIVING",
    "KILL-ADVECT",
    "KILL-SLOSH",
    "KILL-PROXY",
    "KILL-DRESSING",
    "KILL-INGEST",
    "KILL-FCLEAR",
    "KILL-RETROFIT",
    "KILL-POOL",
    "KILL-BANK-BREADTH",
    "KILL-FARFIELD",
];

/// Authoritative specification of one Habitat gate row (`N19c-29`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HabitatGateSpec {
    pub id: &'static str,
    pub claim: Claim,
    pub section: &'static str,
    pub part_milestones: &'static [&'static str],
    pub measuring_beads: &'static [&'static str],
    pub script: &'static str,
    pub expected_controls: &'static [&'static str],
    pub expected_tiers: &'static [&'static str],
    pub linked_bets_risks: &'static [&'static str],
}

/// Authoritative specification of one Habitat kill-gate row (`N19c-29`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HabitatKillSpec {
    pub id: &'static str,
    pub decided: &'static str,
    pub mode: KillMode,
    pub deciding_beads: &'static [&'static str],
    pub reads: &'static [&'static str],
}

/// All 16 Habitat gates with their governing claim, register milestones, measuring beads,
/// script paths, registered negative controls, and tiers.
pub const HABITAT_GATE_SPECS: [HabitatGateSpec; 16] = [
    HabitatGateSpec {
        id: "GATE-HAB-01",
        claim: Claim::KnownAnswer,
        section: "19.19",
        part_milestones: &["M2", "M3"],
        measuring_beads: &["N19a-42", "N19a-25"],
        script: "scripts/e2e/brick_codec.sh",
        expected_controls: &["NC-0433"],
        expected_tiers: &["G1:host", "G1:cuda", "G1:metal"],
        linked_bets_risks: &[],
    },
    HabitatGateSpec {
        id: "GATE-HAB-02",
        claim: Claim::KnownAnswer,
        section: "19.19",
        part_milestones: &["M3"],
        measuring_beads: &["N19a-45"],
        script: "scripts/e2e/habitat_gates_status.sh",
        expected_controls: &["NC-0434"],
        expected_tiers: &["G1:host", "G5:host"],
        linked_bets_risks: &["RISK-41"],
    },
    HabitatGateSpec {
        id: "GATE-HAB-03",
        claim: Claim::Reality,
        section: "19.19",
        part_milestones: &["M5"],
        measuring_beads: &["N19c-07"],
        script: "scripts/e2e/habitat_gates_status.sh",
        expected_controls: &["NC-0435"],
        expected_tiers: &["G1:host"],
        linked_bets_risks: &[],
    },
    HabitatGateSpec {
        id: "GATE-HAB-04",
        claim: Claim::KnownAnswer,
        section: "19.19",
        part_milestones: &["M3"],
        measuring_beads: &["N19a-43"],
        script: "scripts/e2e/habitat_gates_status.sh",
        expected_controls: &["NC-0436"],
        expected_tiers: &["G1:host"],
        linked_bets_risks: &["RISK-41"],
    },
    HabitatGateSpec {
        id: "GATE-HAB-05",
        claim: Claim::KnownAnswer,
        section: "19.19",
        part_milestones: &["M3"],
        measuring_beads: &["N19a-44"],
        script: "scripts/e2e/habitat_gates_status.sh",
        expected_controls: &["NC-0437"],
        expected_tiers: &["G1:host", "G5:host", "G1:cuda", "G1:metal"],
        linked_bets_risks: &[],
    },
    HabitatGateSpec {
        id: "GATE-HAB-06",
        claim: Claim::KnownAnswer,
        section: "19.19",
        part_milestones: &["M3"],
        measuring_beads: &["N19b-06"],
        script: "scripts/e2e/habitat_gates_status.sh",
        expected_controls: &["NC-0438"],
        expected_tiers: &["G1:host", "G1:referee"],
        linked_bets_risks: &["BET-36"],
    },
    HabitatGateSpec {
        id: "GATE-HAB-07",
        claim: Claim::KnownAnswer,
        section: "19.19",
        part_milestones: &["M6"],
        measuring_beads: &["N19b-10"],
        script: "scripts/e2e/habitat_gates_status.sh",
        expected_controls: &["NC-0439"],
        expected_tiers: &["G1:host", "G4:host"],
        linked_bets_risks: &["BET-36"],
    },
    HabitatGateSpec {
        id: "GATE-HAB-08",
        claim: Claim::KnownAnswer,
        section: "19.19",
        part_milestones: &["M6"],
        measuring_beads: &["N19b-14", "N19b-18"],
        script: "scripts/e2e/habitat_gates_status.sh",
        expected_controls: &["NC-0440"],
        expected_tiers: &["G1:host", "G1:referee"],
        linked_bets_risks: &[],
    },
    HabitatGateSpec {
        id: "GATE-HAB-09",
        claim: Claim::Fidelity,
        section: "19.19",
        part_milestones: &["M6"],
        measuring_beads: &["N19b-16"],
        script: "scripts/e2e/habitat_gates_status.sh",
        expected_controls: &["NC-0441"],
        expected_tiers: &["G1:referee"],
        linked_bets_risks: &[],
    },
    HabitatGateSpec {
        id: "GATE-HAB-10",
        claim: Claim::KnownAnswer,
        section: "19.19",
        part_milestones: &["M3"],
        measuring_beads: &["N19b-35"],
        script: "scripts/e2e/habitat_gates_status.sh",
        expected_controls: &["NC-0442"],
        expected_tiers: &["G1:host", "G1:auditor"],
        linked_bets_risks: &[],
    },
    HabitatGateSpec {
        id: "GATE-HAB-11",
        claim: Claim::DesignComparison,
        section: "19.19",
        part_milestones: &["M4"],
        measuring_beads: &["N19b-41"],
        script: "scripts/e2e/habitat_gates_status.sh",
        expected_controls: &["NC-0443"],
        expected_tiers: &["G1:host", "G1:referee"],
        linked_bets_risks: &["BET-37"],
    },
    HabitatGateSpec {
        id: "GATE-HAB-12",
        claim: Claim::Performance,
        section: "19.19",
        part_milestones: &["M3"],
        measuring_beads: &["N19c-24"],
        script: "scripts/e2e/habitat_gates_status.sh",
        expected_controls: &["NC-0444"],
        expected_tiers: &["G1:host", "G1:cuda", "G1:metal"],
        linked_bets_risks: &["BET-35"],
    },
    HabitatGateSpec {
        id: "GATE-HAB-13",
        claim: Claim::KnownAnswer,
        section: "19.19",
        part_milestones: &["M2", "M3"],
        measuring_beads: &["N19c-17", "N19c-19"],
        script: "scripts/e2e/habitat_gates_status.sh",
        expected_controls: &["NC-0445"],
        expected_tiers: &["G1:host", "G5:host"],
        linked_bets_risks: &[],
    },
    HabitatGateSpec {
        id: "GATE-HAB-14",
        claim: Claim::KnownAnswer,
        section: "19.19",
        part_milestones: &["M3"],
        measuring_beads: &["N19c-15"],
        script: "scripts/e2e/habitat_gates_status.sh",
        expected_controls: &["NC-0446"],
        expected_tiers: &["G1:host"],
        linked_bets_risks: &["RISK-44"],
    },
    HabitatGateSpec {
        id: "GATE-HAB-15",
        claim: Claim::DesignComparison,
        section: "19.21",
        part_milestones: &["M6"],
        measuring_beads: &["N19c-36"],
        script: "scripts/e2e/habitat_gates_status.sh",
        expected_controls: &["NC-0447"],
        expected_tiers: &["G1:host", "G5:host"],
        linked_bets_risks: &[],
    },
    HabitatGateSpec {
        id: "GATE-HAB-16",
        claim: Claim::KnownAnswer,
        section: "19.22",
        part_milestones: &["M2"],
        measuring_beads: &["N19c-40"],
        script: "scripts/e2e/habitat_gates_status.sh",
        expected_controls: &["NC-0448"],
        expected_tiers: &["G1:host", "G1:auditor"],
        linked_bets_risks: &[],
    },
];

/// All 11 Habitat kill gates with their ledger decision milestones, modes, deciding beads,
/// and gates read. `KILL-FARFIELD` carries both stage A (`N19cp1-02`) and stage B (`N19c-37`)
/// in order; `KILL-POOL` carries M2 (`N19c-18`) and M3 reread (`N19c-19`).
pub const HABITAT_KILL_SPECS: [HabitatKillSpec; 11] = [
    HabitatKillSpec {
        id: "KILL-LIVING",
        decided: "M6",
        mode: KillMode::PilotBeforeFunding,
        deciding_beads: &["N19b-20"],
        reads: &["GATE-HAB-09"],
    },
    HabitatKillSpec {
        id: "KILL-ADVECT",
        decided: "M6",
        mode: KillMode::Exit,
        deciding_beads: &["N19b-11"],
        reads: &["GATE-HAB-07"],
    },
    HabitatKillSpec {
        id: "KILL-SLOSH",
        decided: "M6",
        mode: KillMode::Exit,
        deciding_beads: &["N19b-15"],
        reads: &["GATE-HAB-08"],
    },
    HabitatKillSpec {
        id: "KILL-PROXY",
        decided: "M6",
        mode: KillMode::PilotBeforeFunding,
        deciding_beads: &["N19b-19"],
        reads: &[],
    },
    HabitatKillSpec {
        id: "KILL-DRESSING",
        decided: "M5",
        mode: KillMode::Exit,
        deciding_beads: &["N19a-41"],
        reads: &[],
    },
    HabitatKillSpec {
        id: "KILL-INGEST",
        decided: "M5",
        mode: KillMode::Exit,
        deciding_beads: &["N19c-08"],
        reads: &["GATE-HAB-03"],
    },
    HabitatKillSpec {
        id: "KILL-FCLEAR",
        decided: "M3",
        mode: KillMode::Exit,
        deciding_beads: &["N19b-36"],
        reads: &["GATE-HAB-10"],
    },
    HabitatKillSpec {
        id: "KILL-RETROFIT",
        decided: "M4",
        mode: KillMode::Exit,
        deciding_beads: &["N19b-42"],
        reads: &["GATE-HAB-11"],
    },
    HabitatKillSpec {
        id: "KILL-POOL",
        decided: "M2",
        mode: KillMode::Exit,
        deciding_beads: &["N19c-18", "N19c-19"],
        reads: &["GATE-HAB-13"],
    },
    HabitatKillSpec {
        id: "KILL-BANK-BREADTH",
        decided: "M3",
        mode: KillMode::Exit,
        deciding_beads: &["N19c-26"],
        reads: &[],
    },
    HabitatKillSpec {
        id: "KILL-FARFIELD",
        decided: "M6",
        mode: KillMode::PilotBeforeFunding,
        deciding_beads: &["N19cp1-02", "N19c-37"],
        reads: &["PILOT-FARFIELD-01", "GATE-HAB-15"],
    },
];

/// Options controlling [`check_habitat_gates`].
#[derive(Debug, Clone, Default)]
pub struct HabitatAuditOptions {
    /// Optional milestone clock: any part whose due milestone is strictly earlier than
    /// `milestone_clock` (i.e. past its due milestone) must have status `pass`, `no-claim`,
    /// or `killed` (with kill gate and fallback named), never `not-run` or `blocked`.
    pub milestone_clock: Option<MilestoneId>,
    /// Optional repository root used to check that every recorded kill decision ADR file
    /// exists on disk under `docs/adr/`.
    pub adr_root: Option<std::path::PathBuf>,
}

/// One finding emitted by [`check_habitat_gates`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct HabitatFinding {
    pub clause: String,
    pub id: String,
    pub code: String,
    pub detail: String,
}

/// Per-row status summary emitted for each of the 27 Habitat register rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HabitatRowStatus {
    pub id: String,
    pub kind: String,
    pub due_milestone: String,
    pub part_statuses: Vec<String>,
    pub beads: Vec<String>,
    pub script: Option<String>,
    pub controls: Vec<String>,
    pub tiers: Vec<String>,
    pub has_measured_values: bool,
    pub receipt: Option<String>,
}

/// Deterministic D0 audit report for the Habitat gate register (`N19c-29`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HabitatGatesReport {
    pub gate_count: usize,
    pub kill_count: usize,
    pub rows: Vec<HabitatRowStatus>,
    pub findings: Vec<HabitatFinding>,
}

impl HabitatGatesReport {
    #[must_use]
    pub fn ok(&self) -> bool {
        self.findings.is_empty()
    }

    /// Render one deterministic line per row (used by `habitat_gates_consistent --nocapture`).
    #[must_use]
    pub fn render_status_lines(&self) -> String {
        let mut out = String::new();
        for row in &self.rows {
            out.push_str(&format!(
                "{} | kind={} | parts=[{}] | due={} | beads=[{}] | script={} | controls=[{}] | tiers=[{}]\n",
                row.id,
                row.kind,
                row.part_statuses.join(", "),
                row.due_milestone,
                row.beads.join(", "),
                row.script.as_deref().unwrap_or("-"),
                row.controls.join(", "),
                row.tiers.join(", ")
            ));
        }
        out
    }

    pub fn to_canonical_json(&self) -> Result<CanonicalBytes, CanonError> {
        to_canonical(self)
    }
}

impl Canonical for HabitatGatesReport {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.array("findings", |a| {
                for f in &self.findings {
                    a.push_object(|fo| {
                        fo.str("clause", &f.clause)?;
                        fo.str("code", &f.code)?;
                        fo.str("detail", &f.detail)?;
                        fo.str("id", &f.id)?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.int53("gate_count", self.gate_count as i64)?;
            o.int53("kill_count", self.kill_count as i64)?;
            o.bool("ok", self.ok())?;
            o.array("rows", |a| {
                for r in &self.rows {
                    a.push_object(|ro| {
                        ro.array("beads", |ba| {
                            for b in &r.beads {
                                ba.push_str(b);
                            }
                            Ok(())
                        })?;
                        ro.array("controls", |ca| {
                            for c in &r.controls {
                                ca.push_str(c);
                            }
                            Ok(())
                        })?;
                        ro.str("due_milestone", &r.due_milestone)?;
                        ro.bool("has_measured_values", r.has_measured_values)?;
                        ro.str("id", &r.id)?;
                        ro.str("kind", &r.kind)?;
                        ro.array("part_statuses", |pa| {
                            for p in &r.part_statuses {
                                pa.push_str(p);
                            }
                            Ok(())
                        })?;
                        match &r.receipt {
                            Some(rc) => ro.str("receipt", rc)?,
                            None => ro.null("receipt")?,
                        }
                        match &r.script {
                            Some(sc) => ro.str("script", sc)?,
                            None => ro.null("script")?,
                        }
                        ro.array("tiers", |ta| {
                            for t in &r.tiers {
                                ta.push_str(t);
                            }
                            Ok(())
                        })?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.str("schema", HABITAT_REPORT_SCHEMA)?;
            Ok(())
        })
    }
}

/// Load all `[[gate]]` blocks declared in `crates/frob-scene/contract.toml` strictly via
/// [`frob_core::contract::read_gate_decls`].
pub fn load_habitat_declarations(repo_root: &Path) -> Result<Vec<GateDecl>, String> {
    let path = repo_root.join(HABITAT_CONTRACT_TOML_REL);
    read_gate_decls(&path).map_err(|e| format!("read {HABITAT_CONTRACT_TOML_REL}: {e}"))
}

const fn claims_match(decl: ClaimKind, reg: Claim) -> bool {
    matches!(
        (decl, reg),
        (ClaimKind::Proof, Claim::Proof)
            | (ClaimKind::KnownAnswer, Claim::KnownAnswer)
            | (ClaimKind::Parity, Claim::Parity)
            | (ClaimKind::Fidelity, Claim::Fidelity)
            | (ClaimKind::DesignComparison, Claim::DesignComparison)
            | (ClaimKind::Reality, Claim::Reality)
            | (ClaimKind::Performance, Claim::Performance)
    )
}

fn decl_milestones(decl: &GateDecl) -> Vec<String> {
    decl.milestone_parts
        .iter()
        .map(|s| {
            s.split_once(':')
                .map_or(s.as_str(), |(m, _)| m)
                .trim()
                .to_owned()
        })
        .collect()
}

fn normalize_ws(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

/// Run all six `N19c-29` consistency clauses `(a)`..`(f)` against `register`, `decls`,
/// `controls`, and `options`.
#[must_use]
pub fn check_habitat_gates(
    register: &Register,
    decls: &[GateDecl],
    controls: &Controls,
    options: &HabitatAuditOptions,
) -> HabitatGatesReport {
    let mut findings = Vec::new();
    let mut rows = Vec::with_capacity(HABITAT_GATE_SPECS.len() + HABITAT_KILL_SPECS.len());

    // Index register rows by ID (preserving multiplicities so duplicates are caught).
    let mut by_id: BTreeMap<&str, Vec<&GateRow>> = BTreeMap::new();
    for row in &register.gates {
        by_id.entry(row.id.as_str()).or_default().push(row);
    }

    // Index Habitat crate owner declarations by ID.
    let mut owner_decls: BTreeMap<&str, Vec<&GateDecl>> = BTreeMap::new();
    for d in decls {
        if d.role == GateRole::Owner {
            owner_decls.entry(d.id.as_str()).or_default().push(d);
        }
    }

    // Check all 16 Habitat gates (clauses a, b, c, d, f).
    for spec in &HABITAT_GATE_SPECS {
        let matched = by_id.get(spec.id).map(Vec::as_slice).unwrap_or(&[]);
        if matched.is_empty() {
            findings.push(HabitatFinding {
                clause: "a".to_owned(),
                id: spec.id.to_owned(),
                code: "missing-row".to_owned(),
                detail: format!(
                    "Habitat gate `{}` is absent from registries/gates.toml",
                    spec.id
                ),
            });
            continue;
        }
        if matched.len() > 1 {
            findings.push(HabitatFinding {
                clause: "a".to_owned(),
                id: spec.id.to_owned(),
                code: "duplicate-id".to_owned(),
                detail: format!(
                    "Habitat gate `{}` appears {} times in registries/gates.toml (expected 1)",
                    spec.id,
                    matched.len()
                ),
            });
        }
        let row = matched[0];
        if row.effective_kind() != Kind::Convergence {
            findings.push(HabitatFinding {
                clause: "a".to_owned(),
                id: spec.id.to_owned(),
                code: "wrong-kind".to_owned(),
                detail: format!("`{}` must have kind `convergence`", spec.id),
            });
        }
        if row.section != spec.section {
            findings.push(HabitatFinding {
                clause: "a".to_owned(),
                id: spec.id.to_owned(),
                code: "section-mismatch".to_owned(),
                detail: format!(
                    "`{}` section is `{}`, expected `{}`",
                    spec.id, row.section, spec.section
                ),
            });
        }
        if row.claim != Some(spec.claim) {
            findings.push(HabitatFinding {
                clause: "a".to_owned(),
                id: spec.id.to_owned(),
                code: "claim-mismatch".to_owned(),
                detail: format!(
                    "`{}` claim is {:?}, expected `{}`",
                    spec.id,
                    row.claim,
                    spec.claim.as_str()
                ),
            });
        }

        let reg_part_ms: Vec<&str> = row.parts.iter().map(|p| p.milestone.as_str()).collect();
        if reg_part_ms.as_slice() != spec.part_milestones {
            findings.push(HabitatFinding {
                clause: "f".to_owned(),
                id: spec.id.to_owned(),
                code: "milestone-parts-mismatch".to_owned(),
                detail: format!(
                    "`{}` register parts {:?} != expected {:?}",
                    spec.id, reg_part_ms, spec.part_milestones
                ),
            });
        }

        // Clause (b): exactly one owner declaration with measuring bead, script, and controls + tiers.
        let gate_owners = owner_decls.get(spec.id).map(Vec::as_slice).unwrap_or(&[]);
        if gate_owners.len() != 1 {
            findings.push(HabitatFinding {
                clause: "b".to_owned(),
                id: spec.id.to_owned(),
                code: "owner-decl-count".to_owned(),
                detail: format!(
                    "`{}` has {} owner declarations in {HABITAT_CONTRACT_TOML_REL} (expected 1)",
                    spec.id,
                    gate_owners.len()
                ),
            });
        } else {
            let decl = gate_owners[0];
            if !decl.claim.is_some_and(|c| claims_match(c, spec.claim)) {
                findings.push(HabitatFinding {
                    clause: "b".to_owned(),
                    id: spec.id.to_owned(),
                    code: "decl-claim-mismatch".to_owned(),
                    detail: format!(
                        "`{}` owner declaration claim {:?} disagrees with register `{}`",
                        spec.id,
                        decl.claim,
                        spec.claim.as_str()
                    ),
                });
            }
            let d_ms = decl_milestones(decl);
            let exp_ms: Vec<String> = spec
                .part_milestones
                .iter()
                .map(|m| (*m).to_owned())
                .collect();
            if d_ms != exp_ms {
                findings.push(HabitatFinding {
                    clause: "b".to_owned(),
                    id: spec.id.to_owned(),
                    code: "decl-milestone-mismatch".to_owned(),
                    detail: format!(
                        "`{}` owner declaration milestones {:?} != register {:?}",
                        spec.id, d_ms, exp_ms
                    ),
                });
            }
            if decl
                .chapter
                .criterion
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            {
                findings.push(HabitatFinding {
                    clause: "b".to_owned(),
                    id: spec.id.to_owned(),
                    code: "decl-missing-criterion".to_owned(),
                    detail: format!("`{}` owner declaration missing full `criterion`", spec.id),
                });
            }
            for bead in spec.measuring_beads {
                if !decl.chapter.measured_by.iter().any(|b| b == bead) {
                    findings.push(HabitatFinding {
                        clause: "b".to_owned(),
                        id: spec.id.to_owned(),
                        code: "decl-missing-measurer".to_owned(),
                        detail: format!(
                            "`{}` owner declaration `measured_by` missing measuring bead `{bead}`",
                            spec.id
                        ),
                    });
                }
            }
            let decl_script = decl.chapter.script.as_deref().map(str::trim).unwrap_or("");
            if decl_script.is_empty() {
                findings.push(HabitatFinding {
                    clause: "b".to_owned(),
                    id: spec.id.to_owned(),
                    code: "decl-missing-script".to_owned(),
                    detail: format!("`{}` owner declaration missing `script` path", spec.id),
                });
            } else if decl_script != spec.script {
                findings.push(HabitatFinding {
                    clause: "b".to_owned(),
                    id: spec.id.to_owned(),
                    code: "decl-script-mismatch".to_owned(),
                    detail: format!(
                        "`{}` owner declaration script `{decl_script}` != expected `{}`",
                        spec.id, spec.script
                    ),
                });
            }
        }

        // Negative controls and tiers on the register row.
        if row.controls.is_empty() {
            findings.push(HabitatFinding {
                clause: "b".to_owned(),
                id: spec.id.to_owned(),
                code: "no-control".to_owned(),
                detail: format!(
                    "`{}` has no registered negative control in registries/gates.toml",
                    spec.id
                ),
            });
        } else {
            for cid in &row.controls {
                if controls.get(cid).is_none() {
                    findings.push(HabitatFinding {
                        clause: "b".to_owned(),
                        id: spec.id.to_owned(),
                        code: "unknown-control".to_owned(),
                        detail: format!("`{}` cites unregistered control `{cid}`", spec.id),
                    });
                }
            }
            for expected_cid in spec.expected_controls {
                if !row.controls.iter().any(|c| c == expected_cid) {
                    findings.push(HabitatFinding {
                        clause: "b".to_owned(),
                        id: spec.id.to_owned(),
                        code: "missing-expected-control".to_owned(),
                        detail: format!(
                            "`{}` missing expected negative control `{expected_cid}` (found {:?})",
                            spec.id, row.controls
                        ),
                    });
                }
            }
        }
        if row.tier.is_empty() || row.tier.iter().any(|t| t == "unassigned") {
            findings.push(HabitatFinding {
                clause: "b".to_owned(),
                id: spec.id.to_owned(),
                code: "unassigned-tier".to_owned(),
                detail: format!(
                    "`{}` must assign concrete measurement tiers (found {:?})",
                    spec.id, row.tier
                ),
            });
        } else {
            for expected_tier in spec.expected_tiers {
                if !row.tier.iter().any(|t| t == expected_tier) {
                    findings.push(HabitatFinding {
                        clause: "b".to_owned(),
                        id: spec.id.to_owned(),
                        code: "missing-expected-tier".to_owned(),
                        detail: format!(
                            "`{}` missing expected measurement tier `{expected_tier}` (found {:?})",
                            spec.id, row.tier
                        ),
                    });
                }
            }
        }

        // GATE-HAB-15 claim confirmation check (N19c-29 AC3): must never remain blocked on claim-reading.
        if spec.id == "GATE-HAB-15" {
            for (pidx, p) in row.parts.iter().enumerate() {
                if p.status == Status::Blocked {
                    findings.push(HabitatFinding {
                        clause: "f".to_owned(),
                        id: spec.id.to_owned(),
                        code: "claim-reading-unconfirmed".to_owned(),
                        detail: format!(
                            "GATE-HAB-15 part[{pidx}] must not remain `blocked` after N19c-29 confirms `design-comparison`"
                        ),
                    });
                }
            }
        }

        // Clauses (c) and (d): past-due status rule and PASS measured-values + receipt rule.
        let mut part_statuses = Vec::with_capacity(row.parts.len());
        let mut any_measured = false;
        let mut first_receipt: Option<String> = None;

        for (pidx, p) in row.parts.iter().enumerate() {
            part_statuses.push(format!("{}:{}", p.milestone, p.status.as_str()));
            if !p.measured.trim().is_empty() {
                any_measured = true;
            }
            if first_receipt.is_none() {
                if !p.receipt.trim().is_empty() {
                    first_receipt = Some(p.receipt.clone());
                } else if !p.evidence.is_empty() {
                    first_receipt = Some(p.evidence[0].clone());
                }
            }

            if let Some(clock) = options.milestone_clock
                && let Some(part_ms) = MilestoneId::parse(&p.milestone)
                && part_ms < clock
            {
                let allowed_past_due =
                    matches!(p.status, Status::Pass | Status::NoClaim | Status::Killed);
                if !allowed_past_due {
                    findings.push(HabitatFinding {
                        clause: "c".to_owned(),
                        id: spec.id.to_owned(),
                        code: "past-due-without-record".to_owned(),
                        detail: format!(
                            "`{}` part[{pidx}] (due {}) has status `{}` at milestone clock {}",
                            spec.id,
                            p.milestone,
                            p.status.as_str(),
                            clock.as_str()
                        ),
                    });
                }
            }

            if p.status == Status::Killed {
                let has_detail = !p.detail.as_deref().map(str::trim).unwrap_or("").is_empty();
                let has_kill_and_fallback = !p
                    .kill_gate
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
                    && !p
                        .fallback
                        .as_deref()
                        .map(str::trim)
                        .unwrap_or("")
                        .is_empty();
                if !has_detail && !has_kill_and_fallback {
                    findings.push(HabitatFinding {
                        clause: "c".to_owned(),
                        id: spec.id.to_owned(),
                        code: "killed-without-detail".to_owned(),
                        detail: format!(
                            "`{}` part[{pidx}] `killed` must name both kill gate and fallback",
                            spec.id
                        ),
                    });
                }
            }

            if p.status == Status::Pass {
                let measured = p.measured.trim();
                let threshold = row.threshold.as_deref().unwrap_or("").trim();
                if measured.is_empty() {
                    findings.push(HabitatFinding {
                        clause: "d".to_owned(),
                        id: spec.id.to_owned(),
                        code: "pass-missing-measured".to_owned(),
                        detail: format!(
                            "`{}` part[{pidx}] `pass` carries empty `measured` values",
                            spec.id
                        ),
                    });
                } else if !threshold.is_empty() && normalize_ws(measured) == normalize_ws(threshold)
                {
                    findings.push(HabitatFinding {
                        clause: "d".to_owned(),
                        id: spec.id.to_owned(),
                        code: "pass-copied-threshold".to_owned(),
                        detail: format!(
                            "`{}` part[{pidx}] `pass` copies threshold text verbatim instead of measured values",
                            spec.id
                        ),
                    });
                }
                if p.receipt.trim().is_empty() && p.evidence.is_empty() {
                    findings.push(HabitatFinding {
                        clause: "d".to_owned(),
                        id: spec.id.to_owned(),
                        code: "pass-missing-receipt".to_owned(),
                        detail: format!(
                            "`{}` part[{pidx}] `pass` carries no receipt / evidence identifier",
                            spec.id
                        ),
                    });
                }
                if p.recorded.date.trim().is_empty() || p.recorded.session.trim().is_empty() {
                    findings.push(HabitatFinding {
                        clause: "d".to_owned(),
                        id: spec.id.to_owned(),
                        code: "pass-missing-provenance".to_owned(),
                        detail: format!(
                            "`{}` part[{pidx}] `pass` lacks recorded date/session provenance",
                            spec.id
                        ),
                    });
                }
            }
        }

        rows.push(HabitatRowStatus {
            id: spec.id.to_owned(),
            kind: "gate".to_owned(),
            due_milestone: row
                .milestone
                .clone()
                .unwrap_or_else(|| spec.part_milestones[0].to_owned()),
            part_statuses,
            beads: spec
                .measuring_beads
                .iter()
                .map(|b| (*b).to_owned())
                .collect(),
            script: Some(spec.script.to_owned()),
            controls: row.controls.clone(),
            tiers: row.tier.clone(),
            has_measured_values: any_measured,
            receipt: first_receipt,
        });
    }

    // Check all 11 Habitat kill gates (clauses a, e, f).
    for kspec in &HABITAT_KILL_SPECS {
        let matched = by_id.get(kspec.id).map(Vec::as_slice).unwrap_or(&[]);
        if matched.is_empty() {
            findings.push(HabitatFinding {
                clause: "a".to_owned(),
                id: kspec.id.to_owned(),
                code: "missing-kill-row".to_owned(),
                detail: format!(
                    "Habitat kill gate `{}` is absent from registries/gates.toml",
                    kspec.id
                ),
            });
            continue;
        }
        if matched.len() > 1 {
            findings.push(HabitatFinding {
                clause: "a".to_owned(),
                id: kspec.id.to_owned(),
                code: "duplicate-id".to_owned(),
                detail: format!(
                    "Habitat kill gate `{}` appears {} times in registries/gates.toml",
                    kspec.id,
                    matched.len()
                ),
            });
        }
        let row = matched[0];
        if !row.is_kill() {
            findings.push(HabitatFinding {
                clause: "a".to_owned(),
                id: kspec.id.to_owned(),
                code: "wrong-kind".to_owned(),
                detail: format!("`{}` must have kind `kill`", kspec.id),
            });
        }
        if row.kill.decided.as_deref() != Some(kspec.decided) {
            findings.push(HabitatFinding {
                clause: "e".to_owned(),
                id: kspec.id.to_owned(),
                code: "kill-decided-mismatch".to_owned(),
                detail: format!(
                    "`{}` decided milestone {:?} != expected `{}`",
                    kspec.id, row.kill.decided, kspec.decided
                ),
            });
        }
        if row.kill.mode != kspec.mode {
            findings.push(HabitatFinding {
                clause: "e".to_owned(),
                id: kspec.id.to_owned(),
                code: "kill-mode-mismatch".to_owned(),
                detail: format!(
                    "`{}` mode `{}` != expected `{}`",
                    kspec.id,
                    row.kill.mode.as_str(),
                    kspec.mode.as_str()
                ),
            });
        }
        let actual_reads: Vec<&str> = row.kill.reads.iter().map(String::as_str).collect();
        if actual_reads.as_slice() != kspec.reads {
            findings.push(HabitatFinding {
                clause: "e".to_owned(),
                id: kspec.id.to_owned(),
                code: "kill-reads-mismatch".to_owned(),
                detail: format!(
                    "`{}` reads {:?} != expected {:?}",
                    kspec.id, actual_reads, kspec.reads
                ),
            });
        }
        if row
            .kill
            .trigger
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
            || row
                .kill
                .fallback
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
        {
            findings.push(HabitatFinding {
                clause: "e".to_owned(),
                id: kspec.id.to_owned(),
                code: "kill-empty-trigger-or-fallback".to_owned(),
                detail: format!("`{}` must carry non-empty trigger and fallback", kspec.id),
            });
        }

        // Clause (c) & (e): past-due undecided kill gates fail; once decided, ADR must exist on disk.
        let mut kill_statuses = Vec::new();
        if row.kill.decisions.is_empty() {
            kill_statuses.push(format!("{}:not-decided", kspec.decided));
            if let Some(clock) = options.milestone_clock
                && let Some(dec_ms) = MilestoneId::parse(kspec.decided)
                && dec_ms < clock
            {
                findings.push(HabitatFinding {
                    clause: "c".to_owned(),
                    id: kspec.id.to_owned(),
                    code: "past-due-without-record".to_owned(),
                    detail: format!(
                        "`{}` (decided at {}) has no decision record at milestone clock {}",
                        kspec.id,
                        kspec.decided,
                        clock.as_str()
                    ),
                });
            }
        } else {
            for (didx, dec) in row.kill.decisions.iter().enumerate() {
                let exit_label = dec
                    .effective_exit(row.kill.decided.as_deref())
                    .unwrap_or(kspec.decided);
                kill_statuses.push(format!("{exit_label}:{}", dec.outcome.as_str()));
                let decided_needs_adr = matches!(
                    dec.outcome,
                    KillOutcome::Fired
                        | KillOutcome::NotFired
                        | KillOutcome::Deferred
                        | KillOutcome::NotReached
                );
                if decided_needs_adr {
                    let adr_path = dec.adr.trim();
                    if adr_path.is_empty() {
                        findings.push(HabitatFinding {
                            clause: "e".to_owned(),
                            id: kspec.id.to_owned(),
                            code: "kill-decision-missing-adr".to_owned(),
                            detail: format!(
                                "`{}` decision[{didx}] ({}) has empty `adr` path",
                                kspec.id,
                                dec.outcome.as_str()
                            ),
                        });
                    } else if let Some(root) = &options.adr_root
                        && (adr_path.contains("..")
                            || adr_path.contains('\\')
                            || !adr_exists(root, adr_path))
                    {
                        findings.push(HabitatFinding {
                            clause: "e".to_owned(),
                            id: kspec.id.to_owned(),
                            code: "kill-decision-missing-adr".to_owned(),
                            detail: format!(
                                "`{}` decision[{didx}] cites missing ADR `{adr_path}` (expected under {DECISION_ADR_DIR})",
                                kspec.id
                            ),
                        });
                    }
                }
            }
        }

        rows.push(HabitatRowStatus {
            id: kspec.id.to_owned(),
            kind: "kill".to_owned(),
            due_milestone: kspec.decided.to_owned(),
            part_statuses: kill_statuses,
            beads: kspec
                .deciding_beads
                .iter()
                .map(|b| (*b).to_owned())
                .collect(),
            script: None,
            controls: Vec::new(),
            tiers: Vec::new(),
            has_measured_values: false,
            receipt: row
                .kill
                .decisions
                .first()
                .map(|d| d.adr.clone())
                .filter(|s| !s.is_empty()),
        });
    }

    // Clause (f): precedence notes — KILL-FILM is Traction's, distinct from KILL-ADVECT.
    if let (Some(film_rows), Some(adv_rows)) = (by_id.get("KILL-FILM"), by_id.get("KILL-ADVECT"))
        && let (Some(film), Some(adv)) = (film_rows.first(), adv_rows.first())
    {
        if film.section.starts_with("19.") {
            findings.push(HabitatFinding {
                clause: "f".to_owned(),
                id: "KILL-FILM".to_owned(),
                code: "precedence-kill-film-owner".to_owned(),
                detail: "KILL-FILM belongs to Traction (§18), never Habitat (§19); Habitat owns KILL-ADVECT".to_owned(),
            });
        }
        if !adv.section.starts_with("19.") {
            findings.push(HabitatFinding {
                clause: "f".to_owned(),
                id: "KILL-ADVECT".to_owned(),
                code: "precedence-kill-advect-owner".to_owned(),
                detail: "KILL-ADVECT must belong to Habitat (§19)".to_owned(),
            });
        }
    }

    // Also verify no duplicate IDs across the 27-entry spec itself.
    let distinct_ids: BTreeSet<&str> = HABITAT_GATE_IDS
        .iter()
        .chain(HABITAT_KILL_IDS.iter())
        .copied()
        .collect();
    debug_assert_eq!(distinct_ids.len(), 27);

    findings.sort();
    findings.dedup();

    HabitatGatesReport {
        gate_count: HABITAT_GATE_SPECS.len(),
        kill_count: HABITAT_KILL_SPECS.len(),
        rows,
        findings,
    }
}
