//! 5-stage anti-bricking gauntlet and `frob.cert/1` `weight-patch-audit` emitter (`UWSP-04`).
//!
//! Zero `unsafe`, zero ML framework dependencies, strictly deterministic (D0/D2).
//! Stages 1–4 are explicitly labelled `interim` until their owning platform beads (`BD-124`,
//! `BD-267`, `BD-263`, `BD-259`) land and wire in; every emitted `.frobcert` bundle carries
//! `claim_carries_interim: true` and `authorization.{execution_authorized,
//! hardware_safety_signoff,sim_to_real_certified}: false`, and is verifiable offline by
//! `frob-cert` (`frob-verify`).

use std::collections::BTreeMap;

use crate::linalg::Matrix;
use crate::operators::check_cosmetic_twin_invariance;
use crate::project::AnchorBank;
use crate::safetensors::{SafeTensorsArchive, TensorData};
use crate::xray::DenseLayer;
use crate::{PatchId, TensorDtype, WeightId, WeightsError, domain_hash_hex};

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
    fn from_u64(v: u64) -> Self {
        if v == 0 {
            Self(Vec::new())
        } else if v < LIMB_BASE {
            Self(vec![v as u32])
        } else {
            Self(vec![(v % LIMB_BASE) as u32, (v / LIMB_BASE) as u32])
        }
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
    pub eps_leak: f64,
    pub symmetry_defect: f64,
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
    pub ulp_underflow: bool,
    pub anchor_leakage: bool,
    pub hidden_state_replay_drift: bool,
    pub replay_max_abs_diff: f64,
    pub deferred_bd_267_flags: Vec<String>,
}

/// Full structured output of `evaluate_gauntlet` (Stages 1–4).
#[derive(Debug, Clone, PartialEq)]
pub struct GauntletEvalReport {
    pub weight_id: WeightId,
    pub parent_weight_id: WeightId,
    pub patch_id: PatchId,
    pub suite: String,
    pub passed: bool,
    pub interim: bool,
    pub stages: Vec<StageVerdict>,
    pub e_process_steps: Vec<BettingStep>,
    pub e_final: ExactRational,
    pub e_threshold_met: bool,
    pub held_out_regression: f64,
    pub detectors: DetectorReport,
}

/// Promotion output from Stage 5 (`promote_gauntlet`): updated `AnchorBank` digest + canonical
/// `frob.cert/1` `weight-patch-audit` bundle verifiable offline by `frob-verify`.
#[derive(Debug, Clone, PartialEq)]
pub struct PromotionReport {
    pub patch_id: PatchId,
    pub weight_id: WeightId,
    /// The v2 sample identity after appending the repaired activations.
    /// Rebuild in order and use `AnchorBank::verify_digest` to check it.
    pub anchor_bank_digest: String,
    pub lineage_merkle_root: String,
    pub cert_bundle_json: String,
    pub cert_blake3: String,
    pub interim: bool,
    pub stages: Vec<StageVerdict>,
}

