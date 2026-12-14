//! Exact & tolerance-bounded oracle library for Appendix D.10: Structure and life (`N12-50`).
//!
//! Pure `std` + `crate::compendium::rat` (`D0` deterministic, zero `unsafe`, zero production
//! crate imports). Every oracle input and output carries an explicit physical [`Unit`] checked
//! for dimensional homogeneity (stress, cycles, length, force, stiffness, compliance, volume,
//! area, cost weight, angle). Empirical fatigue cycle-capacity figures are explicitly tagged
//! `"Estimated"`.

use std::collections::BTreeMap;

use crate::compendium::rat::{Rat, r, ri};

// ============================================================================
// Explicit physical units and dimensional homogeneity checks (AC4)
// ============================================================================

/// Physical unit tag carried by every Appendix D.10 oracle input and output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Unit {
    Dimensionless,
    ForceN,
    LengthMm,
    AreaMm2,
    VolumeMm3,
    StiffnessNPerMm,
    ComplianceNmm,
    StressMpa,
    Cycles,
    CostWeight,
    CostPerMm,
    AngleRad,
}

/// Dimensional mismatch or domain error returned when incompatible units are combined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DimError {
    UnitMismatch {
        op: &'static str,
        lhs: Unit,
        rhs: Unit,
    },
    UnexpectedUnit {
        field: &'static str,
        expected: Unit,
        found: Unit,
    },
    NonPositiveValue {
        field: &'static str,
    },
    OutOfDomain {
        field: &'static str,
        detail: &'static str,
    },
}

/// Exact-rational physical quantity with an explicit [`Unit`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QtyQ {
    pub value: Rat,
    pub unit: Unit,
}

impl QtyQ {
    #[must_use]
    pub fn new(value: Rat, unit: Unit) -> Self {
        Self { value, unit }
    }

    pub fn require_unit(&self, field: &'static str, expected: Unit) -> Result<(), DimError> {
        if self.unit == expected {
            Ok(())
        } else {
            Err(DimError::UnexpectedUnit {
                field,
                expected,
                found: self.unit,
            })
        }
    }

    /// Checked addition: refuses mismatched physical units (e.g., StressMpa + Cycles).
    pub fn try_add(&self, rhs: &Self) -> Result<Self, DimError> {
        if self.unit != rhs.unit {
            return Err(DimError::UnitMismatch {
                op: "add",
                lhs: self.unit,
                rhs: rhs.unit,
            });
        }
        Ok(Self {
            value: &self.value + &rhs.value,
            unit: self.unit,
        })
    }

    /// Checked subtraction: refuses mismatched physical units.
    pub fn try_sub(&self, rhs: &Self) -> Result<Self, DimError> {
        if self.unit != rhs.unit {
            return Err(DimError::UnitMismatch {
                op: "sub",
                lhs: self.unit,
                rhs: rhs.unit,
            });
        }
        Ok(Self {
            value: &self.value - &rhs.value,
            unit: self.unit,
        })
    }
}

/// Floating-point physical quantity with an explicit [`Unit`] (for irrational rows: sin/cos, √, ∛).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QtyF {
    pub value: f64,
    pub unit: Unit,
}

impl QtyF {
    #[must_use]
    pub const fn new(value: f64, unit: Unit) -> Self {
        Self { value, unit }
    }

    pub fn require_unit(&self, field: &'static str, expected: Unit) -> Result<(), DimError> {
        if self.unit == expected {
            Ok(())
        } else {
            Err(DimError::UnexpectedUnit {
                field,
                expected,
                found: self.unit,
            })
        }
    }

    /// Checked addition: refuses mismatched physical units (e.g., LengthMm + CostWeight).
    pub fn try_add(&self, rhs: &Self) -> Result<Self, DimError> {
        if self.unit != rhs.unit {
            return Err(DimError::UnitMismatch {
                op: "add",
                lhs: self.unit,
                rhs: rhs.unit,
            });
        }
        Ok(Self {
            value: self.value + rhs.value,
            unit: self.unit,
        })
    }

    /// Checked subtraction: refuses mismatched physical units.
    pub fn try_sub(&self, rhs: &Self) -> Result<Self, DimError> {
        if self.unit != rhs.unit {
            return Err(DimError::UnitMismatch {
                op: "sub",
                lhs: self.unit,
                rhs: rhs.unit,
            });
        }
        Ok(Self {
            value: self.value - rhs.value,
            unit: self.unit,
        })
    }
}

