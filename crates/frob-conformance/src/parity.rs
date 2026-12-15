//! G2 comparison results and the non-optional recorder check (N38a-05).
//! A comparison has no selectable claim. Real-world evidence has its own type.

pub mod graph;
pub mod process;

use crate::control_runner::ControlEval;
use crate::oracles::{self, OracleRegister, Posture};
use crate::reasons::HarnessReason;
use crate::register::record::{RecordHookContext, RecordHookRefusal};
use crate::register::{Claim, Status};
use crate::tiers::{Ctx, Measured, Outcome, Tier};
use frob_core::canon::{CanonError, Canonical, Value};
use frob_core::evidence::ClaimKind;
use frob_core::testkit::CmpOp;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParityStatus {
    Oracle,
    PublishedAnchor,
    Synthetic,
    DevelopmentOracle,
}

impl ParityStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Oracle => "oracle",
            Self::PublishedAnchor => "published-anchor",
            Self::Synthetic => "synthetic",
            Self::DevelopmentOracle => "development-oracle",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        [
            Self::Oracle,
            Self::PublishedAnchor,
            Self::Synthetic,
            Self::DevelopmentOracle,
        ]
        .into_iter()
        .find(|v| v.as_str() == s)
    }
}

/// Provenance included in the hash of each comparison measurement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparison {
    oracle: String,
    pin: String,
    fixture: String,
    status: ParityStatus,
}

impl Comparison {
    pub fn new(
        status: ParityStatus,
        oracle: impl Into<String>,
        pin: impl Into<String>,
        fixture: impl Into<String>,
    ) -> Result<Self, &'static str> {
        let c = Self {
            status,
            oracle: oracle.into(),
            pin: pin.into(),
            fixture: fixture.into(),
        };
        for field in [&c.oracle, &c.pin, &c.fixture] {
            if field.trim().is_empty() || field.chars().any(char::is_control) {
                return Err("expected nonempty single-line oracle, pin and fixture");
            }
        }
        Ok(c)
    }
    pub const fn status(&self) -> ParityStatus {
        self.status
    }

    pub fn describe(&self, tolerance: &str, met: bool) -> String {
        let verb = if met { "matches" } else { "does not match" };
        format!(
            "claim=parity status={} {verb} {} at {} within {tolerance} on {}",
            self.status.as_str(),
            self.oracle,
            self.pin,
            self.fixture
        )
    }
}

impl Canonical for Comparison {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("fixture", &self.fixture)?;
            o.str("oracle", &self.oracle)?;
            o.str("pin", &self.pin)?;
            o.str("status", self.status.as_str())?;
            Ok(())
        })
    }
}

/// A measured comparison cannot be promoted by changing a flag or converting it.
///
/// no_reality_conversion
/// ```compile_fail,E0308
/// use frob_conformance::parity::ParityResult;
/// use frob_core::evidence::{Evidence, RealityClaim};
/// type RealityRecord = Evidence<RealityClaim>;
/// fn promote(p: ParityResult) -> RealityRecord { RealityRecord::from(p) }
/// ```
/// no_kind_setter
/// ```compile_fail,E0615
/// use frob_conformance::parity::ParityResult;
/// use frob_core::evidence::ClaimKind;
/// fn promote(mut p: ParityResult) { p.claim_kind = ClaimKind::Reality; }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParityResult(Measured);

impl ParityResult {
    pub fn new(source: Comparison, mut measured: Measured) -> Self {
        measured.parity = Some(source);
        Self(measured)
    }
    pub const fn claim_kind(&self) -> ClaimKind {
        ClaimKind::Parity
    }

    pub fn comparison(&self) -> &Comparison {
        self.0.parity.as_ref().expect("set by the sole constructor")
    }
    pub fn report(&self) -> String {
        self.comparison().describe(&self.0.threshold, self.0.met)
    }
    pub fn into_outcome(self) -> Outcome {
        let synthetic = self.comparison().status == ParityStatus::Synthetic;
        if !self.0.met {
            return Outcome::Fail {
                first_diff: format!(
                    "{} (observed {} {})",
                    self.report(),
                    self.0.value,
                    self.0.unit
                ),
                measured: Some(self.0),
                determinism: None,
                synthetic,
            };
        }
        Outcome::Pass {
            measured: Some(self.0),
            determinism: None,
            synthetic,
        }
    }
}

/// The tier itself is a ceiling, including historical G2 receipts without
/// comparison metadata. An explicitly tagged comparison keeps its ceiling
/// if embedded in another tier. NoClaim supplies no positive evidence.
fn check_claim(claim: Option<Claim>, tier: Tier, tagged: bool) -> Result<(), RecordHookRefusal> {
    if claim == Some(Claim::Reality) && (tier == Tier::G2Parity || tagged) {
        return Err(RecordHookRefusal::new(
            HarnessReason::ClaimEvidenceMismatch,
            "a reality claim cannot be established by parity evidence",
            "Record the row with claim parity. Cite evidence of the claimed kind. Leave the gate not-run.",
        ));
    }
    Ok(())
}

