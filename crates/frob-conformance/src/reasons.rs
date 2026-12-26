#![deny(unsafe_code)]

//! Refusal vocabulary of the Gauntlet and Delivery registers (`N38-REF`, `N41-REF`,
//! §38.10–§38.14, §41.4, §42.1, §42.3, §45.11, §46, §47.2, §47.4, Appendix O, `ADR-GAUNT-01`).
//!
//! By decision (`ADR-GAUNT-01`, `N41-REF` DESIGN), `frob-conformance` exposes no agent verb and
//! defines **no new public `FROB-REF-nnn` refusal codes**. Instead, this module defines:
//!
//! 1. [`HarnessReason`]: the closed enumeration of Gauntlet (110) and Delivery (71) harness
//!    reasons, bound 1-to-1 to `crates/frob-conformance/registry/reasons.toml`
//!    (schema `frob.gauntlet.reasons/1`), plus [`RETIRED_HARNESS_REASONS`] (`upstream-without-mirror`).
//! 2. [`GAUNTLET_PUBLIC_CODES`] and [`DELIVERY_PUBLIC_CODES`]: the existing public `FROB-REF-nnn`
//!    codes defined by other chapters that Gauntlet and Delivery rules rely on, with their exit rules.
//! 3. [`DELIVERY_REACHABILITY`] and [`DELIVERY_PROVISIONAL_NAMES`]: planted-case reachability
//!    mappings and provisional-name ledger tracking (`N41-REF`).
//! 4. Validators and scanners for source trees (`reason=<id>`), prose-matching anti-patterns,
//!    and `STD-E2E` `refusal` log events.
//!
//! Determinism: D0. Prints nothing (rule L-7). Zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use frob_core::registry::refusals::RefusalRegistry;
use frob_core::registry::toml::{self, Fields, Spanned, Table, TomlError, Value};
use frob_core::testkit::registry as testkit_registry;

use crate::e2e::json::{self, JsonValue};

/// Canonical workspace-relative path of the Gauntlet harness reason registry.
pub const REASONS_PATH: &str = "crates/frob-conformance/registry/reasons.toml";

/// Canonical workspace-relative path of the public refusal registry.
pub const PUBLIC_REFUSALS_PATH: &str = "registries/refusals.toml";

/// Canonical workspace-relative path of the refusal allocation ledger (`N35-33`).
pub const REFUSAL_ALLOCATIONS_PATH: &str = "registries/refusal_allocations.toml";

/// Expected schema header for `crates/frob-conformance/registry/reasons.toml`.
pub const REASONS_SCHEMA: &str = "frob.gauntlet.reasons/1";

/// Embedded copy of `crates/frob-conformance/registry/reasons.toml`.
pub const EMBEDDED_REASONS_TOML: &str = include_str!("../registry/reasons.toml");

/// Admitted process exit codes for Gauntlet and Delivery harness reasons (`N38-REF`, `N41-REF`).
///
/// Exit code `1` is never emitted on purpose anywhere in the program.
pub const VALID_HARNESS_EXITS: &[u8] = &[0, 3, 101];

/// Retired harness reason identifiers that may never be reused (`N41-REF`).
pub const RETIRED_HARNESS_REASONS: &[&str] = &["upstream-without-mirror"];

/// Locate the active workspace root, honoring scratch-registry overrides (`FROB_REGISTRY_ROOT`,
/// `FROB_CONFORMANCE_ROOT`) before falling back to `frob_core::testkit::registry::root()`.
#[must_use]
pub fn workspace_root() -> PathBuf {
    for var in ["FROB_REGISTRY_ROOT", "FROB_CONFORMANCE_ROOT"] {
        if let Some(ov) = env::var_os(var)
            && !ov.is_empty()
        {
            return PathBuf::from(ov);
        }
    }
    testkit_registry::root().expect("locate workspace root via franken-stack.lock")
}

/// Classification of a harness reason entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReasonKind {
    Refusal,
    Warning,
    Flag,
    Finding,
    Outcome,
    Answer,
}

impl ReasonKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Refusal => "refusal",
            Self::Warning => "warning",
            Self::Flag => "flag",
            Self::Finding => "finding",
            Self::Outcome => "outcome",
            Self::Answer => "answer",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "refusal" => Some(Self::Refusal),
            "warning" => Some(Self::Warning),
            "flag" => Some(Self::Flag),
            "finding" => Some(Self::Finding),
            "outcome" => Some(Self::Outcome),
            "answer" => Some(Self::Answer),
            _ => None,
        }
    }
}

/// Closed enumeration of every Gauntlet harness reason registered by `N38-REF`.
///
/// Any new harness reason requires a recorded addition here and in
/// `crates/frob-conformance/registry/reasons.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HarnessReason {
    // 1. Registry check (4)
    NoControl,
    DanglingControl,
    OneWayLink,
    UncaughtControl,
    // 2. Control loader (10)
    NoGate,
    UnknownGate,
    KindNotClosed,
    DefectOrExpectEmpty,
    FeatureMissing,
    FixtureMissing,
    UnknownSeedForm,
    BoundaryNotControl,
    CannotFail,
    PermanentControlRemoved,
    // 3. Control runner, tier runner, and control review (6; includes Note 6 `not-yet-due`)
    Missed,
    CaughtUnexpected,
    Stale,
    NotYetDue,
    NotEligible,
    SuspectUndisposed,
    // 4. Gate recorder core (15)
    ReceiptHashMismatch,
    ReceiptDirtyTree,
    ReceiptCommitUnknown,
    GateLineNotEligible,
    PassWithoutControl,
    ControlMissingFromReceipt,
    ControlNotCaught,
    SelfCertified,
    EvidenceUnresolved,
    ReceiptStackDev,
    DevBuildIdentity,
    ReceiptSetInvalid,
    PartRowsDropped,
    ReceiptNotOfRecord,
    ReducedNotRecordable,
    // 5. Seeding join (3)
    UnmatchedSeed,
    OrphanControl,
    RuleWithoutGate,
    // 6. Registry diff (5)
    Removed,
    Reused,
    Renumbered,
    OutOfOrder,
    Gap,
    // 7. Close audit (8; includes Note 6 `export-format-unreadable`)
    Untyped,
    ForeignTest,
    NoOutput,
    SelfClosed,
    SharedReason,
    SharedOutput,
    Burst,
    ExportFormatUnreadable,
    // 8. Live-dependency helper & status views (3)
    StandInSuspected,
    UnboundDependency,
    ViewsDiffer,
    // 9. Emitting-bead reasons after `reduced-not-recordable` (23)
    ClaimEvidenceMismatch,
    NoPotencyRecord,
    NotPotent,
    OriginLabelMismatch,
    OriginNotAdmissible,
    KaSecondFile,
    BoundaryOnly,
    RelationWithoutControl,
    ControlWithoutRelation,
    MutationSurvived,
    MutationStale,
    DueUnbound,
    UnexpectedOwner,
    UnallocatedNumber,
    MissingNumber,
    ProvisionalTagPastDue,
    CxCountMismatch,
    SameAsInvalid,
    CaseSupplierInvalid,
    FactWithoutRerun,
    PlantMissing,
    RerunDisagreesWithPilot,
    PlantChanged,
    // 10. Gate-register write validator (7 new; 4 shared in §4)
    TargetAsMeasurement,
    ClaimNotOneOfSeven,
    NoClaimOnNonReality,
    BlockedWithoutQuestion,
    KilledWithoutDecision,
    DuplicateId,
    ReusedId,
    // 11. Pilot funding check & Moonshot cap (11)
    Missing,
    Unregistered,
    Void,
    Registered,
    Running,
    FalsifierHolds,
    Inconclusive,
    KillGateToRegister,
    MoonshotCap,
    PlanTimeDiffers,
    PlanTimeNotRun,
    // 12. Pilot register loader (10 new; `reused` & `removed` shared in §6)
    PilotIdForm,
    PilotPartMissing,
    PilotCannotFail,
    ResultProtocolMismatch,
    ResultBeforeRegistration,
    PilotReceiptUncommitted,
    FallbackTierNotLower,
    FallbackAlsoUnknown,
    TierSWithoutRequiredBy,
    PlanTimeRecordUnknown,
    // 12b. Control matrix of GATE-GAUNT-01 (5, N38b-09)
    RitualRunRejected,
    ControlMatrixMissing,
    ControlMatrixInvalid,
    MilestoneMismatch,
    SeedMismatch,
    // 13. Risk loader & risk review (8, N41-01)
    RiskSeriesBroken,
    RiskHopeMitigation,
    RiskBareUpstream,
    RiskDanglingRef,
    RiskFieldInvalid,
    RiskWithoutPlant,
    RiskNoReading,
    RiskFiredNoOutcome,
    // 14. Risk-register plant runner (6, N41-32, N41-37)
    PlantDeclaredPastDue,
    PlantMissed,
    PlantStale,
    PlantUnexpected,
    PlantNotRun,
    PlantStubDetector,
    // 15. Pre-mortem exit runner check (1, N41-PM)
    PremortemWarningUnanswered,
    // 16. Open-question register & owner calendar (7, N41-03, N40-35, N41-15)
    OpenRuleBroken,
    OpenDefaultAddsClaim,
    OpenClosedWithoutRecord,
    OpenIdReused,
    OpenNoDecisionBead,
    OpenDecidedBySilence,
    OpenDefaultBlocksExit,
    // 17. Tracker graph check (13, N41-16)
    TrackerCycle,
    TrackerUnresolvedKey,
    TrackerOrphan,
    TrackerExitChainBroken,
    TrackerGateUncarried,
    TrackerPartWithoutBead,
    TrackerNoTestPlan,
    TrackerNoNegativeControl,
    TrackerLabelMissing,
    TrackerFrontierWithoutPilot,
    TrackerLaterMilestoneDep,
    TrackerSeeSection,
    TrackerExitWaitsOnUpstream,
    // 18. Bead lifecycle check (15, N41-17)
    FallbackWithoutAdr,
    SupersededWithoutAdr,
    DependentNotReread,
    NotReadyNoPilot,
    NotReadyNoApproval,
    SplitRuleBroken,
    ExitReviewImplements,
    StatusFromBeadStates,
    PartialClausesUnstated,
    ImplementedWhileGateOpen,
    UnresolvedClaim,
    WithdrawnWithoutDecision,
    RecordedCloseInvalid,
    WpCheckNotRun,
    UpstreamPassNotLanded,
    // 19. First-session validators (3, N41-18, N41-20, N41-23..N41-25)
    SessionRecordInvalid,
    SessionSilentRetry,
    SessionSiblingChanged,
    // 20. Definition-of-done checker (1, N41-26, N40-05)
    DoneClauseInvalid,
    // 21. Release checker & visibility guard (10, N41-27, N41-05)
    ReleaseRule1,
    ReleaseRule2,
    ReleaseRule3,
    ReleaseRule4,
    ReleaseRule5,
    ReleaseRule6,
    ReleaseRule7,
    ReleaseRule8,
    ReleaseRule9,
    ReleaseVisibility,
    // 22. Release rubric check (4, N41-28)
    RubricNotOffered,
    RubricUnmet,
    RubricForbiddenStatement,
    RubricWithdrawalOmitted,
    // 23. Release manifest contract check (2, N41-29, GATE-WS-08)
    ReleaseEvidenceKind,
    ReleaseDisposition,
    // 24. Moonshot transition command (1, N41-REF Round-4 Note 2, N41-09)
    MoonshotTransitionRefused,
}

