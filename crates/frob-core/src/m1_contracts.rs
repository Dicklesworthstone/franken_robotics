#![deny(unsafe_code)]
// Trait and gate methods return frob-core's public `Refusal` envelope (248 bytes) unboxed.
#![allow(clippy::result_large_err)]

//! Frozen M1 cross-track Layer-0 traits, Galois safety typestates, and versioned
//! schema contracts (`RCB-070`, enabling 5-way zero-contention parallel M1 tracks
//! `RCB-07A`..`RCB-07E`).
//!
//! Determinism class D0; zero `unsafe`; zero `serde`; zero stdout/stderr (rule L-7).
//! Zero shared source or structs with `frob-cert` (Layer 6); `frob.cert/1` wire
//! serialization uses `frob_core::canon` and `frob_core::proof::Ratio` strictly.

use crate::auth::NoAuthorization;
use crate::canon::{self, CanonError, Canonical, CanonicalBytes, Value};
use crate::json::INT53_MAX;
use crate::proof::Ratio;
use crate::refusal::{Refusal, RefusalCode, RetryPolicy};

// ---------------------------------------------------------------------------
// 1. Track A -> B/C/D/E Boundary: Model, Actuator & Symmetry Descriptors
// ---------------------------------------------------------------------------

/// Content-addressed 64-hex BLAKE3 identifier of a compiled robot model.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModelId(String);

impl ModelId {
    /// Compute content-addressed `ModelId` from canonical model bytes (`frob.model-id/1`).
    #[must_use]
    pub fn from_canonical_bytes(bytes: &[u8]) -> Self {
        let mut pre = Vec::with_capacity(16 + bytes.len());
        pre.extend_from_slice(b"frob.model-id/1\0");
        pre.extend_from_slice(bytes);
        Self(hex_32(fs_blake3::hash_bytes(&pre).as_bytes()))
    }