// ============================================================================
// Row 1: Compliance sensitivity (two-spring series SIMP fixture in exact Q)
// ============================================================================

/// Exact-rational SIMP compliance and element sensitivity output for two springs in series.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwoSpringSensitivity {
    pub compliance: QtyQ,
    pub element_displacements: [QtyQ; 2],
    pub total_displacement: QtyQ,
    pub sensitivities: [QtyQ; 2],
}

/// Exact compliance `c(ρ) = F² / (ρ₁^p · k₁) + F² / (ρ₂^p · k₂)` for two springs in series.
pub fn two_spring_compliance(
    load: &QtyQ,
    k1: &QtyQ,
    k2: &QtyQ,
    rho1: &QtyQ,
    rho2: &QtyQ,
    penalty_p: u32,
) -> Result<QtyQ, DimError> {
    load.require_unit("load", Unit::ForceN)?;
    k1.require_unit("k1", Unit::StiffnessNPerMm)?;
    k2.require_unit("k2", Unit::StiffnessNPerMm)?;
    rho1.require_unit("rho1", Unit::Dimensionless)?;
    rho2.require_unit("rho2", Unit::Dimensionless)?;
    if !k1.value.is_pos() || !k2.value.is_pos() {
        return Err(DimError::NonPositiveValue { field: "stiffness" });
    }
    if !rho1.value.is_pos() || !rho2.value.is_pos() {
        return Err(DimError::NonPositiveValue { field: "density" });
    }
    if penalty_p == 0 {
        return Err(DimError::NonPositiveValue { field: "penalty_p" });
    }

    let keff1 = &rho1.value.powu(penalty_p) * &k1.value;
    let keff2 = &rho2.value.powu(penalty_p) * &k2.value;
    let f2 = &load.value * &load.value;
    let c = &(&f2 / &keff1) + &(&f2 / &keff2);
    Ok(QtyQ::new(c, Unit::ComplianceNmm))
}

/// Compendium D.10 Row 1 oracle: exact SIMP compliance sensitivity
/// `∂c/∂ρ_e = −p · ρ_e^{p−1} · u_eᵀ K_e u_e` on the two-spring series fixture.
pub fn two_spring_compliance_sensitivity(
    load: &QtyQ,
    k1: &QtyQ,
    k2: &QtyQ,
    rho1: &QtyQ,
    rho2: &QtyQ,
    penalty_p: u32,
) -> Result<TwoSpringSensitivity, DimError> {
    let compliance = two_spring_compliance(load, k1, k2, rho1, rho2, penalty_p)?;

    let keff1 = &rho1.value.powu(penalty_p) * &k1.value;
    let keff2 = &rho2.value.powu(penalty_p) * &k2.value;
    let u1 = &load.value / &keff1;
    let u2 = &load.value / &keff2;
    let u_tot = &u1 + &u2;

    let p_rat = ri(i64::from(penalty_p));
    // Element strain energy u_e^T K_e u_e = u_e^2 * k_e (with base stiffness k_e).
    let se1 = &(&u1 * &u1) * &k1.value;
    let se2 = &(&u2 * &u2) * &k2.value;
    let dc1 = -&(&(&p_rat * &rho1.value.powu(penalty_p - 1)) * &se1);
    let dc2 = -&(&(&p_rat * &rho2.value.powu(penalty_p - 1)) * &se2);

    Ok(TwoSpringSensitivity {
        compliance,
        element_displacements: [QtyQ::new(u1, Unit::LengthMm), QtyQ::new(u2, Unit::LengthMm)],
        total_displacement: QtyQ::new(u_tot, Unit::LengthMm),
        sensitivities: [
            QtyQ::new(dc1, Unit::ComplianceNmm),
            QtyQ::new(dc2, Unit::ComplianceNmm),
        ],
    })
}

