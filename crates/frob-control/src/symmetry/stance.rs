//! Quasi-static load scheduling for the existing quadruped PD law.
//! The four foot locations form a rectangle. The center of mass projects
//! onto the support plane along measured gravity. The unrestricted design
//! computes the minimum-norm loads and requires nonnegative support at
//! that center of pressure. Negative loads invalidate this quasi-static law.
//! Only a licensed action may tie the resulting gains.

use super::reduce::{Coordinates, LinearGain, ReductionReport, numeric};
use super::use_group::{Instant, UseGroup, UseGroupCache};
use super::{Error, refusal};
use crate::QuadrupedStanceController;
use frob_algebra::group::context::Anchor;
use frob_algebra::{DenseMatrix, solve_dense};
use frob_core::m1_contracts::{Proposed, TorqueCmd};
use frob_core::proof::{CanonicalEncoder, Ratio};
use frob_core::qty::{Angle, AngularVelocity, Length, Torque};
use frob_core::refusal::Refusal;
use frob_sense::symmetry::guard::{Current, Observed};

const PPM: i128 = 1_000_000;
const MATCH_NM: f64 = 1e-12;

/// Joint tracking inputs in mechanical site order (three axes per leg).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StanceState {
    pub q: [Angle; 12],
    pub qd: [AngularVelocity; 12],
    pub reference: [Angle; 12],
}

/// Commands remain proposed motor torques. The ordinary actuator shield
/// still has to certify them. The full twin uses the same invariant gravity
/// as the reduction. A second comparison exposes the effect of that choice.
#[derive(Debug)]
pub struct StanceTick {
    pub proposed: Proposed<TorqueCmd>,
    pub unrestricted: Proposed<TorqueCmd>,
    pub difference: Torque,
    pub tolerance: Torque,
    pub gravity_effect: Torque,
    pub refusal: Option<Box<Refusal>>,
}

#[derive(Debug)]
pub struct ScheduledStance {
    nominal: QuadrupedStanceController,
    observed: Observed,
    height: Length,
    gain: LinearGain,
    report: ReductionReport,
    disabled: Option<Box<Refusal>>,
}

fn load_factors(proof: &UseGroup, height: Length, gravity: [f64; 3]) -> Result<[i128; 4], Error> {
    let sites = &proof.observed().group().mechanical().layout().sites;
    if sites.len() != 4
        || sites.iter().any(|s| s.joints.len() != 3)
        || !height.value().is_finite()
        || height.value() <= 0.
        || gravity[2] >= 0.
    {
        return Err(Error::Invalid(
            "need four three-axis legs, positive CoM height and downward gravity",
        ));
    }
    let Anchor::Grid([x0, y0, z0]) = sites[0].at else {
        return Err(Error::Invalid("Cartesian stance required"));
    };
    let (a, b) = (x0.unsigned_abs(), y0.unsigned_abs());
    if a == 0 || b == 0 {
        return Err(Error::Invalid("degenerate stance rectangle"));
    }
    let mut feet = [[0.; 3]; 4];
    let mut loaded = Vec::new();
    for (i, site) in sites.iter().enumerate() {
        let Anchor::Grid([x, y, z]) = site.at else {
            return Err(Error::Invalid("Cartesian stance required"));
        };
        if x.unsigned_abs() != a || y.unsigned_abs() != b || z != z0 {
            return Err(Error::Invalid("support plane is not a centered rectangle"));
        }
        feet[i] = [1., x.signum() as f64, y.signum() as f64];
        let role = proof.context().mode[i];
        if role.slipping {
            return Err(Error::Invalid("slipping support requires a dynamic law"));
        }
        if role.loaded {
            loaded.push(i);
        }
    }
    let scale = -height.value() * 1e6 / gravity[2];
    let target = [
        1.,
        scale * gravity[0] / a as f64,
        scale * gravity[1] / b as f64,
    ];
    if target.iter().any(|x| !x.is_finite()) {
        return Err(Error::Invalid("nonfinite gravity intercept"));
    }
    let mut weights = [0.; 4];
    match loaded.as_slice() {
        [] => return Err(Error::Invalid("no support available")),
        &[i] => weights[i] = 1.,
        &[i, j] => {
            let axis = if feet[i][1] != feet[j][1] { 1 } else { 2 };
            weights[i] = (target[axis] - feet[j][axis]) / (feet[i][axis] - feet[j][axis]);
            weights[j] = 1. - weights[i];
        }
        _ => {
            // w = Bᵀ(B Bᵀ)⁻¹ target. Columns of B are [1,x/a,y/b].
            let mut gram = DenseMatrix::zeros(3, 3);
            for r in 0..3 {
                for c in 0..3 {
                    gram.set(r, c, loaded.iter().map(|&i| feet[i][r] * feet[i][c]).sum());
                }
            }
            let multipliers = solve_dense(&gram, &target)?;
            for &i in &loaded {
                weights[i] = (0..3).map(|r| multipliers[r] * feet[i][r]).sum();
            }
        }
    }
    for (axis, &expected) in target.iter().enumerate() {
        let actual = loaded
            .iter()
            .map(|&i| weights[i] * feet[i][axis])
            .sum::<f64>();
        if !actual.is_finite() || (expected - actual).abs() > 1e-12 {
            return Err(Error::Invalid("center of pressure outside support span"));
        }
    }
    // Loaded limbs scale by normal load relative to nominal four-foot
    // stance. Swing limbs retain nominal tracking. Fixed-point resolution
    // is one part per million; the Reynolds projection itself stays exact.
    let mut factors = [PPM; 4];
    for i in loaded {
        if !(-1e-12..=1. + 1e-12).contains(&weights[i]) {
            return Err(Error::Invalid("negative or excessive support load"));
        }
        factors[i] = (4. * weights[i].clamp(0., 1.) * PPM as f64).round() as i128;
    }
    Ok(factors)
}

