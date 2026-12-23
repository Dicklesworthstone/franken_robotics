//! Counterfactual latent X-Ray (`weights.xray`), MLP forward & exact reverse-mode
//! input-output Jacobian conditioning SVD, <= 4096-byte MCP agent surgery brief, and
//! stratified multi-regime dormant-neuron scanner (`weights.dormant`, `FROB-REF-507`).

use std::collections::{BTreeMap, BTreeSet};

use frob_core::canon::CanonWriter;

use crate::domain_hash_hex;
use crate::linalg::{Matrix, thin_svd, thin_svd_with_condition};
use crate::safetensors::TensorData;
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

impl DenseLayer {
    /// Deterministic single-layer forward pass `act(W x + b)`.
    pub fn forward(&self, input: &[f64]) -> Result<Vec<f64>, WeightsError> {
        if self.weight.cols != input.len() || self.bias.len() != self.weight.rows {
            return Err(WeightsError::ShapeMismatch {
                context: format!("DenseLayer `{}`", self.name),
                expected: vec![self.weight.rows, self.weight.cols],
                observed: vec![self.bias.len(), input.len()],
            });
        }
        let z = self.weight.mul_vec(input)?;
        Ok(z.iter()
            .zip(self.bias.iter())
            .map(|(zi, bi)| self.activation.apply(zi + bi))
            .collect())
    }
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
            if layer.weight.cols != cur.len() || layer.bias.len() != layer.weight.rows {
                return Err(WeightsError::ShapeMismatch {
                    context: format!("MlpHead::input_output_jacobian layer `{}`", layer.name),
                    expected: vec![layer.weight.rows, layer.weight.cols],
                    observed: vec![layer.bias.len(), cur.len()],
                });
            }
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
        let distinct_strata: BTreeSet<&str> =
            self.strata_names.iter().map(String::as_str).collect();
        if self.schema != "frob.dormancy/1"
            || !self.eps.is_finite()
            || self.eps <= 0.0
            || distinct_strata.len() < 2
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
        pre.extend_from_slice(&(self.schema.len() as u64).to_le_bytes());
        pre.extend_from_slice(self.schema.as_bytes());
        pre.extend_from_slice(&(self.weight_id.as_str().len() as u64).to_le_bytes());
        pre.extend_from_slice(self.weight_id.as_str().as_bytes());
        pre.extend_from_slice(&(self.layer_name.len() as u64).to_le_bytes());
        pre.extend_from_slice(self.layer_name.as_bytes());
        let eps_clean = if self.eps == 0.0 { 0.0 } else { self.eps };
        pre.extend_from_slice(&eps_clean.to_le_bytes());
        pre.extend_from_slice(&(self.neuron_count as u64).to_le_bytes());
        pre.extend_from_slice(&(self.strata_names.len() as u64).to_le_bytes());
        for s in &self.strata_names {
            pre.extend_from_slice(&(s.len() as u64).to_le_bytes());
            pre.extend_from_slice(s.as_bytes());
        }
        pre.extend_from_slice(&(self.safe_dormant_indices.len() as u64).to_le_bytes());
        for &idx in &self.safe_dormant_indices {
            pre.extend_from_slice(&(idx as u64).to_le_bytes());
        }
        domain_hash_hex("frob.dormancy/1", &pre)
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
        for row in samples {
            if row.len() != d {
                return Err(WeightsError::ShapeMismatch {
                    context: format!("stratum `{stratum}` row width"),
                    expected: vec![d],
                    observed: vec![row.len()],
                });
            }
        }