impl HarnessReason {
    /// The 110 Gauntlet harness reasons: 105 registered by `N38-REF` and 5 by `N38b-09`.
    pub const GAUNTLET: &'static [Self] = &[
        Self::NoControl,
        Self::DanglingControl,
        Self::OneWayLink,
        Self::UncaughtControl,
        Self::NoGate,
        Self::UnknownGate,
        Self::KindNotClosed,
        Self::DefectOrExpectEmpty,
        Self::FeatureMissing,
        Self::FixtureMissing,
        Self::UnknownSeedForm,
        Self::BoundaryNotControl,
        Self::CannotFail,
        Self::PermanentControlRemoved,
        Self::Missed,
        Self::CaughtUnexpected,
        Self::Stale,
        Self::NotYetDue,
        Self::NotEligible,
        Self::SuspectUndisposed,
        Self::ReceiptHashMismatch,
        Self::ReceiptDirtyTree,
        Self::ReceiptCommitUnknown,
        Self::GateLineNotEligible,
        Self::PassWithoutControl,
        Self::ControlMissingFromReceipt,
        Self::ControlNotCaught,
        Self::SelfCertified,
        Self::EvidenceUnresolved,
        Self::ReceiptStackDev,
        Self::DevBuildIdentity,
        Self::ReceiptSetInvalid,
        Self::PartRowsDropped,
        Self::ReceiptNotOfRecord,
        Self::ReducedNotRecordable,
        Self::UnmatchedSeed,
        Self::OrphanControl,
        Self::RuleWithoutGate,
        Self::Removed,
        Self::Reused,
        Self::Renumbered,
        Self::OutOfOrder,
        Self::Gap,
        Self::Untyped,
        Self::ForeignTest,
        Self::NoOutput,
        Self::SelfClosed,
        Self::SharedReason,
        Self::SharedOutput,
        Self::Burst,
        Self::ExportFormatUnreadable,
        Self::StandInSuspected,
        Self::UnboundDependency,
        Self::ViewsDiffer,
        Self::ClaimEvidenceMismatch,
        Self::NoPotencyRecord,
        Self::NotPotent,
        Self::OriginLabelMismatch,
        Self::OriginNotAdmissible,
        Self::KaSecondFile,
        Self::BoundaryOnly,
        Self::RelationWithoutControl,
        Self::ControlWithoutRelation,
        Self::MutationSurvived,
        Self::MutationStale,
        Self::DueUnbound,
        Self::UnexpectedOwner,
        Self::UnallocatedNumber,
        Self::MissingNumber,
        Self::ProvisionalTagPastDue,
        Self::CxCountMismatch,
        Self::SameAsInvalid,
        Self::CaseSupplierInvalid,
        Self::FactWithoutRerun,
        Self::PlantMissing,
        Self::RerunDisagreesWithPilot,
        Self::PlantChanged,
        Self::TargetAsMeasurement,
        Self::ClaimNotOneOfSeven,
        Self::NoClaimOnNonReality,
        Self::BlockedWithoutQuestion,
        Self::KilledWithoutDecision,
        Self::DuplicateId,
        Self::ReusedId,
        Self::Missing,
        Self::Unregistered,
        Self::Void,
        Self::Registered,
        Self::Running,
        Self::FalsifierHolds,
        Self::Inconclusive,
        Self::KillGateToRegister,
        Self::MoonshotCap,
        Self::PlanTimeDiffers,
        Self::PlanTimeNotRun,
        Self::PilotIdForm,
        Self::PilotPartMissing,
        Self::PilotCannotFail,
        Self::ResultProtocolMismatch,
        Self::ResultBeforeRegistration,
        Self::PilotReceiptUncommitted,
        Self::FallbackTierNotLower,
        Self::FallbackAlsoUnknown,
        Self::TierSWithoutRequiredBy,
        Self::PlanTimeRecordUnknown,
        Self::RitualRunRejected,
        Self::ControlMatrixMissing,
        Self::ControlMatrixInvalid,
        Self::MilestoneMismatch,
        Self::SeedMismatch,
    ];

    /// The 71 Delivery harness reasons registered by `N41-REF` (70 table rows + Round-4 Note 2).
    pub const DELIVERY: &'static [Self] = &[
        Self::RiskSeriesBroken,
        Self::RiskHopeMitigation,
        Self::RiskBareUpstream,
        Self::RiskDanglingRef,
        Self::RiskFieldInvalid,
        Self::RiskWithoutPlant,
        Self::RiskNoReading,
        Self::RiskFiredNoOutcome,
        Self::PlantDeclaredPastDue,
        Self::PlantMissed,
        Self::PlantStale,
        Self::PlantUnexpected,
        Self::PlantNotRun,
        Self::PlantStubDetector,
        Self::PremortemWarningUnanswered,
        Self::OpenRuleBroken,
        Self::OpenDefaultAddsClaim,
        Self::OpenClosedWithoutRecord,
        Self::OpenIdReused,
        Self::OpenNoDecisionBead,
        Self::OpenDecidedBySilence,
        Self::OpenDefaultBlocksExit,
        Self::TrackerCycle,
        Self::TrackerUnresolvedKey,
        Self::TrackerOrphan,
        Self::TrackerExitChainBroken,
        Self::TrackerGateUncarried,
        Self::TrackerPartWithoutBead,
        Self::TrackerNoTestPlan,
        Self::TrackerNoNegativeControl,
        Self::TrackerLabelMissing,
        Self::TrackerFrontierWithoutPilot,
        Self::TrackerLaterMilestoneDep,
        Self::TrackerSeeSection,
        Self::TrackerExitWaitsOnUpstream,
        Self::FallbackWithoutAdr,
        Self::SupersededWithoutAdr,
        Self::DependentNotReread,
        Self::NotReadyNoPilot,
        Self::NotReadyNoApproval,
        Self::SplitRuleBroken,
        Self::ExitReviewImplements,
        Self::StatusFromBeadStates,
        Self::PartialClausesUnstated,
        Self::ImplementedWhileGateOpen,
        Self::UnresolvedClaim,
        Self::WithdrawnWithoutDecision,
        Self::RecordedCloseInvalid,
        Self::WpCheckNotRun,
        Self::UpstreamPassNotLanded,
        Self::SessionRecordInvalid,
        Self::SessionSilentRetry,
        Self::SessionSiblingChanged,
        Self::DoneClauseInvalid,
        Self::ReleaseRule1,
        Self::ReleaseRule2,
        Self::ReleaseRule3,
        Self::ReleaseRule4,
        Self::ReleaseRule5,
        Self::ReleaseRule6,
        Self::ReleaseRule7,
        Self::ReleaseRule8,
        Self::ReleaseRule9,
        Self::ReleaseVisibility,
        Self::RubricNotOffered,
        Self::RubricUnmet,
        Self::RubricForbiddenStatement,
        Self::RubricWithdrawalOmitted,
        Self::ReleaseEvidenceKind,
        Self::ReleaseDisposition,
        Self::MoonshotTransitionRefused,
    ];

    /// The 10 Gauntlet harness reasons explicitly reused (not redefined) by `N41-REF` tools
    /// (plus `MoonshotCap` shared with `N41-09`).
    pub const DELIVERY_REUSED: &'static [Self] = &[
        Self::SelfCertified,
        Self::Untyped,
        Self::ForeignTest,
        Self::NoOutput,
        Self::SelfClosed,
        Self::SharedReason,
        Self::SharedOutput,
        Self::Burst,
        Self::ViewsDiffer,
        Self::SuspectUndisposed,
    ];

    /// All 181 registered Gauntlet (110) + Delivery (71) harness reasons in canonical registry order.
    pub const ALL: &'static [Self] = &[
        Self::NoControl,
        Self::DanglingControl,
        Self::OneWayLink,
        Self::UncaughtControl,
        Self::NoGate,
        Self::UnknownGate,
        Self::KindNotClosed,
        Self::DefectOrExpectEmpty,
        Self::FeatureMissing,
        Self::FixtureMissing,
        Self::UnknownSeedForm,
        Self::BoundaryNotControl,
        Self::CannotFail,
        Self::PermanentControlRemoved,
        Self::Missed,
        Self::CaughtUnexpected,
        Self::Stale,
        Self::NotYetDue,
        Self::NotEligible,
        Self::SuspectUndisposed,
        Self::ReceiptHashMismatch,
        Self::ReceiptDirtyTree,
        Self::ReceiptCommitUnknown,
        Self::GateLineNotEligible,
        Self::PassWithoutControl,
        Self::ControlMissingFromReceipt,
        Self::ControlNotCaught,
        Self::SelfCertified,
        Self::EvidenceUnresolved,
        Self::ReceiptStackDev,
        Self::DevBuildIdentity,
        Self::ReceiptSetInvalid,
        Self::PartRowsDropped,
        Self::ReceiptNotOfRecord,
        Self::ReducedNotRecordable,
        Self::UnmatchedSeed,
        Self::OrphanControl,
        Self::RuleWithoutGate,
        Self::Removed,
        Self::Reused,
        Self::Renumbered,
        Self::OutOfOrder,
        Self::Gap,
        Self::Untyped,
        Self::ForeignTest,
        Self::NoOutput,
        Self::SelfClosed,
        Self::SharedReason,
        Self::SharedOutput,
        Self::Burst,
        Self::ExportFormatUnreadable,
        Self::StandInSuspected,
        Self::UnboundDependency,
        Self::ViewsDiffer,
        Self::ClaimEvidenceMismatch,
        Self::NoPotencyRecord,
        Self::NotPotent,
        Self::OriginLabelMismatch,
        Self::OriginNotAdmissible,
        Self::KaSecondFile,
        Self::BoundaryOnly,
        Self::RelationWithoutControl,
        Self::ControlWithoutRelation,
        Self::MutationSurvived,
        Self::MutationStale,
        Self::DueUnbound,
        Self::UnexpectedOwner,
        Self::UnallocatedNumber,
        Self::MissingNumber,
        Self::ProvisionalTagPastDue,
        Self::CxCountMismatch,
        Self::SameAsInvalid,
        Self::CaseSupplierInvalid,
        Self::FactWithoutRerun,
        Self::PlantMissing,
        Self::RerunDisagreesWithPilot,
        Self::PlantChanged,
        Self::TargetAsMeasurement,
        Self::ClaimNotOneOfSeven,
        Self::NoClaimOnNonReality,
        Self::BlockedWithoutQuestion,
        Self::KilledWithoutDecision,
        Self::DuplicateId,
        Self::ReusedId,
        Self::Missing,
        Self::Unregistered,
        Self::Void,
        Self::Registered,
        Self::Running,
        Self::FalsifierHolds,
        Self::Inconclusive,
        Self::KillGateToRegister,
        Self::MoonshotCap,
        Self::PlanTimeDiffers,
        Self::PlanTimeNotRun,
        Self::PilotIdForm,
        Self::PilotPartMissing,
        Self::PilotCannotFail,
        Self::ResultProtocolMismatch,
        Self::ResultBeforeRegistration,
        Self::PilotReceiptUncommitted,
        Self::FallbackTierNotLower,
        Self::FallbackAlsoUnknown,
        Self::TierSWithoutRequiredBy,
        Self::PlanTimeRecordUnknown,
        Self::RitualRunRejected,
        Self::ControlMatrixMissing,
        Self::ControlMatrixInvalid,
        Self::MilestoneMismatch,
        Self::SeedMismatch,
        Self::RiskSeriesBroken,
        Self::RiskHopeMitigation,
        Self::RiskBareUpstream,
        Self::RiskDanglingRef,
        Self::RiskFieldInvalid,
        Self::RiskWithoutPlant,
        Self::RiskNoReading,
        Self::RiskFiredNoOutcome,
        Self::PlantDeclaredPastDue,
        Self::PlantMissed,
        Self::PlantStale,
        Self::PlantUnexpected,
        Self::PlantNotRun,
        Self::PlantStubDetector,
        Self::PremortemWarningUnanswered,
        Self::OpenRuleBroken,
        Self::OpenDefaultAddsClaim,
        Self::OpenClosedWithoutRecord,
        Self::OpenIdReused,
        Self::OpenNoDecisionBead,
        Self::OpenDecidedBySilence,
        Self::OpenDefaultBlocksExit,
        Self::TrackerCycle,
        Self::TrackerUnresolvedKey,
        Self::TrackerOrphan,
        Self::TrackerExitChainBroken,
        Self::TrackerGateUncarried,
        Self::TrackerPartWithoutBead,
        Self::TrackerNoTestPlan,
        Self::TrackerNoNegativeControl,
        Self::TrackerLabelMissing,
        Self::TrackerFrontierWithoutPilot,
        Self::TrackerLaterMilestoneDep,
        Self::TrackerSeeSection,
        Self::TrackerExitWaitsOnUpstream,
        Self::FallbackWithoutAdr,
        Self::SupersededWithoutAdr,
        Self::DependentNotReread,
        Self::NotReadyNoPilot,
        Self::NotReadyNoApproval,
        Self::SplitRuleBroken,
        Self::ExitReviewImplements,
        Self::StatusFromBeadStates,
        Self::PartialClausesUnstated,
        Self::ImplementedWhileGateOpen,
        Self::UnresolvedClaim,
        Self::WithdrawnWithoutDecision,
        Self::RecordedCloseInvalid,
        Self::WpCheckNotRun,
        Self::UpstreamPassNotLanded,
        Self::SessionRecordInvalid,
        Self::SessionSilentRetry,
        Self::SessionSiblingChanged,
        Self::DoneClauseInvalid,
        Self::ReleaseRule1,
        Self::ReleaseRule2,
        Self::ReleaseRule3,
        Self::ReleaseRule4,
        Self::ReleaseRule5,
        Self::ReleaseRule6,
        Self::ReleaseRule7,
        Self::ReleaseRule8,
        Self::ReleaseRule9,
        Self::ReleaseVisibility,
        Self::RubricNotOffered,
        Self::RubricUnmet,
        Self::RubricForbiddenStatement,
        Self::RubricWithdrawalOmitted,
        Self::ReleaseEvidenceKind,
        Self::ReleaseDisposition,
        Self::MoonshotTransitionRefused,
    ];

    /// Canonical kebab-case wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoControl => "no-control",
            Self::DanglingControl => "dangling-control",
            Self::OneWayLink => "one-way-link",
            Self::UncaughtControl => "uncaught-control",
            Self::NoGate => "no-gate",
            Self::UnknownGate => "unknown-gate",
            Self::KindNotClosed => "kind-not-closed",
            Self::DefectOrExpectEmpty => "defect-or-expect-empty",
            Self::FeatureMissing => "feature-missing",
            Self::FixtureMissing => "fixture-missing",
            Self::UnknownSeedForm => "unknown-seed-form",
            Self::BoundaryNotControl => "boundary-not-control",
            Self::CannotFail => "cannot-fail",
            Self::PermanentControlRemoved => "permanent-control-removed",
            Self::Missed => "missed",
            Self::CaughtUnexpected => "caught-unexpected",
            Self::Stale => "stale",
            Self::NotYetDue => "not-yet-due",
            Self::NotEligible => "not-eligible",
            Self::SuspectUndisposed => "suspect-undisposed",
            Self::ReceiptHashMismatch => "receipt-hash-mismatch",
            Self::ReceiptDirtyTree => "receipt-dirty-tree",
            Self::ReceiptCommitUnknown => "receipt-commit-unknown",
            Self::GateLineNotEligible => "gate-line-not-eligible",
            Self::PassWithoutControl => "pass-without-control",
            Self::ControlMissingFromReceipt => "control-missing-from-receipt",
            Self::ControlNotCaught => "control-not-caught",
            Self::SelfCertified => "self-certified",
            Self::EvidenceUnresolved => "evidence-unresolved",
            Self::ReceiptStackDev => "receipt-stack-dev",
            Self::DevBuildIdentity => "dev-build-identity",
            Self::ReceiptSetInvalid => "receipt-set-invalid",
            Self::PartRowsDropped => "part-rows-dropped",
            Self::ReceiptNotOfRecord => "receipt-not-of-record",
            Self::ReducedNotRecordable => "reduced-not-recordable",
            Self::UnmatchedSeed => "unmatched-seed",
            Self::OrphanControl => "orphan-control",
            Self::RuleWithoutGate => "rule-without-gate",
            Self::Removed => "removed",
            Self::Reused => "reused",
            Self::Renumbered => "renumbered",
            Self::OutOfOrder => "out-of-order",
            Self::Gap => "gap",
            Self::Untyped => "untyped",
            Self::ForeignTest => "foreign-test",
            Self::NoOutput => "no-output",
            Self::SelfClosed => "self-closed",
            Self::SharedReason => "shared-reason",
            Self::SharedOutput => "shared-output",
            Self::Burst => "burst",
            Self::ExportFormatUnreadable => "export-format-unreadable",
            Self::StandInSuspected => "stand-in-suspected",
            Self::UnboundDependency => "unbound-dependency",
            Self::ViewsDiffer => "views-differ",
            Self::ClaimEvidenceMismatch => "claim-evidence-mismatch",
            Self::NoPotencyRecord => "no-potency-record",
            Self::NotPotent => "not-potent",
            Self::OriginLabelMismatch => "origin-label-mismatch",
            Self::OriginNotAdmissible => "origin-not-admissible",
            Self::KaSecondFile => "ka-second-file",
            Self::BoundaryOnly => "boundary-only",
            Self::RelationWithoutControl => "relation-without-control",
            Self::ControlWithoutRelation => "control-without-relation",
            Self::MutationSurvived => "mutation-survived",
            Self::MutationStale => "mutation-stale",
            Self::DueUnbound => "due-unbound",
            Self::UnexpectedOwner => "unexpected-owner",
            Self::UnallocatedNumber => "unallocated-number",
            Self::MissingNumber => "missing-number",
            Self::ProvisionalTagPastDue => "provisional-tag-past-due",
            Self::CxCountMismatch => "cx-count-mismatch",
            Self::SameAsInvalid => "same-as-invalid",
            Self::CaseSupplierInvalid => "case-supplier-invalid",
            Self::FactWithoutRerun => "fact-without-rerun",
            Self::PlantMissing => "plant-missing",
            Self::RerunDisagreesWithPilot => "rerun-disagrees-with-pilot",
            Self::PlantChanged => "plant-changed",
            Self::TargetAsMeasurement => "target-as-measurement",
            Self::ClaimNotOneOfSeven => "claim-not-one-of-seven",
            Self::NoClaimOnNonReality => "no-claim-on-non-reality",
            Self::BlockedWithoutQuestion => "blocked-without-question",
            Self::KilledWithoutDecision => "killed-without-decision",
            Self::DuplicateId => "duplicate-id",
            Self::ReusedId => "reused-id",
            Self::Missing => "missing",
            Self::Unregistered => "unregistered",
            Self::Void => "void",
            Self::Registered => "registered",
            Self::Running => "running",
            Self::FalsifierHolds => "falsifier-holds",
            Self::Inconclusive => "inconclusive",
            Self::KillGateToRegister => "kill-gate-to-register",
            Self::MoonshotCap => "moonshot-cap",
            Self::PlanTimeDiffers => "plan-time-differs",
            Self::PlanTimeNotRun => "plan-time-not-run",
            Self::PilotIdForm => "pilot-id-form",
            Self::PilotPartMissing => "pilot-part-missing",
            Self::PilotCannotFail => "pilot-cannot-fail",
            Self::ResultProtocolMismatch => "result-protocol-mismatch",
            Self::ResultBeforeRegistration => "result-before-registration",
            Self::PilotReceiptUncommitted => "pilot-receipt-uncommitted",
            Self::FallbackTierNotLower => "fallback-tier-not-lower",
            Self::FallbackAlsoUnknown => "fallback-also-unknown",
            Self::TierSWithoutRequiredBy => "tier-s-without-required-by",
            Self::PlanTimeRecordUnknown => "plan-time-record-unknown",
            Self::RitualRunRejected => "ritual-run-rejected",
            Self::ControlMatrixMissing => "control-matrix-missing",
            Self::ControlMatrixInvalid => "control-matrix-invalid",
            Self::MilestoneMismatch => "milestone-mismatch",
            Self::SeedMismatch => "seed-mismatch",
            Self::RiskSeriesBroken => "risk-series-broken",
            Self::RiskHopeMitigation => "risk-hope-mitigation",
            Self::RiskBareUpstream => "risk-bare-upstream",
            Self::RiskDanglingRef => "risk-dangling-ref",
            Self::RiskFieldInvalid => "risk-field-invalid",
            Self::RiskWithoutPlant => "risk-without-plant",
            Self::RiskNoReading => "risk-no-reading",
            Self::RiskFiredNoOutcome => "risk-fired-no-outcome",
            Self::PlantDeclaredPastDue => "plant-declared-past-due",
            Self::PlantMissed => "plant-missed",
            Self::PlantStale => "plant-stale",
            Self::PlantUnexpected => "plant-unexpected",
            Self::PlantNotRun => "plant-not-run",
            Self::PlantStubDetector => "plant-stub-detector",
            Self::PremortemWarningUnanswered => "premortem-warning-unanswered",
            Self::OpenRuleBroken => "open-rule-broken",
            Self::OpenDefaultAddsClaim => "open-default-adds-claim",
            Self::OpenClosedWithoutRecord => "open-closed-without-record",
            Self::OpenIdReused => "open-id-reused",
            Self::OpenNoDecisionBead => "open-no-decision-bead",
            Self::OpenDecidedBySilence => "open-decided-by-silence",
            Self::OpenDefaultBlocksExit => "open-default-blocks-exit",
            Self::TrackerCycle => "tracker-cycle",
            Self::TrackerUnresolvedKey => "tracker-unresolved-key",
            Self::TrackerOrphan => "tracker-orphan",
            Self::TrackerExitChainBroken => "tracker-exit-chain-broken",
            Self::TrackerGateUncarried => "tracker-gate-uncarried",
            Self::TrackerPartWithoutBead => "tracker-part-without-bead",
            Self::TrackerNoTestPlan => "tracker-no-test-plan",
            Self::TrackerNoNegativeControl => "tracker-no-negative-control",
            Self::TrackerLabelMissing => "tracker-label-missing",
            Self::TrackerFrontierWithoutPilot => "tracker-frontier-without-pilot",
            Self::TrackerLaterMilestoneDep => "tracker-later-milestone-dep",
            Self::TrackerSeeSection => "tracker-see-section",
            Self::TrackerExitWaitsOnUpstream => "tracker-exit-waits-on-upstream",
            Self::FallbackWithoutAdr => "fallback-without-adr",
            Self::SupersededWithoutAdr => "superseded-without-adr",
            Self::DependentNotReread => "dependent-not-reread",
            Self::NotReadyNoPilot => "not-ready-no-pilot",
            Self::NotReadyNoApproval => "not-ready-no-approval",
            Self::SplitRuleBroken => "split-rule-broken",
            Self::ExitReviewImplements => "exit-review-implements",
            Self::StatusFromBeadStates => "status-from-bead-states",
            Self::PartialClausesUnstated => "partial-clauses-unstated",
            Self::ImplementedWhileGateOpen => "implemented-while-gate-open",
            Self::UnresolvedClaim => "unresolved-claim",
            Self::WithdrawnWithoutDecision => "withdrawn-without-decision",
            Self::RecordedCloseInvalid => "recorded-close-invalid",
            Self::WpCheckNotRun => "wp-check-not-run",
            Self::UpstreamPassNotLanded => "upstream-pass-not-landed",
            Self::SessionRecordInvalid => "session-record-invalid",
            Self::SessionSilentRetry => "session-silent-retry",
            Self::SessionSiblingChanged => "session-sibling-changed",
            Self::DoneClauseInvalid => "done-clause-invalid",
            Self::ReleaseRule1 => "release-rule-1",
            Self::ReleaseRule2 => "release-rule-2",
            Self::ReleaseRule3 => "release-rule-3",
            Self::ReleaseRule4 => "release-rule-4",
            Self::ReleaseRule5 => "release-rule-5",
            Self::ReleaseRule6 => "release-rule-6",
            Self::ReleaseRule7 => "release-rule-7",
            Self::ReleaseRule8 => "release-rule-8",
            Self::ReleaseRule9 => "release-rule-9",
            Self::ReleaseVisibility => "release-visibility",
            Self::RubricNotOffered => "rubric-not-offered",
            Self::RubricUnmet => "rubric-unmet",
            Self::RubricForbiddenStatement => "rubric-forbidden-statement",
            Self::RubricWithdrawalOmitted => "rubric-withdrawal-omitted",
            Self::ReleaseEvidenceKind => "release-evidence-kind",
            Self::ReleaseDisposition => "release-disposition",
            Self::MoonshotTransitionRefused => "moonshot-transition-refused",
        }
    }

    /// Parse a canonical kebab-case reason string into [`HarnessReason`].
    #[must_use]
    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|r| r.as_str() == id)
    }

    /// Format the first line of a Gauntlet tool failure: `reason=<id> <detail>`.
    #[must_use]
    pub fn format_failure_line(self, detail: &str) -> String {
        if detail.is_empty() {
            format!("reason={}", self.as_str())
        } else {
            format!("reason={} {detail}", self.as_str())
        }
    }
}

