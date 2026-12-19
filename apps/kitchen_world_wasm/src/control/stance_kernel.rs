//! Opt-in CPU experiment on the actual whole-body solve. No task, joint,
//! contact, or inequality is removed. Only the final Jᵀf readout changes.
//! Each request covers one period. The default and every refusal execute
//! the controller's ordinary scalar path.

use super::{Controller, Kind, MU_PLAN};
use frob_algebra::{FiniteGroup, group::context::Frame};
use fs_solver::qp::{ConstraintActivity, QpReport, QpStatus};

struct Generated {
    hash: &'static str,
    run: fn(&[f64]) -> (f64, f64),
}

// One scalar port for every Jacobian and force coordinate, in KIR order.
#[allow(clippy::too_many_arguments)]
mod generated {
    include!(concat!(env!("OUT_DIR"), "/stance_rows.rs"));
}

/// A calibration for one controller's actuated QP rows. The axis request
/// re-expresses both world vectors. It never permutes joints between bodies.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub robot: String,
    pub actuators: Vec<usize>,
    pub effort_nm: Vec<f64>,
    pub eighth_turns: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fallback {
    UnknownContext,
    FrictionFrame,
    ActuatorLayout,
    ActiveSet,
    InvalidData,
    NoOptimum,
}

/// Audit of the last QP readout, before the ordinary servo feedforward.
#[derive(Clone, Copy, Debug)]
pub struct Report {
    pub tick: usize,
    pub program: Result<&'static str, Fallback>,
    pub active_changed: bool,
    pub contacts: usize,
    pub max_effort_fraction: f64,
    pub power_w: f64,
    pub primal_residual: f64,
}

impl Controller {
    /// Bind a request to this body's actual ordered QP actuators and limits.
    #[must_use]
    pub fn stance_request(&self, eighth_turns: usize) -> Request {
        let actuators: Vec<_> = self.sel.iter().copied().filter(|&d| d >= 6).collect();
        let effort_nm = actuators.iter().map(|&d| self.effort[d]).collect();
        Request {
            robot: self.id.clone(),
            actuators,
            effort_nm,
            eighth_turns,
        }
    }

    /// A request is consumed even when the solve does not converge. Without
    /// a new request the next tick falls back instead of reusing clearance.
    pub fn request_stance_kernel(&mut self, request: &Request) {
        let readout = self.stance_kernel.get_or_insert_with(Readout::default);
        readout.requested = Some(if self.kind != Kind::Biped || request.robot != self.id {
            Err(Fallback::UnknownContext)
        } else if request.actuators.is_empty()
            || request.actuators.len() != request.effort_nm.len()
            || !self
                .sel
                .iter()
                .copied()
                .filter(|&d| d >= 6)
                .eq(request.actuators.iter().copied())
            || request
                .actuators
                .iter()
                .zip(&request.effort_nm)
                .any(|(&d, &e)| !e.is_finite() || e <= 0. || self.effort.get(d) != Some(&e))
        {
            Err(Fallback::ActuatorLayout)
        } else {
            Ok(request.eighth_turns)
        });
    }

    #[must_use]
    pub fn last_stance_readout(&self) -> Option<Report> {
        self.stance_kernel.as_ref()?.report
    }
}

#[derive(Clone, Copy)]
pub(super) struct Inputs<'a> {
    pub gravity: [f64; 3],
    pub contacts: &'a [(usize, [f64; 3])],
    pub jacobian: &'a [[Vec<f64>; 3]],
    pub fractions: &'a [[f64; 3]],
    pub force_unit_n: f64,
    pub joints: &'a [(usize, usize)],
    pub effort: &'a [f64],
    pub velocity: &'a [f64],
    pub rows: &'a [f64],
    pub upper: &'a [f64],
    pub force_start: usize,
    pub first_face: usize,
}

/// A D8 element alone proves no symmetry. Check gravity and the assembled
/// four world half-spaces at *each* live point. A 45° rotation has no
/// signed image of the x and y faces even on an otherwise symmetric body.
fn axes(input: &Inputs<'_>, turn: usize) -> Result<[(usize, f64); 3], Fallback> {
    let [gx, gy, gz] = input.gravity;
    if turn >= 8 || gx != 0. || gy != 0. || !gz.is_finite() || gz >= 0. {
        return Err(Fallback::UnknownContext);
    }
    let frame = Frame::new(FiniteGroup::Dn(8), turn).map_err(|_| Fallback::UnknownContext)?;
    let mut order = [(0, 0.); 3];
    for i in 0..3 {
        let mut e = [0; 3];
        e[i] = 1;
        let image = frame.grid_vector(e, false).ok_or(Fallback::FrictionFrame)?;
        let j = image
            .iter()
            .position(|&x| x != 0)
            .ok_or(Fallback::FrictionFrame)?;
        order[j] = (i, image[j] as f64);
    }
    let n = input.force_start + 3 * input.contacts.len();
    let normals = [
        [1., 0., -MU_PLAN],
        [-1., 0., -MU_PLAN],
        [0., 1., -MU_PLAN],
        [0., -1., -MU_PLAN],
    ];
    for k in 0..input.contacts.len() {
        for (face, normal) in normals.iter().enumerate() {
            let r = input.first_face + 4 * k + face;
            let col = input.force_start + 3 * k;
            let start = r * n + col;
            if input.rows.get(start..start + 3) != Some(normal.as_slice())
                || input.upper.get(r) != Some(&0.)
            {
                return Err(Fallback::FrictionFrame);
            }
        }
    }
    Ok(order)
}

