#![deny(unsafe_code)]

//! Budgeted hierarchical delta-debugging shrinker (`WorldShrinker`) harvested from
//! `AU-03` (`tools/kitchen_demo/world_shrinker.test.ts`) into Layer-0 `frob-core` (`RCB-12`).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr (rule L-7).
//! Guarantees:
//! - Preserves exact failure signature (`expected_signature`).
//! - Never accepts a clean run or a run whose failure signature changed.
//! - Enforces a strict evaluation budget (`max_evaluations`) and returns the
//!   smallest accepted witness ever observed (never a later rejected candidate).

/// Failure-preservation verdict returned by a shrinker predicate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShrinkVerdict {
    /// Failure reproduced with exact canonical failure signature.
    Reproduced { signature: String },
    /// Candidate passed cleanly (no failure) — MUST NOT be accepted.
    Clean,
    /// Candidate failed with a malformed or incompatible state — MUST NOT be accepted.
    Invalid { reason: String },
}

/// Budget configuration for [`shrink_sequence`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShrinkBudget {
    /// Hard upper bound on predicate evaluations (including baseline verification).
    pub max_evaluations: usize,
    /// Minimum retained element count (defaults to `1`).
    pub min_elements: usize,
}

impl Default for ShrinkBudget {
    fn default() -> Self {
        Self {
            max_evaluations: 128,
            min_elements: 1,
        }
    }
}

/// Deterministic shrinkage receipt produced by [`shrink_sequence`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShrinkResult<T> {
    pub initial_size: usize,
    pub minimal_items: Vec<T>,
    pub expected_signature: String,
    pub evaluations: usize,
    pub budget_exhausted: bool,
    pub witness_digest_hex: String,
}

impl<T> ShrinkResult<T> {
    /// Reduction ratio `(initial - minimal) / initial` in `[0.0, 1.0]`.
    #[must_use]
    pub fn reduction_ratio(&self) -> f64 {
        if self.initial_size == 0 {
            return 0.0;
        }
        let dropped = self.initial_size.saturating_sub(self.minimal_items.len());
        (dropped as f64) / (self.initial_size as f64)
    }
}

/// Error returned when baseline verification fails (clean baseline, wrong signature, or zero budget).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShrinkError {
    ZeroBudget,
    BaselineDidNotReproduce { detail: String },
}

fn tag_matches(observed: &str, expected: &str) -> bool {
    observed.as_bytes() == expected.as_bytes()
}

