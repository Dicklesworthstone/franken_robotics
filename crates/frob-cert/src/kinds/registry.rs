//! Closed, versioned proof-kind registry for `frob-cert` (N12-02, ADR-LEMMA-04, INV-LEMMA-04).

use std::fmt;

use crate::json::JsonValue;
use crate::kinds::rules::{
    REFUSAL_CLASS_ABOVE_CAP, REFUSAL_UNKNOWN_PROOF_KIND, REPAIRS_CLASS_ABOVE_CAP,
    REPAIRS_DISABLED_KIND, REPAIRS_UNKNOWN_KIND, RULE_CATALOGUE, RuleId,
};

#[cfg(all(feature = "registry-fixture", not(debug_assertions)))]
compile_error!("frob-cert `registry-fixture` feature is test-only and forbidden in release builds");

pub const REGISTRY_VERSION: &str = "frob.cert.kinds/1";

macro_rules! str_enum {
    ($name:ident, [$($der:ident),*], parse: $has_parse:tt, { $($var:ident => $s:expr),* $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash $(, $der)*)]
        pub enum $name { $($var),* }
        impl $name {
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$var => $s),* }
            }
            str_enum!(@parse $has_parse, $($var => $s),*);
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
    (@parse yes, $($var:ident => $s:expr),*) => {
        pub fn parse(s: &str) -> Option<Self> {
            match s { $($s => Some(Self::$var),)* _ => None }
        }
    };
    (@parse no, $($var:ident => $s:expr),*) => {};
}

str_enum!(Class, [PartialOrd, Ord], parse: yes, {
    Estimated => "Estimated", Tested => "Tested", Certified => "Certified", Proved => "Proved",
});
str_enum!(Scope, [PartialOrd, Ord], parse: yes, {
    Kernel => "kernel", Analysis => "analysis", Mission => "mission", Study => "study",
});
str_enum!(Tier, [], parse: no, {
    Solid => "S", Frontier => "F", Moonshot => "M",
});
str_enum!(KindStatus, [], parse: no, {
    Enabled => "enabled",
    DisabledPendingCause => "disabled-pending-cause",
    NotImplemented => "not-implemented",
});

macro_rules! const_getters {
    ($($field:ident : $ty:ty;)*) => {
        $(pub const fn $field(&self) -> $ty { self.$field })*
    };
}

/// One row of the closed compiled proof-kind registry (private fields, no public constructor).
///
/// ```compile_fail
/// use frob_cert::kinds::registry::{Class, KindRow, KindStatus, Scope, Tier};
/// let _row = KindRow {
///     name: "fabricated", version: 1, cap: Class::Certified, capped_by_inputs: false,
///     tier: Tier::Solid, checker_bead: "NONE", scopes: &[Scope::Mission],
///     recomputes: "none", requires_side_conditions: &[], payload_schema: "none",
///     status: KindStatus::Enabled,
/// };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindRow {
    name: &'static str,
    version: u32,
    cap: Class,
    capped_by_inputs: bool,
    tier: Tier,
    checker_bead: &'static str,
    scopes: &'static [Scope],
    recomputes: &'static str,
    requires_side_conditions: &'static [&'static str],
    payload_schema: &'static str,
    status: KindStatus,
}

impl KindRow {
    const_getters! {
        name: &'static str;
        version: u32;
        cap: Class;
        capped_by_inputs: bool;
        tier: Tier;
        checker_bead: &'static str;
        scopes: &'static [Scope];
        recomputes: &'static str;
        requires_side_conditions: &'static [&'static str];
        payload_schema: &'static str;
        status: KindStatus;
    }
    pub const fn cap_display(&self) -> &'static str {
        if self.capped_by_inputs {
            "Certified, capped by inputs"
        } else {
            self.cap.as_str()
        }
    }
    pub fn allows_scope(&self, scope: Scope) -> bool {
        self.scopes.contains(&scope)
    }
}

/// One row of the closed `claim.kind -> Scope` mapping table (private fields).
///
/// ```compile_fail
/// use frob_cert::kinds::registry::{ClaimKindScope, Scope};
/// let _row = ClaimKindScope { claim_kind: "invented", scope: Scope::Analysis, description: "none" };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaimKindScope {
    claim_kind: &'static str,
    scope: Scope,
    description: &'static str,
}

impl ClaimKindScope {
    const_getters! {
        claim_kind: &'static str;
        scope: Scope;
        description: &'static str;
    }
}