#[derive(Default)]
pub(super) struct Readout {
    requested: Option<Result<usize, Fallback>>,
    pending: Option<Result<usize, Fallback>>,
    active: Vec<ConstraintActivity>,
    contacts: Vec<(usize, [f64; 3])>,
    staged: Vec<f64>,
    report: Option<Report>,
}

impl Readout {
    pub(super) fn begin_tick(&mut self) {
        self.pending = self.requested.take();
        self.report = None;
    }

    pub(super) fn solved(&mut self, tick: usize, solve: &QpReport<'_>) {
        let optimal = solve.status == QpStatus::Optimal;
        let active = solve.active_set.as_slice();
        // Equality multipliers may change sign; the conservative path also
        // falls back for a side change or any intervening working-set edit.
        let active_changed = !optimal || solve.active_set_changes > 0 || self.active != active;
        self.active.clear();
        if optimal {
            self.active.extend_from_slice(active);
        } else {
            self.contacts.clear();
        }
        self.report = Some(Report {
            tick,
            program: Err(Fallback::NoOptimum),
            active_changed,
            contacts: 0,
            max_effort_fraction: 0.,
            power_w: 0.,
            primal_residual: solve.residuals.primal,
        });
    }

    pub(super) fn apply(
        &mut self,
        input: Inputs<'_>,
        inertial: impl Fn(usize) -> f64,
        tau: &mut [f64],
    ) -> bool {
        let Some(report) = self.report.as_mut() else {
            return false;
        };
        report.contacts = input.contacts.len();
        if self.contacts != input.contacts {
            report.active_changed = true;
            self.contacts.clear();
            self.contacts.extend_from_slice(input.contacts);
        }
        let result = self
            .pending
            .take()
            .unwrap_or(Err(Fallback::UnknownContext))
            .and_then(|turn| {
                let order = axes(&input, turn)?;
                if report.active_changed || input.contacts.is_empty() {
                    return Err(Fallback::ActiveSet);
                }
                let row = generated::ROWS
                    .get(input.contacts.len() - 1)
                    .ok_or(Fallback::ActiveSet)?;
                if !report.primal_residual.is_finite()
                    || report.primal_residual > 4e-12
                    || !input.force_unit_n.is_finite()
                    || input.force_unit_n <= 0.
                    || input.jacobian.len() != input.contacts.len()
                    || input.fractions.len() != input.contacts.len()
                    || input.joints.is_empty()
                {
                    return Err(Fallback::InvalidData);
                }
                let mut args = [0.; 3 + 6 * 8];
                self.staged.clear();
                let mut power = 0.;
                let mut peak = 0.0_f64;
                for &(_, d) in input.joints {
                    let effort = input.effort[d];
                    args[..3].copy_from_slice(&[inertial(d), effort, input.force_unit_n]);
                    for (k, (j, f)) in input.jacobian.iter().zip(input.fractions).enumerate() {
                        // A signed frame maps world axis i to a local slot j.
                        // Both factors acquire the same sign. Contract the
                        // transformed pairs in *world* order: changing the
                        // order of subtraction can lose the whole residual.
                        for &(axis, sign) in &order {
                            let at = 3 + 6 * k + 2 * axis;
                            args[at] = sign * j[axis][d];
                            args[at + 1] = sign * f[axis];
                        }
                    }
                    let (raw, command) = (row.run)(&args);
                    if !raw.is_finite() || !command.is_finite() || command.abs() > effort {
                        return Err(Fallback::InvalidData);
                    }
                    peak = peak.max(command.abs() / effort);
                    power += command * input.velocity[d];
                    self.staged.push(command);
                }
                if !power.is_finite() {
                    return Err(Fallback::InvalidData);
                }
                // No partial command escapes if the last row failed.
                for (&(_, d), &command) in input.joints.iter().zip(&self.staged) {
                    tau[d] = command;
                }
                report.power_w = power;
                report.max_effort_fraction = peak;
                Ok(row.hash)
            });
        report.program = result;
        result.is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frob_kir::stance::{solver_stance_program, torque_reference};

    #[test]
    fn generated_rows_match_independent_impulse_work_and_saturation_oracles() {
        for (i, row) in generated::ROWS.iter().enumerate() {
            let n = i + 1;
            assert_eq!(
                row.hash,
                solver_stance_program(n)
                    .unwrap()
                    .content_hash()
                    .unwrap()
                    .to_hex()
            );
            for component in 0..(3 * n) {
                let mut args = [0.; 3 + 6 * 8];
                args[..3].copy_from_slice(&[0., 800., 512.]);
                let j = [0.125, -0.25, 0.5];
                let qdot = -0.375;
                let mut loads = vec![(j, [0.; 3]); n];
                for (k, (_, f)) in loads.iter_mut().enumerate() {
                    for axis in 0..3 {
                        let u = k * 3 + axis;
                        f[axis] = if u == component { 512. } else { 0. };
                        args[3 + 2 * u] = j[axis];
                        args[4 + 2 * u] = f[axis] / 512.;
                    }
                }
                let result = (row.run)(&args);
                assert_eq!(result, torque_reference(0., 800., &loads));
                assert_eq!(qdot * result.0 + qdot * j[component % 3] * 512., 0.);
                args[1] = 3.;
                assert_eq!((row.run)(&args), torque_reference(0., 3., &loads));
                // The force points along an axis with no velocity response.
                args[3 + 2 * component] = 0.;
                assert_eq!((row.run)(&args), (0., 0.));
            }
        }
        let mut args = [0.; 3 + 6 * 8];
        args[..3].copy_from_slice(&[1., 2., 100.]);
        args[3..5].copy_from_slice(&[1., 10.]);
        args[9..11].copy_from_slice(&[1., -10.]);
        assert_eq!((generated::ROWS[1].run)(&args), (1., 1.));
    }

    #[test]
    fn only_live_square_preserving_frames_can_rotate_the_load_pair() {
        let normals = [
            1., 0., -MU_PLAN, -1., 0., -MU_PLAN, 0., 1., -MU_PLAN, 0., -1., -MU_PLAN,
        ];
        let mut input = Inputs {
            gravity: [0., 0., -9.80665],
            contacts: &[(7, [0.; 3])],
            jacobian: &[[vec![0.125], vec![-0.25], vec![0.5]]],
            fractions: &[[0.25, 0.5, 1.]],
            force_unit_n: 100.,
            joints: &[(0, 0)],
            effort: &[80.],
            velocity: &[2.],
            rows: &normals,
            upper: &[0.; 4],
            force_start: 0,
            first_face: 0,
        };
        let mut k = Readout::default();
        k.contacts.extend_from_slice(input.contacts);
        let observe = |k: &mut Readout, input: &Inputs<'_>, turn, bias| {
            k.pending = Some(Ok(turn));
            k.report = Some(Report {
                tick: 1,
                program: Err(Fallback::NoOptimum),
                active_changed: false,
                contacts: 0,
                max_effort_fraction: 0.,
                power_w: 0.,
                primal_residual: 0.,
            });
            let mut tau = [f64::NAN];
            let ok = k.apply(*input, |_| bias, &mut tau);
            (ok, tau[0], k.report.unwrap())
        };
        let expected = torque_reference(1., 80., &[([0.125, -0.25, 0.5], [25., 50., 100.])]).1;
        for turn in [0, 2, 4, 6] {
            let (ok, t, report) = observe(&mut k, &input, turn, 1.);
            assert!(ok);
            assert_eq!(t, expected);
            assert_eq!(report.power_w, 2. * expected);
        }
        for turn in [1, 3, 5, 7] {
            let (ok, t, report) = observe(&mut k, &input, turn, 1.);
            assert!(!ok && t.is_nan());
            assert_eq!(report.program, Err(Fallback::FrictionFrame));
        }
        assert_eq!(axes(&input, 2).unwrap(), [(1, -1.), (0, 1.), (2, 1.)]);
        // Swapping the subtraction order would give 0 Nm instead of 1.
        let bias = 2_f64.powi(54);
        let jacobian = [[vec![bias], vec![-1.], vec![0.]]];
        input.jacobian = &jacobian;
        input.fractions = &[[0.25, 0.25, 1.]];
        input.force_unit_n = 4.;
        assert_eq!((bias + 1.) - bias, 0.);
        for turn in [0, 2, 4, 6] {
            let (ok, t, _) = observe(&mut k, &input, turn, bias);
            assert!(ok);
            assert_eq!(t, 1.);
        }
        // A changed face at the same count invalidates even a quarter turn.
        let mut adjusted = normals;
        adjusted[2] *= 0.5;
        input.rows = &adjusted;
        assert_eq!(axes(&input, 2), Err(Fallback::FrictionFrame));
    }
}
