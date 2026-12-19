//! Closed catalogue of auditor rejection rule identifiers (`RuleId`) for `frob-cert` (N12-02).
//!
//! Every rejection returned by the auditor names a `RuleId` from this closed enum,
//! formatted as a dotted ASCII identifier `<area>.<rule>`.

use std::fmt;

use crate::limits::{
    REFUSAL_ARITHMETIC_MALFORMED, RULE_INPUT_UNREADABLE, RULE_JSON_BOM, RULE_JSON_DUPLICATE_KEY,
    RULE_JSON_ESCAPE, RULE_JSON_KEY_ORDER, RULE_JSON_SYNTAX, RULE_JSON_WHITESPACE,
    RULE_KIND_UNKNOWN, RULE_LIMITS_EXCEEDED, RULE_NUM_FLOAT_IN_BUNDLE, RULE_NUM_INT_FORM,
    RULE_NUM_INT_RANGE, RULE_NUM_RATIONAL_FORM,
};

pub const REFUSAL_UNKNOWN_PROOF_KIND: &str = "FROB-REF-823";
pub const REFUSAL_QUERY_MISMATCH: &str = "FROB-REF-826";
pub const REFUSAL_SIDE_OR_FIELD: &str = "FROB-REF-829";
pub const REFUSAL_FLAG_VIOLATION: &str = "FROB-REF-833";
pub const REFUSAL_CLASS_ABOVE_CAP: &str = "FROB-REF-834";

pub const REPAIRS_QUERY_MISMATCH: &[&str] = &[
    "offer the bundle for the query it was made for",
    "re-derive for the new query",
];
pub const REPAIRS_SIDE_OR_FIELD: &[&str] = &[
    "re-emit with the typed field or the missing sub-certificate",
    "drop the cell to unresolved",
];
pub const REPAIRS_FLAG_VIOLATION: &[&str] = &[];
pub const REPAIRS_UNKNOWN_KIND: &[&str] =
    &["re-emit with a registered kind", "upgrade the auditor"];
pub const REPAIRS_DISABLED_KIND: &[&str] = &[
    "re-derive with another registered kind",
    "report the cell Tested",
];
pub const REPAIRS_CLASS_ABOVE_CAP: &[&str] = &[
    "restate the result at or below the kind's class cap",
    "re-derive using a proof kind whose cap covers the claimed class",
];

macro_rules! define_rules {
    ($($variant:ident => ($name:expr, $refusal:expr)),* $(,)?) => {
        /// Closed enum of every rule identifier the auditor may emit.
        ///
        /// ```compile_fail
        /// use frob_cert::kinds::rules::RuleId;
        /// let _r: RuleId = RuleId("custom.invented");
        /// ```
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum RuleId { $($variant,)* }

        /// Complete compiled catalogue of every `RuleId` the auditor can return.
        pub const RULE_CATALOGUE: &[RuleId] = &[$(RuleId::$variant,)*];

        impl RuleId {
            /// Dotted ASCII `<area>.<rule>` string representation.
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $name,)* }
            }

            /// Default refusal code associated with this rule identifier, if any.
            pub const fn refusal_code(self) -> Option<&'static str> {
                match self { $(Self::$variant => $refusal,)* }
            }
        }
    };
}

const UK: Option<&str> = Some(REFUSAL_UNKNOWN_PROOF_KIND);
const QM: Option<&str> = Some(REFUSAL_QUERY_MISMATCH);
const SF: Option<&str> = Some(REFUSAL_SIDE_OR_FIELD);
const FL: Option<&str> = Some(REFUSAL_FLAG_VIOLATION);
const CC: Option<&str> = Some(REFUSAL_CLASS_ABOVE_CAP);
const NM: Option<&str> = Some(REFUSAL_ARITHMETIC_MALFORMED);

