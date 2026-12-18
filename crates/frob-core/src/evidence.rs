//! Evidence classes, determinism classes, physics-tier meets, and the weakest-input-wins
//! [`ClaimProduct`] (BD-005, INV-NUM-06, INV-LEMMA-02).
//! Determinism D0; prints nothing (L-7); zero `unsafe`.

#[cfg(all(
    feature = "combine-takes-maximum-class",
    any(not(feature = "gauntlet-mutations"), not(debug_assertions))
))]
compile_error!(
    "frob_core::evidence mutation features require a debug build with `--features gauntlet-mutations`"
);

use std::collections::BTreeSet;
use std::fmt;
use std::marker::PhantomData;

use crate::auth::NoAuthorization;
use crate::canon::{self, CanonError, Canonical, CanonicalBytes, Value};
use crate::id::Blake3;
use crate::refusal::{Refusal, RefusalCode, Repair, RetryPolicy};

/// Four evidence classes ordered weakest-first (`Estimated < Tested < Certified < Proved`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EvidenceClass {
    Estimated,
    Tested,
    Certified,
    Proved,
}

impl EvidenceClass {
    #[must_use]
    pub const fn meet(self, other: Self) -> Self {
        if (self as u8) <= (other as u8) {
            self
        } else {
            other
        }
    }
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Estimated => "Estimated",
            Self::Tested => "Tested",
            Self::Certified => "Certified",
            Self::Proved => "Proved",
        }
    }
}
impl fmt::Display for EvidenceClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Exactly one of the seven claims of §8.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClaimKind {
    Proof,
    KnownAnswer,
    Parity,
    Fidelity,
    DesignComparison,
    Reality,
    Performance,
}

impl ClaimKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Proof => "proof",
            Self::KnownAnswer => "known-answer",
            Self::Parity => "parity",
            Self::Fidelity => "fidelity",
            Self::DesignComparison => "design-comparison",
            Self::Reality => "reality",
            Self::Performance => "performance",
        }
    }
}
impl fmt::Display for ClaimKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

pub enum ProofClaim {}
pub enum KnownAnswerClaim {}
pub enum ParityClaim {}
pub enum FidelityClaim {}
pub enum DesignComparisonClaim {}
pub enum RealityClaim {}
pub enum PerformanceClaim {}

/// Determinism classes ordered weakest-first (`D4 < D3 < D2 < D1 < D0`), so `min` is the meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DetClass {
    D4Unspecified,
    D3Tolerance,
    D2PerBackend,
    D1CrossBackend,
    D0Exact,
}

impl DetClass {
    #[must_use]
    pub const fn meet(self, other: Self) -> Self {
        if (self as u8) <= (other as u8) {
            self
        } else {
            other
        }
    }
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::D4Unspecified => "D4",
            Self::D3Tolerance => "D3",
            Self::D2PerBackend => "D2",
            Self::D1CrossBackend => "D1",
            Self::D0Exact => "D0",
        }
    }
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "D0" => Some(Self::D0Exact),
            "D1" => Some(Self::D1CrossBackend),
            "D2" => Some(Self::D2PerBackend),
            "D3" => Some(Self::D3Tolerance),
            "D4" => Some(Self::D4Unspecified),
            _ => None,
        }
    }
}
impl fmt::Display for DetClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FastTier {
    BatchCpu,
    GpuCuda,
    GpuMetal,
}

impl FastTier {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BatchCpu => "batch-cpu",
            Self::GpuCuda => "gpu-cuda",
            Self::GpuMetal => "gpu-metal",
        }
    }
}
impl fmt::Display for FastTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Nonempty set built by [`TierMeet::fast`] and [`TierMeet::meet`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FastTiers(BTreeSet<FastTier>);

/// Physics tier meet lattice: `Static` > `Referee` > mutually incomparable fast tiers.
///
/// ```compile_fail,E0308
/// use frob_core::evidence::TierMeet;
/// let _ = TierMeet::Fast(std::collections::BTreeSet::new());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TierMeet {
    Static,
    Referee,
    Fast(FastTiers),
}

impl TierMeet {
    #[must_use]
    pub fn fast(tier: FastTier) -> Self {
        Self::Fast(FastTiers(BTreeSet::from([tier])))
    }
    #[must_use]
    pub const fn is_provisional(&self) -> bool {
        matches!(self, Self::Fast(_))
    }
    #[must_use]
    pub fn meet(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::Static, x) | (x, Self::Static) => x.clone(),
            (Self::Referee, Self::Referee) => Self::Referee,
            (Self::Referee, Self::Fast(s)) | (Self::Fast(s), Self::Referee) => {
                Self::Fast(s.clone())
            }
            (Self::Fast(a), Self::Fast(b)) => {
                Self::Fast(FastTiers(a.0.union(&b.0).copied().collect()))
            }
        }
    }
}

impl fmt::Display for TierMeet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Static => f.write_str("static"),
            Self::Referee => f.write_str("referee"),
            Self::Fast(set) => {
                for (i, t) in set.0.iter().enumerate() {
                    if i > 0 {
                        f.write_str("+")?;
                    }
                    f.write_str(t.as_str())?;
                }
                Ok(())
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Quantifier {
    ForAll,
    Exists,
    Prob,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct QuantifierBinder {
    pub quantifier: Quantifier,
    pub variable: String,
}

impl QuantifierBinder {
    #[must_use]
    pub fn for_all(v: impl Into<String>) -> Self {
        Self {
            quantifier: Quantifier::ForAll,
            variable: v.into(),
        }
    }
    #[must_use]
    pub fn exists(v: impl Into<String>) -> Self {
        Self {
            quantifier: Quantifier::Exists,
            variable: v.into(),
        }
    }
    #[must_use]
    pub fn prob(v: impl Into<String>) -> Self {
        Self {
            quantifier: Quantifier::Prob,
            variable: v.into(),
        }
    }
}

impl fmt::Display for QuantifierBinder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self.quantifier {
            Quantifier::ForAll => "∀",
            Quantifier::Exists => "∃",
            Quantifier::Prob => "ℙ",
        };
        write!(f, "{s}{}", self.variable)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct QuantifierPrefix(pub Vec<QuantifierBinder>);

impl fmt::Display for QuantifierPrefix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return f.write_str("none");
        }
        for (i, b) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(" ")?;
            }
            fmt::Display::fmt(b, f)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ScopeDomain {
    #[default]
    Unrestricted,
    Named(String),
    Empty,
}