impl fmt::Display for HarnessReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One parsed `[[reason]]` row from `crates/frob-conformance/registry/reasons.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReasonRecord {
    pub id: String,
    pub tool: Vec<String>,
    pub meaning: String,
    pub repairs: Vec<String>,
    pub exit: u8,
    pub alt_exits: Vec<u8>,
    pub kind: ReasonKind,
    pub dispositions: Vec<String>,
}

impl ReasonRecord {
    /// Returns `true` if `self.tool` contains `name` (case-sensitive exact match).
    #[must_use]
    pub fn has_tool(&self, name: &str) -> bool {
        self.tool.iter().any(|t| t == name)
    }

    /// Returns `true` if `exit` is the primary `exit` or listed in `alt_exits`.
    #[must_use]
    pub fn allows_exit(&self, exit: u8) -> bool {
        self.exit == exit || self.alt_exits.contains(&exit)
    }
}

/// Errors produced when loading or validating `registry/reasons.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReasonRegistryError {
    Io {
        file: String,
        detail: String,
    },
    Toml {
        file: String,
        err: TomlError,
    },
    InvalidSchema {
        file: String,
        observed: String,
    },
    InvalidField {
        file: String,
        row: String,
        detail: String,
    },
    DuplicateId {
        file: String,
        id: String,
    },
    RetiredId {
        file: String,
        id: String,
    },
    MissingFromRegistry {
        missing: Vec<String>,
    },
    UnknownInEnum {
        unknown: Vec<String>,
    },
}

impl fmt::Display for ReasonRegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { file, detail } => write!(f, "{file}: {detail}"),
            Self::Toml { file, err } => write!(f, "{file}: {err}"),
            Self::InvalidSchema { file, observed } => {
                write!(
                    f,
                    "{file}: invalid schema `{observed}` (expected `{REASONS_SCHEMA}`)"
                )
            }
            Self::InvalidField { file, row, detail } => {
                write!(f, "{file}: row `{row}`: {detail}")
            }
            Self::DuplicateId { file, id } => {
                write!(
                    f,
                    "reason=reused {file}: duplicate harness reason id `{id}`"
                )
            }
            Self::RetiredId { file, id } => {
                write!(
                    f,
                    "reason=reused {file}: retired harness reason id `{id}` may never be reused"
                )
            }
            Self::MissingFromRegistry { missing } => {
                write!(
                    f,
                    "reason=removed missing registered harness reason(s) in reasons.toml: {}",
                    missing.join(", ")
                )
            }
            Self::UnknownInEnum { unknown } => {
                write!(
                    f,
                    "reason=out-of-order reasons.toml declares id(s) absent from HarnessReason enum: {}",
                    unknown.join(", ")
                )
            }
        }
    }
}