define_rules! {
    InputUnreadable => (RULE_INPUT_UNREADABLE, None),
    JsonSyntax => (RULE_JSON_SYNTAX, None),
    JsonBom => (RULE_JSON_BOM, None),
    JsonDuplicateKey => (RULE_JSON_DUPLICATE_KEY, None),
    JsonKeyOrder => (RULE_JSON_KEY_ORDER, None),
    JsonWhitespace => (RULE_JSON_WHITESPACE, None),
    JsonEscape => (RULE_JSON_ESCAPE, None),
    SchemaUnknown => ("schema.unknown", None),
    SchemaMissingField => ("schema.missing-field", None),
    SchemaUnknownField => ("schema.unknown-field", None),
    SchemaFieldType => ("schema.field-type", None),
    SchemaReviewMissing => ("schema.review-missing", None),
    HashMismatch => ("hash.mismatch", None),
    HashEquationsDigest => ("hash.equations-digest", None),
    HashMerkleRoot => ("hash.merkle-root", None),
    HashMerkleDuplicate => ("hash.merkle-duplicate", None),
    KindUnknown => (RULE_KIND_UNKNOWN, UK),
    KindVersionUnknown => ("kind.version-unknown", UK),
    KindOutOfScope => ("kind.out-of-scope", UK),
    KindDisabled => ("kind.disabled", UK),
    QueryMismatch => ("query.mismatch", QM),
    QueryDigestMismatch => ("query.digest-mismatch", QM),
    QueryPrefix => ("query.prefix", QM),
    QueryDomain => ("query.domain", QM),
    QueryAssumptions => ("query.assumptions", QM),
    QueryPolicyClass => ("query.policy-class", QM),
    SideMissing => ("side.missing", SF),
    SideEquationsMissing => ("side.equations-missing", SF),
    SideConditionMissing => ("side.condition-missing", SF),
    SideConditionRejected => ("side.condition-rejected", SF),
    FieldType => ("field.type", SF),
    FieldUnitsMismatch => ("field.units-mismatch", SF),
    FieldFrameMismatch => ("field.frame-mismatch", SF),
    FieldPortOrder => ("field.port-order", SF),
    ClaimMinimumUnbounded => ("claim.minimum-unbounded", None),
    ClaimMassWithoutWeighting => ("claim.mass-without-weighting", None),
    NumFloatInBundle => (RULE_NUM_FLOAT_IN_BUNDLE, NM),
    NumIntRange => (RULE_NUM_INT_RANGE, NM),
    NumIntForm => (RULE_NUM_INT_FORM, NM),
    NumRationalForm => (RULE_NUM_RATIONAL_FORM, NM),
    NumIntervalDecl => ("num.interval-decl", NM),
    LimitsExceeded => (RULE_LIMITS_EXCEEDED, None),
    ClassAboveKindCap => ("class.above-kind-cap", CC),
    ClassAboveInput => ("class.above-input", CC),
    ClassNoReceipt => ("class.no-receipt", CC),
    FlagsMissing => ("flags.missing", FL),
    FlagsTrue => ("flags.true", FL),
    PolyIdentityCheckFailed => ("poly-identity.check-failed", SF),
    RationalLdltCheckFailed => ("rational-ldlt.check-failed", None),
    IntervalBoxCheckFailed => ("interval-box.check-failed", SF),
    IntervalRootCheckFailed => ("interval-root.check-failed", None),
    TaylorBoxCheckFailed => ("taylor-box.check-failed", None),
    SosGramCheckFailed => ("sos-gram.check-failed", None),
    LpFarkasCheckFailed => ("lp-farkas.check-failed", SF),
    LpFarkasBoundsQuery => ("lp-farkas.bounds-query", SF),
    LpFarkasSeparation => ("lp-farkas.separation", SF),
    LpFarkasAuthority => ("lp-farkas.authority", SF),
    ConicFarkasCheckFailed => ("conic-farkas.check-failed", None),
    LpPrimalCheckFailed => ("lp-primal.check-failed", SF),
    LpPrimalBoundsQuery => ("lp-primal.bounds-query", SF),
    LpPrimalBalance => ("lp-primal.balance", SF),
    LpPrimalMomentX => ("lp-primal.moment-x", SF),
    LpPrimalMomentY => ("lp-primal.moment-y", SF),
    LpPrimalForceBounds => ("lp-primal.force-bounds", SF),
    LpPrimalAuthority => ("lp-primal.authority", SF),
    LawClassKind => ("law.class-kind", SF),
    LawArgumentsArrive => ("law.arguments-arrive", SF),
    LawConvexityNamed => ("law.convexity-named", SF),
    LawMultilinear => ("law.multilinear", SF),
    LawPresent => ("law.present", SF),
    FiniteGameCheckFailed => ("finite-game.check-failed", SF),
    TraceWitnessCheckFailed => ("trace-witness.check-failed", None),
    PartitionCheckFailed => ("partition.check-failed", None),
    MonotoneTransportCheckFailed => ("monotone-transport.check-failed", None),
    SymmetryTransportCheckFailed => ("symmetry-transport.check-failed", None),
    CompositionCheckFailed => ("composition.check-failed", None),
    MonomialProductCheckFailed => ("monomial-product.check-failed", None),
    ComplexConnectivityCheckFailed => ("complex-connectivity.check-failed", None),
    TubeInclusionCheckFailed => ("tube-inclusion.check-failed", None),
    RewriteTraceCheckFailed => ("rewrite-trace.check-failed", None),
    OrbitCountCheckFailed => ("orbit-count.check-failed", None),
    GroupEnumerationCheckFailed => ("group-enumeration.check-failed", None),
    EnergyBudgetCheckFailed => ("energy-budget.check-failed", None),
    AliasPairCheckFailed => ("alias-pair.check-failed", None),
    ProductUnreachableCheckFailed => ("product-unreachable.check-failed", None),
    AlphaRootCheckFailed => ("alpha-root.check-failed", None),
    LeanCapsuleCheckFailed => ("lean-capsule.check-failed", None),
    SampleCoverageCheckFailed => ("sample-coverage.check-failed", None),
    WeightPatchAuditCheckFailed => ("weight-patch-audit.check-failed", None),
}

impl RuleId {
    /// The `<area>` prefix before the `.` separator.
    pub fn area(self) -> &'static str {
        let s = self.as_str();
        s.split_once('.').map_or(s, |(area, _)| area)
    }

    /// Look up a `RuleId` by its exact dotted string.
    pub fn parse(s: &str) -> Option<Self> {
        RULE_CATALOGUE.iter().copied().find(|r| r.as_str() == s)
    }
}

impl fmt::Display for RuleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
