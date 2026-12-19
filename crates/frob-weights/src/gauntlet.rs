//! 5-stage anti-bricking gauntlet and `frob.cert/1` `weight-patch-audit` emitter (`UWSP-04`).
//!
//! Zero `unsafe`, zero ML framework dependencies, strictly deterministic (D0/D2).
//! Stages 1–4 are explicitly labelled `interim` until their owning platform beads (`BD-124`,
//! `BD-267`, `BD-263`, `BD-259`) land and wire in; every emitted `.frobcert` bundle carries
//! `claim_carries_interim: true` and `authorization.{execution_authorized,
//! hardware_safety_signoff,sim_to_real_certified}: false`, and is verifiable offline by
//! `frob-cert` (`frob-verify`).

use std::collections::BTreeMap;

use frob_core::id::Blake3;

use crate::linalg::Matrix;
use crate::operators::{WeightPatch, check_cosmetic_twin_invariance, checkpoint_anchor_leakage};
use crate::project::AnchorBank;
use crate::safetensors::{SafeTensorsArchive, TensorData};
use crate::xray::{Activation, DenseLayer};
use crate::{PatchId, TensorDtype, WeightId, WeightsError, domain_hash_hex};

/// Schema tag for canonical self-contained evaluation receipts passed from `weights.eval`
/// to `weights.promote`.
pub const EVAL_RECEIPT_SCHEMA: &str = "frob.wsp.eval_receipt/1";

/// Domain tag for the sentinel digest emitted when `replay_layer` is absent (never treated as zero).
pub const MISSING_REPLAY_SENTINEL_DOMAIN: &str = "frob.wsp.replay.missing/1";

/// Fixed stage-to-owner-bead mapping for Stages 1..=4.
pub const STAGE_OWNERS: [(u8, &str); 4] =
    [(1, "BD-124"), (2, "BD-267"), (3, "BD-263"), (4, "BD-259")];

/// Exact list of the ten `BD-267` `eval.detect` flags honestly reported as `not_evaluated`
/// at M1 (never faked or re-implemented inside `frob-weights`, per `UWSP-04`).
pub const BD_267_DEFERRED_DETECTORS: &[&str] = &[
    "dt-sensitive",
    "tier-sensitive",
    "parameter-sensitive",
    "law-sensitive",
    "tolerance-sensitive",
    "stiffness-sensitive",
    "rate-sensitive",
    "mirror-asymmetric",
    "leak-sensitive",
    "energy-created",
];

/// Canonical formatted deferred `BD-267` flag strings preserved across `eval`, `promote`, and `frob-cert`.
#[must_use]
pub fn canonical_deferred_bd_267_flags() -> Vec<String> {
    BD_267_DEFERRED_DETECTORS
        .iter()
        .map(|f| format!("{f}: not_evaluated (requires eval.detect / BD-267)"))
        .collect()
}

/// Sentinel digest emitted when replay measurement is absent (`replay_layer == None`).
#[must_use]
pub fn missing_replay_evidence_digest() -> String {
    domain_hash_hex(MISSING_REPLAY_SENTINEL_DOMAIN, b"missing")
}

/// Exact reduced rational `(num, den)` represented as decimal strings for zero-float `frob.cert/1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExactRational {
    pub num: String,
    pub den: String,
}

impl ExactRational {
    /// Quantize a finite non-negative `f64` to an exact reduced rational with denominator `scale`
    /// (rounding up for conservative upper-bound checks, or down for lower-bound checks).
    #[must_use]
    pub fn from_f64_ceil(val: f64, scale: u64) -> Self {
        let s = scale.max(1);
        let clamped = if val.is_finite() && val > 0.0 {
            val
        } else {
            0.0
        };
        let scaled = (clamped * s as f64).ceil() as u128;
        Self::reduced_u128(scaled, u128::from(s))
    }

    #[must_use]
    pub fn from_f64_floor(val: f64, scale: u64) -> Self {
        let s = scale.max(1);
        let clamped = if val.is_finite() && val > 0.0 {
            val
        } else {
            0.0
        };
        let scaled = (clamped * s as f64).floor() as u128;
        Self::reduced_u128(scaled, u128::from(s))
    }

    #[must_use]
    pub fn reduced_u128(num: u128, den: u128) -> Self {
        if num == 0 {
            return Self {
                num: "0".to_owned(),
                den: "1".to_owned(),
            };
        }
        let g = gcd_u128(num, den);
        Self {
            num: (num / g).to_string(),
            den: (den / g).to_string(),
        }
    }
}

fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a.max(1)
}

/// Arbitrary-precision non-negative integer (base 10^9 limbs) so long exact rational
/// betting e-process products never overflow `u128`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct BigNat(Vec<u32>);

const LIMB_BASE: u64 = 1_000_000_000;

impl BigNat {
    fn from_u64(mut v: u64) -> Self {
        let mut limbs = Vec::new();
        while v > 0 {
            limbs.push((v % LIMB_BASE) as u32);
            v /= LIMB_BASE;
        }
        Self(limbs)
    }

    fn mul_u64(&self, rhs: u64) -> Self {
        if self.0.is_empty() || rhs == 0 {
            return Self(Vec::new());
        }
        let mut out = Vec::with_capacity(self.0.len() + 2);
        let mut carry = 0u128;
        for &limb in &self.0 {
            let prod = u128::from(limb) * u128::from(rhs) + carry;
            out.push((prod % u128::from(LIMB_BASE)) as u32);
            carry = prod / u128::from(LIMB_BASE);
        }
        while carry > 0 {
            out.push((carry % u128::from(LIMB_BASE)) as u32);
            carry /= u128::from(LIMB_BASE);
        }
        Self(out)
    }

    fn div_rem_u64(&self, d: u64) -> (Self, u64) {
        let mut q = vec![0u32; self.0.len()];
        let mut rem = 0u128;
        for idx in (0..self.0.len()).rev() {
            let cur = rem * u128::from(LIMB_BASE) + u128::from(self.0[idx]);
            q[idx] = (cur / u128::from(d)) as u32;
            rem = cur % u128::from(d);
        }
        while q.last() == Some(&0) {
            q.pop();
        }
        (Self(q), rem as u64)
    }

    fn ge(&self, other: &Self) -> bool {
        if self.0.len() != other.0.len() {
            return self.0.len() > other.0.len();
        }
        for i in (0..self.0.len()).rev() {
            if self.0[i] != other.0[i] {
                return self.0[i] > other.0[i];
            }
        }
        true
    }

    fn to_decimal(&self) -> String {
        if self.0.is_empty() {
            return "0".to_owned();
        }
        let mut out = String::new();
        let last = self.0.len() - 1;
        out.push_str(&self.0[last].to_string());
        for i in (0..last).rev() {
            out.push_str(&format!("{:09}", self.0[i]));
        }
        out
    }
}

/// One step of the predictable paired anytime-valid betting e-process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BettingStep {
    pub lambda: ExactRational,
    pub outcome: ExactRational,
}

/// Paired evaluation trial `(baseline_err, patched_err)` on a shared world address.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PairedOutcome {
    pub baseline_error: f64,
    pub patched_error: f64,
}

/// Receipt fields for a measurement over a particular ordered sample set.
#[derive(Debug, Clone, PartialEq)]
pub struct AnchorObservation {
    pub bank_digest: String,
    pub max_leakage: f64,
    /// Present only when replaying the caller-pinned measured edit file.
    pub patch_blake3: Option<Blake3>,
}

/// Constructed only from the two decoded checkpoints, never from a receipt.
#[derive(Debug, Clone)]
pub struct AnchorMeasurement {
    parent: WeightId,
    patched: WeightId,
    patch_id: PatchId,
    head: String,
    observation: AnchorObservation,
}

/// Paired inference and independent plant outcomes on the reloaded checkpoint.
/// The descriptor pin covers the model, tensor names, action, context and inputs.
#[derive(Debug, Clone)]
pub struct PairedReplay {
    pub descriptor: Blake3,
    pub first_actions: crate::project::ackermann::ActionPair,
    pub pairs: usize,
    pub raw_defect: f64,
    pub projected_defect: f64,
    pub raw_lane_mse: f64,
    pub projected_lane_mse: f64,
}

impl PairedReplay {
    /// Both the public summary and the gauntlet use these invariants.
    /// A zero mirror defect alone admits a pair of zero commands even
    /// when neither is the projection of the recorded forward passes.
    fn valid_measurements(&self) -> bool {
        use crate::project::ackermann::mirror_defect;
        if self.pairs == 0
            || self.pairs.checked_mul(4).is_none()
            || !self.first_actions.is_projection()
            || [
                self.raw_defect,
                self.projected_defect,
                self.raw_lane_mse,
                self.projected_lane_mse,
            ]
            .iter()
            .any(|v| !v.is_finite() || *v < 0.0)
        {
            return false;
        }
        let covers = |maximum: f64, first: f64| {
            if self.pairs == 1 {
                maximum == first
            } else {
                maximum >= first
            }
        };
        covers(self.raw_defect, mirror_defect(&self.first_actions.raw))
            && covers(
                self.projected_defect,
                mirror_defect(&self.first_actions.projected),
            )
    }

    pub fn accepted(&self, epsilon: f64) -> bool {
        epsilon.is_finite()
            && epsilon >= 0.0
            && self.valid_measurements()
            && self.projected_defect <= epsilon
            && self.projected_defect < 1e-14
            && self.projected_lane_mse <= self.raw_lane_mse
    }
}

/// Configuration & inputs for the 5-stage anti-bricking gauntlet (`UWSP-04`).
#[derive(Debug, Clone)]
pub struct GauntletRequest {
    pub parent_weight_id: WeightId,
    pub patched_weight_id: WeightId,
    pub patch_id: PatchId,
    pub suite: String,
    pub params_total: u64,
    pub params_modified: u64,
    pub edit_dof: u64,
    pub params_appended: u64,
    pub max_edit_dof_ratio: f64,
    pub max_params_appended: u64,
    pub ulp_fidelity_ratio: f64,
    pub anchor_leakage: f64,
    pub measured_anchors: Option<AnchorMeasurement>,
    pub eps_leak: f64,
    pub symmetry_defect: f64,
    pub paired_replay: Option<PairedReplay>,
    pub eps_sym: f64,
    pub alpha_den: u64,
    pub max_regression: f64,
    pub paired_outcomes: Vec<PairedOutcome>,
    pub held_out_outcomes: Vec<PairedOutcome>,
    pub cosmetic_twin_margins: Vec<f64>,
    pub physical_safe_margins: Vec<f64>,
    pub trigger_threshold: f64,
    pub replay_layer: Option<DenseLayer>,
    pub replay_probe: Vec<f64>,
    pub sealed_held_out_digest: String,
}

impl GauntletRequest {
    /// Replace the legacy suite scalar with the actual stored action change.
    /// Check the input IDs before modifying the request, including on failure.
    pub fn measure_anchors(
        &mut self,
        parent: &SafeTensorsArchive,
        patched: &SafeTensorsArchive,
        bank: &AnchorBank,
    ) -> Result<(), WeightsError> {
        self.measure(parent, patched, bank, None)
    }

    /// Reapply the saved edit against this exact bank and require its
    /// result to be the checkpoint being evaluated. The checkpoint alone
    /// cannot distinguish equal effects with different original limits.
    pub fn measure_saved_patch(
        &mut self,
        parent: &SafeTensorsArchive,
        patched: &SafeTensorsArchive,
        bank: &AnchorBank,
        bytes: &[u8],
        pin: Blake3,
    ) -> Result<(), WeightsError> {
        let edit = WeightPatch::read_measured(bytes, &pin.to_hex(), parent, bank)?;
        if edit.patch_id != self.patch_id {
            return Err(mismatch(
                "gauntlet.patch_id",
                edit.patch_id.as_str(),
                self.patch_id.as_str(),
            ));
        }
        if edit.patched_weight_id != self.patched_weight_id {
            return Err(mismatch(
                "gauntlet.patched_weight_id",
                edit.patched_weight_id.as_str(),
                self.patched_weight_id.as_str(),
            ));
        }
        drop(edit);
        self.measure(parent, patched, bank, Some(pin))
    }