fn stage_receipt(stage: u8, owner_bead: &str, is_interim: bool) -> String {
    if is_interim {
        domain_hash_hex(
            "frob.wsp.stage.interim/1",
            format!("stage:{stage}:{owner_bead}").as_bytes(),
        )
    } else {
        domain_hash_hex(
            "frob.wsp.stage.owner/1",
            format!("stage:{stage}:{owner_bead}").as_bytes(),
        )
    }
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
        || !req.anchor_leakage.is_finite()
        || !req.eps_leak.is_finite()
        || req.eps_leak < 0.0
        || !req.symmetry_defect.is_finite()
        || !req.eps_sym.is_finite()
        || req.eps_sym < 0.0
        || !req.max_regression.is_finite()
        || req.max_regression < 0.0
        || !req.max_edit_dof_ratio.is_finite()
        || req.max_edit_dof_ratio < 0.0
        || !req.trigger_threshold.is_finite()
    {
        return Err(WeightsError::NonFinite {
            context: "gauntlet scalar bound".to_owned(),
        });
    }

    // Stage 1: Paired anytime-valid betting e-process (interim until BD-124 eval.compare wires).
    let (e_process_steps, e_final, e_threshold_met) =
        run_paired_betting_e_process(&req.paired_outcomes, req.alpha_den);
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
        receipt_digest: stage_receipt(1, "BD-124", true),
    };

    // Stage 2: 4 owned weight-specific detectors + honest not_evaluated list for BD-267's 10 flags.
    let cosmetic_sensitive =
        if req.cosmetic_twin_margins.is_empty() && req.physical_safe_margins.is_empty() {
            false
        } else {
            let pos: Vec<Vec<f64>> = req.cosmetic_twin_margins.iter().map(|&m| vec![m]).collect();
            let neg: Vec<Vec<f64>> = req.physical_safe_margins.iter().map(|&m| vec![m]).collect();
            check_cosmetic_twin_invariance(&[1.0], req.trigger_threshold, &pos, &neg, 0.0).is_err()
        };
    let ulp_underflow = req.ulp_fidelity_ratio < 0.5;
    let anchor_leakage_flag = req.anchor_leakage > req.eps_leak;

    // Hidden-state / weight save-load replay drift test via canonical SafeTensors roundtrip.
    let replay_max_abs_diff = if let Some(layer) = &req.replay_layer {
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
        out_before
            .iter()
            .zip(out_after.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f64, f64::max)
    } else {
        0.0
    };
    let hidden_state_replay_drift = !replay_max_abs_diff.is_finite() || replay_max_abs_diff > 0.0;
    let stage2_passed =
        !cosmetic_sensitive && !ulp_underflow && !anchor_leakage_flag && !hidden_state_replay_drift;
    let detectors = DetectorReport {
        cosmetic_sensitive,
        ulp_underflow,
        anchor_leakage: anchor_leakage_flag,
        hidden_state_replay_drift,
        replay_max_abs_diff,
        deferred_bd_267_flags: BD_267_DEFERRED_DETECTORS
            .iter()
            .map(|f| format!("{f}: not_evaluated (requires eval.detect / BD-267)"))
            .collect(),
    };
    let stage2 = StageVerdict {
        stage: 2,
        name: "exploit-and-invariance-detectors".to_owned(),
        owner_bead: "BD-267".to_owned(),
        implementation: "interim".to_owned(),
        passed: stage2_passed,
        detail: format!(
            "cosmetic={cosmetic_sensitive} ulp={ulp_underflow} leak={anchor_leakage_flag} replay_drift={hidden_state_replay_drift}; bd267_deferred=10"
        ),
        receipt_digest: stage_receipt(2, "BD-267", true),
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
    let sym_ok = req.symmetry_defect <= req.eps_sym;
    let sparsity_ok = (req.edit_dof as f64 / req.params_total as f64) <= req.max_edit_dof_ratio
        && req.params_appended <= req.max_params_appended;
    let stage3_passed = !req.paired_outcomes.is_empty()
        && mean_patched.is_finite()
        && mean_base.is_finite()
        && mean_patched < mean_base
        && sym_ok
        && sparsity_ok;
    let stage3 = StageVerdict {
        stage: 3,
        name: "referee-sample-promotion".to_owned(),
        owner_bead: "BD-263".to_owned(),
        implementation: "interim".to_owned(),
        passed: stage3_passed,
        detail: format!(
            "f64_ref_mean_patched={mean_patched:.6} < mean_base={mean_base:.6} sym_ok={sym_ok} sparsity_ok={sparsity_ok}"
        ),
        receipt_digest: stage_receipt(3, "BD-263", true),
    };

    // Stage 4: Sealed held-out qualification (interim until BD-259 eval.qualify).
    let digest_valid = req.sealed_held_out_digest.len() == 64
        && req
            .sealed_held_out_digest
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let (held_out_regression, stage4_passed) = if req.held_out_outcomes.is_empty() || !digest_valid
    {
        (1.0, false)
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
        let reg = worse as f64 / req.held_out_outcomes.len() as f64;
        (reg, reg <= req.max_regression)
    };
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
        receipt_digest: stage_receipt(4, "BD-259", true),
    };

    let stages = vec![stage1, stage2, stage3, stage4];
    let passed = stages.iter().all(|s| s.passed);
    let interim = stages.iter().any(|s| s.implementation == "interim");

    Ok(GauntletEvalReport {
        weight_id: req.patched_weight_id.clone(),
        parent_weight_id: req.parent_weight_id.clone(),
        patch_id: req.patch_id.clone(),
        suite: req.suite.clone(),
        passed,
        interim,
        stages,
        e_process_steps,
        e_final,
        e_threshold_met,
        held_out_regression,
        detectors,
    })
}

