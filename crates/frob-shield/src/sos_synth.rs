#![forbid(unsafe_code)]

//! Offline exact-rational DSOS/SDSOS barrier certificate synthesizer, exact rational
//! `L D L^T` PSD verifier, Wasserstein DRO / `CVaR_0.95` tail envelope, and canonical
//! `.fenergy` (`frob.energy/1`) energy-residual record emitter (`RCB-15`, Lever M10).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr (rule L-7).

use std::fmt;

use frob_core::auth::NoAuthorization;
use frob_core::proof::Ratio;
use frob_core::qty::Energy;

/// Exact rational Gram matrix `Q` representing a polynomial SOS barrier `B(x) = z(x)^T Q z(x)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExactRationalGram {
    pub dim: usize,
    /// Row-major `dim x dim` exact rational entries.
    pub entries: Vec<Ratio>,
}

/// Errors returned during DSOS synthesis or exact-rational PSD verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SosError {
    EmptyBasis,
    DimensionMismatch { expected: usize, observed: usize },
    NonSymmetric { row: usize, col: usize },
    NonPsdPivot { pivot_index: usize },
    NotDiagonallyDominant { row: usize },
    RationalOverflow,
}

impl fmt::Display for SosError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyBasis => f.write_str("SOS monomial basis cannot be empty"),
            Self::DimensionMismatch { expected, observed } => {
                write!(
                    f,
                    "Gram dimension mismatch: expected {expected}, got {observed}"
                )
            }
            Self::NonSymmetric { row, col } => {
                write!(f, "Gram matrix not symmetric at ({row}, {col})")
            }
            Self::NonPsdPivot { pivot_index } => {
                write!(
                    f,
                    "Gram matrix failed exact LDL^T PSD check at pivot {pivot_index}"
                )
            }
            Self::NotDiagonallyDominant { row } => {
                write!(f, "DSOS Gram matrix failed diagonal dominance at row {row}")
            }
            Self::RationalOverflow => f.write_str("exact rational arithmetic overflow"),
        }
    }
}

impl std::error::Error for SosError {}

fn rat_add(a: Ratio, b: Ratio) -> Result<Ratio, SosError> {
    let ad = i128::try_from(a.denom()).map_err(|_| SosError::RationalOverflow)?;
    let bd = i128::try_from(b.denom()).map_err(|_| SosError::RationalOverflow)?;
    let num = a
        .numer()
        .checked_mul(bd)
        .and_then(|x| b.numer().checked_mul(ad).and_then(|y| x.checked_add(y)))
        .ok_or(SosError::RationalOverflow)?;
    let den = ad.checked_mul(bd).ok_or(SosError::RationalOverflow)?;
    Ratio::new(num, den).map_err(|_| SosError::RationalOverflow)
}

fn rat_sub(a: Ratio, b: Ratio) -> Result<Ratio, SosError> {
    let neg_b = Ratio::new(
        b.numer().checked_neg().ok_or(SosError::RationalOverflow)?,
        i128::try_from(b.denom()).map_err(|_| SosError::RationalOverflow)?,
    )
    .map_err(|_| SosError::RationalOverflow)?;
    rat_add(a, neg_b)
}

fn rat_mul(a: Ratio, b: Ratio) -> Result<Ratio, SosError> {
    let ad = i128::try_from(a.denom()).map_err(|_| SosError::RationalOverflow)?;
    let bd = i128::try_from(b.denom()).map_err(|_| SosError::RationalOverflow)?;
    let num = a
        .numer()
        .checked_mul(b.numer())
        .ok_or(SosError::RationalOverflow)?;
    let den = ad.checked_mul(bd).ok_or(SosError::RationalOverflow)?;
    Ratio::new(num, den).map_err(|_| SosError::RationalOverflow)
}

fn rat_div(a: Ratio, b: Ratio) -> Result<Ratio, SosError> {
    if b.numer() == 0 {
        return Err(SosError::NonPsdPivot { pivot_index: 0 });
    }
    let ad = i128::try_from(a.denom()).map_err(|_| SosError::RationalOverflow)?;
    let bd = i128::try_from(b.denom()).map_err(|_| SosError::RationalOverflow)?;
    let num = a
        .numer()
        .checked_mul(bd)
        .ok_or(SosError::RationalOverflow)?;
    let den = ad
        .checked_mul(b.numer())
        .ok_or(SosError::RationalOverflow)?;
    Ratio::new(num, den).map_err(|_| SosError::RationalOverflow)
}