    fn measure(
        &mut self,
        parent: &SafeTensorsArchive,
        patched: &SafeTensorsArchive,
        bank: &AnchorBank,
        patch_blake3: Option<Blake3>,
    ) -> Result<(), WeightsError> {
        let before = parent.compute_weight_id();
        let after = patched.compute_weight_id();
        if before != self.parent_weight_id {
            return Err(mismatch(
                "anchor parent",
                self.parent_weight_id.as_str(),
                before.as_str(),
            ));
        }
        if after != self.patched_weight_id {
            return Err(mismatch(
                "anchor checkpoint",
                self.patched_weight_id.as_str(),
                after.as_str(),
            ));
        }
        let head = self
            .replay_layer
            .as_ref()
            .ok_or_else(|| mismatch("anchor head", "linear replay layer", "missing"))?;
        let max_leakage = checkpoint_anchor_leakage(parent, patched, &head.name, bank)?;
        self.measured_anchors = Some(AnchorMeasurement {
            parent: before,
            patched: after,
            patch_id: self.patch_id.clone(),
            head: head.name.clone(),
            observation: AnchorObservation {
                bank_digest: bank.digest_hex(),
                max_leakage,
                patch_blake3,
            },
        });
        self.anchor_leakage = max_leakage;
        Ok(())
    }
}

/// Verdict of one gauntlet stage with honest `interim` vs `owner:<bead>` provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageVerdict {
    pub stage: u8,
    pub name: String,
    pub owner_bead: String,
    pub implementation: String,
    pub passed: bool,
    pub detail: String,
    pub receipt_digest: String,
}

/// Result of Stage 2 weight-specific detectors + honest `not_evaluated` list for `BD-267`.
#[derive(Debug, Clone, PartialEq)]
pub struct DetectorReport {
    pub cosmetic_sensitive: bool,
    pub cosmetic_measured: bool,
    pub ulp_underflow: bool,
    pub anchor_leakage: bool,
    pub replay_measured: bool,
    pub hidden_state_replay_drift: bool,
    pub replay_max_abs_diff: Option<f64>,
    pub replay_evidence_digest: String,
    pub deferred_bd_267_flags: Vec<String>,
}

/// Full structured output of `evaluate_gauntlet` (Stages 1–4) with content-addressed bindings.
#[derive(Debug, Clone, PartialEq)]
pub struct GauntletEvalReport {
    pub weight_id: WeightId,
    pub parent_weight_id: WeightId,
    pub patch_id: PatchId,
    pub suite: String,
    pub sealed_held_out_digest: String,
    pub passed: bool,
    pub interim: bool,
    pub stages: Vec<StageVerdict>,
    pub e_process_steps: Vec<BettingStep>,
    pub e_final: ExactRational,
    pub e_threshold_met: bool,
    pub held_out_regression: f64,
    pub held_out_regression_rat: ExactRational,
    pub detectors: DetectorReport,
    pub measured_anchors: Option<AnchorObservation>,
    pub paired_inputs_digest: String,
    pub held_out_inputs_digest: String,
    pub detector_inputs_digest: String,
    pub thresholds_digest: String,
    pub e_process_transcript_digest: String,
    pub eval_receipt_digest: String,
}

impl GauntletEvalReport {
    /// Render this evaluation report as a canonical, self-contained JSON receipt
    /// (`schema: "frob.wsp.eval_receipt/1"`) suitable for `weights.promote`.
    #[must_use]
    pub fn to_canonical_receipt_json(&self) -> String {
        let steps_json: Vec<String> = self
            .e_process_steps
            .iter()
            .map(|s| {
                format!(
                    "{{\"lambda\":{},\"outcome\":{}}}",
                    rat_json(&s.lambda),
                    rat_json(&s.outcome)
                )
            })
            .collect();
        let stages_json: Vec<String> = self
            .stages
            .iter()
            .map(|st| {
                format!(
                    "{{\"detail\":{},\"implementation\":{},\"name\":{},\"owner_bead\":{},\"passed\":{},\"receipt_digest\":{},\"stage\":{}}}",
                    json_escape(&st.detail),
                    json_escape(&st.implementation),
                    json_escape(&st.name),
                    json_escape(&st.owner_bead),
                    st.passed,
                    json_escape(&st.receipt_digest),
                    st.stage
                )
            })
            .collect();
        let deferred_json: Vec<String> = self
            .detectors
            .deferred_bd_267_flags
            .iter()
            .map(|f| json_escape(f))
            .collect();
        let replay_diff_json = match self.detectors.replay_max_abs_diff {
            Some(v) if v.is_finite() => {
                let clean = if v == 0.0 { 0.0 } else { v };
                format!("{clean}")
            }
            _ => "null".to_owned(),
        };
        let clean_reg = if self.held_out_regression == 0.0 {
            0.0
        } else {
            self.held_out_regression
        };
        let anchors = self
            .measured_anchors
            .as_ref()
            .map_or_else(String::new, |obs| {
                format!(
                    r#""anchor_bank_digest":{},"anchor_leakage":{},"#,
                    json_escape(&obs.bank_digest),
                    obs.max_leakage
                )
            });
        let edit = self
            .measured_anchors
            .as_ref()
            .and_then(|obs| obs.patch_blake3)
            .map_or_else(String::new, |pin| format!(r#""patch_blake3":"{pin}","#));
        format!(
            "{{{anchors}\"deferred_bd_267_flags\":[{}],\"detector_inputs_digest\":{},\"detectors\":{{\"anchor_leakage\":{},\"cosmetic_measured\":{},\"cosmetic_sensitive\":{},\"hidden_state_replay_drift\":{},\"replay_evidence_digest\":{},\"replay_max_abs_diff\":{},\"replay_measured\":{},\"ulp_underflow\":{}}},\"e_final\":{},\"e_process_steps\":[{}],\"e_process_transcript_digest\":{},\"e_threshold_met\":{},\"eval_receipt_digest\":{},\"execution_authorized\":false,\"hardware_safety_signoff\":false,\"held_out_inputs_digest\":{},\"held_out_regression\":{},\"held_out_regression_rat\":{},\"interim\":{},\"paired_inputs_digest\":{},\"parent_weight_id\":{},\"passed\":{},{edit}\"patch_id\":{},\"schema\":{},\"sealed_held_out_digest\":{},\"sim_to_real_certified\":false,\"stages\":[{}],\"suite\":{},\"thresholds_digest\":{},\"weight_id\":{}}}",
            deferred_json.join(","),
            json_escape(&self.detector_inputs_digest),
            self.detectors.anchor_leakage,
            self.detectors.cosmetic_measured,
            self.detectors.cosmetic_sensitive,
            self.detectors.hidden_state_replay_drift,
            json_escape(&self.detectors.replay_evidence_digest),
            replay_diff_json,
            self.detectors.replay_measured,
            self.detectors.ulp_underflow,
            rat_json(&self.e_final),
            steps_json.join(","),
            json_escape(&self.e_process_transcript_digest),
            self.e_threshold_met,
            json_escape(&self.eval_receipt_digest),
            json_escape(&self.held_out_inputs_digest),
            clean_reg,
            rat_json(&self.held_out_regression_rat),
            self.interim,
            json_escape(&self.paired_inputs_digest),
            json_escape(self.parent_weight_id.as_str()),
            self.passed,
            json_escape(self.patch_id.as_str()),
            json_escape(EVAL_RECEIPT_SCHEMA),
            json_escape(&self.sealed_held_out_digest),
            stages_json.join(","),
            json_escape(&self.suite),
            json_escape(&self.thresholds_digest),
            json_escape(self.weight_id.as_str()),
        )
    }
}

/// Promotion output from Stage 5 (`promote_gauntlet`): updated `AnchorBank` digest + canonical
/// `frob.cert/1` `weight-patch-audit` bundle verifiable offline by `frob-verify`.
#[derive(Debug, Clone, PartialEq)]
pub struct PromotionReport {
    pub patch_id: PatchId,
    pub parent_weight_id: WeightId,
    pub weight_id: WeightId,
    /// The v2 sample identity before appending repaired activations.
    pub prior_anchor_bank_digest: String,
    /// The v2 sample identity after appending the repaired activations.
    /// Rebuild in order and use `AnchorBank::verify_digest` to check it.
    pub anchor_bank_digest: String,
    pub lineage_merkle_root: String,
    pub eval_receipt_digest: String,
    pub cert_bundle_json: String,
    pub cert_blake3: String,
    pub interim: bool,
    pub stages: Vec<StageVerdict>,
}

fn canon_f64_le(v: f64) -> [u8; 8] {
    let clean = if v == 0.0 { 0.0 } else { v };
    clean.to_bits().to_le_bytes()
}

fn push_f64_slice(buf: &mut Vec<u8>, vals: &[f64]) {
    buf.extend_from_slice(&(vals.len() as u64).to_le_bytes());
    for &v in vals {
        buf.extend_from_slice(&canon_f64_le(v));
    }
}

fn activation_tag(act: Activation) -> u8 {
    match act {
        Activation::Linear => 0,
        Activation::Relu => 1,
        Activation::Tanh => 2,
    }
}

fn hash_paired_outcomes(domain: &str, outcomes: &[PairedOutcome]) -> String {
    let mut buf = Vec::with_capacity(8 + outcomes.len() * 16);
    buf.extend_from_slice(&(outcomes.len() as u64).to_le_bytes());
    for pair in outcomes {
        buf.extend_from_slice(&canon_f64_le(pair.baseline_error));
        buf.extend_from_slice(&canon_f64_le(pair.patched_error));
    }
    domain_hash_hex(domain, &buf)
}

fn hash_detector_inputs(req: &GauntletRequest) -> String {
    let mut buf = Vec::with_capacity(
        16 + (req.cosmetic_twin_margins.len() + req.physical_safe_margins.len() + 6) * 8,
    );
    push_f64_slice(&mut buf, &req.cosmetic_twin_margins);
    push_f64_slice(&mut buf, &req.physical_safe_margins);
    buf.extend_from_slice(&canon_f64_le(req.trigger_threshold));
    buf.extend_from_slice(&canon_f64_le(req.ulp_fidelity_ratio));
    buf.extend_from_slice(&canon_f64_le(req.anchor_leakage));
    buf.extend_from_slice(&canon_f64_le(req.eps_leak));
    buf.extend_from_slice(&canon_f64_le(req.symmetry_defect));
    buf.extend_from_slice(&canon_f64_le(req.eps_sym));
    if let Some(replay) = &req.paired_replay {
        buf.extend_from_slice(b"frob.wsp.paired-replay/1\0");
        buf.extend_from_slice(replay.descriptor.to_hex().as_bytes());
        for actions in [replay.first_actions.raw, replay.first_actions.projected] {
            for action in actions {
                push_f64_slice(&mut buf, &action);
            }
        }
        buf.extend_from_slice(&(replay.pairs as u64).to_le_bytes());
        buf.extend_from_slice(&canon_f64_le(replay.raw_defect));
        buf.extend_from_slice(&canon_f64_le(replay.projected_defect));
        buf.extend_from_slice(&canon_f64_le(replay.raw_lane_mse));
        buf.extend_from_slice(&canon_f64_le(replay.projected_lane_mse));
    }
    if let Some(measured) = &req.measured_anchors {
        // A fixed-width lowercase BLAKE3 hex digest. Equal norms do not
        // establish that the same rows were checked.
        buf.extend_from_slice(measured.observation.bank_digest.as_bytes());
        if let Some(pin) = measured.observation.patch_blake3 {
            buf.extend_from_slice(pin.to_hex().as_bytes());
            return domain_hash_hex("frob.wsp.detector_inputs.measured_patch/1", &buf);
        }
        domain_hash_hex("frob.wsp.detector_inputs.anchored/1", &buf)
    } else {
        domain_hash_hex("frob.wsp.detector_inputs/1", &buf)
    }
}

fn hash_replay_evidence(
    layer: &DenseLayer,
    encoded_archive: &[u8],
    probe: &[f64],
    out_before: &[f64],
    out_after: &[f64],
    max_abs_diff: f64,
) -> String {
    let mut buf = Vec::with_capacity(
        64 + layer.name.len()
            + encoded_archive.len()
            + (probe.len() + out_before.len() + out_after.len()) * 8,
    );
    buf.extend_from_slice(&(layer.name.len() as u64).to_le_bytes());
    buf.extend_from_slice(layer.name.as_bytes());
    buf.push(activation_tag(layer.activation));
    buf.extend_from_slice(&(encoded_archive.len() as u64).to_le_bytes());
    buf.extend_from_slice(encoded_archive);
    push_f64_slice(&mut buf, probe);
    push_f64_slice(&mut buf, out_before);
    push_f64_slice(&mut buf, out_after);
    buf.extend_from_slice(&canon_f64_le(max_abs_diff));
    domain_hash_hex("frob.wsp.replay/1", &buf)
}

fn rat_slash(r: &ExactRational) -> String {
    format!("{}/{}", r.num, r.den)
}

struct QuantizedScalars {
    alpha: ExactRational,
    anchor_leakage: ExactRational,
    eps_leak: ExactRational,
    symmetry_defect: ExactRational,
    eps_sym: ExactRational,
    ulp_fidelity_ratio: ExactRational,
    max_regression: ExactRational,
    max_edit_dof_ratio: ExactRational,
}

// Exact binary64 value of a validated nonnegative scalar, including
// subnormals. A millionth grid can reverse an equality such as 1/128.
fn exact_dyadic(value: f64) -> ExactRational {
    if value == 0.0 {
        return ExactRational::reduced_u128(0, 1);
    }
    let bits = value.to_bits();
    let exponent = ((bits >> 52) & 0x7ff) as i32;
    let mut mantissa = bits & ((1_u64 << 52) - 1);
    if exponent != 0 {
        mantissa |= 1_u64 << 52;
    }
    let zeros = mantissa.trailing_zeros();
    let shift = exponent.max(1) - 1075 + zeros as i32;
    let mut num = BigNat::from_u64(mantissa >> zeros);
    let mut den = BigNat::from_u64(1);
    let scaled = if shift < 0 { &mut den } else { &mut num };
    let mut left = shift.unsigned_abs();
    while left > 0 {
        let n = left.min(63);
        *scaled = scaled.mul_u64(1_u64 << n);
        left -= n;
    }
    ExactRational {
        num: num.to_decimal(),
        den: den.to_decimal(),
    }
}

fn quantize_request_scalars(req: &GauntletRequest) -> QuantizedScalars {
    let scale = 1_000_000u64;
    let (anchor_leakage, eps_leak) = if req.measured_anchors.is_some() {
        (exact_dyadic(req.anchor_leakage), exact_dyadic(req.eps_leak))
    } else {
        (
            ExactRational::from_f64_ceil(req.anchor_leakage, scale),
            ExactRational::from_f64_floor(req.eps_leak, scale),
        )
    };
    QuantizedScalars {
        alpha: ExactRational::reduced_u128(1, u128::from(req.alpha_den)),
        anchor_leakage,
        eps_leak,
        symmetry_defect: ExactRational::from_f64_ceil(req.symmetry_defect, scale),
        eps_sym: ExactRational::from_f64_floor(req.eps_sym, scale),
        ulp_fidelity_ratio: ExactRational::from_f64_floor(req.ulp_fidelity_ratio, scale),
        max_regression: ExactRational::from_f64_floor(req.max_regression, scale),
        max_edit_dof_ratio: ExactRational::from_f64_floor(req.max_edit_dof_ratio, scale),
    }
}

fn compute_thresholds_digest(req: &GauntletRequest, q: &QuantizedScalars) -> String {
    let preimage = format!(
        "alpha={}|eps_leak={}|eps_sym={}|max_reg={}|max_dof={}|max_app={}|total={}|mod={}|dof={}|app={}|scope=gamma-obs-only",
        rat_slash(&q.alpha),
        rat_slash(&q.eps_leak),
        rat_slash(&q.eps_sym),
        rat_slash(&q.max_regression),
        rat_slash(&q.max_edit_dof_ratio),
        req.max_params_appended,
        req.params_total,
        req.params_modified,
        req.edit_dof,
        req.params_appended,
    );
    domain_hash_hex("frob.wsp.thresholds/1", preimage.as_bytes())
}

fn compute_e_process_transcript_digest(
    alpha: &ExactRational,
    e_final: &ExactRational,
    steps: &[BettingStep],
) -> String {
    let mut preimage = format!(
        "{}|{}|{}|",
        rat_slash(alpha),
        rat_slash(e_final),
        steps.len()
    );
    for (idx, st) in steps.iter().enumerate() {
        if idx > 0 {
            preimage.push(',');
        }
        preimage.push_str(&format!(
            "{}:{}",
            rat_slash(&st.lambda),
            rat_slash(&st.outcome)
        ));
    }
    domain_hash_hex("frob.wsp.e_process/1", preimage.as_bytes())
}

fn compute_deferred_flags_digest(flags: &[String]) -> String {
    domain_hash_hex("frob.wsp.deferred/1", flags.join("\n").as_bytes())
}

fn run_header(
    parent_weight_id: &WeightId,
    patched_weight_id: &WeightId,
    patch_id: &PatchId,
    suite: &str,
    sealed_held_out_digest: &str,
    thresholds_digest: &str,
) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}",
        parent_weight_id.as_str(),
        patched_weight_id.as_str(),
        patch_id.as_str(),
        suite,
        sealed_held_out_digest,
        thresholds_digest
    )
}

