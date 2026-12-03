#![deny(unsafe_code)]

//! Skeleton chapter gate, kill-gate, pilot, and open-question pre-registration
//! (`N14b-26`, §14.15–§14.17, §38.5, §40, §42).
//!
//! Supplies the Skeleton chapter's side of:
//! - Eleven convergence gates (`GATE-SKEL-01`..`GATE-SKEL-11`),
//! - Five kill gates (`KILL-SKEL-SUBST`, `KILL-SKEL-PORT`, `KILL-SKEL-ALIAS`,
//!   `KILL-SKEL-SEXPR`, `KILL-SKEL-CELL`),
//! - Six Frontier pilots (`PILOT-SKEL-01`..`PILOT-SKEL-06`), and
//! - Four open questions (`OPEN-SKEL-1`..`OPEN-SKEL-4`).
//!
//! This module creates no gate, kill, or open-question record: `registries/gates.toml`
//! (`N40-02`, `N40-10`, `N40-23`, `N40-29`) and `registries/open.toml` (`N41-OPEN1`)
//! remain the sole authoritative record stores. All `[[gate]]` declaration blocks are
//! read exclusively through `frob_core::contract::read_gate_decls` (single-parser
//! invariant, `N34x-02`).
//!
//! Standing rules: zero `unsafe`, zero stdout/stderr printing (L-7), pure `std` +
//! `frob-core`, determinism class D0.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use frob_core::canon::{self, CanonError, Canonical, Value as CanonValue};
use frob_core::contract::{ClaimKind, GateDecl, GateRole, read_gate_decls};

use crate::exit::open::{Deadline, DefaultEffect, Milestone, OpenRegister, OpenStatus};
use crate::pilots::{PilotRegister, PilotStatus, PilotTier};

use super::row::{Claim, Status};
use super::validate::{GateRow, Kind, Part, Register};

/// Crate contract path holding the Skeleton chapter owner `[[gate]]` declarations
/// until `crates/frob-design/contract.toml` lands.
pub const SKEL_CONTRACT_TOML_REL: &str = "crates/frob-conformance/contract.toml";

/// The 11 Skeleton convergence gate identifiers in canonical specification order.
pub const SKEL_GATE_IDS: &[&str] = &[
    "GATE-SKEL-01",
    "GATE-SKEL-02",
    "GATE-SKEL-03",
    "GATE-SKEL-04",
    "GATE-SKEL-05",
    "GATE-SKEL-06",
    "GATE-SKEL-07",
    "GATE-SKEL-08",
    "GATE-SKEL-09",
    "GATE-SKEL-10",
    "GATE-SKEL-11",
];

/// The 5 Skeleton kill gate identifiers in canonical specification order.
pub const SKEL_KILL_IDS: &[&str] = &[
    "KILL-SKEL-SUBST",
    "KILL-SKEL-PORT",
    "KILL-SKEL-ALIAS",
    "KILL-SKEL-SEXPR",
    "KILL-SKEL-CELL",
];

/// The 6 Skeleton Frontier pilot identifiers in canonical specification order.
pub const SKEL_PILOT_IDS: &[&str] = &[
    "PILOT-SKEL-01",
    "PILOT-SKEL-02",
    "PILOT-SKEL-03",
    "PILOT-SKEL-04",
    "PILOT-SKEL-05",
    "PILOT-SKEL-06",
];

/// The 4 Skeleton open-question identifiers in canonical specification order.
pub const SKEL_OPEN_IDS: &[&str] = &["OPEN-SKEL-1", "OPEN-SKEL-2", "OPEN-SKEL-3", "OPEN-SKEL-4"];

/// Round-4 review note 1 verbatim counted falsifier required on `PILOT-SKEL-02` (`N14a-23`).
pub const LIMB_PORT_FALSIFIER: &str = "any non-zero entry-wise difference between the two routes (0 differing entries required), or a definite matrix (rank 6) from either route";

/// Per-part recorder assignment for a Skeleton convergence gate (`N38b-19`: one recorder per part).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkelPartCarrier {
    pub milestone: &'static str,
    pub scope: &'static str,
    /// Exactly one recorder bead key per part (`recorders.len() == 1`).
    pub recorders: &'static [&'static str],
    /// Additional measuring / supporting bead keys for this part.
    pub supporting: &'static [&'static str],
}

impl SkelPartCarrier {
    /// Expected `milestone_parts` entry string `"<milestone>: <scope>"`.
    #[must_use]
    pub fn milestone_part_label(&self) -> String {
        format!("{}: {}", self.milestone, self.scope)
    }
}

/// Chapter-side specification of one Skeleton convergence gate (`N14b-26`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkelGateSpec {
    pub id: &'static str,
    pub claim: Claim,
    pub earliest: &'static str,
    pub parts: &'static [SkelPartCarrier],
    pub measured_by: &'static [&'static str],
    pub criterion: &'static str,
    pub required_tokens: &'static [&'static str],
    pub kill_gate: Option<&'static str>,
}

/// Chapter-side specification of one Skeleton kill gate (`N14b-26`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkelKillSpec {
    pub id: &'static str,
    pub decided_milestone: &'static str,
    pub decision_bead: &'static str,
    pub required_trigger_tokens: &'static [&'static str],
}

/// Chapter-side specification of one Skeleton Frontier pilot (`N14b-26` + Round-4 note 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkelPilotSpec {
    pub id: &'static str,
    pub bead: &'static str,
    pub gated_beads: &'static [&'static str],
    pub kill_gate: &'static str,
    pub milestone: &'static str,
}

/// Status of an open-question default check at M1 (`N14b-26`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SkelOpenDefaultState {
    Tombstoned,
    AppliedAtM1,
    DueM3,
}

impl SkelOpenDefaultState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tombstoned => "tombstoned",
            Self::AppliedAtM1 => "applied-at-m1",
            Self::DueM3 => "due M3",
        }
    }
}

/// Preflight default contract applied at M1 and tracked for M3 (`N14b-26`, `N41-OPEN1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkelPreflightDefaults {
    /// `OPEN-SKEL-2`: provenance label for card prices (`"assumed"`).
    pub price_provenance: &'static str,
    /// `OPEN-SKEL-2`: whether the cost budget is advisory under default data.
    pub cost_budget_advisory: bool,
    /// `OPEN-SKEL-2`: whether `--strict-data` refuses a cost verdict.
    pub strict_data_refuses_cost_verdict: bool,
    /// `OPEN-SKEL-4`: whether `lattice` fill stays isotropic fraction only.
    pub lattice_fill_isotropic_only: bool,
    /// `OPEN-SKEL-4`: whether the isotropic assumption is printed in the check report.
    pub lattice_assumption_printed: bool,
    /// `OPEN-SKEL-3`: current check status (`DueM3` until `N14b-13` runs).
    pub open_skel_3_state: SkelOpenDefaultState,
    /// `OPEN-SKEL-3`: carrying stage-8 bead key (`"N14b-13"`).
    pub open_skel_3_carrier: &'static str,
    /// `OPEN-SKEL-3`: carrying test name (`"family_default_grid_recorded"`).
    pub open_skel_3_test: &'static str,
    /// `OPEN-SKEL-3`: option-recording decision bead (`"N14b-17"`).
    pub open_skel_3_option_bead: &'static str,
    /// `OPEN-SKEL-3`: whether `N14b-13`'s `family_default_grid_recorded` test has actually run.
    pub open_skel_3_carrier_test_ran: bool,
}