impl ScopeDomain {
    #[must_use]
    pub fn intersect(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::Unrestricted, x) | (x, Self::Unrestricted) => x.clone(),
            (Self::Named(a), Self::Named(b)) if a == b => Self::Named(a.clone()),
            _ => Self::Empty,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Scope {
    pub design_family: ScopeDomain,
    pub world_family: ScopeDomain,
    pub quantifiers: QuantifierPrefix,
    pub horizon_steps: Option<u64>,
    pub validity_region: ScopeDomain,
}

impl Scope {
    #[allow(clippy::result_large_err)]
    pub fn intersect(&self, other: &Self) -> Result<Self, Refusal> {
        if self.quantifiers != other.quantifiers {
            let (low, high) = if self.quantifiers <= other.quantifiers {
                (&self.quantifiers, &other.quantifiers)
            } else {
                (&other.quantifiers, &self.quantifiers)
            };
            return Err(quantifier_refusal(low, high));
        }
        let horizon_steps = match (self.horizon_steps, other.horizon_steps) {
            (None, x) | (x, None) => x,
            (Some(a), Some(b)) => Some(a.min(b)),
        };
        Ok(Self {
            design_family: self.design_family.intersect(&other.design_family),
            world_family: self.world_family.intersect(&other.world_family),
            quantifiers: self.quantifiers.clone(),
            horizon_steps,
            validity_region: self.validity_region.intersect(&other.validity_region),
        })
    }
}

fn quantifier_refusal(low: &QuantifierPrefix, high: &QuantifierPrefix) -> Refusal {
    Refusal::new(
        RefusalCode::FrobRef881,
        "cannot combine parts with mismatched quantifier prefixes",
        "/scope/quantifiers",
        high.to_string(),
        low.to_string(),
        "",
        RetryPolicy::AfterChange,
        vec![
            Repair::new("Supply evidence establishing the same quantifier prefix"),
            Repair::new("Re-run verification under the required quantifier order"),
        ],
    )
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RealityScope {
    #[default]
    NoClaim,
    CalibratedFamily(String),
}

impl RealityScope {
    #[must_use]
    pub fn meet(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::CalibratedFamily(a), Self::CalibratedFamily(b)) if a == b => {
                Self::CalibratedFamily(a.clone())
            }
            _ => Self::NoClaim,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConditionFlag {
    TierSensitive,
    ControllerSensitive,
    ModelConditional,
    OriginSynthetic,
    OriginDevelopmentOracle,
}

impl ConditionFlag {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TierSensitive => "tier-sensitive",
            Self::ControllerSensitive => "controller-sensitive",
            Self::ModelConditional => "model-conditional",
            Self::OriginSynthetic => "origin-synthetic",
            Self::OriginDevelopmentOracle => "origin-development-oracle",
        }
    }

    /// Canonical wire label inside the envelope's `"origin"` array when this flag
    /// denotes evidence origin (`N38b-07`, `INV-GAUNT-04`).
    #[must_use]
    pub const fn origin_label(self) -> Option<&'static str> {
        match self {
            Self::OriginSynthetic => Some("synthetic"),
            Self::OriginDevelopmentOracle => Some("development-oracle"),
            Self::TierSensitive | Self::ControllerSensitive | Self::ModelConditional => None,
        }
    }

    /// Whether this flag marks a non-real evidence origin (`synthetic` or `development-oracle`).
    #[must_use]
    pub const fn is_origin(self) -> bool {
        self.origin_label().is_some()
    }
}
impl fmt::Display for ConditionFlag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Monotone set of [`ConditionFlag`]s: supports insertion and union, never removal.
///
/// ```compile_fail,E0599
/// use frob_core::evidence::{ConditionFlag, FlagSet};
/// let mut s = FlagSet::from_flags([ConditionFlag::OriginSynthetic]);
/// s.remove(ConditionFlag::OriginSynthetic);
/// ```
///
/// ```compile_fail,E0616
/// use frob_core::evidence::{ConditionFlag, FlagSet};
/// let mut s = FlagSet::from_flags([ConditionFlag::OriginSynthetic]);
/// s.flags.clear();
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FlagSet {
    flags: BTreeSet<ConditionFlag>,
}