macro_rules! define_claim_scopes {
    ($($k:expr => $s:ident : $d:expr;)*) => {
        pub const CLAIM_KIND_SCOPES: &[ClaimKindScope] = &[$(
            ClaimKindScope { claim_kind: $k, scope: Scope::$s, description: $d },
        )*];
    };
}

define_claim_scopes! {
    "kernel-identity" => Kernel : "Exact algebraic or numeric kernel identity certificate (BD-027, N12-20)";
    "family-inclusion" => Mission : "Mission design-family inclusion certificate";
    "family-exclusion" => Mission : "Mission design-family exclusion certificate";
    "partition" => Mission : "Mission parameter-box partition certificate";
    "qualification-receipt" => Study : "Empirical study / qualification receipt (Tested cap, sample-coverage)";
    "analysis" => Analysis : "General model or mechanism analysis certificate";
    "card-instance" => Analysis : "Theorem-card instance certificate (e.g., T-19 inertia, T-38)";
    "law-convexity" => Analysis : "Per-law contact/joint potential convexity certificate (LawConvexity, N12-51 / T-08)";
    "energy-budget" => Analysis : "Mechanism energy-budget analysis certificate (N12-17 / T-28)";
    "theorem-card" => Analysis : "Sealed theorem-card proof certificate (e.g., lean-capsule, BD-381)";
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckVerdict {
    Accept,
    Reject {
        rule: RuleId,
        refusal: Option<&'static str>,
        repairs: &'static [&'static str],
        message: String,
    },
    Unsupported {
        kind: String,
        version: u32,
        message: String,
    },
}