impl Default for SkelPreflightDefaults {
    fn default() -> Self {
        Self {
            price_provenance: "assumed",
            cost_budget_advisory: true,
            strict_data_refuses_cost_verdict: true,
            lattice_fill_isotropic_only: true,
            lattice_assumption_printed: true,
            open_skel_3_state: SkelOpenDefaultState::DueM3,
            open_skel_3_carrier: "N14b-13",
            open_skel_3_test: "family_default_grid_recorded",
            open_skel_3_option_bead: "N14b-17",
            open_skel_3_carrier_test_ran: false,
        }
    }
}

/// All 11 Skeleton convergence gate specifications (`N14b-26`).
pub const SKEL_GATE_SPECS: &[SkelGateSpec] = &[
    SkelGateSpec {
        id: "GATE-SKEL-01",
        claim: Claim::Parity,
        earliest: "M1",
        parts: &[SkelPartCarrier {
            milestone: "M1",
            scope: "whole",
            recorders: &["N14b-24"],
            supporting: &["BD-065", "BD-066", "N14a-31"],
        }],
        measured_by: &["N14b-24", "BD-065", "BD-066", "N14a-31"],
        criterion: "Each reference robot imports with forward-kinematics parity against the oracle within 10⁻⁹ m and 10⁻⁹ rad over 10⁴ configurations, and its loss report lists every dropped field found by a field-coverage diff",
        required_tokens: &["10⁻⁹", "10⁴"],
        kill_gate: None,
    },
    SkelGateSpec {
        id: "GATE-SKEL-02",
        claim: Claim::KnownAnswer,
        earliest: "M1",
        parts: &[SkelPartCarrier {
            milestone: "M1",
            scope: "whole",
            recorders: &["BD-063"],
            supporting: &["N14b-25"],
        }],
        measured_by: &["BD-063", "N14b-25"],
        criterion: "Functor laws and incremental-equals-full hold on 10⁴ random designs and edits",
        required_tokens: &["10⁴"],
        kill_gate: None,
    },
    SkelGateSpec {
        id: "GATE-SKEL-03",
        claim: Claim::KnownAnswer,
        earliest: "M1",
        parts: &[
            SkelPartCarrier {
                milestone: "M1",
                scope: "archetypes landed",
                recorders: &["N14b-06"],
                supporting: &[],
            },
            SkelPartCarrier {
                milestone: "M3",
                scope: "all eighteen",
                recorders: &["BD-247"],
                supporting: &[],
            },
        ],
        measured_by: &["N14b-06", "BD-247"],
        criterion: "Each of the eighteen archetypes compiles, passes stages 1 to 6 of `design check` with no refusal, has the symmetry groups on file, and stands or rolls under its baseline controller at the milestone the standing gate gives for it",
        required_tokens: &["eighteen"],
        kill_gate: None,
    },
    SkelGateSpec {
        id: "GATE-SKEL-04",
        claim: Claim::KnownAnswer,
        earliest: "M1",
        parts: &[
            SkelPartCarrier {
                milestone: "M1",
                scope: "stages 1 to 6",
                recorders: &["BD-110"],
                supporting: &["N14b-19"],
            },
            SkelPartCarrier {
                milestone: "M3",
                scope: "stages 7 and 8",
                recorders: &["BD-244"],
                supporting: &[],
            },
        ],
        measured_by: &["BD-110", "N14b-19", "BD-244"],
        criterion: "Stages 1 to 6: of 100 seeded defects, with at least two per refusal code, all 100 refused and at least 95 by the stage and code that own them; zero refusals on the eighteen archetypes and on 10³ random valid designs. Stages 7 and 8: of 40 planted cases at least 36 decided correctly within budget and none decided wrongly",
        required_tokens: &["100", "95", "10³", "40", "36"],
        kill_gate: Some("KILL-SKEL-ALIAS"),
    },
    SkelGateSpec {
        id: "GATE-SKEL-05",
        claim: Claim::KnownAnswer,
        earliest: "M1",
        parts: &[SkelPartCarrier {
            milestone: "M1",
            scope: "whole",
            recorders: &["N14a-28"],
            supporting: &["BD-057"],
        }],
        measured_by: &["N14a-28", "BD-057"],
        criterion: "The two views agree and canonicalization is idempotent on 10⁴ random designs; a JavaScript client's round trip of every wide integer and hash matches the native decoder",
        required_tokens: &["10⁴"],
        kill_gate: Some("KILL-SKEL-SEXPR"),
    },
    SkelGateSpec {
        id: "GATE-SKEL-06",
        claim: Claim::KnownAnswer,
        earliest: "M1",
        parts: &[SkelPartCarrier {
            milestone: "M1",
            scope: "whole",
            recorders: &["N14a-30"],
            supporting: &["BD-077"],
        }],
        measured_by: &["N14a-30", "BD-077"],
        criterion: "Substitution controls: the mirror swap reuses every sibling product bit-identically; the shared-bus edit invalidates every electrical and thermal product; a reversed port sign refuses; the invalidation invariant holds on 10⁴ random edits",
        required_tokens: &["10⁴"],
        kill_gate: Some("KILL-SKEL-SUBST"),
    },
    SkelGateSpec {
        id: "GATE-SKEL-07",
        claim: Claim::KnownAnswer,
        earliest: "M1",
        parts: &[
            SkelPartCarrier {
                milestone: "M1",
                scope: "whole",
                recorders: &["N14b-06"],
                supporting: &["BD-062"],
            },
            SkelPartCarrier {
                milestone: "M3",
                scope: "all eighteen",
                recorders: &["BD-246"],
                supporting: &[],
            },
        ],
        measured_by: &["N14b-06", "BD-246", "BD-062"],
        criterion: "Shell moments equal their closed forms exactly; the mass of each archetype lies within 15% of the mass on file for its reference robot where one exists",
        required_tokens: &["15%"],
        kill_gate: None,
    },
    SkelGateSpec {
        id: "GATE-SKEL-08",
        claim: Claim::KnownAnswer,
        earliest: "M1",
        parts: &[SkelPartCarrier {
            milestone: "M1",
            scope: "whole",
            recorders: &["N14a-29"],
            supporting: &["BD-059"],
        }],
        measured_by: &["N14a-29", "BD-059"],
        criterion: "Patches: a stale parent refuses in 100 of 100 trials; a repeated idempotency key returns the same `DesignId`; a schema migration leaves forward kinematics and mass properties bit-identical and old runs replayable",
        required_tokens: &["100 of 100"],
        kill_gate: None,
    },
    SkelGateSpec {
        id: "GATE-SKEL-09",
        claim: Claim::KnownAnswer,
        earliest: "M3",
        parts: &[SkelPartCarrier {
            milestone: "M3",
            scope: "whole",
            recorders: &["N14b-32"],
            supporting: &["N14b-28", "N14b-29"],
        }],
        measured_by: &["N14b-32", "N14b-28", "N14b-29"],
        criterion: "The two stance cases and the trot counterexample exactly; inner ⊆ outer on 10⁴ random directions per archetype module; an edit inside one module re-characterizes one table and no other",
        required_tokens: &["10⁴"],
        kill_gate: None,
    },
    SkelGateSpec {
        id: "GATE-SKEL-10",
        claim: Claim::DesignComparison,
        earliest: "M4",
        parts: &[SkelPartCarrier {
            milestone: "M4",
            scope: "whole",
            recorders: &["N14b-30"],
            supporting: &[],
        }],
        measured_by: &["N14b-30"],
        criterion: "On 200 assemblies across the wheeled, tracked, legged and hybrid families, on carrying, ramp and threshold tasks inside the validity regime: discarding the bottom 90% by the composed screen keeps at least 9 of the true top 10 found by batched evaluation; Spearman ρ at least 0.75 on energy per metre and on payload capacity; every audited `outer` exclusion fails its quasi-static requirement on the referee",
        required_tokens: &["200", "90%", "9 of the true top 10", "0.75"],
        kill_gate: Some("KILL-SKEL-CELL"),
    },
    SkelGateSpec {
        id: "GATE-SKEL-11",
        claim: Claim::KnownAnswer,
        earliest: "M1",
        parts: &[SkelPartCarrier {
            milestone: "M1",
            scope: "whole",
            recorders: &["N14b-24"],
            supporting: &["N14b-33", "N14b-34"],
        }],
        measured_by: &["N14b-24", "N14b-33", "N14b-34"],
        criterion: "On 10³ random trees with fixed joints the folded model's mass, first moment and pseudo-inertia equal the sums over the unfolded links exactly in rationals and to 10⁻¹² relative in double precision; forward dynamics of the folded model and of the unfolded model with the joints held as constraints on the referee agree to 10⁻⁹; every named attachment resolves to the same world pose at 100 random configurations; the hand case is exact and the mutant without the offset term fails it; the `g1-reduced-30` profile reports its omissions, sums to 31.96314202 kg, and the 320 N fixture passes on it and fails on the full import",
        required_tokens: &["10³", "10⁻¹²", "10⁻⁹", "100", "31.96314202", "320"],
        kill_gate: None,
    },
];