        let mut stats = Vec::with_capacity(d);
        for j in 0..d {
            let mut vals: Vec<f64> = Vec::with_capacity(samples.len());
            let mut nz = 0usize;
            for row in samples {
                if !row[j].is_finite() {
                    return Err(WeightsError::NonFinite {
                        context: format!("scan_stratified_dormancy stratum `{stratum}`"),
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

/// Paired observations validated before charging for an X-Ray. The action
/// head is always evaluated at the original failure, even with twins.
pub struct XrayTraces {
    failing: Matrix,
    delta: Matrix,
    twin_deltas: Vec<f64>,
}

impl XrayTraces {
    /// `activations` is a contiguous [twin, sample, channel] tensor. Each
    /// twin replaces the failure in its pair with the same passing trace.
    pub fn new(
        failing: Matrix,
        passing: &Matrix,
        activations: Option<&TensorData>,
    ) -> Result<Self, WeightsError> {
        let Some(tensor) = activations else {
            return Ok(Self {
                delta: failing.sub(passing)?,
                failing,
                twin_deltas: Vec::new(),
            });
        };
        let (rows, cols) = (failing.rows, failing.cols);
        let size = failing.data.len();
        if size == 0
            || rows.checked_mul(cols) != Some(size)
            || (passing.rows, passing.cols, passing.data.len()) != (rows, cols, size)
            || !matches!(tensor.shape.as_slice(), [n, r, c] if *n > 0 && (*r, *c) == (rows, cols))
        {
            return Err(WeightsError::InvalidStoreInput {
                context: "cosmetic_twins".into(),
                detail: format!(
                    "expected activations [twins, {rows}, {cols}] matching both traces, with all dimensions positive"
                ),
            });
        }
        let mut twin_deltas = tensor.to_f64_vec()?;
        let mut delta = Matrix::zeros(rows, cols);
        for (i, twin) in twin_deltas.chunks_exact_mut(size).enumerate() {
            for ((value, pass), mean) in twin.iter_mut().zip(&passing.data).zip(&mut delta.data) {
                *value -= pass;
                *mean += (*value - *mean) / (i + 1) as f64;
                if !mean.is_finite() {
                    return Err(WeightsError::NonFinite {
                        context: "cosmetic_twins delta".into(),
                    });
                }
            }
        }
        Ok(Self {
            failing,
            delta,
            twin_deltas,
        })
    }

    /// Compute one SVD of the mean difference, then measure all twins in
    /// that shared basis. Independently fitted bases can flip or permute.
    pub fn diagnose(
        &self,
        weight_id: WeightId,
        head: Option<&MlpHead>,
        anchor_spectral_floor: f64,
        target_dtype: TensorDtype,
    ) -> Result<(XrayReport, String), WeightsError> {
        let report = xray_from_delta(
            weight_id,
            &self.failing,
            &self.delta,
            head,
            anchor_spectral_floor,
            target_dtype,
            None,
        )?;
        let brief = if self.twin_deltas.is_empty() {
            report.to_agent_brief_json()?
        } else {
            let spread = self.spread(&report.causal_directions_vt)?;
            report.render_brief(Some(&spread))?
        };
        Ok((report, brief))
    }

    // For each leading right singular vector v, measure ||(D_i - mean D)v||₂
    // over samples. Include every twin in the RMS, even beyond the preview.
    fn spread(&self, vt: &Matrix) -> Result<TwinSpread, WeightsError> {
        let size = self.delta.data.len();
        let count = self.twin_deltas.len() / size;
        let mut rms = vec![0.0_f64; vt.rows.min(8)];
        let mut preview = Vec::new();
        for (i, twin) in self.twin_deltas.chunks_exact(size).enumerate() {
            let mut deviations = Vec::new();
            for (direction, total) in vt.data.chunks_exact(vt.cols).zip(&mut rms) {
                let mut norm = 0.0_f64;
                for (row, mean) in twin
                    .chunks_exact(vt.cols)
                    .zip(self.delta.data.chunks_exact(vt.cols))
                {
                    let projection = row
                        .iter()
                        .zip(mean)
                        .zip(direction)
                        .map(|((&v, &m), &axis)| (v - m) * axis)
                        .sum::<f64>();
                    norm = norm.hypot(projection);
                }
                *total = total.hypot(norm);
                if i < 8 {
                    deviations.push(norm);
                }
            }
            if i < 8 {
                preview.push(deviations);
            }
        }
        for value in &mut rms {
            *value /= (count as f64).sqrt();
            if !value.is_finite() {
                return Err(WeightsError::NonFinite {
                    context: "cosmetic_twins spread".into(),
                });
            }
        }
        Ok(TwinSpread {
            count,
            rms,
            preview,
        })
    }
}

struct TwinSpread {
    count: usize,
    rms: Vec<f64>,
    preview: Vec<Vec<f64>>,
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
        self.render_brief(None)
    }

    fn render_brief(&self, twins: Option<&TwinSpread>) -> Result<String, WeightsError> {
        let mut top_k = self.singular_values.len().min(8);
        let mut dorm_k = self.dormant_candidates.len().min(16);
        let mut preview = twins.map_or(0, |t| t.preview.len());
        // The brief is the only wire field carrying absolute sensitivity.
        // Keep small, nonzero gains distinguishable from a constant head.
        let sigma_max = if self.jacobian_sigma_max > 0.0 && self.jacobian_sigma_max < 1e-6 {
            format!("{:.6e}", self.jacobian_sigma_max)
        } else {
            format!("{:.6}", self.jacobian_sigma_max)
        };

        loop {
            let mut writer = CanonWriter::new();
            writer
                .value()
                .and_then(|v| {
                    v.object(|o| {
                        // CanonWriter enforces strictly ascending UTF-8 key order.
                        o.str(
                            "anchor_spectral_floor",
                            &format!("{:.6e}", self.anchor_spectral_floor),
                        )?;
                        o.member("authorization", |av| {
                            av.object(|ao| {
                                ao.bool("execution_authorized", false)?;
                                ao.bool("hardware_safety_signoff", false)?;
                                ao.bool("sim_to_real_certified", false)?;
                                Ok(())
                            })
                        })?;
                        o.str(
                            "causal_delta_norm",
                            &format!("{:.6}", self.causal_delta_norm),
                        )?;
                        o.str("causal_directions_digest", &self.causal_directions_digest)?;
                        if let Some(twins) = twins {
                            o.int53("cosmetic_twin_count", twins.count as i64)?;
                            o.array("cosmetic_twin_deviations", |a| {
                                for row in &twins.preview[..preview] {
                                    a.push_array(|values| {
                                        for &value in &row[..top_k] {
                                            values.push_f64_shortest(value)?;
                                        }
                                        Ok(())
                                    })?;
                                }
                                Ok(())
                            })?;
                            o.array("cosmetic_twin_spread", |a| {
                                for &value in &twins.rms[..top_k] {
                                    a.push_f64_shortest(value)?;
                                }
                                Ok(())
                            })?;
                            o.int53("cosmetic_twins_returned", preview as i64)?;
                        }
                        o.array("dormant_candidates", |a| {
                            for &idx in &self.dormant_candidates[..dorm_k] {
                                a.push_int53(idx as i64)?;
                            }
                            Ok(())
                        })?;
                        o.str(
                            "jacobian_condition_number",
                            &format!("{:.6}", self.jacobian_condition_number),
                        )?;
                        o.str("jacobian_sigma_max", &sigma_max)?;
                        o.str("recommended_operator", &self.recommended_operator)?;
                        o.str("schema", "frob.weights.agent_brief/1")?;
                        o.str("target_dtype", self.target_dtype.safetensors_tag())?;
                        o.int53("top_k_returned", top_k as i64)?;
                        o.array("top_singular_values", |a| {
                            for s in &self.singular_values[..top_k] {
                                a.push_str(&format!("{s:.6}"));
                            }
                            Ok(())
                        })?;
                        o.int53("total_singular_modes", self.total_singular_modes as i64)?;
                        o.str("weight_id", self.weight_id.as_str())?;
                        Ok(())
                    })
                })
                .map_err(|e| WeightsError::DigestMismatch {
                    context: format!("agent brief serialize: {e}"),
                    expected: "valid json".to_owned(),
                    observed: "error".to_owned(),
                })?;
            let rendered = writer
                .finish()
                .map_err(|e| WeightsError::DigestMismatch {
                    context: format!("agent brief finish: {e}"),
                    expected: "valid json".to_owned(),
                    observed: "error".to_owned(),
                })?
                .as_str()
                .to_owned();
            if rendered.len() <= MAX_AGENT_BRIEF_BYTES {
                return Ok(rendered);
            }
            if preview > 0 {
                preview /= 2;
            } else if dorm_k > 0 {
                dorm_k /= 2;
            } else if top_k > 0 {
                top_k /= 2;
            } else {
                return Err(WeightsError::InvalidStoreInput {
                    context: "agent_brief".into(),
                    detail: "required fields exceed 4096 bytes".into(),
                });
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
    xray_from_delta(
        weight_id,
        fail_traces,
        &fail_traces.sub(pass_traces)?,
        head,
        anchor_spectral_floor,
        target_dtype,
        dormancy,
    )
}

fn xray_from_delta(
    weight_id: WeightId,
    fail_traces: &Matrix,
    delta: &Matrix,
    head: Option<&MlpHead>,
    anchor_spectral_floor: f64,
    target_dtype: TensorDtype,
    dormancy: Option<&DormancyReceipt>,
) -> Result<XrayReport, WeightsError> {
    let causal_delta_norm = delta.frobenius_norm();
    let svd = thin_svd(delta)?;

    let mut dir_bytes = Vec::new();
    for &v in &svd.vt.data {
        let clean = if v == 0.0 { 0.0 } else { v };
        dir_bytes.extend_from_slice(&clean.to_le_bytes());
    }
    let causal_directions_digest = domain_hash_hex("frob.xray.vt/1", &dir_bytes);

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
                let (j_svd, cond) = thin_svd_with_condition(&jac)?;
                let smax = j_svd.s.first().copied().unwrap_or(0.0);
                let smin = j_svd.s.last().copied().unwrap_or(0.0);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xray_cosmetic_twins_average_out_appearance_direction() {
        let pass = Matrix::from_vec(2, 2, vec![3., 4., 1., -2.]).unwrap();
        let mut twins = [4., 4., 1., -2.].repeat(4);
        twins[15] += 1.;
        let samples = TensorData::from_f64(vec![4, 2, 2], &twins, TensorDtype::F32).unwrap();
        let traces = XrayTraces::new(Matrix::zeros(2, 2), &pass, Some(&samples)).unwrap();
        assert_eq!(traces.delta.data, [1., 0., 0., 0.25]);
        let (report, brief) = traces
            .diagnose(
                WeightId::from_hex_str(&"b".repeat(64)).unwrap(),
                None,
                0.,
                TensorDtype::F32,
            )
            .unwrap();
        assert_eq!(report.singular_values.len(), 2);
        assert!((report.singular_values[0] - 1.).abs() < 1e-12);
        assert!((report.singular_values[1] - 0.25).abs() < 1e-12);
        let spread = traces.spread(&report.causal_directions_vt).unwrap();
        assert_eq!(spread.count, 4);
        assert_eq!(spread.preview[0], [0., 0.25]);
        assert_eq!(spread.preview[3], [0., 0.75]);
        assert_eq!(spread.rms[0], 0.);
        assert!((spread.rms[1] - 3_f64.sqrt() / 4.).abs() < 1e-12);
        assert!(brief.len() <= MAX_AGENT_BRIEF_BYTES);
    }

    #[test]
    fn xray_spread_includes_twins_beyond_the_preview() {
        let pass = Matrix::zeros(1, 1);
        for last in [1., 10.] {
            let mut data = [1.; 9];
            data[8] = last;
            let samples = TensorData::from_f64(vec![9, 1, 1], &data, TensorDtype::F64).unwrap();
            let traces = XrayTraces::new(pass.clone(), &pass, Some(&samples)).unwrap();
            let spread = traces.spread(&Matrix::identity(1)).unwrap();
            assert_eq!(spread.count, 9);
            assert_eq!(spread.preview.len(), 8);
            if last == 1. {
                assert_eq!(traces.delta.data, [1.]);
                assert_eq!(spread.rms, [0.]);
            } else {
                assert_eq!(traces.delta.data, [2.]);
                assert!((spread.rms[0] - 8_f64.sqrt()).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn xray_rejects_misaligned_twins_and_nonfinite_differences() {
        let pass = Matrix::zeros(2, 2);
        for dims in [vec![4, 2], vec![2, 1, 4], vec![1, 2, 4]] {
            let bad = TensorData::from_f64(dims, &[0.; 8], TensorDtype::F64).unwrap();
            assert!(XrayTraces::new(pass.clone(), &pass, Some(&bad)).is_err());
        }
        let twins = TensorData::from_f64(vec![2, 2, 2], &[f64::MAX; 8], TensorDtype::F64).unwrap();
        assert!(XrayTraces::new(pass.clone(), &Matrix::zeros(1, 4), Some(&twins)).is_err());
        let negative = Matrix::from_vec(2, 2, vec![-f64::MAX; 4]).unwrap();
        assert!(matches!(
            XrayTraces::new(pass, &negative, Some(&twins)),
            Err(WeightsError::NonFinite { .. })
        ));
    }

    fn diagnose(readout: Option<Matrix>) -> XrayReport {
        // At the failing mean (the origin), tanh' is exactly one, so the
        // complete two-layer Jacobian must equal the supplied readout.
        let head = readout.map(|weight| MlpHead {
            layers: vec![
                DenseLayer {
                    name: "hidden".into(),
                    weight: Matrix::identity(2),
                    bias: vec![0.0; 2],
                    activation: Activation::Tanh,
                },
                DenseLayer {
                    name: "action".into(),
                    bias: vec![0.0; weight.rows],
                    weight,
                    activation: Activation::Linear,
                },
            ],
        });
        compute_xray(
            WeightId::from_hex_str(&"b".repeat(64)).unwrap(),
            &Matrix::zeros(2, 2),
            &Matrix::identity(2),
            head.as_ref(),
            0.0,
            TensorDtype::F64,
            None,
        )
        .unwrap()
    }

    #[test]
    fn action_units_scale_sensitivity_but_preserve_conditioning() {
        let readout = Matrix::from_vec(3, 2, vec![1., 0., 0., 2., 0., 0.]).unwrap();
        let near = Matrix::from_vec(2, 2, vec![1., 0., 0., 2f64.powi(-42)]).unwrap();
        for exponent in [-950, -44, 0, 44, 950] {
            let scale = 2f64.powi(exponent);
            let report = diagnose(Some(readout.scale(scale)));
            assert_eq!(report.jacobian_sigma_max, 2.0 * scale);
            assert_eq!(report.jacobian_sigma_min, scale);
            assert_eq!(report.jacobian_condition_number, 2.0);
            let brief = report.to_agent_brief_json().unwrap();
            assert!(brief.len() <= MAX_AGENT_BRIEF_BYTES);
            assert!(!brief.contains(r#""jacobian_sigma_max":"0.000000""#));
            let report = diagnose(Some(near.scale(scale)));
            assert_eq!(report.jacobian_condition_number, 2f64.powi(42));
        }
    }

    #[test]
    fn condition_precedes_rounding_back_to_subnormal_action_units() {
        let unit = f64::from_bits(1);
        // J^T J has eigenvalues (3 +/- sqrt(5)) / 2. Restoring the units
        // rounds the singular values to 2 and 1 ulps, losing their ratio.
        let shear = Matrix::from_vec(2, 2, vec![1., 1., 0., 1.]).unwrap();
        let expected = (3.0 + 5.0_f64.sqrt()) / 2.0;
        for j in [shear.clone(), shear.transpose()] {
            let tiny = diagnose(Some(j.scale(unit)));
            assert_eq!(tiny.jacobian_sigma_max, 2.0 * unit);
            assert_eq!(tiny.jacobian_sigma_min, unit);
            assert!((tiny.jacobian_condition_number - expected).abs() < 1e-14);
            assert_eq!(
                tiny.jacobian_condition_number,
                diagnose(Some(j)).jacobian_condition_number
            );
        }
        // A genuinely unrepresentable minimum must still fail closed.
        let lost = Matrix::from_vec(2, 2, vec![1., 2., 0., 1.]).unwrap();
        let report = diagnose(Some(lost.scale(unit)));
        assert_eq!(report.jacobian_sigma_min, 0.0);
        assert_eq!(report.jacobian_condition_number, f64::INFINITY);
    }

    #[test]
    fn saved_tug_action_units_change_gain_but_not_condition() {
        use crate::safetensors::{SafeTensorsArchive, TensorData};

        let saved = include_bytes!("../../frob-verbs/tests/fixtures/tug-100011-tied-8.safetensors");
        let fail = Matrix::from_vec(2, 2, vec![-0.1, 0.3, 0.1, 0.3]).unwrap();
        let pass = Matrix::from_vec(2, 2, vec![0., 0.2, 0., 0.4]).unwrap();
        for scale in [1.0, 2.0_f64.powi(-44), 2.0_f64.powi(20)] {
            let mut archive = SafeTensorsArchive::decode_and_verify(saved).unwrap();
            for name in ["output.weight", "output.bias"] {
                let tensor = archive.tensors.get_mut(name).unwrap();
                let mut values = tensor.to_f64_vec().unwrap();
                for x in &mut values {
                    *x *= scale;
                }
                *tensor =
                    TensorData::from_f64(tensor.shape.clone(), &values, tensor.dtype).unwrap();
            }
            let layer = |name: &str, activation| {
                let weight = &archive.tensors[&format!("{name}.weight")];
                DenseLayer {
                    name: name.into(),
                    weight: Matrix::from_vec(
                        weight.shape[0],
                        weight.shape[1],
                        weight.to_f64_vec().unwrap(),
                    )
                    .unwrap(),
                    bias: archive.tensors[&format!("{name}.bias")]
                        .to_f64_vec()
                        .unwrap(),
                    activation,
                }
            };
            let head = MlpHead {
                layers: vec![
                    layer("hidden", Activation::Tanh),
                    layer("output", Activation::Linear),
                ],
            };
            let report = compute_xray(
                archive.compute_weight_id(),
                &fail,
                &pass,
                Some(&head),
                0.0,
                TensorDtype::F64,
                None,
            )
            .unwrap();
            // The saved head's two Jacobian columns at [0, 0.3] are orthogonal.
            assert!((report.jacobian_sigma_max / scale - 0.5891211556282876).abs() < 1e-13);
            assert!((report.jacobian_sigma_min / scale - 0.16805737590101413).abs() < 1e-13);
            assert!((report.jacobian_condition_number - 3.5054763438367647).abs() < 1e-12);
        }
    }

    #[test]
    fn rank_loss_and_absent_head_have_distinct_diagnostics() {
        let dependent = Matrix::from_vec(3, 2, vec![1., 3., 2., 6., -2., -6.]).unwrap();
        for weight in [Matrix::zeros(3, 2), dependent.scale(2f64.powi(44))] {
            assert_eq!(
                diagnose(Some(weight)).jacobian_condition_number,
                f64::INFINITY
            );
        }
        let absent = diagnose(None);
        assert_eq!(absent.jacobian_condition_number, 1.0);
        assert_eq!(absent.jacobian_sigma_max, 0.0);
        assert_eq!(absent.jacobian_sigma_min, 0.0);
    }

    #[test]
    fn dormancy_receipt_digest_is_length_prefixed_and_enforces_schema() {
        let wid = WeightId::from_hex_str(&"a".repeat(64)).unwrap();
        let mut strata = BTreeMap::new();
        strata.insert("dry".to_owned(), vec![vec![0.0, 0.5], vec![0.0, 0.6]]);
        strata.insert("wet".to_owned(), vec![vec![0.0, 0.7], vec![0.0, 0.8]]);
        let mut receipt = scan_stratified_dormancy(wid.clone(), "head", &strata, 1e-4).unwrap();
        assert_eq!(receipt.safe_dormant_indices, vec![0]);
        assert!(receipt.verify_neurons(&wid, "head", &[0]).is_ok());

        // Tampering with schema must be rejected even if digest were recomputed.
        receipt.schema = "frob.dormancy/999".to_owned();
        receipt.receipt_digest = receipt.compute_digest();
        assert!(receipt.verify_neurons(&wid, "head", &[0]).is_err());
    }

    #[test]
    fn scan_stratified_dormancy_rejects_mismatched_rows_when_first_row_is_empty() {
        let wid = WeightId::from_hex_str(&"b".repeat(64)).unwrap();
        let mut strata = BTreeMap::new();
        strata.insert("dry".to_owned(), vec![vec![], vec![1.0, 2.0]]);
        strata.insert("wet".to_owned(), vec![vec![]]);
        assert!(matches!(
            scan_stratified_dormancy(wid, "head", &strata, 1e-4),
            Err(WeightsError::ShapeMismatch { .. })
        ));
    }
}