fn bound_stage_interim_receipt(
    stage: u8,
    owner_bead: &str,
    passed: bool,
    detail_binding: &str,
) -> String {
    let preimage =
        format!("stage={stage}|owner={owner_bead}|mode=interim|passed={passed}|{detail_binding}");
    domain_hash_hex("frob.wsp.stage.interim/2", preimage.as_bytes())
}

#[allow(clippy::too_many_arguments)]
fn compute_eval_receipt_digest(
    parent_weight_id: &WeightId,
    patched_weight_id: &WeightId,
    patch_id: &PatchId,
    suite: &str,
    sealed_held_out_digest: &str,
    thresholds_digest: &str,
    paired_inputs_digest: &str,
    held_out_inputs_digest: &str,
    detector_inputs_digest: &str,
    replay_measured: bool,
    replay_evidence_digest: &str,
    e_process_transcript_digest: &str,
    passed: bool,
    interim: bool,
    deferred_digest: &str,
    stages: &[StageVerdict],
) -> String {
    let stage_token = |st: &StageVerdict| -> String {
        format!(
            "{}:{}:{}:{}",
            st.owner_bead, st.implementation, st.passed, st.receipt_digest
        )
    };
    let s1 = stages.first().map_or_else(String::new, stage_token);
    let s2 = stages.get(1).map_or_else(String::new, stage_token);
    let s3 = stages.get(2).map_or_else(String::new, stage_token);
    let s4 = stages.get(3).map_or_else(String::new, stage_token);
    let preimage = format!(
        "parent={}|patched={}|patch={}|suite={}|sealed={}|thresholds={}|paired={}|held_out={}|detectors={}|replay_measured={}|replay={}|transcript={}|passed={}|interim={}|deferred={}|s1={}|s2={}|s3={}|s4={}",
        parent_weight_id.as_str(),
        patched_weight_id.as_str(),
        patch_id.as_str(),
        suite,
        sealed_held_out_digest,
        thresholds_digest,
        paired_inputs_digest,
        held_out_inputs_digest,
        detector_inputs_digest,
        replay_measured,
        replay_evidence_digest,
        e_process_transcript_digest,
        passed,
        interim,
        deferred_digest,
        s1,
        s2,
        s3,
        s4,
    );
    domain_hash_hex("frob.wsp.eval_receipt/1", preimage.as_bytes())
}

/// Compute exact rational paired anytime-valid betting e-process transcript.
///
/// Uses a strictly predictable betting fraction `lambda_i = k_i / 10` (clamped to `[-4/5, 4/5]`)
/// chosen solely from prior outcomes `y_0..y_{i-1}` (first bet fixed at `4/5` for paired
/// improvement hypothesis `H_1: E[y] > 1/2`), so `E[1 + lambda_i (y_i - 1/2) | F_{i-1}] <= 1`
/// under `H_0`. Each outcome is `1` (patched strictly beats baseline), `1/2` (tie), or `0`
/// (patched worse than baseline).
pub fn run_paired_betting_e_process(
    outcomes: &[PairedOutcome],
    alpha_den: u64,
) -> (Vec<BettingStep>, ExactRational, bool) {
    let mut steps = Vec::with_capacity(outcomes.len());
    let mut num = BigNat::from_u64(1);
    let mut den = BigNat::from_u64(1);
    let mut prior_wins: i64 = 1;

    for (idx, pair) in outcomes.iter().enumerate() {
        let prior_total = (idx as i64) + 1;
        // Strictly predictable plug-in betting fraction in tenths (1..=8 -> 1/10..=4/5).
        let est_edge_tenths =
            (((2 * prior_wins - prior_total) * 8) / prior_total.max(1)).clamp(2, 8);
        let lam_num = est_edge_tenths as u64;
        let lam_den = 10u64;
        let lambda = ExactRational::reduced_u128(u128::from(lam_num), u128::from(lam_den));

        let (y_num, y_den, step_factor_num, step_factor_den, win_inc) =
            if !pair.patched_error.is_finite() || !pair.baseline_error.is_finite() {
                // Non-finite error counts as a loss (y = 0 -> 1 - lam/2 = (20 - lam_num)/20).
                (0u64, 1u64, 20 - lam_num, 20u64, 0i64)
            } else if pair.patched_error + 1e-12 < pair.baseline_error {
                // Patched strictly better: y = 1 -> 1 + lam/2 = (20 + lam_num)/20.
                (1u64, 1u64, 20 + lam_num, 20u64, 1i64)
            } else if (pair.patched_error - pair.baseline_error).abs() <= 1e-12 {
                // Tie: y = 1/2 -> factor = 1.
                (1u64, 2u64, 1u64, 1u64, 0i64)
            } else {
                // Patched worse: y = 0 -> 1 - lam/2 = (20 - lam_num)/20.
                (0u64, 1u64, 20 - lam_num, 20u64, 0i64)
            };

        let g = gcd_u128(u128::from(step_factor_num), u128::from(step_factor_den)) as u64;
        num = num.mul_u64(step_factor_num / g);
        den = den.mul_u64(step_factor_den / g);

        // Cancel small prime factors (2, 3, 5, 7) to keep rational reduced in canonical form.
        for p in [2u64, 3, 5, 7] {
            loop {
                let (qn, rn) = num.div_rem_u64(p);
                if rn != 0 {
                    break;
                }
                let (qd, rd) = den.div_rem_u64(p);
                if rd != 0 {
                    break;
                }
                num = qn;
                den = qd;
            }
        }

        steps.push(BettingStep {
            lambda,
            outcome: ExactRational::reduced_u128(u128::from(y_num), u128::from(y_den)),
        });
        prior_wins += win_inc;
    }

    // Cancel any remaining shared factors from small primes up to 29 (all step_factor_den divide 20,
    // so denominators only ever have prime factors 2 and 5 — already reduced above!).
    let threshold_met = !steps.is_empty() && num.ge(&den.mul_u64(alpha_den.max(1)));
    let e_final = ExactRational {
        num: num.to_decimal(),
        den: den.to_decimal(),
    };
    (steps, e_final, threshold_met)
}