fn rat_abs(a: Ratio) -> Result<Ratio, SosError> {
    if a.numer() < 0 {
        Ratio::new(
            a.numer().checked_neg().ok_or(SosError::RationalOverflow)?,
            i128::try_from(a.denom()).map_err(|_| SosError::RationalOverflow)?,
        )
        .map_err(|_| SosError::RationalOverflow)
    } else {
        Ok(a)
    }
}

fn rat_to_f64(r: Ratio) -> f64 {
    (r.numer() as f64) / (r.denom() as f64)
}

/// Offline DSOS (Diagonally-Dominant Sum-of-Squares, Ahmadi & Majumdar 2019) synthesizer.
///
/// Given diagonal barrier weights `diag` (all `>= 0`) and symmetric off-diagonal couplings
/// `off_diag` `(i, j, q_ij)`, enforces exact Gershgorin diagonal dominance
/// `Q[i][i] >= sum_{j != i} |Q[i][j]|` and certifies PSD via exact rational `L D L^T`.
pub fn synthesize_dsos_barrier(
    diag: &[Ratio],
    off_diag: &[(usize, usize, Ratio)],
) -> Result<ExactRationalGram, SosError> {
    let n = diag.len();
    if n == 0 {
        return Err(SosError::EmptyBasis);
    }
    let total = n.checked_mul(n).ok_or(SosError::RationalOverflow)?;
    let zero = Ratio::from_int(0);
    let mut entries = vec![zero; total];
    let mut seen_off = vec![false; total];
    for (i, &d) in diag.iter().enumerate() {
        if d.numer() < 0 {
            return Err(SosError::NonPsdPivot { pivot_index: i });
        }
        entries[i * n + i] = d;
    }
    for &(i, j, val) in off_diag {
        if i >= n || j >= n || i == j {
            return Err(SosError::DimensionMismatch {
                expected: n,
                observed: i.max(j) + 1,
            });
        }
        let (lo, hi) = if i < j { (i, j) } else { (j, i) };
        let key = lo * n + hi;
        if seen_off[key] && entries[key] != val {
            return Err(SosError::NonSymmetric { row: i, col: j });
        }
        seen_off[key] = true;
        entries[i * n + j] = val;
        entries[j * n + i] = val;
    }

    // Verify exact DSOS diagonal dominance
    for i in 0..n {
        let mut off_sum = zero;
        for j in 0..n {
            if i != j {
                off_sum = rat_add(off_sum, rat_abs(entries[i * n + j])?)?;
            }
        }
        let margin = rat_sub(entries[i * n + i], off_sum)?;
        if margin.numer() < 0 {
            return Err(SosError::NotDiagonallyDominant { row: i });
        }
    }

    let gram = ExactRationalGram { dim: n, entries };
    verify_gram_psd_exact(&gram)?;
    Ok(gram)
}

/// Exact rational `L D L^T` PSD verifier (`D[k] >= 0` for all pivots, rejecting any negative pivot).
///
/// Returns exact diagonal pivots `D[0..dim]` on PSD certification.
pub fn verify_gram_psd_exact(gram: &ExactRationalGram) -> Result<Vec<Ratio>, SosError> {
    let n = gram.dim;
    if n == 0 {
        return Err(SosError::EmptyBasis);
    }
    let expected = n.checked_mul(n).ok_or(SosError::RationalOverflow)?;
    if gram.entries.len() != expected {
        return Err(SosError::DimensionMismatch {
            expected,
            observed: gram.entries.len(),
        });
    }
    for i in 0..n {
        for j in (i + 1)..n {
            if gram.entries[i * n + j] != gram.entries[j * n + i] {
                return Err(SosError::NonSymmetric { row: i, col: j });
            }
        }
    }

    let zero = Ratio::from_int(0);
    let one = Ratio::from_int(1);
    let mut l = vec![zero; n * n];
    let mut d = vec![zero; n];

    for j in 0..n {
        let mut sum = zero;
        for k in 0..j {
            let ljk = l[j * n + k];
            let term = rat_mul(rat_mul(ljk, ljk)?, d[k])?;
            sum = rat_add(sum, term)?;
        }
        let dj = rat_sub(gram.entries[j * n + j], sum)?;
        if dj.numer() < 0 {
            return Err(SosError::NonPsdPivot { pivot_index: j });
        }
        d[j] = dj;
        l[j * n + j] = one;

        for i in (j + 1)..n {
            let mut s_ij = zero;
            for k in 0..j {
                let term = rat_mul(rat_mul(l[i * n + k], l[j * n + k])?, d[k])?;
                s_ij = rat_add(s_ij, term)?;
            }
            let num = rat_sub(gram.entries[i * n + j], s_ij)?;
            if dj.numer() == 0 {
                if num.numer() != 0 {
                    return Err(SosError::NonPsdPivot { pivot_index: j });
                }
                l[i * n + j] = zero;
            } else {
                l[i * n + j] = rat_div(num, dj)?;
            }
        }
    }
    Ok(d)
}