/// Exact rational central-difference sensitivity `(c(ρ + h) − c(ρ − h)) / (2h)` for element `idx`.
#[allow(clippy::too_many_arguments)]
pub fn two_spring_central_difference_sensitivity(
    load: &QtyQ,
    k1: &QtyQ,
    k2: &QtyQ,
    rho1: &QtyQ,
    rho2: &QtyQ,
    penalty_p: u32,
    element_idx: usize,
    step_h: &QtyQ,
) -> Result<QtyQ, DimError> {
    step_h.require_unit("step_h", Unit::Dimensionless)?;
    if !step_h.value.is_pos() {
        return Err(DimError::NonPositiveValue { field: "step_h" });
    }
    let (r1_p, r2_p, r1_m, r2_m) = match element_idx {
        0 => (
            rho1.try_add(step_h)?,
            rho2.clone(),
            rho1.try_sub(step_h)?,
            rho2.clone(),
        ),
        1 => (
            rho1.clone(),
            rho2.try_add(step_h)?,
            rho1.clone(),
            rho2.try_sub(step_h)?,
        ),
        _ => {
            return Err(DimError::OutOfDomain {
                field: "element_idx",
                detail: "element_idx must be 0 or 1",
            });
        }
    };
    let cp = two_spring_compliance(load, k1, k2, &r1_p, &r2_p, penalty_p)?;
    let cm = two_spring_compliance(load, k1, k2, &r1_m, &r2_m, penalty_p)?;
    let diff = cp.try_sub(&cm)?;
    let two_h = &ri(2) * &step_h.value;
    Ok(QtyQ::new(&diff.value / &two_h, Unit::ComplianceNmm))
}

/// Negative control: compliance sensitivity with the WRONG sign (`+p · ρ_e^{p−1} · u_eᵀ K_e u_e`).
pub fn two_spring_wrong_sign_sensitivity(
    load: &QtyQ,
    k1: &QtyQ,
    k2: &QtyQ,
    rho1: &QtyQ,
    rho2: &QtyQ,
    penalty_p: u32,
) -> Result<[QtyQ; 2], DimError> {
    let exact = two_spring_compliance_sensitivity(load, k1, k2, rho1, rho2, penalty_p)?;
    Ok([
        QtyQ::new(-&exact.sensitivities[0].value, Unit::ComplianceNmm),
        QtyQ::new(-&exact.sensitivities[1].value, Unit::ComplianceNmm),
    ])
}

// ============================================================================
// Row 2: Two-bar truss sizing known answer
// ============================================================================

/// Physical sizing decomposition of a symmetric two-bar truss at angle `θ` to the horizontal base.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TwoBarTrussResult {
    pub theta: QtyF,
    pub bar_force: QtyF,
    pub bar_length: QtyF,
    pub bar_area: QtyF,
    pub total_volume: QtyF,
    pub minimum_volume_at_45: QtyF,
    pub volume_ratio_to_opt: QtyF,
}

/// Compendium D.10 Row 2 oracle: symmetric two-bar truss volume at fixed allowable stress `σ_allow`.
///
/// Derivation: `N_bar = F / (2·sin θ)`, `L_bar = (w/2) / cos θ`, `A_bar = N_bar / σ_allow`,
/// `V(θ) = 2 · A_bar · L_bar = (F · w) / (2 · σ_allow · sin θ · cos θ) = (F · w) / (σ_allow · sin 2θ)`,
/// minimized at `θ = π/4` (`45°`).
pub fn two_bar_truss_volume(
    load: &QtyF,
    span_w: &QtyF,
    sigma_allow: &QtyF,
    theta: &QtyF,
) -> Result<TwoBarTrussResult, DimError> {
    load.require_unit("load", Unit::ForceN)?;
    span_w.require_unit("span_w", Unit::LengthMm)?;
    sigma_allow.require_unit("sigma_allow", Unit::StressMpa)?;
    theta.require_unit("theta", Unit::AngleRad)?;

    if !(load.value > 0.0 && load.value.is_finite()) {
        return Err(DimError::NonPositiveValue { field: "load" });
    }
    if !(span_w.value > 0.0 && span_w.value.is_finite()) {
        return Err(DimError::NonPositiveValue { field: "span_w" });
    }
    if !(sigma_allow.value > 0.0 && sigma_allow.value.is_finite()) {
        return Err(DimError::NonPositiveValue {
            field: "sigma_allow",
        });
    }
    if !(theta.value > 0.0 && theta.value < std::f64::consts::FRAC_PI_2) {
        return Err(DimError::OutOfDomain {
            field: "theta",
            detail: "truss angle theta must lie strictly in (0, pi/2)",
        });
    }

    let sin_t = theta.value.sin();
    let cos_t = theta.value.cos();
    let bar_force = load.value / (2.0 * sin_t);
    let bar_length = (span_w.value * 0.5) / cos_t;
    let bar_area = bar_force / sigma_allow.value;
    let total_volume = 2.0 * bar_area * bar_length;
    let min_vol = (load.value * span_w.value) / sigma_allow.value;
    let ratio = total_volume / min_vol;

    Ok(TwoBarTrussResult {
        theta: *theta,
        bar_force: QtyF::new(bar_force, Unit::ForceN),
        bar_length: QtyF::new(bar_length, Unit::LengthMm),
        bar_area: QtyF::new(bar_area, Unit::AreaMm2),
        total_volume: QtyF::new(total_volume, Unit::VolumeMm3),
        minimum_volume_at_45: QtyF::new(min_vol, Unit::VolumeMm3),
        volume_ratio_to_opt: QtyF::new(ratio, Unit::Dimensionless),
    })
}