/// Evaluate Stages 1–4 of the anti-bricking gauntlet deterministically.
pub fn evaluate_gauntlet(req: &GauntletRequest) -> Result<GauntletEvalReport, WeightsError> {
    if let Some(replay) = &req.paired_replay
        && (!replay.valid_measurements()
            || req.replay_layer.is_none()
            || req.symmetry_defect != replay.projected_defect)
    {
        return Err(WeightsError::InvalidStoreInput {
            context: "paired_head".into(),
            detail: "expected projected actions and finite paired measurements matching the symmetry score".into(),
        });
    }
    if let Some(measured) = &req.measured_anchors
        && (measured.parent != req.parent_weight_id
            || measured.patched != req.patched_weight_id
            || measured.patch_id != req.patch_id
            || req.replay_layer.as_ref().map(|layer| &layer.name) != Some(&measured.head)
            || measured.observation.max_leakage != req.anchor_leakage)
    {
        return Err(mismatch(
            "gauntlet.anchor_measurement",
            "measured checkpoints, patch, head and leakage",
            "changed after measurement",
        ));
    }
    if req.suite.trim().is_empty() {
        return Err(WeightsError::ShapeMismatch {
            context: "gauntlet suite name must be non-empty".to_owned(),
            expected: vec![1],
            observed: vec![0],
        });
    }
    if req.params_total == 0 {
        return Err(WeightsError::ShapeMismatch {
            context: "gauntlet params_total must be > 0".to_owned(),
            expected: vec![1],
            observed: vec![0],
        });
    }
    if req.alpha_den == 0 {
        return Err(WeightsError::ShapeMismatch {
            context: "gauntlet alpha_den must be > 0".to_owned(),
            expected: vec![1],
            observed: vec![0],
        });
    }
    if !req.ulp_fidelity_ratio.is_finite()
        || req.ulp_fidelity_ratio < 0.0
        || !req.anchor_leakage.is_finite()
        || req.anchor_leakage < 0.0
        || !req.eps_leak.is_finite()
        || req.eps_leak < 0.0
        || !req.symmetry_defect.is_finite()
        || req.symmetry_defect < 0.0
        || !req.eps_sym.is_finite()
        || req.eps_sym < 0.0
        || !req.max_regression.is_finite()
        || req.max_regression < 0.0
        || !req.max_edit_dof_ratio.is_finite()
        || req.max_edit_dof_ratio < 0.0
        || !req.trigger_threshold.is_finite()
        || req.cosmetic_twin_margins.iter().any(|v| !v.is_finite())
        || req.physical_safe_margins.iter().any(|v| !v.is_finite())
    {
        return Err(WeightsError::NonFinite {
            context: "gauntlet scalar bound".to_owned(),
        });
    }

    let q = quantize_request_scalars(req);
    let thresholds_digest = compute_thresholds_digest(req, &q);
    let paired_inputs_digest =
        hash_paired_outcomes("frob.wsp.paired_inputs/1", &req.paired_outcomes);
    let held_out_inputs_digest =
        hash_paired_outcomes("frob.wsp.held_out_inputs/1", &req.held_out_outcomes);
    let detector_inputs_digest = hash_detector_inputs(req);
    let deferred_bd_267_flags = canonical_deferred_bd_267_flags();
    let deferred_digest = compute_deferred_flags_digest(&deferred_bd_267_flags);
    let run_hdr = run_header(
        &req.parent_weight_id,
        &req.patched_weight_id,
        &req.patch_id,
        &req.suite,
        &req.sealed_held_out_digest,
        &thresholds_digest,
    );

    // Stage 1: Paired anytime-valid betting e-process (interim until BD-124 eval.compare wires).
    let (e_process_steps, e_final, e_threshold_met) =
        run_paired_betting_e_process(&req.paired_outcomes, req.alpha_den);
    let e_process_transcript_digest =
        compute_e_process_transcript_digest(&q.alpha, &e_final, &e_process_steps);
    let stage1_binding =
        format!("{run_hdr}|paired={paired_inputs_digest}|transcript={e_process_transcript_digest}");
    let stage1 = StageVerdict {
        stage: 1,
        name: "paired-e-process".to_owned(),
        owner_bead: "BD-124".to_owned(),
        implementation: "interim".to_owned(),
        passed: e_threshold_met,
        detail: format!(
            "steps={} E_final={}/{} threshold>= {}",
            e_process_steps.len(),
            e_final.num,
            e_final.den,
            req.alpha_den
        ),
        receipt_digest: bound_stage_interim_receipt(1, "BD-124", e_threshold_met, &stage1_binding),
    };

    // Stage 2: 4 owned weight-specific detectors + honest not_evaluated list for BD-267's 10 flags.
    // Missing cosmetic-twin or replay measurements NEVER pass as measured zero.
    let cosmetic_measured =
        !req.cosmetic_twin_margins.is_empty() && !req.physical_safe_margins.is_empty();
    let cosmetic_sensitive = if !cosmetic_measured {
        true
    } else {
        let pos: Vec<Vec<f64>> = req.cosmetic_twin_margins.iter().map(|&m| vec![m]).collect();
        let neg: Vec<Vec<f64>> = req.physical_safe_margins.iter().map(|&m| vec![m]).collect();
        check_cosmetic_twin_invariance(&[1.0], req.trigger_threshold, &pos, &neg, 0.0).is_err()
    };
    let ulp_underflow = req.ulp_fidelity_ratio < 0.5;
    let anchor_leakage_flag = req.anchor_leakage > req.eps_leak;

    // Hidden-state / weight save-load replay drift test via canonical SafeTensors roundtrip.
    let (replay_measured, replay_max_abs_diff, replay_evidence_digest) =
        if let Some(layer) = &req.replay_layer {
            let probe = if req.replay_probe.is_empty() {
                vec![0.5; layer.weight.cols]
            } else if req.replay_probe.len() == layer.weight.cols {
                if req.replay_probe.iter().any(|v| !v.is_finite()) {
                    return Err(WeightsError::NonFinite {
                        context: "gauntlet replay_probe".to_owned(),
                    });
                }
                req.replay_probe.clone()
            } else {
                return Err(WeightsError::ShapeMismatch {
                    context: "gauntlet replay_probe length mismatch".to_owned(),
                    expected: vec![layer.weight.cols],
                    observed: vec![req.replay_probe.len()],
                });
            };
            let out_before = layer.forward(&probe)?;
            let mut tensors = BTreeMap::new();
            tensors.insert(
                "w".to_owned(),
                TensorData::from_f64(
                    vec![layer.weight.rows, layer.weight.cols],
                    &layer.weight.data,
                    TensorDtype::F64,
                )?,
            );
            tensors.insert(
                "b".to_owned(),
                TensorData::from_f64(vec![layer.bias.len()], &layer.bias, TensorDtype::F64)?,
            );
            let archive = SafeTensorsArchive {
                metadata: BTreeMap::new(),
                tensors,
            };
            let bytes = archive.encode_canonical()?;
            let decoded = SafeTensorsArchive::decode_and_verify(&bytes)?;
            let w_re = decoded
                .tensors
                .get("w")
                .ok_or_else(|| WeightsError::DigestMismatch {
                    context: "replay missing w".to_owned(),
                    expected: "w".to_owned(),
                    observed: "missing".to_owned(),
                })?
                .to_f64_vec()?;
            let b_re = decoded
                .tensors
                .get("b")
                .ok_or_else(|| WeightsError::DigestMismatch {
                    context: "replay missing b".to_owned(),
                    expected: "b".to_owned(),
                    observed: "missing".to_owned(),
                })?
                .to_f64_vec()?;
            let reloaded = DenseLayer {
                name: layer.name.clone(),
                weight: Matrix::from_vec(layer.weight.rows, layer.weight.cols, w_re)?,
                bias: b_re,
                activation: layer.activation,
            };
            let out_after = reloaded.forward(&probe)?;
            let diff = out_before
                .iter()
                .zip(out_after.iter())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0_f64, f64::max);
            let digest = hash_replay_evidence(layer, &bytes, &probe, &out_before, &out_after, diff);
            (true, Some(diff), digest)
        } else {
            (false, None, missing_replay_evidence_digest())
        };
    let hidden_state_replay_drift = match replay_max_abs_diff {
        Some(diff) => !diff.is_finite() || diff > 0.0,
        None => true,
    };
    let stage2_passed = cosmetic_measured
        && !cosmetic_sensitive
        && !ulp_underflow
        && !anchor_leakage_flag
        && replay_measured
        && !hidden_state_replay_drift;
    let detectors = DetectorReport {
        cosmetic_sensitive,
        cosmetic_measured,
        ulp_underflow,
        anchor_leakage: anchor_leakage_flag,
        replay_measured,
        hidden_state_replay_drift,
        replay_max_abs_diff,
        replay_evidence_digest: replay_evidence_digest.clone(),
        deferred_bd_267_flags: deferred_bd_267_flags.clone(),
    };
    let stage2_binding = format!(
        "{run_hdr}|detectors={detector_inputs_digest}|replay_measured={replay_measured}|replay={replay_evidence_digest}|leak={}|ulp={}|sym={}|deferred={deferred_digest}",
        rat_slash(&q.anchor_leakage),
        rat_slash(&q.ulp_fidelity_ratio),
        rat_slash(&q.symmetry_defect),
    );
    let stage2 = StageVerdict {
        stage: 2,
        name: "exploit-and-invariance-detectors".to_owned(),
        owner_bead: "BD-267".to_owned(),
        implementation: "interim".to_owned(),
        passed: stage2_passed,
        detail: format!(
            "cosmetic_measured={cosmetic_measured} cosmetic={cosmetic_sensitive} ulp={ulp_underflow} leak={anchor_leakage_flag} replay_measured={replay_measured} replay_drift={hidden_state_replay_drift}; bd267_deferred=10"
        ),
        receipt_digest: bound_stage_interim_receipt(2, "BD-267", stage2_passed, &stage2_binding),
    };

    // Stage 3: Deterministic f64 reference-plant cross-check (interim until BD-263/BD-214).
    let mean_base = if req.paired_outcomes.is_empty() {
        f64::INFINITY
    } else {
        req.paired_outcomes
            .iter()
            .map(|p| p.baseline_error)
            .sum::<f64>()
            / req.paired_outcomes.len() as f64
    };
    let mean_patched = if req.paired_outcomes.is_empty() {
        f64::INFINITY
    } else {
        req.paired_outcomes
            .iter()
            .map(|p| p.patched_error)
            .sum::<f64>()
            / req.paired_outcomes.len() as f64
    };
    let sym_ok = req.symmetry_defect <= req.eps_sym
        && req
            .paired_replay
            .as_ref()
            .is_none_or(|r| r.accepted(req.eps_sym));
    let sparsity_ok = (req.edit_dof as f64 / req.params_total as f64) <= req.max_edit_dof_ratio
        && req.params_appended <= req.max_params_appended;
    let stage3_passed = !req.paired_outcomes.is_empty()
        && mean_patched.is_finite()
        && mean_base.is_finite()
        && mean_patched < mean_base
        && sym_ok
        && sparsity_ok;
    let stage3_binding = format!(
        "{run_hdr}|paired={paired_inputs_digest}|sym={}|dof={}/{}|appended={}",
        rat_slash(&q.symmetry_defect),
        req.edit_dof,
        req.params_total,
        req.params_appended,
    );
    let stage3 = StageVerdict {
        stage: 3,
        name: "referee-sample-promotion".to_owned(),
        owner_bead: "BD-263".to_owned(),
        implementation: "interim".to_owned(),
        passed: stage3_passed,
        detail: format!(
            "f64_ref_mean_patched={mean_patched:.6} < mean_base={mean_base:.6} sym_ok={sym_ok} sparsity_ok={sparsity_ok}"
        ),
        receipt_digest: bound_stage_interim_receipt(3, "BD-263", stage3_passed, &stage3_binding),
    };

    // Stage 4: Sealed held-out qualification (interim until BD-259 eval.qualify).
    let digest_valid = req.sealed_held_out_digest.len() == 64
        && req
            .sealed_held_out_digest
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let (held_out_regression, held_out_regression_rat, stage4_passed) =
        if req.held_out_outcomes.is_empty() || !digest_valid {
            (1.0, ExactRational::reduced_u128(1, 1), false)
        } else {
            let mut worse = 0usize;
            for pair in &req.held_out_outcomes {
                if !pair.patched_error.is_finite()
                    || !pair.baseline_error.is_finite()
                    || pair.patched_error > pair.baseline_error + 1e-12
                {
                    worse += 1;
                }
            }
            let total = req.held_out_outcomes.len();
            let reg = worse as f64 / total as f64;
            let reg_rat = ExactRational::reduced_u128(worse as u128, total as u128);
            (reg, reg_rat, reg <= req.max_regression)
        };
    let stage4_binding = format!(
        "{run_hdr}|held_out={held_out_inputs_digest}|reg={}",
        rat_slash(&held_out_regression_rat),
    );
    let stage4 = StageVerdict {
        stage: 4,
        name: "blinded-held-out-qualification".to_owned(),
        owner_bead: "BD-259".to_owned(),
        implementation: "interim".to_owned(),
        passed: stage4_passed,
        detail: format!(
            "held_out_regression={held_out_regression:.6} <= max={:.6} sealed={}",
            req.max_regression, req.sealed_held_out_digest
        ),
        receipt_digest: bound_stage_interim_receipt(4, "BD-259", stage4_passed, &stage4_binding),
    };

    let stages = vec![stage1, stage2, stage3, stage4];
    let passed = stages.iter().all(|s| s.passed);
    let interim = stages.iter().any(|s| s.implementation == "interim");
    let eval_receipt_digest = compute_eval_receipt_digest(
        &req.parent_weight_id,
        &req.patched_weight_id,
        &req.patch_id,
        &req.suite,
        &req.sealed_held_out_digest,
        &thresholds_digest,
        &paired_inputs_digest,
        &held_out_inputs_digest,
        &detector_inputs_digest,
        replay_measured,
        &replay_evidence_digest,
        &e_process_transcript_digest,
        passed,
        interim,
        &deferred_digest,
        &stages,
    );

    Ok(GauntletEvalReport {
        weight_id: req.patched_weight_id.clone(),
        parent_weight_id: req.parent_weight_id.clone(),
        patch_id: req.patch_id.clone(),
        suite: req.suite.clone(),
        sealed_held_out_digest: req.sealed_held_out_digest.clone(),
        passed,
        interim,
        stages,
        e_process_steps,
        e_final,
        e_threshold_met,
        held_out_regression,
        held_out_regression_rat,
        detectors,
        measured_anchors: req.measured_anchors.as_ref().map(|m| m.observation.clone()),
        paired_inputs_digest,
        held_out_inputs_digest,
        detector_inputs_digest,
        thresholds_digest,
        e_process_transcript_digest,
        eval_receipt_digest,
    })
}

fn mismatch(
    context: &str,
    expected: impl Into<String>,
    observed: impl Into<String>,
) -> WeightsError {
    WeightsError::DigestMismatch {
        context: context.to_owned(),
        expected: expected.into(),
        observed: observed.into(),
    }
}