/// All 5 Skeleton kill gate specifications (`N14b-26`).
pub const SKEL_KILL_SPECS: &[SkelKillSpec] = &[
    SkelKillSpec {
        id: "KILL-SKEL-SUBST",
        decided_milestone: "M1",
        decision_bead: "N14a-16",
        required_trigger_tokens: &["20%"],
    },
    SkelKillSpec {
        id: "KILL-SKEL-PORT",
        decided_milestone: "M5",
        decision_bead: "N14a-24",
        required_trigger_tokens: &[],
    },
    SkelKillSpec {
        id: "KILL-SKEL-ALIAS",
        decided_milestone: "M3",
        decision_bead: "N14b-16",
        required_trigger_tokens: &[],
    },
    SkelKillSpec {
        id: "KILL-SKEL-SEXPR",
        decided_milestone: "M1",
        decision_bead: "N14a-20",
        required_trigger_tokens: &[],
    },
    SkelKillSpec {
        id: "KILL-SKEL-CELL",
        decided_milestone: "M4",
        decision_bead: "N14b-31",
        required_trigger_tokens: &["90%", "0.75"],
    },
];

/// All 6 Skeleton Frontier pilot specifications (`N14b-26` + Round-4 note 1).
pub const SKEL_PILOT_SPECS: &[SkelPilotSpec] = &[
    SkelPilotSpec {
        id: "PILOT-SKEL-01",
        bead: "N14a-15",
        gated_beads: &["BD-077"],
        kill_gate: "KILL-SKEL-SUBST",
        milestone: "M1",
    },
    SkelPilotSpec {
        id: "PILOT-SKEL-02",
        bead: "N14a-23",
        gated_beads: &["N14a-22"],
        kill_gate: "KILL-SKEL-PORT",
        milestone: "M5",
    },
    SkelPilotSpec {
        id: "PILOT-SKEL-03",
        bead: "N14b-14",
        gated_beads: &["N14b-12"],
        kill_gate: "KILL-FCLEAR",
        milestone: "M3",
    },
    SkelPilotSpec {
        id: "PILOT-SKEL-04",
        bead: "N14b-15",
        gated_beads: &["N14b-13"],
        kill_gate: "KILL-SKEL-ALIAS",
        milestone: "M3",
    },
    SkelPilotSpec {
        id: "PILOT-SKEL-05",
        bead: "N14b-23",
        gated_beads: &["N14bp1-03"],
        kill_gate: "to-register",
        milestone: "M6",
    },
    SkelPilotSpec {
        id: "PILOT-SKEL-06",
        bead: "N14b-27",
        gated_beads: &["N14b-28", "N14b-29"],
        kill_gate: "KILL-SKEL-CELL",
        milestone: "M3",
    },
];

/// Closed finding reasons emitted by [`check_skel_preregistration`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SkelFindingKind {
    MissingRecord,
    DuplicateRecord,
    WrongKind,
    UnassignedTier,
    UnexpectedStatus,
    StatusWithoutControls,
    MissingDeclaration,
    DuplicateDeclaration,
    DeclarationRoleMismatch,
    DeclarationClaimMismatch,
    DeclarationPartsMismatch,
    DeclarationCriterionMismatch,
    ThresholdTokenMissing,
    MissingCarrier,
    DuplicatePartRecorder,
    UnknownBeadKey,
    KillMissingField,
    KillUnexpectedDecision,
    KillDecidedMismatch,
    PilotMissing,
    PilotIncomplete,
    PilotNoteMismatch,
    OpenMissing,
    OpenDefaultMismatch,
    OpenPrematureApplied,
}

impl SkelFindingKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MissingRecord => "missing-record",
            Self::DuplicateRecord => "duplicate-record",
            Self::WrongKind => "wrong-kind",
            Self::UnassignedTier => "unassigned-tier",
            Self::UnexpectedStatus => "unexpected-status",
            Self::StatusWithoutControls => "pass-without-control",
            Self::MissingDeclaration => "missing-declaration",
            Self::DuplicateDeclaration => "duplicate-declaration",
            Self::DeclarationRoleMismatch => "declaration-role-mismatch",
            Self::DeclarationClaimMismatch => "declaration-claim-mismatch",
            Self::DeclarationPartsMismatch => "declaration-parts-mismatch",
            Self::DeclarationCriterionMismatch => "declaration-criterion-mismatch",
            Self::ThresholdTokenMissing => "threshold-token-missing",
            Self::MissingCarrier => "missing-carrier",
            Self::DuplicatePartRecorder => "duplicate-part-recorder",
            Self::UnknownBeadKey => "unknown-bead-key",
            Self::KillMissingField => "kill-missing-field",
            Self::KillUnexpectedDecision => "kill-unexpected-decision",
            Self::KillDecidedMismatch => "kill-decided-mismatch",
            Self::PilotMissing => "pilot-missing",
            Self::PilotIncomplete => "pilot-incomplete",
            Self::PilotNoteMismatch => "pilot-note-mismatch",
            Self::OpenMissing => "open-missing",
            Self::OpenDefaultMismatch => "open-default-mismatch",
            Self::OpenPrematureApplied => "open-premature-applied",
        }
    }
}

