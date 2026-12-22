//! Campaign clock `T`, censoring at the stratum deadline `H_s`, start
//! preconditions, and the campaign record `campaign.json` (bead `N39a-03`,
//! §39.2, §2.1, §39.3, §39.9, INV-TENFOLD-05).
//!
//! Deliberately lives OUTSIDE the scorer boundary (`BOUNDARY_FILES`): drives
//! out-of-process arm execution, host monotonic clocks, process-group resource
//! checks, and the append-only [`GateStore`]. The outcome classifier
//! [`classify_campaign`] and record verifier [`CampaignRecord::parse_bytes`]
//! are pure determinism-class D0 functions using exact integer milliseconds
//! (zero floats, zero `unsafe`, prints nothing per rule L-7).

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use frob_cert::blake3;
use frob_cert::json::{JsonValue, serialize_canonical};

use crate::tenfold::canon::{
    canonical_bytes, check_allowed_keys, join_pointer, parse_json_strict, require_duration,
    require_field, require_int, require_str,
};
use crate::tenfold::ids::{
    Arm, CampaignIndex, FamilyId, GateId, Hash32, Millis, MissionHash, Regime, StratumId,
};
use crate::tenfold::phase::Interval;
use crate::tenfold::refusal::{EXIT_REFUSAL_INPUT, TenfoldRefusal};
use crate::tenfold::store::{GateStore, WriteOutcome};

pub const MODULE_OWNER: &str = "N39a-03";

/// Provisional development deadline (14,400 s = 4 h) used before `H_s` is fixed
/// (N39a-03 Considerations, OPEN-TENFOLD-5).
pub const DEFAULT_DEVELOPMENT_DEADLINE_S: u64 = 14_400;

/// Default grace window (ms) for terminating a censored arm's process tree.
pub const DEFAULT_TERMINATION_GRACE_MS: u64 = 2_000;

/// Default grace window (ms) for an already-committed in-flight adjudication to
/// land its descriptive `late_decision` after `deadline`.
pub const DEFAULT_LATE_ADJUDICATION_GRACE_MS: u64 = 1_000;

/// Default timekeeper polling interval (ms).
pub const DEFAULT_POLL_INTERVAL_MS: u64 = 20;

static ATOMIC_DELIVERY_SEQ: AtomicU64 = AtomicU64::new(0);

// ============================================================================
// Core Enums & Structured Metadata
// ============================================================================

/// The five closed mission answer kinds (`N39a-05`, referenced by `N39a-03` §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MissionAnswerKind {
    QualifiedDesign,
    FamilyAnswer,
    AmendmentVerdict,
    TruthfulUnknown,
    CounterexampleAndRepair,
}

impl MissionAnswerKind {
    pub const ALL: [Self; 5] = [
        Self::QualifiedDesign,
        Self::FamilyAnswer,
        Self::AmendmentVerdict,
        Self::TruthfulUnknown,
        Self::CounterexampleAndRepair,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::QualifiedDesign => "qualified-design",
            Self::FamilyAnswer => "family-answer",
            Self::AmendmentVerdict => "amendment-verdict",
            Self::TruthfulUnknown => "truthful-unknown",
            Self::CounterexampleAndRepair => "counterexample-and-repair",
        }
    }

    pub fn parse(raw: &str, pointer: &str) -> Result<Self, TenfoldRefusal> {
        match raw {
            "qualified-design" => Ok(Self::QualifiedDesign),
            "family-answer" => Ok(Self::FamilyAnswer),
            "amendment-verdict" => Ok(Self::AmendmentVerdict),
            "truthful-unknown" => Ok(Self::TruthfulUnknown),
            "counterexample-and-repair" => Ok(Self::CounterexampleAndRepair),
            other => Err(TenfoldRefusal::noncanonical_number(
                pointer,
                format!("{other:?}"),
                "answer_kind in {qualified-design, family-answer, amendment-verdict, truthful-unknown, counterexample-and-repair}",
                vec!["Use one of the five closed mission answer kinds from N39a-05".to_owned()],
            )),
        }
    }
}

impl fmt::Display for MissionAnswerKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Receipt decision carried by `receipt_issued` (`N39a-03` §2, §3, §7c).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReceiptDecision {
    Accepted,
    Rejected,
    Unknown,
    CorrectRefusal,
}

impl ReceiptDecision {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Rejected => "rejected",
            Self::Unknown => "unknown",
            Self::CorrectRefusal => "correct-refusal",
        }
    }

    pub fn parse(raw: &str, pointer: &str) -> Result<Self, TenfoldRefusal> {
        match raw {
            "accepted" => Ok(Self::Accepted),
            "rejected" => Ok(Self::Rejected),
            "unknown" => Ok(Self::Unknown),
            "correct-refusal" => Ok(Self::CorrectRefusal),
            other => Err(TenfoldRefusal::noncanonical_number(
                pointer,
                format!("{other:?}"),
                "decision in {accepted, rejected, unknown, correct-refusal}",
                vec![
                    "Set receipt decision to accepted, rejected, unknown, or correct-refusal"
                        .to_owned(),
                ],
            )),
        }
    }

    /// True iff this decision stops the campaign clock on a mission of `answer_kind`.
    ///
    /// Per `N39a-03` §3: a truthful `unknown` stops the clock ONLY on missions
    /// whose question is whether the evidence identifies the choice
    /// (`MissionAnswerKind::TruthfulUnknown`); everywhere else `unknown` is not
    /// an answer and the clock keeps running.
    #[must_use]
    pub const fn stops_clock_for(self, answer_kind: MissionAnswerKind) -> bool {
        match self {
            Self::Accepted | Self::CorrectRefusal => true,
            Self::Unknown => matches!(answer_kind, MissionAnswerKind::TruthfulUnknown),
            Self::Rejected => false,
        }
    }
}

impl fmt::Display for ReceiptDecision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Resource cap kinds whose breach yields `censored-cap` (`N39a-03` §4, §39.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CapKind {
    Devices,
    Cores,
    Memory,
    Tokens,
    ToolCalls,
}

impl CapKind {
    pub const ALL: [Self; 5] = [
        Self::Devices,
        Self::Cores,
        Self::Memory,
        Self::Tokens,
        Self::ToolCalls,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Devices => "devices",
            Self::Cores => "cores",
            Self::Memory => "memory",
            Self::Tokens => "tokens",
            Self::ToolCalls => "tool-calls",
        }
    }

    pub fn parse(raw: &str, pointer: &str) -> Result<Self, TenfoldRefusal> {
        match raw {
            "devices" => Ok(Self::Devices),
            "cores" => Ok(Self::Cores),
            "memory" => Ok(Self::Memory),
            "tokens" => Ok(Self::Tokens),
            "tool-calls" => Ok(Self::ToolCalls),
            other => Err(TenfoldRefusal::noncanonical_number(
                pointer,
                format!("{other:?}"),
                "cap in {devices, cores, memory, tokens, tool-calls}",
                vec!["Specify a registered resource cap kind".to_owned()],
            )),
        }
    }
}

impl fmt::Display for CapKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Closed six-way campaign outcome class (`N39a-03` §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Outcome {
    Accepted,
    CensoredDeadline,
    CensoredCap,
    CensoredExit,
    Overturned,
    HarnessFault,
}

impl Outcome {
    pub const ALL: [Self; 6] = [
        Self::Accepted,
        Self::CensoredDeadline,
        Self::CensoredCap,
        Self::CensoredExit,
        Self::Overturned,
        Self::HarnessFault,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::CensoredDeadline => "censored-deadline",
            Self::CensoredCap => "censored-cap",
            Self::CensoredExit => "censored-exit",
            Self::Overturned => "overturned",
            Self::HarnessFault => "harness-fault",
        }
    }

    #[must_use]
    pub const fn is_censored(self) -> bool {
        matches!(
            self,
            Self::CensoredDeadline | Self::CensoredCap | Self::CensoredExit | Self::Overturned
        )
    }

    #[must_use]
    pub const fn is_in_ratio(self) -> bool {
        !matches!(self, Self::HarnessFault)
    }

    pub fn parse(raw: &str, pointer: &str) -> Result<Self, TenfoldRefusal> {
        match raw {
            "accepted" => Ok(Self::Accepted),
            "censored-deadline" => Ok(Self::CensoredDeadline),
            "censored-cap" => Ok(Self::CensoredCap),
            "censored-exit" => Ok(Self::CensoredExit),
            "overturned" => Ok(Self::Overturned),
            "harness-fault" => Ok(Self::HarnessFault),
            other => Err(TenfoldRefusal::noncanonical_number(
                pointer,
                format!("{other:?}"),
                "outcome in {accepted, censored-deadline, censored-cap, censored-exit, overturned, harness-fault}",
                vec![
                    "Use one of the six closed campaign outcome classes from N39a-03 §4".to_owned(),
                ],
            )),
        }
    }
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Adjudication provenance label on `campaign.json` (`N39a-03` §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AdjudicationLabel {
    SelfAdjudicated,
    AdjudicatorRun,
    SyntheticRehearsal,
}

impl AdjudicationLabel {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SelfAdjudicated => "self-adjudicated",
            Self::AdjudicatorRun => "adjudicator-run",
            Self::SyntheticRehearsal => "synthetic-rehearsal",
        }
    }

    pub fn parse(raw: &str, pointer: &str) -> Result<Self, TenfoldRefusal> {
        match raw {
            "self-adjudicated" => Ok(Self::SelfAdjudicated),
            "adjudicator-run" => Ok(Self::AdjudicatorRun),
            "synthetic-rehearsal" => Ok(Self::SyntheticRehearsal),
            other => Err(TenfoldRefusal::noncanonical_number(
                pointer,
                format!("{other:?}"),
                "adjudication in {self-adjudicated, adjudicator-run, synthetic-rehearsal}",
                vec![
                    "Set adjudication to self-adjudicated, adjudicator-run, or synthetic-rehearsal"
                        .to_owned(),
                ],
            )),
        }
    }
}

impl fmt::Display for AdjudicationLabel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Agent sampling seed (`"unavailable"` when the provider exposes none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentSamplingSeed {
    Seed(String),
    Unavailable,
}

impl AgentSamplingSeed {
    pub fn parse(raw: &str, pointer: &str) -> Result<Self, TenfoldRefusal> {
        if raw == "unavailable" {
            return Ok(Self::Unavailable);
        }
        if raw.is_empty() {
            return Err(TenfoldRefusal::noncanonical_number(
                pointer,
                "\"\"",
                "non-empty seed string or \"unavailable\"",
                vec!["Provide a non-empty sampling seed or literal \"unavailable\"".to_owned()],
            ));
        }
        Ok(Self::Seed(raw.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Seed(s) => s.as_str(),
            Self::Unavailable => "unavailable",
        }
    }
}

/// Campaign seed bundle (`N39a-03` §5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CampaignSeeds {
    pub agent_sampling: AgentSamplingSeed,
    pub optimizer: Vec<String>,
    pub arm_world: Vec<String>,
}

impl CampaignSeeds {
    #[must_use]
    pub fn unavailable_default() -> Self {
        Self {
            agent_sampling: AgentSamplingSeed::Unavailable,
            optimizer: Vec::new(),
            arm_world: Vec::new(),
        }
    }

    #[must_use]
    pub fn to_json_value(&self) -> JsonValue {
        JsonValue::Obj(vec![
            (
                "agent_sampling".to_owned(),
                JsonValue::Str(self.agent_sampling.as_str().to_owned()),
            ),
            (
                "arm_world".to_owned(),
                JsonValue::Arr(self.arm_world.iter().cloned().map(JsonValue::Str).collect()),
            ),
            (
                "optimizer".to_owned(),
                JsonValue::Arr(self.optimizer.iter().cloned().map(JsonValue::Str).collect()),
            ),
        ])
    }

    pub fn parse_value(val: &JsonValue, pointer: &str) -> Result<Self, TenfoldRefusal> {
        let _ = check_allowed_keys(val, pointer, &["agent_sampling", "arm_world", "optimizer"])?;
        let agent_sampling = AgentSamplingSeed::parse(
            require_str(val, pointer, "agent_sampling")?,
            &join_pointer(pointer, "agent_sampling"),
        )?;
        let optimizer = parse_string_array(val, pointer, "optimizer")?;
        let arm_world = parse_string_array(val, pointer, "arm_world")?;
        Ok(Self {
            agent_sampling,
            optimizer,
            arm_world,
        })
    }
}

// ============================================================================
// Harness Service Time (§6)
// ============================================================================

/// Kind of harness service interval recorded for the phase ledger (`wait`, §6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ServiceIntervalKind {
    CardDelivery,
    ArtifactHandoff,
    DeviceQueue,
    SubmissionIntake,
}

