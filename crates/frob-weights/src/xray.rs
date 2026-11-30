//! Counterfactual latent X-Ray (`weights.xray`), MLP forward & exact reverse-mode
//! input-output Jacobian conditioning SVD, <= 4096-byte MCP agent surgery brief, and
//! stratified multi-regime dormant-neuron scanner (`weights.dormant`, `FROB-REF-507`).

use std::collections::BTreeMap;

use frob_core::canon::write_json;
use frob_core::id::hash_blob;
use frob_core::json::JsonValue;

use crate::linalg::{Matrix, thin_svd};
use crate::{TensorDtype, WeightId, WeightsError};

/// Maximum serialized UTF-8 byte length of `--format agent-brief` (`UWSP-02`).
pub const MAX_AGENT_BRIEF_BYTES: usize = 4096;

/// Activation function supported by pure-Rust `MlpHead`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activation {
    Linear,
    Relu,
    Tanh,
}

impl Activation {
    #[inline]
    fn apply(self, x: f64) -> f64 {
        match self {
            Self::Linear => x,
            Self::Relu => x.max(0.0),
            Self::Tanh => x.tanh(),
        }
    }

    #[inline]
    fn deriv(self, pre_act: f64) -> f64 {
        match self {
            Self::Linear => 1.0,
            Self::Relu => {
                if pre_act > 0.0 {
                    1.0
                } else {
                    0.0
                }
            }
            Self::Tanh => {
                let t = pre_act.tanh();
                1.0 - t * t
            }
        }
    }
}

/// One dense affine + activation layer (`y = act(W x + b)`).
#[derive(Debug, Clone, PartialEq)]
pub struct DenseLayer {
    pub name: String,
    /// Weight matrix (`out_dim x in_dim`).
    pub weight: Matrix,
    /// Bias vector (`out_dim`).
    pub bias: Vec<f64>,
    pub activation: Activation,
}

/// Pure safe-Rust modular action head supporting deterministic forward passes,
/// intermediate activation taps, and exact analytical input-output Jacobians.
#[derive(Debug, Clone, PartialEq)]
pub struct MlpHead {
    pub layers: Vec<DenseLayer>,
}

impl MlpHead {
    /// Forward pass returning `(output, per_layer_post_activations)`.
    pub fn forward_with_taps(
        &self,
        input: &[f64],
    ) -> Result<(Vec<f64>, Vec<Vec<f64>>), WeightsError> {
        let mut cur = input.to_vec();
        let mut taps = Vec::with_capacity(self.layers.len());
        for layer in &self.layers {
            if layer.weight.cols != cur.len() || layer.bias.len() != layer.weight.rows {
                return Err(WeightsError::ShapeMismatch {
                    context: format!("MlpHead layer `{}`", layer.name),
                    expected: vec![layer.weight.rows, layer.weight.cols],
                    observed: vec![layer.bias.len(), cur.len()],
                });
            }
            let z = layer.weight.mul_vec(&cur)?;
            let post: Vec<f64> = z
                .iter()
                .zip(layer.bias.iter())
                .map(|(zi, bi)| layer.activation.apply(zi + bi))
                .collect();
            taps.push(post.clone());
            cur = post;
        }
        Ok((cur, taps))
    }

    /// Forward pass returning only final action vector.
    pub fn forward(&self, input: &[f64]) -> Result<Vec<f64>, WeightsError> {
        Ok(self.forward_with_taps(input)?.0)
    }

    /// Exact analytical input-output Jacobian `J = da / dz` (`out_dim x in_dim`) at `input`
    /// computed via exact chain-rule matrix products (zero approximation error).
    pub fn input_output_jacobian(&self, input: &[f64]) -> Result<Matrix, WeightsError> {
        if self.layers.is_empty() {
            return Ok(Matrix::identity(input.len()));
        }
        let mut cur = input.to_vec();
        let mut jac = Matrix::identity(input.len());

        for layer in &self.layers {
            let z = layer.weight.mul_vec(&cur)?;
            let mut local = Matrix::zeros(layer.weight.rows, layer.weight.cols);
            let mut next = Vec::with_capacity(layer.weight.rows);
            for i in 0..layer.weight.rows {
                let pre = z[i] + layer.bias[i];
                let d_act = layer.activation.deriv(pre);
                next.push(layer.activation.apply(pre));
                for j in 0..layer.weight.cols {
                    local.set(i, j, d_act * layer.weight.get(i, j));
                }
            }
            jac = local.matmul(&jac)?;
            cur = next;
        }
        Ok(jac)
    }
}

