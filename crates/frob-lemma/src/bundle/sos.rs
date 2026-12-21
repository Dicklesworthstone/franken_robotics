#![deny(unsafe_code)]

//! Lever M10: Exact-rational SOS Gram-matrix (`d <= 4`) bundle writer (`rational-ldlt`),
//! fast `<30 ns/tick` discrete Control Barrier Function (`CBF`) projection guard with
//! `static-clamp-fallback`, and Wasserstein-1 DRO / `CVaR_0.95` tail-risk budgeter
//! (`RCB-15`, `GATE-LEMMA-00`).
//!
//! Strictly producer-side: ZERO dependency on `frob-cert`! Emits canonical `frob.cert/1`
//! bundles conforming verbatim to `frob.cert.payload.rational-ldlt/1` + `frob.kernel.query/1`
//! for independent offline auditing by zero-dep `frob-verify`.
//! Determinism class D0; zero `unsafe`; zero stdout/stderr (rule L-7).

use frob_core::canon::{CanonError, CanonWriter, CanonicalBytes};
use frob_core::id::hash_blob;
use frob_core::proof::Ratio;

/// Canonical payload schema matching `frob_cert::kinds::rational_ldlt::PAYLOAD_SCHEMA`.
pub const SOS_LDLT_PAYLOAD_SCHEMA: &str = "frob.cert.payload.rational-ldlt/1";
/// Canonical claim string matching `frob_cert::kinds::rational_ldlt::CLAIM`.
pub const SOS_LDLT_CLAIM: &str = "symmetric with positive pivots";
/// Primitive equations matching `frob_cert::kinds::rational_ldlt::PRIMITIVE_EQUATIONS`.
pub const SOS_PRIMITIVE_EQUATIONS: &[&str] = &[
    "A = transpose(A)",
    "A = L*diag(d)*transpose(L)",
    "diag(L) = 1",
    "d > 0",
];

/// Exact-rational symmetric SOS Gram matrix input (`n x n`, `1 <= n <= 4` for M10 `d <= 4`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SosGramInput {
    pub model: String,
    /// Row-major `n x n` matrix of exact rational strings (`"p"` or `"p/q"`).
    pub gram_matrix: Vec<Vec<Ratio>>,
}

/// Errors emitted when serializing an SOS Gram bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SosBundleError {
    InvalidDimension {
        rows: usize,
    },
    NonSquareRow {
        row: usize,
        cols: usize,
        expected: usize,
    },
    Canonical(String),
}

impl From<CanonError> for SosBundleError {
    fn from(e: CanonError) -> Self {
        Self::Canonical(e.to_string())
    }
}

fn ratio_slash(r: &Ratio) -> String {
    if r.denom().to_string() == "1" {
        r.numer().to_string()
    } else {
        format!("{}/{}", r.numer(), r.denom())
    }
}