impl ServiceIntervalKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CardDelivery => "card_delivery",
            Self::ArtifactHandoff => "artifact_handoff",
            Self::DeviceQueue => "device_queue",
            Self::SubmissionIntake => "submission_intake",
        }
    }

    pub fn parse(raw: &str, pointer: &str) -> Result<Self, TenfoldRefusal> {
        match raw {
            "card_delivery" => Ok(Self::CardDelivery),
            "artifact_handoff" => Ok(Self::ArtifactHandoff),
            "device_queue" => Ok(Self::DeviceQueue),
            "submission_intake" => Ok(Self::SubmissionIntake),
            other => Err(TenfoldRefusal::noncanonical_number(
                pointer,
                format!("{other:?}"),
                "service kind in {card_delivery, artifact_handoff, device_queue, submission_intake}",
                vec!["Use a registered harness service interval kind".to_owned()],
            )),
        }
    }
}

/// One harness service interval `[request_ms, service_ms]` measured by the
/// timekeeper and handed to the phase ledger as `wait` (`N39a-03` §6).
///
/// Explicitly kept INSIDE `T` and never subtracted from `clock_s`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServiceInterval {
    pub kind: ServiceIntervalKind,
    pub request_ms: u64,
    pub service_ms: u64,
}

impl ServiceInterval {
    /// Convert into a raw `N39a-23` `Interval` (`kind = harness`, attributed to `wait`).
    #[must_use]
    pub fn to_phase_interval(&self, id: u64) -> Interval {
        Interval::harness(id, self.request_ms, self.service_ms)
    }

    #[must_use]
    pub fn duration_ms(&self) -> u64 {
        self.service_ms.saturating_sub(self.request_ms)
    }

    #[must_use]
    pub fn to_json_value(&self) -> JsonValue {
        JsonValue::Obj(vec![
            (
                "kind".to_owned(),
                JsonValue::Str(self.kind.as_str().to_owned()),
            ),
            (
                "request_ms".to_owned(),
                JsonValue::Str(self.request_ms.to_string()),
            ),
            (
                "service_ms".to_owned(),
                JsonValue::Str(self.service_ms.to_string()),
            ),
        ])
    }

    pub fn parse_value(val: &JsonValue, pointer: &str) -> Result<Self, TenfoldRefusal> {
        let _ = check_allowed_keys(val, pointer, &["kind", "request_ms", "service_ms"])?;
        let kind = ServiceIntervalKind::parse(
            require_str(val, pointer, "kind")?,
            &join_pointer(pointer, "kind"),
        )?;
        let request_ms = parse_canonical_ms_str(
            require_str(val, pointer, "request_ms")?,
            &join_pointer(pointer, "request_ms"),
        )?;
        let service_ms = parse_canonical_ms_str(
            require_str(val, pointer, "service_ms")?,
            &join_pointer(pointer, "service_ms"),
        )?;
        if service_ms < request_ms {
            return Err(TenfoldRefusal::noncanonical_number(
                join_pointer(pointer, "service_ms"),
                service_ms.to_string(),
                format!("service_ms >= request_ms ({request_ms})"),
                vec!["Record non-inverted harness service intervals".to_owned()],
            ));
        }
        Ok(Self {
            kind,
            request_ms,
            service_ms,
        })
    }
}

// ============================================================================
// Events (§2)
// ============================================================================

/// Payload of a single timekeeper-stamped event (`N39a-03` §2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClockEventKind {
    CardDelivered,
    SubmissionCommitted {
        index: u32,
    },
    ReceiptIssued {
        index: u32,
        decision: ReceiptDecision,
        mission_hash: MissionHash,
    },
    CapBreach {
        kind: CapKind,
    },
    ArmExit {
        status: i32,
    },
    HarnessFault {
        kind: String,
        evidence: String,
    },
    Deadline,
}

impl ClockEventKind {
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::CardDelivered => "card_delivered",
            Self::SubmissionCommitted { .. } => "submission_committed",
            Self::ReceiptIssued { .. } => "receipt_issued",
            Self::CapBreach { .. } => "cap_breach",
            Self::ArmExit { .. } => "arm_exit",
            Self::HarnessFault { .. } => "harness_fault",
            Self::Deadline => "deadline",
        }
    }
}

/// One event stamped by the harness timekeeper (`N39a-03` §1, §2, §5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClockEvent {
    pub seq: u64,
    pub mono_ms: u64,
    pub utc: String,
    pub kind: ClockEventKind,
}

impl ClockEvent {
    #[must_use]
    pub fn to_json_value(&self) -> JsonValue {
        let mut entries = vec![
            (
                "kind".to_owned(),
                JsonValue::Str(self.kind.as_str().to_owned()),
            ),
            (
                "mono_ms".to_owned(),
                JsonValue::Str(self.mono_ms.to_string()),
            ),
            ("seq".to_owned(), JsonValue::Int(self.seq as i64)),
            ("utc".to_owned(), JsonValue::Str(self.utc.clone())),
        ];
        match &self.kind {
            ClockEventKind::CardDelivered | ClockEventKind::Deadline => {}
            ClockEventKind::SubmissionCommitted { index } => {
                entries.push(("index".to_owned(), JsonValue::Int(i64::from(*index))));
            }
            ClockEventKind::ReceiptIssued {
                index,
                decision,
                mission_hash,
            } => {
                entries.push((
                    "decision".to_owned(),
                    JsonValue::Str(decision.as_str().to_owned()),
                ));
                entries.push(("index".to_owned(), JsonValue::Int(i64::from(*index))));
                entries.push((
                    "mission_hash".to_owned(),
                    JsonValue::Str(mission_hash.to_b3_string()),
                ));
            }
            ClockEventKind::CapBreach { kind } => {
                entries.push(("cap".to_owned(), JsonValue::Str(kind.as_str().to_owned())));
            }
            ClockEventKind::ArmExit { status } => {
                entries.push(("status".to_owned(), JsonValue::Int(i64::from(*status))));
            }
            ClockEventKind::HarnessFault { kind, evidence } => {
                entries.push(("evidence".to_owned(), JsonValue::Str(evidence.clone())));
                entries.push(("fault_kind".to_owned(), JsonValue::Str(kind.clone())));
            }
        }
        JsonValue::Obj(entries)
    }

    pub fn parse_value(val: &JsonValue, pointer: &str) -> Result<Self, TenfoldRefusal> {
        let kind_str = require_str(val, pointer, "kind")?;
        let allowed: &[&str] = match kind_str {
            "card_delivered" | "deadline" => &["kind", "mono_ms", "seq", "utc"],
            "submission_committed" => &["index", "kind", "mono_ms", "seq", "utc"],
            "receipt_issued" => &[
                "decision",
                "index",
                "kind",
                "mission_hash",
                "mono_ms",
                "seq",
                "utc",
            ],
            "cap_breach" => &["cap", "kind", "mono_ms", "seq", "utc"],
            "arm_exit" => &["kind", "mono_ms", "seq", "status", "utc"],
            "harness_fault" => &["evidence", "fault_kind", "kind", "mono_ms", "seq", "utc"],
            other => {
                return Err(TenfoldRefusal::unknown_field(
                    join_pointer(pointer, "kind"),
                    format!("{other:?}"),
                    "one of card_delivered, submission_committed, receipt_issued, cap_breach, arm_exit, harness_fault, deadline",
                ));
            }
        };
        let _ = check_allowed_keys(val, pointer, allowed)?;

        let seq_i64 = require_int(val, pointer, "seq")?;
        if seq_i64 < 0 {
            return Err(TenfoldRefusal::noncanonical_number(
                join_pointer(pointer, "seq"),
                seq_i64.to_string(),
                "non-negative integer seq",
                vec!["Sequence numbers start at 0 and increment by 1".to_owned()],
            ));
        }
        let seq = seq_i64 as u64;
        let mono_ms = parse_canonical_ms_str(
            require_str(val, pointer, "mono_ms")?,
            &join_pointer(pointer, "mono_ms"),
        )?;
        let utc = require_str(val, pointer, "utc")?.to_owned();
        if utc.is_empty() {
            return Err(TenfoldRefusal::noncanonical_number(
                join_pointer(pointer, "utc"),
                "\"\"",
                "non-empty RFC 3339 UTC timestamp",
                vec!["Stamp every event with UTC time from the harness host".to_owned()],
            ));
        }

        let kind = match kind_str {
            "card_delivered" => ClockEventKind::CardDelivered,
            "deadline" => ClockEventKind::Deadline,
            "submission_committed" => {
                let idx = CampaignIndex::from_i64(
                    require_int(val, pointer, "index")?,
                    &join_pointer(pointer, "index"),
                )?
                .0;
                ClockEventKind::SubmissionCommitted { index: idx }
            }
            "receipt_issued" => {
                let idx = CampaignIndex::from_i64(
                    require_int(val, pointer, "index")?,
                    &join_pointer(pointer, "index"),
                )?
                .0;
                let decision = ReceiptDecision::parse(
                    require_str(val, pointer, "decision")?,
                    &join_pointer(pointer, "decision"),
                )?;
                let mission_hash = MissionHash::parse(
                    require_str(val, pointer, "mission_hash")?,
                    &join_pointer(pointer, "mission_hash"),
                )?;
                ClockEventKind::ReceiptIssued {
                    index: idx,
                    decision,
                    mission_hash,
                }
            }
            "cap_breach" => {
                let cap = CapKind::parse(
                    require_str(val, pointer, "cap")?,
                    &join_pointer(pointer, "cap"),
                )?;
                ClockEventKind::CapBreach { kind: cap }
            }
            "arm_exit" => {
                let st = require_int(val, pointer, "status")?;
                let status = i32::try_from(st).map_err(|_| {
                    TenfoldRefusal::noncanonical_number(
                        join_pointer(pointer, "status"),
                        st.to_string(),
                        "32-bit signed exit status",
                        vec!["Record POSIX process exit status as i32".to_owned()],
                    )
                })?;
                ClockEventKind::ArmExit { status }
            }
            "harness_fault" => {
                let fault_kind = require_str(val, pointer, "fault_kind")?.to_owned();
                let evidence = require_str(val, pointer, "evidence")?.to_owned();
                if fault_kind.is_empty() || evidence.is_empty() {
                    return Err(TenfoldRefusal::noncanonical_number(
                        join_pointer(pointer, "evidence"),
                        format!("fault_kind={fault_kind:?}, evidence={evidence:?}"),
                        "non-empty fault_kind and harness health-log evidence",
                        vec![
                            "State the harness health-log evidence supporting the fault".to_owned(),
                        ],
                    ));
                }
                ClockEventKind::HarnessFault {
                    kind: fault_kind,
                    evidence,
                }
            }
            _ => unreachable!("kind_str validated above"),
        };

        Ok(Self {
            seq,
            mono_ms,
            utc,
            kind,
        })
    }
}

// ============================================================================
// Pure D0 Classification (§3, §4, §7, INV-TENFOLD-05)
// ============================================================================

/// Descriptive record of an adjudication decision that arrived after `H_s` (`N39a-03` §3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LateDecision {
    pub submission_index: u32,
    pub decision: ReceiptDecision,
    pub elapsed: Millis,
}

impl LateDecision {
    #[must_use]
    pub fn to_json_value(&self) -> JsonValue {
        JsonValue::Obj(vec![
            (
                "decision".to_owned(),
                JsonValue::Str(self.decision.as_str().to_owned()),
            ),
            (
                "elapsed_s".to_owned(),
                JsonValue::Str(self.elapsed.to_canonical_seconds()),
            ),
            (
                "submission_index".to_owned(),
                JsonValue::Int(i64::from(self.submission_index)),
            ),
        ])
    }

    pub fn parse_value(val: &JsonValue, pointer: &str) -> Result<Self, TenfoldRefusal> {
        let _ = check_allowed_keys(val, pointer, &["decision", "elapsed_s", "submission_index"])?;
        let decision = ReceiptDecision::parse(
            require_str(val, pointer, "decision")?,
            &join_pointer(pointer, "decision"),
        )?;
        let elapsed = require_duration(val, pointer, "elapsed_s")?;
        let submission_index = CampaignIndex::from_i64(
            require_int(val, pointer, "submission_index")?,
            &join_pointer(pointer, "submission_index"),
        )?
        .0;
        Ok(Self {
            submission_index,
            decision,
            elapsed,
        })
    }
}

/// Cap breach instant recorded beside `censored-cap` (`N39a-03` §4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapBreachInfo {
    pub kind: CapKind,
    pub instant: Millis,
}

impl CapBreachInfo {
    #[must_use]
    pub fn to_json_value(&self) -> JsonValue {
        JsonValue::Obj(vec![
            (
                "instant_s".to_owned(),
                JsonValue::Str(self.instant.to_canonical_seconds()),
            ),
            (
                "kind".to_owned(),
                JsonValue::Str(self.kind.as_str().to_owned()),
            ),
        ])
    }

    pub fn parse_value(val: &JsonValue, pointer: &str) -> Result<Self, TenfoldRefusal> {
        let _ = check_allowed_keys(val, pointer, &["instant_s", "kind"])?;
        let kind = CapKind::parse(
            require_str(val, pointer, "kind")?,
            &join_pointer(pointer, "kind"),
        )?;
        let instant = require_duration(val, pointer, "instant_s")?;
        Ok(Self { kind, instant })
    }
}