/// Check whether a candidate truss angle `θ` achieves the minimum volume within relative tolerance.
pub fn is_two_bar_angle_optimal(theta: &QtyF, rel_tol: f64) -> Result<bool, DimError> {
    theta.require_unit("theta", Unit::AngleRad)?;
    if !(theta.value > 0.0 && theta.value < std::f64::consts::FRAC_PI_2) {
        return Err(DimError::OutOfDomain {
            field: "theta",
            detail: "theta must lie in (0, pi/2)",
        });
    }
    if !(rel_tol >= 0.0 && rel_tol.is_finite()) {
        return Err(DimError::OutOfDomain {
            field: "rel_tol",
            detail: "rel_tol must be finite and non-negative",
        });
    }
    let ratio = 1.0 / (2.0 * theta.value).sin();
    Ok((ratio - 1.0) <= rel_tol)
}

// ============================================================================
// Row 3: Cumulative fatigue damage (Basquin + streaming 4-point rainflow)
// ============================================================================

/// Empirical Basquin cycle-capacity estimate `N(S) = N_ref · (S / S_ref)^{-m}`.
/// Always carries `evidence_class = "Estimated"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BasquinEstimate {
    pub cycles_to_failure: QtyQ,
    pub evidence_class: &'static str,
}

/// Linear Miner cumulative damage estimate `D = Σ nᵢ / N(Sᵢ)`.
/// Always carries `evidence_class = "Estimated"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FatigueDamageEstimate {
    pub total_damage: QtyQ,
    pub block_damages: Vec<QtyQ>,
    pub failure_predicted: bool,
    pub evidence_class: &'static str,
}

/// Exact rational Basquin cycle capacity `N(S) = N_ref · (S_ref / S)^m` (tagged `Estimated`).
pub fn basquin_cycles_to_failure(
    stress_amp: &QtyQ,
    ref_stress: &QtyQ,
    ref_cycles: &QtyQ,
    exponent_m: u32,
) -> Result<BasquinEstimate, DimError> {
    stress_amp.require_unit("stress_amp", Unit::StressMpa)?;
    ref_stress.require_unit("ref_stress", Unit::StressMpa)?;
    ref_cycles.require_unit("ref_cycles", Unit::Cycles)?;
    if !stress_amp.value.is_pos() {
        return Err(DimError::NonPositiveValue {
            field: "stress_amp",
        });
    }
    if !ref_stress.value.is_pos() {
        return Err(DimError::NonPositiveValue {
            field: "ref_stress",
        });
    }
    if !ref_cycles.value.is_pos() {
        return Err(DimError::NonPositiveValue {
            field: "ref_cycles",
        });
    }
    if exponent_m == 0 {
        return Err(DimError::NonPositiveValue {
            field: "exponent_m",
        });
    }

    let ratio = &ref_stress.value / &stress_amp.value;
    let capacity = &ref_cycles.value * &ratio.powu(exponent_m);
    Ok(BasquinEstimate {
        cycles_to_failure: QtyQ::new(capacity, Unit::Cycles),
        evidence_class: "Estimated",
    })
}