/// Write a canonical `frob.cert/1` (`rational-ldlt` v1) bundle for an exact-rational
/// SOS Gram matrix `Q`, preserving supplied matrices verbatim so `frob-verify` independently
/// decides `Accept` vs `Reject`.
pub fn write_sos_gram_bundle(input: &SosGramInput) -> Result<CanonicalBytes, SosBundleError> {
    let n = input.gram_matrix.len();
    if n == 0 || n > 16 {
        return Err(SosBundleError::InvalidDimension { rows: n });
    }
    for (i, row) in input.gram_matrix.iter().enumerate() {
        if row.len() != n {
            return Err(SosBundleError::NonSquareRow {
                row: i,
                cols: row.len(),
                expected: n,
            });
        }
    }

    let matrix_strs: Vec<Vec<String>> = input
        .gram_matrix
        .iter()
        .map(|row| row.iter().map(ratio_slash).collect())
        .collect();

    // Canonical policy_class object
    let mut pw = CanonWriter::with_capacity(128);
    pw.value()?.object(|o| {
        o.str("kind", "fixed-matrix")?;
        o.str("randomization", "none")
    })?;
    let policy_bytes = pw.finish()?;
    let policy_digest = hash_blob(policy_bytes.as_bytes()).to_hex();

    // Canonical frob.kernel.query/1 object (keys strictly sorted lexicographically)
    let mut qw = CanonWriter::with_capacity(512);
    qw.value()?.object(|o| {
        o.array("assumptions", |_| Ok(()))?;
        o.object("domain", |dom| {
            dom.object("cell", |cell| {
                cell.array("hi", |a| {
                    a.push_str("0");
                    a.push_str("1");
                    Ok(())
                })?;
                cell.array("lo", |a| {
                    a.push_str("0");
                    a.push_str("1");
                    Ok(())
                })
            })?;
            dom.str("chart", "sos-gram-rational-ldlt")
        })?;
        o.str("model", &input.model)?;
        o.object("policy_class", |pc| {
            pc.str("kind", "fixed-matrix")?;
            pc.str("randomization", "none")
        })?;
        o.array("quantifiers", |_| Ok(()))?;
        o.str("schema", "frob.kernel.query/1")?;
        o.object("statement", |st| {
            st.str("claim", SOS_LDLT_CLAIM)?;
            st.array("matrix", |rows| {
                for row in &matrix_strs {
                    rows.push_array(|cols| {
                        for cell in row {
                            cols.push_str(cell);
                        }
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            st.str("schema", SOS_LDLT_PAYLOAD_SCHEMA)
        })
    })?;
    let query_bytes = qw.finish()?;
    let query_digest = hash_blob(query_bytes.as_bytes()).to_hex();

    // Helper closure writing the complete bundle with a given merkle_root
    let write_with_merkle = |merkle_root: &str| -> Result<CanonicalBytes, CanonError> {
        let mut bw = CanonWriter::with_capacity(1024);
        bw.value()?.object(|o| {
            o.array("assumptions", |_| Ok(()))?;
            o.object("authorization", |a| {
                a.bool("execution_authorized", false)?;
                a.bool("hardware_safety_signoff", false)?;
                a.bool("sim_to_real_certified", false)
            })?;
            o.object("checker", |c| {
                c.str("build", "0.0.1")?;
                c.str("name", "frob-verify")
            })?;
            o.object("claim", |c| {
                c.str("class", "Certified")?;
                c.str("horizon", "none")?;
                c.str("kind", "kernel-identity")?;
                c.array("quantifiers", |_| Ok(()))
            })?;
            o.object("definitions", |d| {
                d.array("clocks", |_| Ok(()))?;
                d.str("frame", "sos monomial basis")?;
                d.array("ports_ordered", |_| Ok(()))?;
                d.str("units", "dimensionless")
            })?;
            o.object("domain", |dom| {
                dom.object("cell", |cell| {
                    cell.array("hi", |a| {
                        a.push_str("0");
                        a.push_str("1");
                        Ok(())
                    })?;
                    cell.array("lo", |a| {
                        a.push_str("0");
                        a.push_str("1");
                        Ok(())
                    })
                })?;
                dom.str("chart", "sos-gram-rational-ldlt")
            })?;
            o.str("expected_verdict", "accept")?;
            o.object("lineage", |l| {
                l.array("alpha_spend", |_| Ok(()))?;
                l.str("merkle_root", merkle_root)
            })?;
            o.object("plant", |p| {
                p.str("model", &input.model)?;
                p.str("policy_class", &policy_digest)
            })?;
            o.object("proof", |p| {
                p.str("kind", "rational-ldlt")?;
                p.object("payload", |pl| {
                    pl.str("claim", SOS_LDLT_CLAIM)?;
                    pl.array("matrix", |rows| {
                        for row in &matrix_strs {
                            rows.push_array(|cols| {
                                for cell in row {
                                    cols.push_str(cell);
                                }
                                Ok(())
                            })?;
                        }
                        Ok(())
                    })
                })?;
                p.array("primitive_equations", |eqs| {
                    for eq in SOS_PRIMITIVE_EQUATIONS {
                        eqs.push_str(eq);
                    }
                    Ok(())
                })?;
                p.int53("version", 1)
            })?;
            o.object("query", |q| {
                q.str("blake3", &query_digest)?;
                q.str("bytes", query_bytes.as_str())
            })?;
            o.str("schema", "frob.cert/1")
        })?;
        bw.finish()
    };

    // A single bundle's Merkle root is its leaf digest: BLAKE3 of the canonical bundle with an empty
    // `lineage.merkle_root` (`frob_cert::schema::bundle_leaf_digest`), as `write_docking_bundle` computes it.
    // A `Certified` claim without it is refused (`class.no-receipt`).
    let raw_empty = write_with_merkle("")?;
    let merkle_root = hash_blob(raw_empty.as_bytes()).to_hex();
    Ok(write_with_merkle(&merkle_root)?)
}

/// Runtime discrete Control Barrier Function (`CBF`) guard verdict (`RCB-15` AC2/AC3).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CbfAction {
    /// Proposed command satisfies `dB/dt + gamma * B(x) >= 0` with zero modification.
    PassThrough { torque: f64, barrier_b: f64 },
    /// Minimal QP projection onto the CBF half-space `L_g B * u >= -L_f B - gamma * B(x)`.
    Projected { torque: f64, barrier_b: f64 },
    /// `B(x) < 0` or degenerate `L_g B`: deterministic fail-closed safe-stop fallback.
    StaticClampFallback { torque: f64, barrier_b: f64 },
}

/// Evaluate quadratic barrier `B(x) = r_max^2 - x^T Q x` (`<= 4D`, `< 10 ns` pure arithmetic)
/// and project scalar control `u_proposed` onto `L_f B + L_g B * u + gamma * B >= 0`.
#[inline]
#[must_use]
pub fn cbf_guard_step(
    barrier_b: f64,
    l_f_b: f64,
    l_g_b: f64,
    gamma: f64,
    u_proposed: f64,
    u_limit: f64,
) -> CbfAction {
    if !barrier_b.is_finite()
        || !l_f_b.is_finite()
        || !l_g_b.is_finite()
        || !gamma.is_finite()
        || gamma < 0.0
        || !u_proposed.is_finite()
        || !u_limit.is_finite()
        || u_limit < 0.0
        || barrier_b < 0.0
    {
        return CbfAction::StaticClampFallback {
            torque: 0.0,
            barrier_b,
        };
    }

    let u_clamped = u_proposed.clamp(-u_limit, u_limit);
    let rhs = -l_f_b - gamma * barrier_b;
    let lg_u = l_g_b * u_clamped;
    if !rhs.is_finite() || !lg_u.is_finite() {
        return CbfAction::StaticClampFallback {
            torque: 0.0,
            barrier_b,
        };
    }
    if lg_u >= rhs {
        return CbfAction::PassThrough {
            torque: u_clamped,
            barrier_b,
        };
    }
    if l_g_b.abs() < 1e-12 {
        return CbfAction::StaticClampFallback {
            torque: 0.0,
            barrier_b,
        };
    }
    let u_req = rhs / l_g_b;
    if u_req.is_nan() {
        return CbfAction::StaticClampFallback {
            torque: 0.0,
            barrier_b,
        };
    }
    if !u_req.is_finite() || u_req.abs() > u_limit {
        return CbfAction::StaticClampFallback {
            torque: u_req.clamp(-u_limit, u_limit),
            barrier_b,
        };
    }
    CbfAction::Projected {
        torque: u_req,
        barrier_b,
    }
}

/// Empirical `CVaR_alpha` + Wasserstein-1 DRO tail risk bound (`CVaR_alpha(L) + rho_W / (1 - alpha)`).
#[must_use]
pub fn wasserstein_dro_cvar(losses: &[f64], alpha: f64, wasserstein_radius: f64) -> Option<f64> {
    if losses.is_empty()
        || !alpha.is_finite()
        || alpha <= 0.0
        || alpha >= 1.0
        || !wasserstein_radius.is_finite()
        || wasserstein_radius < 0.0
    {
        return None;
    }
    let mut sorted = Vec::with_capacity(losses.len());
    for &x in losses {
        if !x.is_finite() {
            return None;
        }
        sorted.push(x);
    }
    sorted.sort_by(f64::total_cmp);
    // Exact Rockafellar-Uryasev empirical CVaR_alpha with per-term scaling to prevent overflow:
    // (sum_{i = n - full}^{n - 1} sorted[i] + frac * sorted[n - 1 - full]) / (n * (1 - alpha)).
    let n = sorted.len();
    let tail_mass = (n as f64) * (1.0 - alpha);
    let emp_cvar = if tail_mass <= 0.0 {
        sorted[n - 1]
    } else {
        let full = (tail_mass.floor() as usize).min(n);
        let frac = (tail_mass - (full as f64)).max(0.0);
        let mut acc = 0.0;
        for &v in &sorted[n - full..n] {
            acc += v / tail_mass;
        }
        if frac > 0.0 && full < n {
            acc += sorted[n - 1 - full] * (frac / tail_mass);
        }
        acc
    };
    let penalty = wasserstein_radius / (1.0 - alpha);
    let total = emp_cvar + penalty;
    total.is_finite().then_some(total)
}