/// Harness health-log evidence recorded beside `harness-fault` (`N39a-03` §4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessFaultInfo {
    pub kind: String,
    pub evidence: String,
}

impl HarnessFaultInfo {
    #[must_use]
    pub fn to_json_value(&self) -> JsonValue {
        JsonValue::Obj(vec![
            ("evidence".to_owned(), JsonValue::Str(self.evidence.clone())),
            ("kind".to_owned(), JsonValue::Str(self.kind.clone())),
        ])
    }

    pub fn parse_value(val: &JsonValue, pointer: &str) -> Result<Self, TenfoldRefusal> {
        let _ = check_allowed_keys(val, pointer, &["evidence", "kind"])?;
        let kind = require_str(val, pointer, "kind")?.to_owned();
        let evidence = require_str(val, pointer, "evidence")?.to_owned();
        if kind.is_empty() || evidence.is_empty() {
            return Err(TenfoldRefusal::noncanonical_number(
                pointer,
                format!("kind={kind:?}, evidence={evidence:?}"),
                "non-empty harness fault kind and health-log evidence",
                vec![
                    "Include harness health-log evidence for every harness-fault outcome"
                        .to_owned(),
                ],
            ));
        }
        Ok(Self { kind, evidence })
    }
}

/// Result of pure D0 campaign classification (`classify_campaign`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classification {
    pub outcome: Outcome,
    /// Charged time (`Some(T)` for accepted, `Some(H_s)` for censored/overturned,
    /// `None` for `harness-fault`).
    pub clock: Option<Millis>,
    pub accepted: bool,
    pub censored: bool,
    pub submissions: u32,
    pub late_decision: Option<LateDecision>,
    pub cap_breach: Option<CapBreachInfo>,
    pub harness_fault: Option<HarnessFaultInfo>,
}

/// Compute `min(T, H_s)` on demand (the scorer's restricted time; never stored
/// twice in `campaign.json`, `N39a-03` §5).
#[must_use]
pub const fn restricted_time(clock: Millis, deadline: Millis) -> Millis {
    if clock.0 <= deadline.0 {
        clock
    } else {
        deadline
    }
}

/// Pure determinism-class D0 classification of a harness event sequence into
/// exactly one campaign outcome (`N39a-03` §3, §4, §7, INV-TENFOLD-05).
///
/// Enforces:
/// - Sequence begins with `card_delivered` (`seq == 0`) establishing `t0`.
/// - Strictly sequential `seq == 0, 1, ...` and non-decreasing `mono_ms`.
/// - Rule 7a: every `receipt_issued` must cite `expected_mission_hash`; a receipt
///   citing a different mission card is refused with `record-hash-mismatch` (exit 9).
/// - Stop rule: first stopping receipt with `t_acc - t0 <= H_s` yields `accepted`
///   with `clock = t_acc - t0`; after `H_s` yields `censored-deadline` with
///   `clock = H_s` and descriptive `late_decision` set.
/// - `unknown` stops the clock ONLY when `answer_kind == MissionAnswerKind::TruthfulUnknown`.
/// - Cap breach at `<= H_s` before acceptance yields `censored-cap` with `clock = H_s`
///   and breach instant recorded.
/// - Arm exit without acceptance by `H_s` yields `censored-exit` with `clock = H_s`
///   (never becomes `harness-fault`).
/// - Harness fault before acceptance yields `harness-fault` with `clock = None`
///   and health-log evidence recorded.
pub fn classify_campaign(
    events: &[ClockEvent],
    deadline: Millis,
    expected_mission: MissionHash,
    answer_kind: MissionAnswerKind,
) -> Result<Classification, TenfoldRefusal> {
    let Some(first) = events.first() else {
        return Err(TenfoldRefusal::missing_field(
            "/events/0",
            "initial card_delivered event at seq 0",
        ));
    };
    if first.seq != 0 || !matches!(first.kind, ClockEventKind::CardDelivered) {
        return Err(TenfoldRefusal::noncanonical_number(
            "/events/0",
            format!("seq={}, kind={}", first.seq, first.kind.as_str()),
            "seq=0 and kind=\"card_delivered\"",
            vec!["Every campaign event log must start with card_delivered at seq 0".to_owned()],
        ));
    }

    let t0 = first.mono_ms;
    let deadline_ms = deadline.as_u64();

    // First pass: validate monotonicity, sequential seq, single card_delivered,
    // non-empty harness fault evidence, and rule 7a receipt mission hash matching.
    let mut prev_mono = t0;
    for (idx, ev) in events.iter().enumerate() {
        let ptr = format!("/events/{idx}");
        if ev.seq != idx as u64 {
            return Err(TenfoldRefusal::noncanonical_number(
                join_pointer(&ptr, "seq"),
                ev.seq.to_string(),
                idx.to_string(),
                vec!["Number campaign events densely from 0 in chronological order".to_owned()],
            ));
        }
        if ev.mono_ms < prev_mono {
            return Err(TenfoldRefusal::noncanonical_number(
                join_pointer(&ptr, "mono_ms"),
                ev.mono_ms.to_string(),
                format!(">= previous stamp {prev_mono}"),
                vec!["Monotonic harness stamps must never move backwards".to_owned()],
            ));
        }
        prev_mono = ev.mono_ms;

        if idx > 0 && matches!(ev.kind, ClockEventKind::CardDelivered) {
            return Err(TenfoldRefusal::noncanonical_number(
                join_pointer(&ptr, "kind"),
                "card_delivered",
                "at most one card_delivered event at seq 0",
                vec!["Deliver the mission card in one atomic step at t0".to_owned()],
            ));
        }

        match &ev.kind {
            ClockEventKind::ReceiptIssued { mission_hash, .. } => {
                if *mission_hash != expected_mission {
                    return Err(TenfoldRefusal::hash_mismatch(
                        join_pointer(&ptr, "mission_hash"),
                        mission_hash.to_b3_string(),
                        expected_mission.to_b3_string(),
                        vec![
                            "Refuse any receipt citing a mission card other than this campaign's card (N39a-03 §7a)"
                                .to_owned(),
                        ],
                    ));
                }
            }
            ClockEventKind::HarnessFault { kind, evidence }
                if kind.is_empty() || evidence.is_empty() =>
            {
                return Err(TenfoldRefusal::noncanonical_number(
                    join_pointer(&ptr, "evidence"),
                    format!("kind={kind:?}, evidence={evidence:?}"),
                    "non-empty fault_kind and health-log evidence",
                    vec![
                        "State the harness health-log evidence for every harness fault".to_owned(),
                    ],
                ));
            }
            _ => {}
        }
    }

    // Second pass: deterministic chronological state transition.
    let mut submissions_seen: BTreeSet<u32> = BTreeSet::new();
    let mut terminal_outcome: Option<Outcome> = None;
    let mut accepted_clock: Option<Millis> = None;
    let mut cap_breach: Option<CapBreachInfo> = None;
    let mut harness_fault: Option<HarnessFaultInfo> = None;
    let mut late_decision: Option<LateDecision> = None;
    let mut saw_arm_exit = false;
    let mut saw_deadline = false;

    for ev in events.iter().skip(1) {
        let elapsed_ms = ev.mono_ms - t0;

        // Track submissions committed or receipted before terminal acceptance/cap/fault.
        match &ev.kind {
            ClockEventKind::SubmissionCommitted { index } => {
                if terminal_outcome.is_none() && elapsed_ms <= deadline_ms && !saw_deadline {
                    submissions_seen.insert(*index);
                }
            }
            ClockEventKind::ReceiptIssued {
                index, decision, ..
            } => {
                if terminal_outcome.is_none() && elapsed_ms <= deadline_ms && !saw_deadline {
                    submissions_seen.insert(*index);
                    if decision.stops_clock_for(answer_kind) {
                        terminal_outcome = Some(Outcome::Accepted);
                        accepted_clock = Some(Millis(elapsed_ms));
                    }
                } else if !matches!(terminal_outcome, Some(Outcome::Accepted))
                    && (elapsed_ms > deadline_ms || saw_deadline)
                {
                    // In-flight adjudication that finished after the deadline:
                    // descriptive field only, never changes outcome (§3, §7c).
                    submissions_seen.insert(*index);
                    if late_decision.is_none() {
                        late_decision = Some(LateDecision {
                            submission_index: *index,
                            decision: *decision,
                            elapsed: Millis(elapsed_ms),
                        });
                    }
                }
            }
            ClockEventKind::CapBreach { kind } => {
                if terminal_outcome.is_none() && elapsed_ms <= deadline_ms && !saw_deadline {
                    terminal_outcome = Some(Outcome::CensoredCap);
                    cap_breach = Some(CapBreachInfo {
                        kind: *kind,
                        instant: Millis(elapsed_ms),
                    });
                }
            }
            ClockEventKind::HarnessFault { kind, evidence } => {
                // A `host-clock-step` invalidates the campaign's monotonic durations even if
                // detected at campaign stop after an acceptance or deadline event.
                if terminal_outcome.is_none() || kind == "host-clock-step" {
                    terminal_outcome = Some(Outcome::HarnessFault);
                    accepted_clock = None;
                    cap_breach = None;
                    late_decision = None;
                    harness_fault = Some(HarnessFaultInfo {
                        kind: kind.clone(),
                        evidence: evidence.clone(),
                    });
                }
            }
            ClockEventKind::ArmExit { .. } => {
                if terminal_outcome.is_none() && elapsed_ms <= deadline_ms && !saw_deadline {
                    saw_arm_exit = true;
                }
            }
            ClockEventKind::Deadline => {
                if terminal_outcome.is_none() {
                    saw_deadline = true;
                }
            }
            ClockEventKind::CardDelivered => {}
        }
    }

    let submissions = u32::try_from(submissions_seen.len()).unwrap_or(u32::MAX);

    let final_outcome = match terminal_outcome {
        Some(o) => o,
        None => {
            if saw_arm_exit && late_decision.is_none() {
                Outcome::CensoredExit
            } else {
                Outcome::CensoredDeadline
            }
        }
    };

    match final_outcome {
        Outcome::Accepted => Ok(Classification {
            outcome: Outcome::Accepted,
            clock: accepted_clock,
            accepted: true,
            censored: false,
            submissions,
            late_decision: None,
            cap_breach: None,
            harness_fault: None,
        }),
        Outcome::CensoredDeadline => Ok(Classification {
            outcome: Outcome::CensoredDeadline,
            clock: Some(deadline),
            accepted: false,
            censored: true,
            submissions,
            late_decision,
            cap_breach: None,
            harness_fault: None,
        }),
        Outcome::CensoredCap => Ok(Classification {
            outcome: Outcome::CensoredCap,
            clock: Some(deadline),
            accepted: false,
            censored: true,
            submissions,
            late_decision,
            cap_breach,
            harness_fault: None,
        }),
        Outcome::CensoredExit => Ok(Classification {
            outcome: Outcome::CensoredExit,
            clock: Some(deadline),
            accepted: false,
            censored: true,
            submissions,
            late_decision: None,
            cap_breach: None,
            harness_fault: None,
        }),
        Outcome::HarnessFault => Ok(Classification {
            outcome: Outcome::HarnessFault,
            clock: None,
            accepted: false,
            censored: false,
            submissions,
            late_decision: None,
            cap_breach: None,
            harness_fault,
        }),
        Outcome::Overturned => unreachable!("overturned is produced only via overturn_campaign"),
    }
}

// ============================================================================
// Campaign Record (`campaign.json`, §5)
// ============================================================================

pub const CAMPAIGN_ALLOWED_KEYS: &[&str] = &[
    "accepted",
    "adjudication",
    "answer_kind",
    "arm",
    "campaign",
    "cap_breach",
    "censored",
    "clock_s",
    "deadline_s",
    "events",
    "execution_authorized",
    "family",
    "freeze",
    "gate",
    "hardware_safety_signoff",
    "harness_fault",
    "hash",
    "host_uptime_start_s",
    "host_uptime_stop_s",
    "late_decision",
    "mission",
    "outcome",
    "overturn_reason",
    "reality",
    "regime",
    "seeds",
    "service_intervals",
    "sim_to_real_certified",
    "stratum",
    "submissions",
    "supersedes",
];

/// Parameters required to build a stamped [`CampaignRecord`] from harness events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CampaignMetadata {
    pub gate: GateId,
    pub arm: Arm,
    pub stratum: StratumId,
    pub mission: MissionHash,
    pub family: FamilyId,
    pub campaign: CampaignIndex,
    pub regime: Regime,
    pub answer_kind: MissionAnswerKind,
    pub deadline: Millis,
    pub seeds: CampaignSeeds,
    pub freeze: Hash32,
    pub adjudication: AdjudicationLabel,
    pub host_uptime_start: Option<Millis>,
    pub host_uptime_stop: Option<Millis>,
}