impl std::error::Error for ReasonRegistryError {}

/// Loaded Gauntlet harness reason registry (`frob.gauntlet.reasons/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReasonRegistry {
    schema: String,
    records: Vec<ReasonRecord>,
    by_id: BTreeMap<String, usize>,
}

impl ReasonRegistry {
    /// Load from the compile-time embedded `crates/frob-conformance/registry/reasons.toml`.
    pub fn load_embedded() -> Result<Self, ReasonRegistryError> {
        Self::from_bytes(EMBEDDED_REASONS_TOML.as_bytes(), REASONS_PATH)
    }

    /// Load from `<root>/crates/frob-conformance/registry/reasons.toml`.
    pub fn load_from_root(root: &Path) -> Result<Self, ReasonRegistryError> {
        let path = root.join(REASONS_PATH);
        let bytes = fs::read(&path).map_err(|e| ReasonRegistryError::Io {
            file: path.display().to_string(),
            detail: e.to_string(),
        })?;
        Self::from_bytes(&bytes, REASONS_PATH)
    }

    /// Parse `reasons.toml` strictly via `frob_core::registry::toml`.
    pub fn from_bytes(bytes: &[u8], file: &str) -> Result<Self, ReasonRegistryError> {
        let root = toml::parse(bytes).map_err(|err| ReasonRegistryError::Toml {
            file: file.to_owned(),
            err,
        })?;
        let mut top = Fields::new(root, "reasons.toml");
        let schema = top
            .require_str("schema")
            .map_err(|err| ReasonRegistryError::Toml {
                file: file.to_owned(),
                err,
            })?;
        if schema != REASONS_SCHEMA {
            return Err(top.fail(ReasonRegistryError::InvalidSchema {
                file: file.to_owned(),
                observed: schema,
            }));
        }
        let items = top
            .opt_array("reason")
            .map_err(|err| ReasonRegistryError::Toml {
                file: file.to_owned(),
                err,
            })?
            .unwrap_or_default();
        top.finish().map_err(|err| ReasonRegistryError::Toml {
            file: file.to_owned(),
            err,
        })?;

        let mut records = Vec::with_capacity(items.len());
        let mut by_id = BTreeMap::new();
        for (idx, sp) in items.into_iter().enumerate() {
            let Value::Table(tbl) = sp.value else {
                return Err(ReasonRegistryError::InvalidField {
                    file: file.to_owned(),
                    row: format!("reason[{idx}]"),
                    detail: format!("expected table, found {}", sp.value.type_name()),
                });
            };
            let rec = parse_reason_row(tbl, file, idx)?;
            if RETIRED_HARNESS_REASONS.contains(&rec.id.as_str()) {
                return Err(ReasonRegistryError::RetiredId {
                    file: file.to_owned(),
                    id: rec.id,
                });
            }
            if by_id.contains_key(&rec.id) {
                return Err(ReasonRegistryError::DuplicateId {
                    file: file.to_owned(),
                    id: rec.id,
                });
            }
            by_id.insert(rec.id.clone(), records.len());
            records.push(rec);
        }

        Ok(Self {
            schema,
            records,
            by_id,
        })
    }

    /// Verify exact 1-to-1 bijection between [`HarnessReason::ALL`] and `self.records`.
    pub fn validate_against_enum(&self) -> Result<(), ReasonRegistryError> {
        let mut missing = Vec::new();
        for &variant in HarnessReason::ALL {
            if !self.by_id.contains_key(variant.as_str()) {
                missing.push(variant.as_str().to_owned());
            }
        }
        if !missing.is_empty() {
            return Err(ReasonRegistryError::MissingFromRegistry { missing });
        }

        let mut unknown = Vec::new();
        for rec in &self.records {
            if HarnessReason::parse(&rec.id).is_none() {
                unknown.push(rec.id.clone());
            }
        }
        if !unknown.is_empty() {
            return Err(ReasonRegistryError::UnknownInEnum { unknown });
        }

        Ok(())
    }

    #[must_use]
    pub fn schema(&self) -> &str {
        &self.schema
    }

    #[must_use]
    pub fn records(&self) -> &[ReasonRecord] {
        &self.records
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&ReasonRecord> {
        self.by_id.get(id).map(|&idx| &self.records[idx])
    }

    #[must_use]
    pub fn contains(&self, id: &str) -> bool {
        self.by_id.contains_key(id)
    }

    #[must_use]
    pub fn count_by_exit(&self) -> BTreeMap<u8, usize> {
        let mut counts = BTreeMap::new();
        for rec in &self.records {
            *counts.entry(rec.exit).or_insert(0) += 1;
        }
        counts
    }

    #[must_use]
    pub fn count_by_tool(&self) -> BTreeMap<String, usize> {
        let mut counts = BTreeMap::new();
        for rec in &self.records {
            for t in &rec.tool {
                *counts.entry(t.clone()).or_insert(0) += 1;
            }
        }
        counts
    }
}

fn is_valid_reason_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    !bytes.is_empty()
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        && !id.ends_with('-')
        && !id.contains("--")
}

fn parse_string_array(
    file: &str,
    row: &str,
    key: &str,
    items: Vec<Spanned<Value>>,
) -> Result<Vec<String>, ReasonRegistryError> {
    let mut out = Vec::with_capacity(items.len());
    for sp in items {
        match sp.value {
            Value::Str(s) => {
                if s.trim().is_empty() {
                    return Err(ReasonRegistryError::InvalidField {
                        file: file.to_owned(),
                        row: row.to_owned(),
                        detail: format!("`{key}` contains an empty string"),
                    });
                }
                out.push(s);
            }
            other => {
                return Err(ReasonRegistryError::InvalidField {
                    file: file.to_owned(),
                    row: row.to_owned(),
                    detail: format!(
                        "`{key}` expected string element, found {}",
                        other.type_name()
                    ),
                });
            }
        }
    }
    Ok(out)
}

fn parse_exit_u8(file: &str, row: &str, key: &str, raw: i64) -> Result<u8, ReasonRegistryError> {
    if raw == 1 {
        return Err(ReasonRegistryError::InvalidField {
            file: file.to_owned(),
            row: row.to_owned(),
            detail: format!("`{key}` must never be 1 (exit 1 is reserved for unhandled failures)"),
        });
    }
    let val = u8::try_from(raw)
        .ok()
        .filter(|v| VALID_HARNESS_EXITS.contains(v));
    val.ok_or_else(|| ReasonRegistryError::InvalidField {
        file: file.to_owned(),
        row: row.to_owned(),
        detail: format!("`{key}` value `{raw}` outside admitted harness exits {{0, 3, 101}}"),
    })
}

fn parse_reason_row(
    tbl: Table,
    file: &str,
    idx: usize,
) -> Result<ReasonRecord, ReasonRegistryError> {
    let row_hint = tbl
        .get("id")
        .and_then(Value::as_str)
        .map_or_else(|| format!("reason[{idx}]"), str::to_owned);
    let mut f = Fields::new(tbl, format!("reason[{row_hint}]"));
    let toml_err = |err: TomlError| ReasonRegistryError::Toml {
        file: file.to_owned(),
        err,
    };

    let id = f.require_str("id").map_err(toml_err)?;
    if !is_valid_reason_id(&id) {
        return Err(f.fail(ReasonRegistryError::InvalidField {
            file: file.to_owned(),
            row: id.clone(),
            detail: format!("invalid kebab-case harness reason id `{id}`"),
        }));
    }

    let tool_arr = f.require_array("tool").map_err(toml_err)?;
    let tool = parse_string_array(file, &id, "tool", tool_arr).map_err(|e| f.fail(e))?;
    if tool.is_empty() {
        return Err(f.fail(ReasonRegistryError::InvalidField {
            file: file.to_owned(),
            row: id,
            detail: "`tool` must list at least one emitting tool".to_owned(),
        }));
    }

    let meaning = f.require_str("meaning").map_err(toml_err)?;
    if meaning.trim().is_empty() {
        return Err(f.fail(ReasonRegistryError::InvalidField {
            file: file.to_owned(),
            row: id,
            detail: "`meaning` must be non-empty".to_owned(),
        }));
    }

    let repairs_arr = f.require_array("repairs").map_err(toml_err)?;
    let repairs = parse_string_array(file, &id, "repairs", repairs_arr).map_err(|e| f.fail(e))?;
    if repairs.is_empty() {
        return Err(f.fail(ReasonRegistryError::InvalidField {
            file: file.to_owned(),
            row: id,
            detail: "`repairs` must list at least one ranked repair".to_owned(),
        }));
    }

    let exit_raw = f.require_int("exit").map_err(toml_err)?;
    let exit = parse_exit_u8(file, &id, "exit", exit_raw).map_err(|e| f.fail(e))?;

    let alt_exits = match f.opt_array("alt_exits").map_err(toml_err)? {
        None => Vec::new(),
        Some(arr) => {
            let mut parsed = Vec::with_capacity(arr.len());
            for sp in arr {
                match sp.value {
                    Value::Int(n) => {
                        parsed
                            .push(parse_exit_u8(file, &id, "alt_exits", n).map_err(|e| f.fail(e))?);
                    }
                    other => {
                        return Err(f.fail(ReasonRegistryError::InvalidField {
                            file: file.to_owned(),
                            row: id,
                            detail: format!(
                                "`alt_exits` expected integer, found {}",
                                other.type_name()
                            ),
                        }));
                    }
                }
            }
            parsed
        }
    };

    let kind = match f.opt_str("kind").map_err(toml_err)? {
        None => ReasonKind::Refusal,
        Some(raw) => ReasonKind::parse(&raw).ok_or_else(|| {
            f.fail(ReasonRegistryError::InvalidField {
                file: file.to_owned(),
                row: id.clone(),
                detail: format!("unknown `kind` `{raw}`"),
            })
        })?,
    };

    let dispositions = match f.opt_array("dispositions").map_err(toml_err)? {
        None => Vec::new(),
        Some(arr) => parse_string_array(file, &id, "dispositions", arr).map_err(|e| f.fail(e))?,
    };

    f.finish().map_err(toml_err)?;

    Ok(ReasonRecord {
        id,
        tool,
        meaning,
        repairs,
        exit,
        alt_exits,
        kind,
        dispositions,
    })
}

// ============================================================================
// Existing public `FROB-REF-nnn` codes relied on by Gauntlet rules (N38-REF)
// ============================================================================

/// One public `FROB-REF-nnn` refusal code defined by an owning chapter that the
/// Gauntlet's rules rely on (N38-REF table; `frob-conformance` owns none of them).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublicCodeRef {
    pub code: &'static str,
    pub number: u16,
    pub meaning: &'static str,
    pub invoked_in: &'static str,
    pub expected_exit: u8,
    pub capability_exception: bool,
}

