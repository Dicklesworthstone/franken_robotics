//! Ground calibration against measured reality, real-data admission lane,
//! `reality:` report line, and file-in file-out sim-to-real procedure
//! (`N30a-01`, §30 preamble, §30.1, §30.3, §30.20, §30.23).
//!
//! Layer 5, rank 4, decision plane, crate-map tier Frontier (`F`) with two
//! Solid (`S`) parts (real-data admission lane and `reality:` report line;
//! scope cap 10 kLOC including tests).
//!
//! Standing rules:
//! - `#![forbid(unsafe_code)]`
//! - `INV-GROUND-07`: file-in, file-out only — zero socket, serial, USB, CAN,
//!   EtherCAT, Bluetooth, or HTTP-client crates (`registries/deny/ground-io.toml`),
//!   and zero `std::net`, `std::os::unix::net`, or `std::process::Command` in source.
//! - `ADR-GROUND-08` & `OPEN-GROUND-5` (fail-closed default: nobody): every Ground
//!   output is wrapped in [`GroundResult<T>`] and carries evidence class
//!   [`EvidenceClass::Estimated`] with weakest-input tier and determinism meet.
//! - Zero `serde`/`serde_json` (L-5), zero stdout/stderr printing (L-7), zero bare
//!   `f64` physical quantities in public signatures (L-6).

#![forbid(unsafe_code)]

pub mod asbuilt;
pub mod band;
pub mod card;
pub mod cell;
pub mod clock;
pub mod dataset;
pub mod drift;
pub mod excite;
pub mod identify;
pub mod instrument;
pub mod kit;
pub mod predict;
pub mod procedure;
pub mod reality;
pub mod reality_crc;
pub mod records;
pub mod score;
pub mod seal;
pub mod sibling;
pub mod status;

use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, EvidenceClass, FlagSet, InputRef, RealityScope, Scope,
    TierMeet,
};
use frob_core::id::hash_blob;

/// The ten Ground Architecture Decision Records governed by `N30a-01`
/// (`docs/adr/ADR-GROUND-01.md` through `docs/adr/ADR-GROUND-10.md`).
pub const GROUND_DECISION_IDS: [&str; 10] = [
    "ADR-GROUND-01",
    "ADR-GROUND-02",
    "ADR-GROUND-03",
    "ADR-GROUND-04",
    "ADR-GROUND-05",
    "ADR-GROUND-06",
    "ADR-GROUND-07",
    "ADR-GROUND-08",
    "ADR-GROUND-09",
    "ADR-GROUND-10",
];

/// Fail-closed default for open question `OPEN-GROUND-5` (owner: proof-subsystem lead):
/// no authenticated authority promotes a Ground or sibling output above `Estimated`.
pub const OPEN_GROUND_5_DEFAULT_AUTHORITY: &str = "none";

/// Output wrapper for every public Ground computation (`N30a-01`, `ADR-GROUND-08`,
/// `OPEN-GROUND-5`).
///
/// `GroundResult<T>` exposes exactly one constructor, [`GroundResult::estimated`],
/// which builds a [`ClaimProduct`] of claim kind [`ClaimKind::Reality`] and evidence
/// class [`EvidenceClass::Estimated`] while taking the weakest physics [`TierMeet`]
/// and weakest [`DetClass`] across all supplied `inputs`.
///
/// There is no constructor that accepts an [`EvidenceClass`], no setter, and no
/// public field, so no `Tested`, `Certified`, or `Proved` value can be constructed
/// in `frob-ground`:
///
/// ```compile_fail,E0599
/// use frob_core::evidence::EvidenceClass;
/// use frob_ground::GroundResult;
/// let _ = GroundResult::with_class(42u32, EvidenceClass::Tested);
/// ```
///
/// ```compile_fail,E0061
/// use frob_core::evidence::EvidenceClass;
/// use frob_ground::GroundResult;
/// let _ = GroundResult::estimated(42u32, &[], EvidenceClass::Certified);
/// ```
///
/// ```compile_fail,E0599
/// use frob_ground::GroundResult;
/// let _ = GroundResult::proved(42u32, &[]);
/// ```
///
/// ```compile_fail,E0451
/// use frob_core::evidence::{
///     ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
/// };
/// use frob_core::id::hash_blob;
/// use frob_ground::GroundResult;
/// let claim = ClaimProduct::estimated(
///     ClaimKind::Reality,
///     InputRef::new(hash_blob(b"x"), "/x"),
///     Scope::default(),
///     TierMeet::Static,
///     DetClass::D0Exact,
///     RealityScope::NoClaim,
///     FlagSet::new(),
/// );
/// let _ = GroundResult { value: 42u32, claim };
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroundResult<T> {
    value: T,
    claim: ClaimProduct,
}

impl<T> GroundResult<T> {
    /// Construct a Ground output carrying [`EvidenceClass::Estimated`] unconditionally
    /// (`ADR-GROUND-08`) with the weakest [`TierMeet`] and weakest [`DetClass`] among
    /// `inputs`.
    ///
    /// Inputs of higher class (`Tested`, `Certified`, `Proved`) are always clamped to
    /// `Estimated` under `OPEN-GROUND-5`'s fail-closed default.
    #[must_use]
    pub fn estimated(value: T, inputs: &[ClaimProduct]) -> Self {
        let (input_ref, scope, tier, det, reality, conditions) = if let Some(first) = inputs.first()
        {
            let mut tier = first.tier().clone();
            let mut det = first.determinism();
            let mut reality = first.reality().clone();
            let mut conditions = first.conditions().clone();
            let mut scope = first.scope().clone();
            let mut weakest = first.weakest().clone();
            let mut min_class = first.class();

            for item in &inputs[1..] {
                tier = tier.meet(item.tier());
                det = det.meet(item.determinism());
                reality = reality.meet(item.reality());
                conditions = conditions.union(item.conditions());
                if let Ok(intersected) = scope.intersect(item.scope()) {
                    scope = intersected;
                }
                if item.class() < min_class
                    || (item.class() == min_class && item.weakest() < &weakest)
                {
                    min_class = item.class();
                    weakest = item.weakest().clone();
                }
            }
            (weakest, scope, tier, det, reality, conditions)
        } else {
            (
                InputRef::new(hash_blob(b"frob-ground/estimated"), "/ground"),
                Scope::default(),
                TierMeet::Static,
                DetClass::D0Exact,
                RealityScope::NoClaim,
                FlagSet::new(),
            )
        };

        let claim = ClaimProduct::estimated(
            ClaimKind::Reality,
            input_ref,
            scope,
            tier,
            det,
            reality,
            conditions,
        );

        Self { value, claim }
    }

    /// Borrow the wrapped output payload.
    #[must_use]
    pub const fn value(&self) -> &T {
        &self.value
    }

    /// Consume the wrapper and return the payload.
    #[must_use]
    pub fn into_value(self) -> T {
        self.value
    }

    /// Borrow the [`ClaimProduct`] attached to this Ground output.
    #[must_use]
    pub const fn claim(&self) -> &ClaimProduct {
        &self.claim
    }

    /// Evidence class of this output — unconditionally [`EvidenceClass::Estimated`].
    #[must_use]
    pub const fn class(&self) -> EvidenceClass {
        self.claim.class()
    }

    /// Weakest physics tier across all inputs.
    #[must_use]
    pub const fn tier(&self) -> &TierMeet {
        self.claim.tier()
    }

    /// Weakest determinism class across all inputs.
    #[must_use]
    pub const fn determinism(&self) -> DetClass {
        self.claim.determinism()
    }
}