/// Complete self-hashed campaign record (`campaign.json`, `N39a-03` §5).
///
/// Notice `restricted_ms = min(clock_ms, deadline_ms)` is computed on demand
/// via [`CampaignRecord::restricted_time`] and never stored twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CampaignRecord {
    pub gate: GateId,
    pub arm: Arm,
    pub stratum: StratumId,
    pub mission: MissionHash,
    pub family: FamilyId,
    pub campaign: CampaignIndex,
    pub regime: Regime,
    pub answer_kind: MissionAnswerKind,
    pub deadline: Millis,
    pub seeds: CampaignSeeds,
    pub events: Vec<ClockEvent>,
    pub outcome: Outcome,
    pub clock: Option<Millis>,
    pub accepted: bool,
    pub censored: bool,
    pub submissions: u32,
    pub late_decision: Option<LateDecision>,
    pub cap_breach: Option<CapBreachInfo>,
    pub harness_fault: Option<HarnessFaultInfo>,
    pub supersedes: Option<Hash32>,
    pub overturn_reason: Option<String>,
    pub service_intervals: Vec<ServiceInterval>,
    pub host_uptime_start: Option<Millis>,
    pub host_uptime_stop: Option<Millis>,
    pub freeze: Hash32,
    pub adjudication: AdjudicationLabel,
    pub hash: Hash32,
}

impl CampaignRecord {
    /// Build a canonical, self-hashed campaign record directly from harness
    /// events using [`classify_campaign`].
    pub fn build_from_events(
        meta: CampaignMetadata,
        events: Vec<ClockEvent>,
        service_intervals: Vec<ServiceInterval>,
    ) -> Result<Self, TenfoldRefusal> {
        let cls = classify_campaign(&events, meta.deadline, meta.mission, meta.answer_kind)?;
        let mut rec = Self {
            gate: meta.gate,
            arm: meta.arm,
            stratum: meta.stratum,
            mission: meta.mission,
            family: meta.family,
            campaign: meta.campaign,
            regime: meta.regime,
            answer_kind: meta.answer_kind,
            deadline: meta.deadline,
            seeds: meta.seeds,
            events,
            outcome: cls.outcome,
            clock: cls.clock,
            accepted: cls.accepted,
            censored: cls.censored,
            submissions: cls.submissions,
            late_decision: cls.late_decision,
            cap_breach: cls.cap_breach,
            harness_fault: cls.harness_fault,
            supersedes: None,
            overturn_reason: None,
            service_intervals,
            host_uptime_start: meta.host_uptime_start,
            host_uptime_stop: meta.host_uptime_stop,
            freeze: meta.freeze,
            adjudication: meta.adjudication,
            hash: Hash32([0_u8; 32]),
        };
        rec.hash = rec.compute_self_hash();
        Ok(rec)
    }

    /// Produce a new superseding campaign record with outcome `overturned`
    /// charged `H_s` (`N39a-03` §4, §7b).
    ///
    /// Leaves `self` completely intact; the caller appends the returned record
    /// alongside the original record in [`GateStore`].
    pub fn overturn(&self, reason: impl Into<String>) -> Result<Self, TenfoldRefusal> {
        if self.outcome != Outcome::Accepted {
            return Err(TenfoldRefusal::noncanonical_number(
                "/outcome",
                self.outcome.as_str(),
                "accepted (only an accepted campaign can be overturned)",
                vec!["Verify you are overturning an accepted campaign record".to_owned()],
            ));
        }
        let reason_str = reason.into();
        if reason_str.trim().is_empty() {
            return Err(TenfoldRefusal::noncanonical_number(
                "/overturn_reason",
                "\"\"",
                "non-empty overturn reason citing the within-scope failure evidence",
                vec!["State why the previously accepted answer failed within its scope".to_owned()],
            ));
        }
        let mut next = self.clone();
        next.outcome = Outcome::Overturned;
        next.clock = Some(self.deadline);
        next.accepted = false;
        next.censored = true;
        next.supersedes = Some(self.hash);
        next.overturn_reason = Some(reason_str);
        next.hash = next.compute_self_hash();
        Ok(next)
    }

    /// Compute `min(clock_ms, deadline_ms)` on demand (`None` for `harness-fault`).
    #[must_use]
    pub const fn restricted_time(&self) -> Option<Millis> {
        match self.clock {
            Some(c) => Some(restricted_time(c, self.deadline)),
            None => None,
        }
    }

    /// Export all harness service intervals as `N39a-23` `Interval` rows
    /// (`kind = harness`, attributed to phase `wait`), starting at `first_id`.
    #[must_use]
    pub fn to_phase_wait_intervals(&self, first_id: u64) -> Vec<Interval> {
        self.service_intervals
            .iter()
            .enumerate()
            .map(|(i, s)| s.to_phase_interval(first_id + i as u64))
            .collect()
    }

    fn to_json_value_with_hash(&self, hash_str: String) -> JsonValue {
        let events_arr: Vec<JsonValue> =
            self.events.iter().map(ClockEvent::to_json_value).collect();
        let service_arr: Vec<JsonValue> = self
            .service_intervals
            .iter()
            .map(ServiceInterval::to_json_value)
            .collect();
        let clock_val = match self.clock {
            Some(c) => JsonValue::Str(c.to_canonical_seconds()),
            None => JsonValue::Null,
        };
        let late_val = match &self.late_decision {
            Some(ld) => ld.to_json_value(),
            None => JsonValue::Null,
        };
        let cap_val = match &self.cap_breach {
            Some(cb) => cb.to_json_value(),
            None => JsonValue::Null,
        };
        let fault_val = match &self.harness_fault {
            Some(hf) => hf.to_json_value(),
            None => JsonValue::Null,
        };
        let supersedes_val = match self.supersedes {
            Some(h) => JsonValue::Str(h.to_b3_string()),
            None => JsonValue::Null,
        };
        let overturn_reason_val = match &self.overturn_reason {
            Some(r) => JsonValue::Str(r.clone()),
            None => JsonValue::Null,
        };
        let uptime_start_val = match self.host_uptime_start {
            Some(u) => JsonValue::Str(u.to_canonical_seconds()),
            None => JsonValue::Null,
        };
        let uptime_stop_val = match self.host_uptime_stop {
            Some(u) => JsonValue::Str(u.to_canonical_seconds()),
            None => JsonValue::Null,
        };

        JsonValue::Obj(vec![
            ("accepted".to_owned(), JsonValue::Bool(self.accepted)),
            (
                "adjudication".to_owned(),
                JsonValue::Str(self.adjudication.as_str().to_owned()),
            ),
            (
                "answer_kind".to_owned(),
                JsonValue::Str(self.answer_kind.as_str().to_owned()),
            ),
            (
                "arm".to_owned(),
                JsonValue::Str(self.arm.as_str().to_owned()),
            ),
            (
                "campaign".to_owned(),
                JsonValue::Int(i64::from(self.campaign.0)),
            ),
            ("cap_breach".to_owned(), cap_val),
            ("censored".to_owned(), JsonValue::Bool(self.censored)),
            ("clock_s".to_owned(), clock_val),
            (
                "deadline_s".to_owned(),
                JsonValue::Str(self.deadline.to_canonical_seconds()),
            ),
            ("events".to_owned(), JsonValue::Arr(events_arr)),
            ("execution_authorized".to_owned(), JsonValue::Bool(false)),
            ("family".to_owned(), JsonValue::Str(self.family.as_string())),
            (
                "freeze".to_owned(),
                JsonValue::Str(self.freeze.to_b3_string()),
            ),
            ("gate".to_owned(), JsonValue::Str(self.gate.as_string())),
            ("hardware_safety_signoff".to_owned(), JsonValue::Bool(false)),
            ("harness_fault".to_owned(), fault_val),
            ("hash".to_owned(), JsonValue::Str(hash_str)),
            ("host_uptime_start_s".to_owned(), uptime_start_val),
            ("host_uptime_stop_s".to_owned(), uptime_stop_val),
            ("late_decision".to_owned(), late_val),
            (
                "mission".to_owned(),
                JsonValue::Str(self.mission.to_b3_string()),
            ),
            (
                "outcome".to_owned(),
                JsonValue::Str(self.outcome.as_str().to_owned()),
            ),
            ("overturn_reason".to_owned(), overturn_reason_val),
            ("reality".to_owned(), JsonValue::Str("no-claim".to_owned())),
            (
                "regime".to_owned(),
                JsonValue::Str(self.regime.as_str().to_owned()),
            ),
            ("seeds".to_owned(), self.seeds.to_json_value()),
            ("service_intervals".to_owned(), JsonValue::Arr(service_arr)),
            ("sim_to_real_certified".to_owned(), JsonValue::Bool(false)),
            (
                "stratum".to_owned(),
                JsonValue::Str(self.stratum.as_str().to_owned()),
            ),
            (
                "submissions".to_owned(),
                JsonValue::Int(i64::from(self.submissions)),
            ),
            ("supersedes".to_owned(), supersedes_val),
        ])
    }

    /// Compute the blanked-`hash` BLAKE3 content address of this record.
    #[must_use]
    pub fn compute_self_hash(&self) -> Hash32 {
        let blanked = self.to_json_value_with_hash(String::new());
        let bytes = canonical_bytes(&blanked);
        Hash32::from_bytes(blake3::hash(&bytes))
    }

    #[must_use]
    pub fn to_json_value(&self) -> JsonValue {
        self.to_json_value_with_hash(self.hash.to_b3_string())
    }

    #[must_use]
    pub fn to_canonical_bytes(&self) -> Vec<u8> {
        canonical_bytes(&self.to_json_value())
    }

    #[must_use]
    pub fn to_canonical_json(&self) -> String {
        serialize_canonical(&self.to_json_value())
    }

    /// Strictly parse, hash-verify, and re-classify a serialized `campaign.json`.
    ///
    /// Refuses:
    /// - unknown/missing/duplicate keys, JSON floats, non-canonical numbers (exit 3);
    /// - any `execution_authorized`/`hardware_safety_signoff`/`sim_to_real_certified` != false or `reality` != `"no-claim"` (exit 3);
    /// - `hash` mismatch against blanked canonical bytes (exit 9);
    /// - receipt citing a different mission card (exit 9, §7a);
    /// - any discrepancy between recorded `outcome`/`clock_s`/`accepted`/`censored`/`submissions`/
    ///   `late_decision`/`cap_breach`/`harness_fault` and the pure [`classify_campaign`] output
    ///   (catches subtracted service time, accepted late submissions, and dropped crashes, exit 3).
    pub fn parse_bytes(bytes: &[u8]) -> Result<Self, TenfoldRefusal> {
        let val = parse_json_strict(bytes)?;
        Self::parse_value(&val)
    }