impl CheckVerdict {
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::Reject { .. } => "reject",
            Self::Unsupported { .. } => "unsupported",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeOutcome {
    pub scope: Option<Scope>,
    pub scope_check: &'static str,
    pub cap_check: &'static str,
    pub verdict: CheckVerdict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckOutcome {
    pub verdict: CheckVerdict,
    pub path: String,
    pub recomputed_values: Option<JsonValue>,
}

pub trait Checker: Send + Sync {
    fn kind(&self) -> &'static str;
    fn version(&self) -> u32;
    fn check(&self, payload: &JsonValue) -> CheckVerdict;
    fn check_bundle(
        &self,
        bundle: &crate::schema::Bundle,
        _limits: &crate::limits::Limits,
    ) -> CheckOutcome {
        CheckOutcome {
            verdict: self.check(&bundle.proof.payload),
            path: "proof.payload".into(),
            recomputed_values: None,
        }
    }
}

const SCOPE_MISSION: &[Scope] = &[Scope::Mission];
const SCOPE_MISSION_STUDY: &[Scope] = &[Scope::Mission, Scope::Study];
const SCOPE_KERNEL_ANALYSIS: &[Scope] = &[Scope::Kernel, Scope::Analysis];
const SCOPE_KERNEL_ANALYSIS_MISSION: &[Scope] = &[Scope::Kernel, Scope::Analysis, Scope::Mission];

#[cfg(feature = "registry-fixture")]
const ALPHA_ROOT_STATUS: KindStatus = KindStatus::DisabledPendingCause;
#[cfg(not(feature = "registry-fixture"))]
const ALPHA_ROOT_STATUS: KindStatus = KindStatus::NotImplemented;

macro_rules! define_registry {
    ($($name:expr => ($cap:ident, $cbi:expr, $tier:ident, $bead:expr, $scopes:expr, $side:expr, $status:expr, $recomp:expr);)*) => {
        pub const REGISTRY: &[KindRow] = &[$(KindRow {
            name: $name,
            version: 1,
            cap: Class::$cap,
            capped_by_inputs: $cbi,
            tier: Tier::$tier,
            checker_bead: $bead,
            scopes: $scopes,
            recomputes: $recomp,
            requires_side_conditions: $side,
            payload_schema: concat!("frob.cert.payload.", $name, "/1"),
            status: $status,
        },)*];
    };
}

define_registry! {
    "poly-identity" => (Certified, false, Solid, "BD-027", SCOPE_KERNEL_ANALYSIS, &[], KindStatus::Enabled, "Normal-form equality of two polynomial expressions over Q");
    "rational-ldlt" => (Certified, false, Solid, "BD-027", SCOPE_KERNEL_ANALYSIS, &[], KindStatus::Enabled, "Exact LDL^T with positive pivots");
    "interval-box" => (Certified, false, Frontier, "BD-132", SCOPE_MISSION, &[], KindStatus::Enabled, "Outward-rounded enclosure of a constraint over a box (split set at most six parameters)");
    "interval-root" => (Certified, false, Frontier, "N12-16", SCOPE_KERNEL_ANALYSIS, &[], KindStatus::NotImplemented, "Existence and uniqueness of a root in a box");
    "taylor-box" => (Certified, false, Frontier, "N12-16", SCOPE_MISSION, &[], KindStatus::NotImplemented, "The enclosure of a constraint over a box by a Taylor model: remainder bound and range");
    "sos-gram" => (Certified, false, Frontier, "N12-16", SCOPE_MISSION, &[], KindStatus::NotImplemented, "Nonnegativity of a polynomial on a box: exact polynomial identity of a rational Gram matrix and multipliers, and PSD by LDL^T over Q");
    "lp-farkas" => (Certified, false, Solid, "BD-132", SCOPE_MISSION, &[], KindStatus::Enabled, "Exact A^T y and box support using force floors and capacities; strict fixed-RHS separation or affine-RHS interval endpoint gaps with open/closed boundary checks");
    "conic-farkas" => (Certified, false, Frontier, "N12-16", SCOPE_MISSION, &[], KindStatus::NotImplemented, "M^T y in the dual second-order cone by exact squaring; strict separation");
    "lp-primal" => (Certified, false, Solid, "BD-132", SCOPE_MISSION, &[], KindStatus::Enabled, "An explicit static witness against the primitive equations at every vertex, with the convexity or monotonicity argument named");
    "finite-game" => (Certified, false, Solid, "BD-132", SCOPE_MISSION, &[], KindStatus::Enabled, "A policy table against every world and error vertex; equal histories receive equal commands");
    "trace-witness" => (Tested, false, Solid, "BD-132", SCOPE_MISSION, &[], KindStatus::NotImplemented, "Format and digest of a replayed execution");
    "partition" => (Certified, false, Solid, "BD-132", SCOPE_MISSION, &["cell-certificates"], KindStatus::NotImplemented, "That the listed cells cover the claimed region, interiors disjoint, and that each carries its own certificate");
    "monotone-transport" => (Certified, false, Frontier, "N12-14", SCOPE_MISSION, &["source-certificate"], KindStatus::NotImplemented, "A recorded monotonicity or polarity implication between two cells or two assumption sets");
    "symmetry-transport" => (Certified, false, Frontier, "N12-14", SCOPE_MISSION, &["source-certificate"], KindStatus::NotImplemented, "The exact images of a verdict under a signed permutation, with invariance of the mission, world set, and observation map");
    "composition" => (Certified, false, Frontier, "N12-14", SCOPE_MISSION, &["stage-certificates"], KindStatus::NotImplemented, "Each end-set subset entry-set inclusion of a chain of stage contracts; no clock or resource spent twice");
    "monomial-product" => (Certified, false, Frontier, "N12-14", SCOPE_MISSION, &[], KindStatus::NotImplemented, "The monomial screen in exponent coordinates, with a cell's box bounds entered as constraints");
    "complex-connectivity" => (Certified, false, Solid, "N12-15", SCOPE_KERNEL_ANALYSIS, &[], KindStatus::NotImplemented, "A path inside the inner complex, or component labels of the outer complex");
    "tube-inclusion" => (Certified, false, Moonshot, "N12-19", SCOPE_KERNEL_ANALYSIS, &[], KindStatus::NotImplemented, "The tube inclusion for every cell and enabled guard of a table");
    "rewrite-trace" => (Certified, false, Frontier, "N12p2-02", SCOPE_KERNEL_ANALYSIS, &[], KindStatus::NotImplemented, "Replay of a class-E rule trace from source to target");
    "orbit-count" => (Certified, false, Solid, "N12-18", SCOPE_KERNEL_ANALYSIS, &[], KindStatus::NotImplemented, "Orbit representatives and counts");
    "group-enumeration" => (Certified, false, Frontier, "N12-18", SCOPE_KERNEL_ANALYSIS, &[], KindStatus::NotImplemented, "The subgroup lattice of a small group");
    "energy-budget" => (Certified, true, Solid, "N12-17", SCOPE_KERNEL_ANALYSIS_MISSION, &[], KindStatus::NotImplemented, "The energy-budget inequality with its error bounds and its list of sources");
    "alias-pair" => (Certified, false, Solid, "BD-132", SCOPE_MISSION, &[], KindStatus::Enabled, "Two exact replays with identical packet histories and disjoint success sets");
    "product-unreachable" => (Certified, false, Frontier, "N12-17", SCOPE_MISSION, &[], KindStatus::NotImplemented, "Exact case analysis or enclosure of a product model's outcome pairs");
    "alpha-root" => (Certified, false, Moonshot, "N12p1-01", SCOPE_KERNEL_ANALYSIS, &["smale-assumption"], ALPHA_ROOT_STATUS, "The alpha bound of a rational point, with Smale's theorem as a named assumption");
    "lean-capsule" => (Proved, false, Frontier, "BD-381", SCOPE_KERNEL_ANALYSIS, &["sealed-capsule"], KindStatus::NotImplemented, "The hash of a sealed FrankenLean capsule and the statement it proves; the capsule is checked by fln");
    "sample-coverage" => (Tested, false, Solid, "N12-13", SCOPE_MISSION_STUDY, &[], KindStatus::NotImplemented, "The arithmetic of a recorded study (counts, e-values, spent alpha). Never a proof");
    "weight-patch-audit" => (Tested, false, Frontier, "UWSP-04", SCOPE_MISSION_STUDY, &[], KindStatus::Enabled, "Exact rational edit sparsity, outward-rounded leakage/symmetry/ULP interval bounds, paired betting e-process product, lineage Merkle root, and interim stage honesty");
}

pub fn enabled_kinds() -> Vec<(&'static str, u32)> {
    REGISTRY
        .iter()
        .filter(|r| r.status == KindStatus::Enabled)
        .map(|r| (r.name, r.version))
        .collect()
}

pub fn lookup(kind: &str) -> Option<&'static KindRow> {
    REGISTRY.iter().find(|r| r.name == kind)
}

pub fn lookup_version(kind: &str, version: u32) -> Option<&'static KindRow> {
    REGISTRY
        .iter()
        .find(|r| r.name == kind && r.version == version)
}