/// The 24 existing public refusal codes relied on by Chapter 38 / Gauntlet rules.
pub const GAUNTLET_PUBLIC_CODES: &[PublicCodeRef] = &[
    PublicCodeRef {
        code: "FROB-REF-104",
        number: 104,
        meaning: "Inertia not physically consistent (smallest eigenvalue reported)",
        invoked_in: "Certifier self-test of physical consistency",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-532",
        number: 532,
        meaning: "A fixed-n study has no pre-analysis, or names a verdict it cannot reach",
        invoked_in: "Certifier self-test of the pre-analysis; the planted tie at n = 64",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-537",
        number: 537,
        meaning: "A rung used without a rank-agreement record",
        invoked_in: "Calibration sets and the rank-agreement self-test",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-544",
        number: 544,
        meaning: "A training gate record without its negative controls",
        invoked_in: "Behaviour, not plumbing",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-546",
        number: 546,
        meaning: "Calibration from survivors",
        invoked_in: "Calibration sets and the rank-agreement self-test",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-548",
        number: 548,
        meaning: "Pooling across two model identities",
        invoked_in: "Calibration sets and the rank-agreement self-test",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-560",
        number: 560,
        meaning: "A bound offered episodes not drawn nominally",
        invoked_in: "Reading the hard-world set",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-567",
        number: 567,
        meaning: "A hard or search-selected world offered as a confirmation sample",
        invoked_in: "Reading the hard-world set",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-569",
        number: 569,
        meaning: "Splitting requested where no randomness enters after the fork",
        invoked_in: "Rare-event self-test control",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-814",
        number: 814,
        meaning: "Pooling across cells, across model identities, or of synthetic with real data",
        invoked_in: "The `synthetic` label; the Reality lane",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-815",
        number: 815,
        meaning: "Closing a bead without a resolving log line from another session",
        invoked_in: "Typed close reasons; no self-certification",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-816",
        number: 816,
        meaning: "An artifact whose authorization flags are missing or not `false`",
        invoked_in: "`sim_to_real_certified` has no setter",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-819",
        number: 819,
        meaning: "A result cited or presented above its claim product",
        invoked_in: "Label propagation; the claim-product self-test",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-823",
        number: 823,
        meaning: "Unknown proof kind",
        invoked_in: "The certificate mutation corpus",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-825",
        number: 825,
        meaning: "A result of class D4 offered as evidence",
        invoked_in: "The determinism-classifier self-test",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-826",
        number: 826,
        meaning: "Quantifier prefix mismatch",
        invoked_in: "The certificate mutation corpus",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-829",
        number: 829,
        meaning: "Missing side condition",
        invoked_in: "The certificate mutation corpus",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-833",
        number: 833,
        meaning: "An artifact whose authorization flags are missing or not `false` (downstream form)",
        invoked_in: "`sim_to_real_certified` has no setter",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-834",
        number: 834,
        meaning: "A result cited or presented above its claim product (downstream form)",
        invoked_in: "Label propagation; the claim-product self-test",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-840",
        number: 840,
        meaning: "Sealed confirmation data asked for before close without the administrative scope",
        invoked_in: "The confirmation firewall in the qualification self-test",
        expected_exit: 5,
        capability_exception: true,
    },
    PublicCodeRef {
        code: "FROB-REF-850",
        number: 850,
        meaning: "Wrong frame, unit, sign, or port order",
        invoked_in: "The certificate mutation corpus",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-869",
        number: 869,
        meaning: "Citing a claim whose evidence closure is dangling or tombstoned",
        invoked_in: "A `pass` whose evidence does not resolve",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-873",
        number: 873,
        meaning: "A dataset lacking licence, provenance, rights, or measurement uncertainty",
        invoked_in: "Admission of the first real dataset",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-880",
        number: 880,
        meaning: "An attribution cited as an established cause",
        invoked_in: "Attribution self-test",
        expected_exit: 3,
        capability_exception: false,
    },
];

/// Load the workspace public refusal registry (`registries/refusals.toml`).
pub fn load_public_refusals(root: &Path) -> Result<RefusalRegistry, String> {
    let path = root.join(PUBLIC_REFUSALS_PATH);
    let bytes = fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    RefusalRegistry::from_bytes(&bytes).map_err(|e| format!("parse {}: {e}", path.display()))
}

/// Return any codes in `codes` that do not exist in `public_reg`.
#[must_use]
pub fn find_unknown_public_codes<'a>(
    codes: impl IntoIterator<Item = &'a str>,
    public_reg: &RefusalRegistry,
) -> Vec<String> {
    let mut unknown = BTreeSet::new();
    for code in codes {
        if public_reg.lookup(code, "gauntlet").is_err() {
            unknown.insert(code.to_owned());
        }
    }
    unknown.into_iter().collect()
}

/// Verify that no row of `registries/refusals.toml` names `frob-conformance` as its owner.
#[must_use]
pub fn find_conformance_owned_public_codes(public_reg: &RefusalRegistry) -> Vec<String> {
    let mut violations = Vec::new();
    for row in public_reg.rows() {
        for owner in &row.raised_by {
            let low = owner.to_ascii_lowercase();
            if low.contains("frob-conformance")
                || low.contains("frob_conformance")
                || low == "conformance"
                || low == "gauntlet"
            {
                violations.push(format!("{}: raised_by `{owner}`", row.code));
            }
        }
    }
    violations
}

/// Validate that every entry of [`GAUNTLET_PUBLIC_CODES`] obeys the family exit rules of
/// `registries/refusals.toml` (`1xx`/`5xx`/`8xx` -> `3`; `FROB-REF-840` -> `5` capability
/// exception) and agrees with any row already registered in `public_reg`.
#[must_use]
pub fn check_public_code_family_exits(public_reg: &RefusalRegistry) -> Vec<String> {
    let mut errors = Vec::new();
    let exit_rule = public_reg.exit_rule();

    for entry in GAUNTLET_PUBLIC_CODES {
        let family_digit = entry.number / 100;
        let family_key = format!("{family_digit}xx");
        let family_exit = exit_rule.ranges.get(&family_key).copied();

        if entry.capability_exception {
            if entry.expected_exit != 5 {
                errors.push(format!(
                    "{}: capability exception must expect exit 5, found {}",
                    entry.code, entry.expected_exit
                ));
            }
        } else {
            match family_exit {
                Some(rule_exit) if rule_exit == entry.expected_exit => {}
                Some(rule_exit) => errors.push(format!(
                    "{}: expected exit {} disagrees with [exit_rule].{family_key} = {rule_exit}",
                    entry.code, entry.expected_exit
                )),
                None => errors.push(format!(
                    "{}: [exit_rule] has no entry for family `{family_key}`",
                    entry.code
                )),
            }
        }

        if let Ok(row) = public_reg.lookup(entry.code, "exit_codes_by_family")
            && row.exit != entry.expected_exit
        {
            errors.push(format!(
                "{}: registered exit {} disagrees with N38-REF expected exit {}",
                entry.code, row.exit, entry.expected_exit
            ));
        }
    }

    errors
}

// ============================================================================
// Source scanners (`reason=<id>` and Gauntlet tier `FROB-REF-nnn` citations)
// ============================================================================

/// One literal `reason=<id>` occurrence found in source or scripts.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SourceReasonOccurrence {
    pub file: String,
    pub line: usize,
    pub reason: String,
}

/// Extract literal `reason=<kebab-id>` occurrences from source text.
///
/// Matches `reason=` preceded by a non-identifier boundary and immediately followed by a
/// lowercase ASCII kebab-case token terminated by a delimiter (whitespace, quotes, punctuation,
/// or end-of-line). Variable assignments such as `local reason="$1"` or f-string templates
/// `reason={...}` are ignored because no lowercase literal token immediately follows `=`.
#[must_use]
pub fn scan_text_for_reasons(file: &str, text: &str) -> Vec<SourceReasonOccurrence> {
    let mut found = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let bytes = line.as_bytes();
        let mut pos = 0usize;
        while let Some(rel) = line[pos..].find("reason=") {
            let start = pos + rel;
            let boundary_ok = start == 0
                || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_');
            let val_start = start + "reason=".len();
            if boundary_ok && val_start < bytes.len() && bytes[val_start].is_ascii_lowercase() {
                let mut end = val_start;
                while end < bytes.len()
                    && (bytes[end].is_ascii_lowercase()
                        || bytes[end].is_ascii_digit()
                        || bytes[end] == b'-')
                {
                    end += 1;
                }
                let next_ok = end == bytes.len()
                    || matches!(
                        bytes[end],
                        b' ' | b'\t'
                            | b'"'
                            | b'\''
                            | b'`'
                            | b','
                            | b';'
                            | b':'
                            | b')'
                            | b']'
                            | b'}'
                            | b'\\'
                    );
                if next_ok {
                    let token = &line[val_start..end];
                    if is_valid_reason_id(token) {
                        found.push(SourceReasonOccurrence {
                            file: file.to_owned(),
                            line: idx + 1,
                            reason: token.to_owned(),
                        });
                    }
                }
            }
            pos = val_start;
        }
    }
    found
}

/// Extract `FROB-REF-nnn` / `FROB-REF-nnnn` codes from source text (ADR-NUM-refusal-8xx).
#[must_use]
pub fn scan_text_for_public_codes(file: &str, text: &str) -> Vec<(String, usize, String)> {
    let mut found = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let bytes = line.as_bytes();
        let mut pos = 0usize;
        while let Some(rel) = line[pos..].find("FROB-REF-") {
            let start = pos + rel;
            let digits_start = start + "FROB-REF-".len();
            let mut end = digits_start;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            let dlen = end - digits_start;
            if (dlen == 3 || dlen == 4) && matches!(bytes[digits_start], b'1'..=b'9') {
                found.push((file.to_owned(), idx + 1, line[start..end].to_owned()));
            }
            pos = digits_start;
        }
    }
    found
}

fn collect_files(dir: &Path, exts: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if name.starts_with('.') || name == "target" {
                continue;
            }
            collect_files(&path, exts, out);
        } else if path.is_file()
            && path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| exts.contains(&e))
        {
            out.push(path);
        }
    }
}

/// Scan `crates/frob-conformance/{src,tests,examples}` and `scripts/e2e/` for any literal
/// `reason=<id>` that is not registered in `reg`.
pub fn scan_source_tree_for_unregistered_reasons(
    root: &Path,
    reg: &ReasonRegistry,
) -> Result<Vec<SourceReasonOccurrence>, String> {
    let mut files = Vec::new();
    for rel in [
        "crates/frob-conformance/src",
        "crates/frob-conformance/tests",
        "crates/frob-conformance/examples",
    ] {
        collect_files(&root.join(rel), &["rs"], &mut files);
    }
    collect_files(&root.join("scripts/e2e"), &["sh"], &mut files);
    files.sort();

    let mut unregistered = Vec::new();
    for path in files {
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let text = fs::read_to_string(&path).map_err(|e| format!("read {rel}: {e}"))?;
        for occ in scan_text_for_reasons(&rel, &text) {
            if !reg.contains(&occ.reason) {
                unregistered.push(occ);
            }
        }
    }
    Ok(unregistered)
}

/// Scan the six Gauntlet tier test targets (`tests/g0_laws.rs`..`tests/g5_determinism.rs`)
/// for cited `FROB-REF-nnn` public codes.
pub fn scan_gauntlet_tier_tests_for_public_codes(
    root: &Path,
) -> Result<Vec<(String, usize, String)>, String> {
    const TIER_FILES: &[&str] = &[
        "crates/frob-conformance/tests/g0_laws.rs",
        "crates/frob-conformance/tests/g1_known_answers.rs",
        "crates/frob-conformance/tests/g2_parity.rs",
        "crates/frob-conformance/tests/g3_metamorphic.rs",
        "crates/frob-conformance/tests/g4_chaos.rs",
        "crates/frob-conformance/tests/g5_determinism.rs",
    ];
    let mut cited = Vec::new();
    for rel in TIER_FILES {
        let path = root.join(rel);
        if !path.is_file() {
            continue;
        }
        let text = fs::read_to_string(&path).map_err(|e| format!("read {rel}: {e}"))?;
        cited.extend(scan_text_for_public_codes(rel, &text));
    }
    Ok(cited)
}

// ============================================================================
// End-to-end NDJSON log `refusal` event scanner (N38-REF)
// ============================================================================

/// Result of scanning the newest log of each script under `target/e2e-logs/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRefusalScanReport {
    pub scripts_scanned: BTreeMap<String, usize>,
    pub events_scanned: usize,
    pub unknowns: Vec<String>,
}

/// Scan every `refusal` event in the newest `.ndjson` log of each script directory under
/// `e2e_logs_dir`, checking that every `reason` is registered in `reason_reg`, every `code`
/// is registered in `public_reg`, and no `refusal` event omits both.
pub fn scan_e2e_refusal_logs(
    e2e_logs_dir: &Path,
    reason_reg: &ReasonRegistry,
    public_reg: &RefusalRegistry,
) -> Result<LogRefusalScanReport, String> {
    let mut scripts_scanned = BTreeMap::new();
    let mut events_scanned = 0usize;
    let mut unknowns = Vec::new();

    if !e2e_logs_dir.is_dir() {
        return Ok(LogRefusalScanReport {
            scripts_scanned,
            events_scanned,
            unknowns,
        });
    }

    let rd =
        fs::read_dir(e2e_logs_dir).map_err(|e| format!("read {}: {e}", e2e_logs_dir.display()))?;
    let mut script_dirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    script_dirs.sort();

    for dir in script_dirs {
        let script_name = dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown")
            .to_owned();
        let mut logs: Vec<PathBuf> = fs::read_dir(&dir)
            .map_err(|e| format!("read {}: {e}", dir.display()))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("ndjson"))
            .collect();
        logs.sort();
        let Some(newest) = logs.pop() else {
            continue;
        };

        let raw =
            fs::read_to_string(&newest).map_err(|e| format!("read {}: {e}", newest.display()))?;
        let mut script_events = 0usize;

        for (idx, line) in raw.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(val) = json::parse_strict(trimmed) else {
                continue;
            };
            if val.get("event").and_then(JsonValue::as_str) != Some("refusal") {
                continue;
            }
            script_events += 1;
            events_scanned += 1;

            let reason = val
                .get("reason")
                .and_then(JsonValue::as_str)
                .filter(|s| !s.is_empty());
            let code = val
                .get("code")
                .and_then(JsonValue::as_str)
                .filter(|s| !s.is_empty());

            if reason.is_none() && code.is_none() {
                unknowns.push(format!(
                    "{}:{} refusal event carries neither `reason` nor `code`",
                    newest.display(),
                    idx + 1
                ));
                continue;
            }
            if let Some(r) = reason
                && !reason_reg.contains(r)
            {
                unknowns.push(format!(
                    "{}:{} unregistered harness reason `{r}`",
                    newest.display(),
                    idx + 1
                ));
            }
            if let Some(c) = code
                && public_reg.lookup(c, "e2e-log").is_err()
            {
                unknowns.push(format!(
                    "{}:{} unknown public refusal code `{c}`",
                    newest.display(),
                    idx + 1
                ));
            }
        }

        scripts_scanned.insert(script_name, script_events);
    }

    Ok(LogRefusalScanReport {
        scripts_scanned,
        events_scanned,
        unknowns,
    })
}