    pub fn parse_value(val: &JsonValue) -> Result<Self, TenfoldRefusal> {
        let _ = check_allowed_keys(val, "", CAMPAIGN_ALLOWED_KEYS)?;

        for flag in [
            "execution_authorized",
            "hardware_safety_signoff",
            "sim_to_real_certified",
        ] {
            let fval = require_field(val, "", flag)?;
            if fval.as_bool() != Some(false) {
                return Err(TenfoldRefusal::noncanonical_number(
                    join_pointer("", flag),
                    format!("{fval:?}"),
                    "false",
                    vec![format!("Set `{flag}` to boolean `false`")],
                ));
            }
        }
        let reality = require_str(val, "", "reality")?;
        if reality != "no-claim" {
            return Err(TenfoldRefusal::noncanonical_number(
                "/reality",
                format!("{reality:?}"),
                "\"no-claim\"",
                vec!["Set `reality` to \"no-claim\"".to_owned()],
            ));
        }

        let gate = GateId::parse(require_str(val, "", "gate")?, "/gate")?;
        let arm = Arm::parse(require_str(val, "", "arm")?, "/arm")?;
        let stratum = StratumId::parse(require_str(val, "", "stratum")?, "/stratum")?;
        let mission = MissionHash::parse(require_str(val, "", "mission")?, "/mission")?;
        let family = FamilyId::parse(require_str(val, "", "family")?, "/family")?;
        let campaign = CampaignIndex::from_i64(require_int(val, "", "campaign")?, "/campaign")?;
        let regime = Regime::parse(require_str(val, "", "regime")?, "/regime")?;
        let answer_kind =
            MissionAnswerKind::parse(require_str(val, "", "answer_kind")?, "/answer_kind")?;
        let deadline = require_duration(val, "", "deadline_s")?;
        let seeds = CampaignSeeds::parse_value(require_field(val, "", "seeds")?, "/seeds")?;
        let freeze = Hash32::parse_b3(require_str(val, "", "freeze")?, "/freeze")?;
        let adjudication =
            AdjudicationLabel::parse(require_str(val, "", "adjudication")?, "/adjudication")?;

        let events_val = require_field(val, "", "events")?;
        let Some(events_slice) = events_val.as_arr() else {
            return Err(TenfoldRefusal::noncanonical_number(
                "/events",
                format!("{events_val:?}"),
                "JSON array of clock events",
                vec!["Provide `events` as an array starting with card_delivered".to_owned()],
            ));
        };
        let mut events = Vec::with_capacity(events_slice.len());
        for (i, item) in events_slice.iter().enumerate() {
            events.push(ClockEvent::parse_value(item, &format!("/events/{i}"))?);
        }

        let service_val = require_field(val, "", "service_intervals")?;
        let Some(service_slice) = service_val.as_arr() else {
            return Err(TenfoldRefusal::noncanonical_number(
                "/service_intervals",
                format!("{service_val:?}"),
                "JSON array of harness service intervals",
                vec!["Provide `service_intervals` as a JSON array".to_owned()],
            ));
        };
        let mut service_intervals = Vec::with_capacity(service_slice.len());
        for (i, item) in service_slice.iter().enumerate() {
            service_intervals.push(ServiceInterval::parse_value(
                item,
                &format!("/service_intervals/{i}"),
            )?);
        }

        let outcome = Outcome::parse(require_str(val, "", "outcome")?, "/outcome")?;
        let clock = parse_nullable_duration(val, "", "clock_s")?;
        let accepted = require_bool(val, "", "accepted")?;
        let censored = require_bool(val, "", "censored")?;
        let submissions =
            CampaignIndex::from_i64(require_int(val, "", "submissions")?, "/submissions")?.0;

        let late_decision = match require_field(val, "", "late_decision")? {
            JsonValue::Null => None,
            other => Some(LateDecision::parse_value(other, "/late_decision")?),
        };
        let cap_breach = match require_field(val, "", "cap_breach")? {
            JsonValue::Null => None,
            other => Some(CapBreachInfo::parse_value(other, "/cap_breach")?),
        };
        let harness_fault = match require_field(val, "", "harness_fault")? {
            JsonValue::Null => None,
            other => Some(HarnessFaultInfo::parse_value(other, "/harness_fault")?),
        };
        let supersedes = match require_field(val, "", "supersedes")? {
            JsonValue::Null => None,
            other => {
                let Some(s) = other.as_str() else {
                    return Err(TenfoldRefusal::noncanonical_number(
                        "/supersedes",
                        format!("{other:?}"),
                        "null or b3:<64 hex>",
                        vec!["Encode `supersedes` as null or a `b3:` content hash".to_owned()],
                    ));
                };
                Some(Hash32::parse_b3(s, "/supersedes")?)
            }
        };
        let overturn_reason = match require_field(val, "", "overturn_reason")? {
            JsonValue::Null => None,
            other => {
                let Some(s) = other.as_str() else {
                    return Err(TenfoldRefusal::noncanonical_number(
                        "/overturn_reason",
                        format!("{other:?}"),
                        "null or non-empty string",
                        vec!["Encode `overturn_reason` as null or string".to_owned()],
                    ));
                };
                Some(s.to_owned())
            }
        };
        let host_uptime_start = parse_nullable_duration(val, "", "host_uptime_start_s")?;
        let host_uptime_stop = parse_nullable_duration(val, "", "host_uptime_stop_s")?;

        let stored_hash = Hash32::parse_b3(require_str(val, "", "hash")?, "/hash")?;

        let rec = Self {
            gate,
            arm,
            stratum,
            mission,
            family,
            campaign,
            regime,
            answer_kind,
            deadline,
            seeds,
            events,
            outcome,
            clock,
            accepted,
            censored,
            submissions,
            late_decision,
            cap_breach,
            harness_fault,
            supersedes,
            overturn_reason,
            service_intervals,
            host_uptime_start,
            host_uptime_stop,
            freeze,
            adjudication,
            hash: stored_hash,
        };

        // 1. Verify self-hash before checking semantic consistency.
        let computed = rec.compute_self_hash();
        if stored_hash != computed {
            return Err(TenfoldRefusal::hash_mismatch(
                "/hash",
                stored_hash.to_b3_string(),
                computed.to_b3_string(),
                vec![
                    "Recompute `hash` as BLAKE3 over canonical JSON with `hash` set to \"\""
                        .to_owned(),
                ],
            ));
        }

        // 2. Re-run pure D0 classification on `events` so no tampered clock_s,
        //    subtracted service time, or accepted late submission can pass.
        let expected = classify_campaign(&rec.events, rec.deadline, rec.mission, rec.answer_kind)?;

        if rec.outcome == Outcome::Overturned {
            if expected.outcome != Outcome::Accepted {
                return Err(TenfoldRefusal::noncanonical_number(
                    "/outcome",
                    "overturned",
                    format!(
                        "underlying events must classify as accepted (observed {})",
                        expected.outcome
                    ),
                    vec![
                        "Only an accepted campaign record may be superseded as overturned"
                            .to_owned(),
                    ],
                ));
            }
            if rec.supersedes.is_none() {
                return Err(TenfoldRefusal::missing_field(
                    "/supersedes",
                    "b3:<64 hex> hash of the superseded accepted campaign record",
                ));
            }
            if rec
                .overturn_reason
                .as_deref()
                .is_none_or(|r| r.trim().is_empty())
            {
                return Err(TenfoldRefusal::missing_field(
                    "/overturn_reason",
                    "non-empty overturn reason",
                ));
            }
            if rec.clock != Some(rec.deadline) {
                return Err(TenfoldRefusal::noncanonical_number(
                    "/clock_s",
                    format_opt_millis(rec.clock),
                    rec.deadline.to_canonical_seconds(),
                    vec!["An overturned campaign must be charged H_s (deadline_s)".to_owned()],
                ));
            }
            if rec.accepted || !rec.censored {
                return Err(TenfoldRefusal::noncanonical_number(
                    "/censored",
                    format!("accepted={}, censored={}", rec.accepted, rec.censored),
                    "accepted=false, censored=true",
                    vec![
                        "Mark overturned records with accepted=false and censored=true".to_owned(),
                    ],
                ));
            }
            if rec.submissions != expected.submissions {
                return Err(TenfoldRefusal::noncanonical_number(
                    "/submissions",
                    rec.submissions.to_string(),
                    expected.submissions.to_string(),
                    vec![
                        "Preserve the original submissions count on an overturned record"
                            .to_owned(),
                    ],
                ));
            }
            if rec.late_decision.is_some()
                || rec.cap_breach.is_some()
                || rec.harness_fault.is_some()
            {
                return Err(TenfoldRefusal::noncanonical_number(
                    "/outcome",
                    "overturned with non-null late_decision/cap_breach/harness_fault",
                    "null late_decision, cap_breach, and harness_fault on overturned record",
                    vec!["Clear unrelated outcome fields on an overturned record".to_owned()],
                ));
            }
        } else {
            if rec.supersedes.is_some() {
                return Err(TenfoldRefusal::noncanonical_number(
                    "/supersedes",
                    rec.supersedes
                        .map_or_else(String::new, |h| h.to_b3_string()),
                    "null (only overturned records carry supersedes)",
                    vec!["Clear `supersedes` on non-overturned records".to_owned()],
                ));
            }
            if rec.outcome != expected.outcome {
                return Err(TenfoldRefusal::noncanonical_number(
                    "/outcome",
                    rec.outcome.as_str(),
                    expected.outcome.as_str(),
                    vec![
                        "Derive `outcome` purely from the harness event stamps and deadline H_s"
                            .to_owned(),
                    ],
                ));
            }
            if rec.clock != expected.clock {
                return Err(TenfoldRefusal::noncanonical_number(
                    "/clock_s",
                    format_opt_millis(rec.clock),
                    format_opt_millis(expected.clock),
                    vec![
                        "Set `clock_s` to exact t_acc - t0 (or H_s when censored, null on harness-fault); never subtract harness service time"
                            .to_owned(),
                    ],
                ));
            }
            if rec.accepted != expected.accepted {
                return Err(TenfoldRefusal::noncanonical_number(
                    "/accepted",
                    rec.accepted.to_string(),
                    expected.accepted.to_string(),
                    vec!["Match `accepted` to the classified outcome".to_owned()],
                ));
            }
            if rec.censored != expected.censored {
                return Err(TenfoldRefusal::noncanonical_number(
                    "/censored",
                    rec.censored.to_string(),
                    expected.censored.to_string(),
                    vec!["Match `censored` to the classified outcome".to_owned()],
                ));
            }
            if rec.submissions != expected.submissions {
                return Err(TenfoldRefusal::noncanonical_number(
                    "/submissions",
                    rec.submissions.to_string(),
                    expected.submissions.to_string(),
                    vec![
                        "Match `submissions` count to the distinct submissions in `events`"
                            .to_owned(),
                    ],
                ));
            }
            if rec.late_decision != expected.late_decision {
                return Err(TenfoldRefusal::noncanonical_number(
                    "/late_decision",
                    format!("{:?}", rec.late_decision),
                    format!("{:?}", expected.late_decision),
                    vec![
                        "Match `late_decision` to the first post-deadline receipt in `events`"
                            .to_owned(),
                    ],
                ));
            }
            if rec.cap_breach != expected.cap_breach {
                return Err(TenfoldRefusal::noncanonical_number(
                    "/cap_breach",
                    format!("{:?}", rec.cap_breach),
                    format!("{:?}", expected.cap_breach),
                    vec!["Match `cap_breach` to the first in-deadline cap_breach event".to_owned()],
                ));
            }
            if rec.harness_fault != expected.harness_fault {
                return Err(TenfoldRefusal::noncanonical_number(
                    "/harness_fault",
                    format!("{:?}", rec.harness_fault),
                    format!("{:?}", expected.harness_fault),
                    vec!["Match `harness_fault` to the harness health-log fault event".to_owned()],
                ));
            }
        }

        Ok(rec)
    }
}

// ============================================================================
// Start Precondition Registry (§1a — DESIGN)
// ============================================================================

/// Refusal returned by a campaign-start precondition (`N39a-03` §1a) in the
/// exact `N39-REF` JSON shape with its registered exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreconditionRefusal {
    pub reason: String,
    pub exit_code: u8,
    pub pointer: String,
    pub observed: String,
    pub required: String,
    pub repairs: Box<[String]>,
}

const _: () = assert!(std::mem::size_of::<PreconditionRefusal>() < 128);

impl PreconditionRefusal {
    #[must_use]
    pub fn new(
        reason: impl Into<String>,
        exit_code: u8,
        pointer: impl Into<String>,
        observed: impl Into<String>,
        required: impl Into<String>,
        repairs: Vec<String>,
    ) -> Self {
        Self {
            reason: reason.into(),
            exit_code,
            pointer: pointer.into(),
            observed: observed.into(),
            required: required.into(),
            repairs: repairs.into_boxed_slice(),
        }
    }

    /// Render in the exact `N39-REF` JSON refusal envelope.
    #[must_use]
    pub fn to_canonical_json(&self) -> String {
        let repairs_arr: Vec<JsonValue> = self
            .repairs
            .iter()
            .map(|r| JsonValue::Str(r.clone()))
            .collect();
        let inner = JsonValue::Obj(vec![
            ("observed".to_owned(), JsonValue::Str(self.observed.clone())),
            ("pointer".to_owned(), JsonValue::Str(self.pointer.clone())),
            ("reason".to_owned(), JsonValue::Str(self.reason.clone())),
            ("repairs".to_owned(), JsonValue::Arr(repairs_arr)),
            ("required".to_owned(), JsonValue::Str(self.required.clone())),
        ]);
        let envelope = JsonValue::Obj(vec![("refusal".to_owned(), inner)]);
        serialize_canonical(&envelope)
    }
}

impl From<TenfoldRefusal> for PreconditionRefusal {
    fn from(r: TenfoldRefusal) -> Self {
        Self {
            reason: r.reason.as_str().to_owned(),
            exit_code: r.exit_code(),
            pointer: r.pointer,
            observed: r.observed,
            required: r.required,
            repairs: r.repairs.into_boxed_slice(),
        }
    }
}

impl fmt::Display for PreconditionRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} (exit {}) at {} (observed: {}, required: {})",
            self.reason, self.exit_code, self.pointer, self.observed, self.required
        )
    }
}

impl std::error::Error for PreconditionRefusal {}

/// Read-only campaign descriptor passed to every registered start precondition
/// BEFORE `card_delivered` is stamped (`N39a-03` §1a).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartContext {
    pub gate: GateId,
    pub arm: Arm,
    pub stratum: StratumId,
    pub family: FamilyId,
    pub mission: MissionHash,
    pub campaign: CampaignIndex,
    pub regime: Regime,
    pub answer_kind: MissionAnswerKind,
    pub deadline: Millis,
    pub freeze: Hash32,
    pub card_path: PathBuf,
    pub campaign_dir: PathBuf,
}

type PreconditionFn =
    Box<dyn Fn(&StartContext) -> Result<(), PreconditionRefusal> + Send + Sync + 'static>;

struct RegisteredPrecondition {
    name: String,
    owner_bead: String,
    check: PreconditionFn,
}