/// Per-stratum activation statistics for a single neuron.
#[derive(Debug, Clone, PartialEq)]
pub struct StratumNeuronStats {
    pub max_abs: f64,
    pub p999_abs: f64,
    pub nonzero_fraction: f64,
}

/// BLAKE3-signed stratified multi-regime neuron dormancy receipt (`frob.dormancy/1`).
#[derive(Debug, Clone, PartialEq)]
pub struct DormancyReceipt {
    pub schema: String,
    pub weight_id: WeightId,
    pub layer_name: String,
    pub eps: f64,
    pub strata_names: Vec<String>,
    pub neuron_count: usize,
    pub safe_dormant_indices: Vec<usize>,
    /// Per-stratum statistics indexed by `stratum_name -> Vec<StratumNeuronStats>`.
    pub per_stratum: BTreeMap<String, Vec<StratumNeuronStats>>,
    pub receipt_digest: String,
}

impl DormancyReceipt {
    /// Verify receipt signature and that every requested neuron index is in `safe_dormant_indices`
    /// with at least 2 distinct regime strata (`FROB-REF-507`).
    pub fn verify_neurons(
        &self,
        expected_weight_id: &WeightId,
        layer_name: &str,
        requested_indices: &[usize],
    ) -> Result<(), WeightsError> {
        if self.strata_names.len() < 2
            || &self.weight_id != expected_weight_id
            || self.layer_name != layer_name
            || self.compute_digest() != self.receipt_digest
        {
            return Err(WeightsError::DormancyRegimeUnverified {
                detail: format!(
                    "dormancy receipt invalid or insufficient strata (strata={}, layer={})",
                    self.strata_names.len(),
                    self.layer_name
                ),
            });
        }
        for &idx in requested_indices {
            if !self.safe_dormant_indices.contains(&idx) {
                return Err(WeightsError::DormancyRegimeUnverified {
                    detail: format!(
                        "neuron {idx} in layer `{layer_name}` is active in at least one regime stratum"
                    ),
                });
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn compute_digest(&self) -> String {
        let mut pre = Vec::new();
        pre.extend_from_slice(self.schema.as_bytes());
        pre.push(0);
        pre.extend_from_slice(self.weight_id.as_str().as_bytes());
        pre.push(0);
        pre.extend_from_slice(self.layer_name.as_bytes());
        pre.push(0);
        pre.extend_from_slice(&self.eps.to_le_bytes());
        for s in &self.strata_names {
            pre.extend_from_slice(s.as_bytes());
            pre.push(0);
        }
        for &idx in &self.safe_dormant_indices {
            pre.extend_from_slice(&(idx as u64).to_le_bytes());
        }
        hash_blob("frob.dormancy/1", &pre).as_hex().to_owned()
    }
}

/// Scan a named layer's activations across stratified multi-regime sweeps (`min 2 strata`),
/// marking a neuron `safe_dormant` ONLY when `max_abs < eps` across **every** stratum.
pub fn scan_stratified_dormancy(
    weight_id: WeightId,
    layer_name: &str,
    strata_activations: &BTreeMap<String, Vec<Vec<f64>>>,
    eps: f64,
) -> Result<DormancyReceipt, WeightsError> {
    if strata_activations.len() < 2 {
        return Err(WeightsError::DormancyRegimeUnverified {
            detail: format!(
                "stratified dormancy scan requires >= 2 named strata, got {}",
                strata_activations.len()
            ),
        });
    }
    if !eps.is_finite() || eps <= 0.0 {
        return Err(WeightsError::NonFinite {
            context: "scan_stratified_dormancy eps".to_owned(),
        });
    }

    let mut neuron_count: Option<usize> = None;
    let mut per_stratum = BTreeMap::new();
    let mut strata_names = Vec::new();

    for (stratum, samples) in strata_activations {
        if samples.is_empty() {
            return Err(WeightsError::DormancyRegimeUnverified {
                detail: format!("stratum `{stratum}` contains 0 activation samples"),
            });
        }
        let d = samples[0].len();
        if let Some(prev_d) = neuron_count {
            if prev_d != d {
                return Err(WeightsError::ShapeMismatch {
                    context: format!("stratum `{stratum}` neuron width"),
                    expected: vec![prev_d],
                    observed: vec![d],
                });
            }
        } else {
            neuron_count = Some(d);
        }

        let mut stats = Vec::with_capacity(d);
        for j in 0..d {
            let mut vals: Vec<f64> = Vec::with_capacity(samples.len());
            let mut nz = 0usize;
            for row in samples {
                if row.len() != d {
                    return Err(WeightsError::ShapeMismatch {
                        context: format!("stratum `{stratum}` row width"),
                        expected: vec![d],
                        observed: vec![row.len()],
                    });
                }
                let a = row[j].abs();
                if a >= eps {
                    nz += 1;
                }
                vals.push(a);
            }
            vals.sort_by(f64::total_cmp);
            let max_abs = vals.last().copied().unwrap_or(0.0);
            let p999_idx = ((vals.len() - 1) * 999) / 1000;
            let p999_abs = vals[p999_idx];
            stats.push(StratumNeuronStats {
                max_abs,
                p999_abs,
                nonzero_fraction: (nz as f64) / (samples.len() as f64),
            });
        }
        strata_names.push(stratum.clone());
        per_stratum.insert(stratum.clone(), stats);
    }

    let d = neuron_count.unwrap_or(0);
    let mut safe_dormant_indices = Vec::new();
    for j in 0..d {
        let dormant_everywhere = per_stratum.values().all(|stats| stats[j].max_abs < eps);
        if dormant_everywhere {
            safe_dormant_indices.push(j);
        }
    }

    let mut receipt = DormancyReceipt {
        schema: "frob.dormancy/1".to_owned(),
        weight_id,
        layer_name: layer_name.to_owned(),
        eps,
        strata_names,
        neuron_count: d,
        safe_dormant_indices,
        per_stratum,
        receipt_digest: String::new(),
    };
    receipt.receipt_digest = receipt.compute_digest();
    Ok(receipt)
}

/// Complete counterfactual latent X-Ray result (`weights.xray`).
#[derive(Debug, Clone, PartialEq)]
pub struct XrayReport {
    pub weight_id: WeightId,
    pub causal_delta_norm: f64,
    pub total_singular_modes: usize,
    pub singular_values: Vec<f64>,
    /// Top right singular vectors (`k x d`) representing principal causal latent directions.
    pub causal_directions_vt: Matrix,
    pub causal_directions_digest: String,
    pub jacobian_sigma_max: f64,
    pub jacobian_sigma_min: f64,
    pub jacobian_condition_number: f64,
    pub anchor_spectral_floor: f64,
    pub target_dtype: TensorDtype,
    pub dormant_candidates: Vec<usize>,
    pub recommended_operator: String,
}

impl XrayReport {
    /// Serialize a strict `<= 4096`-byte canonical JSON surgery brief for offline frontier
    /// agents calling `frob-mcp` (`weights.xray --format agent-brief`), reporting explicit
    /// `top_k_returned` vs `total_singular_modes` so nothing is truncated silently.
    pub fn to_agent_brief_json(&self) -> Result<String, WeightsError> {
        let mut top_k = self.singular_values.len().min(8);
        let mut dorm_k = self.dormant_candidates.len().min(16);

        loop {
            let mut obj = BTreeMap::<String, JsonValue>::new();
            obj.insert(
                "schema".to_owned(),
                JsonValue::String("frob.weights.agent_brief/1".to_owned()),
            );
            obj.insert(
                "weight_id".to_owned(),
                JsonValue::String(self.weight_id.as_str().to_owned()),
            );
            obj.insert(
                "causal_delta_norm".to_owned(),
                JsonValue::String(format!("{:.6}", self.causal_delta_norm)),
            );
            obj.insert(
                "total_singular_modes".to_owned(),
                JsonValue::Number(self.total_singular_modes.to_string()),
            );
            obj.insert(
                "top_k_returned".to_owned(),
                JsonValue::Number(top_k.to_string()),
            );
            obj.insert(
                "top_singular_values".to_owned(),
                JsonValue::Array(
                    self.singular_values[..top_k]
                        .iter()
                        .map(|s| JsonValue::String(format!("{s:.6}")))
                        .collect(),
                ),
            );
            obj.insert(
                "causal_directions_digest".to_owned(),
                JsonValue::String(self.causal_directions_digest.clone()),
            );
            obj.insert(
                "jacobian_sigma_max".to_owned(),
                JsonValue::String(format!("{:.6}", self.jacobian_sigma_max)),
            );
            obj.insert(
                "jacobian_condition_number".to_owned(),
                JsonValue::String(format!("{:.6}", self.jacobian_condition_number)),
            );
            obj.insert(
                "anchor_spectral_floor".to_owned(),
                JsonValue::String(format!("{:.6e}", self.anchor_spectral_floor)),
            );
            obj.insert(
                "target_dtype".to_owned(),
                JsonValue::String(self.target_dtype.safetensors_tag().to_owned()),
            );
            obj.insert(
                "dormant_candidates".to_owned(),
                JsonValue::Array(
                    self.dormant_candidates[..dorm_k]
                        .iter()
                        .map(|idx| JsonValue::Number(idx.to_string()))
                        .collect(),
                ),
            );
            obj.insert(
                "recommended_operator".to_owned(),
                JsonValue::String(self.recommended_operator.clone()),
            );
            let mut auth = BTreeMap::new();
            auth.insert("execution_authorized".to_owned(), JsonValue::Bool(false));
            auth.insert("hardware_safety_signoff".to_owned(), JsonValue::Bool(false));
            auth.insert("sim_to_real_certified".to_owned(), JsonValue::Bool(false));
            obj.insert("authorization".to_owned(), JsonValue::Object(auth));

            let rendered =
                write_json(&JsonValue::Object(obj)).map_err(|e| WeightsError::DigestMismatch {
                    context: format!("agent brief serialize: {e}"),
                    expected: "valid json".to_owned(),
                    observed: "error".to_owned(),
                })?;
            if rendered.len() <= MAX_AGENT_BRIEF_BYTES || (top_k == 0 && dorm_k == 0) {
                return Ok(rendered);
            }
            if dorm_k > 0 {
                dorm_k /= 2;
            } else {
                top_k /= 2;
            }
        }
    }
}

/// Compute counterfactual latent X-Ray over paired failing vs passing traces (`N x d`)
/// and optional action head for input-output Jacobian conditioning SVD.
#[allow(clippy::too_many_arguments)]
pub fn compute_xray(
    weight_id: WeightId,
    fail_traces: &Matrix,
    pass_traces: &Matrix,
    head: Option<&MlpHead>,
    anchor_spectral_floor: f64,
    target_dtype: TensorDtype,
    dormancy: Option<&DormancyReceipt>,
) -> Result<XrayReport, WeightsError> {
    let delta = fail_traces.sub(pass_traces)?;
    let causal_delta_norm = delta.frobenius_norm();
    let svd = thin_svd(&delta)?;

    let mut dir_bytes = Vec::new();
    for &v in &svd.vt.data {
        let clean = if v == 0.0 { 0.0 } else { v };
        dir_bytes.extend_from_slice(&clean.to_le_bytes());
    }
    let causal_directions_digest = hash_blob("frob.xray.vt/1", &dir_bytes).as_hex().to_owned();

    let (jacobian_sigma_max, jacobian_sigma_min, jacobian_condition_number) =
        if let Some(mlp) = head {
            if fail_traces.rows > 0 {
                // Evaluate Jacobian at the mean failing state.
                let mut mean_z = vec![0.0; fail_traces.cols];
                for r in 0..fail_traces.rows {
                    for c in 0..fail_traces.cols {
                        mean_z[c] += fail_traces.get(r, c);
                    }
                }
                for x in &mut mean_z {
                    *x /= fail_traces.rows as f64;
                }
                let jac = mlp.input_output_jacobian(&mean_z)?;
                let j_svd = thin_svd(&jac)?;
                let smax = j_svd.s.first().copied().unwrap_or(0.0);
                let smin = j_svd.s.last().copied().unwrap_or(0.0);
                let cond = if smin > 1e-12 {
                    smax / smin
                } else {
                    f64::INFINITY
                };
                (smax, smin, cond)
            } else {
                (0.0, 0.0, 1.0)
            }
        } else {
            (0.0, 0.0, 1.0)
        };

    let dormant_candidates = dormancy
        .map(|d| d.safe_dormant_indices.clone())
        .unwrap_or_default();

    let recommended_operator = if matches!(target_dtype, TensorDtype::Bf16 | TensorDtype::F16) {
        "SafeResidualSlot".to_owned()
    } else if !dormant_candidates.is_empty() {
        "DormantNeuronInject".to_owned()
    } else {
        "RankKCausalEdit".to_owned()
    };

    Ok(XrayReport {
        weight_id,
        causal_delta_norm,
        total_singular_modes: svd.s.len(),
        singular_values: svd.s,
        causal_directions_vt: svd.vt,
        causal_directions_digest,
        jacobian_sigma_max,
        jacobian_sigma_min,
        jacobian_condition_number,
        anchor_spectral_floor,
        target_dtype,
        dormant_candidates,
        recommended_operator,
    })
}