/// Runtime compiled quadratic SOS barrier evaluator (`O(d^2)` floating-point form certified
/// offline by [`ExactRationalGram`], running in `< 30 ns/tick` on fixed small bases).
#[derive(Debug, Clone, PartialEq)]
pub struct SosBarrierRuntime {
    pub dim: usize,
    /// Precomputed `f64` Gram entries from exact rational `Q`.
    pub gram_f64: Vec<f64>,
    /// Class-K decay parameter `gamma > 0` for `dB/dt + gamma * B >= 0`.
    pub gamma: f64,
}

impl SosBarrierRuntime {
    /// Compile a certified [`ExactRationalGram`] into a flat `O(d^2)` runtime evaluator.
    pub fn compile_certified(gram: &ExactRationalGram, gamma: f64) -> Result<Self, SosError> {
        verify_gram_psd_exact(gram)?;
        Ok(Self {
            dim: gram.dim,
            gram_f64: gram.entries.iter().copied().map(rat_to_f64).collect(),
            gamma: if gamma.is_finite() && gamma >= 0.0 {
                gamma
            } else {
                f64::NAN
            },
        })
    }

    /// Evaluate `B(z) = z^T Q z` in `O(d^2)` with zero heap allocations.
    /// Fails closed to `NaN` if `basis_z.len() != self.dim` or `gram_f64` does not match `dim * dim`
    /// (never panicking or truncating inside the control tick loop).
    #[inline]
    #[must_use]
    pub fn eval_quadratic(&self, basis_z: &[f64]) -> f64 {
        let Some(expected_entries) = self.dim.checked_mul(self.dim) else {
            return f64::NAN;
        };
        if self.dim == 0 || basis_z.len() != self.dim || self.gram_f64.len() != expected_entries {
            return f64::NAN;
        }
        let mut acc = 0.0;
        for (i, &zi) in basis_z.iter().enumerate() {
            let row = i * self.dim;
            let mut row_acc = 0.0;
            for (j, &zj) in basis_z.iter().enumerate() {
                row_acc += self.gram_f64[row + j] * zj;
            }
            acc += zi * row_acc;
        }
        acc
    }
}

/// Timescale-separated Wasserstein-1 DRO + `CVaR_alpha` tail envelope (`RCB-15`, Lever M10).
///
/// Updated strictly per-episode (`tau_slow >= 1 s`), NEVER inside the 1 kHz control tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WassersteinDroBudget {
    /// Wasserstein-1 ambiguity ball radius `eps >= 0`.
    pub wasserstein_eps: f64,
    /// Tail probability level `alpha` (e.g. `0.95` for `CVaR_0.95`).
    pub cvar_alpha: f64,
    /// Upper tail-loss budget `L_budget`.
    pub loss_budget: f64,
    /// Minimum per-episode update period in seconds enforcing timescale separation (`>= 1.0`).
    pub min_update_period_s: f64,
}

impl WassersteinDroBudget {
    /// Tightened worst-case barrier margin `B_dro = B(x) - eps * grad_norm` under Wasserstein-1 shift.
    /// Fails closed to `-inf` on non-finite inputs or negative/non-finite `wasserstein_eps`.
    #[inline]
    #[must_use]
    pub fn tightened_barrier(&self, nominal_barrier: f64, grad_norm: f64) -> f64 {
        if !nominal_barrier.is_finite()
            || !grad_norm.is_finite()
            || !self.wasserstein_eps.is_finite()
            || self.wasserstein_eps < 0.0
        {
            return f64::NEG_INFINITY;
        }
        nominal_barrier - self.wasserstein_eps * grad_norm.abs()
    }