/// Compendium D.10 Row 3 oracle: linear cumulative fatigue damage `D = Σ nᵢ / N(Sᵢ)` over
/// `(cycle_count: Cycles, stress_amplitude: StressMpa)` blocks, tagged `Estimated`.
pub fn cumulative_fatigue_damage(
    blocks: &[(QtyQ, QtyQ)],
    ref_stress: &QtyQ,
    ref_cycles: &QtyQ,
    exponent_m: u32,
) -> Result<FatigueDamageEstimate, DimError> {
    ref_stress.require_unit("ref_stress", Unit::StressMpa)?;
    ref_cycles.require_unit("ref_cycles", Unit::Cycles)?;
    let mut total = Rat::zero();
    let mut block_damages = Vec::with_capacity(blocks.len());

    for (count, stress) in blocks {
        count.require_unit("cycle_count", Unit::Cycles)?;
        if count.value.is_neg() {
            return Err(DimError::OutOfDomain {
                field: "cycle_count",
                detail: "cycle count must be non-negative",
            });
        }
        let est = basquin_cycles_to_failure(stress, ref_stress, ref_cycles, exponent_m)?;
        let d_i = &count.value / &est.cycles_to_failure.value;
        total = &total + &d_i;
        block_damages.push(QtyQ::new(d_i, Unit::Dimensionless));
    }

    let failure_predicted = total >= Rat::one();
    Ok(FatigueDamageEstimate {
        total_damage: QtyQ::new(total, Unit::Dimensionless),
        block_damages,
        failure_predicted,
        evidence_class: "Estimated",
    })
}

/// One aggregated rainflow bin: stress range (`StressMpa`) and exact cycle count (`Cycles`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RainflowBin {
    pub range: QtyQ,
    pub count: QtyQ,
}

/// Streaming ASTM E1049-85 4-point rainflow counter carrying open half-cycle residues across windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RainflowCounter {
    residue_stack: Vec<Rat>,
    closed_counts: BTreeMap<Rat, Rat>,
}

impl Default for RainflowCounter {
    fn default() -> Self {
        Self::new()
    }
}

impl RainflowCounter {
    #[must_use]
    pub fn new() -> Self {
        Self {
            residue_stack: Vec::new(),
            closed_counts: BTreeMap::new(),
        }
    }

    /// Push one stress sample (`Unit::StressMpa`), maintaining turning points and extracting
    /// every 4-point closed full cycle immediately.
    pub fn push_sample(&mut self, sample: &QtyQ) -> Result<(), DimError> {
        sample.require_unit("sample", Unit::StressMpa)?;
        let x = &sample.value;
        let len = self.residue_stack.len();
        if len == 0 {
            self.residue_stack.push(x.clone());
            return Ok(());
        }
        if *x == self.residue_stack[len - 1] {
            return Ok(());
        }
        if len >= 2 {
            let d_prev = &self.residue_stack[len - 1] - &self.residue_stack[len - 2];
            let d_cur = x - &self.residue_stack[len - 1];
            let same_dir =
                (d_prev.is_pos() && d_cur.is_pos()) || (d_prev.is_neg() && d_cur.is_neg());
            if same_dir {
                self.residue_stack[len - 1] = x.clone();
            } else {
                self.residue_stack.push(x.clone());
            }
        } else {
            self.residue_stack.push(x.clone());
        }

        // Standard 4-point reduction loop: if |s2 - s1| <= |s1 - s0| and |s2 - s1| <= |s3 - s2|,
        // extract 1 full cycle of range |s2 - s1| and remove (s1, s2).
        while self.residue_stack.len() >= 4 {
            let n = self.residue_stack.len();
            let r0 = (&self.residue_stack[n - 3] - &self.residue_stack[n - 4]).abs();
            let r1 = (&self.residue_stack[n - 2] - &self.residue_stack[n - 3]).abs();
            let r2 = (&self.residue_stack[n - 1] - &self.residue_stack[n - 2]).abs();
            if r1 <= r0 && r1 <= r2 {
                let entry = self.closed_counts.entry(r1).or_insert_with(Rat::zero);
                *entry = &*entry + &Rat::one();
                self.residue_stack.remove(n - 2);
                self.residue_stack.remove(n - 3);
            } else {
                break;
            }
        }
        Ok(())
    }

    /// Feed a window of stress samples while preserving the open residue for subsequent windows.
    pub fn feed_window(&mut self, window: &[QtyQ]) -> Result<(), DimError> {
        for s in window {
            self.push_sample(s)?;
        }
        Ok(())
    }

    /// Expose the open turning-point residue currently carried between windows.
    #[must_use]
    pub fn residue(&self) -> Vec<QtyQ> {
        self.residue_stack
            .iter()
            .map(|v| QtyQ::new(v.clone(), Unit::StressMpa))
            .collect()
    }

    /// Return completed full cycles only (excluding unclosed residue half-cycles).
    #[must_use]
    pub fn closed_cycle_bins(&self) -> Vec<RainflowBin> {
        self.closed_counts
            .iter()
            .map(|(rng, cnt)| RainflowBin {
                range: QtyQ::new(rng.clone(), Unit::StressMpa),
                count: QtyQ::new(cnt.clone(), Unit::Cycles),
            })
            .collect()
    }