    /// Construct from an already-verified 64-hex digest string.
    pub fn parse_hex(hex: &str) -> Result<Self, ContractError> {
        if !is_hex_64(hex) {
            return Err(ContractError::InvalidDigest {
                field: "model_id",
                observed: hex.to_owned(),
            });
        }
        Ok(Self(hex.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Finite discrete morphology symmetry group tag carried by a robot model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SymmetryGroupTag {
    None,
    C2,
    D2,
    Dn(u16),
}

impl SymmetryGroupTag {
    #[must_use]
    pub fn as_wire(self) -> String {
        match self {
            Self::None => "none".to_owned(),
            Self::C2 => "C2".to_owned(),
            Self::D2 => "D2".to_owned(),
            Self::Dn(n) => format!("D{n}"),
        }
    }
}

/// Signed permutation action on joint coordinates representing one symmetry generator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedPermutation {
    pub target_index: Vec<usize>,
    pub signs: Vec<i8>,
}

impl SignedPermutation {
    /// Validate that `target_index` is a bijection on `0..n` and every sign is `+1` or `-1`.
    pub fn validate(&self) -> Result<(), ContractError> {
        let n = self.target_index.len();
        if n != self.signs.len() {
            return Err(ContractError::InvalidSymmetry {
                detail: format!("permutation len {n} != signs len {}", self.signs.len()),
            });
        }
        let mut seen = vec![false; n];
        for (&idx, &sgn) in self.target_index.iter().zip(self.signs.iter()) {
            if sgn != 1 && sgn != -1 {
                return Err(ContractError::InvalidSymmetry {
                    detail: format!("invalid sign {sgn} (expected +1 or -1)"),
                });
            }
            match seen.get_mut(idx) {
                Some(slot) if !*slot => *slot = true,
                _ => {
                    return Err(ContractError::InvalidSymmetry {
                        detail: format!("non-bijective target index {idx} for rank {n}"),
                    });
                }
            }
        }
        Ok(())
    }
}

/// Read-only articulated body descriptor validated against the physical inertia cone (`C-03`).
#[derive(Debug, Clone, PartialEq)]
pub struct BodyDescriptor {
    pub name: String,
    pub mass_kg: f64,
    pub com_m: [f64; 3],
    /// Principal inertias `(Ixx, Iyy, Izz)` satisfying triangle inequalities `I_a + I_b >= I_c`.
    pub principal_inertia_kg_m2: [f64; 3],
}

impl BodyDescriptor {
    /// Enforce physical mass positivity and principal-inertia triangle inequalities (`C-03`).
    pub fn validate_inertia_cone(&self) -> Result<(), ContractError> {
        if !self.mass_kg.is_finite() || self.mass_kg <= 0.0 {
            return Err(ContractError::InvalidInertiaCone {
                body: self.name.clone(),
                detail: format!("mass_kg {} must be finite and > 0", self.mass_kg),
            });
        }
        if self.com_m.iter().any(|c| !c.is_finite()) {
            return Err(ContractError::InvalidInertiaCone {
                body: self.name.clone(),
                detail: "center-of-mass coordinates must be finite".to_owned(),
            });
        }
        let [ix, iy, iz] = self.principal_inertia_kg_m2;
        if !ix.is_finite() || !iy.is_finite() || !iz.is_finite() || ix < 0.0 || iy < 0.0 || iz < 0.0
        {
            return Err(ContractError::InvalidInertiaCone {
                body: self.name.clone(),
                detail: "principal inertias must be finite and non-negative".to_owned(),
            });
        }
        if ix + iy + 1e-12 < iz || iy + iz + 1e-12 < ix || iz + ix + 1e-12 < iy {
            return Err(ContractError::InvalidInertiaCone {
                body: self.name.clone(),
                detail: format!(
                    "principal inertias ({ix}, {iy}, {iz}) violate C-03 triangle inequality"
                ),
            });
        }
        Ok(())
    }
}

/// Read-only actuator envelope limits for one joint channel.
#[derive(Debug, Clone, PartialEq)]
pub struct ActuatorEnvelopeView {
    pub joint_name: String,
    pub torque_max_nm: f64,
    pub velocity_max_rad_s: f64,
    pub power_max_w: f64,
    pub temp_limit_c: f64,
}

/// Immutable Track-A robot model view shared across Tracks B–E.
#[derive(Debug, Clone, PartialEq)]
pub struct RobotModelView {
    pub model_id: ModelId,
    pub name: String,
    pub dof: usize,
    pub symmetry: SymmetryGroupTag,
    pub bodies: Vec<BodyDescriptor>,
    pub actuators: Vec<ActuatorEnvelopeView>,
}

// ---------------------------------------------------------------------------
// 2. Track B -> C/D/E Boundary: Transactional Dynamics & Noether Energy Telemetry
// ---------------------------------------------------------------------------

/// Per-contact Lorentz-cone impulse record returned by a dynamics step.
#[derive(Debug, Clone, PartialEq)]
pub struct ContactImpulseRecord {
    pub body_a: String,
    pub body_b: String,
    pub normal_impulse_ns: f64,
    pub tangent_impulse_ns: [f64; 2],
    pub friction_mu: f64,
}

impl ContactImpulseRecord {
    /// Check Lorentz friction cone membership `||j_t|| <= mu * j_n` (within `tol`).
    #[must_use]
    pub fn inside_lorentz_cone(&self, tol: f64) -> bool {
        if !self.normal_impulse_ns.is_finite()
            || self.normal_impulse_ns < 0.0
            || !self.friction_mu.is_finite()
            || self.friction_mu < 0.0
            || !self.tangent_impulse_ns[0].is_finite()
            || !self.tangent_impulse_ns[1].is_finite()
            || !tol.is_finite()
            || tol < 0.0
        {
            return false;
        }
        let jt = self.tangent_impulse_ns[0].hypot(self.tangent_impulse_ns[1]);
        jt.is_finite() && jt <= self.friction_mu * self.normal_impulse_ns + tol
    }
}

/// Noether work-energy accounting telemetry for one physics step (`frob.energy/1`).
#[derive(Debug, Clone, PartialEq)]
pub struct ContactEnergyTelemetry {
    pub delta_t_j: f64,
    pub delta_v_j: f64,
    pub w_act_j: f64,
    pub d_fric_j: f64,
    pub d_impact_j: f64,
    pub d_reg_j: f64,
    pub solver_fallback: Option<String>,
    pub symmetry_bypass_reason: Option<String>,
}

impl ContactEnergyTelemetry {
    /// Energy conservation residual `r_E = (Delta T + Delta V) - (W_act - D_fric - D_impact - D_reg)`.
    #[must_use]
    pub fn energy_residual_j(&self) -> f64 {
        (self.delta_t_j + self.delta_v_j)
            - (self.w_act_j - self.d_fric_j - self.d_impact_j - self.d_reg_j)
    }
}

/// Result of a single transactional dynamics step (`Track B -> C/D/E`).
#[derive(Debug, Clone, PartialEq)]
pub struct DynamicsStepOutput {
    pub q_next: Vec<f64>,
    pub v_next: Vec<f64>,
    pub contacts: Vec<ContactImpulseRecord>,
    pub energy: ContactEnergyTelemetry,
    pub state_digest_hex: String,
}

/// Layer-0 single-step transactional dynamics trait implemented by Track B engines.
pub trait DynamicsStep {
    fn step(
        &mut self,
        q: &[f64],
        v: &[f64],
        checked_cmd: &Checked<TorqueCmd>,
        dt_s: f64,
    ) -> Result<DynamicsStepOutput, Refusal>;
}

// ---------------------------------------------------------------------------
// 3. Track C -> D/E Boundary: Sealed Galois Safety Typestate & Run/Energy Headers
// ---------------------------------------------------------------------------

/// Raw joint torque command vector in N*m.
#[derive(Debug, Clone, PartialEq)]
pub struct TorqueCmd {
    pub torques_nm: Vec<f64>,
    pub tick: u64,
}

/// Unchecked command proposed by a controller (`Proposed<T>`).
#[derive(Debug, Clone, PartialEq)]
pub struct Proposed<T> {
    inner: T,
}

impl<T> Proposed<T> {
    #[must_use]
    pub const fn new(inner: T) -> Self {
        Self { inner }
    }

    #[must_use]
    pub const fn inner(&self) -> &T {
        &self.inner
    }

    #[must_use]
    pub fn into_inner(self) -> T {
        self.inner
    }
}

/// Shield-certified command (`Checked<T>`).
///
/// The inner fields are private so NO caller outside `frob_core::m1_contracts`
/// can forge a `Checked<TorqueCmd>` without routing through [`ShieldGate::certify_torques`].
///
/// ```compile_fail
/// use frob_core::m1_contracts::{Checked, TorqueCmd};
/// let forged = Checked {
///     inner: TorqueCmd { torques_nm: vec![999.0], tick: 0 },
///     shield_receipt_hex: String::new(),
///     clamped_channels: 0,
///     no_auth: frob_core::auth::NoAuthorization::new(),
/// };
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Checked<T> {
    inner: T,
    shield_receipt_hex: String,
    clamped_channels: usize,
    no_auth: NoAuthorization,
}

impl<T> Checked<T> {
    #[must_use]
    pub const fn inner(&self) -> &T {
        &self.inner
    }

    #[must_use]
    pub fn shield_receipt_hex(&self) -> &str {
        &self.shield_receipt_hex
    }

    #[must_use]
    pub const fn clamped_channels(&self) -> usize {
        self.clamped_channels
    }

    #[must_use]
    pub const fn no_authorization(&self) -> NoAuthorization {
        self.no_auth
    }
}

/// Sealed Galois safety shield gate certifying [`Proposed<TorqueCmd>`] into [`Checked<TorqueCmd>`].
#[derive(Debug, Clone, PartialEq)]
pub struct ShieldGate {
    envelope: Vec<ActuatorEnvelopeView>,
}

impl ShieldGate {
    #[must_use]
    pub fn new(envelope: Vec<ActuatorEnvelopeView>) -> Self {
        Self { envelope }
    }

    /// Certify and project proposed torques strictly into the actuator torque envelope.
    ///
    /// Refuses fail-closed (`FROB-REF-701`) on dimension mismatch or non-finite torque commands.
    pub fn certify_torques(
        &self,
        proposed: Proposed<TorqueCmd>,
    ) -> Result<Checked<TorqueCmd>, Refusal> {
        let cmd = proposed.into_inner();
        if cmd.torques_nm.len() != self.envelope.len() {
            return Err(Refusal::new(
                RefusalCode::FrobRef701,
                format!(
                    "torque vector len {} != actuator envelope len {}",
                    cmd.torques_nm.len(),
                    self.envelope.len()
                ),
                "/torques_nm",
                cmd.torques_nm.len().to_string(),
                self.envelope.len().to_string(),
                "dof",
                RetryPolicy::AfterChange,
                Vec::new(),
            ));
        }
        let mut safe_torques = Vec::with_capacity(cmd.torques_nm.len());
        let mut clamped = 0usize;
        let mut preimage = Vec::new();
        preimage.extend_from_slice(b"frob.shield-check/1\0");
        preimage.extend_from_slice(&cmd.tick.to_le_bytes());

        for (&tau, env) in cmd.torques_nm.iter().zip(self.envelope.iter()) {
            if !tau.is_finite() || !env.torque_max_nm.is_finite() || env.torque_max_nm < 0.0 {
                return Err(Refusal::new(
                    RefusalCode::FrobRef701,
                    format!("non-finite torque or limit on joint `{}`", env.joint_name),
                    "/torques_nm",
                    format!("{tau}"),
                    format!("finite in [-{}, {}]", env.torque_max_nm, env.torque_max_nm),
                    "Nm",
                    RetryPolicy::AfterChange,
                    Vec::new(),
                ));
            }
            let bound = env.torque_max_nm;
            let raw_projected = tau.clamp(-bound, bound);
            let projected = if raw_projected == 0.0 {
                0.0
            } else {
                raw_projected
            };
            if (projected - tau).abs() > 0.0 {
                clamped += 1;
            }
            safe_torques.push(projected);
            preimage.extend_from_slice(&projected.to_bits().to_le_bytes());
        }

        let receipt = hex_32(fs_blake3::hash_bytes(&preimage).as_bytes());
        Ok(Checked {
            inner: TorqueCmd {
                torques_nm: safe_torques,
                tick: cmd.tick,
            },
            shield_receipt_hex: receipt,
            clamped_channels: clamped,
            no_auth: NoAuthorization::new(),
        })
    }
}

/// Content-addressed simulation run identifier (`frob.run/1`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RunId(String);

impl RunId {
    #[must_use]
    pub fn from_seed_and_model(model_id: &ModelId, seed: u64, tier: &str) -> Self {
        let mut pre = Vec::new();
        pre.extend_from_slice(b"frob.run-id/1\0");
        pre.extend_from_slice(model_id.as_str().as_bytes());
        pre.push(0);
        pre.extend_from_slice(&seed.to_le_bytes());
        pre.extend_from_slice(tier.as_bytes());
        Self(hex_32(fs_blake3::hash_bytes(&pre).as_bytes()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Registered `.frun` header descriptor (`schema = "frob.run/1"`, owned by `frob-chronicle`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunTraceHeader {
    pub schema: String,
    pub run_id: RunId,
    pub model_id: ModelId,
    pub tier: String,
    pub seed: u64,
    pub steps: u64,
}

impl RunTraceHeader {
    pub const SCHEMA: &'static str = "frob.run/1";
}

/// Registered `.fenergy` header descriptor (`schema = "frob.energy/1"`, produced by `frob-shield`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnergyHeader {
    pub schema: String,
    pub run_id: RunId,
    pub sample_count: u64,
    pub no_auth: NoAuthorization,
}

impl EnergyHeader {
    pub const SCHEMA: &'static str = "frob.energy/1";
}

/// Trigger classifying why a [`crate::hindsight::HindsightRing`] flushed a forensic snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HindsightTrigger {
    ShieldClamp,
    EnergyResidualBreach,
    ContactPflExceed,
    SolverFallback,
}

// ---------------------------------------------------------------------------
// 4. Track D -> E Boundary: Verdicts, Reports & CRN Study Comparison
// ---------------------------------------------------------------------------

/// 3-valued specification verdict (`Pass | Fail | Inconclusive`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpecVerdict {
    Pass,
    Fail { witness_id: String, detail: String },
    Inconclusive { reason: String },
}

/// Machine-actionable follow-up command inside `next_actions[]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextAction {
    pub command: String,
    pub rationale: String,
    pub availability: String,
    pub required_feature: Option<String>,
}

/// 8-stage `design check` report schema (`frob.design-check/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignCheckReport {
    pub schema: String,
    pub model_id: ModelId,
    pub verdict: SpecVerdict,
    pub stages_passed: u8,
    pub next_actions: Vec<NextAction>,
}

/// Forensic `explain run` report schema (`frob.explain-run/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplainRunReport {
    pub schema: String,
    pub run_id: RunId,
    pub witness_digest_hex: String,
    pub primary_cause: String,
    pub next_actions: Vec<NextAction>,
}

/// CRN e-process / MLMC comparison verdict (`frob.study-compare/1`).
#[derive(Debug, Clone, PartialEq)]
pub struct StudyComparisonVerdict {
    pub schema: String,
    pub verdict: SpecVerdict,
    pub tier_sensitive: bool,
    pub alpha: f64,
    pub wealth: f64,
}

// ---------------------------------------------------------------------------
// 5. Track E -> frob-cert Wire Boundary (`frob.cert/1`, ZERO shared source!)
// ---------------------------------------------------------------------------

/// Exact rational claim payload serialized to canonical `frob.cert/1` JSON for
/// offline zero-dep `frob-verify` (`frob-cert` parses independently with its own BigInt).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertWireEnvelope {
    pub schema: String,
    pub claim_id: String,
    pub proof_kind: String,
    pub exact_bound: Ratio,
    pub large_nonce: i128,
    pub no_auth: NoAuthorization,
}

impl CertWireEnvelope {
    pub const SCHEMA: &'static str = "frob.cert/1";