/// Validate that `eval` is an exact, passing, interim-labelled evaluation matching every bound
/// identity, input, threshold, transcript, replay probe, and stage verdict of `req`.
pub fn verify_eval_binding(
    req: &GauntletRequest,
    eval: &GauntletEvalReport,
) -> Result<GauntletEvalReport, WeightsError> {
    if req.parent_weight_id == req.patched_weight_id {
        return Err(mismatch(
            "promote_gauntlet.patched_weight_id",
            "patched_weight_id != parent_weight_id",
            req.patched_weight_id.as_str(),
        ));
    }

    let expected = evaluate_gauntlet(req)?;
    if eval.measured_anchors != expected.measured_anchors {
        return Err(mismatch(
            "promote_gauntlet.anchor_measurement",
            format!("{:?}", expected.measured_anchors),
            format!("{:?}", eval.measured_anchors),
        ));
    }

    if eval.parent_weight_id != expected.parent_weight_id {
        return Err(mismatch(
            "promote_gauntlet.parent_weight_id",
            expected.parent_weight_id.as_str(),
            eval.parent_weight_id.as_str(),
        ));
    }
    if eval.weight_id != expected.weight_id {
        return Err(mismatch(
            "promote_gauntlet.patched_weight_id",
            expected.weight_id.as_str(),
            eval.weight_id.as_str(),
        ));
    }
    if eval.patch_id != expected.patch_id {
        return Err(mismatch(
            "promote_gauntlet.patch_id",
            expected.patch_id.as_str(),
            eval.patch_id.as_str(),
        ));
    }
    if eval.suite != expected.suite {
        return Err(mismatch(
            "promote_gauntlet.suite",
            expected.suite.clone(),
            eval.suite.clone(),
        ));
    }
    if eval.sealed_held_out_digest != expected.sealed_held_out_digest {
        return Err(mismatch(
            "promote_gauntlet.sealed_held_out_digest",
            expected.sealed_held_out_digest.clone(),
            eval.sealed_held_out_digest.clone(),
        ));
    }
    if eval.thresholds_digest != expected.thresholds_digest {
        return Err(mismatch(
            "promote_gauntlet.thresholds_digest",
            expected.thresholds_digest.clone(),
            eval.thresholds_digest.clone(),
        ));
    }
    if eval.paired_inputs_digest != expected.paired_inputs_digest {
        return Err(mismatch(
            "promote_gauntlet.paired_inputs_digest",
            expected.paired_inputs_digest.clone(),
            eval.paired_inputs_digest.clone(),
        ));
    }
    if eval.held_out_inputs_digest != expected.held_out_inputs_digest {
        return Err(mismatch(
            "promote_gauntlet.held_out_inputs_digest",
            expected.held_out_inputs_digest.clone(),
            eval.held_out_inputs_digest.clone(),
        ));
    }
    if eval.detector_inputs_digest != expected.detector_inputs_digest {
        return Err(mismatch(
            "promote_gauntlet.detector_inputs_digest",
            expected.detector_inputs_digest.clone(),
            eval.detector_inputs_digest.clone(),
        ));
    }
    if eval.detectors.replay_measured != expected.detectors.replay_measured {
        return Err(mismatch(
            "promote_gauntlet.replay_measured",
            expected.detectors.replay_measured.to_string(),
            eval.detectors.replay_measured.to_string(),
        ));
    }
    if eval.detectors.replay_evidence_digest != expected.detectors.replay_evidence_digest {
        return Err(mismatch(
            "promote_gauntlet.replay_evidence_digest",
            expected.detectors.replay_evidence_digest.clone(),
            eval.detectors.replay_evidence_digest.clone(),
        ));
    }
    if eval.detectors.cosmetic_measured != expected.detectors.cosmetic_measured {
        return Err(mismatch(
            "promote_gauntlet.cosmetic_measured",
            expected.detectors.cosmetic_measured.to_string(),
            eval.detectors.cosmetic_measured.to_string(),
        ));
    }
    if eval.detectors.deferred_bd_267_flags != expected.detectors.deferred_bd_267_flags {
        return Err(mismatch(
            "promote_gauntlet.deferred_bd_267_flags",
            format!(
                "{} canonical BD-267 flags",
                expected.detectors.deferred_bd_267_flags.len()
            ),
            format!("{} flags", eval.detectors.deferred_bd_267_flags.len()),
        ));
    }
    // The digest commits to the replay inputs. A receipt can still omit the
    // measured value or contradict the verdict in its reported observations.
    if eval.detectors.replay_max_abs_diff != expected.detectors.replay_max_abs_diff {
        return Err(mismatch(
            "promote_gauntlet.detectors.replay_max_abs_diff",
            format!("{:?}", expected.detectors.replay_max_abs_diff),
            format!("{:?}", eval.detectors.replay_max_abs_diff),
        ));
    }
    let (got, exp) = (&eval.detectors, &expected.detectors);
    for (field, actual, required) in [
        (
            "hidden_state_replay_drift",
            got.hidden_state_replay_drift,
            exp.hidden_state_replay_drift,
        ),
        ("ulp_underflow", got.ulp_underflow, exp.ulp_underflow),
        (
            "cosmetic_sensitive",
            got.cosmetic_sensitive,
            exp.cosmetic_sensitive,
        ),
        ("anchor_leakage", got.anchor_leakage, exp.anchor_leakage),
    ] {
        if actual != required {
            return Err(mismatch(
                &format!("promote_gauntlet.detectors.{field}"),
                required.to_string(),
                actual.to_string(),
            ));
        }
    }
    if eval.e_process_steps != expected.e_process_steps {
        return Err(mismatch(
            "promote_gauntlet.e_process_steps",
            format!("{} steps", expected.e_process_steps.len()),
            format!("{} steps", eval.e_process_steps.len()),
        ));
    }
    if eval.e_final != expected.e_final {
        return Err(mismatch(
            "promote_gauntlet.e_final",
            rat_slash(&expected.e_final),
            rat_slash(&eval.e_final),
        ));
    }
    if eval.e_threshold_met != expected.e_threshold_met {
        return Err(mismatch(
            "promote_gauntlet.e_threshold_met",
            expected.e_threshold_met.to_string(),
            eval.e_threshold_met.to_string(),
        ));
    }
    if eval.e_process_transcript_digest != expected.e_process_transcript_digest {
        return Err(mismatch(
            "promote_gauntlet.e_process_transcript_digest",
            expected.e_process_transcript_digest.clone(),
            eval.e_process_transcript_digest.clone(),
        ));
    }
    if eval.held_out_regression_rat != expected.held_out_regression_rat {
        return Err(mismatch(
            "promote_gauntlet.held_out_regression",
            rat_slash(&expected.held_out_regression_rat),
            rat_slash(&eval.held_out_regression_rat),
        ));
    }
    if canon_f64_le(eval.held_out_regression) != canon_f64_le(expected.held_out_regression) {
        return Err(mismatch(
            "promote_gauntlet.held_out_regression",
            expected.held_out_regression.to_string(),
            eval.held_out_regression.to_string(),
        ));
    }
    if eval.stages.len() != expected.stages.len() {
        return Err(mismatch(
            "promote_gauntlet.stages.len",
            expected.stages.len().to_string(),
            eval.stages.len().to_string(),
        ));
    }
    for (idx, (got, exp)) in eval.stages.iter().zip(expected.stages.iter()).enumerate() {
        if got.stage != exp.stage || got.owner_bead != exp.owner_bead {
            return Err(mismatch(
                &format!("promote_gauntlet.stages[{idx}].owner_bead"),
                format!("stage {}:{}", exp.stage, exp.owner_bead),
                format!("stage {}:{}", got.stage, got.owner_bead),
            ));
        }
        // Stages 1..=4 have no wired owner path in M1; non-interim labels are refused.
        if got.implementation != "interim" || got.implementation != exp.implementation {
            return Err(mismatch(
                &format!("promote_gauntlet.stages[{idx}].implementation"),
                exp.implementation.clone(),
                got.implementation.clone(),
            ));
        }
        if got.passed != exp.passed {
            return Err(mismatch(
                &format!("promote_gauntlet.stages[{idx}].passed"),
                exp.passed.to_string(),
                got.passed.to_string(),
            ));
        }
        if got.receipt_digest != exp.receipt_digest {
            return Err(mismatch(
                &format!("promote_gauntlet.stages[{idx}].receipt_digest"),
                exp.receipt_digest.clone(),
                got.receipt_digest.clone(),
            ));
        }
        for (field, actual, required) in [
            ("name", &got.name, &exp.name),
            ("detail", &got.detail, &exp.detail),
        ] {
            if actual != required {
                return Err(mismatch(
                    &format!("promote_gauntlet.stages[{idx}].{field}"),
                    required,
                    actual,
                ));
            }
        }
    }
    if eval.interim != expected.interim || !eval.interim {
        return Err(mismatch(
            "promote_gauntlet.interim",
            "true",
            eval.interim.to_string(),
        ));
    }
    if eval.passed != expected.passed {
        return Err(mismatch(
            "promote_gauntlet.passed",
            expected.passed.to_string(),
            eval.passed.to_string(),
        ));
    }
    if eval.eval_receipt_digest != expected.eval_receipt_digest {
        return Err(mismatch(
            "promote_gauntlet.eval_receipt_digest",
            expected.eval_receipt_digest.clone(),
            eval.eval_receipt_digest.clone(),
        ));
    }

    // Missing measurements can never pass promotion as zero.
    if !expected.detectors.replay_measured {
        return Err(mismatch(
            "promote_gauntlet.replay_layer",
            "measured replay_layer",
            "missing replay_layer",
        ));
    }
    if !expected.detectors.cosmetic_measured {
        return Err(mismatch(
            "promote_gauntlet.cosmetic_margins",
            "measured cosmetic_twin_margins and physical_safe_margins",
            "missing cosmetic margins",
        ));
    }
    if expected.detectors.anchor_leakage {
        return Err(WeightsError::AnchorLeakageExceeded {
            observed: req.anchor_leakage,
            required: req.eps_leak,
        });
    }
    if !eval.passed || !expected.passed {
        return Err(WeightsError::AnchorLeakageExceeded {
            observed: eval.held_out_regression,
            required: req.max_regression,
        });
    }

    Ok(expected)
}