pub fn claim_matches_evidence(ctx: &RecordHookContext<'_>) -> Result<(), RecordHookRefusal> {
    if ctx.part.status != Status::NoClaim {
        for item in ctx.receipts {
            let tagged = item
                .receipt
                .entries
                .iter()
                .any(|e| e.measured.as_ref().is_some_and(|m| m.parity.is_some()));
            check_claim(ctx.gate.claim, item.receipt.tier, tagged).map_err(|mut refusal| {
                refusal.detail =
                    format!("{} receipt {}: {}", ctx.gate_id, item.hash, refusal.detail);
                refusal
            })?;
        }
    }
    // The Cayley anchor can be run on its own. Its measurement alone does
    // not establish any of the three hygiene checks.
    if ctx.gate_id == GATE && ctx.part.status == Status::Pass {
        for name in REQUIRED_ENTRIES {
            if !ctx.receipts.iter().any(|r| {
                r.receipt.tier == Tier::G2Parity
                    && r.receipt
                        .entries
                        .iter()
                        .any(|e| e.id == name && e.outcome == "pass" && e.measured.is_some())
            }) {
                return Err(RecordHookRefusal::new(
                    HarnessReason::ClaimEvidenceMismatch,
                    format!("{GATE} missing G2 evidence for {name}"),
                    "Run the full GATE-GAUNT-05 selection with controls.",
                ));
            }
        }
    }
    Ok(())
}

pub(crate) const GATE: &str = "GATE-GAUNT-05";
pub(crate) const RULE: &str = "INV-GAUNT-01";

/// Bind the known-answer claim to the registered test, its invariant and
/// the exact threshold text. No physical claim is made about a design.
pub(crate) fn hygiene_id(statement: &str) -> Result<String, String> {
    use frob_core::evidence::{Scope, ScopeDomain};
    use frob_core::graph_id::ClaimId;
    let scope = Scope {
        validity_region: ScopeDomain::Named("G2:host".into()),
        ..Scope::default()
    };
    ClaimId::compute(ClaimKind::KnownAnswer, [GATE, RULE], statement, scope)
        .map(|id| id.to_string())
        .map_err(|e| e.to_string())
}

pub(crate) const REQUIRED_ENTRIES: [&str; 3] = [
    "par:oracle-fixtures@host",
    "par:production-graph@host",
    "par:claim-kind@host",
];

pub(crate) fn fixtures(ctx: &mut Ctx) -> Outcome {
    let root = &ctx.workspace_root;
    let reg = match OracleRegister::load(root) {
        Ok(reg) => reg,
        Err(e) => return Outcome::fail(e.to_string()),
    };
    for row in &reg.oracles {
        if row.posture == Posture::OutOfProcess
            && row.admission.status == oracles::AdmissionStatus::Admitted
            && let Err(e) = process::executable(row)
        {
            return Outcome::fail(format!("{}: {e}", row.id));
        }
    }
    let fixtures = match oracles::scan_and_verify_fixtures(root, &reg) {
        Ok(rows) => rows,
        Err(errs) => return Outcome::fail(format!("invalid oracle fixtures: {errs:?}")),
    };
    for required in [
        "crates/frob-conformance/fixtures/pendulum_period.toml",
        "tests/fixtures/oracle/marrow/po_marrow_01.frobfix",
        "tests/fixtures/oracle/fsim/g1_fd_digest.toml",
    ] {
        if !fixtures.iter().any(|f| f.rel_path == required) {
            return Outcome::fail(format!("missing pinned fixture {required}"));
        }
    }
    Outcome::pass(Measured::bounded(
        "pinned_oracle_fixtures",
        fixtures.len().to_string(),
        "fixtures",
        CmpOp::Ge,
        "3",
        fixtures.len() >= 3,
    ))
}

pub(crate) fn production(ctx: &mut Ctx) -> Outcome {
    let root = &ctx.workspace_root;
    match OracleRegister::load(root)
        .map_err(|e| e.to_string())
        .and_then(|reg| graph::production_graph(root, &reg))
    {
        Ok(bins) => Outcome::pass(Measured::bounded(
            "production_binaries",
            bins.len().to_string(),
            "binaries",
            CmpOp::Ge,
            "2",
            bins.len() >= 2,
        )),
        Err(e) => Outcome::fail(e),
    }
}

/// Evaluate a real mutation against the same functions used on the good
/// input. Parse failures and incomplete prerequisites never earn a catch.
pub(crate) fn plant(root: &Path, target: &str, text: &str) -> ControlEval {
    match evaluate_plant(root, target, text) {
        Err(detail) => ControlEval::Stale { detail },
        Ok(None) => ControlEval::DidNotFail {
            detail: format!("{target} accepted plant"),
        },
        Ok(Some(observed)) => ControlEval::Failed { observed },
    }
}

