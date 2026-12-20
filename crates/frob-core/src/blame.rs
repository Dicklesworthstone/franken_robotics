#![deny(unsafe_code)]

//! Causal blame attribution (`CausalBlameRecord`) and deterministic paired-study
//! bootstrapper (`paired_bootstrap`) promoted from `AU-03` into Layer-0 `frob-core` (`RCB-12`).
//!
//! Determinism class D0; zero `unsafe`; zero `serde`; zero stdout/stderr (rule L-7).

use crate::canon::{self, CanonError, Canonical, CanonicalBytes, Value};

/// Classification of one causal factor in a counterfactual intervention blame record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BlameRole {
    /// Removing or neutralizing this factor eliminates the failure (necessary cause).
    Necessary,
    /// Part of a minimal disjunctive blocker set where removing any member suffices.
    DisjunctiveBlocker,
    /// Removing this factor does not alter the failure signature.
    Unrelated,
}

impl BlameRole {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Necessary => "necessary",
            Self::DisjunctiveBlocker => "disjunctive-blocker",
            Self::Unrelated => "unrelated",
        }
    }
}

/// One attributed factor inside a [`CausalBlameRecord`].
#[derive(Debug, Clone, PartialEq)]
pub struct BlameFactor {
    pub factor_id: String,
    pub role: BlameRole,
    pub delta_severity: f64,
    pub evidence_ref: String,
}

/// Content-addressed causal attribution record linking a failure signature, minimal
/// witness hash, and ranked causal factors (`frob.causal-blame/1`).
#[derive(Debug, Clone, PartialEq)]
pub struct CausalBlameRecord {
    pub schema: String,
    pub run_id: String,
    pub failure_signature: String,
    pub witness_digest_hex: String,
    pub factors: Vec<BlameFactor>,
}

impl CausalBlameRecord {
    pub const SCHEMA: &'static str = "frob.causal-blame/1";

    #[must_use]
    pub fn new(
        run_id: impl Into<String>,
        failure_signature: impl Into<String>,
        witness_digest_hex: impl Into<String>,
        factors: Vec<BlameFactor>,
    ) -> Self {
        Self {
            schema: Self::SCHEMA.to_owned(),
            run_id: run_id.into(),
            failure_signature: failure_signature.into(),
            witness_digest_hex: witness_digest_hex.into(),
            factors,
        }
    }

    /// Serialize into canonical D0 JSON bytes (`frob_core::canon`).
    pub fn to_canonical_bytes(&self) -> Result<CanonicalBytes, CanonError> {
        canon::to_canonical(self)
    }

    /// Domain-separated 64-hex BLAKE3 digest of this canonical blame record.
    pub fn digest_hex(&self) -> Result<String, CanonError> {
        let bytes = self.to_canonical_bytes()?;
        let mut pre = Vec::with_capacity(Self::SCHEMA.len() + 1 + bytes.as_bytes().len());
        pre.extend_from_slice(Self::SCHEMA.as_bytes());
        pre.push(0);
        pre.extend_from_slice(bytes.as_bytes());
        let d = fs_blake3::hash_bytes(&pre);
        Ok(hex_32(d.as_bytes()))
    }
}

impl Canonical for CausalBlameRecord {
    fn write(&self, value: Value<'_>) -> Result<(), CanonError> {
        value.object(|o| {
            o.str("schema", &self.schema)?;
            o.str("run_id", &self.run_id)?;
            o.str("failure_signature", &self.failure_signature)?;
            o.str("witness_digest_hex", &self.witness_digest_hex)?;
            o.array("factors", |arr| {
                for f in &self.factors {
                    arr.push_object(|fo| {
                        fo.str("factor_id", &f.factor_id)?;
                        fo.str("role", f.role.as_str())?;
                        fo.f64_shortest("delta_severity", f.delta_severity)?;
                        fo.str("evidence_ref", &f.evidence_ref)
                    })?;
                }
                Ok(())
            })
        })
    }
}

/// Deterministic paired bootstrap confidence interval (`seed`-reproducible SplitMix64).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PairedBootstrapResult {
    pub pair_count: usize,
    pub resamples: usize,
    pub seed: u64,
    pub sample_mean_diff: f64,
    pub ci_low: f64,
    pub ci_high: f64,
    pub alpha: f64,
}

/// Compute a deterministic percentile bootstrap CI over paired differences `a[i] - b[i]`.
///
/// Refuses (`None`) on mismatched lengths, empty input, zero resamples, invalid `alpha`,
/// or non-finite observations.
#[must_use]
pub fn paired_bootstrap(
    arm_a: &[f64],
    arm_b: &[f64],
    resamples: usize,
    alpha: f64,
    seed: u64,
) -> Option<PairedBootstrapResult> {
    let n = arm_a.len();
    if n == 0
        || n != arm_b.len()
        || resamples == 0
        || !alpha.is_finite()
        || alpha <= 0.0
        || alpha >= 1.0
    {
        return None;
    }
    let mut diffs = Vec::with_capacity(n);
    let mut sum = 0.0f64;
    for (&a, &b) in arm_a.iter().zip(arm_b.iter()) {
        if !a.is_finite() || !b.is_finite() {
            return None;
        }
        let d = a - b;
        if !d.is_finite() {
            return None;
        }
        diffs.push(d);
        sum += d;
    }
    let sample_mean_diff = sum / (n as f64);
    if !sample_mean_diff.is_finite() {
        return None;
    }

    let mut rng = SplitMix64(seed);
    let mut means = Vec::with_capacity(resamples);
    let n_u64 = n as u64;
    for _ in 0..resamples {
        let mut acc = 0.0f64;
        for _ in 0..n {
            let idx = (rng.next_u64() % n_u64) as usize;
            if let Some(&d) = diffs.get(idx) {
                acc += d;
            }
        }
        let mean = acc / (n as f64);
        if !mean.is_finite() {
            return None;
        }
        means.push(mean);
    }
    means.sort_by(f64::total_cmp);

    let lo_idx = (((alpha / 2.0) * (resamples as f64)).floor() as usize).min(resamples - 1);
    let hi_idx = ((((1.0 - alpha / 2.0) * (resamples as f64)).ceil() as usize).saturating_sub(1))
        .min(resamples - 1)
        .max(lo_idx);
    let ci_low = means.get(lo_idx).copied()?;
    let ci_high = means.get(hi_idx).copied()?;

    Some(PairedBootstrapResult {
        pair_count: n,
        resamples,
        seed,
        sample_mean_diff,
        ci_low,
        ci_high,
        alpha,
    })
}

#[derive(Debug, Clone, Copy)]
struct SplitMix64(u64);

impl SplitMix64 {
    #[inline]
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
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