/// Ordered registry of campaign-start preconditions (`N39a-03` §1a).
///
/// Starts empty (`N39a-03` registers none itself). Downstream beads
/// (`N39a-16`, `N39a-18`, `N39a-19`, `N39a-35`, `N39bp3-01`) register checks
/// here; `campaign start` executes them strictly in registration order before
/// stamping `card_delivered` or writing any file.
#[derive(Default)]
pub struct PreconditionRegistry {
    checks: Vec<RegisteredPrecondition>,
}

impl PreconditionRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self { checks: Vec::new() }
    }

    pub fn register<F>(&mut self, name: impl Into<String>, owner_bead: impl Into<String>, check: F)
    where
        F: Fn(&StartContext) -> Result<(), PreconditionRefusal> + Send + Sync + 'static,
    {
        self.checks.push(RegisteredPrecondition {
            name: name.into(),
            owner_bead: owner_bead.into(),
            check: Box::new(check),
        });
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.checks.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.checks.is_empty()
    }

    #[must_use]
    pub fn registered_names(&self) -> Vec<(&str, &str)> {
        self.checks
            .iter()
            .map(|c| (c.name.as_str(), c.owner_bead.as_str()))
            .collect()
    }

    /// Run all registered preconditions in exact registration order, stopping at
    /// the first refusal.
    pub fn run_all(&self, ctx: &StartContext) -> Result<(), PreconditionRefusal> {
        for item in &self.checks {
            (item.check)(ctx)?;
        }
        Ok(())
    }
}

// ============================================================================
// Receipt Intake & Live Timekeeper Process Controller (§1, §2, §3, §6)
// ============================================================================

/// Receipt payload accepted by the timekeeper's live receipt intake directory
/// (`<campaign_dir>/receipts/<index>.json`), issued by an adjudicator session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntakeReceipt {
    pub submission_index: u32,
    pub decision: ReceiptDecision,
    pub mission_hash: MissionHash,
}

impl IntakeReceipt {
    pub fn parse_bytes(bytes: &[u8]) -> Result<Self, TenfoldRefusal> {
        let val = parse_json_strict(bytes)?;
        let Some(_) = val.as_obj() else {
            return Err(TenfoldRefusal::noncanonical_number(
                "",
                "non-object JSON root",
                "JSON object",
                vec!["Write receipt intake files as JSON objects".to_owned()],
            ));
        };
        let submission_index = CampaignIndex::from_i64(
            require_int(&val, "", "submission_index")?,
            "/submission_index",
        )?
        .0;
        let decision = ReceiptDecision::parse(require_str(&val, "", "decision")?, "/decision")?;
        let mission_hash =
            MissionHash::parse(require_str(&val, "", "mission_hash")?, "/mission_hash")?;
        Ok(Self {
            submission_index,
            decision,
            mission_hash,
        })
    }
}

/// Configuration for running one live timed campaign (`frob-tenfold campaign start`).
#[derive(Debug, Clone)]
pub struct TimedCampaignConfig {
    pub store_root: PathBuf,
    pub gate: GateId,
    pub arm: Arm,
    pub stratum: StratumId,
    pub family: FamilyId,
    pub mission: MissionHash,
    pub campaign: CampaignIndex,
    pub regime: Regime,
    pub answer_kind: MissionAnswerKind,
    pub deadline: Millis,
    pub freeze: Hash32,
    pub adjudication: AdjudicationLabel,
    pub seeds: CampaignSeeds,
    /// Public mission card path whose bytes are delivered atomically to the arm.
    pub card_path: PathBuf,
    /// Arm command and arguments launched by the timekeeper in its own process group.
    pub arm_command: Vec<String>,
    /// Optional RSS memory cap across the arm's entire process group (KiB).
    pub cap_mem_kb: Option<u64>,
    /// Optional external cap-breach signal file (`{"cap":"tokens"}`).
    pub cap_event_file: Option<PathBuf>,
    /// Optional harness health-log fault file (`{"kind":"...","evidence":"..."}`).
    pub fault_file: Option<PathBuf>,
    /// Grace window (ms) for process-group termination on censoring/stop.
    pub termination_grace_ms: u64,
    /// Grace window (ms) to let an in-flight adjudication land `late_decision`.
    pub late_adjudication_grace_ms: u64,
    /// Poll cadence (ms).
    pub poll_interval_ms: u64,
    /// Optional steady-clock override (`false` simulates a non-steady monotonic
    /// source so refusal before `card_delivered` can be tested deterministically).
    pub assume_steady_clock: Option<bool>,
}

/// Output of a completed live timed campaign.
#[derive(Debug, Clone)]
pub struct TimedCampaignResult {
    pub record: CampaignRecord,
    pub record_path: PathBuf,
    pub campaign_dir: PathBuf,
    pub arm_pgid: u32,
    pub process_tree_gone: bool,
}

/// Verify that the host's monotonic clock is steady (`N39a-03` Considerations).
pub fn check_monotonic_steady(override_steady: Option<bool>) -> Result<(), PreconditionRefusal> {
    if let Some(steady) = override_steady {
        if !steady {
            return Err(PreconditionRefusal::new(
                "clock-not-steady",
                EXIT_REFUSAL_INPUT,
                "/clock/monotonic",
                "unsteady monotonic source",
                "steady monotonic host clock",
                vec!["Ensure host monotonic clock is steady and not suspended before starting a campaign".to_owned()],
            ));
        }
        return Ok(());
    }
    let a = Instant::now();
    thread::yield_now();
    let b = Instant::now();
    if b < a {
        return Err(PreconditionRefusal::new(
            "clock-not-steady",
            EXIT_REFUSAL_INPUT,
            "/clock/monotonic",
            "Instant went backwards",
            "monotonic non-decreasing Instant",
            vec!["Check host clock source before running campaigns".to_owned()],
        ));
    }
    Ok(())
}