fn evaluate_plant(root: &Path, target: &str, text: &str) -> Result<Option<String>, String> {
    use frob_core::registry::toml::{self, Fields};
    let mut fields = Fields::new(
        toml::parse(text.as_bytes()).map_err(|e| e.to_string())?,
        "parity",
    );
    let mut get = |key: &str| fields.require_str(key).map_err(|e| e.to_string());
    let outcome = match target {
        "claim_matches_evidence" => {
            let claim = Claim::parse(&get("claim")?, "plant", GATE).map_err(|e| e.to_string())?;
            let tier = Tier::parse(&get("tier")?).ok_or("unknown tier")?;
            let comparison = anchor(42, 45, 10)?;
            let tagged = comparison.claim_kind() == ClaimKind::Parity;
            check_claim(Some(claim), tier, tagged)
                .err()
                .map(|e| e.reason.as_str().to_owned())
        }
        "production_graph" => {
            let reg = OracleRegister::load(root).map_err(|e| e.to_string())?;
            let package = get("package")?;
            match graph::probe_dependency(&reg, &package, false) {
                Ok(()) => None,
                Err(e) if e == format!("foreign-dependency: frob reaches {package}") => Some(e),
                Err(e) => return Err(e),
            }
        }
        "fixtures" => {
            let reg = OracleRegister::load(root).map_err(|e| e.to_string())?;
            let path = "crates/frob-conformance/fixtures/pendulum_period.toml";
            let original = std::fs::read_to_string(root.join(path)).map_err(|e| e.to_string())?;
            let baseline =
                oracles::parse_and_verify_fixture(&original, path).map_err(|e| e.to_string())?;
            oracles::verify_fixture_against_workspace(root, &reg, &baseline)
                .map_err(|e| e.to_string())?;
            let before = get("before")?;
            let after = get("after")?;
            if before.is_empty() || original.matches(&before).count() != 1 || before == after {
                return Err("invalid candidate regeneration plant".into());
            }
            let edited = original.replacen(&before, &after, 1);
            let rehashed = oracles::replace_bytes_sha256_line(
                &edited,
                &oracles::compute_fixture_bytes_sha256(&edited),
            );
            let changed =
                oracles::parse_and_verify_fixture(&rehashed, path).map_err(|e| e.to_string())?;
            oracles::verify_fixture_change_against_baseline(&reg, &changed, &baseline.bytes_sha256)
                .err()
                .map(|e| e.kind.as_str().to_owned())
        }
        _ => return Err(format!("unknown parity control {target}")),
    };
    fields.finish().map_err(|e| e.to_string())?;
    Ok(outcome)
}

/// Reference calculation for the published-anchor exercise, with values
/// expressed in hundredths and the allowed error in percent of the anchor.
pub fn anchor(measured: u32, reference: u32, percent: u32) -> Result<ParityResult, &'static str> {
    if reference == 0 {
        return Err("a relative tolerance needs a nonzero reference");
    }
    let diff = u64::from(measured.abs_diff(reference)) * 100;
    let budget = u64::from(reference) * u64::from(percent);
    let mut observation = Measured::exact(
        "cost_of_transport",
        format!("{measured}/100"),
        "1",
        format!("{percent}%"),
    );
    observation.met = diff <= budget;
    Ok(ParityResult::new(
        Comparison::new(
            ParityStatus::PublishedAnchor,
            "cost-of-transport example",
            format!("{reference}/100"),
            "N38a-05",
        )?,
        observation,
    ))
}

pub(crate) fn typing(ctx: &mut Ctx) -> Outcome {
    let gates = match crate::gates_v0::GateRegistry::load(&ctx.workspace_root) {
        Ok(gates) => gates,
        Err(e) => return Outcome::fail(e.to_string()),
    };
    let Some(row) = gates.get(GATE) else {
        return Outcome::fail(format!("missing gate {GATE}"));
    };
    if row.claim != ClaimKind::KnownAnswer.as_str()
        || hygiene_id(&row.threshold).as_deref() != Ok(row.claim_id.as_str())
    {
        return Outcome::fail(format!(
            "{GATE} claim does not match {RULE} and the registered threshold"
        ));
    }
    // M0 measures the type and recorder policy. The published comparison
    // itself is an M3 measurement and cannot be inferred from this exercise.
    let mut checked = 0;
    for status in [
        ParityStatus::Oracle,
        ParityStatus::PublishedAnchor,
        ParityStatus::Synthetic,
        ParityStatus::DevelopmentOracle,
    ] {
        let Ok(c) = Comparison::new(status, "type check", "N38a-05", "G2") else {
            return Outcome::fail("missing comparison metadata");
        };
        let result = ParityResult::new(c, Measured::exact("kind", "parity", "", "parity"));
        if result.claim_kind() != ClaimKind::Parity
            || result.comparison().status() != status
            || check_claim(Some(Claim::Parity), Tier::G2Parity, true).is_err()
            || !matches!(check_claim(Some(Claim::Reality),Tier::G2Parity,true), Err(e) if e.reason==HarnessReason::ClaimEvidenceMismatch)
        {
            return Outcome::fail("a G2 comparison escaped its parity ceiling");
        }
        checked += 1;
    }
    Outcome::pass(Measured::exact(
        "parity_statuses_checked",
        checked.to_string(),
        "statuses",
        "4",
    ))
}