// ============================================================================
// Delivery refusal vocabulary (`N41-REF`, §41.4, §42.1, §42.3, §45.11, §46, §47)
// ============================================================================

/// Planted-case reachability record for one Delivery harness reason (`N41-REF`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeliveryReachability {
    pub reason: HarnessReason,
    pub owner_bead: &'static str,
    pub milestone: &'static str,
    pub planted_case: &'static str,
    pub e2e_script: &'static str,
}

/// Complete 1-to-1 planted-case reachability table for all 71 Delivery harness reasons (`N41-REF`).
///
/// Retired reason `upstream-without-mirror` is intentionally excluded.
pub const DELIVERY_REACHABILITY: &[DeliveryReachability] = &[
    // 13. Risk loader & risk review (8)
    DeliveryReachability {
        reason: HarnessReason::RiskSeriesBroken,
        owner_bead: "N41-01",
        milestone: "M0",
        planted_case: "N41-CX/risk_series_gap_or_reuse",
        e2e_script: "registers_exit",
    },
    DeliveryReachability {
        reason: HarnessReason::RiskHopeMitigation,
        owner_bead: "N41-01",
        milestone: "M0",
        planted_case: "N41-CX/risk_hope_mitigation_rejected",
        e2e_script: "registers_exit",
    },
    DeliveryReachability {
        reason: HarnessReason::RiskBareUpstream,
        owner_bead: "N41-01",
        milestone: "M0",
        planted_case: "N41-CX/risk_bare_upstream_rejected",
        e2e_script: "registers_exit",
    },
    DeliveryReachability {
        reason: HarnessReason::RiskDanglingRef,
        owner_bead: "N41-01",
        milestone: "M0",
        planted_case: "N41-CX/risk_dangling_ref_rejected",
        e2e_script: "registers_exit",
    },
    DeliveryReachability {
        reason: HarnessReason::RiskFieldInvalid,
        owner_bead: "N41-01",
        milestone: "M0",
        planted_case: "invalid_field_rejected",
        e2e_script: "registers_exit",
    },
    DeliveryReachability {
        reason: HarnessReason::RiskWithoutPlant,
        owner_bead: "N41-01",
        milestone: "M0",
        planted_case: "N41-CX/risk_without_plant_rejected",
        e2e_script: "registers_exit",
    },
    DeliveryReachability {
        reason: HarnessReason::RiskNoReading,
        owner_bead: "N41-01",
        milestone: "M0",
        planted_case: "N41-CX/risk_exit_missing_reading",
        e2e_script: "registers_exit",
    },
    DeliveryReachability {
        reason: HarnessReason::RiskFiredNoOutcome,
        owner_bead: "N41-01",
        milestone: "M0",
        planted_case: "N41-CX/risk_fired_without_outcome",
        e2e_script: "registers_exit",
    },
    // 14. Risk-register plant runner (6)
    DeliveryReachability {
        reason: HarnessReason::PlantDeclaredPastDue,
        owner_bead: "N41-32",
        milestone: "M0",
        planted_case: "N41-32/state_declared_past_due",
        e2e_script: "registers_exit",
    },
    DeliveryReachability {
        reason: HarnessReason::PlantMissed,
        owner_bead: "N41-32",
        milestone: "M0",
        planted_case: "N41-32/state_detector_missed",
        e2e_script: "registers_exit",
    },
    DeliveryReachability {
        reason: HarnessReason::PlantStale,
        owner_bead: "N41-32",
        milestone: "M0",
        planted_case: "N41-32/state_fixture_stale",
        e2e_script: "registers_exit",
    },
    DeliveryReachability {
        reason: HarnessReason::PlantUnexpected,
        owner_bead: "N41-32",
        milestone: "M0",
        planted_case: "N41-32/state_detector_unexpected",
        e2e_script: "registers_exit",
    },
    DeliveryReachability {
        reason: HarnessReason::PlantNotRun,
        owner_bead: "N41-37",
        milestone: "M5",
        planted_case: "N41-37/state_recorded_on_neither_machine",
        e2e_script: "registers_exit",
    },
    DeliveryReachability {
        reason: HarnessReason::PlantStubDetector,
        owner_bead: "N41-32",
        milestone: "M0",
        planted_case: "N41-32/state_stub_detector_stand_in",
        e2e_script: "registers_exit",
    },
    // 15. Pre-mortem exit runner check (1)
    DeliveryReachability {
        reason: HarnessReason::PremortemWarningUnanswered,
        owner_bead: "N41-PM",
        milestone: "M0",
        planted_case: "N41-PM/adverse_reason_unanswered",
        e2e_script: "premortem_exit",
    },
    // 16. Open-question register & owner calendar (7)
    DeliveryReachability {
        reason: HarnessReason::OpenRuleBroken,
        owner_bead: "N41-03",
        milestone: "M0",
        planted_case: "N41-03/invalid_row_or_count_rejected",
        e2e_script: "registers_exit",
    },
    DeliveryReachability {
        reason: HarnessReason::OpenDefaultAddsClaim,
        owner_bead: "N41-03",
        milestone: "M0",
        planted_case: "N41-03/default_adding_claim_rejected",
        e2e_script: "registers_exit",
    },
    DeliveryReachability {
        reason: HarnessReason::OpenClosedWithoutRecord,
        owner_bead: "N41-03",
        milestone: "M0",
        planted_case: "N41-03/measurement_decided_without_record",
        e2e_script: "registers_exit",
    },
    DeliveryReachability {
        reason: HarnessReason::OpenIdReused,
        owner_bead: "N41-03",
        milestone: "M0",
        planted_case: "N41-03/retired_or_ambiguous_id_rejected",
        e2e_script: "registers_exit",
    },
    DeliveryReachability {
        reason: HarnessReason::OpenNoDecisionBead,
        owner_bead: "N41-03",
        milestone: "M0",
        planted_case: "N41-03/blocking_row_missing_decision_bead",
        e2e_script: "registers_exit",
    },
    DeliveryReachability {
        reason: HarnessReason::OpenDecidedBySilence,
        owner_bead: "N41-03",
        milestone: "M0",
        planted_case: "N41-03/deadline_without_record_or_adr",
        e2e_script: "registers_exit",
    },
    DeliveryReachability {
        reason: HarnessReason::OpenDefaultBlocksExit,
        owner_bead: "N40-35",
        milestone: "M0",
        planted_case: "default_behind_not_run_gate_named",
        e2e_script: "registers_exit",
    },
    // 17. Tracker graph check (13)
    DeliveryReachability {
        reason: HarnessReason::TrackerCycle,
        owner_bead: "N41-16",
        milestone: "M0",
        planted_case: "N41-16/planted_dependency_cycle",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::TrackerUnresolvedKey,
        owner_bead: "N41-16",
        milestone: "M0",
        planted_case: "N41-16/planted_unresolved_key",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::TrackerOrphan,
        owner_bead: "N41-16",
        milestone: "M0",
        planted_case: "N41-16/planted_orphan_bead",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::TrackerExitChainBroken,
        owner_bead: "N41-16",
        milestone: "M0",
        planted_case: "N41-16/planted_broken_exit_chain",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::TrackerGateUncarried,
        owner_bead: "N41-16",
        milestone: "M0",
        planted_case: "N41-16/planted_uncarried_gate",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::TrackerPartWithoutBead,
        owner_bead: "N41-16",
        milestone: "M0",
        planted_case: "N41-16/planted_part_without_bead",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::TrackerNoTestPlan,
        owner_bead: "N41-16",
        milestone: "M0",
        planted_case: "N41-16/planted_missing_test_plan",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::TrackerNoNegativeControl,
        owner_bead: "N41-16",
        milestone: "M0",
        planted_case: "N41-16/planted_missing_negative_control",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::TrackerLabelMissing,
        owner_bead: "N41-16",
        milestone: "M0",
        planted_case: "N41-16/planted_missing_label",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::TrackerFrontierWithoutPilot,
        owner_bead: "N41-16",
        milestone: "M0",
        planted_case: "N41-16/planted_frontier_without_pilot",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::TrackerLaterMilestoneDep,
        owner_bead: "N41-16",
        milestone: "M0",
        planted_case: "N41-16/planted_later_milestone_dep",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::TrackerSeeSection,
        owner_bead: "N41-16",
        milestone: "M0",
        planted_case: "N41-16/planted_see_section_pointer",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::TrackerExitWaitsOnUpstream,
        owner_bead: "N41-16",
        milestone: "M0",
        planted_case: "N41-16/planted_exit_waits_on_upstream",
        e2e_script: "tracker_check",
    },
    // 18. Bead lifecycle check (15)
    DeliveryReachability {
        reason: HarnessReason::FallbackWithoutAdr,
        owner_bead: "N41-17",
        milestone: "M0",
        planted_case: "N41-17/planted_fallback_without_adr",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::SupersededWithoutAdr,
        owner_bead: "N41-17",
        milestone: "M0",
        planted_case: "N41-17/planted_superseded_without_adr",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::DependentNotReread,
        owner_bead: "N41-17",
        milestone: "M0",
        planted_case: "N41-17/planted_dependent_not_reread",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::NotReadyNoPilot,
        owner_bead: "N41-17",
        milestone: "M0",
        planted_case: "N41-17/planted_not_ready_no_pilot",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::NotReadyNoApproval,
        owner_bead: "N41-17",
        milestone: "M0",
        planted_case: "N41-17/planted_not_ready_no_approval",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::SplitRuleBroken,
        owner_bead: "N41-17",
        milestone: "M0",
        planted_case: "N41-17/planted_split_rule_broken",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::ExitReviewImplements,
        owner_bead: "N41-17",
        milestone: "M0",
        planted_case: "N41-17/planted_exit_review_implements",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::StatusFromBeadStates,
        owner_bead: "N41-17",
        milestone: "M0",
        planted_case: "N41-17/planted_status_from_bead_states",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::PartialClausesUnstated,
        owner_bead: "N41-17",
        milestone: "M0",
        planted_case: "N41-17/planted_partial_clauses_unstated",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::ImplementedWhileGateOpen,
        owner_bead: "N41-17",
        milestone: "M0",
        planted_case: "N41-17/planted_implemented_while_gate_open",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::UnresolvedClaim,
        owner_bead: "N41-17",
        milestone: "M0",
        planted_case: "N41-17/planted_unresolved_claim",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::WithdrawnWithoutDecision,
        owner_bead: "N41-17",
        milestone: "M0",
        planted_case: "N41-17/planted_withdrawn_without_decision",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::RecordedCloseInvalid,
        owner_bead: "N41-17",
        milestone: "M0",
        planted_case: "N41-17/planted_recorded_close_invalid",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::WpCheckNotRun,
        owner_bead: "N41-17",
        milestone: "M0",
        planted_case: "N41-17/planted_wp_check_not_run",
        e2e_script: "tracker_check",
    },
    DeliveryReachability {
        reason: HarnessReason::UpstreamPassNotLanded,
        owner_bead: "N41-17",
        milestone: "M0",
        planted_case: "N41-17/planted_upstream_pass_not_landed",
        e2e_script: "tracker_check",
    },
    // 19. First-session validators (3)
    DeliveryReachability {
        reason: HarnessReason::SessionRecordInvalid,
        owner_bead: "N41-18",
        milestone: "M0",
        planted_case: "N41-18/missing_commands_or_verdict",
        e2e_script: "first_session_step1",
    },
    DeliveryReachability {
        reason: HarnessReason::SessionSilentRetry,
        owner_bead: "N41-25",
        milestone: "M0",
        planted_case: "N41-25/pass_after_fail_without_change",
        e2e_script: "first_session_close",
    },
    DeliveryReachability {
        reason: HarnessReason::SessionSiblingChanged,
        owner_bead: "N41-20",
        milestone: "M0",
        planted_case: "siblings_unchanged_by_step (X41-36)",
        e2e_script: "first_session_step3",
    },
    // 20. Definition-of-done checker (1)
    DeliveryReachability {
        reason: HarnessReason::DoneClauseInvalid,
        owner_bead: "N41-26",
        milestone: "M1",
        planted_case: "N41-26/unknown_or_moonshot_only_gate_clause",
        e2e_script: "release_check",
    },
    // 21. Release checker & visibility guard (10)
    DeliveryReachability {
        reason: HarnessReason::ReleaseRule1,
        owner_bead: "N41-27",
        milestone: "M1",
        planted_case: "N41-27/planted_release_rule_1",
        e2e_script: "release_check",
    },
    DeliveryReachability {
        reason: HarnessReason::ReleaseRule2,
        owner_bead: "N41-27",
        milestone: "M1",
        planted_case: "N41-27/planted_release_rule_2",
        e2e_script: "release_check",
    },
    DeliveryReachability {
        reason: HarnessReason::ReleaseRule3,
        owner_bead: "N41-27",
        milestone: "M1",
        planted_case: "N41-27/planted_release_rule_3",
        e2e_script: "release_check",
    },
    DeliveryReachability {
        reason: HarnessReason::ReleaseRule4,
        owner_bead: "N41-27",
        milestone: "M1",
        planted_case: "N41-27/planted_release_rule_4",
        e2e_script: "release_check",
    },
    DeliveryReachability {
        reason: HarnessReason::ReleaseRule5,
        owner_bead: "N41-27",
        milestone: "M1",
        planted_case: "N41-27/planted_release_rule_5",
        e2e_script: "release_check",
    },
    DeliveryReachability {
        reason: HarnessReason::ReleaseRule6,
        owner_bead: "N41-27",
        milestone: "M1",
        planted_case: "N41-27/planted_release_rule_6",
        e2e_script: "release_check",
    },
    DeliveryReachability {
        reason: HarnessReason::ReleaseRule7,
        owner_bead: "N41-27",
        milestone: "M1",
        planted_case: "N41-27/planted_release_rule_7",
        e2e_script: "release_check",
    },
    DeliveryReachability {
        reason: HarnessReason::ReleaseRule8,
        owner_bead: "N41-27",
        milestone: "M1",
        planted_case: "N41-27/planted_release_rule_8",
        e2e_script: "release_check",
    },
    DeliveryReachability {
        reason: HarnessReason::ReleaseRule9,
        owner_bead: "N41-27",
        milestone: "M1",
        planted_case: "N41-27/planted_release_rule_9",
        e2e_script: "release_check",
    },
    DeliveryReachability {
        reason: HarnessReason::ReleaseVisibility,
        owner_bead: "N41-27",
        milestone: "M1",
        planted_case: "N41-27/visibility_guard_public_private_or_license_or_unverified",
        e2e_script: "release_check",
    },
    // 22. Release rubric check (4)
    DeliveryReachability {
        reason: HarnessReason::RubricNotOffered,
        owner_bead: "N41-28",
        milestone: "M1",
        planted_case: "N41-28/planted_capability_not_offered",
        e2e_script: "release_check",
    },
    DeliveryReachability {
        reason: HarnessReason::RubricUnmet,
        owner_bead: "N41-28",
        milestone: "M1",
        planted_case: "N41-28/planted_must_be_true_unmet",
        e2e_script: "release_check",
    },
    DeliveryReachability {
        reason: HarnessReason::RubricForbiddenStatement,
        owner_bead: "N41-28",
        milestone: "M1",
        planted_case: "N41-28/planted_forbidden_statement",
        e2e_script: "release_check",
    },
    DeliveryReachability {
        reason: HarnessReason::RubricWithdrawalOmitted,
        owner_bead: "N41-28",
        milestone: "M1",
        planted_case: "N41-28/planted_withdrawal_omitted",
        e2e_script: "release_check",
    },
    // 23. Release manifest contract check (2)
    DeliveryReachability {
        reason: HarnessReason::ReleaseEvidenceKind,
        owner_bead: "N41-29",
        milestone: "M1",
        planted_case: "N41-29/planted_evidence_kind_mismatch",
        e2e_script: "release_check",
    },
    DeliveryReachability {
        reason: HarnessReason::ReleaseDisposition,
        owner_bead: "N41-29",
        milestone: "M1",
        planted_case: "N41-29/planted_disposition_reworded",
        e2e_script: "release_check",
    },
    // 24. Moonshot transition command (1, Round-4 Note 2)
    DeliveryReachability {
        reason: HarnessReason::MoonshotTransitionRefused,
        owner_bead: "N41-09",
        milestone: "M1",
        planted_case: "N41-09/planted_incomplete_or_not_next_or_no_adr",
        e2e_script: "moonshot_transitions",
    },
];