/// One deterministic finding from [`check_skel_preregistration`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SkelFinding {
    pub id: String,
    pub kind: SkelFindingKind,
    pub detail: String,
}

/// Unified per-row summary emitted in D0 JSON / NDJSON by `skel_gate_status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkelRowSummary {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub earliest: String,
    pub carrier: String,
    pub carriers: Vec<String>,
    pub control_count: usize,
}

impl Canonical for SkelRowSummary {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("carrier", &self.carrier)?;
            o.array("carriers", |arr| {
                for c in &self.carriers {
                    arr.push_str(c);
                }
                Ok(())
            })?;
            o.int53("control_count", self.control_count as i64)?;
            o.str("earliest", &self.earliest)?;
            o.str("id", &self.id)?;
            o.str("kind", &self.kind)?;
            o.str("status", &self.status)?;
            Ok(())
        })
    }
}

/// Complete deterministic D0 pre-registration audit report (`N14b-26`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkelPreregReport {
    pub ok: bool,
    pub gate_count: usize,
    pub kill_count: usize,
    pub pilot_count: usize,
    pub open_count: usize,
    pub rows_present: usize,
    pub rows_without_carrier: usize,
    pub rows: Vec<SkelRowSummary>,
    pub findings: Vec<SkelFinding>,
}

impl SkelPreregReport {
    /// Render canonical D0 JSON via `frob_core::canon`.
    pub fn to_canonical_json(&self) -> Result<String, CanonError> {
        let bytes = canon::to_canonical(self)?;
        Ok(bytes.as_str().to_owned())
    }
}

