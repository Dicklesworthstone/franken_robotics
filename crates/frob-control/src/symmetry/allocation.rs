//! Live restriction of the actuator solve to a proven remaining subgroup.
//!
//! A commanded motor effort is not an invariant scalar. Solve M x = b
//! for the full, current b even if a one-sided effort has no symmetry.
//! M is the current dimensionless actuator allocation map. The caller
//! supplies it in calibrated motor order together with the upstream
//! controller's proposed torque b, its active intervals and the hardware
//! telemetry used by the ordinary Galois shield.
//!
//! The control loop owns the observation, operator, action and numeric
//! factors for one uninterrupted interval. It executes a dense solve at
//! every boundary. Neither a previous interval nor a failed read can
//! provide a borrowed factor to a future interval.

use super::representation::{Action, Coordinates, Representation};
use super::use_group::{Instant, Stabilizer, UseGroup, UseGroupId, generators};
use super::{Error, refusal};
use crate::GaloisActuatorShield;
use frob_actuate::envelope::MotorEnvelope;
use frob_algebra::group::context::{Breaker, Observation, Subgroup};
use frob_algebra::{
    BlockPolicy, DenseMatrix, DenseReason, PreparedAction, PreparedSolve, ReynoldsMode, solve_dense,
};
use frob_core::id::Blake3;
use frob_core::m1_contracts::{Checked, Proposed, TorqueCmd};
use frob_core::proof::CanonicalEncoder;
use frob_core::qty::{AngularVelocity, Energy, Ratio, Time, Torque};
use frob_core::refusal::Refusal;
use frob_sense::symmetry::guard::{Current, Observed};
use std::time::{Duration, Instant as Clock};

/// Strict upper bound on both the original relative residual and the
/// preparation comparison in N m. Use the dense path on disagreement.
const TOLERANCE: f64 = 1e-12;

/// Application-specific active constraints before the independent motor
/// envelope. A zero-width interval can lock an actuator at zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interval {
    pub lower: Torque,
    pub upper: Torque,
}

/// One actuator in tensor order. The shaft velocity is also the power
/// covector's dual coordinate, never a joint velocity behind the gear.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drive {
    pub motor: MotorEnvelope,
    pub velocity: AngularVelocity,
    pub derating: Ratio,
    pub active: Option<Interval>,
}

/// Base authorization refers only to the existing simulated controller.
/// A refusal is propagated even when the group is trivial. The resulting
/// Checked<TorqueCmd> retains its ordinary NoAuthorization hardware status.
#[derive(Debug, Clone)]
pub struct Sample {
    pub tick: u64,
    pub acquired: u64,
    pub period: Time,
    pub observed: Observed,
    pub observation: Observation,
    pub family: Blake3,
    /// Identity of the scheduled base law, including its tuned gains.
    pub law: Blake3,
    pub context: Instant,
    pub allocation: DenseMatrix,
    pub drives: Vec<Drive>,
    pub base: Result<Proposed<TorqueCmd>, Box<Refusal>>,
}