/// The 37 existing public `FROB-REF-nnn` refusal codes relied on by Delivery rules,
/// plants, and fail-closed defaults (`N41-REF` table; `frob-conformance` owns none of them).
///
/// Exit rules: `704`, `741`, `760`, `761` exit `4` (budget); `731`, `733`, `840` exit `5`
/// (capability); all other 30 codes exit `3` (refused request).
pub const DELIVERY_PUBLIC_CODES: &[PublicCodeRef] = &[
    PublicCodeRef {
        code: "FROB-REF-113",
        number: 113,
        meaning: "An actuator card with a required field of class `assumed` under `--strict-data`",
        invoked_in: "The default of the catalogue questions (OPEN-SINEW-1); N41-13",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-310",
        number: 310,
        meaning: "A scene pack would export a research-only or private asset (raised only by the pack export check, N19b-02; a report, a still, weights or any other derived artifact is refused at the export door with 731 or 733 instead)",
        invoked_in: "The plant of RISK-11 (scene pack export check, N19b-02)",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-311",
        number: 311,
        meaning: "A scene group that straddles a split",
        invoked_in: "The plant of RISK-44; the default of OPEN-HAB-1",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-312",
        number: 312,
        meaning: "A realism claim citing a scene with `assumed` dimensions",
        invoked_in: "The plant of RISK-44; the default of OPEN-HAB-1",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-447",
        number: 447,
        meaning: "A Reality claim resting on a sensor or optical card field of class `assumed`",
        invoked_in: "The default of OPEN-SENS-4",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-533",
        number: 533,
        meaning: "Paired statistics under an uncontrolled determinism class",
        invoked_in: "Plants of RISK-04, RISK-28, RISK-27, RISK-47; default of OPEN-PROG-4",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-534",
        number: 534,
        meaning: "A family policy outside its class",
        invoked_in: "Plants of RISK-04, RISK-28, RISK-27, RISK-47; default of OPEN-PROG-4",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-537",
        number: 537,
        meaning: "A rung used without a rank-agreement record",
        invoked_in: "Plants of RISK-04, RISK-28, RISK-27, RISK-47; default of OPEN-PROG-4",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-540",
        number: 540,
        meaning: "An unreliable gradient",
        invoked_in: "Plants of RISK-04, RISK-28, RISK-27, RISK-47; default of OPEN-PROG-4",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-545",
        number: 545,
        meaning: "A rung asked to select where its mode is not `selective`",
        invoked_in: "Plants of RISK-04, RISK-28, RISK-27, RISK-47; default of OPEN-PROG-4",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-704",
        number: 704,
        meaning: "A campaign-class job without an approved envelope",
        invoked_in: "Default of OPEN-SPARK-2 and envelope questions; RISK-10, RISK-28(iii); first-session overrun; over-envelope readiness",
        expected_exit: 4,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-731",
        number: 731,
        meaning: "A private object, or anything derived from one, without the private scope and flag",
        invoked_in: "The plant of RISK-12 (still whose lineage reaches a private root); default of OPEN-SAFE-2",
        expected_exit: 5,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-733",
        number: 733,
        meaning: "The licence set of the artifact forbids this export",
        invoked_in: "The plant of RISK-12 (derived artifact export); default of OPEN-SAFE-2",
        expected_exit: 5,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-741",
        number: 741,
        meaning: "More than eight buckets needed to hold padding waste at the limit",
        invoked_in: "Defaults of OPEN-PHYLUM-1 and OPEN-NEMESIS-3; plant of RISK-29",
        expected_exit: 4,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-760",
        number: 760,
        meaning: "The episodes a claim needs exceed the budget",
        invoked_in: "Defaults of OPEN-PHYLUM-1 and OPEN-NEMESIS-3; plant of RISK-29",
        expected_exit: 4,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-761",
        number: 761,
        meaning: "A job that exceeds the envelope in force",
        invoked_in: "Default of OPEN-SPARK-2 and envelope questions; RISK-10, RISK-28(iii); first-session overrun; over-envelope readiness",
        expected_exit: 4,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-813",
        number: 813,
        meaning: "A deletion that would remove a pinned object",
        invoked_in: "RISK-39; the 'record is real' clause of done",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-815",
        number: 815,
        meaning: "Closing a bead without a resolving log line from another session",
        invoked_in: "The lifecycle check's close rule",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-816",
        number: 816,
        meaning: "Authorization flags missing or not false",
        invoked_in: "Release rule 7; the 'honesty is real' clause",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-818",
        number: 818,
        meaning: "A priced parts list without a pinned, licensed catalogue",
        invoked_in: "Defaults of OPEN-SKEL-2 and OPEN-FOUNDRY-2",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-819",
        number: 819,
        meaning: "A result cited or presented above its claim product or above its weakest input",
        invoked_in: "Release rules 1 and 4",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-822",
        number: 822,
        meaning: "A `capacity-biased` comparison cited as a verdict",
        invoked_in: "The plant of RISK-40",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-826",
        number: 826,
        meaning: "A certificate whose quantifier prefix does not match the query",
        invoked_in: "The plant of RISK-35",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-833",
        number: 833,
        meaning: "Authorization flags missing or not false (downstream form)",
        invoked_in: "Release rule 7; the 'honesty is real' clause",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-834",
        number: 834,
        meaning: "A result cited or presented above its claim product or above its weakest input (downstream form)",
        invoked_in: "Release rules 1 and 4",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-840",
        number: 840,
        meaning: "Sealed confirmation data asked for without the administrative scope",
        invoked_in: "Default of OPEN-ARENA-3; plants of RISK-34 and RISK-44",
        expected_exit: 5,
        capability_exception: true,
    },
    PublicCodeRef {
        code: "FROB-REF-841",
        number: 841,
        meaning: "A request that differs from its commitment",
        invoked_in: "Default of OPEN-ARENA-3; plants of RISK-34 and RISK-44",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-845",
        number: 845,
        meaning: "A result cited as qualified without a promoting receipt",
        invoked_in: "Default of OPEN-ARENA-3; plants of RISK-34 and RISK-44",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-860",
        number: 860,
        meaning: "An export without the no-authorization flags",
        invoked_in: "Release rule 7; the 'honesty is real' clause",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-862",
        number: 862,
        meaning: "A performance figure without its disclosure block",
        invoked_in: "Release rule 6; plants of RISK-25 and RISK-48; first session's incumbent step",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-863",
        number: 863,
        meaning: "A ratio without a paired lower bound",
        invoked_in: "Release rule 6; plants of RISK-25 and RISK-48; first session's incumbent step",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-864",
        number: 864,
        meaning: "A device result without a current check",
        invoked_in: "Release rule 6; plants of RISK-25 and RISK-48; first session's incumbent step",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-866",
        number: 866,
        meaning: "A speed experiment with a ceiling below its goal",
        invoked_in: "Release rule 6; plants of RISK-25 and RISK-48; first session's incumbent step",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-869",
        number: 869,
        meaning: "Citing a claim whose evidence closure is dangling or tombstoned",
        invoked_in: "RISK-39; the 'record is real' clause of done",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-873",
        number: 873,
        meaning: "A dataset lacking licence, provenance, rights, or uncertainty",
        invoked_in: "Default of OPEN-GAUNT-1; plants of RISK-42 and RISK-43; release rule 9",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-879",
        number: 879,
        meaning: "A fit on a parameter set that fails identifiability",
        invoked_in: "Default of OPEN-GAUNT-1; plants of RISK-42 and RISK-43; release rule 9",
        expected_exit: 3,
        capability_exception: false,
    },
    PublicCodeRef {
        code: "FROB-REF-889",
        number: 889,
        meaning: "A band for an uncalibrated cell",
        invoked_in: "Default of OPEN-GAUNT-1; plants of RISK-42 and RISK-43; release rule 9",
        expected_exit: 3,
        capability_exception: false,
    },
];

/// Validate every entry of [`DELIVERY_PUBLIC_CODES`] against `public_reg`'s `[exit_rule]`
/// and, for any code already present in `public_reg` (Round-4 Review Note 1), verify that
/// its registered exit matches `expected_exit` and its meaning is non-empty and coherent.
#[must_use]
pub fn check_delivery_public_codes(public_reg: &RefusalRegistry) -> Vec<String> {
    let mut errors = Vec::new();
    let exit_rule = public_reg.exit_rule();

    for entry in DELIVERY_PUBLIC_CODES {
        let family_key = if entry.number >= 700 && entry.number < 800 {
            format!("{}x", entry.number / 10)
        } else {
            format!("{}xx", entry.number / 100)
        };
        let family_exit = exit_rule.ranges.get(&family_key).copied();

        if entry.capability_exception {
            if entry.expected_exit != 5 {
                errors.push(format!(
                    "{}: capability exception must expect exit 5, found {}",
                    entry.code, entry.expected_exit
                ));
            }
        } else {
            match family_exit {
                Some(rule_exit) if rule_exit == entry.expected_exit => {}
                Some(rule_exit) => errors.push(format!(
                    "{}: expected exit {} disagrees with [exit_rule].{family_key} = {rule_exit}",
                    entry.code, entry.expected_exit
                )),
                None => errors.push(format!(
                    "{}: [exit_rule] has no entry for family `{family_key}`",
                    entry.code
                )),
            }
        }

        if let Ok(row) = public_reg.lookup(entry.code, "delivery_public_codes") {
            if row.exit != entry.expected_exit {
                errors.push(format!(
                    "{}: registered exit {} disagrees with N41-REF expected exit {}",
                    entry.code, row.exit, entry.expected_exit
                ));
            }
            if row.meaning.trim().is_empty() {
                errors.push(format!(
                    "{}: registered row in refusals.toml has empty meaning",
                    entry.code
                ));
            }
        }
    }

    errors
}