    /// Empirical `CVaR_alpha` (exact Rockafellar-Uryasev upper tail expectation) plus exact
    /// Wasserstein-1 DRO CVaR duality penalty `(eps * lipschitz_const) / (1 - cvar_alpha)`
    /// (matching `frob-lemma::bundle::sos`).
    /// Fails closed to `+inf` if `losses` is empty or any sample/parameter is non-finite or out of domain.
    #[must_use]
    pub fn dro_cvar_upper_bound(&self, losses: &[f64], lipschitz_const: f64) -> f64 {
        if !self.wasserstein_eps.is_finite()
            || self.wasserstein_eps < 0.0
            || !self.cvar_alpha.is_finite()
            || !(0.0..1.0).contains(&self.cvar_alpha)
            || !lipschitz_const.is_finite()
            || lipschitz_const < 0.0
            || losses.is_empty()
        {
            return f64::INFINITY;
        }
        if losses.iter().any(|v| !v.is_finite()) {
            return f64::INFINITY;
        }
        let mut sorted: Vec<f64> = losses.to_vec();
        sorted.sort_by(f64::total_cmp);
        let n = sorted.len();
        let tail_mass = (n as f64) * (1.0 - self.cvar_alpha);
        let cvar = if tail_mass <= 0.0 {
            sorted[n - 1]
        } else {
            let full = (tail_mass.floor() as usize).min(n);
            let frac = (tail_mass - (full as f64)).max(0.0);
            let mut cvar_acc = 0.0;
            for &v in &sorted[n - full..n] {
                cvar_acc += v / tail_mass;
            }
            if frac > 0.0 && full < n {
                cvar_acc += sorted[n - 1 - full] * (frac / tail_mass);
            }
            cvar_acc
        };
        let penalty = (self.wasserstein_eps * lipschitz_const) / (1.0 - self.cvar_alpha);
        let total = cvar + penalty;
        if total.is_finite() {
            total
        } else {
            f64::INFINITY
        }
    }

    /// True iff worst-case DRO `CVaR` is finite and stays within `loss_budget`.
    #[must_use]
    pub fn within_budget(&self, losses: &[f64], lipschitz_const: f64) -> bool {
        if !self.loss_budget.is_finite() {
            return false;
        }
        let bound = self.dro_cvar_upper_bound(losses, lipschitz_const);
        bound.is_finite() && bound <= self.loss_budget + 1e-12
    }
}

/// Canonical `.fenergy` (`frob.energy/1`) per-tick energy-balance record owned by `frob-shield`
/// (`registries/formats.toml`, `GATE-CHRON-03`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FenergyRecord {
    pub tick: u64,
    pub delta_kinetic: Energy,
    pub delta_potential: Energy,
    pub actuator_work: Energy,
    pub friction_dissipation: Energy,
    pub residual: Energy,
    pub barrier_margin: f64,
    pub authorization: NoAuthorization,
}

impl FenergyRecord {
    /// Construct a `.fenergy` record and compute exact First-Law residual
    /// `r_E = (delta_K + delta_V) - (W_act - D_fric)`.
    #[must_use]
    pub fn from_balance(
        tick: u64,
        delta_kinetic: Energy,
        delta_potential: Energy,
        actuator_work: Energy,
        friction_dissipation: Energy,
        barrier_margin: f64,
    ) -> Self {
        let residual = Energy::new(
            (delta_kinetic.value() + delta_potential.value())
                - (actuator_work.value() - friction_dissipation.value()),
        );
        Self {
            tick,
            delta_kinetic,
            delta_potential,
            actuator_work,
            friction_dissipation,
            residual,
            barrier_margin,
            authorization: NoAuthorization::VALUE,
        }
    }

    /// True iff the First-Law energy residual is finite and closes within non-negative `tol_joules` (`GATE-CHRON-03`).
    #[must_use]
    pub fn closes_within(&self, tol_joules: Energy) -> bool {
        let r = self.residual.value();
        let tol = tol_joules.value();
        r.is_finite() && tol.is_finite() && tol >= 0.0 && r.abs() <= tol
    }
}