fn gear(proof: &UseGroup, j: usize) -> i128 {
    i128::from(proof.observed().group().mechanical().layout().sites[j / 3].joints[j % 3].gear)
}

fn full_gain(proof: &UseGroup, factors: [i128; 4]) -> Result<LinearGain, Error> {
    let mut gain = vec![Ratio::zero(); 144];
    for (row, &j) in proof.observed().group().key().actuators.iter().enumerate() {
        gain[row * 12 + j] = Ratio::new(factors[j / 3], PPM * gear(proof, j))
            .map_err(|_| Error::Invalid("invalid drive ratio"))?;
    }
    LinearGain::new(Coordinates::Joint, 12, 12, gain)
}

fn full_command(proof: &UseGroup, factors: [i128; 4], joint: &TorqueCmd) -> Vec<f64> {
    proof
        .observed()
        .group()
        .key()
        .actuators
        .iter()
        .map(|&j| joint.torques_nm[j] * (factors[j / 3] as f64) / (PPM * gear(proof, j)) as f64)
        .collect()
}

fn discrepancy(a: &[f64], b: &[f64]) -> Result<f64, Error> {
    if a.len() != b.len() {
        return Err(Error::Invalid("inconsistent command length"));
    }
    let mut worst = 0.0_f64;
    for (x, y) in a.iter().zip(b) {
        let d = (x - y).abs();
        if !d.is_finite() {
            return Err(Error::Invalid("nonfinite stance command"));
        }
        worst = worst.max(d);
    }
    Ok(worst)
}

impl QuadrupedStanceController {
    /// Calculate the full per-leg law, then require exact agreement with
    /// its rational Reynolds projection. A full-body slope is not erased.
    pub fn schedule(&self, proof: &UseGroup, height: Length) -> Result<ScheduledStance, Error> {
        if !proof.observed().group().key().known() {
            return Err(Error::Invalid("missing static stance evidence"));
        }
        let factors = load_factors(proof, height, proof.gravity().applied.map(|v| v.value()))?;
        let full = full_gain(proof, factors)?;
        let (gain, mut report) = full.verified(proof, &full)?;
        let mut recipe = CanonicalEncoder::new();
        recipe.tag(b"frob.control.quad-normal-load/1");
        recipe.blake3(report.controller.0);
        recipe.u64(height.value().to_bits());
        recipe.u64(MATCH_NM.to_bits());
        for gains in self.leg_gains {
            if !gains.kp.is_finite() || !gains.kd.is_finite() {
                return Err(Error::Invalid("nonfinite PD gain"));
            }
            recipe.u64(gains.kp.to_bits());
            recipe.u64(gains.kd.to_bits());
        }
        report.controller = proof.controller_id(recipe.finish_digest());
        Ok(ScheduledStance {
            nominal: *self,
            observed: proof.observed().clone(),
            height,
            gain,
            report,
            disabled: None,
        })
    }
}

impl ScheduledStance {
    #[must_use]
    pub const fn report(&self) -> &ReductionReport {
        &self.report
    }