fn reject_kind(rule: RuleId, repairs: &'static [&'static str], message: String) -> CheckVerdict {
    CheckVerdict::Reject {
        rule,
        refusal: Some(REFUSAL_UNKNOWN_PROOF_KIND),
        repairs,
        message,
    }
}

pub fn scope_for_claim_kind(claim_kind: &str) -> Result<Scope, CheckVerdict> {
    CLAIM_KIND_SCOPES
        .iter()
        .find(|e| e.claim_kind == claim_kind)
        .map(|e| e.scope)
        .ok_or_else(|| {
            reject_kind(
                RuleId::KindOutOfScope,
                REPAIRS_UNKNOWN_KIND,
                format!("claim.kind {claim_kind:?} is not in the closed claim-kind scope table"),
            )
        })
}

pub fn check_class_cap(row: &KindRow, claimed: Class) -> Result<(), CheckVerdict> {
    if claimed > row.cap {
        return Err(CheckVerdict::Reject {
            rule: RuleId::ClassAboveKindCap,
            refusal: Some(REFUSAL_CLASS_ABOVE_CAP),
            repairs: REPAIRS_CLASS_ABOVE_CAP,
            message: format!(
                "claim class {} exceeds cap {} of proof kind {} v{}",
                claimed.as_str(),
                row.cap.as_str(),
                row.name,
                row.version
            ),
        });
    }
    Ok(())
}

#[cfg(feature = "planted")]
struct ShortcutAcceptOnHashesMutant;
#[cfg(feature = "planted")]
impl Checker for ShortcutAcceptOnHashesMutant {
    fn kind(&self) -> &'static str {
        "<shortcut-accept-on-hashes-mutant>"
    }
    fn version(&self) -> u32 {
        0
    }
    fn check(&self, _payload: &JsonValue) -> CheckVerdict {
        CheckVerdict::Accept
    }
}
#[cfg(feature = "planted")]
static SHORTCUT_ACCEPT_ON_HASHES_MUTANT: ShortcutAcceptOnHashesMutant =
    ShortcutAcceptOnHashesMutant;

pub fn dispatch(
    kind: &str,
    version: u32,
    scope: Scope,
) -> Result<&'static dyn Checker, CheckVerdict> {
    dispatch_in_table(REGISTRY, kind, version, scope)
}