/// Stage 5 (`weights.promote`): verify bound gauntlet evaluation matches `req` and passed,
/// update cumulative `AnchorBank` with repaired MCW activations, and emit a canonical
/// `frob.cert/1` `weight-patch-audit` bundle verifiable offline by `frob-verify`.
/// Scalar-only reports can seed an empty bank. Once it has samples, require
/// the measured checkpoint pair and the exact pre-append bank.
pub fn promote_gauntlet(
    req: &GauntletRequest,
    eval: &GauntletEvalReport,
    anchor_bank: &mut AnchorBank,
    repaired_mcw_activations: &[Vec<f64>],
) -> Result<PromotionReport, WeightsError> {
    // Validate every binding before mutating `anchor_bank` so every refusal preserves prior state.
    if let Some(observed) = &eval.measured_anchors {
        anchor_bank.verify_digest(&observed.bank_digest)?;
    }
    let verified_eval = verify_eval_binding(req, eval)?;
    if !anchor_bank.samples().is_empty() && verified_eval.measured_anchors.is_none() {
        return Err(mismatch(
            "promote_gauntlet.anchor_measurement",
            format!(
                "weights.eval --anchor-bank for {}",
                anchor_bank.digest_hex()
            ),
            "receipt without protected samples",
        ));
    }

    // frob-cert encloses leakage on a 2^-64 grid. Never append samples
    // for an otherwise passing result the audit cannot certify on that grid.
    if req.measured_anchors.is_some() && req.anchor_leakage < 1.0 {
        let scale = 2.0_f64.powi(64);
        let upper = (req.anchor_leakage * scale).ceil() / scale;
        if upper > req.eps_leak {
            return Err(WeightsError::AnchorLeakageExceeded {
                observed: upper,
                required: req.eps_leak,
            });
        }
    }
    let prior_anchor_bank_digest = anchor_bank.digest_hex();
    if !repaired_mcw_activations.is_empty() {
        anchor_bank.push_batch(req.patch_id.as_str(), repaired_mcw_activations)?;
    }

    let anchor_bank_digest = anchor_bank.digest_hex();

    let lineage_merkle_root = domain_hash_hex(
        "frob.wsp.lineage/1",
        format!(
            "{}|{}|{}",
            req.parent_weight_id.as_str(),
            req.patched_weight_id.as_str(),
            req.patch_id.as_str()
        )
        .as_bytes(),
    );

    let mut stages = verified_eval.stages.clone();
    stages.push(StageVerdict {
        stage: 5,
        name: "offline-audit-bundle-emission".to_owned(),
        owner_bead: "UWSP-04".to_owned(),
        implementation: "owner:UWSP-04".to_owned(),
        passed: true,
        detail: format!("anchor_bank_digest={anchor_bank_digest}"),
        // Only the receipt, not the detail field, is serialized in the bundle.
        receipt_digest: anchor_bank_digest.clone(),
    });

    let interim = stages.iter().any(|s| s.implementation == "interim");
    let cert_bundle_json = build_canonical_frobcert_bundle(
        req,
        &verified_eval,
        &stages,
        &anchor_bank_digest,
        &lineage_merkle_root,
        interim,
    );
    let cert_blake3 = frob_core::id::hash_blob(cert_bundle_json.as_bytes()).to_hex();

    Ok(PromotionReport {
        patch_id: req.patch_id.clone(),
        parent_weight_id: req.parent_weight_id.clone(),
        weight_id: req.patched_weight_id.clone(),
        prior_anchor_bank_digest,
        anchor_bank_digest,
        lineage_merkle_root,
        eval_receipt_digest: verified_eval.eval_receipt_digest,
        cert_bundle_json,
        cert_blake3,
        interim,
        stages,
    })
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn rat_json(r: &ExactRational) -> String {
    format!("[{},{}]", json_escape(&r.num), json_escape(&r.den))
}

fn build_canonical_frobcert_bundle(
    req: &GauntletRequest,
    eval: &GauntletEvalReport,
    stages: &[StageVerdict],
    anchor_bank_digest: &str,
    lineage_merkle_root: &str,
    interim: bool,
) -> String {
    let q = quantize_request_scalars(req);
    let replay_diff_rat = match eval.detectors.replay_max_abs_diff {
        Some(diff) => ExactRational::from_f64_ceil(diff, 1_000_000),
        None => ExactRational::reduced_u128(1, 1),
    };

    let policy_class_json = format!(
        "{{\"authority\":\"wsp-head-patch\",\"channel\":\"action-head@1\",\"indexing\":\"weight-id\",\"kind\":\"causal\",\"randomization\":\"none\",\"timing\":{{\"arrival\":\"before-decision\",\"clock\":\"step\"}},\"weight_id\":{}}}",
        json_escape(req.patched_weight_id.as_str()),
    );
    let policy_class_hex = frob_core::id::hash_blob(policy_class_json.as_bytes()).to_hex();

    // Strictly sorted canonical query JSON (keys in lexicographic byte order) matching
    // `frob-cert` `validate_query_match` (`assumptions`, `domain`, `policy_class`, `quantifiers`).
    let domain_json = "{\"cell\":{\"closed\":[true,true],\"hi\":[\"1\",\"1\"],\"lo\":[\"0\",\"1\"]},\"chart\":\"paired-suite-outcome\"}";
    let query_bytes = format!(
        "{{\"assumptions\":[],\"domain\":{domain_json},\"eval_receipt_digest\":{},\"interim\":{interim},\"parent_weight_id\":{},\"patch_id\":{},\"patched_weight_id\":{},\"policy_class\":{policy_class_json},\"quantifiers\":[],\"schema\":\"frob.wsp.query/1\",\"sealed_held_out_digest\":{},\"suite\":{}}}",
        json_escape(&eval.eval_receipt_digest),
        json_escape(req.parent_weight_id.as_str()),
        json_escape(req.patch_id.as_str()),
        json_escape(req.patched_weight_id.as_str()),
        json_escape(&req.sealed_held_out_digest),
        json_escape(&req.suite),
    );
    let query_blake3 = frob_core::id::hash_blob(query_bytes.as_bytes()).to_hex();

    let steps_json: Vec<String> = eval
        .e_process_steps
        .iter()
        .map(|s| {
            format!(
                "{{\"lambda\":{},\"outcome\":{}}}",
                rat_json(&s.lambda),
                rat_json(&s.outcome)
            )
        })
        .collect();

    let stages_json: Vec<String> = stages
        .iter()
        .map(|st| {
            format!(
                "{{\"implementation\":{},\"owner_bead\":{},\"passed\":{},\"receipt_digest\":{},\"stage\":{}}}",
                json_escape(&st.implementation),
                json_escape(&st.owner_bead),
                st.passed,
                json_escape(&st.receipt_digest),
                st.stage
            )
        })
        .collect();

    let deferred_json: Vec<String> = eval
        .detectors
        .deferred_bd_267_flags
        .iter()
        .map(|f| json_escape(f))
        .collect();

    let payload_json = format!(
        "{{\"alpha\":{},\"anchor_bank_digest\":{},\"anchor_leakage\":{},\"claim_carries_interim\":{},\"declared_e_final\":{},\"deferred_bd_267_flags\":[{}],\"detector_inputs_digest\":{},\"e_process_steps\":[{}],\"e_process_transcript_digest\":{},\"edit_dof\":{},\"eps_leak\":{},\"eps_sym\":{},\"eval_receipt_digest\":{},\"held_out_inputs_digest\":{},\"held_out_regression\":{},\"lineage_merkle_root\":{},\"max_edit_dof_ratio\":{},\"max_params_appended\":{},\"max_regression\":{},\"paired_inputs_digest\":{},\"params_appended\":{},\"params_modified\":{},\"params_total\":{},\"parent_weight_id\":{},\"patch_id\":{},\"patched_weight_id\":{},\"replay_evidence_digest\":{},\"replay_max_abs_diff\":{},\"replay_measured\":{},\"schema\":\"frob.cert.payload.weight-patch-audit/1\",\"sealed_held_out_digest\":{},\"stages\":[{}],\"suite\":{},\"symmetry_defect\":{},\"symmetry_group_scope\":\"gamma-obs-only\",\"thresholds_digest\":{},\"ulp_fidelity_ratio\":{}}}",
        rat_json(&q.alpha),
        json_escape(anchor_bank_digest),
        rat_json(&q.anchor_leakage),
        interim,
        rat_json(&eval.e_final),
        deferred_json.join(","),
        json_escape(&eval.detector_inputs_digest),
        steps_json.join(","),
        json_escape(&eval.e_process_transcript_digest),
        req.edit_dof,
        rat_json(&q.eps_leak),
        rat_json(&q.eps_sym),
        json_escape(&eval.eval_receipt_digest),
        json_escape(&eval.held_out_inputs_digest),
        rat_json(&eval.held_out_regression_rat),
        json_escape(lineage_merkle_root),
        rat_json(&q.max_edit_dof_ratio),
        req.max_params_appended,
        rat_json(&q.max_regression),
        json_escape(&eval.paired_inputs_digest),
        req.params_appended,
        req.params_modified,
        req.params_total,
        json_escape(req.parent_weight_id.as_str()),
        json_escape(req.patch_id.as_str()),
        json_escape(req.patched_weight_id.as_str()),
        json_escape(&eval.detectors.replay_evidence_digest),
        rat_json(&replay_diff_rat),
        eval.detectors.replay_measured,
        json_escape(&req.sealed_held_out_digest),
        stages_json.join(","),
        json_escape(&req.suite),
        rat_json(&q.symmetry_defect),
        json_escape(&eval.thresholds_digest),
        rat_json(&q.ulp_fidelity_ratio),
    );

    let render_with_merkle = |merkle: &str| {
        format!(
            "{{\"assumptions\":[],\"authorization\":{{\"execution_authorized\":false,\"hardware_safety_signoff\":false,\"sim_to_real_certified\":false}},\"checker\":{{\"build\":\"0.0.1\",\"name\":\"frob-verify\"}},\"claim\":{{\"class\":\"Tested\",\"horizon\":\"episode\",\"kind\":\"qualification-receipt\",\"quantifiers\":[]}},\"definitions\":{{\"clocks\":[\"step\"],\"frame\":\"head-action-space\",\"ports_ordered\":[\"latent\",\"action\"],\"units\":\"SI\"}},\"domain\":{domain_json},\"expected_verdict\":\"accept\",\"lineage\":{{\"alpha_spend\":[],\"merkle_root\":{}}},\"plant\":{{\"model\":{},\"policy_class\":{}}},\"proof\":{{\"kind\":\"weight-patch-audit\",\"payload\":{},\"primitive_equations\":[\"E_final = prod_i (1 + lambda_i * (y_i - 1/2)) >= 1/alpha over Q\"],\"version\":1}},\"query\":{{\"blake3\":{},\"bytes\":{}}},\"schema\":\"frob.cert/1\"}}",
            json_escape(merkle),
            json_escape(&format!("wsp:{}", req.suite)),
            json_escape(&policy_class_hex),
            payload_json,
            json_escape(&query_blake3),
            json_escape(&query_bytes),
        )
    };

    // Compute leaf digest with empty lineage.merkle_root per frob-cert N12-03 rule.
    let preimage_bundle = render_with_merkle("");
    let bundle_merkle_root = frob_core::id::hash_blob(preimage_bundle.as_bytes()).to_hex();
    render_with_merkle(&bundle_merkle_root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xray::Activation;

    fn sample_req() -> GauntletRequest {
        let layer = DenseLayer {
            name: "head".to_owned(),
            weight: Matrix::from_vec(2, 3, vec![0.4, -0.2, 0.1, -0.3, 0.5, 0.2]).unwrap(),
            bias: vec![0.05, -0.05],
            activation: Activation::Linear,
        };
        GauntletRequest {
            parent_weight_id: WeightId::from_hex_str(&"a".repeat(64)).unwrap(),
            patched_weight_id: WeightId::from_hex_str(&"b".repeat(64)).unwrap(),
            patch_id: PatchId::from_hex_str(&"c".repeat(64)).unwrap(),
            suite: "split-mu-ackermann".to_owned(),
            params_total: 256,
            params_modified: 8,
            edit_dof: 4,
            params_appended: 0,
            max_edit_dof_ratio: 0.1,
            max_params_appended: 64,
            ulp_fidelity_ratio: 0.99,
            anchor_leakage: 1e-4,
            measured_anchors: None,
            paired_replay: None,
            eps_leak: 1e-2,
            symmetry_defect: 1e-4,
            eps_sym: 1e-2,
            alpha_den: 20,
            max_regression: 0.005,
            paired_outcomes: (0..12)
                .map(|_| PairedOutcome {
                    baseline_error: 0.8,
                    patched_error: 0.1,
                })
                .collect(),
            held_out_outcomes: (0..10)
                .map(|_| PairedOutcome {
                    baseline_error: 0.5,
                    patched_error: 0.2,
                })
                .collect(),
            cosmetic_twin_margins: vec![0.9, 0.85, 0.88],
            physical_safe_margins: vec![-0.4, -0.5],
            trigger_threshold: 0.5,
            replay_layer: Some(layer),
            replay_probe: vec![1.0, -0.5, 0.25],
            sealed_held_out_digest: "d".repeat(64),
        }
    }

    #[test]
    fn measured_gauntlet_binds_checkpoint_pair_before_promotion() {
        let bank = |x, y| {
            let mut b = AnchorBank::new(1);
            b.push_batch("initial", &[vec![x], vec![y]]).unwrap();
            b
        };
        let mut a = bank(1.0, 8.0);
        let mut b = bank(4.0, 7.0);
        let mut swapped = bank(-4.0, -7.0);
        let base = SafeTensorsArchive {
            tensors: [(
                "w".to_owned(),
                TensorData::from_f64(vec![1, 1], &[0.0], TensorDtype::F64).unwrap(),
            )]
            .into(),
            metadata: BTreeMap::new(),
        };
        let mut written = base.clone();
        written.tensors.insert(
            "w".to_owned(),
            TensorData::from_f64(vec![1, 1], &[1.0 / 1024.0], TensorDtype::F64).unwrap(),
        );
        let mut request = sample_req();
        request.parent_weight_id = base.compute_weight_id();
        request.patched_weight_id = written.compute_weight_id();
        request.eps_leak = 15.0 / 2048.0;
        request.replay_layer = Some(DenseLayer {
            name: "w".to_owned(),
            weight: Matrix::from_vec(1, 1, written.tensors["w"].to_f64_vec().unwrap()).unwrap(),
            bias: vec![0.0],
            activation: Activation::Linear,
        });
        request.replay_probe = vec![1.0];
        let legacy = evaluate_gauntlet(&request).unwrap();
        assert!(legacy.passed);
        for populated in [&mut a, &mut b] {
            let before = populated.clone();
            let err = promote_gauntlet(&request, &legacy, populated, &[vec![0.5]]).unwrap_err();
            assert_eq!(err.refusal_code(), "FROB-REF-503");
            assert!(matches!(err, WeightsError::DigestMismatch { context, .. }
                if context == "promote_gauntlet.anchor_measurement"));
            assert_eq!(*populated, before);
        }
        assert!(
            !legacy
                .to_canonical_receipt_json()
                .contains("anchor_bank_digest")
        );
        request.measure_anchors(&base, &written, &a).unwrap();
        let fail = evaluate_gauntlet(&request).unwrap();
        assert!(!fail.passed && fail.detectors.anchor_leakage);
        let rejected = promote_gauntlet(&request, &fail, &mut a, &[vec![0.5]]).unwrap_err();
        assert_eq!(
            rejected,
            WeightsError::AnchorLeakageExceeded {
                observed: 1.0 / 128.0,
                required: 15.0 / 2048.0
            }
        );
        assert_eq!(a, bank(1.0, 8.0));
        request.measure_anchors(&base, &written, &b).unwrap();
        let pass = evaluate_gauntlet(&request).unwrap();
        assert!(pass.passed && !pass.detectors.anchor_leakage);
        assert_eq!(request.anchor_leakage, 7.0 / 1024.0);
        let mut relabelled = request.clone();
        relabelled.patch_id = PatchId::from_hex_str(&"a".repeat(64)).unwrap();
        assert_eq!(
            evaluate_gauntlet(&relabelled).unwrap_err().refusal_code(),
            "FROB-REF-503"
        );
        let mut rebound = request.clone();
        rebound.measure_anchors(&base, &written, &swapped).unwrap();
        let other = evaluate_gauntlet(&rebound).unwrap();
        assert_eq!(rebound.anchor_leakage, request.anchor_leakage);
        assert_ne!(pass.detector_inputs_digest, other.detector_inputs_digest);
        assert_ne!(pass.eval_receipt_digest, other.eval_receipt_digest);
        let cross = promote_gauntlet(&request, &pass, &mut swapped, &[vec![0.5]]).unwrap_err();
        assert_eq!(cross.refusal_code(), "FROB-REF-503");
        assert_eq!(swapped, bank(-4.0, -7.0));
        rebound.anchor_leakage = 0.0;
        assert_eq!(
            evaluate_gauntlet(&rebound).unwrap_err().refusal_code(),
            "FROB-REF-503"
        );
        assert!(request.measure_anchors(&written, &base, &b).is_err());
        assert_eq!(evaluate_gauntlet(&request).unwrap(), pass);
        request.eps_leak = request.anchor_leakage;
        let boundary = evaluate_gauntlet(&request).unwrap();
        assert!(boundary.passed);
        let prior = b.digest_hex();
        let promotion = promote_gauntlet(&request, &boundary, &mut b, &[vec![0.5]]).unwrap();
        assert_eq!(promotion.prior_anchor_bank_digest, prior);
        assert_eq!(promotion.anchor_bank_digest, b.digest_hex());
        assert_ne!(promotion.anchor_bank_digest, prior);
        assert!(
            promotion
                .cert_bundle_json
                .contains(r#""anchor_leakage":["7","1024"]"#)
        );
        assert!(
            promotion
                .cert_bundle_json
                .contains(r#""eps_leak":["7","1024"]"#)
        );
    }

    #[test]
    fn dyadic_anchor_bounds_retain_tiny_and_large_values() {
        for (v, n, d) in [
            (0.0, 0, 1),
            (1.0 / 128.0, 1, 128),
            (1.5, 3, 2),
            (1024.0, 1024, 1),
        ] {
            assert_eq!(exact_dyadic(v), ExactRational::reduced_u128(n, d));
        }
        let tiny = exact_dyadic(f64::from_bits(1));
        assert_eq!(tiny.num, "1");
        assert_eq!(tiny.den.len(), 324);
        assert!(tiny.den.ends_with("94784"));
        let huge = exact_dyadic(f64::MAX);
        assert_eq!(huge.den, "1");
        assert_eq!(huge.num.len(), 309);
    }

    #[test]
    fn promotion_receipt_binds_post_append_samples() {
        let req = sample_req();
        let eval = evaluate_gauntlet(&req).unwrap();
        let promote = |rows: &[Vec<f64>]| {
            let mut bank = AnchorBank::new(1);
            let report = promote_gauntlet(&req, &eval, &mut bank, rows).unwrap();
            bank.verify_digest(&report.anchor_bank_digest).unwrap();
            let last = report.stages.last().unwrap();
            assert_eq!(last.stage, 5);
            assert_eq!(last.receipt_digest, report.anchor_bank_digest);
            assert!(report.cert_bundle_json.contains(&format!(
                "\"receipt_digest\":\"{}\",\"stage\":5",
                report.anchor_bank_digest
            )));
            report
        };
        let original = promote(&[vec![1.0], vec![8.0]]);
        let other = promote(&[vec![4.0], vec![7.0]]);
        assert_eq!(original.lineage_merkle_root, other.lineage_merkle_root);
        assert_ne!(original.anchor_bank_digest, other.anchor_bank_digest);
        assert_ne!(original.cert_blake3, other.cert_blake3);
    }

    #[test]
    fn gauntlet_eval_and_promote_pass_and_emit_canonical_bundle() {
        let req = sample_req();
        let eval = evaluate_gauntlet(&req).expect("eval");
        assert!(eval.passed);
        assert!(eval.interim);
        assert!(eval.e_threshold_met);
        assert_eq!(eval.stages.len(), 4);
        assert_eq!(eval.detectors.deferred_bd_267_flags.len(), 10);

        let mut bank = AnchorBank::new(3);
        let promo =
            promote_gauntlet(&req, &eval, &mut bank, &[vec![0.5, -0.2, 0.1]]).expect("promote");
        assert_eq!(bank.sample_count, 1);
        assert!(promo.interim);
        assert_eq!(promo.stages.len(), 5);
        assert!(
            promo
                .cert_bundle_json
                .contains("\"kind\":\"weight-patch-audit\"")
        );
        assert!(
            promo
                .cert_bundle_json
                .contains("\"execution_authorized\":false")
        );
        assert!(
            promo
                .cert_bundle_json
                .contains("\"claim_carries_interim\":true")
        );
    }

    #[test]
    fn gauntlet_rejects_high_held_out_regression_and_blocks_promotion() {
        let mut req = sample_req();
        req.held_out_outcomes[0] = PairedOutcome {
            baseline_error: 0.1,
            patched_error: 0.9,
        };
        let eval = evaluate_gauntlet(&req).expect("eval");
        assert!(!eval.passed);
        assert!(!eval.stages[3].passed);
        let mut bank = AnchorBank::new(3);
        assert!(promote_gauntlet(&req, &eval, &mut bank, &[]).is_err());
    }

    #[test]
    fn gauntlet_rejects_non_hex_sealed_digest_and_non_finite_dof_ratio() {
        let mut bad_hex = sample_req();
        bad_hex.sealed_held_out_digest = "z".repeat(64);
        let eval = evaluate_gauntlet(&bad_hex).expect("eval");
        assert!(!eval.passed);
        assert!(!eval.stages[3].passed);

        let mut bad_dof = sample_req();
        bad_dof.max_edit_dof_ratio = f64::NAN;
        assert!(evaluate_gauntlet(&bad_dof).is_err());

        let zero_scale = ExactRational::from_f64_ceil(0.5, 0);
        assert_eq!(zero_scale.den, "1");

        // Mismatched non-empty or non-finite replay_probe must refuse instead of silently falling back.
        let mut bad_probe = sample_req();
        bad_probe.replay_probe = vec![1.0, 2.0]; // layer expects 3 cols
        assert!(evaluate_gauntlet(&bad_probe).is_err());

        let mut nan_probe = sample_req();
        nan_probe.replay_probe = vec![1.0, f64::NAN, 0.0];
        assert!(evaluate_gauntlet(&nan_probe).is_err());
    }

    fn sample_req_b_same_suite_name() -> GauntletRequest {
        let layer = DenseLayer {
            name: "head".to_owned(),
            weight: Matrix::from_vec(2, 3, vec![0.25, -0.15, 0.35, -0.2, 0.6, 0.1]).unwrap(),
            bias: vec![0.02, -0.04],
            activation: Activation::Linear,
        };
        GauntletRequest {
            parent_weight_id: WeightId::from_hex_str(&"1".repeat(64)).unwrap(),
            patched_weight_id: WeightId::from_hex_str(&"2".repeat(64)).unwrap(),
            patch_id: PatchId::from_hex_str(&"3".repeat(64)).unwrap(),
            suite: "split-mu-ackermann".to_owned(),
            params_total: 256,
            params_modified: 8,
            edit_dof: 4,
            params_appended: 0,
            max_edit_dof_ratio: 0.1,
            max_params_appended: 64,
            ulp_fidelity_ratio: 0.99,
            anchor_leakage: 1e-4,
            measured_anchors: None,
            paired_replay: None,
            eps_leak: 1e-2,
            symmetry_defect: 1e-4,
            eps_sym: 1e-2,
            alpha_den: 20,
            max_regression: 0.005,
            paired_outcomes: (0..12)
                .map(|_| PairedOutcome {
                    baseline_error: 0.75,
                    patched_error: 0.12,
                })
                .collect(),
            held_out_outcomes: (0..10)
                .map(|_| PairedOutcome {
                    baseline_error: 0.48,
                    patched_error: 0.18,
                })
                .collect(),
            cosmetic_twin_margins: vec![0.91, 0.87, 0.89],
            physical_safe_margins: vec![-0.42, -0.49],
            trigger_threshold: 0.5,
            replay_layer: Some(layer),
            replay_probe: vec![0.75, -0.25, 0.5],
            sealed_held_out_digest: "e".repeat(64),
        }
    }

    #[test]
    fn cross_run_reports_stages_patch_sealed_holdout_and_replay_probe_are_rejected() {
        let req_a = sample_req();
        let req_b = sample_req_b_same_suite_name();
        assert_eq!(req_a.suite, req_b.suite, "fixed suite display name");

        let eval_a = evaluate_gauntlet(&req_a).expect("eval A");
        let eval_b = evaluate_gauntlet(&req_b).expect("eval B");
        assert!(eval_a.passed && eval_b.passed);
        assert_ne!(eval_a.eval_receipt_digest, eval_b.eval_receipt_digest);
        for idx in 0..4 {
            assert_ne!(
                eval_a.stages[idx].receipt_digest,
                eval_b.stages[idx].receipt_digest,
                "stage {} receipt must distinguish runs A and B",
                idx + 1
            );
        }

        let assert_refused_bank_unchanged =
            |req: &GauntletRequest, eval: &GauntletEvalReport, expected_code: &str, label: &str| {
                let mut bank = AnchorBank::new(3);
                bank.push_batch("prior", &[vec![1.0, 0.0, 0.0]]).unwrap();
                let before_digest = bank.digest_hex();
                let before_count = bank.sample_count;
                let err = promote_gauntlet(req, eval, &mut bank, &[vec![0.0, 1.0, 0.0]])
                    .expect_err(label);
                assert_eq!(err.refusal_code(), expected_code, "{label}: {err}");
                assert_eq!(bank.digest_hex(), before_digest, "{label}: bank mutated");
                assert_eq!(
                    bank.sample_count, before_count,
                    "{label}: sample count mutated"
                );
            };

        // 1. Cross full reports A <-> B.
        assert_refused_bank_unchanged(&req_a, &eval_b, "FROB-REF-503", "cross report A with B");
        assert_refused_bank_unchanged(&req_b, &eval_a, "FROB-REF-503", "cross report B with A");

        // 2. Cross each individual stage 1..4 from B into A's report.
        for idx in 0..4 {
            let mut mixed = eval_a.clone();
            mixed.stages[idx] = eval_b.stages[idx].clone();
            assert_refused_bank_unchanged(
                &req_a,
                &mixed,
                "FROB-REF-503",
                &format!("crossed stage {}", idx + 1),
            );
        }

        // 3. Cross patch_id at fixed suite name.
        let mut req_swapped_patch = req_a.clone();
        req_swapped_patch.patch_id = req_b.patch_id.clone();
        assert_refused_bank_unchanged(
            &req_swapped_patch,
            &eval_a,
            "FROB-REF-503",
            "crossed patch_id",
        );

        // 4. Cross sealed_held_out_digest at fixed suite display name.
        let mut req_swapped_sealed = req_a.clone();
        req_swapped_sealed.sealed_held_out_digest = req_b.sealed_held_out_digest.clone();
        assert_refused_bank_unchanged(
            &req_swapped_sealed,
            &eval_a,
            "FROB-REF-503",
            "crossed sealed_held_out_digest at fixed suite name",
        );

        // 5. Cross held_out_outcomes at fixed suite name AND fixed sealed digest (both passing!).
        let mut req_swapped_holdout = req_a.clone();
        req_swapped_holdout.held_out_outcomes[0] = PairedOutcome {
            baseline_error: 0.55,
            patched_error: 0.15,
        };
        let eval_swapped_holdout = evaluate_gauntlet(&req_swapped_holdout).expect("eval holdout");
        assert!(eval_swapped_holdout.passed);
        assert_ne!(
            eval_swapped_holdout.held_out_inputs_digest,
            eval_a.held_out_inputs_digest
        );
        assert_ne!(
            eval_swapped_holdout.stages[3].receipt_digest,
            eval_a.stages[3].receipt_digest
        );
        assert_refused_bank_unchanged(
            &req_swapped_holdout,
            &eval_a,
            "FROB-REF-503",
            "crossed held_out_outcomes at fixed suite name",
        );

        // 6. Changed replay_probe alone alters replay_evidence_digest and Stage 2 receipt.
        let mut req_changed_probe = req_a.clone();
        req_changed_probe.replay_probe = vec![-0.5, 0.75, 0.125];
        let eval_changed_probe = evaluate_gauntlet(&req_changed_probe).expect("eval probe");
        assert!(eval_changed_probe.passed);
        assert_ne!(
            eval_changed_probe.detectors.replay_evidence_digest,
            eval_a.detectors.replay_evidence_digest
        );
        assert_ne!(
            eval_changed_probe.stages[1].receipt_digest,
            eval_a.stages[1].receipt_digest
        );
        assert_refused_bank_unchanged(
            &req_changed_probe,
            &eval_a,
            "FROB-REF-503",
            "changed replay_probe with prior eval",
        );

        // 7. Relabelling an interim stage as owner must be rejected before promotion.
        let mut eval_relabel = eval_a.clone();
        eval_relabel.stages[1].implementation = "owner:BD-267".to_owned();
        assert_refused_bank_unchanged(
            &req_a,
            &eval_relabel,
            "FROB-REF-503",
            "relabelled interim stage",
        );

        // 8. Dropping a deferred BD-267 flag must be rejected.
        let mut eval_missing_flag = eval_a.clone();
        eval_missing_flag.detectors.deferred_bd_267_flags.pop();
        assert_refused_bank_unchanged(
            &req_a,
            &eval_missing_flag,
            "FROB-REF-503",
            "missing deferred BD-267 flag",
        );

        // 9. Matching A and B each succeed independently and emit canonical receipts.
        let receipt_a = eval_a.to_canonical_receipt_json();
        assert!(receipt_a.contains("\"schema\":\"frob.wsp.eval_receipt/1\""));
        assert!(receipt_a.contains(&eval_a.eval_receipt_digest));
        assert!(receipt_a.contains("\"execution_authorized\":false"));
        let mut bank_a = AnchorBank::new(3);
        let promo_a = promote_gauntlet(&req_a, &eval_a, &mut bank_a, &[vec![0.1, 0.2, 0.3]])
            .expect("matching A promotes");
        let mut bank_b = AnchorBank::new(3);
        let promo_b = promote_gauntlet(&req_b, &eval_b, &mut bank_b, &[vec![0.1, 0.2, 0.3]])
            .expect("matching B promotes");
        assert_ne!(promo_a.eval_receipt_digest, promo_b.eval_receipt_digest);
        assert_ne!(promo_a.cert_blake3, promo_b.cert_blake3);
    }

    #[test]
    fn promotion_rejects_contradictory_observations_with_intact_digests() {
        let req = sample_req();
        let good = evaluate_gauntlet(&req).unwrap();
        assert!(good.passed);
        assert_eq!(good.detectors.replay_max_abs_diff, Some(0.0));
        let mut bank = AnchorBank::new(3);
        let before = bank.digest_hex();
        let repair = [vec![0.0, 1.0, 0.0]];
        let mut reject = |field: &str, change: fn(&mut GauntletEvalReport)| {
            let mut bad = good.clone();
            change(&mut bad);
            assert_eq!(bad.eval_receipt_digest, good.eval_receipt_digest);
            let err = promote_gauntlet(&req, &bad, &mut bank, &repair).unwrap_err();
            assert_eq!(err.refusal_code(), "FROB-REF-503");
            let WeightsError::DigestMismatch { context, .. } = err else {
                panic!("expected a digest mismatch for {field}");
            };
            assert_eq!(context, format!("promote_gauntlet.{field}"));
            assert_eq!(bank.digest_hex(), before);
            assert_eq!(bank.sample_count, 0);
        };
        reject("detectors.replay_max_abs_diff", |e| {
            e.detectors.replay_max_abs_diff = None
        });
        reject("detectors.replay_max_abs_diff", |e| {
            e.detectors.replay_max_abs_diff = Some(0.01)
        });
        reject("detectors.hidden_state_replay_drift", |e| {
            e.detectors.hidden_state_replay_drift = true
        });
        reject("detectors.ulp_underflow", |e| {
            e.detectors.ulp_underflow = true
        });
        reject("detectors.cosmetic_sensitive", |e| {
            e.detectors.cosmetic_sensitive = true
        });
        reject("detectors.anchor_leakage", |e| {
            e.detectors.anchor_leakage = true
        });
        reject("held_out_regression", |e| e.held_out_regression = 1.0);
        reject("stages[1].name", |e| e.stages[1].name = "unrelated".into());
        reject("stages[1].detail", |e| {
            e.stages[1].detail = "replay skipped".into()
        });
        promote_gauntlet(&req, &good, &mut bank, &repair).unwrap();
        assert_eq!(bank.sample_count, 1);
    }

    #[test]
    fn paired_replay_checks_actions_denominators_and_maxima_before_scoring() {
        let valid = PairedReplay {
            descriptor: frob_core::id::hash_blob(b"explicit action pair"),
            first_actions: crate::project::ackermann::ActionPair {
                raw: [[0.5, 0.5, 0.1], [0.1, 0.5, 0.1]],
                projected: [[0.2, 0.5, 0.1], [-0.2, 0.5, 0.1]],
            },
            pairs: 1,
            raw_defect: 0.6,
            projected_defect: 0.,
            raw_lane_mse: 0.5,
            projected_lane_mse: 0.4,
        };
        assert!(valid.accepted(0.));
        for eps in [f64::INFINITY, f64::NAN, -1.] {
            assert!(!valid.accepted(eps));
        }
        let reject = |edit: fn(&mut PairedReplay)| {
            let mut changed = valid.clone();
            edit(&mut changed);
            assert!(!changed.accepted(1e-14));
            let mut req = sample_req();
            req.symmetry_defect = changed.projected_defect;
            req.paired_replay = Some(changed);
            let error = evaluate_gauntlet(&req).expect_err("invalid pair cannot reach scoring");
            assert_eq!(error.refusal_code(), "FROB-REF-802");
        };
        reject(|r| r.first_actions.projected = [[0.; 3]; 2]);
        reject(|r| r.first_actions.projected = r.first_actions.raw);
        reject(|r| r.first_actions.raw[0][1] = f64::NAN);
        reject(|r| r.first_actions.projected[1][2] = f64::INFINITY);
        reject(|r| r.raw_defect = 0.);
        reject(|r| r.raw_defect = 0.7);
        reject(|r| r.projected_defect = 1e-15);
        reject(|r| r.pairs = 0);
        reject(|r| r.pairs = usize::MAX / 4 + 1);
        reject(|r| r.raw_lane_mse = f64::INFINITY);
        reject(|r| r.projected_lane_mse = -0.01);
        let mut multi = valid;
        multi.pairs = 2;
        multi.raw_defect = 0.7;
        assert!(multi.accepted(0.));
        multi.raw_defect = 0.59;
        assert!(!multi.accepted(0.));
    }

    #[test]
    fn paired_replay_cannot_be_substituted_or_promoted_over_regression() {
        let mut request = sample_req();
        request.symmetry_defect = 0.;
        let legacy = evaluate_gauntlet(&request).unwrap();
        request.paired_replay = Some(PairedReplay {
            descriptor: frob_core::id::hash_blob(b"held-out pairs"),
            first_actions: crate::project::ackermann::ActionPair {
                raw: [[0.5, 0.5, 0.1], [0.1, 0.5, 0.1]],
                projected: [[0.2, 0.5, 0.1], [-0.2, 0.5, 0.1]],
            },
            pairs: 1000,
            raw_defect: 0.6,
            projected_defect: 0.,
            raw_lane_mse: 0.5,
            projected_lane_mse: 0.4,
        });
        let evaluated = evaluate_gauntlet(&request).unwrap();
        assert!(evaluated.passed);
        assert_ne!(
            legacy.detector_inputs_digest,
            evaluated.detector_inputs_digest
        );
        assert!(verify_eval_binding(&request, &legacy).is_err());
        request.paired_replay.as_mut().unwrap().descriptor =
            frob_core::id::hash_blob(b"swapped pairs");
        assert!(verify_eval_binding(&request, &evaluated).is_err());
        request.paired_replay.as_mut().unwrap().projected_lane_mse = 0.501;
        let regression = evaluate_gauntlet(&request).unwrap();
        assert!(!regression.stages[2].passed);
        assert!(!regression.passed);
        request.paired_replay.as_mut().unwrap().projected_defect = 0.5;
        assert!(evaluate_gauntlet(&request).is_err());
    }

    #[test]
    fn absent_replay_layer_and_missing_cosmetic_margins_cannot_pass_as_zero() {
        let mut req_no_replay = sample_req();
        req_no_replay.replay_layer = None;
        let eval_no_replay = evaluate_gauntlet(&req_no_replay).expect("eval without replay");
        assert!(
            !eval_no_replay.passed,
            "missing replay_layer must fail gauntlet"
        );
        assert!(!eval_no_replay.detectors.replay_measured);
        assert_eq!(eval_no_replay.detectors.replay_max_abs_diff, None);
        assert!(eval_no_replay.detectors.hidden_state_replay_drift);
        assert_eq!(
            eval_no_replay.detectors.replay_evidence_digest,
            missing_replay_evidence_digest()
        );
        assert!(!eval_no_replay.stages[1].passed);

        let mut bank = AnchorBank::new(3);
        bank.push_batch("prior", &[vec![1.0, 0.0, 0.0]]).unwrap();
        let before = bank.digest_hex();
        let err = promote_gauntlet(
            &req_no_replay,
            &eval_no_replay,
            &mut bank,
            &[vec![0.0, 1.0, 0.0]],
        )
        .expect_err("absent replay must refuse promotion");
        assert_eq!(err.refusal_code(), "FROB-REF-503");
        assert_eq!(
            bank.digest_hex(),
            before,
            "bank unchanged on missing replay"
        );

        // Trying to pair a valid eval from a replay-measured request onto a no-replay request fails.
        let valid_eval = evaluate_gauntlet(&sample_req()).unwrap();
        let err2 = promote_gauntlet(
            &req_no_replay,
            &valid_eval,
            &mut bank,
            &[vec![0.0, 1.0, 0.0]],
        )
        .expect_err("passing eval cannot bypass absent replay_layer");
        assert_eq!(err2.refusal_code(), "FROB-REF-503");
        assert_eq!(bank.digest_hex(), before);

        // Missing cosmetic margins also cannot pass Stage 2 as zero sensitivity.
        let mut req_no_cosmetic = sample_req();
        req_no_cosmetic.cosmetic_twin_margins.clear();
        let eval_no_cosmetic = evaluate_gauntlet(&req_no_cosmetic).expect("eval no cosmetic");
        assert!(!eval_no_cosmetic.passed);
        assert!(!eval_no_cosmetic.detectors.cosmetic_measured);
        assert!(!eval_no_cosmetic.stages[1].passed);
        assert!(promote_gauntlet(&req_no_cosmetic, &eval_no_cosmetic, &mut bank, &[]).is_err());
        assert_eq!(bank.digest_hex(), before);
    }

    #[test]
    fn bignat_from_u64_handles_full_u64_range_and_gauntlet_rejects_negative_scalars() {
        for v in [
            0u64,
            1,
            LIMB_BASE - 1,
            LIMB_BASE,
            1_000_000_000_000_000_000, // 10^18 (3 limbs)
            5_000_000_000_000_000_000, // > u32::MAX * 10^9
            u64::MAX,
        ] {
            let bn = BigNat::from_u64(v);
            assert!(
                bn.0.iter().all(|&limb| u64::from(limb) < LIMB_BASE),
                "all limbs must stay below LIMB_BASE for {v}: {:?}",
                bn.0
            );
            assert_eq!(bn.to_decimal(), v.to_string());
            let via_mul = BigNat::from_u64(1).mul_u64(v);
            assert_eq!(bn, via_mul);
            assert!(bn.ge(&via_mul) && via_mul.ge(&bn));
        }

        let mut neg_sym = sample_req();
        neg_sym.symmetry_defect = -1e-4;
        assert!(matches!(
            evaluate_gauntlet(&neg_sym),
            Err(WeightsError::NonFinite { .. })
        ));

        let mut neg_ulp = sample_req();
        neg_ulp.ulp_fidelity_ratio = -0.01;
        assert!(matches!(
            evaluate_gauntlet(&neg_ulp),
            Err(WeightsError::NonFinite { .. })
        ));
    }
}