    #[must_use]
    pub const fn gain(&self) -> &LinearGain {
        &self.gain
    }

    /// Check the live tuple before computing any proposed torque. A
    /// changed mode or disagreeing law irreversibly revokes this schedule.
    pub fn command(
        &mut self,
        proof: &UseGroup,
        current: Current<'_>,
        state: &StanceState,
        tick: u64,
    ) -> Result<StanceTick, Error> {
        self.observed.license(current, proof.selected())?;
        proof.observed().license(current, proof.selected())?;
        if !current.observation.known() {
            return Err(Error::Invalid("unknown stance observation"));
        }
        let joint = self
            .nominal
            .propose_stance(
                &state.q.map(Angle::value),
                &state.qd.map(AngularVelocity::value),
                &state.reference.map(Angle::value),
                tick,
            )
            .into_inner();
        if joint.torques_nm.iter().any(|v| !v.is_finite()) {
            return Err(Error::Invalid("nonfinite joint torque"));
        }
        let weights = load_factors(
            proof,
            self.height,
            proof.gravity().applied.map(|x| x.value()),
        )?;
        let full = full_command(proof, weights, &joint);
        if full.iter().any(|v| !v.is_finite()) {
            return Err(Error::Invalid("nonfinite full stance command"));
        }
        let mut effect = 0.;
        if proof.gravity().replacement.value() != 0. {
            let raw = load_factors(proof, self.height, proof.gravity().input.map(|x| x.value()))?;
            effect = discrepancy(&full, &full_command(proof, raw, &joint))?;
        }
        let changed = self.report.group != proof.id() || self.report.context != proof.context_id();
        let mut difference = 0.;
        let mut candidate = full.clone();
        if !changed && self.disabled.is_none() {
            for (i, row) in self.gain.entries().as_chunks::<12>().0.iter().enumerate() {
                candidate[i] = row
                    .iter()
                    .zip(&joint.torques_nm)
                    .map(|(&x, &t)| numeric(x) * t)
                    .sum();
            }
            difference = discrepancy(&candidate, &full)?;
        }
        if self.disabled.is_none() && (changed || difference > MATCH_NM) {
            let message = if changed {
                "the scheduled context or usable group changed".to_owned()
            } else {
                format!("reduced and full torques differ by {difference} N m")
            };
            let reason = refusal(
                format!("/tick/{tick}/mode/{}", proof.context_id()),
                message,
                format!(
                    "current Γ_use {:?}, torque error at most {MATCH_NM} N m",
                    proof.selected().elements()
                ),
            );
            self.disabled = Some(reason);
            candidate.clone_from(&full);
        }
        Ok(StanceTick {
            proposed: Proposed::new(TorqueCmd {
                tick,
                torques_nm: candidate,
            }),
            unrestricted: Proposed::new(TorqueCmd {
                tick,
                torques_nm: full,
            }),
            difference: Torque::new(difference),
            tolerance: Torque::new(MATCH_NM),
            gravity_effect: Torque::new(effect),
            refusal: self.disabled.clone(),
        })
    }
}

/// Recompute the usable group and tied law on a contact or context switch.
/// No continuity assumption is imposed on the underlying scheduled PD law.
#[derive(Debug)]
pub struct StanceController {
    nominal: QuadrupedStanceController,
    height: Length,
    groups: UseGroupCache,
    schedule: Option<ScheduledStance>,
}

impl StanceController {
    #[must_use]
    pub fn new(nominal: QuadrupedStanceController, height: Length) -> Self {
        Self {
            nominal,
            height,
            groups: UseGroupCache::default(),
            schedule: None,
        }
    }

    #[must_use]
    pub fn schedule(&self) -> Option<&ScheduledStance> {
        self.schedule.as_ref()
    }

    pub fn tick(
        &mut self,
        observed: &Observed,
        current: Current<'_>,
        context: &Instant,
        state: &StanceState,
        tick: u64,
    ) -> Result<StanceTick, Error> {
        let prev = self.schedule.take();
        let proof = self.groups.update(observed, current, context)?;
        let mut law = match prev {
            Some(law)
                if law.report.context == proof.context_id() && law.report.group == proof.id() =>
            {
                law
            }
            _ => self.nominal.schedule(proof, self.height)?,
        };
        let output = law.command(proof, current, state, tick)?;
        self.schedule = Some(law);
        Ok(output)
    }
}