    /// Finalize total rainflow counts by adding each remaining residue edge as `1/2` cycle.
    #[must_use]
    pub fn finalize_bins(&self) -> Vec<RainflowBin> {
        let mut counts = self.closed_counts.clone();
        let half = r(1, 2);
        for pair in self.residue_stack.windows(2) {
            let rng = (&pair[1] - &pair[0]).abs();
            if !rng.is_zero() {
                let entry = counts.entry(rng).or_insert_with(Rat::zero);
                *entry = &*entry + &half;
            }
        }
        counts
            .into_iter()
            .map(|(rng, cnt)| RainflowBin {
                range: QtyQ::new(rng, Unit::StressMpa),
                count: QtyQ::new(cnt, Unit::Cycles),
            })
            .collect()
    }
}

/// Independent batch whole-history 4-point rainflow counter (for cross-checking streaming windows).
pub fn rainflow_whole_history_bruteforce(
    history: &[QtyQ],
) -> Result<(Vec<RainflowBin>, Vec<QtyQ>), DimError> {
    // 1. Extract turning points over the entire history at once.
    let mut tp: Vec<Rat> = Vec::new();
    for s in history {
        s.require_unit("history_sample", Unit::StressMpa)?;
        let x = &s.value;
        if tp.is_empty() {
            tp.push(x.clone());
        } else if *x == tp[tp.len() - 1] {
            continue;
        } else if tp.len() >= 2 {
            let d_prev = &tp[tp.len() - 1] - &tp[tp.len() - 2];
            let d_cur = x - &tp[tp.len() - 1];
            if (d_prev.is_pos() && d_cur.is_pos()) || (d_prev.is_neg() && d_cur.is_neg()) {
                let last = tp.len() - 1;
                tp[last] = x.clone();
            } else {
                tp.push(x.clone());
            }
        } else {
            tp.push(x.clone());
        }
    }

    // 2. Repeatedly scan from left for the first 4-point closed cycle.
    let mut counts: BTreeMap<Rat, Rat> = BTreeMap::new();
    loop {
        let mut extracted = false;
        if tp.len() >= 4 {
            for i in 0..=(tp.len() - 4) {
                let r0 = (&tp[i + 1] - &tp[i]).abs();
                let r1 = (&tp[i + 2] - &tp[i + 1]).abs();
                let r2 = (&tp[i + 3] - &tp[i + 2]).abs();
                if r1 <= r0 && r1 <= r2 {
                    let entry = counts.entry(r1).or_insert_with(Rat::zero);
                    *entry = &*entry + &Rat::one();
                    tp.remove(i + 2);
                    tp.remove(i + 1);
                    extracted = true;
                    break;
                }
            }
        }
        if !extracted {
            break;
        }
    }

    // 3. Finalize residue edges as half-cycles.
    let half = r(1, 2);
    for pair in tp.windows(2) {
        let rng = (&pair[1] - &pair[0]).abs();
        if !rng.is_zero() {
            let entry = counts.entry(rng).or_insert_with(Rat::zero);
            *entry = &*entry + &half;
        }
    }
    let bins = counts
        .into_iter()
        .map(|(rng, cnt)| RainflowBin {
            range: QtyQ::new(rng, Unit::StressMpa),
            count: QtyQ::new(cnt, Unit::Cycles),
        })
        .collect();
    let residue = tp
        .into_iter()
        .map(|v| QtyQ::new(v, Unit::StressMpa))
        .collect();
    Ok((bins, residue))
}

/// Negative control: rainflow counter that resets and DROPS residues at every window end.
pub fn rainflow_windows_dropping_residues(
    windows: &[&[QtyQ]],
) -> Result<Vec<RainflowBin>, DimError> {
    let mut total: BTreeMap<Rat, Rat> = BTreeMap::new();
    for w in windows {
        let mut counter = RainflowCounter::new();
        counter.feed_window(w)?;
        // Intentionally drop counter.residue() instead of carrying or closing it!
        for bin in counter.closed_cycle_bins() {
            let entry = total.entry(bin.range.value).or_insert_with(Rat::zero);
            *entry = &*entry + &bin.count.value;
        }
    }
    Ok(total
        .into_iter()
        .map(|(rng, cnt)| RainflowBin {
            range: QtyQ::new(rng, Unit::StressMpa),
            count: QtyQ::new(cnt, Unit::Cycles),
        })
        .collect())
}