impl FlagSet {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            flags: BTreeSet::new(),
        }
    }
    #[must_use]
    pub fn from_flags(iter: impl IntoIterator<Item = ConditionFlag>) -> Self {
        Self {
            flags: iter.into_iter().collect(),
        }
    }
    pub fn insert(&mut self, flag: ConditionFlag) {
        self.flags.insert(flag);
    }
    #[must_use]
    pub fn union(&self, other: &Self) -> Self {
        let mut f = self.flags.clone();
        f.extend(other.flags.iter().copied());
        Self { flags: f }
    }
    #[must_use]
    pub fn contains(&self, flag: ConditionFlag) -> bool {
        self.flags.contains(&flag)
    }
    #[must_use]
    pub fn is_superset(&self, other: &Self) -> bool {
        self.flags.is_superset(&other.flags)
    }
    #[must_use]
    pub fn len(&self) -> usize {
        self.flags.len()
    }
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.flags.is_empty()
    }
    pub fn iter(&self) -> std::collections::btree_set::Iter<'_, ConditionFlag> {
        self.flags.iter()
    }

    /// Sorted canonical origin labels present in this set (`"development-oracle"`, `"synthetic"`).
    #[must_use]
    pub fn origin_labels(&self) -> Vec<&'static str> {
        let mut labels: Vec<&'static str> =
            self.flags.iter().filter_map(|f| f.origin_label()).collect();
        labels.sort_unstable();
        labels
    }

    #[must_use]
    pub fn is_synthetic(&self) -> bool {
        self.contains(ConditionFlag::OriginSynthetic)
    }

    #[must_use]
    pub fn is_development_oracle(&self) -> bool {
        self.contains(ConditionFlag::OriginDevelopmentOracle)
    }

    #[must_use]
    pub fn has_origin_label(&self) -> bool {
        self.is_synthetic() || self.is_development_oracle()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InputRef {
    pub digest: Blake3,
    pub field_path: String,
}

impl InputRef {
    #[must_use]
    pub fn new(digest: Blake3, field_path: impl Into<String>) -> Self {
        Self {
            digest,
            field_path: field_path.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AssumptionPolarity {
    Conservative,
    Optimistic,
    Exact,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Assumption {
    pub name: String,
    pub polarity: AssumptionPolarity,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AssumptionSet(pub BTreeSet<Assumption>);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ReceiptId(pub Blake3);

/// Typed leaf evidence for one claim kind `K`. All fields private; no `From<ClaimProduct>`,
/// no setter of `class`, no public constructor taking an [`EvidenceClass`].
///
/// ```compile_fail,E0277
/// use frob_core::evidence::{ClaimKind, ClaimProduct, DetClass, Evidence, FlagSet, InputRef, ProofClaim, RealityScope, Scope, TierMeet};
/// use frob_core::id::hash_blob;
/// let leaf = ClaimProduct::estimated(ClaimKind::Proof, InputRef::new(hash_blob(b"a"), "/x"), Scope::default(), TierMeet::Static, DetClass::D0Exact, RealityScope::NoClaim, FlagSet::new());
/// let _: Evidence<ProofClaim> = leaf.into();
/// ```
///
/// ```compile_fail,E0616
/// use frob_core::evidence::{AssumptionSet, Evidence, EvidenceClass, ProofClaim, Scope};
/// let mut ev = Evidence::<ProofClaim>::estimated(Scope::default(), AssumptionSet::default(), vec![]);
/// ev.class = EvidenceClass::Proved;
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence<K> {
    class: EvidenceClass,
    scope: Scope,
    assumptions: AssumptionSet,
    receipts: Vec<ReceiptId>,
    flags: NoAuthorization,
    kind: PhantomData<K>,
}

impl<K> Evidence<K> {
    fn new_internal(
        class: EvidenceClass,
        scope: Scope,
        assumptions: AssumptionSet,
        receipts: Vec<ReceiptId>,
    ) -> Self {
        Self {
            class,
            scope,
            assumptions,
            receipts,
            flags: NoAuthorization::VALUE,
            kind: PhantomData,
        }
    }
    #[must_use]
    pub fn estimated(scope: Scope, assumptions: AssumptionSet, receipts: Vec<ReceiptId>) -> Self {
        Self::new_internal(EvidenceClass::Estimated, scope, assumptions, receipts)
    }
    #[doc(hidden)]
    #[deprecated(
        note = "doorway: callable only by frob-conformance harness and frob-arena study runner (N34-07)"
    )]
    #[must_use]
    pub fn doorway_tested(
        scope: Scope,
        assumptions: AssumptionSet,
        receipts: Vec<ReceiptId>,
    ) -> Self {
        Self::new_internal(EvidenceClass::Tested, scope, assumptions, receipts)
    }
    #[must_use]
    pub const fn class(&self) -> EvidenceClass {
        self.class
    }
    #[must_use]
    pub const fn scope(&self) -> &Scope {
        &self.scope
    }
    #[must_use]
    pub const fn assumptions(&self) -> &AssumptionSet {
        &self.assumptions
    }
    #[must_use]
    pub fn receipts(&self) -> &[ReceiptId] {
        &self.receipts
    }
    #[must_use]
    pub const fn flags(&self) -> NoAuthorization {
        self.flags
    }
}

impl Evidence<ProofClaim> {
    #[doc(hidden)]
    #[deprecated(note = "doorway: callable only by frob-lemma issuing module (N34-07)")]
    #[must_use]
    pub fn doorway_certified(
        scope: Scope,
        assumptions: AssumptionSet,
        receipts: Vec<ReceiptId>,
    ) -> Self {
        Self::new_internal(EvidenceClass::Certified, scope, assumptions, receipts)
    }
    #[doc(hidden)]
    #[deprecated(note = "doorway: callable only by frob-lemma issuing module (N34-07)")]
    #[must_use]
    pub fn doorway_proved(
        scope: Scope,
        assumptions: AssumptionSet,
        receipts: Vec<ReceiptId>,
    ) -> Self {
        Self::new_internal(EvidenceClass::Proved, scope, assumptions, receipts)
    }
}

/// Weakest-input-wins claim product carried across every FrankenRobotics boundary.
///
/// ```compile_fail,E0599
/// use frob_core::evidence::{ClaimKind, ClaimProduct, DetClass, EvidenceClass, FlagSet, InputRef, RealityScope, Scope, TierMeet};
/// use frob_core::id::hash_blob;
/// let mut p = ClaimProduct::estimated(ClaimKind::KnownAnswer, InputRef::new(hash_blob(b"a"), "/a"), Scope::default(), TierMeet::Static, DetClass::D0Exact, RealityScope::NoClaim, FlagSet::new());
/// p.set_class(EvidenceClass::Proved);
/// ```
///
/// ```compile_fail,E0616
/// use frob_core::evidence::{ClaimKind, ClaimProduct, DetClass, EvidenceClass, FlagSet, InputRef, RealityScope, Scope, TierMeet};
/// use frob_core::id::hash_blob;
/// let mut p = ClaimProduct::estimated(ClaimKind::KnownAnswer, InputRef::new(hash_blob(b"a"), "/a"), Scope::default(), TierMeet::Static, DetClass::D0Exact, RealityScope::NoClaim, FlagSet::new());
/// p.class = EvidenceClass::Proved;
/// ```
///
/// ```compile_fail,E0599
/// use frob_core::evidence::{ClaimKind, ClaimProduct, EvidenceClass};
/// let _ = ClaimProduct::new(ClaimKind::Proof, EvidenceClass::Proved);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimProduct {
    kind: ClaimKind,
    class: EvidenceClass,
    weakest: InputRef,
    scope: Scope,
    tier: TierMeet,
    determinism: DetClass,
    reality: RealityScope,
    conditions: FlagSet,
    inputs: Vec<InputRef>,
    authorization: NoAuthorization,
}

impl ClaimProduct {
    #[allow(clippy::too_many_arguments)]
    fn leaf_with_class(
        kind: ClaimKind,
        class: EvidenceClass,
        input: InputRef,
        scope: Scope,
        tier: TierMeet,
        determinism: DetClass,
        reality: RealityScope,
        conditions: FlagSet,
    ) -> Self {
        let reality = if conditions.has_origin_label() {
            RealityScope::NoClaim
        } else {
            reality
        };
        Self {
            kind,
            class,
            weakest: input.clone(),
            scope,
            tier,
            determinism,
            reality,
            conditions,
            inputs: vec![input],
            authorization: NoAuthorization::VALUE,
        }
    }

    #[must_use]
    pub fn estimated(
        kind: ClaimKind,
        input: InputRef,
        scope: Scope,
        tier: TierMeet,
        determinism: DetClass,
        reality: RealityScope,
        conditions: FlagSet,
    ) -> Self {
        Self::leaf_with_class(
            kind,
            EvidenceClass::Estimated,
            input,
            scope,
            tier,
            determinism,
            reality,
            conditions,
        )
    }

    /// Construct a leaf claim product derived from a `synthetic` fixture (`N38b-07`, `INV-GAUNT-04`).
    ///
    /// Always stamps [`ConditionFlag::OriginSynthetic`] and forces [`RealityScope::NoClaim`].
    #[must_use]
    pub fn synthetic_leaf(
        kind: ClaimKind,
        input: InputRef,
        scope: Scope,
        tier: TierMeet,
        determinism: DetClass,
        mut conditions: FlagSet,
    ) -> Self {
        conditions.insert(ConditionFlag::OriginSynthetic);
        Self::leaf_with_class(
            kind,
            EvidenceClass::Estimated,
            input,
            scope,
            tier,
            determinism,
            RealityScope::NoClaim,
            conditions,
        )
    }

    /// Construct a leaf claim product derived from a stand-in device or stand-in reality
    /// simulator (`N38b-07`, `INV-GAUNT-04`).
    ///
    /// Always stamps [`ConditionFlag::OriginSynthetic`] and forces [`RealityScope::NoClaim`].
    #[must_use]
    pub fn stand_in_leaf(
        kind: ClaimKind,
        input: InputRef,
        scope: Scope,
        tier: TierMeet,
        determinism: DetClass,
        mut conditions: FlagSet,
    ) -> Self {
        conditions.insert(ConditionFlag::OriginSynthetic);
        Self::leaf_with_class(
            kind,
            EvidenceClass::Estimated,
            input,
            scope,
            tier,
            determinism,
            RealityScope::NoClaim,
            conditions,
        )
    }

    /// Construct a leaf claim product returned by the development-oracle adapter
    /// (`N38b-07`, `INV-GAUNT-04`).
    ///
    /// Always stamps [`ConditionFlag::OriginDevelopmentOracle`] and forces
    /// [`RealityScope::NoClaim`].
    #[must_use]
    pub fn development_oracle_leaf(
        kind: ClaimKind,
        input: InputRef,
        scope: Scope,
        tier: TierMeet,
        determinism: DetClass,
        mut conditions: FlagSet,
    ) -> Self {
        conditions.insert(ConditionFlag::OriginDevelopmentOracle);
        Self::leaf_with_class(
            kind,
            EvidenceClass::Estimated,
            input,
            scope,
            tier,
            determinism,
            RealityScope::NoClaim,
            conditions,
        )
    }

    #[doc(hidden)]
    #[deprecated(
        note = "doorway: callable only by frob-conformance harness and frob-arena study runner (N34-07)"
    )]
    #[must_use]
    pub fn tested(
        kind: ClaimKind,
        input: InputRef,
        scope: Scope,
        tier: TierMeet,
        determinism: DetClass,
        reality: RealityScope,
        conditions: FlagSet,
    ) -> Self {
        Self::leaf_with_class(
            kind,
            EvidenceClass::Tested,
            input,
            scope,
            tier,
            determinism,
            reality,
            conditions,
        )
    }

    #[doc(hidden)]
    #[deprecated(note = "doorway: callable only by frob-lemma issuing module (N34-07)")]
    #[must_use]
    pub fn proof_certified(
        input: InputRef,
        scope: Scope,
        tier: TierMeet,
        determinism: DetClass,
        reality: RealityScope,
        conditions: FlagSet,
    ) -> Self {
        Self::leaf_with_class(
            ClaimKind::Proof,
            EvidenceClass::Certified,
            input,
            scope,
            tier,
            determinism,
            reality,
            conditions,
        )
    }

    #[doc(hidden)]
    #[deprecated(note = "doorway: callable only by frob-lemma issuing module (N34-07)")]
    #[must_use]
    pub fn proof_proved(
        input: InputRef,
        scope: Scope,
        tier: TierMeet,
        determinism: DetClass,
        reality: RealityScope,
        conditions: FlagSet,
    ) -> Self {
        Self::leaf_with_class(
            ClaimKind::Proof,
            EvidenceClass::Proved,
            input,
            scope,
            tier,
            determinism,
            reality,
            conditions,
        )
    }

    /// Combine parts by weakest-input-wins (D0, permutation-invariant).
    #[allow(clippy::result_large_err)]
    pub fn combine(kind: ClaimKind, parts: &[Self]) -> Result<Self, Refusal> {
        let Some(first) = parts.first() else {
            return Err(Refusal::new(
                RefusalCode::FrobRef802,
                "ClaimProduct::combine requires at least one part",
                "/parts",
                "0 parts",
                "at least 1 ClaimProduct part",
                "",
                RetryPolicy::AfterChange,
                vec![
                    Repair::new("Construct leaf products first"),
                    Repair::new("Pass a non-empty slice to combine"),
                ],
            ));
        };
        let (mut raw_min, mut det, mut tier, mut scope, mut reality, mut conds) = (
            first.class,
            first.determinism,
            first.tier.clone(),
            first.scope.clone(),
            first.reality.clone(),
            first.conditions.clone(),
        );
        let (mut input_set, mut quants) = (BTreeSet::new(), BTreeSet::new());
        for p in parts {
            #[cfg(feature = "combine-takes-maximum-class")]
            {
                raw_min = raw_min.max(p.class);
            }
            #[cfg(not(feature = "combine-takes-maximum-class"))]
            {
                raw_min = raw_min.meet(p.class);
            }
            det = det.meet(p.determinism);
            tier = tier.meet(&p.tier);
            reality = reality.meet(&p.reality);
            conds = conds.union(&p.conditions);
            quants.insert(&p.scope.quantifiers);
            input_set.insert(p.weakest.clone());
            input_set.extend(p.inputs.iter().cloned());
        }
        if quants.len() > 1 {
            let mut it = quants.into_iter();
            if let (Some(low), Some(high)) = (it.next(), it.next()) {
                return Err(quantifier_refusal(low, high));
            }
        }
        for p in &parts[1..] {
            scope = scope.intersect(&p.scope)?;
        }
        let weakest = parts
            .iter()
            .filter(|p| p.class == raw_min)
            .map(|p| &p.weakest)
            .min()
            .cloned()
            .unwrap_or_else(|| first.weakest.clone());
        let class = if kind == ClaimKind::Proof {
            raw_min
        } else {
            raw_min.meet(EvidenceClass::Tested)
        };
        if conds.has_origin_label() {
            reality = RealityScope::NoClaim;
        }
        Ok(Self {
            kind,
            class,
            weakest,
            scope,
            tier,
            determinism: det,
            reality,
            conditions: conds,
            inputs: input_set.into_iter().collect(),
            authorization: NoAuthorization::VALUE,
        })
    }

    /// Refuse pooling synthetic datasets with real datasets (`FROB-REF-814`, `N38b-07`).
    ///
    /// Returns `Ok(())` when all parts share the same origin regime (all synthetic or all real);
    /// returns `Err(Refusal)` with [`RefusalCode::FrobRef814`] when at least one part carries
    /// [`ConditionFlag::OriginSynthetic`] and at least one part carries no non-real origin flag.
    #[allow(clippy::result_large_err)]
    pub fn check_no_synthetic_real_pooling(parts: &[Self]) -> Result<(), Refusal> {
        let has_synthetic = parts.iter().any(Self::is_synthetic);
        let has_real = parts.iter().any(|p| !p.has_origin_label());
        if has_synthetic && has_real {
            return Err(Refusal::new(
                RefusalCode::FrobRef814,
                "cannot pool synthetic dataset inputs with real dataset inputs",
                "/inputs",
                "mixed origin pool (synthetic + real)",
                "disjoint dataset pools (all synthetic or all real)",
                "",
                RetryPolicy::AfterChange,
                vec![
                    Repair::new(
                        "Separate synthetic and real datasets into disjoint pools and repeat per pool",
                    ),
                    Repair::new(
                        "Re-run strictly on real calibrated datasets when real data is required",
                    ),
                ],
            ));
        }
        Ok(())
    }

    /// Combine dataset parts after enforcing [`Self::check_no_synthetic_real_pooling`]
    /// (`FROB-REF-814`, `N38b-07`).
    #[allow(clippy::result_large_err)]
    pub fn combine_dataset(kind: ClaimKind, parts: &[Self]) -> Result<Self, Refusal> {
        Self::check_no_synthetic_real_pooling(parts)?;
        Self::combine(kind, parts)
    }

    /// Verify that a presented evidence block's `origin` array carries every origin label
    /// required by this recomputed product (`FROB-REF-819`, `N38b-07`).
    #[allow(clippy::result_large_err)]
    pub fn verify_presented_origin(&self, presented_origins: &[&str]) -> Result<(), Refusal> {
        let required = self.origin_labels();
        let missing: Vec<&str> = required
            .iter()
            .copied()
            .filter(|lbl| !presented_origins.contains(lbl))
            .collect();
        if !missing.is_empty() {
            return Err(Refusal::new(
                RefusalCode::FrobRef819,
                "presented evidence block omits required origin label(s) from its recomputed claim product",
                "/evidence/origin",
                if presented_origins.is_empty() {
                    "none".to_owned()
                } else {
                    presented_origins.join(", ")
                },
                required.join(", "),
                "",
                RetryPolicy::AfterChange,
                vec![
                    Repair::new(
                        "Cite the evidence block as produced with all origin labels intact",
                    ),
                    Repair::new(
                        "Re-run on the real tier without synthetic or development-oracle inputs",
                    ),
                ],
            ));
        }
        Ok(())
    }

    /// Sorted canonical origin labels carried by this product (`"development-oracle"`, `"synthetic"`).
    #[must_use]
    pub fn origin_labels(&self) -> Vec<&'static str> {
        self.conditions.origin_labels()
    }

    #[must_use]
    pub fn is_synthetic(&self) -> bool {
        self.conditions.is_synthetic()
    }

    #[must_use]
    pub fn is_development_oracle(&self) -> bool {
        self.conditions.is_development_oracle()
    }

    #[must_use]
    pub fn has_origin_label(&self) -> bool {
        self.conditions.has_origin_label()
    }

    /// Format a human-readable result line, printing `synthetic` and/or `development-oracle`
    /// beside the result whenever an origin flag is present (`N38b-07`).
    #[must_use]
    pub fn format_report_summary(&self, result_line: &str) -> String {
        let labels = self.origin_labels();
        if labels.is_empty() {
            result_line.to_owned()
        } else {
            format!("{result_line} [origin: {}]", labels.join(", "))
        }
    }

    /// Serialize this claim product as a canonical JSON evidence block via `frob_core::canon`.
    ///
    /// Emits `"origin": ["synthetic"]` / `["development-oracle"]` whenever origin flags are set.
    pub fn to_evidence_json(&self) -> Result<CanonicalBytes, CanonError> {
        canon::to_canonical(&EvidenceJsonView(self))
    }

    #[must_use]
    pub const fn kind(&self) -> ClaimKind {
        self.kind
    }
    #[must_use]
    pub const fn class(&self) -> EvidenceClass {
        self.class
    }
    #[must_use]
    pub const fn weakest(&self) -> &InputRef {
        &self.weakest
    }
    #[must_use]
    pub const fn scope(&self) -> &Scope {
        &self.scope
    }
    #[must_use]
    pub const fn tier(&self) -> &TierMeet {
        &self.tier
    }
    #[must_use]
    pub const fn determinism(&self) -> DetClass {
        self.determinism
    }
    #[must_use]
    pub const fn reality(&self) -> &RealityScope {
        &self.reality
    }
    #[must_use]
    pub const fn conditions(&self) -> &FlagSet {
        &self.conditions
    }
    #[must_use]
    pub fn inputs(&self) -> &[InputRef] {
        &self.inputs
    }
    #[must_use]
    pub const fn authorization(&self) -> NoAuthorization {
        self.authorization
    }
}