fn find_row(
    rows: &'static [KindRow],
    kind: &str,
    version: u32,
) -> Result<&'static KindRow, CheckVerdict> {
    if !rows.iter().any(|r| r.name == kind) {
        return Err(reject_kind(
            RuleId::KindUnknown,
            REPAIRS_UNKNOWN_KIND,
            format!("unknown proof kind {kind:?} not in {REGISTRY_VERSION}"),
        ));
    }
    rows.iter()
        .find(|r| r.name == kind && r.version == version)
        .ok_or_else(|| {
            reject_kind(
                RuleId::KindVersionUnknown,
                REPAIRS_UNKNOWN_KIND,
                format!("proof kind {kind:?} has no version {version} in {REGISTRY_VERSION}"),
            )
        })
}

fn dispatch_in_table(
    rows: &'static [KindRow],
    kind: &str,
    version: u32,
    scope: Scope,
) -> Result<&'static dyn Checker, CheckVerdict> {
    #[cfg(feature = "planted")]
    if !rows.iter().any(|r| r.name == kind)
        && crate::planted!(crate::planted::CATALOG, "shortcut-accept-on-hashes")
    {
        return Ok(&SHORTCUT_ACCEPT_ON_HASHES_MUTANT);
    }
    let row = find_row(rows, kind, version)?;
    if !row.allows_scope(scope) {
        return Err(reject_kind(
            RuleId::KindOutOfScope,
            REPAIRS_UNKNOWN_KIND,
            format!(
                "proof kind {} v{} is not permitted under scope {}",
                row.name,
                row.version,
                scope.as_str()
            ),
        ));
    }
    match (row.status, row.name, row.version) {
        (KindStatus::DisabledPendingCause, _, _) => Err(reject_kind(
            RuleId::KindDisabled,
            REPAIRS_DISABLED_KIND,
            format!(
                "proof kind {} v{} is disabled pending cause investigation",
                row.name, row.version
            ),
        )),
        (KindStatus::NotImplemented, _, _) => Err(CheckVerdict::Unsupported {
            kind: row.name.into(),
            version: row.version,
            message: format!(
                "proof kind {} v{} is registered (checker {}) but not implemented in this build",
                row.name, row.version, row.checker_bead
            ),
        }),
        (KindStatus::Enabled, "poly-identity", 1) => Ok(&super::poly_identity::CHECKER),
        (KindStatus::Enabled, "rational-ldlt", 1) => Ok(&super::rational_ldlt::CHECKER),
        (KindStatus::Enabled, "interval-box", 1) => Ok(&super::interval_box::CHECKER),
        (KindStatus::Enabled, "finite-game", 1) => Ok(&super::finite_game::CHECKER),
        (KindStatus::Enabled, "alias-pair", 1) => Ok(&super::alias_pair::CHECKER),
        (KindStatus::Enabled, "lp-farkas", 1) => Ok(&super::lp_farkas::CHECKER),
        (KindStatus::Enabled, "lp-primal", 1) => Ok(&super::lp_primal::CHECKER),
        (KindStatus::Enabled, "weight-patch-audit", 1) => Ok(&super::weight_patch_audit::CHECKER),
        (KindStatus::Enabled, _, _) => Err(CheckVerdict::Unsupported {
            kind: row.name.into(),
            version: row.version,
            message: format!(
                "proof kind {} v{} enabled without compiled checker",
                row.name, row.version
            ),
        }),
    }
}

pub fn probe(kind: &str, version: u32, claim_kind: &str, claimed_class: Class) -> ProbeOutcome {
    let out = |scope, scope_check, cap_check, verdict| ProbeOutcome {
        scope,
        scope_check,
        cap_check,
        verdict,
    };
    if lookup(kind).is_none()
        && crate::planted!(crate::planted::CATALOG, "shortcut-accept-on-hashes")
    {
        return out(None, "skipped", "skipped", CheckVerdict::Accept);
    }
    let row = match find_row(REGISTRY, kind, version) {
        Ok(r) => r,
        Err(v) => return out(None, "not-reached", "not-reached", v),
    };
    let scope = match scope_for_claim_kind(claim_kind) {
        Ok(s) => s,
        Err(v) => return out(None, "fail", "not-reached", v),
    };
    if !row.allows_scope(scope) {
        return out(
            Some(scope),
            "fail",
            "not-reached",
            reject_kind(
                RuleId::KindOutOfScope,
                REPAIRS_UNKNOWN_KIND,
                format!(
                    "proof kind {} v{} is not permitted under claim.kind {} (scope {})",
                    row.name,
                    row.version,
                    claim_kind,
                    scope.as_str()
                ),
            ),
        );
    }
    if let Err(v) = check_class_cap(row, claimed_class) {
        return out(Some(scope), "pass", "fail", v);
    }
    let verdict = dispatch(kind, version, scope).map_or_else(|v| v, |_| CheckVerdict::Accept);
    out(Some(scope), "pass", "pass", verdict)
}