/// Deterministically shrink `items` using ddmin / binary chunk-splitting while strictly
/// preserving `expected_signature` under `budget.max_evaluations`.
///
/// The `fingerprint` function maps each element to canonical bytes so `witness_digest_hex`
/// is content-addressed by BLAKE3 (`frob.shrink-witness/1`).
pub fn shrink_sequence<T, F, H>(
    items: &[T],
    expected_signature: &str,
    budget: ShrinkBudget,
    mut check: F,
    fingerprint: H,
) -> Result<ShrinkResult<T>, ShrinkError>
where
    T: Clone,
    F: FnMut(&[T]) -> ShrinkVerdict,
    H: Fn(&T) -> Vec<u8>,
{
    if budget.max_evaluations == 0 {
        return Err(ShrinkError::ZeroBudget);
    }

    let mut evaluations = 1usize;
    match check(items) {
        ShrinkVerdict::Reproduced {
            signature: observed,
        } if tag_matches(&observed, expected_signature) => {}
        ShrinkVerdict::Reproduced {
            signature: observed,
        } => {
            return Err(ShrinkError::BaselineDidNotReproduce {
                detail: format!(
                    "baseline signature `{observed}` != expected `{expected_signature}`"
                ),
            });
        }
        ShrinkVerdict::Clean => {
            return Err(ShrinkError::BaselineDidNotReproduce {
                detail: "baseline passed cleanly (no failure to shrink)".to_owned(),
            });
        }
        ShrinkVerdict::Invalid { reason } => {
            return Err(ShrinkError::BaselineDidNotReproduce {
                detail: format!("baseline invalid: {reason}"),
            });
        }
    }

    let mut best: Vec<T> = items.to_vec();
    let mut granularity: usize = 2;
    let mut converged = best.len() <= budget.min_elements;

    while !converged && evaluations < budget.max_evaluations {
        let n = best.len();
        let chunks = granularity.min(n);
        let base_chunk = n / chunks;
        let rem = n % chunks;

        let mut ranges: Vec<(usize, usize)> = Vec::with_capacity(chunks);
        let mut cursor = 0usize;
        for i in 0..chunks {
            let sz = base_chunk + usize::from(i < rem);
            ranges.push((cursor, cursor + sz));
            cursor += sz;
        }

        let mut reduced = false;
        let mut stopped_by_budget = false;

        // Phase 1: try keeping a single chunk (aggressive binary reduction)
        if chunks >= 2 {
            for &(start, end) in &ranges {
                let cand_len = end.saturating_sub(start);
                if cand_len < budget.min_elements || cand_len >= best.len() {
                    continue;
                }
                if evaluations >= budget.max_evaluations {
                    stopped_by_budget = true;
                    break;
                }
                let Some(slice) = best.get(start..end) else {
                    continue;
                };
                evaluations += 1;
                if matches!(
                    check(slice),
                    ShrinkVerdict::Reproduced { signature: ref observed } if tag_matches(observed, expected_signature)
                ) {
                    best = slice.to_vec();
                    granularity = 2;
                    reduced = true;
                    break;
                }
            }
        }

        if reduced {
            if best.len() <= budget.min_elements {
                converged = true;
            }
            continue;
        }
        if stopped_by_budget {
            break;
        }

        // Phase 2: try removing one chunk (complement). When `chunks == 2`, the complements
        // are identical to the two chunks already evaluated in Phase 1.
        if chunks != 2 {
            for &(start, end) in &ranges {
                let cand_len = best.len().saturating_sub(end.saturating_sub(start));
                if cand_len < budget.min_elements || cand_len >= best.len() {
                    continue;
                }
                if evaluations >= budget.max_evaluations {
                    stopped_by_budget = true;
                    break;
                }
                let mut cand = Vec::with_capacity(cand_len);
                if let Some(left) = best.get(..start) {
                    cand.extend_from_slice(left);
                }
                if let Some(right) = best.get(end..) {
                    cand.extend_from_slice(right);
                }
                evaluations += 1;
                if matches!(
                    check(&cand),
                    ShrinkVerdict::Reproduced { signature: ref observed } if tag_matches(observed, expected_signature)
                ) {
                    best = cand;
                    granularity = (chunks.saturating_sub(1)).max(2);
                    reduced = true;
                    break;
                }
            }
        }

        if reduced {
            if best.len() <= budget.min_elements {
                converged = true;
            }
        } else if stopped_by_budget {
            break;
        } else if granularity >= best.len() {
            converged = true;
            break;
        } else {
            granularity = (granularity.saturating_mul(2)).min(best.len());
        }
    }

    let budget_exhausted = !converged && evaluations >= budget.max_evaluations;
    let witness_digest_hex = compute_witness_digest(expected_signature, &best, &fingerprint);
    Ok(ShrinkResult {
        initial_size: items.len(),
        minimal_items: best,
        expected_signature: expected_signature.to_owned(),
        evaluations,
        budget_exhausted,
        witness_digest_hex,
    })
}

fn compute_witness_digest<T, H>(signature: &str, items: &[T], fingerprint: &H) -> String
where
    H: Fn(&T) -> Vec<u8>,
{
    let mut preimage = Vec::new();
    preimage.extend_from_slice(b"frob.shrink-witness/1\0");
    preimage.extend_from_slice(&(signature.len() as u64).to_le_bytes());
    preimage.extend_from_slice(signature.as_bytes());
    preimage.extend_from_slice(&(items.len() as u64).to_le_bytes());
    for item in items {
        let bytes = fingerprint(item);
        preimage.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        preimage.extend_from_slice(&bytes);
    }
    let digest = fs_blake3::hash_bytes(&preimage);
    hex_32(digest.as_bytes())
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