struct EvidenceJsonView<'a>(&'a ClaimProduct);

impl Canonical for EvidenceJsonView<'_> {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        let p = self.0;
        let origins = p.origin_labels();
        let reality = match p.reality() {
            RealityScope::NoClaim => "no-claim".to_owned(),
            RealityScope::CalibratedFamily(fam) => format!("calibrated:{fam}"),
        };
        let tier = p.tier().to_string();
        let digest = p.weakest().digest.to_hex();
        w.object(|o| {
            o.object("authorization", |a| {
                a.bool(
                    "execution_authorized",
                    p.authorization.execution_authorized.as_bool(),
                )?;
                a.bool(
                    "hardware_safety_signoff",
                    p.authorization.hardware_safety_signoff.as_bool(),
                )?;
                a.bool(
                    "sim_to_real_certified",
                    p.authorization.sim_to_real_certified.as_bool(),
                )
            })?;
            o.str("class", p.class().as_str())?;
            if !p.conditions().is_empty() {
                let mut conds: Vec<&'static str> =
                    p.conditions().iter().map(|c| c.as_str()).collect();
                conds.sort_unstable();
                o.array("conditions", |a| {
                    for c in conds {
                        a.push_str(c);
                    }
                    Ok(())
                })?;
            }
            o.str("determinism", p.determinism().as_str())?;
            o.str("kind", p.kind().as_str())?;
            if !origins.is_empty() {
                o.array("origin", |a| {
                    for lbl in origins {
                        a.push_str(lbl);
                    }
                    Ok(())
                })?;
            }
            o.str("reality", &reality)?;
            o.str("tier", &tier)?;
            o.object("weakest", |wk| {
                wk.str("digest", &digest)?;
                wk.str("field_path", &p.weakest().field_path)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::hash_blob;
    use crate::testkit::prop::{self, Gen};

    const KINDS: [ClaimKind; 7] = [
        ClaimKind::Proof,
        ClaimKind::KnownAnswer,
        ClaimKind::Parity,
        ClaimKind::Fidelity,
        ClaimKind::DesignComparison,
        ClaimKind::Reality,
        ClaimKind::Performance,
    ];
    const FLAGS: [ConditionFlag; 5] = [
        ConditionFlag::TierSensitive,
        ConditionFlag::ControllerSensitive,
        ConditionFlag::ModelConditional,
        ConditionFlag::OriginSynthetic,
        ConditionFlag::OriginDevelopmentOracle,
    ];

    fn rand_part(draws: &Gen, part: u64, quantifiers: &QuantifierPrefix) -> ClaimProduct {
        let draw = |stream| draws.draw_at(stream, part);
        let kind = KINDS[(draw(3) % KINDS.len() as u64) as usize];
        let class = match (kind, draw(4) % 4) {
            (_, 0) => EvidenceClass::Estimated,
            (ClaimKind::Proof, 2) => EvidenceClass::Certified,
            (ClaimKind::Proof, 3) => EvidenceClass::Proved,
            _ => EvidenceClass::Tested,
        };
        let tier = match draw(5) % 5 {
            0 => TierMeet::Static,
            1 => TierMeet::Referee,
            2 => TierMeet::fast(FastTier::BatchCpu),
            3 => TierMeet::fast(FastTier::GpuCuda),
            _ => TierMeet::fast(FastTier::GpuMetal),
        };
        let reality = match draw(6) % 3 {
            0 => RealityScope::NoClaim,
            1 => RealityScope::CalibratedFamily("fam-a".into()),
            _ => RealityScope::CalibratedFamily("fam-b".into()),
        };
        let bits = draw(7);
        let conditions = FlagSet::from_flags(
            FLAGS
                .into_iter()
                .enumerate()
                .filter_map(|(bit, flag)| (bits & (1 << bit) != 0).then_some(flag)),
        );
        let input = InputRef::new(
            hash_blob(&draw(8).to_le_bytes()),
            format!("/f/{}", draw(9) % 8),
        );
        let scope = Scope {
            design_family: if bits & 32 != 0 {
                ScopeDomain::Unrestricted
            } else {
                ScopeDomain::Named("quad".into())
            },
            world_family: ScopeDomain::Named("flat".into()),
            quantifiers: quantifiers.clone(),
            horizon_steps: (bits & 64 != 0).then(|| draw(10) % 500 + 1),
            validity_region: ScopeDomain::Unrestricted,
        };
        let determinism = match draw(11) % 5 {
            0 => DetClass::D4Unspecified,
            1 => DetClass::D3Tolerance,
            2 => DetClass::D2PerBackend,
            3 => DetClass::D1CrossBackend,
            _ => DetClass::D0Exact,
        };
        ClaimProduct::leaf_with_class(
            kind,
            class,
            input,
            scope,
            tier,
            determinism,
            reality,
            conditions,
        )
    }

    #[test]
    fn class_order() {
        assert!(
            EvidenceClass::Estimated < EvidenceClass::Tested
                && EvidenceClass::Tested < EvidenceClass::Certified
                && EvidenceClass::Certified < EvidenceClass::Proved
        );
        assert!(
            DetClass::D4Unspecified < DetClass::D3Tolerance
                && DetClass::D3Tolerance < DetClass::D2PerBackend
                && DetClass::D2PerBackend < DetClass::D1CrossBackend
                && DetClass::D1CrossBackend < DetClass::D0Exact
        );
    }

    #[test]
    fn combine_worked_case() {
        let k = ClaimProduct::leaf_with_class(
            ClaimKind::Proof,
            EvidenceClass::Certified,
            InputRef::new(hash_blob(b"k"), "/k"),
            Scope::default(),
            TierMeet::Static,
            DetClass::D0Exact,
            RealityScope::NoClaim,
            FlagSet::new(),
        );
        let fref = InputRef::new(hash_blob(b"mu"), "/card/mu");
        let card = ClaimProduct::estimated(
            ClaimKind::KnownAnswer,
            fref.clone(),
            Scope::default(),
            TierMeet::Static,
            DetClass::D0Exact,
            RealityScope::NoClaim,
            FlagSet::from_flags([ConditionFlag::ModelConditional]),
        );
        let study = ClaimProduct::leaf_with_class(
            ClaimKind::DesignComparison,
            EvidenceClass::Tested,
            InputRef::new(hash_blob(b"s"), "/s"),
            Scope::default(),
            TierMeet::fast(FastTier::GpuCuda),
            DetClass::D2PerBackend,
            RealityScope::NoClaim,
            FlagSet::from_flags([ConditionFlag::TierSensitive]),
        );
        let p = ClaimProduct::combine(ClaimKind::DesignComparison, &[k, card, study]).unwrap();
        assert_eq!(
            (
                p.kind(),
                p.class(),
                p.weakest(),
                p.determinism(),
                p.tier(),
                p.reality(),
                p.authorization()
            ),
            (
                ClaimKind::DesignComparison,
                EvidenceClass::Estimated,
                &fref,
                DetClass::D2PerBackend,
                &TierMeet::fast(FastTier::GpuCuda),
                &RealityScope::NoClaim,
                NoAuthorization::VALUE
            )
        );
        assert!(
            p.conditions().contains(ConditionFlag::ModelConditional)
                && p.conditions().contains(ConditionFlag::TierSensitive)
        );
    }

    #[test]
    fn combine_caps_non_proof_at_tested() {
        let a = ClaimProduct::leaf_with_class(
            ClaimKind::Proof,
            EvidenceClass::Certified,
            InputRef::new(hash_blob(b"a"), "/a"),
            Scope::default(),
            TierMeet::Static,
            DetClass::D0Exact,
            RealityScope::NoClaim,
            FlagSet::new(),
        );
        let b = ClaimProduct::leaf_with_class(
            ClaimKind::Proof,
            EvidenceClass::Certified,
            InputRef::new(hash_blob(b"b"), "/b"),
            Scope::default(),
            TierMeet::Static,
            DetClass::D0Exact,
            RealityScope::NoClaim,
            FlagSet::new(),
        );
        assert_eq!(
            ClaimProduct::combine(ClaimKind::KnownAnswer, &[a.clone(), b.clone()])
                .unwrap()
                .class(),
            EvidenceClass::Tested
        );
        assert_eq!(
            ClaimProduct::combine(ClaimKind::Proof, &[a, b])
                .unwrap()
                .class(),
            EvidenceClass::Certified
        );
    }

    #[test]
    fn combine_exact_over_estimated_is_estimated() {
        let exact = ClaimProduct::leaf_with_class(
            ClaimKind::Proof,
            EvidenceClass::Proved,
            InputRef::new(hash_blob(b"l"), "/l"),
            Scope::default(),
            TierMeet::Static,
            DetClass::D0Exact,
            RealityScope::NoClaim,
            FlagSet::new(),
        );
        let mref = InputRef::new(hash_blob(b"mat"), "/mat/e");
        let card = ClaimProduct::estimated(
            ClaimKind::KnownAnswer,
            mref.clone(),
            Scope::default(),
            TierMeet::Static,
            DetClass::D0Exact,
            RealityScope::NoClaim,
            FlagSet::new(),
        );
        let c = ClaimProduct::combine(ClaimKind::Proof, &[exact, card]).unwrap();
        assert_eq!((c.class(), c.weakest()), (EvidenceClass::Estimated, &mref));
    }

    #[test]
    fn combine_quantifier_mismatch_refuses() {
        let a = ClaimProduct::estimated(
            ClaimKind::Proof,
            InputRef::new(hash_blob(b"a"), "/a"),
            Scope {
                quantifiers: QuantifierPrefix(vec![
                    QuantifierBinder::for_all("world"),
                    QuantifierBinder::exists("policy"),
                ]),
                ..Scope::default()
            },
            TierMeet::Static,
            DetClass::D0Exact,
            RealityScope::NoClaim,
            FlagSet::new(),
        );
        let b = ClaimProduct::estimated(
            ClaimKind::Proof,
            InputRef::new(hash_blob(b"b"), "/b"),
            Scope {
                quantifiers: QuantifierPrefix(vec![
                    QuantifierBinder::exists("policy"),
                    QuantifierBinder::for_all("world"),
                ]),
                ..Scope::default()
            },
            TierMeet::Static,
            DetClass::D0Exact,
            RealityScope::NoClaim,
            FlagSet::new(),
        );
        let (e1, e2) = (
            ClaimProduct::combine(ClaimKind::Proof, &[a.clone(), b.clone()]).unwrap_err(),
            ClaimProduct::combine(ClaimKind::Proof, &[b, a]).unwrap_err(),
        );
        assert_eq!(e1.code, RefusalCode::FrobRef881);
        assert_eq!(e1, e2);
        assert_eq!(
            ClaimProduct::combine(ClaimKind::KnownAnswer, &[])
                .unwrap_err()
                .code,
            RefusalCode::FrobRef802
        );
    }

    #[test]
    fn combine_is_order_independent() {
        let quantifiers = QuantifierPrefix(vec![
            QuantifierBinder::exists("policy"),
            QuantifierBinder::for_all("world"),
        ]);
        prop::check("combine_is_order_independent", 10_000, |draws| {
            let count = draws.u64_range(0, 1, 6);
            let mut parts: Vec<_> = (0..count)
                .map(|part| rand_part(draws, part, &quantifiers))
                .collect();
            let kind = KINDS[draws.u64_range(1, 0, KINDS.len() as u64 - 1) as usize];
            let min_class = parts.iter().map(ClaimProduct::class).min().unwrap();
            let expected_class = if kind == ClaimKind::Proof {
                min_class
            } else {
                min_class.min(EvidenceClass::Tested)
            };
            let expected_det = parts.iter().map(ClaimProduct::determinism).min().unwrap();
            let product = ClaimProduct::combine(kind, &parts).map_err(|err| err.to_string())?;
            if (product.class(), product.determinism()) != (expected_class, expected_det) {
                return Err(format!(
                    "expected ({expected_class:?}, {expected_det:?}), got ({:?}, {:?})",
                    product.class(),
                    product.determinism(),
                ));
            }
            condition_union_matches(&product, &parts)?;
            for i in (1..parts.len()).rev() {
                parts.swap(i, draws.u64_range(2, 0, i as u64) as usize);
            }
            let permuted = ClaimProduct::combine(kind, &parts).map_err(|err| err.to_string())?;
            if product != permuted {
                return Err("product changed after permuting its parts".into());
            }
            Ok(())
        });
    }

    fn condition_union_matches(
        product: &ClaimProduct,
        parts: &[ClaimProduct],
    ) -> Result<(), String> {
        let expected: BTreeSet<_> = parts
            .iter()
            .flat_map(|part| part.conditions().iter().copied())
            .collect();
        if product.conditions().iter().eq(expected.iter()) {
            Ok(())
        } else {
            Err(format!(
                "expected condition union {expected:?}, got {:?}",
                product.conditions()
            ))
        }
    }

    #[test]
    fn condition_union_rejects_planted_flags() {
        let leaf = |flags: &[ConditionFlag]| {
            ClaimProduct::estimated(
                ClaimKind::Fidelity,
                InputRef::new(hash_blob(b"card"), "/card"),
                Scope::default(),
                TierMeet::Static,
                DetClass::D0Exact,
                RealityScope::NoClaim,
                FlagSet::from_flags(flags.iter().copied()),
            )
        };
        for parts in [
            [leaf(&[]), leaf(&[])],
            [leaf(&[FLAGS[0]]), leaf(&[FLAGS[1]])],
        ] {
            let mut product = ClaimProduct::combine(ClaimKind::Fidelity, &parts).unwrap();
            condition_union_matches(&product, &parts).unwrap();
            product.conditions = FlagSet::from_flags(FLAGS);
            assert!(condition_union_matches(&product, &parts).is_err());
        }
    }

    #[test]
    fn tier_meet_of_two_fast_tiers_is_both() {
        let (cpu, metal) = (
            TierMeet::fast(FastTier::BatchCpu),
            TierMeet::fast(FastTier::GpuMetal),
        );
        let both = cpu.meet(&metal);
        assert_eq!(both, metal.meet(&cpu));
        assert_eq!(both.to_string(), "batch-cpu+gpu-metal");
        assert!(both.is_provisional());
        assert_eq!(TierMeet::Referee.meet(&metal), metal);
        assert!(TierMeet::Referee.meet(&metal).is_provisional());
    }

    #[test]
    fn static_is_neutral() {
        for t in [
            TierMeet::Static,
            TierMeet::Referee,
            TierMeet::fast(FastTier::BatchCpu),
            TierMeet::fast(FastTier::GpuCuda),
            TierMeet::fast(FastTier::GpuMetal),
        ] {
            assert_eq!(TierMeet::Static.meet(&t), t);
            assert_eq!(t.meet(&TierMeet::Static), t);
        }
    }

    #[test]
    fn doorway_constructors_force_no_claim_when_origin_label_is_set() {
        let input = InputRef::new(hash_blob(b"syn"), "/syn");
        let calibrated = RealityScope::CalibratedFamily("real-track".into());
        for flag in [
            ConditionFlag::OriginSynthetic,
            ConditionFlag::OriginDevelopmentOracle,
        ] {
            let conds = FlagSet::from_flags([flag]);
            // `tested`, `proof_certified`, and `proof_proved` delegate directly to `leaf_with_class`.
            let tested = ClaimProduct::leaf_with_class(
                ClaimKind::Reality,
                EvidenceClass::Tested,
                input.clone(),
                Scope::default(),
                TierMeet::Referee,
                DetClass::D0Exact,
                calibrated.clone(),
                conds.clone(),
            );
            assert_eq!(tested.class(), EvidenceClass::Tested);
            assert_eq!(tested.reality(), &RealityScope::NoClaim);

            let cert = ClaimProduct::leaf_with_class(
                ClaimKind::Proof,
                EvidenceClass::Certified,
                input.clone(),
                Scope::default(),
                TierMeet::Static,
                DetClass::D0Exact,
                calibrated.clone(),
                conds.clone(),
            );
            assert_eq!(cert.class(), EvidenceClass::Certified);
            assert_eq!(cert.reality(), &RealityScope::NoClaim);

            let proved = ClaimProduct::leaf_with_class(
                ClaimKind::Proof,
                EvidenceClass::Proved,
                input.clone(),
                Scope::default(),
                TierMeet::Static,
                DetClass::D0Exact,
                calibrated.clone(),
                conds,
            );
            assert_eq!(proved.class(), EvidenceClass::Proved);
            assert_eq!(proved.reality(), &RealityScope::NoClaim);
        }
    }
}