impl Canonical for SkelPreregReport {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.array("findings", |arr| {
                for f in &self.findings {
                    arr.push_object(|fo| {
                        fo.str("detail", &f.detail)?;
                        fo.str("id", &f.id)?;
                        fo.str("kind", f.kind.as_str())?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.int53("gate_count", self.gate_count as i64)?;
            o.int53("kill_count", self.kill_count as i64)?;
            o.bool("ok", self.ok)?;
            o.int53("open_count", self.open_count as i64)?;
            o.int53("pilot_count", self.pilot_count as i64)?;
            o.array("rows", |arr| {
                for r in &self.rows {
                    arr.push(|v| r.write(v))?;
                }
                Ok(())
            })?;
            o.int53("rows_present", self.rows_present as i64)?;
            o.int53("rows_without_carrier", self.rows_without_carrier as i64)?;
            Ok(())
        })
    }
}

/// Load Skeleton owner `[[gate]]` declarations from `crates/frob-conformance/contract.toml`
/// exclusively via `frob_core::contract::read_gate_decls` (`N34x-02`).
pub fn load_skel_declarations(root: &Path) -> Result<Vec<GateDecl>, String> {
    let path = root.join(SKEL_CONTRACT_TOML_REL);
    let all = read_gate_decls(&path).map_err(|e| format!("{SKEL_CONTRACT_TOML_REL}: {e}"))?;
    Ok(all
        .into_iter()
        .filter(|d| d.id.starts_with("GATE-SKEL-") || d.id.starts_with("KILL-SKEL-"))
        .collect())
}

/// Extract all registered bead keys (`"[<KEY>]"`) from `.beads/issues.jsonl` under `root`,
/// falling back to `planning/fable/beads/defs/*/*.md` stems when `.beads/issues.jsonl` is
/// absent (for example on remote build workers that exclude `.beads/`).
///
/// Returns `Ok(None)` only when neither bead source exists under `root` (for example in an
/// isolated scratch fixture without a beads store).
pub fn load_known_bead_keys(root: &Path) -> Result<Option<BTreeSet<String>>, String> {
    let path = root.join(".beads/issues.jsonl");
    if path.is_file() {
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("failed reading {}: {e}", path.display()))?;
        let mut keys = BTreeSet::new();
        for line in text.lines() {
            // Every bead record carries `"title":"[<KEY>] ..."` (with optional space after `:`).
            let Some(pos) = line.find("\"title\"") else {
                continue;
            };
            let rest = &line[pos + "\"title\"".len()..];
            let Some(open_quote) = rest.find('"') else {
                continue;
            };
            let after_quote = &rest[open_quote + 1..];
            if let Some(after_bracket) = after_quote.strip_prefix('[')
                && let Some(close) = after_bracket.find(']')
            {
                let key = &after_bracket[..close];
                if !key.is_empty()
                    && key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                {
                    keys.insert(key.to_owned());
                }
            }
        }
        return Ok(Some(keys));
    }

    let defs_dir = root.join("planning/fable/beads/defs");
    if !defs_dir.is_dir() {
        return Ok(None);
    }
    let mut keys = BTreeSet::new();
    let units = fs::read_dir(&defs_dir)
        .map_err(|e| format!("failed reading {}: {e}", defs_dir.display()))?;
    for unit_entry in units {
        let unit_entry = unit_entry
            .map_err(|e| format!("failed reading entry in {}: {e}", defs_dir.display()))?;
        let unit_path = unit_entry.path();
        if !unit_path.is_dir() {
            continue;
        }
        let files = fs::read_dir(&unit_path)
            .map_err(|e| format!("failed reading {}: {e}", unit_path.display()))?;
        for file_entry in files {
            let file_entry = file_entry
                .map_err(|e| format!("failed reading entry in {}: {e}", unit_path.display()))?;
            let fpath = file_entry.path();
            if fpath.extension().and_then(|e| e.to_str()) == Some("md")
                && let Some(stem) = fpath.file_stem().and_then(|s| s.to_str())
                && !stem.is_empty()
            {
                keys.insert(stem.to_owned());
            }
        }
    }
    if keys.is_empty() {
        Ok(None)
    } else {
        Ok(Some(keys))
    }
}

/// Check that every part specification and declaration obeys the one-recorder-per-part
/// invariant (`N38b-19`, `N14b-26` `every_row_has_carrier`).
///
/// Exposed separately so unit tests can directly verify that a synthetic part naming
/// two recorders is rejected.
#[must_use]
pub fn check_part_recorders(
    gate_id: &str,
    parts: &[SkelPartCarrier],
    decl_measured_by: &[String],
    known_beads: Option<&BTreeSet<String>>,
) -> Vec<SkelFinding> {
    let mut findings = Vec::new();
    if decl_measured_by.is_empty() {
        findings.push(SkelFinding {
            id: gate_id.to_owned(),
            kind: SkelFindingKind::MissingCarrier,
            detail: format!("`{gate_id}` declaration `measured_by` is empty"),
        });
        return findings;
    }

    for part in parts {
        if part.recorders.is_empty() {
            findings.push(SkelFinding {
                id: gate_id.to_owned(),
                kind: SkelFindingKind::MissingCarrier,
                detail: format!(
                    "`{gate_id}` part `{}` names no recorder bead",
                    part.milestone_part_label()
                ),
            });
            continue;
        }
        if part.recorders.len() > 1 {
            findings.push(SkelFinding {
                id: gate_id.to_owned(),
                kind: SkelFindingKind::DuplicatePartRecorder,
                detail: format!(
                    "`{gate_id}` part `{}` names {} recorders ({:?}); exactly 1 recorder per part is permitted (N38b-19)",
                    part.milestone_part_label(),
                    part.recorders.len(),
                    part.recorders
                ),
            });
        }
        for &rec in part.recorders {
            if !decl_measured_by.iter().any(|k| k == rec) {
                findings.push(SkelFinding {
                    id: gate_id.to_owned(),
                    kind: SkelFindingKind::MissingCarrier,
                    detail: format!(
                        "`{gate_id}` part `{}` recorder `{rec}` is absent from declaration `measured_by`",
                        part.milestone_part_label()
                    ),
                });
            }
        }
    }

    // Earliest part's single recorder MUST appear first in `measured_by`.
    if let Some(first_part) = parts.first()
        && first_part.recorders.len() == 1
        && decl_measured_by.first().map(String::as_str) != Some(first_part.recorders[0])
    {
        findings.push(SkelFinding {
            id: gate_id.to_owned(),
            kind: SkelFindingKind::MissingCarrier,
            detail: format!(
                "`{gate_id}` declaration `measured_by` must list earliest-part recorder `{}` first, found `{}`",
                first_part.recorders[0], decl_measured_by[0]
            ),
        });
    }

    // Reject duplicate keys in `measured_by` (e.g., two copies of a recorder).
    let mut seen = BTreeSet::new();
    for key in decl_measured_by {
        if !seen.insert(key.as_str()) {
            findings.push(SkelFinding {
                id: gate_id.to_owned(),
                kind: SkelFindingKind::DuplicatePartRecorder,
                detail: format!(
                    "`{gate_id}` declaration `measured_by` repeats carrier key `{key}`"
                ),
            });
        }
        if let Some(known) = known_beads
            && !known.contains(key.as_str())
        {
            findings.push(SkelFinding {
                id: gate_id.to_owned(),
                kind: SkelFindingKind::UnknownBeadKey,
                detail: format!(
                    "`{gate_id}` carrier `{key}` does not resolve in `.beads/issues.jsonl`"
                ),
            });
        }
    }

    findings
}

/// Validate `OPEN-SKEL-1..4` against the M1 preflight defaults and M3 stage-8 carrier rule
/// (`N14b-26` `open_defaults_applied`).
#[must_use]
pub fn check_open_defaults(
    open_reg: &OpenRegister,
    defaults: &SkelPreflightDefaults,
    known_beads: Option<&BTreeSet<String>>,
) -> Vec<SkelFinding> {
    let mut findings = Vec::new();

    // OPEN-SKEL-1: tombstoned / closed by ADR-SKEL-02 (N41-OPEN1).
    match open_reg.resolve("OPEN-SKEL-1") {
        None => findings.push(SkelFinding {
            id: "OPEN-SKEL-1".to_owned(),
            kind: SkelFindingKind::OpenMissing,
            detail: "OPEN-SKEL-1 missing from registries/open.toml".to_owned(),
        }),
        Some(row) => {
            if row.status != OpenStatus::Closed {
                findings.push(SkelFinding {
                    id: "OPEN-SKEL-1".to_owned(),
                    kind: SkelFindingKind::OpenDefaultMismatch,
                    detail: format!(
                        "OPEN-SKEL-1 must be closed/tombstoned, found `{}`",
                        row.status.as_str()
                    ),
                });
            }
        }
    }

    // OPEN-SKEL-2: prices assumed, cost budget advisory, --strict-data refuses cost verdict.
    match open_reg.resolve("OPEN-SKEL-2") {
        None => findings.push(SkelFinding {
            id: "OPEN-SKEL-2".to_owned(),
            kind: SkelFindingKind::OpenMissing,
            detail: "OPEN-SKEL-2 missing from registries/open.toml".to_owned(),
        }),
        Some(row) => {
            let def_low = row.default.to_ascii_lowercase();
            let matches_contract = defaults.price_provenance == "assumed"
                && defaults.cost_budget_advisory
                && defaults.strict_data_refuses_cost_verdict
                && def_low.contains("assumed")
                && def_low.contains("advisory")
                && def_low.contains("--strict-data")
                && row.default_effect == DefaultEffect::LabelsResult;
            if !matches_contract {
                findings.push(SkelFinding {
                    id: "OPEN-SKEL-2".to_owned(),
                    kind: SkelFindingKind::OpenDefaultMismatch,
                    detail: format!(
                        "OPEN-SKEL-2 default `{}` (effect `{}`) disagrees with M1 preflight contract",
                        row.default,
                        row.default_effect.as_str()
                    ),
                });
            }
        }
    }

    // OPEN-SKEL-3: due M3, carried by N14b-13 (`family_default_grid_recorded`), option N14b-17.
    // Must fail if marked AppliedAtM1 before N14b-13's test has run.
    match open_reg.resolve("OPEN-SKEL-3") {
        None => findings.push(SkelFinding {
            id: "OPEN-SKEL-3".to_owned(),
            kind: SkelFindingKind::OpenMissing,
            detail: "OPEN-SKEL-3 missing from registries/open.toml".to_owned(),
        }),
        Some(row) => {
            let def_low = row.default.to_ascii_lowercase();
            if row.status != OpenStatus::Open
                || row.deadline != Deadline::Milestone(Milestone::M3)
                || !def_low.contains("randomization grid")
                || !def_low.contains("witness")
                || row.decision_bead != defaults.open_skel_3_option_bead
            {
                findings.push(SkelFinding {
                    id: "OPEN-SKEL-3".to_owned(),
                    kind: SkelFindingKind::OpenDefaultMismatch,
                    detail: format!(
                        "OPEN-SKEL-3 record (status={}, deadline={}, decision_bead={}, default={:?}) disagrees with stage-8 M3 specification",
                        row.status.as_str(),
                        row.deadline.as_str(),
                        row.decision_bead,
                        row.default
                    ),
                });
            }
            if defaults.open_skel_3_state == SkelOpenDefaultState::AppliedAtM1
                && !defaults.open_skel_3_carrier_test_ran
            {
                findings.push(SkelFinding {
                    id: "OPEN-SKEL-3".to_owned(),
                    kind: SkelFindingKind::OpenPrematureApplied,
                    detail: format!(
                        "OPEN-SKEL-3 cannot be marked applied before carrier `{}` test `{}` has run (status must remain `due M3`)",
                        defaults.open_skel_3_carrier, defaults.open_skel_3_test
                    ),
                });
            }
            if defaults.open_skel_3_carrier != "N14b-13"
                || defaults.open_skel_3_test != "family_default_grid_recorded"
            {
                findings.push(SkelFinding {
                    id: "OPEN-SKEL-3".to_owned(),
                    kind: SkelFindingKind::OpenDefaultMismatch,
                    detail: format!(
                        "OPEN-SKEL-3 must name carrier `N14b-13` and test `family_default_grid_recorded`, got `{}` / `{}`",
                        defaults.open_skel_3_carrier, defaults.open_skel_3_test
                    ),
                });
            }
            if let Some(known) = known_beads {
                for key in [
                    defaults.open_skel_3_carrier,
                    defaults.open_skel_3_option_bead,
                ] {
                    if !known.contains(key) {
                        findings.push(SkelFinding {
                            id: "OPEN-SKEL-3".to_owned(),
                            kind: SkelFindingKind::UnknownBeadKey,
                            detail: format!(
                                "OPEN-SKEL-3 bead `{key}` absent from .beads/issues.jsonl"
                            ),
                        });
                    }
                }
            }
        }
    }

    // OPEN-SKEL-4: isotropic fraction only, assumption printed in check report.
    match open_reg.resolve("OPEN-SKEL-4") {
        None => findings.push(SkelFinding {
            id: "OPEN-SKEL-4".to_owned(),
            kind: SkelFindingKind::OpenMissing,
            detail: "OPEN-SKEL-4 missing from registries/open.toml".to_owned(),
        }),
        Some(row) => {
            let def_low = row.default.to_ascii_lowercase();
            let matches_contract = defaults.lattice_fill_isotropic_only
                && defaults.lattice_assumption_printed
                && def_low.contains("isotropic")
                && def_low.contains("printed in the check report")
                && row.default_effect == DefaultEffect::RemovesCapability;
            if !matches_contract {
                findings.push(SkelFinding {
                    id: "OPEN-SKEL-4".to_owned(),
                    kind: SkelFindingKind::OpenDefaultMismatch,
                    detail: format!(
                        "OPEN-SKEL-4 default `{}` (effect `{}`) disagrees with M1 preflight contract",
                        row.default,
                        row.default_effect.as_str()
                    ),
                });
            }
        }
    }

    findings
}

fn claim_matches(record_claim: Option<Claim>, decl_claim: Option<ClaimKind>) -> bool {
    matches!(
        (record_claim, decl_claim),
        (Some(Claim::Proof), Some(ClaimKind::Proof))
            | (Some(Claim::KnownAnswer), Some(ClaimKind::KnownAnswer))
            | (Some(Claim::Parity), Some(ClaimKind::Parity))
            | (Some(Claim::Fidelity), Some(ClaimKind::Fidelity))
            | (
                Some(Claim::DesignComparison),
                Some(ClaimKind::DesignComparison)
            )
            | (Some(Claim::Reality), Some(ClaimKind::Reality))
            | (Some(Claim::Performance), Some(ClaimKind::Performance))
    )
}

fn record_milestone_parts(parts: &[Part]) -> Vec<String> {
    parts
        .iter()
        .map(|p| {
            let scope = p
                .scope
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("whole");
            format!("{}: {scope}", p.milestone)
        })
        .collect()
}

fn summarize_gate_status(row: &GateRow) -> String {
    if row.parts.is_empty() {
        return "not-run".to_owned();
    }
    if row.parts.iter().all(|p| p.status == Status::NotRun) {
        return "not-run".to_owned();
    }
    row.parts
        .iter()
        .map(|p| format!("{}:{}", p.milestone, p.status.as_str()))
        .collect::<Vec<_>>()
        .join(",")
}

/// Run the full Skeleton pre-registration check (`N14b-26`) over the gate register,
/// owner declarations, pilot register, open-question register, preflight defaults,
/// and optional bead-key set.
#[must_use]
pub fn check_skel_preregistration(
    reg: &Register,
    decls: &[GateDecl],
    pilots: &PilotRegister,
    open_reg: &OpenRegister,
    defaults: &SkelPreflightDefaults,
    known_beads: Option<&BTreeSet<String>>,
    require_pre_measurement: bool,
) -> SkelPreregReport {
    let mut findings: Vec<SkelFinding> = Vec::new();
    let mut rows: Vec<SkelRowSummary> = Vec::new();

    // Index records by ID to detect duplicates explicitly.
    let mut gate_by_id: BTreeMap<&str, Vec<&GateRow>> = BTreeMap::new();
    for g in &reg.gates {
        gate_by_id.entry(g.id.as_str()).or_default().push(g);
    }
    let mut decl_by_id: BTreeMap<&str, Vec<&GateDecl>> = BTreeMap::new();
    for d in decls {
        decl_by_id.entry(d.id.as_str()).or_default().push(d);
    }

    // 1. Eleven Skeleton convergence gates (`GATE-SKEL-01`..`GATE-SKEL-11`).
    for spec in SKEL_GATE_SPECS {
        let matched = gate_by_id.get(spec.id).map(Vec::as_slice).unwrap_or(&[]);
        if matched.is_empty() {
            findings.push(SkelFinding {
                id: spec.id.to_owned(),
                kind: SkelFindingKind::MissingRecord,
                detail: format!("`{}` missing from registries/gates.toml", spec.id),
            });
            continue;
        }
        if matched.len() > 1 {
            findings.push(SkelFinding {
                id: spec.id.to_owned(),
                kind: SkelFindingKind::DuplicateRecord,
                detail: format!(
                    "`{}` appears {} times in registries/gates.toml (expected 1)",
                    spec.id,
                    matched.len()
                ),
            });
        }
        let rec = matched[0];
        if rec.kind != Some(Kind::Convergence) {
            findings.push(SkelFinding {
                id: spec.id.to_owned(),
                kind: SkelFindingKind::WrongKind,
                detail: format!("`{}` must have kind `convergence`", spec.id),
            });
        }
        if rec.claim != Some(spec.claim) {
            findings.push(SkelFinding {
                id: spec.id.to_owned(),
                kind: SkelFindingKind::DeclarationClaimMismatch,
                detail: format!(
                    "`{}` record claim {:?} disagrees with chapter claim {:?}",
                    spec.id, rec.claim, spec.claim
                ),
            });
        }
        if rec.tier.is_empty() || rec.tier.iter().any(|t| t == "unassigned") {
            findings.push(SkelFinding {
                id: spec.id.to_owned(),
                kind: SkelFindingKind::UnassignedTier,
                detail: format!("`{}` has unassigned execution tier {:?}", spec.id, rec.tier),
            });
        }

        // Step 5 build-time rule: no part may leave `not-run` while `controls` is empty,
        // and at pre-measurement every part must be `not-run`.
        for part in &rec.parts {
            if part.status != Status::NotRun {
                if rec.controls.is_empty() {
                    findings.push(SkelFinding {
                        id: spec.id.to_owned(),
                        kind: SkelFindingKind::StatusWithoutControls,
                        detail: format!(
                            "`{}` part `{}` has status `{}` with empty `controls` (refused: pass-without-control)",
                            spec.id,
                            part.milestone,
                            part.status.as_str()
                        ),
                    });
                }
                if require_pre_measurement {
                    findings.push(SkelFinding {
                        id: spec.id.to_owned(),
                        kind: SkelFindingKind::UnexpectedStatus,
                        detail: format!(
                            "`{}` part `{}` has status `{}` before measurement (expected `not-run`)",
                            spec.id,
                            part.milestone,
                            part.status.as_str()
                        ),
                    });
                }
            }
        }

        // Owner declaration agreement (`N40-09` semantics pinned here for Skeleton).
        let matched_decls = decl_by_id.get(spec.id).map(Vec::as_slice).unwrap_or(&[]);
        let mut carriers_out: Vec<String> = Vec::new();
        if matched_decls.is_empty() {
            findings.push(SkelFinding {
                id: spec.id.to_owned(),
                kind: SkelFindingKind::MissingDeclaration,
                detail: format!(
                    "`{}` missing owner `[[gate]]` declaration in {SKEL_CONTRACT_TOML_REL}",
                    spec.id
                ),
            });
        } else {
            if matched_decls.len() > 1 {
                findings.push(SkelFinding {
                    id: spec.id.to_owned(),
                    kind: SkelFindingKind::DuplicateDeclaration,
                    detail: format!(
                        "`{}` has {} `[[gate]]` declarations (expected 1)",
                        spec.id,
                        matched_decls.len()
                    ),
                });
            }
            let decl = matched_decls[0];
            carriers_out.clone_from(&decl.chapter.measured_by);

            if decl.role != GateRole::Owner {
                findings.push(SkelFinding {
                    id: spec.id.to_owned(),
                    kind: SkelFindingKind::DeclarationRoleMismatch,
                    detail: format!(
                        "`{}` declaration role is `{}`, expected `owner`",
                        spec.id,
                        decl.role.as_str()
                    ),
                });
            }
            if !claim_matches(rec.claim, decl.claim) {
                findings.push(SkelFinding {
                    id: spec.id.to_owned(),
                    kind: SkelFindingKind::DeclarationClaimMismatch,
                    detail: format!(
                        "`{}` declaration claim `{:?}` disagrees with record claim `{:?}`",
                        spec.id, decl.claim, rec.claim
                    ),
                });
            }
            let rec_parts = record_milestone_parts(&rec.parts);
            let spec_parts: Vec<String> = spec
                .parts
                .iter()
                .map(SkelPartCarrier::milestone_part_label)
                .collect();
            if decl.milestone_parts != rec_parts || decl.milestone_parts != spec_parts {
                findings.push(SkelFinding {
                    id: spec.id.to_owned(),
                    kind: SkelFindingKind::DeclarationPartsMismatch,
                    detail: format!(
                        "`{}` declaration milestone_parts {:?} disagrees with record {:?} / spec {:?}",
                        spec.id, decl.milestone_parts, rec_parts, spec_parts
                    ),
                });
            }
            let crit = decl.chapter.criterion.as_deref().unwrap_or("");
            if crit != spec.criterion {
                findings.push(SkelFinding {
                    id: spec.id.to_owned(),
                    kind: SkelFindingKind::DeclarationCriterionMismatch,
                    detail: format!(
                        "`{}` declaration `criterion` differs from verbatim §14 table criterion",
                        spec.id
                    ),
                });
            }
            for &tok in spec.required_tokens {
                if !crit.contains(tok) {
                    findings.push(SkelFinding {
                        id: spec.id.to_owned(),
                        kind: SkelFindingKind::ThresholdTokenMissing,
                        detail: format!(
                            "`{}` declaration `criterion` missing required verbatim token `{tok}`",
                            spec.id
                        ),
                    });
                }
            }
            findings.extend(check_part_recorders(
                spec.id,
                spec.parts,
                &decl.chapter.measured_by,
                known_beads,
            ));
        }

        rows.push(SkelRowSummary {
            id: spec.id.to_owned(),
            kind: "gate".to_owned(),
            status: summarize_gate_status(rec),
            earliest: spec.earliest.to_owned(),
            carrier: carriers_out.first().cloned().unwrap_or_default(),
            carriers: carriers_out,
            control_count: rec.controls.len(),
        });
    }

    // 2. Five Skeleton kill gates (`KILL-SKEL-*`).
    for kspec in SKEL_KILL_SPECS {
        let matched = gate_by_id.get(kspec.id).map(Vec::as_slice).unwrap_or(&[]);
        if matched.is_empty() {
            findings.push(SkelFinding {
                id: kspec.id.to_owned(),
                kind: SkelFindingKind::MissingRecord,
                detail: format!("`{}` missing from registries/gates.toml", kspec.id),
            });
            continue;
        }
        if matched.len() > 1 {
            findings.push(SkelFinding {
                id: kspec.id.to_owned(),
                kind: SkelFindingKind::DuplicateRecord,
                detail: format!(
                    "`{}` appears {} times in registries/gates.toml",
                    kspec.id,
                    matched.len()
                ),
            });
        }
        let rec = matched[0];
        if rec.kind != Some(Kind::Kill) {
            findings.push(SkelFinding {
                id: kspec.id.to_owned(),
                kind: SkelFindingKind::WrongKind,
                detail: format!("`{}` must have kind `kill`", kspec.id),
            });
        }
        let trigger = rec.kill.trigger.as_deref().unwrap_or("");
        if trigger.trim().is_empty() {
            findings.push(SkelFinding {
                id: kspec.id.to_owned(),
                kind: SkelFindingKind::KillMissingField,
                detail: format!("`{}` has empty `trigger`", kspec.id),
            });
        }
        let fallback = rec.kill.fallback.as_deref().unwrap_or("");
        if fallback.trim().is_empty() {
            findings.push(SkelFinding {
                id: kspec.id.to_owned(),
                kind: SkelFindingKind::KillMissingField,
                detail: format!("`{}` has empty `fallback`", kspec.id),
            });
        }
        if rec.kill.decided.as_deref() != Some(kspec.decided_milestone) {
            findings.push(SkelFinding {
                id: kspec.id.to_owned(),
                kind: SkelFindingKind::KillDecidedMismatch,
                detail: format!(
                    "`{}` decided `{:?}` disagrees with expected `{}`",
                    kspec.id, rec.kill.decided, kspec.decided_milestone
                ),
            });
        }
        if require_pre_measurement && !rec.kill.decisions.is_empty() {
            findings.push(SkelFinding {
                id: kspec.id.to_owned(),
                kind: SkelFindingKind::KillUnexpectedDecision,
                detail: format!(
                    "`{}` has {} decisions recorded before measurement (expected empty)",
                    kspec.id,
                    rec.kill.decisions.len()
                ),
            });
        }
        for &tok in kspec.required_trigger_tokens {
            if !trigger.contains(tok) {
                findings.push(SkelFinding {
                    id: kspec.id.to_owned(),
                    kind: SkelFindingKind::ThresholdTokenMissing,
                    detail: format!(
                        "`{}` trigger missing required verbatim token `{tok}`",
                        kspec.id
                    ),
                });
            }
        }
        if let Some(known) = known_beads
            && !known.contains(kspec.decision_bead)
        {
            findings.push(SkelFinding {
                id: kspec.id.to_owned(),
                kind: SkelFindingKind::UnknownBeadKey,
                detail: format!(
                    "`{}` decision bead `{}` does not resolve in .beads/issues.jsonl",
                    kspec.id, kspec.decision_bead
                ),
            });
        }

        let kstatus = if rec.kill.decisions.is_empty() {
            "undecided".to_owned()
        } else {
            rec.kill
                .decisions
                .last()
                .map_or_else(|| "undecided".to_owned(), |d| d.outcome.as_str().to_owned())
        };
        rows.push(SkelRowSummary {
            id: kspec.id.to_owned(),
            kind: "kill".to_owned(),
            status: kstatus,
            earliest: kspec.decided_milestone.to_owned(),
            carrier: kspec.decision_bead.to_owned(),
            carriers: vec![kspec.decision_bead.to_owned()],
            control_count: 0,
        });
    }

    // 3. Six Skeleton Frontier pilots (`PILOT-SKEL-01`..`PILOT-SKEL-06`).
    for pspec in SKEL_PILOT_SPECS {
        match pilots.get(pspec.id) {
            None => {
                findings.push(SkelFinding {
                    id: pspec.id.to_owned(),
                    kind: SkelFindingKind::PilotMissing,
                    detail: format!("`{}` missing from pilots.toml", pspec.id),
                });
            }
            Some(rec) => {
                if rec.tier != PilotTier::F {
                    findings.push(SkelFinding {
                        id: pspec.id.to_owned(),
                        kind: SkelFindingKind::PilotIncomplete,
                        detail: format!("`{}` must have tier `F`, found `{}`", pspec.id, rec.tier),
                    });
                }
                if require_pre_measurement
                    && rec.results.is_empty()
                    && rec.status != PilotStatus::Registered
                {
                    findings.push(SkelFinding {
                        id: pspec.id.to_owned(),
                        kind: SkelFindingKind::UnexpectedStatus,
                        detail: format!(
                            "`{}` expected status `registered` before any recorded result, found `{}`",
                            pspec.id,
                            rec.status.as_str()
                        ),
                    });
                }
                if !rec.results.is_empty() && rec.status == PilotStatus::Registered {
                    findings.push(SkelFinding {
                        id: pspec.id.to_owned(),
                        kind: SkelFindingKind::UnexpectedStatus,
                        detail: format!(
                            "`{}` has recorded result(s) but still carries status `registered`",
                            pspec.id
                        ),
                    });
                }
                if !rec.results.is_empty() && rec.protocol.blake3.trim().is_empty() {
                    findings.push(SkelFinding {
                        id: pspec.id.to_owned(),
                        kind: SkelFindingKind::PilotIncomplete,
                        detail: format!(
                            "`{}` has recorded result(s) without a frozen `protocol.blake3`",
                            pspec.id
                        ),
                    });
                }
                if rec.bead != pspec.bead {
                    findings.push(SkelFinding {
                        id: pspec.id.to_owned(),
                        kind: SkelFindingKind::PilotIncomplete,
                        detail: format!(
                            "`{}` carrying bead `{}` disagrees with expected `{}`",
                            pspec.id, rec.bead, pspec.bead
                        ),
                    });
                }
                if rec.fallback.kill_gate != pspec.kill_gate {
                    findings.push(SkelFinding {
                        id: pspec.id.to_owned(),
                        kind: SkelFindingKind::PilotIncomplete,
                        detail: format!(
                            "`{}` fallback.kill_gate `{}` disagrees with expected `{}`",
                            pspec.id, rec.fallback.kill_gate, pspec.kill_gate
                        ),
                    });
                }
                if rec.falsifier.trim().is_empty()
                    || rec.ceiling.statement.trim().is_empty()
                    || rec.ceiling.value.trim().is_empty()
                    || rec.ceiling.basis.trim().is_empty()
                    || rec.fallback.ships.trim().is_empty()
                {
                    findings.push(SkelFinding {
                        id: pspec.id.to_owned(),
                        kind: SkelFindingKind::PilotIncomplete,
                        detail: format!(
                            "`{}` is missing one of falsifier / ceiling / fallback",
                            pspec.id
                        ),
                    });
                }
                // Round-4 review note 1 on limb-port pilot (N14a-23 / PILOT-SKEL-02).
                if pspec.id == "PILOT-SKEL-02" {
                    let expected_gated: Vec<String> =
                        pspec.gated_beads.iter().map(|s| (*s).to_owned()).collect();
                    if rec.falsifier != LIMB_PORT_FALSIFIER
                        || rec.gated_beads != expected_gated
                        || rec.ceiling.value != "none on speed"
                    {
                        findings.push(SkelFinding {
                            id: pspec.id.to_owned(),
                            kind: SkelFindingKind::PilotNoteMismatch,
                            detail: "`PILOT-SKEL-02` must carry Round-4 note 1 counted falsifier, gated_beads=[N14a-22], and ceiling.value=`none on speed`".to_owned(),
                        });
                    }
                }
                if let Some(known) = known_beads {
                    if !known.contains(rec.bead.as_str()) {
                        findings.push(SkelFinding {
                            id: pspec.id.to_owned(),
                            kind: SkelFindingKind::UnknownBeadKey,
                            detail: format!(
                                "`{}` carrying bead `{}` does not resolve in .beads/issues.jsonl",
                                pspec.id, rec.bead
                            ),
                        });
                    }
                    for gb in &rec.gated_beads {
                        if !known.contains(gb.as_str()) {
                            findings.push(SkelFinding {
                                id: pspec.id.to_owned(),
                                kind: SkelFindingKind::UnknownBeadKey,
                                detail: format!(
                                    "`{}` gated bead `{gb}` does not resolve in .beads/issues.jsonl",
                                    pspec.id
                                ),
                            });
                        }
                    }
                }

                let mut carriers = vec![rec.bead.clone()];
                carriers.extend(rec.gated_beads.iter().cloned());
                rows.push(SkelRowSummary {
                    id: pspec.id.to_owned(),
                    kind: "pilot".to_owned(),
                    status: rec.status.as_str().to_owned(),
                    earliest: pspec.milestone.to_owned(),
                    carrier: rec.bead.clone(),
                    carriers,
                    control_count: 0,
                });
            }
        }
    }

    // 4. Four Skeleton open questions (`OPEN-SKEL-1`..`OPEN-SKEL-4`).
    findings.extend(check_open_defaults(open_reg, defaults, known_beads));
    for &oid in SKEL_OPEN_IDS {
        if let Some(orow) = open_reg.resolve(oid) {
            let (status, carrier, carriers) = match oid {
                "OPEN-SKEL-1" => (
                    orow.status.as_str().to_owned(),
                    "N41-OPEN1".to_owned(),
                    vec!["N41-OPEN1".to_owned(), "BD-057".to_owned()],
                ),
                "OPEN-SKEL-2" => (
                    orow.status.as_str().to_owned(),
                    orow.decision_bead.clone(),
                    vec![orow.decision_bead.clone()],
                ),
                "OPEN-SKEL-3" => (
                    defaults.open_skel_3_state.as_str().to_owned(),
                    defaults.open_skel_3_carrier.to_owned(),
                    vec![
                        defaults.open_skel_3_carrier.to_owned(),
                        defaults.open_skel_3_option_bead.to_owned(),
                    ],
                ),
                _ => (
                    orow.status.as_str().to_owned(),
                    "BD-055".to_owned(),
                    vec!["BD-055".to_owned()],
                ),
            };
            rows.push(SkelRowSummary {
                id: oid.to_owned(),
                kind: "open".to_owned(),
                status,
                earliest: orow.deadline.as_str().to_owned(),
                carrier,
                carriers,
                control_count: 0,
            });
        }
    }

    findings.sort();
    let rows_without_carrier = rows.iter().filter(|r| r.carrier.trim().is_empty()).count();

    SkelPreregReport {
        ok: findings.is_empty(),
        gate_count: SKEL_GATE_SPECS.len(),
        kill_count: SKEL_KILL_SPECS.len(),
        pilot_count: SKEL_PILOT_SPECS.len(),
        open_count: SKEL_OPEN_IDS.len(),
        rows_present: rows.len(),
        rows_without_carrier,
        rows,
        findings,
    }
}