/// Verify that `FROB-REF-310` is cited strictly for scene-pack export checks (`N19b-02` / `RISK-11`)
/// and never for derived artifacts (reports, stills, weights), which use `FROB-REF-731` / `733`.
#[must_use]
pub fn check_code_310_scoping(entries: &[PublicCodeRef]) -> Vec<String> {
    let mut errors = Vec::new();
    for entry in entries {
        if entry.code == "FROB-REF-310" {
            let low_meaning = entry.meaning.to_ascii_lowercase();
            let low_site = entry.invoked_in.to_ascii_lowercase();
            if !low_meaning.contains("scene pack") || !low_site.contains("scene pack") {
                errors.push(format!(
                    "FROB-REF-310 must be scoped strictly to scene-pack export checks (meaning=`{}`, invoked_in=`{}`)",
                    entry.meaning, entry.invoked_in
                ));
            }
            if low_site.contains("still")
                || low_site.contains("report")
                || low_site.contains("weight")
            {
                errors.push(format!(
                    "FROB-REF-310 must not be cited for derived artifacts (use 731/733): invoked_in=`{}`",
                    entry.invoked_in
                ));
            }
        }
    }
    errors
}

/// Ledger status for a provisional refusal name tracked by `N41-REF`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvisionalStatus {
    Requested,
    Held,
    Assigned,
    Merged,
}

impl ProvisionalStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Requested => "requested",
            Self::Held => "held",
            Self::Assigned => "assigned",
            Self::Merged => "merged",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "requested" => Some(Self::Requested),
            "held" => Some(Self::Held),
            "assigned" => Some(Self::Assigned),
            "merged" => Some(Self::Merged),
            _ => None,
        }
    }

    /// True if a seed bead is still allowed to rely on the provisional/interim form (`requested` or `held`).
    #[must_use]
    pub const fn is_pending(self) -> bool {
        matches!(self, Self::Requested | Self::Held)
    }

    /// True if emitting the provisional name string in seed-bead code is now forbidden (`assigned` or `merged`).
    #[must_use]
    pub const fn forbids_provisional_emission(self) -> bool {
        matches!(self, Self::Assigned | Self::Merged)
    }
}

/// One provisional refusal name tracked by `N41-REF` against `registries/refusal_allocations.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProvisionalRefusalRef {
    pub name: &'static str,
    pub raised_by: &'static str,
    pub decision_owner: &'static str,
    pub baseline_status: ProvisionalStatus,
    pub interim_or_target: &'static str,
    pub target_code: Option<&'static str>,
}

/// The three provisional refusal names listed by `N41-REF`.
pub const DELIVERY_PROVISIONAL_NAMES: &[ProvisionalRefusalRef] = &[
    ProvisionalRefusalRef {
        name: "randomize-no-interval",
        raised_by: "BD-200",
        decision_owner: "N23bx-03",
        baseline_status: ProvisionalStatus::Requested,
        interim_or_target: "proposed FROB-REF-571 behind one constant (assigned when ledger transitions)",
        target_code: Some("FROB-REF-571"),
    },
    ProvisionalRefusalRef {
        name: "prediction-changed-after-freeze",
        raised_by: "BD-344",
        decision_owner: "N28cx-01",
        baseline_status: ProvisionalStatus::Merged,
        interim_or_target: "FROB-REF-883 with pointer = \"prediction\" (no longer provisional)",
        target_code: Some("FROB-REF-883"),
    },
    ProvisionalRefusalRef {
        name: "prediction-after-outcome",
        raised_by: "BD-344",
        decision_owner: "N28cx-01",
        baseline_status: ProvisionalStatus::Held,
        interim_or_target: "interim FROB-REF-883 with detail = \"registration-after-outcome\" behind one constant",
        target_code: Some("FROB-REF-883"),
    },
];

/// Audited live state of one provisional refusal name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionalAuditEntry {
    pub name: String,
    pub effective_status: ProvisionalStatus,
    pub ledger_assigned: Option<String>,
    pub found_in_ledger: bool,
}

/// Summary report returned by [`check_provisional_names`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionalAuditReport {
    pub entries: Vec<ProvisionalAuditEntry>,
    pub forbidden_emissions: Vec<String>,
}

/// Parse `request` -> `(status, assigned)` rows from `registries/refusal_allocations.toml`.
pub fn load_allocation_statuses(
    alloc_bytes: &[u8],
    file: &str,
) -> Result<BTreeMap<String, (ProvisionalStatus, Option<String>)>, String> {
    let root = toml::parse(alloc_bytes).map_err(|e| format!("{file}: {e}"))?;
    let mut map = BTreeMap::new();
    if let Some(Value::Array(reqs)) = root.get("request") {
        for sp in reqs {
            if let Value::Table(tbl) = &sp.value
                && let Some(req_name) = tbl.get("request").and_then(Value::as_str)
                && let Some(status_raw) = tbl.get("status").and_then(Value::as_str)
                && let Some(status) = ProvisionalStatus::parse(status_raw)
            {
                let assigned = tbl
                    .get("assigned")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty() && *s != "none")
                    .map(str::to_owned);
                map.insert(req_name.to_owned(), (status, assigned));
            }
        }
    }
    Ok(map)
}

/// Audit the three provisional names against `registries/refusal_allocations.toml` (when present)
/// and scan non-registry/non-test crate sources (`crates/*/src/**/*.rs`) to fail if any name
/// whose effective status is `assigned` or `merged` is still emitted as a string literal.
pub fn check_provisional_names(root: &Path) -> Result<ProvisionalAuditReport, String> {
    let alloc_path = root.join(REFUSAL_ALLOCATIONS_PATH);
    let ledger = if alloc_path.is_file() {
        let bytes =
            fs::read(&alloc_path).map_err(|e| format!("read {}: {e}", alloc_path.display()))?;
        load_allocation_statuses(&bytes, REFUSAL_ALLOCATIONS_PATH)?
    } else {
        BTreeMap::new()
    };

    let mut entries = Vec::with_capacity(DELIVERY_PROVISIONAL_NAMES.len());
    let mut forbidden_names = Vec::new();

    for pref in DELIVERY_PROVISIONAL_NAMES {
        let (effective_status, ledger_assigned, found_in_ledger) =
            if let Some((st, assigned)) = ledger.get(pref.name) {
                (*st, assigned.clone(), true)
            } else {
                (pref.baseline_status, None, false)
            };
        if effective_status.forbids_provisional_emission() {
            forbidden_names.push(pref.name);
        }
        entries.push(ProvisionalAuditEntry {
            name: pref.name.to_owned(),
            effective_status,
            ledger_assigned,
            found_in_ledger,
        });
    }

    let mut forbidden_emissions = Vec::new();
    let crates_dir = root.join("crates");
    if crates_dir.is_dir() && !forbidden_names.is_empty() {
        let mut src_files = Vec::new();
        if let Ok(rd) = fs::read_dir(&crates_dir) {
            let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            dirs.sort();
            for crate_dir in dirs {
                let src = crate_dir.join("src");
                if src.is_dir() {
                    collect_files(&src, &["rs"], &mut src_files);
                }
            }
        }
        src_files.sort();
        for path in src_files {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            // Skip our own N41-REF vocabulary metadata file, which documents the names as data.
            if rel == "crates/frob-conformance/src/reasons.rs" {
                continue;
            }
            let text = fs::read_to_string(&path).map_err(|e| format!("read {rel}: {e}"))?;
            for (idx, line) in text.lines().enumerate() {
                for &fname in &forbidden_names {
                    let quoted = format!("\"{fname}\"");
                    if line.contains(&quoted) {
                        forbidden_emissions.push(format!(
                            "{}:{}: emits assigned/merged provisional refusal `{fname}`",
                            rel,
                            idx + 1
                        ));
                    }
                }
            }
        }
    }

    Ok(ProvisionalAuditReport {
        entries,
        forbidden_emissions,
    })
}

/// Validate that `release-visibility` is registered in `reg` with tool `N41-27`, primary exit `3`,
/// alternate exit `0` (`unverified` warning at exit), and covers all three guard outcomes.
pub fn validate_release_visibility_contract(reg: &ReasonRegistry) -> Result<(), String> {
    let rec = reg
        .get("release-visibility")
        .ok_or_else(|| "reason=removed missing `release-visibility` in reasons.toml".to_owned())?;
    if !rec.has_tool("N41-27") || !rec.has_tool("release-checker") {
        return Err(format!(
            "release-visibility tool list {:?} must include `release-checker` and `N41-27`",
            rec.tool
        ));
    }
    if rec.exit != 3 {
        return Err(format!(
            "release-visibility primary exit must be 3, found {}",
            rec.exit
        ));
    }
    if !rec.allows_exit(0) {
        return Err(
            "release-visibility must allow exit 0 for `unverified` warning at an exit".to_owned(),
        );
    }
    let m = rec.meaning.to_ascii_lowercase();
    for needle in ["public remote", "license", "unverified"] {
        if !m.contains(needle) {
            return Err(format!(
                "release-visibility meaning must document `{needle}` outcome: {}",
                rec.meaning
            ));
        }
    }
    Ok(())
}

/// Scan a shell script for anti-patterns that match refusal output against prose text rather
/// than matching a harness reason identifier (`reason=<id>` / kebab-case slug) or `FROB-REF-nnn`.
#[must_use]
pub fn scan_script_text_for_prose_matching(file: &str, text: &str) -> Vec<String> {
    let mut hits = Vec::new();
    for (idx, raw_line) in text.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        // Detect `grep` / `egrep` / `rg` invocations matching multi-word quoted English prose
        // (three or more lowercase words separated by spaces, containing no `reason=` and no `FROB-REF-`).
        let is_grep = trimmed.starts_with("grep ")
            || trimmed.contains("| grep ")
            || trimmed.contains("&& grep ")
            || trimmed.contains("if grep ");
        if !is_grep {
            continue;
        }
        if trimmed.contains("reason=") || trimmed.contains("FROB-REF-") {
            continue;
        }
        let mut rest = trimmed;
        while let Some(q1) = rest.find('"') {
            let after = &rest[q1 + 1..];
            let Some(q2) = after.find('"') else {
                break;
            };
            let pat = &after[..q2];
            rest = &after[q2 + 1..];
            let words: Vec<&str> = pat.split_whitespace().collect();
            if words.len() >= 3
                && words.iter().all(|w| {
                    w.chars()
                        .all(|c| c.is_ascii_alphabetic() || c == '-' || c == '\'')
                })
            {
                hits.push(format!(
                    "{}:{}: prose-matching grep pattern `\"{pat}\"` (match reason=<id> or FROB-REF-nnn instead)",
                    file,
                    idx + 1
                ));
            }
        }
    }
    hits
}

/// Scan delivery-chapter shell scripts (`scripts/e2e/delivery_*.sh`, `scripts/e2e/registers_*.sh`,
/// `scripts/e2e/premortem_*.sh`, `scripts/e2e/release_*.sh`, `scripts/e2e/tracker_*.sh`,
/// `scripts/e2e/first_session*.sh`, `scripts/release/*.sh`, `scripts/session/**/*.sh`) for
/// prose-matching patterns.
pub fn scan_delivery_scripts_for_prose_matching(root: &Path) -> Result<Vec<String>, String> {
    const PREFIXES: &[&str] = &[
        "delivery_",
        "registers_",
        "premortem_",
        "release_",
        "tracker_",
        "first_session",
        "moonshot_",
    ];
    let mut files = Vec::new();
    let e2e_dir = root.join("scripts/e2e");
    if e2e_dir.is_dir()
        && let Ok(rd) = fs::read_dir(&e2e_dir)
    {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension().and_then(|s| s.to_str()) == Some("sh")
                && let Some(name) = p.file_name().and_then(|s| s.to_str())
                && PREFIXES.iter().any(|pre| name.starts_with(pre))
            {
                files.push(p);
            }
        }
    }
    for sub in ["scripts/release", "scripts/session"] {
        let dir = root.join(sub);
        if dir.is_dir() {
            collect_files(&dir, &["sh"], &mut files);
        }
    }
    files.sort();

    let mut findings = Vec::new();
    for path in files {
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let text = fs::read_to_string(&path).map_err(|e| format!("read {rel}: {e}"))?;
        findings.extend(scan_script_text_for_prose_matching(&rel, &text));
    }
    Ok(findings)
}