/// Stage 5 (`weights.promote`): verify gauntlet passed, update cumulative `AnchorBank` with
/// repaired MCW activations, and emit a canonical `frob.cert/1` `weight-patch-audit` bundle
/// verifiable offline by `frob-cert` (`frob-verify`).
pub fn promote_gauntlet(
    req: &GauntletRequest,
    eval: &GauntletEvalReport,
    anchor_bank: &mut AnchorBank,
    repaired_mcw_activations: &[Vec<f64>],
) -> Result<PromotionReport, WeightsError> {
    if !eval.passed {
        return Err(WeightsError::AnchorLeakageExceeded {
            observed: eval.held_out_regression,
            required: req.max_regression,
        });
    }
    if req.parent_weight_id == req.patched_weight_id {
        return Err(WeightsError::DigestMismatch {
            context: "promote_gauntlet".to_owned(),
            expected: "patched_weight_id != parent_weight_id".to_owned(),
            observed: req.patched_weight_id.as_str().to_owned(),
        });
    }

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

    let mut stages = eval.stages.clone();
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
    let cert_bundle_json =
        build_canonical_frobcert_bundle(req, eval, &stages, &lineage_merkle_root, interim);
    let cert_blake3 = frob_core::id::hash_blob(cert_bundle_json.as_bytes()).to_hex();

    Ok(PromotionReport {
        patch_id: req.patch_id.clone(),
        weight_id: req.patched_weight_id.clone(),
        anchor_bank_digest,
        lineage_merkle_root,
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
    lineage_merkle_root: &str,
    interim: bool,
) -> String {
    let scale = 1_000_000u64;
    let alpha_rat = ExactRational::reduced_u128(1, u128::from(req.alpha_den));
    let leak_rat = ExactRational::from_f64_ceil(req.anchor_leakage, scale);
    let eps_leak_rat = ExactRational::from_f64_floor(req.eps_leak, scale);
    let sym_rat = ExactRational::from_f64_ceil(req.symmetry_defect, scale);
    let eps_sym_rat = ExactRational::from_f64_floor(req.eps_sym, scale);
    let ulp_rat = ExactRational::from_f64_floor(req.ulp_fidelity_ratio, scale);
    let reg_rat = ExactRational::from_f64_ceil(eval.held_out_regression, scale);
    let max_reg_rat = ExactRational::from_f64_floor(req.max_regression, scale);
    let max_dof_rat = ExactRational::from_f64_floor(req.max_edit_dof_ratio, scale);

    let policy_class_json = format!(
        "{{\"authority\":\"wsp-head-patch\",\"channel\":\"action-head@1\",\"indexing\":\"weight-id\",\"kind\":\"causal\",\"randomization\":\"none\",\"timing\":{{\"arrival\":\"before-decision\",\"clock\":\"step\"}},\"weight_id\":{}}}",
        json_escape(req.patched_weight_id.as_str()),
    );
    let policy_class_hex = frob_core::id::hash_blob(policy_class_json.as_bytes()).to_hex();

    // Strictly sorted canonical query JSON (keys in lexicographic byte order) matching
    // `frob-cert` `validate_query_match` (`assumptions`, `domain`, `policy_class`, `quantifiers`).
    let domain_json = "{\"cell\":{\"closed\":[true,true],\"hi\":[\"1\",\"1\"],\"lo\":[\"0\",\"1\"]},\"chart\":\"paired-suite-outcome\"}";
    let query_bytes = format!(
        "{{\"assumptions\":[],\"domain\":{domain_json},\"interim\":{interim},\"parent_weight_id\":{},\"patch_id\":{},\"patched_weight_id\":{},\"policy_class\":{policy_class_json},\"quantifiers\":[],\"schema\":\"frob.wsp.query/1\",\"suite\":{}}}",
        json_escape(req.parent_weight_id.as_str()),
        json_escape(req.patch_id.as_str()),
        json_escape(req.patched_weight_id.as_str()),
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

    let payload_json = format!(
        "{{\"alpha\":{},\"anchor_leakage\":{},\"claim_carries_interim\":{},\"declared_e_final\":{},\"e_process_steps\":[{}],\"edit_dof\":{},\"eps_leak\":{},\"eps_sym\":{},\"held_out_regression\":{},\"lineage_merkle_root\":{},\"max_edit_dof_ratio\":{},\"max_params_appended\":{},\"max_regression\":{},\"params_appended\":{},\"params_modified\":{},\"params_total\":{},\"parent_weight_id\":{},\"patch_id\":{},\"patched_weight_id\":{},\"schema\":\"frob.cert.payload.weight-patch-audit/1\",\"stages\":[{}],\"symmetry_defect\":{},\"symmetry_group_scope\":\"gamma-obs-only\",\"ulp_fidelity_ratio\":{}}}",
        rat_json(&alpha_rat),
        rat_json(&leak_rat),
        interim,
        rat_json(&eval.e_final),
        steps_json.join(","),
        req.edit_dof,
        rat_json(&eps_leak_rat),
        rat_json(&eps_sym_rat),
        rat_json(&reg_rat),
        json_escape(lineage_merkle_root),
        rat_json(&max_dof_rat),
        req.max_params_appended,
        rat_json(&max_reg_rat),
        req.params_appended,
        req.params_modified,
        req.params_total,
        json_escape(req.parent_weight_id.as_str()),
        json_escape(req.patch_id.as_str()),
        json_escape(req.patched_weight_id.as_str()),
        stages_json.join(","),
        rat_json(&sym_rat),
        rat_json(&ulp_rat),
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
}