// ============================================================================
// Row 4: Tolerance stacks and optimal allocation
// ============================================================================

/// Stack-combination rule for tolerance allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackModel {
    /// Worst-case linear stack `Σ |aᵢ| · tᵢ`, optimal `tᵢ ∝ (kᵢ / |aᵢ|)^½`.
    WorstCase,
    /// Statistical RSS stack `(Σ aᵢ² · tᵢ²)^½`, optimal `tᵢ ∝ (kᵢ / aᵢ²)^⅓`.
    Statistical,
}

/// Dimensioned feature specification for tolerance allocation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToleranceSpec {
    pub sensitivity: QtyF,
    pub cost_weight: QtyF,
}

/// Allocation result carrying dimensioned tolerances (`LengthMm`), stack (`LengthMm`), and cost (`CostPerMm`).
#[derive(Debug, Clone, PartialEq)]
pub struct ToleranceAllocation {
    pub model: StackModel,
    pub tolerances: Vec<QtyF>,
    pub achieved_stack: QtyF,
    pub total_cost: QtyF,
}

/// Error returned by tolerance stack evaluation or optimal allocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AllocationError {
    Dim(DimError),
    EmptySpecs,
    LengthMismatch,
    ZeroFirstOrderSensitivity {
        index: usize,
        guidance: &'static str,
    },
}

impl From<DimError> for AllocationError {
    fn from(e: DimError) -> Self {
        Self::Dim(e)
    }
}

fn validate_tolerance_specs(specs: &[ToleranceSpec]) -> Result<(), AllocationError> {
    if specs.is_empty() {
        return Err(AllocationError::EmptySpecs);
    }
    for (idx, s) in specs.iter().enumerate() {
        s.sensitivity
            .require_unit("sensitivity", Unit::Dimensionless)?;
        s.cost_weight
            .require_unit("cost_weight", Unit::CostWeight)?;
        if !s.sensitivity.value.is_finite() {
            return Err(AllocationError::Dim(DimError::OutOfDomain {
                field: "sensitivity",
                detail: "sensitivity must be finite",
            }));
        }
        if s.sensitivity.value == 0.0 {
            return Err(AllocationError::ZeroFirstOrderSensitivity {
                index: idx,
                guidance: "zero first-order sensitivity requires the second-order term",
            });
        }
        if !(s.cost_weight.value > 0.0 && s.cost_weight.value.is_finite()) {
            return Err(AllocationError::Dim(DimError::NonPositiveValue {
                field: "cost_weight",
            }));
        }
    }
    Ok(())
}

/// Evaluate worst-case `Σ |aᵢ|·tᵢ` or statistical `(Σ aᵢ²·tᵢ²)^½` stack (`Unit::LengthMm`).
pub fn evaluate_tolerance_stack(
    model: StackModel,
    specs: &[ToleranceSpec],
    tolerances: &[QtyF],
) -> Result<QtyF, AllocationError> {
    if specs.is_empty() {
        return Err(AllocationError::EmptySpecs);
    }
    if specs.len() != tolerances.len() {
        return Err(AllocationError::LengthMismatch);
    }
    let mut acc = 0.0f64;
    for (s, t) in specs.iter().zip(tolerances.iter()) {
        s.sensitivity
            .require_unit("sensitivity", Unit::Dimensionless)?;
        t.require_unit("tolerance", Unit::LengthMm)?;
        if !(t.value > 0.0 && t.value.is_finite()) {
            return Err(AllocationError::Dim(DimError::NonPositiveValue {
                field: "tolerance",
            }));
        }
        let term = s.sensitivity.value.abs() * t.value;
        match model {
            StackModel::WorstCase => acc += term,
            StackModel::Statistical => acc += term * term,
        }
    }
    let stack = match model {
        StackModel::WorstCase => acc,
        StackModel::Statistical => acc.sqrt(),
    };
    Ok(QtyF::new(stack, Unit::LengthMm))
}