    /// Serialize to canonical UTF-8 JSON using `frob_core::canon`.
    ///
    /// Enforces `registries/formats.toml` Rule 4: any integer whose magnitude exceeds
    /// IEEE-754 exact integer precision (`INT53_MAX = 2^53 - 1`) is encoded as a decimal string.
    pub fn to_canonical_bytes(&self) -> Result<CanonicalBytes, CanonError> {
        canon::to_canonical(self)
    }
}

impl Canonical for CertWireEnvelope {
    fn write(&self, value: Value<'_>) -> Result<(), CanonError> {
        value.object(|o| {
            o.str("schema", Self::SCHEMA)?;
            o.str("claim_id", &self.claim_id)?;
            o.str("proof_kind", &self.proof_kind)?;
            o.str("exact_bound_num", &self.exact_bound.numer().to_string())?;
            o.str("exact_bound_den", &self.exact_bound.denom().to_string())?;
            if self.large_nonce.unsigned_abs() > (INT53_MAX as u128) {
                o.str("large_nonce", &self.large_nonce.to_string())?;
            } else {
                o.int53("large_nonce", self.large_nonce as i64)?;
            }
            o.bool(
                "execution_authorized",
                self.no_auth.execution_authorized.as_bool(),
            )?;
            o.bool(
                "hardware_safety_signoff",
                self.no_auth.hardware_safety_signoff.as_bool(),
            )?;
            o.bool(
                "sim_to_real_certified",
                self.no_auth.sim_to_real_certified.as_bool(),
            )
        })
    }
}

/// Errors returned by M1 contract constructors & validators.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContractError {
    InvalidDigest {
        field: &'static str,
        observed: String,
    },
    InvalidSymmetry {
        detail: String,
    },
    InvalidInertiaCone {
        body: String,
        detail: String,
    },
    UnsupportedSchemaVersion {
        expected: &'static str,
        observed: String,
    },
}

/// Validate a wire schema version string fail-closed.
pub fn require_schema_version(expected: &'static str, observed: &str) -> Result<(), ContractError> {
    if observed != expected {
        return Err(ContractError::UnsupportedSchemaVersion {
            expected,
            observed: observed.to_owned(),
        });
    }
    Ok(())
}

fn is_hex_64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn hex_32(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in bytes {
        out.push(HEX[usize::from(b >> 4)] as char);
        out.push(HEX[usize::from(b & 0x0f)] as char);
    }
    out
}