/// Run one live timed campaign (`N39a-03` §1–§7).
///
/// 1. Runs all registered `preconditions` in registration order BEFORE stamping
///    anything, creating any campaign directory, or delivering the mission card.
/// 2. Checks monotonic clock steadiness BEFORE stamping `card_delivered`.
/// 3. Atomically delivers the mission card to `<campaign_dir>/arm_inbox/mission_card.json`
///    and stamps `card_delivered` (`seq = 0`, `mono_ms = 0`, UTC).
/// 4. Spawns the arm in its own process group (`PGID == child PID`), polls real
///    submissions, receipt intake (`<campaign_dir>/receipts/`), cap enforcement,
///    fault health log, arm exit, and deadline `H_s`.
/// 5. Terminates the arm's entire process group cleanly within `termination_grace_ms`
///    and writes `campaign.json` via append-only [`GateStore::write_once`].
pub fn run_timed_campaign(
    cfg: &TimedCampaignConfig,
    preconditions: &PreconditionRegistry,
) -> Result<TimedCampaignResult, PreconditionRefusal> {
    if cfg.arm_command.is_empty() {
        return Err(PreconditionRefusal::new(
            "record-missing-field",
            EXIT_REFUSAL_INPUT,
            "/arm_command",
            "empty arm command",
            "command executable and optional arguments after `--`",
            vec!["Pass the arm command after `--` to `frob-tenfold campaign start`".to_owned()],
        ));
    }

    let store = GateStore::new(&cfg.store_root, cfg.gate.clone());
    let campaign_dir = store.campaign_dir(cfg.stratum, &cfg.family, cfg.campaign, cfg.arm);

    let ctx = StartContext {
        gate: cfg.gate.clone(),
        arm: cfg.arm,
        stratum: cfg.stratum,
        family: cfg.family,
        mission: cfg.mission,
        campaign: cfg.campaign,
        regime: cfg.regime,
        answer_kind: cfg.answer_kind,
        deadline: cfg.deadline,
        freeze: cfg.freeze,
        card_path: cfg.card_path.clone(),
        campaign_dir: campaign_dir.clone(),
    };

    // 1. Run ALL start preconditions in registration order BEFORE any side effect.
    preconditions.run_all(&ctx)?;

    // 2. Verify host monotonic clock steadiness BEFORE stamping card_delivered.
    check_monotonic_steady(cfg.assume_steady_clock)?;

    // Read public mission card before starting the clock so a missing card fails
    // before card_delivered is stamped.
    let card_bytes = fs::read(&cfg.card_path).map_err(|e| {
        PreconditionRefusal::new(
            "record-missing-field",
            EXIT_REFUSAL_INPUT,
            cfg.card_path.display().to_string(),
            format!("unreadable mission card: {e}"),
            "readable public mission card file",
            vec!["Provide a readable public mission card via --card <path>".to_owned()],
        )
    })?;

    // Ensure campaign store directories exist cleanly.
    let inbox_dir = campaign_dir.join("arm_inbox");
    let submissions_dir = campaign_dir.join("submissions");
    let receipts_dir = campaign_dir.join("receipts");
    for d in [&inbox_dir, &submissions_dir, &receipts_dir] {
        fs::create_dir_all(d).map_err(|e| {
            PreconditionRefusal::new(
                "store-overwrite",
                9,
                d.display().to_string(),
                format!("failed creating campaign dir: {e}"),
                "writable campaign store directory",
                vec!["Ensure gate store root is writable".to_owned()],
            )
        })?;
    }

    // 3. Deliver mission card atomically and stamp card_delivered (t0 = 0 ms).
    let t0 = Instant::now();
    let uptime_start = read_host_uptime_ms().map(Millis);
    let delivered_card = inbox_dir.join("mission_card.json");
    let req_ms = 0u64;
    atomic_deliver_file(&delivered_card, &card_bytes)?;
    let svc_ms = t0.elapsed().as_millis() as u64;

    let mut events = vec![ClockEvent {
        seq: 0,
        mono_ms: 0,
        utc: format_utc_now(),
        kind: ClockEventKind::CardDelivered,
    }];
    let mut service_intervals = vec![ServiceInterval {
        kind: ServiceIntervalKind::CardDelivery,
        request_ms: req_ms,
        service_ms: svc_ms,
    }];

    // 4. Spawn arm process in its own process group (PGID == child PID).
    let (mut child, arm_pgid) = spawn_in_own_process_group(
        &cfg.arm_command,
        &campaign_dir,
        &delivered_card,
        &submissions_dir,
        &receipts_dir,
        cfg,
    )?;

    // 5. Monotonic event loop until acceptance, cap breach, fault, exit, or deadline.
    let deadline_ms = cfg.deadline.as_u64();
    let poll = Duration::from_millis(cfg.poll_interval_ms.max(5));
    let mut seen_submissions: BTreeSet<u32> = BTreeSet::new();
    let mut seen_receipt_files: BTreeSet<String> = BTreeSet::new();
    let mut seen_receipt_indices: BTreeSet<u32> = BTreeSet::new();
    let mut rejected_receipt_files: BTreeSet<String> = BTreeSet::new();
    let mut arm_exited_at: Option<Instant> = None;
    let mut saw_deadline = false;
    let mut stopped_early = false;
    let mut last_mono_ms = 0u64;

    let stamp_mono = |t0: Instant, last: &mut u64| -> u64 {
        let now_ms = t0.elapsed().as_millis() as u64;
        if now_ms >= *last {
            *last = now_ms;
        }
        *last
    };

    loop {
        let now_ms = stamp_mono(t0, &mut last_mono_ms);

        // 5a. Scan newly committed submissions (`submissions/<idx>.json`).
        for (idx, _path) in scan_indexed_json_files(&submissions_dir) {
            if seen_submissions.insert(idx) {
                let s_req = stamp_mono(t0, &mut last_mono_ms);
                let s_svc = stamp_mono(t0, &mut last_mono_ms);
                service_intervals.push(ServiceInterval {
                    kind: ServiceIntervalKind::SubmissionIntake,
                    request_ms: s_req,
                    service_ms: s_svc,
                });
                events.push(ClockEvent {
                    seq: events.len() as u64,
                    mono_ms: s_svc,
                    utc: format_utc_now(),
                    kind: ClockEventKind::SubmissionCommitted { index: idx },
                });
            }
        }

        // 5b. Scan newly arrived receipts (`receipts/<idx>.json`).
        for (fname, path) in scan_json_files_named(&receipts_dir) {
            if seen_receipt_files.contains(&fname) || rejected_receipt_files.contains(&fname) {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            let Ok(receipt) = IntakeReceipt::parse_bytes(&bytes) else {
                continue;
            };
            // Bar-protection rule 7a: refuse any receipt citing a different mission card.
            if receipt.mission_hash != cfg.mission {
                rejected_receipt_files.insert(fname);
                continue;
            }
            seen_receipt_files.insert(fname);
            seen_receipt_indices.insert(receipt.submission_index);
            let r_ms = stamp_mono(t0, &mut last_mono_ms);
            events.push(ClockEvent {
                seq: events.len() as u64,
                mono_ms: r_ms,
                utc: format_utc_now(),
                kind: ClockEventKind::ReceiptIssued {
                    index: receipt.submission_index,
                    decision: receipt.decision,
                    mission_hash: receipt.mission_hash,
                },
            });
            if receipt.decision.stops_clock_for(cfg.answer_kind) && r_ms <= deadline_ms {
                stopped_early = true;
                break;
            }
        }
        if stopped_early {
            break;
        }

        // 5c. Check harness fault health file if configured.
        if let Some(ref fpath) = cfg.fault_file
            && fpath.is_file()
            && let Ok(bytes) = fs::read(fpath)
            && let Ok(val) = parse_json_strict(&bytes)
            && let (Some(kind), Some(evidence)) = (
                val.get("kind").and_then(JsonValue::as_str),
                val.get("evidence").and_then(JsonValue::as_str),
            )
            && !kind.is_empty()
            && !evidence.is_empty()
        {
            let f_ms = stamp_mono(t0, &mut last_mono_ms);
            events.push(ClockEvent {
                seq: events.len() as u64,
                mono_ms: f_ms,
                utc: format_utc_now(),
                kind: ClockEventKind::HarnessFault {
                    kind: kind.to_owned(),
                    evidence: evidence.to_owned(),
                },
            });
            break;
        }

        // 5d. Check memory cap across the arm's entire process group.
        if let Some(limit_kb) = cfg.cap_mem_kb
            && now_ms <= deadline_ms
            && let Some(rss_kb) = process_group_rss_kb(arm_pgid)
            && rss_kb > limit_kb
        {
            let b_ms = stamp_mono(t0, &mut last_mono_ms);
            events.push(ClockEvent {
                seq: events.len() as u64,
                mono_ms: b_ms,
                utc: format_utc_now(),
                kind: ClockEventKind::CapBreach {
                    kind: CapKind::Memory,
                },
            });
            break;
        }

        // 5e. Check external cap breach event file if configured.
        if let Some(ref cpath) = cfg.cap_event_file
            && now_ms <= deadline_ms
            && cpath.is_file()
            && let Ok(bytes) = fs::read(cpath)
            && let Ok(val) = parse_json_strict(&bytes)
            && let Some(cap_str) = val.get("cap").and_then(JsonValue::as_str)
            && let Ok(cap_kind) = CapKind::parse(cap_str, "/cap")
        {
            let b_ms = stamp_mono(t0, &mut last_mono_ms);
            events.push(ClockEvent {
                seq: events.len() as u64,
                mono_ms: b_ms,
                utc: format_utc_now(),
                kind: ClockEventKind::CapBreach { kind: cap_kind },
            });
            break;
        }

        // 5f. Check arm process exit (`censored-exit` if no submission pending & tree exited).
        if arm_exited_at.is_none()
            && let Ok(Some(status)) = child.try_wait()
        {
            let code = status.code().unwrap_or(-1);
            let e_ms = stamp_mono(t0, &mut last_mono_ms);
            events.push(ClockEvent {
                seq: events.len() as u64,
                mono_ms: e_ms,
                utc: format_utc_now(),
                kind: ClockEventKind::ArmExit { status: code },
            });
            arm_exited_at = Some(Instant::now());
        }

        // If arm exited, its whole process group is gone, and no committed submission
        // is still awaiting a receipt, allow a brief 200 ms drain window for any
        // simultaneous submission/receipt rename and then conclude as `censored-exit`.
        if let Some(exited_instant) = arm_exited_at {
            let pending_receipt = seen_submissions
                .iter()
                .any(|idx| !seen_receipt_indices.contains(idx));
            if !pending_receipt
                && exited_instant.elapsed() >= Duration::from_millis(200)
                && !is_process_group_alive(arm_pgid)
            {
                break;
            }
        }

        // 5g. Check stratum deadline H_s.
        if now_ms >= deadline_ms {
            let d_ms = stamp_mono(t0, &mut last_mono_ms);
            events.push(ClockEvent {
                seq: events.len() as u64,
                mono_ms: d_ms,
                utc: format_utc_now(),
                kind: ClockEventKind::Deadline,
            });
            saw_deadline = true;
            break;
        }

        let remaining = deadline_ms.saturating_sub(now_ms);
        thread::sleep(poll.min(Duration::from_millis(remaining.max(1))));
    }

    // 6. Terminate the arm's entire process tree within the configured grace period.
    let process_tree_gone = terminate_process_group(arm_pgid, &mut child, cfg.termination_grace_ms);

    // 7. If censored at deadline with an in-flight submission awaiting receipt,
    //    wait briefly for the descriptive `late_decision` without changing outcome (§3).
    if saw_deadline
        && seen_submissions
            .iter()
            .any(|idx| !seen_receipt_indices.contains(idx))
    {
        let late_start = Instant::now();
        let late_limit = Duration::from_millis(cfg.late_adjudication_grace_ms);
        while late_start.elapsed() < late_limit {
            let mut got_late = false;
            for (fname, path) in scan_json_files_named(&receipts_dir) {
                if seen_receipt_files.contains(&fname) || rejected_receipt_files.contains(&fname) {
                    continue;
                }
                let Ok(bytes) = fs::read(&path) else {
                    continue;
                };
                let Ok(receipt) = IntakeReceipt::parse_bytes(&bytes) else {
                    continue;
                };
                if receipt.mission_hash != cfg.mission {
                    rejected_receipt_files.insert(fname);
                    continue;
                }
                seen_receipt_files.insert(fname);
                seen_receipt_indices.insert(receipt.submission_index);
                let r_ms = stamp_mono(t0, &mut last_mono_ms);
                events.push(ClockEvent {
                    seq: events.len() as u64,
                    mono_ms: r_ms,
                    utc: format_utc_now(),
                    kind: ClockEventKind::ReceiptIssued {
                        index: receipt.submission_index,
                        decision: receipt.decision,
                        mission_hash: receipt.mission_hash,
                    },
                });
                got_late = true;
            }
            let still_pending = seen_submissions
                .iter()
                .any(|idx| !seen_receipt_indices.contains(idx));
            if got_late || !still_pending {
                break;
            }
            thread::sleep(poll);
        }
    }

    // Check host uptime at stop; detect clock step / backward jump.
    let uptime_stop = read_host_uptime_ms().map(Millis);
    if let (Some(u0), Some(u1)) = (uptime_start, uptime_stop)
        && u1 < u0
    {
        let f_ms = stamp_mono(t0, &mut last_mono_ms);
        events.push(ClockEvent {
            seq: events.len() as u64,
            mono_ms: f_ms,
            utc: format_utc_now(),
            kind: ClockEventKind::HarnessFault {
                kind: "host-clock-step".to_owned(),
                evidence: format!(
                    "host uptime decreased from {}s to {}s during campaign",
                    u0.to_canonical_seconds(),
                    u1.to_canonical_seconds()
                ),
            },
        });
    }

    // 8. Build canonical CampaignRecord and write append-only via GateStore.
    let meta = CampaignMetadata {
        gate: cfg.gate.clone(),
        arm: cfg.arm,
        stratum: cfg.stratum,
        mission: cfg.mission,
        family: cfg.family,
        campaign: cfg.campaign,
        regime: cfg.regime,
        answer_kind: cfg.answer_kind,
        deadline: cfg.deadline,
        seeds: cfg.seeds.clone(),
        freeze: cfg.freeze,
        adjudication: cfg.adjudication,
        host_uptime_start: uptime_start,
        host_uptime_stop: uptime_stop,
    };
    let record = CampaignRecord::build_from_events(meta, events, service_intervals)?;
    let record_path = store.campaign_record_path(cfg.stratum, &cfg.family, cfg.campaign, cfg.arm);
    let _ = store.write_once(&record_path, &record.to_canonical_bytes())?;

    Ok(TimedCampaignResult {
        record,
        record_path,
        campaign_dir,
        arm_pgid,
        process_tree_gone,
    })
}

/// Append a superseding `overturned` record beside the original `campaign.json`
/// without modifying or deleting the original (`N39a-03` §7b).
pub fn write_overturn_record(
    store: &GateStore,
    original: &CampaignRecord,
    reason: impl Into<String>,
) -> Result<(CampaignRecord, PathBuf, WriteOutcome), TenfoldRefusal> {
    let overturned = original.overturn(reason)?;
    let dir = store.campaign_dir(
        original.stratum,
        &original.family,
        original.campaign,
        original.arm,
    );
    let mut seq = 1u32;
    let target = loop {
        let candidate = dir.join(format!("campaign.overturned.{seq}.json"));
        if !candidate.exists() {
            break candidate;
        }
        seq = seq.checked_add(1).ok_or_else(|| {
            TenfoldRefusal::store_overwrite(
                dir.display().to_string(),
                "overturned sequence exhausted u32::MAX",
                "unused campaign.overturned.<seq>.json slot",
            )
        })?;
    };
    let outcome = store.write_once(&target, &overturned.to_canonical_bytes())?;
    Ok((overturned, target, outcome))
}

// ============================================================================
// Process-Group, Uptime, UTC, and Parsing Helpers (Zero `unsafe`)
// ============================================================================

fn atomic_deliver_file(target: &Path, bytes: &[u8]) -> Result<(), PreconditionRefusal> {
    let parent = target.parent().ok_or_else(|| {
        PreconditionRefusal::new(
            "store-overwrite",
            9,
            target.display().to_string(),
            "delivery path has no parent directory",
            "file inside inbox directory",
            vec!["Ensure arm inbox directory exists".to_owned()],
        )
    })?;
    let seq = ATOMIC_DELIVERY_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".card.tmp.{}.{seq}", std::process::id()));
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| {
            PreconditionRefusal::new(
                "store-overwrite",
                9,
                tmp.display().to_string(),
                format!("failed staging card: {e}"),
                "writable inbox directory",
                vec!["Ensure arm inbox directory is writable".to_owned()],
            )
        })?;
    f.write_all(bytes).map_err(|e| {
        PreconditionRefusal::new(
            "store-overwrite",
            9,
            tmp.display().to_string(),
            format!("failed writing staged card: {e}"),
            "complete write",
            vec!["Check disk space before running campaigns".to_owned()],
        )
    })?;
    let _ = f.sync_all();
    drop(f);
    fs::rename(&tmp, target).map_err(|e| {
        PreconditionRefusal::new(
            "store-overwrite",
            9,
            target.display().to_string(),
            format!("atomic card rename failed: {e}"),
            "atomic delivery of mission card",
            vec!["Ensure arm inbox directory is writable".to_owned()],
        )
    })
}

fn spawn_in_own_process_group(
    arm_command: &[String],
    campaign_dir: &Path,
    delivered_card: &Path,
    submissions_dir: &Path,
    receipts_dir: &Path,
    cfg: &TimedCampaignConfig,
) -> Result<(Child, u32), PreconditionRefusal> {
    let mut cmd = if Path::new("/usr/bin/setsid").is_file() {
        let mut c = Command::new("/usr/bin/setsid");
        c.arg(&arm_command[0]);
        c.args(&arm_command[1..]);
        c
    } else if Path::new("/bin/setsid").is_file() {
        let mut c = Command::new("/bin/setsid");
        c.arg(&arm_command[0]);
        c.args(&arm_command[1..]);
        c
    } else {
        let mut c = Command::new("python3");
        c.arg("-c")
            .arg("import os,sys; os.setsid(); os.execvp(sys.argv[1], sys.argv[1:])")
            .arg(&arm_command[0])
            .args(&arm_command[1..]);
        c
    };

    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env("FROB_TENFOLD_CAMPAIGN_DIR", campaign_dir)
        .env("FROB_TENFOLD_CARD_PATH", delivered_card)
        .env("FROB_TENFOLD_SUBMISSIONS_DIR", submissions_dir)
        .env("FROB_TENFOLD_RECEIPTS_DIR", receipts_dir)
        .env("FROB_TENFOLD_MISSION_HASH", cfg.mission.to_b3_string())
        .env(
            "FROB_TENFOLD_DEADLINE_S",
            cfg.deadline.to_canonical_seconds(),
        )
        .env("FROB_TENFOLD_ARM", cfg.arm.as_str())
        .env("FROB_TENFOLD_GATE", cfg.gate.as_string())
        .env("FROB_TENFOLD_STRATUM", cfg.stratum.as_str())
        .env("FROB_TENFOLD_FAMILY", cfg.family.as_string())
        .env("FROB_TENFOLD_CAMPAIGN", cfg.campaign.0.to_string());

    let child = cmd.spawn().map_err(|e| {
        PreconditionRefusal::new(
            "harness-spawn-failed",
            EXIT_REFUSAL_INPUT,
            "/arm_command",
            format!("failed spawning arm command {:?}: {e}", arm_command[0]),
            "executable arm command",
            vec!["Verify the arm command exists and is executable".to_owned()],
        )
    })?;
    let pgid = child.id();
    Ok((child, pgid))
}