/// Deterministically render `docs/registries/cert-kinds.md` from the compiled `const` tables.
pub fn render_registry_markdown() -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "# FrankenRobotics Certificate Proof-Kind Registry\n\n\
         - **Registry version:** `{REGISTRY_VERSION}`\n\
         - **Registered proof kinds:** `{}`\n\
         - **Enabled checkers in this build:** `{}`\n\
         - **Determinism class:** `D0`\n\
         - **Authority:** Generated directly from `crates/frob-cert/src/kinds/registry.rs` (`cargo run -p frob-cert --example kind_registry -- --doc`). Do not edit by hand.\n\n\
         ## 1. Proof Kinds\n\n\
         | Kind | Version | Cap | Tier | Scope | Status | Checker | Side Conditions | What the auditor recomputes |\n\
         |---|---:|---|---|---|---|---|---|---|",
        REGISTRY.len(),
        enabled_kinds().len(),
    );
    for row in REGISTRY {
        let scopes: Vec<&str> = row.scopes.iter().map(|s| s.as_str()).collect();
        let side = if row.requires_side_conditions.is_empty() {
            "-".into()
        } else {
            row.requires_side_conditions.join(", ")
        };
        let _ = writeln!(
            out,
            "| `{}` | {} | {} | {} | {} | `{}` | {} | {} | {} |",
            row.name,
            row.version,
            row.cap_display(),
            row.tier.as_str(),
            scopes.join(", "),
            row.status.as_str(),
            row.checker_bead,
            side,
            row.recomputes,
        );
    }
    out.push_str(
        "\n## 2. Closed Claim-Kind Scope Table\n\n\
         Every bundle's `claim.kind` must appear in this closed table; any unlisted `claim.kind` is rejected with `kind.out-of-scope` (`FROB-REF-823`).\n\n\
         | `claim.kind` | Scope | Meaning |\n|---|---|---|\n",
    );
    for e in CLAIM_KIND_SCOPES {
        let _ = writeln!(
            out,
            "| `{}` | `{}` | {} |",
            e.claim_kind,
            e.scope.as_str(),
            e.description
        );
    }
    out.push_str(
        "\n## 3. Closed Rule Identifier Catalogue\n\n\
         Every rejection names a `RuleId` from this closed catalogue (`<area>.<rule>`).\n\n\
         | `RuleId` | Area | Refusal Code |\n|---|---|---|\n",
    );
    for &rule in RULE_CATALOGUE {
        let _ = writeln!(
            out,
            "| `{}` | `{}` | {} |",
            rule.as_str(),
            rule.area(),
            rule.refusal_code().unwrap_or("-")
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    static DISABLED: &[KindRow] = &[KindRow {
        name: "fixture-disabled-kind",
        version: 1,
        cap: Class::Certified,
        capped_by_inputs: false,
        tier: Tier::Solid,
        checker_bead: "FIXTURE",
        scopes: SCOPE_KERNEL_ANALYSIS,
        recomputes: "synthetic disabled row fixture",
        requires_side_conditions: &[],
        payload_schema: "frob.cert.payload.fixture/1",
        status: KindStatus::DisabledPendingCause,
    }];
    #[test]
    fn disabled_kind_rejects_in_table() {
        let err = dispatch_in_table(DISABLED, "fixture-disabled-kind", 1, Scope::Kernel)
            .err()
            .expect("disabled row must reject");
        assert!(matches!(
            err,
            CheckVerdict::Reject {
                rule: RuleId::KindDisabled,
                refusal: Some(REFUSAL_UNKNOWN_PROOF_KIND),
                repairs,
                ..
            } if repairs == REPAIRS_DISABLED_KIND
        ));
    }
}