impl Sample {
    fn current(&self) -> Current<'_> {
        Current {
            observation: &self.observation,
            family: self.family,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Execution {
    /// Initial solve, changed measured context, bounds, mode or operator.
    Revalidated,
    Reduced,
    Identity,
    RotationOnly,
    ReferenceOnly,
    Dense(DenseReason),
    Disagreement,
    Unprofitable,
}

/// The complete application result. factor_dims and generation describe
/// the retained numeric plan, if any. A revalidated tick always sends
/// the independently computed full command even when it primes a plan.
#[derive(Debug)]
pub struct Applied {
    pub command: Checked<TorqueCmd>,
    pub work: Energy,
    pub group: UseGroupId,
    pub key: Blake3,
    pub retained: Vec<usize>,
    pub lost: Vec<(usize, Breaker)>,
    pub generators: Vec<usize>,
    pub saturation: Vec<i8>,
    pub generation: u64,
    pub factor_dims: Vec<usize>,
    pub residual: Ratio,
    pub execution: Execution,
    pub elapsed: Duration,
    pub slip: bool,
    pub overload: usize,
    pub refusal: Option<Box<Refusal>>,
}

/// The next acquisition may depend on the actual, already certified
/// previous command. There is no precomputed vector of nominal actions.
pub trait ControlLoop {
    fn acquire(&mut self) -> Result<Option<Sample>, Error>;
    fn apply(&mut self, tick: Applied) -> Result<(), Error>;
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Bounds {
    cap: f64,
    active: Option<Interval>,
}

impl Bounds {
    fn read(d: &Drive) -> Result<Self, Error> {
        let m = d.motor;
        let valid = [
            m.torque_constant.value(),
            m.phase_resistance.value(),
            m.max_bus_voltage.value(),
            m.max_phase_current.value(),
        ]
        .into_iter()
        .all(|x| x.is_finite() && x > 0.);
        if !valid || !d.velocity.value().is_finite() || !(0.0..=1.0).contains(&d.derating.value()) {
            return Err(Error::Invalid("invalid actuator evidence"));
        }
        let cap = m.max_torque_at_speed(d.velocity, d.derating).value();
        if let Some(interval) = d.active {
            let (lo, hi) = (interval.lower.value(), interval.upper.value());
            if !lo.is_finite() || !hi.is_finite() || lo > hi || lo > cap || hi < -cap {
                return Err(Error::Invalid("infeasible actuator interval"));
            }
        }
        Ok(Self {
            cap,
            active: d.active,
        })
    }

    fn clip(self, x: f64) -> f64 {
        self.active
            .map_or(x, |a| x.clamp(a.lower.value(), a.upper.value()))
    }

    fn limits(self) -> (f64, f64) {
        self.active.map_or((-self.cap, self.cap), |a| {
            (
                a.lower.value().max(-self.cap),
                a.upper.value().min(self.cap),
            )
        })
    }

    // Distinguish an upper from a lower active face, including at equality.
    fn side(self, x: f64) -> i8 {
        let (lo, hi) = self.limits();
        if x > hi || x == hi && x > lo {
            1
        } else if x < lo || x == lo && x < hi {
            -1
        } else {
            0
        }
    }

    fn near_switch(self, x: f64) -> bool {
        let (lo, hi) = self.limits();
        (x - lo).abs().min((x - hi).abs()) <= TOLERANCE || (x.abs() - self.cap).abs() <= TOLERANCE
    }

    fn signed(self, sign: i8) -> Self {
        if sign > 0 {
            return self;
        }
        Self {
            cap: self.cap,
            active: self.active.map(|a| Interval {
                lower: Torque::new(-a.upper.value()),
                upper: Torque::new(-a.lower.value()),
            }),
        }
    }
}

struct Admitted {
    sample: Sample,
    proof: UseGroup,
    bounds: Vec<Bounds>,
    key: Blake3,
    since: Clock,
    contiguous: bool,
}

struct Solution {
    x: Vec<f64>,
    side: Vec<i8>,
    residual: f64,
}

impl Admitted {
    fn rhs(&self) -> Result<&[f64], Error> {
        match &self.sample.base {
            Ok(cmd) => Ok(&cmd.inner().torques_nm),
            Err(stop) => Err(Error::Refused(stop.clone())),
        }
    }

    fn check(&self, x: Vec<f64>) -> Result<Solution, Error> {
        let b = self.rhs()?;
        let image = self.sample.allocation.matvec(&x)?;
        let mut scale = 1.0_f64;
        let mut worst = 0.0_f64;
        for (&actual, &goal) in image.iter().zip(b) {
            if !actual.is_finite() || !goal.is_finite() {
                return Err(Error::Invalid("nonfinite allocation residual"));
            }
            scale = scale.max(goal.abs());
            worst = worst.max((actual - goal).abs());
        }
        let residual = worst / scale;
        if residual > TOLERANCE || x.iter().any(|v| !v.is_finite()) {
            return Err(Error::Invalid(
                "original allocation residual exceeds tolerance",
            ));
        }
        let side = self
            .bounds
            .iter()
            .zip(&x)
            .map(|(&bound, &v)| bound.side(v))
            .collect();
        Ok(Solution { x, side, residual })
    }

    fn full(&self) -> Result<Solution, Error> {
        self.check(solve_dense(&self.sample.allocation, self.rhs()?)?)
    }

    fn fast(&self, prepared: &PreparedSolve<'_>) -> Result<Solution, DenseReason> {
        let b = self.rhs().map_err(|_| DenseReason::Residual)?;
        let solve = prepared.solve(b).map_err(|_| DenseReason::Residual)?;
        if let Some(reason) = solve.fallback {
            return Err(reason);
        }
        if !matches!(solve.solution.mode, ReynoldsMode::IsotypicReduced { .. })
            || !solve.backward_error.is_finite()
            || solve.backward_error > TOLERANCE
        {
            return Err(DenseReason::Residual);
        }
        let checked = self
            .check(solve.solution.x)
            .map_err(|_| DenseReason::Residual)?;
        if !self.forward_certified(&checked.x, b) {
            return Err(DenseReason::Conditioning);
        }
        Ok(checked)
    }

    // Small backward error alone does not bound the delivered effort.
    // Varah's bound for a strictly row diagonally dominant matrix A is
    // ||A^-1||∞ <= 1/min_i (|a_ii| - sum_{j!=i} |a_ij|). Enclose b-Ax
    // by rounding each fused operation outwards. This has to hold for
    // *every* new RHS, even if the first check was a zero-torque tick.
    // The final clipping projections are nonexpansive in ||.||∞.
    fn forward_certified(&self, x: &[f64], b: &[f64]) -> bool {
        let matrix = &self.sample.allocation;
        let mut margin = f64::INFINITY;
        let mut residual = 0.0_f64;
        let mut speed = 0.0_f64;
        for (i, &rhs) in b.iter().enumerate() {
            let mut gap = matrix.get(i, i).abs();
            let (mut lo, mut hi) = (rhs, rhs);
            for (j, &effort) in x.iter().enumerate() {
                let a = matrix.get(i, j);
                if a == 0. {
                    continue;
                }
                if i != j {
                    gap = (gap - a.abs()).next_down();
                }
                if effort != 0. {
                    lo = (-a).mul_add(effort, lo).next_down();
                    hi = (-a).mul_add(effort, hi).next_up();
                }
            }
            if gap <= 0. || !lo.is_finite() || !hi.is_finite() {
                return false;
            }
            margin = margin.min(gap);
            residual = residual.max(lo.abs()).max(hi.abs());
            speed = (speed + self.sample.drives[i].velocity.value().abs()).next_up();
        }
        let command_error = (residual / margin).next_up();
        let work_error = ((command_error * speed).next_up() * self.sample.period.value()).next_up();
        // Leave half the tolerance for reference arithmetic and check
        // both motor efforts [N m] and absolute one-step work [J].
        command_error <= 0.5 * TOLERANCE && work_error <= 0.5 * TOLERANCE
    }

    fn permit(&self, side: &[i8]) -> Result<Evidence, Error> {
        let mut lost = Vec::new();
        let mut retained = Vec::new();
        let obs = self.proof.observed().group();
        let group = self.proof.selected();
        for g in 0..group.parent().order()? {
            if let Some(reason) = obs.breaker(g) {
                lost.push((g, reason));
                continue;
            }
            if !group.contains(g) {
                let stage = self
                    .proof
                    .stages()
                    .iter()
                    .find(|s| !s.fixed.contains(g))
                    .ok_or(Error::Invalid("missing context restriction witness"))?;
                let reason = match stage.stabilizer {
                    Stabilizer::Gravity => Breaker::Gravity,
                    Stabilizer::Boundary => Breaker::Terrain,
                    Stabilizer::Contact | Stabilizer::ContactSequence => Breaker::Contacts,
                    Stabilizer::Twist => Breaker::Task,
                };
                lost.push((g, reason));
                continue;
            }
            let (_, motors) = obs.channels(g)?;
            let fixed = motors.perm.iter().enumerate().all(|(i, &j)| {
                let sign = motors.signs[i];
                let a = &self.sample.drives[i];
                let b = &self.sample.drives[j];
                a.motor == b.motor
                    && a.derating == b.derating
                    && self.bounds[i].signed(sign) == self.bounds[j]
                    && side[i] * sign == side[j]
            });
            if fixed {
                retained.push(g);
            } else {
                lost.push((g, Breaker::JointLimits));
            }
        }
        let subgroup = Subgroup::new(group.parent(), retained)?;
        let proof = self.proof.restrict(self.sample.current(), &subgroup)?;
        let mut key = CanonicalEncoder::new();
        key.tag(b"frob.control.active-allocation/1");
        key.blake3(self.key);
        key.blake3(proof.id().0);
        for &x in side {
            key.i8(x);
        }
        let generators = generators(&subgroup)?;
        Ok(Evidence {
            proof,
            key: key.finish_digest(),
            lost,
            generators,
        })
    }
}

struct Evidence {
    proof: UseGroup,
    key: Blake3,
    lost: Vec<(usize, Breaker)>,
    generators: Vec<usize>,
}

/// A single ordered controller stream. Stopping or returning to the same
/// context drops every borrowed factor but preserves the time watermark.
#[derive(Debug)]
pub struct AllocationController {
    policy: BlockPolicy,
    last: Option<u64>,
    generation: u64,
}

impl AllocationController {
    #[must_use]
    pub const fn new(policy: BlockPolicy) -> Self {
        Self {
            policy,
            last: None,
            generation: 0,
        }
    }

    fn read(&mut self, io: &mut impl ControlLoop) -> Result<Option<Admitted>, Error> {
        let Some(sample) = io.acquire()? else {
            return Ok(None);
        };
        let since = Clock::now();
        let tick = sample.tick;
        // Preserve even a simultaneous stop and rollback as the base
        // law's precise refusal. No stream is allowed to move backwards.
        let last = self.last;
        self.last = Some(last.map_or(tick, |t| t.max(tick)));
        let base = sample
            .base
            .as_ref()
            .map_err(|e| Error::Refused(e.clone()))?;
        if last.is_some_and(|t| tick <= t) {
            return Err(Error::Revoked(Breaker::Stale));
        }
        let contiguous = last.is_some_and(|t| t.checked_add(1) == Some(tick));
        if sample.acquired != tick || base.inner().tick != tick {
            return Err(Error::Revoked(Breaker::Stale));
        }
        sample
            .observed
            .license(sample.current(), sample.observed.group().elements())?;
        if !sample.observation.known() {
            return Err(Error::Revoked(Breaker::UnknownContext));
        }
        let n = sample.observation.actuators.len();
        if n == 0
            || n > 128
            || sample.allocation.rows() != n
            || sample.allocation.cols() != n
            || sample.drives.len() != n
            || !sample.period.value().is_finite()
            || sample.period.value() <= 0.
        {
            return Err(Error::Invalid(
                "invalid allocation, telemetry dimensions or period",
            ));
        }
        if base.inner().torques_nm.len() != n
            || base.inner().torques_nm.iter().any(|x| !x.is_finite())
        {
            // Keep the existing FROB-REF-701 dimension/finite diagnostic.
            certify(&sample, base.clone())?;
            return Err(Error::Invalid("invalid base torque command"));
        }
        let bounds = sample
            .drives
            .iter()
            .map(Bounds::read)
            .collect::<Result<Vec<_>, _>>()?;
        let proof = UseGroup::compute(&sample.observed, sample.current(), &sample.context)?;
        let mut key = CanonicalEncoder::new();
        key.tag(b"frob.control.allocation/1");
        key.blake3(sample.law);
        key.blake3(proof.context_id());
        key.blake3(proof.id().0);
        key.u64(sample.period.value().to_bits());
        key.usize(n);
        for (i, d) in sample.drives.iter().enumerate() {
            let m = d.motor;
            for value in [
                m.torque_constant.value(),
                m.phase_resistance.value(),
                m.max_bus_voltage.value(),
                m.max_phase_current.value(),
                d.derating.value(),
                bounds[i].cap,
            ] {
                key.u64(value.to_bits());
            }
            key.bool(d.active.is_some());
            if let Some(a) = d.active {
                key.u64(a.lower.value().to_bits());
                key.u64(a.upper.value().to_bits());
            }
            for j in 0..n {
                let v = sample.allocation.get(i, j);
                if !v.is_finite() {
                    return Err(Error::Invalid("nonfinite allocation operator"));
                }
                key.u64(v.to_bits());
            }
        }
        Ok(Some(Admitted {
            sample,
            proof,
            bounds,
            key: key.finish_digest(),
            since,
            contiguous,
        }))
    }

    /// Solve and immediately consume each command. Only a fresh, checked
    /// full twin can prime a new factor generation. Changed saturation,
    /// stale time, context reversal and source errors all retire the plan.
    pub fn run(&mut self, io: &mut impl ControlLoop) -> Result<(), Error> {
        let mut pending = self.read(io)?;
        let mut fallback = None;
        while let Some(origin) = pending.take() {
            let full = origin.full()?;
            let evidence = origin.permit(&full.side)?;
            let representation = Representation::restrict(&evidence.proof, Coordinates::Actuator)?;
            let mut execution = match (&representation.action, self.policy) {
                (_, BlockPolicy::ReferenceOnly) => Execution::ReferenceOnly,
                (Action::Identity, _) => Execution::Identity,
                (Action::Cyclic(_), _) => Execution::RotationOnly,
                (Action::Real(_), _) => Execution::Revalidated,
            };
            if let Some(cause) = fallback.take() {
                execution = Execution::Dense(cause);
            }
            let basis = match (&representation.action, execution) {
                (Action::Real(action), Execution::Revalidated) => {
                    Some(PreparedAction::new(action)?)
                }
                _ => None,
            };
            let prepared = basis
                .as_ref()
                // A small commutator can hide a large shaft error even
                // with a tiny input residual. Actuator maps must commute
                // exactly with every signed permutation of this plan.
                .map(|basis| basis.prepare(&origin.sample.allocation, 0.0))
                .transpose()?;
            let mut reason = None;
            let mut dims = Vec::new();
            if let Some(plan) = prepared.as_ref() {
                match origin.fast(plan) {
                    Err(cause) => execution = Execution::Dense(cause),
                    Ok(candidate) => {
                        let worst = full
                            .x
                            .iter()
                            .zip(&candidate.x)
                            .map(|(a, b)| (a - b).abs())
                            .fold(0.0_f64, f64::max);
                        if worst > TOLERANCE || full.side != candidate.side {
                            execution = Execution::Disagreement;
                            reason = Some(refusal(
                                format!("/tick/{}/allocation", origin.sample.tick),
                                format!(
                                    "command error {worst}, saturation {:?} vs {:?}",
                                    candidate.side, full.side
                                ),
                                format!("same active set and full solve within {TOLERANCE} N m"),
                            ));
                        } else if plan.factor_dims().iter().any(|&d| d >= full.x.len()) {
                            execution = Execution::Unprofitable;
                        } else {
                            self.generation = self
                                .generation
                                .checked_add(1)
                                .ok_or(Error::Invalid("factor generation overflow"))?;
                            dims = plan.factor_dims();
                        }
                    }
                }
            }
            let primed = execution == Execution::Revalidated;
            let trace = Trace {
                evidence: &evidence,
                dims: &dims,
                generation: self.generation,
            };
            origin.apply(io, &full, &trace, execution, reason)?;
            let Some(plan) = prepared.as_ref().filter(|_| primed) else {
                pending = self.read(io)?;
                continue;
            };
            while let Some(now) = self.read(io)? {
                if !now.contiguous
                    || now.key != origin.key
                    || now.sample.allocation != origin.sample.allocation
                {
                    pending = Some(now);
                    break;
                }
                let candidate = match now.fast(plan) {
                    Ok(solution) => solution,
                    Err(cause) => {
                        // The current RHS could be less well conditioned.
                        // Discard this plan before the full recomputation.
                        fallback = Some(cause);
                        pending = Some(now);
                        break;
                    }
                };
                // A rounding error near a face could otherwise hide the
                // very first saturated sample by a fraction of one ulp.
                if candidate.side != full.side
                    || now
                        .bounds
                        .iter()
                        .zip(&candidate.x)
                        .any(|(&b, &x)| b.near_switch(x))
                {
                    pending = Some(now);
                    break;
                }
                now.apply(io, &candidate, &trace, Execution::Reduced, None)?;
            }
        }
        Ok(())
    }
}

struct Trace<'a> {
    evidence: &'a Evidence,
    dims: &'a [usize],
    generation: u64,
}

fn certify(sample: &Sample, command: Proposed<TorqueCmd>) -> Result<Checked<TorqueCmd>, Error> {
    let names = sample
        .observation
        .actuators
        .iter()
        .map(|j| format!("motor_{j}"))
        .collect();
    let motors = sample.drives.iter().map(|d| d.motor).collect();
    let velocities: Vec<_> = sample.drives.iter().map(|d| d.velocity.value()).collect();
    let derating: Vec<_> = sample.drives.iter().map(|d| d.derating.value()).collect();
    GaloisActuatorShield::new(names, motors)
        .certify(command, &velocities, &derating)
        .map_err(|r| Error::Refused(Box::new(r)))
}

impl Admitted {
    fn apply(
        &self,
        io: &mut impl ControlLoop,
        solution: &Solution,
        trace: &Trace<'_>,
        execution: Execution,
        reason: Option<Box<Refusal>>,
    ) -> Result<(), Error> {
        let values = self
            .bounds
            .iter()
            .zip(&solution.x)
            .map(|(&b, &v)| b.clip(v))
            .collect();
        let command = certify(
            &self.sample,
            Proposed::new(TorqueCmd {
                tick: self.sample.tick,
                torques_nm: values,
            }),
        )?;
        let mut power = 0.;
        let mut overload = 0;
        for (i, &value) in command.inner().torques_nm.iter().enumerate() {
            let b = self.bounds[i];
            let v = solution.x[i];
            if value != b.clip(v).clamp(-b.cap, b.cap) {
                return Err(Error::Invalid("actuator bound check disagrees with shield"));
            }
            if v.abs() > b.cap {
                overload += 1;
            }
            power += value * self.sample.drives[i].velocity.value();
        }
        let work = power * self.sample.period.value();
        if !work.is_finite() {
            return Err(Error::Invalid("nonfinite actuator work"));
        }
        let proof = &trace.evidence.proof;
        io.apply(Applied {
            command,
            work: Energy::new(work),
            group: proof.id(),
            key: trace.evidence.key,
            retained: proof.selected().elements().to_vec(),
            lost: trace.evidence.lost.clone(),
            generators: trace.evidence.generators.clone(),
            saturation: solution.side.clone(),
            generation: trace.generation,
            factor_dims: trace.dims.to_vec(),
            residual: Ratio::new(solution.residual),
            execution,
            elapsed: self.since.elapsed(),
            slip: self.sample.context.mode.iter().any(|role| role.slipping),
            overload,
            refusal: reason,
        })
    }
}