fn send_signal_to_pgid(sig: &str, pgid: u32) {
    let target = format!("-{pgid}");
    let _ = Command::new("kill")
        .args(["-s", sig, &target])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn send_signal_to_pid(sig: &str, pid: u32) {
    let target = pid.to_string();
    let _ = Command::new("kill")
        .args(["-s", sig, &target])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Terminate every process in `pgid` and reap `child`: SIGTERM, half of `grace_ms`, SIGKILL, the other half.
/// Returns `true` iff `child` is reaped and no non-zombie process remains in `pgid`.
pub fn terminate_process_group(pgid: u32, child: &mut Child, grace_ms: u64) -> bool {
    terminate_process_group_with(pgid, child, grace_ms, is_process_group_alive)
}

/// [`terminate_process_group`] with the liveness probe `alive`. Off Linux a probe starts `ps`, which on a
/// loaded host can outlast `grace_ms` by itself, so the second half counts from SIGKILL.
fn terminate_process_group_with(
    pgid: u32,
    child: &mut Child,
    grace_ms: u64,
    mut alive: impl FnMut(u32) -> bool,
) -> bool {
    let start = Instant::now();
    let total_grace = Duration::from_millis(grace_ms.max(200));
    let term_phase = total_grace / 2;

    let mut child_reaped = child.try_wait().ok().flatten().is_some();
    let mut pgid_termed = false;

    if alive(pgid) {
        send_signal_to_pgid("TERM", pgid);
        pgid_termed = true;
    } else if !child_reaped {
        // Child may not have finished calling `setsid()` yet; signal its exact PID
        // without touching the parent's process group.
        send_signal_to_pid("TERM", child.id());
    }

    while start.elapsed() < term_phase {
        if !child_reaped && child.try_wait().ok().flatten().is_some() {
            child_reaped = true;
        }
        let pg_alive = alive(pgid);
        if pg_alive && !pgid_termed {
            send_signal_to_pgid("TERM", pgid);
            pgid_termed = true;
        }
        if child_reaped && !pg_alive {
            return true;
        }
        thread::sleep(Duration::from_millis(25));
    }

    if !child_reaped && child.try_wait().ok().flatten().is_some() {
        child_reaped = true;
    }
    if !child_reaped || alive(pgid) {
        send_signal_to_pgid("KILL", pgid);
        if !child_reaped {
            let _ = child.kill();
        }
    }

    let killed = Instant::now();
    while killed.elapsed() < total_grace - term_phase {
        if !child_reaped && child.try_wait().ok().flatten().is_some() {
            child_reaped = true;
        }
        if child_reaped && !alive(pgid) {
            return true;
        }
        thread::sleep(Duration::from_millis(25));
    }

    if !child_reaped && child.try_wait().ok().flatten().is_some() {
        child_reaped = true;
    }
    child_reaped && !alive(pgid)
}

/// Check whether any non-zombie process still belongs to process group `pgid`.
#[must_use]
pub fn is_process_group_alive(pgid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        linux_pgid_processes(pgid).next().is_some()
    }
    #[cfg(not(target_os = "linux"))]
    {
        ps_pgid_rss(pgid).is_some()
    }
}

/// Total resident memory (KiB) across all live non-zombie processes in `pgid`.
#[must_use]
pub fn process_group_rss_kb(pgid: u32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let mut found = false;
        let mut total_kb = 0u64;
        for pid in linux_pgid_processes(pgid) {
            found = true;
            if let Some(kb) = linux_pid_rss_kb(pid) {
                total_kb = total_kb.saturating_add(kb);
            }
        }
        found.then_some(total_kb)
    }
    #[cfg(not(target_os = "linux"))]
    {
        ps_pgid_rss(pgid)
    }
}

#[cfg(target_os = "linux")]
fn linux_pgid_processes(target_pgid: u32) -> impl Iterator<Item = u32> {
    let entries = fs::read_dir("/proc").ok();
    entries.into_iter().flatten().filter_map(move |entry| {
        let entry = entry.ok()?;
        let name = entry.file_name();
        let pid: u32 = name.to_str()?.parse().ok()?;
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let rparen = stat.rfind(')')?;
        let rest = stat.get(rparen + 2..)?;
        let mut parts = rest.split_ascii_whitespace();
        let state = parts.next()?;
        if state == "Z" || state == "X" {
            return None;
        }
        let _ppid = parts.next()?;
        let pgrp: u32 = parts.next()?.parse().ok()?;
        (pgrp == target_pgid).then_some(pid)
    })
}

#[cfg(target_os = "linux")]
fn linux_pid_rss_kb(pid: u32) -> Option<u64> {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb_str = rest.split_ascii_whitespace().next()?;
            return kb_str.parse::<u64>().ok();
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
fn ps_pgid_rss(target_pgid: u32) -> Option<u64> {
    let out = Command::new("ps")
        .args(["-o", "pgid=,stat=,rss=", "-ax"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut found = false;
    let mut total_kb = 0u64;
    for line in text.lines() {
        let mut cols = line.split_ascii_whitespace();
        let Some(pg_str) = cols.next() else { continue };
        let Some(stat_str) = cols.next() else {
            continue;
        };
        let Some(rss_str) = cols.next() else {
            continue;
        };
        if stat_str.starts_with('Z') {
            continue;
        }
        if let Ok(pg) = pg_str.parse::<u32>()
            && pg == target_pgid
        {
            found = true;
            if let Ok(kb) = rss_str.parse::<u64>() {
                total_kb = total_kb.saturating_add(kb);
            }
        }
    }
    found.then_some(total_kb)
}

/// Parse macOS `sysctl -n kern.boottime` output (`{ sec = 1764390000, usec = 123456 } ...`)
/// into Unix epoch milliseconds, preserving sub-second `usec` precision so NTP nudges across
/// a second boundary do not create spurious 1-second jumps.
#[must_use]
pub fn parse_macos_boottime_ms(text: &str) -> Option<u64> {
    let sec_pos = text.find("sec = ")?;
    let sec_rest = &text[sec_pos + 6..];
    let sec_end = sec_rest.find(',')?;
    let boot_sec: u64 = sec_rest[..sec_end].trim().parse().ok()?;
    let boot_usec: u64 = if let Some(usec_pos) = sec_rest.find("usec = ") {
        let usec_rest = &sec_rest[usec_pos + 7..];
        let digits_end = usec_rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(usec_rest.len());
        let u: u64 = usec_rest[..digits_end].parse().ok()?;
        if u >= 1_000_000 {
            return None;
        }
        u
    } else {
        0
    };
    boot_sec.checked_mul(1_000)?.checked_add(boot_usec / 1_000)
}

/// Read host uptime in integer milliseconds (`N39a-03` Considerations).
#[must_use]
pub fn read_host_uptime_ms() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let text = fs::read_to_string("/proc/uptime").ok()?;
        let first = text.split_ascii_whitespace().next()?;
        parse_decimal_seconds_to_ms(first)
    }
    #[cfg(target_os = "macos")]
    {
        let out = Command::new("sysctl")
            .args(["-n", "kern.boottime"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let boot_ms = parse_macos_boottime_ms(&text)?;
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis() as u64;
        Some(now_ms.saturating_sub(boot_ms))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

#[cfg(target_os = "linux")]
fn parse_decimal_seconds_to_ms(raw: &str) -> Option<u64> {
    let (whole, frac) = match raw.split_once('.') {
        Some((w, f)) => (w, f),
        None => (raw, ""),
    };
    let secs: u64 = whole.parse().ok()?;
    let mut frac_ms = 0u64;
    let mut place = 100u64;
    for b in frac.bytes().take(3) {
        if !b.is_ascii_digit() {
            return None;
        }
        frac_ms += u64::from(b - b'0') * place;
        place /= 10;
    }
    secs.checked_mul(1_000)?.checked_add(frac_ms)
}

/// Format current UTC wall clock time as RFC 3339 with millisecond precision
/// (`YYYY-MM-DDTHH:MM:SS.mmmZ`), zero external dependencies.
#[must_use]
pub fn format_utc_now() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO);
    format_unix_ms_utc(dur.as_millis() as u64)
}

/// Format an unsigned Unix epoch millisecond timestamp as RFC 3339 UTC.
#[must_use]
pub fn format_unix_ms_utc(unix_ms: u64) -> String {
    let total_secs = unix_ms / 1_000;
    let ms = unix_ms % 1_000;
    let secs_of_day = total_secs % 86_400;
    let days = (total_secs / 86_400) as i64;
    let hour = secs_of_day / 3_600;
    let min = (secs_of_day % 3_600) / 60;
    let sec = secs_of_day % 60;

    // Howard Hinnant's exact civil-from-days algorithm (Gregorian calendar).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };

    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}.{ms:03}Z")
}

fn scan_indexed_json_files(dir: &Path) -> Vec<(u32, PathBuf)> {
    let mut map: BTreeMap<u32, PathBuf> = BTreeMap::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if fname.starts_with('.') {
            continue;
        }
        let Some(stem) = fname.strip_suffix(".json") else {
            continue;
        };
        if let Ok(idx) = stem.parse::<u32>() {
            map.insert(idx, path);
        }
    }
    map.into_iter().collect()
}

fn scan_json_files_named(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut map: BTreeMap<String, PathBuf> = BTreeMap::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if fname.starts_with('.') || !fname.ends_with(".json") {
            continue;
        }
        map.insert(fname.to_owned(), path);
    }
    map.into_iter().collect()
}

fn parse_canonical_ms_str(raw: &str, pointer: &str) -> Result<u64, TenfoldRefusal> {
    if raw.is_empty()
        || !raw.bytes().all(|b| b.is_ascii_digit())
        || (raw.len() > 1 && raw.starts_with('0'))
    {
        return Err(TenfoldRefusal::noncanonical_number(
            pointer,
            format!("{raw:?}"),
            "canonical unsigned integer milliseconds string matching ^(0|[1-9][0-9]*)$",
            vec!["Format millisecond timestamps as canonical base-10 strings".to_owned()],
        ));
    }
    raw.parse::<u64>().map_err(|_| {
        TenfoldRefusal::noncanonical_number(
            pointer,
            format!("{raw:?}"),
            "unsigned 64-bit integer milliseconds",
            vec!["Ensure millisecond value fits in u64".to_owned()],
        )
    })
}

fn parse_nullable_duration(
    obj: &JsonValue,
    parent_pointer: &str,
    key: &str,
) -> Result<Option<Millis>, TenfoldRefusal> {
    let ptr = join_pointer(parent_pointer, key);
    let val = require_field(obj, parent_pointer, key)?;
    match val {
        JsonValue::Null => Ok(None),
        JsonValue::Str(s) => Millis::parse_canonical_seconds(s, &ptr).map(Some),
        other => Err(TenfoldRefusal::noncanonical_number(
            ptr,
            format!("{other:?}"),
            "null or canonical seconds string",
            vec![format!(
                "Encode `{key}` as null or canonical seconds string"
            )],
        )),
    }
}

fn require_bool(obj: &JsonValue, parent_pointer: &str, key: &str) -> Result<bool, TenfoldRefusal> {
    let ptr = join_pointer(parent_pointer, key);
    let val = require_field(obj, parent_pointer, key)?;
    val.as_bool().ok_or_else(|| {
        TenfoldRefusal::noncanonical_number(
            ptr,
            format!("{val:?}"),
            "JSON boolean",
            vec![format!("Encode `{key}` as true or false")],
        )
    })
}

fn parse_string_array(
    obj: &JsonValue,
    parent_pointer: &str,
    key: &str,
) -> Result<Vec<String>, TenfoldRefusal> {
    let ptr = join_pointer(parent_pointer, key);
    let val = require_field(obj, parent_pointer, key)?;
    let Some(arr) = val.as_arr() else {
        return Err(TenfoldRefusal::noncanonical_number(
            ptr,
            format!("{val:?}"),
            "JSON array of strings",
            vec![format!("Encode `{key}` as an array of strings")],
        ));
    };
    let mut out = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let Some(s) = item.as_str() else {
            return Err(TenfoldRefusal::noncanonical_number(
                format!("{ptr}/{i}"),
                format!("{item:?}"),
                "JSON string",
                vec![format!("Every element of `{key}` must be a string")],
            ));
        };
        out.push(s.to_owned());
    }
    Ok(out)
}

fn format_opt_millis(v: Option<Millis>) -> String {
    match v {
        Some(m) => m.to_canonical_seconds(),
        None => "null".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt;

    #[test]
    fn a_probe_slower_than_the_grace_period_does_not_hide_a_dead_group() {
        let mut child = Command::new("sleep")
            .arg("60")
            .process_group(0)
            .spawn()
            .expect("spawn sleep");
        let pgid = child.id();
        let mut calls = 0;
        let gone = terminate_process_group_with(pgid, &mut child, 2_000, |pgid| {
            calls += 1;
            if calls == 1 {
                thread::sleep(Duration::from_millis(2_100));
            }
            // The kernel and `ps` need a moment to agree that a killed group is gone.
            calls <= 3 || is_process_group_alive(pgid)
        });
        assert!(gone, "{calls} probes");
        assert!(!is_process_group_alive(pgid));
    }
}