/// Evaluate total manufacturing cost `Σ kᵢ / tᵢ` (`Unit::CostPerMm`).
pub fn evaluate_allocation_cost(
    specs: &[ToleranceSpec],
    tolerances: &[QtyF],
) -> Result<QtyF, AllocationError> {
    if specs.is_empty() {
        return Err(AllocationError::EmptySpecs);
    }
    if specs.len() != tolerances.len() {
        return Err(AllocationError::LengthMismatch);
    }
    let mut cost = 0.0f64;
    for (s, t) in specs.iter().zip(tolerances.iter()) {
        s.cost_weight
            .require_unit("cost_weight", Unit::CostWeight)?;
        t.require_unit("tolerance", Unit::LengthMm)?;
        if !(t.value > 0.0 && t.value.is_finite()) {
            return Err(AllocationError::Dim(DimError::NonPositiveValue {
                field: "tolerance",
            }));
        }
        cost += s.cost_weight.value / t.value;
    }
    Ok(QtyF::new(cost, Unit::CostPerMm))
}

/// Compendium D.10 Row 4 oracle: closed-form optimal tolerance allocation minimizing `Σ kᵢ / tᵢ`
/// under a worst-case (`tᵢ ∝ (kᵢ / |aᵢ|)^½`) or statistical (`tᵢ ∝ (kᵢ / aᵢ²)^⅓`) stack limit.
/// Flags any zero first-order sensitivity as requiring the second-order term instead of dividing by zero.
pub fn allocate_tolerances(
    model: StackModel,
    specs: &[ToleranceSpec],
    stack_limit: &QtyF,
) -> Result<ToleranceAllocation, AllocationError> {
    validate_tolerance_specs(specs)?;
    stack_limit.require_unit("stack_limit", Unit::LengthMm)?;
    if !(stack_limit.value > 0.0 && stack_limit.value.is_finite()) {
        return Err(AllocationError::Dim(DimError::NonPositiveValue {
            field: "stack_limit",
        }));
    }

    let raw_ratios: Vec<f64> = specs
        .iter()
        .map(|s| {
            let a = s.sensitivity.value.abs();
            let k = s.cost_weight.value;
            match model {
                StackModel::WorstCase => (k / a).sqrt(),
                StackModel::Statistical => (k / (a * a)).cbrt(),
            }
        })
        .collect();

    let raw_stack = match model {
        StackModel::WorstCase => specs
            .iter()
            .zip(raw_ratios.iter())
            .map(|(s, &u)| s.sensitivity.value.abs() * u)
            .sum::<f64>(),
        StackModel::Statistical => specs
            .iter()
            .zip(raw_ratios.iter())
            .map(|(s, &u)| {
                let term = s.sensitivity.value * u;
                term * term
            })
            .sum::<f64>()
            .sqrt(),
    };

    let scale = stack_limit.value / raw_stack;
    let tolerances: Vec<QtyF> = raw_ratios
        .into_iter()
        .map(|u| QtyF::new(scale * u, Unit::LengthMm))
        .collect();

    let achieved_stack = evaluate_tolerance_stack(model, specs, &tolerances)?;
    let total_cost = evaluate_allocation_cost(specs, &tolerances)?;
    Ok(ToleranceAllocation {
        model,
        tolerances,
        achieved_stack,
        total_cost,
    })
}

/// Negative control: equal tolerances `t_1 = ... = t_n = t_eq` hitting the same stack limit.
pub fn equal_tolerances_for_stack(
    model: StackModel,
    specs: &[ToleranceSpec],
    stack_limit: &QtyF,
) -> Result<ToleranceAllocation, AllocationError> {
    validate_tolerance_specs(specs)?;
    stack_limit.require_unit("stack_limit", Unit::LengthMm)?;
    if !(stack_limit.value > 0.0 && stack_limit.value.is_finite()) {
        return Err(AllocationError::Dim(DimError::NonPositiveValue {
            field: "stack_limit",
        }));
    }

    let denom = match model {
        StackModel::WorstCase => specs.iter().map(|s| s.sensitivity.value.abs()).sum::<f64>(),
        StackModel::Statistical => specs
            .iter()
            .map(|s| s.sensitivity.value * s.sensitivity.value)
            .sum::<f64>()
            .sqrt(),
    };
    let t_eq = stack_limit.value / denom;
    let tolerances = vec![QtyF::new(t_eq, Unit::LengthMm); specs.len()];
    let achieved_stack = evaluate_tolerance_stack(model, specs, &tolerances)?;
    let total_cost = evaluate_allocation_cost(specs, &tolerances)?;
    Ok(ToleranceAllocation {
        model,
        tolerances,
        achieved_stack,
        total_cost,
    })
}
